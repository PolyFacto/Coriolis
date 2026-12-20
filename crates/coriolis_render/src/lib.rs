//! Vulkan renderer of the Coriolis engine.
//!
//! The renderer holds the whole scene in graphics memory, as meshes cut
//! into clusters of triangles, and lets the graphics card decide which
//! clusters are worth drawing. It draws them deferred: each surface with
//! its material into a G-buffer, then lit once per pixel by one sun and a
//! provisional sky, then brought to the screen through exposure, bloom and
//! Unreal's filmic tone mapping, with debug lines and an optional debug
//! overlay, into a window. It knows nothing about windowing libraries beyond the raw
//! handles of the window it draws to.

#![expect(
    unsafe_code,
    reason = "this crate wraps the Vulkan API, whose every call is unsafe"
)]

mod buffer;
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
mod line_pipeline;
mod material;
pub mod occlusion;
mod pipeline;
mod post;
mod projection;
mod renderer;
mod scene;
pub mod shading;
mod swapchain;
mod texture;
mod transparency;
pub mod vanishing;

pub use error::RenderError;
pub use exposure::{
    BloomBlur, BloomSettings, ExposureFigures, ExposureSettings, MAX_BLOOM_BLURS, Picture,
};
pub use gpu::DeviceInfo;
pub use material::{LayeredMaterial, Look, Material, MaterialMap, Transmission};
pub use renderer::{
    Camera, CullingFigures, DETAIL_LEVEL_COUNT, DebugOverlay, DebugView, DetailSettings, Frame,
    FrameFigures, Lighting, Line, Pacing, Renderer, SurfaceSize,
};
pub use scene::{Instance, LevelSettings, MeshHandle, TextureHandle};
pub use vanishing::Vanishing;
