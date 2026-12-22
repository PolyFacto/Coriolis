//! Indirect light: the light of the sky and the light that bounces, held by
//! probes around the camera, in the role of Unreal's Lumen global
//! illumination, after NVIDIA's Dynamic Diffuse Global Illumination
//! (RTXGI). A probe is a point that holds, on small octahedral maps, the
//! light it receives from every direction and how far it sees in every
//! direction, as a probe of Unreal's Volumetric Lightmap holds its light,
//! but computed again all the time by hardware ray tracing, so that a door
//! that opens lets the light of the next room in.
//!
//! The probes stand on nested grids that follow the camera, the finest
//! around it, each the next one coarser: four grids of 32 by 32 by 12
//! probes, a metre then 3, 9 and 27 metres apart, as `data/lighting.ron`
//! says. A grid moves by whole cells, and keeps the probes that stay inside
//! it where they are: each probe has a slot of its own, the place of its
//! cell wrapped into the grid, so that only the probes of the cells the
//! grid enters start afresh, and those come first when the frame chooses
//! which probes to update.
//!
//! Each frame updates as many probes as its rays allow, the finest grid
//! the largest share: each casts its rays, a quarter of them the same way
//! at every update, which alone move the probe, the others turned another
//! way at each update, which alone give its light; a ray that meets a surface brings the light the surface
//! reflects from the sun and the moon, a shadow ray deciding whether they
//! reach it, and from the sky and what bounces, which the probes
//! themselves give it as the previous frame left them, so that light
//! bounces once more every update; one that meets nothing brings the sky.
//! The update mixes the rays into the maps of the probe, weighing them more
//! the faster the light must follow a change: nine tenths of it in the
//! reaction time of the lighting file. A probe too near a surface moves
//! clear of it, one inside a wall moves out, and one that cannot is off.
//!
//! A surface reads the eight probes around it, each weighed by how near it
//! stands, by how much it faces the surface, and by whether it sees the
//! surface at all, from the distances it holds: a probe behind a wall sees
//! the wall nearer than the surface and weighs almost nothing, so that the
//! light of one room does not leak into the next.
//!
//! The graphics card applies these rules in `shaders/probes.slang` and
//! `shaders/indirect_light.slang`. They are written here too, in the same
//! terms, so that they are tested without a graphics card. A change to one
//! side is a change to the other.

use std::f32::consts::TAU;
use std::sync::Arc;

use ash::vk;
use coriolis_core::math::{Quat, Vec2, Vec3, Vec4};
use gpu_allocator::MemoryLocation;

use crate::acceleration::{Acceleration, TracedBindings};
use crate::buffer::Buffer;
use crate::cluster_pipeline::ClusterPipeline;
use crate::error::RenderError;
use crate::gpu::Gpu;
use crate::interface::{
    FRAME_SET, GEOMETRY_SET, MAX_PROBE_GRIDS, MAX_PROBE_RAYS, MAX_PROBE_SAMPLES, PROBE_ACTIVE,
    PROBE_BORDER, PROBE_CORNERS_BINDING, PROBE_DISTANCE_SIDE, PROBE_DISTANCE_TARGET_BINDING,
    PROBE_FIXED_RAY_DIVISOR, PROBE_GLOWS_BINDING, PROBE_GRID_SHIFT, PROBE_GROUP_SIZE,
    PROBE_IRRADIANCE_SIDE, PROBE_IRRADIANCE_TARGET_BINDING, PROBE_LAMP_CELLS_BINDING,
    PROBE_LAMPS_BINDING, PROBE_OFF, PROBE_OPEN_SKY_TARGET_BINDING, PROBE_RAYS_BINDING,
    PROBE_RECORDS_TARGET_BINDING, PROBE_SAMPLES_BINDING, PROBE_SCENE_BINDING,
    PROBE_SEEN_TARGET_BINDING, PROBE_SET, PROBE_SURFACES_BINDING, PROBE_UPDATE_GROUP_SIDE,
    PROBE_UPDATES_BINDING, PROBE_WAITING, PROBES_EMISSIVE, PROBES_ENABLED, PROBES_REFLECTIONS,
    PROBES_SETTLE, ProbeRecord, ProbeUniforms,
};
use crate::pipeline::create_compute_pipeline;
use crate::probe_lamps::{BouncingLamps, LAMP_CELL_COUNT, ProbeLamps, lamp_grids};
use crate::renderer::FRAMES_IN_FLIGHT;
use crate::sky_occlusion::{mixed_bits, unit_share};
use crate::texture::{
    GpuImage, ImageDescription, ImageKind, LayoutChange, change_layout, subresource_range,
};

/// Compiled stages of `shaders/probes.slang`, in the order they run.
const SCROLL_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/probe_scroll.comp.spv"));
const LAMP_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/probe_lamps.comp.spv"));
const TRACE_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/probe_trace.comp.spv"));
const UPDATE_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/probe_update.comp.spv"));
const SAMPLE_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/probe_sample.comp.spv"));

/// Most nested grids of probes.
pub const PROBE_GRID_LIMIT: usize = MAX_PROBE_GRIDS as usize;

/// Most rays a probe casts each time it is updated.
pub const PROBE_RAYS_LIMIT: u32 = MAX_PROBE_RAYS;

/// Most points whose light of the probes a frame measures.
pub const PROBE_SAMPLE_LIMIT: usize = MAX_PROBE_SAMPLES as usize;

/// The fewest groups along one axis of a dispatch every graphics card
/// runs, as Vulkan guarantees.
const GUARANTEED_GROUP_COUNT: u32 = 65_535;

/// Most rays all probes cast in a frame: one thread each, in groups every
/// graphics card runs in one dispatch.
pub const PROBE_RAYS_PER_FRAME_LIMIT: u32 = GUARANTEED_GROUP_COUNT * PROBE_GROUP_SIZE;

/// The widest image and the most layers every graphics card holds, as
/// Vulkan guarantees.
const GUARANTEED_IMAGE_SIDE: u32 = 4_096;
const GUARANTEED_IMAGE_LAYERS: u32 = 256;

/// Side of the tile of a probe in its map of distances, border included.
const DISTANCE_TILE: u32 = PROBE_DISTANCE_SIDE + 2 * PROBE_BORDER;

/// Side of the tile of a probe in its map of light, border included.
const IRRADIANCE_TILE: u32 = PROBE_IRRADIANCE_SIDE + 2 * PROBE_BORDER;

/// Most probes along one axis of a grid: the tiles of a row of probes fit
/// the widest image, and the layers of every height of every grid the
/// most layers.
pub const PROBES_PER_AXIS_LIMIT: u32 = {
    let across = GUARANTEED_IMAGE_SIDE / DISTANCE_TILE;
    let up = GUARANTEED_IMAGE_LAYERS / MAX_PROBE_GRIDS;
    if across < up { across } else { up }
};

// Records cleared to zero are those of probes waiting for their first
// update, which give no light.
const _: () = assert!(PROBE_WAITING == 0);
// A group of the update pass holds one thread per texel of the tile of
// distances, which is the larger.
const _: () = assert!(PROBE_UPDATE_GROUP_SIDE == DISTANCE_TILE);
const _: () = assert!(IRRADIANCE_TILE <= DISTANCE_TILE);
// The place of a probe in its grid fits below its grid in an entry of the
// list of updates.
const _: () = assert!(
    PROBES_PER_AXIS_LIMIT * PROBES_PER_AXIS_LIMIT * PROBES_PER_AXIS_LIMIT <= 1 << PROBE_GRID_SHIFT
);

/// Format of the maps of light: half floats, red, green, blue, and a word
/// unused.
const IRRADIANCE_FORMAT: vk::Format = vk::Format::R16G16B16A16_SFLOAT;

/// Format of the maps of distances: how far, then its square, half floats.
const DISTANCE_FORMAT: vk::Format = vk::Format::R16G16_SFLOAT;

/// Format of the maps of the light of the surfaces a probe sees: three small
/// floats in 32 bits, enough for a blurry reflection.
pub(crate) const SEEN_FORMAT: vk::Format = vk::Format::B10G11R11_UFLOAT_PACK32;

/// Format of the maps of the share of open sky a probe sees.
pub(crate) const OPEN_SKY_FORMAT: vk::Format = vk::Format::R8_UNORM;

/// Layout the maps stay in: the passes write them and read them, and the
/// passes that light surfaces read them.
pub(crate) const PROBE_LAYOUT: vk::ImageLayout = vk::ImageLayout::GENERAL;

/// Stages that read what the passes of the probes write: their own, the
/// lighting pass and the view of the probes.
const READERS: vk::PipelineStageFlags = vk::PipelineStageFlags::from_raw(
    vk::PipelineStageFlags::COMPUTE_SHADER.as_raw()
        | vk::PipelineStageFlags::VERTEX_SHADER.as_raw()
        | vk::PipelineStageFlags::FRAGMENT_SHADER.as_raw(),
);

/// Maps just created, about to be cleared.
const CREATED_FOR_CLEARING: LayoutChange = LayoutChange {
    old_layout: vk::ImageLayout::UNDEFINED,
    new_layout: PROBE_LAYOUT,
    source_access: vk::AccessFlags::empty(),
    destination_access: vk::AccessFlags::TRANSFER_WRITE,
    source_stage: vk::PipelineStageFlags::TOP_OF_PIPE,
    destination_stage: vk::PipelineStageFlags::TRANSFER,
};

/// Number of descriptor sets of the layout of the passes: the frame set,
/// the geometry set and their own.
const SET_COUNT: usize = 3;

/// Bytes of a ray as the trace pass leaves it: the light it brings, then
/// how far it went.
const RAY_BYTES: usize = size_of::<[f32; 4]>();

/// Bytes of a texel of the maps of the surfaces a probe sees, and of open sky.
const SEEN_TEXEL_BYTES: u64 = 4;
const OPEN_SKY_TEXEL_BYTES: u64 = 1;

/// Vertices of the square each probe is drawn on in the view of the probes,
/// as `SQUARE_CORNERS` of `shaders/probe_view.slang`: two triangles.
const VIEW_VERTICES_PER_PROBE: u32 = 6;

/// Bytes of the light measured at a point.
const SAMPLE_BYTES: usize = size_of::<[f32; 4]>();

/// The fractional part of the golden ratio, the turn from one direction of
/// a spherical Fibonacci set to the next.
pub const GOLDEN_TURN: f32 = 0.618_034;

/// Where the probe of a cell stands in it, in cells: halfway along each
/// axis, so that floors and walls built on whole metres never run through
/// the probes, which would then find themselves half inside them.
pub const LATTICE_SHIFT: f32 = 0.5;

/// What the weight of a probe by how much it faces the surface never falls
/// below.
pub const WRAP_FLOOR: f32 = 0.2;

/// The smallest weight a probe keeps for whether it sees the point.
pub const MIN_VISIBILITY: f32 = 0.05;

/// Below this weight a probe's weight falls faster, so that probes that
/// barely reach a point do not tint it.
pub const CRUSH_THRESHOLD: f32 = 0.2;

/// How wide the band near the edge of a grid where its light is blended
/// into the next grid's is, in cells of the grid.
pub const BLEND_CELLS: f32 = 2.0;

/// The share of the rays of a probe that meet the back of a surface above
/// which it stands inside something.
pub const BACKFACE_SHARE: f32 = 0.25;

/// How near a surface a probe may stand, as a share of the distance
/// between probes.
pub const MIN_FRONTFACE_SHARE: f32 = 0.1;

/// How far a probe may move from its point of the lattice, as a share of
/// the distance between probes.
pub const MAX_OFFSET_SHARE: f32 = 0.45;

/// The share of how far a ray went to the back of a surface that the map
/// of distances keeps.
pub const BACKFACE_DISTANCE_SHARE: f32 = 0.2;

/// The brightest light a surface emits the probes take, in nits: about that
/// of white paper in full sun. A lit window, a screen or a neon is far
/// below it; what is brighter, a filament or a flame, is so small that few
/// of the rays of a probe meet it, and each would make the probe flicker: it
/// lights through a light of its own.
pub const MAX_BOUNCED_EMISSION: f32 = 32_000.0;

/// The brightest light the maps of the surfaces a probe sees hold, in nits:
/// the most each colour of [`SEEN_FORMAT`] holds.
pub const MAX_SEEN_LIGHT: f32 = 64_512.0;

/// The bits after the first of red, green and blue in [`SEEN_FORMAT`].
pub const SEEN_MANTISSA_BITS: [i32; 3] = [6, 6, 5];

/// The smallest exponent of [`SEEN_FORMAT`]: below it, its steps stay even.
pub const SEEN_LEAST_EXPONENT: i32 = -14;

/// The steps of [`OPEN_SKY_FORMAT`] from no sky to open sky.
pub const OPEN_SKY_STEPS: f32 = 255.0;

/// How sharply the weight of a ray in a texel of the maps of distances and
/// of what a probe sees falls as it turns from the direction of the texel.
pub const DISTANCE_SHARPNESS: f32 = 50.0;

/// The roughness up to which a surface reflects what the probes see as
/// sharp as they hold it: about that whose reflection is as blurry.
pub const REFLECTION_SHARP: f32 = 0.45;

/// The roughness from which a surface reflects the light the probes give
/// it, blurred over half the sphere: it then reads nothing more of them. On
/// the owner's PC, 0.9 took about 0.05 ms more over the district.
pub const REFLECTION_WIDE: f32 = 0.75;

/// The share of what a probe receives under which the light of the surfaces
/// fades out of it: it is what is left once the light of the sky, known only
/// roughly, is taken off, and under the open sky nothing but the error is.
pub const LEAST_SURFACE_SHARE: f32 = 0.1;

/// The least cosine between the normal of a surface and where it reads what
/// the probes see: about how far the blur of their maps reaches.
pub const LEAST_REFLECTION_COSINE: f32 = 0.2;

/// `light` as the maps of the surfaces a probe sees hold it, held to
/// [`MAX_SEEN_LIGHT`] with its colour kept, each colour rounded up or down by
/// chance, `chances` from 0 to 1: rounded one way, the small share of a new
/// light an update brings would be lost and the map would never reach it.
/// The rule of `kept_light` in `shaders/probes.slang`.
#[must_use]
pub fn kept_light(light: Vec3, chances: Vec3) -> Vec3 {
    let most = light.max_element();
    let held = if most > MAX_SEEN_LIGHT {
        light * (MAX_SEEN_LIGHT / most)
    } else {
        light
    };
    let least = 2.0_f32.powi(SEEN_LEAST_EXPONENT);
    let kept = |place: usize| {
        let exponent = held[place].max(least).log2().floor();
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the whole exponent of a float"
        )]
        let step = 2.0_f32.powi(exponent as i32 - SEEN_MANTISSA_BITS[place]);
        ((held[place] / step + chances[place]).floor() * step).min(MAX_SEEN_LIGHT)
    };
    Vec3::new(kept(0), kept(1), kept(2))
}

/// The same for the share of open sky a probe sees, `chance` from 0 to 1.
/// The rule of `kept_open_sky` in `shaders/probes.slang`.
#[must_use]
pub fn kept_open_sky(open_sky: f32, chance: f32) -> f32 {
    ((open_sky * OPEN_SKY_STEPS + chance).floor() / OPEN_SKY_STEPS).clamp(0.0, 1.0)
}

/// The share of an update that takes `share` in a probe that a texel of the
/// maps of what it sees takes, when its `count` turning rays weigh `weight`
/// there: more where more of them pass near the direction of the texel, so
/// that one far from all of them keeps what better placed rays brought, and
/// the same on the whole. The rule of `texel_share` in
/// `shaders/probes.slang`.
#[must_use]
pub fn texel_share(share: f32, weight: f32, count: u16) -> f32 {
    let usual = f32::from(count) / (2.0 * (DISTANCE_SHARPNESS + 1.0));
    1.0 - (1.0 - share).powf(weight / usual)
}

/// How far a surface of roughness `roughness` goes from what the probes see,
/// 0, to the light they receive, 1, for its reflection.
#[must_use]
pub fn reflection_roughness(roughness: f32) -> f32 {
    ((roughness - REFLECTION_SHARP) / (REFLECTION_WIDE - REFLECTION_SHARP)).clamp(0.0, 1.0)
}

/// Where a surface of unit `normal` that reflects along unit `direction` reads
/// what the probes see: no nearer to its own plane than
/// [`LEAST_REFLECTION_COSINE`], or the blur of the maps would take in the
/// surface itself, which it cannot reflect. The rule of `lifted_reflection` in
/// `shaders/lighting.slang`.
#[must_use]
pub fn lifted_reflection(direction: Vec3, normal: Vec3) -> Vec3 {
    let lift = (LEAST_REFLECTION_COSINE - direction.dot(normal)).max(0.0);
    (direction + normal * lift).normalize()
}

/// What the probes give along the reflection of a surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReflectedLight {
    /// The light of the surfaces they see that way.
    pub seen: Vec3,
    /// The share of open sky they see that way.
    pub open_sky: f32,
    /// The light they give the surface, the sky's included.
    pub wide: Vec3,
    /// The share of it that comes from the sky.
    pub wide_sky: f32,
}

/// The reflection of a surface of roughness `roughness` the probes give, from
/// `probes`, `sky` the sky prefiltered by that roughness that way and
/// `sky_light` the light the whole open sky would give the surface: the surfaces, then
/// the sky for the share of it that is seen; towards rough surfaces, the
/// light the probes give the surface, its part of sky changed for the prefiltered sky,
/// so that under the open sky a surface reflects the sky as it is whatever
/// its roughness. The rule of `indirect_light` in `shaders/lighting.slang`.
#[must_use]
pub fn reflected(probes: &ReflectedLight, roughness: f32, sky: Vec3, sky_light: Vec3) -> Vec3 {
    let sharp = probes.seen + sky * probes.open_sky;
    let surfaces = (probes.wide - sky_light * probes.wide_sky).max(Vec3::ZERO);
    let kept = ((1.0 - probes.wide_sky) / LEAST_SURFACE_SHARE).clamp(0.0, 1.0);
    let wide = surfaces * kept + sky * probes.wide_sky;
    sharp.lerp(wide, reflection_roughness(roughness))
}

/// Light `emitted` by a surface, in nits, held to
/// [`MAX_BOUNCED_EMISSION`], its colour kept. The rule of `held_emission` in
/// `shaders/probes.slang`.
#[must_use]
pub fn held_emission(emitted: Vec3) -> Vec3 {
    let most = emitted.max_element();
    if most > MAX_BOUNCED_EMISSION {
        emitted * (MAX_BOUNCED_EMISSION / most)
    } else {
        emitted
    }
}

/// The share of a change the light of a probe has still to make once the
/// reaction time has passed: a tenth, so that it reaches nine tenths.
pub const REACTION_LEFT: f32 = 0.1;

/// The share of each update while the probes settle, as the reference
/// images draw them: the same in every drawing, whatever the time between
/// frames, and enough for light to bounce across a room in the frames the
/// drawing waits.
pub const SETTLE_SHARE: f32 = 0.2;

/// Smallest light of the open sky for the share of it a surface receives
/// to be worked out.
const MIN_SKY_LIGHT: f32 = 1e-6;

/// The weights of red, green and blue in luminance, Rec. 709.
pub(crate) const LUMINANCE_WEIGHTS: Vec3 = Vec3::new(0.2126, 0.7152, 0.0722);

/// How the probes of indirect light are placed, traced and mixed: the
/// server's values, since how dark an interior is matters for fairness.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IndirectLightSettings {
    /// Whether the probes give the light of the sky and what bounces; off,
    /// the sky's harmonics give it, darkened by sky occlusion alone.
    pub enabled: bool,
    /// Number of probes of each grid along X, Y and Z.
    pub grid_probes: [u32; 3],
    /// Distance between two probes of each grid, in metres, the finest
    /// first; only the first `grid_count` count.
    pub spacings: [f32; PROBE_GRID_LIMIT],
    /// Number of grids.
    pub grid_count: usize,
    /// Rays a probe casts each time it is updated.
    pub rays_per_probe: u32,
    /// Most rays all probes cast in a frame: what bounds their cost.
    pub rays_per_frame: u32,
    /// Seconds the light of a probe takes to reach nine tenths of a change.
    pub reaction_time: f32,
    /// How far a probe ray looks, in metres.
    pub ray_distance: f32,
    /// How far a point that reads the probes is pushed along its normal, as
    /// a share of the distance between them.
    pub normal_bias: f32,
    /// How far it is pushed towards the camera, as the same share.
    pub view_bias: f32,
    /// What bounces besides the sun, the moon and the sky.
    pub sources: ProbeSources,
    /// Whether shiny surfaces reflect what the probes see around them.
    pub reflections: bool,
    /// Whether every update weighs the same share whatever the time, as the
    /// reference images need to come out the same in every drawing;
    /// otherwise the light follows changes in the reaction time.
    pub settles: bool,
}

/// What lights a scene through the probes besides the sun, the moon and the
/// sky.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProbeSources {
    /// Whether the light of point and spot lights bounces.
    pub lamps: bool,
    /// Whether surfaces that glow light what is around them.
    pub emissive: bool,
}

impl IndirectLightSettings {
    /// These settings as the reference images draw with them: every probe
    /// updated in every frame, within the renderer's limit of rays, and
    /// each update weighing a fixed share, so that the light settles in a
    /// set number of frames and comes out the same at every drawing.
    #[must_use]
    pub fn settling(self) -> Self {
        let grid_count = u32::try_from(self.grid_count.min(PROBE_GRID_LIMIT)).unwrap_or(0);
        let probes = self
            .grid_probes
            .iter()
            .product::<u32>()
            .saturating_mul(grid_count);
        Self {
            rays_per_frame: probes
                .saturating_mul(self.rays_per_probe)
                .min(PROBE_RAYS_PER_FRAME_LIMIT),
            settles: true,
            ..self
        }
    }
}

/// A point whose light of the probes a frame measures.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProbeSample {
    /// Where it is in the world, in metres.
    pub position: Vec3,
    /// The unit normal of the surface there.
    pub normal: Vec3,
}

/// The light of the probes measured at a point.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ProbeReading {
    /// The light the sky and what bounces give a white surface there, in
    /// nits, red, green and blue: what it reflects of them.
    pub light: Vec3,
    /// The share of it the probes give; the sky's harmonics give the rest.
    pub probe_share: f32,
}

/// What became of the probes of indirect light in a frame.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct IndirectLightFigures {
    /// Number of probes of every grid.
    pub probes: u64,
    /// Number of probes the frame updated.
    pub updated: u64,
    /// Number of probes that stand inside something and give no light, as
    /// the graphics card counted them, when it was asked to count.
    pub off: Option<u64>,
    /// Number of probes not yet updated since they were placed, likewise.
    pub waiting: Option<u64>,
    /// Number of point and spot lights that bounce through the probes.
    pub lamps: u64,
    /// Number of lights around the camera that do not, the farthest, since a
    /// frame holds no more.
    pub lamps_left_out: u64,
    /// Number of lights left out of a cell that had no room for them, one
    /// per light and cell, as the graphics card counted them.
    pub lamps_left_out_of_cells: Option<u64>,
    /// Graphics memory the probes hold, in bytes.
    pub video_memory: u64,
    /// The light measured at the points the frame asked for, in their
    /// order, when it was asked to count.
    pub readings: [ProbeReading; PROBE_SAMPLE_LIMIT],
    /// Number of those.
    pub reading_count: usize,
}

/// A cell of the world on the lattice of a grid, in whole cells along X, Y
/// and Z.
pub type Cell = [i32; 3];

/// The cell the first probe of a grid of `probes` probes along each axis,
/// `spacing` metres apart, stands in when the camera is at `camera`: the
/// grid centred on the point of its lattice nearest the camera, so that it
/// moves by whole cells. The probe of a cell stands at its middle, as
/// [`LATTICE_SHIFT`] says.
#[must_use]
pub fn grid_origin(camera: Vec3, spacing: f32, probes: [u32; 3]) -> Cell {
    let nearest = (camera / spacing - Vec3::splat(LATTICE_SHIFT)).round();
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a cell of a map a few kilometres wide, far inside an i32"
    )]
    let nearest = [nearest.x as i32, nearest.y as i32, nearest.z as i32];
    [0, 1, 2].map(|axis| nearest[axis] - half_count(probes[axis]))
}

/// Half a number of probes along an axis, rounded down.
fn half_count(probes: u32) -> i32 {
    i32::try_from(probes / 2).unwrap_or(i32::MAX)
}

/// A count of probes along an axis as a signed number.
fn signed(probes: u32) -> i32 {
    i32::try_from(probes).unwrap_or(i32::MAX)
}

/// The slot of the probe that stands at `cell` in a grid of `probes`
/// probes along each axis: its cell wrapped into the grid, so that a probe
/// keeps its slot, and what it holds, while it stays inside the grid. The
/// rule of `slot_of_cell` in `shaders/indirect_light.slang`.
#[must_use]
pub fn slot_of_cell(cell: Cell, probes: [u32; 3]) -> u32 {
    let [x, y, z] = [0, 1, 2].map(|axis| {
        let wrapped = cell[axis].rem_euclid(signed(probes[axis]));
        u32::try_from(wrapped).unwrap_or(0)
    });
    x + probes[0] * (y + probes[1] * z)
}

/// The cell of the world the probe at `slot` stands at in a grid of
/// `probes` probes along each axis whose first probe stands at `origin`.
/// The rule of `cell_of_slot` in `shaders/indirect_light.slang`.
#[must_use]
pub fn cell_of_slot(origin: Cell, slot: u32, probes: [u32; 3]) -> Cell {
    let along = [
        slot % probes[0],
        (slot / probes[0]) % probes[1],
        slot / (probes[0] * probes[1]),
    ];
    [0, 1, 2].map(|axis| {
        let count = signed(probes[axis]);
        let place = i32::try_from(along[axis]).unwrap_or(0);
        origin[axis] + (place - origin[axis]).rem_euclid(count)
    })
}

/// The texel where the tile of the probe at `slot` of a grid of `probes`
/// probes along each axis starts in its layer of the maps of `side`
/// texels, its border included, then the layer, for grid `grid`: one layer
/// per grid and height, the tiles of a layer side by side along X and Y.
/// The rule of `tile_origin` and `tile_layer` in
/// `shaders/indirect_light.slang`.
#[must_use]
pub fn tile_origin(grid: u32, slot: u32, probes: [u32; 3], side: u32) -> ([u32; 2], u32) {
    let tile = side + 2 * PROBE_BORDER;
    let [x, y, z] = [
        slot % probes[0],
        (slot / probes[0]) % probes[1],
        slot / (probes[0] * probes[1]),
    ];
    ([x * tile, y * tile], grid * probes[2] + z)
}

/// The point from -1 to 1 of the octahedral map that stands for unit
/// `direction`: the sphere folded onto the eight faces of an octahedron,
/// the lower four folded out over the corners of the square.
#[must_use]
pub fn octahedral(direction: Vec3) -> Vec2 {
    let point = Vec2::new(direction.x, direction.y)
        / (direction.x.abs() + direction.y.abs() + direction.z.abs());
    if direction.z < 0.0 {
        let folded = Vec2::ONE - Vec2::new(point.y.abs(), point.x.abs());
        folded * Vec2::new(sign_not_zero(point.x), sign_not_zero(point.y))
    } else {
        point
    }
}

/// The unit direction the point from -1 to 1 of the octahedral map stands
/// for: the inverse of [`octahedral`].
#[must_use]
pub fn octahedral_direction(point: Vec2) -> Vec3 {
    let mut direction = Vec3::new(point.x, point.y, 1.0 - point.x.abs() - point.y.abs());
    if direction.z < 0.0 {
        let unfolded = Vec2::ONE - Vec2::new(direction.y.abs(), direction.x.abs());
        direction.x = unfolded.x * sign_not_zero(direction.x);
        direction.y = unfolded.y * sign_not_zero(direction.y);
    }
    direction.normalize()
}

/// The sign of `value`, 1 for zero.
fn sign_not_zero(value: f32) -> f32 {
    if value >= 0.0 { 1.0 } else { -1.0 }
}

/// The texel of the inside of a map of `side` texels that a texel of its
/// tile, counted from -1 so that its border is -1 and `side`, repeats: the
/// border repeats the texels across the edge of the octahedron, so that
/// filtering wraps around it. The rule of `mirrored_texel` in
/// `shaders/probes.slang`.
#[must_use]
pub fn mirrored_texel(texel: [i32; 2], side: i32) -> [i32; 2] {
    let [x, y] = texel;
    let outside_x = x < 0 || x >= side;
    let outside_y = y < 0 || y >= side;
    match (outside_x, outside_y) {
        (true, true) => [
            if x < 0 { side - 1 } else { 0 },
            if y < 0 { side - 1 } else { 0 },
        ],
        (true, false) => [x.clamp(0, side - 1), side - 1 - y],
        (false, true) => [side - 1 - x, y.clamp(0, side - 1)],
        (false, false) => texel,
    }
}

/// The direction the centre of texel `texel` of the inside of a map of
/// `side` texels stands for.
#[must_use]
pub fn texel_direction(texel: [i32; 2], side: i32) -> Vec3 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a texel of a map of a few texels"
    )]
    let point = (Vec2::new(texel[0] as f32, texel[1] as f32) + 0.5) / side as f32 * 2.0 - 1.0;
    octahedral_direction(point)
}

/// The `index`th of `count` directions spread evenly over the sphere, a
/// spherical Fibonacci set.
#[must_use]
pub fn fibonacci_direction(index: u32, count: u32) -> Vec3 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a few hundred rays, which a float holds exactly"
    )]
    let (index, count) = (index as f32, count as f32);
    let z = 1.0 - (2.0 * index + 1.0) / count;
    let across = (1.0 - z * z).max(0.0).sqrt();
    let turn = (index * GOLDEN_TURN).fract() * TAU;
    Vec3::new(across * turn.cos(), across * turn.sin(), z)
}

/// The rotation the rays of the probe whose record is at `place` turn by
/// in its update `update`: a rotation drawn evenly from all rotations
/// (Shoemake's), from bits mixed from the place and the update, so that
/// over its updates a probe casts its rays every way, and the same in
/// every drawing.
#[must_use]
pub fn ray_rotation(place: u32, update: u32) -> Quat {
    let first = mixed_bits(place ^ mixed_bits(update));
    let second = mixed_bits(first);
    let third = mixed_bits(second);
    let share = unit_share(first);
    let (turn_2, turn_3) = (TAU * unit_share(second), TAU * unit_share(third));
    let (low, high) = ((1.0 - share).sqrt(), share.sqrt());
    Quat::from_xyzw(
        low * turn_2.sin(),
        low * turn_2.cos(),
        high * turn_3.sin(),
        high * turn_3.cos(),
    )
}

/// How many of the `count` rays of a probe are cast the same way at every
/// update, its first ones: they alone move it and tell whether it stands
/// inside something, as RTXGI's fixed rays, so that a probe near a surface
/// finds its place once and keeps it instead of being pushed another way
/// at each update; the others alone give its light.
#[must_use]
pub fn fixed_ray_count(count: u32) -> u32 {
    count / PROBE_FIXED_RAY_DIVISOR
}

/// The direction of ray `ray` of `count` that the probe whose record is at
/// `place` casts in its update `update`: a fixed ray along its own
/// Fibonacci set, the others along theirs turned another way at each
/// update.
#[must_use]
pub fn ray_direction(ray: u32, count: u32, place: u32, update: u32) -> Vec3 {
    let fixed = fixed_ray_count(count);
    if ray < fixed {
        fibonacci_direction(ray, fixed)
    } else {
        ray_rotation(place, update) * fibonacci_direction(ray - fixed, count - fixed)
    }
}

/// The weight of a probe by how much it faces a surface of unit `normal`,
/// `to_probe` the unit direction from the surface to it: its cosine
/// wrapped to the whole sphere and squared, never below a floor, so that a
/// probe behind the surface still counts a little where none other does.
#[must_use]
pub fn wrap_weight(to_probe: Vec3, normal: Vec3) -> f32 {
    let wrap = (to_probe.dot(normal) + 1.0) * 0.5;
    wrap * wrap + WRAP_FLOOR
}

/// The weight of a probe by whether it sees a point `distance` away, from
/// the mean and the mean square of how far it sees that way, `moments`:
/// all of it when the point is no farther than what it sees, less the
/// farther the point lies behind it, Chebyshev's bound cubed, never below a
/// floor.
#[must_use]
pub fn visibility_weight(distance: f32, moments: Vec2) -> f32 {
    if distance <= moments.x {
        return 1.0;
    }
    let variance = (moments.x * moments.x - moments.y).abs();
    let beyond = distance - moments.x;
    let bound = variance / (variance + beyond * beyond);
    (bound * bound * bound).max(MIN_VISIBILITY)
}

/// A weight below [`CRUSH_THRESHOLD`] made smaller still.
#[must_use]
pub fn crushed(weight: f32) -> f32 {
    if weight < CRUSH_THRESHOLD {
        weight * weight * weight / (CRUSH_THRESHOLD * CRUSH_THRESHOLD)
    } else {
        weight
    }
}

/// The share of each update in what a probe holds after `updates`
/// updates, the last `since` seconds ago: the mean of its updates while
/// they are few, then at least the share that brings a change to nine
/// tenths in `reaction_time` seconds whatever the time between updates, or
/// `settle` while the probes settle.
#[must_use]
pub fn update_share(updates: u32, since: f32, reaction_time: f32, settle: Option<f32>) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "only the first updates of a probe weigh more than the least share"
    )]
    let mean = 1.0 / (updates as f32 + 1.0);
    let least = settle.unwrap_or_else(|| 1.0 - REACTION_LEFT.powf(since.max(0.0) / reaction_time));
    mean.max(least)
}

/// What a ray of a probe found: its unit direction, then how far it went,
/// below zero when it met the back of a surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProbeRay {
    /// Unit direction it was cast along.
    pub direction: Vec3,
    /// How far it went, in metres; the length of a probe ray when it met
    /// nothing, below zero when it met the back of a surface.
    pub distance: f32,
}

/// Where a probe stands from its point of the lattice once moved, and its
/// state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// How far it stands from its point of the lattice, in metres.
    pub offset: Vec3,
    /// Whether it gives light, as the shaders name its state: off, it
    /// stands inside something.
    pub state: u32,
}

/// Where a probe that stood `offset` from its point of the lattice of a
/// grid `spacing` metres apart stands once its fixed `rays` are seen, and
/// whether it is on, after RTXGI's relocation and classification: a probe
/// whose rays meet mostly the backs of surfaces stands inside something
/// and moves out through the nearest; one too near a surface moves away
/// from it; one clear of everything by more than the way back moves back
/// towards its point, so that it does not swing between the two; and none
/// moves farther from its point than a share of the spacing. A probe still
/// inside something is off. The rule of `relocated` in
/// `shaders/probes.slang`.
#[must_use]
pub fn relocated(offset: Vec3, rays: &[ProbeRay], spacing: f32, reach: f32) -> Placement {
    let mut backfaces = 0_usize;
    let (mut nearest_back, mut nearest_back_direction) = (reach, Vec3::ZERO);
    let (mut nearest_front, mut nearest_front_direction) = (reach, Vec3::ZERO);
    let (mut farthest_front, mut farthest_front_direction) = (0.0_f32, Vec3::ZERO);
    for ray in rays {
        if ray.distance < 0.0 {
            backfaces += 1;
            if -ray.distance < nearest_back {
                nearest_back = -ray.distance;
                nearest_back_direction = ray.direction;
            }
        } else {
            if ray.distance < nearest_front {
                nearest_front = ray.distance;
                nearest_front_direction = ray.direction;
            }
            if ray.distance > farthest_front {
                farthest_front = ray.distance;
                farthest_front_direction = ray.direction;
            }
        }
    }
    let least_front = spacing * MIN_FRONTFACE_SHARE;
    #[expect(
        clippy::cast_precision_loss,
        reason = "a few hundred rays, which a float holds exactly"
    )]
    let is_inside = backfaces as f32 > BACKFACE_SHARE * rays.len() as f32;
    let moved = if is_inside {
        offset + nearest_back_direction * (nearest_back + least_front * 0.5)
    } else if nearest_front < least_front {
        if nearest_front_direction.dot(farthest_front_direction) <= 0.0 {
            offset + farthest_front_direction * farthest_front.min(least_front)
        } else {
            offset
        }
    } else if offset.length() > 0.0 && nearest_front > least_front + offset.length() {
        let back = (nearest_front - least_front).min(offset.length());
        offset - offset.normalize() * back
    } else {
        offset
    };
    Placement {
        offset: if moved.length() < MAX_OFFSET_SHARE * spacing {
            moved
        } else {
            offset
        },
        state: if is_inside { PROBE_OFF } else { PROBE_ACTIVE },
    }
}

/// How much of the reflection of the sky a surface of unit `normal` sees,
/// from 0 to 1: the share of the light of the open sky, `open_sky`, that
/// the light `irradiance` the probes give it holds, by luminance: while
/// the probes give no reflection, a surface they find in the dark reflects
/// as little of the sky. The rule of `sky_reflection_share` in
/// `shaders/indirect_light.slang`.
#[must_use]
pub fn sky_share(irradiance: Vec3, open_sky: Vec3) -> f32 {
    let open = open_sky.dot(LUMINANCE_WEIGHTS);
    if open > MIN_SKY_LIGHT {
        (irradiance.dot(LUMINANCE_WEIGHTS) / open).clamp(0.0, 1.0)
    } else {
        1.0
    }
}

/// How many probes each grid updates in a frame that may update `total`,
/// with `grid_count` grids of `probes_per_grid` probes: each grid half
/// the share of the one finer than it, as a grid twice as coarse covers
/// eight times the space with the same probes and is seen from farther;
/// what a grid has no use for goes to the others.
#[must_use]
pub fn grid_budgets(
    total: u32,
    probes_per_grid: u32,
    grid_count: usize,
) -> [u32; PROBE_GRID_LIMIT] {
    let grid_count = grid_count.min(PROBE_GRID_LIMIT);
    let mut budgets = [0_u32; PROBE_GRID_LIMIT];
    let weight = |grid: usize| 0.5_f64.powi(i32::try_from(grid).unwrap_or(0));
    let sum: f64 = (0..grid_count).map(weight).sum();
    let mut left =
        total.min(probes_per_grid.saturating_mul(u32::try_from(grid_count).unwrap_or(0)));
    for (grid, budget) in budgets.iter_mut().enumerate().take(grid_count) {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a share of a count of probes, positive and below it"
        )]
        let share = (f64::from(total) * weight(grid) / sum).floor() as u32;
        *budget = share.min(probes_per_grid).min(left);
        left -= *budget;
    }
    for budget in budgets.iter_mut().take(grid_count) {
        let more = (probes_per_grid - *budget).min(left);
        *budget += more;
        left -= more;
    }
    budgets
}

/// Which probes each frame updates: the fresh ones first, those of the
/// cells a grid just entered, then the others in turn, each grid within
/// its budget, so that every probe is updated in turn and none twice in a
/// frame.
#[derive(Debug, Default)]
pub struct ProbeSchedule {
    /// The shape the schedule is for: the probes along each axis and the
    /// number of grids.
    shape: Option<([u32; 3], usize)>,
    /// Where the first probe of each grid stood in the last frame planned.
    origins: [Option<Cell>; PROBE_GRID_LIMIT],
    /// For each grid, whether the probe of each slot is fresh: placed at a
    /// new cell and not yet updated.
    fresh: Vec<Vec<bool>>,
    /// For each grid, the slot the turn of its probes is at.
    cursors: [u32; PROBE_GRID_LIMIT],
}

impl ProbeSchedule {
    /// Starts afresh: every probe is fresh.
    pub fn restart(&mut self) {
        *self = Self::default();
    }

    /// The probes the frame updates, each the entry the shaders read, its
    /// grid above [`PROBE_GRID_SHIFT`] bits and its slot below, for grids
    /// whose first probes stand at `origins`, with `settings`; and how many
    /// of them in each grid.
    pub fn plan(&mut self, settings: &IndirectLightSettings, origins: &[Cell]) -> Vec<u32> {
        let probes = settings.grid_probes;
        let per_grid = probes[0] * probes[1] * probes[2];
        let grid_count = settings.grid_count.min(PROBE_GRID_LIMIT).min(origins.len());
        if self.shape != Some((probes, grid_count)) {
            *self = Self {
                shape: Some((probes, grid_count)),
                fresh: vec![vec![true; per_grid as usize]; grid_count],
                ..Self::default()
            };
        }
        let total = settings.rays_per_frame / settings.rays_per_probe.max(1);
        let budgets = grid_budgets(total, per_grid, grid_count);
        let mut entries = Vec::new();
        for (grid, (&origin, fresh)) in origins.iter().zip(&mut self.fresh).enumerate() {
            if let Some(before) = self.origins[grid]
                && before != origin
            {
                for (slot, is_fresh) in (0..per_grid).zip(fresh.iter_mut()) {
                    if cell_of_slot(before, slot, probes) != cell_of_slot(origin, slot, probes) {
                        *is_fresh = true;
                    }
                }
            }
            self.origins[grid] = Some(origin);
            let budget = budgets[grid] as usize;
            let entry = |slot: u32| (u32::try_from(grid).unwrap_or(0) << PROBE_GRID_SHIFT) | slot;
            let mut taken = vec![false; fresh.len()];
            let mut chosen = 0;
            for (slot, is_fresh) in (0..per_grid).zip(fresh.iter_mut()) {
                if chosen == budget {
                    break;
                }
                if *is_fresh {
                    *is_fresh = false;
                    taken[slot as usize] = true;
                    entries.push(entry(slot));
                    chosen += 1;
                }
            }
            let cursor = &mut self.cursors[grid];
            for _ in 0..per_grid {
                if chosen == budget {
                    break;
                }
                let slot = *cursor;
                *cursor = (*cursor + 1) % per_grid;
                if !taken[slot as usize] {
                    entries.push(entry(slot));
                    chosen += 1;
                }
            }
        }
        entries
    }
}

/// The values the passes of the probes share for a frame: `settings`, the
/// grids whose first probes stand at `origins`, the anchor of the scene
/// the rays meet at `anchor`, the camera at `camera`, `update_count` probes
/// updated, `lamp_count` lights that bounce, the points `samples` measured
/// and the time of the frame `now`.
#[must_use]
pub(crate) fn probe_uniforms(
    settings: &IndirectLightSettings,
    origins: &[Cell],
    (camera, anchor, now): (Vec3, Vec3, f32),
    (update_count, lamp_count): (u32, u32),
    samples: &[ProbeSample],
) -> ProbeUniforms {
    let mut grid_origins = [[0.0; 4]; PROBE_GRID_LIMIT];
    for ((origin, spacing), target) in origins.iter().zip(settings.spacings).zip(&mut grid_origins)
    {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a cell of a map a few kilometres wide, which a float holds exactly"
        )]
        let cell = origin.map(|along| along as f32);
        *target = [cell[0], cell[1], cell[2], spacing];
    }
    let mut sample_positions = [[0.0; 4]; PROBE_SAMPLE_LIMIT];
    let mut sample_normals = [[0.0; 4]; PROBE_SAMPLE_LIMIT];
    for ((sample, position), normal) in samples
        .iter()
        .zip(&mut sample_positions)
        .zip(&mut sample_normals)
    {
        *position = sample.position.extend(1.0).to_array();
        *normal = sample.normal.extend(0.0).to_array();
    }
    let mut flags = 0;
    if settings.enabled {
        flags |= PROBES_ENABLED;
    }
    if settings.settles {
        flags |= PROBES_SETTLE;
    }
    if settings.sources.emissive {
        flags |= PROBES_EMISSIVE;
    }
    if settings.reflections {
        flags |= PROBES_REFLECTIONS;
    }
    ProbeUniforms {
        grid_origins,
        anchor: anchor.extend(settings.ray_distance).to_array(),
        biases: Vec4::new(
            settings.normal_bias,
            settings.view_bias,
            settings.reaction_time,
            SETTLE_SHARE,
        )
        .to_array(),
        lamp_grids: lamp_grids(camera - anchor),
        sample_positions,
        sample_normals,
        probes_x: settings.grid_probes[0],
        probes_y: settings.grid_probes[1],
        probes_z: settings.grid_probes[2],
        grid_count: u32::try_from(origins.len().min(settings.grid_count)).unwrap_or(0),
        rays_per_probe: settings.rays_per_probe,
        update_count,
        flags,
        sample_count: u32::try_from(samples.len().min(PROBE_SAMPLE_LIMIT)).unwrap_or(0),
        now,
        lamp_count,
        padding_1: 0,
        padding_2: 0,
    }
}

/// The shape of the probes the graphics memory holds: the probes of a grid
/// along each axis, the number of grids, and the most rays a frame casts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shape {
    probes: [u32; 3],
    grid_count: u32,
    rays_per_frame: u32,
}

impl Shape {
    /// The shape `settings` ask for, within the limits of the renderer.
    fn of(settings: &IndirectLightSettings) -> Self {
        Self {
            probes: settings
                .grid_probes
                .map(|probes| probes.clamp(1, PROBES_PER_AXIS_LIMIT)),
            grid_count: u32::try_from(settings.grid_count.clamp(1, PROBE_GRID_LIMIT)).unwrap_or(1),
            rays_per_frame: settings.rays_per_frame.clamp(1, PROBE_RAYS_PER_FRAME_LIMIT),
        }
    }

    /// Number of probes of a grid.
    fn per_grid(self) -> u32 {
        self.probes[0] * self.probes[1] * self.probes[2]
    }

    /// Number of probes of every grid.
    fn total(self) -> u32 {
        self.per_grid() * self.grid_count
    }

    /// Size of a layer of the maps of `tile` texels per probe.
    fn layer_extent(self, tile: u32) -> vk::Extent2D {
        vk::Extent2D {
            width: self.probes[0] * tile,
            height: self.probes[1] * tile,
        }
    }

    /// Number of layers of the maps: one per grid and height.
    fn layers(self) -> u32 {
        self.grid_count * self.probes[2]
    }
}

/// What the probes hold in graphics memory, for a shape.
struct Held {
    shape: Shape,
    /// The maps of light of every probe.
    irradiance: GpuImage,
    /// The maps of distances of every probe.
    distance: GpuImage,
    /// The maps of the light of the surfaces every probe sees.
    seen: GpuImage,
    /// The maps of the share of open sky every probe sees.
    open_sky: GpuImage,
    /// The records of every probe.
    records: Buffer,
    /// The rays the probes of a frame cast.
    rays: Buffer,
    /// For each frame in flight, the list of the probes it updates: room for
    /// every probe.
    updates: Vec<Buffer>,
}

impl Held {
    /// Graphics memory held, in bytes.
    fn bytes(&self) -> u64 {
        let texels = |tile: u32| {
            let extent = self.shape.layer_extent(tile);
            u64::from(extent.width) * u64::from(extent.height) * u64::from(self.shape.layers())
        };
        let irradiance_texel = size_of::<[u16; 4]>() as u64;
        let distance_texel = size_of::<[u16; 2]>() as u64;
        texels(IRRADIANCE_TILE) * irradiance_texel
            + texels(DISTANCE_TILE) * (distance_texel + SEEN_TEXEL_BYTES + OPEN_SKY_TEXEL_BYTES)
            + u64::from(self.shape.total()) * size_of::<ProbeRecord>() as u64
            + u64::from(self.shape.rays_per_frame) * RAY_BYTES as u64
            + (self.updates.len() * update_list_bytes(self.shape)) as u64
    }
}

/// What each frame in flight writes for the passes of the probes.
struct ProbeSlot {
    /// The values of the frame.
    uniforms: Buffer,
    /// The light measured at its points, which the CPU reads back.
    samples: Buffer,
    /// What it did, when it is to be read back.
    awaited: Option<ProbeWork>,
}

/// What the passes of the probes do in a frame, worked out before it is
/// recorded.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ProbeWork {
    /// Whether the probes give light at all.
    enabled: bool,
    /// Number of probes the frame updates.
    update_count: u32,
    /// Number of rays they cast.
    ray_count: u32,
    /// Number of points whose light it measures.
    sample_count: u32,
    /// Number of lights that bounce.
    lamp_count: u32,
    /// Number of lights around the camera that do not, beyond the limit.
    lamps_left_out: usize,
}

/// The pipelines of the passes.
#[derive(Default)]
struct Pipelines {
    scroll: vk::Pipeline,
    lamps: vk::Pipeline,
    trace: vk::Pipeline,
    update: vk::Pipeline,
    sample: vk::Pipeline,
}

/// The probes of indirect light: their passes, what they hold and which of
/// them each frame updates.
pub(crate) struct Probes {
    gpu: Arc<Gpu>,
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    pipelines: Pipelines,
    descriptor_pool: vk::DescriptorPool,
    /// One set per frame in flight.
    sets: Vec<vk::DescriptorSet>,
    slots: Vec<ProbeSlot>,
    held: Held,
    lamps: ProbeLamps,
    schedule: ProbeSchedule,
    /// Whether the last frame kept what the probes see for reflections: when
    /// they come back, the maps are of another time.
    keeps_seen: bool,
    /// Whether the next frame clears the records first, so that every probe
    /// starts afresh.
    restarts: bool,
}

/// What the frame sets read of the probes.
#[derive(Clone, Copy)]
pub(crate) struct ProbeViews {
    /// The values of the frame of each slot.
    pub(crate) uniforms: [vk::Buffer; FRAMES_IN_FLIGHT],
    /// The maps of light, of distances, of the surfaces seen and of the
    /// open sky seen, in [`PROBE_LAYOUT`].
    pub(crate) irradiance: vk::ImageView,
    pub(crate) distance: vk::ImageView,
    pub(crate) seen: vk::ImageView,
    pub(crate) open_sky: vk::ImageView,
    /// The records of the probes.
    pub(crate) records: vk::Buffer,
}

impl Probes {
    /// Builds the passes, which read the frame set and the geometry set of
    /// `pipeline`, with a set of their own for every frame in flight that
    /// traces rays through the structures of `acceleration`, holding probes
    /// of the smallest shape until a frame asks for its own. Blocks until
    /// what they hold is ready.
    pub(crate) fn new(
        gpu: &Arc<Gpu>,
        upload_pool: vk::CommandPool,
        pipeline: &ClusterPipeline,
        acceleration: &Acceleration,
    ) -> Result<Self, RenderError> {
        let shape = Shape {
            probes: [1; 3],
            grid_count: 1,
            rays_per_frame: 1,
        };
        let held = hold(gpu, upload_pool, shape)?;
        let slots = (0..FRAMES_IN_FLIGHT)
            .map(|_| probe_slot(gpu))
            .collect::<Result<Vec<_>, _>>()?;
        let mut probes = Self {
            gpu: Arc::clone(gpu),
            set_layout: vk::DescriptorSetLayout::null(),
            layout: vk::PipelineLayout::null(),
            pipelines: Pipelines::default(),
            descriptor_pool: vk::DescriptorPool::null(),
            sets: Vec::new(),
            slots,
            held,
            lamps: ProbeLamps::new(gpu)?,
            schedule: ProbeSchedule::default(),
            keeps_seen: false,
            restarts: true,
        };
        probes.create_pipelines(pipeline.frame_set_layout(), pipeline.geometry_set_layout())?;
        probes.create_sets()?;
        probes.write_held();
        probes.trace_through(acceleration);
        Ok(probes)
    }

    /// What the frame sets read of the probes.
    pub(crate) fn views(&self) -> ProbeViews {
        let mut uniforms = [vk::Buffer::null(); FRAMES_IN_FLIGHT];
        for (target, slot) in uniforms.iter_mut().zip(&self.slots) {
            *target = slot.uniforms.handle();
        }
        ProbeViews {
            uniforms,
            irradiance: self.held.irradiance.view(),
            distance: self.held.distance.view(),
            seen: self.held.seen.view(),
            open_sky: self.held.open_sky.view(),
            records: self.held.records.handle(),
        }
    }

    /// Starts every probe afresh with the next frame.
    pub(crate) fn restart(&mut self) {
        self.restarts = true;
        self.schedule.restart();
    }

    /// Points the set of every frame in flight to what its rays meet in the
    /// structures of `acceleration`. No frame may still be drawing.
    pub(crate) fn trace_through(&self, acceleration: &Acceleration) {
        for slot in 0..self.sets.len() {
            if let Some(traced) = acceleration.traced(slot) {
                self.write_traced(slot, traced);
            }
        }
    }

    /// Works out what the frame of `slot` does with the probes, for a camera
    /// at `camera` and the anchor of the scene the rays meet at `anchor`,
    /// at time `now`, measuring the light at `samples` and bouncing `lamps`,
    /// placed relative to the anchor, and writes its values. When `settings` ask for probes of another shape, waits for
    /// the device to be idle and replaces what the probes hold, which
    /// starts every probe afresh: then returns their views, which every
    /// frame set is to be pointed to before the frame is recorded. The GPU
    /// must be done with the slot's last frame.
    pub(crate) fn prepare(
        &mut self,
        (slot, upload_pool): (usize, vk::CommandPool),
        settings: &IndirectLightSettings,
        (camera, anchor, now): (Vec3, Vec3, f32),
        samples: &[ProbeSample],
        lamps: &BouncingLamps,
    ) -> Result<(ProbeWork, Option<ProbeViews>), RenderError> {
        let shape = Shape::of(settings);
        let replaced = if settings.enabled && shape != self.held.shape {
            // SAFETY: the device is alive. Waiting makes it safe to replace
            // what the frames in flight read.
            unsafe { self.gpu.device.device_wait_idle()? };
            self.held = hold(&self.gpu, upload_pool, shape)?;
            self.write_held();
            self.restart();
            Some(self.views())
        } else {
            None
        };
        if settings.enabled {
            if settings.reflections && !self.keeps_seen {
                self.restart();
            }
            self.keeps_seen = settings.reflections;
        }
        let settings = IndirectLightSettings {
            grid_probes: shape.probes,
            grid_count: shape.grid_count as usize,
            rays_per_probe: settings.rays_per_probe.clamp(1, PROBE_RAYS_LIMIT),
            rays_per_frame: shape.rays_per_frame,
            ..*settings
        };
        let origins: Vec<Cell> = settings.spacings[..settings.grid_count]
            .iter()
            .map(|spacing| grid_origin(camera, *spacing, settings.grid_probes))
            .collect();
        let entries = if settings.enabled {
            self.schedule.plan(&settings, &origins)
        } else {
            Vec::new()
        };
        let samples = &samples[..samples.len().min(PROBE_SAMPLE_LIMIT)];
        let update_count =
            u32::try_from(entries.len()).map_err(|_| RenderError::ResourceTooLarge)?;
        let lamp_count = self.lamps.write(slot, &lamps.records)?;
        let uniforms = probe_uniforms(
            &settings,
            &origins,
            (camera, anchor, now),
            (update_count, lamp_count),
            samples,
        );
        let probe_slot = self
            .slots
            .get_mut(slot)
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
        probe_slot.uniforms.write(bytemuck::bytes_of(&uniforms))?;
        if !entries.is_empty() {
            self.held
                .updates
                .get_mut(slot)
                .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?
                .write(bytemuck::cast_slice(&entries))?;
        }
        let work = ProbeWork {
            enabled: settings.enabled,
            update_count,
            ray_count: update_count * settings.rays_per_probe,
            sample_count: uniforms.sample_count,
            lamp_count,
            lamps_left_out: lamps.left_out,
        };
        Ok((work, replaced))
    }

    /// Notes that the frame of `slot`, which does `work`, is to be read
    /// back once drawn.
    pub(crate) fn await_figures(&mut self, slot: usize, work: ProbeWork) {
        if let Some(probe_slot) = self.slots.get_mut(slot) {
            probe_slot.awaited = Some(work);
        }
    }

    /// What became of the probes in the last frame of `slot` that was to be
    /// read back, `counted` reading what the graphics card counted. The GPU
    /// must be done with that frame.
    pub(crate) fn take_figures(
        &mut self,
        slot: usize,
        (off, waiting, lamps_left_out_of_cells): (u64, u64, u64),
    ) -> Result<Option<IndirectLightFigures>, RenderError> {
        let Some(probe_slot) = self.slots.get_mut(slot) else {
            return Ok(None);
        };
        let Some(work) = probe_slot.awaited.take() else {
            return Ok(None);
        };
        let reading_count = work.sample_count as usize;
        let mut readings = [ProbeReading::default(); PROBE_SAMPLE_LIMIT];
        let read: &[[f32; 4]] =
            bytemuck::try_cast_slice(probe_slot.samples.read(SAMPLE_BYTES * PROBE_SAMPLE_LIMIT)?)
                .map_err(|_| RenderError::MemoryNotMapped)?;
        for (reading, value) in readings.iter_mut().zip(read).take(reading_count) {
            *reading = ProbeReading {
                light: Vec3::new(value[0], value[1], value[2]),
                probe_share: value[3],
            };
        }
        Ok(Some(IndirectLightFigures {
            off: Some(off),
            waiting: Some(waiting),
            lamps_left_out_of_cells: Some(lamps_left_out_of_cells),
            readings,
            reading_count,
            ..self.figures(work)
        }))
    }

    /// Number of vertices the view of the probes draws: a square for every
    /// probe.
    pub(crate) fn view_vertex_count(&self) -> u32 {
        self.held.shape.total() * VIEW_VERTICES_PER_PROBE
    }

    /// Graphics memory the probes hold, in bytes.
    pub(crate) fn video_memory(&self) -> u64 {
        let per_slot = size_of::<ProbeUniforms>() + SAMPLE_BYTES * PROBE_SAMPLE_LIMIT;
        self.held.bytes() + self.lamps.bytes() + (per_slot * self.slots.len()) as u64
    }

    /// The figures of a frame that does `work`, before the graphics card
    /// counts anything.
    pub(crate) fn figures(&self, work: ProbeWork) -> IndirectLightFigures {
        IndirectLightFigures {
            probes: u64::from(self.held.shape.total()),
            updated: u64::from(work.update_count),
            lamps: u64::from(work.lamp_count),
            lamps_left_out: work.lamps_left_out as u64,
            video_memory: self.video_memory(),
            ..IndirectLightFigures::default()
        }
    }

    fn create_pipelines(
        &mut self,
        frame_set_layout: vk::DescriptorSetLayout,
        geometry_set_layout: vk::DescriptorSetLayout,
    ) -> Result<(), RenderError> {
        let binding = |place: u32, descriptor_type: vk::DescriptorType| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(place)
                .descriptor_type(descriptor_type)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::COMPUTE)
        };
        let (storage, image) = (
            vk::DescriptorType::STORAGE_BUFFER,
            vk::DescriptorType::STORAGE_IMAGE,
        );
        let bindings = [
            binding(
                PROBE_SCENE_BINDING,
                vk::DescriptorType::ACCELERATION_STRUCTURE_KHR,
            ),
            binding(PROBE_SURFACES_BINDING, storage),
            binding(PROBE_CORNERS_BINDING, storage),
            binding(PROBE_RAYS_BINDING, storage),
            binding(PROBE_UPDATES_BINDING, storage),
            binding(PROBE_IRRADIANCE_TARGET_BINDING, image),
            binding(PROBE_DISTANCE_TARGET_BINDING, image),
            binding(PROBE_RECORDS_TARGET_BINDING, storage),
            binding(PROBE_SAMPLES_BINDING, storage),
            binding(PROBE_GLOWS_BINDING, storage),
            binding(PROBE_LAMPS_BINDING, storage),
            binding(PROBE_LAMP_CELLS_BINDING, storage),
            binding(PROBE_SEEN_TARGET_BINDING, image),
            binding(PROBE_OPEN_SKY_TARGET_BINDING, image),
        ];
        let set_layout_info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
        let device = &self.gpu.device;
        // SAFETY: the device is alive and every structure given to it lives
        // until the call it is given to returns. Each object is stored as
        // soon as it exists, so a later failure still destroys it on drop.
        unsafe {
            self.set_layout = device.create_descriptor_set_layout(&set_layout_info, None)?;
            let mut set_layouts = [vk::DescriptorSetLayout::null(); SET_COUNT];
            set_layouts[FRAME_SET as usize] = frame_set_layout;
            set_layouts[GEOMETRY_SET as usize] = geometry_set_layout;
            set_layouts[PROBE_SET as usize] = self.set_layout;
            let layout_info = vk::PipelineLayoutCreateInfo::default().set_layouts(&set_layouts);
            self.layout = device.create_pipeline_layout(&layout_info, None)?;
        }
        self.pipelines.scroll = create_compute_pipeline(&self.gpu, self.layout, SCROLL_SHADER)?;
        self.pipelines.lamps = create_compute_pipeline(&self.gpu, self.layout, LAMP_SHADER)?;
        self.pipelines.trace = create_compute_pipeline(&self.gpu, self.layout, TRACE_SHADER)?;
        self.pipelines.update = create_compute_pipeline(&self.gpu, self.layout, UPDATE_SHADER)?;
        self.pipelines.sample = create_compute_pipeline(&self.gpu, self.layout, SAMPLE_SHADER)?;
        Ok(())
    }

    fn create_sets(&mut self) -> Result<(), RenderError> {
        /// Storage buffers of a set: the surfaces, the corners, the rays,
        /// the updates, the records, the samples, the glows, the lamps and
        /// their cells.
        const BUFFERS_PER_SET: u32 = 9;
        /// Storage images of a set: the maps of light, of distances, of the
        /// surfaces seen and of the open sky seen.
        const IMAGES_PER_SET: u32 = 4;
        let frame_count = self.slots.len();
        let set_count = u32::try_from(frame_count).map_err(|_| RenderError::ResourceTooLarge)?;
        let pool_sizes = [
            (vk::DescriptorType::ACCELERATION_STRUCTURE_KHR, 1),
            (vk::DescriptorType::STORAGE_BUFFER, BUFFERS_PER_SET),
            (vk::DescriptorType::STORAGE_IMAGE, IMAGES_PER_SET),
        ]
        .map(|(ty, per_set)| {
            vk::DescriptorPoolSize::default()
                .ty(ty)
                .descriptor_count(per_set * set_count)
        });
        let pool_info = vk::DescriptorPoolCreateInfo::default()
            .max_sets(set_count)
            .pool_sizes(&pool_sizes);
        let layouts = vec![self.set_layout; frame_count];
        let device = &self.gpu.device;
        // SAFETY: the device is alive, the pool has room for one set per
        // frame in flight, and the pool is stored as soon as it exists, so
        // a later failure still destroys it on drop.
        unsafe {
            self.descriptor_pool = device.create_descriptor_pool(&pool_info, None)?;
            let allocate_info = vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(self.descriptor_pool)
                .set_layouts(&layouts);
            self.sets = device.allocate_descriptor_sets(&allocate_info)?;
        }
        Ok(())
    }

    /// Points every set to what the probes hold and to what its frame
    /// writes. No frame may still be drawing.
    fn write_held(&self) {
        let whole = |buffer: vk::Buffer| {
            [vk::DescriptorBufferInfo::default()
                .buffer(buffer)
                .range(vk::WHOLE_SIZE)]
        };
        let target = |view: vk::ImageView| {
            [vk::DescriptorImageInfo::default()
                .image_view(view)
                .image_layout(PROBE_LAYOUT)]
        };
        let (irradiance, distance) = (
            target(self.held.irradiance.view()),
            target(self.held.distance.view()),
        );
        let (seen, open_sky) = (
            target(self.held.seen.view()),
            target(self.held.open_sky.view()),
        );
        let (rays, records) = (
            whole(self.held.rays.handle()),
            whole(self.held.records.handle()),
        );
        let cells = whole(self.lamps.cells());
        let slots = self.sets.iter().zip(&self.slots);
        for (((set, slot), updates), lamps) in slots.zip(&self.held.updates).zip(self.lamps.lamps())
        {
            let (updates, samples) = (whole(updates.handle()), whole(slot.samples.handle()));
            let lamps = whole(lamps);
            let buffer = |place: u32, info| {
                vk::WriteDescriptorSet::default()
                    .dst_set(*set)
                    .dst_binding(place)
                    .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                    .buffer_info(info)
            };
            let image = |place: u32, info| {
                vk::WriteDescriptorSet::default()
                    .dst_set(*set)
                    .dst_binding(place)
                    .descriptor_type(vk::DescriptorType::STORAGE_IMAGE)
                    .image_info(info)
            };
            let writes = [
                buffer(PROBE_RAYS_BINDING, &rays),
                buffer(PROBE_UPDATES_BINDING, &updates),
                buffer(PROBE_RECORDS_TARGET_BINDING, &records),
                buffer(PROBE_SAMPLES_BINDING, &samples),
                buffer(PROBE_LAMPS_BINDING, &lamps),
                buffer(PROBE_LAMP_CELLS_BINDING, &cells),
                image(PROBE_IRRADIANCE_TARGET_BINDING, &irradiance),
                image(PROBE_DISTANCE_TARGET_BINDING, &distance),
                image(PROBE_SEEN_TARGET_BINDING, &seen),
                image(PROBE_OPEN_SKY_TARGET_BINDING, &open_sky),
            ];
            // SAFETY: the sets, the buffers and the views belong to this
            // device, the bindings have these types in the layout of the
            // sets, and no frame is drawing.
            unsafe { self.gpu.device.update_descriptor_sets(&writes, &[]) };
        }
    }

    /// Points the set of the frame of `slot` to what its rays meet. No frame
    /// that uses the set may still be drawing.
    fn write_traced(&self, slot: usize, traced: TracedBindings) {
        let Some(&set) = self.sets.get(slot) else {
            return;
        };
        let structures = [traced.scene];
        let mut structure_info = vk::WriteDescriptorSetAccelerationStructureKHR::default()
            .acceleration_structures(&structures);
        let buffer = |buffer| {
            [vk::DescriptorBufferInfo::default()
                .buffer(buffer)
                .range(vk::WHOLE_SIZE)]
        };
        let (surfaces, corners, glows) = (
            buffer(traced.surfaces),
            buffer(traced.corners),
            buffer(traced.glows),
        );
        let mut scene_write = vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(PROBE_SCENE_BINDING)
            .descriptor_type(vk::DescriptorType::ACCELERATION_STRUCTURE_KHR)
            .push_next(&mut structure_info);
        scene_write.descriptor_count = 1;
        let writes = [
            scene_write,
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(PROBE_SURFACES_BINDING)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .buffer_info(&surfaces),
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(PROBE_CORNERS_BINDING)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .buffer_info(&corners),
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(PROBE_GLOWS_BINDING)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .buffer_info(&glows),
        ];
        // SAFETY: the set, the structure and the buffers belong to this
        // device, the bindings have these types in the layout of the set, and
        // no frame that uses the set is drawing.
        unsafe { self.gpu.device.update_descriptor_sets(&writes, &[]) };
    }

    /// Records the passes of the frame of `slot`, which does `work`, outside
    /// a rendering scope, once the top-level structure of the frame is
    /// built: they leave the probes for the passes that light surfaces.
    /// Without `geometry_set`, before any mesh exists, they do nothing, and
    /// nothing reads the probes while they give no light.
    pub(crate) fn record(
        &mut self,
        commands: vk::CommandBuffer,
        slot: usize,
        (frame_set, geometry_set): (vk::DescriptorSet, Option<vk::DescriptorSet>),
        work: ProbeWork,
    ) -> Result<(), RenderError> {
        let Some(geometry_set) = geometry_set.filter(|_| work.enabled) else {
            return Ok(());
        };
        let set = *self
            .sets
            .get(slot)
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?;
        let device = &self.gpu.device;
        // What the previous frame read is written again.
        self.barrier(commands, READERS, vk::AccessFlags::SHADER_READ);
        if self.restarts {
            self.restarts = false;
            // SAFETY: the command buffer is being recorded outside a
            // rendering scope and the buffer was created for transfers.
            unsafe {
                device.cmd_fill_buffer(commands, self.held.records.handle(), 0, vk::WHOLE_SIZE, 0);
            }
            self.barrier(
                commands,
                vk::PipelineStageFlags::TRANSFER,
                vk::AccessFlags::TRANSFER_WRITE,
            );
        }
        let mut sets = [vk::DescriptorSet::null(); SET_COUNT];
        sets[FRAME_SET as usize] = frame_set;
        sets[GEOMETRY_SET as usize] = geometry_set;
        sets[PROBE_SET as usize] = set;
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope, and the sets follow the layout of the pipelines.
        unsafe {
            device.cmd_bind_descriptor_sets(
                commands,
                vk::PipelineBindPoint::COMPUTE,
                self.layout,
                0,
                &sets,
                &[],
            );
        }
        let after_pass = vk::PipelineStageFlags::COMPUTE_SHADER;
        self.dispatch(
            commands,
            self.pipelines.scroll,
            self.held.shape.total().div_ceil(PROBE_GROUP_SIZE),
        );
        if work.lamp_count > 0 {
            self.dispatch(
                commands,
                self.pipelines.lamps,
                LAMP_CELL_COUNT.div_ceil(PROBE_GROUP_SIZE),
            );
        }
        self.barrier(commands, after_pass, vk::AccessFlags::SHADER_WRITE);
        if work.update_count > 0 {
            self.dispatch(
                commands,
                self.pipelines.trace,
                work.ray_count.div_ceil(PROBE_GROUP_SIZE),
            );
            self.barrier(commands, after_pass, vk::AccessFlags::SHADER_WRITE);
            self.dispatch(commands, self.pipelines.update, work.update_count);
            self.barrier(commands, after_pass, vk::AccessFlags::SHADER_WRITE);
        }
        if work.sample_count > 0 {
            self.dispatch(commands, self.pipelines.sample, 1);
        }
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope.
        unsafe {
            device.cmd_pipeline_barrier(
                commands,
                after_pass,
                READERS | vk::PipelineStageFlags::HOST,
                vk::DependencyFlags::empty(),
                &[vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                    .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::HOST_READ)],
                &[],
                &[],
            );
        }
        Ok(())
    }

    /// Records that the passes wait for `stages` to be done with what they
    /// did, `access`, before reading or writing.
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
                vk::PipelineStageFlags::COMPUTE_SHADER | vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[vk::MemoryBarrier::default()
                    .src_access_mask(access)
                    .dst_access_mask(
                        vk::AccessFlags::SHADER_READ
                            | vk::AccessFlags::SHADER_WRITE
                            | vk::AccessFlags::TRANSFER_WRITE,
                    )],
                &[],
                &[],
            );
        }
    }

    fn dispatch(&self, commands: vk::CommandBuffer, pipeline: vk::Pipeline, groups: u32) {
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope with the sets of the pipelines' layout bound, and the
        // pipeline belongs to this device.
        unsafe {
            let device = &self.gpu.device;
            device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::COMPUTE, pipeline);
            device.cmd_dispatch(commands, groups, 1, 1);
        }
    }
}

/// Bytes of the list of the probes a frame of probes of `shape` updates,
/// with room for every probe.
fn update_list_bytes(shape: Shape) -> usize {
    shape.total() as usize * size_of::<u32>()
}

/// What the probes of `shape` hold, the maps clear and every probe about
/// to start afresh. Blocks until it is ready.
fn hold(gpu: &Arc<Gpu>, upload_pool: vk::CommandPool, shape: Shape) -> Result<Held, RenderError> {
    let map = |name, format, tile| {
        GpuImage::new(
            gpu,
            &ImageDescription {
                name,
                format,
                extent: shape.layer_extent(tile),
                mip_levels: 1,
                usage: vk::ImageUsageFlags::STORAGE
                    | vk::ImageUsageFlags::SAMPLED
                    | vk::ImageUsageFlags::TRANSFER_DST,
                aspect: vk::ImageAspectFlags::COLOR,
                kind: ImageKind::Layers(shape.layers()),
            },
        )
    };
    let storage = vk::BufferUsageFlags::STORAGE_BUFFER;
    let held = Held {
        shape,
        irradiance: map("probe light", IRRADIANCE_FORMAT, IRRADIANCE_TILE)?,
        distance: map("probe distances", DISTANCE_FORMAT, DISTANCE_TILE)?,
        seen: map("probe surfaces seen", SEEN_FORMAT, DISTANCE_TILE)?,
        open_sky: map("probe open sky", OPEN_SKY_FORMAT, DISTANCE_TILE)?,
        records: Buffer::new(
            gpu,
            "probe records",
            shape.total() as usize * size_of::<ProbeRecord>(),
            storage | vk::BufferUsageFlags::TRANSFER_DST,
            MemoryLocation::GpuOnly,
        )?,
        rays: Buffer::new(
            gpu,
            "probe rays",
            shape.rays_per_frame as usize * RAY_BYTES,
            storage,
            MemoryLocation::GpuOnly,
        )?,
        updates: (0..FRAMES_IN_FLIGHT)
            .map(|_| Buffer::cpu_writable(gpu, "probe updates", update_list_bytes(shape), storage))
            .collect::<Result<Vec<_>, _>>()?,
    };
    let device = &gpu.device;
    let whole = [subresource_range(vk::ImageAspectFlags::COLOR, 0, 1)];
    let nothing = vk::ClearColorValue { float32: [0.0; 4] };
    gpu.run_commands(upload_pool, |commands| {
        for image in [&held.irradiance, &held.distance, &held.seen, &held.open_sky] {
            change_layout(
                device,
                commands,
                image.handle(),
                whole[0],
                CREATED_FOR_CLEARING,
            );
            // SAFETY: the command buffer is being recorded outside a
            // rendering scope, and the image was created for transfers and
            // was just put in the general layout.
            unsafe {
                device.cmd_clear_color_image(
                    commands,
                    image.handle(),
                    PROBE_LAYOUT,
                    &nothing,
                    &whole,
                );
            }
        }
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope and the buffer was created for transfers.
        unsafe {
            device.cmd_fill_buffer(commands, held.records.handle(), 0, vk::WHOLE_SIZE, 0);
            device.cmd_pipeline_barrier(
                commands,
                vk::PipelineStageFlags::TRANSFER,
                READERS,
                vk::DependencyFlags::empty(),
                &[vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                    .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE)],
                &[],
                &[],
            );
        }
    })?;
    Ok(held)
}

/// What a frame in flight writes for the passes of the probes.
fn probe_slot(gpu: &Arc<Gpu>) -> Result<ProbeSlot, RenderError> {
    Ok(ProbeSlot {
        uniforms: Buffer::cpu_writable(
            gpu,
            "probe uniforms",
            size_of::<ProbeUniforms>(),
            vk::BufferUsageFlags::UNIFORM_BUFFER,
        )?,
        samples: Buffer::cpu_readable(
            gpu,
            "probe samples",
            SAMPLE_BYTES * PROBE_SAMPLE_LIMIT,
            vk::BufferUsageFlags::STORAGE_BUFFER,
        )?,
        awaited: None,
    })
}

impl Drop for Probes {
    fn drop(&mut self) {
        let device = &self.gpu.device;
        // SAFETY: every object belongs to this device, destroying null
        // handles is allowed, destroying the pool frees its sets, and the
        // renderer waits for the device to be idle before dropping
        // resources. The images and buffers drop themselves afterwards.
        unsafe {
            for pipeline in [
                self.pipelines.scroll,
                self.pipelines.lamps,
                self.pipelines.trace,
                self.pipelines.update,
                self.pipelines.sample,
            ] {
                device.destroy_pipeline(pipeline, None);
            }
            device.destroy_pipeline_layout(self.layout, None);
            device.destroy_descriptor_set_layout(self.set_layout, None);
            device.destroy_descriptor_pool(self.descriptor_pool, None);
        }
    }
}

/// The values of `data/lighting.ron`, for the tests.
#[cfg(test)]
pub(crate) fn lighting_file_settings() -> IndirectLightSettings {
    IndirectLightSettings {
        enabled: true,
        grid_probes: [24, 24, 12],
        spacings: [1.0, 3.0, 9.0, 27.0],
        grid_count: 4,
        rays_per_probe: 128,
        rays_per_frame: 500_000,
        reaction_time: 1.0,
        ray_distance: 1000.0,
        normal_bias: 0.2,
        view_bias: 0.2,
        sources: ProbeSources {
            lamps: true,
            emissive: true,
        },
        reflections: true,
        settles: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE: f32 = 1e-5;

    fn settings() -> IndirectLightSettings {
        lighting_file_settings()
    }

    #[test]
    fn settling_updates_every_probe_in_every_frame() {
        let settings = settings();
        let settling = settings.settling();
        assert!(settling.settles);
        let probes = 24 * 24 * 12 * 4;
        assert_eq!(settling.rays_per_frame, probes * settings.rays_per_probe);
        let origins = [[0; 3]; 4];
        let mut schedule = ProbeSchedule::default();
        assert_eq!(schedule.plan(&settling, &origins).len(), probes as usize);
        assert_eq!(schedule.plan(&settling, &origins).len(), probes as usize);
        let huge = IndirectLightSettings {
            grid_probes: [PROBES_PER_AXIS_LIMIT; 3],
            ..settings
        };
        assert_eq!(huge.settling().rays_per_frame, PROBE_RAYS_PER_FRAME_LIMIT);
    }

    #[test]
    fn a_probe_keeps_its_slot_while_the_grid_scrolls_over_it() {
        let probes = [24, 24, 12];
        let before = grid_origin(Vec3::new(10.2, -3.4, 1.7), 1.0, probes);
        assert_eq!(before, [-2, -16, -5]);
        // A step of 1.3 m along X moves the grid by one cell.
        let after = grid_origin(Vec3::new(11.5, -3.4, 1.7), 1.0, probes);
        assert_eq!(after, [-1, -16, -5]);
        let per_grid = probes[0] * probes[1] * probes[2];
        let mut kept = 0;
        for slot in 0..per_grid {
            let cell = cell_of_slot(before, slot, probes);
            assert_eq!(slot_of_cell(cell, probes), slot);
            if cell_of_slot(after, slot, probes) == cell {
                kept += 1;
            } else {
                // Only the slots of the row of cells the grid left start
                // afresh, at the row it entered.
                assert_eq!(cell[0], before[0]);
                assert_eq!(cell_of_slot(after, slot, probes)[0], after[0] + 23);
            }
        }
        assert_eq!(kept, per_grid - 24 * 12);
        // Every cell of the grid has one slot.
        let mut slots: Vec<u32> = (0..per_grid)
            .map(|slot| slot_of_cell(cell_of_slot(after, slot, probes), probes))
            .collect();
        slots.sort_unstable();
        slots.dedup();
        assert_eq!(slots.len(), per_grid as usize);
    }

    #[test]
    fn the_probes_of_the_cells_a_grid_enters_are_updated_first() {
        let settings = IndirectLightSettings {
            grid_count: 1,
            rays_per_frame: 128 * 300,
            ..settings()
        };
        let mut schedule = ProbeSchedule::default();
        let origin = grid_origin(Vec3::ZERO, 1.0, settings.grid_probes);
        // Every probe is fresh at first; they are all updated in turn,
        // none twice.
        let mut seen = vec![0_u32; 24 * 24 * 12];
        for _ in 0..(24 * 24 * 12_usize).div_ceil(300) {
            for entry in schedule.plan(&settings, &[origin]) {
                assert_eq!(entry >> PROBE_GRID_SHIFT, 0);
                seen[entry as usize] += 1;
            }
        }
        assert!(seen.iter().all(|count| *count >= 1));
        // A step of a cell along X: the 288 probes of the row entered come
        // first.
        let moved = [origin[0] + 1, origin[1], origin[2]];
        let entries = schedule.plan(&settings, &[moved]);
        assert_eq!(entries.len(), 300);
        for entry in &entries[..288] {
            assert_eq!(
                cell_of_slot(moved, *entry, settings.grid_probes)[0],
                moved[0] + 23
            );
        }
        let mut unique = entries.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), entries.len());
    }

    #[test]
    fn the_rays_of_a_frame_stay_within_its_ceiling_and_the_finest_grid_gets_the_most() {
        let settings = settings();
        let per_grid = 24 * 24 * 12;
        let budgets = grid_budgets(500_000 / 128, per_grid, 4);
        assert_eq!(budgets.iter().sum::<u32>(), 500_000 / 128);
        assert!(budgets.windows(2).all(|pair| pair[0] > pair[1]));
        // Each grid half the share of the one finer than it.
        assert!((f64::from(budgets[0]) / f64::from(budgets[1]) - 2.0).abs() < 0.01);
        let mut schedule = ProbeSchedule::default();
        let origins: Vec<Cell> = settings
            .spacings
            .iter()
            .map(|spacing| grid_origin(Vec3::ZERO, *spacing, settings.grid_probes))
            .collect();
        let entries = schedule.plan(&settings, &origins);
        assert!(
            entries.len() * settings.rays_per_probe as usize <= settings.rays_per_frame as usize
        );
        // A budget larger than every probe updates every probe once.
        let all = grid_budgets(u32::MAX, per_grid, 4);
        assert_eq!(all, [per_grid; 4]);
        // What a small grid has no use for goes to the others.
        let small = grid_budgets(150, 64, 3);
        assert_eq!(small.iter().sum::<u32>(), 150);
        assert!(small.iter().all(|budget| *budget <= 64));
    }

    #[test]
    fn the_octahedral_map_covers_the_sphere_and_its_border_wraps() {
        for index in 0..200 {
            let direction = fibonacci_direction(index, 200);
            assert!((direction.length() - 1.0).abs() < TOLERANCE);
            let point = octahedral(direction);
            assert!(point.x.abs() <= 1.0 && point.y.abs() <= 1.0);
            assert!(
                (octahedral_direction(point) - direction).length() < 1e-4,
                "{direction}"
            );
        }
        let side = PROBE_DISTANCE_SIDE.cast_signed();
        // The border repeats the texel across the edge of the octahedron:
        // the direction just beyond the edge is that of the texel it
        // repeats.
        for along in -1..=side {
            for texel in [[-1, along], [side, along], [along, -1], [along, side]] {
                let repeated = mirrored_texel(texel, side);
                assert!(repeated.iter().all(|value| (0..side).contains(value)));
                #[expect(clippy::cast_precision_loss, reason = "a few texels")]
                let beyond =
                    (Vec2::new(texel[0] as f32, texel[1] as f32) + 0.5) / side as f32 * 2.0 - 1.0;
                // Folded back across the edge, the point beyond it stands
                // for the direction of the texel it repeats.
                let angle = texel_direction(repeated, side)
                    .angle_between(octahedral_direction(wrapped_point(beyond)));
                assert!(angle < 1e-3, "{texel:?} {repeated:?} {angle}");
            }
        }
        assert_eq!(mirrored_texel([3, 4], side), [3, 4]);
    }

    /// A point of the octahedral map beyond its edge taken back inside
    /// across the edge, as the octahedron folds.
    fn wrapped_point(point: Vec2) -> Vec2 {
        let mut wrapped = point;
        if point.x.abs() > 1.0 {
            wrapped = Vec2::new(point.x.signum() * (2.0 - point.x.abs()), -point.y);
        }
        if wrapped.y.abs() > 1.0 {
            wrapped = Vec2::new(-wrapped.x, wrapped.y.signum() * (2.0 - wrapped.y.abs()));
        }
        wrapped
    }

    #[test]
    fn a_probe_behind_a_wall_barely_lights_what_lies_past_it() {
        // The probe sees the wall 0.5 m away, always: a point 2 m away
        // behind it weighs almost nothing; a point before the wall weighs
        // all.
        let wall = Vec2::new(0.5, 0.25);
        assert!((visibility_weight(0.4, wall) - 1.0).abs() < TOLERANCE);
        assert!(visibility_weight(2.0, wall) <= MIN_VISIBILITY + TOLERANCE);
        // A probe that sees far that way, at varied distances, keeps much
        // of its weight a little past the mean.
        let open = Vec2::new(5.0, 26.0);
        assert!(visibility_weight(5.5, open) > 0.5);
        // The weight falls the farther behind.
        assert!(visibility_weight(5.5, open) > visibility_weight(7.0, open));
        // Crushed below the threshold, kept above it.
        assert!(crushed(0.1) < 0.1 * 0.5);
        assert!((crushed(0.5) - 0.5).abs() < TOLERANCE);
        // Facing the surface weighs more than lying behind it, which still
        // counts a little.
        assert!(wrap_weight(Vec3::Z, Vec3::Z) > wrap_weight(-Vec3::Z, Vec3::Z));
        assert!((wrap_weight(-Vec3::Z, Vec3::Z) - WRAP_FLOOR).abs() < TOLERANCE);
    }

    #[test]
    fn the_light_of_a_probe_reaches_nine_tenths_of_a_change_in_the_reaction_time() {
        // Updates every 30 ms, after the first ones.
        let (step, reaction) = (0.03, 1.0);
        let mut held = 0.0_f32;
        let mut time = 0.0;
        let mut updates = 1000;
        while time < reaction - TOLERANCE {
            held += (1.0 - held) * update_share(updates, step, reaction, None);
            updates += 1;
            time += step;
        }
        assert!((held - 0.9).abs() < 0.02, "{held}");
        // Whatever the time between updates.
        let mut slow = 0.0_f32;
        for _ in 0..4 {
            slow += (1.0 - slow) * update_share(1000, 0.25, reaction, None);
        }
        assert!((slow - 0.9).abs() < 0.02, "{slow}");
        // The first updates make a mean of their own.
        assert!((update_share(0, 0.0, reaction, None) - 1.0).abs() < TOLERANCE);
        assert!((update_share(3, 0.0, reaction, None) - 0.25).abs() < TOLERANCE);
        // While settling, the share is fixed.
        assert!(
            (update_share(1000, 5.0, reaction, Some(SETTLE_SHARE)) - SETTLE_SHARE).abs()
                < TOLERANCE
        );
    }

    /// The rays of a probe, all along the directions of a Fibonacci set,
    /// each going `distance(direction)`.
    fn rays(distance: impl Fn(Vec3) -> f32) -> Vec<ProbeRay> {
        (0..128)
            .map(|index| {
                let direction = fibonacci_direction(index, 128);
                ProbeRay {
                    direction,
                    distance: distance(direction),
                }
            })
            .collect()
    }

    #[test]
    fn a_probe_moves_out_of_a_wall_and_away_from_a_surface_or_turns_off() {
        // Inside a wall whose nearer face is 5 cm below: it moves through
        // it, and is off until its rays see out.
        let inside = rays(|direction| {
            if direction.z < 0.0 {
                0.05 / direction.z
            } else {
                -0.15 / direction.z
            }
        });
        let placed = relocated(Vec3::ZERO, &inside, 1.0, 1000.0);
        assert_eq!(placed.state, PROBE_OFF);
        assert!(placed.offset.z < -0.05, "{}", placed.offset);
        assert!(placed.offset.length() < MAX_OFFSET_SHARE);
        // 3 cm above a floor: it moves up, away from it, and is on.
        let near = rays(|direction| {
            if direction.z < 0.0 {
                0.03 / -direction.z
            } else {
                100.0
            }
        });
        let placed = relocated(Vec3::ZERO, &near, 1.0, 1000.0);
        assert_eq!(placed.state, PROBE_ACTIVE);
        assert!(placed.offset.z > 0.0, "{}", placed.offset);
        // Clear of everything, it moves back to its point.
        let clear = rays(|_| 100.0);
        let placed = relocated(Vec3::new(0.2, 0.0, 0.0), &clear, 1.0, 1000.0);
        assert_eq!(placed.state, PROBE_ACTIVE);
        assert!(placed.offset.length() < TOLERANCE);
        // In a box too small to leave, it stays off where it was.
        let boxed = rays(|_| -0.9);
        let placed = relocated(Vec3::ZERO, &boxed, 1.0, 1000.0);
        assert_eq!(placed.state, PROBE_OFF);
        assert_eq!(placed.offset, Vec3::ZERO);
    }

    #[test]
    fn the_fixed_rays_of_a_probe_stay_the_others_turn_and_each_set_covers_the_sphere() {
        let fixed = fixed_ray_count(128);
        assert_eq!(fixed, 32);
        let first: Vec<Vec3> = (0..128).map(|ray| ray_direction(ray, 128, 7, 0)).collect();
        let again: Vec<Vec3> = (0..128).map(|ray| ray_direction(ray, 128, 7, 0)).collect();
        assert_eq!(first, again);
        for update in 1..8 {
            for ray in 0..fixed {
                assert_eq!(ray_direction(ray, 128, 7, update), first[ray as usize]);
            }
            let turned = ray_direction(fixed, 128, 7, update);
            assert!((turned - first[fixed as usize]).length() > 1e-3);
        }
        assert!(
            first
                .iter()
                .all(|direction| (direction.length() - 1.0).abs() < 1e-4)
        );
        // Spread evenly: the mean of each set is near the centre of the
        // sphere.
        let (steady, turning) = first.split_at(fixed as usize);
        for set in [steady, turning] {
            #[expect(
                clippy::cast_precision_loss,
                reason = "a few hundred rays, which a float holds exactly"
            )]
            let mean: Vec3 = set.iter().copied().sum::<Vec3>() / set.len() as f32;
            assert!(mean.length() < 0.05, "{mean}");
        }
    }

    /// Thickness of the walls of `slab_rays`, in metres.
    const SLAB_THICKNESS: f32 = 0.2;

    /// How far a ray from `position` along unit `direction` goes among
    /// walls `SLAB_THICKNESS` thick, each the solid just below 0 along one
    /// axis of `axes`, as the trace pass says it: to the nearest face it
    /// meets, below zero when the face is the back of a wall, `reach` when
    /// it meets none.
    fn slab_distance(position: Vec3, direction: Vec3, axes: &[usize], reach: f32) -> f32 {
        let mut nearest = reach;
        let mut signed = reach;
        for &axis in axes {
            let (place, along) = (position[axis], direction[axis]);
            let met = if place > 0.0 {
                (along < 0.0).then(|| place / -along)
            } else if place > -SLAB_THICKNESS {
                Some(-if along > 0.0 {
                    -place / along
                } else {
                    (place + SLAB_THICKNESS) / -along
                })
            } else {
                (along > 0.0).then(|| (-SLAB_THICKNESS - place) / along)
            };
            if let Some(distance) = met.filter(|distance| distance.abs() < nearest) {
                nearest = distance.abs();
                signed = distance;
            }
        }
        signed
    }

    /// Where a probe whose point of the lattice is `point` stands, from
    /// that point, after each of `updates` updates among the walls of
    /// `axes`, its fixed rays cast from where it stood, and its state at
    /// the end.
    fn placements(point: Vec3, axes: &[usize], updates: u32) -> (Vec<Vec3>, u32) {
        const REACH: f32 = 1000.0;
        let fixed = fixed_ray_count(128);
        let mut offset = Vec3::ZERO;
        let mut state = PROBE_WAITING;
        let mut offsets = Vec::new();
        for update in 0..updates {
            let rays: Vec<ProbeRay> = (0..fixed)
                .map(|ray| {
                    let direction = ray_direction(ray, 128, 7, update);
                    ProbeRay {
                        direction,
                        distance: slab_distance(point + offset, direction, axes, REACH),
                    }
                })
                .collect();
            let placed = relocated(offset, &rays, 1.0, REACH);
            offset = placed.offset;
            state = placed.state;
            offsets.push(offset);
        }
        (offsets, state)
    }

    #[test]
    fn a_probe_near_a_surface_or_inside_a_wall_finds_its_place_and_keeps_it() {
        const UPDATES: u32 = 32;
        const KEPT: usize = 16;
        // Most a settled probe moves in one update, in metres: it glides to
        // its place, each step shorter than the one before, rather than
        // being pushed another way at each update.
        const SETTLED_STEP: f32 = 1e-3;
        let stays = |offsets: &[Vec3]| {
            offsets[offsets.len() - KEPT - 1..]
                .windows(2)
                .all(|pair| (pair[1] - pair[0]).length() < SETTLED_STEP)
        };
        // 3 cm from a floor and from a wall, in their corner: it moves away
        // and stays.
        let (offsets, state) = placements(Vec3::new(0.03, 0.5, 0.03), &[0, 2], UPDATES);
        assert_eq!(state, PROBE_ACTIVE);
        assert!(offsets[0].length() > 0.0, "{offsets:?}");
        assert!(stays(&offsets), "{offsets:?}");
        // 5 cm deep in a floor: it moves out above it, turns on and stays.
        let (offsets, state) = placements(Vec3::new(0.5, 0.5, -0.05), &[2], UPDATES);
        assert_eq!(state, PROBE_ACTIVE);
        assert!(offsets[offsets.len() - 1].z > 0.05, "{offsets:?}");
        assert!(stays(&offsets), "{offsets:?}");
    }

    #[test]
    fn the_reflection_of_the_sky_darkens_with_the_light_the_probes_find() {
        let sky = Vec3::new(1.0, 1.2, 1.5);
        assert!((sky_share(sky, sky) - 1.0).abs() < TOLERANCE);
        assert!((sky_share(sky * 0.1, sky) - 0.1).abs() < TOLERANCE);
        assert!((sky_share(sky * 3.0, sky) - 1.0).abs() < TOLERANCE);
        assert!((sky_share(Vec3::ONE, Vec3::ZERO) - 1.0).abs() < TOLERANCE);
    }

    #[test]
    fn the_maps_of_what_a_probe_sees_hold_a_light_as_it_is_or_a_step_away() {
        // A light the format holds exactly is never moved by chance.
        let exact = Vec3::new(1.5, 1024.0, 0.75);
        for chance in [0.0, 0.5, 0.999] {
            assert_eq!(kept_light(exact, Vec3::splat(chance)), exact);
        }
        // Any other goes to one of its two neighbours, by chance.
        let light = Vec3::splat(100.4);
        assert_eq!(
            kept_light(light, Vec3::ZERO),
            Vec3::new(100.0, 100.0, 100.0)
        );
        assert_eq!(
            kept_light(light, Vec3::splat(0.9)),
            Vec3::new(101.0, 101.0, 102.0)
        );
        // The darkest fall on the even steps under the least exponent.
        assert_eq!(kept_light(Vec3::splat(1e-9), Vec3::ZERO), Vec3::ZERO);
    }

    #[test]
    fn a_light_too_bright_for_the_maps_is_held_and_keeps_its_colour() {
        let sunlit = Vec3::new(4.0, 2.0, 1.0) * MAX_SEEN_LIGHT;
        let kept = kept_light(sunlit, Vec3::splat(0.999));
        assert_eq!(kept, Vec3::new(1.0, 0.5, 0.25) * MAX_SEEN_LIGHT);
    }

    #[test]
    fn a_small_share_of_a_new_light_reaches_the_maps_whole_on_the_whole() {
        const UPDATES: u32 = 4000;
        const SHARE: f32 = 0.02;
        for target in [0.3, 100.4, 2000.0] {
            let (mut light, mut open_sky) = (Vec3::ZERO, 0.0);
            let (mut light_sum, mut sky_sum) = (Vec3::ZERO, 0.0);
            for update in 0..UPDATES {
                let chance = mixed_bits(update);
                let second = mixed_bits(chance);
                let third = mixed_bits(second);
                let chances = Vec3::new(unit_share(chance), unit_share(second), unit_share(third));
                light = kept_light(light.lerp(Vec3::splat(target), SHARE), chances);
                open_sky = kept_open_sky(open_sky + (0.3 - open_sky) * SHARE, chances.x);
                if update >= UPDATES / 2 {
                    light_sum += light;
                    sky_sum += open_sky;
                }
            }
            #[expect(clippy::cast_precision_loss, reason = "a small count")]
            let mean = 2.0 / UPDATES as f32;
            let light = light_sum * mean / target;
            assert!((light - Vec3::ONE).abs().max_element() < 0.02, "{light}");
            assert!((sky_sum * mean - 0.3).abs() < 0.01, "{}", sky_sum * mean);
        }
    }

    #[test]
    fn a_texel_no_ray_passes_near_keeps_what_it_holds() {
        const RAYS: u16 = 96;
        let usual = f32::from(RAYS) / (2.0 * (DISTANCE_SHARPNESS + 1.0));
        assert!(texel_share(0.1, 0.0, RAYS).abs() < TOLERANCE);
        assert!((texel_share(0.1, usual, RAYS) - 0.1).abs() < TOLERANCE);
        assert!(texel_share(0.1, usual * 3.0, RAYS) < 0.3);
        assert!((texel_share(1.0, usual, RAYS) - 1.0).abs() < TOLERANCE);
    }

    #[test]
    fn a_surface_never_reads_the_probes_along_its_own_plane() {
        let normal = Vec3::Z;
        let steep = Vec3::new(1.0, 0.0, 1.0).normalize();
        assert!((lifted_reflection(steep, normal) - steep).length() < TOLERANCE);
        let lifted = lifted_reflection(Vec3::X, normal);
        assert!(lifted.z > LEAST_REFLECTION_COSINE * 0.9, "{lifted}");
    }

    #[test]
    fn under_the_open_sky_a_surface_reflects_the_sky_whatever_its_roughness() {
        let (sky, sky_light) = (Vec3::new(800.0, 1000.0, 1500.0), Vec3::splat(900.0));
        let outdoors = ReflectedLight {
            seen: Vec3::ZERO,
            open_sky: 1.0,
            wide: sky_light,
            wide_sky: 1.0,
        };
        for roughness in [0.0, 0.3, 0.5, 0.7, 1.0] {
            let light = reflected(&outdoors, roughness, sky, sky_light);
            assert!((light - sky).length() < 0.01, "{light} at {roughness}");
        }
    }

    #[test]
    fn in_a_closed_room_the_sky_is_not_reflected_and_every_roughness_is_as_bright() {
        let room = Vec3::new(10.0, 8.0, 5.0);
        let sky = Vec3::splat(5000.0);
        for light in [Vec3::ZERO, room] {
            let inside = ReflectedLight {
                seen: light,
                open_sky: 0.0,
                wide: light,
                wide_sky: 0.0,
            };
            for roughness in [0.0, 0.3, 0.5, 0.7, 1.0] {
                let reflection = reflected(&inside, roughness, sky, sky * 0.5);
                assert!((reflection - light).length() < 1e-3, "{reflection}");
            }
        }
    }

    #[test]
    fn a_sky_darker_that_way_than_around_never_makes_a_reflection_negative() {
        let probes = ReflectedLight {
            seen: Vec3::ZERO,
            open_sky: 0.0,
            wide: Vec3::splat(1.0),
            wide_sky: 1.0,
        };
        assert_eq!(
            reflected(&probes, 1.0, Vec3::ZERO, Vec3::splat(100.0)),
            Vec3::ZERO
        );
    }

    #[test]
    fn what_shines_brighter_than_paper_in_the_sun_is_held_and_keeps_its_colour() {
        let screen = Vec3::new(300.0, 200.0, 100.0);
        assert_eq!(held_emission(screen), screen);
        let filament = held_emission(Vec3::new(4.0, 2.0, 1.0) * MAX_BOUNCED_EMISSION);
        let expected = Vec3::new(1.0, 0.5, 0.25) * MAX_BOUNCED_EMISSION;
        assert!((filament - expected).length() < 0.1, "{filament}");
    }

    #[test]
    fn the_tiles_of_the_probes_of_a_layer_lie_side_by_side() {
        let probes = [24, 24, 12];
        let (origin, layer) =
            tile_origin(2, 24 * 24 * 5 + 24 * 3 + 7, probes, PROBE_IRRADIANCE_SIDE);
        assert_eq!(origin, [7 * IRRADIANCE_TILE, 3 * IRRADIANCE_TILE]);
        assert_eq!(layer, 2 * 12 + 5);
    }

    #[test]
    fn the_passes_are_given_the_settings() {
        let settings = settings();
        let origins = [[1, 2, 3], [4, 5, 6], [7, 8, 9], [-1, -2, -3]];
        let samples = [ProbeSample {
            position: Vec3::new(1.0, 2.0, 3.0),
            normal: Vec3::Z,
        }];
        let values = probe_uniforms(
            &settings,
            &origins,
            (Vec3::new(520.0, 0.0, 0.0), Vec3::new(512.0, 0.0, 0.0), 12.5),
            (3906, 5),
            &samples,
        );
        let near = |values: [f32; 4], expected: [f32; 4]| {
            values
                .iter()
                .zip(expected)
                .all(|(value, expected)| (value - expected).abs() < TOLERANCE)
        };
        assert!(near(values.grid_origins[3], [-1.0, -2.0, -3.0, 27.0]));
        assert!(near(values.anchor, [512.0, 0.0, 0.0, 1000.0]));
        assert!(near(values.biases, [0.2, 0.2, 1.0, SETTLE_SHARE]));
        assert_eq!(
            (values.probes_x, values.probes_y, values.probes_z),
            (24, 24, 12)
        );
        assert_eq!(
            (
                values.grid_count,
                values.rays_per_probe,
                values.update_count
            ),
            (4, 128, 3906)
        );
        assert_eq!(
            values.flags,
            PROBES_ENABLED | PROBES_EMISSIVE | PROBES_REFLECTIONS
        );
        assert_eq!((values.sample_count, values.lamp_count), (1, 5));
        // Cells of 4 m around a camera 8 m east of the anchor.
        assert!(near(values.lamp_grids[0], [-14.0, -16.0, -4.0, 4.0]));
        assert!(near(values.sample_normals[0], [0.0, 0.0, 1.0, 0.0]));
        assert!((values.now - 12.5).abs() < TOLERANCE);
        let settling = IndirectLightSettings {
            enabled: false,
            settles: true,
            sources: ProbeSources {
                lamps: false,
                emissive: false,
            },
            reflections: false,
            ..settings
        };
        assert_eq!(
            probe_uniforms(
                &settling,
                &origins,
                (Vec3::ZERO, Vec3::ZERO, 0.0),
                (0, 0),
                &[]
            )
            .flags,
            PROBES_SETTLE
        );
    }
}
