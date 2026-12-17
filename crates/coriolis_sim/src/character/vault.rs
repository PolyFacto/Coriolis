//! Climbing onto an obstacle along an imposed path.

use coriolis_core::bytes::{ByteError, ByteReader, ByteWriter};
use coriolis_core::math::{Vec3, WORLD_UP};

use super::motion::Mover;
use super::{
    CharacterState, Locomotion, POSITION_TOLERANCE, PROGRESS_TOLERANCE, SKIN, Stance, StanceState,
    horizontal, smoothstep,
};
use crate::movement_tuning::MovementTuning;

/// Extra height looked at above the tallest obstacle that can be climbed, so
/// that an obstacle of exactly that height is cleared.
const CLEARANCE: f32 = 2.0 * SKIN;

/// A climb onto an obstacle, under way.
///
/// The character rises straight up to the crest, then moves across onto the
/// obstacle. The path was checked to be free when the vault started; nothing
/// is collided against while following it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vault {
    /// Where the character left the ground.
    start: Vec3,
    /// Where it ends up, on top of the obstacle.
    end: Vec3,
    /// Height it rises to before moving across: where it ends up, or higher
    /// when it ends up resting on an edge of the obstacle.
    crest: f32,
    /// Seconds since the vault started.
    elapsed: f32,
    /// Seconds the whole vault takes.
    duration: f32,
}

impl Vault {
    /// How far the vault has gone, from 0 to 1.
    #[must_use]
    pub fn progress(self) -> f32 {
        (self.elapsed / self.duration).clamp(0.0, 1.0)
    }

    /// Seconds the whole vault takes.
    #[must_use]
    pub fn duration(self) -> f32 {
        self.duration
    }

    /// Where the character ends up.
    #[must_use]
    pub fn end(self) -> Vec3 {
        self.end
    }

    /// Whether another vault is the same one at the same moment, within
    /// what two machines may compute differently.
    pub(super) fn is_close_to(self, other: Self) -> bool {
        self.start.abs_diff_eq(other.start, POSITION_TOLERANCE)
            && self.end.abs_diff_eq(other.end, POSITION_TOLERANCE)
            && (self.crest - other.crest).abs() <= POSITION_TOLERANCE
            && (self.elapsed - other.elapsed).abs() <= PROGRESS_TOLERANCE
            && (self.duration - other.duration).abs() <= PROGRESS_TOLERANCE
    }

    /// Writes the vault to a packet.
    pub(super) fn encode(self, writer: &mut ByteWriter) {
        writer.vec3(self.start);
        writer.vec3(self.end);
        writer.f32(self.crest);
        writer.f32(self.elapsed);
        writer.f32(self.duration);
    }

    /// Reads a vault from a packet.
    pub(super) fn decode(reader: &mut ByteReader<'_>) -> Result<Self, ByteError> {
        let vault = Self {
            start: reader.vec3()?,
            end: reader.vec3()?,
            crest: reader.f32()?,
            elapsed: reader.f32()?,
            duration: reader.f32()?,
        };
        if vault.elapsed >= 0.0 && vault.duration > 0.0 {
            Ok(vault)
        } else {
            Err(ByteError::Invalid("vault timing"))
        }
    }

    /// Where the character is, given the share of the time spent rising.
    fn position(self, rise_share: f32) -> Vec3 {
        let progress = self.progress();
        let risen = smoothstep(progress / rise_share);
        let crossed = smoothstep((progress - rise_share) / (1.0 - rise_share));
        let across = horizontal(self.end - self.start) * crossed;
        let height = self.start.z
            + (self.crest - self.start.z) * risen
            + (self.end.z - self.crest) * crossed;
        Vec3::new(self.start.x, self.start.y, height) + across
    }
}

/// Looks for an obstacle to climb in front of a standing character.
///
/// `mover` carries the standing capsule, `position` is the character's and
/// `facing` the horizontal unit vector it looks along. A vault is found when
/// the obstacle is within reach and roughly faced, its top is between the
/// lowest and the tallest heights that are vaulted, there is room to stand
/// on it, and the way up and across is free. Another character is never an
/// obstacle to climb, and one that stands in the way prevents the vault.
pub(super) fn find(mover: &Mover<'_>, position: Vec3, facing: Vec3) -> Option<Vault> {
    let tuning = &mover.tuning.vault;
    let contact = mover.sweep(position, facing, tuning.reach)?;
    if contact.character.is_some() {
        return None;
    }
    let hit = contact.hit;
    let into_obstacle = -horizontal(hit.normal).normalize_or_zero();
    if into_obstacle.dot(facing) < tuning.min_facing_cosine() {
        return None;
    }
    // The capsule's axis ends one radius beyond the face that was touched,
    // so the whole capsule is above the obstacle.
    let to_landing = facing * hit.distance + into_obstacle * (2.0 * mover.capsule.radius);
    let across_distance = to_landing.length();
    let across = to_landing / across_distance;

    let rise = mover.free_distance(position, WORLD_UP, tuning.max_height + CLEARANCE);
    let raised = position + WORLD_UP * rise;
    if !mover.is_free(raised, across, across_distance) {
        return None;
    }
    let (end, support) = mover.landing_below(raised + to_landing, rise)?;
    let height = end.z - position.z;
    if height < tuning.min_height || height > tuning.max_height + SKIN {
        return None;
    }
    let crest = end.z.max(support.z + SKIN);
    let corner = Vec3::new(position.x, position.y, crest);
    if !mover.is_free(corner, across, across_distance) {
        return None;
    }
    Some(Vault {
        start: position,
        end,
        crest,
        elapsed: 0.0,
        duration: if height <= tuning.low_max_height {
            tuning.low_time
        } else {
            tuning.high_time
        },
    })
}

/// The character `seconds` further along its vault. It ends standing still
/// on top of the obstacle.
pub(super) fn advance(vault: Vault, tuning: &MovementTuning, seconds: f32) -> CharacterState {
    let vault = Vault {
        elapsed: vault.elapsed + seconds,
        ..vault
    };
    let is_over = vault.elapsed >= vault.duration;
    CharacterState {
        position: if is_over {
            vault.end
        } else {
            vault.position(tuning.vault.rise_share)
        },
        velocity: Vec3::ZERO,
        stance: StanceState::settled(Stance::Standing),
        locomotion: if is_over {
            Locomotion::Grounded
        } else {
            Locomotion::Vaulting(vault)
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE: f32 = 1e-4;
    const RISE_SHARE: f32 = 0.6;

    fn vault(elapsed: f32) -> Vault {
        Vault {
            start: Vec3::ZERO,
            end: Vec3::new(0.0, 1.0, 1.5),
            crest: 1.6,
            elapsed,
            duration: 1.0,
        }
    }

    #[test]
    fn a_vault_rises_before_it_moves_across() {
        let rising = vault(0.3).position(RISE_SHARE);
        assert!(rising.y.abs() < TOLERANCE);
        assert!(rising.z > 0.0 && rising.z < 1.6);
        let at_crest = vault(RISE_SHARE).position(RISE_SHARE);
        assert!(at_crest.y.abs() < TOLERANCE);
        assert!((at_crest.z - 1.6).abs() < TOLERANCE);
        let crossing = vault(0.8).position(RISE_SHARE);
        assert!(crossing.y > 0.0 && crossing.y < 1.0);
    }

    #[test]
    fn a_vault_survives_a_packet_and_bad_timing_is_refused() {
        let mut writer = ByteWriter::new();
        vault(0.25).encode(&mut writer);
        let bytes = writer.into_bytes();
        assert_eq!(Vault::decode(&mut ByteReader::new(&bytes)), Ok(vault(0.25)));

        let mut writer = ByteWriter::new();
        Vault {
            duration: 0.0,
            ..vault(0.0)
        }
        .encode(&mut writer);
        let bytes = writer.into_bytes();
        assert!(Vault::decode(&mut ByteReader::new(&bytes)).is_err());
    }

    #[test]
    fn a_vault_starts_and_ends_where_planned() {
        assert!(vault(0.0).position(RISE_SHARE).length() < TOLERANCE);
        let end = vault(1.0).position(RISE_SHARE);
        assert!(end.abs_diff_eq(Vec3::new(0.0, 1.0, 1.5), TOLERANCE));
    }
}
