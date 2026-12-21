//! A server and its clients over the in-memory transport, on a clock the
//! test advances itself.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use coriolis_core::content::MapSettings;
use coriolis_core::data::{WatchedRecord, parse_record};
use coriolis_core::math::{Aabb, StartPoint, Vec3, ViewAngles};
use coriolis_core::solid::Solid;
use coriolis_net::{
    CharacterSnapshot, ClientConnection, ClientMessage, ClientReport, ConnectionSettings,
    ConnectionState, EventInbox, IntentSender, MemoryNetwork, PeerAddress, PlayerId,
    PlayerSnapshot, RaidEvent, SentIntent, ServerMessage, ServerMoment, Snapshot, TuningAssembly,
    TuningRecord, Version,
};
use coriolis_samples::{SampleScene, TargetTrack};
use coriolis_server::{
    BUILT_IN_LIGHTING, BUILT_IN_MOVEMENT, BUILT_IN_SETTINGS, BUILT_IN_SHOOTING,
    BUILT_IN_SURFACE_TYPES, BUILT_IN_TEST_GROUND, BUILT_IN_VISIBILITY, NoRules, Rules, Scene,
    Server, ServerConfig, ServerSettings, TestGroundRules, sample_scene,
};
use coriolis_sim::character::MovementIntent;
use coriolis_sim::surface::SurfaceTypes;
use coriolis_sim::{
    DEFAULT_STEPS_PER_SECOND, LightingTuning, MovementTuning, ShootingTuning, VisibilityTuning,
};

/// Duration of one simulation step.
pub(crate) const STEP: Duration = Duration::from_nanos(1_000_000_000 / 60);

/// Number of intents repeated in each packet, as a client does.
pub(crate) const INTENT_REPEATS: usize = 2;

/// Yaw that faces +Y, in degrees.
pub(crate) const NORTH: f32 = 0.0;
/// Yaw that faces -X, in degrees.
pub(crate) const WEST: f32 = 90.0;
/// Yaw that faces +X, in degrees.
pub(crate) const EAST: f32 = -90.0;

/// The settings shipped with the engine.
pub(crate) fn shipped_settings() -> ServerSettings {
    parse_record(BUILT_IN_SETTINGS).unwrap()
}

/// The list of surface types shipped with the engine.
pub(crate) fn shipped_surfaces() -> SurfaceTypes {
    parse_record(BUILT_IN_SURFACE_TYPES).unwrap()
}

/// How the clients of the tests connect.
pub(crate) fn connection_settings() -> ConnectionSettings {
    ConnectionSettings {
        connect_timeout: Duration::from_secs(10),
        retry_interval: Duration::from_millis(250),
        silence_timeout: Duration::from_secs(3),
        version: Version::current(),
    }
}

/// An intent that only looks in a direction.
pub(crate) fn facing(yaw_degrees: f32) -> MovementIntent {
    MovementIntent {
        view: ViewAngles::new(yaw_degrees.to_radians(), 0.0),
        ..MovementIntent::default()
    }
}

/// An intent that walks forwards in a direction.
pub(crate) fn walking(yaw_degrees: f32) -> MovementIntent {
    MovementIntent {
        forward: 1.0,
        ..facing(yaw_degrees)
    }
}

/// The test ground as a server simulates it.
pub(crate) fn test_ground() -> Scene {
    sample_scene(SampleScene::TestGround).unwrap().0
}

/// The district as a server simulates it.
pub(crate) fn district() -> Scene {
    sample_scene(SampleScene::District).unwrap().0
}

/// The name of the scenes the tests build by hand.
pub(crate) const HAND_MADE_SCENE: &str = "hand_made";

/// A square platform 4 m wide with a single start point in its middle, and
/// nothing around: whoever walks off it falls out of the scene.
pub(crate) fn lone_platform() -> Scene {
    let platform = Aabb::from_corners(Vec3::new(-2.0, -2.0, -1.0), Vec3::new(2.0, 2.0, 0.0));
    let start = StartPoint {
        position: Vec3::ZERO,
        angles: ViewAngles::new(1.0, 0.0),
    };
    Scene::new(HAND_MADE_SCENE, [Solid::Box(platform)], vec![start], -5.0).unwrap()
}

/// The seed the shots of the tests are scattered with.
const RANDOM_SEED: u64 = 4;

/// The seed the ricochets of the tests are drawn from.
pub(crate) const RAID_SEED: u64 = 0x5EED_0FA4_A1D0;

/// A data file of its own for a test, holding `text`. `kind` tells apart
/// the files of one test.
pub(crate) fn data_file(test: &str, kind: &str, content: &str) -> PathBuf {
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("raid");
    fs::create_dir_all(&directory).unwrap();
    let path = directory.join(format!("{test}.{kind}.ron"));
    fs::write(&path, content).unwrap();
    path
}

/// The rules of the test ground with the shipped values, for a test, with
/// one target for each of `tracks`.
pub(crate) fn test_ground_rules(test: &str, tracks: Vec<TargetTrack>) -> Box<dyn Rules> {
    let path = data_file(test, "test_ground", BUILT_IN_TEST_GROUND);
    let fallback = parse_record(BUILT_IN_TEST_GROUND).unwrap();
    Box::new(TestGroundRules::new(
        WatchedRecord::open(&path, fallback),
        tracks,
    ))
}

/// The paths of the data files a server of the tests follows.
pub(crate) struct DataPaths {
    pub(crate) movement: PathBuf,
    pub(crate) shooting: PathBuf,
    pub(crate) surfaces: PathBuf,
    pub(crate) visibility: PathBuf,
    pub(crate) lighting: PathBuf,
}

/// What a server of the tests is built from, with the paths of its data
/// files. `shooting` is the text of its shooting file.
pub(crate) fn server_config(
    test: &str,
    settings: ServerSettings,
    scene: Scene,
    rules: Box<dyn Rules>,
    shooting: &str,
) -> (ServerConfig, DataPaths) {
    let paths = DataPaths {
        movement: data_file(test, "movement", BUILT_IN_MOVEMENT),
        shooting: data_file(test, "shooting", shooting),
        surfaces: data_file(test, "surface_types", BUILT_IN_SURFACE_TYPES),
        visibility: data_file(test, "visibility", BUILT_IN_VISIBILITY),
        lighting: data_file(test, "lighting", BUILT_IN_LIGHTING),
    };
    let config = ServerConfig {
        settings,
        movement: WatchedRecord::open(&paths.movement, parse_record(BUILT_IN_MOVEMENT).unwrap()),
        shooting: WatchedRecord::open(&paths.shooting, parse_record(BUILT_IN_SHOOTING).unwrap()),
        surfaces: WatchedRecord::open(
            &paths.surfaces,
            parse_record(BUILT_IN_SURFACE_TYPES).unwrap(),
        ),
        visibility: WatchedRecord::open(
            &paths.visibility,
            parse_record(BUILT_IN_VISIBILITY).unwrap(),
        ),
        lighting: WatchedRecord::open(&paths.lighting, parse_record(BUILT_IN_LIGHTING).unwrap()),
        map: MapSettings::default(),
        clock_file: None,
        scene,
        steps_per_second: DEFAULT_STEPS_PER_SECOND,
        rules,
        random_seed: RANDOM_SEED,
        raid_seed: RAID_SEED,
    };
    (config, paths)
}

/// A client as the tests drive it.
pub(crate) struct Player {
    pub(crate) connection: ClientConnection,
    pub(crate) id: PlayerId,
    sender: IntentSender,
    /// The latest snapshot received.
    pub(crate) snapshot: Option<Snapshot>,
    /// The characters that are not players, as last received, and the step
    /// they were told for.
    pub(crate) others: (u32, Vec<CharacterSnapshot>),
    /// The events received, each once and in order.
    pub(crate) events: Vec<RaidEvent>,
    inbox: EventInbox,
    /// Number of packets of events received.
    pub(crate) event_messages: usize,
    /// The latest movement values received, with their revision.
    pub(crate) tuning: Option<(u32, MovementTuning)>,
    /// The latest shooting values received, with their revision.
    pub(crate) shooting: Option<(u32, ShootingTuning)>,
    /// The latest list of surface types received, with its revision.
    pub(crate) surfaces: Option<(u32, SurfaceTypes)>,
    /// The latest values of what may be left out of the picture, with
    /// their revision.
    pub(crate) visibility: Option<(u32, VisibilityTuning)>,
    /// The latest values of exposure and bloom, with their revision.
    pub(crate) lighting: Option<(u32, LightingTuning)>,
    /// Puts back together the values that arrive in several packets.
    assembly: TuningAssembly,
    /// Number of packets of surface types received.
    pub(crate) surface_packets: usize,
    /// Number of times movement values were received.
    pub(crate) tuning_messages: usize,
    /// Whether the client tells the server which values it received.
    pub(crate) acknowledges_tuning: bool,
    /// Number of return-to-start requests made.
    pub(crate) return_requests: u16,
    /// Minutes asked, in all, to move the world's clock by.
    pub(crate) clock_scroll: u16,
    /// The moment the client says it displays the other characters at,
    /// sent with each intent until changed.
    pub(crate) displayed: Option<ServerMoment>,
}

impl Player {
    /// Sends the intent of one step.
    pub(crate) fn send(&mut self, intent: MovementIntent, now: Instant) {
        let message = self.next_message(intent);
        self.connection.send(message, now);
    }

    /// Builds the message of one step without sending it, as when the
    /// packet that carries it is lost.
    pub(crate) fn next_message(&mut self, intent: MovementIntent) -> ClientMessage {
        let revision = |received: Option<u32>| match received {
            Some(revision) if self.acknowledges_tuning => revision,
            _ => 0,
        };
        let report = ClientReport {
            tuning_revisions: [
                revision(self.tuning.as_ref().map(|(revision, _)| *revision)),
                revision(self.shooting.as_ref().map(|(revision, _)| *revision)),
                revision(self.surfaces.as_ref().map(|(revision, _)| *revision)),
                revision(self.visibility.as_ref().map(|(revision, _)| *revision)),
                revision(self.lighting.as_ref().map(|(revision, _)| *revision)),
            ],
            return_requests: self.return_requests,
            clock_scroll: self.clock_scroll,
            events_received: self.inbox.received(),
        };
        let sent = SentIntent {
            intent,
            displayed: self.displayed,
        };
        self.sender.message(sent, INTENT_REPEATS, report)
    }

    /// Says, from now on, that the other characters are displayed
    /// `steps_back` steps before the newest snapshot received; each call
    /// gives the moment for the next intent.
    pub(crate) fn display_behind(&mut self, steps_back: f32) {
        let newest = self.snapshot.as_ref().map_or(0, |snapshot| snapshot.step);
        let whole = steps_back.ceil();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "tests go back a small number of steps, never a negative one"
        )]
        let step = newest.wrapping_sub(whole as u32);
        self.displayed = Some(ServerMoment {
            step,
            part: whole - steps_back,
        });
    }

    /// Loses what the server sent, as when its packets never arrive.
    pub(crate) fn lose_received(&mut self, now: Instant) {
        self.connection.poll(now);
    }

    /// Reads what the server sent.
    pub(crate) fn receive(&mut self, now: Instant) {
        for message in self.connection.poll(now) {
            self.take(message);
        }
    }

    /// Takes one message of the server into account.
    fn take(&mut self, message: ServerMessage) {
        match message {
            ServerMessage::Snapshot(snapshot) => {
                let is_newer = self
                    .snapshot
                    .as_ref()
                    .is_none_or(|latest| snapshot.step > latest.step);
                if is_newer {
                    self.snapshot = Some(snapshot);
                }
            }
            ServerMessage::Tuning(part) => {
                let (record, revision) = (part.record, part.revision);
                match record {
                    TuningRecord::Movement => self.tuning_messages += 1,
                    TuningRecord::Surfaces => self.surface_packets += 1,
                    TuningRecord::Shooting | TuningRecord::Visibility | TuningRecord::Lighting => {}
                }
                let Some(text) = self.assembly.take(part) else {
                    return;
                };
                match record {
                    TuningRecord::Movement => {
                        self.tuning = Some((revision, parse_record(&text).unwrap()));
                    }
                    TuningRecord::Shooting => {
                        self.shooting = Some((revision, parse_record(&text).unwrap()));
                    }
                    TuningRecord::Surfaces => {
                        self.surfaces = Some((revision, parse_record(&text).unwrap()));
                    }
                    TuningRecord::Visibility => {
                        self.visibility = Some((revision, parse_record(&text).unwrap()));
                    }
                    TuningRecord::Lighting => {
                        self.lighting = Some((revision, parse_record(&text).unwrap()));
                    }
                }
            }
            ServerMessage::Characters { step, characters } => {
                if step >= self.others.0 {
                    self.others = (step, characters);
                }
            }
            ServerMessage::Events { oldest, events } => {
                self.event_messages += 1;
                self.events.extend(self.inbox.take(oldest, events));
            }
        }
    }

    /// The players of the latest snapshot.
    pub(crate) fn seen(&self) -> &[PlayerSnapshot] {
        self.snapshot
            .as_ref()
            .map_or(&[], |snapshot| &snapshot.players)
    }

    /// A player as the latest snapshot describes them.
    pub(crate) fn sees(&self, id: PlayerId) -> Option<&PlayerSnapshot> {
        self.seen().iter().find(|player| player.player == id)
    }

    /// The client's own character in the latest snapshot.
    pub(crate) fn own(&self) -> &PlayerSnapshot {
        self.sees(self.id).unwrap()
    }
}

/// A server, the network it listens on and the clock of the test.
pub(crate) struct Raid {
    pub(crate) network: MemoryNetwork,
    pub(crate) server: Server,
    pub(crate) server_address: PeerAddress,
    pub(crate) now: Instant,
    pub(crate) movement_path: PathBuf,
    pub(crate) shooting_path: PathBuf,
    pub(crate) surfaces_path: PathBuf,
    pub(crate) visibility_path: PathBuf,
    pub(crate) lighting_path: PathBuf,
}

impl Raid {
    /// A server on the test ground with the shipped settings. `test` names
    /// its movement file.
    pub(crate) fn new(test: &str) -> Self {
        Self::with(test, shipped_settings(), test_ground())
    }

    /// A server with no rules: it only simulates.
    pub(crate) fn with(test: &str, settings: ServerSettings, scene: Scene) -> Self {
        Self::with_rules(test, settings, scene, Box::new(NoRules), BUILT_IN_SHOOTING)
    }

    /// A server with rules, and with `shooting` as the text of its
    /// shooting file.
    pub(crate) fn with_rules(
        test: &str,
        settings: ServerSettings,
        scene: Scene,
        rules: Box<dyn Rules>,
        shooting: &str,
    ) -> Self {
        let (config, paths) = server_config(test, settings, scene, rules, shooting);
        Self::from_config(config, paths)
    }

    /// A server on the test ground that sets its clock again whenever the
    /// `clock` block of the settings file at `clock_file` is saved
    /// changed, as the sample scenes do.
    pub(crate) fn with_clock_file(test: &str, clock_file: &Path) -> Self {
        let (mut config, paths) = server_config(
            test,
            shipped_settings(),
            test_ground(),
            Box::new(NoRules),
            BUILT_IN_SHOOTING,
        );
        config.clock_file = Some(WatchedRecord::open(
            clock_file,
            parse_record(BUILT_IN_SETTINGS).unwrap(),
        ));
        Self::from_config(config, paths)
    }

    /// A server built from `config`, whose data files are at `paths`.
    fn from_config(config: ServerConfig, paths: DataPaths) -> Self {
        let network = MemoryNetwork::new();
        let transport = network.endpoint();
        let server_address = transport.address();
        let server = Server::new(Box::new(transport), config).unwrap();
        Self {
            network,
            server,
            server_address,
            now: Instant::now(),
            movement_path: paths.movement,
            shooting_path: paths.shooting,
            surfaces_path: paths.surfaces,
            visibility_path: paths.visibility,
            lighting_path: paths.lighting,
        }
    }

    /// A connection that has not started talking to the server yet.
    pub(crate) fn connection(&self, settings: ConnectionSettings) -> ClientConnection {
        ClientConnection::connect(
            Box::new(self.network.endpoint()),
            self.server_address,
            settings,
            self.now,
        )
        .unwrap()
    }

    /// Runs steps until `connection` is admitted or refused. Returns what
    /// the server sent it meanwhile.
    pub(crate) fn settle(&mut self, connection: &mut ClientConnection) -> Vec<ServerMessage> {
        let mut messages = Vec::new();
        for _ in 0..10 {
            messages.extend(connection.poll(self.now));
            self.now += STEP;
            self.server.step(self.now);
            messages.extend(connection.poll(self.now));
            if *connection.state() != ConnectionState::Connecting {
                return messages;
            }
        }
        panic!("the connection is still {}", connection.state());
    }

    /// Wraps an admitted connection into a player, who takes into account
    /// what the server already sent.
    pub(crate) fn player(connection: ClientConnection, received: Vec<ServerMessage>) -> Player {
        let ConnectionState::Connected { player, .. } = *connection.state() else {
            panic!("the client should be connected, not {}", connection.state());
        };
        let mut player = Player {
            connection,
            id: player,
            sender: IntentSender::new(),
            snapshot: None,
            others: (0, Vec::new()),
            events: Vec::new(),
            inbox: EventInbox::new(),
            event_messages: 0,
            tuning: None,
            shooting: None,
            surfaces: None,
            visibility: None,
            lighting: None,
            assembly: TuningAssembly::new(),
            surface_packets: 0,
            tuning_messages: 0,
            acknowledges_tuning: true,
            return_requests: 0,
            clock_scroll: 0,
            displayed: None,
        };
        for message in received {
            player.take(message);
        }
        player
    }

    /// A new player, admitted, who has received a first snapshot.
    pub(crate) fn join(&mut self) -> Player {
        let mut connection = self.connection(connection_settings());
        let received = self.settle(&mut connection);
        let mut player = Self::player(connection, received);
        self.step(&mut [(&mut player, facing(NORTH))]);
        player
    }

    /// Runs one step: every player sends its intent, the server steps, and
    /// every player reads the outcome.
    pub(crate) fn step(&mut self, players: &mut [(&mut Player, MovementIntent)]) {
        for (player, intent) in players.iter_mut() {
            player.send(*intent, self.now);
        }
        self.advance(players);
    }

    /// The second half of [`Raid::step`], for tests that send by hand.
    pub(crate) fn advance(&mut self, players: &mut [(&mut Player, MovementIntent)]) {
        self.now += STEP;
        self.server.step(self.now);
        for (player, _) in players.iter_mut() {
            player.receive(self.now);
        }
    }

    /// Runs steps with the same intents for a duration.
    pub(crate) fn run(&mut self, players: &mut [(&mut Player, MovementIntent)], seconds: f32) {
        let mut elapsed = 0.0;
        while elapsed < seconds {
            self.step(players);
            elapsed += STEP.as_secs_f32();
        }
    }
}
