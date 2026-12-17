//! The client's side of a raid: its connection to the server, what it sends
//! and what it knows of the players.
//!
//! The client decides nothing about the characters. It sends what the keys
//! ask, and draws what the server answers.

use std::num::NonZeroU32;
use std::time::Instant;

use coriolis_core::data::parse_record;
use coriolis_core::math::ViewAngles;
use coriolis_net::{
    ClientConnection, ConnectionSettings, ConnectionState, IntentSender, LinkStats, PeerAddress,
    PlayerId, RandomnessError, ServerMessage, ServerStats, Snapshot, Transport,
};
use coriolis_sim::MovementTuning;
use coriolis_sim::character::MovementIntent;

use crate::input::turned_by_mouse;
use crate::replica::{Replica, Update};
use crate::settings::ViewSettings;

/// Half of the step numbers there are. Step numbers wrap around: a number
/// is newer than another when it is less than this far ahead of it.
const HALF_OF_STEP_NUMBERS: u32 = u32::MAX / 2;

/// Whether step number `step` comes after step number `other`.
fn is_newer(step: u32, other: u32) -> bool {
    step != other && step.wrapping_sub(other) < HALF_OF_STEP_NUMBERS
}

/// The movement values the server uses.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ServerTuning {
    /// Number the server gave these values; it changes when they do.
    pub(crate) revision: u32,
    /// The values.
    pub(crate) values: MovementTuning,
}

/// The players as the server last described them.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Players {
    /// Step of the server this describes.
    step: u32,
    /// Number of times the server had put the client's character somewhere
    /// at that step.
    placement_count: u16,
    /// The server's health.
    pub(crate) server_stats: ServerStats,
    /// The client's own character.
    pub(crate) own: Replica,
    /// The characters of the other players.
    pub(crate) others: Vec<(PlayerId, Replica)>,
}

/// A connection to a server and what came through it.
pub(crate) struct Game {
    connection: ClientConnection,
    sender: IntentSender,
    tuning: Option<ServerTuning>,
    /// Revision of the latest movement values that could not be read.
    unreadable_tuning: Option<u32>,
    /// Number of times the user asked to return to a start point.
    return_requests: u16,
    /// Direction the user looks in.
    view: ViewAngles,
    players: Option<Players>,
}

impl Game {
    /// Starts connecting to `server`.
    pub(crate) fn connect(
        transport: Box<dyn Transport>,
        server: PeerAddress,
        settings: ConnectionSettings,
        now: Instant,
    ) -> Result<Self, RandomnessError> {
        Ok(Self {
            connection: ClientConnection::connect(transport, server, settings, now)?,
            sender: IntentSender::new(),
            tuning: None,
            unreadable_tuning: None,
            return_requests: 0,
            view: ViewAngles::default(),
            players: None,
        })
    }

    /// Where the connection stands.
    pub(crate) fn state(&self) -> &ConnectionState {
        self.connection.state()
    }

    /// The number the server gave this client, and the server's simulation
    /// rate, once connected.
    pub(crate) fn admission(&self) -> Option<(PlayerId, NonZeroU32)> {
        let ConnectionState::Connected {
            player,
            steps_per_second,
        } = *self.connection.state()
        else {
            return None;
        };
        Some((player, NonZeroU32::new(u32::from(steps_per_second))?))
    }

    /// What is known of the link to the server.
    pub(crate) fn link_stats(&mut self, now: Instant) -> Option<LinkStats> {
        self.connection.stats(now)
    }

    /// The movement values the server uses, once received.
    pub(crate) fn tuning(&self) -> Option<&ServerTuning> {
        self.tuning.as_ref()
    }

    /// The players, once the server described them.
    pub(crate) fn players(&self) -> Option<&Players> {
        self.players.as_ref()
    }

    /// Direction the user looks in.
    pub(crate) fn view(&self) -> ViewAngles {
        self.view
    }

    /// Turns the view by a mouse movement.
    pub(crate) fn look(&mut self, mouse_delta: (f32, f32), sensitivity: f32) {
        self.view = turned_by_mouse(self.view, mouse_delta, sensitivity);
    }

    /// Asks the server to put the character back at a start point. The
    /// server decides; the request leaves with the next intents.
    pub(crate) fn request_return_to_start(&mut self) {
        self.return_requests = self.return_requests.wrapping_add(1);
    }

    /// Sends what the user asks of the character for one simulation step,
    /// after the intents of the `repeats` steps before it.
    pub(crate) fn send_intent(&mut self, intent: MovementIntent, repeats: usize, now: Instant) {
        if self.admission().is_none() {
            return;
        }
        let tuning_revision = self.tuning.as_ref().map_or(0, |tuning| tuning.revision);
        let message = self
            .sender
            .message(intent, repeats, tuning_revision, self.return_requests);
        self.connection.send(message, now);
    }

    /// Reads what the server sent.
    pub(crate) fn receive(&mut self, view: ViewSettings, now: Instant) {
        for message in self.connection.poll(now) {
            match message {
                ServerMessage::Tuning { revision, text } => self.receive_tuning(revision, &text),
                ServerMessage::Snapshot(snapshot) => self.receive_snapshot(&snapshot, view, now),
            }
        }
    }

    /// Tells the server the client leaves.
    pub(crate) fn close(&mut self, now: Instant) {
        self.connection.close(now);
    }

    fn receive_tuning(&mut self, revision: u32, text: &str) {
        match parse_record(text) {
            Ok(values) => self.tuning = Some(ServerTuning { revision, values }),
            Err(error) => {
                // The server sends them again until they are acknowledged:
                // one line is enough.
                if self.unreadable_tuning.replace(revision) != Some(revision) {
                    tracing::error!("the server's movement values cannot be read: {error}");
                }
            }
        }
    }

    fn receive_snapshot(&mut self, snapshot: &Snapshot, view: ViewSettings, now: Instant) {
        // Without the movement values nothing says how tall a character is.
        let (Some(tuning), Some((own_id, steps_per_second))) = (&self.tuning, self.admission())
        else {
            return;
        };
        let Some(own) = snapshot
            .players
            .iter()
            .find(|player| player.player == own_id)
        else {
            return;
        };
        let Some(players) = &mut self.players else {
            self.view = snapshot.placement.view;
            self.players = Some(Players {
                step: snapshot.step,
                placement_count: snapshot.placement.count,
                server_stats: snapshot.stats,
                own: Replica::new(own, &tuning.values, now),
                others: snapshot
                    .players
                    .iter()
                    .filter(|player| player.player != own_id)
                    .map(|player| (player.player, Replica::new(player, &tuning.values, now)))
                    .collect(),
            });
            return;
        };
        if !is_newer(snapshot.step, players.step) {
            return;
        }
        let steps = u16::try_from(snapshot.step.wrapping_sub(players.step)).unwrap_or(u16::MAX);
        #[expect(
            clippy::cast_precision_loss,
            reason = "simulation rates are far below what a float counts exactly"
        )]
        let step_seconds = (steps_per_second.get() as f32).recip();
        let is_placed = snapshot.placement.count != players.placement_count;
        if is_placed {
            self.view = snapshot.placement.view;
        }
        let update = Update {
            tuning: &tuning.values,
            seconds: f32::from(steps) * step_seconds,
            is_placed,
            view,
            now,
        };
        players.step = snapshot.step;
        players.placement_count = snapshot.placement.count;
        players.server_stats = snapshot.stats;
        players.own.update(own, &update);

        let moved = Update {
            is_placed: false,
            ..update
        };
        let mut others = Vec::with_capacity(snapshot.players.len());
        for player in snapshot
            .players
            .iter()
            .filter(|player| player.player != own_id)
        {
            let known = players
                .others
                .iter()
                .position(|(id, _)| *id == player.player);
            let replica = match known {
                Some(index) => {
                    let (_, mut replica) = players.others.swap_remove(index);
                    replica.update(player, &moved);
                    replica
                }
                None => Replica::new(player, &tuning.values, now),
            };
            others.push((player.player, replica));
        }
        players.others = others;
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use coriolis_net::{ConnectionFailure, MemoryNetwork, RefusalReason};
    use coriolis_server::{BUILT_IN_SETTINGS, Server, ServerSettings, start_on_test_ground};

    use super::*;
    use crate::settings::{self, ClientSettings};

    const STEP: Duration = Duration::from_nanos(1_000_000_000 / 60);
    const REPEATS: usize = 2;

    /// A server on the test ground and the clock of the test.
    struct Raid {
        network: MemoryNetwork,
        server: Server,
        address: PeerAddress,
        now: Instant,
        settings: ClientSettings,
    }

    impl Raid {
        fn new(max_players: usize) -> Self {
            let network = MemoryNetwork::new();
            let transport = network.endpoint();
            let address = transport.address();
            let server_settings = ServerSettings {
                max_players,
                ..parse_record(BUILT_IN_SETTINGS).unwrap()
            };
            Self {
                server: start_on_test_ground(Box::new(transport), server_settings).unwrap(),
                network,
                address,
                now: Instant::now(),
                settings: parse_record(settings::BUILT_IN_SETTINGS).unwrap(),
            }
        }

        fn game(&self) -> Game {
            Game::connect(
                Box::new(self.network.endpoint()),
                self.address,
                self.settings.network.connection(),
                self.now,
            )
            .unwrap()
        }

        /// Runs one step with the same intent for every game.
        fn step(&mut self, games: &mut [&mut Game], intent: MovementIntent) {
            for game in games.iter_mut() {
                let intent = MovementIntent {
                    view: game.view(),
                    ..intent
                };
                game.send_intent(intent, REPEATS, self.now);
            }
            self.now += STEP;
            self.server.step(self.now);
            for game in games.iter_mut() {
                game.receive(self.settings.view, self.now);
            }
        }

        fn run(&mut self, games: &mut [&mut Game], intent: MovementIntent, steps: usize) {
            for _ in 0..steps {
                self.step(games, intent);
            }
        }
    }

    fn walking() -> MovementIntent {
        MovementIntent {
            forward: 1.0,
            ..MovementIntent::default()
        }
    }

    #[test]
    fn step_numbers_are_compared_across_their_wrap_around() {
        assert!(is_newer(5, 4));
        assert!(!is_newer(4, 5));
        assert!(!is_newer(4, 4));
        assert!(is_newer(2, u32::MAX - 1));
        assert!(!is_newer(u32::MAX - 1, 2));
    }

    #[test]
    fn a_game_receives_the_values_and_its_character_then_moves_by_the_server() {
        let mut raid = Raid::new(16);
        let mut game = raid.game();
        assert!(game.players().is_none());
        raid.run(&mut [&mut game], MovementIntent::default(), 10);
        assert!(game.admission().is_some());
        assert_eq!(game.tuning().unwrap().revision, 1);
        let start = game.players().unwrap().own.state().position;
        assert!(game.players().unwrap().others.is_empty());

        raid.run(&mut [&mut game], walking(), 60);
        let players = game.players().unwrap();
        let walked = players.own.state().position.y - start.y;
        assert!(walked > 3.0, "{walked}");
        // What is drawn ends where the server says the character is.
        let drawn = players
            .own
            .drawn_at(raid.now + Duration::from_secs(1), 0.02);
        assert_eq!(drawn.bottom, players.own.state().position);
    }

    #[test]
    fn two_games_see_each_other_come_look_around_and_leave() {
        let mut raid = Raid::new(16);
        let (mut first, mut second) = (raid.game(), raid.game());
        raid.run(
            &mut [&mut first, &mut second],
            MovementIntent::default(),
            10,
        );
        second.look((-300.0, 50.0), 0.002);
        raid.run(&mut [&mut first, &mut second], MovementIntent::default(), 3);
        let (second_id, _) = second.admission().unwrap();
        let others = &first.players().unwrap().others;
        assert_eq!(others.len(), 1);
        assert_eq!(others[0].0, second_id);
        assert_eq!(others[0].1.view(), second.view());
        assert_eq!(others[0].1.state(), second.players().unwrap().own.state());

        second.close(raid.now);
        raid.run(&mut [&mut first], MovementIntent::default(), 2);
        assert!(first.players().unwrap().others.is_empty());
    }

    #[test]
    fn returning_to_start_is_asked_and_the_server_says_where_to_look() {
        let mut raid = Raid::new(16);
        let mut game = raid.game();
        raid.run(&mut [&mut game], MovementIntent::default(), 10);
        let start = game.players().unwrap().own.state().position;
        let start_view = game.view();
        game.look((400.0, 0.0), 0.002);
        raid.run(&mut [&mut game], walking(), 60);
        assert!(game.players().unwrap().own.state().position.distance(start) > 2.0);
        assert_ne!(game.view(), start_view);

        game.request_return_to_start();
        let far = game.players().unwrap().own.state().position;
        let mut steps = 0;
        while game.players().unwrap().own.state().position == far {
            raid.step(&mut [&mut game], MovementIntent::default());
            steps += 1;
            assert!(steps <= 3, "the server did not answer the request");
        }
        let players = game.players().unwrap();
        let placed = players.own.state().position;
        assert!(placed.distance(start) < 0.01);
        assert_eq!(game.view(), start_view);
        // Placed, not moved: it is drawn there at once.
        assert_eq!(players.own.drawn_at(raid.now, 0.02).bottom, placed);
    }

    #[test]
    fn a_refused_game_knows_why() {
        let mut raid = Raid::new(1);
        let (mut admitted, mut refused) = (raid.game(), raid.game());
        raid.run(&mut [&mut admitted], MovementIntent::default(), 5);
        raid.run(&mut [&mut refused], MovementIntent::default(), 5);
        assert_eq!(
            *refused.state(),
            ConnectionState::Failed(ConnectionFailure::Refused(RefusalReason::ServerFull))
        );
        assert!(refused.players().is_none());
    }
}
