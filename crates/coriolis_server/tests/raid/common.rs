//! A server and its clients over the in-memory transport, on a clock the
//! test advances itself.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use coriolis_core::data::{WatchedRecord, parse_record};
use coriolis_core::math::{Aabb, StartPoint, Vec3, ViewAngles};
use coriolis_core::solid::Solid;
use coriolis_net::{
    ClientConnection, ClientMessage, ConnectionSettings, ConnectionState, IntentSender,
    MemoryNetwork, PeerAddress, PlayerId, PlayerSnapshot, ServerMessage, Snapshot, Version,
};
use coriolis_samples::TestGround;
use coriolis_server::{
    BUILT_IN_MOVEMENT, BUILT_IN_SETTINGS, Scene, Server, ServerConfig, ServerSettings,
};
use coriolis_sim::character::MovementIntent;
use coriolis_sim::{DEFAULT_STEPS_PER_SECOND, MovementTuning};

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
    let ground = TestGround::generate();
    Scene::new(ground.solids(), ground.start_points(), ground.fall_limit()).unwrap()
}

/// A square platform 4 m wide with a single start point in its middle, and
/// nothing around: whoever walks off it falls out of the scene.
pub(crate) fn lone_platform() -> Scene {
    let platform = Aabb::from_corners(Vec3::new(-2.0, -2.0, -1.0), Vec3::new(2.0, 2.0, 0.0));
    let start = StartPoint {
        position: Vec3::ZERO,
        angles: ViewAngles::new(1.0, 0.0),
    };
    Scene::new([Solid::Box(platform)], vec![start], -5.0).unwrap()
}

/// A movement file of its own for a test, holding the shipped values.
pub(crate) fn movement_file(test: &str) -> PathBuf {
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("raid");
    fs::create_dir_all(&directory).unwrap();
    let path = directory.join(format!("{test}.ron"));
    fs::write(&path, BUILT_IN_MOVEMENT).unwrap();
    path
}

/// A client as the tests drive it.
pub(crate) struct Player {
    pub(crate) connection: ClientConnection,
    pub(crate) id: PlayerId,
    sender: IntentSender,
    /// The latest snapshot received.
    pub(crate) snapshot: Option<Snapshot>,
    /// The latest movement values received, with their revision.
    pub(crate) tuning: Option<(u32, MovementTuning)>,
    /// Number of times movement values were received.
    pub(crate) tuning_messages: usize,
    /// Whether the client tells the server which values it received.
    pub(crate) acknowledges_tuning: bool,
    /// Number of return-to-start requests made.
    pub(crate) return_requests: u16,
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
        let revision = match &self.tuning {
            Some((revision, _)) if self.acknowledges_tuning => *revision,
            _ => 0,
        };
        self.sender
            .message(intent, INTENT_REPEATS, revision, self.return_requests)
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
            ServerMessage::Tuning { revision, text } => {
                self.tuning_messages += 1;
                self.tuning = Some((revision, parse_record(&text).unwrap()));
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
}

impl Raid {
    /// A server on the test ground with the shipped settings. `test` names
    /// its movement file.
    pub(crate) fn new(test: &str) -> Self {
        Self::with(test, shipped_settings(), test_ground())
    }

    pub(crate) fn with(test: &str, settings: ServerSettings, scene: Scene) -> Self {
        let network = MemoryNetwork::new();
        let transport = network.endpoint();
        let server_address = transport.address();
        let movement_path = movement_file(test);
        let fallback = parse_record(BUILT_IN_MOVEMENT).unwrap();
        let server = Server::new(
            Box::new(transport),
            ServerConfig {
                settings,
                movement: WatchedRecord::open(&movement_path, fallback),
                scene,
                steps_per_second: DEFAULT_STEPS_PER_SECOND,
            },
        )
        .unwrap();
        Self {
            network,
            server,
            server_address,
            now: Instant::now(),
            movement_path,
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
            tuning: None,
            tuning_messages: 0,
            acknowledges_tuning: true,
            return_requests: 0,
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
