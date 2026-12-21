//! A real server and real games over the in-memory transport, on a clock
//! the test advances itself, with the bad-connection simulator in between.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use coriolis_core::content::MapSettings;
use coriolis_core::data::{WatchedRecord, parse_record};
use coriolis_core::math::{StartPoint, Vec3, ViewAngles};
use coriolis_net::{LinkConditions, MemoryNetwork, PeerAddress, PlayerId};
use coriolis_physics::StaticCollisionWorld;
use coriolis_samples::{SampleScene, TargetTrack, TestGround};
use coriolis_server::{
    BUILT_IN_LIGHTING, BUILT_IN_MOVEMENT, BUILT_IN_SHOOTING, BUILT_IN_SURFACE_TYPES,
    BUILT_IN_TEST_GROUND, BUILT_IN_VISIBILITY, Scene, Server, ServerConfig, ServerSettings,
    TestGroundRules,
};
use coriolis_sim::DEFAULT_STEPS_PER_SECOND;
use coriolis_sim::character::{CharacterState, MovementIntent};
use coriolis_sim::surface::SurfaceTypes;

use crate::content::generated_scenery;
use crate::game::Game;
use crate::settings::{BUILT_IN_SETTINGS, ClientSettings};
use crate::shots::MarkKind;

/// Number of frames a client draws during one simulation step.
const FRAMES_PER_STEP: u32 = 4;

/// Duration of one frame of the clients.
pub(crate) const FRAME: Duration = Duration::from_nanos(1_000_000_000 / 60 / 4);

/// The connection the engine promises to feel like playing alone on.
pub(crate) const NORMAL_TIER: LinkConditions = LinkConditions {
    added_ping: Duration::from_millis(150),
    irregularity: Duration::from_millis(20),
    loss: 0.02,
};

/// The connection the engine promises to stay playable on.
pub(crate) const DEGRADED_TIER: LinkConditions = LinkConditions {
    added_ping: Duration::from_millis(300),
    irregularity: Duration::from_millis(50),
    loss: 0.10,
};

/// The seed the shots of the tests are scattered with.
const RANDOM_SEED: u64 = 4;

/// The seed the draws of the raids of the tests come from.
const RAID_SEED: u64 = 0x5EED_0FA4_A1D0;

/// A start point on the floor, facing a direction given in degrees.
pub(crate) fn start_at(x: f32, y: f32, yaw_degrees: f32) -> StartPoint {
    StartPoint {
        position: Vec3::new(x, y, 0.0),
        angles: ViewAngles::new(yaw_degrees.to_radians(), 0.0),
    }
}

/// A game and what its user does.
pub(crate) struct Client {
    pub(crate) game: Game,
    /// The keys held: everything but the view, which is the game's.
    pub(crate) keys: MovementIntent,
    /// Number of simulation steps run so far.
    pub(crate) steps: usize,
    /// The predicted state after each step, while recording.
    pub(crate) trace: Option<Vec<CharacterState>>,
    /// Where the character was last drawn.
    last_drawn: Option<Vec3>,
    /// How far the character was drawn from one frame to the next, for
    /// each frame since this was last emptied.
    pub(crate) drawn_moves: Vec<f32>,
}

impl Client {
    /// Presses the jump key for the next step.
    pub(crate) fn press_jump(&mut self) {
        self.keys.jump = true;
    }

    /// Presses the crouch key for the next step.
    pub(crate) fn press_crouch(&mut self) {
        self.keys.toggle_crouch = true;
    }

    /// Presses the prone key for the next step.
    pub(crate) fn press_prone(&mut self) {
        self.keys.toggle_prone = true;
    }

    /// Holds the keys that walk forwards, sprinting or not.
    pub(crate) fn walk(&mut self, forward: f32, sprint: bool) {
        self.keys.forward = forward;
        self.keys.sprint = sprint;
    }

    /// The character as predicted.
    pub(crate) fn state(&self) -> CharacterState {
        *self.game.own().unwrap().state()
    }

    /// The farthest the character was drawn from one frame to the next
    /// since the record was last emptied.
    pub(crate) fn largest_drawn_move(&self) -> f32 {
        self.drawn_moves.iter().copied().fold(0.0, f32::max)
    }

    /// The number the server gave this client.
    pub(crate) fn id(&self) -> PlayerId {
        self.game.admission().unwrap().0
    }

    /// Turns the view to a heading given in degrees.
    pub(crate) fn face(&mut self, yaw_degrees: f32) {
        const SENSITIVITY: f32 = 1.0;
        let turn = ViewAngles::new(yaw_degrees.to_radians() - self.game.view().yaw(), 0.0).yaw();
        self.game.look((-turn, 0.0), SENSITIVITY);
    }

    /// Looks up, or down, by an angle given in radians from the horizon.
    pub(crate) fn look_up(&mut self, pitch: f32) {
        const SENSITIVITY: f32 = 1.0;
        let raise = pitch - self.game.view().pitch();
        self.game.look((0.0, -raise), SENSITIVITY);
    }

    /// Turns the view towards a point, seen from the eye of the character.
    pub(crate) fn aim_at(&mut self, point: Vec3) {
        let tuning = &self.game.tuning().unwrap().values;
        let way = point - self.state().eye_position(tuning);
        self.face((-way.x).atan2(way.y).to_degrees());
        self.look_up((way.z / way.length()).asin());
    }

    /// Number of corrections since the character appeared.
    pub(crate) fn corrections(&self, now: Instant) -> usize {
        self.game.netcode_stats(now).unwrap().corrections.total
    }

    /// Runs one frame.
    fn frame(&mut self, settings: &ClientSettings, now: Instant) {
        let (keys, mut steps) = (&mut self.keys, 0);
        let advance = self.game.frame(FRAME, settings, now, |view| {
            steps += 1;
            let intent = MovementIntent { view, ..*keys };
            *keys = keys.without_presses();
            intent
        });
        assert!(steps <= 1, "a frame is shorter than a step");
        self.steps += steps;
        if let (1, Some(trace), Some(own)) = (steps, &mut self.trace, self.game.own()) {
            trace.push(*own.state());
        }
        if let Some(drawn) = self.game.own_drawn(advance.interpolation, settings, now) {
            if let Some(last) = self.last_drawn {
                self.drawn_moves.push(last.distance(drawn.bottom));
            }
            self.last_drawn = Some(drawn.bottom);
        }
    }
}

/// A server, the network it listens on and the clock of the test.
pub(crate) struct World {
    network: MemoryNetwork,
    pub(crate) server: Server,
    address: PeerAddress,
    pub(crate) now: Instant,
    frames: u32,
    pub(crate) settings: ClientSettings,
    /// The settings the server was started with.
    pub(crate) server_settings: ServerSettings,
    pub(crate) movement_path: PathBuf,
    clients: u64,
}

impl World {
    /// A server on the test ground whose players start at `starts`, in
    /// order. `test` names its movement file.
    pub(crate) fn new(test: &str, starts: Vec<StartPoint>) -> Self {
        Self::with(
            test,
            starts,
            parse_record(coriolis_server::BUILT_IN_SETTINGS).unwrap(),
        )
    }

    pub(crate) fn with(test: &str, starts: Vec<StartPoint>, settings: ServerSettings) -> Self {
        Self::build(test, starts, settings, Vec::new(), BUILT_IN_TEST_GROUND)
    }

    /// The same with the shipped settings and one target of the rules of
    /// the test ground for each of `tracks`.
    pub(crate) fn with_targets(
        test: &str,
        starts: Vec<StartPoint>,
        tracks: Vec<TargetTrack>,
    ) -> Self {
        Self::build(
            test,
            starts,
            parse_record(coriolis_server::BUILT_IN_SETTINGS).unwrap(),
            tracks,
            BUILT_IN_TEST_GROUND,
        )
    }

    /// The same with targets that no number of hits sends back to where
    /// they start.
    pub(crate) fn with_lasting_targets(
        test: &str,
        starts: Vec<StartPoint>,
        tracks: Vec<TargetTrack>,
        settings: ServerSettings,
    ) -> Self {
        let rules = BUILT_IN_TEST_GROUND.replace("life: 100.0", "life: 100000000.0");
        assert_ne!(rules, BUILT_IN_TEST_GROUND);
        Self::build(test, starts, settings, tracks, &rules)
    }

    fn build(
        test: &str,
        starts: Vec<StartPoint>,
        settings: ServerSettings,
        tracks: Vec<TargetTrack>,
        rules: &str,
    ) -> Self {
        let network = MemoryNetwork::new();
        let transport = network.endpoint();
        let address = transport.address();
        let directory = std::env::temp_dir().join("coriolis_client_tests");
        fs::create_dir_all(&directory).unwrap();
        let data_file = |kind: &str, content: &str| {
            let path = directory.join(format!("{test}.{kind}.ron"));
            fs::write(&path, content).unwrap();
            path
        };
        let movement_path = data_file("movement", BUILT_IN_MOVEMENT);
        let rules = TestGroundRules::new(
            WatchedRecord::open(
                data_file("test_ground", rules),
                parse_record(rules).unwrap(),
            ),
            tracks,
        );
        let ground = TestGround::generate();
        let server_settings = settings.clone();
        let server = Server::new(
            Box::new(transport),
            ServerConfig {
                settings,
                movement: WatchedRecord::open(
                    &movement_path,
                    parse_record(BUILT_IN_MOVEMENT).unwrap(),
                ),
                shooting: WatchedRecord::open(
                    data_file("shooting", BUILT_IN_SHOOTING),
                    parse_record(BUILT_IN_SHOOTING).unwrap(),
                ),
                surfaces: WatchedRecord::open(
                    data_file("surface_types", BUILT_IN_SURFACE_TYPES),
                    parse_record(BUILT_IN_SURFACE_TYPES).unwrap(),
                ),
                visibility: WatchedRecord::open(
                    data_file("visibility", BUILT_IN_VISIBILITY),
                    parse_record(BUILT_IN_VISIBILITY).unwrap(),
                ),
                lighting: WatchedRecord::open(
                    data_file("lighting", BUILT_IN_LIGHTING),
                    parse_record(BUILT_IN_LIGHTING).unwrap(),
                ),
                map: MapSettings::default(),
                clock_file: None,
                raid_seed: RAID_SEED,
                scene: Scene::new(
                    SampleScene::TestGround.name(),
                    ground.solids(),
                    starts,
                    ground.fall_limit(),
                )
                .unwrap(),
                steps_per_second: DEFAULT_STEPS_PER_SECOND,
                rules: Box::new(rules),
                random_seed: RANDOM_SEED,
            },
        )
        .unwrap();
        Self {
            network,
            server,
            address,
            now: Instant::now(),
            frames: 0,
            settings: parse_record(BUILT_IN_SETTINGS).unwrap(),
            server_settings,
            movement_path,
            clients: 0,
        }
    }

    /// A game that starts connecting, through a simulator in the given
    /// state, and that already loaded the test ground.
    pub(crate) fn client(&mut self, conditions: Option<LinkConditions>) -> Client {
        let mut client = self.client_without_scenery(conditions);
        client.game.set_scenery(test_ground_scenery());
        client
    }

    /// A game that starts connecting, through a simulator in the given
    /// state, and that loaded no scene yet.
    pub(crate) fn client_without_scenery(&mut self, conditions: Option<LinkConditions>) -> Client {
        self.clients += 1;
        let game = Game::connect(
            Box::new(self.network.endpoint()),
            self.address,
            self.settings.network.connection(),
            self.clients,
            self.now,
        )
        .unwrap();
        game.set_simulator(conditions);
        Client {
            game,
            keys: MovementIntent::default(),
            steps: 0,
            trace: None,
            last_drawn: None,
            drawn_moves: Vec::new(),
        }
    }

    /// Runs one frame of every client; the server steps once every few
    /// frames.
    pub(crate) fn frame(&mut self, clients: &mut [&mut Client]) {
        self.now += FRAME;
        self.frames += 1;
        if self.frames.is_multiple_of(FRAMES_PER_STEP) {
            self.server.step(self.now);
        }
        for client in clients.iter_mut() {
            client.frame(&self.settings, self.now);
        }
    }

    /// Runs frames for a duration.
    pub(crate) fn run(&mut self, clients: &mut [&mut Client], seconds: f32) {
        let end = self.now + Duration::from_secs_f32(seconds);
        while self.now < end {
            self.frame(clients);
        }
    }

    /// Runs frames until `client` has run `steps` more simulation steps.
    pub(crate) fn run_steps(&mut self, client: &mut Client, steps: usize) {
        let end = client.steps + steps;
        while client.steps < end {
            self.frame(&mut [&mut *client]);
        }
    }
}

/// What characters collide with on the test ground, its panels made of
/// the surface types they name in the list the server ships with.
fn test_ground_scenery() -> Box<StaticCollisionWorld> {
    let generated = StaticCollisionWorld::new(TestGround::generate().solids()).unwrap();
    let types: SurfaceTypes = parse_record(BUILT_IN_SURFACE_TYPES).unwrap();
    let (scenery, problems) = generated_scenery(&generated, &types);
    assert!(problems.is_empty(), "{problems:?}");
    Box::new(scenery)
}

/// Farthest a character may be drawn from one frame to the next without it
/// being a jump, in metres: several times what sprinting covers in a frame.
const SMOOTH_MOVE: f32 = 0.1;

/// Width of a character, in metres.
const CHARACTER_WIDTH: f32 = 0.6;

/// X of a stretch of open ground west of the room, away from everything.
const OPEN_GROUND_X: f32 = -12.0;

/// Yaw that faces +Y, in degrees.
const NORTH: f32 = 0.0;
/// Yaw that faces -X, in degrees.
const WEST: f32 = 90.0;
/// Yaw that faces +X, in degrees.
const EAST: f32 = -90.0;

/// Time given to a client to be admitted, receive the players and settle
/// its pace, in seconds.
const SETTLING_TIME: f32 = 4.0;

mod tiers {
    use coriolis_samples::STREET_LAMP_SWITCH;
    use coriolis_sim::LightSwitch;
    use coriolis_sim::character::{Locomotion, Stance};

    use super::*;

    /// A key press of a client.
    type Press = fn(&mut Client);

    /// Most two runs of the same course may differ by, in metres and metres
    /// per second: far below what an intent applied a step late changes.
    const SAME_COURSE_TOLERANCE: f32 = 0.005;

    /// Whether two states are the same moment of the same movement.
    fn moves_alike(first: &CharacterState, second: &CharacterState) -> bool {
        first.position.distance(second.position) < SAME_COURSE_TOLERANCE
            && first.velocity.distance(second.velocity) < SAME_COURSE_TOLERANCE
            && std::mem::discriminant(&first.locomotion)
                == std::mem::discriminant(&second.locomotion)
            && first.stance.goal() == second.stance.goal()
            && first.stance.is_settled() == second.stance.is_settled()
    }

    /// Plays every kind of movement in front of the wall that can be
    /// climbed, step for step the same whatever the connection. Returns the
    /// predicted state after each step and the number of corrections.
    fn played_course(
        test: &str,
        conditions: Option<LinkConditions>,
    ) -> (Vec<CharacterState>, usize) {
        // The climbable wall of the movement course: 1.5 m high, its south
        // face at Y = 4, from X = 8 to X = 11.
        let mut world = World::new(test, vec![start_at(9.5, 2.0, NORTH)]);
        let mut client = world.client(conditions);
        world.run(&mut [&mut client], SETTLING_TIME);
        let corrections_before = client.corrections(world.now);
        client.trace = Some(Vec::new());

        // Walk to the wall, vault onto it, walk off its far side.
        client.walk(1.0, false);
        world.run_steps(&mut client, 30);
        client.press_jump();
        world.run_steps(&mut client, 90);
        world.run_steps(&mut client, 60);
        // Sprint west and jump on the way.
        client.face(WEST);
        client.walk(1.0, true);
        world.run_steps(&mut client, 60);
        client.press_jump();
        world.run_steps(&mut client, 60);
        // Crouch, move crouched, stand up.
        client.walk(0.0, false);
        client.press_crouch();
        world.run_steps(&mut client, 30);
        client.walk(1.0, false);
        world.run_steps(&mut client, 30);
        client.press_crouch();
        world.run_steps(&mut client, 30);
        // Go prone, crawl, get up.
        client.press_prone();
        world.run_steps(&mut client, 80);
        world.run_steps(&mut client, 30);
        client.press_prone();
        world.run_steps(&mut client, 80);
        // Walk backwards, then stop.
        client.walk(-1.0, false);
        world.run_steps(&mut client, 30);
        client.walk(0.0, false);
        world.run_steps(&mut client, 30);

        // Once everything has arrived the server holds the same character.
        world.run(&mut [&mut client], 1.0);
        let on_the_server = *world.server.character(client.id()).unwrap();
        assert!(client.state().is_close_to(&on_the_server));
        let corrections = client.corrections(world.now) - corrections_before;
        (client.trace.take().unwrap(), corrections)
    }

    #[test]
    fn on_the_normal_tier_alone_the_character_moves_as_with_no_latency_and_is_never_corrected() {
        let (direct, direct_corrections) = played_course("course_direct", None);
        let (normal, normal_corrections) = played_course("course_normal", Some(NORMAL_TIER));
        assert_eq!(direct_corrections, 0);
        assert_eq!(normal_corrections, 0);

        // The course did hold every kind of movement.
        let any = |test: fn(&CharacterState) -> bool| direct.iter().any(test);
        assert!(any(|state| matches!(
            state.locomotion,
            Locomotion::Vaulting(_)
        )));
        assert!(any(|state| state.locomotion == Locomotion::Airborne));
        assert!(any(|state| state.horizontal_speed() > 6.0));
        assert!(any(
            |state| state.stance.goal() == Stance::Crouched && state.stance.is_settled()
        ));
        assert!(any(
            |state| state.stance.goal() == Stance::Prone && state.stance.is_settled()
        ));
        assert!(any(|state| state.position.z > 1.4));

        // Not one key press was lost, not one step differs. The two runs
        // are not equal to the last bit: a character that stands wavers by
        // a fraction of a micrometre, and the runs did not stand for the
        // same number of steps before the course.
        assert_eq!(direct.len(), normal.len());
        for (step, (direct, normal)) in direct.iter().zip(&normal).enumerate() {
            assert!(
                moves_alike(direct, normal),
                "step {step}: {direct:?} / {normal:?}"
            );
        }
    }

    #[test]
    fn the_client_works_out_the_hour_of_the_server_and_asks_to_move_it() {
        /// Hours of the world two moments may differ by and count as one:
        /// about a step of a clock that makes a day in two hours.
        const SAME_MOMENT: f64 = 1e-4;
        let mut world = World::new("world_clock", vec![start_at(OPEN_GROUND_X, 0.0, NORTH)]);
        let mut client = world.client(None);
        world.run(&mut [&mut client], 2.0);
        let apart = |client: &Client, world: &World| {
            let (own, server) = (
                client.game.world_time(world.now).unwrap(),
                world.server.world_time(),
            );
            assert_eq!(own.date, server.date);
            (own.hour - server.hour).abs()
        };
        assert!(apart(&client, &world) < SAME_MOMENT);

        let before = world.server.world_time().hour;
        client.game.scroll_clock(89.4);
        client.game.scroll_clock(0.6);
        world.run(&mut [&mut client], 0.5);
        let moved = world.server.world_time().hour - before;
        assert!((moved - 1.5).abs() < 0.01, "{moved}");
        assert!(apart(&client, &world) < SAME_MOMENT);
    }

    #[test]
    fn a_game_keeps_the_switches_of_the_lights_the_server_sets() {
        let mut world = World::new("light_switches", vec![start_at(OPEN_GROUND_X, 0.0, NORTH)]);
        let dimmed = LightSwitch {
            on: true,
            intensity: 0.5,
        };
        world.server.set_light_switch("hall", dimmed).unwrap();
        let mut client = world.client(None);
        world.run(&mut [&mut client], 1.0);
        let switches = client.game.light_switches();
        assert_eq!(switches.get("hall"), Some(dimmed));
        // The rules of the sample scenes set the street lamps from the start.
        assert_eq!(
            switches.get(STREET_LAMP_SWITCH),
            world.server.light_switches().get(STREET_LAMP_SWITCH)
        );
        assert!(switches.get(STREET_LAMP_SWITCH).is_some());

        world
            .server
            .set_light_switch("hall", LightSwitch::OFF)
            .unwrap();
        world.run(&mut [&mut client], 1.0);
        assert_eq!(
            client.game.light_switches().get("hall"),
            Some(LightSwitch::OFF)
        );
        assert_eq!(client.game.light_switches(), world.server.light_switches());
    }

    #[test]
    fn the_measured_ping_and_loss_reflect_the_simulator() {
        let mut world = World::new("measures", vec![start_at(OPEN_GROUND_X, 0.0, NORTH)]);
        let mut client = world.client(None);
        world.run(&mut [&mut client], 10.0);
        let direct = client.game.link_stats(world.now).unwrap();
        assert!(
            direct.ping.unwrap() < Duration::from_millis(40),
            "{direct:?}"
        );
        assert!(direct.loss.abs() < f32::EPSILON, "{direct:?}");

        client.game.set_simulator(Some(NORMAL_TIER));
        world.run(&mut [&mut client], 10.0);
        let normal = client.game.link_stats(world.now).unwrap();
        let ping = normal.ping.unwrap();
        assert!(ping > Duration::from_millis(140), "{normal:?}");
        assert!(ping < Duration::from_millis(190), "{normal:?}");
        assert!(normal.loss > 0.004 && normal.loss < 0.05, "{normal:?}");
    }

    #[test]
    fn on_the_degraded_tier_no_jump_or_stance_key_is_lost_and_the_prediction_holds() {
        const JUMPS: usize = 12;
        let mut world = World::new("degraded", vec![start_at(OPEN_GROUND_X, 0.0, NORTH)]);
        let mut client = world.client(Some(DEGRADED_TIER));
        world.run(&mut [&mut client], SETTLING_TIME);
        let id = client.id();
        client.drawn_moves.clear();

        let mut jumps_on_the_server = 0;
        let mut largest_correction = 0.0_f32;
        let mut was_grounded = true;
        client.walk(1.0, true);
        for round in 0..JUMPS {
            client.face(if round % 2 == 0 { NORTH } else { 180.0 });
            client.press_jump();
            let end = world.now + Duration::from_secs_f32(1.2);
            while world.now < end {
                world.frame(&mut [&mut client]);
                let is_grounded =
                    world.server.character(id).unwrap().locomotion == Locomotion::Grounded;
                jumps_on_the_server += usize::from(was_grounded && !is_grounded);
                was_grounded = is_grounded;
                let stats = client.game.netcode_stats(world.now).unwrap();
                largest_correction = largest_correction.max(stats.corrections.largest);
            }
        }
        assert_eq!(jumps_on_the_server, JUMPS);

        client.walk(0.0, false);
        let presses: [(Press, Stance); 6] = [
            (Client::press_crouch, Stance::Crouched),
            (Client::press_crouch, Stance::Standing),
            (Client::press_prone, Stance::Prone),
            (Client::press_crouch, Stance::Crouched),
            (Client::press_prone, Stance::Prone),
            (Client::press_prone, Stance::Standing),
        ];
        for (press, expected) in presses {
            press(&mut client);
            world.run(&mut [&mut client], 2.0);
            let stance = world.server.character(id).unwrap().stance;
            assert_eq!(stance.goal(), expected);
            assert!(stance.is_settled());
        }

        // Small hitches are accepted; being pulled far back is not, and
        // the picture never jumps.
        let on_the_server = *world.server.character(id).unwrap();
        assert!(client.state().is_close_to(&on_the_server));
        assert!(largest_correction < 0.5, "{largest_correction}");
        assert!(client.largest_drawn_move() < SMOOTH_MOVE);
    }
}

mod corrections {
    use std::thread;

    use coriolis_sim::character::Locomotion;

    use super::*;

    /// Longest wait for a saved file to reach the clients.
    const PATIENCE: Duration = Duration::from_secs(15);

    /// Horizontal distance between the characters of two clients on the
    /// server.
    fn gap_on_the_server(world: &World, first: &Client, second: &Client) -> f32 {
        let position = |client: &Client| world.server.character(client.id()).unwrap().position;
        (position(first) - position(second)).truncate().length()
    }

    #[test]
    fn two_predicted_players_walking_into_each_other_are_corrected_without_a_jump() {
        let starts = vec![
            start_at(OPEN_GROUND_X - 1.5, 0.0, EAST),
            start_at(OPEN_GROUND_X + 1.5, 0.0, WEST),
        ];
        let mut world = World::new("contact", starts);
        let mut west = world.client(Some(NORMAL_TIER));
        world.run(&mut [&mut west], SETTLING_TIME);
        let mut east = world.client(Some(NORMAL_TIER));
        world.run(&mut [&mut west, &mut east], SETTLING_TIME);
        assert!((gap_on_the_server(&world, &west, &east) - 3.0).abs() < 0.01);
        for client in [&mut west, &mut east] {
            client.drawn_moves.clear();
            client.walk(1.0, false);
        }
        let end = world.now + Duration::from_secs(3);
        while world.now < end {
            world.frame(&mut [&mut west, &mut east]);
            // Nobody is ever inside anybody on the server.
            let gap = gap_on_the_server(&world, &west, &east);
            assert!(gap >= CHARACTER_WIDTH - 1e-3, "{gap}");
        }
        // Each saw the other where it was a moment earlier, so each walked
        // too far before the server said otherwise.
        let corrections = west.corrections(world.now) + east.corrections(world.now);
        assert!(corrections > 0);
        assert!((gap_on_the_server(&world, &west, &east) - CHARACTER_WIDTH).abs() < 0.05);

        for client in [&mut west, &mut east] {
            client.walk(0.0, false);
        }
        world.run(&mut [&mut west, &mut east], 1.5);
        for client in [&west, &east] {
            let on_the_server = *world.server.character(client.id()).unwrap();
            assert!(client.state().is_close_to(&on_the_server));
            assert!(client.largest_drawn_move() < SMOOTH_MOVE);
        }
    }

    #[test]
    fn a_still_player_stops_a_predicted_one_dead_without_any_correction() {
        let starts = vec![
            start_at(OPEN_GROUND_X, -2.0, NORTH),
            start_at(OPEN_GROUND_X, 0.0, NORTH),
        ];
        let mut world = World::new("still_contact", starts);
        let mut walker = world.client(Some(NORMAL_TIER));
        world.run(&mut [&mut walker], SETTLING_TIME);
        let mut still = world.client(Some(NORMAL_TIER));
        world.run(&mut [&mut walker, &mut still], SETTLING_TIME);
        let before = walker.corrections(world.now);

        walker.walk(1.0, false);
        world.run(&mut [&mut walker, &mut still], 2.0);
        assert!((gap_on_the_server(&world, &walker, &still) - CHARACTER_WIDTH).abs() < 0.03);
        assert!(walker.state().horizontal_speed() < 0.05);
        assert_eq!(walker.corrections(world.now), before);
    }

    #[test]
    fn values_changed_while_moving_cause_a_brief_correction_and_no_lasting_shake() {
        let mut world = World::new("values", vec![start_at(OPEN_GROUND_X, -20.0, NORTH)]);
        let mut client = world.client(Some(NORMAL_TIER));
        world.run(&mut [&mut client], SETTLING_TIME);
        client.walk(1.0, false);
        world.run(&mut [&mut client], 1.0);
        client.drawn_moves.clear();

        let slower = BUILT_IN_MOVEMENT.replace("walk: 4.0", "walk: 1.5");
        assert_ne!(slower, BUILT_IN_MOVEMENT);
        fs::write(&world.movement_path, slower).unwrap();
        // The file is noticed in real time.
        let start = Instant::now();
        while client.game.tuning().unwrap().revision != 2 {
            assert!(start.elapsed() < PATIENCE, "the file was not applied");
            thread::sleep(Duration::from_millis(5));
            world.run(&mut [&mut client], 0.02);
        }
        world.run(&mut [&mut client], 1.0);
        let corrections = client.corrections(world.now);
        assert!((1..=12).contains(&corrections), "{corrections}");
        assert!(client.largest_drawn_move() < SMOOTH_MOVE);

        world.run(&mut [&mut client], 2.0);
        assert_eq!(client.corrections(world.now), corrections);
        assert!((client.state().horizontal_speed() - 1.5).abs() < 0.01);
        let on_the_server = *world.server.character(client.id()).unwrap();
        let ahead = client.state().position.distance(on_the_server.position);
        assert!(ahead < 1.0, "{ahead}");
    }

    #[test]
    fn a_placement_by_the_server_is_drawn_at_once_and_leaves_no_offset() {
        let mut world = World::new("placement", vec![start_at(OPEN_GROUND_X, 0.0, WEST)]);
        let mut client = world.client(Some(NORMAL_TIER));
        world.run(&mut [&mut client], SETTLING_TIME);
        let start = client.state().position;
        let start_view = client.game.view();
        client.face(NORTH);
        client.walk(1.0, false);
        world.run(&mut [&mut client], 1.5);
        client.walk(0.0, false);
        world.run(&mut [&mut client], 0.5);
        assert!(client.state().position.distance(start) > 4.0);
        let corrections = client.corrections(world.now);

        client.drawn_moves.clear();
        client.game.request_return_to_start();
        world.run(&mut [&mut client], 1.0);
        assert!(client.state().position.distance(start) < 0.01);
        assert_eq!(client.game.view(), start_view);
        // One move, in a single frame: no glide.
        let moves: Vec<f32> = client
            .drawn_moves
            .iter()
            .copied()
            .filter(|moved| *moved > 1e-4)
            .collect();
        assert_eq!(moves.len(), 1, "{moves:?}");
        assert!(moves[0] > 4.0);
        let drawn = client
            .game
            .own_drawn(1.0, &world.settings, world.now)
            .unwrap();
        assert_eq!(drawn.bottom, client.state().position);
        assert_eq!(client.corrections(world.now), corrections);
    }

    #[test]
    fn a_server_left_without_intents_repeats_held_keys_and_the_client_is_not_left_off() {
        let mut world = World::new("starved", vec![start_at(OPEN_GROUND_X, -20.0, NORTH)]);
        let mut client = world.client(Some(NORMAL_TIER));
        world.run(&mut [&mut client], SETTLING_TIME);
        client.walk(1.0, true);
        world.run(&mut [&mut client], 1.0);
        let before = client.corrections(world.now);
        client.drawn_moves.clear();

        // Nothing gets through for longer than the reserve of intents.
        let cut = LinkConditions {
            loss: 1.0,
            ..NORMAL_TIER
        };
        client.game.set_simulator(Some(cut));
        world.run(&mut [&mut client], 0.2);
        client.game.set_simulator(Some(NORMAL_TIER));
        world.run(&mut [&mut client], 2.0);
        let after = client.corrections(world.now);
        assert!(after > before);
        assert!(client.largest_drawn_move() < SMOOTH_MOVE);

        // The disagreement is over: nothing more is corrected.
        world.run(&mut [&mut client], 3.0);
        assert_eq!(client.corrections(world.now), after);
        client.walk(0.0, false);
        world.run(&mut [&mut client], 1.5);
        let on_the_server = *world.server.character(client.id()).unwrap();
        assert!(client.state().is_close_to(&on_the_server));
    }

    #[test]
    fn when_the_server_falls_silent_the_character_stops_after_the_limit_and_resumes_cleanly() {
        let mut world = World::new("silence", vec![start_at(OPEN_GROUND_X, -20.0, NORTH)]);
        let mut client = world.client(Some(NORMAL_TIER));
        world.run(&mut [&mut client], SETTLING_TIME);
        client.walk(1.0, true);
        world.run(&mut [&mut client], 1.0);
        let at_the_cut = client.state().position;
        assert!(client.state().horizontal_speed() > 6.0);

        // Nothing gets through either way, for less than what ends the
        // connection.
        let cut = LinkConditions {
            loss: 1.0,
            ..NORMAL_TIER
        };
        client.game.set_simulator(Some(cut));
        world.run(&mut [&mut client], 2.0);
        let stopped = client.state();
        assert!(stopped.horizontal_speed() < 0.01);
        assert_eq!(stopped.locomotion, Locomotion::Grounded);
        // One second of sprint, on top of what was already on its way.
        let run = stopped.position.distance(at_the_cut);
        assert!(run > 5.0 && run < 9.0, "{run}");
        world.run(&mut [&mut client], 1.0);
        assert_eq!(client.state().position, stopped.position);
        // The server stopped the character long before: it had nothing to
        // repeat the held keys from.
        let on_the_server = world.server.character(client.id()).unwrap().position;
        assert!(on_the_server.distance(stopped.position) > 2.0);

        // The server is heard again: the character is where the server has
        // it, and the keys act again.
        client.game.set_simulator(Some(NORMAL_TIER));
        world.run(&mut [&mut client], 3.0);
        assert!(client.state().horizontal_speed() > 6.0);
        let stats = client.game.netcode_stats(world.now).unwrap();
        assert!(stats.steps_ahead < 30, "{stats:?}");
        client.walk(0.0, false);
        world.run(&mut [&mut client], 1.5);
        let on_the_server = *world.server.character(client.id()).unwrap();
        assert!(client.state().is_close_to(&on_the_server));
        let drawn = client
            .game
            .own_drawn(1.0, &world.settings, world.now)
            .unwrap();
        assert_eq!(drawn.bottom, client.state().position);
    }

    #[test]
    fn switching_the_simulator_on_and_off_while_sprinting_never_makes_the_picture_jump() {
        let mut world = World::new("switching", vec![start_at(OPEN_GROUND_X, -25.0, NORTH)]);
        let mut client = world.client(None);
        world.run(&mut [&mut client], SETTLING_TIME);
        client.walk(1.0, true);
        world.run(&mut [&mut client], 1.0);
        client.drawn_moves.clear();
        for conditions in [Some(NORMAL_TIER), None, Some(DEGRADED_TIER), None] {
            client.game.set_simulator(conditions);
            world.run(&mut [&mut client], 1.5);
        }
        assert!(client.largest_drawn_move() < SMOOTH_MOVE);
        // Sprinting never stopped being drawn either.
        let slowest = client.drawn_moves.iter().copied().fold(f32::MAX, f32::min);
        assert!(slowest > 0.01, "{slowest}");
    }
}

mod others {
    use super::*;

    /// The place the watcher draws the only other player at.
    fn drawn_other(world: &World, watcher: &Client) -> Vec3 {
        let drawn = watcher.game.others_drawn(&world.settings, world.now);
        assert_eq!(drawn.len(), 1);
        drawn[0].1.bottom
    }

    /// A walker and the client that watches it through the given
    /// connection, both settled.
    fn walker_and_watcher(test: &str, watching: Option<LinkConditions>) -> (World, Client, Client) {
        let starts = vec![
            start_at(OPEN_GROUND_X, -20.0, NORTH),
            start_at(OPEN_GROUND_X - 3.0, -20.0, NORTH),
        ];
        let mut world = World::new(test, starts);
        let mut walker = world.client(None);
        world.run(&mut [&mut walker], SETTLING_TIME);
        let mut watcher = world.client(watching);
        world.run(&mut [&mut walker, &mut watcher], SETTLING_TIME);
        (world, walker, watcher)
    }

    /// Makes the walker sprint in zigzags for a while and returns how far
    /// the watcher drew it from one frame to the next, at most.
    fn largest_move_seen(world: &mut World, walker: &mut Client, watcher: &mut Client) -> f32 {
        let mut last = drawn_other(world, watcher);
        let mut largest = 0.0_f32;
        walker.walk(1.0, true);
        for leg in 0..8 {
            walker.face(if leg % 2 == 0 { 30.0 } else { -30.0 });
            let end = world.now + Duration::from_secs(1);
            while world.now < end {
                world.frame(&mut [&mut *walker, &mut *watcher]);
                let drawn = drawn_other(world, watcher);
                largest = largest.max(drawn.distance(last));
                last = drawn;
            }
        }
        walker.walk(0.0, false);
        world.run(&mut [&mut *walker, &mut *watcher], 2.0);
        largest
    }

    #[test]
    fn another_player_is_drawn_smoothly_and_in_the_right_place_on_every_tier() {
        for (test, conditions, most_carried_on) in [
            ("seen_direct", None, 0.0),
            ("seen_normal", Some(NORMAL_TIER), 0.02),
            ("seen_degraded", Some(DEGRADED_TIER), 0.5),
        ] {
            let (mut world, mut walker, mut watcher) = walker_and_watcher(test, conditions);
            let largest = largest_move_seen(&mut world, &mut walker, &mut watcher);
            assert!(largest > 0.02, "{test}: the walker was never seen moving");
            assert!(largest < SMOOTH_MOVE, "{test}: {largest}");

            let stats = watcher.game.netcode_stats(world.now).unwrap();
            let delay = stats.display_delay.unwrap().as_secs_f32();
            let settings = world.settings.other_players;
            assert!(delay > settings.display_delay - 0.01, "{test}: {delay}");
            assert!(delay < settings.max_display_delay + 0.01, "{test}: {delay}");
            assert!(
                stats.carried_on_share <= most_carried_on,
                "{test}: {}",
                stats.carried_on_share
            );
            // Once the walker has stopped it is drawn where it is.
            let on_the_server = world.server.character(walker.id()).unwrap().position;
            let drawn = drawn_other(&world, &watcher);
            assert!(drawn.distance(on_the_server) < 1e-3, "{test}");
            let seen = watcher.game.others_drawn(&world.settings, world.now)[0].1;
            assert_eq!(seen.view, walker.game.view());
        }
    }

    #[test]
    fn the_display_delay_grows_with_irregular_arrivals_and_comes_back_down() {
        let (mut world, mut walker, mut watcher) = walker_and_watcher("delay", None);
        let settings = world.settings.other_players;
        let delay = |world: &World, watcher: &Client| {
            let stats = watcher.game.netcode_stats(world.now).unwrap();
            stats.display_delay.unwrap().as_secs_f32()
        };
        assert!((delay(&world, &watcher) - settings.display_delay).abs() < 0.01);

        watcher.game.set_simulator(Some(DEGRADED_TIER));
        world.run(&mut [&mut walker, &mut watcher], 5.0);
        let irregular = delay(&world, &watcher);
        assert!(irregular > settings.display_delay + 0.05, "{irregular}");
        assert!(irregular < settings.max_display_delay + 0.01, "{irregular}");

        watcher.game.set_simulator(None);
        world.run(&mut [&mut walker, &mut watcher], 6.0);
        let calm = delay(&world, &watcher);
        assert!((calm - settings.display_delay).abs() < 0.01, "{calm}");
    }

    #[test]
    fn a_player_who_arrives_or_leaves_appears_and_disappears() {
        let (mut world, mut walker, mut watcher) = walker_and_watcher("coming_and_going", None);
        assert_eq!(watcher.game.player_count(), Some(2));
        assert_eq!(watcher.game.others_confirmed().count(), 1);
        walker.game.close(world.now);
        world.run(&mut [&mut watcher], 0.5);
        assert_eq!(watcher.game.player_count(), Some(1));
        assert!(
            watcher
                .game
                .others_drawn(&world.settings, world.now)
                .is_empty()
        );
    }
}

mod connecting {
    use std::sync::Arc;

    use coriolis_core::content::{
        CollisionMesh, CollisionSettings, ContentPath, Disappearance, MaterialFiles, MaterialRun,
        ModelCollision, PlacedCollision, scenery_fingerprint,
    };
    use coriolis_core::fingerprint::Fingerprint;
    use coriolis_core::math::Mat4;
    use coriolis_net::{ConnectionFailure, ConnectionState, RefusalReason};

    use crate::content::SceneryComparison;

    use super::*;

    #[test]
    fn a_game_receives_the_values_and_its_character_and_looks_where_it_was_put() {
        let mut world = World::new("entering", vec![start_at(OPEN_GROUND_X, 0.0, WEST)]);
        let mut client = world.client(None);
        assert!(client.game.own().is_none());
        assert!(client.game.netcode_stats(world.now).is_none());
        world.run(&mut [&mut client], 0.5);
        assert!(client.game.admission().is_some());
        assert_eq!(client.game.tuning().unwrap().revision, 1);
        assert_eq!(client.game.player_count(), Some(1));
        assert_eq!(client.game.view(), ViewAngles::new(WEST.to_radians(), 0.0));
        // Standing still, the character is where the server confirmed it,
        // to within what the last digit of a height in metres can hold.
        let own = client.game.own().unwrap();
        let (predicted, confirmed) = (*own.state(), *own.confirmed());
        assert!(predicted.position.distance(confirmed.position) < 1e-6);
        assert_eq!(
            CharacterState {
                position: confirmed.position,
                ..predicted
            },
            confirmed
        );
    }

    #[test]
    fn a_game_has_no_character_before_it_loaded_the_scene_the_server_named() {
        let mut world = World::new("scene", vec![start_at(OPEN_GROUND_X, 0.0, NORTH)]);
        let mut client = world.client_without_scenery(None);
        assert_eq!(client.game.scene_name(), None);
        client.walk(1.0, false);
        world.run(&mut [&mut client], 1.0);
        assert_eq!(
            client.game.scene_name(),
            Some(SampleScene::TestGround.name())
        );
        assert!(client.game.tuning().is_some());
        assert!(client.game.own().is_none());

        client.game.set_scenery(test_ground_scenery());
        world.run(&mut [&mut client], 3.0);
        // The character then walks as if the scene had always been there.
        assert!(client.state().position.y > 5.0);
        assert!(client.corrections(world.now) <= 1);
    }

    #[test]
    fn a_game_is_told_what_the_server_collides_against_and_when_it_changes() {
        let mut world = World::new("scenery", vec![start_at(OPEN_GROUND_X, 0.0, NORTH)]);
        let mut client = world.client(None);
        assert_eq!(client.game.server_scenery(), None);
        world.run(&mut [&mut client], 1.0);
        // A server that places nothing says so, and a client that places
        // nothing either has nothing to mention.
        let nothing = scenery_fingerprint(&[], &MaterialFiles::default());
        assert_eq!(client.game.server_scenery(), Some(nothing));
        let mut comparison = SceneryComparison::default();
        comparison.set_local(nothing);
        assert_eq!(comparison.matches(client.game.server_scenery()), Some(true));

        // The server is handed a model this client does not have.
        let corners = vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z];
        let run = MaterialRun {
            material: "M_Pyramid".to_owned(),
            triangle_count: 4,
        };
        let faces = vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
        let mesh = CollisionMesh::new(corners.clone(), faces, vec![run]).unwrap();
        let pyramid =
            ModelCollision::new(vec![corners], mesh, CollisionSettings::default()).unwrap();
        let placed = [PlacedCollision {
            model: ContentPath::new("props/pyramid").unwrap(),
            world_from_local: Mat4::from_translation(Vec3::new(OPEN_GROUND_X, 30.0, 0.0)),
            collision: Arc::new(pyramid),
            identity: Fingerprint::of(b"pyramid"),
            disappears: Disappearance::Auto,
        }];
        world
            .server
            .place_models(&placed, &MaterialFiles::default())
            .unwrap();
        world.run(&mut [&mut client], 1.0);
        assert_eq!(
            client.game.server_scenery(),
            Some(scenery_fingerprint(&placed, &MaterialFiles::default()))
        );
        assert_ne!(client.game.server_scenery(), Some(nothing));
        // Its screen says so once the difference has lasted.
        assert_eq!(
            comparison.matches(client.game.server_scenery()),
            Some(false)
        );
        assert!(!comparison.shows_mention(client.game.server_scenery(), world.now));
        world.run(&mut [&mut client], 1.5);
        assert!(comparison.shows_mention(client.game.server_scenery(), world.now));
    }

    #[test]
    fn keys_held_while_entering_act_without_any_correction() {
        let mut world = World::new("entering_keys", vec![start_at(OPEN_GROUND_X, 0.0, NORTH)]);
        let mut client = world.client(None);
        client.walk(1.0, false);
        world.run(&mut [&mut client], 3.0);
        assert!(client.state().position.y > 5.0);
        assert_eq!(client.corrections(world.now), 0);
    }

    #[test]
    fn a_refused_game_knows_why() {
        let settings = ServerSettings {
            max_players: 1,
            ..parse_record(coriolis_server::BUILT_IN_SETTINGS).unwrap()
        };
        let mut world = World::with("refused", vec![start_at(0.0, 0.0, NORTH)], settings);
        let mut admitted = world.client(None);
        world.run(&mut [&mut admitted], 0.5);
        let mut refused = world.client(None);
        world.run(&mut [&mut admitted, &mut refused], 0.5);
        assert_eq!(
            *refused.game.state(),
            ConnectionState::Failed(ConnectionFailure::Refused(RefusalReason::ServerFull))
        );
        assert!(refused.game.own().is_none());
    }
}

mod shooting {
    use coriolis_net::CharacterId;
    use coriolis_samples::TargetPace;
    use coriolis_server::{TestGroundNotice, TestGroundStatus};
    use coriolis_sim::hit_zones::HitZone;

    use super::*;

    /// Y of two start points on the open ground, 10 m apart.
    const NEAR_Y: f32 = 0.0;
    const FAR_Y: f32 = 10.0;

    /// Pitch, in radians, at which a standing character hits the torso of
    /// another one 10 m away.
    const TORSO_PITCH: f32 = -0.03;

    /// Pitch, in radians, that sends rounds into the ground some 30 m away.
    const GROUND_PITCH: f32 = -0.05;

    /// A shooter and, 10 m north of it, a watcher who faces it.
    fn shooter_and_watcher(
        test: &str,
        conditions: Option<LinkConditions>,
    ) -> (World, Client, Client) {
        let starts = vec![
            start_at(OPEN_GROUND_X, NEAR_Y, NORTH),
            start_at(OPEN_GROUND_X, FAR_Y, NORTH),
        ];
        let mut world = World::new(test, starts);
        let mut shooter = world.client(conditions);
        world.run(&mut [&mut shooter], SETTLING_TIME);
        let mut watcher = world.client(conditions);
        world.run(&mut [&mut shooter, &mut watcher], SETTLING_TIME);
        (world, shooter, watcher)
    }

    /// Pulls the trigger for a moment, then waits.
    fn pull_trigger(world: &mut World, shooter: &mut Client, watcher: &mut Client, wait: f32) {
        shooter.keys.fire = true;
        world.run(&mut [&mut *shooter, &mut *watcher], 0.1);
        shooter.keys.fire = false;
        world.run(&mut [&mut *shooter, &mut *watcher], wait);
    }

    /// The life the test ground tells a client it has left.
    fn life(client: &Client) -> f32 {
        let status = client.game.own_status().unwrap();
        TestGroundStatus::decode(&status.game).unwrap().life
    }

    #[test]
    fn a_round_is_seen_flying_by_everyone_until_it_ends() {
        let (mut world, mut shooter, mut watcher) =
            shooter_and_watcher("shot_seen", Some(NORMAL_TIER));
        let length = world.settings.shooting.tracer_length;
        assert_eq!(shooter.game.shooting().unwrap().revision, 1);
        // Westwards, over the edge of the ground: nothing to meet.
        shooter.face(WEST);
        world.run(&mut [&mut shooter, &mut watcher], 0.2);
        shooter.keys.fire = true;
        let mut heads = Vec::new();
        for _ in 0..240 {
            world.frame(&mut [&mut shooter, &mut watcher]);
            let seen: Vec<_> = watcher.game.shots().tracers(length).collect();
            assert!(seen.len() <= 1, "single shots: one pull, one round");
            heads.extend(seen.first().map(|tracer| tracer.head.x));
        }
        // It flew west without ever going back, as far as the air lets a
        // round that left at 900 m/s go in that time.
        assert!(heads.len() > 100, "{}", heads.len());
        assert!(heads.windows(2).all(|pair| pair[1] <= pair[0]));
        let flown = heads[0] - heads[heads.len() - 1];
        let seconds = FRAME.as_secs_f32() * f32::from(u16::try_from(heads.len() - 1).unwrap());
        let expected = (900.0 * 0.00135 * seconds).ln_1p() / 0.00135;
        assert!((flown - expected).abs() < 10.0, "{flown} m in {seconds} s");
        assert_eq!(shooter.game.shots().tracers(length).count(), 1);

        // The server removes it after its 5 seconds; nothing is left.
        shooter.keys.fire = false;
        world.run(&mut [&mut shooter, &mut watcher], 6.0);
        for client in [&shooter, &watcher] {
            assert_eq!(client.game.shots().tracers(length).count(), 0);
            assert_eq!(client.game.shots().marks().count(), 0);
            assert_eq!(client.game.own_status().unwrap().projectiles, 0);
        }
    }

    #[test]
    fn a_hit_is_told_to_the_shooter_and_its_life_to_the_one_hit() {
        let (mut world, mut shooter, mut watcher) =
            shooter_and_watcher("shot_hit", Some(NORMAL_TIER));
        assert!((life(&watcher) - 100.0).abs() < 1e-3);
        shooter.look_up(TORSO_PITCH);
        world.run(&mut [&mut shooter, &mut watcher], 0.2);

        pull_trigger(&mut world, &mut shooter, &mut watcher, 1.0);
        let hit = *shooter.game.shots().own_hit().unwrap();
        assert_eq!(hit.target, CharacterId::from(watcher.id()));
        assert_eq!(hit.zone, HitZone::Torso);
        assert!((hit.distance - 9.3).abs() < 0.3, "{hit:?}");
        assert_eq!(watcher.game.shots().own_hit(), None);
        assert!((life(&watcher) - 65.0).abs() < 1e-3);
        assert!((life(&shooter) - 100.0).abs() < 1e-3);
        for client in [&shooter, &watcher] {
            let marks: Vec<bool> = client
                .game
                .shots()
                .marks()
                .map(|mark| mark.kind == MarkKind::Character)
                .collect();
            assert_eq!(marks, [true]);
        }
        // The mark of the hit shows for a moment only.
        let shown = world.settings.shooting.hit_mark_time;
        assert!(!shooter.game.shots().has_hit_within(shown, world.now));

        // Two more and the watcher is sent back to its start point, which
        // everyone is told.
        pull_trigger(&mut world, &mut shooter, &mut watcher, 1.0);
        pull_trigger(&mut world, &mut shooter, &mut watcher, 1.0);
        let expected = TestGroundNotice::Kill {
            killer: CharacterId::from(shooter.id()),
            victim: CharacterId::from(watcher.id()),
        };
        let told = world.settings.shooting.notice_time;
        for client in [&shooter, &watcher] {
            let notice = client.game.shots().notice_within(told, world.now).unwrap();
            assert_eq!(TestGroundNotice::decode(notice), Some(expected));
        }
        assert!((life(&watcher) - 100.0).abs() < 1e-3);
    }

    #[test]
    fn the_weapon_keys_act_at_once_and_the_server_agrees() {
        let (mut world, mut shooter, mut watcher) =
            shooter_and_watcher("shot_keys", Some(DEGRADED_TIER));
        let weapon = |client: &Client| {
            let weapon = client.game.own().unwrap().weapon();
            (weapon.fire_mode_index(), weapon.zeroing_index())
        };
        let on_server = |world: &World, client: &Client| {
            let weapon = world.server.weapon(client.id()).unwrap();
            (weapon.fire_mode_index(), weapon.zeroing_index())
        };
        assert_eq!(weapon(&shooter), (0, 1));
        let corrections = shooter.corrections(world.now);
        shooter.keys.cycle_fire_mode = true;
        // The key acts in the very next step, long before the server's
        // answer can be back.
        world.run_steps(&mut shooter, 1);
        assert_eq!(weapon(&shooter), (1, 1));
        world.run(&mut [&mut shooter, &mut watcher], 0.5);
        shooter.keys.cycle_fire_mode = true;
        shooter.keys.zeroing_up = true;
        world.run(&mut [&mut shooter, &mut watcher], 0.5);
        shooter.keys.zeroing_up = true;
        world.run(&mut [&mut shooter, &mut watcher], 2.0);
        // No press was lost and none counted twice, on a bad connection,
        // and the server never had to correct the weapon.
        assert_eq!(weapon(&shooter), (2, 3));
        assert_eq!(on_server(&world, &shooter), (2, 3));
        assert_eq!(shooter.corrections(world.now), corrections);
        assert_eq!(weapon(&watcher), (0, 1));
    }

    #[test]
    fn on_a_bad_connection_every_round_still_ends_up_shown_once() {
        let (mut world, mut shooter, mut watcher) = shooter_and_watcher("shot_degraded", None);
        shooter.game.set_simulator(Some(DEGRADED_TIER));
        // On automatic, into the ground between the two.
        shooter.face(EAST);
        shooter.look_up(GROUND_PITCH);
        for _ in 0..2 {
            shooter.keys.cycle_fire_mode = true;
            world.run(&mut [&mut shooter, &mut watcher], 0.5);
        }
        shooter.keys.fire = true;
        world.run(&mut [&mut shooter, &mut watcher], 2.0);
        shooter.keys.fire = false;
        world.run(&mut [&mut shooter, &mut watcher], 4.0);
        let marks = |client: &Client| -> Vec<Vec3> {
            client.game.shots().marks().map(|mark| mark.point).collect()
        };
        assert!(marks(&watcher).len() >= 15, "{}", marks(&watcher).len());
        assert_eq!(marks(&shooter), marks(&watcher));
        let length = world.settings.shooting.tracer_length;
        assert_eq!(shooter.game.shots().tracers(length).count(), 0);
    }

    #[test]
    fn a_target_of_the_server_is_drawn_like_another_character_and_is_no_player() {
        let track = TargetTrack {
            from: Vec3::new(OPEN_GROUND_X - 5.0, 10.0, 0.0),
            to: Vec3::new(OPEN_GROUND_X + 5.0, 10.0, 0.0),
            pace: TargetPace::Walking,
        };
        let starts = vec![start_at(OPEN_GROUND_X, NEAR_Y, NORTH)];
        let mut world = World::with_targets("shot_target", starts, vec![track]);
        let mut client = world.client(Some(NORMAL_TIER));
        world.run(&mut [&mut client], SETTLING_TIME);
        assert_eq!(client.game.player_count(), Some(1));
        let target = CharacterId(16);
        let mut last: Option<Vec3> = None;
        let mut largest_move: f32 = 0.0;
        for _ in 0..1200 {
            world.frame(&mut [&mut client]);
            let drawn = client.game.others_drawn(&world.settings, world.now);
            assert_eq!(drawn.len(), 1);
            assert_eq!(drawn[0].0, target);
            let bottom = drawn[0].1.bottom;
            if let Some(last) = last {
                largest_move = largest_move.max(last.distance(bottom));
            }
            last = Some(bottom);
            // Drawn slightly in the past: close to where the server has it.
            let on_the_server = world.server.character_of(target).unwrap().position;
            assert!(bottom.distance(on_the_server) < 1.5);
        }
        assert!(largest_move < SMOOTH_MOVE, "{largest_move}");

        // A round of the client sends it back to where it starts.
        client.look_up(TORSO_PITCH);
        client.face(NORTH);
        for _ in 0..40 {
            client.keys.fire = true;
            world.run(&mut [&mut client], 0.05);
            client.keys.fire = false;
            world.run(&mut [&mut client], 0.05);
        }
        world.run(&mut [&mut client], 1.0);
        let hit = client.game.shots().own_hit();
        assert!(hit.is_some_and(|hit| hit.target == target), "{hit:?}");
    }
}

mod fair_hits {
    use coriolis_core::math::WORLD_UP;
    use coriolis_net::CharacterId;
    use coriolis_samples::TargetPace;
    use coriolis_sim::hit_zones::HitZone;

    use super::*;
    use crate::settings::ImpactTiming;
    use crate::shots::HitTally;

    /// Sideways offset of the shooter from the middle of the firing lane,
    /// and the offsets the target runs between.
    const SHOOTER_X: f32 = 1.0;
    const TRACK: (f32, f32) = (-4.0, 6.0);

    /// How far behind the firing line the lane's nearest target stands, and
    /// how far inside the lane the shooter does, in metres.
    const NEAREST_LANE_TARGET: f32 = 25.0;
    const SHOOTER_INSIDE: f32 = 1.0;

    /// The first character that is no player: the target.
    const TARGET: CharacterId = CharacterId(16);

    /// Farthest from the shooter's side of the lane the target is shot at,
    /// in metres: clear of the ends of its run, where it turns back.
    const STEADY_RUN: f32 = 2.5;

    /// Seconds given to a round to fly and to the server's verdict to
    /// come back, on any tier.
    const VERDICT_TIME: f32 = 1.2;

    /// A ceiling of lag compensation, in seconds, that covers the normal
    /// tier: a client at 150 ms displays the others up to 0.32 s in the
    /// past. The ceiling a server ships with is a tuning value and may be
    /// lower; these tests are about what happens under the ceiling.
    const COVERING_REWIND: f32 = 0.35;

    /// The share of the height of a body each zone is aimed at: its middle.
    fn aimed_share(zone: HitZone) -> f32 {
        match zone {
            HitZone::Head => 0.93,
            HitZone::Torso => 0.65,
            HitZone::Legs => 0.25,
        }
    }

    /// A shooter in the firing lane and a target that runs to and fro
    /// across it some distance ahead.
    struct Range {
        world: World,
        shooter: Client,
        /// Where the target was drawn at the latest frame, and how fast it
        /// was drawn going.
        seen: Option<Vec3>,
        velocity: Vec3,
    }

    impl Range {
        /// A range whose server goes back as far as the normal tier needs.
        fn new(
            test: &str,
            distance: f32,
            pace: TargetPace,
            conditions: Option<LinkConditions>,
        ) -> Self {
            let settings = ServerSettings {
                max_rewind: COVERING_REWIND,
                ..parse_record(coriolis_server::BUILT_IN_SETTINGS).unwrap()
            };
            Self::with(test, distance, pace, conditions, settings)
        }

        fn with(
            test: &str,
            distance: f32,
            pace: TargetPace,
            conditions: Option<LinkConditions>,
            settings: ServerSettings,
        ) -> Self {
            let firing_line =
                TestGround::generate().target_tracks()[0].from.y - NEAREST_LANE_TARGET;
            let shooter_y = firing_line + SHOOTER_INSIDE;
            let track = TargetTrack {
                from: Vec3::new(TRACK.0, shooter_y + distance, 0.0),
                to: Vec3::new(TRACK.1, shooter_y + distance, 0.0),
                pace,
            };
            let starts = vec![start_at(SHOOTER_X, shooter_y, NORTH)];
            let mut world = World::with_lasting_targets(test, starts, vec![track], settings);
            let mut shooter = world.client(conditions);
            world.run(&mut [&mut shooter], SETTLING_TIME);
            Self {
                world,
                shooter,
                seen: None,
                velocity: Vec3::ZERO,
            }
        }

        /// Where the target is drawn, and how tall.
        fn drawn(&self) -> (Vec3, f32) {
            let drawn = self
                .shooter
                .game
                .others_drawn(&self.world.settings, self.world.now);
            assert_eq!((drawn.len(), drawn[0].0), (1, TARGET));
            (drawn[0].1.bottom, drawn[0].1.body_height)
        }

        /// Runs one frame during which the shooter aims at a zone of the
        /// target where it is drawn, ahead of it by what it is drawn
        /// covering while a round flies there and nothing more.
        fn frame(&mut self, zone: HitZone) {
            let (bottom, height) = self.drawn();
            if let Some(seen) = self.seen {
                self.velocity = (bottom - seen) / FRAME.as_secs_f32();
            }
            self.seen = Some(bottom);
            let point = bottom + WORLD_UP * (height * aimed_share(zone));
            let munition = &self
                .shooter
                .game
                .shooting()
                .unwrap()
                .values
                .tuning()
                .munition;
            let (drag, speed) = (munition.drag, munition.muzzle_speed);
            let distance = self.shooter.state().position.distance(point);
            let flight = (drag * distance).exp_m1() / (drag * speed);
            // The view is set one frame before the step that fires with it.
            let lead = flight + FRAME.as_secs_f32();
            self.shooter.aim_at(point + self.velocity * lead);
            self.world.frame(&mut [&mut self.shooter]);
        }

        /// Fires one round at a zone of the target while it runs steadily,
        /// and waits for the server's verdict.
        fn shoot(&mut self, zone: HitZone) {
            while (self.drawn().0.x - SHOOTER_X).abs() > STEADY_RUN || self.seen.is_none() {
                self.frame(zone);
            }
            let fired = self.fired();
            self.shooter.keys.fire = true;
            while self.fired() == fired {
                self.frame(zone);
            }
            self.shooter.keys.fire = false;
            let end = self.world.now + Duration::from_secs_f32(VERDICT_TIME);
            while self.world.now < end {
                self.frame(zone);
            }
        }

        /// Number of rounds the shooter fired, as it predicts it.
        fn fired(&self) -> u32 {
            self.shooter.game.own().unwrap().weapon().shots_fired()
        }

        fn tally(&self) -> HitTally {
            self.shooter.game.shots().tally()
        }

        /// Fires `rounds` rounds at each zone in turn and checks that each
        /// hits the zone aimed at, and that what the client showed is what
        /// the server counted.
        fn check_every_zone(&mut self, rounds: u32) {
            let mut shots = 0;
            for _ in 0..rounds {
                for zone in HitZone::ALL {
                    self.shoot(zone);
                    shots += 1;
                    let hit = self.shooter.game.shots().own_hit().copied();
                    let compensation = self.shooter.game.shots().compensation().copied();
                    assert_eq!(
                        self.tally(),
                        HitTally {
                            counted: shots,
                            refused: 0,
                            unannounced: 0,
                            differing: 0,
                        },
                        "shot {shots} at {zone:?}: {hit:?}, {compensation:?}"
                    );
                    assert_eq!(hit.map(|hit| (hit.target, hit.zone)), Some((TARGET, zone)));
                }
            }
            // No round was lost and none fired twice.
            let on_server = self.world.server.weapon(self.shooter.id()).unwrap();
            assert_eq!((self.fired(), on_server.shots_fired()), (shots, shots));
        }
    }

    #[test]
    fn on_the_normal_tier_what_is_hit_on_screen_is_what_the_server_counts_at_25_m() {
        Range::new("fair_25", 25.0, TargetPace::Sprinting, Some(NORMAL_TIER)).check_every_zone(8);
    }

    #[test]
    fn on_the_normal_tier_what_is_hit_on_screen_is_what_the_server_counts_at_50_m() {
        Range::new("fair_50", 50.0, TargetPace::Sprinting, Some(NORMAL_TIER)).check_every_zone(8);
    }

    #[test]
    fn on_the_normal_tier_what_is_hit_on_screen_is_what_the_server_counts_at_100_m() {
        Range::new("fair_100", 100.0, TargetPace::Sprinting, Some(NORMAL_TIER)).check_every_zone(8);
    }

    #[test]
    fn on_the_normal_tier_the_server_goes_back_as_far_as_the_shooter_sees_and_no_further() {
        let mut range = Range::new("fair_delay", 50.0, TargetPace::Sprinting, Some(NORMAL_TIER));
        range.check_every_zone(1);
        // The ping, the delay the others are drawn with and the reserve of
        // intents: under the ceiling, so nothing is left to lead by.
        let compensation = *range.shooter.game.shots().compensation().unwrap();
        let ceiling = range.world.server_settings.max_rewind;
        assert!(
            compensation.seconds > 0.25 && compensation.seconds < ceiling,
            "{compensation:?}"
        );
        assert!(!compensation.is_cut);
    }

    #[test]
    fn beyond_the_ceiling_the_shooter_is_told_and_what_was_not_counted_is_reported() {
        /// Rounds fired, one at a time.
        const ROUNDS: u32 = 12;
        /// A ceiling well under what the normal tier needs, in seconds.
        const LOW_CEILING: f32 = 0.2;
        let settings = ServerSettings {
            max_rewind: LOW_CEILING,
            ..parse_record(coriolis_server::BUILT_IN_SETTINGS).unwrap()
        };
        let mut range = Range::with(
            "fair_cut",
            50.0,
            TargetPace::Sprinting,
            Some(NORMAL_TIER),
            settings,
        );
        for _ in 0..ROUNDS {
            range.shoot(HitZone::Head);
        }
        // The server went back to its ceiling and said it stopped there.
        let compensation = *range.shooter.game.shots().compensation().unwrap();
        assert!(compensation.is_cut, "{compensation:?}");
        assert!((compensation.seconds - LOW_CEILING).abs() < 1e-3);
        // The target had moved on by more than a head: what the client
        // showed hitting was not counted, and the counter says so.
        let tally = range.tally();
        assert!(tally.refused > ROUNDS / 2, "{tally:?}");
        let on_server = range.world.server.weapon(range.shooter.id()).unwrap();
        assert_eq!((range.fired(), on_server.shots_fired()), (ROUNDS, ROUNDS));
    }

    #[test]
    fn on_the_degraded_tier_no_round_is_lost_or_counted_twice_and_disagreements_are_reported() {
        /// Rounds fired, one at a time.
        const ROUNDS: u32 = 30;
        let mut range = Range::new(
            "fair_degraded",
            50.0,
            TargetPace::Sprinting,
            Some(DEGRADED_TIER),
        );
        for _ in 0..ROUNDS {
            range.shoot(HitZone::Torso);
        }
        range.world.run(&mut [&mut range.shooter], 2.0);
        // Every round was fired once on both sides.
        let on_server = range.world.server.weapon(range.shooter.id()).unwrap();
        assert_eq!((range.fired(), on_server.shots_fired()), (ROUNDS, ROUNDS));
        // The delay is beyond the ceiling: the server says so, and the
        // hits it did not count as shown are reported, none hidden.
        let compensation = *range.shooter.game.shots().compensation().unwrap();
        assert!(compensation.is_cut, "{compensation:?}");
        let tally = range.tally();
        assert!(tally.counted <= ROUNDS && tally.refused <= ROUNDS);
        assert!(tally.refused > 0, "{tally:?}");
        assert!(tally.unannounced <= tally.counted);
        // Nothing is left in flight or waiting for a verdict.
        let length = range.world.settings.shooting.tracer_length;
        assert_eq!(range.shooter.game.shots().tracers(length).count(), 0);
    }

    /// Whether a mark of a hit is shown and whether the server's verdict
    /// came, at each frame of one shot at a target that stands still.
    fn marks_of_one_shot(test: &str, timing: ImpactTiming) -> Vec<(bool, bool)> {
        let mut range = Range::new(test, 25.0, TargetPace::Still, Some(NORMAL_TIER));
        range.world.settings.shooting.character_impacts = timing;
        range.shooter.keys.fire = true;
        let frames = (0..240).map(|_| {
            range.frame(HitZone::Torso);
            let shots = range.shooter.game.shots();
            (
                shots.marks().any(|mark| mark.kind == MarkKind::Character),
                shots.own_hit().is_some(),
            )
        });
        let seen: Vec<(bool, bool)> = frames.collect();
        assert_eq!(range.fired(), 1);
        assert_eq!(range.shooter.game.shots().marks().count(), 1);
        seen
    }

    #[test]
    fn an_impact_on_a_character_is_shown_at_once_or_once_confirmed_as_the_user_chose() {
        let first = |seen: &[(bool, bool)], pick: fn(&(bool, bool)) -> bool| {
            seen.iter().position(pick).unwrap()
        };
        let at_once = marks_of_one_shot("fair_at_once", ImpactTiming::AtOnce);
        let (marked, confirmed) = (
            first(&at_once, |seen| seen.0),
            first(&at_once, |seen| seen.1),
        );
        // The mark is there within a few steps; the verdict takes the ping
        // at least, 150 ms, which is nine steps.
        let frames_per_step = usize::try_from(FRAMES_PER_STEP).unwrap();
        assert!(marked <= 4 * frames_per_step, "{marked}");
        assert!(confirmed > marked + 8 * frames_per_step, "{confirmed}");

        let waiting = marks_of_one_shot("fair_confirmed", ImpactTiming::WhenConfirmed);
        // Never a mark before the verdict; the mark comes with it.
        assert!(
            waiting
                .iter()
                .all(|(marked, confirmed)| !marked || *confirmed)
        );
        assert_eq!(
            first(&waiting, |seen| seen.0),
            first(&waiting, |seen| seen.1)
        );
    }

    #[test]
    fn a_correction_while_firing_shows_no_round_twice_and_loses_none() {
        /// Pitch, in radians, that sends rounds into the ground some 30 m
        /// away.
        const GROUND_PITCH: f32 = -0.05;
        // Two players side by side, facing north, who step sideways into
        // each other: each sees the other late and is corrected.
        let starts = vec![
            start_at(OPEN_GROUND_X - 1.5, 0.0, NORTH),
            start_at(OPEN_GROUND_X + 1.5, 0.0, NORTH),
        ];
        let mut world = World::new("fair_corrected", starts);
        let mut shooter = world.client(Some(NORMAL_TIER));
        world.run(&mut [&mut shooter], SETTLING_TIME);
        let mut other = world.client(Some(NORMAL_TIER));
        world.run(&mut [&mut shooter, &mut other], SETTLING_TIME);
        shooter.look_up(GROUND_PITCH);
        for _ in 0..2 {
            shooter.keys.cycle_fire_mode = true;
            world.run(&mut [&mut shooter, &mut other], 0.5);
        }
        // On automatic, all the while.
        shooter.keys.fire = true;
        shooter.keys.right = 1.0;
        other.keys.right = -1.0;
        world.run(&mut [&mut shooter, &mut other], 2.0);
        assert!(shooter.corrections(world.now) > 0);
        shooter.keys.fire = false;
        shooter.keys.right = 0.0;
        other.keys.right = 0.0;
        world.run(&mut [&mut shooter, &mut other], 2.0);

        let fired = shooter.game.own().unwrap().weapon().shots_fired();
        let on_server = world.server.weapon(shooter.id()).unwrap().shots_fired();
        assert!(fired >= 15, "{fired}");
        assert_eq!(fired, on_server);
        // One mark in the ground for each round, for the one who fired as
        // for the one who watched.
        let rounds = usize::try_from(fired).unwrap();
        for client in [&shooter, &other] {
            let shots = client.game.shots();
            assert_eq!(shots.marks().count(), rounds);
            assert!(shots.marks().all(|mark| mark.kind != MarkKind::Character));
            let length = world.settings.shooting.tracer_length;
            assert_eq!(shots.tracers(length).count(), 0);
        }
        assert_eq!(shooter.game.shots().tally(), HitTally::default());
    }

    #[test]
    fn with_no_latency_the_same_shots_give_the_same_hits() {
        for (test, distance) in [("fair_none_25", 25.0), ("fair_none_100", 100.0)] {
            let mut range = Range::new(test, distance, TargetPace::Sprinting, None);
            range.check_every_zone(4);
            // Hardly anything to compensate for: the delay the others are
            // drawn with and the reserve of intents.
            let compensation = *range.shooter.game.shots().compensation().unwrap();
            assert!(compensation.seconds < 0.15, "{compensation:?}");
            assert!(!compensation.is_cut);
        }
    }
}

mod matter {
    use coriolis_net::ShotOutcome;
    use coriolis_sim::projectile::PassageKind;

    use super::*;
    use crate::shots::{HitTally, ServedShot};

    /// How far in front of the panels the firing line is, in metres.
    const FIRING_DISTANCE: f32 = 10.0;

    /// How far in front of the middle of the plates rounds are fired at
    /// them from, in metres: from between the panels and the plates.
    const PLATE_FIRING_DISTANCE: f32 = 4.0;

    /// Rounds fired at each plate: enough for the draw of a ricochet to
    /// go both ways.
    const ROUNDS_PER_PLATE: usize = 5;

    /// How long a round is waited for after the trigger, in seconds: more
    /// than it takes any of them to end on the test ground.
    const FLIGHT_WAIT: f32 = 1.0;

    /// Fires one round at each of `targets` from `start`. Returns each
    /// round as the server flew it, and what the counters of the client
    /// say once all are judged.
    fn fired_at(
        test: &str,
        conditions: Option<LinkConditions>,
        start: StartPoint,
        targets: &[Vec3],
    ) -> (Vec<ServedShot>, HitTally) {
        let mut world = World::new(test, vec![start]);
        let mut shooter = world.client(conditions);
        world.run(&mut [&mut shooter], SETTLING_TIME);
        let mut served: Vec<ServedShot> = Vec::new();
        for target in targets {
            shooter.aim_at(*target);
            world.run(&mut [&mut shooter], 0.2);
            shooter.keys.fire = true;
            world.run(&mut [&mut shooter], 0.1);
            shooter.keys.fire = false;
            world.run(&mut [&mut shooter], FLIGHT_WAIT);
            let last = shooter.game.shots().last_served().unwrap().clone();
            // One pull, one round, and the server said how it ended.
            assert!(
                served
                    .last()
                    .is_none_or(|before| before.end.shot != last.end.shot),
                "the round fired at {target:?} has not ended"
            );
            served.push(last);
        }
        (served, shooter.game.shots().tally())
    }

    fn crossed_something(shot: &ServedShot) -> bool {
        shot.passages
            .iter()
            .any(|passage| matches!(passage.kind, PassageKind::Crossed { .. }))
    }

    fn bounced(shot: &ServedShot) -> bool {
        shot.passages
            .iter()
            .any(|passage| matches!(passage.kind, PassageKind::Bounced { .. }))
    }

    fn stayed_in_matter(shot: &ServedShot) -> bool {
        matches!(shot.end.outcome, ShotOutcome::Scenery { depth, .. } if depth > 0.0)
    }

    /// One round at each panel from the middle of the firing line: the
    /// client flies every one of them through what the server flies its
    /// own through.
    fn check_the_panels(test: &str, conditions: Option<LinkConditions>) {
        let ground = TestGround::generate();
        let targets: Vec<Vec3> = ground.panels().iter().map(|panel| panel.face).collect();
        let line = targets[0].y - FIRING_DISTANCE;
        let (served, tally) = fired_at(test, conditions, start_at(0.0, line, NORTH), &targets);
        assert_eq!(tally, HitTally::default());
        // Panels of every row are crossed, and some hold their round. From
        // the middle of the line the thickest ones are left through their
        // side: what each row does square on is judged by the tests of
        // the simulation.
        let crossed = served.iter().filter(|shot| crossed_something(shot)).count();
        let held = served.iter().filter(|shot| stayed_in_matter(shot)).count();
        let rows = ground.panel_surfaces().len();
        assert!(
            crossed >= rows,
            "{crossed} rounds of {} crossed",
            served.len()
        );
        assert!(held >= 2, "{held} rounds of {} stayed in", served.len());
    }

    /// Several rounds at each plate, from in front of those of one side
    /// then of the other: the draw of a ricochet falls the same way on
    /// the client and on the server.
    fn check_the_plates(test: &str, conditions: Option<LinkConditions>) {
        let ground = TestGround::generate();
        let mut all = Vec::new();
        for (side, name) in [(-1.0, "west"), (1.0, "east")] {
            let plates: Vec<Vec3> = ground
                .plates()
                .iter()
                .map(|plate| plate.middle)
                .filter(|middle| middle.x * side > 0.0)
                .collect();
            assert_eq!(plates.len(), 2);
            let start = start_at(
                f32::midpoint(plates[0].x, plates[1].x),
                plates[0].y.min(plates[1].y) - PLATE_FIRING_DISTANCE,
                NORTH,
            );
            let targets: Vec<Vec3> = plates
                .iter()
                .flat_map(|plate| [*plate; ROUNDS_PER_PLATE])
                .collect();
            let (served, tally) = fired_at(&format!("{test}_{name}"), conditions, start, &targets);
            assert_eq!(tally, HitTally::default(), "{name}");
            all.extend(served);
        }
        let bounces = all.iter().filter(|shot| bounced(shot)).count();
        let held = all.iter().filter(|shot| stayed_in_matter(shot)).count();
        assert!(bounces >= 2, "{bounces} rounds of {} bounced", all.len());
        assert!(held >= 2, "{held} rounds of {} stayed in", all.len());
    }

    #[test]
    fn with_no_latency_rounds_go_through_the_panels_as_on_the_server() {
        check_the_panels("panels_direct", None);
    }

    #[test]
    fn on_the_normal_tier_rounds_go_through_the_panels_as_on_the_server() {
        check_the_panels("panels_normal", Some(NORMAL_TIER));
    }

    #[test]
    fn with_no_latency_rounds_bounce_off_the_plates_as_on_the_server() {
        check_the_plates("plates_direct", None);
    }

    #[test]
    fn on_the_normal_tier_rounds_bounce_off_the_plates_as_on_the_server() {
        check_the_plates("plates_normal", Some(NORMAL_TIER));
    }
}
