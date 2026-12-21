//! The client's side of a raid: its connection to the server, what it sends
//! and what it knows of the characters and of the shots.
//!
//! The server decides everything, and its answers take time to arrive. So
//! the client moves its own character at once, ahead of the server, and
//! corrects itself when the server disagrees; and it draws the other
//! characters slightly in the past, gliding between the states received.
//! Its own weapon is predicted with its character, and its own rounds are
//! flown at once; the server then says which of their hits count.

use std::collections::VecDeque;
use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use coriolis_core::counter::is_later;
use coriolis_core::data::{DataError, parse_record};
use coriolis_core::fingerprint::Fingerprint;
use coriolis_core::math::{Vec3, ViewAngles};
use coriolis_net::{
    CharacterId, CharacterSnapshot, ClientConnection, ClientReport, ConnectionSettings,
    ConnectionState, EventInbox, IntentSender, LinkConditions, LinkStats, PeerAddress, PlayerId,
    PlayerSnapshot, RaidEvent, RandomnessError, SentIntent, ServerMessage, ServerMoment,
    ServerStats, SimulatedTransport, SimulatorControl, Snapshot, Transport, TuningAssembly,
    TuningRecord,
};
use coriolis_sim::character::{CharacterState, MovementIntent};
use coriolis_sim::clock::{WorldClock, WorldTime};
use coriolis_sim::collision::{CollisionWorld, PlacedCapsule};
use coriolis_sim::hit_zones::HitZones;
use coriolis_sim::surface::{SurfaceId, SurfaceTypes};
use coriolis_sim::{
    DEFAULT_STEPS_PER_SECOND, FixedStepClock, FrameAdvance, LightSwitch, LightSwitches,
    LightingTuning, MovementTuning, Shooting, ShootingTuning, VisibilityTuning,
};

use crate::input::turned_by_mouse;
use crate::pace::Pacer;
use crate::predicted::{Armed, CorrectionStats, Drawn, Predicted, StepContext};
use crate::remote::{DrawnOther, Playback, RemotePlayer, Sight};
use crate::settings::{ClientSettings, ImpactTiming};
use crate::shots::{OwnStep, RoundValues, Shots};

/// Most intents remembered between the moment the client is admitted and
/// the moment the server first describes its character.
const MAX_WAITING_INTENTS: usize = 256;

/// Time over which the share of time spent without states of the other
/// players is averaged, in seconds.
const CARRIED_ON_MEMORY: f32 = 3.0;

/// The movement values the server uses.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ServerTuning {
    /// Number the server gave these values; it changes when they do.
    pub(crate) revision: u32,
    /// The values.
    pub(crate) values: MovementTuning,
}

/// The shooting values the server uses.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ServerShooting {
    /// Number the server gave these values; it changes when they do.
    pub(crate) revision: u32,
    /// The values, with what is worked out from them once.
    pub(crate) values: Shooting,
}

/// The list of surface types the server uses.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ServerSurfaces {
    /// Number the server gave this list; it changes when the list does.
    pub(crate) revision: u32,
    /// The surface types, with what each does to a round. A surface type
    /// the server names is its place in this list.
    pub(crate) values: SurfaceTypes,
}

/// What the server leaves out of the picture when it looks small and far.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ServerVisibility {
    /// Number the server gave these values; it changes when they do.
    pub(crate) revision: u32,
    /// The values.
    pub(crate) values: VisibilityTuning,
}

/// The values of exposure and bloom the server imposes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ServerLighting {
    /// Number the server gave these values; it changes when they do.
    pub(crate) revision: u32,
    /// The values.
    pub(crate) values: LightingTuning,
}

/// Keeps in `kept` what the server told of switches of the lights.
fn keep_switches(kept: &mut LightSwitches, told: Vec<(String, LightSwitch)>) {
    for (name, switch) in told {
        if let Err(invalid) = kept.set(&name, switch) {
            tracing::error!(
                "the server's switch {name} cannot be used: {}",
                DataError::from(invalid)
            );
        }
    }
}

/// The world's clock as the server last told it, and when.
#[derive(Debug, Clone, Copy, PartialEq)]
struct HeardClock {
    clock: WorldClock,
    /// When the message arrived: the moment the clock refers to, for want
    /// of a newer step.
    heard_at: Instant,
}

/// What rounds are flown with, once the server said all of it.
fn round_values<'a>(
    shooting: Option<&'a ServerShooting>,
    surfaces: Option<&'a ServerSurfaces>,
    raid_seed: Option<u64>,
) -> Option<RoundValues<'a>> {
    Some(RoundValues {
        shooting: shooting?.values.tuning(),
        surfaces: &surfaces?.values,
        raid_seed: raid_seed?,
    })
}

/// What the server says of the client's own character besides where it is.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OwnStatus {
    /// Number of projectiles in flight on the server.
    pub(crate) projectiles: u16,
    /// What the game says of it, as bytes only the game reads.
    pub(crate) game: Vec<u8>,
}

/// Another character as a server describes it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Seen {
    character: CharacterId,
    state: CharacterState,
    view: ViewAngles,
}

/// Figures that show how the client holds its connection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct NetcodeStats {
    /// Number of steps the local character is ahead of what the server
    /// confirmed.
    pub(crate) steps_ahead: usize,
    /// The corrections of the local character over the last seconds.
    pub(crate) corrections: CorrectionStats,
    /// How far in the past the other players are drawn.
    pub(crate) display_delay: Option<Duration>,
    /// Share of the recent time during which a player had to be carried on
    /// for lack of states, from 0 to 1.
    pub(crate) carried_on_share: f32,
    /// How many times as fast as the nominal rate the client runs its
    /// steps.
    pub(crate) pace: f32,
}

/// What the client knows of the raid once the server described it.
struct Raid {
    /// Step number of the first snapshot received; steps are counted from
    /// it.
    first_step: u32,
    /// Step of the newest snapshot taken into account.
    step: u32,
    /// Number of times the server had put the client's character somewhere
    /// at that step.
    placement_count: u16,
    /// The server's health.
    server_stats: ServerStats,
    /// The client's own character.
    own: Predicted,
    /// What the server last said of it besides where it is.
    status: OwnStatus,
    /// Which moment of the server's time the other characters are drawn at.
    playback: Playback,
    /// The other characters: the other players, and those that are not
    /// players.
    others: Vec<(CharacterId, RemotePlayer)>,
    /// Step of the newest list of characters that are not players.
    characters_step: Option<u32>,
    /// Share of the recent time during which a player had to be carried on
    /// for lack of states.
    carried_on_share: f32,
    /// When that share was last updated.
    judged_at: Instant,
}

impl Raid {
    /// How the other players are looked at, once the playback started.
    fn sight<'a>(
        &self,
        tuning: &'a MovementTuning,
        seconds: f32,
        settings: &'a ClientSettings,
    ) -> Option<Sight<'a>> {
        Some(Sight {
            tuning,
            step_seconds: seconds,
            settings: &settings.other_players,
            position: self.playback.position()?,
        })
    }

    /// Takes into account a list the server sent of the other characters:
    /// the other players when `are_players`, else those that are not
    /// players. A list that arrives after a newer one still fills holes in
    /// what is known of them; only the newest says who is there.
    #[expect(
        clippy::too_many_arguments,
        reason = "what a list is read with: which one it is, when, and the values and settings in use"
    )]
    fn see_others(
        &mut self,
        seen: &[Seen],
        are_players: bool,
        step: u32,
        is_newest: bool,
        tuning: &MovementTuning,
        seconds: f32,
        settings: &ClientSettings,
        now: Instant,
    ) {
        let glide_time = settings.view.correction_time;
        let sight = self.sight(tuning, seconds, settings);
        for other in seen {
            let known = self
                .others
                .iter_mut()
                .find(|(id, _)| *id == other.character);
            match known {
                Some((_, known)) => known.see(
                    step,
                    other.state,
                    other.view,
                    sight.as_ref(),
                    glide_time,
                    now,
                ),
                None if is_newest => self.others.push((
                    other.character,
                    RemotePlayer::new(step, other.state, other.view, now),
                )),
                None => {}
            }
        }
        if is_newest {
            self.others.retain(|(id, _)| {
                id.player().is_some() != are_players
                    || seen.iter().any(|other| other.character == *id)
            });
        }
    }

    /// The moment of the server's time the other characters are drawn at,
    /// as the server numbers its steps; nothing before any is drawn.
    fn displayed_moment(&self) -> Option<ServerMoment> {
        let position = self
            .playback
            .position()
            .filter(|position| *position >= 0.0)?;
        let whole = position.floor();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a number of steps since the first snapshot, never negative; step numbers wrap around"
        )]
        let steps = whole as u64 as u32;
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a share of a step, between 0 and 1"
        )]
        let part = (position - whole) as f32;
        Some(ServerMoment {
            step: self.first_step.wrapping_add(steps),
            part,
        })
    }

    /// The moment displayed at which what happened at `moment` of the step
    /// `step` of the server is shown, counted like the playback; nothing
    /// for a step from before the first snapshot.
    fn shown_from(&self, step: u32, moment: f32) -> Option<f64> {
        if is_later(self.first_step, step) {
            return None;
        }
        let steps = f64::from(step.wrapping_sub(self.first_step));
        Some(steps - 1.0 + f64::from(moment))
    }

    /// Fills `obstacles` with the volume of every other player, where it is
    /// drawn.
    fn gather_obstacles(
        &self,
        obstacles: &mut Vec<PlacedCapsule>,
        tuning: &MovementTuning,
        seconds: f32,
        settings: &ClientSettings,
        now: Instant,
    ) {
        obstacles.clear();
        if let Some(sight) = self.sight(tuning, seconds, settings) {
            let glide_time = settings.view.correction_time;
            obstacles.extend(
                self.others
                    .iter()
                    .filter_map(|(_, other)| other.obstacle(&sight, glide_time, now)),
            );
        }
    }
}

/// A connection to a server and what came through it.
pub(crate) struct Game {
    connection: ClientConnection,
    sender: IntentSender,
    /// Drives the bad-connection simulator the connection goes through.
    simulator: SimulatorControl,
    /// What the local character collides with: the server's scenery, once
    /// the server named its scene and that scene was loaded.
    scenery: Option<Box<dyn CollisionWorld>>,
    /// What the server said it collides against besides the generated
    /// scenery, as one fingerprint.
    server_scenery: Option<Fingerprint>,
    tuning: Option<ServerTuning>,
    shooting: Option<ServerShooting>,
    surfaces: Option<ServerSurfaces>,
    visibility: Option<ServerVisibility>,
    lighting: Option<ServerLighting>,
    /// The world's clock, once the server told it.
    world_clock: Option<HeardClock>,
    /// The switches of the lights, as the server last told them.
    light_switches: LightSwitches,
    /// The newest step the server described, and when that arrived.
    newest_step: Option<(u32, Instant)>,
    /// The sets of values that arrive in several packets, while they do.
    assembly: TuningAssembly,
    /// Revision of the latest values of each set that could not be read.
    unreadable_tuning: [Option<u32>; TuningRecord::ALL.len()],
    /// The events of the server, each taken once.
    inbox: EventInbox,
    /// What is shown of shooting.
    shots: Shots,
    /// Number of times the user asked to return to a start point.
    return_requests: u16,
    /// Minutes, in all, the user asked to move the world's clock by; the
    /// count wraps around.
    clock_scroll: u16,
    /// The part of a minute asked for that is not counted yet.
    clock_scroll_remainder: f32,
    /// Direction the user looks in.
    view: ViewAngles,
    /// Turns frame times into simulation steps, at the server's rate.
    clock: FixedStepClock,
    steps_per_second: NonZeroU32,
    pacer: Pacer,
    /// How many times as fast as the nominal rate steps currently run.
    pace: f32,
    /// The intents sent before the server described the character, oldest
    /// first, each with its number.
    waiting: VecDeque<(u32, MovementIntent)>,
    /// The volumes of the other players, rebuilt for each step.
    obstacles: Vec<PlacedCapsule>,
    /// The other characters, listed again for each step.
    body_owners: Vec<CharacterId>,
    raid: Option<Raid>,
}

impl Game {
    /// Starts connecting to `server` through `transport`, which is wrapped
    /// in a bad-connection simulator, switched off, whose randomness comes
    /// from `simulator_seed`. Nothing is known of the character before
    /// [`Self::set_scenery`] gave what the server's characters collide with.
    pub(crate) fn connect(
        transport: Box<dyn Transport>,
        server: PeerAddress,
        settings: ConnectionSettings,
        simulator_seed: u64,
        now: Instant,
    ) -> Result<Self, RandomnessError> {
        let (transport, simulator) = SimulatedTransport::new(transport, simulator_seed, now);
        Ok(Self {
            connection: ClientConnection::connect(Box::new(transport), server, settings, now)?,
            sender: IntentSender::new(),
            simulator,
            scenery: None,
            server_scenery: None,
            tuning: None,
            shooting: None,
            surfaces: None,
            visibility: None,
            lighting: None,
            world_clock: None,
            light_switches: LightSwitches::new(),
            newest_step: None,
            assembly: TuningAssembly::new(),
            unreadable_tuning: [None; TuningRecord::ALL.len()],
            inbox: EventInbox::new(),
            shots: Shots::default(),
            return_requests: 0,
            clock_scroll: 0,
            clock_scroll_remainder: 0.0,
            view: ViewAngles::default(),
            clock: FixedStepClock::new(DEFAULT_STEPS_PER_SECOND),
            steps_per_second: DEFAULT_STEPS_PER_SECOND,
            pacer: Pacer::default(),
            pace: 1.0,
            waiting: VecDeque::new(),
            obstacles: Vec::new(),
            body_owners: Vec::new(),
            raid: None,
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
            ..
        } = self.connection.state()
        else {
            return None;
        };
        Some((*player, NonZeroU32::new(u32::from(*steps_per_second))?))
    }

    /// The seed the draws of the raid come from, once connected.
    fn raid_seed(&self) -> Option<u64> {
        match self.connection.state() {
            ConnectionState::Connected { raid_seed, .. } => Some(*raid_seed),
            _ => None,
        }
    }

    /// The name of the scene the server simulates, once connected.
    pub(crate) fn scene_name(&self) -> Option<&str> {
        match self.connection.state() {
            ConnectionState::Connected { scene, .. } => Some(scene),
            _ => None,
        }
    }

    /// Gives what the server's characters collide with: the scene the
    /// server named, loaded. What the server said of the character before
    /// is not kept; it says it again at every step.
    pub(crate) fn set_scenery(&mut self, scenery: Box<dyn CollisionWorld>) {
        self.scenery = Some(scenery);
    }

    /// What the server said it collides against besides the generated
    /// scenery, once it said so.
    pub(crate) fn server_scenery(&self) -> Option<Fingerprint> {
        self.server_scenery
    }

    /// What the first surface a shot would meet from `origin` along the
    /// unit vector `direction`, within `reach`, is made of.
    pub(crate) fn aimed_surface(
        &self,
        origin: Vec3,
        direction: Vec3,
        reach: f32,
    ) -> Option<SurfaceId> {
        self.scenery
            .as_ref()?
            .cast_shot_ray(origin, direction, reach)
            .map(|shot| shot.surface)
    }

    /// What is known of the link to the server.
    pub(crate) fn link_stats(&mut self, now: Instant) -> Option<LinkStats> {
        self.connection.stats(now)
    }

    /// The movement values the server uses, once received.
    pub(crate) fn tuning(&self) -> Option<&ServerTuning> {
        self.tuning.as_ref()
    }

    /// The shooting values the server uses, once received.
    pub(crate) fn shooting(&self) -> Option<&ServerShooting> {
        self.shooting.as_ref()
    }

    /// The list of surface types the server uses, once received.
    pub(crate) fn surfaces(&self) -> Option<&ServerSurfaces> {
        self.surfaces.as_ref()
    }

    /// What the server leaves out of the picture when it looks small and
    /// far, once received.
    pub(crate) fn visibility(&self) -> Option<&ServerVisibility> {
        self.visibility.as_ref()
    }

    /// The values of exposure, bloom and shadows the server imposes, once
    /// received; how many lights cast a shadow among them.
    pub(crate) fn lighting(&self) -> Option<&ServerLighting> {
        self.lighting.as_ref()
    }

    /// The switches of the lights, as the server last told them: a light
    /// that names a switch shines as [`LightSwitches::brightness`] says of
    /// it. Empty until the server sets one.
    pub(crate) fn light_switches(&self) -> &LightSwitches {
        &self.light_switches
    }

    /// The moment of the world at `now`, once the server told its clock:
    /// worked out from the newest step the server described and the time
    /// since, so that it runs smoothly between two messages and agrees with
    /// the server's.
    pub(crate) fn world_time(&self, now: Instant) -> Option<WorldTime> {
        let HeardClock { clock, heard_at } = self.world_clock?;
        let (step, at) = self
            .newest_step
            .filter(|(step, _)| !is_later(clock.step, *step))
            .unwrap_or((clock.step, heard_at));
        let since = now.saturating_duration_since(at).as_secs_f64();
        Some(
            clock
                .time_at(step, self.clock.step().as_secs_f64())
                .advanced(since * clock.hours_per_second()),
        )
    }

    /// The server's time `now`, in seconds from its first step: the step of
    /// its newest snapshot and the time since it arrived. None before the
    /// first snapshot. What the server's sample scenes move by their own
    /// rule, such as the searchlight of the test ground, is placed by it.
    pub(crate) fn server_seconds(&self, now: Instant) -> Option<f64> {
        let (step, at) = self.newest_step?;
        Some(
            f64::from(step) * self.clock.step().as_secs_f64()
                + now.saturating_duration_since(at).as_secs_f64(),
        )
    }

    /// Asks the server to move the world's clock by `minutes`, forwards or
    /// backwards. The server decides; the request leaves with the next
    /// intents. Parts of a minute add up until they make one.
    pub(crate) fn scroll_clock(&mut self, minutes: f32) {
        if !minutes.is_finite() {
            return;
        }
        let total = self.clock_scroll_remainder + minutes;
        let whole = total
            .trunc()
            .clamp(f32::from(i16::MIN), f32::from(i16::MAX));
        self.clock_scroll_remainder = total - whole;
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the whole minutes were clamped to the range of the type"
        )]
        let whole = whole as i16;
        self.clock_scroll = self.clock_scroll.wrapping_add_signed(whole);
    }

    /// The revision the client holds of a set of values; 0 before it
    /// holds any.
    fn held_revision(&self, record: TuningRecord) -> u32 {
        let revision = match record {
            TuningRecord::Movement => self.tuning.as_ref().map(|tuning| tuning.revision),
            TuningRecord::Shooting => self.shooting.as_ref().map(|shooting| shooting.revision),
            TuningRecord::Surfaces => self.surfaces.as_ref().map(|surfaces| surfaces.revision),
            TuningRecord::Visibility => self
                .visibility
                .as_ref()
                .map(|visibility| visibility.revision),
            TuningRecord::Lighting => self.lighting.as_ref().map(|lighting| lighting.revision),
        };
        revision.unwrap_or(0)
    }

    /// What is shown of shooting.
    pub(crate) fn shots(&self) -> &Shots {
        &self.shots
    }

    /// What the server last said of the client's own character besides
    /// where it is.
    pub(crate) fn own_status(&self) -> Option<&OwnStatus> {
        self.raid.as_ref().map(|raid| &raid.status)
    }

    /// Simulation steps run each second, at the nominal pace.
    pub(crate) fn steps_per_second(&self) -> NonZeroU32 {
        self.steps_per_second
    }

    /// Simulated time covered by one step.
    pub(crate) fn step_duration(&self) -> Duration {
        self.clock.step()
    }

    /// The same, in seconds, computed exactly as the server does: the
    /// slightest difference would make every prediction slightly wrong.
    fn step_seconds(&self) -> f32 {
        self.clock.step().as_secs_f32()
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

    /// The connection the simulator imitates; nothing while it is off.
    pub(crate) fn simulator(&self) -> Option<LinkConditions> {
        self.simulator.conditions()
    }

    /// Switches the bad-connection simulator on with these conditions, or
    /// off with none.
    pub(crate) fn set_simulator(&self, conditions: Option<LinkConditions>) {
        self.simulator.set_conditions(conditions);
    }

    /// The client's own character, once the server described it.
    pub(crate) fn own(&self) -> Option<&Predicted> {
        self.raid.as_ref().map(|raid| &raid.own)
    }

    /// What to draw of the client's own character at `now`,
    /// `interpolation` of the way from the previous step to the newest.
    pub(crate) fn own_drawn(
        &self,
        interpolation: f32,
        settings: &ClientSettings,
        now: Instant,
    ) -> Option<Drawn> {
        Some(self.own()?.drawn(interpolation, &settings.view, now))
    }

    /// Number of players connected, this one included, once the server
    /// described them.
    pub(crate) fn player_count(&self) -> Option<usize> {
        let raid = self.raid.as_ref()?;
        let other_players = raid.others.iter().filter(|(id, _)| id.player().is_some());
        Some(other_players.count() + 1)
    }

    /// What the server last said of its own health.
    pub(crate) fn server_stats(&self) -> Option<ServerStats> {
        self.raid.as_ref().map(|raid| raid.server_stats)
    }

    /// The other characters as drawn at `now`, each with its number.
    pub(crate) fn others_drawn(
        &self,
        settings: &ClientSettings,
        now: Instant,
    ) -> Vec<(CharacterId, DrawnOther)> {
        let (Some(raid), Some(tuning)) = (&self.raid, &self.tuning) else {
            return Vec::new();
        };
        let seconds = self.step_seconds();
        let Some(sight) = raid.sight(&tuning.values, seconds, settings) else {
            return Vec::new();
        };
        let glide_time = settings.view.correction_time;
        raid.others
            .iter()
            .filter_map(|(id, other)| Some((*id, other.drawn(&sight, glide_time, now)?)))
            .collect()
    }

    /// The newest state the server gave for each of the other characters.
    pub(crate) fn others_confirmed(&self) -> impl Iterator<Item = (CharacterId, &CharacterState)> {
        self.raid
            .iter()
            .flat_map(|raid| &raid.others)
            .filter_map(|(id, other)| Some((*id, other.newest()?)))
    }

    /// Figures that show how the client holds its connection, once the
    /// server described the players.
    pub(crate) fn netcode_stats(&self, now: Instant) -> Option<NetcodeStats> {
        let raid = self.raid.as_ref()?;
        Some(NetcodeStats {
            steps_ahead: raid.own.steps_ahead(),
            corrections: raid.own.corrections(now),
            display_delay: raid.playback.delay(),
            carried_on_share: raid.carried_on_share,
            pace: self.pace,
        })
    }

    /// Runs what one frame owes the raid: reads what the server sent, then
    /// runs each simulation step the elapsed time holds. For each step,
    /// `intent_for_step` is asked what the user wants, given the direction
    /// they look in; the character is moved at once and the server is told.
    ///
    /// Steps run slightly faster or slower than their nominal rate so that
    /// intents reach the server just in time.
    pub(crate) fn frame(
        &mut self,
        frame_time: Duration,
        settings: &ClientSettings,
        now: Instant,
        mut intent_for_step: impl FnMut(ViewAngles) -> MovementIntent,
    ) -> FrameAdvance {
        self.simulator.set_time(now);
        self.receive(settings, now);
        let values = round_values(
            self.shooting.as_ref(),
            self.surfaces.as_ref(),
            self.raid_seed(),
        );
        if let (Some(values), Some(scenery)) = (values, &self.scenery) {
            let displayed = self.raid.as_ref().and_then(|raid| raid.playback.position());
            self.shots.advance(
                &values,
                scenery.as_ref(),
                &settings.shooting,
                displayed,
                now,
            );
        }
        if let Some((_, rate)) = self.admission()
            && rate != self.steps_per_second
        {
            self.steps_per_second = rate;
            self.clock = FixedStepClock::new(rate);
        }
        let network = &settings.network;
        self.pace = self.pacer.pace(network.intent_margin, network.pace_range);
        let advance = self.clock.advance(frame_time.mul_f32(self.pace));
        for _ in 0..advance.steps {
            let intent = intent_for_step(self.view);
            self.step(intent, settings, now);
        }
        advance
    }

    /// Tells the server the client leaves.
    pub(crate) fn close(&mut self, now: Instant) {
        self.simulator.set_time(now);
        self.connection.close(now);
    }

    /// Runs one simulation step: sends the intent after those of the steps
    /// before it, with the moment the other characters are drawn at, and
    /// applies it to the character and its weapon without waiting. The
    /// rounds that leave the weapon are flown at once.
    fn step(&mut self, intent: MovementIntent, settings: &ClientSettings, now: Instant) {
        if self.admission().is_none() {
            return;
        }
        let seconds = self.step_seconds();
        let unconfirmed_steps = self.raid.as_ref().map_or(0, |raid| raid.own.steps_ahead());
        let unconfirmed_steps = f32::from(u16::try_from(unconfirmed_steps).unwrap_or(u16::MAX));
        // Without news from the server the character stops being moved: it
        // asks for nothing, here and on the server alike.
        let intent = if unconfirmed_steps * seconds >= settings.network.prediction_limit {
            MovementIntent {
                view: intent.view,
                ..MovementIntent::default()
            }
        } else {
            intent
        };
        let report = ClientReport {
            tuning_revisions: TuningRecord::ALL.map(|record| self.held_revision(record)),
            return_requests: self.return_requests,
            clock_scroll: self.clock_scroll,
            events_received: self.inbox.received(),
        };
        let sent = SentIntent {
            intent,
            displayed: self.raid.as_ref().and_then(Raid::displayed_moment),
        };
        let message = self
            .sender
            .message(sent, settings.network.intent_repeats, report);
        let number = self.sender.newest();
        self.connection.send(message, now);
        self.pacer.note_sent(number, self.pace);

        let admitted = self.admission().zip(self.raid_seed());
        if let (
            Some(raid),
            Some(tuning),
            Some(shooting),
            Some(surfaces),
            Some(scenery),
            Some(((own_id, _), raid_seed)),
        ) = (
            &mut self.raid,
            &self.tuning,
            &self.shooting,
            &self.surfaces,
            &self.scenery,
            admitted,
        ) {
            raid.gather_obstacles(&mut self.obstacles, &tuning.values, seconds, settings, now);
            let context = StepContext {
                tuning: &tuning.values,
                weapon: &shooting.values.tuning().weapon,
                scenery: scenery.as_ref(),
                others: &self.obstacles,
                seconds,
            };
            let shots = raid.own.predict(intent, &context, &settings.view);
            self.body_owners.clear();
            self.body_owners
                .extend(raid.others.iter().map(|(id, _)| *id));
            let sight = raid.sight(&tuning.values, seconds, settings);
            let others = &raid.others;
            let body = |index: usize, earlier: f32| {
                let (_, other) = others.get(index)?;
                let sight = sight.map(|sight| Sight {
                    position: sight.position - f64::from(earlier / seconds),
                    ..sight
                })?;
                let drawn = other.drawn(&sight, settings.view.correction_time, now)?;
                let zones = HitZones::placed(
                    drawn.bottom,
                    drawn.body_height,
                    tuning.values.stances.radius,
                    &shooting.values.tuning().hit_zones,
                );
                Some((drawn.bottom, zones))
            };
            self.shots.step_own(
                &OwnStep {
                    shots: &shots,
                    eye: raid.own.state().eye_position(&tuning.values),
                    view: intent.view,
                    weapon: raid.own.weapon(),
                    shooting: &shooting.values,
                    surfaces: &surfaces.values,
                    raid_seed,
                    shooter: own_id.into(),
                    scenery: scenery.as_ref(),
                    others: &self.body_owners,
                    body: &body,
                    seconds,
                    marks_characters: settings.shooting.character_impacts == ImpactTiming::AtOnce,
                },
                now,
            );
        } else {
            if self.waiting.len() >= MAX_WAITING_INTENTS {
                self.waiting.pop_front();
            }
            self.waiting.push_back((number, intent));
        }
    }

    /// Reads what the server sent, then moves the playback of the other
    /// players forwards.
    fn receive(&mut self, settings: &ClientSettings, now: Instant) {
        for message in self.connection.poll(now) {
            match message {
                ServerMessage::Tuning(part) => {
                    let (record, revision) = (part.record, part.revision);
                    // The server sends a set again until it hears the
                    // client holds it: what is held is not read twice.
                    if self.held_revision(record) != revision
                        && let Some(text) = self.assembly.take(part)
                    {
                        self.receive_tuning(record, revision, &text);
                    }
                }
                ServerMessage::Snapshot(snapshot) => {
                    self.note_step(snapshot.step, now);
                    self.receive_snapshot(&snapshot, settings, now);
                }
                ServerMessage::Characters { step, characters } => {
                    self.receive_characters(step, &characters, settings, now);
                }
                ServerMessage::Events { oldest, events } => {
                    let own = self.admission().map(|(player, _)| player.into());
                    let values = round_values(
                        self.shooting.as_ref(),
                        self.surfaces.as_ref(),
                        self.raid_seed(),
                    );
                    let seconds = self.clock.step().as_secs_f32();
                    for event in self.inbox.take(oldest, events) {
                        match event {
                            RaidEvent::Scenery(scenery) => {
                                self.server_scenery = Some(scenery);
                                continue;
                            }
                            RaidEvent::Clock(clock) => {
                                self.world_clock = Some(HeardClock {
                                    clock,
                                    heard_at: now,
                                });
                                continue;
                            }
                            RaidEvent::Switches(switches) => {
                                keep_switches(&mut self.light_switches, switches);
                                continue;
                            }
                            _ => {}
                        }
                        let shown_from = match (&event, &self.raid) {
                            (RaidEvent::Shot(shot), Some(raid)) => {
                                raid.shown_from(shot.step, shot.moment)
                            }
                            _ => None,
                        };
                        self.shots
                            .take(event, own, values, seconds, shown_from, now);
                    }
                }
            }
        }
        let seconds = self.step_seconds();
        let (Some(raid), Some(tuning)) = (&mut self.raid, &self.tuning) else {
            return;
        };
        raid.playback.advance(&settings.other_players, now);
        let is_carrying_on = raid
            .sight(&tuning.values, seconds, settings)
            .is_some_and(|sight| {
                let glide_time = settings.view.correction_time;
                raid.others.iter().any(|(_, other)| {
                    other
                        .drawn(&sight, glide_time, now)
                        .is_some_and(|drawn| drawn.is_carried_on)
                })
            });
        let elapsed = now.saturating_duration_since(raid.judged_at).as_secs_f32();
        let weight = 1.0 - (-elapsed / CARRIED_ON_MEMORY).exp();
        let carried_on = f32::from(u8::from(is_carrying_on));
        raid.carried_on_share += (carried_on - raid.carried_on_share) * weight;
        raid.judged_at = now;
    }

    fn receive_tuning(&mut self, record: TuningRecord, revision: u32, text: &str) {
        let outcome = match record {
            TuningRecord::Movement => parse_record(text)
                .map(|values| self.tuning = Some(ServerTuning { revision, values })),
            TuningRecord::Shooting => parse_record::<ShootingTuning>(text).and_then(|values| {
                let values = Shooting::new(values).map_err(DataError::from)?;
                self.shooting = Some(ServerShooting { revision, values });
                Ok(())
            }),
            TuningRecord::Surfaces => parse_record(text)
                .map(|values| self.surfaces = Some(ServerSurfaces { revision, values })),
            TuningRecord::Visibility => parse_record(text)
                .map(|values| self.visibility = Some(ServerVisibility { revision, values })),
            TuningRecord::Lighting => parse_record(text)
                .map(|values| self.lighting = Some(ServerLighting { revision, values })),
        };
        if let Err(error) = outcome {
            // The server sends them again until they are acknowledged: one
            // line is enough.
            let unreadable = &mut self.unreadable_tuning[record.index()];
            if unreadable.replace(revision) != Some(revision) {
                tracing::error!("the server's {record} values cannot be read: {error}");
            }
        }
    }

    /// Takes into account what the server says of the characters that are
    /// not players, once it described the players.
    fn receive_characters(
        &mut self,
        step: u32,
        characters: &[CharacterSnapshot],
        settings: &ClientSettings,
        now: Instant,
    ) {
        let seconds = self.step_seconds();
        let (Some(tuning), Some(raid)) = (&self.tuning, &mut self.raid) else {
            return;
        };
        if is_later(raid.first_step, step) {
            return;
        }
        let step = step.wrapping_sub(raid.first_step);
        let is_newest = raid.characters_step.is_none_or(|known| step > known);
        if is_newest {
            raid.characters_step = Some(step);
        }
        let seen: Vec<Seen> = characters
            .iter()
            .map(|character| Seen {
                character: character.character,
                state: character.state,
                view: character.view,
            })
            .collect();
        raid.see_others(
            &seen,
            false,
            step,
            is_newest,
            &tuning.values,
            seconds,
            settings,
            now,
        );
    }

    /// Remembers `step`, which arrived at `now`, when it is the newest the
    /// server described: the world's clock is worked out from it.
    fn note_step(&mut self, step: u32, now: Instant) {
        if self
            .newest_step
            .is_none_or(|(newest, _)| is_later(step, newest))
        {
            self.newest_step = Some((step, now));
        }
    }

    fn receive_snapshot(&mut self, snapshot: &Snapshot, settings: &ClientSettings, now: Instant) {
        // Without the movement values nothing says how tall a character is,
        // without the shooting values nothing says how its weapon fires,
        // without the surface types nothing says what its rounds go
        // through, and without the scenery nothing says what stops it.
        let (Some(tuning), Some(shooting), Some(_), Some(scenery), Some((own_id, _))) = (
            &self.tuning,
            &self.shooting,
            &self.surfaces,
            &self.scenery,
            self.admission(),
        ) else {
            return;
        };
        let weapon = &shooting.values.tuning().weapon;
        let Some(own) = snapshot
            .players
            .iter()
            .find(|player| player.player == own_id)
        else {
            return;
        };
        let seconds = self.step_seconds();
        let is_first = self.raid.is_none();
        let raid = self.raid.get_or_insert_with(|| {
            self.view = snapshot.placement.view;
            let context = StepContext {
                tuning: &tuning.values,
                weapon,
                scenery: scenery.as_ref(),
                others: &[],
                seconds,
            };
            let waiting = self.waiting.drain(..);
            let own = first_prediction(
                own,
                snapshot,
                &self.sender,
                waiting,
                &context,
                settings,
                now,
            );
            Raid {
                first_step: snapshot.step,
                step: 0,
                placement_count: snapshot.placement.count,
                server_stats: snapshot.stats,
                own,
                status: own_status(snapshot),
                playback: Playback::new(seconds, now),
                others: Vec::new(),
                characters_step: None,
                carried_on_share: 0.0,
                judged_at: now,
            }
        });
        if is_later(raid.first_step, snapshot.step) {
            return;
        }
        let step = snapshot.step.wrapping_sub(raid.first_step);
        raid.playback.note_arrival(step, now);
        let is_newest = is_first || step > raid.step;
        raid.see_others(
            &other_players(snapshot, own_id),
            true,
            step,
            is_newest,
            &tuning.values,
            seconds,
            settings,
            now,
        );
        if !is_newest {
            return;
        }
        raid.step = step;
        raid.server_stats = snapshot.stats;
        raid.status = own_status(snapshot);
        let is_placed = snapshot.placement.count != raid.placement_count;
        raid.placement_count = snapshot.placement.count;
        if is_placed {
            self.view = snapshot.placement.view;
        }
        self.pacer.note_report(snapshot.intents, now);
        if let (false, Some(applied)) = (is_first, snapshot.intents.applied) {
            raid.gather_obstacles(&mut self.obstacles, &tuning.values, seconds, settings, now);
            let context = StepContext {
                tuning: &tuning.values,
                weapon,
                scenery: scenery.as_ref(),
                others: &self.obstacles,
                seconds,
            };
            raid.own.reconcile(
                applied,
                &armed(own, snapshot),
                is_placed,
                &context,
                &settings.view,
                now,
            );
        }
    }
}

/// What a snapshot says of the players other than `own_id`.
fn other_players(snapshot: &Snapshot, own_id: PlayerId) -> Vec<Seen> {
    snapshot
        .players
        .iter()
        .filter(|player| player.player != own_id)
        .map(|player| Seen {
            character: player.player.into(),
            state: player.state,
            view: player.view,
        })
        .collect()
}

/// The client's own character and its weapon as a snapshot gives them.
fn armed(own: &PlayerSnapshot, snapshot: &Snapshot) -> Armed {
    Armed {
        character: own.state,
        weapon: snapshot.weapon,
    }
}

/// What a snapshot says of the client's own character besides where it is.
fn own_status(snapshot: &Snapshot) -> OwnStatus {
    OwnStatus {
        projectiles: snapshot.projectiles,
        game: snapshot.status.clone(),
    }
}

/// The local character and its weapon when the server first describes
/// them: the intents sent so far, `waiting`, are applied to them at once,
/// from the newest one the server says it applied.
fn first_prediction(
    own: &PlayerSnapshot,
    snapshot: &Snapshot,
    sender: &IntentSender,
    waiting: impl Iterator<Item = (u32, MovementIntent)>,
    context: &StepContext<'_>,
    settings: &ClientSettings,
    now: Instant,
) -> Predicted {
    let mut waiting = waiting.peekable();
    let newest = sender.newest();
    let before_waiting = waiting
        .peek()
        .map_or(newest, |(number, _)| number.wrapping_sub(1));
    let applied = snapshot
        .intents
        .applied
        .filter(|applied| !is_later(before_waiting, *applied) && !is_later(*applied, newest))
        .unwrap_or(before_waiting);
    let mut predicted = Predicted::new(applied, armed(own, snapshot), context.tuning, now);
    for (number, intent) in waiting {
        if is_later(number, applied) {
            // What these intents fired was not seen flying: the server
            // tells those rounds like the rounds of anyone else.
            let _unseen = predicted.predict(intent, context, &settings.view);
        }
    }
    predicted
}
