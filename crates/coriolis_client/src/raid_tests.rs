//! A real server and real games over the in-memory transport, on a clock
//! the test advances itself, with the bad-connection simulator in between.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use coriolis_core::data::{WatchedRecord, parse_record};
use coriolis_core::math::{StartPoint, Vec3, ViewAngles};
use coriolis_net::{LinkConditions, MemoryNetwork, PeerAddress, PlayerId};
use coriolis_physics::StaticCollisionWorld;
use coriolis_samples::TestGround;
use coriolis_server::{BUILT_IN_MOVEMENT, Scene, Server, ServerConfig, ServerSettings};
use coriolis_sim::DEFAULT_STEPS_PER_SECOND;
use coriolis_sim::character::{CharacterState, MovementIntent};

use crate::game::Game;
use crate::settings::{BUILT_IN_SETTINGS, ClientSettings};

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
        let network = MemoryNetwork::new();
        let transport = network.endpoint();
        let address = transport.address();
        let directory = std::env::temp_dir().join("coriolis_client_tests");
        fs::create_dir_all(&directory).unwrap();
        let movement_path = directory.join(format!("{test}.ron"));
        fs::write(&movement_path, BUILT_IN_MOVEMENT).unwrap();
        let ground = TestGround::generate();
        let server = Server::new(
            Box::new(transport),
            ServerConfig {
                settings,
                movement: WatchedRecord::open(
                    &movement_path,
                    parse_record(BUILT_IN_MOVEMENT).unwrap(),
                ),
                scene: Scene::new(ground.solids(), starts, ground.fall_limit()).unwrap(),
                steps_per_second: DEFAULT_STEPS_PER_SECOND,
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
            movement_path,
            clients: 0,
        }
    }

    /// A game that starts connecting, through a simulator in the given
    /// state.
    pub(crate) fn client(&mut self, conditions: Option<LinkConditions>) -> Client {
        self.clients += 1;
        let ground = TestGround::generate();
        let game = Game::connect(
            Box::new(self.network.endpoint()),
            self.address,
            self.settings.network.connection(),
            Box::new(StaticCollisionWorld::new(ground.solids()).unwrap()),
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
    use coriolis_net::{ConnectionFailure, ConnectionState, RefusalReason};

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
        let own = client.game.own().unwrap();
        assert_eq!(own.state(), own.confirmed());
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
