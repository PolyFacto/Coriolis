//! Cost of one simulation step of a server with sixteen players on the test
//! ground: reading what they sent, advancing their characters against the
//! scenery and against each other, and sending everyone the outcome.
//!
//! The clients are real connections over the in-memory transport. What they
//! do between two steps is not measured.

#![expect(
    clippy::unwrap_used,
    reason = "a benchmark that cannot be prepared should fail"
)]

use std::f32::consts::PI;
use std::path::Path;
use std::time::{Duration, Instant};

use coriolis_core::data::{WatchedRecord, parse_record};
use coriolis_core::math::ViewAngles;
use coriolis_net::{
    ClientConnection, ConnectionSettings, ConnectionState, IntentSender, MAX_PLAYERS,
    MemoryNetwork, Version,
};
use coriolis_samples::TestGround;
use coriolis_server::{
    BUILT_IN_MOVEMENT, BUILT_IN_SETTINGS, MOVEMENT_FILE, Scene, Server, ServerConfig,
};
use coriolis_sim::DEFAULT_STEPS_PER_SECOND;
use coriolis_sim::character::MovementIntent;
use criterion::{Criterion, criterion_group, criterion_main};

/// Number of steps run before measuring, enough for every client to be
/// admitted and to have the movement values.
const WARM_UP_STEPS: usize = 30;

/// Number of intents repeated in each packet, as a client does.
const INTENT_REPEATS: usize = 2;

/// Revision of the movement values of a server that never reloaded them,
/// which every client says it received.
const FIRST_TUNING_REVISION: u32 = 1;

/// How far apart the directions two neighbouring players walk in are, in
/// radians. Spreading them makes the players walk into walls, into the
/// crates and into each other, as a busy raid would.
const HEADING_SPREAD: f32 = 2.4;

/// Number of steps after which every player turns back, so that the crowd
/// keeps moving instead of ending up pressed against the walls.
const STEPS_BETWEEN_TURNS: usize = 240;

/// A server with every place taken, and the clients that take them.
struct Raid {
    server: Server,
    clients: Vec<(ClientConnection, IntentSender)>,
    now: Instant,
    step: Duration,
    steps_run: usize,
}

impl Raid {
    fn new() -> Self {
        let network = MemoryNetwork::new();
        let transport = network.endpoint();
        let server_address = transport.address();
        let ground = TestGround::generate();
        let movement_file = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(MOVEMENT_FILE);
        let server = Server::new(
            Box::new(transport),
            ServerConfig {
                settings: parse_record(BUILT_IN_SETTINGS).unwrap(),
                movement: WatchedRecord::open(
                    movement_file,
                    parse_record(BUILT_IN_MOVEMENT).unwrap(),
                ),
                scene: Scene::new(ground.solids(), ground.start_points(), ground.fall_limit())
                    .unwrap(),
                steps_per_second: DEFAULT_STEPS_PER_SECOND,
            },
        )
        .unwrap();
        let now = Instant::now();
        let settings = ConnectionSettings {
            connect_timeout: Duration::from_secs(10),
            retry_interval: Duration::from_millis(250),
            silence_timeout: Duration::from_secs(3),
            version: Version::current(),
        };
        let clients = (0..MAX_PLAYERS)
            .map(|_| {
                let connection = ClientConnection::connect(
                    Box::new(network.endpoint()),
                    server_address,
                    settings.clone(),
                    now,
                )
                .unwrap();
                (connection, IntentSender::new())
            })
            .collect();
        let mut raid = Self {
            step: server.step_duration(),
            server,
            clients,
            now,
            steps_run: 0,
        };
        for _ in 0..WARM_UP_STEPS {
            raid.step();
        }
        assert_eq!(raid.server.player_count(), MAX_PLAYERS);
        for (connection, _) in &raid.clients {
            assert!(matches!(
                connection.state(),
                ConnectionState::Connected { .. }
            ));
        }
        raid
    }

    /// Runs one step and returns the time the server spent on it.
    fn step(&mut self) -> Duration {
        let is_turned_back = (self.steps_run / STEPS_BETWEEN_TURNS) % 2 == 1;
        let mut heading = if is_turned_back { PI } else { 0.0 };
        for (connection, sender) in &mut self.clients {
            // A client that is not admitted yet has to read the answers of
            // the server to become so.
            connection.poll(self.now);
            heading += HEADING_SPREAD;
            let intent = MovementIntent {
                forward: 1.0,
                view: ViewAngles::new(heading, 0.0),
                ..MovementIntent::default()
            };
            let message = sender.message(intent, INTENT_REPEATS, FIRST_TUNING_REVISION, 0);
            connection.send(message, self.now);
        }
        self.now += self.step;
        self.steps_run += 1;
        let started = Instant::now();
        self.server.step(self.now);
        let spent = started.elapsed();
        for (connection, _) in &mut self.clients {
            connection.poll(self.now);
        }
        spent
    }
}

fn server_step(criterion: &mut Criterion) {
    let mut raid = Raid::new();
    let mut group = criterion.benchmark_group("server step");
    group.bench_function("sixteen players walking around the room", |bencher| {
        bencher.iter_custom(|iterations| (0..iterations).map(|_| raid.step()).sum());
    });
    group.finish();
}

criterion_group!(benches, server_step);
criterion_main!(benches);
