//! Where a character can be hit: head, torso and legs.
//!
//! Until the real body exists, each zone is an upright capsule on the axis
//! of the character, placed from the height of its body. The shapes are
//! coarse and follow no animation; what stays when the body arrives is the
//! chain behind them: a zone, its damage multiplier, the hit event.
//!
//! The zones follow the body as it glides from one stance to another, and
//! never stick out of the volume the character collides with.

use std::fmt;

use coriolis_core::bytes::{ByteError, ByteReader, ByteWriter};
use coriolis_core::math::{Vec3, WORLD_UP};

use crate::character::CharacterState;
use crate::collision::{Capsule, PlacedCapsule};
use crate::movement_tuning::MovementTuning;
use crate::shooting_tuning::{HitZoneShape, HitZonesTuning, ShootingTuning};

/// A part of a character that can be hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HitZone {
    /// The head.
    Head,
    /// The torso.
    Torso,
    /// The legs.
    Legs,
}

impl HitZone {
    /// Every zone, from the top down.
    pub const ALL: [Self; 3] = [Self::Head, Self::Torso, Self::Legs];

    /// Where the zone is in [`HitZone::ALL`], which is also the byte that
    /// stands for it in a packet.
    fn index(self) -> u8 {
        match self {
            Self::Head => 0,
            Self::Torso => 1,
            Self::Legs => 2,
        }
    }

    /// Writes the zone to a packet.
    pub fn encode(self, writer: &mut ByteWriter) {
        writer.u8(self.index());
    }

    /// Reads a zone from a packet.
    ///
    /// # Errors
    ///
    /// Fails when the packet is too short or holds no known zone.
    pub fn decode(reader: &mut ByteReader<'_>) -> Result<Self, ByteError> {
        let code = reader.u8()?;
        Self::ALL
            .into_iter()
            .find(|zone| zone.index() == code)
            .ok_or(ByteError::Invalid("hit zone"))
    }
}

impl fmt::Display for HitZone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Head => "head",
            Self::Torso => "torso",
            Self::Legs => "legs",
        })
    }
}

impl ShootingTuning {
    /// Damage of a hit of the weapon's munition in a zone.
    #[must_use]
    pub fn damage(&self, zone: HitZone) -> f32 {
        self.munition.damage * self.hit_zones.shape(zone).damage_multiplier
    }
}

impl HitZonesTuning {
    /// The shape of a zone.
    #[must_use]
    pub fn shape(&self, zone: HitZone) -> &HitZoneShape {
        match zone {
            HitZone::Head => &self.head,
            HitZone::Torso => &self.torso,
            HitZone::Legs => &self.legs,
        }
    }
}

/// The hit zones of one character, where it stands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HitZones {
    /// The zones, in the order of [`HitZone::ALL`].
    zones: [PlacedCapsule; HitZone::ALL.len()],
    /// Middle of the body.
    center: Vec3,
    /// Distance from that middle within which every zone lies.
    reach: f32,
}

impl HitZones {
    /// The zones of a character.
    #[must_use]
    pub fn of(state: &CharacterState, movement: &MovementTuning, tuning: &HitZonesTuning) -> Self {
        Self::placed(
            state.position,
            state.stance.body_height(movement),
            movement.stances.radius,
            tuning,
        )
    }

    /// The zones of a body whose lowest point is `bottom`, `body_height`
    /// tall, inside a volume of radius `body_radius`.
    #[must_use]
    pub fn placed(
        bottom: Vec3,
        body_height: f32,
        body_radius: f32,
        tuning: &HitZonesTuning,
    ) -> Self {
        let zones = HitZone::ALL.map(|zone| {
            let shape = tuning.shape(zone);
            let height = (shape.to - shape.from) * body_height;
            PlacedCapsule {
                capsule: Capsule {
                    radius: shape.radius.min(body_radius).min(height / 2.0),
                    height,
                },
                bottom: bottom + WORLD_UP * (shape.from * body_height),
            }
        });
        Self {
            zones,
            center: bottom + WORLD_UP * (body_height / 2.0),
            // A zone is no wider than it is tall, so all of them fit in the
            // sphere that holds the body from feet to head.
            reach: body_height / 2.0,
        }
    }

    /// The volume of a zone.
    #[must_use]
    pub fn zone(&self, zone: HitZone) -> PlacedCapsule {
        self.zones[usize::from(zone.index())]
    }

    /// Whether a straight way of `length` from `from` along the unit vector
    /// `direction` comes close enough to the character to cross a zone. It
    /// is a cheap test that spares the exact ones.
    #[must_use]
    pub fn may_be_crossed(&self, from: Vec3, direction: Vec3, length: f32) -> bool {
        let along = (self.center - from).dot(direction).clamp(0.0, length);
        let closest = from + direction * along;
        closest.distance_squared(self.center) <= self.reach * self.reach
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zone_survives_a_packet_and_an_unknown_one_is_refused() {
        for zone in HitZone::ALL {
            let mut writer = ByteWriter::new();
            zone.encode(&mut writer);
            let bytes = writer.into_bytes();
            assert_eq!(HitZone::decode(&mut ByteReader::new(&bytes)), Ok(zone));
        }
        assert!(HitZone::decode(&mut ByteReader::new(&[3])).is_err());
        assert!(HitZone::decode(&mut ByteReader::new(&[])).is_err());
    }

    #[test]
    fn zones_are_listed_in_the_order_of_their_bytes() {
        for (index, zone) in HitZone::ALL.into_iter().enumerate() {
            assert_eq!(usize::from(zone.index()), index);
        }
    }
}
