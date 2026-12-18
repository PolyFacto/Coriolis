//! The district is walked on foot: from the street, through a door, along
//! a corridor and up every flight of stairs to the top floor.

use coriolis_core::math::{Vec3, ViewAngles};
use coriolis_physics::StaticCollisionWorld;
use coriolis_samples::{Axis, Building, District, ObjectModel};
use coriolis_sim::character::MovementIntent;

use crate::common::{Run, STEP};

/// How close to a point of a walk the character has to come, in metres,
/// before heading for the next: sideways, then in height.
const ARRIVAL: (f32, f32) = (0.25, 0.3);

/// Slowest pace a walk may average, in metres per second, stairs included.
const SLOWEST_PACE: f32 = 1.5;

/// Seconds a leg of a walk may take on top of its length at that pace.
const LEG_ALLOWANCE: f32 = 2.0;

/// An intent that walks towards a point.
fn walking_to(from: Vec3, to: Vec3) -> MovementIntent {
    let towards = to - from;
    MovementIntent {
        forward: 1.0,
        view: ViewAngles::new((-towards.x).atan2(towards.y), 0.0),
        ..MovementIntent::default()
    }
}

/// Walks a character along a route, from its first point. Fails when a
/// point is not reached in the time its distance allows.
fn walk(world: StaticCollisionWorld, route: &[Vec3]) -> Run {
    let mut run = Run::standing_in(world, route[0]);
    for (leg, pair) in route.windows(2).enumerate() {
        let target = pair[1];
        let budget = pair[0].distance(target) / SLOWEST_PACE + LEG_ALLOWANCE;
        let mut elapsed = 0.0;
        loop {
            let away = target - run.state.position;
            if away.truncate().length() < ARRIVAL.0 && away.z.abs() < ARRIVAL.1 {
                break;
            }
            assert!(
                elapsed < budget,
                "leg {leg} towards {target} stopped at {}",
                run.state.position
            );
            run.step(&walking_to(run.state.position, target));
            elapsed += STEP;
        }
    }
    run
}

/// The first building of the district that satisfies a condition.
fn building(district: &District, is_wanted: impl Fn(&Building) -> bool) -> Building {
    *district
        .buildings()
        .iter()
        .find(|building| is_wanted(building))
        .unwrap()
}

fn climbs_to_the_top(is_wanted: impl Fn(&Building) -> bool) {
    let district = District::generate();
    let building = building(&district, is_wanted);
    let route = building.route_to_top_floor();
    let world = StaticCollisionWorld::new(district.solids()).unwrap();
    let run = walk(world, &route);
    assert!(run.is_grounded());
    let climbed = run.state.position.z - route[0].z;
    let storeys = f32::from(building.storeys());
    assert!(climbed > 3.0 * (storeys - 1.0), "climbed {climbed} m");
}

#[test]
fn a_building_along_a_street_is_climbed_to_its_top_floor() {
    climbs_to_the_top(|building| building.along() == Axis::X);
}

#[test]
fn a_building_along_the_avenue_is_climbed_to_its_top_floor() {
    climbs_to_the_top(|building| building.along() == Axis::Y);
}

#[test]
fn the_tallest_building_is_climbed_to_its_top_floor() {
    climbs_to_the_top(|building| building.storeys() == 6);
}

#[test]
fn the_avenue_is_walked_from_a_start_point_to_the_first_street() {
    let district = District::generate();
    let start = district.start_points()[0].position;
    let world = StaticCollisionWorld::new(district.solids()).unwrap();
    // Up the avenue to the first crossing, then along the street and onto
    // the pavement of a block.
    let crossing = Vec3::new(start.x, -75.0, 0.0);
    let pavement = Vec3::new(30.0, -68.0, 0.15);
    let run = walk(
        world,
        &[start, crossing, Vec3::new(30.0, -75.0, 0.0), pavement],
    );
    assert!(run.is_grounded());
}

#[test]
fn a_bollard_stops_whoever_walks_into_it() {
    const CHARACTER_RADIUS: f32 = 0.3;
    let district = District::generate();
    let bollard = district
        .objects()
        .iter()
        .find(|object| object.model == ObjectModel::Bollard && object.position.x > 0.0)
        .unwrap()
        .position;
    let world = StaticCollisionWorld::new(district.solids()).unwrap();
    // From the roadway, straight at the bollard, which stands by the kerb.
    let start = Vec3::new(bollard.x - 4.0, bollard.y, 0.0);
    let mut run = Run::standing_in(world, start);
    run.run(&walking_to(start, bollard), 3.0);
    let stopped_at = bollard.x - ObjectModel::Bollard.size().x / 2.0 - CHARACTER_RADIUS;
    assert!(
        (run.state.position.x - stopped_at).abs() < 0.02,
        "{}",
        run.state.position
    );
}
