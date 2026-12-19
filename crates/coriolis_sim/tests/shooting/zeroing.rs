//! Zeroing: the bullet crosses the line of sight at the chosen distance.

use coriolis_core::data::{DataError, parse_record};
use coriolis_core::math::{Vec3, ViewAngles};
use coriolis_sim::character::MovementIntent;
use coriolis_sim::projectile::Projectile;
use coriolis_sim::weapon::{WeaponState, aim, step_weapon};
use coriolis_sim::{Shooting, ShootingTuning};

use crate::common::{STEP, assert_near, shipped_shooting, shooting_text, shooting_with};

/// How close to the line of sight the bullet must pass at the zeroing
/// distance, in metres.
const TOLERANCE: f32 = 0.01;

/// Where a level shot is when it is `distance` ahead of the eye, flown at
/// the simulation rate with the weapon zeroed at `index` of its list: how
/// far to the right of the line of sight, and how far above it.
fn passes_at(shooting: &Shooting, index: u8, distance: f32) -> (f32, f32) {
    let tuning = shooting.tuning();
    let aim = aim(
        Vec3::ZERO,
        ViewAngles::default(),
        &tuning.weapon,
        shooting.zeroing_angle(index),
        [0.0; 2],
    );
    let mut bullet = Projectile::fired(aim.muzzle, aim.direction * tuning.munition.muzzle_speed);
    loop {
        let next = bullet.advanced(tuning.ballistics(), STEP);
        if next.position.y >= distance {
            let share = (distance - bullet.position.y) / (next.position.y - bullet.position.y);
            let point = bullet.position.lerp(next.position, share);
            return (point.x, point.z);
        }
        assert!(next.flight_time < tuning.max_flight_time);
        bullet = next;
    }
}

fn height_at(shooting: &Shooting, index: u8, distance: f32) -> f32 {
    passes_at(shooting, index, distance).1
}

fn shipped() -> Shooting {
    Shooting::new(shipped_shooting()).unwrap()
}

#[test]
fn a_level_shot_crosses_the_line_of_sight_at_each_zeroing_distance() {
    let shooting = shipped();
    let distances = shooting.tuning().weapon.zeroing.distances.clone();
    assert_eq!(distances, [50.0, 100.0, 200.0, 300.0]);
    for (index, distance) in distances.into_iter().enumerate() {
        let index = u8::try_from(index).unwrap();
        assert_near(height_at(&shooting, index, distance), 0.0, TOLERANCE);
        // It leaves the muzzle below the line of sight and ends below it.
        assert!(height_at(&shooting, index, 1.0) < -0.09);
        assert!(height_at(&shooting, index, 450.0) < -0.3);
    }
    // Every angle raises the barrel, by a few thousandths of a radian.
    for index in 0..4 {
        let angle = shooting.zeroing_angle(index);
        assert!(angle > 0.001 && angle < 0.004, "{angle}");
    }
}

#[test]
fn zeroed_far_the_bullet_passes_above_the_line_before_and_below_it_after() {
    let shooting = shipped();
    for (index, distance) in [(2_u8, 200.0_f32), (3, 300.0)] {
        assert!(height_at(&shooting, index, distance * 0.5) > 0.02);
        assert!(height_at(&shooting, index, distance * 0.9) > 0.0);
        assert!(height_at(&shooting, index, distance * 1.1) < 0.0);
    }
}

#[test]
fn the_starting_values_land_where_the_owner_was_told() {
    let shooting = shipped();
    // Zeroed at 100 m: about 30 cm low at 300 m.
    assert_near(height_at(&shooting, 1, 300.0), -0.33, 0.05);
    // Zeroed at 300 m: about 10 cm high at 100 m.
    assert_near(height_at(&shooting, 3, 100.0), 0.11, 0.03);
    // Sideways nothing converges: 5 cm to the right at every distance.
    for distance in [10.0, 100.0, 300.0] {
        assert_near(passes_at(&shooting, 3, distance).0, 0.05, 1e-3);
    }
}

#[test]
fn a_weapon_with_no_zeroing_has_its_barrel_parallel_to_the_view() {
    let shooting = shooting_with("distances: [50.0, 100.0, 200.0, 300.0]", "distances: []");
    for index in [0, 1, 200] {
        assert!(shooting.zeroing_angle(index).abs() < f32::EPSILON);
    }
    // 10 cm low at the muzzle, lower and lower beyond.
    assert_near(height_at(&shooting, 0, 1.0), -0.10, 1e-3);
    assert!(height_at(&shooting, 0, 100.0) < -0.15);
    let weapon = &shooting.tuning().weapon;
    assert_eq!(weapon.zeroing_distance(0), None);
    // The zeroing keys do nothing to it.
    let state = WeaponState::new(weapon);
    let up = MovementIntent {
        zeroing_up: true,
        ..MovementIntent::default()
    };
    assert_eq!(
        step_weapon(&state, &up, true, weapon, STEP)
            .state
            .zeroing_index(),
        0
    );
}

#[test]
fn the_keys_step_through_the_distances_and_stop_at_both_ends() {
    let weapon = shipped_shooting().weapon;
    let mut state = WeaponState::new(&weapon);
    assert_eq!(weapon.zeroing_distance(state.zeroing_index()), Some(100.0));
    let press = |up: bool, state: &mut WeaponState| {
        let intent = MovementIntent {
            zeroing_up: up,
            zeroing_down: !up,
            ..MovementIntent::default()
        };
        *state = step_weapon(state, &intent, true, &weapon, STEP).state;
        weapon.zeroing_distance(state.zeroing_index())
    };
    assert_eq!(press(true, &mut state), Some(200.0));
    assert_eq!(press(true, &mut state), Some(300.0));
    assert_eq!(press(true, &mut state), Some(300.0));
    for expected in [200.0, 100.0, 50.0, 50.0] {
        assert_eq!(press(false, &mut state), Some(expected));
    }
    // A step without a press changes nothing.
    let idle = step_weapon(&state, &MovementIntent::default(), true, &weapon, STEP);
    assert_eq!(idle.state.zeroing_index(), state.zeroing_index());
}

#[test]
fn a_list_that_became_shorter_brings_the_setting_back_into_it() {
    let weapon = shipped_shooting().weapon;
    let mut state = WeaponState::new(&weapon);
    let up = MovementIntent {
        zeroing_up: true,
        ..MovementIntent::default()
    };
    for _ in 0..3 {
        state = step_weapon(&state, &up, true, &weapon, STEP).state;
    }
    let shorter = shooting_with(
        "distances: [50.0, 100.0, 200.0, 300.0]",
        "distances: [50.0, 100.0]",
    );
    let weapon = &shorter.tuning().weapon;
    assert_eq!(weapon.zeroing_distance(state.zeroing_index()), Some(100.0));
    let stepped = step_weapon(&state, &MovementIntent::default(), true, weapon, STEP);
    assert_eq!(stepped.state.zeroing_index(), 1);
}

#[test]
fn changing_the_speed_or_the_drag_of_the_munition_changes_the_angles() {
    let shipped = shipped();
    let slower = shooting_with("muzzle_speed: 900.0", "muzzle_speed: 600.0");
    let draggier = shooting_with("drag: 0.00135", "drag: 0.003");
    let no_drag = shooting_with("drag: 0.00135", "drag: 0.0");
    for index in 0..4 {
        let angle = shipped.zeroing_angle(index);
        assert!(slower.zeroing_angle(index) > angle);
        assert!(draggier.zeroing_angle(index) > angle);
        assert!(no_drag.zeroing_angle(index) < angle);
    }
    // Each still crosses the line of sight where it says.
    for shooting in [&slower, &draggier, &no_drag] {
        assert_near(height_at(shooting, 3, 300.0), 0.0, TOLERANCE);
    }
}

#[test]
fn a_distance_the_munition_cannot_reach_refuses_the_file() {
    // At 50 m/s the bullet takes more than its 5 seconds to fly 300 m, and
    // 100 m already takes raising the barrel more than a zeroing can.
    let text = shooting_text()
        .replace("muzzle_speed: 900.0", "muzzle_speed: 50.0")
        .replace("spent_speed: 100.0", "spent_speed: 10.0");
    let refused = parse_record::<ShootingTuning>(&text);
    let Err(DataError::OutOfRange {
        field, requirement, ..
    }) = refused
    else {
        panic!("the file should be refused: {refused:?}");
    };
    assert_eq!(field, "weapon.zeroing.distances");
    assert!(requirement.contains("100"), "{requirement}");
    // Without the distances it cannot reach, the same munition is fine.
    let text = text.replace("[50.0, 100.0, 200.0, 300.0]", "[50.0]");
    let text = text.replace("initial: 100.0", "initial: 50.0");
    assert!(parse_record::<ShootingTuning>(&text).is_ok());
}

#[test]
fn files_with_values_that_make_no_sense_are_refused() {
    let refused_field = |from: &str, to: &str| {
        let text = shooting_text();
        assert!(text.contains(from), "{from}");
        match parse_record::<ShootingTuning>(&text.replace(from, to)) {
            Err(DataError::OutOfRange { field, .. }) => Some(field),
            _ => None,
        }
    };
    for (from, to, field) in [
        (
            "max_flight_time: 5.0",
            "max_flight_time: 60.0",
            "max_flight_time",
        ),
        (
            "muzzle_speed: 900.0",
            "muzzle_speed: 0.0",
            "munition.muzzle_speed",
        ),
        ("drag: 0.00135", "drag: -0.1", "munition.drag"),
        (
            "penetration: 1.0",
            "penetration: 0.0",
            "munition.penetration",
        ),
        (
            "penetration: 1.0",
            "penetration: -2.0",
            "munition.penetration",
        ),
        (
            "spent_speed: 100.0",
            "spent_speed: 900.0",
            "munition.spent_speed",
        ),
        (
            "spent_speed: 100.0",
            "spent_speed: -1.0",
            "munition.spent_speed",
        ),
        (
            "spent_speed: 100.0",
            "spent_speed: NaN",
            "munition.spent_speed",
        ),
        (
            "rounds_per_minute: 600.0",
            "rounds_per_minute: 0.0",
            "weapon.rounds_per_minute",
        ),
        (
            "rounds_per_minute: 600.0",
            "rounds_per_minute: 9000.0",
            "weapon.rounds_per_minute",
        ),
        ("[Single, Burst(3), Automatic]", "[]", "weapon.fire_modes"),
        ("Burst(3)", "Burst(0)", "weapon.fire_modes"),
        (
            "spread_degrees: 0.0",
            "spread_degrees: 90.0",
            "weapon.spread_degrees",
        ),
        (
            "tracer_interval: 1",
            "tracer_interval: 0",
            "weapon.tracer_interval",
        ),
        (
            "[50.0, 100.0, 200.0, 300.0]",
            "[100.0, 50.0]",
            "weapon.zeroing.distances",
        ),
        (
            "[50.0, 100.0, 200.0, 300.0]",
            "[0.2, 100.0]",
            "weapon.zeroing.distances",
        ),
        ("initial: 100.0", "initial: 150.0", "weapon.zeroing.initial"),
        (
            "head: (from: 0.86, to: 1.0",
            "head: (from: 0.86, to: 1.2",
            "hit_zones.head.to",
        ),
        (
            "legs: (from: 0.0, to: 0.45, radius: 0.2",
            "legs: (from: 0.0, to: 0.45, radius: 0.0",
            "hit_zones.legs.radius",
        ),
    ] {
        assert_eq!(refused_field(from, to), Some(field), "{from} -> {to}");
    }
}
