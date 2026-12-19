//! Cost of one simulation step of a thousand projectiles in flight down the
//! firing lane of the test ground, among sixteen characters: far more than
//! a full server fires, to see what shooting costs at worst; and the same
//! over a model of a hundred thousand triangles laid along the lane.

#![expect(
    clippy::unwrap_used,
    reason = "a benchmark that cannot be prepared should fail"
)]

mod shared;

use std::hint::black_box;
use std::path::Path;

use coriolis_core::data::load_record;
use coriolis_core::math::Vec3;
use coriolis_physics::StaticCollisionWorld;
use coriolis_samples::TestGround;
use coriolis_sim::character::CharacterState;
use coriolis_sim::hit_zones::HitZones;
use coriolis_sim::projectile::{Projectile, ProjectileStep, Surroundings, step_projectile};
use coriolis_sim::surface::SurfaceId;
use coriolis_sim::{DEFAULT_STEPS_PER_SECOND, FixedStepClock, MovementTuning, ShootingTuning};
use criterion::{Criterion, criterion_group, criterion_main};

/// Number of projectiles in flight.
const PROJECTILE_COUNT: u16 = 1000;

/// Number of characters standing in the lane.
const CHARACTER_COUNT: u16 = 16;

/// Where the firing line of the test ground is, along Y.
const FIRING_LINE_Y: f32 = 15.2;

/// Distance between two characters along the lane, and how far from its
/// middle they stand, on alternating sides.
const CHARACTER_SPACING: f32 = 18.0;
const CHARACTER_OFFSET: f32 = 3.0;

/// Height the projectiles fly at, and the width and length of the stretch
/// of the lane they are spread over.
const FLIGHT_HEIGHT: f32 = 1.4;
const SPREAD_WIDTH: f32 = 8.0;
const SPREAD_LENGTH: f32 = 280.0;

/// The squares of the model laid under the projectiles, across and along
/// the lane: a hundred thousand triangles.
const GROUND_CELLS: (u16, u16) = (32, 1568);

/// How high the middle of that model is: its waves pass 20 cm under the
/// projectiles.
const GROUND_HEIGHT: f32 = 1.1;

fn data_file<T: coriolis_core::data::Record>(name: &str) -> T {
    load_record(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../data")
            .join(name),
    )
    .unwrap()
}

fn projectile_step(criterion: &mut Criterion) {
    let ground = TestGround::generate();
    let world = StaticCollisionWorld::new(ground.solids()).unwrap();
    let movement: MovementTuning = data_file("movement.ron");
    let shooting: ShootingTuning = data_file("shooting.ron");
    let seconds = FixedStepClock::new(DEFAULT_STEPS_PER_SECOND)
        .step()
        .as_secs_f32();

    let bodies: Vec<HitZones> = (0..CHARACTER_COUNT)
        .map(|index| {
            let side = if index % 2 == 0 { -1.0 } else { 1.0 };
            let position = Vec3::new(
                side * CHARACTER_OFFSET,
                FIRING_LINE_Y + CHARACTER_SPACING * f32::from(index + 1),
                0.0,
            );
            let state = CharacterState::standing_at(position);
            HitZones::of(&state, &movement, &shooting.hit_zones)
        })
        .collect();
    // Spread over the lane, all flying north, a few of them at a character.
    let projectiles: Vec<Projectile> = (0..PROJECTILE_COUNT)
        .map(|index| {
            let share = f32::from(index) / f32::from(PROJECTILE_COUNT);
            let across = (share * f32::from(CHARACTER_COUNT)).fract() - 0.5;
            let origin = Vec3::new(
                across * SPREAD_WIDTH,
                FIRING_LINE_Y + share * SPREAD_LENGTH,
                FLIGHT_HEIGHT,
            );
            Projectile::fired(origin, Vec3::Y * shooting.munition.muzzle_speed)
        })
        .collect();
    let corner = Vec3::new(-SPREAD_WIDTH / 2.0, FIRING_LINE_Y, GROUND_HEIGHT);
    let model = shared::rolling_ground(corner, (SPREAD_WIDTH, SPREAD_LENGTH), GROUND_CELLS);
    assert!(model.collision.mesh().triangles().len() > 100_000);
    let over_triangles = world
        .with_models(&[model], &|_| SurfaceId::DEFAULT)
        .unwrap();

    let ballistics = shooting.ballistics();
    let limits = shooting.flight_limits(ground.fall_limit());
    let flying_on = |world: &StaticCollisionWorld| {
        let surroundings = Surroundings {
            world,
            bodies: &bodies,
            shooter: None,
        };
        projectiles
            .iter()
            .filter(|projectile| {
                let step = step_projectile(projectile, ballistics, limits, &surroundings, seconds);
                matches!(step, ProjectileStep::Flying(_))
            })
            .count()
    };
    // Most fly on, and some meet a character, the backstop or a wave of
    // the model.
    for world in [&world, &over_triangles] {
        let flying = flying_on(world);
        assert!(
            flying > usize::from(PROJECTILE_COUNT) / 2 && flying < usize::from(PROJECTILE_COUNT)
        );
    }

    let mut group = criterion.benchmark_group("projectile step");
    group.bench_function(
        "a thousand projectiles among sixteen characters",
        |bencher| bencher.iter(|| black_box(flying_on(&world))),
    );
    group.bench_function(
        "a thousand projectiles over a hundred thousand triangles",
        |bencher| bencher.iter(|| black_box(flying_on(&over_triangles))),
    );
    group.finish();
}

criterion_group!(benches, projectile_step);
criterion_main!(benches);
