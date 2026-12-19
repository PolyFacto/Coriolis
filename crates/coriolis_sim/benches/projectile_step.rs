//! Cost of one simulation step of a thousand projectiles in flight down the
//! firing lane of the test ground, among sixteen characters: far more than
//! a full server fires, to see what shooting costs at worst; and the same
//! over a model of a hundred thousand triangles laid along the lane.
//!
//! Then what going through matter costs: a step in which each of the
//! thousand goes through a wooden panel, and one in which each goes
//! through that model, its material made a sheet.

#![expect(
    clippy::unwrap_used,
    reason = "a benchmark that cannot be prepared should fail"
)]

mod shared;

use std::hint::black_box;
use std::path::Path;

use coriolis_core::data::load_record;
use coriolis_core::math::{Aabb, Vec3};
use coriolis_core::solid::{Solid, SurfacedSolid};
use coriolis_physics::StaticCollisionWorld;
use coriolis_samples::TestGround;
use coriolis_sim::character::CharacterState;
use coriolis_sim::hit_zones::HitZones;
use coriolis_sim::projectile::{
    Flight, Passage, Projectile, ProjectileStep, Surroundings, step_projectile,
};
use coriolis_sim::surface::{MaterialSurface, Matter, SurfaceTypes};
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

/// The surface type of the panel and of the sheet the projectiles go
/// through.
const CROSSED_SURFACE: &str = "wood";

/// Thickness of that panel and of that sheet, in metres: a plank.
const CROSSED_THICKNESS: f32 = 0.02;

/// How far before the panel the projectiles that cross it are, along Y,
/// and how far it is down the lane: clear of everything else.
const PANEL_AHEAD: f32 = 5.0;
const PANEL_Y: f32 = 150.0;

/// How high the panel reaches, and the lowest the projectiles that cross
/// it fly.
const PANEL_HEIGHT: f32 = 4.0;
const LOWEST_CROSSING: f32 = 0.5;

/// How far above the middle of the model the projectiles that dive
/// through it start, in metres.
const DIVE_HEIGHT: f32 = 1.0;

fn data_file<T: coriolis_core::data::Record>(name: &str) -> T {
    load_record(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../data")
            .join(name),
    )
    .unwrap()
}

/// The characters standing down the lane, on alternating sides of it.
fn characters(movement: &MovementTuning, shooting: &ShootingTuning) -> Vec<HitZones> {
    (0..CHARACTER_COUNT)
        .map(|index| {
            let side = if index % 2 == 0 { -1.0 } else { 1.0 };
            let position = Vec3::new(
                side * CHARACTER_OFFSET,
                FIRING_LINE_Y + CHARACTER_SPACING * f32::from(index + 1),
                0.0,
            );
            let state = CharacterState::standing_at(position);
            HitZones::of(&state, movement, &shooting.hit_zones)
        })
        .collect()
}

/// The projectiles, all leaving at `velocity`, each from where `origin`
/// puts it: it is given how far down their list the projectile is, from
/// 0 to 1, and how far across the lane, from -0.5 to 0.5.
fn fired(velocity: Vec3, origin: impl Fn(f32, f32) -> Vec3) -> Vec<Projectile> {
    (0..PROJECTILE_COUNT)
        .map(|index| {
            let share = f32::from(index) / f32::from(PROJECTILE_COUNT);
            let across = (share * f32::from(CHARACTER_COUNT)).fract() - 0.5;
            Projectile::fired(origin(share, across), velocity)
        })
        .collect()
}

/// What a step of the projectiles is run with.
struct Step<'a> {
    bodies: &'a [HitZones],
    flight: Flight<'a>,
    seconds: f32,
}

impl Step<'_> {
    /// How many of `projectiles` still fly after a step in `world`, and
    /// how many surfaces they went through or bounced off in it.
    fn run(&self, world: &StaticCollisionWorld, projectiles: &[Projectile]) -> (usize, usize) {
        let surroundings = Surroundings {
            world,
            bodies: self.bodies,
            shooter: None,
        };
        let mut passages: Vec<Passage> = Vec::new();
        let mut passed = 0;
        let flying = projectiles
            .iter()
            .filter(|projectile| {
                passages.clear();
                let step = step_projectile(
                    projectile,
                    &self.flight,
                    &surroundings,
                    self.seconds,
                    &mut passages,
                );
                passed += passages.len();
                matches!(step, ProjectileStep::Flying(_))
            })
            .count();
        (flying, passed)
    }
}

/// A panel across the lane, wider than the projectiles are spread.
fn panel() -> SurfacedSolid {
    let panel = Aabb::from_corners(
        Vec3::new(-SPREAD_WIDTH, PANEL_Y, 0.0),
        Vec3::new(SPREAD_WIDTH, PANEL_Y + CROSSED_THICKNESS, PANEL_HEIGHT),
    );
    SurfacedSolid {
        solid: Solid::Box(panel),
        surface: Some(CROSSED_SURFACE),
    }
}

fn projectile_step(criterion: &mut Criterion) {
    let ground = TestGround::generate();
    let movement: MovementTuning = data_file("movement.ron");
    let shooting: ShootingTuning = data_file("shooting.ron");
    let surfaces: SurfaceTypes = data_file("surface_types.ron");
    let surface_named = |name: &str| surfaces.id_of(name).unwrap();
    let world = StaticCollisionWorld::new(ground.solids())
        .unwrap()
        .with_solid_surfaces(&surface_named);
    let seconds = FixedStepClock::new(DEFAULT_STEPS_PER_SECOND)
        .step()
        .as_secs_f32();

    let bodies = characters(&movement, &shooting);
    let muzzle_speed = shooting.munition.muzzle_speed;
    // Spread over the lane, all flying north, a few of them at a character.
    let projectiles = fired(Vec3::Y * muzzle_speed, |share, across| {
        Vec3::new(
            across * SPREAD_WIDTH,
            FIRING_LINE_Y + share * SPREAD_LENGTH,
            FLIGHT_HEIGHT,
        )
    });
    let corner = Vec3::new(-SPREAD_WIDTH / 2.0, FIRING_LINE_Y, GROUND_HEIGHT);
    let model = shared::rolling_ground(corner, (SPREAD_WIDTH, SPREAD_LENGTH), GROUND_CELLS);
    assert!(model.collision.mesh().triangles().len() > 100_000);
    let over_triangles = world
        .with_models(std::slice::from_ref(&model), &|_| {
            MaterialSurface::default()
        })
        .unwrap();

    let step = Step {
        bodies: &bodies,
        flight: shooting.flight(ground.fall_limit(), &surfaces),
        seconds,
    };
    let step_all =
        |world: &StaticCollisionWorld, projectiles: &[Projectile]| step.run(world, projectiles);
    let flying_on = |world: &StaticCollisionWorld| step_all(world, &projectiles).0;
    // Most fly on, and some meet a character, the backstop or a wave of
    // the model.
    for world in [&world, &over_triangles] {
        let flying = flying_on(world);
        assert!(
            flying > usize::from(PROJECTILE_COUNT) / 2 && flying < usize::from(PROJECTILE_COUNT)
        );
    }

    // A wooden panel across the lane, and the projectiles spread over its
    // face, a few metres before it.
    let behind_a_panel = StaticCollisionWorld::new(ground.solids().chain([panel()]))
        .unwrap()
        .with_solid_surfaces(&surface_named);
    let at_the_panel = fired(Vec3::Y * muzzle_speed, |share, across| {
        Vec3::new(
            across * SPREAD_WIDTH,
            PANEL_Y - PANEL_AHEAD,
            LOWEST_CROSSING + share * (PANEL_HEIGHT - 2.0 * LOWEST_CROSSING),
        )
    });
    // The model as a sheet, and the projectiles diving through it.
    let sheet = MaterialSurface {
        surface: surface_named(CROSSED_SURFACE),
        matter: Matter::Sheet {
            thickness: CROSSED_THICKNESS,
        },
    };
    let under_a_sheet = world.with_models(&[model], &|_| sheet).unwrap();
    let dive = Vec3::new(0.0, 1.0, -1.0).normalize() * muzzle_speed;
    let diving: Vec<Projectile> = projectiles
        .iter()
        .map(|projectile| {
            let origin = Vec3::new(
                projectile.position.x,
                projectile.position.y,
                GROUND_HEIGHT + DIVE_HEIGHT,
            );
            Projectile::fired(origin, dive)
        })
        .collect();
    // Every one of them goes through its panel, once; and through its
    // sheet, but for the few that dive onto a character.
    let (_, through_the_panel) = step_all(&behind_a_panel, &at_the_panel);
    assert_eq!(through_the_panel, usize::from(PROJECTILE_COUNT));
    let (_, through_the_sheet) = step_all(&under_a_sheet, &diving);
    assert!(
        through_the_sheet > usize::from(PROJECTILE_COUNT) * 9 / 10
            && through_the_sheet <= usize::from(PROJECTILE_COUNT)
    );

    let mut group = criterion.benchmark_group("projectile step");
    group.bench_function(
        "a thousand projectiles among sixteen characters",
        |bencher| bencher.iter(|| black_box(flying_on(&world))),
    );
    group.bench_function(
        "a thousand projectiles over a hundred thousand triangles",
        |bencher| bencher.iter(|| black_box(flying_on(&over_triangles))),
    );
    group.bench_function("a thousand projectiles each through a panel", |bencher| {
        bencher.iter(|| black_box(step_all(&behind_a_panel, &at_the_panel)));
    });
    group.bench_function(
        "a thousand projectiles each through a sheet of a hundred thousand triangles",
        |bencher| bencher.iter(|| black_box(step_all(&under_a_sheet, &diving))),
    );
    group.finish();
}

criterion_group!(benches, projectile_step);
criterion_main!(benches);
