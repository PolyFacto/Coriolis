//! The renderer: owns every GPU resource and draws frames.

use std::sync::Arc;

use ash::vk;
use coriolis_core::image::Image;
use coriolis_core::math::{Mat4, Vec3};
use coriolis_core::mesh::Mesh;
use egui_ash_renderer::allocator::GpuAllocator;
use egui_ash_renderer::{DynamicRendering, Options, RenderMode};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

use crate::buffer::Buffer;
use crate::error::RenderError;
use crate::gpu::{DEPTH_FORMAT, DeviceInfo, Gpu};
use crate::line_pipeline::{LineConstants, LinePipeline, LineVertex, MAX_LINES, VERTICES_PER_LINE};
use crate::pipeline::{
    FAR_DEPTH, FRAME_SET, FrameUniforms, MeshPipeline, ObjectConstants, TEXTURE_SET,
};
use crate::projection::{clip_from_view, view_from_camera_relative_world};
use crate::swapchain::{Swapchain, Target, is_srgb, surface_format};
use crate::texture::{GpuImage, LayoutChange, change_layout, subresource_range, upload_texture};

/// Number of frames the CPU may prepare while the GPU is still drawing.
const FRAMES_IN_FLIGHT: usize = 2;

/// Smallest and largest depth values the viewport writes: the whole range
/// of the depth buffer.
const DEPTH_RANGE: (f32, f32) = (0.0, 1.0);

/// Distance of the near clipping plane, in metres.
const NEAR_PLANE: f32 = 0.05;

/// Swapchain image just acquired, about to be drawn to.
const TARGET_TO_DRAWABLE: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::UNDEFINED,
    new_layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
    source_access: vk::AccessFlags::empty(),
    destination_access: vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
    source_stage: vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
    destination_stage: vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
};

/// Swapchain image fully drawn, about to be shown.
const TARGET_TO_PRESENTABLE: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
    new_layout: vk::ImageLayout::PRESENT_SRC_KHR,
    source_access: vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
    destination_access: vk::AccessFlags::empty(),
    source_stage: vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
    destination_stage: vk::PipelineStageFlags::BOTTOM_OF_PIPE,
};

/// Pipeline stages that read or write the depth buffer.
const DEPTH_STAGES: vk::PipelineStageFlags = vk::PipelineStageFlags::from_raw(
    vk::PipelineStageFlags::EARLY_FRAGMENT_TESTS.as_raw()
        | vk::PipelineStageFlags::LATE_FRAGMENT_TESTS.as_raw(),
);

/// Depth buffer whose previous content is discarded, about to be drawn to.
const DEPTH_TO_DRAWABLE: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::UNDEFINED,
    new_layout: vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
    source_access: vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE,
    destination_access: vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE,
    source_stage: DEPTH_STAGES,
    destination_stage: DEPTH_STAGES,
};

/// Size of a drawable area in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurfaceSize {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// When a drawn frame is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pacing {
    /// In step with the display: no more frames are drawn than it shows.
    #[default]
    Display,
    /// As soon as it is drawn, when the window allows it: frame times then
    /// measure the renderer, not the display.
    Unpaced,
}

/// What drawing the meshes of one frame took.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FrameFigures {
    /// Number of draw calls for the meshes of the scene. The debug lines
    /// and the overlay are not counted.
    pub draw_calls: u64,
    /// Number of triangles sent to be drawn by those calls.
    pub triangles: u64,
}

/// A mesh uploaded to a [`Renderer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeshHandle(usize);

/// A texture uploaded to a [`Renderer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextureHandle(usize);

/// Where the scene is seen from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    /// Position of the eye in the world, in metres.
    pub position: Vec3,
    /// Unit vector the eye looks along.
    pub forward: Vec3,
    /// Vertical field of view, in radians.
    pub vertical_fov: f32,
}

/// The light that reaches the scene. Colours are linear, not sRGB.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lighting {
    /// Unit vector from the scene towards the sun.
    pub direction_to_sun: Vec3,
    /// Light received by a surface that faces the sun.
    pub sun_radiance: Vec3,
    /// Light received by every surface, whatever its orientation.
    pub ambient_radiance: Vec3,
    /// Colour shown where nothing is drawn.
    pub sky_color: Vec3,
}

/// One mesh to draw in a frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawItem {
    /// The mesh to draw.
    pub mesh: MeshHandle,
    /// Its texture. Without one, the engine's missing-texture pattern shows.
    pub texture: Option<TextureHandle>,
    /// Linear colour multiplied with the texture.
    pub tint: Vec3,
    /// Placement of the mesh in the world. It may move, rotate and scale the
    /// mesh evenly, but not stretch or skew it.
    pub world_from_local: Mat4,
}

/// One straight debug line to draw in a frame, hidden by what stands in
/// front of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line {
    /// One end, in the world, in metres.
    pub from: Vec3,
    /// The other end.
    pub to: Vec3,
    /// Linear colour.
    pub color: Vec3,
}

/// A debug user interface to draw on top of the scene.
pub struct DebugOverlay {
    /// Triangles of the interface, as tessellated by `egui`.
    pub primitives: Vec<egui::ClippedPrimitive>,
    /// Texture changes `egui` asked for this frame.
    pub textures_delta: egui::TexturesDelta,
    /// Physical pixels per interface point.
    pub pixels_per_point: f32,
}

/// Everything drawn in one frame.
pub struct Frame<'a> {
    /// Where the scene is seen from.
    pub camera: Camera,
    /// The light that reaches the scene.
    pub lighting: Lighting,
    /// The meshes to draw.
    pub items: &'a [DrawItem],
    /// The debug lines to draw.
    pub lines: &'a [Line],
    /// The debug interface drawn on top, if any.
    pub overlay: Option<DebugOverlay>,
}

/// A mesh in graphics memory.
struct GpuMesh {
    vertices: Buffer,
    indices: Buffer,
    index_count: u32,
    triangle_count: u64,
}

/// A texture in graphics memory, with the descriptor set that exposes it.
struct GpuTexture {
    set: vk::DescriptorSet,
    _image: GpuImage,
}

/// A pool command buffers are allocated from.
struct CommandPool {
    gpu: Arc<Gpu>,
    handle: vk::CommandPool,
}

impl CommandPool {
    fn new(gpu: &Arc<Gpu>) -> Result<Self, RenderError> {
        let create_info = vk::CommandPoolCreateInfo::default().queue_family_index(gpu.queue_family);
        // SAFETY: the device is alive and the queue family is the one its
        // queue was created from.
        let handle = unsafe { gpu.device.create_command_pool(&create_info, None)? };
        Ok(Self {
            gpu: Arc::clone(gpu),
            handle,
        })
    }
}

impl Drop for CommandPool {
    fn drop(&mut self) {
        // SAFETY: the pool belongs to this device and the renderer waits for
        // the device to be idle before dropping resources.
        unsafe { self.gpu.device.destroy_command_pool(self.handle, None) };
    }
}

/// What one frame in flight needs: its commands, its synchronisation
/// objects and its copy of the per-frame shader values.
struct FrameSlot {
    gpu: Arc<Gpu>,
    pool: CommandPool,
    commands: vk::CommandBuffer,
    /// Signalled when the GPU has finished drawing this slot's last frame.
    drawn: vk::Fence,
    /// Signalled when the swapchain image for this slot can be drawn to.
    image_acquired: vk::Semaphore,
    uniforms: Buffer,
    uniform_set: vk::DescriptorSet,
    /// The ends of the debug lines of this slot's frame.
    line_vertices: Buffer,
    /// Overlay textures to release once this slot's last frame is drawn.
    overlay_textures_to_free: Vec<egui::TextureId>,
}

impl FrameSlot {
    fn new(gpu: &Arc<Gpu>, pipeline: &MeshPipeline) -> Result<Self, RenderError> {
        let pool = CommandPool::new(gpu)?;
        let uniforms = Buffer::cpu_writable(
            gpu,
            "frame uniforms",
            size_of::<FrameUniforms>(),
            vk::BufferUsageFlags::UNIFORM_BUFFER,
        )?;
        let uniform_set = pipeline.create_frame_set(uniforms.handle())?;
        let line_vertices = Buffer::cpu_writable(
            gpu,
            "debug lines",
            MAX_LINES * VERTICES_PER_LINE * size_of::<LineVertex>(),
            vk::BufferUsageFlags::VERTEX_BUFFER,
        )?;
        let mut slot = Self {
            gpu: Arc::clone(gpu),
            pool,
            commands: vk::CommandBuffer::null(),
            drawn: vk::Fence::null(),
            image_acquired: vk::Semaphore::null(),
            uniforms,
            uniform_set,
            line_vertices,
            overlay_textures_to_free: Vec::new(),
        };

        let allocate_info = vk::CommandBufferAllocateInfo::default()
            .command_pool(slot.pool.handle)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(1);
        let fence_info = vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED);
        // SAFETY: the device is alive and the pool was just created from it.
        // Handles are stored as soon as they exist, so a later failure still
        // destroys them on drop.
        unsafe {
            slot.commands = gpu
                .device
                .allocate_command_buffers(&allocate_info)?
                .first()
                .copied()
                .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
            slot.drawn = gpu.device.create_fence(&fence_info, None)?;
            slot.image_acquired = gpu
                .device
                .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)?;
        }
        Ok(slot)
    }
}

impl Drop for FrameSlot {
    fn drop(&mut self) {
        // SAFETY: both objects belong to this device, destroying null handles
        // is allowed, and the renderer waits for the device to be idle before
        // dropping resources.
        unsafe {
            self.gpu.device.destroy_fence(self.drawn, None);
            self.gpu.device.destroy_semaphore(self.image_acquired, None);
        }
    }
}

/// What a frame draws with that belongs to its slot.
#[derive(Clone, Copy)]
struct SlotResources {
    uniform_set: vk::DescriptorSet,
    line_vertices: vk::Buffer,
    line_vertex_count: u32,
}

/// Draws a scene and a debug overlay into a window.
pub struct Renderer {
    // Fields are dropped in this order: everything that uses the device goes
    // before `gpu`, and the overlay, which shares the memory allocator, first.
    overlay: egui_ash_renderer::Renderer<GpuAllocator>,
    frames: Vec<FrameSlot>,
    next_frame: usize,
    meshes: Vec<GpuMesh>,
    textures: Vec<GpuTexture>,
    missing_texture: GpuTexture,
    /// Overlay textures to release with the next frame that is drawn.
    overlay_textures_to_free: Vec<egui::TextureId>,
    pipeline: MeshPipeline,
    line_pipeline: LinePipeline,
    swapchain: Option<Swapchain>,
    swapchain_is_stale: bool,
    pacing: Pacing,
    color_format: vk::Format,
    window_size: vk::Extent2D,
    upload_pool: CommandPool,
    gpu: Arc<Gpu>,
}

impl Renderer {
    /// Prepares to draw into `window`, whose drawable area is `size`.
    ///
    /// The renderer keeps the window alive for as long as it exists.
    ///
    /// # Errors
    ///
    /// Fails when Vulkan is unavailable, when no graphics card supports what
    /// the renderer needs, or when the graphics driver reports an error.
    pub fn new<W>(window: Arc<W>, size: SurfaceSize) -> Result<Self, RenderError>
    where
        W: HasDisplayHandle + HasWindowHandle + Send + Sync + 'static,
    {
        let gpu = Arc::new(Gpu::new(window)?);
        let upload_pool = CommandPool::new(&gpu)?;
        let color_format = surface_format(&gpu)?.format;
        let frame_count =
            u32::try_from(FRAMES_IN_FLIGHT).map_err(|_| RenderError::ResourceTooLarge)?;
        let pipeline = MeshPipeline::new(&gpu, color_format, frame_count)?;
        let line_pipeline = LinePipeline::new(&gpu, color_format)?;
        let missing_texture =
            create_texture(&gpu, &upload_pool, &pipeline, &Image::missing_texture())?;
        let mut frames = Vec::with_capacity(FRAMES_IN_FLIGHT);
        for _ in 0..FRAMES_IN_FLIGHT {
            frames.push(FrameSlot::new(&gpu, &pipeline)?);
        }
        let overlay = egui_ash_renderer::Renderer::with_gpu_allocator(
            gpu.shared_allocator(),
            gpu.device.clone(),
            RenderMode::DynamicRendering(DynamicRendering {
                color_attachment_format: color_format,
                depth_attachment_format: Some(DEPTH_FORMAT),
                stencil_attachment_format: None,
            }),
            Options {
                in_flight_frames: FRAMES_IN_FLIGHT,
                srgb_framebuffer: is_srgb(color_format),
                ..Options::default()
            },
        )?;

        Ok(Self {
            overlay,
            frames,
            next_frame: 0,
            meshes: Vec::new(),
            textures: Vec::new(),
            missing_texture,
            overlay_textures_to_free: Vec::new(),
            pipeline,
            line_pipeline,
            swapchain: None,
            swapchain_is_stale: true,
            pacing: Pacing::default(),
            color_format,
            window_size: size.into(),
            upload_pool,
            gpu,
        })
    }

    /// Tells the renderer that the drawable area of the window changed.
    pub fn resize(&mut self, size: SurfaceSize) {
        self.window_size = size.into();
        self.swapchain_is_stale = true;
    }

    /// Chooses when drawn frames are shown, from the next frame on.
    pub fn set_pacing(&mut self, pacing: Pacing) {
        if self.pacing != pacing {
            self.pacing = pacing;
            self.swapchain_is_stale = true;
        }
    }

    /// The graphics card this renderer draws with.
    #[must_use]
    pub fn device_info(&self) -> &DeviceInfo {
        &self.gpu.info
    }

    /// Graphics memory the renderer holds for its meshes, its textures, its
    /// depth buffer and the overlay, in bytes. The images of the window,
    /// which the driver allocates, are not counted.
    ///
    /// # Errors
    ///
    /// Fails when an earlier failure left the memory allocator unusable.
    pub fn memory_in_use(&self) -> Result<u64, RenderError> {
        Ok(self
            .gpu
            .allocator()?
            .generate_report()
            .total_allocated_bytes)
    }

    /// Copies a mesh to graphics memory. Blocks until the copy is done.
    ///
    /// # Errors
    ///
    /// Fails when the mesh is empty or too large, or when the graphics driver
    /// reports an error.
    pub fn upload_mesh(&mut self, mesh: &Mesh) -> Result<MeshHandle, RenderError> {
        let vertices = Buffer::device_local(
            &self.gpu,
            self.upload_pool.handle,
            "mesh vertices",
            bytemuck::cast_slice(mesh.vertices()),
            vk::BufferUsageFlags::VERTEX_BUFFER,
        )?;
        let indices = Buffer::device_local(
            &self.gpu,
            self.upload_pool.handle,
            "mesh indices",
            bytemuck::cast_slice(mesh.indices()),
            vk::BufferUsageFlags::INDEX_BUFFER,
        )?;
        let index_count =
            u32::try_from(mesh.indices().len()).map_err(|_| RenderError::ResourceTooLarge)?;
        self.meshes.push(GpuMesh {
            vertices,
            indices,
            index_count,
            triangle_count: u64::try_from(mesh.triangle_count())
                .map_err(|_| RenderError::ResourceTooLarge)?,
        });
        Ok(MeshHandle(self.meshes.len() - 1))
    }

    /// Copies an image to graphics memory as a texture, with its smaller
    /// versions for distant surfaces. Blocks until the copy is done.
    ///
    /// # Errors
    ///
    /// Fails when the image is empty or too large, when too many textures
    /// exist, or when the graphics driver reports an error.
    pub fn upload_texture(&mut self, image: &Image) -> Result<TextureHandle, RenderError> {
        let texture = create_texture(&self.gpu, &self.upload_pool, &self.pipeline, image)?;
        self.textures.push(texture);
        Ok(TextureHandle(self.textures.len() - 1))
    }

    /// Draws one frame and shows it in the window, and says what drawing
    /// its meshes took.
    ///
    /// Does nothing while the window has no drawable area, as when it is
    /// minimised: the figures are then zero.
    ///
    /// # Errors
    ///
    /// Fails when a handle in `frame` does not belong to this renderer, when
    /// `frame` holds more debug lines than a frame can draw, when the
    /// window's colour format changed since start-up, or when the graphics
    /// driver reports an error.
    pub fn draw(&mut self, mut frame: Frame<'_>) -> Result<FrameFigures, RenderError> {
        // Texture changes are applied even when nothing ends up drawn, or the
        // overlay would lose them.
        if let Some(overlay) = &mut frame.overlay {
            let textures_delta = std::mem::take(&mut overlay.textures_delta);
            self.apply_overlay_textures(textures_delta)?;
        }
        self.refresh_swapchain()?;
        let Some(swapchain) = &self.swapchain else {
            return Ok(FrameFigures::default());
        };
        let (swapchain_handle, extent) = (swapchain.handle(), swapchain.extent());
        let depth = (swapchain.depth().handle(), swapchain.depth().view());
        let device = &self.gpu.device;

        let slot_index = self.next_frame;
        let slot = self
            .frames
            .get_mut(slot_index)
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
        // SAFETY: the fence belongs to this device.
        unsafe { device.wait_for_fences(&[slot.drawn], true, u64::MAX)? };
        for texture in slot.overlay_textures_to_free.drain(..) {
            self.overlay.free_texture(texture)?;
        }
        slot.overlay_textures_to_free
            .append(&mut self.overlay_textures_to_free);

        // SAFETY: the swapchain and the semaphore belong to this device, and
        // the semaphore is unsignalled: its previous signal was consumed by
        // this slot's last submission, which the fence above waited for.
        let acquired = unsafe {
            self.gpu.swapchain_loader.acquire_next_image(
                swapchain_handle,
                u64::MAX,
                slot.image_acquired,
                vk::Fence::null(),
            )
        };
        let image_index = match acquired {
            Ok((image_index, is_suboptimal)) => {
                self.swapchain_is_stale |= is_suboptimal;
                image_index
            }
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                self.swapchain_is_stale = true;
                return Ok(FrameFigures::default());
            }
            Err(error) => return Err(error.into()),
        };
        let target = swapchain
            .target(image_index)
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;

        slot.uniforms
            .write(bytemuck::bytes_of(&frame_uniforms(&frame.lighting)))?;
        let line_vertices = line_vertices(frame.lines, frame.camera.position)?;
        slot.line_vertices
            .write(bytemuck::cast_slice(&line_vertices))?;
        let resources = SlotResources {
            uniform_set: slot.uniform_set,
            line_vertices: slot.line_vertices.handle(),
            line_vertex_count: u32::try_from(line_vertices.len())
                .map_err(|_| RenderError::TooManyLines)?,
        };
        let (commands, drawn, image_acquired) = (slot.commands, slot.drawn, slot.image_acquired);
        let pool = slot.pool.handle;

        let begin_info = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        // SAFETY: the fence above guarantees the GPU is done with this slot's
        // command buffer, so its pool can be reset and recorded again.
        unsafe {
            device.reset_command_pool(pool, vk::CommandPoolResetFlags::empty())?;
            device.begin_command_buffer(commands, &begin_info)?;
        }
        self.record_frame(commands, target, depth, extent, resources, &frame)?;

        let wait_semaphores = [image_acquired];
        let wait_stages = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT];
        let command_buffers = [commands];
        let signal_semaphores = [target.drawn];
        let submit_info = vk::SubmitInfo::default()
            .wait_semaphores(&wait_semaphores)
            .wait_dst_stage_mask(&wait_stages)
            .command_buffers(&command_buffers)
            .signal_semaphores(&signal_semaphores);
        let swapchains = [swapchain_handle];
        let image_indices = [image_index];
        let present_info = vk::PresentInfoKHR::default()
            .wait_semaphores(&signal_semaphores)
            .swapchains(&swapchains)
            .image_indices(&image_indices);
        let device = &self.gpu.device;
        // SAFETY: the command buffer is fully recorded, every handle belongs
        // to this device, and the fence is reset only once the submission
        // that signals it again is about to be made.
        let presented = unsafe {
            device.end_command_buffer(commands)?;
            device.reset_fences(&[drawn])?;
            device.queue_submit(self.gpu.queue, &[submit_info], drawn)?;
            self.gpu
                .swapchain_loader
                .queue_present(self.gpu.queue, &present_info)
        };
        match presented {
            Ok(is_suboptimal) => self.swapchain_is_stale |= is_suboptimal,
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => self.swapchain_is_stale = true,
            Err(error) => return Err(error.into()),
        }
        self.next_frame = (slot_index + 1) % FRAMES_IN_FLIGHT;
        self.figures_of(frame.items)
    }

    /// What drawing these meshes takes: one draw call each.
    fn figures_of(&self, items: &[DrawItem]) -> Result<FrameFigures, RenderError> {
        Ok(FrameFigures {
            draw_calls: u64::try_from(items.len()).map_err(|_| RenderError::ResourceTooLarge)?,
            triangles: items
                .iter()
                .filter_map(|item| self.meshes.get(item.mesh.0))
                .map(|mesh| mesh.triangle_count)
                .sum(),
        })
    }

    /// Creates or updates the overlay textures `egui` asked for, and notes the
    /// ones to release once the frames that may still show them are drawn.
    fn apply_overlay_textures(
        &mut self,
        mut textures_delta: egui::TexturesDelta,
    ) -> Result<(), RenderError> {
        let mut result = Ok(());
        for (texture, changes) in textures_delta.set.drain() {
            for change in &changes {
                if result.is_ok() {
                    result = self.overlay.set_texture(
                        self.gpu.queue,
                        self.upload_pool.handle,
                        texture,
                        change,
                    );
                }
            }
        }
        self.overlay_textures_to_free
            .extend(textures_delta.free.drain());
        Ok(result?)
    }

    /// Replaces the swapchain when the window changed since it was created.
    fn refresh_swapchain(&mut self) -> Result<(), RenderError> {
        if !self.swapchain_is_stale {
            return Ok(());
        }
        // SAFETY: the device is alive. Waiting makes it safe to destroy the
        // swapchain being replaced.
        unsafe { self.gpu.device.device_wait_idle()? };
        let replacement = Swapchain::new(
            &self.gpu,
            self.window_size,
            self.pacing,
            self.swapchain.as_ref(),
        )?;
        if let Some(swapchain) = &replacement
            && swapchain.format() != self.color_format
        {
            return Err(RenderError::ColorFormatChanged);
        }
        self.swapchain = replacement;
        self.swapchain_is_stale = self.swapchain.is_none();
        Ok(())
    }

    /// Records every command of a frame: the scene, then the overlay.
    fn record_frame(
        &mut self,
        commands: vk::CommandBuffer,
        target: Target,
        (depth_image, depth_view): (vk::Image, vk::ImageView),
        extent: vk::Extent2D,
        resources: SlotResources,
        frame: &Frame<'_>,
    ) -> Result<(), RenderError> {
        let device = &self.gpu.device;
        let color_range = subresource_range(vk::ImageAspectFlags::COLOR, 0, 1);
        let depth_range = subresource_range(vk::ImageAspectFlags::DEPTH, 0, 1);
        change_layout(
            device,
            commands,
            target.image,
            color_range,
            TARGET_TO_DRAWABLE,
        );
        change_layout(
            device,
            commands,
            depth_image,
            depth_range,
            DEPTH_TO_DRAWABLE,
        );

        let sky = frame.lighting.sky_color;
        let color_attachments = [vk::RenderingAttachmentInfo::default()
            .image_view(target.view)
            .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .store_op(vk::AttachmentStoreOp::STORE)
            .clear_value(vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: [sky.x, sky.y, sky.z, 1.0],
                },
            })];
        let depth_attachment = vk::RenderingAttachmentInfo::default()
            .image_view(depth_view)
            .image_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .store_op(vk::AttachmentStoreOp::DONT_CARE)
            .clear_value(vk::ClearValue {
                depth_stencil: vk::ClearDepthStencilValue {
                    depth: FAR_DEPTH,
                    stencil: 0,
                },
            });
        let rendering_info = vk::RenderingInfo::default()
            .render_area(extent.into())
            .layer_count(1)
            .color_attachments(&color_attachments)
            .depth_attachment(&depth_attachment);

        // SAFETY: the command buffer is being recorded and both attachments
        // were just put in the layouts given here.
        unsafe { device.cmd_begin_rendering(commands, &rendering_info) };
        let scene = self.record_scene(commands, extent, resources, frame);
        let overlay = match (&scene, &frame.overlay) {
            (Ok(()), Some(overlay)) => self
                .overlay
                .cmd_draw(
                    commands,
                    extent,
                    overlay.pixels_per_point,
                    &overlay.primitives,
                )
                .map_err(RenderError::from),
            _ => Ok(()),
        };
        let device = &self.gpu.device;
        // SAFETY: rendering was begun above on this command buffer.
        unsafe { device.cmd_end_rendering(commands) };
        change_layout(
            device,
            commands,
            target.image,
            color_range,
            TARGET_TO_PRESENTABLE,
        );
        scene.and(overlay)
    }

    /// Records the drawing of every mesh of the frame, then of its lines.
    fn record_scene(
        &self,
        commands: vk::CommandBuffer,
        extent: vk::Extent2D,
        resources: SlotResources,
        frame: &Frame<'_>,
    ) -> Result<(), RenderError> {
        let device = &self.gpu.device;
        let (width, height) = (pixels_as_f32(extent.width), pixels_as_f32(extent.height));
        let viewport = vk::Viewport::default()
            .width(width)
            .height(height)
            .min_depth(DEPTH_RANGE.0)
            .max_depth(DEPTH_RANGE.1);
        let clip_from_world = clip_from_view(frame.camera.vertical_fov, width / height, NEAR_PLANE)
            * view_from_camera_relative_world(frame.camera.forward);

        // SAFETY: the command buffer is recording inside a rendering scope
        // whose attachments match the pipeline, and the descriptor set
        // belongs to the pipeline's layout.
        unsafe {
            device.cmd_bind_pipeline(
                commands,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipeline.handle(),
            );
            device.cmd_set_viewport(commands, 0, &[viewport]);
            device.cmd_set_scissor(commands, 0, &[extent.into()]);
            device.cmd_bind_descriptor_sets(
                commands,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipeline.layout(),
                FRAME_SET,
                &[resources.uniform_set],
                &[],
            );
        }

        for item in frame.items {
            let mesh = self
                .meshes
                .get(item.mesh.0)
                .ok_or(RenderError::UnknownHandle)?;
            let texture = match item.texture {
                Some(handle) => self
                    .textures
                    .get(handle.0)
                    .ok_or(RenderError::UnknownHandle)?,
                None => &self.missing_texture,
            };
            let constants = object_constants(item, &frame.camera, clip_from_world);
            // SAFETY: the buffers and the descriptor set are alive and belong
            // to this device, the push constants match the pipeline layout,
            // and the index count is the number of indices in the buffer.
            unsafe {
                device.cmd_bind_descriptor_sets(
                    commands,
                    vk::PipelineBindPoint::GRAPHICS,
                    self.pipeline.layout(),
                    TEXTURE_SET,
                    &[texture.set],
                    &[],
                );
                device.cmd_push_constants(
                    commands,
                    self.pipeline.layout(),
                    vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
                    0,
                    bytemuck::bytes_of(&constants),
                );
                device.cmd_bind_vertex_buffers(commands, 0, &[mesh.vertices.handle()], &[0]);
                device.cmd_bind_index_buffer(
                    commands,
                    mesh.indices.handle(),
                    0,
                    vk::IndexType::UINT32,
                );
                device.cmd_draw_indexed(commands, mesh.index_count, 1, 0, 0, 0);
            }
        }
        self.record_lines(commands, resources, clip_from_world);
        Ok(())
    }

    /// Records the drawing of the debug lines of the frame. The viewport set
    /// for the meshes still applies.
    fn record_lines(
        &self,
        commands: vk::CommandBuffer,
        resources: SlotResources,
        clip_from_camera_relative: Mat4,
    ) {
        if resources.line_vertex_count == 0 {
            return;
        }
        let device = &self.gpu.device;
        let constants = LineConstants {
            clip_from_camera_relative: clip_from_camera_relative.to_cols_array(),
        };
        // SAFETY: the command buffer is recording inside a rendering scope
        // whose attachments match the pipeline, the push constants match its
        // layout, and the vertex buffer is alive and holds at least
        // `line_vertex_count` vertices written for this frame.
        unsafe {
            device.cmd_bind_pipeline(
                commands,
                vk::PipelineBindPoint::GRAPHICS,
                self.line_pipeline.handle(),
            );
            device.cmd_push_constants(
                commands,
                self.line_pipeline.layout(),
                vk::ShaderStageFlags::VERTEX,
                0,
                bytemuck::bytes_of(&constants),
            );
            device.cmd_bind_vertex_buffers(commands, 0, &[resources.line_vertices], &[0]);
            device.cmd_draw(commands, resources.line_vertex_count, 1, 0, 0);
        }
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // SAFETY: the device is alive. Waiting lets every field be destroyed
        // without the GPU still using it.
        if let Err(error) = unsafe { self.gpu.device.device_wait_idle() } {
            tracing::error!("could not wait for the graphics card before shutting down: {error}");
        }
    }
}

impl From<SurfaceSize> for vk::Extent2D {
    fn from(size: SurfaceSize) -> Self {
        Self {
            width: size.width,
            height: size.height,
        }
    }
}

fn create_texture(
    gpu: &Arc<Gpu>,
    upload_pool: &CommandPool,
    pipeline: &MeshPipeline,
    image: &Image,
) -> Result<GpuTexture, RenderError> {
    let image = upload_texture(gpu, upload_pool.handle, image)?;
    Ok(GpuTexture {
        set: pipeline.create_texture_set(image.view())?,
        _image: image,
    })
}

/// A pixel count as a float, for viewports and aspect ratios.
fn pixels_as_f32(pixels: u32) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "window sizes are far below the 2^24 pixels a float counts exactly"
    )]
    let pixels = pixels as f32;
    pixels
}

fn frame_uniforms(lighting: &Lighting) -> FrameUniforms {
    FrameUniforms {
        direction_to_sun: lighting
            .direction_to_sun
            .normalize_or_zero()
            .extend(0.0)
            .to_array(),
        sun_radiance: lighting.sun_radiance.extend(0.0).to_array(),
        ambient_radiance: lighting.ambient_radiance.extend(0.0).to_array(),
    }
}

/// The ends of the lines of a frame, placed relative to the camera so that
/// precision does not degrade far from the world origin.
fn line_vertices(lines: &[Line], camera_position: Vec3) -> Result<Vec<LineVertex>, RenderError> {
    if lines.len() > MAX_LINES {
        return Err(RenderError::TooManyLines);
    }
    Ok(lines
        .iter()
        .flat_map(|line| {
            [line.from, line.to].map(|end| LineVertex {
                position: (end - camera_position).to_array(),
                color: line.color.to_array(),
            })
        })
        .collect())
}

/// Computes the shader values of one mesh. The mesh is placed relative to
/// the camera before projecting, so precision does not degrade far from the
/// world origin.
fn object_constants(item: &DrawItem, camera: &Camera, clip_from_world: Mat4) -> ObjectConstants {
    let mut camera_relative = item.world_from_local;
    camera_relative.w_axis -= camera.position.extend(0.0);
    let world = item.world_from_local;
    ObjectConstants {
        clip_from_local: (clip_from_world * camera_relative).to_cols_array(),
        world_axes: [
            world.x_axis.to_array(),
            world.y_axis.to_array(),
            world.z_axis.to_array(),
        ],
        tint: item.tint.extend(1.0).to_array(),
    }
}

#[cfg(test)]
mod tests {
    use coriolis_core::math::{Vec4, WORLD_FORWARD};

    use super::*;

    const TOLERANCE: f32 = 1e-3;

    #[test]
    fn a_mesh_far_from_the_origin_is_projected_relative_to_the_camera() {
        let far_away = Vec3::new(4000.0, -4000.0, 100.0);
        let item = DrawItem {
            mesh: MeshHandle(0),
            texture: None,
            tint: Vec3::ONE,
            world_from_local: Mat4::from_translation(far_away + WORLD_FORWARD * 10.0),
        };
        let camera = Camera {
            position: far_away,
            forward: WORLD_FORWARD,
            vertical_fov: 1.0,
        };
        let clip_from_world = clip_from_view(camera.vertical_fov, 1.0, NEAR_PLANE)
            * view_from_camera_relative_world(camera.forward);

        let constants = object_constants(&item, &camera, clip_from_world);
        let clip = Mat4::from_cols_array(&constants.clip_from_local) * Vec4::W;
        assert!((clip.x / clip.w).abs() < TOLERANCE);
        assert!((clip.y / clip.w).abs() < TOLERANCE);
        assert!((clip.w - 10.0).abs() < TOLERANCE);
    }

    #[test]
    fn lines_are_placed_relative_to_the_camera() {
        let camera = Vec3::new(4000.0, -4000.0, 100.0);
        let line = Line {
            from: camera + Vec3::X,
            to: camera + Vec3::Z,
            color: Vec3::ONE,
        };
        let vertices = line_vertices(&[line], camera).unwrap();
        assert_eq!(vertices.len(), VERTICES_PER_LINE);
        assert!(Vec3::from_array(vertices[0].position).abs_diff_eq(Vec3::X, TOLERANCE));
        assert!(Vec3::from_array(vertices[1].position).abs_diff_eq(Vec3::Z, TOLERANCE));
    }

    #[test]
    fn more_lines_than_a_frame_can_draw_are_refused() {
        let line = Line {
            from: Vec3::ZERO,
            to: Vec3::X,
            color: Vec3::ONE,
        };
        let lines = vec![line; MAX_LINES + 1];
        assert!(matches!(
            line_vertices(&lines, Vec3::ZERO),
            Err(RenderError::TooManyLines)
        ));
    }

    #[test]
    fn the_sun_direction_reaches_the_shader_normalised() {
        let uniforms = frame_uniforms(&Lighting {
            direction_to_sun: Vec3::new(0.0, 0.0, 5.0),
            sun_radiance: Vec3::ONE,
            ambient_radiance: Vec3::ZERO,
            sky_color: Vec3::ZERO,
        });
        assert!((uniforms.direction_to_sun[2] - 1.0).abs() < TOLERANCE);
    }
}
