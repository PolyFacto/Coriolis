//! The authoritative server: it admits players, advances their characters
//! at a fixed rate and tells every client what happened.

use std::collections::HashMap;
use std::mem;
use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use coriolis_core::content::{MapSettings, MaterialFiles, PlacedCollision};
use coriolis_core::data::{
    DataError, InvalidValue, Record, ReloadStatus, WatchedRecord, record_text, written_field,
};
use coriolis_core::ecs::{Entity, Schedule, World};
use coriolis_core::fingerprint::Fingerprint;
use coriolis_net::{
    CharacterId, CharacterSnapshot, ClientMessage, EndpointSettings, EventOutbox, LeaveReason,
    MAX_TUNING_PARTS, MAX_TUNING_TEXT_LENGTH, PlayerId, PlayerSnapshot, RaidEvent, ServerEndpoint,
    ServerEvent, ServerMessage, ServerStats, Snapshot, Transport, TuningPart, TuningRecord,
    Version,
};
use coriolis_sim::character::CharacterState;
use coriolis_sim::clock::{ClockSetting, WorldClock, WorldTime};
use coriolis_sim::surface::SurfaceTypes;
use coriolis_sim::weapon::WeaponState;
use coriolis_sim::{
    FixedStepClock, LightSwitch, LightSwitches, LightingTuning, MovementTuning, Shooting,
    ShootingTuning, VisibilityTuning,
};
use serde::Serialize;
use thiserror::Error;

use crate::rules::Rules;
use crate::scene::{Scene, SceneError};
use crate::settings::{ClockFile, ServerSettings};
use crate::simulation::{
    self, Environment, IntentQueue, Link, Placed, RewindLimits, Simulation, SimulationParts, View,
};

/// Time between two sendings of tuning values to a client that has not said
/// it received them. Events wait as long before the time an answer takes to
/// come back from the client is known.
const RESEND_INTERVAL: Duration = Duration::from_millis(250);

/// An event the client has not reported is sent again after this many
/// times the time an answer takes to come back from it.
const EVENT_RESEND_PINGS: u32 = 2;

/// Shortest time before an event is sent again, so that the few steps a
/// report takes to leave the client do not count as a loss.
const EVENT_RESEND_MINIMUM: Duration = Duration::from_millis(100);

/// Most packets of events sent to one client in one step. What does not
/// fit waits for the next step.
const MAX_EVENT_PACKETS_PER_STEP: usize = 4;

/// Time over which the server measures its own health for the clients.
const STATS_WINDOW: Duration = Duration::from_secs(1);

/// Minutes in an hour, for the requests that move the world's clock.
const MINUTES_PER_HOUR: f64 = 60.0;

/// Reason a server could not be started.
#[derive(Debug, Error)]
pub enum ServerError {
    /// Tuning values cannot be used or handed to clients.
    #[error("the {record} values cannot be used: {error}")]
    Tuning {
        /// Which values.
        record: TuningRecord,
        /// What is wrong with them.
        error: TuningError,
    },
    /// The simulation rate does not fit what a packet can tell a client.
    #[error("{0} steps per second is more than a client can be told")]
    StepRate(NonZeroU32),
    /// The scene cannot be collided against with the surface types of the
    /// list.
    #[error(transparent)]
    Scene(#[from] SceneError),
}

/// Reason tuning values cannot be used or handed to clients.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TuningError {
    /// A value cannot be used.
    #[error("{} must {requirement}", written_field(field, *.element))]
    Invalid {
        /// Name of the field.
        field: &'static str,
        /// When the first name of `field` is a list, the place in it of
        /// the element that holds the value.
        element: Option<usize>,
        /// What the value must satisfy.
        requirement: String,
    },
    /// They could not be written as text.
    #[error(transparent)]
    Unwritable(#[from] DataError),
    /// Their text does not fit in the packets that carry a set of values.
    #[error("their text is {0} bytes long, more than {MAX_TUNING_PARTS} packets carry")]
    TooLong(usize),
}

impl From<InvalidValue> for TuningError {
    fn from(invalid: InvalidValue) -> Self {
        Self::Invalid {
            field: invalid.field,
            element: invalid.element,
            requirement: invalid.requirement,
        }
    }
}

/// What a server is built from.
pub struct ServerConfig {
    /// The settings read from the server's data file. The world's clock
    /// starts as their `clock` block says.
    pub settings: ServerSettings,
    /// The movement values and the file they are kept in step with.
    pub movement: WatchedRecord<MovementTuning>,
    /// The shooting values and the file they are kept in step with.
    pub shooting: WatchedRecord<ShootingTuning>,
    /// The list of surface types, with what each does to a round, and the
    /// file it is kept in step with.
    pub surfaces: WatchedRecord<SurfaceTypes>,
    /// What may be left out of the picture when it looks small and far,
    /// the same for every client, and the file it is kept in step with.
    pub visibility: WatchedRecord<VisibilityTuning>,
    /// The values of exposure, bloom and shadows, the same for every
    /// client, and the file they are kept in step with.
    pub lighting: WatchedRecord<LightingTuning>,
    /// Where on Earth the map of the scene lies: with the world's clock,
    /// what places the sun, for the rules that switch lights by it.
    pub map: MapSettings,
    /// The `clock` block of the settings file, for a server that sets its
    /// clock again whenever that block is saved changed, as the sample
    /// scenes do; none for a game that sets the clock through
    /// [`Server::set_clock`] only.
    pub clock_file: Option<WatchedRecord<ClockFile>>,
    /// The place to simulate.
    pub scene: Scene,
    /// Simulation rate.
    pub steps_per_second: NonZeroU32,
    /// What the game adds to the simulation.
    pub rules: Box<dyn Rules>,
    /// What the spread of shots is drawn from: the same seed gives the same
    /// shots.
    pub random_seed: u64,
    /// What the draws of ricochets come from, told to every client so that
    /// each computes them as the server does. It is another number than
    /// `random_seed`, which no client may know.
    pub raid_seed: u64,
}

/// One set of tuning values as clients are sent it.
#[derive(Debug)]
struct SharedValues {
    /// The text of the values, of at most [`MAX_TUNING_TEXT_LENGTH`]
    /// bytes: see [`tuning_text`].
    text: String,
    /// Number of this version of the values; never zero.
    revision: u32,
}

impl SharedValues {
    fn new(text: String) -> Self {
        Self { text, revision: 1 }
    }

    fn replace(&mut self, text: String) {
        self.text = text;
        self.revision = self.revision.wrapping_add(1).max(1);
    }

    /// The packets that carry the values to a client.
    fn parts(&self, record: TuningRecord) -> Vec<TuningPart> {
        // The text was measured when it was made: it is always cut.
        TuningPart::cut(record, self.revision, &self.text).unwrap_or_default()
    }
}

/// The events of a player who just arrived: what the server collides
/// against, which every client is told first, then the world's clock and
/// every switch of the lights.
fn arrival_told(scenery: Fingerprint, clock: WorldClock, switches: &LightSwitches) -> EventOutbox {
    let mut events = EventOutbox::new();
    events.push(RaidEvent::Scenery(scenery));
    events.push(RaidEvent::Clock(clock));
    for told in RaidEvent::switches(switches) {
        events.push(told);
    }
    events
}

/// What the server remembers of a player besides its character.
#[derive(Debug)]
struct Seat {
    entity: Entity,
    /// Revision of each set of tuning values the client said it received.
    tuning_acked: [u32; TuningRecord::ALL.len()],
    /// Revision of each set of tuning values last sent to it, and when.
    tuning_sent: [Option<(u32, Instant)>; TuningRecord::ALL.len()],
    /// The events it has not reported yet.
    events: EventOutbox,
    /// Number of return-to-start requests the client had made when the
    /// server last looked.
    return_requests: Option<u16>,
    /// The minutes the client had asked to move the clock by, in all, when
    /// the server last looked.
    clock_scroll: Option<u16>,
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
    shooting: WatchedRecord<ShootingTuning>,
    surfaces: WatchedRecord<SurfaceTypes>,
    visibility: WatchedRecord<VisibilityTuning>,
    lighting: WatchedRecord<LightingTuning>,
    clock_file: Option<WatchedRecord<ClockFile>>,
    /// The tuning values in use as sent to clients, in the order of
    /// [`TuningRecord::ALL`].
    shared: [SharedValues; TuningRecord::ALL.len()],
    /// Whether the latest step told clients of characters that are not
    /// players.
    had_other_characters: bool,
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
    /// Fails when tuning values cannot be used or sent to clients, when
    /// the simulation rate is beyond what the protocol can express, or
    /// when the scene cannot be collided against with the surface types
    /// of the list.
    pub fn new(transport: Box<dyn Transport>, config: ServerConfig) -> Result<Self, ServerError> {
        let steps_per_second = u16::try_from(config.steps_per_second.get())
            .map_err(|_| ServerError::StepRate(config.steps_per_second))?;
        let step_duration = FixedStepClock::new(config.steps_per_second).step();
        let unusable = |record| move |error| ServerError::Tuning { record, error };
        let movement = config.movement.value().clone();
        let movement_text = tuning_text(&movement).map_err(unusable(TuningRecord::Movement))?;
        let shooting_text =
            tuning_text(config.shooting.value()).map_err(unusable(TuningRecord::Shooting))?;
        let shooting = Shooting::new(config.shooting.value().clone())
            .map_err(|error| unusable(TuningRecord::Shooting)(error.into()))?;
        let surfaces = config.surfaces.value().clone();
        let surfaces_text = tuning_text(&surfaces).map_err(unusable(TuningRecord::Surfaces))?;
        let visibility_text =
            tuning_text(config.visibility.value()).map_err(unusable(TuningRecord::Visibility))?;
        let lighting_text =
            tuning_text(config.lighting.value()).map_err(unusable(TuningRecord::Lighting))?;
        let clock = WorldClock::new(&config.settings.clock, 0);
        let mut scene = config.scene;
        scene.resolve(&surfaces)?;
        let endpoint = ServerEndpoint::new(
            transport,
            EndpointSettings {
                max_players: config.settings.max_players,
                silence_timeout: config.settings.silence_timeout(),
                steps_per_second,
                version: Version::current(),
                scene: scene.name.clone(),
                raid_seed: config.raid_seed,
            },
        );
        Ok(Self {
            endpoint,
            world: World::new(),
            schedule: simulation::schedule(),
            simulation: Simulation::new(SimulationParts {
                movement,
                shooting,
                surfaces,
                scene,
                seconds: step_duration.as_secs_f32(),
                intent_repeat_limit: config.settings.intent_repeat_limit,
                rules: config.rules,
                random_seed: config.random_seed,
                raid_seed: config.raid_seed,
                limits: RewindLimits {
                    max_rewind: config.settings.max_rewind,
                    max_display_delay: config.settings.max_display_delay,
                    tolerance: config.settings.rewind_tolerance,
                },
                tells_judgements: config.settings.allow_development_requests,
                environment: Environment {
                    clock,
                    map: config.map,
                    switches: LightSwitches::new(),
                    step_seconds: step_duration.as_secs_f64(),
                },
            }),
            seats: HashMap::new(),
            settings: config.settings,
            movement: config.movement,
            shooting: config.shooting,
            surfaces: config.surfaces,
            visibility: config.visibility,
            lighting: config.lighting,
            clock_file: config.clock_file,
            shared: [
                SharedValues::new(movement_text),
                SharedValues::new(shooting_text),
                SharedValues::new(surfaces_text),
                SharedValues::new(visibility_text),
                SharedValues::new(lighting_text),
            ],
            had_other_characters: false,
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

    /// The shooting values in use.
    #[must_use]
    pub fn shooting(&self) -> &ShootingTuning {
        self.simulation.shooting.tuning()
    }

    /// Outcome of the latest attempts to read the shooting file.
    #[must_use]
    pub fn shooting_status(&self) -> &ReloadStatus {
        self.shooting.status()
    }

    /// The list of surface types in use.
    #[must_use]
    pub fn surfaces(&self) -> &SurfaceTypes {
        &self.simulation.surfaces
    }

    /// Outcome of the latest attempts to read the file of surface types.
    #[must_use]
    pub fn surfaces_status(&self) -> &ReloadStatus {
        self.surfaces.status()
    }

    /// What may be left out of the picture when it looks small and far.
    #[must_use]
    pub fn visibility(&self) -> &VisibilityTuning {
        self.visibility.value()
    }

    /// Outcome of the latest attempts to read the file of what may be left
    /// out of the picture.
    #[must_use]
    pub fn visibility_status(&self) -> &ReloadStatus {
        self.visibility.status()
    }

    /// The values of exposure, bloom and shadows.
    #[must_use]
    pub fn lighting(&self) -> &LightingTuning {
        self.lighting.value()
    }

    /// Outcome of the latest attempts to read the file of the values of
    /// exposure, bloom and shadows.
    #[must_use]
    pub fn lighting_status(&self) -> &ReloadStatus {
        self.lighting.status()
    }

    /// The world's clock, as last set or moved.
    #[must_use]
    pub fn clock(&self) -> &WorldClock {
        &self.simulation.environment.clock
    }

    /// The moment the world's clock shows at the latest step.
    #[must_use]
    pub fn world_time(&self) -> WorldTime {
        self.simulation.world_time()
    }

    /// Where on Earth the map of the scene lies.
    #[must_use]
    pub fn map_settings(&self) -> &MapSettings {
        &self.simulation.environment.map
    }

    /// The switches of the lights, as last set.
    #[must_use]
    pub fn light_switches(&self) -> &LightSwitches {
        &self.simulation.environment.switches
    }

    /// Sets the switch named `name`: every light that names it, on every
    /// client, is switched on or off and dimmed as `switch` says, as the
    /// bulbs on one wall switch. Every client is told with the next step,
    /// and only when that changes what the switch says; a client that
    /// arrives later is told every switch. This is how the game switches
    /// lights between two steps; its rules can during one, through
    /// [`crate::RaidControl::set_light_switch`].
    ///
    /// # Errors
    ///
    /// Fails when the name is empty or longer than
    /// [`coriolis_core::content::MAX_SWITCH_NAME_LENGTH`] bytes, or the
    /// intensity is out of range; nothing changes then.
    pub fn set_light_switch(
        &mut self,
        name: &str,
        switch: LightSwitch,
    ) -> Result<(), InvalidValue> {
        self.simulation.set_light_switch(name, switch)
    }

    /// Sets the world's clock: from the latest step it shows the moment of
    /// `setting` and runs as it says. Every client is told. This is how
    /// the game chooses the hour of a raid and how fast it passes, at the
    /// start of a raid or whenever it wants during one. Called between two
    /// steps.
    ///
    /// # Errors
    ///
    /// Fails when a value of `setting` is out of range; the clock is then
    /// left as it was.
    pub fn set_clock(&mut self, setting: &ClockSetting) -> Result<(), InvalidValue> {
        setting.validate()?;
        self.simulation.environment.clock = WorldClock::new(setting, self.step);
        tracing::info!(
            "the world's clock is set to {:04}-{:02}-{:02} at {:.2} h, {} hours per hour{}",
            setting.date.year,
            setting.date.month,
            setting.date.day,
            setting.hour,
            setting.speed,
            if setting.frozen { ", frozen" } else { "" }
        );
        self.tell_clock();
        Ok(())
    }

    /// Moves the world's clock by `hours` from the latest step, forwards or
    /// backwards, and tells every client.
    fn scroll_clock(&mut self, hours: f64) {
        let clock = &mut self.simulation.environment.clock;
        *clock = clock.scrolled(self.step, self.step_duration.as_secs_f64(), hours);
        self.tell_clock();
    }

    /// The clock as it runs from the latest step.
    fn clock_now(&self) -> WorldClock {
        self.simulation
            .environment
            .clock
            .at_step(self.step, self.step_seconds())
    }

    /// Tells every client the clock, as it runs from the latest step.
    fn tell_clock(&mut self) {
        let clock = self.clock_now();
        for seat in self.seats.values_mut() {
            seat.events.push(RaidEvent::Clock(clock));
        }
    }

    /// Simulated time covered by one step, in seconds, as the world's clock
    /// counts it.
    fn step_seconds(&self) -> f64 {
        self.step_duration.as_secs_f64()
    }

    /// The weapon of a player.
    #[must_use]
    pub fn weapon(&self, player: PlayerId) -> Option<&WeaponState> {
        self.world.get(self.seats.get(&player)?.entity)
    }

    /// Number of projectiles in flight.
    #[must_use]
    pub fn projectile_count(&self) -> usize {
        simulation::projectile_count(&self.world)
    }

    /// Any character of the raid, a player's or not.
    #[must_use]
    pub fn character_of(&self, character: CharacterId) -> Option<&CharacterState> {
        self.world
            .get(simulation::entity_of(&self.world, character)?)
    }

    /// Places `placed` in the scene, in place of the models that were
    /// there, and tells every client that what is collided against
    /// changed. `materials` is what the content says of the materials
    /// the models wear; their surface types are those of the list in use.
    /// Called between two steps.
    ///
    /// # Errors
    ///
    /// Fails when the models cannot be collided against; the scene then
    /// keeps the models it had.
    pub fn place_models(
        &mut self,
        placed: &[PlacedCollision],
        materials: &MaterialFiles,
    ) -> Result<(), SceneError> {
        self.simulation
            .scene
            .place(placed, materials, &self.simulation.surfaces)?;
        let scenery = self.simulation.scene.scenery;
        for seat in self.seats.values_mut() {
            seat.events.push(RaidEvent::Scenery(scenery));
        }
        Ok(())
    }

    /// What tells the models placed in the scene from any other set.
    #[must_use]
    pub fn scenery(&self) -> Fingerprint {
        self.simulation.scene.scenery
    }

    /// Tells the server how late it was woken up for the step it is about
    /// to run, for the summary line.
    pub fn note_lateness(&mut self, lateness: Duration) {
        if let Some(tally) = &mut self.summary_tally {
            tally.worst_lateness = tally.worst_lateness.max(lateness);
        }
    }

    /// Runs one simulation step: applies the data files that changed, reads
    /// what clients sent, advances every character, weapon and projectile
    /// by exactly one step and sends the outcome to every client.
    ///
    /// `now` is the time of the step. Arrivals, silences and resendings are
    /// judged against it, so that tests can run a server on a clock of their
    /// own; only the cost of the step itself is measured on the real clock.
    pub fn step(&mut self, now: Instant) {
        let started = Instant::now();
        self.apply_data_files();
        for event in self.endpoint.poll(now) {
            self.handle(event);
        }
        for (player, seat) in &self.seats {
            let ping = self
                .endpoint
                .stats(*player, now)
                .and_then(|stats| stats.ping)
                .map(|ping| ping.as_secs_f32());
            self.world.insert(seat.entity, Link { ping });
        }
        self.step = self.step.wrapping_add(1);
        self.simulation.step = self.step;
        self.schedule.run(&mut self.world, &mut self.simulation);
        self.simulation
            .with_rules(&mut self.world, |rules, raid| rules.switch_lights(raid));
        self.send_to_everyone(now);
        self.measure(started.elapsed(), now);
    }

    /// Takes the tuning values from their files when these changed. Values
    /// that cannot be sent to clients are not used by the server either.
    fn apply_data_files(&mut self) {
        if let Some(text) = reloaded(&mut self.movement, TuningRecord::Movement) {
            self.simulation.tuning = self.movement.value().clone();
            self.shared[TuningRecord::Movement.index()].replace(text);
        }
        if let Some(text) = reloaded(&mut self.shooting, TuningRecord::Shooting) {
            match Shooting::new(self.shooting.value().clone()) {
                Ok(shooting) => {
                    self.simulation.shooting = shooting;
                    self.shared[TuningRecord::Shooting.index()].replace(text);
                }
                Err(error) => tracing::error!(
                    "the new shooting values are not used: {}",
                    TuningError::from(error)
                ),
            }
        }
        if let Some(text) = reloaded(&mut self.surfaces, TuningRecord::Surfaces) {
            let surfaces = self.surfaces.value().clone();
            // A list with other names gives other types to what is
            // collided against, which is built again from what the scene
            // holds; other values alone rebuild nothing.
            match self.simulation.scene.resolve(&surfaces) {
                Ok(is_rebuilt) => {
                    if is_rebuilt {
                        tracing::info!("the surface types of the scene were resolved again");
                        self.simulation.scene.surface_report(&surfaces).log();
                    }
                    self.simulation.surfaces = surfaces;
                    self.shared[TuningRecord::Surfaces.index()].replace(text);
                }
                Err(error) => tracing::error!("the new surface values are not used: {error}"),
            }
        }
        if let Some(text) = reloaded(&mut self.visibility, TuningRecord::Visibility) {
            self.shared[TuningRecord::Visibility.index()].replace(text);
        }
        if let Some(text) = reloaded(&mut self.lighting, TuningRecord::Lighting) {
            self.shared[TuningRecord::Lighting.index()].replace(text);
        }
        self.apply_clock_file();
    }

    /// Sets the clock again from the `clock` block of the settings file
    /// when it was saved with another block: saving the file for another
    /// setting leaves the clock running.
    fn apply_clock_file(&mut self) {
        let Some(file) = &mut self.clock_file else {
            return;
        };
        let before = file.value().clock;
        let error_before = file.status().last_error.clone();
        if !file.poll() {
            let error = &file.status().last_error;
            if let (Some(error), true) = (error, *error != error_before) {
                tracing::warn!(
                    "the clock of {} is not applied: {error}",
                    file.path().display()
                );
            }
            return;
        }
        let setting = file.value().clock;
        if setting != before
            && let Err(error) = self.set_clock(&setting)
        {
            tracing::error!("the new clock is not used: {}", TuningError::from(error));
        }
    }

    fn handle(&mut self, event: ServerEvent) {
        match event {
            ServerEvent::Joined { player, address } => {
                let entity =
                    simulation::spawn_character(&mut self.world, &mut self.simulation, player);
                self.seats.insert(
                    player,
                    Seat {
                        entity,
                        tuning_acked: [0; TuningRecord::ALL.len()],
                        tuning_sent: [None; TuningRecord::ALL.len()],
                        events: arrival_told(
                            self.simulation.scene.scenery,
                            self.clock_now(),
                            &self.simulation.environment.switches,
                        ),
                        return_requests: None,
                        clock_scroll: None,
                    },
                );
                self.simulation.with_rules(&mut self.world, |rules, raid| {
                    rules.player_joined(player.into(), raid);
                });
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
                    self.simulation.with_rules(&mut self.world, |rules, raid| {
                        rules.player_left(player.into(), raid);
                    });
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
            report,
        } = message
        else {
            return;
        };
        let Some(seat) = self.seats.get_mut(&player) else {
            return;
        };
        seat.tuning_acked = report.tuning_revisions;
        seat.events.acknowledge(report.events_received);
        let asked_to_return = seat
            .return_requests
            .replace(report.return_requests)
            .is_some_and(|seen| seen != report.return_requests);
        let clock_scroll = seat
            .clock_scroll
            .replace(report.clock_scroll)
            .map_or(0, |seen| minutes_between(seen, report.clock_scroll));
        let entity = seat.entity;
        if let Some(queue) = self.world.get_mut::<IntentQueue>(entity) {
            queue.receive(*newest, intents, self.settings.intent_queue_length);
        }
        if asked_to_return && self.settings.allow_development_requests {
            self.simulation.place_at_start(&mut self.world, entity);
        }
        if clock_scroll != 0 && self.settings.allow_development_requests {
            self.scroll_clock(f64::from(clock_scroll) / MINUTES_PER_HOUR);
        }
    }

    /// Sends every client what the step did: the events, the characters,
    /// and the tuning values to those that do not have the current ones.
    fn send_to_everyone(&mut self, now: Instant) {
        let events = mem::take(&mut self.simulation.events);
        let own_events = mem::take(&mut self.simulation.own_events);
        let mut players = Vec::new();
        let mut others = Vec::new();
        for (entity, character) in simulation::characters(&self.world) {
            let (Some(state), Some(view)) = (
                self.world.get::<CharacterState>(entity).copied(),
                self.world.get::<View>(entity).map(|view| view.0),
            ) else {
                continue;
            };
            match character.player() {
                Some(player) => players.push(PlayerSnapshot {
                    player,
                    state,
                    view,
                }),
                None => others.push(CharacterSnapshot {
                    character,
                    state,
                    view,
                }),
            }
        }
        // Clients are told once more when the last of them is gone.
        let sends_others = !others.is_empty() || self.had_other_characters;
        self.had_other_characters = !others.is_empty();
        let projectiles =
            u16::try_from(simulation::projectile_count(&self.world)).unwrap_or(u16::MAX);

        for (player, seat) in &mut self.seats {
            for record in TuningRecord::ALL {
                let index = record.index();
                let shared = &self.shared[index];
                let needs_tuning = seat.tuning_acked[index] != shared.revision
                    && seat.tuning_sent[index].is_none_or(|(revision, sent_at)| {
                        revision != shared.revision
                            || now.saturating_duration_since(sent_at) >= RESEND_INTERVAL
                    });
                if needs_tuning {
                    seat.tuning_sent[index] = Some((shared.revision, now));
                    for part in shared.parts(record) {
                        self.endpoint
                            .send(*player, ServerMessage::Tuning(part), now);
                    }
                }
            }

            for event in &events {
                seat.events.push(event.clone());
            }
            for (character, event) in &own_events {
                if *character == CharacterId::from(*player) {
                    seat.events.push(event.clone());
                }
            }
            let resend_after = self
                .endpoint
                .stats(*player, now)
                .and_then(|stats| stats.ping)
                .map_or(RESEND_INTERVAL, |ping| {
                    (ping * EVENT_RESEND_PINGS).max(EVENT_RESEND_MINIMUM)
                });
            for _ in 0..MAX_EVENT_PACKETS_PER_STEP {
                let Some(message) = seat.events.message(resend_after, now) else {
                    break;
                };
                self.endpoint.send(*player, message, now);
            }

            if sends_others {
                let characters = ServerMessage::Characters {
                    step: self.step,
                    characters: others.clone(),
                };
                self.endpoint.send(*player, characters, now);
            }
            let (Some(placed), Some(queue)) = (
                self.world.get::<Placed>(seat.entity),
                self.world.get::<IntentQueue>(seat.entity),
            ) else {
                continue;
            };
            let weapon = self
                .world
                .get::<WeaponState>(seat.entity)
                .copied()
                .unwrap_or_default();
            let snapshot = ServerMessage::Snapshot(Snapshot {
                step: self.step,
                stats: self.stats,
                placement: placed.0,
                intents: queue.ack(),
                weapon,
                projectiles,
                status: self.simulation.rules.status((*player).into()),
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

/// Polls the data file of tuning values. Returns the text that hands them
/// to clients when the file changed and its values can be sent.
fn reloaded<T: Record + Serialize>(
    watched: &mut WatchedRecord<T>,
    record: TuningRecord,
) -> Option<String> {
    let error_before = watched.status().last_error.clone();
    if !watched.poll() {
        let error = &watched.status().last_error;
        if let (Some(error), true) = (error, *error != error_before) {
            tracing::warn!("{} is not applied: {error}", watched.path().display());
        }
        return None;
    }
    match tuning_text(watched.value()) {
        Ok(text) => {
            tracing::info!("{record} values reloaded from {}", watched.path().display());
            Some(text)
        }
        Err(error) => {
            tracing::error!("the new {record} values are not used: {error}");
            None
        }
    }
}

/// The minutes a client asked to move the clock by between two counts it
/// sent, the counts wrapping around: negative when it asked backwards.
fn minutes_between(seen: u16, now: u16) -> i16 {
    #[expect(
        clippy::cast_possible_wrap,
        reason = "the difference of two wrapping counts is read as signed on purpose"
    )]
    let minutes = now.wrapping_sub(seen) as i16;
    minutes
}

/// The text that hands tuning values to clients.
fn tuning_text<T: Serialize>(tuning: &T) -> Result<String, TuningError> {
    let text = record_text(tuning)?;
    if text.len() > MAX_TUNING_TEXT_LENGTH {
        return Err(TuningError::TooLong(text.len()));
    }
    Ok(text)
}
