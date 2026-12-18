//! Vulkan renderer of the Coriolis engine.
//!
//! The renderer draws meshes lit by one sun and an ambient light, debug lines
//! and an optional debug overlay, into a window. It knows nothing about windowing
//! libraries beyond the raw handles of the window it draws to.

#![expect(
    unsafe_code,
    reason = "this crate wraps the Vulkan API, whose every call is unsafe"
)]

mod buffer;
mod error;
mod gpu;
mod line_pipeline;
mod pipeline;
mod projection;
mod renderer;
mod swapchain;
mod texture;

pub use error::RenderError;
pub use gpu::DeviceInfo;
pub use renderer::{
    Camera, DebugOverlay, DrawItem, Frame, FrameFigures, Lighting, Line, MeshHandle, Pacing,
    Renderer, SurfaceSize, TextureHandle,
};
