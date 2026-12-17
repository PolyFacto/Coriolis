//! The client's window, its event handling and its frame loop.

use std::sync::Arc;
use std::time::Instant;

use coriolis_core::mesh::MeshTooLarge;
use coriolis_render::{Camera, DebugOverlay, DrawItem, Frame, RenderError, Renderer, SurfaceSize};
use coriolis_samples::TestGround;
use coriolis_sim::{DEFAULT_STEPS_PER_SECOND, FixedStepClock};
use thiserror::Error;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

use crate::debug_panel::{self, FrameStats, PanelInfo};
use crate::free_camera::FreeCamera;
use crate::input::InputState;
use crate::scene::{self, LIGHTING};

/// Title of the client window.
const WINDOW_TITLE: &str = "Coriolis";

/// Size of the window when it opens, in desktop units.
const INITIAL_WINDOW_SIZE: LogicalSize<f64> = LogicalSize::new(1280.0, 720.0);

/// Vertical field of view of the camera, in radians.
const VERTICAL_FOV: f32 = 60.0_f32.to_radians();

/// Reason the client stopped.
#[derive(Debug, Error)]
pub(crate) enum ClientError {
    /// The window system refused to start or stopped abruptly.
    #[error("the window system failed: {0}")]
    EventLoop(#[from] winit::error::EventLoopError),
    /// The window could not be opened.
    #[error("the window could not be opened: {0}")]
    Window(#[from] winit::error::OsError),
    /// Drawing failed.
    #[error("rendering failed: {0}")]
    Render(#[from] RenderError),
    /// The test ground could not be turned into meshes.
    #[error("the test ground could not be built: {0}")]
    Mesh(#[from] MeshTooLarge),
}

/// Opens the client window and runs until the user closes it.
pub(crate) fn run() -> Result<(), ClientError> {
    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = App::default();
    event_loop.run_app(&mut app)?;
    app.failure.map_or(Ok(()), Err)
}

/// The client between the moment the window system starts and the moment
/// it stops.
#[derive(Default)]
struct App {
    /// The running session, once the window exists.
    session: Option<Session>,
    /// What made the client stop, if it was not the user.
    failure: Option<ClientError>,
}

impl App {
    /// Records a failure and asks the window system to stop.
    fn fail(&mut self, event_loop: &ActiveEventLoop, error: ClientError) {
        self.failure = Some(error);
        event_loop.exit();
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.session.is_some() {
            return;
        }
        match Session::new(event_loop) {
            Ok(session) => self.session = Some(session),
            Err(error) => self.fail(event_loop, error),
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(session) = &mut self.session else {
            return;
        };
        match session.handle_window_event(&event) {
            Ok(Flow::Continue) => {}
            Ok(Flow::Quit) => event_loop.exit(),
            Err(error) => self.fail(event_loop, error),
        }
    }

    fn device_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _device_id: DeviceId,
        event: DeviceEvent,
    ) {
        if let (Some(session), DeviceEvent::MouseMotion { delta }) = (&mut self.session, event) {
            session.handle_mouse_motion(delta);
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(session) = &self.session {
            session.window.request_redraw();
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.session = None;
    }
}

/// Whether the client keeps running after an event.
enum Flow {
    Continue,
    Quit,
}

/// Everything that lives while the window is open.
struct Session {
    renderer: Renderer,
    overlay_input: egui_winit::State,
    items: Vec<DrawItem>,
    camera: FreeCamera,
    input: InputState,
    /// Whether the mouse currently turns the view.
    is_looking: bool,
    clock: FixedStepClock,
    last_frame: Instant,
    stats: FrameStats,
    window: Arc<Window>,
}

impl Session {
    fn new(event_loop: &ActiveEventLoop) -> Result<Self, ClientError> {
        let attributes = Window::default_attributes()
            .with_title(WINDOW_TITLE)
            .with_inner_size(INITIAL_WINDOW_SIZE);
        let window = Arc::new(event_loop.create_window(attributes)?);

        let mut renderer = Renderer::new(Arc::clone(&window), surface_size(window.inner_size()))?;
        let ground = TestGround::generate();
        let items = scene::upload_test_ground(&mut renderer, &ground)?;

        #[expect(
            clippy::cast_possible_truncation,
            reason = "display scale factors are small numbers such as 1.5"
        )]
        let scale_factor = window.scale_factor() as f32;
        let overlay_input = egui_winit::State::new(
            egui::Context::default(),
            egui::ViewportId::ROOT,
            &window,
            Some(scale_factor),
            window.theme(),
            None,
        );

        Ok(Self {
            renderer,
            overlay_input,
            items,
            camera: FreeCamera::new(ground.start()),
            input: InputState::default(),
            is_looking: false,
            clock: FixedStepClock::new(DEFAULT_STEPS_PER_SECOND),
            last_frame: Instant::now(),
            stats: FrameStats::default(),
            window,
        })
    }

    fn handle_window_event(&mut self, event: &WindowEvent) -> Result<Flow, ClientError> {
        let overlay_response = self.overlay_input.on_window_event(&self.window, event);
        match event {
            WindowEvent::CloseRequested => return Ok(Flow::Quit),
            WindowEvent::Resized(size) => self.renderer.resize(surface_size(*size)),
            WindowEvent::RedrawRequested => self.draw_frame()?,
            WindowEvent::Focused(false) => {
                self.input.release_all();
                self.set_looking(false);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(key) = event.physical_key {
                    let is_pressed = event.state == ElementState::Pressed;
                    if key == KeyCode::Escape && is_pressed {
                        return Ok(Flow::Quit);
                    }
                    // Releases always go through, so a key cannot stay held
                    // because the overlay took the keyboard meanwhile.
                    if !(is_pressed && overlay_response.consumed) {
                        self.input.set_key(key, is_pressed);
                    }
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Right,
                ..
            } => match state {
                ElementState::Pressed if !overlay_response.consumed => self.set_looking(true),
                ElementState::Pressed => {}
                ElementState::Released => self.set_looking(false),
            },
            _ => {}
        }
        Ok(Flow::Continue)
    }

    fn handle_mouse_motion(&mut self, (delta_x, delta_y): (f64, f64)) {
        if self.is_looking {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "mouse movements are small numbers of counts"
            )]
            self.camera.look(delta_x as f32, delta_y as f32);
        }
    }

    /// Starts or stops turning the view with the mouse. While looking, the
    /// cursor is hidden and kept inside the window.
    fn set_looking(&mut self, is_looking: bool) {
        if self.is_looking == is_looking {
            return;
        }
        self.is_looking = is_looking;
        let grab = if is_looking {
            self.window
                .set_cursor_grab(CursorGrabMode::Confined)
                .or_else(|_| self.window.set_cursor_grab(CursorGrabMode::Locked))
        } else {
            self.window.set_cursor_grab(CursorGrabMode::None)
        };
        if let Err(error) = grab {
            tracing::warn!("the mouse cursor could not be captured or released: {error}");
        }
        self.window.set_cursor_visible(!is_looking);
    }

    /// Advances the simulation by the time elapsed, then draws.
    fn draw_frame(&mut self) -> Result<(), ClientError> {
        let now = Instant::now();
        let frame_time = now.duration_since(self.last_frame);
        self.last_frame = now;
        self.stats.record(frame_time);

        let advance = self.clock.advance(frame_time);
        for _ in 0..advance.steps {
            self.camera.step(self.input.intent(), self.clock.step());
        }
        let camera_position = self.camera.position_at(advance.interpolation);

        let size = self.window.inner_size();
        let info = PanelInfo {
            steps_per_second: DEFAULT_STEPS_PER_SECOND.get(),
            camera_position,
            resolution: (size.width, size.height),
        };
        let overlay_context = self.overlay_input.egui_ctx().clone();
        let overlay_output =
            overlay_context.run_ui(self.overlay_input.take_egui_input(&self.window), |ui| {
                debug_panel::show(ui, &self.stats, &info);
            });
        self.overlay_input
            .handle_platform_output(&self.window, overlay_output.platform_output);

        self.renderer.draw(Frame {
            camera: Camera {
                position: camera_position,
                forward: self.camera.angles().forward(),
                vertical_fov: VERTICAL_FOV,
            },
            lighting: LIGHTING,
            items: &self.items,
            overlay: Some(DebugOverlay {
                primitives: overlay_context
                    .tessellate(overlay_output.shapes, overlay_output.pixels_per_point),
                textures_delta: overlay_output.textures_delta,
                pixels_per_point: overlay_output.pixels_per_point,
            }),
        })?;
        Ok(())
    }
}

fn surface_size(size: PhysicalSize<u32>) -> SurfaceSize {
    SurfaceSize {
        width: size.width,
        height: size.height,
    }
}
