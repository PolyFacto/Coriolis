//! Projectiles against the scenery and against characters.

use coriolis_core::math::Vec3;
use coriolis_sim::hit_zones::HitZone;
use coriolis_sim::projectile::{Projectile, Struck, Surroundings};
use coriolis_sim::surface::SurfaceId;

use crate::common::{End, WALL_Y, assert_near, body_at, fly, open_ground, range, shipped_shooting};

/// Height bullets are fired at, in metres: that of a standing torso.
const CHEST: f32 = 1.2;

/// Speeds, in metres per second, from an arrow to faster than any bullet.
const SPEEDS: [f32; 5] = [60.0, 200.0, 900.0, 1500.0, 5000.0];

#[test]
fn a_bullet_never_passes_through_a_thin_wall_whatever_its_speed() {
    let world = range();
    let tuning = shipped_shooting();
    let surroundings = Surroundings {
        world: &world,
        bodies: &[],
        shooter: None,
    };
    for speed in SPEEDS {
        // Starting points a fraction of a step apart, so that the wall
        // falls anywhere within the stretch flown in a step.
        for shift in 0..7_u8 {
            let start_y = WALL_Y - 20.0 - f32::from(shift) * 0.37;
            // Slightly upwards, so that slow bullets reach the wall too.
            let velocity = Vec3::new(0.0, 1.0, 0.08).normalize() * speed;
            let bullet = Projectile::fired(Vec3::new(0.0, start_y, CHEST), velocity);
            let impact = fly(bullet, &tuning, &surroundings).impact();
            assert_eq!(impact.struck, Struck::Scenery(SurfaceId::DEFAULT));
            assert_near(impact.point.y, WALL_Y, 1e-3);
            assert!(impact.point.z > 0.5, "{speed} m/s fell short");
        }
    }
}

#[test]
fn a_bullet_that_grazes_a_wall_still_stops_on_it() {
    let world = range();
    let tuning = shipped_shooting();
    let surroundings = Surroundings {
        world: &world,
        bodies: &[],
        shooter: None,
    };
    // Almost along the wall: it closes on it by 1 m over more than 100 m.
    for speed in SPEEDS {
        let start = Vec3::new(-9.5, WALL_Y - 0.15, 2.0);
        let velocity = Vec3::new(1.0, 0.009, 0.0).normalize() * speed;
        let end = fly(Projectile::fired(start, velocity), &tuning, &surroundings);
        let impact = end.impact();
        assert_eq!(impact.struck, Struck::Scenery(SurfaceId::DEFAULT));
        assert!(impact.point.y <= WALL_Y + 1e-3, "{}", impact.point);
    }
}

#[test]
fn a_bullet_never_passes_through_a_character_whatever_its_speed() {
    let world = open_ground();
    let tuning = shipped_shooting();
    let bodies = [body_at(0.0, 60.0)];
    let surroundings = Surroundings {
        world: &world,
        bodies: &bodies,
        shooter: None,
    };
    for speed in SPEEDS {
        for shift in 0..7_u8 {
            // Fired level from a few metres: even the slowest hardly drops.
            let start = Vec3::new(0.0, 55.0 - f32::from(shift) * 0.37, CHEST);
            let velocity = Vec3::Y * speed;
            let impact = fly(Projectile::fired(start, velocity), &tuning, &surroundings).impact();
            assert!(
                matches!(impact.struck, Struck::Body { index: 0, .. }),
                "{speed} m/s: {impact:?}"
            );
            assert!(impact.point.y < 60.0);
        }
    }
}

#[test]
fn a_target_right_at_the_muzzle_is_hit_at_once() {
    let world = open_ground();
    let tuning = shipped_shooting();
    let bodies = [body_at(0.0, 0.0)];
    let surroundings = Surroundings {
        world: &world,
        bodies: &bodies,
        shooter: None,
    };
    // The bullet starts inside the torso.
    let bullet = Projectile::fired(Vec3::new(0.0, 0.0, CHEST), Vec3::Y * 900.0);
    let impact = fly(bullet, &tuning, &surroundings).impact();
    assert_eq!(
        impact.struck,
        Struck::Body {
            index: 0,
            zone: HitZone::Torso
        }
    );
    assert!(impact.distance < 1e-3 && impact.flight_time < 1e-6);
}

#[test]
fn a_shooter_is_never_hit_by_its_own_bullet() {
    let world = open_ground();
    let tuning = shipped_shooting();
    let bodies = [body_at(0.0, 0.0), body_at(0.0, 30.0)];
    let surroundings = Surroundings {
        world: &world,
        bodies: &bodies,
        shooter: Some(0),
    };
    let bullet = Projectile::fired(Vec3::new(0.0, 0.0, CHEST), Vec3::Y * 900.0);
    let impact = fly(bullet, &tuning, &surroundings).impact();
    assert!(matches!(impact.struck, Struck::Body { index: 1, .. }));
}

#[test]
fn the_first_thing_met_stops_the_bullet() {
    let world = range();
    let tuning = shipped_shooting();
    let fired = Projectile::fired(Vec3::new(0.0, 0.0, CHEST), Vec3::Y * 900.0);
    // A character in front of the wall takes the bullet; one behind it is
    // protected by the wall. Both are within the same step of flight.
    for (body_y, expected_is_body) in [(WALL_Y - 2.0, true), (WALL_Y + 2.0, false)] {
        let bodies = [body_at(0.0, body_y)];
        let surroundings = Surroundings {
            world: &world,
            bodies: &bodies,
            shooter: None,
        };
        let impact = fly(fired, &tuning, &surroundings).impact();
        assert_eq!(
            matches!(impact.struck, Struck::Body { .. }),
            expected_is_body,
            "{impact:?}"
        );
    }
}

#[test]
fn an_impact_reports_the_distance_the_flight_time_and_the_speed_left() {
    let world = open_ground();
    let tuning = shipped_shooting();
    let bodies = [body_at(0.0, 300.0)];
    let surroundings = Surroundings {
        world: &world,
        bodies: &bodies,
        shooter: None,
    };
    // Aimed a little high so that the drop brings it into the torso.
    let velocity = Vec3::new(0.0, 300.0, 0.6).normalize() * tuning.munition.muzzle_speed;
    let fired = Projectile::fired(Vec3::new(0.0, 0.0, CHEST), velocity);
    let impact = fly(fired, &tuning, &surroundings).impact();
    assert!(matches!(
        impact.struck,
        Struck::Body {
            zone: HitZone::Torso,
            ..
        }
    ));
    let torso_radius = tuning.hit_zones.torso.radius;
    assert_near(impact.distance, 300.0 - torso_radius, 0.02);
    let expected_speed = tuning.munition.muzzle_speed * (-tuning.munition.drag * 300.0_f32).exp();
    assert_near(impact.speed, expected_speed, 1.0);
    assert_near(impact.flight_time, 0.41, 0.01);
    assert_near(tuning.damage(HitZone::Torso), 35.0, 1e-4);
    assert_near(tuning.damage(HitZone::Head), 140.0, 1e-4);
    assert_near(tuning.damage(HitZone::Legs), 21.0, 1e-4);
}

#[test]
fn a_bullet_that_meets_nothing_ends_by_time_or_by_leaving_the_scene() {
    let world = open_ground();
    let tuning = shipped_shooting();
    let surroundings = Surroundings {
        world: &world,
        bodies: &[],
        shooter: None,
    };
    // Straight up: it is still in the air when its time is over.
    let upwards = Projectile::fired(Vec3::new(0.0, 0.0, CHEST), Vec3::Z * 900.0);
    assert_eq!(fly(upwards, &tuning, &surroundings), End::Expired);
    // Beyond the edge of the floor: it falls below the scene.
    let over_the_edge = Projectile::fired(Vec3::new(0.0, 590.0, CHEST), Vec3::Y * 200.0);
    assert_eq!(fly(over_the_edge, &tuning, &surroundings), End::Expired);
}
