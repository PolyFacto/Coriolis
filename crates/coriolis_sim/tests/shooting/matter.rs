//! Rounds through matter and off it: crossings, ricochets and their bounds.

use std::sync::Arc;

use coriolis_core::content::{
    CollisionMesh, CollisionSettings, ContentPath, Disappearance, MaterialRun, ModelCollision,
    PlacedCollision,
};
use coriolis_core::data::parse_record;
use coriolis_core::fingerprint::Fingerprint;
use coriolis_core::math::{Aabb, Mat4, Vec3};
use coriolis_core::solid::{Solid, SurfacedSolid};
use coriolis_physics::StaticCollisionWorld;
use coriolis_samples::TestGround;
use coriolis_sim::ShootingTuning;
use coriolis_sim::hit_zones::HitZone;
use coriolis_sim::projectile::{
    MAX_SCENERY_IMPACTS, Passage, PassageKind, Projectile, ProjectileStep, Struck, Surroundings,
    step_projectile,
};
use coriolis_sim::surface::{MaterialSurface, Matter, SurfaceId, SurfaceTypes};

use crate::common::{
    End, FALL_LIMIT, STEP, assert_near, body_at, fly_among, shipped_shooting, shipped_surfaces,
    shooting_text, surfaces_text,
};

/// Height rounds are fired at, in metres.
const CHEST: f32 = 1.2;

/// Speed of the shipped munition at the muzzle, in metres per second.
const MUZZLE_SPEED: f32 = 900.0;

/// A floor of `floor`, 1 m thick, whose top is at height 0, and on it the
/// `panels`, each of the surface type it names.
fn scenery(
    surfaces: &SurfaceTypes,
    floor: Option<&'static str>,
    panels: &[(Aabb, &'static str)],
) -> StaticCollisionWorld {
    let ground = Aabb::from_corners(Vec3::new(-50.0, -50.0, -1.0), Vec3::new(50.0, 600.0, 0.0));
    let solids = std::iter::once(SurfacedSolid {
        solid: Solid::Box(ground),
        surface: floor,
    })
    .chain(panels.iter().map(|(bounds, surface)| SurfacedSolid {
        solid: Solid::Box(*bounds),
        surface: Some(surface),
    }));
    StaticCollisionWorld::new(solids)
        .unwrap()
        .with_solid_surfaces(&|name| surfaces.id_of(name).unwrap())
}

/// A panel across the range, 3 m tall, whose near face is at `y`.
fn panel(y: f32, thickness: f32) -> Aabb {
    Aabb::from_corners(Vec3::new(-5.0, y, 0.0), Vec3::new(5.0, y + thickness, 3.0))
}

fn alone(world: &StaticCollisionWorld) -> Surroundings<'_> {
    Surroundings {
        world,
        bodies: &[],
        shooter: None,
    }
}

/// A level shot along +Y from chest height.
fn level_shot(y: f32) -> Projectile {
    Projectile::fired(Vec3::new(0.0, y, CHEST), Vec3::Y * MUZZLE_SPEED)
}

fn surface(surfaces: &SurfaceTypes, name: &str) -> SurfaceId {
    surfaces.id_of(name).unwrap()
}

fn thickness_of(passage: &Passage) -> f32 {
    match passage.kind {
        PassageKind::Crossed { thickness } => thickness,
        PassageKind::Bounced { angle } => panic!("bounced at {angle} rad"),
    }
}

fn angle_of(passage: &Passage) -> f32 {
    match passage.kind {
        PassageKind::Bounced { angle } => angle,
        PassageKind::Crossed { thickness } => panic!("crossed {thickness} m"),
    }
}

/// The shipped surface types with one piece of their text replaced.
fn surfaces_with(replacements: &[(&str, &str)]) -> SurfaceTypes {
    let mut text = surfaces_text();
    for (from, to) in replacements {
        assert!(text.contains(from), "{from} is not in the file");
        text = text.replace(from, to);
    }
    parse_record(&text).unwrap()
}

/// The shipped shooting values with one piece of their text replaced.
fn shooting_with(from: &str, to: &str) -> ShootingTuning {
    let text = shooting_text();
    assert!(text.contains(from), "{from} is not in the file");
    parse_record(&text.replace(from, to)).unwrap()
}

#[test]
fn the_same_panel_is_crossed_from_near_and_not_from_far() {
    let surfaces = shipped_surfaces();
    let tuning = shipped_shooting();
    let concrete = surface(&surfaces, "concrete");
    // 10 cm of concrete cost 600 m/s. From 10 m the round has nearly all
    // of its 900 m/s.
    let near = scenery(&surfaces, None, &[(panel(10.0, 0.10), "concrete")]);
    let (end, passages) = fly_among(level_shot(0.0), &tuning, &surfaces, &alone(&near));
    let [passage] = passages[..] else {
        panic!("{passages:?}");
    };
    assert_eq!(passage.surface, concrete);
    assert_near(thickness_of(&passage), 0.10, 1e-3);
    assert_near(passage.entry.y, 10.0, 1e-3);
    assert_near(passage.exit.y, 10.10, 1e-3);
    let speed_in = MUZZLE_SPEED * (-tuning.munition.drag * 10.0_f32).exp();
    assert_near(passage.speed_in, speed_in, 1.0);
    assert_near(passage.velocity_out.length(), speed_in - 600.0, 1.0);
    assert!(passage.velocity_out.normalize().abs_diff_eq(Vec3::Y, 1e-3));
    // It flies on and lands on the ground, which nothing goes through.
    let landing = end.impact();
    assert_eq!(landing.struck, Struck::Scenery(SurfaceId::DEFAULT));
    assert!(landing.point.y > 10.2);
    assert_eq!(landing.encounters.crossings, 1);
    assert_near(landing.encounters.speed_lost, 600.0, 1.0);

    // From 300 m it has about 600 m/s left: it stays inside, a little
    // over 8 cm deep.
    let far = scenery(&surfaces, None, &[(panel(300.0, 0.10), "concrete")]);
    let raised = Projectile::fired(Vec3::new(0.0, 0.0, 2.0), Vec3::Y * MUZZLE_SPEED);
    let (end, passages) = fly_among(raised, &tuning, &surfaces, &alone(&far));
    assert!(passages.is_empty(), "{passages:?}");
    let stuck = end.impact();
    assert_eq!(stuck.struck, Struck::Scenery(concrete));
    assert_near(stuck.point.y, 300.0, 1e-2);
    assert_near(stuck.depth, (stuck.speed - 100.0) / 6000.0, 1e-4);
    assert!(stuck.depth > 0.07 && stuck.depth < 0.10, "{}", stuck.depth);
}

#[test]
fn a_crossing_does_not_depend_on_where_the_step_boundaries_fall() {
    let surfaces = shipped_surfaces();
    let tuning = shipped_shooting();
    let world = scenery(&surfaces, None, &[(panel(40.0, 0.05), "wood")]);
    for shift in 0..7_u8 {
        // Starting points a fraction of a step apart.
        let start = 20.0 - f32::from(shift) * 0.37;
        let (_, passages) = fly_among(level_shot(start), &tuning, &surfaces, &alone(&world));
        let [passage] = passages[..] else {
            panic!("{passages:?}");
        };
        assert_near(passage.entry.y, 40.0, 1e-3);
        assert_near(thickness_of(&passage), 0.05, 1e-3);
        assert_near(passage.speed_in - passage.velocity_out.length(), 75.0, 0.01);
        let speed_in = MUZZLE_SPEED * (-tuning.munition.drag * (40.0 - start)).exp();
        assert_near(passage.speed_in, speed_in, 1.0);
    }
}

#[test]
fn two_partitions_in_a_row_add_up() {
    let surfaces = shipped_surfaces();
    let tuning = shipped_shooting();
    let wood = surface(&surfaces, "wood");
    let two = scenery(
        &surfaces,
        None,
        &[(panel(10.0, 0.05), "wood"), (panel(11.0, 0.05), "wood")],
    );
    let (end, passages) = fly_among(level_shot(0.0), &tuning, &surfaces, &alone(&two));
    assert_eq!(passages.len(), 2, "{passages:?}");
    assert!(passages.iter().all(|passage| passage.surface == wood));
    assert_near(passages[1].entry.y, 11.0, 1e-3);
    let landing = end.impact();
    assert_eq!(landing.encounters.crossings, 2);
    assert_near(landing.encounters.speed_lost, 150.0, 0.1);
    // One panel twice as thick costs the same.
    let one = scenery(&surfaces, None, &[(panel(10.0, 0.10), "wood")]);
    let (_, single) = fly_among(level_shot(0.0), &tuning, &surfaces, &alone(&one));
    assert_near(
        passages[1].velocity_out.length(),
        single[0].velocity_out.length(),
        2.0,
    );
    // Two panels that touch are one stretch of matter: one crossing.
    let touching = scenery(
        &surfaces,
        None,
        &[(panel(10.0, 0.05), "wood"), (panel(10.05, 0.05), "wood")],
    );
    let (_, joined) = fly_among(level_shot(0.0), &tuning, &surfaces, &alone(&touching));
    assert_eq!(joined.len(), 1, "{joined:?}");
    assert_near(thickness_of(&joined[0]), 0.10, 1e-3);
}

#[test]
fn a_round_that_crossed_matter_drops_sooner() {
    let surfaces = shipped_surfaces();
    let tuning = shipped_shooting();
    let open = scenery(&surfaces, None, &[]);
    let walled = scenery(&surfaces, None, &[(panel(10.0, 0.20), "wood")]);
    let free = fly_among(level_shot(0.0), &tuning, &surfaces, &alone(&open)).0;
    let slowed = fly_among(level_shot(0.0), &tuning, &surfaces, &alone(&walled)).0;
    // 20 cm of wood cost 300 m/s: the round lands well short of where it
    // would have.
    assert!(
        slowed.impact().point.y < free.impact().point.y - 50.0,
        "{} against {}",
        slowed.impact().point.y,
        free.impact().point.y
    );
    assert!(slowed.impact().flight_time > free.impact().flight_time * 0.9);
}

#[test]
fn a_character_behind_a_panel_is_hit_in_the_same_step() {
    let surfaces = shipped_surfaces();
    let tuning = shipped_shooting();
    let world = scenery(&surfaces, None, &[(panel(5.0, 0.05), "wood")]);
    // The first is behind the panel, the second behind the first.
    let bodies = [body_at(0.0, 7.0), body_at(0.0, 9.0)];
    let surroundings = Surroundings {
        world: &world,
        bodies: &bodies,
        shooter: None,
    };
    let flight = tuning.flight(FALL_LIMIT, &surfaces);
    let mut passages = Vec::new();
    let step = step_projectile(
        &level_shot(0.0),
        &flight,
        &surroundings,
        STEP,
        &mut passages,
    );
    let ProjectileStep::Stopped(hit) = step else {
        panic!("{step:?}");
    };
    // A round still stops in the first character it meets.
    assert_eq!(
        hit.struck,
        Struck::Body {
            index: 0,
            zone: HitZone::Torso
        }
    );
    // The hit says what the round went through and the speed it lost.
    assert_eq!((hit.encounters.crossings, hit.encounters.bounces), (1, 0));
    assert_near(hit.encounters.speed_lost, 75.0, 0.01);
    assert_near(hit.speed, MUZZLE_SPEED - 75.0, 10.0);
    assert!(hit.speed < MUZZLE_SPEED - 75.0);
    assert_eq!(passages.len(), 1);
    assert!(hit.depth.abs() < f32::EPSILON);
    // The time spent in the wood is not counted, the way through it is.
    assert!(hit.flight_time < STEP && hit.point.y > 6.5);
}

/// A model made of upright quads across the range, each at its distance
/// along Y and all of the material `material`.
fn sheets(distances: &[f32], material: &str) -> PlacedCollision {
    let vertices = distances
        .iter()
        .flat_map(|y| {
            [(-5.0, 0.0), (5.0, 0.0), (5.0, 3.0), (-5.0, 3.0)].map(|(x, z)| Vec3::new(x, *y, z))
        })
        .collect();
    let triangles = (0..distances.len())
        .flat_map(|quad| {
            let first = u32::try_from(quad * 4).unwrap();
            [[first, first + 1, first + 2], [first, first + 2, first + 3]]
        })
        .collect();
    let materials = vec![MaterialRun {
        material: material.to_owned(),
        triangle_count: u32::try_from(distances.len() * 2).unwrap(),
    }];
    let mesh = CollisionMesh::new(vertices, triangles, materials).unwrap();
    PlacedCollision {
        model: ContentPath::new("props/sheets").unwrap(),
        world_from_local: Mat4::IDENTITY,
        collision: Arc::new(
            ModelCollision::new(Vec::new(), mesh, CollisionSettings::default()).unwrap(),
        ),
        identity: Fingerprint::of(b"sheets"),
        disappears: Disappearance::Auto,
    }
}

#[test]
fn a_sheet_costs_its_thickness_at_each_face_crossed() {
    let surfaces = shipped_surfaces();
    let tuning = shipped_shooting();
    let wood = surface(&surfaces, "wood");
    let plank = |_: &str| MaterialSurface {
        surface: wood,
        matter: Matter::Sheet { thickness: 0.02 },
    };
    // The two planks of a crate, then two sheets 2 mm apart.
    let world = scenery(&surfaces, None, &[])
        .with_models(&[sheets(&[10.0, 11.0, 12.0, 12.002], "plank")], &plank)
        .unwrap();
    let (end, passages) = fly_among(level_shot(0.0), &tuning, &surfaces, &alone(&world));
    assert_eq!(passages.len(), 4, "{passages:?}");
    for (passage, y) in passages.iter().zip([10.0, 11.0, 12.0, 12.002]) {
        assert_eq!(passage.surface, wood);
        assert_near(passage.entry.y, y, 5e-4);
        // A sheet has no other side: the round leaves from where it met it.
        assert!(passage.exit.abs_diff_eq(passage.entry, 1e-6));
        assert_near(thickness_of(passage), 0.02, 1e-5);
        assert_near(passage.speed_in - passage.velocity_out.length(), 30.0, 0.01);
    }
    assert_eq!(end.impact().encounters.crossings, 4);

    // At an angle a sheet costs more: at 60 degrees from square on, twice.
    let slanted = Vec3::new(
        60.0_f32.to_radians().sin(),
        60.0_f32.to_radians().cos(),
        0.0,
    );
    let from_the_side = Projectile::fired(Vec3::new(-4.0, 8.0, CHEST), slanted * MUZZLE_SPEED);
    let (_, passages) = fly_among(from_the_side, &tuning, &surfaces, &alone(&world));
    assert_near(thickness_of(&passages[0]), 0.04, 1e-4);

    // The same quads with a solid material are a plane with no other
    // side: the round stops on the first, from either side.
    let solid = |_: &str| MaterialSurface::solid(wood);
    let world = scenery(&surfaces, None, &[])
        .with_models(&[sheets(&[10.0, 11.0], "plank")], &solid)
        .unwrap();
    for (from, direction, stops_at) in [(0.0, Vec3::Y, 10.0), (20.0, Vec3::NEG_Y, 11.0)] {
        let round = Projectile::fired(Vec3::new(0.0, from, CHEST), direction * MUZZLE_SPEED);
        let (end, passages) = fly_among(round, &tuning, &surfaces, &alone(&world));
        assert!(passages.is_empty(), "{passages:?}");
        assert_eq!(end.impact().struck, Struck::Scenery(wood));
        assert_near(end.impact().point.y, stops_at, 1e-3);
    }
}

/// Angle, in degrees below level, the rounds of the ricochet tests are
/// fired at the floor with.
const GRAZING_DEGREES: f32 = 10.0;

/// A round fired from 1 m up at the floor, `degrees` below level.
fn shot_at_the_floor(degrees: f32) -> Projectile {
    let (sin, cos) = degrees.to_radians().sin_cos();
    Projectile::fired(
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(0.0, cos, -sin) * MUZZLE_SPEED,
    )
}

/// The shipped surface types in which metal always bounces a round that
/// meets it under its angle.
fn sure_metal() -> SurfaceTypes {
    surfaces_with(&[("chance: 0.8", "chance: 1.0")])
}

#[test]
fn under_the_angle_a_round_bounces_as_off_a_mirror() {
    let surfaces = sure_metal();
    let tuning = shipped_shooting();
    let world = scenery(&surfaces, Some("metal"), &[]);
    let fired = shot_at_the_floor(GRAZING_DEGREES);
    let flight = tuning.flight(FALL_LIMIT, &surfaces);
    let mut passages = Vec::new();
    let step = step_projectile(&fired, &flight, &alone(&world), STEP, &mut passages);
    let [bounce] = passages[..] else {
        panic!("{passages:?}");
    };
    assert_eq!(bounce.surface, surface(&surfaces, "metal"));
    // Level and angle only bend by what gravity adds over a few metres.
    assert_near(angle_of(&bounce), GRAZING_DEGREES.to_radians(), 2e-3);
    assert_near(bounce.entry.z, 0.0, 1e-3);
    assert_near(
        bounce.entry.y,
        1.0 / GRAZING_DEGREES.to_radians().tan(),
        0.05,
    );
    assert!(bounce.exit.abs_diff_eq(bounce.entry, 1e-6));
    // It keeps the share of its speed metal leaves it, 0.7, and leaves at
    // the angle it came at.
    assert_near(bounce.velocity_out.length(), bounce.speed_in * 0.7, 0.01);
    let incoming = fired.velocity.normalize();
    let expected = Vec3::new(incoming.x, incoming.y, -incoming.z);
    assert!(
        bounce.velocity_out.normalize().abs_diff_eq(expected, 3e-3),
        "{}",
        bounce.velocity_out
    );
    // It flies on, climbing, in the same step.
    let ProjectileStep::Flying(after) = step else {
        panic!("{step:?}");
    };
    assert!(after.position.z > 0.0 && after.velocity.z > 0.0);
    assert_eq!(
        (after.encounters.bounces, after.encounters.crossings),
        (1, 0)
    );
    assert_near(after.encounters.speed_lost, bounce.speed_in * 0.3, 0.01);
    assert_near(after.flight_time, STEP, 1e-6);
}

#[test]
fn above_the_angle_or_without_the_chance_a_round_does_not_bounce() {
    let tuning = shipped_shooting();
    let stops = |surfaces: &SurfaceTypes, degrees: f32| {
        let world = scenery(surfaces, Some("metal"), &[]);
        let (end, passages) = fly_among(
            shot_at_the_floor(degrees),
            &tuning,
            surfaces,
            &alone(&world),
        );
        assert!(passages.is_empty(), "{degrees}: {passages:?}");
        let impact = end.impact();
        assert_eq!(impact.struck, Struck::Scenery(surface(surfaces, "metal")));
        // It tried to go through: a metre of metal holds it, as deep as
        // its speed takes it.
        assert_near(impact.depth, (impact.speed - 100.0) / 60_000.0, 1e-5);
    };
    // Metal bounces rounds under 20 degrees.
    stops(&sure_metal(), 30.0);
    stops(&sure_metal(), 21.0);
    // A chance of 0 never bounces.
    stops(
        &surfaces_with(&[("chance: 0.8", "chance: 0.0")]),
        GRAZING_DEGREES,
    );
    // A weapon with no bounce allowed never bounces a round either.
    let no_bounce = shooting_with("max_bounces: 3", "max_bounces: 0");
    let surfaces = sure_metal();
    let world = scenery(&surfaces, Some("metal"), &[]);
    let fired = shot_at_the_floor(GRAZING_DEGREES);
    let (end, passages) = fly_among(fired, &no_bounce, &surfaces, &alone(&world));
    assert!(passages.is_empty());
    assert!(matches!(end.impact().struck, Struck::Scenery(_)));
}

#[test]
fn the_shipped_chance_bounces_its_share_of_the_rounds() {
    const SHOTS: u32 = 2000;
    let surfaces = shipped_surfaces();
    let tuning = shipped_shooting();
    let world = scenery(&surfaces, Some("metal"), &[]);
    let flight = tuning.flight(FALL_LIMIT, &surfaces);
    let mut passages = Vec::new();
    let mut bounced = 0_u32;
    for shot in 0..SHOTS {
        passages.clear();
        let seed = coriolis_sim::penetration::round_seed(77, 2, shot);
        let fired = shot_at_the_floor(GRAZING_DEGREES).with_seed(seed);
        let step = step_projectile(&fired, &flight, &alone(&world), STEP, &mut passages);
        // The same round has the same fate every time.
        let mut again = Vec::new();
        assert_eq!(
            step_projectile(&fired, &flight, &alone(&world), STEP, &mut again),
            step
        );
        assert_eq!(again, passages);
        bounced += u32::from(!passages.is_empty());
    }
    // Metal bounces 8 rounds in 10 under its angle.
    let share = f64::from(bounced) / f64::from(SHOTS);
    assert!((share - 0.8).abs() < 0.03, "{share}");
}

/// A metal floor and, 2 m above it, a slab 5 mm thick of `ceiling`.
fn corridor(surfaces: &SurfaceTypes, ceiling: &'static str) -> StaticCollisionWorld {
    let slab = Aabb::from_corners(Vec3::new(-5.0, -5.0, 2.0), Vec3::new(5.0, 300.0, 2.005));
    scenery(surfaces, Some("metal"), &[(slab, ceiling)])
}

#[test]
fn the_bounces_of_a_round_are_bounded_and_it_then_tries_to_cross() {
    // Metal and concrete that always bounce, and metal that takes no speed.
    let surfaces = surfaces_with(&[
        (
            "chance: 0.8, speed_kept: 0.7",
            "chance: 1.0, speed_kept: 1.0",
        ),
        ("chance: 0.6", "chance: 1.0"),
    ]);
    let (metal, concrete) = (surface(&surfaces, "metal"), surface(&surfaces, "concrete"));
    let fired = shot_at_the_floor(GRAZING_DEGREES);

    // Between a floor and a ceiling of metal a round with three bounces
    // bounces three times, then stays in the metal it meets next.
    let tuning = shipped_shooting();
    let world = corridor(&surfaces, "metal");
    let (end, passages) = fly_among(fired, &tuning, &surfaces, &alone(&world));
    assert_eq!(passages.len(), 3, "{passages:?}");
    assert!(
        passages
            .iter()
            .all(|passage| matches!(passage.kind, PassageKind::Bounced { .. }))
    );
    let heights: Vec<f32> = passages.iter().map(|passage| passage.entry.z).collect();
    assert_near(heights[0], 0.0, 1e-3);
    assert_near(heights[1], 2.0, 1e-3);
    assert_near(heights[2], 0.0, 1e-3);
    let last = end.impact();
    assert_eq!(last.struck, Struck::Scenery(metal));
    assert_eq!(last.encounters.bounces, 3);
    assert_near(last.point.z, 2.0, 1e-3);

    // With one bounce allowed, the round bounces off the floor, then goes
    // through the concrete slab it would have bounced off: 5 mm met at 10
    // degrees are close to 3 cm of matter.
    let one_bounce = shooting_with("max_bounces: 3", "max_bounces: 1");
    let world = corridor(&surfaces, "concrete");
    let (_, passages) = fly_among(fired, &one_bounce, &surfaces, &alone(&world));
    assert!(passages.len() >= 2, "{passages:?}");
    assert!(matches!(passages[0].kind, PassageKind::Bounced { .. }));
    assert_eq!(passages[1].surface, concrete);
    assert_near(
        thickness_of(&passages[1]),
        0.005 / GRAZING_DEGREES.to_radians().sin(),
        2e-3,
    );
    // With its three bounces it bounces off the slab instead.
    let (_, passages) = fly_among(fired, &tuning, &surfaces, &alone(&world));
    assert!(matches!(passages[1].kind, PassageKind::Bounced { .. }));
    assert_eq!(passages[1].surface, concrete);
}

#[test]
fn a_bounce_that_would_leave_the_round_spent_does_not_happen() {
    // Metal that keeps a tenth of the speed: under 100 m/s, a round is
    // spent.
    let surfaces = surfaces_with(&[(
        "chance: 0.8, speed_kept: 0.7",
        "chance: 1.0, speed_kept: 0.1",
    )]);
    let tuning = shipped_shooting();
    let world = scenery(&surfaces, Some("metal"), &[]);
    let fired = shot_at_the_floor(GRAZING_DEGREES);
    let (end, passages) = fly_among(fired, &tuning, &surfaces, &alone(&world));
    assert!(passages.is_empty(), "{passages:?}");
    assert_eq!(
        end.impact().struck,
        Struck::Scenery(surface(&surfaces, "metal"))
    );
}

#[test]
fn a_row_of_panes_ends_the_round_at_the_bound() {
    const PANES: u8 = 20;
    let surfaces = shipped_surfaces();
    let tuning = shipped_shooting();
    let glass = surface(&surfaces, "glass");
    // A pane of 1 cm costs 10 m/s: speed alone would take the round
    // through all twenty.
    let panes: Vec<(Aabb, &'static str)> = (0..PANES)
        .map(|pane| (panel(2.0 + f32::from(pane) * 0.5, 0.01), "glass"))
        .collect();
    let world = scenery(&surfaces, None, &panes);
    let flight = tuning.flight(FALL_LIMIT, &surfaces);
    let mut passages = Vec::new();
    // All of them stand within the stretch of one step.
    let step = step_projectile(
        &level_shot(0.0),
        &flight,
        &alone(&world),
        STEP,
        &mut passages,
    );
    assert_eq!(passages.len(), usize::from(MAX_SCENERY_IMPACTS));
    let ProjectileStep::Stopped(impact) = step else {
        panic!("{step:?}");
    };
    assert_eq!(impact.struck, Struck::Scenery(glass));
    assert_eq!(impact.encounters.crossings, MAX_SCENERY_IMPACTS);
    assert_near(
        impact.point.y,
        2.0 + f32::from(MAX_SCENERY_IMPACTS) * 0.5,
        1e-3,
    );
    assert!(impact.speed > 700.0);
}

#[test]
fn the_default_type_stops_a_round_as_before() {
    let surfaces = shipped_surfaces();
    let tuning = shipped_shooting();
    // A panel that names no type, thin as paper, met square on and at a
    // grazing angle.
    let ground = Aabb::from_corners(Vec3::new(-50.0, -50.0, -1.0), Vec3::new(50.0, 600.0, 0.0));
    let world =
        StaticCollisionWorld::new([Solid::Box(ground), Solid::Box(panel(10.0, 0.001))]).unwrap();
    for fired in [level_shot(0.0), shot_at_the_floor(2.0)] {
        let (end, passages) = fly_among(fired, &tuning, &surfaces, &alone(&world));
        assert!(passages.is_empty(), "{passages:?}");
        let impact = end.impact();
        assert_eq!(impact.struck, Struck::Scenery(SurfaceId::DEFAULT));
        assert!(impact.depth.abs() < f32::EPSILON);
        assert_eq!(impact.encounters.impacts(), 0);
    }
    assert!(matches!(
        fly_among(level_shot(0.0), &tuning, &surfaces, &alone(&world)).0,
        End::Stopped(_)
    ));
}

/// The test ground as the shipped surface types make it.
fn test_ground(surfaces: &SurfaceTypes) -> (TestGround, StaticCollisionWorld) {
    let ground = TestGround::generate();
    let world = StaticCollisionWorld::new(ground.solids())
        .unwrap()
        .with_solid_surfaces(&|name| surfaces.id_of(name).unwrap());
    (ground, world)
}

/// How far in front of a panel or a plate the rounds of these tests are
/// fired from: where the firing line is from the near panels.
const FIRING_DISTANCE: f32 = 10.0;

#[test]
fn each_row_of_the_test_ground_has_a_panel_crossed_and_one_that_stops() {
    let surfaces = shipped_surfaces();
    let tuning = shipped_shooting();
    let (ground, world) = test_ground(&surfaces);
    let mut crossed: Vec<&str> = Vec::new();
    let mut stopped: Vec<&str> = Vec::new();
    for panel in ground.panels() {
        let fired = Projectile::fired(
            panel.face - Vec3::Y * FIRING_DISTANCE,
            Vec3::Y * MUZZLE_SPEED,
        );
        let (end, passages) = fly_among(fired, &tuning, &surfaces, &alone(&world));
        let impact = end.impact();
        let id = surface(&surfaces, panel.surface);
        if impact.struck == Struck::Scenery(id) {
            // It stayed in the panel.
            assert!(passages.is_empty(), "{panel:?}: {passages:?}");
            assert!(impact.depth > 0.0 && impact.depth < panel.thickness);
            stopped.push(panel.surface);
        } else {
            // It came through every board and marked the silhouette.
            assert_eq!(passages.len(), usize::from(panel.boards), "{panel:?}");
            for passage in &passages {
                assert_eq!(passage.surface, id);
                assert_near(thickness_of(passage), panel.thickness, 1e-3);
            }
            assert_eq!(impact.struck, Struck::Scenery(SurfaceId::DEFAULT));
            assert_near(impact.point.y, panel.silhouette.y, 1e-2);
            if panel.boards == 1 {
                crossed.push(panel.surface);
            }
        }
    }
    for row in ground.panel_surfaces() {
        assert!(crossed.contains(&row), "no panel of {row} is crossed");
        assert!(stopped.contains(&row), "no panel of {row} stops a round");
    }
    // The partition of two boards is crossed.
    assert!(ground.panels().iter().any(|panel| panel.boards == 2));

    // The far panel is one of those that are crossed near the firing
    // line: from the line it holds the round, from near it does not.
    let far = ground.far_panel().unwrap();
    let id = surface(&surfaces, far.surface);
    let lane_start = ground.panels()[0].face.y - FIRING_DISTANCE;
    // Aimed high enough for the drop over 255 m.
    let from_the_line = Vec3::new(far.face.x, lane_start, far.face.z + 0.5);
    let fired = Projectile::fired(from_the_line, Vec3::Y * MUZZLE_SPEED);
    let (end, passages) = fly_among(fired, &tuning, &surfaces, &alone(&world));
    assert!(passages.is_empty(), "{passages:?}");
    assert_eq!(end.impact().struck, Struck::Scenery(id));
    assert_near(end.impact().point.y, far.face.y, 1e-2);
    let from_near = Projectile::fired(far.face - Vec3::Y * FIRING_DISTANCE, Vec3::Y * MUZZLE_SPEED);
    let (end, passages) = fly_among(from_near, &tuning, &surfaces, &alone(&world));
    assert_eq!(passages.len(), 1);
    assert_near(end.impact().point.y, far.silhouette.y, 1e-2);
}

/// How far in front of the middle of a plate the rounds of the test below
/// are fired from.
const PLATE_FIRING_DISTANCE: f32 = 4.0;

#[test]
fn the_plates_of_the_test_ground_bounce_rounds_under_their_angle() {
    // The shipped values, with the chance out of the way.
    let surfaces = surfaces_with(&[
        ("chance: 0.8", "chance: 1.0"),
        ("chance: 0.6", "chance: 1.0"),
    ]);
    let tuning = shipped_shooting();
    let (ground, world) = test_ground(&surfaces);
    let bounces_under = |name: &str| match surfaces.get(surface(&surfaces, name)).ricochet {
        coriolis_sim::surface::Ricochet::Below { angle_degrees, .. } => angle_degrees,
        coriolis_sim::surface::Ricochet::Never => panic!("{name} never bounces a round"),
    };
    let mut bounced = 0;
    for plate in ground.plates() {
        // From between the panels and the plates, which stand behind them.
        let fired = Projectile::fired(
            plate.middle - Vec3::Y * PLATE_FIRING_DISTANCE,
            Vec3::Y * MUZZLE_SPEED,
        );
        let (end, passages) = fly_among(fired, &tuning, &surfaces, &alone(&world));
        let id = surface(&surfaces, plate.surface);
        if plate.slope.to_degrees() < bounces_under(plate.surface) {
            let first = passages[0];
            assert_eq!(first.surface, id);
            assert_near(angle_of(&first), plate.slope, 2e-3);
            assert_near(first.entry.y, plate.middle.y, 0.05);
            // What bounced is caught by the wall behind the plate.
            let caught = end.impact();
            assert_eq!(caught.struck, Struck::Scenery(SurfaceId::DEFAULT));
            assert!(caught.point.y > plate.middle.y && caught.point.y < plate.middle.y + 5.0);
            assert!(caught.point.z > plate.middle.z);
            bounced += 1;
        } else {
            // Too steep to bounce: it goes into the plate and stays.
            assert!(passages.is_empty(), "{plate:?}: {passages:?}");
            assert_eq!(end.impact().struck, Struck::Scenery(id));
        }
    }
    assert_eq!(bounced, 2);
}
