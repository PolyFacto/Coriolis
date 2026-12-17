//! The authoritative server: it admits players, advances their characters
//! at a fixed rate and tells every client what happened.

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use coriolis_core::data::{DataError, ReloadStatus, WatchedRecord, record_text};
use coriolis_core::ecs::{Entity, Schedule, World};
use coriolis_net::{
    ClientMessage, EndpointSettings, LeaveReason, MAX_TUNING_TEXT_LENGTH, PlayerId, PlayerSnapshot,
    ServerEndpoint, ServerEvent, ServerMessage, ServerStats, Snapshot, Transport, Version,
};
use coriolis_sim::character::CharacterState;
use coriolis_sim::{FixedStepClock, MovementTuning};
use thiserror::Error;

use crate::scene::Scene;
use crate::settings::ServerSettings;
use crate::simulation::{self, IntentQueue, Placed, Simulation, View};

/// Time between two sendings of the movement values to a client that has
/// not said it received them.
const TUNING_RESEND_INTERVAL: Duration = Duration::from_millis(250);

/// Time over which the server measures its own health for the clients.
const STATS_WINDOW: Duration = Duration::from_secs(1);

/// Reason a server could not be started.
#[derive(Debug, Error)]
pub enum ServerError {
    /// The movement values cannot be handed to clients.
    #[error("the movement values cannot be sent to clients: {0}")]
    Tuning(#[from] TuningError),
    /// The simulation rate does not fit what a packet can tell a client.
    #[error("{0} steps per second is more than a client can be told")]
    StepRate(NonZeroU32),
}

/// Reason movement values cannot be handed to clients.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TuningError {
    /// They could not be written as text.
    #[error(transparent)]
    Unwritable(#[from] DataError),
    /// Their text does not fit in one packet.
    #[error("their text is {0} bytes long, more than one packet carries")]
    TooLong(usize),
}

/// What a server is built from.
pub struct ServerConfig {
    /// The settings read from the server's data file.
    pub settings: ServerSettings,
    /// The movement values and the file they are kept in step with.
    pub movement: WatchedRecord<MovementTuning>,
    /// The place to simulate.
    pub scene: Scene,
    /// Simulation rate.
    pub steps_per_second: NonZeroU32,
}

/// What the server remembers of a player besides its character.
#[derive(Debug)]
struct Seat {
    entity: Entity,
    /// Revision of the movement values the client said it received.
    tuning_acked: u32,
    /// Revision of the movement values last sent to it, and when.
    tuning_sent: Option<(u32, Instant)>,
    /// Number of return-to-start requests the client had made when the
    /// server last looked.
    return_requests: Option<u16>,
}

/// Steps counted over a stretch of time.
#[derive(Debug, Clone, Copy)]
struct Tally {
    since: Instant,
    steps: f32,
    compute_time: Duration,
    worst_lateness: Duration,
}

impl Tally {
    fn starting(now: Instant) -> Self {
        Self {
            since: now,
            steps: 0.0,
            compute_time: Duration::ZERO,
            worst_lateness: Duration::ZERO,
        }
    }

    fn count_step(&mut self, compute_time: Duration) {
        self.steps += 1.0;
        self.compute_time += compute_time;
    }

    /// The health measured since the tally started.
    fn stats(&self, now: Instant) -> ServerStats {
        let elapsed = now.saturating_duration_since(self.since).as_secs_f32();
        ServerStats {
            step_time: if self.steps > 0.0 {
                self.compute_time.div_f32(self.steps)
            } else {
                Duration::ZERO
            },
            steps_per_second: if elapsed > 0.0 {
                self.steps / elapsed
            } else {
                0.0
            },
        }
    }
}

/// An authoritative server and the players connected to it.
pub struct Server {
    endpoint: ServerEndpoint,
    world: World,
    schedule: Schedule<Simulation>,
    simulation: Simulation,
    seats: HashMap<PlayerId, Seat>,
    settings: ServerSettings,
    movement: WatchedRecord<MovementTuning>,
    /// The movement values in use, as sent to clients, and their revision.
    tuning_text: String,
    tuning_revision: u32,
    step_duration: Duration,
    step: u32,
    /// The health told to clients, and the tally it will next come from.
    stats: ServerStats,
    stats_tally: Option<Tally>,
    /// What the next summary line will report.
    summary_tally: Option<Tally>,
}

impl Server {
    /// A server with no player, listening on `transport`.
    ///
    /// # Errors
    ///
    /// Fails when the movement values cannot be sent to clients or when the
    /// simulation rate is beyond what the protocol can express.
    pub fn new(transport: Box<dyn Transport>, config: ServerConfig) -> Result<Self, ServerError> {
        let steps_per_second = u16::try_from(config.steps_per_second.get())
            .map_err(|_| ServerError::StepRate(config.steps_per_second))?;
        let step_duration = FixedStepClock::new(config.steps_per_second).step();
        let tuning = config.movement.value().clone();
        let tuning_text = tuning_text(&tuning)?;
        let endpoint = ServerEndpoint::new(
            transport,
            EndpointSettings {
                max_players: config.settings.max_players,
                silence_timeout: config.settings.silence_timeout(),
                steps_per_second,
                version: Version::current(),
            },
        );
        Ok(Self {
            endpoint,
            world: World::new(),
            schedule: simulation::schedule(),
            simulation: Simulation::new(
                tuning,
                config.scene,
                step_duration.as_secs_f32(),
                config.settings.intent_repeat_limit,
            ),
            seats: HashMap::new(),
            settings: config.settings,
            movement: config.movement,
            tuning_text,
            tuning_revision: 1,
            step_duration,
            step: 0,
            stats: ServerStats::default(),
            stats_tally: None,
            summary_tally: None,
        })
    }

    /// Simulated time covered by one step.
    #[must_use]
    pub fn step_duration(&self) -> Duration {
        self.step_duration
    }

    /// Number of players connected.
    #[must_use]
    pub fn player_count(&self) -> usize {
        self.seats.len()
    }

    /// The character of a player.
    #[must_use]
    pub fn character(&self, player: PlayerId) -> Option<&CharacterState> {
        self.world.get(self.seats.get(&player)?.entity)
    }

    /// The movement values in use.
    #[must_use]
    pub fn tuning(&self) -> &MovementTuning {
        &self.simulation.tuning
    }

    /// Outcome of the latest attempts to read the movement file.
    #[must_use]
    pub fn movement_status(&self) -> &ReloadStatus {
        self.movement.status()
    }

    /// Tells the server how late it was woken up for the step it is about
    /// to run, for the summary line.
    pub fn note_lateness(&mut self, lateness: Duration) {
        if let Some(tally) = &mut self.summary_tally {
            tally.worst_lateness = tally.worst_lateness.max(lateness);
        }
    }

    /// Runs one simulation step: applies the data file if it changed, reads
    /// what clients sent, advances every character by exactly one step and
    /// sends the outcome to every client.
    ///
    /// `now` is the time of the step. Arrivals, silences and resendings are
    /// judged against it, so that tests can run a server on a clock of their
    /// own; only the cost of the step itself is measured on the real clock.
    pub fn step(&mut self, now: Instant) {
        let started = Instant::now();
        self.apply_movement_file();
        for event in self.endpoint.poll(now) {
            self.handle(event);
        }
        self.schedule.run(&mut self.world, &mut self.simulation);
        self.step = self.step.wrapping_add(1);
        self.send_to_everyone(now);
        self.measure(started.elapsed(), now);
    }

    /// Takes the movement values from their file when it changed. Values
    /// that cannot be sent to clients are not used by the server either.
    fn apply_movement_file(&mut self) {
        let error_before = self.movement.status().last_error.clone();
        if !self.movement.poll() {
            let error = &self.movement.status().last_error;
            if let (Some(error), true) = (error, *error != error_before) {
                tracing::warn!("{} is not applied: {error}", self.movement.path().display());
            }
            return;
        }
        match tuning_text(self.movement.value()) {
            Ok(text) => {
                self.simulation.tuning = self.movement.value().clone();
                self.tuning_text = text;
                self.tuning_revision = self.tuning_revision.wrapping_add(1).max(1);
                tracing::info!(
                    "movement values reloaded from {}",
                    self.movement.path().display()
                );
            }
            Err(error) => tracing::error!("the new movement values are not used: {error}"),
        }
    }

    fn handle(&mut self, event: ServerEvent) {
        match event {
            ServerEvent::Joined { player, address } => {
                let entity = simulation::spawn_character(&mut self.world, &mut self.simulation);
                self.seats.insert(
                    player,
                    Seat {
                        entity,
                        tuning_acked: 0,
                        tuning_sent: None,
                        return_requests: None,
                    },
                );
                tracing::info!(
                    "{player} arrived from {address} ({} connected)",
                    self.seats.len()
                );
            }
            ServerEvent::Left {
                player,
                address,
                reason,
            } => {
                if let Some(seat) = self.seats.remove(&player) {
                    self.world.despawn(seat.entity);
                }
                let reason = match reason {
                    LeaveReason::Closed => "it closed",
                    LeaveReason::Silent => "nothing was heard from it for too long",
                    LeaveReason::Reconnected => "the same address connected again",
                };
                tracing::info!(
                    "{player} from {address} left: {reason} ({} connected)",
                    self.seats.len()
                );
            }
            ServerEvent::Refused { address, reason } => {
                tracing::info!("{address} was refused: {reason}");
            }
            ServerEvent::Received { player, message } => self.receive(player, &message),
        }
    }

    fn receive(&mut self, player: PlayerId, message: &ClientMessage) {
        let ClientMessage::Intents {
            newest,
            intents,
            tuning_revision,
            return_requests,
        } = message
        else {
            return;
        };
        let Some(seat) = self.seats.get_mut(&player) else {
            return;
        };
        seat.tuning_acked = *tuning_revision;
        let asked_to_return = seat
            .return_requests
            .replace(*return_requests)
            .is_some_and(|seen| seen != *return_requests);
        let entity = seat.entity;
        if let Some(queue) = self.world.get_mut::<IntentQueue>(entity) {
            queue.receive(*newest, intents, self.settings.intent_queue_length);
        }
        if asked_to_return && self.settings.allow_development_requests {
            self.simulation.place_at_start(&mut self.world, entity);
        }
    }

    /// Sends every client the state of every player, and the movement
    /// values to those that do not have the current ones yet.
    fn send_to_everyone(&mut self, now: Instant) {
        let players: Vec<PlayerSnapshot> = self
            .seats
            .iter()
            .filter_map(|(player, seat)| {
                Some(PlayerSnapshot {
                    player: *player,
                    state: *self.world.get::<CharacterState>(seat.entity)?,
                    view: self.world.get::<View>(seat.entity)?.0,
                })
            })
            .collect();
        for (player, seat) in &mut self.seats {
            let needs_tuning = seat.tuning_acked != self.tuning_revision
                && seat.tuning_sent.is_none_or(|(revision, sent_at)| {
                    revision != self.tuning_revision
                        || now.saturating_duration_since(sent_at) >= TUNING_RESEND_INTERVAL
                });
            if needs_tuning {
                seat.tuning_sent = Some((self.tuning_revision, now));
                let tuning = ServerMessage::Tuning {
                    revision: self.tuning_revision,
                    text: self.tuning_text.clone(),
                };
                self.endpoint.send(*player, tuning, now);
            }
            let (Some(placed), Some(queue)) = (
                self.world.get::<Placed>(seat.entity),
                self.world.get::<IntentQueue>(seat.entity),
            ) else {
                continue;
            };
            let snapshot = ServerMessage::Snapshot(Snapshot {
                step: self.step,
                stats: self.stats,
                placement: placed.0,
                intents: queue.ack(),
                players: players.clone(),
            });
            self.endpoint.send(*player, snapshot, now);
        }
    }

    /// Counts the step that just ran, and writes the summary line when one
    /// is due.
    fn measure(&mut self, compute_time: Duration, now: Instant) {
        let stats_tally = self.stats_tally.get_or_insert_with(|| Tally::starting(now));
        stats_tally.count_step(compute_time);
        if now.saturating_duration_since(stats_tally.since) >= STATS_WINDOW {
            self.stats = stats_tally.stats(now);
            self.stats_tally = Some(Tally::starting(now));
        }

        let summary_tally = self
            .summary_tally
            .get_or_insert_with(|| Tally::starting(now));
        summary_tally.count_step(compute_time);
        if now.saturating_duration_since(summary_tally.since) >= self.settings.summary_interval() {
            let stats = summary_tally.stats(now);
            tracing::info!(
                "{} connected, {:.1} steps per second, {:.3} ms per step, woken up at most {:.2} ms late",
                self.seats.len(),
                stats.steps_per_second,
                stats.step_time.as_secs_f64() * 1000.0,
                summary_tally.worst_lateness.as_secs_f64() * 1000.0,
            );
            self.summary_tally = Some(Tally::starting(now));
        }
    }
}

/// The text that hands movement values to clients.
fn tuning_text(tuning: &MovementTuning) -> Result<String, TuningError> {
    let text = record_text(tuning)?;
    if text.len() > MAX_TUNING_TEXT_LENGTH {
        return Err(TuningError::TooLong(text.len()));
    }
    Ok(text)
}
