//! The renderer: owns every GPU resource and draws frames.

use std::ops::Range;
use std::sync::Arc;
use std::time::Instant;

use ash::vk;
use coriolis_core::encoded_texture::EncodedTexture;
use coriolis_core::image::Image;
use coriolis_core::math::{Mat4, Vec3};
use coriolis_core::texture::{MipChain, TextureRole};
use coriolis_geometry::DetailedMesh;
use egui_ash_renderer::allocator::GpuAllocator;
use egui_ash_renderer::{DynamicRendering, Options, RenderMode};
use gpu_allocator::MemoryLocation;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

use crate::acceleration::Acceleration;
use crate::atmosphere::SkyLights;
use crate::buffer::Buffer;
use crate::cascades::{DEFAULT_SHADOW_RESOLUTIONS, ShadowResolutions, ShadowSettings};
use crate::celestial::{CelestialSphere, CelestialUniforms, Star, StarVertex};
use crate::cluster_pipeline::{
    ClusterPipeline, DRAW_CONSTANT_STAGES, FrameImages, GeometryTables, Remembered,
};
use crate::culling::Frustum;
use crate::depth_pyramid::{DEPTH_READ_LAYOUT, DepthPyramid, PyramidPipeline};
use crate::detail::{DetailProjection, HYSTERESIS};
use crate::error::RenderError;
use crate::exposure::{ExposureFigures, Picture};
use crate::fade::UNKNOWN_STATE;
use crate::gbuffer::{GBuffer, GEOMETRY_IMAGE_COUNT};
use crate::gpu::{DEPTH_FORMAT, DeviceInfo, ENVIRONMENT_BRDF_FORMAT, Gpu, IMAGE_FORMAT};
use crate::image_target::ImageTarget;
use crate::interface::{
    BATCH_SET, COUNTER_CLUSTERS_DRAWN, COUNTER_CLUSTERS_FACING_AWAY, COUNTER_CLUSTERS_HIDDEN,
    COUNTER_CLUSTERS_OUT_OF_VIEW, COUNTER_COUNT, COUNTER_LIGHTS_LEFT_OUT,
    COUNTER_MOST_LIGHTS_IN_CELL, COUNTER_OBJECTS_AT_LEVEL, COUNTER_OBJECTS_FADING,
    COUNTER_OBJECTS_LEFT, COUNTER_OBJECTS_VANISHED, COUNTER_PROBE_LAMPS_LEFT_OUT,
    COUNTER_PROBES_OFF, COUNTER_PROBES_WAITING, COUNTER_TRIANGLES_DRAWN, DRAW_IS_EARLY,
    DRAW_KEEPS_LEVELS, DRAW_MOVES, DRAW_REMEMBERS, DrawConstants, FRAME_SET, FrameUniforms,
    GEOMETRY_SET, InstanceRecord, LightRecord, MAX_DETAIL_LEVELS, MAX_MATERIALS, MAX_TEXTURES,
    MaterialRecord, MotionRecord, RunRecord, VIEW_BASE_COLOUR, VIEW_CLUSTERS, VIEW_EMISSIVE,
    VIEW_INDIRECT_LIGHT, VIEW_LAYERS, VIEW_LIGHT_COMPLEXITY, VIEW_LIGHTING_ONLY, VIEW_LIT,
    VIEW_LODS, VIEW_METAL, VIEW_MOTION_VECTORS, VIEW_OBJECTS, VIEW_OCCLUSION, VIEW_OVERDRAW,
    VIEW_REFLECTIONS, VIEW_ROUGHNESS, VIEW_SHADOW_CASCADES, VIEW_SKY_OCCLUSION, VIEW_TEXEL_DENSITY,
    VIEW_UNLIT, VIEW_WORLD_NORMAL,
};
use crate::light_grid::{FIRST_SLICE_END, LightGrid, slices_per_log};
use crate::light_shadow_maps::{Casters, LightShadowFrame, LightShadowMaps};
use crate::light_shadows::LightShadowSettings;
use crate::lights::{Light, LightFigures, LightGridFigures};
use crate::line_pipeline::{LineConstants, LinePipeline, LineVertex, MAX_LINES, VERTICES_PER_LINE};
use crate::material::MaterialTable;
use crate::occlusion::{GridSize, ScreenProjection};
use crate::pipeline::FAR_DEPTH;
use crate::post::{Post, SCENE_COLOUR_TO_POST};
use crate::probe_lamps::bouncing_lamps;
use crate::probes::{
    IndirectLightFigures, IndirectLightSettings, ProbeSample, ProbeViews, ProbeWork, Probes,
};
use crate::projection::{clip_from_view, pixels_as_f32, view_from_camera_relative_world};
use crate::scene::{
    Batch, BatchKind, Geometry, Instance, MISSING_TEXTURE, MeshHandle, TextureHandle, Totals,
    table_place,
};
use crate::shading::{
    DIELECTRIC_REFLECTANCE, DISC_WIDENING, DISC_WIDENING_BIAS, FOLIAGE_SCATTER_ALPHA, FOLIAGE_WRAP,
    FRESNEL_EXPONENT, LIGHT_COMPLEXITY_RAMP, LIGHT_DISTANCE_BIAS, MAX_FILTER_ALPHA_SQUARED,
    MIN_COSINE, MIN_ROUGHNESS, OVERDRAW_RAMP, PIXEL_FILTER_VARIANCE, environment_brdf_table,
    f16_bits,
};
use crate::shadow::{ShadowBatch, ShadowFrame, ShadowMaps, ShadowPass};
use crate::sky::{Sky, SkyUniforms};
use crate::sky_occlusion::{SkyOcclusion, SkyOcclusionSettings};
use crate::swapchain::{Swapchain, Target, is_srgb, surface_format};
use crate::temporal::TemporalAaSettings;
use crate::temporal_aa::{FrameMotion, TemporalAa};
use crate::texture::{
    DEPTH_STAGES, GpuImage, ImageDescription, ImageKind, ImagePart, LayoutChange, change_layout,
    subresource_range, upload_image, upload_texture,
};
use crate::timing::{Mark, PassTimer, PassTimes};
use crate::transparency::{TransparentRuns, farthest_first};
use crate::vanishing::Vanishing;

/// Number of frames the CPU may prepare while the GPU is still drawing.
pub(crate) const FRAMES_IN_FLIGHT: usize = 2;

/// Smallest and largest depth values the viewport writes: the whole range
/// of the depth buffer.
pub(crate) const DEPTH_RANGE: (f32, f32) = (0.0, 1.0);

/// Distance of the near clipping plane, in metres.
pub(crate) const NEAR_PLANE: f32 = 0.05;

/// Most instances that may move in one frame: the characters of a raid,
/// each made of a few meshes.
pub(crate) const MAX_MOVING_INSTANCES: usize = 1024;

/// Most runs of clusters that draw the moving instances of one frame.
const MAX_MOVING_RUNS: usize = 8192;

/// Number of counters the shaders add to.
const COUNTER_SLOTS: usize = COUNTER_COUNT as usize;

/// Size of the counters, in bytes.
const COUNTERS_BYTES: usize = size_of::<[u32; COUNTER_SLOTS]>();

/// Stages that work with the counters outside the task shaders: clearing
/// them and copying them.
const TRANSFER: vk::PipelineStageFlags = vk::PipelineStageFlags::TRANSFER;

/// The stages whose shaders add to the counters of a frame: the task
/// shaders, and the pass that fills the light grid.
const COUNTING_STAGES: vk::PipelineStageFlags = vk::PipelineStageFlags::from_raw(
    vk::PipelineStageFlags::TASK_SHADER_EXT.as_raw()
        | vk::PipelineStageFlags::COMPUTE_SHADER.as_raw(),
);

/// Prepares to draw the overlay with `gpu` in `color_format`.
fn create_overlay(
    gpu: &Gpu,
    color_format: vk::Format,
) -> Result<egui_ash_renderer::Renderer<GpuAllocator>, RenderError> {
    Ok(egui_ash_renderer::Renderer::with_gpu_allocator(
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
    )?)
}

/// How the renderer draws, in the words of a flight report.
const DESCRIPTION: &str = "clusters of triangles through mesh shaders, culled by the graphics \
                           card when out of view, facing away or hidden behind what the \
                           previous frame showed, in two passes around a pyramid of depths, \
                           each object at the level of detail the graphics card chose for it, \
                           cross-faded from one level to the next, small distant objects left \
                           out; deferred: the standard material written to a G-buffer, then \
                           lit once per pixel by the sun, the moon, the computed sky and \
                           the point and spot lights its cell of a clustered light grid \
                           lists, the nearest of those that cast shadowed by a map of their \
                           own, a cube for a point light, the scenery's shadow of an \
                           immobile light kept until something changes and what moves drawn \
                           over a copy each frame, the brighter of the sun and the moon \
                           shadowed by four fine \
                           cascades and a far one drawn over four frames, its casters chosen \
                           by the graphics card, and by contact shadows, the light of the \
                           sky and what it, the sun, the moon, the point and spot lights and \
                           the surfaces that glow bounce read from four nested grids of probes \
                           around the camera, updated by hardware ray tracing within a \
                           ceiling of rays a frame, darkened at contact by how much of the \
                           sky each pixel sees within a metre, traced at half resolution and \
                           smoothed by a blur that depth and normals stop, the reflections of \
                           what is around read from the same probes, a blur of the surfaces \
                           they see and the sky where they see it open, leaves lit from \
                           behind too, seen through the haze of the atmosphere; then glass, one draw per object from the farthest \
                           to the nearest, filtering what is behind it; then smoothed over \
                           time, each frame drawn from a camera shifted by a fraction of a \
                           pixel along a cycle of 16 and mixed with the frames before it, \
                           found where each surface was, its history held to the colours \
                           around each pixel, or for a still pixel to how much it varies \
                           from frame to frame when that is wider, and lightly sharpened; \
                           then exposed around a \
                           base that follows the light, the eye adapting far towards light \
                           and little towards darkness and measuring the lit part of the \
                           picture at night, with Unreal's Standard bloom held below a \
                           ceiling and filmic tone mapping (step 10, second branch)";

/// Number of texels along each side of the table of the environment BRDF.
const ENVIRONMENT_BRDF_SIZE: u32 = 32;

/// Directions sampled per texel to build the table of the environment
/// BRDF.
const ENVIRONMENT_BRDF_SAMPLES: u32 = 128;

/// The colour map the moon is drawn with until the program gives its own:
/// plain white, whose mean albedo is one.
const PLAIN_MOON_MAP: [u8; 4] = [u8::MAX; 4];

/// Texels per metre the texel-density view calls ideal until the program
/// says otherwise, as Unreal's default.
const DEFAULT_TEXEL_DENSITY_TARGET: f32 = 1024.0;

/// Size of what the centre of the screen reports, in bytes.
const AIMED_BYTES: usize = size_of::<u64>();

/// The bits of the place of an instance in what the centre of the screen
/// reports.
const AIMED_PLACE_MASK: u64 = (1 << u32::BITS) - 1;

/// Number of vertices of the triangle that covers the screen.
const FULLSCREEN_VERTEX_COUNT: u32 = 3;

/// The value every image of the G-buffer and the scene colour start a frame
/// with: nothing drawn, no light.
const CLEAR_GEOMETRY: vk::ClearValue = vk::ClearValue {
    color: vk::ClearColorValue { float32: [0.0; 4] },
};

/// Number of levels of detail the figures count objects at.
pub const DETAIL_LEVEL_COUNT: usize = MAX_DETAIL_LEVELS as usize;

/// Number of states that keep the level of detail each instance showed:
/// one read by a frame, one written for the next.
const LEVEL_STATE_COPIES: usize = 2;

/// Number of passes that draw a batch that remembers what was visible: the
/// early one and the late one.
const REMEMBERING_PASS_COUNT: u64 = 2;

/// Accesses of the task shaders to what a batch remembers.
const REMEMBERED_ACCESS: vk::AccessFlags = vk::AccessFlags::from_raw(
    vk::AccessFlags::SHADER_READ.as_raw() | vk::AccessFlags::SHADER_WRITE.as_raw(),
);

/// Swapchain image just acquired, about to be drawn to by a pass that
/// loads what it holds (`begin_fullscreen`).
const TARGET_TO_DRAWABLE: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::UNDEFINED,
    new_layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
    source_access: vk::AccessFlags::empty(),
    destination_access: ATTACHMENT_LOADED_AND_WRITTEN,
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

/// Accesses of a pass that loads a colour attachment and writes it, as
/// every pass begun by `begin_fullscreen` does.
const ATTACHMENT_LOADED_AND_WRITTEN: vk::AccessFlags = vk::AccessFlags::from_raw(
    vk::AccessFlags::COLOR_ATTACHMENT_READ.as_raw()
        | vk::AccessFlags::COLOR_ATTACHMENT_WRITE.as_raw(),
);

/// Image of a renderer without a window, about to be drawn to: its
/// previous picture is discarded once any copy of it is done.
const IMAGE_TO_DRAWABLE: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::UNDEFINED,
    new_layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
    source_access: vk::AccessFlags::empty(),
    destination_access: ATTACHMENT_LOADED_AND_WRITTEN,
    source_stage: vk::PipelineStageFlags::TRANSFER,
    destination_stage: vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
};

/// Image of a renderer without a window, fully drawn, about to be copied
/// for the CPU to read.
const IMAGE_TO_READABLE: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
    new_layout: vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
    source_access: vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
    destination_access: vk::AccessFlags::TRANSFER_READ,
    source_stage: vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
    destination_stage: vk::PipelineStageFlags::TRANSFER,
};

/// Image of the G-buffer or scene colour whose previous content is
/// discarded once the previous frame is done reading it, about to be drawn
/// to.
const GEOMETRY_TO_DRAWABLE: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::UNDEFINED,
    new_layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
    source_access: vk::AccessFlags::empty(),
    destination_access: vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
    source_stage: vk::PipelineStageFlags::FRAGMENT_SHADER,
    destination_stage: vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
};

/// Image of the G-buffer drawn by the geometry passes, about to be read by
/// the lighting pass.
const GEOMETRY_TO_READABLE: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
    new_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
    source_access: vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
    destination_access: vk::AccessFlags::SHADER_READ,
    source_stage: vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
    destination_stage: LIGHTING_READERS,
};

/// Stages that read what the geometry passes leave: the passes of sky
/// occlusion and the lighting pass.
const LIGHTING_READERS: vk::PipelineStageFlags = vk::PipelineStageFlags::from_raw(
    vk::PipelineStageFlags::COMPUTE_SHADER.as_raw()
        | vk::PipelineStageFlags::FRAGMENT_SHADER.as_raw(),
);

/// Scene colour holding the light emitted, about to have the light
/// reflected added to it.
const SCENE_COLOUR_TO_BLENDED: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
    new_layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
    source_access: vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
    destination_access: ATTACHMENT_LOADED_AND_WRITTEN,
    source_stage: vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
    destination_stage: vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
};

/// Depth buffer the geometry passes left, about to be read by the lighting
/// pass, then tested, never written, by the stars and what is seen through.
const DEPTH_TO_LIGHTING: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
    new_layout: DEPTH_READ_LAYOUT,
    source_access: vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE,
    destination_access: vk::AccessFlags::from_raw(
        vk::AccessFlags::SHADER_READ.as_raw()
            | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_READ.as_raw(),
    ),
    source_stage: DEPTH_STAGES,
    destination_stage: vk::PipelineStageFlags::from_raw(
        LIGHTING_READERS.as_raw() | DEPTH_STAGES.as_raw(),
    ),
};

/// Depth buffer the lighting pass and the temporal anti-aliasing read,
/// about to test the debug lines.
const DEPTH_AFTER_LIGHTING: LayoutChange = LayoutChange {
    old_layout: DEPTH_READ_LAYOUT,
    new_layout: vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
    source_access: vk::AccessFlags::empty(),
    destination_access: vk::AccessFlags::from_raw(
        vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_READ.as_raw()
            | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE.as_raw(),
    ),
    source_stage: LIGHTING_READERS,
    destination_stage: DEPTH_STAGES,
};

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

impl SurfaceSize {
    /// Width divided by height.
    #[must_use]
    pub fn aspect_ratio(self) -> f32 {
        pixels_as_f32(self.width) / pixels_as_f32(self.height)
    }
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

/// What the scene is drawn as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DebugView {
    /// As it is: each surface with its material, lit.
    #[default]
    Lit,
    /// Each cluster of triangles in a colour of its own, the same from
    /// frame to frame and for every copy of a mesh, lit.
    Clusters,
    /// Each instance in a colour of its own, lit.
    Objects,
    /// Each instance in the colour of the level of detail it is drawn at,
    /// as Unreal's LOD Coloration: white for the full model, then red,
    /// green, blue, yellow, magenta, cyan and orange; lit.
    Lods,
    /// Each surface in the colour of what it is made of. The renderer
    /// knows no surface type: the program gives it the scene with its
    /// materials tinted that way while this view is chosen, and it is
    /// drawn as the lit view is.
    Surfaces,
    /// The base colour of each surface, without light, as Unreal's Buffer
    /// Visualization shows it.
    BaseColour,
    /// The normal of each surface in the axes of the world, the normal map
    /// applied, each component from -1..1 shown as 0..1.
    WorldNormal,
    /// The roughness of each surface, in grey: black is a mirror.
    Roughness,
    /// The metal of each surface, in grey: white is metal.
    Metal,
    /// The ambient occlusion of each surface, in grey: black is fully
    /// occluded.
    Occlusion,
    /// The light each surface emits, alone.
    Emissive,
    /// The light alone: every surface a neutral grey and not metal, its
    /// normals and roughness kept, as Unreal's Lighting Only.
    LightingOnly,
    /// The base colour and the light emitted, without the light received.
    Unlit,
    /// How many texels of its base colour map each surface shows per
    /// metre against the target: blue an octave or more under, green on
    /// it, red an octave or more above, with a checker of the texels; grey
    /// without a map. Unlit.
    TexelDensity,
    /// The share of each layer of a layered material, its height included:
    /// the first in red, the second in green, the third in blue; every
    /// other surface grey. Lit.
    Layers,
    /// How many times each pixel was drawn, as Unreal's Quad Overdraw:
    /// black for none, dark blue for once, then green, yellow, red, and
    /// white for five times or more. Leaves and panes one behind the other
    /// show hot.
    Overdraw,
    /// How much of the sky each surface sees, in grey: white where it sees
    /// the whole sky, black where it sees none, as Unreal's Ambient
    /// Occlusion visualisation. What darkens the light of the sky.
    SkyOcclusion,
    /// Each surface tinted by the cascade of the shadows of the sun and the
    /// moon it reads, as Unreal's Shadow Cascades: red, green, blue and
    /// yellow from the nearest fine cascade, magenta for the far one,
    /// blended where two meet; untinted beyond them. Lit.
    ShadowCascades,
    /// How many point and spot lights reach each surface, as Unreal's
    /// Light Complexity: black for none, then dark blue, blue, green,
    /// yellow, orange, red, purple and pink to near white for ten or more.
    LightComplexity,
    /// How each pixel moved since the previous frame, as Unreal's velocity
    /// visualisation: black where it stands still, a colour per direction,
    /// brighter the farther it moved, at its brightest from 8 pixels. The
    /// sky moves by the turn of the camera. Drawn without the temporal
    /// anti-aliasing.
    MotionVectors,
    /// The light of the sky and of what bounces alone, as the probes of
    /// indirect light give it to a white surface, as Unreal's Lumen Global
    /// Illumination view: where a room is lit by the sky through its
    /// windows and by the floor the sun lands on, and where light leaks.
    IndirectLight,
    /// What each surface reflects from around it alone, of the sky and of
    /// what the probes of indirect light see, blurred by its roughness,
    /// before the surface dims or tints it, as Unreal's Reflections view.
    Reflections,
    /// The scene lit, each probe of indirect light drawn as a small sphere
    /// lit by what it receives, as Unreal's visualisation of a Volumetric
    /// Lightmap: its rim red, green, blue or yellow by its grid, from the
    /// finest; magenta for a probe turned off, inside something.
    Probes,
}

impl DebugView {
    /// Whether the view shows light, which is exposed, bloomed and tone
    /// mapped as in game; the views of data show their values as they are,
    /// and the overdraw view its counts.
    #[must_use]
    pub fn shows_light(self) -> bool {
        match self {
            Self::Lit
            | Self::Clusters
            | Self::Objects
            | Self::Lods
            | Self::Surfaces
            | Self::Emissive
            | Self::LightingOnly
            | Self::Layers
            | Self::ShadowCascades
            | Self::IndirectLight
            | Self::Reflections
            | Self::Probes => true,
            Self::BaseColour
            | Self::WorldNormal
            | Self::Roughness
            | Self::Metal
            | Self::Occlusion
            | Self::Unlit
            | Self::TexelDensity
            | Self::Overdraw
            | Self::SkyOcclusion
            | Self::LightComplexity
            | Self::MotionVectors => false,
        }
    }

    /// Every view, in the order a list shows them.
    pub const ALL: [Self; 23] = [
        Self::Lit,
        Self::Clusters,
        Self::Objects,
        Self::Lods,
        Self::Surfaces,
        Self::BaseColour,
        Self::WorldNormal,
        Self::Roughness,
        Self::Metal,
        Self::Occlusion,
        Self::Emissive,
        Self::LightingOnly,
        Self::Unlit,
        Self::TexelDensity,
        Self::Layers,
        Self::Overdraw,
        Self::SkyOcclusion,
        Self::ShadowCascades,
        Self::LightComplexity,
        Self::MotionVectors,
        Self::IndirectLight,
        Self::Reflections,
        Self::Probes,
    ];

    /// The name of the view in the debug panel and in data files.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Lit => "lit",
            Self::Clusters => "clusters",
            Self::Objects => "objects",
            Self::Lods => "lods",
            Self::Surfaces => "surfaces",
            Self::BaseColour => "base_colour",
            Self::WorldNormal => "world_normal",
            Self::Roughness => "roughness",
            Self::Metal => "metal",
            Self::Occlusion => "occlusion",
            Self::Emissive => "emissive",
            Self::LightingOnly => "lighting_only",
            Self::Unlit => "unlit",
            Self::TexelDensity => "texel_density",
            Self::Layers => "layers",
            Self::Overdraw => "overdraw",
            Self::SkyOcclusion => "sky_occlusion",
            Self::ShadowCascades => "shadow_cascades",
            Self::LightComplexity => "light_complexity",
            Self::MotionVectors => "motion_vectors",
            Self::IndirectLight => "indirect_light",
            Self::Reflections => "reflections",
            Self::Probes => "probes",
        }
    }

    /// The view of that name, if there is one.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|view| view.name() == name)
    }

    /// The view as the shaders name it.
    fn mode(self) -> u32 {
        match self {
            Self::Lit | Self::Surfaces | Self::Probes => VIEW_LIT,
            Self::Clusters => VIEW_CLUSTERS,
            Self::Objects => VIEW_OBJECTS,
            Self::Lods => VIEW_LODS,
            Self::BaseColour => VIEW_BASE_COLOUR,
            Self::WorldNormal => VIEW_WORLD_NORMAL,
            Self::Roughness => VIEW_ROUGHNESS,
            Self::Metal => VIEW_METAL,
            Self::Occlusion => VIEW_OCCLUSION,
            Self::Emissive => VIEW_EMISSIVE,
            Self::LightingOnly => VIEW_LIGHTING_ONLY,
            Self::Unlit => VIEW_UNLIT,
            Self::TexelDensity => VIEW_TEXEL_DENSITY,
            Self::Layers => VIEW_LAYERS,
            Self::Overdraw => VIEW_OVERDRAW,
            Self::SkyOcclusion => VIEW_SKY_OCCLUSION,
            Self::ShadowCascades => VIEW_SHADOW_CASCADES,
            Self::LightComplexity => VIEW_LIGHT_COMPLEXITY,
            Self::MotionVectors => VIEW_MOTION_VECTORS,
            Self::IndirectLight => VIEW_INDIRECT_LIGHT,
            Self::Reflections => VIEW_REFLECTIONS,
        }
    }
}

/// What the graphics card left out of a frame and what it drew, as its
/// shaders counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CullingFigures {
    /// Number of instances at least partly in view and not hidden behind
    /// something else.
    pub objects_left: u64,
    /// Number of clusters left out because out of view.
    pub clusters_out_of_view: u64,
    /// Number of clusters left out because seen from behind.
    pub clusters_facing_away: u64,
    /// Number of clusters left out because hidden behind something else.
    pub clusters_hidden: u64,
    /// Number of clusters drawn.
    pub clusters_drawn: u64,
    /// Number of triangles of the clusters drawn.
    pub triangles_drawn: u64,
    /// Number of instances left after culling, at each level of detail
    /// they are drawn at, the full one first. An instance that fades counts
    /// at the level it goes to.
    pub objects_at_level: [u64; DETAIL_LEVEL_COUNT],
    /// Number of instances left after culling that fade between two
    /// levels of detail.
    pub objects_fading: u64,
    /// Number of instances in view left out because they look too small.
    pub objects_vanished: u64,
}

/// What drawing the scene of one frame took. The debug lines and the
/// overlay are not counted.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FrameFigures {
    /// Number of draw calls.
    pub draw_calls: u64,
    /// Number of instances in the scene, the moving ones included.
    pub objects: u64,
    /// Number of clusters of those instances, each at its full level of
    /// detail.
    pub clusters: u64,
    /// Number of triangles of those clusters.
    pub triangles: u64,
    /// What the graphics card left out and drew, when it was asked to
    /// count.
    pub culling: Option<CullingFigures>,
    /// The instance whose surface covers the centre of the screen, as its
    /// place in the list last given to [`Renderer::set_scene`]; none when
    /// the sky is there or something that moves. Read back from a frame a
    /// couple of frames earlier, like the counts; none until the first
    /// frame after a new scene comes back.
    pub aimed_instance: Option<usize>,
    /// The exposure of a recent frame, read back like the counts; none
    /// until the first frame comes back.
    pub exposure: Option<ExposureFigures>,
    /// What the graphics card took over the passes whose cost is followed,
    /// timed and read back with the counts; none when it was not asked to
    /// count or has no timestamps.
    pub pass_times: Option<PassTimes>,
    /// The point and spot lights of the frame and what became of them.
    pub lights: LightFigures,
    /// What became of the probes of indirect light; what the graphics
    /// card counted and measured is read back like the counts.
    pub indirect_light: IndirectLightFigures,
}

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

/// How detailed the scene is drawn, and what is left out of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetailSettings {
    /// How many pixels a level of detail may differ from the full model on
    /// screen: the larger, the nearer objects go to lighter levels.
    pub level_threshold: f32,
    /// How long an object cross-fades between two levels, in seconds; at
    /// zero every object changes level at once.
    pub fade_time: f32,
    /// What leaves out objects that look small, as the server said; none
    /// leaves nothing out.
    pub vanishing: Option<Vanishing>,
}

/// Everything drawn in one frame, besides the scene given to
/// [`Renderer::set_scene`].
pub struct Frame<'a> {
    /// Where the scene is seen from.
    pub camera: Camera,
    /// The sun and the moon, which light the scene and its sky through the
    /// atmosphere.
    pub sky: SkyLights,
    /// The turn of the stars and the phase of the moon.
    pub celestial: CelestialSphere,
    /// How the light becomes the picture.
    pub picture: Picture,
    /// How much of the sky each pixel sees is traced and smoothed.
    pub sky_occlusion: SkyOcclusionSettings,
    /// How the probes of indirect light are placed, traced and mixed.
    pub indirect_light: IndirectLightSettings,
    /// The points whose light of the probes the frame measures, at most
    /// [`crate::PROBE_SAMPLE_LIMIT`]; those past it are left out.
    pub probe_samples: &'a [ProbeSample],
    /// The instances that move: they are placed anew each frame.
    pub moving: &'a [Instance],
    /// The point and spot lights that move, or that the program places
    /// anew each frame, besides the immobile ones given to
    /// [`Renderer::set_lights`].
    pub moving_lights: &'a [Light],
    /// The debug lines to draw.
    pub lines: &'a [Line],
    /// The debug interface drawn on top, if any.
    pub overlay: Option<DebugOverlay>,
    /// What the scene is drawn as.
    pub view: DebugView,
    /// How detailed the scene is drawn, and what is left out of it.
    pub detail: DetailSettings,
    /// How the sun and the moon cast shadows, as the server says.
    pub shadows: ShadowSettings,
    /// How many point and spot lights cast shadows and how those are read,
    /// as the server says.
    pub light_shadows: LightShadowSettings,
    /// Whether the graphics card counts what it leaves out and draws.
    /// Counting has a cost: it is asked for while the figures are looked
    /// at, not in normal play.
    pub counts_culling: bool,
    /// Whether what is drawn stays what the latest frame that did not ask
    /// for this saw: the graphics card keeps judging from where the camera
    /// was then, against what was drawn then, and each object keeps the
    /// level of detail it showed and what was left out as too small stays
    /// out, while the scene is drawn from the camera of this frame. A
    /// development tool, to fly around what was left out.
    pub freezes_culling: bool,
    /// How each frame is mixed with the ones before it, as the server
    /// says; `None` turns the temporal anti-aliasing off, to compare, and
    /// what changes from frame to frame for it then stands still.
    pub temporal_aa: Option<TemporalAaSettings>,
}

/// One of the two passes that draw the scene.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pass {
    /// Draws what is remembered as visible in the previous frame.
    Early,
    /// Judges everything against what the early pass drew, draws what is
    /// visible and not drawn yet, and remembers what is visible.
    Late,
}

/// Where culling judges from, and the depth buffer whose pyramid of depths
/// it judges against.
#[derive(Debug, Clone, Copy, PartialEq)]
struct CullingView {
    /// Where the viewpoint is in the world.
    position: Vec3,
    /// Takes positions relative to the viewpoint to its clip space.
    clip_from_viewpoint_relative: Mat4,
    /// Size of the depth buffer.
    depth_size: GridSize,
    /// How the error of a level of detail becomes pixels.
    detail: DetailProjection,
}

/// The geometry of every mesh in graphics memory.
struct GeometryBuffers {
    vertices: Buffer,
    cluster_vertices: Buffer,
    cluster_triangles: Buffer,
    clusters: Buffer,
}

impl GeometryBuffers {
    fn new(
        gpu: &Arc<Gpu>,
        upload_pool: vk::CommandPool,
        geometry: &Geometry,
    ) -> Result<Self, RenderError> {
        let table = |name: &str, bytes: &[u8]| {
            Buffer::device_local(
                gpu,
                upload_pool,
                name,
                bytes,
                vk::BufferUsageFlags::STORAGE_BUFFER,
            )
        };
        Ok(Self {
            vertices: table("vertices", bytemuck::cast_slice(&geometry.vertices))?,
            cluster_vertices: table(
                "cluster vertices",
                bytemuck::cast_slice(&geometry.cluster_vertices),
            )?,
            cluster_triangles: table(
                "cluster triangles",
                bytemuck::cast_slice(&geometry.cluster_triangles),
            )?,
            clusters: table("clusters", bytemuck::cast_slice(&geometry.clusters))?,
        })
    }

    fn tables(&self) -> GeometryTables {
        GeometryTables {
            vertices: self.vertices.handle(),
            cluster_vertices: self.cluster_vertices.handle(),
            cluster_triangles: self.cluster_triangles.handle(),
            clusters: self.clusters.handle(),
        }
    }
}

/// The instances of the scene in graphics memory.
struct SceneBatch {
    _instances: Buffer,
    /// The runs, and what they remember from one frame to the next, kept
    /// together: a scene that changes the instances but not their runs
    /// keeps them.
    remembered: RememberedRuns,
    /// Number of the runs the geometry passes draw: those of the opaque
    /// instances.
    run_count: u32,
    /// The runs of each instance seen through.
    transparent: Vec<TransparentRuns>,
    totals: Totals,
}

/// The runs of the scene in graphics memory, with what they remember from
/// one frame to the next.
struct RememberedRuns {
    /// The runs as the CPU drew them up, to tell whether a new scene has
    /// the same.
    runs: Vec<RunRecord>,
    /// The same in graphics memory.
    runs_table: Buffer,
    /// Which clusters of each run were visible in the previous frame.
    visibility: Buffer,
    /// The level of detail each instance showed.
    levels: Buffer,
}

/// One draw call of an instance seen through.
#[derive(Clone, Copy)]
struct TransparentDraw {
    /// The set of its batch.
    set: vk::DescriptorSet,
    /// Place of the first instance of its batch among the instances of
    /// both batches.
    instance_offset: u32,
    /// Its runs in the table of its batch.
    first_run: u32,
    run_count: u32,
    /// Whether it keeps the level of detail its instance shows for the
    /// next frame.
    keeps_levels: bool,
}

/// One batch to draw in a frame.
#[derive(Clone, Copy)]
struct BatchDraw {
    set: vk::DescriptorSet,
    /// Number of the runs the geometry passes draw, from the first.
    run_count: u32,
    /// Place of its first instance among the instances of both batches.
    instance_offset: u32,
    /// Whether the batch remembers which of its clusters were visible.
    remembers: bool,
    /// Whether its instances move, and it says where each was in the
    /// previous frame.
    moves: bool,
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
/// objects, its copy of the per-frame shader values and of the instances
/// that move, and the counters its shaders add to.
struct FrameSlot {
    gpu: Arc<Gpu>,
    pool: CommandPool,
    commands: vk::CommandBuffer,
    /// Signalled when the GPU has finished drawing this slot's last frame.
    drawn: vk::Fence,
    /// Signalled when the swapchain image for this slot can be drawn to.
    image_acquired: vk::Semaphore,
    uniforms: Buffer,
    /// The counters the shaders add to, in the graphics card's own memory:
    /// adding to memory the CPU reads would slow every frame down.
    counters: Buffer,
    /// Where the counters are copied once the frame is drawn, for the CPU
    /// to read.
    counted: Buffer,
    frame_set: vk::DescriptorSet,
    /// The materials of the frame: the scene's, then those of what moves.
    materials: Buffer,
    /// What the centre of the screen shows, in the graphics card's own
    /// memory.
    aimed: Buffer,
    /// Where it is copied once the frame is drawn, for the CPU to read.
    aimed_read: Buffer,
    /// The scene this slot's last frame drew, when what the centre of the
    /// screen showed is still to be read back.
    aimed_scene: Option<AimedScene>,
    moving_instances: Buffer,
    moving_runs: Buffer,
    /// Where each instance that moves was in the previous frame.
    moving_motions: Buffer,
    moving_set: vk::DescriptorSet,
    /// The ends of the debug lines of this slot's frame.
    line_vertices: Buffer,
    /// What this slot's last frame took, when its counters are still to be
    /// read back.
    awaited: Option<FrameFigures>,
    /// The timestamps of the passes of this slot's frames.
    timer: PassTimer,
    /// Overlay textures to release once this slot's last frame is drawn.
    overlay_textures_to_free: Vec<egui::TextureId>,
}

impl FrameSlot {
    fn new(gpu: &Arc<Gpu>, pipeline: &ClusterPipeline) -> Result<Self, RenderError> {
        let pool = CommandPool::new(gpu)?;
        let storage = vk::BufferUsageFlags::STORAGE_BUFFER;
        let uniforms = Buffer::cpu_writable(
            gpu,
            "frame uniforms",
            size_of::<FrameUniforms>(),
            vk::BufferUsageFlags::UNIFORM_BUFFER,
        )?;
        let counters = Buffer::new(
            gpu,
            "culling counters",
            COUNTERS_BYTES,
            storage | vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST,
            MemoryLocation::GpuOnly,
        )?;
        let counted = Buffer::cpu_readable(
            gpu,
            "culling counters read back",
            COUNTERS_BYTES,
            vk::BufferUsageFlags::TRANSFER_DST,
        )?;
        let materials = Buffer::cpu_writable(
            gpu,
            "frame materials",
            MAX_MATERIALS as usize * size_of::<MaterialRecord>(),
            storage,
        )?;
        let (aimed, aimed_read) = aimed_buffers(gpu)?;
        let frame_set = pipeline.create_frame_set(
            uniforms.handle(),
            counters.handle(),
            aimed.handle(),
            materials.handle(),
        )?;
        let (moving_instances, moving_runs, moving_motions, moving_set) =
            moving_tables(gpu, pipeline)?;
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
            counters,
            counted,
            frame_set,
            materials,
            aimed,
            aimed_read,
            aimed_scene: None,
            moving_instances,
            moving_runs,
            moving_motions,
            moving_set,
            line_vertices,
            awaited: None,
            timer: PassTimer::new(gpu)?,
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

    /// Reads which instance of the scene this slot's last frame showed at
    /// the centre of the screen, with the scene it drew. The GPU must be
    /// done with that frame.
    fn take_aimed(&mut self) -> Result<Option<(AimedScene, Option<usize>)>, RenderError> {
        let Some(scene) = self.aimed_scene.take() else {
            return Ok(None);
        };
        let word: u64 = bytemuck::pod_read_unaligned(self.aimed_read.read(AIMED_BYTES)?);
        Ok(Some((scene, aimed_place(word, scene.objects))))
    }

    /// Reads what the shaders of this slot's last frame counted, when they
    /// were asked to. The GPU must be done with that frame.
    fn take_counted(&mut self) -> Result<Option<FrameFigures>, RenderError> {
        let Some(mut figures) = self.awaited.take() else {
            return Ok(None);
        };
        let counted: [u32; COUNTER_SLOTS] =
            bytemuck::pod_read_unaligned(self.counted.read(COUNTERS_BYTES)?);
        let read = |place: u32| {
            usize::try_from(place)
                .ok()
                .and_then(|place| counted.get(place))
                .map_or(0, |count| u64::from(*count))
        };
        let mut objects_at_level = [0; DETAIL_LEVEL_COUNT];
        for (level, count) in (COUNTER_OBJECTS_AT_LEVEL..).zip(&mut objects_at_level) {
            *count = read(level);
        }
        figures.culling = Some(CullingFigures {
            objects_at_level,
            objects_fading: read(COUNTER_OBJECTS_FADING),
            objects_vanished: read(COUNTER_OBJECTS_VANISHED),
            objects_left: read(COUNTER_OBJECTS_LEFT),
            clusters_out_of_view: read(COUNTER_CLUSTERS_OUT_OF_VIEW),
            clusters_facing_away: read(COUNTER_CLUSTERS_FACING_AWAY),
            clusters_hidden: read(COUNTER_CLUSTERS_HIDDEN),
            clusters_drawn: read(COUNTER_CLUSTERS_DRAWN),
            triangles_drawn: read(COUNTER_TRIANGLES_DRAWN),
        });
        figures.lights.grid = Some(LightGridFigures {
            most_in_cell: read(COUNTER_MOST_LIGHTS_IN_CELL),
            left_out_of_cells: read(COUNTER_LIGHTS_LEFT_OUT),
        });
        figures.indirect_light.off = Some(read(COUNTER_PROBES_OFF));
        figures.indirect_light.waiting = Some(read(COUNTER_PROBES_WAITING));
        figures.indirect_light.lamps_left_out_of_cells = Some(read(COUNTER_PROBE_LAMPS_LEFT_OUT));
        figures.pass_times = self.timer.read()?;
        Ok(Some(figures))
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

/// The tables of the batch of what moves of one frame in flight: its
/// instances, its runs and where each instance was in the previous frame,
/// and the set that points to them.
fn moving_tables(
    gpu: &Arc<Gpu>,
    pipeline: &ClusterPipeline,
) -> Result<(Buffer, Buffer, Buffer, vk::DescriptorSet), RenderError> {
    let storage = vk::BufferUsageFlags::STORAGE_BUFFER;
    let instances = Buffer::cpu_writable(
        gpu,
        "moving instances",
        MAX_MOVING_INSTANCES * size_of::<InstanceRecord>(),
        storage,
    )?;
    let runs = Buffer::cpu_writable(
        gpu,
        "moving runs",
        MAX_MOVING_RUNS * size_of::<RunRecord>(),
        storage,
    )?;
    let motions = Buffer::cpu_writable(
        gpu,
        "moving motions",
        MAX_MOVING_INSTANCES * size_of::<MotionRecord>(),
        storage,
    )?;
    let set = pipeline.create_batch_set()?;
    // Instances that move have no place to remember from: all of them are
    // judged in the late pass, and they have no levels of detail.
    pipeline.write_batch(
        set,
        (instances.handle(), runs.handle()),
        None,
        Some(motions.handle()),
    );
    Ok((instances, runs, motions, set))
}

/// Where the shaders of a frame report what the centre of the screen
/// shows, in the graphics card's own memory, and where it is copied for the
/// CPU to read.
fn aimed_buffers(gpu: &Arc<Gpu>) -> Result<(Buffer, Buffer), RenderError> {
    let aimed = Buffer::new(
        gpu,
        "aimed at",
        AIMED_BYTES,
        vk::BufferUsageFlags::STORAGE_BUFFER
            | vk::BufferUsageFlags::TRANSFER_SRC
            | vk::BufferUsageFlags::TRANSFER_DST,
        MemoryLocation::GpuOnly,
    )?;
    let aimed_read = Buffer::cpu_readable(
        gpu,
        "aimed at read back",
        AIMED_BYTES,
        vk::BufferUsageFlags::TRANSFER_DST,
    )?;
    Ok((aimed, aimed_read))
}

/// What a frame draws with that belongs to its slot or to the scene.
#[derive(Clone, Copy)]
struct FrameResources {
    frame_set: vk::DescriptorSet,
    /// The counters of the frame and where they are copied for the CPU,
    /// when the frame counts.
    counters: Option<(vk::Buffer, vk::Buffer)>,
    /// What the centre of the screen shows and where it is copied for the
    /// CPU.
    aimed: (vk::Buffer, vk::Buffer),
    /// The batches to draw: the scene, then the moving instances.
    batches: [Option<BatchDraw>; 2],
    line_vertices: vk::Buffer,
    line_vertex_count: u32,
    /// What the debug lines are drawn through: the projection of the frame,
    /// without the shift of the camera for the temporal anti-aliasing, so
    /// that they stand still.
    clip_from_camera_relative: Mat4,
    /// Whether the culling is frozen: nothing is remembered and the
    /// pyramid of depths is not built again.
    is_frozen: bool,
    /// Whether the frame shows how many times each pixel was drawn: the
    /// counts are cleared before it and read at the end.
    shows_overdraw: bool,
    /// How much of the sky each pixel sees is traced and smoothed.
    sky_occlusion: SkyOcclusionSettings,
    /// How far the camera moved since the previous frame, when sky
    /// occlusion keeps the history that frame left.
    sky_history: Option<Vec3>,
    /// What the passes of the probes of indirect light do.
    probes: ProbeWork,
    /// Whether the frame draws the probes over the scene.
    shows_probes: bool,
    /// What it draws into the shadow maps.
    shadows: ShadowPass,
    /// Number of the point and spot lights it draws.
    light_count: u32,
    /// Which frame in flight it is.
    slot: usize,
}

/// What a frame draws that is worked out before the frame is begun.
struct FrameContent {
    /// The instances that move, as the shaders read them.
    moving: Batch,
    /// Their materials, after those of the scene.
    moving_materials: MaterialTable,
    line_vertices: Vec<LineVertex>,
    /// The projection the scene is drawn through, the camera shifted for
    /// the temporal anti-aliasing.
    clip_from_camera_relative: Mat4,
    /// Size of the images the frame is drawn into.
    extent: vk::Extent2D,
    /// Where culling judges from.
    culling: CullingView,
    /// Whether that is where an earlier frame saw the scene from.
    is_frozen: bool,
    /// Which word of each instance the frame reads the level it showed
    /// from.
    level_parity: u32,
    /// The time of the frame, in seconds, from the creation of the
    /// renderer: what fades are timed with.
    now: f32,
    /// Where it is drawn from and where its surfaces were in the frame
    /// before.
    motion: FrameMotion,
}

/// What a frame is drawn to, besides the image shown.
#[derive(Clone, Copy)]
struct Surface {
    extent: vk::Extent2D,
    /// The depth buffer and its view.
    depth: (vk::Image, vk::ImageView),
    /// The images of the G-buffer and the scene colour, in the order of
    /// the outputs of the geometry passes.
    geometry_images: [vk::Image; GEOMETRY_IMAGE_COUNT],
    /// Views of the same.
    geometry_views: [vk::ImageView; GEOMETRY_IMAGE_COUNT],
    /// The count of how many times each pixel was drawn.
    overdraw: vk::Buffer,
}

impl Surface {
    /// The scene colour and its view.
    fn scene_colour(&self) -> (vk::Image, vk::ImageView) {
        let last = GEOMETRY_IMAGE_COUNT - 1;
        (self.geometry_images[last], self.geometry_views[last])
    }
}

/// The sky, the plain map of the moon and the table of the environment
/// BRDF, written in the frame sets of `frames`. Blocks until the copies
/// are done.
fn create_environment(
    gpu: &Arc<Gpu>,
    upload_pool: vk::CommandPool,
    pipeline: &ClusterPipeline,
    frames: &[FrameSlot],
) -> Result<(Sky, GpuImage, GpuImage), RenderError> {
    let environment_brdf = upload_environment_brdf(gpu, upload_pool)?;
    let frame_uniforms: Vec<vk::Buffer> =
        frames.iter().map(|slot| slot.uniforms.handle()).collect();
    let sky = Sky::new(gpu, upload_pool, &frame_uniforms)?;
    let moon_map = upload_plain_moon_map(gpu, upload_pool)?;
    for slot in frames {
        pipeline.write_environment(slot.frame_set, sky.views(), environment_brdf.view());
        pipeline.write_moon(slot.frame_set, moon_map.view());
    }
    Ok((sky, moon_map, environment_brdf))
}

/// Builds the table of the environment BRDF and copies it to graphics
/// memory. Blocks until the copy is done.
fn upload_environment_brdf(
    gpu: &Arc<Gpu>,
    upload_pool: vk::CommandPool,
) -> Result<GpuImage, RenderError> {
    let texels: Vec<u16> = environment_brdf_table(ENVIRONMENT_BRDF_SIZE, ENVIRONMENT_BRDF_SAMPLES)
        .into_iter()
        .flat_map(|[scale, bias]| [f16_bits(scale), f16_bits(bias)])
        .collect();
    let extent = vk::Extent2D {
        width: ENVIRONMENT_BRDF_SIZE,
        height: ENVIRONMENT_BRDF_SIZE,
    };
    upload_image(
        gpu,
        upload_pool,
        &ImageDescription {
            name: "environment BRDF",
            format: ENVIRONMENT_BRDF_FORMAT,
            extent,
            mip_levels: 1,
            usage: vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST,
            aspect: vk::ImageAspectFlags::COLOR,
            kind: ImageKind::Flat,
        },
        &[ImagePart {
            level: 0,
            layer: 0,
            extent,
            texels: bytemuck::cast_slice(&texels),
        }],
    )
}

/// What the centre of the screen reported by a frame is read against: the
/// scene that frame drew.
#[derive(Clone, Copy)]
struct AimedScene {
    /// Which scene it was, counted by [`Renderer::set_scene`].
    generation: u64,
    /// Number of its instances: the instances that move come after them.
    objects: u64,
}

/// The place in the scene of the instance the centre of the screen
/// reported, from the word the shaders left and the number of instances of
/// the scene: none when nothing was drawn there, or something that moves.
fn aimed_place(word: u64, scene_objects: u64) -> Option<usize> {
    let place = word & AIMED_PLACE_MASK;
    if word == 0 || place >= scene_objects {
        return None;
    }
    usize::try_from(place).ok()
}

/// Where the frames of a renderer go.
enum Output {
    /// They are shown in a window, through its swapchain once there is
    /// one: none while the window has no drawable area.
    Window(Option<Swapchain>),
    /// They are drawn into an image of the renderer's own, once it exists,
    /// for the program to read back.
    Image(Option<ImageTarget>),
}

/// The colour image one frame is drawn to.
#[derive(Clone, Copy)]
enum Destination {
    /// An image of the window's swapchain, shown once drawn.
    Window {
        swapchain: vk::SwapchainKHR,
        index: u32,
        target: Target,
    },
    /// The renderer's own image, kept to be read back.
    Image {
        image: vk::Image,
        view: vk::ImageView,
    },
}

impl Destination {
    /// The image and the view frames draw through.
    fn image_and_view(self) -> (vk::Image, vk::ImageView) {
        match self {
            Self::Window { target, .. } => (target.image, target.view),
            Self::Image { image, view } => (image, view),
        }
    }

    /// How the image is made ready to be drawn to, and then for what
    /// follows the frame.
    fn layout_changes(self) -> (LayoutChange, LayoutChange) {
        match self {
            Self::Window { .. } => (TARGET_TO_DRAWABLE, TARGET_TO_PRESENTABLE),
            Self::Image { .. } => (IMAGE_TO_DRAWABLE, IMAGE_TO_READABLE),
        }
    }
}

/// Draws a scene and a debug overlay into a window, or into an image that
/// is read back.
pub struct Renderer {
    // Fields are dropped in this order: everything that uses the device goes
    // before `gpu`, and the overlay, which shares the memory allocator, first.
    overlay: egui_ash_renderer::Renderer<GpuAllocator>,
    frames: Vec<FrameSlot>,
    next_frame: usize,
    /// The geometry of every mesh, in main memory.
    geometry: Geometry,
    /// The same in graphics memory, once there is a mesh.
    geometry_buffers: Option<GeometryBuffers>,
    /// Whether meshes were added since the geometry was last copied.
    geometry_is_stale: bool,
    geometry_set: vk::DescriptorSet,
    /// The instances of the scene, when it has any.
    scene: Option<SceneBatch>,
    /// The instances the scene was last set to, kept to list again what
    /// draws them when a mesh leaves the tables of the geometry.
    scene_instances: Vec<Instance>,
    /// Their materials, first among the materials of every frame.
    scene_materials: MaterialTable,
    /// Counts the scenes set so far: what the centre of the screen
    /// reported is only read against the scene it was drawn from.
    scene_generation: u64,
    scene_set: vk::DescriptorSet,
    /// Every texture, each at the place its handle names; the first is
    /// the missing-texture pattern. A texture that was removed leaves an
    /// empty place for the next one.
    textures: Vec<Option<GpuImage>>,
    /// What the latest frame whose counters were read back took.
    counted: FrameFigures,
    /// The instance of the scene the latest frame read back showed at the
    /// centre of the screen.
    aimed: Option<usize>,
    /// The images of the G-buffer and the scene colour, once there is an
    /// output to draw to.
    gbuffer: Option<GBuffer>,
    /// The sky the scene is lit by, reflects and is seen through, filled
    /// anew at the start of every frame.
    sky: Sky,
    /// The colour map of the moon, kept for as long as the frame sets
    /// sample it, and the mean albedo it shows.
    moon_map: GpuImage,
    moon_map_mean: f32,
    /// The stars, once there are any, and how many.
    stars: Option<Buffer>,
    star_count: u32,
    /// The table of the environment BRDF, which the reflection of the sky
    /// is weighed with, kept for as long as the frame sets sample it.
    #[expect(
        dead_code,
        reason = "only the frame sets read it; the renderer keeps it alive"
    )]
    environment_brdf: GpuImage,
    /// Texels per metre the texel-density view calls ideal.
    texel_density_target: f32,
    /// Overlay textures to release with the next frame that is drawn.
    overlay_textures_to_free: Vec<egui::TextureId>,
    /// The passes that bring the picture to the screen.
    post: Post,
    /// The acceleration structures of the scene and of what moves.
    acceleration: Acceleration,
    /// The passes that work out how much of the sky each pixel sees.
    sky_occlusion: SkyOcclusion,
    /// The probes of indirect light.
    probes: Probes,
    /// What the passes that trace rays were last bound to, as
    /// [`Acceleration::generation`] counts it.
    traced_generation: u64,
    /// The passes of the temporal anti-aliasing and their history.
    temporal_aa: TemporalAa,
    /// The shadows of the sun and the moon.
    shadows: ShadowMaps,
    /// The point and spot lights, those of each frame and the grid that
    /// lists them by cell.
    light_grid: LightGrid,
    /// The shadow maps of point and spot lights.
    light_shadows: LightShadowMaps,
    pipeline: ClusterPipeline,
    line_pipeline: LinePipeline,
    /// The pyramid of depths of the depth buffer, once there is one.
    pyramid: Option<DepthPyramid>,
    /// Which output the pyramid was created for.
    pyramid_generation: u64,
    pyramid_pipeline: PyramidPipeline,
    /// Where the latest frame that was not frozen judged culling from,
    /// while the pyramid of depths still holds what it drew.
    culling: Option<CullingView>,
    /// Which word of each instance the next frame reads the level it
    /// showed from: the one the latest frame that was not frozen wrote.
    level_parity: u32,
    /// When the renderer was created: what fades are timed from.
    created: Instant,
    output: Output,
    /// Counts the swapchains or images created so far.
    output_generation: u64,
    output_is_stale: bool,
    pacing: Pacing,
    color_format: vk::Format,
    /// Size of the drawable area of the window, or of the image drawn.
    drawable_size: vk::Extent2D,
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
    /// the renderer needs, mesh shaders among it, or when the graphics
    /// driver reports an error.
    pub fn new<W>(window: Arc<W>, size: SurfaceSize) -> Result<Self, RenderError>
    where
        W: HasDisplayHandle + HasWindowHandle + Send + Sync + 'static,
    {
        let gpu = Arc::new(Gpu::new(Some(window))?);
        let color_format = surface_format(&gpu)?.format;
        Self::create(gpu, color_format, Output::Window(None), size)
    }

    /// Prepares to draw frames of `size` into an image of its own instead
    /// of a window; [`Renderer::picture`] reads the latest one back. Frames
    /// are drawn by the same code as in a window, in the colour format a
    /// window has whenever its surface offers the renderer's favourite.
    ///
    /// # Errors
    ///
    /// Fails when Vulkan is unavailable, when no graphics card supports what
    /// the renderer needs, mesh shaders among it, or when the graphics
    /// driver reports an error.
    pub fn without_window(size: SurfaceSize) -> Result<Self, RenderError> {
        let gpu = Arc::new(Gpu::new(None)?);
        Self::create(gpu, IMAGE_FORMAT, Output::Image(None), size)
    }

    /// Prepares to draw with `gpu` in `color_format` to `output`, whose
    /// drawable area is `size`.
    fn create(
        gpu: Arc<Gpu>,
        color_format: vk::Format,
        output: Output,
        size: SurfaceSize,
    ) -> Result<Self, RenderError> {
        let upload_pool = CommandPool::new(&gpu)?;
        let frame_count =
            u32::try_from(FRAMES_IN_FLIGHT).map_err(|_| RenderError::ResourceTooLarge)?;
        let pipeline = ClusterPipeline::new(&gpu, frame_count)?;
        let post = Post::new(
            &gpu,
            upload_pool.handle,
            pipeline.frame_set_layout(),
            color_format,
            FRAMES_IN_FLIGHT,
        )?;
        let line_pipeline = LinePipeline::new(&gpu, color_format)?;
        let pyramid_pipeline = PyramidPipeline::new(&gpu)?;
        let geometry_set = pipeline.create_geometry_set()?;
        let scene_set = pipeline.create_batch_set()?;
        let frames = (0..FRAMES_IN_FLIGHT)
            .map(|_| FrameSlot::new(&gpu, &pipeline))
            .collect::<Result<Vec<_>, _>>()?;
        let (sky, moon_map, environment_brdf) =
            create_environment(&gpu, upload_pool.handle, &pipeline, &frames)?;
        let acceleration = Acceleration::new(&gpu, upload_pool.handle)?;
        let sky_occlusion = SkyOcclusion::new(&gpu, &pipeline, &acceleration)?;
        let probes = Probes::new(&gpu, upload_pool.handle, &pipeline, &acceleration)?;
        write_probe_views(&pipeline, &frames, &probes.views());
        let temporal_aa = TemporalAa::new(&gpu, pipeline.frame_set_layout())?;
        let shadows = ShadowMaps::new(&gpu, &pipeline, &frame_sets(&frames))?;
        let light_shadows = LightShadowMaps::new(
            &gpu,
            shadows.caster_passes(),
            &pipeline,
            &frame_sets(&frames),
            DEFAULT_SHADOW_RESOLUTIONS,
        )?;
        let light_grid = LightGrid::new(&gpu, &pipeline, &frame_sets(&frames))?;
        let overlay = create_overlay(&gpu, color_format)?;

        let mut renderer = Self {
            overlay,
            frames,
            next_frame: 0,
            geometry: Geometry::default(),
            geometry_buffers: None,
            geometry_is_stale: false,
            geometry_set,
            scene: None,
            scene_instances: Vec::new(),
            scene_materials: MaterialTable::default(),
            scene_generation: 0,
            scene_set,
            textures: Vec::new(),
            counted: FrameFigures::default(),
            aimed: None,
            gbuffer: None,
            sky,
            moon_map,
            moon_map_mean: 1.0,
            stars: None,
            star_count: 0,
            environment_brdf,
            texel_density_target: DEFAULT_TEXEL_DENSITY_TARGET,
            overlay_textures_to_free: Vec::new(),
            post,
            traced_generation: acceleration.generation(),
            acceleration,
            sky_occlusion,
            probes,
            temporal_aa,
            shadows,
            light_grid,
            light_shadows,
            pipeline,
            line_pipeline,
            pyramid: None,
            pyramid_generation: 0,
            pyramid_pipeline,
            culling: None,
            level_parity: 0,
            created: Instant::now(),
            output,
            output_generation: 0,
            output_is_stale: true,
            pacing: Pacing::default(),
            color_format,
            drawable_size: size.into(),
            upload_pool,
            gpu,
        };
        // The first texture is the one a base colour map that could not be
        // used shows.
        // It stays uncompressed: the renderer compresses nothing, and the
        // pattern is small and meant to be sharp.
        renderer.add_texture(
            &EncodedTexture::uncompressed(&MipChain::build(
                Image::missing_texture(),
                TextureRole::BaseColour,
                None,
            )),
            TextureRole::BaseColour,
        )?;
        Ok(renderer)
    }

    /// Tells the renderer that the drawable area of the window changed,
    /// or that the image drawn without a window is to have another size.
    pub fn resize(&mut self, size: SurfaceSize) {
        self.drawable_size = size.into();
        self.output_is_stale = true;
    }

    /// Chooses when drawn frames are shown, from the next frame on.
    pub fn set_pacing(&mut self, pacing: Pacing) {
        if self.pacing != pacing {
            self.pacing = pacing;
            self.output_is_stale = matches!(self.output, Output::Window(_));
        }
    }

    /// The picture of the latest frame of a renderer without a window, as
    /// a window would show it. Waits for the graphics card to finish it.
    ///
    /// # Errors
    ///
    /// Fails when the renderer draws into a window, when it has drawn no
    /// frame yet, or when the graphics driver reports an error.
    pub fn picture(&self) -> Result<Image, RenderError> {
        let Output::Image(Some(target)) = &self.output else {
            return Err(RenderError::NoPicture);
        };
        // SAFETY: the device is alive. Waiting makes the latest frame
        // complete before it is copied.
        unsafe { self.gpu.device.device_wait_idle()? };
        target.read(self.upload_pool.handle)
    }

    /// The graphics card this renderer draws with.
    #[must_use]
    pub fn device_info(&self) -> &DeviceInfo {
        &self.gpu.info
    }

    /// How this renderer draws, in a few words.
    #[must_use]
    pub fn description(&self) -> &'static str {
        DESCRIPTION
    }

    /// Graphics memory the renderer holds for its meshes, its textures, its
    /// materials, its depth buffer, its G-buffer and scene colour, its
    /// pyramid of depths, its sky and the overlay, in bytes. The images of
    /// the window, which the driver allocates, are not counted.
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

    /// How much of the graphics card's own memory the program may use, in
    /// bytes: what the card says is left for it, or all of its memory when
    /// the card does not say.
    #[must_use]
    pub fn memory_budget(&self) -> u64 {
        self.gpu.memory_budget()
    }

    /// Adds a mesh and its levels of detail to what the renderer can draw.
    /// It reaches graphics memory with the next frame.
    ///
    /// # Errors
    ///
    /// Fails when the mesh is empty or too large, or holds a cluster larger
    /// than the renderer draws.
    pub fn add_mesh(&mut self, mesh: &DetailedMesh) -> Result<MeshHandle, RenderError> {
        let handle = self.geometry.add(mesh)?;
        self.geometry_is_stale = true;
        Ok(handle)
    }

    /// Copies a texture of `role` to graphics memory with every level, as
    /// encoded: sRGB when the role holds colours, linear otherwise. Blocks
    /// until the copy is done.
    ///
    /// # Errors
    ///
    /// Fails when the texture is empty or too large, when too many textures
    /// exist, or when the graphics driver reports an error.
    pub fn add_texture(
        &mut self,
        texture: &EncodedTexture,
        role: TextureRole,
    ) -> Result<TextureHandle, RenderError> {
        let free = self.textures.iter().position(Option::is_none);
        let place = table_place(free.unwrap_or(self.textures.len()))?;
        if place >= MAX_TEXTURES {
            return Err(RenderError::TooManyTextures);
        }
        let texture = upload_texture(&self.gpu, self.upload_pool.handle, texture, role)?;
        self.pipeline
            .write_texture(self.geometry_set, place, texture.view());
        match free {
            Some(free) => self.textures[free] = Some(texture),
            None => self.textures.push(Some(texture)),
        }
        Ok(TextureHandle(place))
    }

    /// Takes meshes out of what the renderer can draw and frees the
    /// graphics memory they took. Their handles draw nothing any more.
    ///
    /// # Errors
    ///
    /// Fails when the scene still draws one of the meshes, when a handle
    /// does not belong to this renderer, or when the graphics driver
    /// reports an error. Nothing is removed when a mesh is still drawn.
    pub fn remove_meshes(&mut self, meshes: &[MeshHandle]) -> Result<(), RenderError> {
        if meshes.is_empty() {
            return Ok(());
        }
        if self
            .scene_instances
            .iter()
            .any(|instance| meshes.contains(&instance.mesh))
        {
            return Err(RenderError::StillDrawn);
        }
        if !meshes.iter().all(|mesh| self.geometry.holds(*mesh)) {
            return Err(RenderError::UnknownHandle);
        }
        for mesh in meshes {
            self.geometry.remove(*mesh)?;
        }
        self.geometry_is_stale = true;
        // The meshes that stay moved up in the tables: what draws the
        // scene names their places and is listed again.
        self.upload_scene()
    }

    /// Puts `texture` in the place of the texture `handle` names, such as
    /// a better compression of the same picture: what draws with the handle
    /// draws with the new texture from the next frame, and the old one
    /// leaves graphics memory. Blocks until the copy is done.
    ///
    /// # Errors
    ///
    /// Fails when the handle does not name a texture of this renderer or
    /// names the missing-texture pattern, when the texture is empty or too
    /// large, or when the graphics driver reports an error.
    pub fn replace_texture(
        &mut self,
        handle: TextureHandle,
        texture: &EncodedTexture,
        role: TextureRole,
    ) -> Result<(), RenderError> {
        if handle.0 == MISSING_TEXTURE || !self.holds_texture(handle.0) {
            return Err(RenderError::UnknownHandle);
        }
        let texture = upload_texture(&self.gpu, self.upload_pool.handle, texture, role)?;
        // SAFETY: the device is alive. Waiting makes it safe to free the
        // image the frames in flight may still sample.
        unsafe { self.gpu.device.device_wait_idle()? };
        self.pipeline
            .write_texture(self.geometry_set, handle.0, texture.view());
        if let Some(place) = self.textures.get_mut(handle.0 as usize) {
            *place = Some(texture);
        }
        Ok(())
    }

    /// Takes a texture out of the renderer and frees the graphics memory
    /// it took. Its handle may later name another texture.
    ///
    /// # Errors
    ///
    /// Fails when the scene still draws with the texture, when the handle
    /// does not belong to this renderer, or when the graphics driver
    /// reports an error.
    pub fn remove_texture(&mut self, texture: TextureHandle) -> Result<(), RenderError> {
        if texture.0 == MISSING_TEXTURE || !self.holds_texture(texture.0) {
            return Err(RenderError::UnknownHandle);
        }
        if self
            .scene_instances
            .iter()
            .any(|instance| instance.material.uses(texture))
        {
            return Err(RenderError::StillDrawn);
        }
        // SAFETY: the device is alive. Waiting makes it safe to free an
        // image the frames in flight may still sample.
        unsafe { self.gpu.device.device_wait_idle()? };
        if let Some(missing) = self.textures.first().and_then(Option::as_ref) {
            // The place keeps something valid to sample until it is reused.
            self.pipeline
                .write_texture(self.geometry_set, texture.0, missing.view());
        }
        if let Some(place) = self.textures.get_mut(texture.0 as usize) {
            *place = None;
        }
        Ok(())
    }

    /// Replaces the scene: the instances that stay where they are, drawn
    /// in every frame from now on. Blocks until they are in graphics
    /// memory.
    ///
    /// # Errors
    ///
    /// Fails when a handle does not belong to this renderer, when the scene
    /// is too large, or when the graphics driver reports an error.
    pub fn set_scene(&mut self, instances: &[Instance]) -> Result<(), RenderError> {
        // Checked before anything is replaced.
        Batch::new(
            &self.geometry,
            instances,
            BatchKind::Scene,
            &mut MaterialTable::default(),
            |place| self.holds_texture(place),
        )?;
        self.scene_instances = instances.to_vec();
        self.scene_generation += 1;
        self.aimed = None;
        self.upload_scene()
    }

    /// Sets the immobile point and spot lights, from the next frame on: the
    /// lights that do not move, given once and again whenever one of them
    /// changes, is switched on or off, or changes colour or intensity. Each
    /// is known by its key, which [`Light::placement`] tells apart from
    /// what it lights with.
    ///
    /// # Errors
    ///
    /// Fails when a light holds a value that cannot be drawn, or when two
    /// share a key; the lights are then left as they were.
    pub fn set_lights(&mut self, lights: &[Light]) -> Result<(), RenderError> {
        self.light_grid.set_immobile(lights)
    }

    /// Sets the texels per metre the texel-density view calls ideal, from
    /// the next frame on.
    pub fn set_texel_density_target(&mut self, texels_per_metre: f32) {
        self.texel_density_target = texels_per_metre;
    }

    /// Makes the shadow maps of the sun and the moon, and those of point
    /// and spot lights, as wide as `resolutions` says, from the next frame
    /// on. Waits for every frame to be drawn when they change; does nothing
    /// otherwise.
    ///
    /// # Errors
    ///
    /// Fails when the graphics card has no room for the new maps, or when
    /// the graphics driver reports an error.
    pub fn set_shadow_resolutions(
        &mut self,
        resolutions: ShadowResolutions,
    ) -> Result<(), RenderError> {
        let sets = frame_sets(&self.frames);
        self.shadows
            .set_resolutions(resolutions, &self.pipeline, &sets)?;
        self.light_shadows
            .set_resolutions(resolutions, &self.pipeline, &sets)
    }

    /// Draws the moon's disc with `map`, an equirectangular colour map of
    /// its surface centred on the middle of its near side, north up, whose
    /// texels average `mean_albedo` in linear light: only its variation
    /// counts, the brightness of the disc following the moon's light.
    /// Blocks until the copy is done.
    ///
    /// # Errors
    ///
    /// Fails when the map is empty or too large, or when the graphics driver
    /// reports an error.
    pub fn set_moon_map(
        &mut self,
        map: &EncodedTexture,
        mean_albedo: f32,
    ) -> Result<(), RenderError> {
        let image = upload_texture(
            &self.gpu,
            self.upload_pool.handle,
            map,
            TextureRole::BaseColour,
        )?;
        // SAFETY: the device is alive. Waiting makes it safe to point the
        // frame sets elsewhere and free the map the frames in flight may
        // still sample.
        unsafe { self.gpu.device.device_wait_idle()? };
        for slot in &self.frames {
            self.pipeline.write_moon(slot.frame_set, image.view());
        }
        self.moon_map = image;
        self.moon_map_mean = mean_albedo;
        Ok(())
    }

    /// Draws `stars` in the sky from the next frame on, in place of those
    /// given before. Blocks until the copy is done.
    ///
    /// # Errors
    ///
    /// Fails when there are too many stars for one buffer, or when the
    /// graphics driver reports an error.
    pub fn set_stars(&mut self, stars: &[Star]) -> Result<(), RenderError> {
        let vertices: Vec<StarVertex> = stars.iter().map(StarVertex::from).collect();
        let count = u32::try_from(vertices.len()).map_err(|_| RenderError::ResourceTooLarge)?;
        let buffer = if vertices.is_empty() {
            None
        } else {
            Some(Buffer::device_local(
                &self.gpu,
                self.upload_pool.handle,
                "stars",
                bytemuck::cast_slice(&vertices),
                vk::BufferUsageFlags::VERTEX_BUFFER,
            )?)
        };
        // SAFETY: the device is alive. Waiting makes it safe to free the
        // stars the frames in flight may still draw.
        unsafe { self.gpu.device.device_wait_idle()? };
        self.stars = buffer;
        self.star_count = count;
        Ok(())
    }

    /// Lists what draws the instances of the scene and copies it to
    /// graphics memory.
    fn upload_scene(&mut self) -> Result<(), RenderError> {
        let mut materials = MaterialTable::default();
        let batch = Batch::new(
            &self.geometry,
            &self.scene_instances,
            BatchKind::Scene,
            &mut materials,
            |place| self.holds_texture(place),
        )?;
        // SAFETY: the device is alive. Waiting makes it safe to replace the
        // tables the frames in flight draw with.
        unsafe { self.gpu.device.device_wait_idle()? };
        self.acceleration.set_scene(
            &self.geometry,
            self.upload_pool.handle,
            &self.scene_instances,
            &batch.instances,
            materials.records(),
        )?;
        self.trace_through();
        self.light_shadows
            .set_scene(Casters::of(&batch, &materials));
        self.scene_materials = materials;
        // A scene whose runs are those of the last one, as when only the
        // tint or the emissive light of instances changed, keeps what they
        // remember.
        let kept = self
            .scene
            .take()
            .map(|scene| scene.remembered)
            .filter(|remembered| remembered.runs == batch.runs);
        if batch.runs.is_empty() {
            return Ok(());
        }
        let table = |name: &str, bytes: &[u8]| {
            Buffer::device_local(
                &self.gpu,
                self.upload_pool.handle,
                name,
                bytes,
                vk::BufferUsageFlags::STORAGE_BUFFER,
            )
        };
        let instances = table("scene instances", bytemuck::cast_slice(&batch.instances))?;
        let remembered = if let Some(kept) = kept {
            kept
        } else {
            // Nothing is remembered of a new scene: its first frame judges
            // everything in the late pass, and chooses every level on the
            // threshold alone.
            let nothing_visible = vec![0_u32; batch.runs.len()];
            let no_level = UNKNOWN_STATE.repeat(batch.instances.len() * LEVEL_STATE_COPIES);
            RememberedRuns {
                runs_table: table("scene runs", bytemuck::cast_slice(&batch.runs))?,
                visibility: table("scene visibility", bytemuck::cast_slice(&nothing_visible))?,
                levels: table("scene levels", bytemuck::cast_slice(&no_level))?,
                runs: batch.runs,
            }
        };
        self.pipeline.write_batch(
            self.scene_set,
            (instances.handle(), remembered.runs_table.handle()),
            Some(Remembered {
                visibility: remembered.visibility.handle(),
                levels: remembered.levels.handle(),
            }),
            None,
        );
        self.scene = Some(SceneBatch {
            _instances: instances,
            remembered,
            run_count: batch.opaque_run_count,
            transparent: batch.transparent,
            totals: batch.totals,
        });
        Ok(())
    }

    /// Draws one frame and shows it in the window, and says what drawing
    /// its scene took.
    ///
    /// When the frame asks the graphics card to count, the figures are
    /// those of the latest frame whose counters came back, a couple of
    /// frames earlier: reading them back at once would stall the frame.
    ///
    /// Does nothing while the window has no drawable area, as when it is
    /// minimised: the figures are then zero.
    ///
    /// # Errors
    ///
    /// Fails when a handle in `frame` does not belong to this renderer, when
    /// `frame` holds more moving instances or debug lines than a frame can
    /// draw, when the window's colour format changed since start-up, or
    /// when the graphics driver reports an error.
    pub fn draw(&mut self, mut frame: Frame<'_>) -> Result<FrameFigures, RenderError> {
        // Texture changes are applied even when nothing ends up drawn, or the
        // overlay would lose them.
        if let Some(overlay) = &mut frame.overlay {
            let textures_delta = std::mem::take(&mut overlay.textures_delta);
            self.apply_overlay_textures(textures_delta)?;
        }
        self.refresh_output()?;
        self.refresh_geometry()?;
        let Some(surface) = self.surface() else {
            return Ok(FrameFigures::default());
        };
        self.acceleration
            .prepare(&self.geometry, self.upload_pool.handle, frame.moving)?;
        if self.acceleration.generation() != self.traced_generation {
            self.trace_through();
        }

        // Whatever may be refused is worked out before the frame is begun.
        let mut moving_materials = MaterialTable::starting_at(self.scene_materials.end()?);
        let moving = Batch::new(
            &self.geometry,
            frame.moving,
            BatchKind::Moving,
            &mut moving_materials,
            |place| self.holds_texture(place),
        )?;
        if moving.instances.len() > MAX_MOVING_INSTANCES || moving.runs.len() > MAX_MOVING_RUNS {
            return Err(RenderError::TooManyMovingInstances);
        }
        self.light_grid.check_moving(frame.moving_lights)?;
        let motion = self.temporal_aa.prepare(
            &frame,
            clip_from_camera_relative(&frame.camera, surface.extent),
            (surface.extent, self.output_generation),
        );
        let clip_from_camera_relative = motion.clip_from_camera_relative();
        // Culling stays frozen only while the pyramid of depths still holds
        // what the frame it was frozen at drew.
        let frozen = self.culling.filter(|_| frame.freezes_culling);
        let culling = if let Some(frozen) = frozen {
            frozen
        } else {
            self.refresh_pyramid(surface)?;
            let depth_size = grid_size(surface.extent);
            CullingView {
                position: frame.camera.position,
                clip_from_viewpoint_relative: clip_from_camera_relative,
                depth_size,
                detail: DetailProjection::new(
                    &ScreenProjection::new(clip_from_camera_relative, depth_size),
                    frame.detail.level_threshold,
                ),
            }
        };
        let content = FrameContent {
            moving,
            moving_materials,
            line_vertices: line_vertices(frame.lines, frame.camera.position)?,
            clip_from_camera_relative,
            extent: surface.extent,
            culling,
            is_frozen: frozen.is_some(),
            level_parity: self.level_parity,
            now: self.created.elapsed().as_secs_f32(),
            motion,
        };

        let slot_index = self.next_frame;
        self.reclaim_slot(slot_index)?;
        self.acceleration.write_instances(
            slot_index,
            frame.camera.position,
            (frame.moving, &content.moving.instances),
        )?;
        let Some(destination) = self.destination(slot_index)? else {
            return Ok(FrameFigures::default());
        };
        let (resources, figures, transparent) = self.fill_slot(slot_index, &frame, &content)?;
        self.record_and_submit(
            slot_index,
            surface,
            destination,
            &resources,
            &transparent,
            &frame,
        )?;
        self.next_frame = (slot_index + 1) % FRAMES_IN_FLIGHT;
        // The pyramid of depths now holds what this frame drew, and the
        // levels it chose are in the other word.
        self.culling = Some(culling);
        if frozen.is_none() {
            self.level_parity = 1 - self.level_parity;
        }
        self.temporal_aa
            .finish(&frame, &content.motion, self.output_generation);
        Ok(FrameFigures {
            aimed_instance: self.aimed,
            exposure: self.post.latest(),
            ..if frame.counts_culling {
                self.counted
            } else {
                figures
            }
        })
    }

    /// Works out what the probes of indirect light do in the frame of slot
    /// `index`, whose top-level structure is written, and points every
    /// frame set to what they hold anew when the frame asks for probes of
    /// another shape.
    fn prepare_probes(
        &mut self,
        index: usize,
        frame: &Frame<'_>,
        content: &FrameContent,
    ) -> Result<ProbeWork, RenderError> {
        let camera = frame.camera.position;
        let anchor = camera - self.acceleration.camera_offset(index);
        let bounces = frame.indirect_light.enabled && frame.indirect_light.sources.lamps;
        let lights = self.light_grid.immobile().iter().chain(frame.moving_lights);
        let lamps = bouncing_lamps(lights.filter(|_| bounces), camera, anchor);
        let (work, replaced) = self.probes.prepare(
            (index, self.upload_pool.handle),
            &frame.indirect_light,
            (camera, anchor, content.now),
            frame.probe_samples,
            &lamps,
        )?;
        if let Some(views) = replaced {
            write_probe_views(&self.pipeline, &self.frames, &views);
        }
        Ok(work)
    }

    /// Starts the temporal anti-aliasing afresh: the next frame keeps
    /// nothing of those before it and is the first of the cycle of the
    /// shifts of the camera, so that a still picture drawn again the same
    /// number of frames after a restart comes out the same to the pixel.
    pub fn restart_history(&mut self) {
        self.temporal_aa.restart();
        self.probes.restart();
    }

    /// Points the passes that trace rays to what the structures of the
    /// acceleration hold now. No frame may still be drawing.
    fn trace_through(&mut self) {
        self.sky_occlusion.trace_through(&self.acceleration);
        self.probes.trace_through(&self.acceleration);
        self.traced_generation = self.acceleration.generation();
    }

    /// The slot of one frame in flight.
    fn slot(&mut self, index: usize) -> Result<&mut FrameSlot, RenderError> {
        self.frames
            .get_mut(index)
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))
    }

    /// Waits for the GPU to be done with a slot's last frame, then takes
    /// back what that frame left: what its shaders counted, and the overlay
    /// textures it was the last to show.
    fn reclaim_slot(&mut self, index: usize) -> Result<(), RenderError> {
        let drawn = self.slot(index)?.drawn;
        // SAFETY: the fence belongs to this device.
        unsafe {
            self.gpu.device.wait_for_fences(&[drawn], true, u64::MAX)?;
        };
        if let Some(mut counted) = self.slot(index)?.take_counted()? {
            let probe_counts = (
                counted.indirect_light.off.unwrap_or(0),
                counted.indirect_light.waiting.unwrap_or(0),
                counted.indirect_light.lamps_left_out_of_cells.unwrap_or(0),
            );
            if let Some(probes) = self.probes.take_figures(index, probe_counts)? {
                counted.indirect_light = probes;
            }
            self.counted = counted;
        }
        self.post.reclaim(index)?;
        if let Some((scene, aimed)) = self.slot(index)?.take_aimed()?
            && scene.generation == self.scene_generation
        {
            self.aimed = aimed;
        }
        let to_free = std::mem::take(&mut self.slot(index)?.overlay_textures_to_free);
        for texture in to_free {
            self.overlay.free_texture(texture)?;
        }
        let newly_unused = std::mem::take(&mut self.overlay_textures_to_free);
        self.slot(index)?.overlay_textures_to_free = newly_unused;
        Ok(())
    }

    /// The size of what frames are drawn to and the depth buffer, once
    /// they exist.
    fn output_extent_and_depth(&self) -> Option<(vk::Extent2D, &GpuImage)> {
        match &self.output {
            Output::Window(swapchain) => {
                let swapchain = swapchain.as_ref()?;
                Some((swapchain.extent(), swapchain.depth()))
            }
            Output::Image(target) => {
                let target = target.as_ref()?;
                Some((target.extent(), target.depth()))
            }
        }
    }

    /// The images frames are drawn to besides the image shown, once they
    /// exist.
    fn surface(&self) -> Option<Surface> {
        let (extent, depth) = self.output_extent_and_depth()?;
        let gbuffer = self.gbuffer.as_ref()?;
        let mut geometry_images = [vk::Image::null(); GEOMETRY_IMAGE_COUNT];
        let mut geometry_views = [vk::ImageView::null(); GEOMETRY_IMAGE_COUNT];
        for (slot, image) in geometry_images.iter_mut().zip(gbuffer.images()) {
            *slot = image;
        }
        for (slot, view) in geometry_views.iter_mut().zip(gbuffer.views()) {
            *slot = view;
        }
        Some(Surface {
            extent,
            depth: (depth.handle(), depth.view()),
            geometry_images,
            geometry_views,
            overdraw: gbuffer.overdraw(),
        })
    }

    /// The image a slot's frame is drawn to: the renderer's own, or one
    /// the window hands out. Nothing when the window changed too much to
    /// give one: its swapchain is then replaced before the next frame.
    fn destination(&mut self, slot_index: usize) -> Result<Option<Destination>, RenderError> {
        let swapchain = match &self.output {
            Output::Window(Some(swapchain)) => swapchain.handle(),
            Output::Window(None) | Output::Image(None) => return Ok(None),
            Output::Image(Some(target)) => {
                return Ok(Some(Destination::Image {
                    image: target.color().handle(),
                    view: target.color().view(),
                }));
            }
        };
        let Some(index) = self.acquire_image(slot_index, swapchain)? else {
            return Ok(None);
        };
        let target = match &self.output {
            Output::Window(Some(swapchain)) => swapchain.target(index),
            Output::Window(None) | Output::Image(_) => None,
        }
        .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
        Ok(Some(Destination::Window {
            swapchain,
            index,
            target,
        }))
    }

    /// Asks the window for the image a slot's frame is drawn to. Nothing
    /// when the window changed too much to give one.
    fn acquire_image(
        &mut self,
        slot_index: usize,
        swapchain: vk::SwapchainKHR,
    ) -> Result<Option<u32>, RenderError> {
        let image_acquired = self.slot(slot_index)?.image_acquired;
        // SAFETY: the swapchain and the semaphore belong to this device, and
        // the semaphore is unsignalled: its previous signal was consumed by
        // this slot's last submission, which was waited for.
        let acquired = unsafe {
            self.gpu.swapchain_loader.acquire_next_image(
                swapchain,
                u64::MAX,
                image_acquired,
                vk::Fence::null(),
            )
        };
        match acquired {
            Ok((image_index, is_suboptimal)) => {
                self.output_is_stale |= is_suboptimal;
                Ok(Some(image_index))
            }
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                self.output_is_stale = true;
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Prepares the exposure of the frame of slot `index` and draws up its
    /// shader values, for `light_count` point and spot lights.
    fn prepare_uniforms(
        &mut self,
        index: usize,
        frame: &Frame<'_>,
        content: &FrameContent,
        light_count: u32,
    ) -> Result<FrameUniforms, RenderError> {
        let pre_exposure = self
            .post
            .prepare(index, &frame.picture, frame.view.shows_light())?;
        Ok(frame_uniforms(
            frame,
            content,
            &FrameEnvironment {
                sky_top_level: Sky::top_level(),
                texel_density_target: self.texel_density_target,
                pre_exposure,
                moon_map_mean: self.moon_map_mean,
                light_count,
            },
        ))
    }

    /// The materials of a frame: those of the scene, then those of the
    /// instances that move.
    fn frame_materials(&self, content: &FrameContent) -> Vec<MaterialRecord> {
        self.scene_materials
            .records()
            .iter()
            .chain(content.moving_materials.records())
            .copied()
            .collect()
    }

    /// Copies what a frame draws to its slot, and says what drawing it
    /// takes, with the draw calls of what is seen through, from the
    /// farthest to the nearest. The GPU must be done with the slot's last
    /// frame.
    fn fill_slot(
        &mut self,
        index: usize,
        frame: &Frame<'_>,
        content: &FrameContent,
    ) -> Result<(FrameResources, FrameFigures, Vec<TransparentDraw>), RenderError> {
        let scene_totals = self
            .scene
            .as_ref()
            .map_or(Totals::default(), |scene| scene.totals);
        let scene_batch = self.scene.as_ref().map(|scene| BatchDraw {
            set: self.scene_set,
            run_count: scene.run_count,
            instance_offset: 0,
            remembers: true,
            moves: false,
        });
        let max_task_groups = self.gpu.max_task_groups;
        let moving = &content.moving;
        // The instances of the scene come first.
        let moving_offset =
            u32::try_from(scene_totals.objects).map_err(|_| RenderError::ResourceTooLarge)?;
        let scene_transparent: Vec<(TransparentDraw, Vec3)> = self
            .scene
            .iter()
            .flat_map(|scene| {
                transparent_draws(self.scene_set, 0, &scene.transparent, !content.is_frozen)
            })
            .collect();
        let (light_count, light_figures) = self.prepare_lights(index, frame, content)?;
        let probes = self.prepare_probes(index, frame, content)?;
        let probe_figures = self.probes.figures(probes);
        if frame.counts_culling {
            self.probes.await_figures(index, probes);
        }
        let uniforms = self.prepare_uniforms(index, frame, content, light_count)?;
        let shadows = self.prepare_shadows(index, frame, content)?;
        let materials = self.frame_materials(content);
        let aimed_scene = AimedScene {
            generation: self.scene_generation,
            objects: scene_totals.objects,
        };
        self.temporal_aa
            .begin(content.motion.mixing.as_ref(), uniforms.pre_exposure);
        let slot = self.slot(index)?;
        slot.uniforms.write(bytemuck::bytes_of(&uniforms))?;
        slot.materials.write(bytemuck::cast_slice(&materials))?;
        slot.aimed_scene = Some(aimed_scene);
        slot.moving_instances
            .write(bytemuck::cast_slice(&moving.instances))?;
        slot.moving_runs.write(bytemuck::cast_slice(&moving.runs))?;
        slot.moving_motions
            .write(bytemuck::cast_slice(&content.motion.moving))?;
        slot.line_vertices
            .write(bytemuck::cast_slice(&content.line_vertices))?;
        let moving_batch = (moving.opaque_run_count > 0).then_some(BatchDraw {
            set: slot.moving_set,
            run_count: moving.opaque_run_count,
            instance_offset: moving_offset,
            remembers: false,
            moves: true,
        });
        let moving_transparent =
            transparent_draws(slot.moving_set, moving_offset, &moving.transparent, false);
        let transparent = farthest_first(
            scene_transparent.into_iter().chain(moving_transparent),
            frame.camera.position,
        );
        let resources = FrameResources {
            frame_set: slot.frame_set,
            counters: frame
                .counts_culling
                .then_some((slot.counters.handle(), slot.counted.handle())),
            aimed: (slot.aimed.handle(), slot.aimed_read.handle()),
            batches: [scene_batch, moving_batch],
            line_vertices: slot.line_vertices.handle(),
            line_vertex_count: u32::try_from(content.line_vertices.len())
                .map_err(|_| RenderError::TooManyLines)?,
            clip_from_camera_relative: content.motion.unshifted_clip_from_camera_relative,
            is_frozen: content.is_frozen,
            shows_overdraw: frame.view == DebugView::Overdraw,
            sky_occlusion: frame.sky_occlusion,
            sky_history: content.motion.kept_camera_motion(),
            probes,
            shows_probes: frame.view == DebugView::Probes && frame.indirect_light.enabled,
            shadows,
            light_count,
            slot: index,
        };
        let figures = FrameFigures {
            draw_calls: draw_call_count(
                &resources.batches,
                &transparent,
                max_task_groups,
                content.is_frozen,
            ),
            objects: scene_totals.objects + moving.totals.objects,
            clusters: scene_totals.clusters + moving.totals.clusters,
            triangles: scene_totals.triangles + moving.totals.triangles,
            lights: light_figures,
            indirect_light: probe_figures,
            ..FrameFigures::default()
        };
        slot.awaited = frame.counts_culling.then_some(figures);
        Ok((resources, figures, transparent))
    }

    /// Writes the point and spot lights of a frame drawn into slot `index`
    /// and lists what casts into the shadow maps of those that cast one,
    /// and says how many lights it draws, with their figures.
    fn prepare_lights(
        &mut self,
        index: usize,
        frame: &Frame<'_>,
        content: &FrameContent,
    ) -> Result<(u32, LightFigures), RenderError> {
        let lights = self.light_grid.seen(
            frame.moving_lights,
            frame.camera.position,
            &Frustum::new(content.clip_from_camera_relative),
        );
        let (shadow_places, shadow_figures) = self.light_shadows.prepare(
            index,
            &LightShadowFrame {
                seen: &lights.seen,
                settings: &frame.light_shadows,
                camera: frame.camera.position,
                moving: &Casters::of(&content.moving, &content.moving_materials),
            },
            &self.pipeline,
            &frame_sets(&self.frames),
        )?;
        let records: Vec<LightRecord> = lights
            .records
            .iter()
            .zip(&shadow_places)
            .map(|(record, shadow)| LightRecord {
                shadow: *shadow,
                ..*record
            })
            .collect();
        let light_count = self.light_grid.write(index, &records)?;
        Ok((
            light_count,
            LightFigures {
                shadows: shadow_figures,
                ..lights.figures
            },
        ))
    }

    /// Places the cascades of the shadows of a frame drawn into slot
    /// `index` and writes the values its passes read them with.
    fn prepare_shadows(
        &mut self,
        index: usize,
        frame: &Frame<'_>,
        content: &FrameContent,
    ) -> Result<ShadowPass, RenderError> {
        self.shadows.prepare(
            index,
            &ShadowFrame {
                camera: &frame.camera,
                aspect_ratio: pixels_as_f32(content.extent.width)
                    / pixels_as_f32(content.extent.height),
                sky: &frame.sky,
                settings: &frame.shadows,
                // The late pass of a frame that is not frozen keeps the
                // level it chose for each instance in the other copy.
                level_parity: if content.is_frozen {
                    content.level_parity
                } else {
                    1 - content.level_parity
                },
                run_counts: &[
                    self.scene.as_ref().map_or(0, |scene| scene.run_count),
                    content.moving.opaque_run_count,
                ],
            },
        )
    }

    /// Records the commands of a slot's frame and hands them to the GPU,
    /// then asks the window to show the image once drawn, or notes that
    /// the renderer's own image holds a picture.
    fn record_and_submit(
        &mut self,
        slot_index: usize,
        surface: Surface,
        destination: Destination,
        resources: &FrameResources,
        transparent: &[TransparentDraw],
        frame: &Frame<'_>,
    ) -> Result<(), RenderError> {
        let slot = self.slot(slot_index)?;
        let (commands, drawn, image_acquired) = (slot.commands, slot.drawn, slot.image_acquired);
        let pool = slot.pool.handle;
        let begin_info = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        // SAFETY: the GPU is done with this slot's command buffer, which was
        // waited for, so its pool can be reset and recorded again.
        unsafe {
            let device = &self.gpu.device;
            device.reset_command_pool(pool, vk::CommandPoolResetFlags::empty())?;
            device.begin_command_buffer(commands, &begin_info)?;
        }
        if resources.counters.is_some() {
            self.slot(slot_index)?.timer.record_reset(commands);
        }
        self.sky.record(commands, slot_index)?;
        self.mark(commands, resources, Mark::TopLevelStart);
        self.acceleration.record_build(commands, slot_index)?;
        self.mark(commands, resources, Mark::TopLevelEnd);
        let geometry_set = self.geometry_buffers.as_ref().map(|_| self.geometry_set);
        self.mark(commands, resources, Mark::ProbesStart);
        self.probes.record(
            commands,
            slot_index,
            (resources.frame_set, geometry_set),
            resources.probes,
        )?;
        self.mark(commands, resources, Mark::ProbesEnd);
        self.record_frame(
            commands,
            destination,
            surface,
            resources,
            transparent,
            frame,
        )?;
        let Destination::Window {
            swapchain,
            index,
            target,
        } = destination
        else {
            let command_buffers = [commands];
            let submit_info = vk::SubmitInfo::default().command_buffers(&command_buffers);
            let device = &self.gpu.device;
            // SAFETY: the command buffer is fully recorded, every handle
            // belongs to this device, and the fence is reset only once the
            // submission that signals it again is about to be made.
            unsafe {
                device.end_command_buffer(commands)?;
                device.reset_fences(&[drawn])?;
                device.queue_submit(self.gpu.queue, &[submit_info], drawn)?;
            }
            if let Output::Image(Some(target)) = &mut self.output {
                target.note_frame();
            }
            return Ok(());
        };

        let wait_semaphores = [image_acquired];
        let wait_stages = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT];
        let command_buffers = [commands];
        let signal_semaphores = [target.drawn];
        let submit_info = vk::SubmitInfo::default()
            .wait_semaphores(&wait_semaphores)
            .wait_dst_stage_mask(&wait_stages)
            .command_buffers(&command_buffers)
            .signal_semaphores(&signal_semaphores);
        let swapchains = [swapchain];
        let image_indices = [index];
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
            Ok(is_suboptimal) => self.output_is_stale |= is_suboptimal,
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => self.output_is_stale = true,
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    /// Whether the renderer holds a texture at a place.
    fn holds_texture(&self, place: u32) -> bool {
        self.textures
            .get(place as usize)
            .is_some_and(Option::is_some)
    }

    /// Copies the geometry to graphics memory when meshes were added since
    /// it was last copied.
    fn refresh_geometry(&mut self) -> Result<(), RenderError> {
        if !self.geometry_is_stale || self.geometry.is_empty() {
            return Ok(());
        }
        // SAFETY: the device is alive. Waiting makes it safe to replace the
        // tables the frames in flight draw with.
        unsafe { self.gpu.device.device_wait_idle()? };
        let buffers = GeometryBuffers::new(&self.gpu, self.upload_pool.handle, &self.geometry)?;
        self.pipeline
            .write_geometry(self.geometry_set, buffers.tables());
        self.geometry_buffers = Some(buffers);
        self.geometry_is_stale = false;
        Ok(())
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

    /// Replaces the swapchain when the window changed since it was
    /// created, or the image drawn without a window when it is to have
    /// another size.
    fn refresh_output(&mut self) -> Result<(), RenderError> {
        if !self.output_is_stale {
            return Ok(());
        }
        // SAFETY: the device is alive. Waiting makes it safe to destroy the
        // swapchain or the image being replaced.
        unsafe { self.gpu.device.device_wait_idle()? };
        match &mut self.output {
            Output::Window(swapchain) => {
                let replacement = Swapchain::new(
                    &self.gpu,
                    self.drawable_size,
                    self.pacing,
                    swapchain.as_ref(),
                )?;
                if let Some(replacement) = &replacement
                    && replacement.format() != self.color_format
                {
                    return Err(RenderError::ColorFormatChanged);
                }
                *swapchain = replacement;
                self.output_is_stale = swapchain.is_none();
            }
            Output::Image(target) => {
                // The old image is released before the new one is made.
                *target = None;
                *target = Some(ImageTarget::new(&self.gpu, self.drawable_size)?);
                self.output_is_stale = false;
            }
        }
        self.output_generation += 1;
        self.refresh_gbuffer()
    }

    /// Replaces the G-buffer and the scene colour with images of the size
    /// of the output, once it exists, and points every frame set to them.
    /// No frame may still be drawing.
    fn refresh_gbuffer(&mut self) -> Result<(), RenderError> {
        // The old images are released before the new ones are made.
        self.gbuffer = None;
        let Some((extent, depth)) = self.output_extent_and_depth() else {
            return Ok(());
        };
        let depth = depth.view();
        let gbuffer = GBuffer::new(&self.gpu, extent)?;
        let scene_colour = gbuffer
            .views()
            .last()
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
        self.post
            .resize(self.upload_pool.handle, extent, scene_colour)?;
        let mut geometry = [vk::ImageView::null(); GEOMETRY_IMAGE_COUNT];
        for (slot, view) in geometry.iter_mut().zip(gbuffer.views()) {
            *slot = view;
        }
        let images = FrameImages {
            geometry,
            depth,
            overdraw: gbuffer.overdraw(),
        };
        let sky_visibility = self.sky_occlusion.resize(self.upload_pool.handle, extent)?;
        self.temporal_aa
            .resize(self.upload_pool.handle, extent, scene_colour)?;
        self.light_grid
            .resize(extent, &self.pipeline, &frame_sets(&self.frames))?;
        for slot in &self.frames {
            self.pipeline.write_frame_images(slot.frame_set, &images);
            self.pipeline
                .write_sky_visibility(slot.frame_set, sky_visibility);
        }
        self.gbuffer = Some(gbuffer);
        Ok(())
    }

    /// Replaces the pyramid of depths when the depth buffer it is built
    /// from is no longer the one frames are drawn to.
    fn refresh_pyramid(&mut self, surface: Surface) -> Result<(), RenderError> {
        if self.pyramid.is_some() && self.pyramid_generation == self.output_generation {
            return Ok(());
        }
        // SAFETY: the device is alive. Waiting makes it safe to replace the
        // pyramid the frames in flight read.
        unsafe { self.gpu.device.device_wait_idle()? };
        // What the old pyramid held is lost: nothing can stay frozen on it.
        self.culling = None;
        self.pyramid = None;
        let pyramid = DepthPyramid::new(
            &self.gpu,
            &self.pyramid_pipeline,
            self.upload_pool.handle,
            surface.depth,
            grid_size(surface.extent),
        )?;
        for slot in &self.frames {
            self.pipeline.write_pyramid(slot.frame_set, &pyramid);
        }
        self.pyramid = Some(pyramid);
        self.pyramid_generation = self.output_generation;
        Ok(())
    }

    /// Records every command of a frame: the early geometry pass and the
    /// pyramid of depths built from it, unless the culling is frozen, then
    /// the late geometry pass, the lighting pass, what is seen through, and
    /// the pass that brings the picture to the image shown with the lines
    /// and the overlay.
    fn record_frame(
        &mut self,
        commands: vk::CommandBuffer,
        destination: Destination,
        surface: Surface,
        resources: &FrameResources,
        transparent: &[TransparentDraw],
        frame: &Frame<'_>,
    ) -> Result<(), RenderError> {
        let device = &self.gpu.device;
        let (extent, (depth_image, depth_view)) = (surface.extent, surface.depth);
        let (color_image, color_view) = destination.image_and_view();
        let (to_drawable, after_frame) = destination.layout_changes();
        let color_range = subresource_range(vk::ImageAspectFlags::COLOR, 0, 1);
        let depth_range = subresource_range(vk::ImageAspectFlags::DEPTH, 0, 1);
        change_layout(device, commands, color_image, color_range, to_drawable);
        change_layout(
            device,
            commands,
            depth_image,
            depth_range,
            DEPTH_TO_DRAWABLE,
        );
        for image in surface.geometry_images {
            change_layout(device, commands, image, color_range, GEOMETRY_TO_DRAWABLE);
        }

        self.record_counter_clear(commands, resources);
        self.record_aimed_clear(commands, resources);
        if resources.shows_overdraw {
            self.record_overdraw_clear(commands, surface.overdraw);
        }
        if !resources.is_frozen {
            self.record_remembered_barrier(commands);
            self.begin_geometry_pass(commands, &surface, Pass::Early);
            self.record_batches(commands, extent, resources, Pass::Early);
            // SAFETY: rendering was begun above on this command buffer.
            unsafe { device.cmd_end_rendering(commands) };
            if let Some(pyramid) = &self.pyramid {
                pyramid.record_build(commands, &self.pyramid_pipeline)?;
            }
            self.record_remembered_barrier(commands);
        }
        // A frozen frame has no early pass: its late pass starts from
        // nothing, like an early one.
        let first_pass = if resources.is_frozen {
            Pass::Early
        } else {
            Pass::Late
        };
        self.begin_geometry_pass(commands, &surface, first_pass);
        self.record_batches(commands, extent, resources, Pass::Late);
        let device = &self.gpu.device;
        // SAFETY: rendering was begun above on this command buffer.
        unsafe { device.cmd_end_rendering(commands) };
        // The shadows draw each instance at the level the late pass kept.
        self.record_remembered_barrier(commands);
        self.record_shadows(commands, resources);

        self.record_lighting(commands, &surface, resources)?;
        self.record_transparent(
            commands,
            &surface,
            (resources.frame_set, resources.shows_probes),
            transparent,
        );
        // Every mark is written, so that a frame without the temporal
        // anti-aliasing is timed too.
        self.mark(commands, resources, Mark::TemporalAaStart);
        self.temporal_aa
            .record(commands, resources.frame_set, surface.scene_colour().0)?;
        self.mark(commands, resources, Mark::TemporalAaEnd);
        if resources.shows_overdraw {
            self.record_overdraw_barrier(commands);
        }
        self.post.record(commands, resources.slot)?;
        let device = &self.gpu.device;
        change_layout(
            device,
            commands,
            depth_image,
            depth_range,
            DEPTH_AFTER_LIGHTING,
        );
        self.begin_fullscreen(commands, extent, &[color_view], Some(depth_view));
        self.post.record_present(
            commands,
            resources.slot,
            resources.frame_set,
            FULLSCREEN_VERTEX_COUNT,
        )?;
        self.record_lines(commands, resources);
        let overlay = match &frame.overlay {
            Some(overlay) => self
                .overlay
                .cmd_draw(
                    commands,
                    extent,
                    overlay.pixels_per_point,
                    &overlay.primitives,
                )
                .map_err(RenderError::from),
            None => Ok(()),
        };
        let device = &self.gpu.device;
        // SAFETY: rendering was begun by `begin_fullscreen` on this command
        // buffer for the present pass.
        unsafe { device.cmd_end_rendering(commands) };
        self.record_counter_copy(commands, resources)?;
        self.record_aimed_copy(commands, resources)?;
        change_layout(device, commands, color_image, color_range, after_frame);
        overlay
    }

    /// Records the passes of sky occlusion, then the lighting pass, which
    /// adds the light every surface of the G-buffer reflects, and the sky
    /// where nothing was drawn, to the light emitted the geometry passes left
    /// in the scene colour. The command buffer must be outside a rendering
    /// scope, the images of the G-buffer and the depth buffer where the
    /// geometry passes left them, the top-level structure of the frame
    /// built.
    fn record_lighting(
        &self,
        commands: vk::CommandBuffer,
        surface: &Surface,
        resources: &FrameResources,
    ) -> Result<(), RenderError> {
        let frame_set = resources.frame_set;
        let device = &self.gpu.device;
        let color_range = subresource_range(vk::ImageAspectFlags::COLOR, 0, 1);
        let (scene_colour_image, scene_colour_view) = surface.scene_colour();
        for image in &surface.geometry_images[..GEOMETRY_IMAGE_COUNT - 1] {
            change_layout(device, commands, *image, color_range, GEOMETRY_TO_READABLE);
        }
        change_layout(
            device,
            commands,
            scene_colour_image,
            color_range,
            SCENE_COLOUR_TO_BLENDED,
        );
        change_layout(
            device,
            commands,
            surface.depth.0,
            subresource_range(vk::ImageAspectFlags::DEPTH, 0, 1),
            DEPTH_TO_LIGHTING,
        );
        self.mark(commands, resources, Mark::LightGridStart);
        self.light_grid
            .record(commands, frame_set, resources.light_count);
        self.mark(commands, resources, Mark::LightGridEnd);
        self.mark(commands, resources, Mark::SkyOcclusionStart);
        self.sky_occlusion.record(
            commands,
            resources.slot,
            (
                frame_set,
                self.geometry_buffers.as_ref().map(|_| self.geometry_set),
            ),
            &resources.sky_occlusion,
            (
                self.acceleration.camera_offset(resources.slot),
                resources.sky_history,
            ),
        )?;
        self.mark(commands, resources, Mark::SkyOcclusionEnd);
        self.mark(commands, resources, Mark::LightingStart);
        self.record_fullscreen(
            commands,
            surface.extent,
            frame_set,
            &[scene_colour_view],
            None,
            self.pipeline.lighting(),
        );
        // SAFETY: rendering was begun by `record_fullscreen` just above.
        unsafe { device.cmd_end_rendering(commands) };
        self.mark(commands, resources, Mark::LightingEnd);
        Ok(())
    }

    /// Records a draw of `vertex_count` vertices through `pipeline`, which
    /// reads the frame's set, `frame_set`, and no other. The command buffer
    /// must be inside a rendering scope, with the vertex buffers the
    /// pipeline reads bound.
    fn record_frame_draw(
        &self,
        commands: vk::CommandBuffer,
        (pipeline, frame_set): (vk::Pipeline, vk::DescriptorSet),
        vertex_count: u32,
    ) {
        let device = &self.gpu.device;
        // SAFETY: the command buffer is inside a rendering scope, as this
        // function requires, with the vertex buffers the pipeline reads
        // bound; the frame's set belongs to the pipeline's layout.
        unsafe {
            device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::GRAPHICS, pipeline);
            device.cmd_bind_descriptor_sets(
                commands,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipeline.layout(),
                FRAME_SET,
                &[frame_set],
                &[],
            );
            device.cmd_draw(commands, vertex_count, 1, 0, 0);
        }
    }

    /// Records the drawing of the stars, of the probes when the frame shows
    /// them, then of what is seen through, over
    /// the lit scene colour, one draw call per transparent instance in the
    /// order given, tested against the depth buffer the lighting pass read,
    /// which stays as it is; then leaves the scene colour to be read. The
    /// command buffer must be outside a rendering scope, just after the
    /// lighting pass.
    fn record_transparent(
        &self,
        commands: vk::CommandBuffer,
        surface: &Surface,
        (frame_set, shows_probes): (vk::DescriptorSet, bool),
        transparent: &[TransparentDraw],
    ) {
        let device = &self.gpu.device;
        let color_range = subresource_range(vk::ImageAspectFlags::COLOR, 0, 1);
        let (scene_colour_image, scene_colour_view) = surface.scene_colour();
        let stars = self.stars.as_ref().map(Buffer::handle);
        if !transparent.is_empty() || stars.is_some() || shows_probes {
            change_layout(
                device,
                commands,
                scene_colour_image,
                color_range,
                SCENE_COLOUR_TO_BLENDED,
            );
            let color_attachments = [vk::RenderingAttachmentInfo::default()
                .image_view(scene_colour_view)
                .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .load_op(vk::AttachmentLoadOp::LOAD)
                .store_op(vk::AttachmentStoreOp::STORE)];
            // Tested, never written: the depth buffer stays in the layout
            // the lighting pass read it in.
            let depth_attachment = vk::RenderingAttachmentInfo::default()
                .image_view(surface.depth.1)
                .image_layout(DEPTH_READ_LAYOUT)
                .load_op(vk::AttachmentLoadOp::LOAD)
                .store_op(vk::AttachmentStoreOp::NONE);
            let rendering_info = vk::RenderingInfo::default()
                .render_area(surface.extent.into())
                .layer_count(1)
                .color_attachments(&color_attachments)
                .depth_attachment(&depth_attachment);
            // SAFETY: the command buffer is being recorded outside a
            // rendering scope; the scene colour is in the layout given here
            // and the depth buffer in the read-only one the lighting pass
            // left it in, which the pipeline only tests; both sets belong to
            // the pipeline's layout, and a draw of what is seen through only
            // exists once the geometry it names is in its set.
            unsafe {
                device.cmd_begin_rendering(commands, &rendering_info);
                self.set_viewport(commands, surface.extent);
                if let Some(stars) = stars {
                    device.cmd_bind_vertex_buffers(commands, 0, &[stars], &[0]);
                    self.record_frame_draw(
                        commands,
                        (self.pipeline.stars(), frame_set),
                        self.star_count,
                    );
                }
                if shows_probes {
                    self.record_frame_draw(
                        commands,
                        (self.pipeline.probe_view(), frame_set),
                        self.probes.view_vertex_count(),
                    );
                }
                device.cmd_bind_pipeline(
                    commands,
                    vk::PipelineBindPoint::GRAPHICS,
                    self.pipeline.transparent(),
                );
                for (set, descriptors) in
                    [(FRAME_SET, frame_set), (GEOMETRY_SET, self.geometry_set)]
                {
                    device.cmd_bind_descriptor_sets(
                        commands,
                        vk::PipelineBindPoint::GRAPHICS,
                        self.pipeline.layout(),
                        set,
                        &[descriptors],
                        &[],
                    );
                }
            }
            for draw in transparent {
                let flags = if draw.keeps_levels {
                    DRAW_KEEPS_LEVELS
                } else {
                    0
                };
                self.record_runs(
                    commands,
                    draw.set,
                    draw.instance_offset,
                    draw.first_run..draw.first_run + draw.run_count,
                    flags,
                );
            }
            // SAFETY: rendering was begun just above.
            unsafe { device.cmd_end_rendering(commands) };
        }
        change_layout(
            device,
            commands,
            scene_colour_image,
            color_range,
            SCENE_COLOUR_TO_POST,
        );
    }

    /// Records the clearing of the count of how many times each pixel is
    /// drawn, once the previous frame is done reading it. The command
    /// buffer must be outside a rendering scope.
    fn record_overdraw_clear(&self, commands: vk::CommandBuffer, overdraw: vk::Buffer) {
        let device = &self.gpu.device;
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope and the buffer may be the target of a transfer. The first
        // barrier makes the clearing wait for the previous frame's shaders,
        // the second the fragment shaders of this frame for the clearing.
        unsafe {
            device.cmd_pipeline_barrier(
                commands,
                vk::PipelineStageFlags::FRAGMENT_SHADER,
                TRANSFER,
                vk::DependencyFlags::empty(),
                &[vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                    .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)],
                &[],
                &[],
            );
            device.cmd_fill_buffer(commands, overdraw, 0, vk::WHOLE_SIZE, 0);
            device.cmd_pipeline_barrier(
                commands,
                TRANSFER,
                vk::PipelineStageFlags::FRAGMENT_SHADER,
                vk::DependencyFlags::empty(),
                &[vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                    .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE)],
                &[],
                &[],
            );
        }
    }

    /// Records that the pass that brings the picture to the screen waits
    /// for every pass before it to be done counting what drew each pixel.
    /// The command buffer must be outside a rendering scope.
    fn record_overdraw_barrier(&self, commands: vk::CommandBuffer) {
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope.
        unsafe {
            self.gpu.device.cmd_pipeline_barrier(
                commands,
                vk::PipelineStageFlags::FRAGMENT_SHADER,
                vk::PipelineStageFlags::FRAGMENT_SHADER,
                vk::DependencyFlags::empty(),
                &[vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                    .dst_access_mask(vk::AccessFlags::SHADER_READ)],
                &[],
                &[],
            );
        }
    }

    /// Begins a geometry pass on the G-buffer, the scene colour and the
    /// depth buffer. The pass that draws first clears them, and what it
    /// leaves is kept for the pass that follows the building of the pyramid
    /// of depths; that one goes on from what the first left, and keeps
    /// what it leaves for the passes after it.
    fn begin_geometry_pass(&self, commands: vk::CommandBuffer, surface: &Surface, pass: Pass) {
        let load = match pass {
            Pass::Early => vk::AttachmentLoadOp::CLEAR,
            Pass::Late => vk::AttachmentLoadOp::LOAD,
        };
        let color_attachments = surface.geometry_views.map(|view| {
            vk::RenderingAttachmentInfo::default()
                .image_view(view)
                .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .load_op(load)
                .store_op(vk::AttachmentStoreOp::STORE)
                .clear_value(CLEAR_GEOMETRY)
        });
        let depth_attachment = vk::RenderingAttachmentInfo::default()
            .image_view(surface.depth.1)
            .image_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
            .load_op(load)
            .store_op(vk::AttachmentStoreOp::STORE)
            .clear_value(vk::ClearValue {
                depth_stencil: vk::ClearDepthStencilValue {
                    depth: FAR_DEPTH,
                    stencil: 0,
                },
            });
        let rendering_info = vk::RenderingInfo::default()
            .render_area(surface.extent.into())
            .layer_count(1)
            .color_attachments(&color_attachments)
            .depth_attachment(&depth_attachment);
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope and every attachment is in the layout given here.
        unsafe {
            self.gpu
                .device
                .cmd_begin_rendering(commands, &rendering_info);
        }
    }

    /// Begins a rendering scope on `colors`, whose content is drawn over
    /// whole or added to, with the depth buffer `depth` attached when
    /// given, whose content is kept for what draws in it; then draws the
    /// triangle that covers the screen with `pipeline`. The scope is left
    /// open, for what draws after it.
    fn record_fullscreen(
        &self,
        commands: vk::CommandBuffer,
        extent: vk::Extent2D,
        frame_set: vk::DescriptorSet,
        colors: &[vk::ImageView],
        depth: Option<vk::ImageView>,
        pipeline: vk::Pipeline,
    ) {
        self.begin_fullscreen(commands, extent, colors, depth);
        let device = &self.gpu.device;
        // SAFETY: the scope was just begun with attachments that match the
        // formats of the pipeline, and the frame set belongs to the layout
        // the pipeline was built with and holds the images it reads, in the
        // layouts it reads them in.
        unsafe {
            device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::GRAPHICS, pipeline);
            device.cmd_bind_descriptor_sets(
                commands,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipeline.layout(),
                FRAME_SET,
                &[frame_set],
                &[],
            );
            device.cmd_draw(commands, FULLSCREEN_VERTEX_COUNT, 1, 0, 0);
        }
    }

    /// Begins a rendering scope on `colors`, whose content is drawn over
    /// whole or added to, with the depth buffer `depth` attached when
    /// given, whose content is kept for what draws in it, and sets the
    /// viewport that covers it.
    fn begin_fullscreen(
        &self,
        commands: vk::CommandBuffer,
        extent: vk::Extent2D,
        colors: &[vk::ImageView],
        depth: Option<vk::ImageView>,
    ) {
        let color_attachments: Vec<vk::RenderingAttachmentInfo<'_>> = colors
            .iter()
            .map(|view| {
                vk::RenderingAttachmentInfo::default()
                    .image_view(*view)
                    .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                    .load_op(vk::AttachmentLoadOp::LOAD)
                    .store_op(vk::AttachmentStoreOp::STORE)
            })
            .collect();
        let depth_attachment = depth.map(|view| {
            vk::RenderingAttachmentInfo::default()
                .image_view(view)
                .image_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
                .load_op(vk::AttachmentLoadOp::LOAD)
                .store_op(vk::AttachmentStoreOp::DONT_CARE)
        });
        let mut rendering_info = vk::RenderingInfo::default()
            .render_area(extent.into())
            .layer_count(1)
            .color_attachments(&color_attachments);
        if let Some(depth_attachment) = &depth_attachment {
            rendering_info = rendering_info.depth_attachment(depth_attachment);
        }
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope, and every attachment is in the layout given here.
        unsafe {
            self.gpu
                .device
                .cmd_begin_rendering(commands, &rendering_info);
        }
        self.set_viewport(commands, extent);
    }

    /// Records the viewport and scissor that cover an image of `extent`.
    /// The command buffer must be inside a rendering scope.
    fn set_viewport(&self, commands: vk::CommandBuffer, extent: vk::Extent2D) {
        let viewport = vk::Viewport::default()
            .width(pixels_as_f32(extent.width))
            .height(pixels_as_f32(extent.height))
            .min_depth(DEPTH_RANGE.0)
            .max_depth(DEPTH_RANGE.1);
        // SAFETY: the command buffer is recording inside a rendering scope.
        unsafe {
            self.gpu.device.cmd_set_viewport(commands, 0, &[viewport]);
            self.gpu
                .device
                .cmd_set_scissor(commands, 0, &[extent.into()]);
        }
    }

    /// Records that the task shaders that follow wait for those before
    /// them to be done with what the scene remembers. The command buffer
    /// must be outside a rendering scope.
    fn record_remembered_barrier(&self, commands: vk::CommandBuffer) {
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope.
        unsafe {
            self.gpu.device.cmd_pipeline_barrier(
                commands,
                vk::PipelineStageFlags::TASK_SHADER_EXT,
                vk::PipelineStageFlags::TASK_SHADER_EXT,
                vk::DependencyFlags::empty(),
                &[vk::MemoryBarrier::default()
                    .src_access_mask(REMEMBERED_ACCESS)
                    .dst_access_mask(REMEMBERED_ACCESS)],
                &[],
                &[],
            );
        }
    }

    /// Records the clearing of the counters of the frame, when it counts.
    /// The command buffer must be outside a rendering scope.
    fn record_counter_clear(&self, commands: vk::CommandBuffer, resources: &FrameResources) {
        let device = &self.gpu.device;
        if let Some((counters, _)) = resources.counters {
            // SAFETY: the command buffer is being recorded outside a
            // rendering scope, and the buffer may be the target of a
            // transfer. The barrier makes the shaders that count wait for
            // the counters to be cleared.
            unsafe {
                device.cmd_fill_buffer(commands, counters, 0, vk::WHOLE_SIZE, 0);
                device.cmd_pipeline_barrier(
                    commands,
                    TRANSFER,
                    COUNTING_STAGES,
                    vk::DependencyFlags::empty(),
                    &[vk::MemoryBarrier::default()
                        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                        .dst_access_mask(
                            vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE,
                        )],
                    &[],
                    &[],
                );
            }
        }
    }

    /// Records the copy of the counters of the frame to where the CPU reads
    /// them, when it counts. The command buffer must be outside a rendering
    /// scope.
    fn record_counter_copy(
        &self,
        commands: vk::CommandBuffer,
        resources: &FrameResources,
    ) -> Result<(), RenderError> {
        let device = &self.gpu.device;
        if let Some((counters, counted)) = resources.counters {
            let whole = vk::BufferCopy::default().size(
                vk::DeviceSize::try_from(COUNTERS_BYTES)
                    .map_err(|_| RenderError::ResourceTooLarge)?,
            );
            // SAFETY: the command buffer is being recorded outside a
            // rendering scope, both buffers are that long and were created
            // for these transfers. The barrier makes the copy wait for the
            // shaders that count to be done.
            unsafe {
                device.cmd_pipeline_barrier(
                    commands,
                    COUNTING_STAGES,
                    TRANSFER,
                    vk::DependencyFlags::empty(),
                    &[vk::MemoryBarrier::default()
                        .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                        .dst_access_mask(vk::AccessFlags::TRANSFER_READ)],
                    &[],
                    &[],
                );
                device.cmd_copy_buffer(commands, counters, counted, &[whole]);
            }
        }
        Ok(())
    }

    /// Records the clearing of what the centre of the screen shows. The
    /// command buffer must be outside a rendering scope.
    fn record_aimed_clear(&self, commands: vk::CommandBuffer, resources: &FrameResources) {
        let device = &self.gpu.device;
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope, and the buffer may be the target of a transfer. The
        // barrier makes the fragment shaders wait for it to be cleared.
        unsafe {
            device.cmd_fill_buffer(commands, resources.aimed.0, 0, vk::WHOLE_SIZE, 0);
            device.cmd_pipeline_barrier(
                commands,
                TRANSFER,
                vk::PipelineStageFlags::FRAGMENT_SHADER,
                vk::DependencyFlags::empty(),
                &[vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                    .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE)],
                &[],
                &[],
            );
        }
    }

    /// Records the copy of what the centre of the screen shows to where the
    /// CPU reads it. The command buffer must be outside a rendering scope.
    fn record_aimed_copy(
        &self,
        commands: vk::CommandBuffer,
        resources: &FrameResources,
    ) -> Result<(), RenderError> {
        let device = &self.gpu.device;
        let (aimed, aimed_read) = resources.aimed;
        let whole = vk::BufferCopy::default().size(
            vk::DeviceSize::try_from(AIMED_BYTES).map_err(|_| RenderError::ResourceTooLarge)?,
        );
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope, both buffers are that long and were created for these
        // transfers. The barrier makes the copy wait for the fragment
        // shaders to be done.
        unsafe {
            device.cmd_pipeline_barrier(
                commands,
                vk::PipelineStageFlags::FRAGMENT_SHADER,
                TRANSFER,
                vk::DependencyFlags::empty(),
                &[vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                    .dst_access_mask(vk::AccessFlags::TRANSFER_READ)],
                &[],
                &[],
            );
            device.cmd_copy_buffer(commands, aimed, aimed_read, &[whole]);
        }
        Ok(())
    }

    /// Records the drawing of the batches of the frame by one pass. The
    /// early pass only draws the batches that remember what was visible.
    fn record_batches(
        &self,
        commands: vk::CommandBuffer,
        extent: vk::Extent2D,
        resources: &FrameResources,
        pass: Pass,
    ) {
        let device = &self.gpu.device;
        self.set_viewport(commands, extent);
        let batches = resources
            .batches
            .into_iter()
            .flatten()
            .filter(|batch| pass == Pass::Late || batch.remembers);
        let mut is_bound = false;
        for batch in batches {
            if !is_bound {
                // SAFETY: the command buffer is recording inside a
                // rendering scope whose attachments match the pipeline,
                // and both sets belong to the pipeline's layout. A batch
                // only exists once the geometry it names is in graphics
                // memory and in its set, and a frame is only drawn once
                // the pyramid of depths is in its set.
                unsafe {
                    device.cmd_bind_pipeline(
                        commands,
                        vk::PipelineBindPoint::GRAPHICS,
                        self.pipeline.geometry(),
                    );
                    for (set, descriptors) in [
                        (FRAME_SET, resources.frame_set),
                        (GEOMETRY_SET, self.geometry_set),
                    ] {
                        device.cmd_bind_descriptor_sets(
                            commands,
                            vk::PipelineBindPoint::GRAPHICS,
                            self.pipeline.layout(),
                            set,
                            &[descriptors],
                            &[],
                        );
                    }
                }
                is_bound = true;
            }
            let mut flags = 0;
            if pass == Pass::Early {
                flags |= DRAW_IS_EARLY;
            }
            if batch.moves {
                flags |= DRAW_MOVES;
            }
            // While the culling is frozen nothing is remembered: the late
            // pass judges and draws everything, and each instance keeps the
            // level it showed.
            if batch.remembers && !resources.is_frozen {
                flags |= DRAW_REMEMBERS;
                if pass == Pass::Late {
                    flags |= DRAW_KEEPS_LEVELS;
                }
            }
            self.record_runs(
                commands,
                batch.set,
                batch.instance_offset,
                0..batch.run_count,
                flags,
            );
        }
    }

    /// Records the drawing of the shadow maps of the frame: the opaque runs
    /// of every batch, the scene first, into each cascade drawn. Glass,
    /// whose runs come after, casts nothing. The command buffer must be outside a rendering scope.
    fn record_shadows(&self, commands: vk::CommandBuffer, resources: &FrameResources) {
        let batches = resources.batches.map(|batch| {
            batch.map(|batch| ShadowBatch {
                set: batch.set,
                run_count: batch.run_count,
                instance_offset: batch.instance_offset,
            })
        });
        self.shadows.record(
            commands,
            resources.shadows,
            (resources.frame_set, self.geometry_set),
            &batches,
            &|mark| self.mark(commands, resources, mark),
        );
        self.mark(commands, resources, Mark::LightShadowsStart);
        self.light_shadows.record(
            commands,
            resources.slot,
            (resources.frame_set, self.geometry_set),
            &batches,
        );
        self.mark(commands, resources, Mark::LightShadowsEnd);
    }

    /// Records the timestamp of `mark` in a frame that times its passes,
    /// as every frame that counts does.
    fn mark(&self, commands: vk::CommandBuffer, resources: &FrameResources, mark: Mark) {
        if resources.counters.is_some()
            && let Some(slot) = self.frames.get(resources.slot)
        {
            slot.timer.record_mark(commands, mark);
        }
    }

    /// Records the drawing of the runs `runs` of the batch of `set`, whose
    /// first instance is at `instance_offset` among those of both batches:
    /// as few draw calls as the graphics card allows, each starting one
    /// task shader per run of clusters.
    fn record_runs(
        &self,
        commands: vk::CommandBuffer,
        set: vk::DescriptorSet,
        instance_offset: u32,
        runs: Range<u32>,
        flags: u32,
    ) {
        let device = &self.gpu.device;
        // SAFETY: the command buffer is recording with the cluster pipeline
        // bound, and the set belongs to the pipeline's layout and names the
        // tables of this batch.
        unsafe {
            device.cmd_bind_descriptor_sets(
                commands,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipeline.layout(),
                BATCH_SET,
                &[set],
                &[],
            );
        }
        let mut first_run = runs.start;
        while first_run < runs.end {
            let run_count = (runs.end - first_run).min(self.gpu.max_task_groups);
            let constants = DrawConstants {
                first_run,
                instance_offset,
                flags,
            };
            // SAFETY: the push constants match the pipeline layout, the runs
            // drawn are within the batch, and their number is within what
            // the device allows in one call.
            unsafe {
                device.cmd_push_constants(
                    commands,
                    self.pipeline.layout(),
                    DRAW_CONSTANT_STAGES,
                    0,
                    bytemuck::bytes_of(&constants),
                );
                self.gpu
                    .mesh_shader_loader
                    .cmd_draw_mesh_tasks(commands, run_count, 1, 1);
            }
            first_run += run_count;
        }
    }

    /// Records the drawing of the debug lines of the frame. The viewport set
    /// for the present pass still applies.
    fn record_lines(&self, commands: vk::CommandBuffer, resources: &FrameResources) {
        if resources.line_vertex_count == 0 {
            return;
        }
        let device = &self.gpu.device;
        let constants = LineConstants {
            clip_from_camera_relative: resources.clip_from_camera_relative.to_cols_array(),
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

/// The matrix that takes positions relative to a camera, in the axes of the
/// world, to the clip space of an image of the given size.
fn clip_from_camera_relative(camera: &Camera, extent: vk::Extent2D) -> Mat4 {
    let aspect_ratio = pixels_as_f32(extent.width) / pixels_as_f32(extent.height);
    clip_from_view(camera.vertical_fov, aspect_ratio, NEAR_PLANE)
        * view_from_camera_relative_world(camera.forward)
}

/// The size of an image, as the rules of occlusion take it.
fn grid_size(extent: vk::Extent2D) -> GridSize {
    GridSize {
        width: extent.width,
        height: extent.height,
    }
}

/// How the sky is read, and the target of the texel-density view.
struct FrameEnvironment {
    /// The level of the prefiltered sky a roughness of 1 reads.
    sky_top_level: f32,
    /// Texels per metre the texel-density view calls ideal.
    texel_density_target: f32,
    /// What every light written into the scene colour is multiplied by.
    pre_exposure: f32,
    /// The mean albedo the colour map of the moon shows.
    moon_map_mean: f32,
    /// Number of the point and spot lights of the frame.
    light_count: u32,
}

/// Uploads the colour map the moon is drawn with until the program gives
/// its own.
fn upload_plain_moon_map(gpu: &Arc<Gpu>, pool: vk::CommandPool) -> Result<GpuImage, RenderError> {
    let role = TextureRole::BaseColour;
    let map = MipChain::build(Image::plain(1, 1, PLAIN_MOON_MAP), role, None);
    upload_texture(gpu, pool, &EncodedTexture::uncompressed(&map), role)
}

/// The shader values of a frame of `content`, lit by `environment`.
/// The draws of what a batch drawn from `set`, its instances from
/// `instance_offset` on, sees through: one per transparent instance, with
/// the centre it is sorted by.
fn transparent_draws(
    set: vk::DescriptorSet,
    instance_offset: u32,
    runs: &[TransparentRuns],
    keeps_levels: bool,
) -> impl Iterator<Item = (TransparentDraw, Vec3)> + '_ {
    runs.iter().map(move |runs| {
        let draw = TransparentDraw {
            set,
            instance_offset,
            first_run: runs.first_run,
            run_count: runs.run_count,
            keeps_levels,
        };
        (draw, runs.centre)
    })
}

/// How many draw calls a frame makes: each batch in as many calls as its
/// runs need, twice for one that remembers what it saw while the view is
/// not frozen, then each draw of what is seen through.
fn draw_call_count(
    batches: &[Option<BatchDraw>],
    transparent: &[TransparentDraw],
    max_task_groups: u32,
    is_frozen: bool,
) -> u64 {
    let calls = |run_count: u32| u64::from(run_count.div_ceil(max_task_groups));
    let opaque: u64 = batches
        .iter()
        .flatten()
        .map(|batch| {
            let pass_count = if batch.remembers && !is_frozen {
                REMEMBERING_PASS_COUNT
            } else {
                1
            };
            pass_count * calls(batch.run_count)
        })
        .sum();
    opaque
        + transparent
            .iter()
            .map(|draw| calls(draw.run_count))
            .sum::<u64>()
}

fn frame_uniforms(
    frame: &Frame<'_>,
    content: &FrameContent,
    environment: &FrameEnvironment,
) -> FrameUniforms {
    let motion = &content.motion;
    let culling = &content.culling;
    let screen = ScreenProjection::new(culling.clip_from_viewpoint_relative, culling.depth_size);
    let sky = SkyUniforms::new(&frame.sky, frame.camera.position);
    let celestial = CelestialUniforms::new(
        &frame.celestial,
        frame.sky.sun.illuminance_lux,
        frame.sky.moon.illuminance_lux,
        environment.moon_map_mean,
        frame.camera.vertical_fov,
        content.extent.height,
    );
    #[expect(
        clippy::cast_precision_loss,
        reason = "a small exponent, which a float holds exactly"
    )]
    let fresnel_exponent = FRESNEL_EXPONENT as f32;
    FrameUniforms {
        clip_from_camera_relative: content.clip_from_camera_relative.to_cols_array(),
        camera_relative_from_clip: content.clip_from_camera_relative.inverse().to_cols_array(),
        camera_position: frame.camera.position.extend(0.0).to_array(),
        culling_position: culling.position.extend(0.0).to_array(),
        frustum_planes: Frustum::new(culling.clip_from_viewpoint_relative).planes(),
        screen_right: screen.right_and_scale(),
        screen_down: screen.down_and_scale(),
        view_forward: screen.forward_and_near(),
        direction_to_sun: sky.direction_to_sun,
        sun_illuminance: sky.sun_illuminance,
        direction_to_moon: sky.direction_to_moon,
        moon_illuminance: sky.moon_illuminance,
        atmosphere_planet: sky.planet,
        atmosphere_rayleigh: sky.rayleigh,
        atmosphere_mie: sky.mie,
        atmosphere_ozone: sky.ozone,
        atmosphere_layers: sky.layers,
        night_sky: sky.night_sky,
        shading_rules: [
            MIN_ROUGHNESS,
            DIELECTRIC_REFLECTANCE,
            MIN_COSINE,
            fresnel_exponent,
        ],
        environment: [
            environment.sky_top_level,
            environment.texel_density_target,
            FOLIAGE_WRAP,
            FOLIAGE_SCATTER_ALPHA,
        ],
        specular_filter: [
            PIXEL_FILTER_VARIANCE,
            MAX_FILTER_ALPHA_SQUARED,
            DISC_WIDENING,
            DISC_WIDENING_BIAS,
        ],
        level_choice: [
            culling.detail.error_scale(),
            1.0 + HYSTERESIS,
            frame.detail.fade_time.max(0.0),
            content.now,
        ],
        vanishing: frame.detail.vanishing.map_or([0.0; 4], |vanishing| {
            [vanishing.smallest_slope(), vanishing.cover_size, 0.0, 0.0]
        }),
        view_mode: frame.view.mode(),
        counts_culling: u32::from(frame.counts_culling),
        depth_width: culling.depth_size.width,
        depth_height: culling.depth_size.height,
        pyramid_level_count: culling.depth_size.pyramid_level_count(),
        level_parity: content.level_parity,
        chooses_levels: u32::from(!content.is_frozen),
        target_width: content.extent.width,
        target_height: content.extent.height,
        pre_exposure: environment.pre_exposure,
        light_count: environment.light_count,
        temporal_index: motion.temporal_index,
        previous_clip_from_camera_relative: motion
            .previous_clip_from_camera_relative
            .to_cols_array(),
        temporal_jitter: [motion.jitter_share.x, motion.jitter_share.y, 0.0, 0.0],
        overdraw_ramp: OVERDRAW_RAMP.map(|colour| colour.extend(1.0).to_array()),
        moon_surface: celestial.moon_surface,
        celestial: celestial.celestial,
        world_from_equatorial: celestial.world_from_equatorial,
        camera_forward: frame
            .camera
            .forward
            .normalize_or_zero()
            .extend(0.0)
            .to_array(),
        light_grid: [FIRST_SLICE_END, slices_per_log(), LIGHT_DISTANCE_BIAS, 0.0],
        light_complexity_ramp: LIGHT_COMPLEXITY_RAMP.map(|colour| colour.extend(1.0).to_array()),
        light_shadow_biases: [
            frame.light_shadows.depth_bias,
            frame.light_shadows.normal_bias,
            frame.light_shadows.filter_radius,
            0.0,
        ],
    }
}

/// The set of each frame in flight, in the order of the frames.
fn frame_sets(frames: &[FrameSlot]) -> Vec<vk::DescriptorSet> {
    frames.iter().map(|slot| slot.frame_set).collect()
}

/// Points the set of each frame in flight to what the probes of indirect
/// light hold, and to the values of its own frames. No frame may still be
/// drawing.
fn write_probe_views(pipeline: &ClusterPipeline, frames: &[FrameSlot], views: &ProbeViews) {
    for (slot, uniforms) in frames.iter().zip(views.uniforms) {
        pipeline.write_probes(slot.frame_set, uniforms, views);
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

#[cfg(test)]
mod tests {
    use coriolis_core::math::{Aabb, Vec2, Vec4, WORLD_FORWARD};
    use coriolis_core::mesh::Mesh;
    use coriolis_core::solid::Solid;
    use coriolis_geometry::{ClusteredMesh, DetailedMesh};

    use super::*;
    use crate::atmosphere::AtmosphereLight;
    use crate::exposure::{BloomBlur, BloomSettings, ExposureSettings, Eye, MAX_BLOOM_BLURS};
    use crate::lights::{LightKey, LightShadow, LightShape};
    use crate::material::{Material, MaterialMap};
    use crate::scene::LevelSettings;
    use crate::temporal::TEMPORAL_CYCLE;
    use crate::temporal_aa::{jitter, screen_share, shifted};

    const TOLERANCE: f32 = 1e-3;

    fn frame(camera: Camera) -> Frame<'static> {
        Frame {
            camera,
            sky: SkyLights {
                sun: AtmosphereLight {
                    direction: Vec3::new(0.0, 0.0, 5.0),
                    illuminance_lux: SUN_LUX,
                },
                moon: AtmosphereLight {
                    direction: Vec3::new(1.0, 0.0, -1.0),
                    illuminance_lux: MOON_LUX,
                },
            },
            celestial: CelestialSphere::UNTURNED,
            picture: Picture {
                illuminance_lux: 1.0,
                exposure: ExposureSettings {
                    dusk_ev100: 8.0,
                    night_darkness: 0.5,
                    night_ev100: 0.0,
                    light_adaptation_stops: 12.0,
                    dark_adaptation_stops: 2.0,
                    speed_up: 3.0,
                    speed_down: 1.0,
                    low_percent: 10.0,
                    high_percent: 90.0,
                    night_low_percent: 70.0,
                    night_high_percent: 98.0,
                },
                bloom: BloomSettings {
                    intensity: 0.0,
                    size_scale: 1.0,
                    ceiling_stops: 4.0,
                    blurs: [BloomBlur::default(); MAX_BLOOM_BLURS],
                },
                eye: Eye::Settles,
            },
            moving: &[],
            moving_lights: &[],
            lines: &[],
            overlay: None,
            view: DebugView::Clusters,
            detail: DetailSettings {
                level_threshold: 1.0,
                fade_time: 0.25,
                vanishing: Some(Vanishing {
                    smallest_angle: 0.01,
                    cover_size: 0.5,
                }),
            },
            shadows: ShadowSettings {
                cascade_ends: [4.0, 15.0, 50.0, 150.0],
                far_distance: 1000.0,
                far_interval: 4,
                depth_bias: 1.0,
                normal_bias: 1.5,
                filter_radius: 2.0,
                contact_length: 0.25,
            },
            light_shadows: LightShadowSettings {
                priority_shadows: 16,
                nearest_shadows: 8,
                depth_bias: 1.0,
                normal_bias: 1.5,
                filter_radius: 2.0,
            },
            counts_culling: true,
            freezes_culling: false,
            sky_occlusion: SkyOcclusionSettings {
                enabled: true,
                rays_per_pixel: 2,
                max_distance: 1.0,
                blur_radius: 4,
                depth_threshold: 0.03,
                normal_threshold_degrees: 30.0,
                history_frames: 16,
            },
            // Off, so that a still picture stays still: the probes follow
            // the clock. The tests of the probes turn them on.
            indirect_light: IndirectLightSettings {
                enabled: false,
                ..crate::probes::lighting_file_settings()
            },
            probe_samples: &[],
            temporal_aa: None,
        }
    }

    const EXTENT: vk::Extent2D = vk::Extent2D {
        width: 800,
        height: 800,
    };

    /// Illuminance of the sun of the tests above the atmosphere, in lux.
    const SUN_LUX: f32 = 120_000.0;

    /// Illuminance of the moon of the tests above the atmosphere, in lux.
    const MOON_LUX: f32 = 0.26;

    /// What a frame drawn through `clip_from_camera_relative` and culled
    /// from `culling` holds, whose levels of detail are read from the word
    /// `level_parity` of each instance, and chosen anew unless the culling
    /// `is_frozen`, at `now`, in seconds.
    fn content(
        clip_from_camera_relative: Mat4,
        culling: CullingView,
        level_parity: u32,
        is_frozen: bool,
        now: f32,
    ) -> FrameContent {
        FrameContent {
            moving: Batch::default(),
            moving_materials: MaterialTable::default(),
            line_vertices: Vec::new(),
            clip_from_camera_relative,
            extent: EXTENT,
            culling,
            is_frozen,
            level_parity,
            now,
            motion: FrameMotion {
                temporal_index: 0,
                jitter_share: Vec2::ZERO,
                unshifted_clip_from_camera_relative: clip_from_camera_relative,
                previous_clip_from_camera_relative: clip_from_camera_relative,
                moving: Vec::new(),
                mixing: None,
            },
        }
    }

    /// The shader values of `frame` of `content`.
    fn uniforms_of(frame: &Frame<'_>, content: &FrameContent) -> FrameUniforms {
        frame_uniforms(
            frame,
            content,
            &FrameEnvironment {
                sky_top_level: 5.0,
                texel_density_target: 512.0,
                pre_exposure: 0.5,
                moon_map_mean: 0.25,
                light_count: 3,
            },
        )
    }

    fn culling_from(camera: &Camera) -> CullingView {
        CullingView {
            position: camera.position,
            clip_from_viewpoint_relative: clip_from_camera_relative(camera, EXTENT),
            depth_size: grid_size(EXTENT),
            detail: DetailProjection::new(
                &ScreenProjection::new(
                    clip_from_camera_relative(camera, EXTENT),
                    grid_size(EXTENT),
                ),
                1.0,
            ),
        }
    }

    #[test]
    fn the_shaders_project_relative_to_the_camera() {
        let far_away = Vec3::new(4000.0, -4000.0, 100.0);
        let camera = Camera {
            position: far_away,
            forward: WORLD_FORWARD,
            vertical_fov: 1.0,
        };
        let uniforms = uniforms_of(
            &frame(camera),
            &content(
                clip_from_camera_relative(&camera, EXTENT),
                culling_from(&camera),
                0,
                false,
                0.0,
            ),
        );
        assert_eq!(uniforms.culling_position[..3], far_away.to_array());
        assert_eq!(uniforms.camera_position[..3], far_away.to_array());
        // A point ten metres ahead of the camera, once the camera is
        // subtracted, lands in the middle of the screen ten metres deep.
        let relative = (far_away + WORLD_FORWARD * 10.0) - far_away;
        let clip =
            Mat4::from_cols_array(&uniforms.clip_from_camera_relative) * relative.extend(1.0);
        assert!((clip.x / clip.w).abs() < TOLERANCE);
        assert!((clip.y / clip.w).abs() < TOLERANCE);
        assert!((clip.w - 10.0).abs() < TOLERANCE);
        // The planes are those of that matrix: the point is inside them all.
        for plane in uniforms.frustum_planes {
            assert!(Vec4::from_array(plane).dot(relative.extend(1.0)) > 0.0);
        }
    }

    #[test]
    fn the_frame_tells_the_shaders_how_to_draw_and_whether_to_count() {
        let camera = Camera {
            position: Vec3::ZERO,
            forward: WORLD_FORWARD,
            vertical_fov: 1.0,
        };
        let uniforms = uniforms_of(
            &frame(camera),
            &content(Mat4::IDENTITY, culling_from(&camera), 1, false, 12.5),
        );
        assert_eq!(uniforms.view_mode, VIEW_CLUSTERS);
        assert_eq!(uniforms.counts_culling, 1);
        // The levels are chosen anew, read from the word the previous frame
        // wrote, and a lighter level must fit by the margin.
        assert_eq!((uniforms.level_parity, uniforms.chooses_levels), (1, 1));
        assert!((uniforms.level_choice[1] - (1.0 + HYSTERESIS)).abs() < TOLERANCE);
        assert!(uniforms.level_choice[0] > 0.0);
        // Fades are timed with the time of the frame.
        assert_eq!(uniforms.level_choice[2..], [0.25, 12.5]);
        // Small objects are judged on the tangent of the server's angle.
        assert!((uniforms.vanishing[0] - 0.01_f32.tan()).abs() < 1e-7);
        assert!((uniforms.vanishing[1] - 0.5).abs() < TOLERANCE);
        let nothing_left_out = Frame {
            detail: DetailSettings {
                vanishing: None,
                ..frame(camera).detail
            },
            ..frame(camera)
        };
        let uniforms = uniforms_of(
            &nothing_left_out,
            &content(Mat4::IDENTITY, culling_from(&camera), 1, false, 0.0),
        );
        assert!(uniforms.vanishing[0].abs() < f32::EPSILON);
        // The sun direction reaches the shader normalised.
        assert!((uniforms.direction_to_sun[2] - 1.0).abs() < TOLERANCE);
        let modes = DebugView::ALL.map(DebugView::mode);
        assert_eq!(
            modes,
            [
                VIEW_LIT,
                VIEW_CLUSTERS,
                VIEW_OBJECTS,
                VIEW_LODS,
                VIEW_LIT,
                VIEW_BASE_COLOUR,
                VIEW_WORLD_NORMAL,
                VIEW_ROUGHNESS,
                VIEW_METAL,
                VIEW_OCCLUSION,
                VIEW_EMISSIVE,
                VIEW_LIGHTING_ONLY,
                VIEW_UNLIT,
                VIEW_TEXEL_DENSITY,
                VIEW_LAYERS,
                VIEW_OVERDRAW,
                VIEW_SKY_OCCLUSION,
                VIEW_SHADOW_CASCADES,
                VIEW_LIGHT_COMPLEXITY,
                VIEW_MOTION_VECTORS,
                VIEW_INDIRECT_LIGHT,
                VIEW_REFLECTIONS,
                VIEW_LIT
            ]
        );
    }

    #[test]
    #[expect(clippy::float_cmp, reason = "the values are copied unchanged")]
    fn the_shaders_draw_through_the_shifted_camera_and_find_the_previous_frame() {
        let camera = Camera {
            position: Vec3::new(4.0, 5.0, 1.7),
            forward: WORLD_FORWARD,
            vertical_fov: 1.0,
        };
        let unshifted = clip_from_camera_relative(&camera, EXTENT);
        let jitter_share = screen_share(jitter(3), EXTENT);
        let drawn_through = shifted(unshifted, jitter_share);
        let previous = unshifted * Mat4::from_translation(Vec3::new(0.1, 0.0, 0.0));
        let frame = frame(camera);
        let culling = CullingView {
            position: camera.position,
            clip_from_viewpoint_relative: drawn_through,
            depth_size: grid_size(EXTENT),
            detail: DetailProjection::new(
                &ScreenProjection::new(drawn_through, grid_size(EXTENT)),
                frame.detail.level_threshold,
            ),
        };
        let content = FrameContent {
            motion: FrameMotion {
                temporal_index: 3,
                jitter_share,
                unshifted_clip_from_camera_relative: unshifted,
                previous_clip_from_camera_relative: previous,
                moving: Vec::new(),
                mixing: None,
            },
            ..content(drawn_through, culling, 0, false, 0.0)
        };
        assert_eq!(content.motion.clip_from_camera_relative(), drawn_through);
        let uniforms = uniforms_of(&frame, &content);
        assert_eq!(
            uniforms.clip_from_camera_relative,
            drawn_through.to_cols_array()
        );
        let undone = Mat4::from_cols_array(&uniforms.camera_relative_from_clip) * drawn_through;
        assert!(undone.abs_diff_eq(Mat4::IDENTITY, TOLERANCE));
        assert_eq!(
            uniforms.previous_clip_from_camera_relative,
            previous.to_cols_array()
        );
        assert_eq!(
            uniforms.temporal_jitter,
            [jitter_share.x, jitter_share.y, 0.0, 0.0]
        );
        assert_eq!(uniforms.temporal_index, 3);
    }

    #[test]
    fn every_view_has_a_name_of_its_own_that_finds_it_again() {
        let names: Vec<&str> = DebugView::ALL.iter().map(|view| view.name()).collect();
        for (place, name) in names.iter().enumerate() {
            assert!(!names[..place].contains(name), "{name} twice");
            assert_eq!(DebugView::from_name(name), Some(DebugView::ALL[place]));
        }
        assert_eq!(DebugView::default().name(), "lit");
        assert_eq!(DebugView::from_name("overdraw"), Some(DebugView::Overdraw));
        assert_eq!(
            DebugView::from_name("sky_occlusion"),
            Some(DebugView::SkyOcclusion)
        );
        assert!(!DebugView::SkyOcclusion.shows_light());
        assert_eq!(
            DebugView::from_name("shadow_cascades"),
            Some(DebugView::ShadowCascades)
        );
        assert!(DebugView::ShadowCascades.shows_light());
        assert_eq!(
            DebugView::from_name("light_complexity"),
            Some(DebugView::LightComplexity)
        );
        assert!(!DebugView::LightComplexity.shows_light());
        assert_eq!(
            DebugView::from_name("motion_vectors"),
            Some(DebugView::MotionVectors)
        );
        assert!(!DebugView::MotionVectors.shows_light());
        assert_eq!(
            DebugView::from_name("indirect_light"),
            Some(DebugView::IndirectLight)
        );
        assert!(DebugView::IndirectLight.shows_light());
        assert_eq!(
            DebugView::from_name("reflections"),
            Some(DebugView::Reflections)
        );
        assert!(DebugView::Reflections.shows_light());
        assert_eq!(DebugView::from_name("probes"), Some(DebugView::Probes));
        assert_eq!(DebugView::ALL.last(), Some(&DebugView::Probes));
        // The view of the normals is named after the axes it is drawn in.
        assert_eq!(DebugView::from_name("normal"), None);
        assert_eq!(
            DebugView::from_name("world_normal"),
            Some(DebugView::WorldNormal)
        );
    }

    #[test]
    #[expect(clippy::float_cmp, reason = "the values are copied unchanged")]
    fn the_frame_gives_the_shaders_the_sky_and_how_to_light() {
        let camera = Camera {
            position: Vec3::new(3.0, -2.0, 1.5),
            forward: WORLD_FORWARD,
            vertical_fov: 1.0,
        };
        let clip = clip_from_camera_relative(&camera, EXTENT);
        let uniforms = uniforms_of(
            &frame(camera),
            &content(clip, culling_from(&camera), 0, false, 0.0),
        );
        // The lights and their grid.
        assert_eq!(uniforms.light_count, 3);
        assert_eq!(uniforms.camera_forward, [0.0, 1.0, 0.0, 0.0]);
        assert_eq!(uniforms.light_grid[0], FIRST_SLICE_END);
        assert_eq!(uniforms.light_grid[2], LIGHT_DISTANCE_BIAS);
        assert_eq!(
            uniforms.light_complexity_ramp[0],
            LIGHT_COMPLEXITY_RAMP[0].extend(1.0).to_array()
        );
        // The inverse takes a point of the screen back where it came from.
        let ahead = WORLD_FORWARD * 10.0 + Vec3::new(1.0, 0.0, -0.5);
        let projected = clip * ahead.extend(1.0);
        let back =
            Mat4::from_cols_array(&uniforms.camera_relative_from_clip) * (projected / projected.w);
        assert!((back.truncate() / back.w).abs_diff_eq(ahead, TOLERANCE));
        // The lights and the atmosphere, seen from the camera's altitude.
        let sky = SkyUniforms::new(&frame(camera).sky, camera.position);
        assert_eq!(uniforms.direction_to_sun, sky.direction_to_sun);
        assert_eq!(uniforms.direction_to_sun[3], SUN_LUX);
        assert_eq!(uniforms.sun_illuminance, sky.sun_illuminance);
        assert_eq!(uniforms.direction_to_moon[3], MOON_LUX);
        assert_eq!(uniforms.moon_illuminance, sky.moon_illuminance);
        assert_eq!(uniforms.atmosphere_planet, sky.planet);
        assert_eq!(uniforms.atmosphere_layers, sky.layers);
        assert_eq!(uniforms.night_sky, sky.night_sky);
        assert_eq!(uniforms.pre_exposure, 0.5);
        assert_eq!(
            uniforms.shading_rules,
            [MIN_ROUGHNESS, DIELECTRIC_REFLECTANCE, MIN_COSINE, 5.0]
        );
        assert_eq!(uniforms.environment[..2], [5.0, 512.0]);
        assert_eq!(
            uniforms.specular_filter,
            [
                PIXEL_FILTER_VARIANCE,
                MAX_FILTER_ALPHA_SQUARED,
                DISC_WIDENING,
                DISC_WIDENING_BIAS
            ]
        );
        assert_eq!((uniforms.target_width, uniforms.target_height), (800, 800));
    }

    #[test]
    fn the_centre_of_the_screen_names_an_instance_of_the_scene_or_nothing() {
        let objects: u64 = 10;
        let (seventh, last) = (7, objects - 1);
        let depth = u64::from(0.25_f32.to_bits()) << u32::BITS;
        assert_eq!(aimed_place(depth | seventh, objects), Some(7));
        assert_eq!(aimed_place(depth, objects), Some(0));
        // Nothing drawn there: the sky.
        assert_eq!(aimed_place(0, objects), None);
        // Something that moves, after the instances of the scene.
        assert_eq!(aimed_place(depth | objects, objects), None);
        // The nearer surface keeps the larger word: depth is reversed.
        let nearer = u64::from(0.5_f32.to_bits()) << u32::BITS;
        assert!((nearer | 1) > (depth | last));
    }

    #[test]
    fn frozen_culling_judges_from_where_it_was_frozen_while_the_camera_draws() {
        let frozen_at = Camera {
            position: Vec3::new(10.0, 20.0, 2.0),
            forward: WORLD_FORWARD,
            vertical_fov: 1.0,
        };
        let flying = Camera {
            position: Vec3::new(-40.0, 5.0, 30.0),
            forward: Vec3::X,
            vertical_fov: 1.0,
        };
        let drawn_through = clip_from_camera_relative(&flying, EXTENT);
        let uniforms = uniforms_of(
            &frame(flying),
            &content(drawn_through, culling_from(&frozen_at), 0, true, 0.0),
        );
        // Each object keeps the level of detail it showed.
        assert_eq!(uniforms.chooses_levels, 0);
        // The scene is drawn from the flying camera.
        assert_eq!(uniforms.camera_position[..3], flying.position.to_array());
        let ahead_of_flying = Mat4::from_cols_array(&uniforms.clip_from_camera_relative)
            * Vec4::new(5.0, 0.0, 0.0, 1.0);
        assert!((ahead_of_flying.x / ahead_of_flying.w).abs() < TOLERANCE);
        assert!((ahead_of_flying.w - 5.0).abs() < TOLERANCE);
        // What is worth drawing is judged from where the view was frozen:
        // a point ahead of that viewpoint is inside its planes, and it is
        // the direction the depths of the pyramid are measured along.
        assert_eq!(
            uniforms.culling_position[..3],
            frozen_at.position.to_array()
        );
        let ahead = WORLD_FORWARD * 10.0;
        for plane in uniforms.frustum_planes {
            assert!(Vec4::from_array(plane).dot(ahead.extend(1.0)) > 0.0);
        }
        let forward = Vec4::from_array(uniforms.view_forward);
        assert!(forward.truncate().abs_diff_eq(WORLD_FORWARD, TOLERANCE));
        assert!((forward.w - NEAR_PLANE).abs() < TOLERANCE);
        assert_eq!((uniforms.depth_width, uniforms.depth_height), (800, 800));
        assert_eq!(
            uniforms.pyramid_level_count,
            grid_size(EXTENT).pyramid_level_count()
        );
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

    /// Brightness of the pixel of `picture` where `point`, relative to
    /// the camera, lands through `clip`: the sum of its three channels.
    fn brightness_at(picture: &Image, clip: Mat4, point: Vec3) -> u32 {
        colour_at(picture, clip, point).into_iter().sum()
    }

    /// Red, green and blue of the pixel of `picture` where `point`, relative
    /// to the camera, lands through `clip`.
    fn colour_at(picture: &Image, clip: Mat4, point: Vec3) -> [u32; 3] {
        let projected = clip * point.extend(1.0);
        let ndc = projected.truncate() / projected.w;
        let share = (ndc.truncate() + Vec2::ONE) * 0.5;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a point in view lands on a pixel of the picture"
        )]
        let (column, row) = (
            (share.x * pixels_as_f32(picture.width())) as usize,
            (share.y * pixels_as_f32(picture.height())) as usize,
        );
        let start = (row * picture.width() as usize + column) * 4;
        [0, 1, 2].map(|channel| u32::from(picture.pixels()[start + channel]))
    }

    /// The share of the light of the open ground the floor of a closed room
    /// may get from the probes: none, but for what rounding leaves.
    const CLOSED_ROOM_SHARE: f32 = 1e-3;

    /// The share of the light of the open ground the floor of a room open to
    /// the sun by a doorway gets at least from the probes.
    const OPEN_ROOM_SHARE: f32 = 0.02;

    /// How many times its reaction time the light of the probes may take to
    /// go nine tenths of the way to a change in a room: light that bounces
    /// more than once goes through the history of the probes at each
    /// bounce, so a room follows later than a single probe. On the owner's
    /// PC the room of these tests took about 2.0 reaction times, the lit
    /// room of the test ground 1.6 (step 10, open at the stop point).
    const REACTION_ALLOWANCE: f32 = 2.5;

    /// The share of the way to a change the reaction is measured to.
    const REACTION_SHARE: f32 = 0.9;

    /// How many reaction times the light is left to follow a change before
    /// and after it is measured.
    const FOLLOWING_REACTIONS: f32 = 4.0;

    /// Frames the probes settle in before a reading, every probe updated in
    /// every frame.
    const PROBE_SETTLING_FRAMES: usize = 60;

    /// Adds to `renderer` a mesh made of `boxes`, each given by two
    /// corners.
    fn boxes_mesh(renderer: &mut Renderer, boxes: &[(Vec3, Vec3)]) -> MeshHandle {
        let solids: Vec<Aabb> = boxes
            .iter()
            .map(|(a, b)| Aabb::from_corners(*a, *b))
            .collect();
        let mesh = Mesh::from_solids(solids.iter().map(|solid| Solid::Box(*solid))).unwrap();
        let (low, high) = solids.iter().fold(
            (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
            |(low, high), solid| (low.min(solid.min()), high.max(solid.max())),
        );
        let clustered = ClusteredMesh::build(&mesh).unwrap();
        renderer
            .add_mesh(
                &DetailedMesh::from_parts(
                    vec![clustered.clone()],
                    vec![0.0],
                    clustered.bounds(),
                    high - low,
                )
                .unwrap(),
            )
            .unwrap()
    }

    /// A grey instance of `mesh` where it was built.
    fn grey(mesh: MeshHandle) -> Instance {
        Instance {
            mesh,
            material: plain_grey().into(),
            tint: Vec3::ONE,
            emissive: 1.0,
            emissive_bounces: true,
            world_from_local: Mat4::IDENTITY,
            levels: LevelSettings::default(),
        }
    }

    /// Sets as the scene of `renderer` a wide ground and on it a room 4 m
    /// by 4 m and 3 m high inside, its walls and roof 0.2 m thick, with a
    /// doorway 2 m wide and 2 m high through its south wall when
    /// `is_open`, all of `material`; and gives the mesh of a panel that
    /// closes that doorway.
    fn probe_room(renderer: &mut Renderer, is_open: bool, material: Material) -> MeshHandle {
        let ground = (Vec3::new(-50.0, -50.0, -0.2), Vec3::new(50.0, 50.0, 0.0));
        let mut boxes = vec![
            ground,
            (Vec3::new(-2.2, -2.2, 0.0), Vec3::new(-2.0, 2.2, 3.2)),
            (Vec3::new(2.0, -2.2, 0.0), Vec3::new(2.2, 2.2, 3.2)),
            (Vec3::new(-2.0, 2.0, 0.0), Vec3::new(2.0, 2.2, 3.2)),
            (Vec3::new(-2.2, -2.2, 3.0), Vec3::new(2.2, 2.2, 3.2)),
        ];
        let doorway = (Vec3::new(-1.0, -2.2, 0.0), Vec3::new(1.0, -2.0, 2.0));
        if is_open {
            boxes.extend([
                (Vec3::new(-2.0, -2.2, 0.0), Vec3::new(-1.0, -2.0, 3.2)),
                (Vec3::new(1.0, -2.2, 0.0), Vec3::new(2.0, -2.0, 3.2)),
                (Vec3::new(-1.0, -2.2, 2.0), Vec3::new(1.0, -2.0, 3.2)),
            ]);
        } else {
            boxes.push((Vec3::new(-2.0, -2.2, 0.0), Vec3::new(2.0, -2.0, 3.2)));
        }
        let room = boxes_mesh(renderer, &boxes);
        let panel = boxes_mesh(
            renderer,
            &[(doorway.0 - Vec3::Y * 0.1, doorway.1 - Vec3::Y * 0.2)],
        );
        let room = Instance {
            material: material.into(),
            ..grey(room)
        };
        renderer.set_scene(&[room]).unwrap();
        panel
    }

    /// The material of a [`grey`] instance.
    fn plain_grey() -> Material {
        Material::plain(Vec3::splat(0.5))
    }

    /// A grey material whose map holds how much of it is metal, `metal` of
    /// 255 everywhere, under a factor of 1, as every material with maps.
    fn mapped_grey(renderer: &mut Renderer, metal: u8) -> Material {
        const SIDE: u32 = 32;
        let map = MipChain::build(
            Image::plain(SIDE, SIDE, [u8::MAX, u8::MAX, metal, u8::MAX]),
            TextureRole::Data,
            None,
        );
        let texture = renderer
            .add_texture(&EncodedTexture::uncompressed(&map), TextureRole::Data)
            .unwrap();
        Material {
            metal: 1.0,
            roughness_metal_map: Some(MaterialMap {
                texture: Some(texture),
                second_uv: false,
            }),
            ..plain_grey()
        }
    }

    /// The middle of the floor of the room of [`probe_room`], then a point
    /// of the open ground south of it.
    const ROOM_SAMPLES: [ProbeSample; 2] = [
        ProbeSample {
            position: Vec3::ZERO,
            normal: Vec3::Z,
        },
        ProbeSample {
            position: Vec3::new(0.0, -12.0, 0.0),
            normal: Vec3::Z,
        },
    ];

    /// A frame inside the room of [`probe_room`], the sun high in the
    /// south, shining in through its doorway, the light of the probes
    /// measured at [`ROOM_SAMPLES`].
    fn room_frame(moving: &[Instance], indirect_light: IndirectLightSettings) -> Frame<'_> {
        let camera = Camera {
            position: Vec3::new(0.0, 1.0, 1.5),
            forward: Vec3::NEG_Y,
            vertical_fov: 1.0,
        };
        let mut frame = Frame {
            moving,
            indirect_light,
            probe_samples: &ROOM_SAMPLES,
            view: DebugView::Lit,
            ..frame(camera)
        };
        frame.sky.sun.direction = Vec3::new(0.0, -1.0, 1.2);
        frame
    }

    /// The brightness of the light of the probes at each of
    /// [`ROOM_SAMPLES`] in `figures`; none until the readings of a frame
    /// that measured them come back.
    fn room_light(figures: &FrameFigures) -> Option<[f32; 2]> {
        (figures.indirect_light.reading_count == ROOM_SAMPLES.len()).then(|| {
            [0, 1].map(|sample| {
                figures.indirect_light.readings[sample]
                    .light
                    .dot(crate::probes::LUMINANCE_WEIGHTS)
            })
        })
    }

    /// The light of the probes at [`ROOM_SAMPLES`] once settled in the
    /// room of [`probe_room`].
    fn settled_room_light(is_open: bool) -> [f32; 2] {
        let mut renderer = Renderer::without_window(SurfaceSize {
            width: 320,
            height: 240,
        })
        .unwrap();
        probe_room(&mut renderer, is_open, plain_grey());
        let settling = crate::probes::lighting_file_settings().settling();
        let mut figures = FrameFigures::default();
        for _ in 0..PROBE_SETTLING_FRAMES {
            figures = renderer.draw(room_frame(&[], settling)).unwrap();
        }
        room_light(&figures).unwrap()
    }

    #[test]
    #[ignore = "draws on the graphics card, which CI does not have: run with --ignored"]
    fn a_closed_room_stays_dark_inside_under_the_sun() {
        let [inside, outside] = settled_room_light(false);
        assert!(outside > 0.0, "{outside}");
        assert!(
            inside <= outside * CLOSED_ROOM_SHARE,
            "{inside} inside, {outside} outside"
        );
    }

    #[test]
    #[ignore = "draws on the graphics card, which CI does not have: run with --ignored"]
    fn a_room_open_to_the_sun_is_lit_inside() {
        let [inside, outside] = settled_room_light(true);
        assert!(
            inside >= outside * OPEN_ROOM_SHARE,
            "{inside} inside, {outside} outside"
        );
    }

    /// The light of the probes at [`ROOM_SAMPLES`] once settled on a night
    /// without moon, in the closed room of [`probe_room`], lit by `lamps`
    /// and by `panel`: the brightness and whether the emissive of a panel
    /// under its ceiling bounces.
    fn night_room_light(lamps: &[Light], panel: Option<(f32, bool)>) -> [f32; 2] {
        night_light_in_room_of(|_| plain_grey(), lamps, panel)
    }

    /// The same, the room and the ground of the material `material` makes.
    fn night_light_in_room_of(
        material: impl FnOnce(&mut Renderer) -> Material,
        lamps: &[Light],
        panel: Option<(f32, bool)>,
    ) -> [f32; 2] {
        let mut renderer = Renderer::without_window(SurfaceSize {
            width: 320,
            height: 240,
        })
        .unwrap();
        let material = material(&mut renderer);
        probe_room(&mut renderer, false, material);
        renderer.set_lights(lamps).unwrap();
        let glowing: Vec<Instance> = panel
            .map(|(nits, bounces)| {
                let mesh = boxes_mesh(
                    &mut renderer,
                    &[(Vec3::new(-0.5, -0.5, 2.7), Vec3::new(0.5, 0.5, 2.9))],
                );
                Instance {
                    material: Material {
                        emissive_nits: Vec3::splat(nits),
                        ..Material::plain(Vec3::splat(0.5))
                    }
                    .into(),
                    emissive_bounces: bounces,
                    ..grey(mesh)
                }
            })
            .into_iter()
            .collect();
        let settling = crate::probes::lighting_file_settings().settling();
        let mut figures = FrameFigures::default();
        for _ in 0..PROBE_SETTLING_FRAMES {
            let mut frame = room_frame(&glowing, settling);
            let below = Vec3::new(0.0, 0.2, -1.0);
            frame.sky.sun.direction = below;
            frame.sky.moon.direction = below;
            figures = renderer.draw(frame).unwrap();
        }
        assert_eq!(figures.indirect_light.lamps, lamps.len() as u64);
        assert_eq!(figures.indirect_light.lamps_left_out_of_cells, Some(0));
        room_light(&figures).unwrap()
    }

    /// A lamp at `position` that points at `direction`, in the tests of the
    /// light that bounces.
    fn pointed_lamp(position: Vec3, direction: Vec3) -> Light {
        Light {
            shape: LightShape::Spot {
                inner_angle: 0.3,
                outer_angle: 0.6,
            },
            position,
            direction,
            colour: Vec3::ONE,
            intensity: 1000.0,
            attenuation_radius: 20.0,
            shadow: LightShadow::Cast,
            key: LightKey(1),
        }
    }

    /// The least light, in nits, the floor of the room gets from a lamp or a
    /// panel of the tests once it has bounced.
    const LEAST_BOUNCED_NITS: f32 = 1.0;

    #[test]
    #[ignore = "draws on the graphics card, which CI does not have: run with --ignored"]
    fn a_lamp_the_camera_does_not_see_lights_by_its_bounce_what_it_does_not_face() {
        // Behind the camera, which looks south, and pointed at the ceiling:
        // the floor gets only what bounces, and nothing goes through the
        // walls.
        let [_, night_outside] = night_room_light(&[], None);
        let lamp = pointed_lamp(Vec3::new(0.0, 1.6, 1.5), Vec3::Z);
        let [inside, outside] = night_room_light(&[lamp], None);
        assert!(inside > LEAST_BOUNCED_NITS, "{inside} inside");
        assert!(
            (outside - night_outside).abs() <= inside * CLOSED_ROOM_SHARE,
            "{outside} outside, {night_outside} without the lamp, {inside} inside"
        );
    }

    #[test]
    #[ignore = "draws on the graphics card, which CI does not have: run with --ignored"]
    fn light_bounces_off_what_the_map_of_a_material_says_is_not_metal() {
        let lamp = [pointed_lamp(Vec3::new(0.0, 1.6, 1.5), Vec3::Z)];
        let [plain, _] = night_room_light(&lamp, None);
        let light = |metal| {
            let [inside, _] =
                night_light_in_room_of(|renderer| mapped_grey(renderer, metal), &lamp, None);
            inside
        };
        let (unmetallic, metallic) = (light(0), light(u8::MAX));
        assert!(plain > LEAST_BOUNCED_NITS, "{plain}");
        // The same surface, told by a factor or by a map.
        assert!(
            (unmetallic - plain).abs() <= plain * CLOSED_ROOM_SHARE,
            "{unmetallic} with a map, {plain} without"
        );
        assert!(
            metallic <= plain * CLOSED_ROOM_SHARE,
            "{metallic} off metal, {plain} off grey"
        );
    }

    #[test]
    #[ignore = "draws on the graphics card, which CI does not have: run with --ignored"]
    fn a_lamp_behind_a_wall_does_not_bounce_into_the_room() {
        let lamp = pointed_lamp(Vec3::new(0.0, -9.0, 3.0), Vec3::new(0.0, 0.8, -0.6));
        let [inside, outside] = night_room_light(&[lamp], None);
        assert!(outside > 0.0, "{outside} outside");
        assert!(
            inside <= LEAST_BOUNCED_NITS * CLOSED_ROOM_SHARE,
            "{inside} inside, {outside} outside"
        );
    }

    #[test]
    #[ignore = "draws on the graphics card, which CI does not have: run with --ignored"]
    fn a_panel_that_glows_lights_the_room_unless_a_light_does_for_it() {
        let nits = 1000.0;
        let [lit, _] = night_room_light(&[], Some((nits, true)));
        let [unlit, _] = night_room_light(&[], Some((nits, false)));
        assert!(lit > LEAST_BOUNCED_NITS, "{lit}");
        assert!(unlit <= lit * CLOSED_ROOM_SHARE, "{unlit}, {lit} bouncing");
    }

    /// The walls, the floor and the roof of a closed room 4 m by 4 m and 3 m
    /// high inside.
    const CLOSED_ROOM_BOXES: [(Vec3, Vec3); 6] = [
        (Vec3::new(-2.2, -2.2, -0.2), Vec3::new(2.2, 2.2, 0.0)),
        (Vec3::new(-2.2, -2.2, 3.0), Vec3::new(2.2, 2.2, 3.2)),
        (Vec3::new(-2.2, -2.2, 0.0), Vec3::new(-2.0, 2.2, 3.0)),
        (Vec3::new(2.0, -2.2, 0.0), Vec3::new(2.2, 2.2, 3.0)),
        (Vec3::new(-2.0, 2.0, 0.0), Vec3::new(2.0, 2.2, 3.0)),
        (Vec3::new(-2.0, -2.2, 0.0), Vec3::new(2.0, -2.0, 3.0)),
    ];

    /// A material that only glows, at `emissive_nits`.
    fn glowing(emissive_nits: Vec3) -> Material {
        Material {
            emissive_nits,
            ..Material::plain(Vec3::ZERO)
        }
    }

    /// Where the metal crate of [`crate_reflections`] is seen from: level with
    /// it from the south, its left side reflecting the west and its right side
    /// the east; and above it, its top reflecting the sky.
    const LEVEL_WITH_CRATE: Vec3 = Vec3::new(0.0, -1.8, 0.0);
    const ABOVE_CRATE: Vec3 = Vec3::new(0.0, -1.2, 1.5);

    /// What a metal crate of `roughness` turned by 45° reflects on its left
    /// side, its right side and its top, seen from `from` its centre: the
    /// colours of the view of reflections, once the probes have settled.
    /// Around it, `surroundings`, each made of
    /// boxes of one material, under a sun high in the south.
    fn crate_reflections(
        surroundings: &[(&[(Vec3, Vec3)], Material)],
        roughness: f32,
        indirect_light: IndirectLightSettings,
        from: Vec3,
    ) -> [[u32; 3]; 3] {
        const HALF_SIDE: f32 = 0.35;
        const HEIGHT: f32 = 1.4;
        let size = SurfaceSize {
            width: 320,
            height: 240,
        };
        let mut renderer = Renderer::without_window(size).unwrap();
        let mut scene: Vec<Instance> = surroundings
            .iter()
            .map(|(boxes, material)| Instance {
                material: (*material).into(),
                ..grey(boxes_mesh(&mut renderer, boxes))
            })
            .collect();
        let half = Vec3::splat(HALF_SIDE);
        let mesh = boxes_mesh(&mut renderer, &[(-half, half)]);
        scene.push(Instance {
            material: Material {
                metal: 1.0,
                roughness,
                // Black, so that the probes see around it and not it; the
                // view shows what it reflects before its colour.
                ..Material::plain(Vec3::ZERO)
            }
            .into(),
            world_from_local: Mat4::from_translation(Vec3::Z * HEIGHT)
                * Mat4::from_rotation_z(std::f32::consts::FRAC_PI_4),
            ..grey(mesh)
        });
        renderer.set_scene(&scene).unwrap();
        let camera = Camera {
            position: Vec3::Z * HEIGHT + from,
            forward: -from.normalize(),
            vertical_fov: 1.0,
        };
        for _ in 0..PROBE_SETTLING_FRAMES {
            let mut frame = Frame {
                indirect_light: indirect_light.settling(),
                view: DebugView::Reflections,
                ..frame(camera)
            };
            // Exposed for the day outside, whatever the picture holds.
            frame.picture.illuminance_lux = SUN_LUX;
            frame.picture.exposure.light_adaptation_stops = 0.0;
            frame.picture.exposure.dark_adaptation_stops = 0.0;
            frame.sky.sun.direction = Vec3::new(0.0, -1.0, 1.2);
            renderer.draw(frame).unwrap();
        }
        let picture = renderer.picture().unwrap();
        let clip = clip_from_camera_relative(
            &camera,
            vk::Extent2D {
                width: size.width,
                height: size.height,
            },
        );
        // The middle of each side of the crate.
        let middle = HALF_SIDE * std::f32::consts::FRAC_1_SQRT_2;
        [
            Vec3::new(-middle, -middle, 0.0),
            Vec3::new(middle, -middle, 0.0),
            Vec3::Z * HALF_SIDE,
        ]
        .map(|point| colour_at(&picture, clip, point - from))
    }

    /// The most a channel of a pixel, of 255, may differ where two pictures
    /// should show the same.
    const PICTURE_TOLERANCE: u32 = 6;

    #[test]
    #[ignore = "draws on the graphics card, which CI does not have: run with --ignored"]
    fn a_smooth_metal_reflects_a_coloured_panel_on_the_side_that_faces_it() {
        let panel = [(Vec3::new(1.9, -1.0, 0.4), Vec3::new(2.0, 1.0, 2.4))];
        let [west, east, _] = crate_reflections(
            &[
                (&CLOSED_ROOM_BOXES, Material::plain(Vec3::splat(0.5))),
                (&panel, glowing(Vec3::new(8000.0, 400.0, 400.0))),
            ],
            0.1,
            crate::probes::lighting_file_settings(),
            LEVEL_WITH_CRATE,
        );
        assert!(east[0] > 2 * east[1].max(1), "{east:?} east");
        assert!(east[0] > west[0] + 30, "{east:?} east, {west:?} west");
    }

    #[test]
    #[ignore = "draws on the graphics card, which CI does not have: run with --ignored"]
    fn a_metal_in_a_closed_dark_room_reflects_nothing_of_the_sky_outside() {
        for roughness in [0.1, 0.5, 0.9] {
            let sides = crate_reflections(
                &[(&CLOSED_ROOM_BOXES, Material::plain(Vec3::splat(0.5)))],
                roughness,
                crate::probes::lighting_file_settings(),
                LEVEL_WITH_CRATE,
            );
            for channel in sides[..2].as_flattened() {
                assert!(*channel <= 1, "{sides:?} at {roughness}");
            }
        }
    }

    #[test]
    #[ignore = "draws on the graphics card, which CI does not have: run with --ignored"]
    fn outdoors_a_metal_reflects_the_sky_as_it_does_without_the_probes() {
        // Black, or a rough metal would reflect some of the sunlit ground.
        let ground = [(Vec3::new(-50.0, -50.0, -0.2), Vec3::new(50.0, 50.0, 0.0))];
        for roughness in [0.1, 0.5, 0.9] {
            let [[.., with], [.., without]] = [true, false].map(|enabled| {
                crate_reflections(
                    &[(&ground, Material::plain(Vec3::ZERO))],
                    roughness,
                    IndirectLightSettings {
                        enabled,
                        ..crate::probes::lighting_file_settings()
                    },
                    ABOVE_CRATE,
                )
            });
            for (with, without) in with.iter().zip(&without) {
                assert!(
                    with.abs_diff(*without) <= PICTURE_TOLERANCE,
                    "{with} with, {without} without at {roughness}"
                );
            }
        }
    }

    #[test]
    #[ignore = "draws on the graphics card, which CI does not have: run with --ignored"]
    fn in_a_uniform_room_a_smooth_and_a_rough_metal_are_as_bright() {
        let room = [(&CLOSED_ROOM_BOXES[..], glowing(Vec3::splat(8000.0)))];
        let settings = crate::probes::lighting_file_settings();
        let smooth = crate_reflections(&room, 0.1, settings, LEVEL_WITH_CRATE);
        for roughness in [0.5, 0.9] {
            let rough = crate_reflections(&room, roughness, settings, LEVEL_WITH_CRATE);
            for (smooth, rough) in smooth[..2]
                .as_flattened()
                .iter()
                .zip(rough[..2].as_flattened())
            {
                assert!(*smooth > 30, "{smooth}");
                assert!(
                    smooth.abs_diff(*rough) <= 2 * PICTURE_TOLERANCE,
                    "{smooth} smooth, {rough} at {roughness}"
                );
            }
        }
    }

    #[test]
    #[ignore = "draws on the graphics card, which CI does not have: run with --ignored"]
    fn the_light_of_a_room_follows_its_doorway_opening_within_its_reaction_time() {
        let mut renderer = Renderer::without_window(SurfaceSize {
            width: 320,
            height: 240,
        })
        .unwrap();
        let panel = [grey(probe_room(&mut renderer, true, plain_grey()))];
        let settings = crate::probes::lighting_file_settings();
        let following =
            std::time::Duration::from_secs_f32(settings.reaction_time * FOLLOWING_REACTIONS);
        let mut follow = |moving: &[Instance]| {
            let started = Instant::now();
            let mut series = Vec::new();
            while started.elapsed() < following {
                let figures = renderer.draw(room_frame(moving, settings)).unwrap();
                if let Some([inside, _]) = room_light(&figures) {
                    series.push((started.elapsed().as_secs_f32(), inside));
                }
            }
            series
        };
        let closed = follow(&panel);
        let before = closed.last().unwrap().1;
        let opened = follow(&[]);
        let after = opened.last().unwrap().1;
        assert!(after > before, "{before} closed, {after} open");
        let reached = opened
            .iter()
            .find(|(_, light)| (light - before) / (after - before) >= REACTION_SHARE)
            .unwrap()
            .0;
        assert!(
            reached <= settings.reaction_time * REACTION_ALLOWANCE,
            "{reached} s"
        );
    }

    #[test]
    #[ignore = "draws on the graphics card, which CI does not have: run with --ignored"]
    fn a_point_light_lights_the_ground_near_it_more_than_far_from_it() {
        let size = SurfaceSize {
            width: 320,
            height: 240,
        };
        let mut renderer = Renderer::without_window(size).unwrap();
        let ground = Mesh::from_solids([Solid::Box(Aabb::from_corners(
            Vec3::new(-50.0, -50.0, -0.1),
            Vec3::new(50.0, 50.0, 0.0),
        ))])
        .unwrap();
        let clustered = ClusteredMesh::build(&ground).unwrap();
        let mesh = renderer
            .add_mesh(
                &DetailedMesh::from_parts(
                    vec![clustered.clone()],
                    vec![0.0],
                    clustered.bounds(),
                    Vec3::new(100.0, 100.0, 0.1),
                )
                .unwrap(),
            )
            .unwrap();
        renderer
            .set_scene(&[Instance {
                mesh,
                material: Material::plain(Vec3::splat(0.5)).into(),
                tint: Vec3::ONE,
                emissive: 1.0,
                emissive_bounces: true,
                world_from_local: Mat4::IDENTITY,
                levels: LevelSettings::default(),
            }])
            .unwrap();
        let camera = Camera {
            position: Vec3::new(0.0, -6.0, 4.0),
            forward: Vec3::new(0.0, 6.0, -4.0).normalize(),
            vertical_fov: 1.0,
        };
        // Night: the sun and the moon below the horizon.
        let night = || {
            let below = Vec3::new(0.0, 0.2, -1.0);
            let mut night = frame(camera);
            night.sky.sun.direction = below;
            night.sky.moon.direction = below;
            night.view = DebugView::Lit;
            night.picture.illuminance_lux = 20.0;
            night
        };
        let lamp = Light {
            shape: LightShape::Point,
            position: Vec3::new(0.0, 0.0, 1.0),
            direction: Vec3::NEG_Z,
            colour: Vec3::ONE,
            intensity: 100.0,
            attenuation_radius: 20.0,
            shadow: LightShadow::None,
            key: LightKey(1),
        };
        let mut draw = |lights: &[Light]| {
            renderer.set_lights(lights).unwrap();
            for _ in 0..=FRAMES_IN_FLIGHT {
                renderer.draw(night()).unwrap();
            }
            renderer.picture().unwrap()
        };
        let (dark, lit) = (draw(&[]), draw(&[lamp]));
        let clip = clip_from_camera_relative(
            &camera,
            vk::Extent2D {
                width: size.width,
                height: size.height,
            },
        );
        let near = Vec3::ZERO - camera.position;
        let far = Vec3::new(0.0, 15.0, 0.0) - camera.position;
        let (near_lit, far_lit) = (
            brightness_at(&lit, clip, near),
            brightness_at(&lit, clip, far),
        );
        assert!(near_lit > far_lit + 30, "{near_lit} near, {far_lit} far");
        assert!(near_lit > brightness_at(&dark, clip, near) + 30);
    }

    #[test]
    #[ignore = "draws on the graphics card, which CI does not have: run with --ignored"]
    fn a_still_picture_drawn_again_after_a_restart_is_the_same_and_differs_without_smoothing() {
        let size = SurfaceSize {
            width: 320,
            height: 240,
        };
        let mut renderer = Renderer::without_window(size).unwrap();
        let ground = grey_box(
            &mut renderer,
            Vec3::new(-50.0, -50.0, -0.1),
            Vec3::new(50.0, 50.0, 0.0),
        );
        // A box turned against the pixels, whose edges come out jagged
        // without the anti-aliasing.
        let crate_box = Instance {
            world_from_local: Mat4::from_rotation_z(0.4),
            ..grey_box(
                &mut renderer,
                Vec3::new(-1.0, -1.0, 0.0),
                Vec3::new(1.0, 1.0, 1.5),
            )
        };
        renderer.set_scene(&[ground, crate_box]).unwrap();
        let camera = Camera {
            position: Vec3::new(0.0, -6.0, 3.0),
            forward: Vec3::new(0.0, 6.0, -2.5).normalize(),
            vertical_fov: 1.0,
        };
        let smoothed = |temporal_aa| Frame {
            view: DebugView::Lit,
            temporal_aa,
            ..frame(camera)
        };
        let settings = smoothing(STILL_HISTORY_SPREAD);
        let frames = usize::try_from(2 * TEMPORAL_CYCLE).unwrap();
        let mut draw = |temporal_aa| {
            renderer.restart_history();
            for _ in 0..frames {
                renderer.draw(smoothed(temporal_aa)).unwrap();
            }
            renderer.picture().unwrap()
        };
        // The first frames of a renderer are drawn before the eye has
        // measured the scene, and the history would keep a trace of them.
        draw(None);
        // The edges of the box flicker under the shifts of the camera: the
        // variance of their pixels the first drawing leaves, as its colours,
        // must not reach the second.
        let first = draw(Some(settings));
        let again = draw(Some(settings));
        let without = draw(None);
        assert_eq!(first, again);
        assert_ne!(first, without);
    }

    /// The values of the temporal anti-aliasing of `data/lighting.ron`,
    /// the history of still pixels as wide as `still_history_spread`.
    fn smoothing(still_history_spread: f32) -> TemporalAaSettings {
        TemporalAaSettings {
            current_frame_weight: 0.1,
            sharpening: 0.25,
            history_spread: 1.0,
            still_history_spread,
            still_frame_weight: 0.04,
        }
    }

    /// How far the history of still pixels strays in the GPU tests of
    /// smoothing, as in `data/lighting.ron`.
    const STILL_HISTORY_SPREAD: f32 = 3.0;

    /// Frames a still picture is drawn for its history to settle: four
    /// cycles of the shifts of the camera.
    const SETTLING_FRAMES: u32 = 4 * TEMPORAL_CYCLE;

    #[test]
    #[ignore = "draws on the graphics card, which CI does not have: run with --ignored"]
    fn a_change_of_light_on_a_still_surface_leaves_no_trail() {
        /// Frames drawn in the new light before the picture is compared
        /// with one whose history knew no other.
        const FRAMES_AFTER_CHANGE: u32 = 4;
        /// Largest difference of brightness, over the three channels from
        /// 0 to 255, between the two at a point the shadow left or reached.
        const TRAIL_TOLERANCE: u32 = 12;
        /// Least difference of brightness the change of light makes there.
        const CHANGE_OF_LIGHT: u32 = 60;
        let size = SurfaceSize {
            width: 320,
            height: 240,
        };
        let mut renderer = Renderer::without_window(size).unwrap();
        let ground = grey_box(
            &mut renderer,
            Vec3::new(-50.0, -50.0, -0.1),
            Vec3::new(50.0, 50.0, 0.0),
        );
        let pillar = grey_box(
            &mut renderer,
            Vec3::new(-0.5, -0.5, 0.0),
            Vec3::new(0.5, 0.5, 1.5),
        );
        renderer.set_scene(&[ground, pillar]).unwrap();
        let camera = Camera {
            position: Vec3::new(0.0, -6.0, 4.0),
            forward: Vec3::new(0.0, 6.0, -4.0).normalize(),
            vertical_fov: 1.0,
        };
        // The sun as high in the east, then in the west: the light of the
        // picture stays, the shadow of the pillar swings across.
        let (east, west) = (Vec3::new(1.0, 0.0, 1.0), Vec3::new(-1.0, 0.0, 1.0));
        let lit_from = |direction: Vec3| {
            let mut lit = frame(camera);
            lit.sky.sun.direction = direction;
            lit.view = DebugView::Lit;
            lit.temporal_aa = Some(smoothing(STILL_HISTORY_SPREAD));
            lit
        };
        let mut draw = |direction: Vec3, frames: u32, restarts: bool| {
            if restarts {
                renderer.restart_history();
            }
            for _ in 0..frames {
                renderer.draw(lit_from(direction)).unwrap();
            }
            renderer.picture().unwrap()
        };
        let before = draw(east, SETTLING_FRAMES, true);
        let changed = draw(west, FRAMES_AFTER_CHANGE, false);
        let fresh = draw(west, SETTLING_FRAMES, true);
        let clip = clip_from_camera_relative(
            &camera,
            vk::Extent2D {
                width: size.width,
                height: size.height,
            },
        );
        for point in [Vec3::new(-1.3, 0.0, 0.0), Vec3::new(1.3, 0.0, 0.0)] {
            let relative = point - camera.position;
            let (was, is, should) = (
                brightness_at(&before, clip, relative),
                brightness_at(&changed, clip, relative),
                brightness_at(&fresh, clip, relative),
            );
            assert!(
                was.abs_diff(should) >= CHANGE_OF_LIGHT,
                "{point}: {was} before, {should} after"
            );
            assert!(
                is.abs_diff(should) <= TRAIL_TOLERANCE,
                "{point}: {is}, fresh {should}"
            );
        }
    }

    #[test]
    #[ignore = "draws on the graphics card, which CI does not have: run with --ignored"]
    fn a_bar_thinner_than_a_pixel_stays_in_every_frame_under_a_still_camera() {
        /// Least the bar darkens its pixel against the sky beside it, over
        /// the three channels from 0 to 255, in every frame of a cycle.
        const VISIBLE_DARKENING: u32 = 8;
        /// Most a pixel the bar vanished from differs from the sky beside it.
        const VANISHED: u32 = 2;
        let size = SurfaceSize {
            width: 320,
            height: 240,
        };
        let mut renderer = Renderer::without_window(size).unwrap();
        let ground = grey_box(
            &mut renderer,
            Vec3::new(-50.0, -50.0, -0.1),
            Vec3::new(50.0, 50.0, 0.0),
        );
        // At 10 m, a third of a pixel wide against the sky.
        let bar = grey_box(
            &mut renderer,
            Vec3::new(-0.0075, 0.0, 0.0),
            Vec3::new(0.0075, 0.1, 4.0),
        );
        renderer.set_scene(&[ground, bar]).unwrap();
        let camera = Camera {
            position: Vec3::new(0.0, -10.0, 1.5),
            forward: Vec3::Y,
            vertical_fov: 1.0,
        };
        let clip = clip_from_camera_relative(
            &camera,
            vk::Extent2D {
                width: size.width,
                height: size.height,
            },
        );
        let watched = Vec3::new(0.0, 0.0, 3.0) - camera.position;
        let beside = watched + Vec3::new(0.5, 0.0, 0.0);
        // How much the bar darkens its pixel in each frame of a cycle once
        // the history settled.
        let mut darkening = |still_history_spread| {
            let lit = || {
                let mut lit = frame(camera);
                lit.view = DebugView::Lit;
                lit.temporal_aa = Some(smoothing(still_history_spread));
                lit
            };
            renderer.restart_history();
            for _ in 0..SETTLING_FRAMES {
                renderer.draw(lit()).unwrap();
            }
            (0..TEMPORAL_CYCLE)
                .map(|_| {
                    renderer.draw(lit()).unwrap();
                    let picture = renderer.picture().unwrap();
                    brightness_at(&picture, clip, beside)
                        .saturating_sub(brightness_at(&picture, clip, watched))
                })
                .collect::<Vec<u32>>()
        };
        let settled = darkening(STILL_HISTORY_SPREAD);
        let held_to_the_neighbourhood = darkening(0.0);
        assert!(
            settled.iter().all(|seen| *seen >= VISIBLE_DARKENING),
            "{settled:?}"
        );
        assert!(
            held_to_the_neighbourhood
                .iter()
                .any(|seen| *seen <= VANISHED),
            "{held_to_the_neighbourhood:?}"
        );
    }

    /// Adds to `renderer` a mesh of a box between `min` and `max`, and says
    /// how to place a grey instance of it.
    fn grey_box(renderer: &mut Renderer, min: Vec3, max: Vec3) -> Instance {
        let solid = Mesh::from_solids([Solid::Box(Aabb::from_corners(min, max))]).unwrap();
        let clustered = ClusteredMesh::build(&solid).unwrap();
        let mesh = renderer
            .add_mesh(
                &DetailedMesh::from_parts(
                    vec![clustered.clone()],
                    vec![0.0],
                    clustered.bounds(),
                    max - min,
                )
                .unwrap(),
            )
            .unwrap();
        Instance {
            mesh,
            material: Material::plain(Vec3::splat(0.5)).into(),
            tint: Vec3::ONE,
            emissive: 1.0,
            emissive_bounces: true,
            world_from_local: Mat4::IDENTITY,
            levels: LevelSettings::default(),
        }
    }

    #[test]
    #[ignore = "draws on the graphics card, which CI does not have: run with --ignored"]
    fn a_wall_casts_the_shadow_of_a_point_light_and_a_slab_that_of_a_spot() {
        let size = SurfaceSize {
            width: 320,
            height: 240,
        };
        let mut renderer = Renderer::without_window(size).unwrap();
        let ground = grey_box(
            &mut renderer,
            Vec3::new(-50.0, -50.0, -0.1),
            Vec3::new(50.0, 50.0, 0.0),
        );
        // A wall on the side of a low bulb, which shadows the ground beyond
        // it through a side of the cube, and a slab under a high spot.
        let wall = grey_box(
            &mut renderer,
            Vec3::new(1.0, -1.0, 0.0),
            Vec3::new(1.2, 1.0, 2.0),
        );
        let slab = grey_box(
            &mut renderer,
            Vec3::new(-1.5, 3.5, 1.5),
            Vec3::new(-0.5, 4.5, 1.6),
        );
        renderer.set_scene(&[ground, wall, slab]).unwrap();
        let camera = Camera {
            position: Vec3::new(0.0, -8.0, 7.0),
            forward: Vec3::new(0.0, 9.0, -7.0).normalize(),
            vertical_fov: 1.2,
        };
        let night = || {
            let below = Vec3::new(0.0, 0.2, -1.0);
            let mut night = frame(camera);
            night.sky.sun.direction = below;
            night.sky.moon.direction = below;
            night.view = DebugView::Lit;
            night.picture.illuminance_lux = 20.0;
            night
        };
        let bulb = Light {
            shape: LightShape::Point,
            position: Vec3::new(0.0, 0.0, 1.0),
            direction: Vec3::NEG_Z,
            colour: Vec3::ONE,
            intensity: 400.0,
            attenuation_radius: 8.0,
            shadow: LightShadow::Cast,
            key: LightKey(1),
        };
        let spot = Light {
            shape: LightShape::Spot {
                inner_angle: 0.9,
                outer_angle: 1.1,
            },
            position: Vec3::new(0.0, 4.0, 3.0),
            key: LightKey(2),
            ..bulb
        };
        let clip = clip_from_camera_relative(
            &camera,
            vk::Extent2D {
                width: size.width,
                height: size.height,
            },
        );
        for (light, (shadowed, lit)) in [
            (bulb, (Vec3::new(2.5, 0.0, 0.0), Vec3::new(-2.5, 0.0, 0.0))),
            (spot, (Vec3::new(-2.0, 4.0, 0.0), Vec3::new(2.0, 4.0, 0.0))),
        ] {
            renderer.set_lights(&[light]).unwrap();
            for _ in 0..=FRAMES_IN_FLIGHT {
                renderer.draw(night()).unwrap();
            }
            let picture = renderer.picture().unwrap();
            let (dark, bright) = (
                brightness_at(&picture, clip, shadowed - camera.position),
                brightness_at(&picture, clip, lit - camera.position),
            );
            assert!(
                dark + 30 < bright,
                "{light:?}: {dark} shadowed, {bright} lit"
            );
        }
    }

    #[test]
    #[ignore = "draws on the graphics card, which CI does not have: run with --ignored"]
    fn what_moves_casts_over_the_kept_shadow_of_an_immobile_spot() {
        let size = SurfaceSize {
            width: 320,
            height: 240,
        };
        let mut renderer = Renderer::without_window(size).unwrap();
        let ground = grey_box(
            &mut renderer,
            Vec3::new(-50.0, -50.0, -0.1),
            Vec3::new(50.0, 50.0, 0.0),
        );
        renderer.set_scene(&[ground]).unwrap();
        let slab = grey_box(
            &mut renderer,
            Vec3::new(-0.5, -0.5, 1.5),
            Vec3::new(0.5, 0.5, 1.6),
        );
        let spot = Light {
            shape: LightShape::Spot {
                inner_angle: 0.9,
                outer_angle: 1.1,
            },
            position: Vec3::new(0.0, 0.0, 3.0),
            direction: Vec3::NEG_Z,
            colour: Vec3::ONE,
            intensity: 400.0,
            attenuation_radius: 8.0,
            shadow: LightShadow::Cast,
            key: LightKey(1),
        };
        renderer.set_lights(&[spot]).unwrap();
        let camera = Camera {
            position: Vec3::new(0.0, -6.0, 5.0),
            forward: Vec3::new(0.0, 6.0, -5.0).normalize(),
            vertical_fov: 1.2,
        };
        let clip = clip_from_camera_relative(
            &camera,
            vk::Extent2D {
                width: size.width,
                height: size.height,
            },
        );
        let (under, aside) = (
            Vec3::new(0.0, 0.0, 0.0) - camera.position,
            Vec3::new(1.5, 0.0, 0.0) - camera.position,
        );
        for (moving, is_shadowed) in [(vec![slab], true), (Vec::new(), false)] {
            let mut figures = FrameFigures::default();
            for _ in 0..=FRAMES_IN_FLIGHT * 2 {
                let mut night = frame(camera);
                night.sky.sun.direction = Vec3::new(0.0, 0.2, -1.0);
                night.sky.moon.direction = Vec3::new(0.0, 0.2, -1.0);
                night.view = DebugView::Lit;
                night.picture.illuminance_lux = 20.0;
                figures = renderer
                    .draw(Frame {
                        moving: &moving,
                        ..night
                    })
                    .unwrap();
            }
            let picture = renderer.picture().unwrap();
            let (dark, bright) = (
                brightness_at(&picture, clip, under),
                brightness_at(&picture, clip, aside),
            );
            assert_eq!(
                dark + 30 < bright,
                is_shadowed,
                "{dark} under the slab, {bright} aside"
            );
            // The shadow of the scenery is kept from the first frame on.
            let shadows = figures.lights.shadows;
            assert_eq!((shadows.kept_reused, shadows.kept_redrawn), (1, 0));
        }
    }
}
