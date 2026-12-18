//! Hit zones: each is hit where it is, in every stance and while the
//! character changes stance, and none sticks out of the character.

use coriolis_core::math::Vec3;
use coriolis_sim::character::{
    CharacterState, MovementIntent, Stance, StanceState, step_character,
};
use coriolis_sim::hit_zones::{HitZone, HitZones};
use coriolis_sim::projectile::{Struck, Surroundings};

use crate::common::{STEP, open_ground, shipped_movement, shipped_shooting};

/// A character in each stance, then at every step of going from standing
/// to prone and back, and of crouching.
fn characters() -> Vec<CharacterState> {
    let movement = shipped_movement();
    let world = open_ground();
    let mut states: Vec<CharacterState> = [Stance::Standing, Stance::Crouched, Stance::Prone]
        .into_iter()
        .map(|stance| CharacterState {
            stance: StanceState::settled(stance),
            ..CharacterState::standing_at(Vec3::ZERO)
        })
        .collect();
    let presses: [fn(&mut MovementIntent); 3] = [
        |intent| intent.toggle_prone = true,
        |intent| intent.toggle_prone = true,
        |intent| intent.toggle_crouch = true,
    ];
    let mut state = CharacterState::standing_at(Vec3::ZERO);
    for press in presses {
        let mut intent = MovementIntent::default();
        press(&mut intent);
        state = step_character(&state, &intent, &movement, &world, &[], STEP).state;
        while !state.stance.is_settled() {
            states.push(state);
            let idle = MovementIntent::default();
            state = step_character(&state, &idle, &movement, &world, &[], STEP).state;
        }
    }
    assert!(states.len() > 100, "the changes of stance were not covered");
    states
}

#[test]
fn each_zone_is_hit_where_it_is_in_every_stance_and_during_changes() {
    let movement = shipped_movement();
    let tuning = shipped_shooting();
    let world = open_ground();
    for state in characters() {
        let bodies = [HitZones::of(&state, &movement, &tuning.hit_zones)];
        let surroundings = Surroundings {
            world: &world,
            bodies: &bodies,
            shooter: None,
        };
        for zone in HitZone::ALL {
            let volume = bodies[0].zone(zone);
            // A level line through the middle of the zone, from 5 m away.
            let middle = volume.bottom + Vec3::Z * (volume.capsule.height / 2.0);
            let from = middle - Vec3::Y * 5.0;
            let met = surroundings.first_met(from, middle + Vec3::Y * 5.0);
            let Some((share, struck)) = met else {
                panic!("the {zone} of {state:?} was missed");
            };
            assert_eq!(struck, Struck::Body { index: 0, zone }, "{state:?}");
            let distance = share * 10.0;
            assert!(
                (distance - (5.0 - volume.capsule.radius)).abs() < 1e-3,
                "{distance}"
            );
        }
        // Just above the head and just beside the widest zone: nothing.
        let height = state.stance.body_height(&movement);
        let above = state.position + Vec3::new(0.0, -5.0, height + 0.02);
        assert_eq!(surroundings.first_met(above, above + Vec3::Y * 10.0), None);
        let beside = state.position + Vec3::new(movement.stances.radius + 0.02, -5.0, 0.2);
        assert_eq!(
            surroundings.first_met(beside, beside + Vec3::Y * 10.0),
            None
        );
    }
}

#[test]
fn no_zone_sticks_out_of_the_volume_the_character_collides_with() {
    const TOLERANCE: f32 = 1e-5;
    let movement = shipped_movement();
    let tuning = shipped_shooting();
    for state in characters() {
        let collision = state.capsule(&movement);
        let zones = HitZones::of(&state, &movement, &tuning.hit_zones);
        for zone in HitZone::ALL {
            let volume = zones.zone(zone);
            let low = volume.bottom.z - state.position.z;
            let high = low + volume.capsule.height;
            assert!(volume.capsule.radius <= collision.radius + TOLERANCE);
            assert!(volume.capsule.height >= 2.0 * volume.capsule.radius - TOLERANCE);
            assert!(
                low >= -TOLERANCE && high <= collision.height + TOLERANCE,
                "{zone} spans {low} to {high} in a volume {} tall",
                collision.height
            );
        }
        // The zones follow each other without a gap, feet to head.
        let [head, torso, legs] = HitZone::ALL.map(|zone| zones.zone(zone));
        assert!((legs.bottom.z - state.position.z).abs() < TOLERANCE);
        assert!((legs.bottom.z + legs.capsule.height - torso.bottom.z).abs() < TOLERANCE);
        assert!((torso.bottom.z + torso.capsule.height - head.bottom.z).abs() < TOLERANCE);
    }
}

#[test]
fn a_prone_character_keeps_its_three_zones_packed_in_its_low_volume() {
    let movement = shipped_movement();
    let tuning = shipped_shooting();
    let prone = CharacterState {
        stance: StanceState::settled(Stance::Prone),
        ..CharacterState::standing_at(Vec3::ZERO)
    };
    let zones = HitZones::of(&prone, &movement, &tuning.hit_zones);
    let top = HitZone::ALL
        .map(|zone| zones.zone(zone))
        .iter()
        .map(|volume| volume.bottom.z + volume.capsule.height - prone.position.z)
        .fold(0.0, f32::max);
    assert!((top - movement.stances.prone.height).abs() < 1e-5, "{top}");
}
