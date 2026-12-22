//! The pipelines that draw the scene: the geometry passes, which draw it
//! cluster by cluster into the G-buffer, the lighting pass, and the pass
//! that draws the stars and what is seen through over the lit picture; with the layouts,
//! the samplers and the descriptor sets they share. The passes after them,
//! which bring the picture to the screen, are in `post.rs`.

use std::sync::Arc;

use ash::vk;

use std::mem::offset_of;

use crate::celestial::StarVertex;
use crate::depth_pyramid::{DEPTH_READ_LAYOUT, DepthPyramid};
use crate::error::RenderError;
use crate::gbuffer::{GEOMETRY_FORMATS, GEOMETRY_IMAGE_COUNT, SCENE_COLOUR_FORMAT};
use crate::gpu::Gpu;
use crate::interface::{
    AERIAL_PERSPECTIVE_BINDING, AIMED_BINDING, BATCH_SET, CASCADES_BINDING,
    CLUSTER_TRIANGLES_BINDING, CLUSTER_VERTICES_BINDING, CLUSTERS_BINDING, COUNTERS_BINDING,
    DrawConstants, ENVIRONMENT_BRDF_BINDING, FAR_CASCADE_BINDING, FRAME_SET,
    FRAME_UNIFORMS_BINDING, GBUFFER_BASE_COLOUR_BINDING, GBUFFER_MOTION_BINDING,
    GBUFFER_NORMAL_BINDING, GBUFFER_SUBSURFACE_BINDING, GBUFFER_SURFACE_BINDING, GEOMETRY_SET,
    INSTANCES_BINDING, LEVELS_BINDING, LIGHT_GRID_BINDING, LIGHT_SHADOWS_BINDING,
    LIGHT_VIEWS_BINDING, LIGHTS_BINDING, MATERIALS_BINDING, MAX_TEXTURES, MOON_BINDING,
    MOTIONS_BINDING, OVERDRAW_BINDING, POINT_SHADOWS_BINDING, PROBE_DISTANCE_BINDING,
    PROBE_IRRADIANCE_BINDING, PROBE_OPEN_SKY_BINDING, PROBE_RECORDS_BINDING, PROBE_SEEN_BINDING,
    PROBE_UNIFORMS_BINDING, PYRAMID_BINDING, RUNS_BINDING, SCENE_COLOUR_BINDING,
    SCENE_DEPTH_BINDING, SHADOW_UNIFORMS_BINDING, SKY_BINDING, SKY_IRRADIANCE_BINDING,
    SKY_VIEW_BINDING, SKY_VISIBILITY_BINDING, SPOT_SHADOWS_BINDING, TEXTURES_BINDING,
    TRANSMITTANCE_BINDING, VERTICES_BINDING, VISIBILITY_BINDING,
};
use crate::pipeline::{
    Blend, DepthUse, PipelineDescription, Shape, create_graphics_pipeline, size_as_u32,
    vertex_attribute,
};
use crate::probes::{PROBE_LAYOUT, ProbeViews};
use crate::sky::{SKY_LAYOUT, SkyViews};
use crate::sky_occlusion::SKY_OCCLUSION_LAYOUT;

/// Compiled task stage of `shaders/clusters.slang`.
pub(crate) const TASK_SHADER: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/clusters.task.spv"));

/// Compiled mesh stage of `shaders/clusters.slang`.
const MESH_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/clusters.mesh.spv"));

/// Compiled fragment stage of `shaders/clusters.slang` that draws into the
/// G-buffer.
const FRAGMENT_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/clusters.frag.spv"));

/// Compiled fragment stage of `shaders/clusters.slang` that draws what is
/// seen through over the scene colour.
const TRANSPARENT_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/transparent.frag.spv"));

/// Compiled vertex stage of `shaders/deferred.slang`: the triangle that
/// covers the screen.
pub(crate) const FULLSCREEN_SHADER: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/deferred.vert.spv"));

/// Compiled fragment stage of the lighting pass in `shaders/deferred.slang`.
const LIGHTING_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/lighting.frag.spv"));

/// Compiled stages of `shaders/probe_view.slang`.
const PROBE_VIEW_VERTEX_SHADER: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/probe_view.vert.spv"));
const PROBE_VIEW_FRAGMENT_SHADER: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/probe_view.frag.spv"));

/// Compiled vertex stage of `shaders/stars.slang`.
const STARS_VERTEX_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/stars.vert.spv"));

/// Compiled fragment stage of `shaders/stars.slang`.
const STARS_FRAGMENT_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/stars.frag.spv"));

/// Bindings of the images of the G-buffer and of the scene colour, in the
/// order of [`GEOMETRY_FORMATS`].
const GEOMETRY_IMAGE_BINDINGS: [u32; GEOMETRY_IMAGE_COUNT] = [
    GBUFFER_BASE_COLOUR_BINDING,
    GBUFFER_NORMAL_BINDING,
    GBUFFER_SURFACE_BINDING,
    GBUFFER_SUBSURFACE_BINDING,
    GBUFFER_MOTION_BINDING,
    SCENE_COLOUR_BINDING,
];

/// Number of storage buffers of a frame set: the counters, what the centre
/// of the screen shows, the materials, the count of what drew each pixel,
/// the spherical harmonics of the sky, the point and spot lights, the
/// light grid, the shadows of lights and the views of their maps, and the
/// records of the probes of indirect light.
const FRAME_BUFFER_COUNT: u32 = 10;

/// Number of images a frame set reads without a sampler: the pyramid of
/// depths, the images of the G-buffer and the scene colour, the depth
/// buffer and how much of the sky each pixel sees.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the geometry images are a handful, far within u32"
)]
const FRAME_IMAGE_COUNT: u32 = 3 + GEOMETRY_IMAGE_COUNT as u32;

/// Number of images a frame set samples: the sky prefiltered by roughness,
/// the table of the environment BRDF, the sky seen from the camera, the
/// haze between the camera and what it sees, the table of transmittance,
/// the colour map of the moon, the shadow maps of the fine cascades and of
/// the far one, those of spot and of point lights, and the maps of light,
/// of distances, of the surfaces seen and of the open sky seen of the probes
/// of indirect light.
const FRAME_SAMPLED_COUNT: u32 = 14;

/// Number of uniform buffers of a frame set: the values of the frame, those
/// of its shadows and those of its probes of indirect light.
const FRAME_UNIFORM_COUNT: u32 = 3;

/// Sharpest anisotropic filtering asked for, when the card allows it.
const MAX_ANISOTROPY: f32 = 16.0;

/// Anisotropy level that amounts to no anisotropic filtering.
const NO_ANISOTROPY: f32 = 1.0;

/// Number of descriptor sets of the pipeline layout: one for the frame, one
/// for the geometry and one for the batch being drawn.
const SET_COUNT: usize = 3;

/// Number of storage buffers of the geometry set.
const GEOMETRY_BUFFER_COUNT: u32 = 4;

/// Number of storage buffers of a batch set: its instances, its runs, what
/// it remembers of which clusters were visible and of the level each
/// instance showed, and where its instances were in the previous frame.
const BATCH_BUFFER_COUNT: u32 = 5;

/// Stages that read the values of a draw call.
pub(crate) const DRAW_CONSTANT_STAGES: vk::ShaderStageFlags = vk::ShaderStageFlags::from_raw(
    vk::ShaderStageFlags::TASK_EXT.as_raw()
        | vk::ShaderStageFlags::MESH_EXT.as_raw()
        | vk::ShaderStageFlags::FRAGMENT.as_raw(),
);

/// Every stage of the pipelines: the vertex stage is the stars', the
/// compute stage the passes' of sky occlusion, which read the frame set and
/// the geometry set too, and the pass's that fills the light grid.
const ALL_STAGES: vk::ShaderStageFlags = vk::ShaderStageFlags::from_raw(
    vk::ShaderStageFlags::VERTEX.as_raw()
        | vk::ShaderStageFlags::TASK_EXT.as_raw()
        | vk::ShaderStageFlags::MESH_EXT.as_raw()
        | vk::ShaderStageFlags::FRAGMENT.as_raw()
        | vk::ShaderStageFlags::COMPUTE.as_raw(),
);

/// The stages that read what the passes of sky occlusion, the pass that
/// fills the light grid or those of the temporal anti-aliasing read besides
/// the fragment shaders: theirs.
const FRAGMENT_AND_COMPUTE: vk::ShaderStageFlags = vk::ShaderStageFlags::from_raw(
    vk::ShaderStageFlags::FRAGMENT.as_raw() | vk::ShaderStageFlags::COMPUTE.as_raw(),
);

/// The two stages that read clusters.
const TASK_AND_MESH: vk::ShaderStageFlags = vk::ShaderStageFlags::from_raw(
    vk::ShaderStageFlags::TASK_EXT.as_raw() | vk::ShaderStageFlags::MESH_EXT.as_raw(),
);

/// The stages that read the runs of a batch and the levels its instances
/// showed: the task shaders, and the selection pass of the shadows; and those
/// that add to the counters: the task shaders, and the pass that fills the
/// light grid.
const TASK_AND_COMPUTE: vk::ShaderStageFlags = vk::ShaderStageFlags::from_raw(
    vk::ShaderStageFlags::TASK_EXT.as_raw() | vk::ShaderStageFlags::COMPUTE.as_raw(),
);

/// What a batch remembers from one frame to the next.
#[derive(Clone, Copy)]
pub(crate) struct Remembered {
    /// Which clusters of each run were visible.
    pub(crate) visibility: vk::Buffer,
    /// The level of detail each instance showed.
    pub(crate) levels: vk::Buffer,
}

/// The buffers that hold the geometry of every mesh.
#[derive(Clone, Copy)]
pub(crate) struct GeometryTables {
    pub(crate) vertices: vk::Buffer,
    pub(crate) cluster_vertices: vk::Buffer,
    pub(crate) cluster_triangles: vk::Buffer,
    pub(crate) clusters: vk::Buffer,
}

/// The bindings of the set of each frame: its values, the G-buffer, the
/// sky, the shadows, the lights and their shadows.
fn frame_bindings() -> Vec<vk::DescriptorSetLayoutBinding<'static>> {
    let storage = vk::DescriptorType::STORAGE_BUFFER;
    let image = vk::DescriptorType::SAMPLED_IMAGE;
    let sampled = vk::DescriptorType::COMBINED_IMAGE_SAMPLER;
    let fragment = vk::ShaderStageFlags::FRAGMENT;
    let uniform = vk::DescriptorType::UNIFORM_BUFFER;
    vec![
        binding(FRAME_UNIFORMS_BINDING, uniform, 1, ALL_STAGES),
        binding(COUNTERS_BINDING, storage, 1, TASK_AND_COMPUTE),
        binding(PYRAMID_BINDING, image, 1, vk::ShaderStageFlags::TASK_EXT),
        binding(AIMED_BINDING, storage, 1, fragment),
        binding(MATERIALS_BINDING, storage, 1, ALL_STAGES),
        binding(GBUFFER_BASE_COLOUR_BINDING, image, 1, fragment),
        binding(GBUFFER_NORMAL_BINDING, image, 1, FRAGMENT_AND_COMPUTE),
        binding(GBUFFER_SURFACE_BINDING, image, 1, fragment),
        binding(SCENE_DEPTH_BINDING, image, 1, FRAGMENT_AND_COMPUTE),
        binding(SCENE_COLOUR_BINDING, image, 1, FRAGMENT_AND_COMPUTE),
        binding(SKY_BINDING, sampled, 1, FRAGMENT_AND_COMPUTE),
        binding(ENVIRONMENT_BRDF_BINDING, sampled, 1, fragment),
        binding(GBUFFER_SUBSURFACE_BINDING, image, 1, fragment),
        binding(OVERDRAW_BINDING, storage, 1, fragment),
        binding(SKY_VIEW_BINDING, sampled, 1, fragment),
        binding(AERIAL_PERSPECTIVE_BINDING, sampled, 1, fragment),
        binding(SKY_IRRADIANCE_BINDING, storage, 1, FRAGMENT_AND_COMPUTE),
        binding(TRANSMITTANCE_BINDING, sampled, 1, fragment),
        binding(MOON_BINDING, sampled, 1, fragment),
        binding(SHADOW_UNIFORMS_BINDING, uniform, 1, ALL_STAGES),
        binding(CASCADES_BINDING, sampled, 1, fragment),
        binding(FAR_CASCADE_BINDING, sampled, 1, fragment),
        binding(SKY_VISIBILITY_BINDING, image, 1, fragment),
        binding(LIGHTS_BINDING, storage, 1, FRAGMENT_AND_COMPUTE),
        binding(LIGHT_GRID_BINDING, storage, 1, FRAGMENT_AND_COMPUTE),
        binding(SPOT_SHADOWS_BINDING, sampled, 1, fragment),
        binding(POINT_SHADOWS_BINDING, sampled, 1, fragment),
        binding(LIGHT_SHADOWS_BINDING, storage, 1, fragment),
        binding(LIGHT_VIEWS_BINDING, storage, 1, TASK_AND_MESH),
        binding(GBUFFER_MOTION_BINDING, image, 1, FRAGMENT_AND_COMPUTE),
        binding(PROBE_UNIFORMS_BINDING, uniform, 1, ALL_STAGES),
        binding(PROBE_IRRADIANCE_BINDING, sampled, 1, FRAGMENT_AND_COMPUTE),
        binding(PROBE_DISTANCE_BINDING, sampled, 1, FRAGMENT_AND_COMPUTE),
        binding(PROBE_RECORDS_BINDING, storage, 1, ALL_STAGES),
        binding(PROBE_SEEN_BINDING, sampled, 1, FRAGMENT_AND_COMPUTE),
        binding(PROBE_OPEN_SKY_BINDING, sampled, 1, FRAGMENT_AND_COMPUTE),
    ]
}

/// One binding of a descriptor set layout.
fn binding(
    place: u32,
    descriptor_type: vk::DescriptorType,
    count: u32,
    stages: vk::ShaderStageFlags,
) -> vk::DescriptorSetLayoutBinding<'static> {
    vk::DescriptorSetLayoutBinding::default()
        .binding(place)
        .descriptor_type(descriptor_type)
        .descriptor_count(count)
        .stage_flags(stages)
}

/// The images the passes after the geometry passes read.
#[derive(Clone, Copy)]
pub(crate) struct FrameImages {
    /// Views of the G-buffer and of the scene colour, in the order of
    /// [`GEOMETRY_FORMATS`].
    pub(crate) geometry: [vk::ImageView; GEOMETRY_IMAGE_COUNT],
    /// View of the depth buffer.
    pub(crate) depth: vk::ImageView,
    /// The count of how many times each pixel was drawn.
    pub(crate) overdraw: vk::Buffer,
}

/// The pipelines that draw the scene with the layouts, samplers and
/// descriptor pool they share.
pub(crate) struct ClusterPipeline {
    gpu: Arc<Gpu>,
    set_layouts: [vk::DescriptorSetLayout; SET_COUNT],
    layout: vk::PipelineLayout,
    descriptor_pool: vk::DescriptorPool,
    /// Samples the textures of materials: repeated, filtered across mip
    /// levels and anisotropically.
    sampler: vk::Sampler,
    /// Samples the sky and the table of the environment BRDF: clamped to
    /// their edges, filtered across mip levels.
    environment_sampler: vk::Sampler,
    /// Draws clusters into the G-buffer and the depth buffer.
    geometry: vk::Pipeline,
    /// Adds the light of each pixel to the scene colour.
    lighting: vk::Pipeline,
    /// Draws clusters seen through over the scene colour, tested against
    /// the depth buffer, which it leaves as it is.
    transparent: vk::Pipeline,
    /// Adds the light of the stars to the scene colour where the sky shows.
    stars: vk::Pipeline,
    /// Draws the probes of indirect light over the scene colour, tested
    /// against the depth buffer.
    probe_view: vk::Pipeline,
}

impl ClusterPipeline {
    /// Builds the pipelines, with room for the sets of `frame_count` frames
    /// in flight.
    pub(crate) fn new(gpu: &Arc<Gpu>, frame_count: u32) -> Result<Self, RenderError> {
        let mut pipeline = Self {
            gpu: Arc::clone(gpu),
            set_layouts: [vk::DescriptorSetLayout::null(); SET_COUNT],
            layout: vk::PipelineLayout::null(),
            descriptor_pool: vk::DescriptorPool::null(),
            sampler: vk::Sampler::null(),
            environment_sampler: vk::Sampler::null(),
            geometry: vk::Pipeline::null(),
            lighting: vk::Pipeline::null(),
            transparent: vk::Pipeline::null(),
            stars: vk::Pipeline::null(),
            probe_view: vk::Pipeline::null(),
        };
        pipeline.create_set_layouts()?;
        pipeline.create_layout_pool_and_samplers(frame_count)?;
        // Every triangle reaches the mesh shader, which leaves out those
        // facing away from a material drawn from one side.
        pipeline.geometry = create_graphics_pipeline(
            gpu,
            &PipelineDescription {
                shape: Shape::Clusters {
                    task_shader: TASK_SHADER,
                    mesh_shader: MESH_SHADER,
                },
                fragment_shader: Some(FRAGMENT_SHADER),
                cull_mode: vk::CullModeFlags::NONE,
                layout: pipeline.layout,
                color_formats: &GEOMETRY_FORMATS,
                blend: Blend::Replace,
                depth: DepthUse::TestedAndWritten,
            },
        )?;
        pipeline.lighting = create_graphics_pipeline(
            gpu,
            &PipelineDescription {
                shape: Shape::Generated {
                    vertex_shader: FULLSCREEN_SHADER,
                },
                fragment_shader: Some(LIGHTING_SHADER),
                cull_mode: vk::CullModeFlags::NONE,
                layout: pipeline.layout,
                color_formats: &[SCENE_COLOUR_FORMAT],
                blend: Blend::Filter,
                depth: DepthUse::Absent,
            },
        )?;
        // What is seen through draws from both sides when its material
        // does, as the geometry passes.
        pipeline.transparent = create_graphics_pipeline(
            gpu,
            &PipelineDescription {
                shape: Shape::Clusters {
                    task_shader: TASK_SHADER,
                    mesh_shader: MESH_SHADER,
                },
                fragment_shader: Some(TRANSPARENT_SHADER),
                cull_mode: vk::CullModeFlags::NONE,
                layout: pipeline.layout,
                color_formats: &[SCENE_COLOUR_FORMAT],
                blend: Blend::Filter,
                depth: DepthUse::Tested,
            },
        )?;
        pipeline.stars = create_stars_pipeline(gpu, pipeline.layout)?;
        // A probe is a square that covers its sphere, two triangles a
        // vertex shader places, which replaces what it covers.
        pipeline.probe_view = create_graphics_pipeline(
            gpu,
            &PipelineDescription {
                shape: Shape::Generated {
                    vertex_shader: PROBE_VIEW_VERTEX_SHADER,
                },
                fragment_shader: Some(PROBE_VIEW_FRAGMENT_SHADER),
                cull_mode: vk::CullModeFlags::NONE,
                layout: pipeline.layout,
                color_formats: &[SCENE_COLOUR_FORMAT],
                blend: Blend::Filter,
                depth: DepthUse::Tested,
            },
        )?;
        Ok(pipeline)
    }

    /// The pipeline that adds the light of the stars.
    pub(crate) fn stars(&self) -> vk::Pipeline {
        self.stars
    }

    /// The pipeline that draws the probes of indirect light.
    pub(crate) fn probe_view(&self) -> vk::Pipeline {
        self.probe_view
    }

    /// The pipeline of the geometry passes.
    pub(crate) fn geometry(&self) -> vk::Pipeline {
        self.geometry
    }

    /// The pipeline of the lighting pass.
    pub(crate) fn lighting(&self) -> vk::Pipeline {
        self.lighting
    }

    /// The pipeline that draws what is seen through.
    pub(crate) fn transparent(&self) -> vk::Pipeline {
        self.transparent
    }

    /// The layout descriptor sets and push constants are bound against.
    pub(crate) fn layout(&self) -> vk::PipelineLayout {
        self.layout
    }

    /// The layout of the set of a frame, which the passes after these also
    /// read.
    pub(crate) fn frame_set_layout(&self) -> vk::DescriptorSetLayout {
        self.set_layouts[FRAME_SET as usize]
    }

    /// The layouts of the sets of a frame, of the geometry and of a batch,
    /// in their order, which the passes of the shadows also read.
    pub(crate) fn set_layouts(&self) -> [vk::DescriptorSetLayout; SET_COUNT] {
        self.set_layouts
    }

    /// The layout of the set of the geometry, which the passes of sky
    /// occlusion also read.
    pub(crate) fn geometry_set_layout(&self) -> vk::DescriptorSetLayout {
        self.set_layouts[GEOMETRY_SET as usize]
    }

    /// Points a frame set to how much of the sky each pixel sees, which the
    /// passes of sky occlusion leave in the general layout. No frame that
    /// uses the set may still be drawing.
    pub(crate) fn write_sky_visibility(&self, set: vk::DescriptorSet, view: vk::ImageView) {
        self.write_image(
            set,
            SKY_VISIBILITY_BINDING,
            vk::DescriptorType::SAMPLED_IMAGE,
            vk::DescriptorImageInfo::default()
                .image_view(view)
                .image_layout(SKY_OCCLUSION_LAYOUT),
        );
    }

    /// Points a frame set to the values of the probes of indirect light of
    /// its frames, `uniforms`, and to what the probes hold. No frame that
    /// uses the set may still be drawing.
    pub(crate) fn write_probes(
        &self,
        set: vk::DescriptorSet,
        uniforms: vk::Buffer,
        views: &ProbeViews,
    ) {
        self.write_buffer(
            set,
            PROBE_UNIFORMS_BINDING,
            vk::DescriptorType::UNIFORM_BUFFER,
            uniforms,
        );
        self.write_buffer(
            set,
            PROBE_RECORDS_BINDING,
            vk::DescriptorType::STORAGE_BUFFER,
            views.records,
        );
        for (place, view) in [
            (PROBE_IRRADIANCE_BINDING, views.irradiance),
            (PROBE_DISTANCE_BINDING, views.distance),
            (PROBE_SEEN_BINDING, views.seen),
            (PROBE_OPEN_SKY_BINDING, views.open_sky),
        ] {
            self.write_image(
                set,
                place,
                vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                vk::DescriptorImageInfo::default()
                    .sampler(self.environment_sampler)
                    .image_view(view)
                    .image_layout(PROBE_LAYOUT),
            );
        }
    }

    /// Points a frame set to the point and spot lights of its frames. No
    /// frame that uses the set may still be drawing.
    pub(crate) fn write_lights(&self, set: vk::DescriptorSet, lights: vk::Buffer) {
        self.write_buffer(
            set,
            LIGHTS_BINDING,
            vk::DescriptorType::STORAGE_BUFFER,
            lights,
        );
    }

    /// Points a frame set to the light grid of its frames. No frame that
    /// uses the set may still be drawing.
    pub(crate) fn write_light_grid(&self, set: vk::DescriptorSet, cells: vk::Buffer) {
        self.write_buffer(
            set,
            LIGHT_GRID_BINDING,
            vk::DescriptorType::STORAGE_BUFFER,
            cells,
        );
    }

    /// Creates the descriptor set of one frame in flight: its values, the
    /// counters its shaders add to, where the centre of the screen is
    /// reported and its materials. The pyramid of depths, the images the
    /// passes after the geometry read and the sky are written to it once
    /// they exist.
    pub(crate) fn create_frame_set(
        &self,
        uniforms: vk::Buffer,
        counters: vk::Buffer,
        aimed: vk::Buffer,
        materials: vk::Buffer,
    ) -> Result<vk::DescriptorSet, RenderError> {
        let set = self.allocate_set(FRAME_SET)?;
        self.write_buffer(
            set,
            FRAME_UNIFORMS_BINDING,
            vk::DescriptorType::UNIFORM_BUFFER,
            uniforms,
        );
        for (place, buffer) in [
            (COUNTERS_BINDING, counters),
            (AIMED_BINDING, aimed),
            (MATERIALS_BINDING, materials),
        ] {
            self.write_buffer(set, place, vk::DescriptorType::STORAGE_BUFFER, buffer);
        }
        Ok(set)
    }

    /// Points a frame set to the images the passes after the geometry read,
    /// and to the count of what drew each pixel. No frame that uses the set
    /// may still be drawing.
    pub(crate) fn write_frame_images(&self, set: vk::DescriptorSet, images: &FrameImages) {
        self.write_buffer(
            set,
            OVERDRAW_BINDING,
            vk::DescriptorType::STORAGE_BUFFER,
            images.overdraw,
        );
        for (place, view) in GEOMETRY_IMAGE_BINDINGS.into_iter().zip(images.geometry) {
            self.write_image(
                set,
                place,
                vk::DescriptorType::SAMPLED_IMAGE,
                vk::DescriptorImageInfo::default()
                    .image_view(view)
                    .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL),
            );
        }
        self.write_image(
            set,
            SCENE_DEPTH_BINDING,
            vk::DescriptorType::SAMPLED_IMAGE,
            vk::DescriptorImageInfo::default()
                .image_view(images.depth)
                .image_layout(DEPTH_READ_LAYOUT),
        );
    }

    /// Points a frame set to the sky, its harmonics and its haze, and to
    /// the table of the environment BRDF. No frame that uses the set may
    /// still be drawing.
    pub(crate) fn write_environment(
        &self,
        set: vk::DescriptorSet,
        sky: SkyViews,
        environment_brdf: vk::ImageView,
    ) {
        for (place, view, layout) in [
            (SKY_BINDING, sky.cube, SKY_LAYOUT),
            (SKY_VIEW_BINDING, sky.sky_view, SKY_LAYOUT),
            (TRANSMITTANCE_BINDING, sky.transmittance, SKY_LAYOUT),
            (
                AERIAL_PERSPECTIVE_BINDING,
                sky.aerial_perspective,
                SKY_LAYOUT,
            ),
            (
                ENVIRONMENT_BRDF_BINDING,
                environment_brdf,
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            ),
        ] {
            self.write_image(
                set,
                place,
                vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                vk::DescriptorImageInfo::default()
                    .sampler(self.environment_sampler)
                    .image_view(view)
                    .image_layout(layout),
            );
        }
        self.write_buffer(
            set,
            SKY_IRRADIANCE_BINDING,
            vk::DescriptorType::STORAGE_BUFFER,
            sky.irradiance,
        );
    }

    /// Points a frame set to the values of its shadows and to the shadow
    /// maps, read through `sampler`, a sampler that compares. No frame that
    /// uses the set may still be drawing.
    pub(crate) fn write_shadows(
        &self,
        set: vk::DescriptorSet,
        uniforms: vk::Buffer,
        maps: [vk::ImageView; 2],
        sampler: vk::Sampler,
    ) {
        self.write_buffer(
            set,
            SHADOW_UNIFORMS_BINDING,
            vk::DescriptorType::UNIFORM_BUFFER,
            uniforms,
        );
        for (place, view) in [CASCADES_BINDING, FAR_CASCADE_BINDING]
            .into_iter()
            .zip(maps)
        {
            self.write_image(
                set,
                place,
                vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                vk::DescriptorImageInfo::default()
                    .sampler(sampler)
                    .image_view(view)
                    .image_layout(DEPTH_READ_LAYOUT),
            );
        }
    }

    /// Points a frame set to the shadows of the lights of its frames and the
    /// views of their maps, and to the shadow maps of spots and of point
    /// lights, `maps` in that order, read through `sampler`, a sampler that
    /// compares. No frame that uses the set may still be drawing.
    pub(crate) fn write_light_shadows(
        &self,
        set: vk::DescriptorSet,
        (shadows, views): (vk::Buffer, vk::Buffer),
        maps: [vk::ImageView; 2],
        sampler: vk::Sampler,
    ) {
        for (place, buffer) in [
            (LIGHT_SHADOWS_BINDING, shadows),
            (LIGHT_VIEWS_BINDING, views),
        ] {
            self.write_buffer(set, place, vk::DescriptorType::STORAGE_BUFFER, buffer);
        }
        for (place, view) in [SPOT_SHADOWS_BINDING, POINT_SHADOWS_BINDING]
            .into_iter()
            .zip(maps)
        {
            self.write_image(
                set,
                place,
                vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                vk::DescriptorImageInfo::default()
                    .sampler(sampler)
                    .image_view(view)
                    .image_layout(DEPTH_READ_LAYOUT),
            );
        }
    }

    /// Points a frame set to the colour map of the moon. No frame that uses
    /// the set may still be drawing.
    pub(crate) fn write_moon(&self, set: vk::DescriptorSet, moon: vk::ImageView) {
        self.write_image(
            set,
            MOON_BINDING,
            vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
            vk::DescriptorImageInfo::default()
                .sampler(self.environment_sampler)
                .image_view(moon)
                .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL),
        );
    }

    /// Creates the descriptor set of the geometry and the textures, with
    /// nothing in it yet.
    pub(crate) fn create_geometry_set(&self) -> Result<vk::DescriptorSet, RenderError> {
        self.allocate_set(GEOMETRY_SET)
    }

    /// Creates the descriptor set of a batch, with nothing in it yet.
    pub(crate) fn create_batch_set(&self) -> Result<vk::DescriptorSet, RenderError> {
        self.allocate_set(BATCH_SET)
    }

    /// Points the geometry set to the tables of the geometry. No frame that
    /// uses the set may still be drawing.
    pub(crate) fn write_geometry(&self, set: vk::DescriptorSet, tables: GeometryTables) {
        for (place, buffer) in [
            (VERTICES_BINDING, tables.vertices),
            (CLUSTER_VERTICES_BINDING, tables.cluster_vertices),
            (CLUSTER_TRIANGLES_BINDING, tables.cluster_triangles),
            (CLUSTERS_BINDING, tables.clusters),
        ] {
            self.write_buffer(set, place, vk::DescriptorType::STORAGE_BUFFER, buffer);
        }
    }

    /// Points a frame set to the pyramid of depths. No frame that uses
    /// the set may still be drawing.
    pub(crate) fn write_pyramid(&self, set: vk::DescriptorSet, pyramid: &DepthPyramid) {
        self.write_image(
            set,
            PYRAMID_BINDING,
            vk::DescriptorType::SAMPLED_IMAGE,
            vk::DescriptorImageInfo::default()
                .image_view(pyramid.view())
                .image_layout(DepthPyramid::layout()),
        );
    }

    /// Points a batch set to the tables of its batch, to what the batch
    /// remembers from one frame to the next when it does: which clusters
    /// were visible, and the level each instance showed; and to where its
    /// instances were in the previous frame, `motions`, when they move. No
    /// frame that uses the set may still be drawing.
    pub(crate) fn write_batch(
        &self,
        set: vk::DescriptorSet,
        (instances, runs): (vk::Buffer, vk::Buffer),
        remembered: Option<Remembered>,
        motions: Option<vk::Buffer>,
    ) {
        if let Some(motions) = motions {
            self.write_buffer(
                set,
                MOTIONS_BINDING,
                vk::DescriptorType::STORAGE_BUFFER,
                motions,
            );
        }
        if let Some(remembered) = remembered {
            self.write_buffer(
                set,
                VISIBILITY_BINDING,
                vk::DescriptorType::STORAGE_BUFFER,
                remembered.visibility,
            );
            self.write_buffer(
                set,
                LEVELS_BINDING,
                vk::DescriptorType::STORAGE_BUFFER,
                remembered.levels,
            );
        }
        self.write_buffer(
            set,
            INSTANCES_BINDING,
            vk::DescriptorType::STORAGE_BUFFER,
            instances,
        );
        self.write_buffer(set, RUNS_BINDING, vk::DescriptorType::STORAGE_BUFFER, runs);
    }

    /// Gives a texture its place among the textures of the geometry set.
    /// Frames that do not use that place may still be drawing.
    pub(crate) fn write_texture(&self, set: vk::DescriptorSet, place: u32, view: vk::ImageView) {
        let image_info = [vk::DescriptorImageInfo::default()
            .sampler(self.sampler)
            .image_view(view)
            .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
        let write = vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(TEXTURES_BINDING)
            .dst_array_element(place)
            .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
            .image_info(&image_info);
        // SAFETY: the set, the view and the sampler belong to this device,
        // `place` is below the size of the binding, and the binding may be
        // updated while the set is in use.
        unsafe { self.gpu.device.update_descriptor_sets(&[write], &[]) };
    }

    /// Points one binding of a set, which holds one image, to an image.
    fn write_image(
        &self,
        set: vk::DescriptorSet,
        place: u32,
        descriptor_type: vk::DescriptorType,
        image_info: vk::DescriptorImageInfo,
    ) {
        let image_infos = [image_info];
        let write = vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(place)
            .descriptor_type(descriptor_type)
            .image_info(&image_infos);
        // SAFETY: the set, the view and any sampler belong to this device,
        // the binding has this type in the layout of the set, and callers
        // only write a set no frame still draws with.
        unsafe { self.gpu.device.update_descriptor_sets(&[write], &[]) };
    }

    /// Points one binding of a set to the whole of a buffer.
    fn write_buffer(
        &self,
        set: vk::DescriptorSet,
        place: u32,
        descriptor_type: vk::DescriptorType,
        buffer: vk::Buffer,
    ) {
        let buffer_info = [vk::DescriptorBufferInfo::default()
            .buffer(buffer)
            .range(vk::WHOLE_SIZE)];
        let write = vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(place)
            .descriptor_type(descriptor_type)
            .buffer_info(&buffer_info);
        // SAFETY: the set and the buffer belong to this device, the binding
        // has this type in the layout of the set, and callers only write a
        // set no frame still draws with.
        unsafe { self.gpu.device.update_descriptor_sets(&[write], &[]) };
    }

    fn allocate_set(&self, set: u32) -> Result<vk::DescriptorSet, RenderError> {
        let layout = usize::try_from(set)
            .ok()
            .and_then(|set| self.set_layouts.get(set))
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
        let layouts = [*layout];
        let allocate_info = vk::DescriptorSetAllocateInfo::default()
            .descriptor_pool(self.descriptor_pool)
            .set_layouts(&layouts);
        // SAFETY: the pool and the layout belong to this device and the pool
        // is only used from the thread that owns the renderer.
        let sets = unsafe { self.gpu.device.allocate_descriptor_sets(&allocate_info)? };
        sets.first()
            .copied()
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))
    }

    fn create_set_layouts(&mut self) -> Result<(), RenderError> {
        let storage = vk::DescriptorType::STORAGE_BUFFER;
        let frame = frame_bindings();
        let mesh = vk::ShaderStageFlags::MESH_EXT;
        let mesh_and_compute = mesh | vk::ShaderStageFlags::COMPUTE;
        let geometry = [
            binding(VERTICES_BINDING, storage, 1, mesh_and_compute),
            binding(CLUSTER_VERTICES_BINDING, storage, 1, mesh),
            binding(CLUSTER_TRIANGLES_BINDING, storage, 1, mesh),
            binding(CLUSTERS_BINDING, storage, 1, TASK_AND_MESH),
            binding(
                TEXTURES_BINDING,
                vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                MAX_TEXTURES,
                FRAGMENT_AND_COMPUTE,
            ),
        ];
        // Textures are added while frames are drawn, and not every place is
        // taken: only the binding of the textures allows either.
        let plain = vk::DescriptorBindingFlags::empty();
        let geometry_flags = [
            plain,
            plain,
            plain,
            plain,
            vk::DescriptorBindingFlags::PARTIALLY_BOUND
                | vk::DescriptorBindingFlags::UPDATE_AFTER_BIND,
        ];
        let batch = [
            binding(INSTANCES_BINDING, storage, 1, ALL_STAGES),
            binding(RUNS_BINDING, storage, 1, TASK_AND_COMPUTE),
            binding(
                VISIBILITY_BINDING,
                storage,
                1,
                vk::ShaderStageFlags::TASK_EXT,
            ),
            binding(LEVELS_BINDING, storage, 1, TASK_AND_COMPUTE),
            binding(MOTIONS_BINDING, storage, 1, vk::ShaderStageFlags::FRAGMENT),
        ];
        // A batch that remembers nothing leaves those bindings empty, and
        // one that does not move the last: its draw calls say so to the
        // shaders, and its instances have a single level.
        let batch_flags = [
            plain,
            plain,
            vk::DescriptorBindingFlags::PARTIALLY_BOUND,
            vk::DescriptorBindingFlags::PARTIALLY_BOUND,
            vk::DescriptorBindingFlags::PARTIALLY_BOUND,
        ];

        let mut geometry_flags_info =
            vk::DescriptorSetLayoutBindingFlagsCreateInfo::default().binding_flags(&geometry_flags);
        let frame_info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&frame);
        let geometry_info = vk::DescriptorSetLayoutCreateInfo::default()
            .bindings(&geometry)
            .flags(vk::DescriptorSetLayoutCreateFlags::UPDATE_AFTER_BIND_POOL)
            .push_next(&mut geometry_flags_info);
        let mut batch_flags_info =
            vk::DescriptorSetLayoutBindingFlagsCreateInfo::default().binding_flags(&batch_flags);
        let batch_info = vk::DescriptorSetLayoutCreateInfo::default()
            .bindings(&batch)
            .push_next(&mut batch_flags_info);
        for (set, create_info) in [
            (FRAME_SET, frame_info),
            (GEOMETRY_SET, geometry_info),
            (BATCH_SET, batch_info),
        ] {
            let slot = usize::try_from(set)
                .ok()
                .and_then(|set| self.set_layouts.get_mut(set))
                .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
            // SAFETY: the device is alive, `create_info` is fully
            // initialised and what it points to lives until the call
            // returns. Each layout is stored as soon as it exists, so a
            // later failure still destroys it on drop.
            *slot = unsafe {
                self.gpu
                    .device
                    .create_descriptor_set_layout(&create_info, None)?
            };
        }
        Ok(())
    }

    fn create_layout_pool_and_samplers(&mut self, frame_count: u32) -> Result<(), RenderError> {
        let push_constants = [vk::PushConstantRange::default()
            .stage_flags(DRAW_CONSTANT_STAGES)
            .size(size_as_u32::<DrawConstants>()?)];
        let layout_info = vk::PipelineLayoutCreateInfo::default()
            .set_layouts(&self.set_layouts)
            .push_constant_ranges(&push_constants);

        // Each frame in flight has its set and the set of its batch of
        // moving instances; the scene has the set of its batch, and there is
        // one set for the geometry.
        let batch_sets = frame_count + 1;
        let pool_sizes = [
            vk::DescriptorPoolSize::default()
                .ty(vk::DescriptorType::UNIFORM_BUFFER)
                .descriptor_count(frame_count * FRAME_UNIFORM_COUNT),
            vk::DescriptorPoolSize::default()
                .ty(vk::DescriptorType::STORAGE_BUFFER)
                .descriptor_count(
                    frame_count * FRAME_BUFFER_COUNT
                        + GEOMETRY_BUFFER_COUNT
                        + batch_sets * BATCH_BUFFER_COUNT,
                ),
            vk::DescriptorPoolSize::default()
                .ty(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                .descriptor_count(MAX_TEXTURES + frame_count * FRAME_SAMPLED_COUNT),
            vk::DescriptorPoolSize::default()
                .ty(vk::DescriptorType::SAMPLED_IMAGE)
                .descriptor_count(frame_count * FRAME_IMAGE_COUNT),
        ];
        let pool_info = vk::DescriptorPoolCreateInfo::default()
            .flags(vk::DescriptorPoolCreateFlags::UPDATE_AFTER_BIND)
            .max_sets(frame_count + 1 + batch_sets)
            .pool_sizes(&pool_sizes);

        let anisotropy = self
            .gpu
            .max_sampler_anisotropy
            .map(|supported| supported.min(MAX_ANISOTROPY));
        let sampler_info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .mipmap_mode(vk::SamplerMipmapMode::LINEAR)
            .address_mode_u(vk::SamplerAddressMode::REPEAT)
            .address_mode_v(vk::SamplerAddressMode::REPEAT)
            .address_mode_w(vk::SamplerAddressMode::REPEAT)
            .anisotropy_enable(anisotropy.is_some())
            .max_anisotropy(anisotropy.unwrap_or(NO_ANISOTROPY))
            .max_lod(vk::LOD_CLAMP_NONE);
        let environment_sampler_info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .mipmap_mode(vk::SamplerMipmapMode::LINEAR)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .max_lod(vk::LOD_CLAMP_NONE);

        let device = &self.gpu.device;
        // SAFETY: the device is alive, the set layouts were created from it,
        // and anisotropy is only enabled when the device feature is.
        unsafe {
            self.layout = device.create_pipeline_layout(&layout_info, None)?;
            self.descriptor_pool = device.create_descriptor_pool(&pool_info, None)?;
            self.sampler = device.create_sampler(&sampler_info, None)?;
            self.environment_sampler = device.create_sampler(&environment_sampler_info, None)?;
        }
        Ok(())
    }
}

impl Drop for ClusterPipeline {
    fn drop(&mut self) {
        let device = &self.gpu.device;
        // SAFETY: every object belongs to this device, destroying null
        // handles is allowed, and the renderer waits for the device to be
        // idle before dropping resources.
        unsafe {
            for pipeline in [
                self.geometry,
                self.lighting,
                self.stars,
                self.transparent,
                self.probe_view,
            ] {
                device.destroy_pipeline(pipeline, None);
            }
            device.destroy_sampler(self.sampler, None);
            device.destroy_sampler(self.environment_sampler, None);
            device.destroy_descriptor_pool(self.descriptor_pool, None);
            device.destroy_pipeline_layout(self.layout, None);
            for layout in self.set_layouts {
                device.destroy_descriptor_set_layout(layout, None);
            }
        }
    }
}

/// The pipeline of the stars: a star is a point, added where nothing
/// nearer than the sky stands, whose light filters nothing.
fn create_stars_pipeline(
    gpu: &Arc<Gpu>,
    layout: vk::PipelineLayout,
) -> Result<vk::Pipeline, RenderError> {
    let star_attributes = [
        vertex_attribute(
            0,
            vk::Format::R32G32B32_SFLOAT,
            offset_of!(StarVertex, direction),
        )?,
        vertex_attribute(
            1,
            vk::Format::R32G32B32_SFLOAT,
            offset_of!(StarVertex, illuminance),
        )?,
    ];
    create_graphics_pipeline(
        gpu,
        &PipelineDescription {
            shape: Shape::Vertices {
                vertex_shader: STARS_VERTEX_SHADER,
                vertex_stride: size_as_u32::<StarVertex>()?,
                vertex_attributes: &star_attributes,
                topology: vk::PrimitiveTopology::POINT_LIST,
            },
            fragment_shader: Some(STARS_FRAGMENT_SHADER),
            cull_mode: vk::CullModeFlags::NONE,
            layout,
            color_formats: &[SCENE_COLOUR_FORMAT],
            blend: Blend::Filter,
            depth: DepthUse::Tested,
        },
    )
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    /// Size Vulkan guarantees for push constants on every device.
    const GUARANTEED_PUSH_CONSTANT_SIZE: usize = 128;

    #[test]
    fn draw_constants_fit_in_the_guaranteed_push_constant_size() {
        assert!(size_of::<DrawConstants>() <= GUARANTEED_PUSH_CONSTANT_SIZE);
    }

    #[test]
    fn embedded_shaders_are_whole_spirv_words() {
        for shader in [
            TASK_SHADER,
            MESH_SHADER,
            FRAGMENT_SHADER,
            TRANSPARENT_SHADER,
            FULLSCREEN_SHADER,
            LIGHTING_SHADER,
        ] {
            assert!(ash::util::read_spv(&mut Cursor::new(shader)).is_ok());
        }
    }

    #[test]
    fn the_sets_of_the_layout_are_the_ones_the_shaders_name() {
        let mut sets = [FRAME_SET, GEOMETRY_SET, BATCH_SET];
        sets.sort_unstable();
        assert_eq!(sets, [0, 1, 2]);
        assert_eq!(sets.len(), SET_COUNT);
    }
}
