//! The client's window, its event handling and its frame loop.

use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use coriolis_core::content::{ContentFolders, scenery_fingerprint};
use coriolis_core::data::{DataError, WatchedRecord, watch_with_built_in};
use coriolis_core::math::{Vec3, ViewAngles, WORLD_UP};
use coriolis_core::mesh::MeshTooLarge;
use coriolis_geometry::GeometryError;
use coriolis_net::{LinkStats, PeerAddress, RandomnessError, Transport, UdpTransport};
use coriolis_physics::PhysicsError;
use coriolis_render::{
    Camera, DebugOverlay, DebugView, Frame, Instance, Line, Pacing, RenderError, Renderer,
    SurfaceSize, TextureHandle,
};
use coriolis_samples::SampleScene;
use coriolis_server::{
    BUILT_IN_SURFACE_TYPES, BuiltInDataError, MOVEMENT_FILE, SHOOTING_FILE, SURFACE_TYPES_FILE,
    Scenery, TestGroundNotice, TestGroundStatus,
};
use coriolis_sim::character::MovementIntent;
use coriolis_sim::collision::Capsule;
use coriolis_sim::surface::SurfaceTypes;
use coriolis_sim::{FrameAdvance, MovementTuning};
use thiserror::Error;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

use crate::arguments::ServerChoice;
use crate::content::{SceneContent, SceneryComparison, surface_instances};
use crate::debug_draw::{ViewPyramid, capsule_lines, view_pyramid_lines};
use crate::debug_panel::{
    self, ConnectionInfo, DataFile, DrawnFigures, FrameStats, NetcodeInfo, PanelInfo, ServerValues,
    ShootingInfo, SurfaceInfo,
};
use crate::flight::{Flight, FlightRecorder, FlightSample, Replay, ReplayStep};
use crate::free_camera::FreeCamera;
use crate::game::Game;
use crate::hud::{self, Hud};
use crate::input::InputState;
use crate::internal_server::{DataStatus, InternalServer, InternalServerError};
use crate::look::{LeftPress, LookControl};
use crate::notice;
use crate::predicted::Predicted;
use crate::report::{self, Figures, Setting};
use crate::scene::{self, DrawnPlayer, LIGHTING, PlayerMeshes};
use crate::settings::{BUILT_IN_SETTINGS, ClientSettings, SETTINGS_FILE};

/// Title of the client window.
const WINDOW_TITLE: &str = "Coriolis";

/// Size of the window when it opens, in desktop units.
const INITIAL_WINDOW_SIZE: LogicalSize<f64> = LogicalSize::new(1280.0, 720.0);

/// Size of the drawn image while a flight is replayed, in pixels: the same
/// on every screen, so that reports compare.
const REPLAY_RESOLUTION: PhysicalSize<u32> = PhysicalSize::new(1920, 1080);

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

/// Colour of the cross left where a round ended on the scenery: white.
const SCENERY_MARK_COLOR: Vec3 = Vec3::ONE;

/// Colour of the cross left where a round hit a character, a bright red.
const HIT_MARK_COLOR: Vec3 = Vec3::new(1.0, 0.1, 0.1);

/// Colour of what the server judged of the user's own rounds: their path
/// and the characters they hit where it judged them.
const SERVER_VIEW_COLOR: Vec3 = Vec3::new(0.2, 0.8, 1.0);

/// How far from the eye the surface aimed at is looked for, in metres:
/// beyond the far end of the firing lane.
const SURFACE_PROBE_REACH: f32 = 1000.0;

/// Seed of the randomness of the bad-connection simulator. It is fixed:
/// the simulator is a development tool and need not surprise anyone.
const SIMULATOR_SEED: u64 = 0x00C0_210F_15ED;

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
            ServerChoice::Internal(scene) => {
                let link = InternalServer::start(scene)?;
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
    },
}

/// A flight being replayed and the file it was read from.
struct ReplayRun {
    path: PathBuf,
    replay: Replay,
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

/// Everything that lives while the window is open.
struct Session {
    renderer: Renderer,
    overlay_input: egui_winit::State,
    /// What draws the other players, placed anew each frame. The scene
    /// itself is in the renderer.
    moving: Vec<Instance>,
    /// What the scene is drawn as, chosen in the debug panel.
    debug_view: DebugView,
    /// Whether the debug panel was open in the latest frame: the renderer
    /// only counts what it culls while somebody reads the figures.
    panel_is_open: bool,
    /// What drawing the latest frame took, while the panel is open.
    figures: Option<DrawnFigures>,
    /// The scene the server simulates, once it named it and it is loaded.
    scene: Option<SampleScene>,
    /// What draws the scene besides what its map places.
    scene_instances: Vec<Instance>,
    /// What the map of the scene places, once the scene is loaded. A
    /// replayed flight has none: it measures the generated scene alone.
    content: Option<SceneContent>,
    /// The list of surface types, as last read with the content.
    surface_types: SurfaceTypes,
    /// The view the scene the renderer holds is tinted for: only the
    /// view of surface types changes what the scene is given as.
    scene_tinted_for: DebugView,
    /// Whether the server collides against what this client collides
    /// against.
    scenery_comparison: SceneryComparison,
    /// The prototype grid, which the scene wears.
    grid: TextureHandle,
    /// A plain white texture, for imported models that have none.
    white: TextureHandle,
    player_meshes: PlayerMeshes,
    /// The flight to replay, when the client was started for that.
    replay: Option<ReplayRun>,
    /// The flight being recorded, between two presses of its key.
    recorder: Option<FlightRecorder>,
    /// What became of the latest recording.
    flight_note: Option<String>,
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
    fn new(event_loop: &ActiveEventLoop, purpose: Purpose) -> Result<Self, ClientError> {
        // A flight is replayed alone, on the scene it was recorded on.
        let (server, replay) = match purpose {
            Purpose::Play(server) => (server, None),
            Purpose::Replay { path, flight } => (
                ServerChoice::Internal(Some(flight.scene())),
                Some(ReplayRun {
                    path,
                    replay: Replay::new(flight),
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
        let grid = scene::upload_grid(&mut renderer)?;
        let white = scene::upload_white(&mut renderer)?;
        let player_meshes = scene::upload_players(&mut renderer, grid)?;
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
            SIMULATOR_SEED,
            Instant::now(),
        )?;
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
            renderer,
            overlay_input,
            moving: Vec::new(),
            debug_view: DebugView::default(),
            panel_is_open: false,
            figures: None,
            scene: None,
            scene_instances: Vec::new(),
            content: None,
            surface_types: coriolis_server::read_data_file(
                SURFACE_TYPES_FILE,
                BUILT_IN_SURFACE_TYPES,
            )?,
            scene_tinted_for: DebugView::Normal,
            scenery_comparison: SceneryComparison::default(),
            grid,
            white,
            player_meshes,
            replay,
            recorder: None,
            flight_note: None,
            settings,
            camera: FreeCamera::new(waiting_eye, game.view()),
            camera_view: game.view(),
            game,
            server_name: link.name,
            internal_server: link.internal,
            waiting_eye,
            camera_position: waiting_eye,
            frozen_view: None,
            view_mode: ViewMode::Character,
            input: InputState::default(),
            look: LookControl::default(),
            is_looking: false,
            shows_ghosts: false,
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
            WindowEvent::Resized(size) => self.renderer.resize(surface_size(*size)),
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
                            KeyCode::F2 => self.game.request_return_to_start(),
                            KeyCode::F3 => self.toggle_simulator(),
                            KeyCode::F4 => self.shows_ghosts = !self.shows_ghosts,
                            KeyCode::F5 => self.toggle_flight_recording(),
                            KeyCode::F6 => self.toggle_frozen_culling(),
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
        self.flight_note = match self.scene {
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

    /// Loads the scene once the server named it, then gives the renderer
    /// whatever was read of its content since the last frame.
    fn follow_scene(&mut self) -> Result<(), ClientError> {
        self.load_scene_once_named()?;
        let shows_surfaces = self.drawn_view() == DebugView::Surfaces;
        let showed_surfaces = self.scene_tinted_for == DebugView::Surfaces;
        if let Some(content) = &mut self.content {
            content.set_reimports(self.settings.value().content.auto_reimport);
            let scenery = content.apply_updates(
                &mut self.renderer,
                &self.scene_instances,
                &mut self.surface_types,
                showed_surfaces,
            )?;
            if let Some(scenery) = scenery {
                self.scenery_comparison.set_local(scenery.fingerprint);
                if let Some(server) = &self.internal_server {
                    server.place_models(Scenery {
                        placed: scenery.placed,
                        surfaces: scenery.surfaces,
                    });
                }
                self.game.set_scenery(Box::new(scenery.world));
            }
        }
        if self.scene.is_some() && shows_surfaces != showed_surfaces {
            let surface_view = shows_surfaces.then_some(&self.surface_types);
            let instances = match &self.content {
                Some(content) => content.instances(&self.scene_instances, surface_view),
                None => surface_instances(&self.scene_instances, self.white, surface_view),
            };
            self.renderer.set_scene(&instances)?;
            self.scene_tinted_for = self.drawn_view();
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

    /// Loads the scene the server simulates, once the server named it:
    /// what draws it, and what the character collides with in it.
    fn load_scene_once_named(&mut self) -> Result<(), ClientError> {
        if self.scene.is_some() {
            return Ok(());
        }
        let Some(name) = self.game.scene_name() else {
            return Ok(());
        };
        let scene = SampleScene::from_name(name)
            .ok_or_else(|| ClientError::UnknownScene(name.to_owned()))?;
        // The map of a scene is the folder of its name.
        let map = name.to_owned();
        let loaded = scene::load(&mut self.renderer, scene, self.grid)?;
        tracing::info!("{scene} loaded: {} objects to draw", loaded.instances.len());
        self.scene_instances = loaded.instances;
        if self.replay.is_none() {
            let content = SceneContent::start(
                ContentFolders::beside_program(),
                &map,
                self.white,
                self.settings.value().content.auto_reimport,
                loaded.scenery.clone(),
                coriolis_server::watch_data_file(SURFACE_TYPES_FILE, BUILT_IN_SURFACE_TYPES)?,
            )
            .map_err(ClientError::ContentThread)?;
            self.content = Some(content);
        } else {
            // A replayed flight places nothing, and neither does the
            // server it runs on.
            self.scenery_comparison.set_local(scenery_fingerprint(&[]));
        }
        self.game.set_scenery(Box::new(loaded.scenery));
        self.waiting_eye = loaded.first_start + WORLD_UP * WAITING_EYE_HEIGHT;
        self.camera_position = self.waiting_eye;
        self.camera = FreeCamera::new(self.waiting_eye, self.game.view());
        self.scene = Some(scene);
        Ok(())
    }

    /// Switches the bad-connection simulator on, with the values of the
    /// settings file, or off.
    fn toggle_simulator(&mut self) {
        let conditions = match self.game.simulator() {
            Some(_) => None,
            None => Some(self.settings.value().simulator.conditions()),
        };
        self.game.set_simulator(conditions);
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
        if self.settings.poll() && self.game.simulator().is_some() {
            let conditions = self.settings.value().simulator.conditions();
            self.game.set_simulator(Some(conditions));
        }
        let settings = self.settings.value();
        let step = self.game.step_duration();
        let (input, camera, view_mode) = (&mut self.input, &mut self.camera, self.view_mode);
        self.game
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

    /// Lists what draws the other characters: their hit zones, once the
    /// server said where these are.
    fn list_other_characters(&mut self, now: Instant) {
        self.moving.clear();
        let zones = self
            .game
            .shooting()
            .map(|shooting| &shooting.values.tuning().hit_zones);
        for (_, other) in self.game.others_drawn(self.settings.value(), now) {
            self.player_meshes.draw(
                &DrawnPlayer {
                    volumes: scene::body_volumes(
                        other.collision,
                        other.bottom,
                        other.body_height,
                        zones,
                    ),
                    radius: other.collision.radius,
                    eye: other.eye,
                    view: other.view,
                },
                &mut self.moving,
            );
        }
    }

    /// The lines that show what the server judged of the user's own rounds:
    /// the path it flew each along, and each character hit where it was
    /// judged to be.
    fn server_view_lines(&self, tuning: &MovementTuning) -> Vec<Line> {
        let shots = self.game.shots();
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
    /// where each round ended lately.
    fn shot_lines(&self) -> Vec<Line> {
        let settings = &self.settings.value().shooting;
        let shots = self.game.shots();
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
            let color = if mark.is_hit {
                HIT_MARK_COLOR
            } else {
                SCENERY_MARK_COLOR
            };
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
        let settings = &self.settings.value().shooting;
        let shots = self.game.shots();
        let own = self.game.admission().map(|(player, _)| player.into());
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
        let (status, shooting) = self.game.own_status().zip(self.game.shooting())?;
        let weapon = self.game.own()?.weapon();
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
        let Some(tuning) = self.game.tuning() else {
            return lines;
        };
        let own = self.game.own().zip(drawn_bottom);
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
            for (_, received) in self.game.others_confirmed() {
                lines.extend(capsule_lines(
                    received.capsule(&tuning.values),
                    received.position,
                    RECEIVED_GHOST_COLOR,
                ));
            }
        }
        lines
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
        let (tuning, shooting) = (self.game.tuning(), self.game.shooting());
        PanelInfo {
            steps_per_second: self.game.steps_per_second().get(),
            camera_position,
            resolution: (size.width, size.height),
            scene: self.scene,
            figures: self.figures,
            flight: self.flight_status(),
            view_mode: self.view_mode,
            connection: ConnectionInfo {
                server: &self.server_name,
                state: self.game.state().to_string(),
                player: self.game.admission().map(|(player, _)| player),
                player_count: self.game.player_count(),
                link,
                server_stats: self.game.server_stats(),
            },
            netcode: NetcodeInfo {
                simulator: self.game.simulator(),
                stats: self.game.netcode_stats(now),
                shows_ghosts: self.shows_ghosts,
            },
            character: self.game.own().map(Predicted::state),
            shooting: self
                .game
                .own_status()
                .zip(self.weapon_text())
                .map(|(status, weapon)| ShootingInfo {
                    weapon,
                    projectiles: status.projectiles,
                    last_hit: self.game.shots().own_hit(),
                    compensation: self.game.shots().compensation(),
                    tally: self.game.shots().tally(),
                }),
            movement: tuning.map(|tuning| ServerValues {
                values: &tuning.values,
                revision: tuning.revision,
                file: data_status.map(|status| DataFile {
                    title: "Movement values",
                    path: MOVEMENT_FILE,
                    status: &status.movement,
                }),
            }),
            shooting_values: shooting.map(|shooting| ServerValues {
                values: shooting.values.tuning(),
                revision: shooting.revision,
                file: data_status.map(|status| DataFile {
                    title: "Shooting values",
                    path: SHOOTING_FILE,
                    status: &status.shooting,
                }),
            }),
            content: self.content.as_ref().map(SceneContent::status),
            surface: SurfaceInfo {
                aimed: self
                    .game
                    .aimed_surface(
                        camera_position,
                        self.camera_view.forward(),
                        SURFACE_PROBE_REACH,
                    )
                    .map(|surface| self.surface_types.get(surface).name.as_str()),
                reach: SURFACE_PROBE_REACH,
                matches_server: self.scenery_comparison.matches(self.game.server_scenery()),
            },
            settings_file: DataFile {
                title: "Client settings",
                path: SETTINGS_FILE,
                status: self.settings.status(),
            },
        }
    }

    /// Draws one view of the flight being replayed: the scene alone, so
    /// that nothing but the renderer is measured, and counted by the
    /// graphics card, so that the report says what was culled.
    fn draw_replayed(&mut self, view: FlightSample) -> Result<(), ClientError> {
        self.camera_position = view.position;
        let drawn_as = self.drawn_view();
        let figures = self.renderer.draw(Frame {
            view: drawn_as,
            counts_culling: true,
            ..frame_of(&self.moving, view.position, view.view, &[], None)
        })?;
        let memory = self.renderer.memory_in_use()?;
        if let Some(run) = &mut self.replay {
            run.replay.note_drawn(figures, memory);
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
            renderer: self.renderer.description(),
            device: self.renderer.device_info().clone(),
            resolution: surface_size(self.window.inner_size()),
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
        self.list_other_characters(now);

        // A replay starts once there is a scene to fly through.
        if self.scene.is_some()
            && let Some(run) = &mut self.replay
        {
            return match run.replay.advance(frame_time) {
                ReplayStep::Draw(view) => self.draw_replayed(view).map(|()| Flow::Continue),
                ReplayStep::Finished => self.write_report().map(|()| Flow::Quit),
            };
        }

        let link = self.game.link_stats(now);
        let drawn = self
            .game
            .own_drawn(advance.interpolation, self.settings.value(), now);
        let (camera_position, view) = match self.view_mode {
            ViewMode::Character => (
                drawn.map_or(self.waiting_eye, |drawn| drawn.eye),
                self.game.view(),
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
        let mut lines = self.debug_lines(drawn.map(|drawn| drawn.bottom));
        if let Some(frozen_view) = &self.frozen_view {
            lines.extend(view_pyramid_lines(
                frozen_view,
                FROZEN_VIEW_LENGTH,
                FROZEN_VIEW_COLOR,
            ));
        }
        self.camera_position = camera_position;
        self.camera_view = view;
        let hud = (self.view_mode == ViewMode::Character && drawn.is_some()).then(|| self.hud(now));

        let content_differs = self
            .scenery_comparison
            .shows_mention(self.game.server_scenery(), now);
        let data_status = self
            .internal_server
            .as_ref()
            .map(InternalServer::data_status);
        let overlay_events = self.overlay_input.take_egui_input(&self.window);
        let info = self.panel_info(camera_position, link, data_status.as_ref(), now);
        let connection_notice =
            notice::notice(self.game.state(), &self.server_name, drawn.is_some());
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
            hud::show_mentions(ui, self.frozen_view.is_some(), content_differs);
        });
        self.overlay_input
            .handle_platform_output(&self.window, overlay_output.platform_output);

        let overlay = DebugOverlay {
            primitives: overlay_context
                .tessellate(overlay_output.shapes, overlay_output.pixels_per_point),
            textures_delta: overlay_output.textures_delta,
            pixels_per_point: overlay_output.pixels_per_point,
        };
        let frame = self.renderer.draw(Frame {
            view: debug_view,
            // The figures shown are those the panel asked for a frame ago.
            counts_culling: self.panel_is_open,
            freezes_culling: self.frozen_view.is_some(),
            ..frame_of(&self.moving, camera_position, view, &lines, Some(overlay))
        })?;
        self.figures = if panel_is_open {
            Some(DrawnFigures {
                frame,
                memory_in_use: self.renderer.memory_in_use()?,
                memory_budget: self.renderer.memory_budget(),
            })
        } else {
            None
        };
        self.debug_view = debug_view;
        self.panel_is_open = panel_is_open;
        Ok(Flow::Continue)
    }
}

/// A frame that shows the scene and `moving` from `position` along `view`,
/// as they are and without counting what is culled.
fn frame_of<'a>(
    moving: &'a [Instance],
    position: Vec3,
    view: ViewAngles,
    lines: &'a [Line],
    overlay: Option<DebugOverlay>,
) -> Frame<'a> {
    Frame {
        camera: Camera {
            position,
            forward: view.forward(),
            vertical_fov: VERTICAL_FOV,
        },
        lighting: LIGHTING,
        moving,
        lines,
        overlay,
        view: DebugView::Normal,
        counts_culling: false,
        freezes_culling: false,
    }
}

fn surface_size(size: PhysicalSize<u32>) -> SurfaceSize {
    SurfaceSize {
        width: size.width,
        height: size.height,
    }
}
