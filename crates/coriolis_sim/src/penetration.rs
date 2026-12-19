//! What matter does to a round: how much speed crossing it costs, when a
//! round bounces off it, and the draw that decides a bounce.
//!
//! These are the laws alone, as plain functions of numbers. Where the
//! matter is and how thick it is comes from the collision world; the
//! flight that applies the laws is [`crate::projectile`].
//!
//! Crossing is linear in speed: a round loses the speed per centimetre of
//! the surface type, times the centimetres crossed, divided by the
//! penetration of its munition. A round that would come out slower than
//! the speed at which it is spent stays inside.

use coriolis_core::math::Vec3;
use coriolis_core::random::SeededRandom;

use crate::surface::{CENTIMETRES_PER_METRE, Crossing, Ricochet};

/// Most a sheet met at an angle may cost, as a multiple of its thickness:
/// a grazing round does not meet an endless sheet.
pub const MAX_SHEET_SLANT: f32 = 10.0;

/// Number of bits the shooter is moved by when a round's seed is made, so
/// that it and the number of the shot do not overlap.
const SHOOTER_SHIFT: u32 = 32;

/// What a munition brings to an impact.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Penetration {
    /// How well it goes through matter: a round with twice the power
    /// loses half as much speed in the same matter.
    pub power: f32,
    /// The speed, in metres per second, under which a round that crossed
    /// or bounced is spent.
    pub spent_speed: f32,
}

/// What became of a round that went into matter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Crossed {
    /// It came out at this speed, in metres per second.
    Through(f32),
    /// It stayed inside, this deep, in metres.
    Stuck(f32),
}

impl Penetration {
    /// The speed a round loses per metre of a matter that costs
    /// `loss_per_cm`.
    fn loss_per_metre(self, loss_per_cm: f32) -> f32 {
        loss_per_cm * CENTIMETRES_PER_METRE / self.power
    }

    /// How much of a surface type, in metres, a round that arrives at
    /// `speed` can cross and still not be spent. Nothing for a type that
    /// is never crossed.
    #[must_use]
    pub fn reach(self, crossing: Crossing, speed: f32) -> Option<f32> {
        match crossing {
            Crossing::Never => None,
            Crossing::SpeedLossPerCm(loss) => {
                Some(((speed - self.spent_speed) / self.loss_per_metre(loss)).max(0.0))
            }
        }
    }

    /// What becomes of a round that arrives at `speed` and has
    /// `thickness` metres of a matter that costs `loss_per_cm` to cross.
    #[must_use]
    pub fn crossed(self, loss_per_cm: f32, speed: f32, thickness: f32) -> Crossed {
        let speed_out = speed - self.loss_per_metre(loss_per_cm) * thickness;
        if speed_out >= self.spent_speed {
            Crossed::Through(speed_out)
        } else {
            let depth = (speed - self.spent_speed) / self.loss_per_metre(loss_per_cm);
            Crossed::Stuck(depth.clamp(0.0, thickness))
        }
    }
}

/// The matter a round goes through when it crosses a sheet of
/// `thickness` along the unit vector `direction`: the thickness when it
/// comes square on, more at an angle, and never more than
/// [`MAX_SHEET_SLANT`] times the thickness.
#[must_use]
pub fn sheet_path(thickness: f32, direction: Vec3, normal: Vec3) -> f32 {
    let squareness = direction.dot(normal).abs().max(1.0 / MAX_SHEET_SLANT);
    thickness / squareness
}

/// The angle between a round that flies along the unit vector
/// `direction` and a surface of unit normal `normal`, in radians: 0 for a
/// round that grazes it, a right angle for one that comes square on.
#[must_use]
pub fn impact_angle(direction: Vec3, normal: Vec3) -> f32 {
    direction.dot(normal).abs().min(1.0).asin()
}

/// The share of its speed a round keeps when it bounces off a surface it
/// meets at `angle` radians, for a `draw` from 0 included to 1 excluded;
/// nothing when it does not bounce.
#[must_use]
pub fn bounce(ricochet: Ricochet, angle: f32, draw: f32) -> Option<f32> {
    match ricochet {
        Ricochet::Never => None,
        Ricochet::Below {
            angle_degrees,
            chance,
            speed_kept,
        } => (angle < angle_degrees.to_radians() && draw < chance).then_some(speed_kept),
    }
}

/// A direction after it bounced off a surface of unit normal `normal`,
/// as light does off a mirror.
#[must_use]
pub fn mirrored(direction: Vec3, normal: Vec3) -> Vec3 {
    direction - normal * (2.0 * direction.dot(normal))
}

/// The seed of the draws of one round, from what a server and the client
/// of its shooter both know: the seed of the raid, who fired and the
/// number of the shot. Nothing about where the round goes enters it, since
/// two machines do not agree on the last bit of a position.
#[must_use]
pub fn round_seed(raid_seed: u64, shooter: u32, shot: u32) -> u64 {
    let round = (u64::from(shooter) << SHOOTER_SHIFT) | u64::from(shot);
    SeededRandom::new(SeededRandom::new(raid_seed).draw() ^ round).draw()
}

/// The draw, from 0 included to 1 excluded, that decides whether a round
/// bounces at the impact numbered `impact` of its life, the first being
/// impact 0.
#[must_use]
pub fn impact_draw(round_seed: u64, impact: u8) -> f32 {
    let mut random = SeededRandom::new(round_seed);
    for _ in 0..impact {
        random.draw();
    }
    random.unit()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE: f32 = 1e-3;

    /// The munition of the data file: penetration 1, spent under 100 m/s.
    const ROUND: Penetration = Penetration {
        power: 1.0,
        spent_speed: 100.0,
    };

    /// Speed lost per centimetre of the wood of these tests.
    const WOOD: f32 = 15.0;

    /// Speed lost per centimetre of the concrete of these tests.
    const CONCRETE: f32 = 60.0;

    fn through(crossed: Crossed) -> f32 {
        match crossed {
            Crossed::Through(speed) => speed,
            Crossed::Stuck(depth) => panic!("stuck {depth} m deep"),
        }
    }

    fn stuck(crossed: Crossed) -> f32 {
        match crossed {
            Crossed::Stuck(depth) => depth,
            Crossed::Through(speed) => panic!("through at {speed} m/s"),
        }
    }

    #[test]
    fn a_round_loses_the_speed_per_centimetre_times_the_centimetres() {
        // 5 cm of wood at 15 m/s per centimetre: 75 m/s.
        assert!((through(ROUND.crossed(WOOD, 870.0, 0.05)) - 795.0).abs() < TOLERANCE);
        // Twice the matter, twice the loss; two partitions add up.
        assert!((through(ROUND.crossed(WOOD, 870.0, 0.10)) - 720.0).abs() < TOLERANCE);
        let after_first = through(ROUND.crossed(WOOD, 870.0, 0.05));
        assert!((through(ROUND.crossed(WOOD, after_first, 0.05)) - 720.0).abs() < TOLERANCE);
        // Twice the penetration, half the loss.
        let piercing = Penetration {
            power: 2.0,
            ..ROUND
        };
        assert!((through(piercing.crossed(WOOD, 870.0, 0.10)) - 795.0).abs() < TOLERANCE);
    }

    #[test]
    fn a_round_that_would_come_out_spent_stays_inside() {
        // 10 cm of concrete cost 600 m/s: crossed at the muzzle, not with
        // the 600 m/s left at 300 m.
        assert!((through(ROUND.crossed(CONCRETE, 900.0, 0.10)) - 300.0).abs() < TOLERANCE);
        let depth = stuck(ROUND.crossed(CONCRETE, 600.0, 0.10));
        // It had 500 m/s to lose before being spent: a little over 8 cm.
        assert!((depth - 500.0 / 6000.0).abs() < 1e-5, "{depth}");
        // Coming out at exactly the spent speed is still coming out.
        assert_eq!(
            ROUND.crossed(CONCRETE, 700.0, 0.10),
            Crossed::Through(100.0)
        );
        // A round already spent goes nowhere.
        assert!(stuck(ROUND.crossed(CONCRETE, 80.0, 0.10)).abs() < f32::EPSILON);
    }

    #[test]
    fn the_matter_a_round_can_still_cross_follows_its_speed() {
        let reach = |speed| ROUND.reach(Crossing::SpeedLossPerCm(CONCRETE), speed);
        assert!((reach(900.0).unwrap() - 800.0 / 6000.0).abs() < 1e-6);
        assert!(reach(600.0).unwrap() < reach(900.0).unwrap());
        assert!(reach(100.0).unwrap().abs() < f32::EPSILON);
        assert!(reach(50.0).unwrap().abs() < f32::EPSILON);
        assert_eq!(ROUND.reach(Crossing::Never, 900.0), None);
        // What can be crossed is crossed, what is beyond is not.
        let limit = reach(900.0).unwrap();
        assert!(matches!(
            ROUND.crossed(CONCRETE, 900.0, limit * 0.99),
            Crossed::Through(_)
        ));
        assert!(matches!(
            ROUND.crossed(CONCRETE, 900.0, limit * 1.01),
            Crossed::Stuck(_)
        ));
    }

    #[test]
    fn a_sheet_costs_more_at_an_angle_and_never_without_end() {
        const THICKNESS: f32 = 0.02;
        let normal = Vec3::NEG_Y;
        assert!((sheet_path(THICKNESS, Vec3::Y, normal) - THICKNESS).abs() < 1e-6);
        // From its back as from its front.
        assert!((sheet_path(THICKNESS, Vec3::NEG_Y, normal) - THICKNESS).abs() < 1e-6);
        // At 60 degrees from the normal, twice the thickness.
        let slanted = Vec3::new(
            60.0_f32.to_radians().sin(),
            60.0_f32.to_radians().cos(),
            0.0,
        );
        assert!((sheet_path(THICKNESS, slanted, normal) - 2.0 * THICKNESS).abs() < 1e-5);
        // Along the sheet, the bound.
        assert!(
            (sheet_path(THICKNESS, Vec3::X, normal) - MAX_SHEET_SLANT * THICKNESS).abs() < 1e-6
        );
    }

    #[test]
    fn a_round_bounces_under_the_angle_when_the_draw_allows() {
        let metal = Ricochet::Below {
            angle_degrees: 20.0,
            chance: 0.8,
            speed_kept: 0.7,
        };
        let shallow = 10.0_f32.to_radians();
        let steep = 30.0_f32.to_radians();
        assert_eq!(bounce(metal, shallow, 0.5), Some(0.7));
        assert_eq!(bounce(metal, shallow, 0.9), None);
        assert_eq!(bounce(metal, steep, 0.0), None);
        assert_eq!(bounce(Ricochet::Never, shallow, 0.0), None);
        // A chance of 1 always bounces and a chance of 0 never does,
        // whatever the draw.
        let with_chance = |chance| Ricochet::Below {
            angle_degrees: 20.0,
            chance,
            speed_kept: 0.7,
        };
        for draw in [0.0, 0.5, 0.999_99] {
            assert_eq!(bounce(with_chance(1.0), shallow, draw), Some(0.7));
            assert_eq!(bounce(with_chance(0.0), shallow, draw), None);
        }
    }

    #[test]
    fn the_angle_is_measured_from_the_surface() {
        let normal = Vec3::Z;
        assert!(impact_angle(Vec3::X, normal).abs() < 1e-6);
        assert!((impact_angle(Vec3::NEG_Z, normal) - 90.0_f32.to_radians()).abs() < 1e-3);
        let grazing = Vec3::new(
            12.0_f32.to_radians().cos(),
            0.0,
            -12.0_f32.to_radians().sin(),
        );
        assert!((impact_angle(grazing, normal) - 12.0_f32.to_radians()).abs() < 1e-5);
        // The same from either side of the surface.
        assert!((impact_angle(grazing, -normal) - 12.0_f32.to_radians()).abs() < 1e-5);
    }

    #[test]
    fn a_bounce_is_a_mirror() {
        let incoming = Vec3::new(0.0, 0.8, -0.6);
        let outgoing = mirrored(incoming, Vec3::Z);
        assert!(outgoing.abs_diff_eq(Vec3::new(0.0, 0.8, 0.6), 1e-6));
        assert!((outgoing.length() - 1.0).abs() < 1e-6);
        // The normal may point either way.
        assert!(mirrored(incoming, Vec3::NEG_Z).abs_diff_eq(outgoing, 1e-6));
    }

    #[test]
    fn the_draw_is_the_same_for_the_same_round_and_impact() {
        const RAID: u64 = 0x1234_5678_9ABC_DEF0;
        let seed = round_seed(RAID, 3, 41);
        assert_eq!(seed, round_seed(RAID, 3, 41));
        for impact in 0..8 {
            let draw = impact_draw(seed, impact);
            assert!((0.0..1.0).contains(&draw));
            assert!((draw - impact_draw(seed, impact)).abs() < f32::EPSILON);
        }
        // Another raid, another shooter, another shot, another impact:
        // other draws.
        let draws = |seed| [0, 1, 2, 3].map(|impact| impact_draw(seed, impact).to_bits());
        assert_ne!(draws(seed), draws(round_seed(RAID + 1, 3, 41)));
        assert_ne!(draws(seed), draws(round_seed(RAID, 4, 41)));
        assert_ne!(draws(seed), draws(round_seed(RAID, 3, 42)));
        let first = draws(seed);
        assert!(first.iter().any(|draw| *draw != first[0]));
    }

    #[test]
    fn over_many_shots_the_share_that_bounces_matches_the_chance() {
        const SHOTS: u32 = 20_000;
        const CHANCE: f32 = 0.3;
        let ricochet = Ricochet::Below {
            angle_degrees: 20.0,
            chance: CHANCE,
            speed_kept: 0.5,
        };
        for (raid, shooter) in [(1_u64, 0_u32), (2, 0), (1, 7)] {
            let bounced = (0..SHOTS)
                .filter(|shot| {
                    let draw = impact_draw(round_seed(raid, shooter, *shot), 0);
                    bounce(ricochet, 0.1, draw).is_some()
                })
                .count();
            #[expect(
                clippy::cast_precision_loss,
                reason = "counts of a few thousand are exact in an f32"
            )]
            let share = bounced as f32 / SHOTS as f32;
            assert!((share - CHANCE).abs() < 0.02, "{share}");
        }
    }
}
