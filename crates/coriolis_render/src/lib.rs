//! Vulkan renderer of the Coriolis engine.
//!
//! The renderer holds the whole scene in graphics memory, as meshes cut
//! into clusters of triangles, and lets the graphics card decide which
//! clusters are worth drawing. It draws them lit by one sun and an ambient
//! light, with debug lines and an optional debug overlay, into a window. It
//! knows nothing about windowing libraries beyond the raw handles of the
//! window it draws to.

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
pub mod fade;
mod gpu;
mod image_target;
mod interface;
mod line_pipeline;
pub mod occlusion;
mod pipeline;
mod projection;
mod renderer;
mod scene;
mod swapchain;
mod texture;
pub mod vanishing;

pub use error::RenderError;
pub use gpu::DeviceInfo;
pub use renderer::{
    Camera, CullingFigures, DETAIL_LEVEL_COUNT, DebugOverlay, DebugView, DetailSettings, Frame,
    FrameFigures, Lighting, Line, Pacing, Renderer, SurfaceSize,
};
pub use scene::{Instance, LevelSettings, MeshHandle, TextureHandle};
pub use vanishing::Vanishing;
