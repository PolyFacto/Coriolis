//! Connection to the graphics card: Vulkan instance, surface and device.

use std::borrow::Cow;
use std::ffi::{CStr, c_char, c_void};
use std::mem::ManuallyDrop;
use std::sync::{Arc, Mutex, MutexGuard};

use ash::ext::{debug_utils, memory_budget, mesh_shader};
use ash::khr::{acceleration_structure, deferred_host_operations, ray_query, surface, swapchain};
use ash::vk;
use gpu_allocator::vulkan::{Allocator, AllocatorCreateDesc};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

use crate::error::RenderError;
use crate::gbuffer::{BASE_COLOUR_FORMAT, NORMAL_FORMAT, SCENE_COLOUR_FORMAT, SURFACE_FORMAT};
use crate::interface::{CLUSTERS_PER_RUN, MAX_CLUSTER_TRIANGLES, MAX_CLUSTER_VERTICES};
use crate::probes::{OPEN_SKY_FORMAT, SEEN_FORMAT};
use crate::sky_occlusion::{BLURRED_FORMAT, GUIDE_FORMAT, TRACED_FORMAT, VISIBILITY_FORMAT};
use crate::temporal_aa::VARIANCE_FORMAT;

/// Layer that checks every Vulkan call in development builds.
const VALIDATION_LAYER: &CStr = c"VK_LAYER_KHRONOS_validation";

/// Vulkan version the renderer is written against.
const REQUIRED_API_VERSION: u32 = vk::API_VERSION_1_3;

/// Format of the depth buffer: 32-bit float, for reversed depth.
pub(crate) const DEPTH_FORMAT: vk::Format = vk::Format::D32_SFLOAT;

/// Format of textures that hold colours: 8 bits per channel, sRGB.
pub(crate) const SRGB_TEXTURE_FORMAT: vk::Format = vk::Format::R8G8B8A8_SRGB;

/// Format of textures that hold values other than colours: 8 bits per
/// channel, linear.
pub(crate) const LINEAR_TEXTURE_FORMAT: vk::Format = vk::Format::R8G8B8A8_UNORM;

/// Format of compressed textures that hold colours: BC7, sRGB.
pub(crate) const SRGB_BC7_FORMAT: vk::Format = vk::Format::BC7_SRGB_BLOCK;

/// Format of compressed textures that hold other values: BC7, linear.
pub(crate) const LINEAR_BC7_FORMAT: vk::Format = vk::Format::BC7_UNORM_BLOCK;

/// Format of compressed normal maps: BC5, two linear channels.
pub(crate) const BC5_FORMAT: vk::Format = vk::Format::BC5_UNORM_BLOCK;

/// Format of compressed height maps and masks: BC4, one linear channel.
pub(crate) const BC4_FORMAT: vk::Format = vk::Format::BC4_UNORM_BLOCK;

/// Format of the tables of the sky and of the sky prefiltered by roughness:
/// linear light in half floats, written by the shaders of the sky.
pub(crate) const SKY_FORMAT: vk::Format = vk::Format::R16G16B16A16_SFLOAT;

/// Format of the table of the environment BRDF: two half floats.
pub(crate) const ENVIRONMENT_BRDF_FORMAT: vk::Format = vk::Format::R16G16_SFLOAT;

/// Format of the image a renderer without a window draws into: the one a
/// window is drawn in whenever its surface offers it, so that the picture
/// is the one the window shows.
pub(crate) const IMAGE_FORMAT: vk::Format = vk::Format::B8G8R8A8_SRGB;

/// What the renderer does with each format it draws into or samples
/// whatever the window, and what the graphics card must allow for it.
const REQUIRED_FORMATS: [(vk::Format, vk::FormatFeatureFlags); 20] = [
    // Shaders read the depth buffer to build the pyramid of depths and to
    // light the scene.
    (
        DEPTH_FORMAT,
        vk::FormatFeatureFlags::from_raw(
            vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT.as_raw()
                | vk::FormatFeatureFlags::SAMPLED_IMAGE.as_raw(),
        ),
    ),
    (
        SRGB_TEXTURE_FORMAT,
        vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR,
    ),
    (
        LINEAR_TEXTURE_FORMAT,
        vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR,
    ),
    (
        SRGB_BC7_FORMAT,
        vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR,
    ),
    (
        LINEAR_BC7_FORMAT,
        vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR,
    ),
    (
        BC5_FORMAT,
        vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR,
    ),
    (
        BC4_FORMAT,
        vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR,
    ),
    (
        SKY_FORMAT,
        vk::FormatFeatureFlags::from_raw(
            vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR.as_raw()
                | vk::FormatFeatureFlags::STORAGE_IMAGE.as_raw(),
        ),
    ),
    (
        ENVIRONMENT_BRDF_FORMAT,
        vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR,
    ),
    (BASE_COLOUR_FORMAT, G_BUFFER_FEATURES),
    (NORMAL_FORMAT, G_BUFFER_FEATURES),
    (SURFACE_FORMAT, G_BUFFER_FEATURES),
    (SCENE_COLOUR_FORMAT, SCENE_COLOUR_FEATURES),
    // The passes of sky occlusion write their images and the lighting pass
    // reads the last.
    (GUIDE_FORMAT, SKY_OCCLUSION_FEATURES),
    (TRACED_FORMAT, SKY_OCCLUSION_FEATURES),
    (BLURRED_FORMAT, SKY_OCCLUSION_FEATURES),
    (VISIBILITY_FORMAT, SKY_OCCLUSION_FEATURES),
    // The probes of indirect light write what they see for reflections, and
    // the passes that light surfaces read it filtered.
    (SEEN_FORMAT, FILTERED_STORAGE_FEATURES),
    (OPEN_SKY_FORMAT, FILTERED_STORAGE_FEATURES),
    // The temporal anti-aliasing writes the variance of each pixel and for
    // how many frames it stood still, and the next frame reads them filtered.
    (VARIANCE_FORMAT, FILTERED_STORAGE_FEATURES),
];

/// What an image of sky occlusion is used for: written by a compute pass,
/// read by the next.
const SKY_OCCLUSION_FEATURES: vk::FormatFeatureFlags = vk::FormatFeatureFlags::from_raw(
    vk::FormatFeatureFlags::STORAGE_IMAGE.as_raw() | vk::FormatFeatureFlags::SAMPLED_IMAGE.as_raw(),
);

/// What an image a compute pass writes and others read filtered is used for.
const FILTERED_STORAGE_FEATURES: vk::FormatFeatureFlags = vk::FormatFeatureFlags::from_raw(
    SKY_OCCLUSION_FEATURES.as_raw() | vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR.as_raw(),
);

/// Device extensions hardware ray tracing needs: the acceleration
/// structures of the scene, the queries that trace rays through them from
/// any shader, and the deferred operations the first relies on.
const RAY_TRACING_EXTENSIONS: [&CStr; 3] = [
    acceleration_structure::NAME,
    ray_query::NAME,
    deferred_host_operations::NAME,
];

/// What an image of the G-buffer is used for: drawn into, then read.
const G_BUFFER_FEATURES: vk::FormatFeatureFlags = vk::FormatFeatureFlags::from_raw(
    vk::FormatFeatureFlags::COLOR_ATTACHMENT.as_raw()
        | vk::FormatFeatureFlags::SAMPLED_IMAGE.as_raw(),
);

/// What the scene colour is used for besides: the lighting pass adds to it.
const SCENE_COLOUR_FEATURES: vk::FormatFeatureFlags = vk::FormatFeatureFlags::from_raw(
    G_BUFFER_FEATURES.as_raw() | vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND.as_raw(),
);

/// Priority of the single queue the renderer uses.
const QUEUE_PRIORITY: f32 = 1.0;

/// Size, in bytes, of what a task shader hands to its mesh shaders: the
/// place of an instance and the places of the clusters of a run.
const RUN_PAYLOAD_BYTES: u32 = (1 + CLUSTERS_PER_RUN) * (u32::BITS / u8::BITS);

/// Log target of messages that come from the graphics driver and its
/// validation layer.
const VULKAN_LOG_TARGET: &str = "vulkan";

/// The Vulkan instance and its debug messenger.
struct InstanceGuard {
    instance: ash::Instance,
    debug: Option<(debug_utils::Instance, vk::DebugUtilsMessengerEXT)>,
    /// Keeps the Vulkan library loaded for as long as the instance lives.
    _entry: ash::Entry,
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        // SAFETY: the messenger and the instance were created by this guard,
        // and everything created from the instance is dropped before it.
        unsafe {
            if let Some((loader, messenger)) = self.debug.take() {
                loader.destroy_debug_utils_messenger(messenger, None);
            }
            self.instance.destroy_instance(None);
        }
    }
}

/// The window surface the swapchain presents to.
struct SurfaceGuard {
    loader: surface::Instance,
    handle: vk::SurfaceKHR,
}

impl Drop for SurfaceGuard {
    fn drop(&mut self) {
        // SAFETY: the surface was created by this guard and its swapchains
        // are destroyed before the `Gpu` that owns it.
        unsafe { self.loader.destroy_surface(self.handle, None) };
    }
}

/// A window a renderer draws into, as the renderer keeps it alive.
pub(crate) trait Window: HasDisplayHandle + HasWindowHandle + Send + Sync {}

impl<W: HasDisplayHandle + HasWindowHandle + Send + Sync> Window for W {}

/// A graphics card that can run the renderer.
struct PhysicalDeviceChoice {
    handle: vk::PhysicalDevice,
    queue_family: u32,
    is_discrete: bool,
    /// Highest anisotropic filtering level, when the card supports it.
    max_sampler_anisotropy: Option<f32>,
    /// Most task shaders one draw call may start.
    max_task_groups: u32,
    /// Whether the card says how much of its memory the program may use.
    has_memory_budget: bool,
    /// Whether it presents to a window.
    presents: bool,
    /// What the address of the scratch memory of a build of an acceleration
    /// structure must be a multiple of.
    scratch_alignment: vk::DeviceSize,
    /// How its queue counts time, when it writes timestamps.
    timestamp_clock: Option<TimestampClock>,
}

/// How the queue of a graphics card counts time in the timestamps it
/// writes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TimestampClock {
    /// Nanoseconds a tick of its counter lasts.
    pub(crate) nanoseconds_per_tick: f32,
    /// Number of low bits of a timestamp that count; the counter wraps past
    /// them.
    pub(crate) valid_bits: u32,
}

impl TimestampClock {
    /// How a queue of `family` on a card of `limits` counts time; nothing
    /// when it writes no timestamps.
    fn of(limits: &vk::PhysicalDeviceLimits, family: &vk::QueueFamilyProperties) -> Option<Self> {
        (family.timestamp_valid_bits > 0).then_some(Self {
            nanoseconds_per_tick: limits.timestamp_period,
            valid_bits: family.timestamp_valid_bits,
        })
    }
}

/// What became of looking at one graphics card.
enum Evaluation {
    /// It can run the renderer.
    Suitable(PhysicalDeviceChoice),
    /// It could, had it mesh shaders: this is its name.
    LacksMeshShaders(String),
    /// It could, had it hardware ray tracing: this is its name.
    LacksRayTracing(String),
    /// It cannot.
    Unsuitable,
}

/// The graphics card a renderer draws with, as its driver names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    /// Name of the graphics card.
    pub name: String,
    /// Name and version of its driver.
    pub driver: String,
}

/// Everything needed to talk to the graphics card. Shared by every GPU
/// resource, so the device outlives them all.
pub(crate) struct Gpu {
    pub(crate) info: DeviceInfo,
    allocator: ManuallyDrop<Arc<Mutex<Allocator>>>,
    pub(crate) device: ash::Device,
    pub(crate) swapchain_loader: swapchain::Device,
    pub(crate) mesh_shader_loader: mesh_shader::Device,
    /// The functions that build acceleration structures.
    pub(crate) acceleration_loader: acceleration_structure::Device,
    pub(crate) physical_device: vk::PhysicalDevice,
    pub(crate) queue_family: u32,
    pub(crate) queue: vk::Queue,
    pub(crate) max_sampler_anisotropy: Option<f32>,
    /// Most task shaders one draw call may start.
    pub(crate) max_task_groups: u32,
    /// What the address of the scratch memory of a build of an acceleration
    /// structure must be a multiple of.
    pub(crate) scratch_alignment: vk::DeviceSize,
    /// How the queue counts time, when it writes timestamps.
    pub(crate) timestamp_clock: Option<TimestampClock>,
    has_memory_budget: bool,
    /// The surface of the window, when frames are shown in one.
    surface: Option<SurfaceGuard>,
    /// Destroyed after the device and the surface, which were created from it.
    instance: InstanceGuard,
    /// Keeps the window alive for as long as its surface.
    _window: Option<Arc<dyn Window>>,
}

impl Gpu {
    /// Connects to the best graphics card able to draw to `window`, or
    /// to draw into images of its own when there is none.
    pub(crate) fn new(window: Option<Arc<dyn Window>>) -> Result<Self, RenderError> {
        // SAFETY: loading the Vulkan library runs its initialisation code,
        // which is sound for a conforming Vulkan loader.
        let entry = unsafe { ash::Entry::load()? };
        let (instance, surface) = match &window {
            Some(window) => {
                let display_handle = window.display_handle()?.as_raw();
                let window_handle = window.window_handle()?.as_raw();
                let instance = create_instance(
                    &entry,
                    ash_window::enumerate_required_extensions(display_handle)?,
                )?;
                // SAFETY: both handles come from `window`, which this `Gpu`
                // keeps alive until after the surface is destroyed.
                let surface_handle = unsafe {
                    ash_window::create_surface(
                        &entry,
                        &instance.instance,
                        display_handle,
                        window_handle,
                        None,
                    )?
                };
                let surface = SurfaceGuard {
                    loader: surface::Instance::new(&entry, &instance.instance),
                    handle: surface_handle,
                };
                (instance, Some(surface))
            }
            None => (create_instance(&entry, &[])?, None),
        };

        let choice = pick_physical_device(&instance.instance, surface.as_ref())?;
        let info = describe_device(&instance.instance, choice.handle);
        tracing::info!("rendering on {}, driver {}", info.name, info.driver);
        let device = create_device(&instance.instance, &choice)?;
        let allocator = match Allocator::new(&AllocatorCreateDesc {
            instance: instance.instance.clone(),
            device: device.clone(),
            physical_device: choice.handle,
            debug_settings: gpu_allocator::AllocatorDebugSettings::default(),
            // Acceleration structures are reached through their address.
            buffer_device_address: true,
            allocation_sizes: gpu_allocator::AllocationSizes::default(),
        }) {
            Ok(allocator) => allocator,
            Err(error) => {
                // SAFETY: nothing has been created from the device yet.
                unsafe { device.destroy_device(None) };
                return Err(error.into());
            }
        };
        // SAFETY: the queue family and index were requested at device creation.
        let queue = unsafe { device.get_device_queue(choice.queue_family, 0) };

        Ok(Self {
            info,
            allocator: ManuallyDrop::new(Arc::new(Mutex::new(allocator))),
            swapchain_loader: swapchain::Device::new(&instance.instance, &device),
            mesh_shader_loader: mesh_shader::Device::new(&instance.instance, &device),
            acceleration_loader: acceleration_structure::Device::new(&instance.instance, &device),
            device,
            physical_device: choice.handle,
            queue_family: choice.queue_family,
            queue,
            max_sampler_anisotropy: choice.max_sampler_anisotropy,
            max_task_groups: choice.max_task_groups,
            scratch_alignment: choice.scratch_alignment,
            timestamp_clock: choice.timestamp_clock,
            has_memory_budget: choice.has_memory_budget,
            surface,
            instance,
            _window: window,
        })
    }

    /// The surface of the window, with the functions that query it, when
    /// frames are shown in a window.
    pub(crate) fn surface(&self) -> Option<(&surface::Instance, vk::SurfaceKHR)> {
        self.surface
            .as_ref()
            .map(|surface| (&surface.loader, surface.handle))
    }

    /// What the graphics card can do with images of `format` laid out for
    /// it.
    pub(crate) fn optimal_features(&self, format: vk::Format) -> vk::FormatFeatureFlags {
        // SAFETY: the physical device was enumerated from this instance,
        // which is alive.
        let properties = unsafe {
            self.instance
                .instance
                .get_physical_device_format_properties(self.physical_device, format)
        };
        properties.optimal_tiling_features
    }

    /// The memory allocator, shared with the debug overlay.
    pub(crate) fn shared_allocator(&self) -> Arc<Mutex<Allocator>> {
        Arc::clone(&self.allocator)
    }

    /// Exclusive access to the memory allocator.
    pub(crate) fn allocator(&self) -> Result<MutexGuard<'_, Allocator>, RenderError> {
        self.allocator
            .lock()
            .map_err(|_| RenderError::AllocatorPoisoned)
    }

    /// How much of the graphics card's own memory the program may use, in
    /// bytes: what the card says is left for it when it says so, all of it
    /// otherwise.
    pub(crate) fn memory_budget(&self) -> u64 {
        let mut budget = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
        let mut properties = vk::PhysicalDeviceMemoryProperties2::default();
        if self.has_memory_budget {
            properties = properties.push_next(&mut budget);
        }
        // SAFETY: the physical device comes from this instance, which offers
        // Vulkan 1.3 and so this query; the budget structure is only chained
        // when the device has its extension.
        unsafe {
            self.instance
                .instance
                .get_physical_device_memory_properties2(self.physical_device, &mut properties);
        };
        let memory = properties.memory_properties;
        memory
            .memory_heaps_as_slice()
            .iter()
            .zip(budget.heap_budget)
            .filter(|(heap, _)| heap.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL))
            .map(|(heap, budget)| {
                if self.has_memory_budget {
                    budget
                } else {
                    heap.size
                }
            })
            .sum()
    }

    /// Records commands with `record`, runs them and waits for them to finish.
    pub(crate) fn run_commands(
        &self,
        pool: vk::CommandPool,
        record: impl FnOnce(vk::CommandBuffer),
    ) -> Result<(), RenderError> {
        let allocate_info = vk::CommandBufferAllocateInfo::default()
            .command_pool(pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(1);
        // SAFETY: `pool` belongs to this device and is only used from the
        // thread that owns the renderer.
        let buffers = unsafe { self.device.allocate_command_buffers(&allocate_info)? };
        let result = self.submit_and_wait(&buffers, record);
        // SAFETY: the buffers come from `pool` and are no longer executing,
        // since `submit_and_wait` waits for the queue to go idle.
        unsafe { self.device.free_command_buffers(pool, &buffers) };
        result
    }

    fn submit_and_wait(
        &self,
        buffers: &[vk::CommandBuffer],
        record: impl FnOnce(vk::CommandBuffer),
    ) -> Result<(), RenderError> {
        let Some(&commands) = buffers.first() else {
            return Err(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN));
        };
        let begin_info = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        let submit_info = vk::SubmitInfo::default().command_buffers(buffers);
        // SAFETY: the command buffer was just allocated for this device, is
        // recorded between begin and end, and the queue belongs to the device.
        unsafe {
            self.device.begin_command_buffer(commands, &begin_info)?;
            record(commands);
            self.device.end_command_buffer(commands)?;
            self.device
                .queue_submit(self.queue, &[submit_info], vk::Fence::null())?;
            self.device.queue_wait_idle(self.queue)?;
        }
        Ok(())
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        // SAFETY: the allocator is dropped exactly once, here, and never used
        // again; every resource created from the device holds an `Arc<Gpu>`,
        // so none is left when this runs. The debug overlay, which shares the
        // allocator, is dropped by the renderer before its last `Arc<Gpu>`.
        unsafe {
            ManuallyDrop::drop(&mut self.allocator);
            self.device.destroy_device(None);
        }
    }
}

/// Whether `name` is listed in a fixed-size, NUL-terminated name array.
fn name_matches(candidate: Result<&CStr, std::ffi::FromBytesUntilNulError>, name: &CStr) -> bool {
    candidate.is_ok_and(|candidate| candidate == name)
}

fn create_instance(
    entry: &ash::Entry,
    window_extensions: &[*const c_char],
) -> Result<InstanceGuard, RenderError> {
    let use_validation = cfg!(debug_assertions) && validation_is_available(entry)?;
    if cfg!(debug_assertions) && !use_validation {
        tracing::warn!(
            "Vulkan validation is unavailable: install the Vulkan SDK to have rendering checked"
        );
    }

    let mut extensions = window_extensions.to_vec();
    let mut layers = Vec::new();
    if use_validation {
        extensions.push(debug_utils::NAME.as_ptr());
        layers.push(VALIDATION_LAYER.as_ptr());
    }
    let application_info = vk::ApplicationInfo::default().api_version(REQUIRED_API_VERSION);
    let create_info = vk::InstanceCreateInfo::default()
        .application_info(&application_info)
        .enabled_extension_names(&extensions)
        .enabled_layer_names(&layers);

    // SAFETY: every pointer in `create_info` refers to data that lives until
    // the call returns, and the names are NUL-terminated.
    let instance = unsafe { entry.create_instance(&create_info, None)? };
    let mut guard = InstanceGuard {
        instance,
        debug: None,
        _entry: entry.clone(),
    };

    if use_validation {
        let loader = debug_utils::Instance::new(entry, &guard.instance);
        let messenger_info = vk::DebugUtilsMessengerCreateInfoEXT::default()
            .message_severity(
                vk::DebugUtilsMessageSeverityFlagsEXT::ERROR
                    | vk::DebugUtilsMessageSeverityFlagsEXT::WARNING,
            )
            .message_type(
                vk::DebugUtilsMessageTypeFlagsEXT::GENERAL
                    | vk::DebugUtilsMessageTypeFlagsEXT::VALIDATION
                    | vk::DebugUtilsMessageTypeFlagsEXT::PERFORMANCE,
            )
            .pfn_user_callback(Some(log_vulkan_message));
        // SAFETY: the debug utilities extension was enabled on this instance
        // and the callback stays valid for the life of the program.
        let messenger = unsafe { loader.create_debug_utils_messenger(&messenger_info, None)? };
        guard.debug = Some((loader, messenger));
        tracing::debug!("Vulkan validation is on");
    }
    Ok(guard)
}

/// Whether the validation layer and the extension that reports its messages
/// are both installed.
fn validation_is_available(entry: &ash::Entry) -> Result<bool, RenderError> {
    // SAFETY: enumerating layers and extensions has no precondition.
    let (layers, extensions) = unsafe {
        (
            entry.enumerate_instance_layer_properties()?,
            entry.enumerate_instance_extension_properties(None)?,
        )
    };
    let has_layer = layers
        .iter()
        .any(|layer| name_matches(layer.layer_name_as_c_str(), VALIDATION_LAYER));
    let has_extension = extensions
        .iter()
        .any(|extension| name_matches(extension.extension_name_as_c_str(), debug_utils::NAME));
    Ok(has_layer && has_extension)
}

/// Forwards a message from the driver or the validation layer to the log.
unsafe extern "system" fn log_vulkan_message(
    severity: vk::DebugUtilsMessageSeverityFlagsEXT,
    _message_types: vk::DebugUtilsMessageTypeFlagsEXT,
    callback_data: *const vk::DebugUtilsMessengerCallbackDataEXT<'_>,
    _user_data: *mut c_void,
) -> vk::Bool32 {
    // SAFETY: Vulkan passes either null or a pointer to callback data that is
    // valid for the duration of this call, with a NUL-terminated message.
    let message = unsafe {
        callback_data
            .as_ref()
            .and_then(|data| data.message_as_c_str())
    }
    .map_or(Cow::Borrowed("(no message)"), CStr::to_string_lossy);

    if severity.contains(vk::DebugUtilsMessageSeverityFlagsEXT::ERROR) {
        tracing::error!(target: VULKAN_LOG_TARGET, "{message}");
    } else {
        tracing::warn!(target: VULKAN_LOG_TARGET, "{message}");
    }
    vk::FALSE
}

fn pick_physical_device(
    instance: &ash::Instance,
    surface: Option<&SurfaceGuard>,
) -> Result<PhysicalDeviceChoice, RenderError> {
    // SAFETY: the instance is alive.
    let devices = unsafe { instance.enumerate_physical_devices()? };
    let mut best: Option<PhysicalDeviceChoice> = None;
    let mut evaluations = Vec::new();
    for device in devices {
        match evaluate_physical_device(instance, surface, device)? {
            Evaluation::Suitable(choice) => {
                if best
                    .as_ref()
                    .is_none_or(|best| choice.is_discrete && !best.is_discrete)
                {
                    best = Some(choice);
                }
            }
            refused => evaluations.push(refused),
        }
    }
    best.ok_or_else(|| refusal(evaluations))
}

/// Why no graphics card was chosen, from what became of looking at each:
/// what the first card that came closest lacks, mesh shaders before ray
/// tracing, or that none comes close.
fn refusal(evaluations: Vec<Evaluation>) -> RenderError {
    let mut lacks_mesh_shaders = None;
    let mut lacks_ray_tracing = None;
    for evaluation in evaluations {
        match evaluation {
            Evaluation::LacksMeshShaders(card) => {
                lacks_mesh_shaders.get_or_insert(card);
            }
            Evaluation::LacksRayTracing(card) => {
                lacks_ray_tracing.get_or_insert(card);
            }
            Evaluation::Suitable(_) | Evaluation::Unsuitable => {}
        }
    }
    match (lacks_mesh_shaders, lacks_ray_tracing) {
        (Some(card), _) => RenderError::MeshShadersMissing { card },
        (None, Some(card)) => RenderError::RayTracingMissing { card },
        (None, None) => RenderError::NoSuitableDevice,
    }
}

/// A name the driver gave, or `fallback` when it is not a readable text.
fn driver_text(text: Result<&CStr, std::ffi::FromBytesUntilNulError>, fallback: &str) -> String {
    text.map_or(Cow::Borrowed(fallback), CStr::to_string_lossy)
        .into_owned()
}

/// What a graphics card without a name is called in messages.
const UNNAMED_CARD: &str = "an unnamed graphics card";

/// How the driver names a graphics card and itself.
fn describe_device(instance: &ash::Instance, device: vk::PhysicalDevice) -> DeviceInfo {
    let mut driver = vk::PhysicalDeviceDriverProperties::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut driver);
    // SAFETY: the device was enumerated from this instance, which offers
    // Vulkan 1.3 and so this query, and both structures live until the call
    // returns.
    unsafe { instance.get_physical_device_properties2(device, &mut properties) };
    let name = driver_text(properties.properties.device_name_as_c_str(), UNNAMED_CARD);
    let driver_name = driver_text(driver.driver_name_as_c_str(), "an unnamed driver");
    let driver_version = driver_text(driver.driver_info_as_c_str(), "");
    DeviceInfo {
        name,
        driver: format!("{driver_name} {driver_version}").trim().to_owned(),
    }
}

/// Whether a device has the features of Vulkan 1.0 the renderer cannot do
/// without, besides those of the 64-bit atomics.
fn has_required_core_features(features: &vk::PhysicalDeviceFeatures) -> bool {
    [
        // Textures are compressed in BC5 and BC7 at import.
        features.texture_compression_bc,
        // Glass filters what is behind it colour by colour: its fragment
        // shader gives the light to add and what to multiply the picture by.
        features.dual_src_blend,
        // The shadow maps of point lights are an array of cubes.
        features.image_cube_array,
        // Compute passes write images of one or two channels and of three
        // small floats.
        features.shader_storage_image_extended_formats,
    ]
    .into_iter()
    .all(|feature| feature == vk::TRUE)
}

/// Checks that a graphics card offers everything the renderer relies on:
/// presenting to the window's `surface` when there is one, drawing into
/// an image it can copy from when there is none.
fn evaluate_physical_device(
    instance: &ash::Instance,
    surface: Option<&SurfaceGuard>,
    device: vk::PhysicalDevice,
) -> Result<Evaluation, RenderError> {
    let mut features12 = vk::PhysicalDeviceVulkan12Features::default();
    let mut features13 = vk::PhysicalDeviceVulkan13Features::default();
    let mut features = vk::PhysicalDeviceFeatures2::default()
        .push_next(&mut features12)
        .push_next(&mut features13);
    // SAFETY: `device` was enumerated from this instance, and the queried
    // structures live until the calls return.
    let (properties, extensions, queue_families, image_format, has_formats) = unsafe {
        instance.get_physical_device_features2(device, &mut features);
        (
            instance.get_physical_device_properties(device),
            instance.enumerate_device_extension_properties(device)?,
            instance.get_physical_device_queue_family_properties(device),
            instance.get_physical_device_format_properties(device, IMAGE_FORMAT),
            REQUIRED_FORMATS.iter().all(|(format, needed)| {
                instance
                    .get_physical_device_format_properties(device, *format)
                    .optimal_tiling_features
                    .contains(*needed)
            }),
        )
    };
    let has_anisotropy = features.features.sampler_anisotropy == vk::TRUE;
    let has_core_features = has_required_core_features(&features.features);
    // The fragment shaders keep the nearest surface at the centre of the
    // screen by a 64-bit atomic maximum.
    let has_64_bit_atomics = features.features.shader_int64 == vk::TRUE
        && features.features.fragment_stores_and_atomics == vk::TRUE
        && features12.shader_buffer_int64_atomics == vk::TRUE;
    let has_dynamic_rendering = features13.dynamic_rendering == vk::TRUE;
    let has_texture_arrays = [
        features12.runtime_descriptor_array,
        features12.shader_sampled_image_array_non_uniform_indexing,
        features12.descriptor_binding_partially_bound,
        features12.descriptor_binding_sampled_image_update_after_bind,
    ]
    .into_iter()
    .all(|feature| feature == vk::TRUE);

    let has_swapchain = extensions
        .iter()
        .any(|extension| name_matches(extension.extension_name_as_c_str(), swapchain::NAME));
    // Without a window, frames are drawn into an image that is copied back.
    let has_output = if surface.is_some() {
        has_swapchain
    } else {
        image_format.optimal_tiling_features.contains(
            vk::FormatFeatureFlags::COLOR_ATTACHMENT | vk::FormatFeatureFlags::TRANSFER_SRC,
        )
    };
    if properties.api_version < REQUIRED_API_VERSION
        || !(has_dynamic_rendering
            && has_core_features
            && has_texture_arrays
            && has_64_bit_atomics
            && has_output
            && has_formats)
    {
        return Ok(Evaluation::Unsuitable);
    }
    let has_extension = |name: &CStr| {
        extensions
            .iter()
            .any(|extension| name_matches(extension.extension_name_as_c_str(), name))
    };
    let max_task_groups = has_extension(mesh_shader::NAME)
        .then(|| max_task_groups(instance, device))
        .flatten();
    let card_name = || driver_text(properties.device_name_as_c_str(), UNNAMED_CARD);
    let Some(max_task_groups) = max_task_groups else {
        return Ok(Evaluation::LacksMeshShaders(card_name()));
    };
    let scratch_alignment = (features12.buffer_device_address == vk::TRUE
        && RAY_TRACING_EXTENSIONS.into_iter().all(has_extension))
    .then(|| scratch_alignment(instance, device))
    .flatten();
    let Some(scratch_alignment) = scratch_alignment else {
        return Ok(Evaluation::LacksRayTracing(card_name()));
    };

    for (index, family) in (0u32..).zip(&queue_families) {
        let can_present = match surface {
            // SAFETY: `index` is a valid queue family of `device` and the
            // surface belongs to the same instance.
            Some(surface) => unsafe {
                surface
                    .loader
                    .get_physical_device_surface_support(device, index, surface.handle)?
            },
            None => true,
        };
        if can_present && family.queue_flags.contains(vk::QueueFlags::GRAPHICS) {
            return Ok(Evaluation::Suitable(PhysicalDeviceChoice {
                handle: device,
                queue_family: index,
                is_discrete: properties.device_type == vk::PhysicalDeviceType::DISCRETE_GPU,
                max_sampler_anisotropy: has_anisotropy
                    .then_some(properties.limits.max_sampler_anisotropy),
                max_task_groups,
                has_memory_budget: has_extension(memory_budget::NAME),
                presents: surface.is_some(),
                scratch_alignment,
                timestamp_clock: TimestampClock::of(&properties.limits, family),
            }));
        }
    }
    Ok(Evaluation::Unsuitable)
}

/// What the scratch memory of a build of an acceleration structure must be
/// aligned to on a card that has the extensions of hardware ray tracing;
/// nothing when it does not build acceleration structures or trace rays
/// through them from any shader.
fn scratch_alignment(
    instance: &ash::Instance,
    device: vk::PhysicalDevice,
) -> Option<vk::DeviceSize> {
    let mut acceleration = vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default();
    let mut query = vk::PhysicalDeviceRayQueryFeaturesKHR::default();
    let mut features = vk::PhysicalDeviceFeatures2::default()
        .push_next(&mut acceleration)
        .push_next(&mut query);
    let mut limits = vk::PhysicalDeviceAccelerationStructurePropertiesKHR::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut limits);
    // SAFETY: the device was enumerated from this instance and has both
    // extensions, so their structures may be queried; they live until the
    // calls return.
    unsafe {
        instance.get_physical_device_features2(device, &mut features);
        instance.get_physical_device_properties2(device, &mut properties);
    }
    (acceleration.acceleration_structure == vk::TRUE && query.ray_query == vk::TRUE).then_some(
        vk::DeviceSize::from(limits.min_acceleration_structure_scratch_offset_alignment),
    )
}

/// Most task shaders one draw call may start on a card that has the mesh
/// shader extension; nothing when its mesh shaders cannot draw the
/// renderer's clusters.
fn max_task_groups(instance: &ash::Instance, device: vk::PhysicalDevice) -> Option<u32> {
    let mut mesh_features = vk::PhysicalDeviceMeshShaderFeaturesEXT::default();
    let mut features = vk::PhysicalDeviceFeatures2::default().push_next(&mut mesh_features);
    let mut limits = vk::PhysicalDeviceMeshShaderPropertiesEXT::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut limits);
    // SAFETY: the device was enumerated from this instance and has the mesh
    // shader extension, so both of its structures may be queried; they live
    // until the calls return.
    unsafe {
        instance.get_physical_device_features2(device, &mut features);
        instance.get_physical_device_properties2(device, &mut properties);
    }
    let has_stages = mesh_features.task_shader == vk::TRUE && mesh_features.mesh_shader == vk::TRUE;
    let [max_groups_in_a_row, ..] = limits.max_task_work_group_count;
    let [max_mesh_groups_in_a_row, ..] = limits.max_mesh_work_group_count;
    let fits = limits.max_mesh_output_vertices >= MAX_CLUSTER_VERTICES
        && limits.max_mesh_output_primitives >= MAX_CLUSTER_TRIANGLES
        && limits.max_mesh_work_group_invocations >= MAX_CLUSTER_VERTICES
        && limits.max_task_payload_size >= RUN_PAYLOAD_BYTES
        && max_mesh_groups_in_a_row >= CLUSTERS_PER_RUN
        && limits.max_mesh_work_group_total_count >= CLUSTERS_PER_RUN;
    let max_groups = max_groups_in_a_row.min(limits.max_task_work_group_total_count);
    (has_stages && fits && max_groups > 0).then_some(max_groups)
}

fn create_device(
    instance: &ash::Instance,
    choice: &PhysicalDeviceChoice,
) -> Result<ash::Device, RenderError> {
    let queue_priorities = [QUEUE_PRIORITY];
    let queue_infos = [vk::DeviceQueueCreateInfo::default()
        .queue_family_index(choice.queue_family)
        .queue_priorities(&queue_priorities)];
    let mut extensions = vec![mesh_shader::NAME.as_ptr()];
    extensions.extend(RAY_TRACING_EXTENSIONS.map(CStr::as_ptr));
    if choice.presents {
        extensions.push(swapchain::NAME.as_ptr());
    }
    if choice.has_memory_budget {
        extensions.push(memory_budget::NAME.as_ptr());
    }
    let features = vk::PhysicalDeviceFeatures::default()
        .sampler_anisotropy(choice.max_sampler_anisotropy.is_some())
        .texture_compression_bc(true)
        .shader_int64(true)
        .fragment_stores_and_atomics(true)
        .dual_src_blend(true)
        .image_cube_array(true)
        .shader_storage_image_extended_formats(true);
    let mut features12 = vk::PhysicalDeviceVulkan12Features::default()
        .shader_buffer_int64_atomics(true)
        .runtime_descriptor_array(true)
        .shader_sampled_image_array_non_uniform_indexing(true)
        .descriptor_binding_partially_bound(true)
        .descriptor_binding_sampled_image_update_after_bind(true)
        .buffer_device_address(true);
    let mut features13 = vk::PhysicalDeviceVulkan13Features::default().dynamic_rendering(true);
    let mut mesh_features = vk::PhysicalDeviceMeshShaderFeaturesEXT::default()
        .task_shader(true)
        .mesh_shader(true);
    let mut acceleration_features =
        vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default().acceleration_structure(true);
    let mut ray_query_features = vk::PhysicalDeviceRayQueryFeaturesKHR::default().ray_query(true);
    let create_info = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_infos)
        .enabled_extension_names(&extensions)
        .enabled_features(&features)
        .push_next(&mut features12)
        .push_next(&mut features13)
        .push_next(&mut mesh_features)
        .push_next(&mut acceleration_features)
        .push_next(&mut ray_query_features);
    // SAFETY: the physical device comes from this instance, was checked to
    // support every requested feature, and `create_info` only points to data
    // that lives until the call returns.
    Ok(unsafe { instance.create_device(choice.handle, &create_info, None)? })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_without_ray_tracing_is_refused_by_name_with_what_it_lacks() {
        let refused = refusal(vec![
            Evaluation::Unsuitable,
            Evaluation::LacksRayTracing("GeForce GTX 1080".to_owned()),
            Evaluation::LacksRayTracing("Another card".to_owned()),
        ]);
        let message = refused.to_string();
        assert!(
            matches!(refused, RenderError::RayTracingMissing { ref card } if card == "GeForce GTX 1080")
        );
        for named in [
            "GeForce GTX 1080",
            "VK_KHR_acceleration_structure",
            "VK_KHR_ray_query",
            "GeForce RTX 2000",
        ] {
            assert!(message.contains(named), "{message} names {named}");
        }
    }

    #[test]
    fn a_card_without_mesh_shaders_is_named_first_and_no_card_at_all_said_so() {
        let refused = refusal(vec![
            Evaluation::LacksRayTracing("GeForce GTX 1080".to_owned()),
            Evaluation::LacksMeshShaders("Radeon RX 5700".to_owned()),
        ]);
        assert!(
            matches!(refused, RenderError::MeshShadersMissing { ref card } if card == "Radeon RX 5700")
        );
        assert!(matches!(
            refusal(vec![Evaluation::Unsuitable]),
            RenderError::NoSuitableDevice
        ));
        assert!(matches!(refusal(Vec::new()), RenderError::NoSuitableDevice));
    }

    #[test]
    fn the_renderer_asks_for_every_extension_of_ray_tracing() {
        let names: Vec<&CStr> = RAY_TRACING_EXTENSIONS.to_vec();
        assert!(names.contains(&c"VK_KHR_acceleration_structure"));
        assert!(names.contains(&c"VK_KHR_ray_query"));
        assert!(names.contains(&c"VK_KHR_deferred_host_operations"));
    }
}
