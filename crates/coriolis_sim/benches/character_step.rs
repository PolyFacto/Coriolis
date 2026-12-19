//! Cost of one simulation step of a character on the test ground, with the
//! real collision queries and the tuning file shipped with the engine, and
//! on a model collided against by its hundred thousand triangles.

#![expect(
    clippy::unwrap_used,
    reason = "a benchmark that cannot be prepared should fail"
)]
mod shared;

use std::hint::black_box;
use std::path::Path;

use coriolis_core::data::load_record;
use coriolis_core::math::{Vec3, ViewAngles};
use coriolis_physics::StaticCollisionWorld;
use coriolis_samples::TestGround;
use coriolis_sim::character::{CharacterState, Locomotion, MovementIntent, step_character};
use coriolis_sim::collision::CollisionWorld;
use coriolis_sim::surface::MaterialSurface;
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

/// The model of triangles the character also walks on: its low corner,
/// high above the test ground, its size in metres and its squares of two
/// triangles each.
const GROUND_CORNER: Vec3 = Vec3::new(-28.0, -28.0, 50.0);
const GROUND_SIZE: (f32, f32) = (56.0, 56.0);
const GROUND_CELLS: (u16, u16) = (224, 224);

/// Where the character is put on that model, in the model's own space.
const GROUND_START: (f32, f32) = (28.0, 20.0);

/// How far above the model the character is put before it settles.
const DROP: f32 = 0.05;

/// A situation to measure: a character, what it stands in and what is
/// asked of it.
struct Situation<'a> {
    name: &'static str,
    world: &'a StaticCollisionWorld,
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

/// The character after `steps` steps of `intent` from `start`.
fn after(
    start: Vec3,
    steps: usize,
    intent: &MovementIntent,
    tuning: &MovementTuning,
    world: &dyn CollisionWorld,
    seconds: f32,
) -> CharacterState {
    let mut state = CharacterState::standing_at(start);
    for _ in 0..steps {
        state = step_character(&state, intent, tuning, world, &[], seconds).state;
    }
    state
}

fn character_step(criterion: &mut Criterion) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/movement.ron");
    let tuning: MovementTuning = load_record(&path).unwrap();
    let model = shared::rolling_ground(GROUND_CORNER, GROUND_SIZE, GROUND_CELLS);
    assert!(model.collision.mesh().triangles().len() > 100_000);
    let world = StaticCollisionWorld::new(TestGround::generate().solids()).unwrap();
    let with_model = world
        .with_models(&[model], &|_| MaterialSurface::default())
        .unwrap();
    let on_triangles = GROUND_CORNER
        + Vec3::new(
            GROUND_START.0,
            GROUND_START.1,
            shared::ground_height(GROUND_START.0, GROUND_START.1) + DROP,
        );
    let north = walking(0.0);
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
            world: &world,
            state: CharacterState::standing_at(START),
            intent: MovementIntent::default(),
        },
        Situation {
            name: "walking on open ground",
            world: &world,
            state: after(
                START,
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
            world: &world,
            state: after(
                START,
                STEPS_TO_THE_WALL,
                &along_the_wall,
                &tuning,
                &world,
                seconds,
            ),
            intent: along_the_wall,
        },
        Situation {
            name: "airborne",
            world: &world,
            state: after(START, 1, &jumping, &tuning, &world, seconds),
            intent: MovementIntent::default(),
        },
        Situation {
            name: "walking on a hundred thousand triangles",
            world: &with_model,
            state: after(
                on_triangles,
                STEPS_TO_FULL_SPEED,
                &north,
                &tuning,
                &with_model,
                seconds,
            ),
            intent: north,
        },
    ];

    // The last one does walk on the model, not through it.
    let on_model = &situations[situations.len() - 1].state;
    assert_eq!(on_model.locomotion, Locomotion::Grounded);
    assert!(on_model.position.z > GROUND_CORNER.z - 1.0);
    assert!(on_model.position.y > on_triangles.y + 1.0);

    let mut group = criterion.benchmark_group("character step");
    for situation in &situations {
        group.bench_function(situation.name, |bencher| {
            bencher.iter(|| {
                step_character(
                    black_box(&situation.state),
                    black_box(&situation.intent),
                    &tuning,
                    situation.world,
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
