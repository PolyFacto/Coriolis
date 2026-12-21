//! Cost of one simulation step of a server with sixteen players: reading
//! what they sent, advancing their characters against the scenery and
//! against each other, their weapons and the rounds in flight, and sending
//! everyone the outcome. On the test ground, once with nobody firing, once
//! with everybody firing on automatic while walking around, and once with
//! everybody firing on automatic into the test panels, whose rounds go
//! through matter; then on the district, whose scenery is thousands of
//! collision boxes, with nobody firing. Every client says it displays the
//! others a few steps in the past, so every round is judged back in time.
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

use coriolis_core::content::MapSettings;
use coriolis_core::data::{WatchedRecord, parse_record};
use coriolis_core::math::{StartPoint, Vec3, ViewAngles};
use coriolis_net::{
    ClientConnection, ClientReport, ConnectionSettings, ConnectionState, EventInbox, IntentSender,
    MAX_PLAYERS, MemoryNetwork, RaidEvent, SentIntent, ServerMessage, ServerMoment, TuningRecord,
    Version,
};
use coriolis_samples::{SampleScene, TestGround};
use coriolis_server::{
    BUILT_IN_LIGHTING, BUILT_IN_MOVEMENT, BUILT_IN_SETTINGS, BUILT_IN_SHOOTING,
    BUILT_IN_SURFACE_TYPES, BUILT_IN_VISIBILITY, LIGHTING_FILE, MOVEMENT_FILE, NoRules,
    SHOOTING_FILE, SURFACE_TYPES_FILE, Scene, Server, ServerConfig, VISIBILITY_FILE, sample_scene,
};
use coriolis_sim::DEFAULT_STEPS_PER_SECOND;
use coriolis_sim::character::MovementIntent;
use criterion::{Criterion, criterion_group, criterion_main};

/// Number of steps run before measuring, enough for every client to be
/// admitted and to have the tuning values.
const WARM_UP_STEPS: usize = 30;

/// The steps of the warm-up in which the players who fire press the key
/// that changes the fire mode: twice, from single shots to automatic.
const FIRE_MODE_STEPS: [usize; 2] = [20, 22];

/// The seed the shots are scattered with.
const RANDOM_SEED: u64 = 4;

/// The seed the draws of the raid come from.
const RAID_SEED: u64 = 6;

/// How far in front of the test panels the players who fire into them
/// stand, in metres, and how far behind the first row the second one is:
/// sixteen players do not fit side by side in front of the panels.
const PANEL_FIRING_DISTANCE: f32 = 10.0;
const FIRING_ROW_GAP: f32 = 1.5;

/// Number of intents repeated in each packet, as a client does.
const INTENT_REPEATS: usize = 2;

/// Number of steps before the newest snapshot it received at which a client
/// says it displays the other characters: a display delay of 50 ms and a
/// little more.
const DISPLAY_LAG_STEPS: u32 = 4;

/// A client: its connection, what numbers its intents, what receives its
/// events, and the step of the newest snapshot it received.
type Client = (ClientConnection, IntentSender, EventInbox, Option<u32>);

/// Revision of the tuning values of a server that never reloaded them,
/// which every client says it received.
const FIRST_TUNING_REVISION: u32 = 1;

/// How far apart the directions two neighbouring players walk in are, in
/// radians. Spreading them makes the players walk into walls, into the
/// crates and into each other, as a busy raid would.
const HEADING_SPREAD: f32 = 2.4;

/// Number of steps after which every player turns back, so that the crowd
/// keeps moving instead of ending up pressed against the walls.
const STEPS_BETWEEN_TURNS: usize = 240;

/// What the players of a raid do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Play {
    /// They walk around.
    Walking,
    /// They walk around holding the trigger, on automatic.
    Firing,
    /// They stand where they start and hold the trigger, on automatic,
    /// looking straight ahead.
    FiringAhead,
}

/// The test ground with its players starting in two rows in front of the
/// test panels, each facing one.
fn panel_range() -> Scene {
    let ground = TestGround::generate();
    let starts: Vec<StartPoint> = ground
        .panels()
        .iter()
        .take(MAX_PLAYERS)
        .enumerate()
        .map(|(index, panel)| {
            let behind = if index % 2 == 0 { 0.0 } else { FIRING_ROW_GAP };
            StartPoint {
                position: Vec3::new(
                    panel.face.x,
                    panel.face.y - PANEL_FIRING_DISTANCE - behind,
                    0.0,
                ),
                angles: ViewAngles::default(),
            }
        })
        .collect();
    assert_eq!(starts.len(), MAX_PLAYERS);
    Scene::new(
        SampleScene::TestGround.name(),
        ground.solids(),
        starts,
        ground.fall_limit(),
    )
    .unwrap()
}

/// A server with every place taken, and the clients that take them.
struct Raid {
    server: Server,
    clients: Vec<Client>,
    now: Instant,
    step: Duration,
    steps_run: usize,
    play: Play,
    /// Number of surfaces the server said rounds went through or bounced
    /// off, as the first client heard it.
    passages_told: usize,
}

impl Raid {
    fn new(scene: Scene, play: Play) -> Self {
        let network = MemoryNetwork::new();
        let transport = network.endpoint();
        let server_address = transport.address();
        let data_file = |file: &str| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(file)
        };
        let server = Server::new(
            Box::new(transport),
            ServerConfig {
                settings: parse_record(BUILT_IN_SETTINGS).unwrap(),
                movement: WatchedRecord::open(
                    data_file(MOVEMENT_FILE),
                    parse_record(BUILT_IN_MOVEMENT).unwrap(),
                ),
                shooting: WatchedRecord::open(
                    data_file(SHOOTING_FILE),
                    parse_record(BUILT_IN_SHOOTING).unwrap(),
                ),
                surfaces: WatchedRecord::open(
                    data_file(SURFACE_TYPES_FILE),
                    parse_record(BUILT_IN_SURFACE_TYPES).unwrap(),
                ),
                visibility: WatchedRecord::open(
                    data_file(VISIBILITY_FILE),
                    parse_record(BUILT_IN_VISIBILITY).unwrap(),
                ),
                lighting: WatchedRecord::open(
                    data_file(LIGHTING_FILE),
                    parse_record(BUILT_IN_LIGHTING).unwrap(),
                ),
                map: MapSettings::default(),
                clock_file: None,
                scene,
                steps_per_second: DEFAULT_STEPS_PER_SECOND,
                rules: Box::new(NoRules),
                random_seed: RANDOM_SEED,
                raid_seed: RAID_SEED,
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
                (connection, IntentSender::new(), EventInbox::new(), None)
            })
            .collect();
        let mut raid = Self {
            step: server.step_duration(),
            server,
            clients,
            now,
            steps_run: 0,
            play,
            passages_told: 0,
        };
        for _ in 0..WARM_UP_STEPS {
            raid.step();
        }
        assert_eq!(raid.server.player_count(), MAX_PLAYERS);
        for (connection, ..) in &raid.clients {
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
        let fires = self.play != Play::Walking;
        let cycles_fire_mode = fires && FIRE_MODE_STEPS.contains(&self.steps_run);
        for (connection, sender, inbox, newest_step) in &mut self.clients {
            heading += HEADING_SPREAD;
            let (forward, view) = match self.play {
                Play::Walking | Play::Firing => (1.0, ViewAngles::new(heading, 0.0)),
                Play::FiringAhead => (0.0, ViewAngles::default()),
            };
            let intent = MovementIntent {
                forward,
                view,
                fire: fires,
                cycle_fire_mode: cycles_fire_mode,
                ..MovementIntent::default()
            };
            let report = ClientReport {
                tuning_revisions: [FIRST_TUNING_REVISION; TuningRecord::ALL.len()],
                return_requests: 0,
                clock_scroll: 0,
                events_received: inbox.received(),
            };
            let sent = SentIntent {
                intent,
                displayed: newest_step.map(|step| ServerMoment {
                    step: step.wrapping_sub(DISPLAY_LAG_STEPS),
                    part: 0.5,
                }),
            };
            let message = sender.message(sent, INTENT_REPEATS, report);
            connection.send(message, self.now);
        }
        self.now += self.step;
        self.steps_run += 1;
        let started = Instant::now();
        self.server.step(self.now);
        let spent = started.elapsed();
        // A client reads the answers of the server to be admitted, then to
        // report the events it received, as a real one does.
        for (index, (connection, _, inbox, newest_step)) in self.clients.iter_mut().enumerate() {
            for message in connection.poll(self.now) {
                match message {
                    ServerMessage::Events { oldest, events } => {
                        let passages = inbox
                            .take(oldest, events)
                            .into_iter()
                            .filter(|event| matches!(event, RaidEvent::Passage(_)))
                            .count();
                        if index == 0 {
                            self.passages_told += passages;
                        }
                    }
                    ServerMessage::Snapshot(snapshot) => *newest_step = Some(snapshot.step),
                    ServerMessage::Tuning(_) | ServerMessage::Characters { .. } => {}
                }
            }
        }
        spent
    }
}

fn server_step(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("server step");
    let sample = |scene: SampleScene| sample_scene(scene).unwrap().0;
    for (name, scene, play) in [
        (
            "sixteen players walking around the room",
            sample(SampleScene::TestGround),
            Play::Walking,
        ),
        (
            "sixteen players firing on automatic",
            sample(SampleScene::TestGround),
            Play::Firing,
        ),
        (
            "sixteen players firing on automatic into the panels",
            panel_range(),
            Play::FiringAhead,
        ),
        (
            "sixteen players walking around the district",
            sample(SampleScene::District),
            Play::Walking,
        ),
    ] {
        let mut raid = Raid::new(scene, play);
        if play == Play::FiringAhead {
            // Their rounds do go through the panels.
            for _ in 0..WARM_UP_STEPS {
                raid.step();
            }
            assert!(raid.passages_told > MAX_PLAYERS, "{}", raid.passages_told);
        }
        group.bench_function(name, |bencher| {
            bencher.iter_custom(|iterations| (0..iterations).map(|_| raid.step()).sum());
        });
    }
    group.finish();
}

criterion_group!(benches, server_step);
criterion_main!(benches);
