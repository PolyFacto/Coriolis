//! Vulkan renderer of the Coriolis engine.
//!
//! The renderer holds the whole scene in graphics memory, as meshes cut
//! into clusters of triangles, and lets the graphics card decide which
//! clusters are worth drawing. It draws them deferred: each surface with
//! its material into a G-buffer, then lit once per pixel by the sun, the
//! moon, the sky of a computed atmosphere and the point and spot lights a
//! clustered grid lists for its cell, the sky and the light that bounces
//! held by probes kept up to date by rays the graphics card traces, the
//! sky darkened close around each pixel by more rays, seen through its
//! haze, then
//! brought to the screen through exposure, bloom and Unreal's filmic tone
//! mapping, with debug lines and an optional debug overlay, into a window.
//! It knows nothing about windowing libraries beyond the raw
//! handles of the window it draws to.

#![expect(
    unsafe_code,
    reason = "this crate wraps the Vulkan API, whose every call is unsafe"
)]

mod acceleration;
pub mod atmosphere;
mod buffer;
pub mod cascades;
pub mod celestial;
mod cluster_pipeline;
pub mod culling;
mod depth_pyramid;
pub mod detail;
mod error;
pub mod exposure;
pub mod fade;
mod gbuffer;
mod gpu;
mod image_target;
mod interface;
pub mod light_grid;
mod light_shadow_maps;
pub mod light_shadows;
pub mod lights;
mod line_pipeline;
mod material;
pub mod occlusion;
mod pipeline;
mod post;
pub mod probe_lamps;
pub mod probes;
mod projection;
mod renderer;
mod scene;
pub mod shading;
mod shadow;
mod sky;
pub mod sky_occlusion;
mod swapchain;
pub mod temporal;
pub mod temporal_aa;
mod texture;
pub mod timing;
mod transparency;
pub mod vanishing;

pub use atmosphere::{AtmosphereLight, SkyLights, horizontal_illuminance};
pub use cascades::{ShadowResolutions, ShadowSettings};
pub use celestial::{CelestialSphere, Star};
pub use error::RenderError;
pub use exposure::{
    BloomBlur, BloomSettings, ExposureFigures, ExposureSettings, Eye, MAX_BLOOM_BLURS, Picture,
};
pub use gpu::DeviceInfo;
pub use light_shadows::{LightShadowFigures, LightShadowSettings};
pub use lights::{
    Light, LightFigures, LightGridFigures, LightKey, LightPlacement, LightShadow, LightShape,
};
pub use material::{LayeredMaterial, Look, Material, MaterialMap, Transmission};
pub use probes::{
    IndirectLightFigures, IndirectLightSettings, PROBE_GRID_LIMIT, PROBE_RAYS_LIMIT,
    PROBE_RAYS_PER_FRAME_LIMIT, PROBE_SAMPLE_LIMIT, PROBES_PER_AXIS_LIMIT, ProbeReading,
    ProbeSample, ProbeSources,
};
pub use renderer::{
    Camera, CullingFigures, DETAIL_LEVEL_COUNT, DebugOverlay, DebugView, DetailSettings, Frame,
    FrameFigures, Line, Pacing, Renderer, SurfaceSize,
};
pub use scene::{EMISSIVE_AS_MATERIAL, Instance, LevelSettings, MeshHandle, TextureHandle};
pub use sky_occlusion::SkyOcclusionSettings;
pub use temporal::{TEMPORAL_CYCLE, TemporalAaSettings};
pub use timing::PassTimes;
pub use vanishing::Vanishing;
