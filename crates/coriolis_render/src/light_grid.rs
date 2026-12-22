//! The light grid: the picture cut into tiles of `LIGHT_TILE_PIXELS` pixels,
//! each cut into `LIGHT_GRID_SLICES` slices of depth that grow with the distance, as
//! Unreal's clustered light grid. In each frame that has point or spot
//! lights a compute pass lists, for every cell, the lights that may reach
//! it, the nearest first and at most `MAX_LIGHTS_PER_CELL`; the passes that light
//! surfaces then read only the lights of the cell of their pixel. A frame
//! without lights fills nothing and reads nothing.
//!
//! The first slice ends [`FIRST_SLICE_END`] ahead of the camera, the last starts
//! [`LAST_SLICE_START`] ahead and has no end; between them each slice is deeper
//! than the one before by the same ratio. A cell is bounded by planes: the
//! four sides of its tile, which pass through the camera, and the planes
//! across the view at the near and far depths of its slice. A light is
//! listed when its sphere of influence is on the inner side of none of them
//! by more than its radius and, for a spot, when its cone may reach the ball
//! around the cell. The test is conservative: a light that reaches a cell is
//! always listed, and one that passes just beyond a corner may be too.
//!
//! The graphics card applies these rules in `shaders/light_grid.slang` and
//! `shaders/light_culling.slang`. They are written here too, in the same terms, so
//! that they are tested without a graphics card. A change to one side is a
//! change to the other.

use std::collections::HashSet;
use std::sync::Arc;

use ash::vk;
use coriolis_core::math::{Mat4, Vec2, Vec3, Vec4};
use gpu_allocator::MemoryLocation;

use crate::buffer::Buffer;
use crate::cluster_pipeline::ClusterPipeline;
use crate::culling::Frustum;
use crate::error::RenderError;
use crate::gpu::Gpu;
use crate::interface::{
    LIGHT_CELL_WORDS, LIGHT_GRID_GROUP_SIZE, LIGHT_GRID_SLICES, LIGHT_IS_SPOT, LIGHT_TILE_PIXELS,
    LightRecord, MAX_VISIBLE_LIGHTS,
};
use crate::lights::{FrameLights, Light, LightKey, frame_lights, validate_lights};
use crate::pipeline::create_compute_pipeline;
use crate::projection::pixels_as_f32;

/// Compiled compute stage of `shaders/light_culling.slang`.
const GRID_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/light_grid.comp.spv"));

/// Depth ahead of the camera at which the first slice of the grid ends, in
/// metres: what is nearer, a weapon or a hand, shares one slice.
pub const FIRST_SLICE_END: f32 = 0.5;

/// Depth ahead of the camera at which the last slice of the grid starts, in
/// metres: beyond it, one slice reaches as far as the eye.
pub const LAST_SLICE_START: f32 = 1000.0;

/// Depth of the near plane in clip space: depth is reversed.
const NEAR_CLIP_DEPTH: f32 = 1.0;

/// Number of planes that bound a cell whose slice has a far end: the four
/// sides of its tile, then its near and far depths.
const CELL_PLANE_COUNT: usize = 6;

/// Number of corners of a tile, and of either end of a cell.
const TILE_CORNERS: usize = 4;

/// The stages that read the light grid once it is filled: the fragment
/// shaders of the lighting pass and of what is seen through.
const GRID_READERS: vk::PipelineStageFlags = vk::PipelineStageFlags::FRAGMENT_SHADER;

/// Number of slices that span each natural logarithm of depth between the
/// end of the first slice and the start of the last.
#[must_use]
pub fn slices_per_log() -> f32 {
    let inner_slices = LIGHT_GRID_SLICES - 2;
    #[expect(
        clippy::cast_precision_loss,
        reason = "a few dozen slices, which a float counts exactly"
    )]
    let inner_slices = inner_slices as f32;
    inner_slices / (LAST_SLICE_START / FIRST_SLICE_END).ln()
}

/// The slice of the grid at a depth ahead of the camera, in metres.
#[must_use]
pub fn slice_of_depth(depth: f32) -> u32 {
    if depth < FIRST_SLICE_END {
        return 0;
    }
    let steps = ((depth / FIRST_SLICE_END).ln() * slices_per_log()).floor();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a positive whole number of steps, kept below the number of slices"
    )]
    let steps = steps.min(f32::from(u16::MAX)) as u32;
    (1 + steps).min(LIGHT_GRID_SLICES - 1)
}

/// The depths ahead of the camera at which a slice starts and ends, in
/// metres; the last has no end.
#[must_use]
pub fn slice_depths(slice: u32) -> (f32, Option<f32>) {
    let start = |slice: u32| {
        if slice == 0 {
            0.0
        } else {
            #[expect(
                clippy::cast_precision_loss,
                reason = "a few dozen slices, which a float counts exactly"
            )]
            let steps = (slice - 1) as f32;
            FIRST_SLICE_END * (steps / slices_per_log()).exp()
        }
    };
    let end = (slice + 1 < LIGHT_GRID_SLICES).then(|| start(slice + 1));
    (start(slice), end)
}

/// How many tiles of the grid cover a picture across and down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LightGridSize {
    /// Tiles across.
    pub columns: u32,
    /// Tiles down.
    pub rows: u32,
}

impl LightGridSize {
    /// The tiles of a picture of `width` by `height` pixels, the last of a
    /// row or a column cut by its edge.
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            columns: width.div_ceil(LIGHT_TILE_PIXELS),
            rows: height.div_ceil(LIGHT_TILE_PIXELS),
        }
    }

    /// Number of cells of the grid.
    #[must_use]
    pub fn cell_count(self) -> u32 {
        self.columns * self.rows * LIGHT_GRID_SLICES
    }

    /// The place of a cell among the cells: row by row, then slice by slice.
    #[must_use]
    pub fn cell(self, column: u32, row: u32, slice: u32) -> u32 {
        (slice * self.rows + row) * self.columns + column
    }

    /// The tile and the slice of a cell, from its place.
    #[must_use]
    pub fn cell_place(self, cell: u32) -> (u32, u32, u32) {
        let tiles = self.columns * self.rows;
        (
            cell % self.columns,
            (cell / self.columns) % self.rows,
            cell / tiles,
        )
    }

    /// The size of the grid in graphics memory, in bytes.
    fn bytes(self) -> usize {
        self.cell_count() as usize * LIGHT_CELL_WORDS as usize * size_of::<u32>()
    }
}

/// The view a grid is laid over: what takes positions relative to the
/// camera to clip space and back, the way the camera looks, and the size of
/// the picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GridView {
    /// Takes a position relative to the camera, in the axes of the world,
    /// to clip space.
    pub clip_from_camera_relative: Mat4,
    /// Unit vector the camera looks along.
    pub forward: Vec3,
    /// Width of the picture, in pixels.
    pub width: u32,
    /// Height of the picture, in pixels.
    pub height: u32,
}

/// The planes that bound a cell of the grid, each a unit vector that points
/// inside then the distance of the camera from it, and, for a cell whose
/// slice ends, a ball around it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellBounds {
    planes: [Vec4; CELL_PLANE_COUNT],
    /// How many of `planes` bound the cell: all, or all but the far one.
    plane_count: usize,
    /// The centre and the radius of a ball around the cell.
    ball: Option<(Vec3, f32)>,
}

impl GridView {
    /// The direction from the camera through a point of the picture, in
    /// pixels from its top left corner, scaled to lie one metre ahead.
    fn direction_through(&self, pixel: Vec2) -> Vec3 {
        let ndc = pixel / self.size() * 2.0 - Vec2::ONE;
        let point = self.clip_from_camera_relative.inverse()
            * Vec4::new(ndc.x, ndc.y, NEAR_CLIP_DEPTH, 1.0);
        let on_near = point.truncate() / point.w;
        on_near / on_near.dot(self.forward)
    }

    /// The bounds of a cell of a grid of `size`, as the pass that fills
    /// the grid works them out.
    #[must_use]
    pub fn cell_bounds(&self, size: LightGridSize, cell: u32) -> CellBounds {
        let (column, row, slice) = size.cell_place(cell);
        let left = column * LIGHT_TILE_PIXELS;
        let top = row * LIGHT_TILE_PIXELS;
        let right = (left + LIGHT_TILE_PIXELS).min(self.width);
        let bottom = (top + LIGHT_TILE_PIXELS).min(self.height);
        let corners = [(left, top), (right, top), (right, bottom), (left, bottom)]
            .map(|(x, y)| self.direction_through(Vec2::new(pixels_as_f32(x), pixels_as_f32(y))));
        let middle: Vec3 = corners.iter().sum();
        let mut planes = [Vec4::ZERO; CELL_PLANE_COUNT];
        for (side, plane) in planes.iter_mut().take(TILE_CORNERS).enumerate() {
            let normal = corners[side]
                .cross(corners[(side + 1) % TILE_CORNERS])
                .normalize_or_zero();
            let inward = if normal.dot(middle) < 0.0 {
                -normal
            } else {
                normal
            };
            *plane = inward.extend(0.0);
        }
        let (near, far) = slice_depths(slice);
        planes[TILE_CORNERS] = self.forward.extend(-near);
        let Some(far) = far else {
            return CellBounds {
                planes,
                plane_count: CELL_PLANE_COUNT - 1,
                ball: None,
            };
        };
        planes[TILE_CORNERS + 1] = (-self.forward).extend(far);
        let ends = corners
            .iter()
            .flat_map(|corner| [*corner * near, *corner * far]);
        #[expect(
            clippy::cast_precision_loss,
            reason = "the eight corners of a cell, which a float counts exactly"
        )]
        let centre = ends.clone().sum::<Vec3>() / (2 * TILE_CORNERS) as f32;
        let radius = ends.map(|end| end.distance(centre)).fold(0.0_f32, f32::max);
        CellBounds {
            planes,
            plane_count: CELL_PLANE_COUNT,
            ball: Some((centre, radius)),
        }
    }

    /// The cell of a grid of `size` that holds a position relative to the
    /// camera, as the passes that light surfaces find it; none when the
    /// position is out of the picture or behind the camera.
    #[must_use]
    pub fn cell_of(&self, size: LightGridSize, relative: Vec3) -> Option<u32> {
        let clip = self.clip_from_camera_relative * relative.extend(1.0);
        if clip.w <= 0.0 {
            return None;
        }
        let ndc = clip.truncate() / clip.w;
        if ndc.z > NEAR_CLIP_DEPTH {
            return None;
        }
        let pixel = (Vec2::new(ndc.x, ndc.y) + Vec2::ONE) * 0.5 * self.size();
        let tile = pixels_as_f32(LIGHT_TILE_PIXELS);
        let (column, row) = (pixel.x / tile, pixel.y / tile);
        let inside = |value: f32, count: u32| value >= 0.0 && value < pixels_as_f32(count);
        if !inside(column, size.columns) || !inside(row, size.rows) {
            return None;
        }
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a positive place within the grid, checked just above"
        )]
        let (column, row) = (column as u32, row as u32);
        Some(size.cell(column, row, slice_of_depth(relative.dot(self.forward))))
    }

    /// The size of the picture, in pixels.
    fn size(&self) -> Vec2 {
        Vec2::new(pixels_as_f32(self.width), pixels_as_f32(self.height))
    }
}

/// Whether the grid of a camera at `camera` lists `light` in the cell of
/// `bounds`, as the pass that fills it judges.
#[must_use]
pub fn touches(light: &Light, camera: Vec3, bounds: &CellBounds) -> bool {
    record_touches(&light.record(camera), bounds)
}

/// Whether the grid lists `light` in the cell of `bounds`: its sphere of
/// influence is not beyond any plane of the cell by more than its radius,
/// and for a spot its cone may reach the ball around the cell.
fn record_touches(light: &LightRecord, bounds: &CellBounds) -> bool {
    let [x, y, z, radius] = light.position_radius;
    let centre = Vec3::new(x, y, z);
    let inside = bounds.planes[..bounds.plane_count]
        .iter()
        .all(|plane| plane.truncate().dot(centre) + plane.w >= -radius);
    if !inside || light.flags & LIGHT_IS_SPOT == 0 {
        return inside;
    }
    bounds
        .ball
        .is_none_or(|(ball, ball_radius)| !cone_misses(light, ball, ball_radius))
}

/// Whether the cone of a spot, cut at its radius, misses a ball, after
/// Bart Wronski's "Cull that cone!" (2017).
pub(crate) fn cone_misses(light: &LightRecord, ball: Vec3, ball_radius: f32) -> bool {
    let [x, y, z, range] = light.position_radius;
    let [dx, dy, dz, cos_outer] = light.direction_cone;
    let sin_outer = (1.0 - cos_outer * cos_outer).max(0.0).sqrt();
    let offset = ball - Vec3::new(x, y, z);
    let along = offset.dot(Vec3::new(dx, dy, dz));
    let across = (offset.length_squared() - along * along).max(0.0).sqrt();
    let beside = cos_outer * across - along * sin_outer > ball_radius;
    let beyond = along > ball_radius + range;
    let behind = along < -ball_radius;
    beside || beyond || behind
}

/// The light grid of every frame in flight, and the pass that fills it.
pub(crate) struct LightGrid {
    gpu: Arc<Gpu>,
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
    /// The lights of each frame in flight, which the CPU writes.
    lights: Vec<Buffer>,
    /// The cells of each frame in flight, once there is a picture.
    cells: Vec<Buffer>,
    /// The size of the grid, once there is a picture.
    size: Option<LightGridSize>,
    /// The immobile lights, as last given.
    immobile: Vec<Light>,
    /// Their keys, which no moving light may take.
    immobile_keys: HashSet<LightKey>,
}

impl LightGrid {
    /// Builds the pass, which reads the frame set of `pipeline`, and the
    /// lights of each frame in flight, which it points `frame_sets` to.
    pub(crate) fn new(
        gpu: &Arc<Gpu>,
        pipeline: &ClusterPipeline,
        frame_sets: &[vk::DescriptorSet],
    ) -> Result<Self, RenderError> {
        let mut grid = Self {
            gpu: Arc::clone(gpu),
            layout: vk::PipelineLayout::null(),
            pipeline: vk::Pipeline::null(),
            lights: Vec::with_capacity(frame_sets.len()),
            cells: Vec::new(),
            size: None,
            immobile: Vec::new(),
            immobile_keys: HashSet::new(),
        };
        let set_layouts = [pipeline.frame_set_layout()];
        let layout_info = vk::PipelineLayoutCreateInfo::default().set_layouts(&set_layouts);
        // SAFETY: the device is alive and the set layout belongs to it.
        grid.layout = unsafe { gpu.device.create_pipeline_layout(&layout_info, None)? };
        grid.pipeline = create_compute_pipeline(gpu, grid.layout, GRID_SHADER)?;
        for set in frame_sets {
            let lights = Buffer::cpu_writable(
                gpu,
                "frame lights",
                MAX_VISIBLE_LIGHTS as usize * size_of::<LightRecord>(),
                vk::BufferUsageFlags::STORAGE_BUFFER,
            )?;
            pipeline.write_lights(*set, lights.handle());
            grid.lights.push(lights);
        }
        Ok(grid)
    }

    /// Makes the grids of every frame in flight fit a picture of `extent`
    /// and points `frame_sets` to them. No frame may still be drawing.
    pub(crate) fn resize(
        &mut self,
        extent: vk::Extent2D,
        pipeline: &ClusterPipeline,
        frame_sets: &[vk::DescriptorSet],
    ) -> Result<(), RenderError> {
        let size = LightGridSize::new(extent.width, extent.height);
        // The old grids are released before the new ones are made.
        self.cells.clear();
        self.size = None;
        for set in frame_sets {
            let cells = Buffer::new(
                &self.gpu,
                "light grid",
                size.bytes(),
                vk::BufferUsageFlags::STORAGE_BUFFER,
                MemoryLocation::GpuOnly,
            )?;
            pipeline.write_light_grid(*set, cells.handle());
            self.cells.push(cells);
        }
        self.size = Some(size);
        Ok(())
    }

    /// Takes the immobile lights, once they are found sound.
    ///
    /// # Errors
    ///
    /// Fails when a light holds a value that cannot be drawn, or when two
    /// share a key; the lights are then left as they were.
    pub(crate) fn set_immobile(&mut self, lights: &[Light]) -> Result<(), RenderError> {
        self.immobile_keys = validate_lights(lights, &HashSet::new())?;
        self.immobile = lights.to_vec();
        Ok(())
    }

    /// Checks the moving lights of a frame: sound, and with keys of their
    /// own.
    ///
    /// # Errors
    ///
    /// Fails when a light holds a value that cannot be drawn, or when its key
    /// is another light's.
    pub(crate) fn check_moving(&self, moving: &[Light]) -> Result<(), RenderError> {
        validate_lights(moving, &self.immobile_keys).map(drop)
    }

    /// The immobile lights, as last given.
    pub(crate) fn immobile(&self) -> &[Light] {
        &self.immobile
    }

    /// The lights of a frame, the immobile ones and `moving`, that
    /// `frustum` sees from a camera at `camera`, nearest first, with the
    /// figures of the frame's lights.
    pub(crate) fn seen(&self, moving: &[Light], camera: Vec3, frustum: &Frustum) -> FrameLights {
        frame_lights(&self.immobile, moving, camera, frustum)
    }

    /// Writes `records`, the lights of the frame of `slot`, and says how
    /// many they are. The GPU must be done with the slot's last frame.
    pub(crate) fn write(
        &mut self,
        slot: usize,
        records: &[LightRecord],
    ) -> Result<u32, RenderError> {
        let count = u32::try_from(records.len()).map_err(|_| RenderError::ResourceTooLarge)?;
        self.lights
            .get_mut(slot)
            .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?
            .write(bytemuck::cast_slice(records))?;
        Ok(count)
    }

    /// Records the pass that fills the grid of the frame whose set is
    /// `frame_set`, which holds `light_count` lights, outside a rendering
    /// scope, after the counters of the frame are cleared; nothing when it
    /// holds none.
    pub(crate) fn record(
        &self,
        commands: vk::CommandBuffer,
        frame_set: vk::DescriptorSet,
        light_count: u32,
    ) {
        let Some(size) = self.size.filter(|_| light_count > 0) else {
            return;
        };
        let device = &self.gpu.device;
        // SAFETY: the command buffer is being recorded outside a rendering
        // scope, the set follows the layout of the pipeline, whose objects
        // belong to this device, and the barrier makes the passes that light
        // surfaces wait for the grid.
        unsafe {
            device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::COMPUTE, self.pipeline);
            device.cmd_bind_descriptor_sets(
                commands,
                vk::PipelineBindPoint::COMPUTE,
                self.layout,
                0,
                &[frame_set],
                &[],
            );
            device.cmd_dispatch(
                commands,
                size.cell_count().div_ceil(LIGHT_GRID_GROUP_SIZE),
                1,
                1,
            );
            device.cmd_pipeline_barrier(
                commands,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                GRID_READERS,
                vk::DependencyFlags::empty(),
                &[vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                    .dst_access_mask(vk::AccessFlags::SHADER_READ)],
                &[],
                &[],
            );
        }
    }
}

impl Drop for LightGrid {
    fn drop(&mut self) {
        let device = &self.gpu.device;
        // SAFETY: both objects belong to this device, destroying null
        // handles is allowed, and the renderer waits for the device to be
        // idle before dropping resources. The buffers drop themselves
        // afterwards.
        unsafe {
            device.destroy_pipeline(self.pipeline, None);
            device.destroy_pipeline_layout(self.layout, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use coriolis_core::math::{WORLD_FORWARD, WORLD_RIGHT, WORLD_UP};

    use super::*;
    use crate::interface::{LIGHT_CELL_WORDS, MAX_LIGHTS_PER_CELL};
    use crate::lights::Light;
    use crate::lights::{LightKey, LightShadow, LightShape};
    use crate::projection::{clip_from_view, view_from_camera_relative_world};

    const WIDTH: u32 = 1920;
    const HEIGHT: u32 = 1080;

    fn view(forward: Vec3) -> GridView {
        GridView {
            clip_from_camera_relative: clip_from_view(FRAC_PI_2 * 0.8, 16.0 / 9.0, 0.05)
                * view_from_camera_relative_world(forward),
            forward,
            width: WIDTH,
            height: HEIGHT,
        }
    }

    /// A value from 0 to 1 that changes from one place to the next without
    /// a pattern, the same from run to run.
    fn scattered(place: u32) -> f32 {
        let hashed = place
            .wrapping_mul(0x9E37_79B9)
            .rotate_left(13)
            .wrapping_mul(0x85EB_CA6B);
        #[expect(clippy::cast_precision_loss, reason = "the top bits of a hash")]
        let value = (hashed >> 8) as f32 / (1 << 24) as f32;
        value
    }

    fn light(shape: LightShape, position: Vec3, direction: Vec3, radius: f32) -> Light {
        Light {
            shape,
            position,
            direction,
            colour: Vec3::ONE,
            intensity: 1000.0,
            attenuation_radius: radius,
            shadow: LightShadow::None,
            key: LightKey(0),
        }
    }

    /// The cells of a grid of `size` over `view` that list `light`, for a
    /// camera at `camera`.
    fn listing(view: &GridView, size: LightGridSize, light: &Light, camera: Vec3) -> Vec<u32> {
        (0..size.cell_count())
            .filter(|cell| touches(light, camera, &view.cell_bounds(size, *cell)))
            .collect()
    }

    #[test]
    fn a_cell_of_the_shaders_is_a_count_then_a_place_per_light() {
        assert_eq!(size_of::<LightRecord>(), 64);
        let size = LightGridSize::new(WIDTH, HEIGHT);
        assert_eq!((size.columns, size.rows), (30, 17));
        assert_eq!(
            size.bytes(),
            30 * 17 * LIGHT_GRID_SLICES as usize * (1 + MAX_LIGHTS_PER_CELL as usize) * 4
        );
        assert_eq!(LIGHT_CELL_WORDS, MAX_LIGHTS_PER_CELL + 1);
        for cell in [0, 1, 29, 30, 509, 510, size.cell_count() - 1] {
            let (column, row, slice) = size.cell_place(cell);
            assert_eq!(size.cell(column, row, slice), cell);
        }
    }

    #[test]
    fn the_slices_cover_every_depth_and_grow_with_it() {
        assert_eq!(slice_of_depth(0.0), 0);
        assert_eq!(slice_of_depth(FIRST_SLICE_END * 0.99), 0);
        assert_eq!(slice_of_depth(FIRST_SLICE_END * 1.01), 1);
        assert_eq!(
            slice_of_depth(LAST_SLICE_START * 1.01),
            LIGHT_GRID_SLICES - 1
        );
        assert_eq!(slice_of_depth(1e9), LIGHT_GRID_SLICES - 1);
        assert_eq!(slice_depths(0), (0.0, Some(FIRST_SLICE_END)));
        let (last_start, last_end) = slice_depths(LIGHT_GRID_SLICES - 1);
        assert!((last_start / LAST_SLICE_START - 1.0).abs() < 1e-4);
        assert_eq!(last_end, None);
        let mut previous_depth = 0.0;
        for slice in 0..LIGHT_GRID_SLICES {
            let (start, end) = slice_depths(slice);
            assert!(
                (start - previous_depth).abs() <= previous_depth * 1e-6,
                "slices follow one another"
            );
            let end = end.unwrap_or(start * 2.0);
            assert!(end > start);
            assert_eq!(slice_of_depth((start + end) * 0.5), slice);
            previous_depth = end;
        }
    }

    #[test]
    fn the_grid_lists_every_light_in_every_cell_it_reaches() {
        let camera = Vec3::new(120.0, -40.0, 1.7);
        let forwards = [
            WORLD_FORWARD,
            (WORLD_FORWARD + WORLD_RIGHT * 0.7 - WORLD_UP * 0.3).normalize(),
        ];
        let size = LightGridSize::new(WIDTH, HEIGHT);
        let mut checked = 0;
        for forward in forwards {
            let view = view(forward);
            for place in 0..60 {
                // Lights around the view, near and far, points and spots
                // pointing anywhere.
                let ahead = 0.3 + 80.0 * scattered(place * 7).powi(2);
                let offset = forward * ahead
                    + WORLD_RIGHT * (scattered(place * 7 + 1) - 0.5) * ahead * 2.0
                    + WORLD_UP * (scattered(place * 7 + 2) - 0.5) * ahead;
                let radius = 0.5 + 15.0 * scattered(place * 7 + 3);
                let direction = Vec3::new(
                    scattered(place * 7 + 4) - 0.5,
                    scattered(place * 7 + 5) - 0.5,
                    scattered(place * 7 + 6) - 0.5,
                )
                .normalize();
                let shape = if place % 2 == 0 {
                    LightShape::Point
                } else {
                    LightShape::Spot {
                        inner_angle: 0.1,
                        outer_angle: 0.2 + 1.2 * scattered(place * 11),
                    }
                };
                let light = light(shape, camera + offset, direction, radius);
                // Points of its sphere it lights, wherever they show.
                for sample in 0..400 {
                    let seed = place * 1000 + sample * 3;
                    let within = Vec3::new(
                        scattered(seed) * 2.0 - 1.0,
                        scattered(seed + 1) * 2.0 - 1.0,
                        scattered(seed + 2) * 2.0 - 1.0,
                    ) * radius;
                    let point = light.position + within;
                    if light.illuminance_at(point) == Vec3::ZERO {
                        continue;
                    }
                    let Some(cell) = view.cell_of(size, point - camera) else {
                        continue;
                    };
                    assert!(
                        touches(&light, camera, &view.cell_bounds(size, cell)),
                        "light {place} misses cell {cell:?} of {:?} which it lights",
                        size.cell_place(cell)
                    );
                    checked += 1;
                }
            }
        }
        assert!(checked > 5000, "{checked}");
    }

    #[test]
    fn a_light_out_of_view_lands_in_no_cell() {
        let camera = Vec3::new(10.0, 20.0, 1.7);
        let view = view(WORLD_FORWARD);
        let size = LightGridSize::new(WIDTH, HEIGHT);
        let point =
            |offset: Vec3, radius| light(LightShape::Point, camera + offset, Vec3::ZERO, radius);
        for outside in [
            // Behind the camera.
            point(-WORLD_FORWARD * 6.0, 5.0),
            // Far to the left and to the right, and high above.
            point(WORLD_FORWARD * 10.0 - WORLD_RIGHT * 40.0, 5.0),
            point(WORLD_FORWARD * 10.0 + WORLD_RIGHT * 40.0, 5.0),
            point(WORLD_FORWARD * 10.0 + WORLD_UP * 30.0, 5.0),
        ] {
            assert!(listing(&view, size, &outside, camera).is_empty());
        }
        // A light in view is listed, in the slices around its depth only.
        let inside = point(WORLD_FORWARD * 10.0, 1.0);
        let cells = listing(&view, size, &inside, camera);
        assert!(!cells.is_empty());
        for cell in cells {
            let (_, _, slice) = size.cell_place(cell);
            let (start, end) = slice_depths(slice);
            assert!(start <= 11.0 && end.is_none_or(|end| end >= 9.0));
        }
    }

    #[test]
    fn a_spot_is_listed_only_where_its_cone_reaches() {
        let camera = Vec3::ZERO;
        let view = view(WORLD_FORWARD);
        let size = LightGridSize::new(WIDTH, HEIGHT);
        // A narrow spot ahead, pointing up: the cells below it are left out.
        let spot = light(
            LightShape::Spot {
                inner_angle: 0.1,
                outer_angle: 0.2,
            },
            WORLD_FORWARD * 10.0,
            WORLD_UP,
            8.0,
        );
        let ball = light(LightShape::Point, WORLD_FORWARD * 10.0, Vec3::ZERO, 8.0);
        let spot_cells = listing(&view, size, &spot, camera);
        let ball_cells = listing(&view, size, &ball, camera);
        assert!(!spot_cells.is_empty());
        assert!(spot_cells.len() * 2 < ball_cells.len());
        let below_centre = |cell: &u32| size.cell_place(*cell).1 >= size.rows / 2 + 2;
        assert!(ball_cells.iter().any(below_centre));
        assert!(!spot_cells.iter().any(below_centre));
    }
}
