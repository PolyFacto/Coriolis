//! What a server simulates: characters, their weapons and the projectiles
//! in flight, as entities, and the systems that advance them by one step.

use std::collections::VecDeque;
use std::mem;

use coriolis_core::content::MapSettings;
use coriolis_core::counter::is_later;
use coriolis_core::data::InvalidValue;
use coriolis_core::ecs::{Component, DenseStorage, Entity, Schedule, World};
use coriolis_core::math::{StartPoint, Vec3, ViewAngles};
use coriolis_core::random::SeededRandom;
use coriolis_net::{
    CharacterId, Compensation, Hit, IntentAck, JudgedTarget, MAX_OTHER_CHARACTERS, MAX_PLAYERS,
    Placement, PlayerId, RaidEvent, SentIntent, ServerMoment, ShotEnd, ShotEvent, ShotOutcome,
    ShotPassage,
};
use coriolis_sim::character::{CharacterState, MovementIntent, Stance, step_character};
use coriolis_sim::clock::{WorldClock, WorldTime};
use coriolis_sim::collision::{CollisionWorld, PlacedCapsule};
use coriolis_sim::hit_zones::HitZones;
use coriolis_sim::penetration::round_seed;
use coriolis_sim::projectile::{
    Impact, Passage, PassageKind, Projectile, ProjectileStep, Struck, Surroundings, step_projectile,
};
use coriolis_sim::rewind::{BlendedBody, StateHistory};
use coriolis_sim::surface::{SurfaceId, SurfaceTypes};
use coriolis_sim::weapon::{Shot, WeaponState, step_held_weapon};
use coriolis_sim::{LightSwitch, LightSwitches, MovementTuning, Shooting};

use crate::rules::{HitEvent, NoRules, RaidControl, Rules};
use crate::scene::Scene;

/// Steps remembered of each character beyond the farthest a shot is judged
/// back: the step being run, and the one before the farthest, since a
/// character is looked up where it was while a round flew through a step.
const HISTORY_MARGIN_STEPS: usize = 2;

/// Distance, in metres, from the lowest point of a character beyond which
/// a round cannot touch it: more than the height of any character.
const BODY_REACH: f32 = 3.0;

/// Where a character has been during the steps remembered of it.
#[derive(Debug, Clone, Copy)]
struct Span {
    entity: Entity,
    character: CharacterId,
    /// A sphere that holds its lowest point at every moment remembered.
    middle: Vec3,
    radius: f32,
}

/// How far back in time shots are judged, in seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RewindLimits {
    /// Farthest back a shot is ever judged.
    pub(crate) max_rewind: f32,
    /// Longest delay a client is believed to draw the other characters
    /// with.
    pub(crate) max_display_delay: f32,
    /// What a claim may exceed what the connection explains by.
    pub(crate) tolerance: f32,
}

/// How far back in time the shots of a character are judged.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Rewind {
    /// In simulation steps.
    pub(crate) steps: f32,
    /// Whether the client claimed more, which it was not granted.
    pub(crate) is_cut: bool,
}

impl Component for Rewind {
    type Storage = DenseStorage<Self>;
}

/// What the server measured of the link with the client of a character.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Link {
    /// Time a packet takes to go to the client and for the answer to come
    /// back, in seconds, once measured.
    pub(crate) ping: Option<f32>,
}

impl Component for Link {
    type Storage = DenseStorage<Self>;
}

impl RewindLimits {
    /// Number of steps of `seconds` to remember of each character.
    fn history_capacity(&self, seconds: f32) -> usize {
        let steps = (self.max_rewind / seconds).ceil();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a few steps: the settings bound the rewind, which is not negative"
        )]
        let steps = steps as usize;
        steps + HISTORY_MARGIN_STEPS
    }

    /// How far back the shots of a step are judged when its intent says
    /// the client was displaying the moment `displayed`. `step` is the
    /// step being run, of `seconds`; `ping` and `waiting` are what the
    /// server itself knows of the client: the measured ping, in seconds,
    /// and how many intents waited when this one was taken.
    ///
    /// A client is never taken at its word. A moment that has not happened
    /// yet is refused: nothing is rewound. A moment older than the ping,
    /// the wait of the intent and the longest display delay explain, or
    /// older than the ceiling, is brought back to that bound.
    fn judge(
        &self,
        displayed: ServerMoment,
        step: u32,
        ping: Option<f32>,
        waiting: u8,
        seconds: f32,
    ) -> Rewind {
        if is_later(displayed.step, step) {
            return Rewind::default();
        }
        let whole = u16::try_from(step.wrapping_sub(displayed.step)).unwrap_or(u16::MAX);
        let claimed = f32::from(whole) - displayed.part;
        if claimed < 0.0 {
            return Rewind::default();
        }
        let ceiling = self.max_rewind / seconds;
        let explained = ping.map_or(ceiling, |ping| {
            (ping + self.max_display_delay + self.tolerance) / seconds + f32::from(waiting) + 1.0
        });
        let bound = ceiling.min(explained);
        Rewind {
            steps: claimed.min(bound),
            is_cut: claimed > bound,
        }
    }
}

/// The intents a player sent that are still to be used, one per step.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct IntentQueue {
    /// The intents that wait, each with its number, oldest first.
    waiting: VecDeque<(u32, SentIntent)>,
    /// What the latest step did, as told to the client.
    ack: IntentAck,
    /// The intent used by the latest step.
    last_used: MovementIntent,
    /// The moment the client said it was displaying during the intent the
    /// latest step took; nothing when the step had no intent of its own.
    displayed: Option<ServerMoment>,
    /// Number of steps in a row that found the queue empty.
    starved_steps: u32,
}

impl Component for IntentQueue {
    type Storage = DenseStorage<Self>;
}

impl IntentQueue {
    /// Queues the intents of a packet that can still be used and do not
    /// wait already. `intents` are in order and the last one is number
    /// `newest`. At most `capacity` intents wait: beyond that the oldest are
    /// dropped, so a client that sends faster than the simulation runs
    /// gains nothing.
    ///
    /// Packets arrive in any order. One that was overtaken still brings the
    /// intents the packets that overtook it had no room to repeat, as long
    /// as the step they were for has not run: they take their place among
    /// those that wait.
    pub(crate) fn receive(&mut self, newest: u32, intents: &[SentIntent], capacity: usize) {
        let mut number = newest.wrapping_sub(u32::try_from(intents.len()).unwrap_or(u32::MAX));
        for intent in intents {
            number = number.wrapping_add(1);
            let is_too_late = self
                .ack
                .applied
                .is_some_and(|applied| !is_later(number, applied));
            if is_too_late {
                continue;
            }
            let index = self
                .waiting
                .partition_point(|(queued, _)| is_later(number, *queued));
            if self
                .waiting
                .get(index)
                .is_none_or(|(queued, _)| *queued != number)
            {
                self.waiting.insert(index, (number, *intent));
            }
        }
        while self.waiting.len() > capacity {
            self.waiting.pop_front();
        }
    }

    /// The intent for the next step. When none waits, the keys held last
    /// keep acting, without the key presses, for `repeat_limit` steps; after
    /// that the character is asked nothing but keeps looking the same way.
    pub(crate) fn take(&mut self, repeat_limit: u32) -> MovementIntent {
        self.ack.waiting = u8::try_from(self.waiting.len()).unwrap_or(u8::MAX);
        if let Some((number, sent)) = self.waiting.pop_front() {
            self.ack.applied = Some(number);
            self.starved_steps = 0;
            self.last_used = sent.intent;
            self.displayed = sent.displayed;
            return sent.intent;
        }
        self.displayed = None;
        self.starved_steps = self.starved_steps.saturating_add(1);
        self.last_used = if self.starved_steps <= repeat_limit {
            self.last_used.without_presses()
        } else {
            MovementIntent {
                view: self.last_used.view,
                ..MovementIntent::default()
            }
        };
        self.last_used
    }

    /// What the latest step did with the intents, for the client that sent
    /// them.
    pub(crate) fn ack(&self) -> IntentAck {
        self.ack
    }
}

/// The intent a character follows during the current step.
#[derive(Debug, Clone, Copy, PartialEq)]
struct StepIntent(MovementIntent);

impl Component for StepIntent {
    type Storage = DenseStorage<Self>;
}

/// Which character of the raid an entity is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Character(pub(crate) CharacterId);

impl Component for Character {
    type Storage = DenseStorage<Self>;
}

/// How a round goes by the characters during a step.
#[derive(Debug, Clone, Copy)]
struct GoingBy<'a> {
    /// The round as the step starts.
    round: &'a Projectile,
    /// Seconds it flies during the step.
    seconds: f32,
    /// Whether it leaves its free path during the step by bouncing: the
    /// characters it can touch are then anywhere it can reach, not only
    /// along that path.
    turns: bool,
}

impl GoingBy<'_> {
    /// Whether the round stays farther than `BODY_REACH` from a sphere.
    fn is_far_from(self, middle: Vec3, radius: f32) -> bool {
        let clearance = radius + BODY_REACH;
        if self.turns {
            let reach = self.round.velocity.length() * self.seconds;
            self.round.position.distance(middle) > reach + clearance
        } else {
            self.round.passing(middle, self.seconds).distance > clearance
        }
    }
}

/// A round in flight.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Flight {
    projectile: Projectile,
    /// Whose weapon fired it, and its number for that weapon.
    shooter: CharacterId,
    shot: u32,
    /// How many steps back the characters it can hit are looked up, the
    /// same for its whole flight: it flies in the time of its shooter.
    rewind: f32,
    /// Seconds the next step advances it by: what was left of the step it
    /// was fired in, then a whole step each time.
    seconds_due: f32,
    /// The surfaces of the scenery it went through or bounced off so far,
    /// in order.
    passages: Vec<Passage>,
}

impl Component for Flight {
    type Storage = DenseStorage<Self>;
}

/// Where a character looks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct View(pub(crate) ViewAngles);

impl Component for View {
    type Storage = DenseStorage<Self>;
}

/// The last time the server put a character somewhere.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Placed(pub(crate) Placement);

impl Component for Placed {
    type Storage = DenseStorage<Self>;
}

/// The world's clock, where the map lies and the switches of its lights:
/// what the game sets and every client is told.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Environment {
    /// The world's clock.
    pub(crate) clock: WorldClock,
    /// Where on Earth the map lies.
    pub(crate) map: MapSettings,
    /// The switches of the lights, as last set.
    pub(crate) switches: LightSwitches,
    /// Duration of one step, in seconds, as the world's clock counts it.
    pub(crate) step_seconds: f64,
}

/// What the systems need besides the entities.
pub(crate) struct Simulation {
    pub(crate) tuning: MovementTuning,
    pub(crate) shooting: Shooting,
    /// The list of surface types in use, with what each does to a round.
    pub(crate) surfaces: SurfaceTypes,
    pub(crate) scene: Scene,
    /// Duration of one step, in seconds.
    pub(crate) seconds: f32,
    /// See [`IntentQueue::take`].
    pub(crate) intent_repeat_limit: u32,
    /// Number of the step being run, as its snapshot will carry it.
    pub(crate) step: u32,
    /// What the game adds to the simulation.
    pub(crate) rules: Box<dyn Rules>,
    /// What happened that every client must learn, in order, since the
    /// server last took it.
    pub(crate) events: Vec<RaidEvent>,
    /// What happened that only the client of one character must learn.
    pub(crate) own_events: Vec<(CharacterId, RaidEvent)>,
    /// The world's clock, the map's place and the switches of its lights.
    pub(crate) environment: Environment,
    /// How far back in time shots are judged.
    limits: RewindLimits,
    /// Whether shooters are told where the characters they hit were judged
    /// to be: a development aid.
    tells_judgements: bool,
    /// The hits of the step being run, in order, for the rules.
    hits: Vec<HitEvent>,
    /// Draws where each shot goes within the spread of its weapon.
    random: SeededRandom,
    /// What the draws of ricochets come from, which clients are told.
    raid_seed: u64,
    /// What a round went through during the step being flown, reused from
    /// one round to the next.
    passages: Vec<Passage>,
    /// The volumes of the other characters, rebuilt for each character.
    others: Vec<PlacedCapsule>,
    /// What a projectile can hit of each character but its shooter, where
    /// each was as many steps back as the projectile looks, whose it is
    /// and where its body was, in the same order.
    bodies: Vec<HitZones>,
    body_owners: Vec<CharacterId>,
    body_places: Vec<BlendedBody>,
    /// Where each character has been lately, rebuilt once the characters
    /// have moved, and a sphere that holds all of it.
    spans: Vec<Span>,
    crowd: Option<(Vec3, f32)>,
}

/// What a [`Simulation`] is built from.
pub(crate) struct SimulationParts {
    pub(crate) movement: MovementTuning,
    pub(crate) shooting: Shooting,
    pub(crate) surfaces: SurfaceTypes,
    pub(crate) scene: Scene,
    /// Duration of one step, in seconds.
    pub(crate) seconds: f32,
    /// See [`IntentQueue::take`].
    pub(crate) intent_repeat_limit: u32,
    pub(crate) rules: Box<dyn Rules>,
    /// What the spread of shots is drawn from.
    pub(crate) random_seed: u64,
    /// What the draws of ricochets come from.
    pub(crate) raid_seed: u64,
    /// How far back in time shots are judged.
    pub(crate) limits: RewindLimits,
    /// Whether shooters are told where the characters they hit were judged
    /// to be.
    pub(crate) tells_judgements: bool,
    /// The world's clock, the map's place and the switches of its lights.
    pub(crate) environment: Environment,
}

impl Simulation {
    pub(crate) fn new(parts: SimulationParts) -> Self {
        Self {
            tuning: parts.movement,
            shooting: parts.shooting,
            surfaces: parts.surfaces,
            scene: parts.scene,
            seconds: parts.seconds,
            intent_repeat_limit: parts.intent_repeat_limit,
            step: 0,
            rules: parts.rules,
            events: Vec::new(),
            own_events: Vec::new(),
            environment: parts.environment,
            limits: parts.limits,
            tells_judgements: parts.tells_judgements,
            hits: Vec::new(),
            random: SeededRandom::new(parts.random_seed),
            raid_seed: parts.raid_seed,
            passages: Vec::new(),
            others: Vec::new(),
            bodies: Vec::new(),
            body_owners: Vec::new(),
            body_places: Vec::new(),
            spans: Vec::new(),
            crowd: None,
        }
    }

    /// The moment the world's clock shows at the step being run, or the
    /// latest one between two steps.
    pub(crate) fn world_time(&self) -> WorldTime {
        self.environment
            .clock
            .time_at(self.step, self.environment.step_seconds)
    }

    /// Sets the switch named `name`, and tells every client when that
    /// changes what it says.
    pub(crate) fn set_light_switch(
        &mut self,
        name: &str,
        switch: LightSwitch,
    ) -> Result<(), InvalidValue> {
        if self.environment.switches.set(name, switch)? {
            self.events
                .push(RaidEvent::Switches(vec![(name.to_owned(), switch)]));
        }
        Ok(())
    }

    /// Lets the rules see and change the raid.
    pub(crate) fn with_rules(
        &mut self,
        world: &mut World,
        act: impl FnOnce(&mut dyn Rules, &mut RaidControl<'_>),
    ) {
        let mut rules = mem::replace(&mut self.rules, Box::new(NoRules));
        act(
            rules.as_mut(),
            &mut RaidControl {
                world,
                simulation: self,
            },
        );
        self.rules = rules;
    }

    /// Fills `bodies` with what a round of `shooter` can hit of every
    /// other character, each where it was `rewind` steps before the step
    /// being run. With `passing`, a round that flies during the step,
    /// each is where it was when that round went by on its free path
    /// rather than at the end of the step: a character that sprints covers
    /// a hand's width in one step. A character that cannot be found there,
    /// because it was placed or arrived since, is left out: it cannot be
    /// hit through its past.
    fn gather_bodies(
        &mut self,
        world: &World,
        shooter: CharacterId,
        rewind: f32,
        passing: Option<GoingBy<'_>>,
    ) {
        self.bodies.clear();
        self.body_owners.clear();
        self.body_places.clear();
        // Most rounds in flight are far from everybody: one look says so.
        let is_far_from = |(middle, radius): (Vec3, f32)| {
            passing.is_some_and(|passing| passing.is_far_from(middle, radius))
        };
        if self.crowd.is_none_or(is_far_from) {
            return;
        }
        let zones = &self.shooting.tuning().hit_zones;
        for span in &self.spans {
            if span.character == shooter {
                continue;
            }
            let Some(history) = world.get::<StateHistory>(span.entity) else {
                continue;
            };
            let body = match passing {
                None => history.body(rewind, &self.tuning),
                Some(passing) => {
                    // Far from everywhere the character has been lately:
                    // not worth finding where exactly it was.
                    if is_far_from((span.middle, span.radius)) {
                        continue;
                    }
                    history.body(rewind, &self.tuning).and_then(|body| {
                        let earlier = passing
                            .round
                            .passing(body.bottom, passing.seconds)
                            .time_left;
                        history.body(rewind + earlier / self.seconds, &self.tuning)
                    })
                }
            };
            if let Some(body) = body {
                self.bodies.push(HitZones::placed(
                    body.bottom,
                    body.body_height,
                    self.tuning.stances.radius,
                    zones,
                ));
                self.body_owners.push(span.character);
                self.body_places.push(body);
            }
        }
    }

    /// What a round can meet: the scenery as it is, and the `bodies` last
    /// gathered, which leave its shooter out.
    fn surroundings(&self) -> Surroundings<'_> {
        Surroundings {
            world: &self.scene.collision,
            bodies: &self.bodies,
            shooter: None,
        }
    }

    /// Fires one round of the weapon of `shooter`, who sees from `eye` and
    /// looks along `view`, judged `rewind` back in time. `bodies` must
    /// have been gathered for that shooter and that rewind. Returns the
    /// round when it flies, and nothing when something between the eye and
    /// the muzzle took it at once.
    fn fire(
        &mut self,
        shooter: CharacterId,
        eye: Vec3,
        view: ViewAngles,
        weapon: &WeaponState,
        shot: Shot,
        rewind: Rewind,
    ) -> Option<Flight> {
        let scatter = [self.random.unit(), self.random.unit()];
        let mut launch = self
            .shooting
            .fire(eye, view, weapon, scatter, &self.surroundings());
        launch.projectile = launch.projectile.with_seed(round_seed(
            self.raid_seed,
            u32::from(shooter.0),
            shot.number,
        ));
        if shooter.player().is_some() {
            self.own_events.push((
                shooter,
                RaidEvent::Compensation(Compensation {
                    shot: shot.number,
                    seconds: rewind.steps * self.seconds,
                    is_cut: rewind.is_cut,
                }),
            ));
        }
        self.events.push(RaidEvent::Shot(ShotEvent {
            shooter,
            shot: shot.number,
            step: self.step,
            moment: shot.moment,
            origin: launch.projectile.origin,
            velocity: launch.projectile.velocity,
        }));
        if let Some(impact) = launch.obstruction {
            self.end_flight(shooter, shot.number, &impact, Vec::new());
            return None;
        }
        // The round leaves during the step and flies the rest of it at
        // once, but its shooter aimed with the view it has as the step
        // ends. The characters are therefore looked up that much later
        // for the whole flight, as if the round left when it was aimed: a
        // shot led for the time of flight alone then hits. Nobody is
        // looked up in the future.
        let seconds_due = shot.seconds_left(self.seconds);
        Some(Flight {
            projectile: launch.projectile,
            shooter,
            shot: shot.number,
            rewind: (rewind.steps - seconds_due / self.seconds).max(0.0),
            seconds_due,
            passages: Vec::new(),
        })
    }

    /// Records that a round stopped on something, after going through
    /// `passages`: every client learns it, and the rules too when it is a
    /// character.
    fn end_flight(
        &mut self,
        shooter: CharacterId,
        shot: u32,
        impact: &Impact,
        passages: Vec<Passage>,
    ) {
        let hit = match impact.struck {
            Struck::Scenery(_) => None,
            Struck::Body { index, zone } => self.body_owners.get(index).map(|target| Hit {
                target: *target,
                zone,
                distance: impact.distance,
                flight_time: impact.flight_time,
                speed: impact.speed,
                damage: self.shooting.tuning().damage(zone),
                crossings: impact.encounters.crossings,
                bounces: impact.encounters.bounces,
                speed_lost: impact.encounters.speed_lost,
            }),
        };
        let stopped_on = match impact.struck {
            Struck::Scenery(surface) => surface,
            // A character that is no longer among those gathered: the
            // round ends as on the scenery, on the default type.
            Struck::Body { .. } => SurfaceId::DEFAULT,
        };
        if let Some(hit) = hit {
            self.hits.push(HitEvent {
                shooter,
                hit,
                passages,
            });
        }
        if let (Struck::Body { index, .. }, Some(hit), true) =
            (impact.struck, hit, self.tells_judgements)
            && let Some(place) = self.body_places.get(index)
            && shooter.player().is_some()
        {
            self.own_events.push((
                shooter,
                RaidEvent::JudgedTarget(JudgedTarget {
                    shot,
                    target: hit.target,
                    bottom: place.bottom,
                    body_height: place.body_height,
                }),
            ));
        }
        self.events.push(RaidEvent::ShotEnded(ShotEnd {
            shooter,
            shot,
            point: impact.point,
            outcome: hit.map_or(
                ShotOutcome::Scenery {
                    surface: stopped_on,
                    depth: impact.depth,
                },
                ShotOutcome::Hit,
            ),
        }));
    }

    /// Fills `others` with the volume of every character but `except`.
    fn gather_others(&mut self, world: &World, except: Entity) {
        self.others.clear();
        self.others.extend(
            world
                .iter::<CharacterState>()
                .filter(|(entity, _)| *entity != except)
                .map(|(_, state)| state.placed_capsule(&self.tuning)),
        );
    }

    /// The start point to put `entity` at: the first one where a standing
    /// character touches nobody. When every start point is taken, which
    /// needs players standing between them on purpose, it is the one
    /// farthest from everybody.
    fn free_start_point(&mut self, world: &World, entity: Entity) -> Option<StartPoint> {
        self.gather_others(world, entity);
        let capsule = self.tuning.capsule(Stance::Standing);
        let is_free = |start: &&StartPoint| {
            let bottom = CharacterState::standing_at(start.position).position;
            !self.others.iter().any(|other| {
                self.scene
                    .collision
                    .capsule_overlaps_capsule(capsule, bottom, *other)
            })
        };
        let room = |start: &StartPoint| {
            self.others
                .iter()
                .map(|other| other.bottom.distance_squared(start.position))
                .fold(f32::INFINITY, f32::min)
        };
        let starts = &self.scene.start_points;
        starts
            .iter()
            .find(is_free)
            .or_else(|| starts.iter().max_by(|a, b| room(a).total_cmp(&room(b))))
            .copied()
    }

    /// Puts the character of `entity` at a free start point, standing still,
    /// and records which way it faces.
    pub(crate) fn place_at_start(&mut self, world: &mut World, entity: Entity) {
        if let Some(start) = self.free_start_point(world, entity) {
            place(world, entity, start);
        }
    }
}

/// Puts the character of `entity` at `start`, standing still, and records
/// which way it faces.
pub(crate) fn place(world: &mut World, entity: Entity, start: StartPoint) {
    let count = world
        .get::<Placed>(entity)
        .map_or(0, |placed| placed.0.count.wrapping_add(1));
    world.insert(entity, CharacterState::standing_at(start.position));
    world.insert(entity, View(start.angles));
    world.insert(
        entity,
        Placed(Placement {
            count,
            view: start.angles,
        }),
    );
}

/// Adds the character of a new player to the world, at a free start point,
/// with its weapon.
pub(crate) fn spawn_character(
    world: &mut World,
    simulation: &mut Simulation,
    player: PlayerId,
) -> Entity {
    let entity = world.spawn();
    world.insert(entity, Character(player.into()));
    world.insert(entity, IntentQueue::default());
    world.insert(
        entity,
        WeaponState::new(&simulation.shooting.tuning().weapon),
    );
    simulation.place_at_start(world, entity);
    entity
}

/// Every character of the raid with its entity.
pub(crate) fn characters(world: &World) -> impl Iterator<Item = (Entity, CharacterId)> {
    world
        .iter::<Character>()
        .map(|(entity, character)| (entity, character.0))
}

/// The entity of a character, when it is in the raid.
pub(crate) fn entity_of(world: &World, character: CharacterId) -> Option<Entity> {
    characters(world)
        .find(|(_, other)| *other == character)
        .map(|(entity, _)| entity)
}

/// Adds a character that is no player's, standing still at `start`, under
/// the first number that is free. Nothing is added when none is.
pub(crate) fn add_other_character(world: &mut World, start: StartPoint) -> Option<CharacterId> {
    let character = (MAX_PLAYERS..MAX_PLAYERS + MAX_OTHER_CHARACTERS)
        .filter_map(|number| u8::try_from(number).ok())
        .map(CharacterId)
        .find(|character| entity_of(world, *character).is_none())?;
    let entity = world.spawn();
    world.insert(entity, Character(character));
    place(world, entity, start);
    set_intent(
        world,
        entity,
        MovementIntent {
            view: start.angles,
            ..MovementIntent::default()
        },
    );
    Some(character)
}

/// Says what a character asks for from the next move on.
pub(crate) fn set_intent(world: &mut World, entity: Entity, intent: MovementIntent) {
    world.insert(entity, StepIntent(intent));
    world.insert(entity, View(intent.view));
}

/// Number of rounds in flight.
pub(crate) fn projectile_count(world: &World) -> usize {
    world.iter::<Flight>().count()
}

/// Lets the rules say what the characters they added ask for.
fn drive_characters(world: &mut World, simulation: &mut Simulation) {
    simulation.with_rules(world, |rules, raid| rules.drive_characters(raid));
}

/// Advances every weapon by one step and fires the rounds that leave,
/// each judged as far back in time as its shooter was seeing the others.
fn fire_weapons(world: &mut World, simulation: &mut Simulation) {
    for entity in world.entities_with::<WeaponState>() {
        let (Some(weapon), Some(intent), Some(holder), Some(character)) = (
            world.get::<WeaponState>(entity).copied(),
            world.get::<StepIntent>(entity).copied(),
            world.get::<CharacterState>(entity).copied(),
            world.get::<Character>(entity).copied(),
        ) else {
            continue;
        };
        let step = step_held_weapon(
            &weapon,
            &holder,
            &intent.0,
            &simulation.shooting.tuning().weapon,
            simulation.seconds,
        );
        let eye = holder.eye_position(&simulation.tuning);
        let rewind = world.get::<Rewind>(entity).copied().unwrap_or_default();
        if !step.shots.is_empty() {
            simulation.gather_bodies(world, character.0, rewind.steps, None);
        }
        for shot in &step.shots {
            let flight =
                simulation.fire(character.0, eye, intent.0.view, &step.state, *shot, rewind);
            if let Some(flight) = flight {
                let projectile = world.spawn();
                world.insert(projectile, flight);
            }
        }
        world.insert(entity, step.state);
    }
}

/// Advances every round in flight, the ones just fired by what was left of
/// the step when they left. Each is tested against the scenery as it is and
/// against the other characters where they were as far back as when it was
/// fired: that is what its shooter sees it fly among. What a round goes
/// through or bounces off on its way is told to every client.
fn advance_projectiles(world: &mut World, simulation: &mut Simulation) {
    let mut passages = mem::take(&mut simulation.passages);
    for entity in world.entities_with::<Flight>() {
        let Some(flight) = world.get::<Flight>(entity) else {
            continue;
        };
        let (round, shooter, shot) = (flight.projectile, flight.shooter, flight.shot);
        let (rewind, seconds) = (flight.rewind, flight.seconds_due);
        let fly = |simulation: &mut Simulation, passages: &mut Vec<Passage>, turns: bool| {
            let going_by = GoingBy {
                round: &round,
                seconds,
                turns,
            };
            simulation.gather_bodies(world, shooter, rewind, Some(going_by));
            passages.clear();
            let tuning = simulation.shooting.tuning();
            step_projectile(
                &round,
                &tuning.flight(simulation.scene.fall_limit, &simulation.surfaces),
                &simulation.surroundings(),
                seconds,
                passages,
            )
        };
        let mut outcome = fly(simulation, &mut passages, false);
        let bounced = |passage: &Passage| matches!(passage.kind, PassageKind::Bounced { .. });
        if passages.iter().any(bounced) {
            // The characters were gathered along the free path of the
            // round, which it left: the step is flown again among those
            // it can reach anywhere.
            outcome = fly(simulation, &mut passages, true);
        }
        for passage in &passages {
            simulation.events.push(RaidEvent::Passage(ShotPassage {
                shooter,
                shot,
                passage: *passage,
            }));
        }
        match outcome {
            ProjectileStep::Flying(projectile) => {
                if let Some(flight) = world.get_mut::<Flight>(entity) {
                    flight.projectile = projectile;
                    flight.seconds_due = simulation.seconds;
                    flight.passages.extend_from_slice(&passages);
                }
            }
            ProjectileStep::Stopped(impact) => {
                let mut all = world
                    .get_mut::<Flight>(entity)
                    .map(|flight| mem::take(&mut flight.passages))
                    .unwrap_or_default();
                all.extend_from_slice(&passages);
                world.despawn(entity);
                simulation.end_flight(shooter, shot, &impact, all);
            }
            ProjectileStep::Expired => {
                world.despawn(entity);
                simulation.events.push(RaidEvent::ShotEnded(ShotEnd {
                    shooter,
                    shot,
                    point: round.position,
                    outcome: ShotOutcome::Expired,
                }));
            }
        }
    }
    simulation.passages = passages;
}

/// Tells the rules who was hit during the step.
fn judge_hits(world: &mut World, simulation: &mut Simulation) {
    let mut hits = mem::take(&mut simulation.hits);
    simulation.with_rules(world, |rules, raid| rules.judge(&hits, raid));
    hits.clear();
    simulation.hits = hits;
}

/// Gives each character its intent for the step: exactly one, whatever its
/// player sent. An intent also says which moment its client was displaying,
/// from which the server works out how far back the shots of the character
/// are judged; a step with no intent of its own keeps what the last one
/// gave.
fn take_intents(world: &mut World, simulation: &mut Simulation) {
    for entity in world.entities_with::<IntentQueue>() {
        let Some(queue) = world.get_mut::<IntentQueue>(entity) else {
            continue;
        };
        let intent = queue.take(simulation.intent_repeat_limit);
        let (displayed, waiting) = (queue.displayed, queue.ack.waiting);
        world.insert(entity, StepIntent(intent));
        world.insert(entity, View(intent.view));
        if let Some(displayed) = displayed {
            let ping = world.get::<Link>(entity).and_then(|link| link.ping);
            let rewind = simulation.limits.judge(
                displayed,
                simulation.step,
                ping,
                waiting,
                simulation.seconds,
            );
            world.insert(entity, rewind);
        }
    }
}

/// Advances the characters one after the other, each against where the
/// others are at that moment.
fn move_characters(world: &mut World, simulation: &mut Simulation) {
    for entity in world.entities_with::<CharacterState>() {
        let (Some(state), Some(intent)) = (
            world.get::<CharacterState>(entity).copied(),
            world.get::<StepIntent>(entity).copied(),
        ) else {
            continue;
        };
        simulation.gather_others(world, entity);
        let collision: &dyn CollisionWorld = &simulation.scene.collision;
        let step = step_character(
            &state,
            &intent.0,
            &simulation.tuning,
            collision,
            &simulation.others,
            simulation.seconds,
        );
        world.insert(entity, step.state);
    }
}

/// Puts back at a start point the characters that fell out of the scene.
fn recover_fallen(world: &mut World, simulation: &mut Simulation) {
    for entity in world.entities_with::<CharacterState>() {
        let has_fallen = world
            .get::<CharacterState>(entity)
            .is_some_and(|state| state.position.z < simulation.scene.fall_limit);
        if has_fallen {
            simulation.place_at_start(world, entity);
        }
    }
}

/// Remembers where every character is after the moves of the step, so that
/// later shots can be judged against it, and notes where each has been
/// lately.
fn record_states(world: &mut World, simulation: &mut Simulation) {
    let capacity = simulation.limits.history_capacity(simulation.seconds);
    simulation.spans.clear();
    for entity in world.entities_with::<CharacterState>() {
        let (Some(state), Some(placed), Some(character)) = (
            world.get::<CharacterState>(entity).copied(),
            world.get::<Placed>(entity).map(|placed| placed.0.count),
            world.get::<Character>(entity).map(|character| character.0),
        ) else {
            continue;
        };
        if world.get::<StateHistory>(entity).is_none() {
            world.insert(entity, StateHistory::new(capacity));
        }
        let Some(history) = world.get_mut::<StateHistory>(entity) else {
            continue;
        };
        history.record(simulation.step, placed, state);
        if let Some((middle, radius)) = history.span() {
            simulation.spans.push(Span {
                entity,
                character,
                middle,
                radius,
            });
        }
    }
    let corners = simulation.spans.iter().fold(None, |corners, span| {
        let (low, high) = (span.middle - span.radius, span.middle + span.radius);
        let (min, max) = corners.unwrap_or((low, high));
        Some((min.min(low), max.max(high)))
    });
    simulation.crowd = corners.map(|(min, max): (Vec3, Vec3)| {
        let middle = min.midpoint(max);
        (middle, middle.distance(max))
    });
}

/// The systems of one simulation step, in the order they run.
pub(crate) fn schedule() -> Schedule<Simulation> {
    Schedule::new()
        .with("take intents", take_intents)
        .with("drive characters", drive_characters)
        .with("move characters", move_characters)
        .with("recover fallen characters", recover_fallen)
        .with("record states", record_states)
        .with("fire weapons", fire_weapons)
        .with("advance projectiles", advance_projectiles)
        .with("judge hits", judge_hits)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAPACITY: usize = 4;
    const REPEAT_LIMIT: u32 = 3;

    fn walking(forward: f32) -> MovementIntent {
        MovementIntent {
            forward,
            ..MovementIntent::default()
        }
    }

    /// Hands a queue intents the client displayed nothing during.
    fn receive(queue: &mut IntentQueue, newest: u32, intents: &[MovementIntent]) {
        let sent: Vec<SentIntent> = intents
            .iter()
            .map(|intent| SentIntent {
                intent: *intent,
                displayed: None,
            })
            .collect();
        queue.receive(newest, &sent, CAPACITY);
    }

    fn jumping() -> MovementIntent {
        MovementIntent {
            jump: true,
            sprint: true,
            ..walking(1.0)
        }
    }

    const SECONDS: f32 = 1.0 / 60.0;
    const LIMITS: RewindLimits = RewindLimits {
        max_rewind: 0.25,
        max_display_delay: 0.15,
        tolerance: 0.05,
    };

    /// The rewind granted at step 1000 to a client that says it displayed
    /// the moment `steps_back` steps earlier.
    fn judged(steps_back: f32, ping: Option<f32>, waiting: u8) -> Rewind {
        const STEP: u32 = 100_000;
        let whole = steps_back.ceil();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "test values are small whole numbers of steps, and never negative"
        )]
        let displayed = ServerMoment {
            step: STEP - whole as u32,
            part: whole - steps_back,
        };
        LIMITS.judge(displayed, STEP, ping, waiting, SECONDS)
    }

    #[test]
    fn a_plausible_displayed_moment_is_granted_as_it_is() {
        // A ping of 100 ms, three intents waiting, a display delay of 50 ms:
        // about 200 ms, twelve steps.
        let rewind = judged(12.0, Some(0.1), 3);
        assert!((rewind.steps - 12.0).abs() < 1e-3);
        assert!(!rewind.is_cut);
        let between = judged(7.25, Some(0.1), 3);
        assert!((between.steps - 7.25).abs() < 1e-3, "{}", between.steps);
        assert_eq!(judged(0.0, Some(0.1), 3), Rewind::default());
    }

    #[test]
    fn a_displayed_moment_beyond_the_ceiling_is_cut_to_it() {
        // A ping of 400 ms explains a lot, but the ceiling is 250 ms.
        let rewind = judged(30.0, Some(0.4), 3);
        assert!((rewind.steps - 15.0).abs() < 1e-3, "{}", rewind.steps);
        assert!(rewind.is_cut);
        // Far in the past, or so far that the step numbers say nothing.
        assert!((judged(60_000.0, Some(0.4), 3).steps - 15.0).abs() < 1e-3);
        let ancient = ServerMoment {
            step: 1000_u32.wrapping_sub(u32::MAX / 4),
            part: 0.0,
        };
        let rewind = LIMITS.judge(ancient, 1000, Some(0.4), 3, SECONDS);
        assert!((rewind.steps - 15.0).abs() < 1e-3 && rewind.is_cut);
    }

    #[test]
    fn a_displayed_moment_the_connection_does_not_explain_is_bounded() {
        // A ping of 20 ms, one intent waiting, the longest display delay of
        // 150 ms and 50 ms of tolerance: 220 ms and two steps, 15.2 steps.
        let explained = (0.02 + 0.15 + 0.05) / SECONDS + 2.0;
        let honest = judged(5.0, Some(0.02), 1);
        assert!((honest.steps - 5.0).abs() < 1e-3 && !honest.is_cut);
        // The same client claims to have displayed something older than
        // that, but still under the ceiling.
        let limits = RewindLimits {
            max_rewind: 1.0,
            ..LIMITS
        };
        let displayed = ServerMoment {
            step: 1000 - 40,
            part: 0.0,
        };
        let rewind = limits.judge(displayed, 1000, Some(0.02), 1, SECONDS);
        assert!((rewind.steps - explained).abs() < 1e-3, "{}", rewind.steps);
        assert!(rewind.is_cut);
        // Before the ping is known only the ceiling bounds the claim.
        let unmeasured = limits.judge(displayed, 1000, None, 1, SECONDS);
        assert!((unmeasured.steps - 40.0).abs() < 1e-3 && !unmeasured.is_cut);
    }

    #[test]
    fn a_displayed_moment_in_the_future_is_refused() {
        let ahead = ServerMoment {
            step: 1003,
            part: 0.0,
        };
        assert_eq!(
            LIMITS.judge(ahead, 1000, Some(0.1), 3, SECONDS),
            Rewind::default()
        );
        let slightly_ahead = ServerMoment {
            step: 1000,
            part: 0.5,
        };
        assert_eq!(
            LIMITS.judge(slightly_ahead, 1000, Some(0.1), 3, SECONDS),
            Rewind::default()
        );
    }

    #[test]
    fn enough_steps_are_remembered_to_go_back_to_the_ceiling() {
        assert_eq!(LIMITS.history_capacity(SECONDS), 15 + HISTORY_MARGIN_STEPS);
        // Enough to find a character one step before the ceiling.
        let mut history = StateHistory::new(LIMITS.history_capacity(SECONDS));
        let tuning: MovementTuning =
            coriolis_core::data::parse_record(crate::BUILT_IN_MOVEMENT).unwrap();
        for step in 0..40 {
            history.record(step, 0, CharacterState::standing_at(Vec3::ZERO));
        }
        assert!(history.body(16.0, &tuning).is_some());
        let none = RewindLimits {
            max_rewind: 0.0,
            ..LIMITS
        };
        assert_eq!(none.history_capacity(SECONDS), HISTORY_MARGIN_STEPS);
    }

    #[test]
    fn the_systems_run_in_a_fixed_order() {
        assert_eq!(
            schedule().names().collect::<Vec<_>>(),
            [
                "take intents",
                "drive characters",
                "move characters",
                "recover fallen characters",
                "record states",
                "fire weapons",
                "advance projectiles",
                "judge hits"
            ]
        );
    }

    #[test]
    fn a_packet_that_was_overtaken_still_brings_the_intents_nobody_else_carried() {
        let mut queue = IntentQueue::default();
        receive(&mut queue, 1, &[walking(0.1)]);
        assert_eq!(queue.take(REPEAT_LIMIT), walking(0.1));
        // Packet 4 repeats only intent 3 and overtakes the packet of 2.
        receive(&mut queue, 4, &[walking(0.3), walking(0.4)]);
        receive(&mut queue, 2, &[walking(0.1), walking(0.2)]);
        // Intent 2 takes its place; intent 1, already used, does not return.
        for forward in [0.2, 0.3, 0.4] {
            assert_eq!(queue.take(REPEAT_LIMIT), walking(forward));
        }
        assert_eq!(queue.ack().applied, Some(4));
        // Once a later intent was used it is too late.
        receive(&mut queue, 6, &[walking(0.6)]);
        assert_eq!(queue.take(REPEAT_LIMIT), walking(0.6));
        receive(&mut queue, 5, &[walking(0.5)]);
        assert_eq!(queue.ack().waiting, 1);
        assert_eq!(queue.take(REPEAT_LIMIT), walking(0.6));
        assert_eq!(queue.ack().waiting, 0);
    }

    #[test]
    fn intents_repeated_from_packet_to_packet_are_queued_once() {
        let mut queue = IntentQueue::default();
        receive(&mut queue, 1, &[walking(0.1)]);
        receive(&mut queue, 2, &[walking(0.1), walking(0.2)]);
        receive(&mut queue, 3, &[walking(0.1), walking(0.2), walking(0.3)]);
        // An old packet that arrives late adds nothing.
        receive(&mut queue, 2, &[walking(0.1), walking(0.2)]);
        for expected in [0.1, 0.2, 0.3] {
            assert_eq!(queue.take(REPEAT_LIMIT), walking(expected));
        }
        assert!(queue.waiting.is_empty());
    }

    #[test]
    fn a_lost_packet_loses_no_key_press_when_the_next_one_repeats_it() {
        let mut queue = IntentQueue::default();
        receive(&mut queue, 1, &[walking(1.0)]);
        assert_eq!(queue.take(REPEAT_LIMIT), walking(1.0));
        // Packet 2, which held the jump, never arrives; packet 3 repeats it.
        receive(&mut queue, 3, &[walking(1.0), jumping(), walking(1.0)]);
        assert_eq!(queue.take(REPEAT_LIMIT), jumping());
        assert_eq!(queue.take(REPEAT_LIMIT), walking(1.0));
    }

    #[test]
    fn a_queue_that_overflows_drops_its_oldest_intents() {
        let mut queue = IntentQueue::default();
        for number in 1..=10_u8 {
            receive(
                &mut queue,
                u32::from(number),
                &[walking(f32::from(number) / 10.0)],
            );
        }
        assert_eq!(queue.waiting.len(), CAPACITY);
        assert_eq!(queue.take(REPEAT_LIMIT), walking(0.7));
    }

    #[test]
    fn held_keys_keep_acting_for_a_while_without_their_presses_then_stop() {
        let mut queue = IntentQueue::default();
        let view = ViewAngles::new(1.0, 0.2);
        let last = MovementIntent { view, ..jumping() };
        receive(&mut queue, 1, &[last]);
        assert_eq!(queue.take(REPEAT_LIMIT), last);
        for _ in 0..REPEAT_LIMIT {
            assert_eq!(queue.take(REPEAT_LIMIT), last.without_presses());
        }
        let stopped = MovementIntent {
            view,
            ..MovementIntent::default()
        };
        assert_eq!(queue.take(REPEAT_LIMIT), stopped);
        assert_eq!(queue.take(REPEAT_LIMIT), stopped);
    }

    #[test]
    fn intent_numbers_wrap_around() {
        let mut queue = IntentQueue::default();
        receive(&mut queue, u32::MAX, &[walking(0.1)]);
        receive(&mut queue, 0, &[walking(0.1), walking(0.2)]);
        assert_eq!(queue.take(REPEAT_LIMIT), walking(0.1));
        assert_eq!(queue.take(REPEAT_LIMIT), walking(0.2));
        assert!(queue.waiting.is_empty());
    }

    #[test]
    fn the_client_is_told_which_intent_was_applied_and_how_many_waited() {
        let mut queue = IntentQueue::default();
        assert_eq!(queue.ack(), IntentAck::default());
        queue.take(REPEAT_LIMIT);
        assert_eq!(queue.ack(), IntentAck::default());

        receive(&mut queue, 8, &[walking(0.1), walking(0.2)]);
        queue.take(REPEAT_LIMIT);
        let first = IntentAck {
            applied: Some(7),
            waiting: 2,
        };
        assert_eq!(queue.ack(), first);
        queue.take(REPEAT_LIMIT);
        let second = IntentAck {
            applied: Some(8),
            waiting: 1,
        };
        assert_eq!(queue.ack(), second);
        // A step that had no intent says so and applied no new one.
        queue.take(REPEAT_LIMIT);
        let starved = IntentAck {
            applied: Some(8),
            waiting: 0,
        };
        assert_eq!(queue.ack(), starved);
    }
}
