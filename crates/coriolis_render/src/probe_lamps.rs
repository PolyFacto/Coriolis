//! The point and spot lights that bounce through the probes of indirect
//! light. A probe ray meets surfaces all around, behind the camera too, so
//! these lights are not those of the frame, which the camera sees: every
//! light that shines around the camera is kept, the nearest first, at most
//! [`MAX_BOUNCING_LAMPS`], placed relative to the anchor of the scene the
//! rays meet.
//!
//! Nested grids of cells laid over the world around the camera list, in
//! every frame that has such lights, those that may reach each cell, so
//! that a ray reads only those of the finest cell it ends in. The test is
//! conservative: a light that reaches a cell is always listed, unless the
//! cell is full, which is counted. Beyond the last grid lamps do not bounce.
//!
//! Every light of the cell that reaches the surface a ray meets lights it,
//! a shadow ray each. Drawing one of them at random, for a single shadow
//! ray, cost as much on the district and made the light of a room among
//! lamps of several colours vary several times more from frame to frame.
//!
//! The graphics card applies these rules in `shaders/probe_lamps.slang` and
//! `shaders/probes.slang`. They are written here too, in the same terms, so
//! that they are tested without a graphics card. A change to one side is a
//! change to the other.

use std::sync::Arc;

use ash::vk;
use coriolis_core::math::Vec3;
use gpu_allocator::MemoryLocation;

use crate::buffer::Buffer;
use crate::error::RenderError;
use crate::gpu::Gpu;
use crate::interface::{
    LAMP_CELLS_ACROSS, LAMP_CELLS_HIGH, LAMP_GRID_COUNT, LIGHT_CELL_WORDS, LightRecord,
    MAX_PROBE_LAMPS,
};
use crate::lights::Light;
use crate::renderer::FRAMES_IN_FLIGHT;

/// Most lights that bounce in a frame: those around the camera beyond it,
/// the farthest, are left out and counted.
pub const MAX_BOUNCING_LAMPS: usize = MAX_PROBE_LAMPS as usize;

/// Number of grids of cells.
const GRID_COUNT: usize = LAMP_GRID_COUNT as usize;

/// Side of the cells of each grid, in metres, the finest first: 32 cells
/// across and 8 high cover 128 m by 32 m, the rooms and the street around
/// the camera, then 512 m and 2 km for what the coarse grids of probes see.
/// Each divides the distance between two anchors of the traced scene.
pub const LAMP_CELL_SIDES: [f32; GRID_COUNT] = [4.0, 16.0, 64.0];

/// Number of cells of a grid along each axis.
const CELL_COUNTS: [u32; 3] = [LAMP_CELLS_ACROSS, LAMP_CELLS_ACROSS, LAMP_CELLS_HIGH];

/// Number of cells of a grid.
const CELLS_PER_GRID: u32 = LAMP_CELLS_ACROSS * LAMP_CELLS_ACROSS * LAMP_CELLS_HIGH;

/// Number of cells of every grid.
pub(crate) const LAMP_CELL_COUNT: u32 = CELLS_PER_GRID * LAMP_GRID_COUNT;

/// Bytes of the cells of every grid.
const CELLS_BYTES: usize = LAMP_CELL_COUNT as usize * LIGHT_CELL_WORDS as usize * size_of::<u32>();

/// Bytes of the lights of a frame.
const LAMPS_BYTES: usize = MAX_BOUNCING_LAMPS * size_of::<LightRecord>();

/// The grids of cells of a frame: for each, its first cell, in whole cells
/// from the anchor, then the side of its cells, as the shaders read them.
pub(crate) type LampGrids = [[f32; 4]; GRID_COUNT];

/// The grids around a camera at `camera`, relative to the anchor, each
/// centred on it to the nearest cell.
pub(crate) fn lamp_grids(camera: Vec3) -> LampGrids {
    let half = Vec3::from_array(CELL_COUNTS.map(|count| f32::from(half_count(count))));
    LAMP_CELL_SIDES.map(|side| ((camera / side).round() - half).extend(side).to_array())
}

/// Half a number of cells along an axis.
fn half_count(count: u32) -> u16 {
    u16::try_from(count / 2).unwrap_or(u16::MAX)
}

/// The lowest and the highest corner of grid `grid`, relative to the anchor.
fn grid_box([x, y, z, side]: [f32; 4]) -> (Vec3, Vec3) {
    let low = Vec3::new(x, y, z) * side;
    let counts = Vec3::from_array(CELL_COUNTS.map(|count| 2.0 * f32::from(half_count(count))));
    (low, low + counts * side)
}

/// The lights of a frame that bounce, as the shaders read them.
pub(crate) struct BouncingLamps {
    /// The lights relative to the anchor, the nearest the camera first.
    pub(crate) records: Vec<LightRecord>,
    /// Lights around the camera beyond [`MAX_BOUNCING_LAMPS`], the
    /// farthest, which do not bounce.
    pub(crate) left_out: usize,
}

/// The lights of `lights` that shine and may reach a cell of the grids
/// around a camera at `camera`, placed relative to `anchor`, wherever the
/// camera looks.
pub(crate) fn bouncing_lamps<'a>(
    lights: impl Iterator<Item = &'a Light>,
    camera: Vec3,
    anchor: Vec3,
) -> BouncingLamps {
    let boxes = lamp_grids(camera - anchor).map(grid_box);
    let mut around: Vec<(f32, &Light)> = lights
        .filter(|light| light.intensity * light.colour.max_element() > 0.0)
        .filter(|light| {
            let centre = light.position - anchor;
            boxes.iter().any(|(low, high)| {
                centre.distance_squared(centre.clamp(*low, *high))
                    <= light.attenuation_radius * light.attenuation_radius
            })
        })
        .map(|light| (light.position.distance_squared(camera), light))
        .collect();
    around.sort_by(|(a, _), (b, _)| a.total_cmp(b));
    let left_out = around.len().saturating_sub(MAX_BOUNCING_LAMPS);
    BouncingLamps {
        records: around
            .iter()
            .take(MAX_BOUNCING_LAMPS)
            .map(|(_, light)| light.record(anchor))
            .collect(),
        left_out,
    }
}

/// The lights that bounce and the cells that list them, in graphics memory.
pub(crate) struct ProbeLamps {
    /// The lights of each frame in flight, which the CPU writes.
    lamps: Vec<Buffer>,
    /// The cells, filled anew by each frame that has such lights.
    cells: Buffer,
}

impl ProbeLamps {
    /// Room for the lights of every frame in flight and their cells.
    pub(crate) fn new(gpu: &Arc<Gpu>) -> Result<Self, RenderError> {
        let storage = vk::BufferUsageFlags::STORAGE_BUFFER;
        Ok(Self {
            lamps: (0..FRAMES_IN_FLIGHT)
                .map(|_| Buffer::cpu_writable(gpu, "bouncing lamps", LAMPS_BYTES, storage))
                .collect::<Result<_, _>>()?,
            cells: Buffer::new(
                gpu,
                "bouncing lamp cells",
                CELLS_BYTES,
                storage,
                MemoryLocation::GpuOnly,
            )?,
        })
    }

    /// Writes `records`, the lights of the frame of `slot`, and says how
    /// many they are. The GPU must be done with the slot's last frame.
    pub(crate) fn write(
        &mut self,
        slot: usize,
        records: &[LightRecord],
    ) -> Result<u32, RenderError> {
        if !records.is_empty() {
            self.lamps
                .get_mut(slot)
                .ok_or(RenderError::Vulkan(vk::Result::ERROR_UNKNOWN))?
                .write(bytemuck::cast_slice(records))?;
        }
        u32::try_from(records.len()).map_err(|_| RenderError::ResourceTooLarge)
    }

    /// The lights of the frame of each slot.
    pub(crate) fn lamps(&self) -> impl Iterator<Item = vk::Buffer> + '_ {
        self.lamps.iter().map(Buffer::handle)
    }

    /// The cells.
    pub(crate) fn cells(&self) -> vk::Buffer {
        self.cells.handle()
    }

    /// Graphics memory held, in bytes.
    pub(crate) fn bytes(&self) -> u64 {
        (CELLS_BYTES + LAMPS_BYTES * self.lamps.len()) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::{LIGHT_IS_SPOT, MAX_LIGHTS_PER_CELL};
    use crate::light_grid::cone_misses;
    use crate::light_shadows::LIGHT_SHADOW_NEAR;
    use crate::lights::{LightKey, LightShadow, LightShape};
    use crate::sky_occlusion::{mixed_bits, unit_share};

    const ANCHOR: Vec3 = Vec3::new(512.0, -512.0, 0.0);
    const CAMERA: Vec3 = Vec3::new(530.0, -500.0, 1.7);

    fn lamp(key: u64, position: Vec3, radius: f32) -> Light {
        Light {
            shape: LightShape::Point,
            position,
            direction: Vec3::ZERO,
            colour: Vec3::ONE,
            intensity: 100.0,
            attenuation_radius: radius,
            shadow: LightShadow::Cast,
            key: LightKey(key),
        }
    }

    fn spot(key: u64, position: Vec3, direction: Vec3) -> Light {
        Light {
            shape: LightShape::Spot {
                inner_angle: 0.2,
                outer_angle: 0.5,
            },
            direction,
            ..lamp(key, position, 12.0)
        }
    }

    /// The grid and the cell in it of the finest grid that holds `point`,
    /// relative to the anchor, as `lamp_cell` of the shader.
    fn lamp_cell(point: Vec3, grids: &LampGrids) -> Option<(usize, Vec3)> {
        let counts = Vec3::new(32.0, 32.0, 8.0);
        grids.iter().enumerate().find_map(|(grid, placed)| {
            let inside = (point / placed[3]).floor() - Vec3::new(placed[0], placed[1], placed[2]);
            (inside.cmpge(Vec3::ZERO).all() && inside.cmplt(counts).all()).then_some((grid, inside))
        })
    }

    /// Whether a cell lists `record`, as `may_reach` of the shader.
    fn may_reach(record: &LightRecord, low: Vec3, side: f32) -> bool {
        let [x, y, z, radius] = record.position_radius;
        let centre = Vec3::new(x, y, z);
        if centre.distance_squared(centre.clamp(low, low + Vec3::splat(side))) > radius * radius {
            return false;
        }
        record.flags & LIGHT_IS_SPOT == 0
            || !cone_misses(
                record,
                low + Vec3::splat(side * 0.5),
                side * 3.0_f32.sqrt() * 0.5,
            )
    }

    /// How far from a point something may stand in the light of a lamp, as
    /// `shadow_reach` of the shader.
    fn shadow_reach(record: &LightRecord, to_lamp: Vec3, distance: f32) -> f32 {
        let [x, y, z, _] = record.direction_cone;
        let ahead = if record.flags & LIGHT_IS_SPOT != 0 {
            (-to_lamp).dot(Vec3::new(x, y, z))
        } else {
            to_lamp.abs().max_element()
        };
        (distance - LIGHT_SHADOW_NEAR / ahead).max(0.0)
    }

    #[test]
    fn a_lamp_bounces_wherever_the_camera_looks_and_one_out_or_too_far_does_not() {
        let out = Light {
            intensity: 0.0,
            ..lamp(3, CAMERA, 10.0)
        };
        let lights = [
            lamp(1, CAMERA + Vec3::new(0.0, -60.0, 0.0), 10.0),
            lamp(2, CAMERA + Vec3::new(0.0, 5.0, 0.0), 10.0),
            out,
            lamp(4, CAMERA + Vec3::new(5000.0, 0.0, 0.0), 10.0),
        ];
        let around = bouncing_lamps(lights.iter(), CAMERA, ANCHOR);
        assert_eq!(around.left_out, 0);
        // The nearest first, relative to the anchor.
        let places: Vec<Vec3> = around
            .records
            .iter()
            .map(|record| Vec3::from_slice(&record.position_radius[..3]))
            .collect();
        assert_eq!(
            places,
            [lights[1].position - ANCHOR, lights[0].position - ANCHOR]
        );
    }

    #[test]
    fn the_farthest_lamps_beyond_the_limit_are_left_out_and_counted() {
        let lights: Vec<Light> = (0..MAX_BOUNCING_LAMPS + 7)
            .map(|place| {
                #[expect(clippy::cast_precision_loss, reason = "a small count")]
                let distance = place as f32 * 0.1;
                lamp(place as u64, CAMERA + Vec3::X * distance, 5.0)
            })
            .collect();
        let around = bouncing_lamps(lights.iter().rev(), CAMERA, ANCHOR);
        assert_eq!(around.records.len(), MAX_BOUNCING_LAMPS);
        assert_eq!(around.left_out, 7);
        let nearest = Vec3::from_slice(&around.records[0].position_radius[..3]);
        assert_eq!(nearest, CAMERA - ANCHOR);
    }

    #[test]
    fn a_point_is_found_in_the_finest_grid_that_holds_it() {
        let camera = CAMERA - ANCHOR;
        let grids = lamp_grids(camera);
        assert_eq!(lamp_cell(camera, &grids).unwrap().0, 0);
        let away = |distance| lamp_cell(camera + Vec3::X * distance, &grids).map(|cell| cell.0);
        assert_eq!(away(60.0), Some(0));
        assert_eq!(away(100.0), Some(1));
        assert_eq!(away(500.0), Some(2));
        assert_eq!(away(1100.0), None);
        // The cells stay where they are in the world as the camera moves.
        let moved = lamp_grids(camera + Vec3::splat(0.1));
        assert_eq!(moved, grids);
    }

    #[test]
    fn a_cell_lists_every_lamp_that_reaches_a_point_of_it() {
        let camera = CAMERA - ANCHOR;
        let grids = lamp_grids(camera);
        let lights = [
            lamp(1, CAMERA + Vec3::new(3.0, 2.0, 1.0), 7.0),
            lamp(2, CAMERA + Vec3::new(-80.0, 2.0, 1.0), 25.0),
            spot(3, CAMERA + Vec3::new(0.0, 0.0, 4.0), Vec3::NEG_Z),
            spot(
                4,
                CAMERA + Vec3::new(9.0, 0.0, 1.0),
                Vec3::new(0.6, 0.8, 0.0),
            ),
        ];
        let mut listed = [0; 4];
        for seed in 0..40_000_u32 {
            let along = |salt: u32| unit_share(mixed_bits(seed ^ mixed_bits(salt))) - 0.5;
            let point = camera + Vec3::new(along(1) * 220.0, along(2) * 60.0, along(3) * 20.0);
            let (grid, cell) = lamp_cell(point, &grids).unwrap();
            let [x, y, z, side] = grids[grid];
            let low = (Vec3::new(x, y, z) + cell) * side;
            for (light, count) in lights.iter().zip(&mut listed) {
                if light.illuminance_at(point + ANCHOR) != Vec3::ZERO {
                    assert!(may_reach(&light.record(ANCHOR), low, side), "{light:?}");
                    *count += 1;
                }
            }
        }
        assert!(listed.iter().all(|count| *count > 10), "{listed:?}");
        // And a cell far from a lamp, or behind a spot, does not list it.
        let far = camera + Vec3::X * 40.0;
        assert!(!may_reach(&lights[0].record(ANCHOR), far, 4.0));
        let above = lights[2].position - ANCHOR + Vec3::new(-2.0, -2.0, 6.0);
        assert!(!may_reach(&lights[2].record(ANCHOR), above, 4.0));
    }

    #[test]
    fn what_stands_around_a_lamp_does_not_hold_its_light_back() {
        // As the near plane of its shadow map, measured along an axis of a
        // cube for a point light and along where a spot points.
        let point = lamp(1, Vec3::ZERO, 10.0).record(Vec3::ZERO);
        assert!((shadow_reach(&point, Vec3::X, 3.0) - 2.9).abs() < 1e-5);
        let slanted = Vec3::new(1.0, 1.0, 0.0).normalize();
        let expected = 3.0 - LIGHT_SHADOW_NEAR * 2.0_f32.sqrt();
        assert!((shadow_reach(&point, slanted, 3.0) - expected).abs() < 1e-5);
        assert!(shadow_reach(&point, Vec3::X, 0.05).abs() < f32::EPSILON);
        let down = spot(2, Vec3::ZERO, Vec3::NEG_Z).record(Vec3::ZERO);
        assert!((shadow_reach(&down, Vec3::Z, 3.0) - 2.9).abs() < 1e-5);
    }

    #[test]
    fn a_cell_has_room_for_as_many_lamps_as_a_cell_of_the_light_grid() {
        assert_eq!(LIGHT_CELL_WORDS, MAX_LIGHTS_PER_CELL + 1);
        assert_eq!(LAMP_CELL_COUNT, 24_576);
    }
}
