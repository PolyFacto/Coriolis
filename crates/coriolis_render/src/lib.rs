//! Vulkan renderer of the Coriolis engine.
//!
//! The renderer draws meshes lit by one sun and an ambient light, plus an
//! optional debug overlay, into a window. It knows nothing about windowing
//! libraries beyond the raw handles of the window it draws to.

#![expect(
    unsafe_code,
    reason = "this crate wraps the Vulkan API, whose every call is unsafe"
)]

mod buffer;
mod error;
mod gpu;
mod pipeline;
mod projection;
mod renderer;
mod swapchain;
mod texture;

pub use error::RenderError;
pub use renderer::{
    Camera, DebugOverlay, DrawItem, Frame, Lighting, MeshHandle, Renderer, SurfaceSize,
    TextureHandle,
};
