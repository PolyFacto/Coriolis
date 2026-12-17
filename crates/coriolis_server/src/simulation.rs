//! What a server simulates: the characters of its players, as entities, and
//! the systems that advance them by one step.

use std::collections::VecDeque;

use coriolis_core::counter::is_later;
use coriolis_core::ecs::{Component, DenseStorage, Entity, Schedule, World};
use coriolis_core::math::{StartPoint, ViewAngles};
use coriolis_net::{IntentAck, Placement};
use coriolis_sim::MovementTuning;
use coriolis_sim::character::{CharacterState, MovementIntent, Stance, step_character};
use coriolis_sim::collision::{CollisionWorld, PlacedCapsule};

use crate::scene::Scene;

/// The intents a player sent that are still to be used, one per step.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct IntentQueue {
    /// The intents that wait, each with its number, oldest first.
    waiting: VecDeque<(u32, MovementIntent)>,
    /// What the latest step did, as told to the client.
    ack: IntentAck,
    /// The intent used by the latest step.
    last_used: MovementIntent,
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
    pub(crate) fn receive(&mut self, newest: u32, intents: &[MovementIntent], capacity: usize) {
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
        if let Some((number, intent)) = self.waiting.pop_front() {
            self.ack.applied = Some(number);
            self.starved_steps = 0;
            self.last_used = intent;
            return intent;
        }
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

/// Where a player looks.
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

/// What the systems need besides the entities.
pub(crate) struct Simulation {
    pub(crate) tuning: MovementTuning,
    pub(crate) scene: Scene,
    /// Duration of one step, in seconds.
    pub(crate) seconds: f32,
    /// See [`IntentQueue::take`].
    pub(crate) intent_repeat_limit: u32,
    /// The volumes of the other characters, rebuilt for each character.
    others: Vec<PlacedCapsule>,
}

impl Simulation {
    pub(crate) fn new(
        tuning: MovementTuning,
        scene: Scene,
        seconds: f32,
        intent_repeat_limit: u32,
    ) -> Self {
        Self {
            tuning,
            scene,
            seconds,
            intent_repeat_limit,
            others: Vec::new(),
        }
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
        let Some(start) = self.free_start_point(world, entity) else {
            return;
        };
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
}

/// Adds the character of a new player to the world, at a free start point.
pub(crate) fn spawn_character(world: &mut World, simulation: &mut Simulation) -> Entity {
    let entity = world.spawn();
    world.insert(entity, IntentQueue::default());
    simulation.place_at_start(world, entity);
    entity
}

/// Gives each character its intent for the step: exactly one, whatever its
/// player sent.
fn take_intents(world: &mut World, simulation: &mut Simulation) {
    for entity in world.entities_with::<IntentQueue>() {
        let Some(queue) = world.get_mut::<IntentQueue>(entity) else {
            continue;
        };
        let intent = queue.take(simulation.intent_repeat_limit);
        world.insert(entity, StepIntent(intent));
        world.insert(entity, View(intent.view));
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

/// The systems of one simulation step, in the order they run.
pub(crate) fn schedule() -> Schedule<Simulation> {
    Schedule::new()
        .with("take intents", take_intents)
        .with("move characters", move_characters)
        .with("recover fallen characters", recover_fallen)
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

    fn jumping() -> MovementIntent {
        MovementIntent {
            jump: true,
            sprint: true,
            ..walking(1.0)
        }
    }

    #[test]
    fn the_systems_run_in_a_fixed_order() {
        assert_eq!(
            schedule().names().collect::<Vec<_>>(),
            [
                "take intents",
                "move characters",
                "recover fallen characters"
            ]
        );
    }

    #[test]
    fn a_packet_that_was_overtaken_still_brings_the_intents_nobody_else_carried() {
        let mut queue = IntentQueue::default();
        queue.receive(1, &[walking(0.1)], CAPACITY);
        assert_eq!(queue.take(REPEAT_LIMIT), walking(0.1));
        // Packet 4 repeats only intent 3 and overtakes the packet of 2.
        queue.receive(4, &[walking(0.3), walking(0.4)], CAPACITY);
        queue.receive(2, &[walking(0.1), walking(0.2)], CAPACITY);
        // Intent 2 takes its place; intent 1, already used, does not return.
        for forward in [0.2, 0.3, 0.4] {
            assert_eq!(queue.take(REPEAT_LIMIT), walking(forward));
        }
        assert_eq!(queue.ack().applied, Some(4));
        // Once a later intent was used it is too late.
        queue.receive(6, &[walking(0.6)], CAPACITY);
        assert_eq!(queue.take(REPEAT_LIMIT), walking(0.6));
        queue.receive(5, &[walking(0.5)], CAPACITY);
        assert_eq!(queue.ack().waiting, 1);
        assert_eq!(queue.take(REPEAT_LIMIT), walking(0.6));
        assert_eq!(queue.ack().waiting, 0);
    }

    #[test]
    fn intents_repeated_from_packet_to_packet_are_queued_once() {
        let mut queue = IntentQueue::default();
        queue.receive(1, &[walking(0.1)], CAPACITY);
        queue.receive(2, &[walking(0.1), walking(0.2)], CAPACITY);
        queue.receive(3, &[walking(0.1), walking(0.2), walking(0.3)], CAPACITY);
        // An old packet that arrives late adds nothing.
        queue.receive(2, &[walking(0.1), walking(0.2)], CAPACITY);
        for expected in [0.1, 0.2, 0.3] {
            assert_eq!(queue.take(REPEAT_LIMIT), walking(expected));
        }
        assert!(queue.waiting.is_empty());
    }

    #[test]
    fn a_lost_packet_loses_no_key_press_when_the_next_one_repeats_it() {
        let mut queue = IntentQueue::default();
        queue.receive(1, &[walking(1.0)], CAPACITY);
        assert_eq!(queue.take(REPEAT_LIMIT), walking(1.0));
        // Packet 2, which held the jump, never arrives; packet 3 repeats it.
        queue.receive(3, &[walking(1.0), jumping(), walking(1.0)], CAPACITY);
        assert_eq!(queue.take(REPEAT_LIMIT), jumping());
        assert_eq!(queue.take(REPEAT_LIMIT), walking(1.0));
    }

    #[test]
    fn a_queue_that_overflows_drops_its_oldest_intents() {
        let mut queue = IntentQueue::default();
        for number in 1..=10_u8 {
            queue.receive(
                u32::from(number),
                &[walking(f32::from(number) / 10.0)],
                CAPACITY,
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
        queue.receive(1, &[last], CAPACITY);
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
        queue.receive(u32::MAX, &[walking(0.1)], CAPACITY);
        queue.receive(0, &[walking(0.1), walking(0.2)], CAPACITY);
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

        queue.receive(8, &[walking(0.1), walking(0.2)], CAPACITY);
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
