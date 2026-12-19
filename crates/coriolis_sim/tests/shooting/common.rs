//! A small range with the real collision queries and the tuning files
//! shipped with the engine.

use std::fs;
use std::path::{Path, PathBuf};

use coriolis_core::data::{load_record, parse_record};
use coriolis_core::math::{Aabb, Vec3};
use coriolis_core::solid::Solid;
use coriolis_physics::StaticCollisionWorld;
use coriolis_sim::character::CharacterState;
use coriolis_sim::hit_zones::HitZones;
use coriolis_sim::projectile::{
    Impact, Passage, Projectile, ProjectileStep, Surroundings, step_projectile,
};
use coriolis_sim::surface::SurfaceTypes;
use coriolis_sim::{MovementTuning, Shooting, ShootingTuning};

/// Duration of one simulation step, in seconds.
pub(crate) const STEP: f32 = 1.0 / 60.0;

/// Height below which a projectile has left the range.
pub(crate) const FALL_LIMIT: f32 = -20.0;

/// Where the near face of the wall across the range is, along Y.
pub(crate) const WALL_Y: f32 = 100.0;

/// Thickness of that wall: a sheet a fast bullet flies far past in a step.
pub(crate) const WALL_THICKNESS: f32 = 0.01;

fn data_file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../data")
        .join(name)
}

/// The movement values shipped with the engine.
pub(crate) fn shipped_movement() -> MovementTuning {
    load_record(&data_file("movement.ron")).unwrap()
}

/// The text of the shooting file shipped with the engine.
pub(crate) fn shooting_text() -> String {
    fs::read_to_string(data_file("shooting.ron")).unwrap()
}

/// The shooting values shipped with the engine.
pub(crate) fn shipped_shooting() -> ShootingTuning {
    parse_record(&shooting_text()).unwrap()
}

/// The text of the list of surface types shipped with the engine.
pub(crate) fn surfaces_text() -> String {
    fs::read_to_string(data_file("surface_types.ron")).unwrap()
}

/// The surface types shipped with the engine.
pub(crate) fn shipped_surfaces() -> SurfaceTypes {
    parse_record(&surfaces_text()).unwrap()
}

/// The shipped shooting values with one piece of their text replaced,
/// ready for use.
pub(crate) fn shooting_with(from: &str, to: &str) -> Shooting {
    let text = shooting_text();
    assert!(text.contains(from), "{from} is not in the file");
    Shooting::new(parse_record(&text.replace(from, to)).unwrap()).unwrap()
}

/// A floor whose top is at height 0 and, across it, a thin wall 3 m tall
/// whose near face is at [`WALL_Y`].
pub(crate) fn range() -> StaticCollisionWorld {
    let floor = Aabb::from_corners(Vec3::new(-50.0, -50.0, -1.0), Vec3::new(50.0, 600.0, 0.0));
    let wall = Aabb::from_corners(
        Vec3::new(-10.0, WALL_Y, 0.0),
        Vec3::new(10.0, WALL_Y + WALL_THICKNESS, 3.0),
    );
    StaticCollisionWorld::new([Solid::Box(floor), Solid::Box(wall)]).unwrap()
}

/// A floor and nothing else.
pub(crate) fn open_ground() -> StaticCollisionWorld {
    let floor = Aabb::from_corners(Vec3::new(-50.0, -50.0, -1.0), Vec3::new(50.0, 600.0, 0.0));
    StaticCollisionWorld::new([Solid::Box(floor)]).unwrap()
}

/// The hit zones of a character standing still at a point of the floor.
pub(crate) fn body_at(x: f32, y: f32) -> HitZones {
    let state = CharacterState::standing_at(Vec3::new(x, y, 0.0));
    HitZones::of(&state, &shipped_movement(), &shipped_shooting().hit_zones)
}

/// How a flight ended.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum End {
    Stopped(Impact),
    Expired,
}

impl End {
    /// The impact of a flight that is expected to have stopped.
    #[track_caller]
    pub(crate) fn impact(self) -> Impact {
        match self {
            Self::Stopped(impact) => impact,
            Self::Expired => panic!("the projectile met nothing"),
        }
    }
}

/// Flies a projectile step by step until it ends, with the shipped
/// surface types.
pub(crate) fn fly(
    projectile: Projectile,
    tuning: &ShootingTuning,
    surroundings: &Surroundings<'_>,
) -> End {
    fly_among(projectile, tuning, &shipped_surfaces(), surroundings).0
}

/// Flies a projectile step by step until it ends: how it ended and every
/// surface it went through or bounced off, in order.
pub(crate) fn fly_among(
    mut projectile: Projectile,
    tuning: &ShootingTuning,
    surfaces: &SurfaceTypes,
    surroundings: &Surroundings<'_>,
) -> (End, Vec<Passage>) {
    let flight = tuning.flight(FALL_LIMIT, surfaces);
    let mut passages = Vec::new();
    loop {
        match step_projectile(&projectile, &flight, surroundings, STEP, &mut passages) {
            ProjectileStep::Flying(next) => projectile = next,
            ProjectileStep::Stopped(impact) => return (End::Stopped(impact), passages),
            ProjectileStep::Expired => return (End::Expired, passages),
        }
    }
}

/// Asserts that two lengths are within a tolerance of each other.
#[track_caller]
pub(crate) fn assert_near(actual: f32, expected: f32, tolerance: f32) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} is not within {tolerance} of {expected}"
    );
}
