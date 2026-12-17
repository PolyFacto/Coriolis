//! Cost of one simulation step of a character on the test ground, with the
//! real collision queries and the tuning file shipped with the engine.

#![expect(
    clippy::unwrap_used,
    reason = "a benchmark that cannot be prepared should fail"
)]
use std::hint::black_box;
use std::path::Path;

use coriolis_core::data::load_record;
use coriolis_core::math::{Vec3, ViewAngles};
use coriolis_physics::StaticCollisionWorld;
use coriolis_samples::TestGround;
use coriolis_sim::character::{CharacterState, MovementIntent, step_character};
use coriolis_sim::collision::CollisionWorld;
use coriolis_sim::{DEFAULT_STEPS_PER_SECOND, FixedStepClock, MovementTuning};
use criterion::{Criterion, criterion_group, criterion_main};

/// Where the character is put before each situation, in the middle of the
/// room of the test ground.
const START: Vec3 = Vec3::new(0.0, -3.5, 0.0);

/// Yaw, in degrees, that walks from the start into the east wall of the
/// room at an angle.
const TOWARDS_THE_WALL: f32 = -45.0;

/// Number of steps after which the character walking that way slides along
/// the wall.
const STEPS_TO_THE_WALL: usize = 114;

/// Number of steps after which a character walking from rest has reached
/// its speed.
const STEPS_TO_FULL_SPEED: usize = 30;

/// A situation to measure: a character and what is asked of it.
struct Situation {
    name: &'static str,
    state: CharacterState,
    intent: MovementIntent,
}

fn walking(yaw_degrees: f32) -> MovementIntent {
    MovementIntent {
        forward: 1.0,
        view: ViewAngles::new(yaw_degrees.to_radians(), 0.0),
        ..MovementIntent::default()
    }
}

/// The character after `steps` steps of `intent` from the start.
fn after(
    steps: usize,
    intent: &MovementIntent,
    tuning: &MovementTuning,
    world: &dyn CollisionWorld,
    seconds: f32,
) -> CharacterState {
    let mut state = CharacterState::standing_at(START);
    for _ in 0..steps {
        state = step_character(&state, intent, tuning, world, &[], seconds).state;
    }
    state
}

fn character_step(criterion: &mut Criterion) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/movement.ron");
    let tuning: MovementTuning = load_record(&path).unwrap();
    let world = StaticCollisionWorld::new(TestGround::generate().solids()).unwrap();
    let seconds = FixedStepClock::new(DEFAULT_STEPS_PER_SECOND)
        .step()
        .as_secs_f32();
    let along_the_wall = walking(TOWARDS_THE_WALL);
    let jumping = MovementIntent {
        jump: true,
        ..MovementIntent::default()
    };

    let situations = [
        Situation {
            name: "standing still",
            state: CharacterState::standing_at(START),
            intent: MovementIntent::default(),
        },
        Situation {
            name: "walking on open ground",
            state: after(
                STEPS_TO_FULL_SPEED,
                &along_the_wall,
                &tuning,
                &world,
                seconds,
            ),
            intent: along_the_wall,
        },
        Situation {
            name: "sliding along a wall",
            state: after(STEPS_TO_THE_WALL, &along_the_wall, &tuning, &world, seconds),
            intent: along_the_wall,
        },
        Situation {
            name: "airborne",
            state: after(1, &jumping, &tuning, &world, seconds),
            intent: MovementIntent::default(),
        },
    ];

    let mut group = criterion.benchmark_group("character step");
    for situation in &situations {
        group.bench_function(situation.name, |bencher| {
            bencher.iter(|| {
                step_character(
                    black_box(&situation.state),
                    black_box(&situation.intent),
                    &tuning,
                    &world,
                    &[],
                    seconds,
                )
            });
        });
    }
    group.finish();
}

criterion_group!(benches, character_step);
criterion_main!(benches);
