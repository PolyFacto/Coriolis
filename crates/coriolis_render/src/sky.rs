//! The sky in graphics memory and the compute passes that fill it, as
//! `shaders/sky.slang` describes them: the tables of the atmosphere, the
//! sky seen from the camera, the haze between the camera and what it sees,
//! and the sky the scene is lit by and reflects, as a cube prefiltered by
//! roughness and as spherical harmonics. Every image stays in the general
//! layout: the passes write it and the passes that light the picture read
//! it in the same frame.

use std::sync::Arc;

use ash::vk;
use coriolis_core::math::Vec3;
use gpu_allocator::MemoryLocation;

use crate::atmosphere::{
    AERIAL_PERSPECTIVE_DISTANCE_KM, AtmosphereLight, BOTTOM_RADIUS_KM, GROUND_ALBEDO,
    METRES_PER_KM, MIE_ABSORPTION, MIE_ANISOTROPY, MIE_SCALE_HEIGHT_KM, MIE_SCATTERING,
    MIN_CAMERA_ALTITUDE_KM, NIGHT_SKY_RADIANCE, OZONE_ABSORPTION, OZONE_HALF_WIDTH_KM,
    OZONE_PEAK_ALTITUDE_KM, RAYLEIGH_SCALE_HEIGHT_KM, RAYLEIGH_SCATTERING, SUN_ANGULAR_RADIUS,
    SkyLights, TOP_RADIUS_KM, transmitted_illuminance,
};
use crate::buffer::Buffer;
use crate::error::RenderError;
use crate::gpu::{Gpu, SKY_FORMAT};
use crate::interface::{
    AERIAL_PERSPECTIVE_SIZE, MULTIPLE_SCATTERING_SIZE, SKY_FACE_SIZE, SKY_GROUP_SIDE,
    SKY_IRRADIANCE_COEFFICIENTS, SKY_LEVEL_COUNT, SKY_PASS_AERIAL_PERSPECTIVE_TARGET_BINDING,
    SKY_PASS_CUBE_BINDING, SKY_PASS_CUBE_TARGETS_BINDING, SKY_PASS_FRAME_BINDING,
    SKY_PASS_IRRADIANCE_TARGET_BINDING, SKY_PASS_MULTIPLE_SCATTERING_BINDING,
    SKY_PASS_MULTIPLE_SCATTERING_TARGET_BINDING, SKY_PASS_SKY_VIEW_BINDING,
    SKY_PASS_SKY_VIEW_TARGET_BINDING, SKY_PASS_TRANSMITTANCE_BINDING,
    SKY_PASS_TRANSMITTANCE_TARGET_BINDING, SKY_VIEW_HEIGHT, SKY_VIEW_WIDTH, SkyPassConstants,
    TRANSMITTANCE_HEIGHT, TRANSMITTANCE_WIDTH,
};
use crate::pipeline::{create_compute_pipeline, size_as_u32};
use crate::shading::harmonic_weights;
use crate::texture::{
    GpuImage, ImageDescription, ImageKind, LayoutChange, change_layout, subresource_range,
};

/// Compiled stages of `shaders/sky.slang`, in the order they run.
const TRANSMITTANCE_SHADER: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/sky_transmittance.comp.spv"));
const MULTIPLE_SCATTERING_SHADER: &[u8] = include_bytes!(concat!(
    env!("OUT_DIR"),
    "/sky_multiple_scattering.comp.spv"
));
const SKY_VIEW_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/sky_view.comp.spv"));
const AERIAL_PERSPECTIVE_SHADER: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/sky_aerial_perspective.comp.spv"));
const CUBE_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/sky_cube.comp.spv"));
const PREFILTER_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/sky_prefilter.comp.spv"));
const IRRADIANCE_SHADER: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/sky_irradiance.comp.spv"));

/// Layout every image of the sky stays in.
pub(crate) const SKY_LAYOUT: vk::ImageLayout = vk::ImageLayout::GENERAL;

/// Number of faces of a cube image.
const CUBE_FACES: u32 = 6;

/// Images just created, about to be written for the first time.
const SKY_CREATED: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::UNDEFINED,
    new_layout: SKY_LAYOUT,
    source_access: vk::AccessFlags::empty(),
    destination_access: vk::AccessFlags::SHADER_WRITE,
    source_stage: vk::PipelineStageFlags::TOP_OF_PIPE,
    destination_stage: vk::PipelineStageFlags::COMPUTE_SHADER,
};

/// Stages that read the sky: its own passes and the passes that light the
/// picture.
const SKY_READERS: vk::PipelineStageFlags = vk::PipelineStageFlags::from_raw(
    vk::PipelineStageFlags::COMPUTE_SHADER.as_raw()
        | vk::PipelineStageFlags::FRAGMENT_SHADER.as_raw(),
);

/// What the shaders read of the atmosphere and its lights in the values of
/// a frame, as `FrameUniforms` describes each.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SkyUniforms {
    pub(crate) direction_to_sun: [f32; 4],
    pub(crate) sun_illuminance: [f32; 4],
    pub(crate) direction_to_moon: [f32; 4],
    pub(crate) moon_illuminance: [f32; 4],
    pub(crate) planet: [f32; 4],
    pub(crate) rayleigh: [f32; 4],
    pub(crate) mie: [f32; 4],
    pub(crate) ozone: [f32; 4],
    pub(crate) layers: [f32; 4],
    pub(crate) night_sky: [f32; 4],
}

impl SkyUniforms {
    /// The values of the atmosphere under `lights`, seen from a camera at
    /// `camera_position` in the world, whose height is its altitude above
    /// the ground of the model.
    pub(crate) fn new(lights: &SkyLights, camera_position: Vec3) -> Self {
        let altitude = (camera_position.z / METRES_PER_KM).max(MIN_CAMERA_ALTITUDE_KM);
        let direction = |light: &AtmosphereLight| {
            light
                .unit_direction()
                .extend(light.illuminance_lux)
                .to_array()
        };
        let at_camera = |light: &AtmosphereLight| {
            transmitted_illuminance(light, altitude)
                .extend(0.0)
                .to_array()
        };
        Self {
            direction_to_sun: direction(&lights.sun),
            sun_illuminance: at_camera(&lights.sun),
            direction_to_moon: direction(&lights.moon),
            moon_illuminance: at_camera(&lights.moon),
            planet: [BOTTOM_RADIUS_KM, TOP_RADIUS_KM, altitude, GROUND_ALBEDO],
            rayleigh: RAYLEIGH_SCATTERING
                .extend(RAYLEIGH_SCALE_HEIGHT_KM)
                .to_array(),
            mie: [
                MIE_SCATTERING,
                MIE_ABSORPTION,
                MIE_SCALE_HEIGHT_KM,
                MIE_ANISOTROPY,
            ],
            ozone: OZONE_ABSORPTION.extend(OZONE_PEAK_ALTITUDE_KM).to_array(),
            layers: [
                OZONE_HALF_WIDTH_KM,
                SUN_ANGULAR_RADIUS.cos(),
                AERIAL_PERSPECTIVE_DISTANCE_KM,
                0.0,
            ],
            night_sky: NIGHT_SKY_RADIANCE.extend(0.0).to_array(),
        }
    }
}

/// The pipelines of the passes of the sky.
#[derive(Default)]
struct SkyPipelines {
    transmittance: vk::Pipeline,
    multiple_scattering: vk::Pipeline,
    sky_view: vk::Pipeline,
    aerial_perspective: vk::Pipeline,
    cube: vk::Pipeline,
    prefilter: vk::Pipeline,
    irradiance: vk::Pipeline,
}

impl SkyPipelines {
    fn all(&self) -> [vk::Pipeline; 7] {
        [
            self.transmittance,
            self.multiple_scattering,
            self.sky_view,
            self.aerial_perspective,
            self.cube,
            self.prefilter,
            self.irradiance,
        ]
    }
}

/// The views the passes that light the picture read of the sky.
#[derive(Clone, Copy)]
pub(crate) struct SkyViews {
    /// The sky prefiltered by roughness, a cube image.
    pub(crate) cube: vk::ImageView,
    /// The sky seen from the camera.
    pub(crate) sky_view: vk::ImageView,
    /// The haze between the camera and what it sees.
    pub(crate) aerial_perspective: vk::ImageView,
    /// The spherical harmonics of the sky.
    pub(crate) irradiance: vk::Buffer,
    /// What crosses the air from any height in any direction.
    pub(crate) transmittance: vk::ImageView,
}

/// The sky and what fills it.
pub(crate) struct Sky {
    gpu: Arc<Gpu>,
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    pipelines: SkyPipelines,
    sampler: vk::Sampler,
    descriptor_pool: vk::DescriptorPool,
    /// One set per frame in flight, each naming the values of its frame.
    sets: Vec<vk::DescriptorSet>,
    /// One view of each level of the cube, as six layers, to write it.
    cube_level_views: Vec<vk::ImageView>,
    transmittance: GpuImage,
    multiple_scattering: GpuImage,
    view_table: GpuImage,
    aerial_perspective: GpuImage,
    cube: GpuImage,
    irradiance: Buffer,
    /// Whether the tables that depend on the atmosphere alone were filled.
    tables_are_filled: bool,
}

impl Sky {
    /// Creates the sky, with nothing in it yet, for frames whose values are
    /// in `frame_uniforms`, one buffer per frame in flight. Blocks until its
    /// images can be written.
    pub(crate) fn new(
        gpu: &Arc<Gpu>,
        upload_pool: vk::CommandPool,
        frame_uniforms: &[vk::Buffer],
    ) -> Result<Self, RenderError> {
        let image = |name, width, height, kind, mip_levels| {
            GpuImage::new(
                gpu,
                &ImageDescription {
                    name,
                    format: SKY_FORMAT,
                    extent: vk::Extent2D { width, height },
                    mip_levels,
                    usage: vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::SAMPLED,
                    aspect: vk::ImageAspectFlags::COLOR,
                    kind,
                },
            )
        };
        let mut sky = Self {
            gpu: Arc::clone(gpu),
            set_layout: vk::DescriptorSetLayout::null(),
            layout: vk::PipelineLayout::null(),
            pipelines: SkyPipelines::default(),
            sampler: vk::Sampler::null(),
            descriptor_pool: vk::DescriptorPool::null(),
            sets: Vec::new(),
            cube_level_views: Vec::new(),
            transmittance: image(
                "transmittance",
                TRANSMITTANCE_WIDTH,
                TRANSMITTANCE_HEIGHT,
                ImageKind::Flat,
                1,
            )?,
            multiple_scattering: image(
                "multiple scattering",
                MULTIPLE_SCATTERING_SIZE,
                MULTIPLE_SCATTERING_SIZE,
                ImageKind::Flat,
                1,
            )?,
            view_table: image(
                "sky view",
                SKY_VIEW_WIDTH,
                SKY_VIEW_HEIGHT,
                ImageKind::Flat,
                1,
            )?,
            aerial_perspective: image(
                "aerial perspective",
                AERIAL_PERSPECTIVE_SIZE,
                AERIAL_PERSPECTIVE_SIZE,
                ImageKind::Volume(AERIAL_PERSPECTIVE_SIZE),
                1,
            )?,
            cube: image(
                "prefiltered sky",
                SKY_FACE_SIZE,
                SKY_FACE_SIZE,
                ImageKind::Cube,
                SKY_LEVEL_COUNT,
            )?,
            irradiance: Buffer::new(
                gpu,
                "sky irradiance",
                SKY_IRRADIANCE_COEFFICIENTS as usize * size_of::<[f32; 4]>(),
                vk::BufferUsageFlags::STORAGE_BUFFER,
                MemoryLocation::GpuOnly,
            )?,
            tables_are_filled: false,
        };
        sky.create_cube_level_views()?;
        sky.create_pipelines()?;
        sky.create_sets(frame_uniforms)?;
        gpu.run_commands(upload_pool, |commands| {
            for (image, level_count) in [
                (&sky.transmittance, 1),
                (&sky.multiple_scattering, 1),
                (&sky.view_table, 1),
                (&sky.aerial_perspective, 1),
                (&sky.cube, SKY_LEVEL_COUNT),
            ] {
                change_layout(
                    &gpu.device,
                    commands,
                    image.handle(),
                    subresource_range(vk::ImageAspectFlags::COLOR, 0, level_count),
                    SKY_CREATED,
                );
            }
        })?;
        Ok(sky)
    }

    fn create_cube_level_views(&mut self) -> Result<(), RenderError> {
        for level in 0..SKY_LEVEL_COUNT {
            let range = vk::ImageSubresourceRange {
                layer_count: CUBE_FACES,
                ..subresource_range(vk::ImageAspectFlags::COLOR, level, 1)
            };
            let view_info = vk::ImageViewCreateInfo::default()
                .image(self.cube.handle())
                .view_type(vk::ImageViewType::TYPE_2D_ARRAY)
                .format(SKY_FORMAT)
                .subresource_range(range);
            // SAFETY: the image belongs to this device and holds that level
            // and its six faces. The view is stored as soon as it exists, so
            // a later failure still destroys it on drop.
            let view = unsafe { self.gpu.device.create_image_view(&view_info, None)? };
            self.cube_level_views.push(view);
        }
        Ok(())
    }

    fn create_pipelines(&mut self) -> Result<(), RenderError> {
        let binding = |place: u32, descriptor_type: vk::DescriptorType, count: u32| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(place)
                .descriptor_type(descriptor_type)
                .descriptor_count(count)
                .stage_flags(vk::ShaderStageFlags::COMPUTE)
        };
        let sampled = vk::DescriptorType::COMBINED_IMAGE_SAMPLER;
        let storage = vk::DescriptorType::STORAGE_IMAGE;
        let bindings = [
            binding(
                SKY_PASS_FRAME_BINDING,
                vk::DescriptorType::UNIFORM_BUFFER,
                1,
            ),
            binding(SKY_PASS_TRANSMITTANCE_BINDING, sampled, 1),
            binding(SKY_PASS_MULTIPLE_SCATTERING_BINDING, sampled, 1),
            binding(SKY_PASS_SKY_VIEW_BINDING, sampled, 1),
            binding(SKY_PASS_CUBE_BINDING, sampled, 1),
            binding(SKY_PASS_TRANSMITTANCE_TARGET_BINDING, storage, 1),
            binding(SKY_PASS_MULTIPLE_SCATTERING_TARGET_BINDING, storage, 1),
            binding(SKY_PASS_SKY_VIEW_TARGET_BINDING, storage, 1),
            binding(SKY_PASS_AERIAL_PERSPECTIVE_TARGET_BINDING, storage, 1),
            binding(SKY_PASS_CUBE_TARGETS_BINDING, storage, SKY_LEVEL_COUNT),
            binding(
                SKY_PASS_IRRADIANCE_TARGET_BINDING,
                vk::DescriptorType::STORAGE_BUFFER,
                1,
            ),
        ];
        let set_layout_info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
        let push_constants = [vk::PushConstantRange::default()
            .stage_flags(vk::ShaderStageFlags::COMPUTE)
            .size(size_as_u32::<SkyPassConstants>()?)];
        let sampler_info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .mipmap_mode(vk::SamplerMipmapMode::LINEAR)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .max_lod(vk::LOD_CLAMP_NONE);
        let device = &self.gpu.device;
        // SAFETY: the device is alive and every structure given to it lives
        // until the call it is given to returns. Each object is stored as
        // soon as it exists, so a later failure still destroys it on drop.
        unsafe {
            self.set_layout = device.create_descriptor_set_layout(&set_layout_info, None)?;
            let set_layouts = [self.set_layout];
            let layout_info = vk::PipelineLayoutCreateInfo::default()
                .set_layouts(&set_layouts)
                .push_constant_ranges(&push_constants);
            self.layout = device.create_pipeline_layout(&layout_info, None)?;
            self.sampler = device.create_sampler(&sampler_info, None)?;
        }
        let gpu = &self.gpu;
        let pipelines = &mut self.pipelines;
        for (slot, spirv) in [
            (&mut pipelines.transmittance, TRANSMITTANCE_SHADER),
            (
                &mut pipelines.multiple_scattering,
                MULTIPLE_SCATTERING_SHADER,
            ),
            (&mut pipelines.sky_view, SKY_VIEW_SHADER),
            (&mut pipelines.aerial_perspective, AERIAL_PERSPECTIVE_SHADER),
            (&mut pipelines.cube, CUBE_SHADER),
            (&mut pipelines.prefilter, PREFILTER_SHADER),
            (&mut pipelines.irradiance, IRRADIANCE_SHADER),
        ] {
            *slot = create_compute_pipeline(gpu, self.layout, spirv)?;
        }
        Ok(())
    }

    /// Creates one descriptor set per buffer of frame values and points it
    /// to that buffer and to every image of the sky.
    fn create_sets(&mut self, frame_uniforms: &[vk::Buffer]) -> Result<(), RenderError> {
        let set_count =
            u32::try_from(frame_uniforms.len()).map_err(|_| RenderError::ResourceTooLarge)?;
        let pool_sizes = [
            (vk::DescriptorType::UNIFORM_BUFFER, 1),
            (vk::DescriptorType::COMBINED_IMAGE_SAMPLER, 4),
            (vk::DescriptorType::STORAGE_IMAGE, 4 + SKY_LEVEL_COUNT),
            (vk::DescriptorType::STORAGE_BUFFER, 1),
        ]
        .map(|(ty, per_set)| {
            vk::DescriptorPoolSize::default()
                .ty(ty)
                .descriptor_count(per_set * set_count)
        });
        let pool_info = vk::DescriptorPoolCreateInfo::default()
            .max_sets(set_count)
            .pool_sizes(&pool_sizes);
        let layouts = vec![self.set_layout; frame_uniforms.len()];
        let device = &self.gpu.device;
        // SAFETY: the device is alive, the pool has room for one set per
        // buffer, and the pool is stored as soon as it exists, so a later
        // failure still destroys it on drop.
        unsafe {
            self.descriptor_pool = device.create_descriptor_pool(&pool_info, None)?;
            let allocate_info = vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(self.descriptor_pool)
                .set_layouts(&layouts);
            self.sets = device.allocate_descriptor_sets(&allocate_info)?;
        }
        for (set, uniforms) in self.sets.iter().zip(frame_uniforms) {
            self.write_set(*set, *uniforms);
        }
        Ok(())
    }

    fn write_set(&self, set: vk::DescriptorSet, uniforms: vk::Buffer) {
        let whole = |buffer| {
            [vk::DescriptorBufferInfo::default()
                .buffer(buffer)
                .range(vk::WHOLE_SIZE)]
        };
        let uniform_info = whole(uniforms);
        let irradiance_info = whole(self.irradiance.handle());
        let sampled = |view| {
            [vk::DescriptorImageInfo::default()
                .sampler(self.sampler)
                .image_view(view)
                .image_layout(SKY_LAYOUT)]
        };
        let target = |view| {
            vk::DescriptorImageInfo::default()
                .image_view(view)
                .image_layout(SKY_LAYOUT)
        };
        let sampled_infos = [
            (
                SKY_PASS_TRANSMITTANCE_BINDING,
                sampled(self.transmittance.view()),
            ),
            (
                SKY_PASS_MULTIPLE_SCATTERING_BINDING,
                sampled(self.multiple_scattering.view()),
            ),
            (SKY_PASS_SKY_VIEW_BINDING, sampled(self.view_table.view())),
            (SKY_PASS_CUBE_BINDING, sampled(self.cube.view())),
        ];
        let target_infos = [
            (
                SKY_PASS_TRANSMITTANCE_TARGET_BINDING,
                [target(self.transmittance.view())],
            ),
            (
                SKY_PASS_MULTIPLE_SCATTERING_TARGET_BINDING,
                [target(self.multiple_scattering.view())],
            ),
            (
                SKY_PASS_SKY_VIEW_TARGET_BINDING,
                [target(self.view_table.view())],
            ),
            (
                SKY_PASS_AERIAL_PERSPECTIVE_TARGET_BINDING,
                [target(self.aerial_perspective.view())],
            ),
        ];
        let level_infos: Vec<_> = self
            .cube_level_views
            .iter()
            .map(|view| target(*view))
            .collect();
        let mut writes = vec![
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(SKY_PASS_FRAME_BINDING)
                .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                .buffer_info(&uniform_info),
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(SKY_PASS_IRRADIANCE_TARGET_BINDING)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .buffer_info(&irradiance_info),
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(SKY_PASS_CUBE_TARGETS_BINDING)
                .descriptor_type(vk::DescriptorType::STORAGE_IMAGE)
                .image_info(&level_infos),
        ];
        writes.extend(sampled_infos.iter().map(|(place, info)| {
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(*place)
                .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                .image_info(info)
        }));
        writes.extend(target_infos.iter().map(|(place, info)| {
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(*place)
                .descriptor_type(vk::DescriptorType::STORAGE_IMAGE)
                .image_info(info)
        }));
        // SAFETY: the set, the buffers, the views and the sampler belong to
        // this device, the bindings have these types in the layout of the
        // set, and no command uses the set yet.
        unsafe { self.gpu.device.update_descriptor_sets(&writes, &[]) };
    }

    /// What the passes that light the picture read of the sky.
    pub(crate) fn views(&self) -> SkyViews {
        SkyViews {
            cube: self.cube.view(),
            sky_view: self.view_table.view(),
            aerial_perspective: self.aerial_perspective.view(),
            irradiance: self.irradiance.handle(),
            transmittance: self.transmittance.view(),
        }
    }

    /// The level of the prefiltered sky a roughness of 1 reads.
    pub(crate) fn top_level() -> f32 {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a handful of levels, which a float holds exactly"
        )]
        let top = (SKY_LEVEL_COUNT - 1) as f32;
        top
    }

    /// Records the passes that fill the sky for the frame whose values are
    /// in the buffer of `frame_slot`, outside a rendering scope, before
    /// anything that reads the sky; the first time, also the tables that
    /// depend on the atmosphere alone.
    pub(crate) fn record(
        &mut self,
        commands: vk::CommandBuffer,
        frame_slot: usize,
    ) -> Result<(), RenderError> {
        let set = *self
            .sets
            .get(frame_slot)
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
        let groups = |side: u32| side.div_ceil(SKY_GROUP_SIDE);
        // What the previous frame read is written again.
        self.barrier(commands, SKY_READERS, vk::AccessFlags::SHADER_READ);
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope, and the set belongs to the layout of the pipelines.
        unsafe {
            self.gpu.device.cmd_bind_descriptor_sets(
                commands,
                vk::PipelineBindPoint::COMPUTE,
                self.layout,
                0,
                &[set],
                &[],
            );
        }
        self.push_constants(commands, 0, SKY_FACE_SIZE);
        if !self.tables_are_filled {
            self.dispatch(
                commands,
                self.pipelines.transmittance,
                [groups(TRANSMITTANCE_WIDTH), groups(TRANSMITTANCE_HEIGHT), 1],
            );
            self.after_writing(commands);
            self.dispatch(
                commands,
                self.pipelines.multiple_scattering,
                [
                    groups(MULTIPLE_SCATTERING_SIZE),
                    groups(MULTIPLE_SCATTERING_SIZE),
                    1,
                ],
            );
            self.after_writing(commands);
            self.tables_are_filled = true;
        }
        self.dispatch(
            commands,
            self.pipelines.sky_view,
            [groups(SKY_VIEW_WIDTH), groups(SKY_VIEW_HEIGHT), 1],
        );
        self.dispatch(
            commands,
            self.pipelines.aerial_perspective,
            [
                groups(AERIAL_PERSPECTIVE_SIZE),
                groups(AERIAL_PERSPECTIVE_SIZE),
                1,
            ],
        );
        self.after_writing(commands);
        self.dispatch(
            commands,
            self.pipelines.cube,
            [groups(SKY_FACE_SIZE), groups(SKY_FACE_SIZE), CUBE_FACES],
        );
        self.after_writing(commands);
        for level in 1..SKY_LEVEL_COUNT {
            let size = (SKY_FACE_SIZE >> level).max(1);
            self.push_constants(commands, level, size);
            self.dispatch(
                commands,
                self.pipelines.prefilter,
                [groups(size), groups(size), CUBE_FACES],
            );
        }
        self.dispatch(commands, self.pipelines.irradiance, [1, 1, 1]);
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope.
        unsafe {
            self.gpu.device.cmd_pipeline_barrier(
                commands,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::PipelineStageFlags::FRAGMENT_SHADER,
                vk::DependencyFlags::empty(),
                &[vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                    .dst_access_mask(vk::AccessFlags::SHADER_READ)],
                &[],
                &[],
            );
        }
        Ok(())
    }

    /// Records that the passes of the sky wait for `stages` to be done
    /// with what they did, `access`, before writing.
    fn barrier(
        &self,
        commands: vk::CommandBuffer,
        stages: vk::PipelineStageFlags,
        access: vk::AccessFlags,
    ) {
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope.
        unsafe {
            self.gpu.device.cmd_pipeline_barrier(
                commands,
                stages,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::DependencyFlags::empty(),
                &[vk::MemoryBarrier::default()
                    .src_access_mask(access)
                    .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE)],
                &[],
                &[],
            );
        }
    }

    /// Records that what a pass of the sky wrote is read by the next.
    fn after_writing(&self, commands: vk::CommandBuffer) {
        self.barrier(
            commands,
            vk::PipelineStageFlags::COMPUTE_SHADER,
            vk::AccessFlags::SHADER_WRITE,
        );
    }

    fn push_constants(&self, commands: vk::CommandBuffer, level: u32, level_size: u32) {
        let mut harmonic_weights_rows = [[0.0; 4]; 3];
        for (place, weight) in harmonic_weights().into_iter().enumerate() {
            harmonic_weights_rows[place / 4][place % 4] = weight;
        }
        let constants = SkyPassConstants {
            harmonic_weights: harmonic_weights_rows,
            level,
            level_size,
            padding_0: 0,
            padding_1: 0,
        };
        // SAFETY: the values match the push constants of the layout.
        unsafe {
            self.gpu.device.cmd_push_constants(
                commands,
                self.layout,
                vk::ShaderStageFlags::COMPUTE,
                0,
                bytemuck::bytes_of(&constants),
            );
        }
    }

    fn dispatch(&self, commands: vk::CommandBuffer, pipeline: vk::Pipeline, groups: [u32; 3]) {
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope with the set of the pipelines' layout bound, and the
        // pipeline belongs to this device.
        unsafe {
            let device = &self.gpu.device;
            device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::COMPUTE, pipeline);
            device.cmd_dispatch(commands, groups[0], groups[1], groups[2]);
        }
    }
}

impl Drop for Sky {
    fn drop(&mut self) {
        let device = &self.gpu.device;
        // SAFETY: every object belongs to this device, destroying null
        // handles is allowed, destroying the pool frees its sets, and the
        // renderer waits for the device to be idle before dropping
        // resources. The images and the buffer drop themselves afterwards.
        unsafe {
            for pipeline in self.pipelines.all() {
                device.destroy_pipeline(pipeline, None);
            }
            device.destroy_pipeline_layout(self.layout, None);
            device.destroy_descriptor_set_layout(self.set_layout, None);
            device.destroy_descriptor_pool(self.descriptor_pool, None);
            device.destroy_sampler(self.sampler, None);
            for view in &self.cube_level_views {
                device.destroy_image_view(*view, None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    #[expect(clippy::float_cmp, reason = "the values are copied unchanged")]
    fn the_shaders_get_the_lights_through_the_air_and_the_altitude_of_the_camera() {
        let lights = SkyLights {
            sun: AtmosphereLight {
                direction: Vec3::new(0.0, 3.0, 4.0),
                illuminance_lux: 120_000.0,
            },
            moon: AtmosphereLight {
                direction: Vec3::new(0.0, 0.0, -1.0),
                illuminance_lux: 0.26,
            },
        };
        let uniforms = SkyUniforms::new(&lights, Vec3::new(10.0, 20.0, 1500.0));
        assert_eq!(uniforms.direction_to_sun, [0.0, 0.6, 0.8, 120_000.0]);
        let sun = Vec3::from_slice(&uniforms.sun_illuminance[..3]);
        assert!(sun.cmpgt(Vec3::splat(50_000.0)).all() && sun.cmplt(Vec3::splat(120_000.0)).all());
        // The moon is below the horizon: none of its light reaches the camera.
        assert_eq!(uniforms.moon_illuminance, [0.0; 4]);
        assert!((uniforms.planet[2] - 1.5).abs() < 1e-6);
        assert_eq!(uniforms.night_sky[..3], NIGHT_SKY_RADIANCE.to_array());
        // Below the ground of the model, the camera stays just above it.
        let underground = SkyUniforms::new(&lights, Vec3::new(0.0, 0.0, -20.0));
        assert!((underground.planet[2] - MIN_CAMERA_ALTITUDE_KM).abs() < 1e-9);
    }

    #[test]
    fn the_embedded_shaders_are_whole_spirv_words() {
        for shader in [
            TRANSMITTANCE_SHADER,
            MULTIPLE_SCATTERING_SHADER,
            SKY_VIEW_SHADER,
            AERIAL_PERSPECTIVE_SHADER,
            CUBE_SHADER,
            PREFILTER_SHADER,
            IRRADIANCE_SHADER,
        ] {
            assert!(ash::util::read_spv(&mut Cursor::new(shader)).is_ok());
        }
    }
}
