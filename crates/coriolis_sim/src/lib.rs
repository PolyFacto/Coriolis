//! Headless simulation toolkit shared by the client and the dedicated server.
//!
//! Engine building blocks that decide the outcome of a raid live here, written
//! once and run identically on both sides so that client prediction and the
//! server's verdict agree. What travels between the two, a character or an
//! intent, is written to packets and read back here as well.
//!
//! This crate must never depend on rendering, audio or windowing: it has to
//! run headless, in tests and on the server. It holds no game-specific
//! gameplay; that belongs to the game's own repository.

pub mod astronomy;
pub mod calendar;
pub mod character;
pub mod clock;
pub mod collision;
mod fixed_step;
pub mod hit_zones;
mod lighting;
mod movement_tuning;
pub mod penetration;
pub mod prediction;
pub mod projectile;
pub mod rewind;
mod shooting_tuning;
pub mod surface;
mod visibility;
pub mod weapon;
mod zeroing;

pub use fixed_step::{DEFAULT_STEPS_PER_SECOND, FixedStepClock, FrameAdvance};
pub use lighting::{
    BloomBlur, BloomTuning, ExposureTuning, FINE_SHADOW_CASCADES, IndirectLightTuning, LightSwitch,
    LightSwitches, LightingTuning, LocalLightTuning, MAX_BLOOM_BLURS, MAX_GRID_PROBES_PER_AXIS,
    MAX_HISTORY_SPREAD, MAX_NEAREST_LIGHT_SHADOWS, MAX_PRIORITY_LIGHT_SHADOWS, MAX_PROBE_GRIDS,
    MAX_PROBE_RAY_DISTANCE, MAX_PROBE_RAYS_PER_FRAME, MAX_PROBE_REACTION_TIME, MAX_PROBE_SPACING,
    MAX_PROBES_PER_GRID, MAX_RAYS_PER_PROBE, MAX_SKY_BLUR_RADIUS, MAX_SKY_HISTORY_FRAMES,
    MAX_SKY_OCCLUSION_DISTANCE, MAX_SKY_RAYS_PER_PIXEL, MAX_STILL_HISTORY_SPREAD,
    MAX_SWITCH_INTENSITY, MIN_GRID_PROBES_PER_AXIS, MIN_RAYS_PER_PROBE, ProbeBounces, ShadowTuning,
    SkyOcclusionTuning, TemporalAaTuning,
};
pub use movement_tuning::{
    Ground, Inertia, MovementTuning, Speeds, StanceShape, Stances, VaultTuning,
};
pub use shooting_tuning::{
    FireMode, HitZoneShape, HitZonesTuning, Munition, MuzzleOffset, Shooting, ShootingTuning,
    WeaponTuning, ZeroingTuning,
};
pub use visibility::VisibilityTuning;
