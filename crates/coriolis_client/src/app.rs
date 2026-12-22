//! The client's window, its event handling and its frame loop.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use std::{fmt, io};

use coriolis_core::data::{DataError, ReloadStatus};
use coriolis_core::encoded_texture::InvalidEncodedTexture;
use coriolis_core::math::{Vec3, ViewAngles, WORLD_UP};
use coriolis_core::mesh::MeshTooLarge;
use coriolis_geometry::GeometryError;
use coriolis_import::TexturePace;
use coriolis_net::{LinkStats, RandomnessError};
use coriolis_physics::PhysicsError;
use coriolis_render::{
    Camera, DebugOverlay, DebugView, DetailSettings, Frame, FrameFigures, Instance, Light, Line,
    Pacing, RenderError, Renderer, SurfaceSize,
};
use coriolis_server::{
    BuiltInDataError, LIGHTING_FILE, MOVEMENT_FILE, SHOOTING_FILE, SURFACE_TYPES_FILE,
    TargetMotion, TestGroundNotice, TestGroundStatus, VISIBILITY_FILE,
};
use coriolis_sim::character::MovementIntent;
use coriolis_sim::clock::WorldTime;
use coriolis_sim::collision::Capsule;
use coriolis_sim::{FrameAdvance, MovementTuning};
use thiserror::Error;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

use crate::arguments::ServerChoice;
use crate::content::SceneContent;
use crate::debug_draw::{ViewPyramid, capsule_lines, view_pyramid_lines};
use crate::debug_panel::{
    self, ConnectionInfo, DataFile, DrawnFigures, FrameStats, NetcodeInfo, PanelInfo, ServerValues,
    ShootingInfo, SurfaceInfo,
};
use crate::flight::{Flight, FlightRecorder, FlightSample, Replay, ReplayStep};
use crate::free_camera::FreeCamera;
use crate::hud::{self, Hud};
use crate::input::{InputState, wheel_notches};
use crate::internal_server::{DataStatus, InternalServer, InternalServerError};
use crate::look::{LeftPress, LookControl};
use crate::notice;
use crate::predicted::Predicted;
use crate::report::{self, Figures, Setting};
use crate::settings::SETTINGS_FILE;
use crate::sky::{FIXED_AFTERNOON, SceneLight};
use crate::stage::Stage;

/// Title of the client window.
const WINDOW_TITLE: &str = "Coriolis";

/// Size of the window when it opens, in desktop units.
const INITIAL_WINDOW_SIZE: LogicalSize<f64> = LogicalSize::new(1280.0, 720.0);

/// Size of the drawn image while a flight is replayed, in pixels: the same
/// on every screen, so that reports compare.
const REPLAY_RESOLUTION: PhysicalSize<u32> = PhysicalSize::new(1920, 1080);

/// Where the searchlight of the test ground stands along its rail while a
/// flight is replayed, from 0 at its start to 1 where it turns back: still,
/// so that two replays light alike.
const REPLAYED_SEARCHLIGHT: f32 = 0.0;

/// How far the shutter of the test ground is held closed while a flight is
/// replayed, from 0 open to 1 closed: open and still, so that two replays
/// draw alike.
const REPLAYED_SHUTTER: f32 = 0.0;

/// Vertical field of view of the camera, in radians.
const VERTICAL_FOV: f32 = 60.0_f32.to_radians();

/// Height above the first start point from which the scene is seen while
/// the server has not described the character yet, in metres.
const WAITING_EYE_HEIGHT: f32 = 1.7;

/// Colour of the character's volume seen from the free camera, a bright
/// green that stands out against the test ground.
const CHARACTER_VOLUME_COLOR: Vec3 = Vec3::new(0.2, 1.0, 0.3);

/// Colour of the ghost that shows where the server last confirmed the
/// character to be, a magenta nothing else is drawn in.
const CONFIRMED_GHOST_COLOR: Vec3 = Vec3::new(1.0, 0.2, 0.9);

/// Colour of the ghosts that show the newest state received for each of the
/// other players, without smoothing: a bright yellow.
const RECEIVED_GHOST_COLOR: Vec3 = Vec3::new(1.0, 0.95, 0.2);

/// Colour of the pyramid that shows where the culling was frozen from, an
/// orange nothing else is drawn in.
const FROZEN_VIEW_COLOR: Vec3 = Vec3::new(1.0, 0.55, 0.1);

/// Length of that pyramid, in metres: long enough to be found from above
/// the district.
const FROZEN_VIEW_LENGTH: f32 = 25.0;

/// Colour of the lines that show the rounds in flight, a pale yellow.
const TRACER_COLOR: Vec3 = Vec3::new(1.0, 0.95, 0.6);

/// Colour of the line that shows the whole path of a round, an orange.
const TRAJECTORY_COLOR: Vec3 = Vec3::new(1.0, 0.45, 0.1);

/// Colour of what the server judged of the user's own rounds: their path
/// and the characters they hit where it judged them.
const SERVER_VIEW_COLOR: Vec3 = Vec3::new(0.2, 0.8, 1.0);

/// What the panel names the material of what draws the other characters,
/// which the renderer is given apart from the scene.
const CHARACTER_MATERIAL: &str = "generated/character";

/// How far from the eye the surface aimed at is looked for, in metres:
/// beyond the far end of the firing lane.
const SURFACE_PROBE_REACH: f32 = 1000.0;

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
    /// The scene could not be turned into meshes.
    #[error("the scene could not be built: {0}")]
    Mesh(#[from] MeshTooLarge),
    /// A mesh of the scene could not be cut into clusters.
    #[error("the scene could not be prepared for drawing: {0}")]
    Geometry(#[from] GeometryError),
    /// The scene could not be turned into collision volumes.
    #[error("the collisions of the scene could not be built: {0}")]
    Scenery(#[from] PhysicsError),
    /// A texture made by code could not be compressed.
    #[error("a texture made by code could not be compressed: {0}")]
    GeneratedTexture(#[source] InvalidEncodedTexture),
    /// The server simulates a scene this client does not have.
    #[error("the server simulates {0}, a scene this client does not have")]
    UnknownScene(String),
    /// The report of a replayed flight could not be written.
    #[error("the report of the flight could not be written under reports/: {0}")]
    Report(#[source] io::Error),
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
    /// The copy of a data file the server shares, built into the client,
    /// is unusable.
    #[error(transparent)]
    SharedData(#[from] BuiltInDataError),
    /// The thread that reads the content folder could not be started.
    #[error("the thread that reads the content could not be started: {0}")]
    ContentThread(#[source] io::Error),
}

/// What the client was started for.
pub(crate) enum Purpose {
    /// Playing on a server.
    Play(ServerChoice),
    /// Replaying a flight, writing its report and closing.
    Replay {
        /// The file the flight was read from.
        path: PathBuf,
        /// The flight.
        flight: Flight,
        /// The hour of the world it is replayed at, when one was asked:
        /// else the afternoon of the reference images.
        hour: Option<f64>,
    },
}

/// A flight being replayed and the file it was read from.
struct ReplayRun {
    path: PathBuf,
    replay: Replay,
    /// The moment of the world the flight is replayed at.
    time: WorldTime,
}

/// Opens the client window and runs until the user closes it, or until the
/// flight to replay is over.
pub(crate) fn run(purpose: Purpose) -> Result<(), ClientError> {
    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = App {
        purpose: Some(purpose),
        session: None,
        failure: None,
    };
    event_loop.run_app(&mut app)?;
    app.failure.map_or(Ok(()), Err)
}

/// The client between the moment the window system starts and the moment
/// it stops.
struct App {
    /// What the client was started for, until the session takes it.
    purpose: Option<Purpose>,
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
        let Some(purpose) = self.purpose.take() else {
            return;
        };
        match Session::new(event_loop, purpose) {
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

/// Whether the temporal anti-aliasing is on: F7 turns it off to compare.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Smoothing {
    /// The picture is smoothed over time, as in game.
    On,
    /// Each frame is shown as drawn.
    Off,
}

impl Smoothing {
    /// The other state.
    fn toggled(self) -> Self {
        match self {
            Self::On => Self::Off,
            Self::Off => Self::On,
        }
    }
}

/// Everything that lives while the window is open.
struct Session {
    /// The renderer, the game and the scene, which the window shows.
    stage: Stage,
    overlay_input: egui_winit::State,
    /// What the scene is drawn as, chosen in the debug panel.
    debug_view: DebugView,
    /// Whether the debug panel was open in the latest frame: the renderer
    /// only counts what it culls while somebody reads the figures.
    panel_is_open: bool,
    /// What drawing the latest frame took, while the panel is open.
    figures: Option<DrawnFigures>,
    /// The flight to replay, when the client was started for that.
    replay: Option<ReplayRun>,
    /// The flight being recorded, between two presses of its key.
    recorder: Option<FlightRecorder>,
    /// What became of the latest recording.
    flight_note: Option<String>,
    /// Where the scene is seen from while there is no character to follow.
    waiting_eye: Vec3,
    camera: FreeCamera,
    /// Where the latest frame was drawn from.
    camera_position: Vec3,
    /// Where the latest frame looked.
    camera_view: ViewAngles,
    /// What the scene was seen through when the culling was frozen, while
    /// it is.
    frozen_view: Option<ViewPyramid>,
    view_mode: ViewMode,
    input: InputState,
    /// Who has the mouse, the view or the cursor.
    look: LookControl,
    /// Whether the mouse currently turns the view: what `look` asked for
    /// the last time the cursor was captured or released.
    is_looking: bool,
    /// Whether the ghosts of what the server last said are drawn.
    shows_ghosts: bool,
    /// Whether the temporal anti-aliasing is on.
    smoothing: Smoothing,
    last_frame: Instant,
    stats: FrameStats,
    window: Arc<Window>,
}

impl Session {
    fn new(event_loop: &ActiveEventLoop, purpose: Purpose) -> Result<Self, ClientError> {
        // A flight is replayed alone, on the scene it was recorded on.
        let (server, replay) = match purpose {
            Purpose::Play(server) => (server, None),
            Purpose::Replay { path, flight, hour } => (
                ServerChoice::Internal(Some(flight.scene())),
                Some(ReplayRun {
                    path,
                    replay: Replay::new(flight),
                    time: hour.map_or(FIXED_AFTERNOON, |hour| WorldTime {
                        hour,
                        ..FIXED_AFTERNOON
                    }),
                }),
            ),
        };
        let attributes = Window::default_attributes().with_title(WINDOW_TITLE);
        let attributes = if replay.is_some() {
            attributes
                .with_inner_size(REPLAY_RESOLUTION)
                .with_resizable(false)
        } else {
            attributes.with_inner_size(INITIAL_WINDOW_SIZE)
        };
        let window = Arc::new(event_loop.create_window(attributes)?);

        let mut renderer = Renderer::new(Arc::clone(&window), surface_size(window.inner_size()))?;
        if replay.is_some() {
            renderer.set_pacing(Pacing::Unpaced);
        }
        // A replayed flight places nothing, and neither does the server it
        // runs on.
        let stage = Stage::open(
            renderer,
            server,
            &TargetMotion::Moving,
            replay.is_none().then_some(TexturePace::FastThenHigh),
        )?;
        let view = stage.game.view();
        let waiting_eye = WORLD_UP * WAITING_EYE_HEIGHT;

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
            stage,
            overlay_input,
            debug_view: DebugView::default(),
            panel_is_open: false,
            figures: None,
            replay,
            recorder: None,
            flight_note: None,
            camera: FreeCamera::new(waiting_eye, view),
            camera_view: view,
            waiting_eye,
            camera_position: waiting_eye,
            frozen_view: None,
            view_mode: ViewMode::Character,
            input: InputState::default(),
            look: LookControl::default(),
            is_looking: false,
            shows_ghosts: false,
            smoothing: Smoothing::On,
            last_frame: Instant::now(),
            stats: FrameStats::default(),
            window,
        })
    }

    fn handle_window_event(&mut self, event: &WindowEvent) -> Result<Flow, ClientError> {
        let flow = self.apply_window_event(event)?;
        // Nobody looks around during a replay: the cursor stays free.
        self.set_looking(self.replay.is_none() && self.look.is_looking(self.view_mode));
        Ok(flow)
    }

    fn apply_window_event(&mut self, event: &WindowEvent) -> Result<Flow, ClientError> {
        // While the mouse turns the view its hidden cursor still moves
        // inside the window: the overlay must not take what it does there.
        let is_pointer_event = matches!(
            event,
            WindowEvent::CursorMoved { .. }
                | WindowEvent::MouseInput { .. }
                | WindowEvent::MouseWheel { .. }
        );
        let is_on_overlay = !(self.is_looking && is_pointer_event)
            && self
                .overlay_input
                .on_window_event(&self.window, event)
                .consumed;
        match event {
            WindowEvent::CloseRequested => return Ok(Flow::Quit),
            WindowEvent::Resized(size) => self.stage.renderer.resize(surface_size(*size)),
            WindowEvent::RedrawRequested => return self.draw_frame(),
            WindowEvent::Focused(false) => {
                self.input.release_all();
                self.look.focus_lost();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(key) = event.physical_key {
                    let is_pressed = event.state == ElementState::Pressed;
                    if self.replay.is_some() {
                        // A replay takes no key but the one that gives it up.
                        if is_pressed && key == KeyCode::Escape {
                            tracing::warn!("the replay was given up: no report is written");
                            return Ok(Flow::Quit);
                        }
                    } else if is_pressed && !event.repeat && !is_on_overlay {
                        match key {
                            KeyCode::Escape => {
                                self.look.toggle_capture(self.view_mode);
                                self.input.set_trigger(false);
                            }
                            KeyCode::F1 => self.toggle_view_mode(),
                            KeyCode::F2 => self.stage.game.request_return_to_start(),
                            KeyCode::F3 => self.toggle_simulator(),
                            KeyCode::F4 => self.shows_ghosts = !self.shows_ghosts,
                            KeyCode::F5 => self.toggle_flight_recording(),
                            KeyCode::F6 => self.toggle_frozen_culling(),
                            KeyCode::F7 => self.smoothing = self.smoothing.toggled(),
                            _ => {}
                        }
                    }
                    // Releases always go through, so a key cannot stay held
                    // because the overlay took the keyboard meanwhile.
                    if self.replay.is_none() && !(is_pressed && is_on_overlay) {
                        self.input.set_key(key, is_pressed);
                    }
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Right,
                ..
            } => {
                // As for keys, a release always goes through.
                let is_pressed = *state == ElementState::Pressed;
                if !(is_pressed && is_on_overlay) {
                    self.look.set_right_button(is_pressed);
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                let fires = match state {
                    ElementState::Pressed => {
                        self.look.left_pressed(self.view_mode, is_on_overlay) == LeftPress::Fire
                    }
                    ElementState::Released => false,
                };
                self.input.set_trigger(fires);
            }
            WindowEvent::MouseWheel { delta, .. }
                if self.replay.is_none() && !is_on_overlay && self.input.scrolls_clock() =>
            {
                let minutes =
                    wheel_notches(*delta) * self.stage.settings.value().clock_scroll_minutes;
                self.stage.game.scroll_clock(minutes);
            }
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
        let sensitivity = self.stage.settings.value().mouse_sensitivity;
        match self.view_mode {
            ViewMode::Character => self.stage.game.look(delta, sensitivity),
            ViewMode::FreeCamera => self.camera.look(delta, sensitivity),
        }
    }

    /// Switches between the character and the free camera, which starts
    /// from where the scene was last seen.
    fn toggle_view_mode(&mut self) {
        self.view_mode = match self.view_mode {
            ViewMode::Character => {
                self.camera = FreeCamera::new(self.camera_position, self.stage.game.view());
                ViewMode::FreeCamera
            }
            ViewMode::FreeCamera => ViewMode::Character,
        };
        self.input.forget_presses();
        self.input.set_trigger(false);
    }

    /// Freezes the culling at what the latest frame saw, or brings
    /// everything back: while frozen, the renderer keeps drawing what was
    /// worth drawing from there, wherever the camera goes.
    fn toggle_frozen_culling(&mut self) {
        let size = surface_size(self.window.inner_size());
        self.frozen_view = match self.frozen_view {
            // A minimised window shows nothing to freeze.
            Some(_) => None,
            None if size.height == 0 => None,
            None => Some(ViewPyramid {
                eye: self.camera_position,
                view: self.camera_view,
                vertical_fov: VERTICAL_FOV,
                aspect_ratio: size.aspect_ratio(),
            }),
        };
    }

    /// Starts recording what is seen, through the eyes of the character or
    /// from the free camera, or stops and writes it. Switching between the
    /// two meanwhile carries on with the same flight.
    fn toggle_flight_recording(&mut self) {
        if self.recorder.is_some() {
            self.stop_flight_recording();
            return;
        }
        self.flight_note = match self.stage.scene {
            Some(scene) => {
                self.recorder = Some(FlightRecorder::new(scene));
                None
            }
            None => Some("A flight is recorded once the scene is loaded".to_owned()),
        };
    }

    /// Ends the recording under way, if any, and writes its flight.
    fn stop_flight_recording(&mut self) {
        let Some(recorder) = self.recorder.take() else {
            return;
        };
        let note = match recorder.finish().map(|flight| flight.write()) {
            Some(Ok(path)) => format!("Flight written to {}", path.display()),
            Some(Err(error)) => error.to_string(),
            None => "No flight written: nothing was recorded".to_owned(),
        };
        tracing::info!("{note}");
        self.flight_note = Some(note);
    }

    /// What the panel says of flights: the recording under way, or what
    /// became of the latest one.
    fn flight_status(&self) -> Option<String> {
        match &self.recorder {
            Some(recorder) => Some(format!(
                "Recording a flight: {} views. F5 writes it",
                recorder.len()
            )),
            None => self.flight_note.clone(),
        }
    }

    /// Follows the scene the server simulates, and sees it from its first
    /// start point once it is loaded, until there is a character to follow.
    fn follow_scene(&mut self) -> Result<(), ClientError> {
        if let Some(first_start) = self.stage.follow_scene(self.drawn_view())? {
            self.waiting_eye = first_start + WORLD_UP * WAITING_EYE_HEIGHT;
            self.camera_position = self.waiting_eye;
            self.camera = FreeCamera::new(self.waiting_eye, self.stage.game.view());
        }
        Ok(())
    }

    /// What the scene is drawn as: the view of the flight being replayed,
    /// or the one chosen in the panel.
    fn drawn_view(&self) -> DebugView {
        self.replay
            .as_ref()
            .map_or(self.debug_view, |run| run.replay.flight().view())
    }

    /// Switches the bad-connection simulator on, with the values of the
    /// settings file, or off.
    fn toggle_simulator(&mut self) {
        let conditions = match self.stage.game.simulator() {
            Some(_) => None,
            None => Some(self.stage.settings.value().simulator.conditions()),
        };
        self.stage.game.set_simulator(conditions);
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

    /// Reads what the server sent, then runs each simulation step the
    /// elapsed time holds: the free camera flies, or the character is moved
    /// by what the keys ask and the server is told.
    fn exchange_with_server(&mut self, frame_time: Duration, now: Instant) -> FrameAdvance {
        if self.stage.settings.poll() && self.stage.game.simulator().is_some() {
            let conditions = self.stage.settings.value().simulator.conditions();
            self.stage.game.set_simulator(Some(conditions));
        }
        let settings = self.stage.settings.value();
        let step = self.stage.game.step_duration();
        let (input, camera, view_mode) = (&mut self.input, &mut self.camera, self.view_mode);
        self.stage
            .game
            .frame(frame_time, settings, now, |view| match view_mode {
                ViewMode::Character => input.movement_intent(view),
                ViewMode::FreeCamera => {
                    camera.step(input.camera_intent(), &settings.free_camera, step);
                    input.forget_presses();
                    MovementIntent {
                        view,
                        ..MovementIntent::default()
                    }
                }
            })
    }

    /// The lines that show what the server judged of the user's own rounds:
    /// the path it flew each along, and each character hit where it was
    /// judged to be.
    fn server_view_lines(&self, tuning: &MovementTuning) -> Vec<Line> {
        let shots = self.stage.game.shots();
        let mut lines: Vec<Line> = shots
            .server_trajectories()
            .map(|(from, to)| Line {
                from,
                to,
                color: SERVER_VIEW_COLOR,
            })
            .collect();
        for judged in shots.judged_targets() {
            let capsule = Capsule {
                radius: tuning.stances.radius,
                height: judged.body_height,
            };
            lines.extend(capsule_lines(capsule, judged.bottom, SERVER_VIEW_COLOR));
        }
        lines
    }

    /// The lines that show shooting: the rounds in flight, and a cross
    /// where each round lately met something, in the colour of what it
    /// did there.
    fn shot_lines(&self) -> Vec<Line> {
        let settings = &self.stage.settings.value().shooting;
        let shots = self.stage.game.shots();
        let mut lines: Vec<Line> = shots
            .tracers(settings.tracer_length)
            .map(|tracer| Line {
                from: tracer.tail,
                to: tracer.head,
                color: TRACER_COLOR,
            })
            .collect();
        if settings.trajectory_time > 0.0 {
            lines.extend(shots.trajectories().map(|(from, to)| Line {
                from,
                to,
                color: TRAJECTORY_COLOR,
            }));
        }
        for mark in shots.marks() {
            let color = settings.mark_colours.of(mark.kind);
            lines.extend(Vec3::AXES.map(|axis| Line {
                from: mark.point - axis * settings.impact_mark_size,
                to: mark.point + axis * settings.impact_mark_size,
                color,
            }));
        }
        lines
    }

    /// What is shown over the scene: the dot, the mark of a hit, the weapon
    /// and what the test ground announces.
    fn hud(&self, now: Instant) -> Hud {
        let settings = &self.stage.settings.value().shooting;
        let shots = self.stage.game.shots();
        let own = self.stage.game.admission().map(|(player, _)| player.into());
        Hud {
            dot_radius: settings.dot_radius,
            shows_hit: shots.has_hit_within(settings.hit_mark_time, now),
            weapon: self.weapon_text(),
            announcement: shots
                .notice_within(settings.notice_time, now)
                .and_then(TestGroundNotice::decode)
                .map(|notice| hud::announcement_text(notice, own)),
        }
    }

    /// The settings of the weapon and the life the test ground gives the
    /// character, in words, once the server told them.
    fn weapon_text(&self) -> Option<String> {
        let (status, shooting) = self
            .stage
            .game
            .own_status()
            .zip(self.stage.game.shooting())?;
        let weapon = self.stage.game.own()?.weapon();
        let life = TestGroundStatus::decode(&status.game).map(|status| status.life);
        Some(hud::weapon_text(
            weapon,
            &shooting.values.tuning().weapon,
            life,
        ))
    }

    /// The lines of a frame: what shows shooting, the volume of the local
    /// character seen from the free camera and, when asked for, the ghosts
    /// of what the server last said.
    fn debug_lines(&self, drawn_bottom: Option<Vec3>) -> Vec<Line> {
        let mut lines = self.shot_lines();
        let Some(tuning) = self.stage.game.tuning() else {
            return lines;
        };
        let own = self.stage.game.own().zip(drawn_bottom);
        if let (ViewMode::FreeCamera, Some((own, bottom))) = (self.view_mode, own) {
            lines.extend(capsule_lines(
                own.state().capsule(&tuning.values),
                bottom,
                CHARACTER_VOLUME_COLOR,
            ));
            if self.shows_ghosts {
                let confirmed = own.confirmed();
                lines.extend(capsule_lines(
                    confirmed.capsule(&tuning.values),
                    confirmed.position,
                    CONFIRMED_GHOST_COLOR,
                ));
            }
        }
        if self.shows_ghosts {
            lines.extend(self.server_view_lines(&tuning.values));
            for (_, received) in self.stage.game.others_confirmed() {
                lines.extend(capsule_lines(
                    received.capsule(&tuning.values),
                    received.position,
                    RECEIVED_GHOST_COLOR,
                ));
            }
        }
        lines
    }

    /// What the debug panel shows of the connection to the server.
    fn connection_info(&self, link: Option<LinkStats>) -> ConnectionInfo<'_> {
        ConnectionInfo {
            server: &self.stage.server_name,
            state: self.stage.game.state().to_string(),
            player: self.stage.game.admission().map(|(player, _)| player),
            player_count: self.stage.game.player_count(),
            link,
            server_stats: self.stage.game.server_stats(),
        }
    }

    /// What the debug panel shows of how the client holds its connection.
    fn netcode_info(&self, now: Instant) -> NetcodeInfo {
        NetcodeInfo {
            simulator: self.stage.game.simulator(),
            stats: self.stage.game.netcode_stats(now),
            shows_ghosts: self.shows_ghosts,
        }
    }

    /// What the debug panel shows of a frame seen from `camera_position`.
    /// `data_status` says where the data files of the internal server
    /// stand, when there is one.
    fn panel_info<'a>(
        &'a self,
        camera_position: Vec3,
        link: Option<LinkStats>,
        data_status: Option<&'a DataStatus>,
        now: Instant,
    ) -> PanelInfo<'a> {
        let size = self.window.inner_size();
        let (tuning, shooting) = (self.stage.game.tuning(), self.stage.game.shooting());
        let surfaces = self.stage.game.surfaces();
        let visibility = self.stage.game.visibility();
        let lighting = self.stage.game.lighting();
        PanelInfo {
            steps_per_second: self.stage.game.steps_per_second().get(),
            camera_position,
            resolution: (size.width, size.height),
            scene: self.stage.scene,
            figures: self.figures,
            flight: self.flight_status(),
            view_mode: self.view_mode,
            connection: self.connection_info(link),
            netcode: self.netcode_info(now),
            character: self.stage.game.own().map(Predicted::state),
            shooting: self.stage.game.own_status().zip(self.weapon_text()).map(
                |(status, weapon)| ShootingInfo {
                    weapon,
                    projectiles: status.projectiles,
                    last_hit: self.stage.game.shots().own_hit(),
                    last_shot: self
                        .stage
                        .game
                        .shots()
                        .last_served()
                        .zip(surfaces.map(|surfaces| &surfaces.values)),
                    compensation: self.stage.game.shots().compensation(),
                    tally: self.stage.game.shots().tally(),
                },
            ),
            movement: tuning.map(|tuning| {
                server_values(
                    &tuning.values,
                    tuning.revision,
                    data_status,
                    &MOVEMENT_VALUES,
                )
            }),
            shooting_values: shooting.map(|shooting| {
                let values = shooting.values.tuning();
                server_values(values, shooting.revision, data_status, &SHOOTING_VALUES)
            }),
            surface_values: surfaces.map(|surfaces| {
                server_values(
                    &surfaces.values,
                    surfaces.revision,
                    data_status,
                    &SURFACE_VALUES,
                )
            }),
            visibility_values: visibility.map(|visibility| {
                let revision = visibility.revision;
                server_values(
                    &visibility.values,
                    revision,
                    data_status,
                    &VISIBILITY_VALUES,
                )
            }),
            lighting_values: lighting.map(|lighting| {
                server_values(
                    &lighting.values,
                    lighting.revision,
                    data_status,
                    &LIGHTING_VALUES,
                )
            }),
            world_time: self.stage.game.world_time(now),
            light_switches: self.stage.game.light_switches(),
            content: self.stage.content.as_ref().map(SceneContent::status),
            surface: SurfaceInfo {
                aimed: self
                    .stage
                    .game
                    .aimed_surface(
                        camera_position,
                        self.camera_view.forward(),
                        SURFACE_PROBE_REACH,
                    )
                    .zip(surfaces)
                    .map(|(surface, surfaces)| surfaces.values.get(surface).name.as_str()),
                material: self
                    .figures
                    .and_then(|figures| figures.frame.aimed_instance)
                    .map(|place| self.stage.material_at(place).unwrap_or(CHARACTER_MATERIAL)),
                reach: SURFACE_PROBE_REACH,
                matches_server: self
                    .stage
                    .scenery_comparison
                    .matches(self.stage.game.server_scenery()),
            },
            settings_file: DataFile {
                title: "Client settings",
                path: SETTINGS_FILE,
                status: self.stage.settings.status(),
            },
        }
    }

    /// Draws one view of the flight being replayed: the scene alone, so
    /// that nothing but the renderer is measured, and counted by the
    /// graphics card, so that the report says what was culled.
    fn draw_replayed(&mut self, view: FlightSample) -> Result<(), ClientError> {
        self.camera_position = view.position;
        let drawn_as = self.drawn_view();
        let time = self.replay.as_ref().map_or(FIXED_AFTERNOON, |run| run.time);
        self.stage.hold_lights(time, REPLAYED_SEARCHLIGHT);
        self.stage.hold_shutter(REPLAYED_SHUTTER);
        let figures = self.stage.renderer.draw(Frame {
            view: drawn_as,
            counts_culling: true,
            ..frame_of(
                (&self.stage.moving, &self.stage.moving_lights),
                view.position,
                view.view,
                &[],
                None,
                self.stage.detail(),
                &self.stage.light_at(time),
            )
        })?;
        let memory = self.stage.renderer.memory_in_use()?;
        if let Some(run) = &mut self.replay {
            run.replay.note_drawn(&figures, memory);
        }
        Ok(())
    }

    /// Writes the report of the flight that was replayed.
    fn write_report(&self) -> Result<(), ClientError> {
        let Some((run, figures)) = self
            .replay
            .as_ref()
            .and_then(|run| Some((run, Figures::of(run.replay.measured())?)))
        else {
            return Ok(());
        };
        let setting = Setting {
            flight: run.path.clone(),
            scene: run.replay.flight().scene(),
            renderer: self.stage.renderer.description(),
            device: self.stage.renderer.device_info().clone(),
            resolution: surface_size(self.window.inner_size()),
            time: run.time,
        };
        let path = report::write_report(&setting, &figures).map_err(ClientError::Report)?;
        tracing::info!(
            "report written to {}
{}",
            path.display(),
            report::report_text(&setting, &figures)
        );
        Ok(())
    }

    /// Talks to the server, then draws what it described, or the next view
    /// of the flight being replayed.
    fn draw_frame(&mut self) -> Result<Flow, ClientError> {
        let now = Instant::now();
        let frame_time = now.duration_since(self.last_frame);
        self.last_frame = now;
        self.stats.record(frame_time);

        let advance = self.exchange_with_server(frame_time, now);
        self.follow_scene()?;
        self.stage.list_what_moves(now);
        self.stage.list_moving_lights(now);

        // A replay starts once there is a scene to fly through.
        if self.stage.scene.is_some()
            && let Some(run) = &mut self.replay
        {
            return match run.replay.advance(frame_time) {
                ReplayStep::Draw(view) => self.draw_replayed(view).map(|()| Flow::Continue),
                ReplayStep::Finished => self.write_report().map(|()| Flow::Quit),
            };
        }

        let link = self.stage.game.link_stats(now);
        let drawn =
            self.stage
                .game
                .own_drawn(advance.interpolation, self.stage.settings.value(), now);
        let (camera_position, view) = match self.view_mode {
            ViewMode::Character => (
                drawn.map_or(self.waiting_eye, |drawn| drawn.eye),
                self.stage.game.view(),
            ),
            ViewMode::FreeCamera => (
                self.camera.position_at(advance.interpolation),
                self.camera.angles(),
            ),
        };
        if let Some(recorder) = &mut self.recorder {
            recorder.record_frame(
                advance.steps,
                FlightSample {
                    position: camera_position,
                    view,
                },
            );
        }
        let lines = self.frame_lines(drawn.map(|drawn| drawn.bottom));
        self.camera_position = camera_position;
        self.camera_view = view;
        let hud = (self.view_mode == ViewMode::Character && drawn.is_some()).then(|| self.hud(now));

        let mentions = self.mentions(now);
        let data_status = self
            .stage
            .internal_server
            .as_ref()
            .map(InternalServer::data_status);
        let overlay_events = self.overlay_input.take_egui_input(&self.window);
        let info = self.panel_info(camera_position, link, data_status.as_ref(), now);
        let connection_notice = notice::notice(
            self.stage.game.state(),
            &self.stage.server_name,
            drawn.is_some(),
        );
        let overlay_context = self.overlay_input.egui_ctx().clone();
        let (mut debug_view, mut panel_is_open) = (self.debug_view, false);
        let overlay_output = overlay_context.run_ui(overlay_events, |ui| {
            if let Some(hud) = &hud {
                hud::show(ui, hud);
            }
            panel_is_open = debug_panel::show(ui, &self.stats, &info, &mut debug_view);
            if let Some(connection_notice) = &connection_notice {
                notice::show(ui, connection_notice);
            }
            hud::show_mentions(ui, mentions);
        });
        self.overlay_input
            .handle_platform_output(&self.window, overlay_output.platform_output);

        let overlay = DebugOverlay {
            primitives: overlay_context
                .tessellate(overlay_output.shapes, overlay_output.pixels_per_point),
            textures_delta: overlay_output.textures_delta,
            pixels_per_point: overlay_output.pixels_per_point,
        };
        let shown = frame_of(
            (&self.stage.moving, &self.stage.moving_lights),
            camera_position,
            view,
            &lines,
            Some(overlay),
            self.stage.detail(),
            &self.stage.light(now),
        );
        let frame = self.stage.renderer.draw(Frame {
            view: debug_view,
            // The figures shown are those the panel asked for a frame ago.
            counts_culling: self.panel_is_open,
            freezes_culling: self.frozen_view.is_some(),
            temporal_aa: shown
                .temporal_aa
                .filter(|_| self.smoothing == Smoothing::On),
            ..shown
        })?;
        self.stats.note_passes(frame.pass_times);
        self.note_figures(&frame, panel_is_open)?;
        self.debug_view = debug_view;
        self.panel_is_open = panel_is_open;
        Ok(Flow::Continue)
    }

    /// What the screen says at `now` of the state of the program.
    fn mentions(&mut self, now: Instant) -> hud::Mentions {
        hud::Mentions {
            culling_is_frozen: self.frozen_view.is_some(),
            content_differs: self
                .stage
                .scenery_comparison
                .shows_mention(self.stage.game.server_scenery(), now),
            smoothing_is_off: self.smoothing == Smoothing::Off,
        }
    }

    /// The lines of a frame: those of `debug_lines` and, while the
    /// culling is frozen, the field of view it was frozen with.
    fn frame_lines(&self, drawn_bottom: Option<Vec3>) -> Vec<Line> {
        let mut lines = self.debug_lines(drawn_bottom);
        if let Some(frozen_view) = &self.frozen_view {
            lines.extend(view_pyramid_lines(
                frozen_view,
                FROZEN_VIEW_LENGTH,
                FROZEN_VIEW_COLOR,
            ));
        }
        lines
    }

    /// Keeps what drawing a frame took for the panel, while it is open.
    fn note_figures(
        &mut self,
        frame: &FrameFigures,
        panel_is_open: bool,
    ) -> Result<(), ClientError> {
        self.figures = if panel_is_open {
            Some(DrawnFigures {
                frame: *frame,
                memory_in_use: self.stage.renderer.memory_in_use()?,
                memory_budget: self.stage.renderer.memory_budget(),
            })
        } else {
            None
        };
        Ok(())
    }
}

/// A file of tuning values the server reads, as the panel names it: its
/// title, its path and where the internal server says how reading it went.
struct ValuesFile {
    title: &'static str,
    path: &'static str,
    status: fn(&DataStatus) -> &ReloadStatus,
}

/// The movement values.
const MOVEMENT_VALUES: ValuesFile = ValuesFile {
    title: "Movement values",
    path: MOVEMENT_FILE,
    status: |status| &status.movement,
};

/// The shooting values.
const SHOOTING_VALUES: ValuesFile = ValuesFile {
    title: "Shooting values",
    path: SHOOTING_FILE,
    status: |status| &status.shooting,
};

/// The list of surface types.
const SURFACE_VALUES: ValuesFile = ValuesFile {
    title: "Surface types",
    path: SURFACE_TYPES_FILE,
    status: |status| &status.surfaces,
};

/// What may be left out of the picture when it looks small.
const VISIBILITY_VALUES: ValuesFile = ValuesFile {
    title: "Visibility values",
    path: VISIBILITY_FILE,
    status: |status| &status.visibility,
};

/// The values of exposure and bloom.
const LIGHTING_VALUES: ValuesFile = ValuesFile {
    title: "Lighting values",
    path: LIGHTING_FILE,
    status: |status| &status.lighting,
};

/// What the panel says of a set of values the server sent, read from
/// `file`; where the file is only when the server is the internal one,
/// which gives `data_status`.
fn server_values<'a>(
    values: &'a dyn fmt::Debug,
    revision: u32,
    data_status: Option<&'a DataStatus>,
    file: &ValuesFile,
) -> ServerValues<'a> {
    ServerValues {
        values,
        revision,
        file: data_status.map(|status| DataFile {
            title: file.title,
            path: file.path,
            status: (file.status)(status),
        }),
    }
}

/// A frame that shows the scene, what moves and the lights that move from
/// `position` along `view`, as they are and without counting what is
/// culled, as detailed as `detail` says and lit by `light`.
pub(crate) fn frame_of<'a>(
    (moving, moving_lights): (&'a [Instance], &'a [Light]),
    position: Vec3,
    view: ViewAngles,
    lines: &'a [Line],
    overlay: Option<DebugOverlay>,
    detail: DetailSettings,
    light: &SceneLight,
) -> Frame<'a> {
    Frame {
        camera: Camera {
            position,
            forward: view.forward(),
            vertical_fov: VERTICAL_FOV,
        },
        sky: light.sky,
        celestial: light.celestial,
        picture: light.picture,
        sky_occlusion: light.sky_occlusion,
        indirect_light: light.indirect_light,
        probe_samples: &[],
        shadows: light.shadows,
        light_shadows: light.light_shadows,
        moving,
        moving_lights,
        lines,
        overlay,
        view: DebugView::Lit,
        detail,
        counts_culling: false,
        freezes_culling: false,
        temporal_aa: Some(light.temporal_aa),
    }
}

/// Size of the drawn image while a flight is replayed, and of the
/// reference images.
pub(crate) fn replay_size() -> SurfaceSize {
    surface_size(REPLAY_RESOLUTION)
}

fn surface_size(size: PhysicalSize<u32>) -> SurfaceSize {
    SurfaceSize {
        width: size.width,
        height: size.height,
    }
}
