//! The client's window, its event handling and its frame loop.

use std::io;
use std::net::SocketAddr;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use coriolis_core::data::{DataError, WatchedRecord, watch_with_built_in};
use coriolis_core::math::{Vec3, WORLD_UP};
use coriolis_core::mesh::MeshTooLarge;
use coriolis_net::{PeerAddress, RandomnessError, Transport, UdpTransport};
use coriolis_render::{
    Camera, DebugOverlay, DrawItem, Frame, Line, RenderError, Renderer, SurfaceSize,
};
use coriolis_samples::TestGround;
use coriolis_server::MOVEMENT_FILE;
use coriolis_sim::character::MovementIntent;
use coriolis_sim::{DEFAULT_STEPS_PER_SECOND, FixedStepClock, FrameAdvance};
use thiserror::Error;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

use crate::arguments::ServerChoice;
use crate::debug_draw::capsule_lines;
use crate::debug_panel::{self, ConnectionInfo, DataFile, FrameStats, MovementValues, PanelInfo};
use crate::free_camera::FreeCamera;
use crate::game::Game;
use crate::input::InputState;
use crate::internal_server::{InternalServer, InternalServerError};
use crate::notice;
use crate::scene::{self, DrawnPlayer, LIGHTING, PlayerMeshes};
use crate::settings::{BUILT_IN_SETTINGS, ClientSettings, SETTINGS_FILE};

/// Title of the client window.
const WINDOW_TITLE: &str = "Coriolis";

/// Size of the window when it opens, in desktop units.
const INITIAL_WINDOW_SIZE: LogicalSize<f64> = LogicalSize::new(1280.0, 720.0);

/// Vertical field of view of the camera, in radians.
const VERTICAL_FOV: f32 = 60.0_f32.to_radians();

/// How the internal server is named to the user.
const INTERNAL_SERVER_NAME: &str = "the internal server";

/// Height above the first start point from which the scene is seen while
/// the server has not described the character yet, in metres.
const WAITING_EYE_HEIGHT: f32 = 1.7;

/// Colour of the character's volume seen from the free camera, a bright
/// green that stands out against the test ground.
const CHARACTER_VOLUME_COLOR: Vec3 = Vec3::new(0.2, 1.0, 0.3);

/// What the keys and the mouse drive, and where the scene is seen from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ViewMode {
    /// The character, seen through its eyes.
    Character,
    /// A camera that flies freely; the character stays where it was left.
    FreeCamera,
}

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
    /// The copy of a data file built into the client is unusable.
    #[error("the built-in copy of {file} is unusable: {error}")]
    BuiltInData {
        /// The data file.
        file: &'static str,
        /// What is wrong with its built-in copy.
        error: DataError,
    },
    /// The server the client runs inside itself could not start.
    #[error("the internal server could not start: {0}")]
    InternalServer(#[from] InternalServerError),
    /// Nothing could be opened to talk to the server.
    #[error("no way to {server} could be opened: {error}")]
    Socket {
        /// The server to reach.
        server: SocketAddr,
        /// What the operating system answered.
        error: io::Error,
    },
    /// The connection could not be started.
    #[error(transparent)]
    Connection(#[from] RandomnessError),
}

/// A server to talk to, as chosen on the command line.
struct ServerLink {
    /// How the server is named to the user.
    name: String,
    transport: Box<dyn Transport>,
    address: PeerAddress,
    /// The server itself, when it runs inside the client.
    internal: Option<InternalServer>,
}

impl ServerLink {
    /// Starts the internal server, or opens what it takes to reach a
    /// dedicated one.
    fn open(choice: ServerChoice) -> Result<Self, ClientError> {
        match choice {
            ServerChoice::Internal => {
                let link = InternalServer::start()?;
                Ok(Self {
                    name: INTERNAL_SERVER_NAME.to_owned(),
                    transport: Box::new(link.transport),
                    address: link.address,
                    internal: Some(link.server),
                })
            }
            ServerChoice::Remote(server) => {
                let transport = UdpTransport::bind_to_reach(server)
                    .map_err(|error| ClientError::Socket { server, error })?;
                Ok(Self {
                    name: server.to_string(),
                    transport: Box::new(transport),
                    address: PeerAddress::Udp(server),
                    internal: None,
                })
            }
        }
    }
}

/// Opens the client window and runs until the user closes it.
pub(crate) fn run(server: ServerChoice) -> Result<(), ClientError> {
    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = App {
        server,
        session: None,
        failure: None,
    };
    event_loop.run_app(&mut app)?;
    app.failure.map_or(Ok(()), Err)
}

/// The client between the moment the window system starts and the moment
/// it stops.
struct App {
    /// The server to play on.
    server: ServerChoice,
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
        match Session::new(event_loop, self.server) {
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
    /// What is drawn: the test ground first, then the other players.
    items: Vec<DrawItem>,
    /// Number of items that draw the test ground.
    ground_item_count: usize,
    player_meshes: PlayerMeshes,
    settings: WatchedRecord<ClientSettings>,
    game: Game,
    /// How the server is named to the user.
    server_name: String,
    /// The server, when it runs inside the client. It is declared after the
    /// game so that it stops after the game said goodbye.
    internal_server: Option<InternalServer>,
    /// Where the scene is seen from while there is no character to follow.
    waiting_eye: Vec3,
    camera: FreeCamera,
    /// Where the latest frame was drawn from.
    camera_position: Vec3,
    view_mode: ViewMode,
    input: InputState,
    /// Whether the mouse currently turns the view.
    is_looking: bool,
    /// Paces the intents sent to the server: one per simulation step.
    clock: FixedStepClock,
    steps_per_second: NonZeroU32,
    last_frame: Instant,
    stats: FrameStats,
    window: Arc<Window>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.game.close(Instant::now());
    }
}

impl Session {
    fn new(event_loop: &ActiveEventLoop, server: ServerChoice) -> Result<Self, ClientError> {
        let attributes = Window::default_attributes()
            .with_title(WINDOW_TITLE)
            .with_inner_size(INITIAL_WINDOW_SIZE);
        let window = Arc::new(event_loop.create_window(attributes)?);

        let mut renderer = Renderer::new(Arc::clone(&window), surface_size(window.inner_size()))?;
        let ground = TestGround::generate();
        let uploaded = scene::upload(&mut renderer, &ground)?;
        let settings: WatchedRecord<ClientSettings> =
            watch_with_built_in(SETTINGS_FILE, BUILT_IN_SETTINGS).map_err(|error| {
                ClientError::BuiltInData {
                    file: SETTINGS_FILE,
                    error,
                }
            })?;
        let link = ServerLink::open(server)?;
        let game = Game::connect(
            link.transport,
            link.address,
            settings.value().network.connection(),
            Instant::now(),
        )?;
        let waiting_eye = ground
            .start_points()
            .first()
            .map_or(Vec3::ZERO, |start| start.position)
            + WORLD_UP * WAITING_EYE_HEIGHT;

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
            ground_item_count: uploaded.ground.len(),
            items: uploaded.ground,
            player_meshes: uploaded.players,
            settings,
            camera: FreeCamera::new(waiting_eye, game.view()),
            game,
            server_name: link.name,
            internal_server: link.internal,
            waiting_eye,
            camera_position: waiting_eye,
            view_mode: ViewMode::Character,
            input: InputState::default(),
            is_looking: false,
            clock: FixedStepClock::new(DEFAULT_STEPS_PER_SECOND),
            steps_per_second: DEFAULT_STEPS_PER_SECOND,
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
                    if is_pressed && !event.repeat && !overlay_response.consumed {
                        match key {
                            KeyCode::F1 => self.toggle_view_mode(),
                            KeyCode::F2 => self.game.request_return_to_start(),
                            _ => {}
                        }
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
        if !self.is_looking {
            return;
        }
        #[expect(
            clippy::cast_possible_truncation,
            reason = "mouse movements are small numbers of counts"
        )]
        let delta = (delta_x as f32, delta_y as f32);
        let sensitivity = self.settings.value().mouse_sensitivity;
        match self.view_mode {
            ViewMode::Character => self.game.look(delta, sensitivity),
            ViewMode::FreeCamera => self.camera.look(delta, sensitivity),
        }
    }

    /// Switches between the character and the free camera, which starts
    /// from where the scene was last seen.
    fn toggle_view_mode(&mut self) {
        self.view_mode = match self.view_mode {
            ViewMode::Character => {
                self.camera = FreeCamera::new(self.camera_position, self.game.view());
                ViewMode::FreeCamera
            }
            ViewMode::FreeCamera => ViewMode::Character,
        };
        self.input.forget_presses();
    }

    /// Runs one step: the free camera flies, and the server is sent what
    /// the keys ask of the character for one step of its simulation.
    fn step_simulation(&mut self, now: Instant) {
        let settings = self.settings.value();
        let intent = match self.view_mode {
            ViewMode::Character => self.input.movement_intent(self.game.view()),
            ViewMode::FreeCamera => {
                self.camera.step(
                    self.input.camera_intent(),
                    &settings.free_camera,
                    self.clock.step(),
                );
                self.input.forget_presses();
                MovementIntent {
                    view: self.game.view(),
                    ..MovementIntent::default()
                }
            }
        };
        self.game
            .send_intent(intent, settings.network.intent_repeats, now);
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

    /// Reads what the server sent, then sends it what the keys ask for
    /// each simulation step the elapsed time holds.
    fn exchange_with_server(&mut self, frame_time: Duration, now: Instant) -> FrameAdvance {
        self.settings.poll();
        self.game.receive(self.settings.value().view, now);
        if let Some((_, rate)) = self.game.admission()
            && rate != self.steps_per_second
        {
            self.steps_per_second = rate;
            self.clock = FixedStepClock::new(rate);
        }
        let advance = self.clock.advance(frame_time);
        for _ in 0..advance.steps {
            self.step_simulation(now);
        }
        advance
    }

    /// Lists what draws the other players after what draws the test ground.
    fn list_other_players(&mut self, now: Instant) {
        self.items.truncate(self.ground_item_count);
        let (Some(players), Some(tuning)) = (self.game.players(), self.game.tuning()) else {
            return;
        };
        let blend_time = self.settings.value().view.snapshot_blend_time;
        for (_, replica) in &players.others {
            let drawn = replica.drawn_at(now, blend_time);
            self.player_meshes.draw(
                &DrawnPlayer {
                    capsule: replica.state().capsule(&tuning.values),
                    bottom: drawn.bottom,
                    eye: drawn.eye,
                    view: replica.view(),
                },
                &mut self.items,
            );
        }
    }

    /// Talks to the server, then draws what it described.
    fn draw_frame(&mut self) -> Result<(), ClientError> {
        let now = Instant::now();
        let frame_time = now.duration_since(self.last_frame);
        self.last_frame = now;
        self.stats.record(frame_time);

        let advance = self.exchange_with_server(frame_time, now);
        self.list_other_players(now);

        let link = self.game.link_stats(now);
        let blend_time = self.settings.value().view.snapshot_blend_time;
        let players = self.game.players();
        let tuning = self.game.tuning();
        let own = players.map(|players| (&players.own, players.own.drawn_at(now, blend_time)));
        let (camera_position, view, lines): (_, _, Vec<Line>) = match self.view_mode {
            ViewMode::Character => (
                own.map_or(self.waiting_eye, |(_, drawn)| drawn.eye),
                self.game.view(),
                Vec::new(),
            ),
            ViewMode::FreeCamera => (
                self.camera.position_at(advance.interpolation),
                self.camera.angles(),
                match (own, tuning) {
                    (Some((replica, drawn)), Some(tuning)) => capsule_lines(
                        replica.state().capsule(&tuning.values),
                        drawn.bottom,
                        CHARACTER_VOLUME_COLOR,
                    ),
                    _ => Vec::new(),
                },
            ),
        };
        self.camera_position = camera_position;

        let size = self.window.inner_size();
        let movement_status = self
            .internal_server
            .as_ref()
            .map(InternalServer::movement_status);
        let info = PanelInfo {
            steps_per_second: self.steps_per_second.get(),
            camera_position,
            resolution: (size.width, size.height),
            view_mode: self.view_mode,
            connection: ConnectionInfo {
                server: &self.server_name,
                state: self.game.state().to_string(),
                player: self.game.admission().map(|(player, _)| player),
                player_count: players.map(|players| players.others.len() + 1),
                link,
                server_stats: players.map(|players| players.server_stats),
            },
            character: own.map(|(replica, _)| replica.state()),
            movement: tuning.map(|tuning| MovementValues {
                tuning: &tuning.values,
                revision: tuning.revision,
                file: movement_status.as_ref().map(|status| DataFile {
                    title: "Movement values",
                    path: MOVEMENT_FILE,
                    status,
                }),
            }),
            settings_file: DataFile {
                title: "Client settings",
                path: SETTINGS_FILE,
                status: self.settings.status(),
            },
        };
        let connection_notice =
            notice::notice(self.game.state(), &self.server_name, players.is_some());
        let overlay_context = self.overlay_input.egui_ctx().clone();
        let overlay_output =
            overlay_context.run_ui(self.overlay_input.take_egui_input(&self.window), |ui| {
                debug_panel::show(ui, &self.stats, &info);
                if let Some(connection_notice) = &connection_notice {
                    notice::show(ui, connection_notice);
                }
            });
        self.overlay_input
            .handle_platform_output(&self.window, overlay_output.platform_output);

        self.renderer.draw(Frame {
            camera: Camera {
                position: camera_position,
                forward: view.forward(),
                vertical_fov: VERTICAL_FOV,
            },
            lighting: LIGHTING,
            items: &self.items,
            lines: &lines,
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
