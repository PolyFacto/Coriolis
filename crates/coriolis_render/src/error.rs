//! Failures the renderer can report.

use ash::vk;
use thiserror::Error;

/// Reason a rendering operation could not be carried out.
#[derive(Debug, Error)]
pub enum RenderError {
    /// The Vulkan library is missing or unusable on this machine.
    #[error("the Vulkan library could not be loaded: {0}")]
    Loading(#[from] ash::LoadingError),
    /// The graphics driver rejected a request.
    #[error("the graphics driver reported an error: {0}")]
    Vulkan(#[from] vk::Result),
    /// The window did not give access to its native handles.
    #[error("the window cannot be drawn to: {0}")]
    WindowHandle(#[from] raw_window_handle::HandleError),
    /// No graphics card offers what the renderer relies on.
    #[error(
        "no graphics card on this machine supports Vulkan 1.3 with dynamic rendering, \
         32-bit depth, filtered sRGB textures, arrays of textures indexed by shaders \
         and 64-bit atomic operations on buffers"
    )]
    NoSuitableDevice,
    /// The graphics card cannot run mesh shaders, which draw the scene.
    #[error(
        "the graphics card {card} does not support mesh shaders (the Vulkan extension \
         VK_EXT_mesh_shader), which the engine draws everything with: a GeForce RTX 2000, \
         a Radeon RX 6000, an Intel Arc or a newer card is needed, with an up-to-date driver"
    )]
    MeshShadersMissing {
        /// Name of the card.
        card: String,
    },
    /// The graphics card cannot trace rays, which the light of the sky is
    /// shaded with.
    #[error(
        "the graphics card {card} does not support hardware ray tracing (the Vulkan \
         extensions VK_KHR_acceleration_structure and VK_KHR_ray_query, with buffer device \
         addresses), which the engine lights the scene with: a GeForce RTX 2000, a Radeon \
         RX 6000, an Intel Arc or a newer card is needed, with an up-to-date driver"
    )]
    RayTracingMissing {
        /// Name of the card.
        card: String,
    },
    /// Graphics memory could not be reserved or released.
    #[error("graphics memory allocation failed: {0}")]
    Allocation(#[from] gpu_allocator::AllocationError),
    /// A previous failure left the graphics memory allocator unusable.
    #[error("the graphics memory allocator is unusable after an earlier failure")]
    AllocatorPoisoned,
    /// Graphics memory that should be writable from the CPU is not.
    #[error("graphics memory meant for uploads is not accessible from the CPU")]
    MemoryNotMapped,
    /// A shader embedded in the program is corrupt.
    #[error("an embedded shader is not valid SPIR-V: {0}")]
    Shader(#[source] std::io::Error),
    /// The debug overlay could not be drawn.
    #[error("the debug overlay failed: {0}")]
    Overlay(#[from] egui_ash_renderer::RendererError),
    /// A mesh or an image has no content to upload.
    #[error("a mesh or an image with no content cannot be uploaded")]
    EmptyResource,
    /// A mesh or an image is larger than the graphics card can address.
    #[error("a mesh or an image is too large for the graphics card")]
    ResourceTooLarge,
    /// The window started presenting in another colour format.
    #[error("the colour format of the window changed while the program was running")]
    ColorFormatChanged,
    /// A frame asked for more debug lines than the renderer can draw.
    #[error("a frame holds more debug lines than the renderer can draw")]
    TooManyLines,
    /// A frame asked for more moving instances than the renderer can draw.
    #[error("a frame holds more moving instances than the renderer can draw")]
    TooManyMovingInstances,
    /// A mesh holds a cluster larger than the shaders are compiled for.
    #[error("a mesh holds a cluster of triangles larger than the renderer draws")]
    ClusterTooLarge,
    /// More textures were added than the renderer can hold.
    #[error("more textures were added than the renderer can hold")]
    TooManyTextures,
    /// The scene and what moves in a frame use more distinct materials
    /// than the renderer can hold.
    #[error("the scene and what moves use more distinct materials than the renderer can hold")]
    TooManyMaterials,
    /// A mesh or a texture the scene still draws was to be removed.
    #[error("a mesh or a texture that the scene still draws cannot be removed")]
    StillDrawn,
    /// Something only a window has was asked of a renderer without one.
    #[error("the renderer draws without a window and has no window to show frames in")]
    NoWindow,
    /// A picture was asked of a renderer that draws into a window, or
    /// before it drew anything.
    #[error("only a renderer without a window that has drawn a frame can give its picture")]
    NoPicture,
    /// A handle does not belong to this renderer.
    #[error("a mesh or texture handle does not belong to this renderer")]
    UnknownHandle,
    /// A point or spot light holds a value that cannot be drawn.
    #[error("the light {key} cannot be drawn: {problem}")]
    InvalidLight {
        /// The key of the light.
        key: u64,
        /// What is wrong with it.
        problem: &'static str,
    },
    /// Two lights were given the same key.
    #[error("two lights share the key {key}")]
    DuplicateLightKey {
        /// The key given twice.
        key: u64,
    },
}
