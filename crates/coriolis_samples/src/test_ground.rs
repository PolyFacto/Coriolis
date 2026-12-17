//! The grey test ground: a room, a staircase, a corridor and a firing lane.
//!
//! Layout, seen from above with +Y pointing up the page: the room is centred
//! on the origin; its north door opens on a corridor that leads to the firing
//! lane, which runs north; its east door opens straight outside. A staircase
//! along the west wall climbs to the terrace on top of the room.

use coriolis_core::math::{Aabb, Vec3, ViewAngles};
use coriolis_core::mesh::{Mesh, MeshTooLarge};

/// Half the side of the room, inside the walls.
const ROOM_HALF_SIZE: f32 = 5.0;

/// Thickness of every wall and parapet.
const WALL_THICKNESS: f32 = 0.2;

/// Height of the room, floor to ceiling.
const ROOM_HEIGHT: f32 = 3.0;

/// Thickness of the slab between the room and the terrace.
const SLAB_THICKNESS: f32 = 0.2;

/// Height of the terrace floor above the ground.
const TERRACE_HEIGHT: f32 = ROOM_HEIGHT + SLAB_THICKNESS;

/// Height of the parapet around the terrace.
const PARAPET_HEIGHT: f32 = 1.1;

/// Half the width of a door opening.
const DOOR_HALF_WIDTH: f32 = 0.5;

/// Height of a door opening.
const DOOR_HEIGHT: f32 = 2.1;

/// Number of steps of the staircase.
const STEP_COUNT: u16 = 16;

/// Height gained by each step.
const STEP_RISE: f32 = TERRACE_HEIGHT / STEP_COUNT as f32;

/// Depth of each step.
const STEP_RUN: f32 = 0.3;

/// Width of the staircase.
const STAIR_WIDTH: f32 = 1.2;

/// Half the length of the staircase, which is centred along the west wall.
const STAIR_HALF_LENGTH: f32 = STEP_RUN * STEP_COUNT as f32 / 2.0;

/// Half the width of the corridor, inside its walls.
const CORRIDOR_HALF_WIDTH: f32 = 0.75;

/// Length of the corridor.
const CORRIDOR_LENGTH: f32 = 8.0;

/// Height of the corridor, floor to ceiling.
const CORRIDOR_HEIGHT: f32 = 2.5;

/// Open ground between the corridor exit and the firing line.
const LANE_APRON: f32 = 2.0;

/// Length of the firing lane, from the firing line to the backstop.
const LANE_LENGTH: f32 = 100.0;

/// Half the width of the firing lane, between its side walls.
const LANE_HALF_WIDTH: f32 = 4.0;

/// Height of the low walls along the firing lane.
const LANE_SIDE_WALL_HEIGHT: f32 = 0.5;

/// Depth and height of the kerb that marks the firing line.
const FIRING_LINE_SIZE: f32 = 0.05;

/// Distance between two distance posts along the lane.
const DISTANCE_POST_SPACING: f32 = 10.0;

/// Number of distance posts on each side of the lane.
const DISTANCE_POST_COUNT: u16 = 10;

/// Side of a distance post.
const DISTANCE_POST_WIDTH: f32 = 0.2;

/// Height of a distance post.
const DISTANCE_POST_HEIGHT: f32 = 1.0;

/// Thickness of the wall that closes the lane.
const BACKSTOP_THICKNESS: f32 = 0.5;

/// Height of the wall that closes the lane.
const BACKSTOP_HEIGHT: f32 = 3.0;

/// Height of a standing person, used for the silhouettes.
const SILHOUETTE_HEIGHT: f32 = 1.8;

/// Shoulder width of a silhouette.
const SILHOUETTE_WIDTH: f32 = 0.5;

/// Thickness of a silhouette.
const SILHOUETTE_THICKNESS: f32 = 0.05;

/// Distance of each lane silhouette from the firing line, with its sideways
/// offset from the middle of the lane.
const LANE_SILHOUETTES: [(f32, f32); 4] = [(25.0, -1.5), (50.0, 0.0), (75.0, 1.5), (99.0, 0.0)];

/// Where the silhouette that stands inside the room is, on the floor.
const ROOM_SILHOUETTE: (f32, f32) = (-2.0, 3.0);

/// Side of a large crate.
const CRATE_SIZE: f32 = 1.0;

/// Side of a small crate.
const SMALL_CRATE_SIZE: f32 = 0.5;

/// South-west bottom corner of each large textured crate.
const CRATE_CORNERS: [Vec3; 3] = [
    Vec3::new(2.0, -4.5, 0.0),
    Vec3::new(3.2, -4.5, 0.0),
    Vec3::new(2.6, -4.5, CRATE_SIZE),
];

/// South-west bottom corner of the small crate.
const SMALL_CRATE_CORNER: Vec3 = Vec3::new(0.8, -4.2, 0.0);

/// South-west bottom corner of the crate left without a texture, to show the
/// engine's missing-texture fallback.
const UNTEXTURED_CRATE_CORNER: Vec3 = Vec3::new(3.0, 2.0, 0.0);

/// How far the ground extends beyond the scene on every side.
const GROUND_MARGIN: f32 = 30.0;

/// Thickness of the ground.
const GROUND_THICKNESS: f32 = 0.5;

/// Eye height of a standing person.
const EYE_HEIGHT: f32 = 1.7;

/// Where the viewer starts on the floor of the room.
const START_POSITION: (f32, f32) = (0.0, -3.5);

/// What a block of the test ground stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlockKind {
    /// The ground everything stands on.
    Ground,
    /// Walls, slabs and parapets.
    Structure,
    /// A step of the staircase.
    Stair,
    /// A crate carrying the prototype texture.
    Crate,
    /// A crate deliberately left without a texture.
    UntexturedCrate,
    /// A distance post or the firing line.
    Marker,
    /// A person-sized silhouette, to judge scale and distance.
    Silhouette,
}

impl BlockKind {
    /// Every kind of block, in a fixed order.
    pub const ALL: [Self; 7] = [
        Self::Ground,
        Self::Structure,
        Self::Stair,
        Self::Crate,
        Self::UntexturedCrate,
        Self::Marker,
        Self::Silhouette,
    ];
}

/// One solid box of the test ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Block {
    /// What the block stands for.
    pub kind: BlockKind,
    /// The volume the block fills.
    pub bounds: Aabb,
}

/// A place to look at the scene from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewPoint {
    /// Position of the eye.
    pub position: Vec3,
    /// Direction the eye looks in.
    pub angles: ViewAngles,
}

/// The grey test ground reused by the first steps of the roadmap.
#[derive(Debug, Clone, PartialEq)]
pub struct TestGround {
    blocks: Vec<Block>,
}

impl TestGround {
    /// Builds the test ground.
    #[must_use]
    pub fn generate() -> Self {
        let mut ground = Self { blocks: Vec::new() };
        ground.add_ground();
        ground.add_room();
        ground.add_terrace();
        ground.add_staircase();
        ground.add_crates();
        ground.add_corridor();
        ground.add_firing_lane();
        ground
    }

    /// Every solid box of the scene.
    #[must_use]
    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// Where the viewer starts: standing in the room, facing the north door,
    /// with the corridor and the firing lane straight ahead.
    #[must_use]
    pub fn start(&self) -> ViewPoint {
        ViewPoint {
            position: Vec3::new(START_POSITION.0, START_POSITION.1, EYE_HEIGHT),
            angles: ViewAngles::default(),
        }
    }

    /// Builds one mesh out of every block of the given kind.
    ///
    /// # Errors
    ///
    /// Fails when the blocks need more vertices than a mesh can index.
    pub fn mesh_of(&self, kind: BlockKind) -> Result<Mesh, MeshTooLarge> {
        let mut mesh = Mesh::default();
        for block in self.blocks.iter().filter(|block| block.kind == kind) {
            mesh.push_box(block.bounds)?;
        }
        Ok(mesh)
    }

    fn add(&mut self, kind: BlockKind, a: Vec3, b: Vec3) {
        self.blocks.push(Block {
            kind,
            bounds: Aabb::from_corners(a, b),
        });
    }

    fn add_ground(&mut self) {
        let outer = ROOM_HALF_SIZE + WALL_THICKNESS;
        self.add(
            BlockKind::Ground,
            Vec3::new(
                -outer - GROUND_MARGIN,
                -outer - GROUND_MARGIN,
                -GROUND_THICKNESS,
            ),
            Vec3::new(
                outer + GROUND_MARGIN,
                lane_end() + BACKSTOP_THICKNESS + GROUND_MARGIN,
                0.0,
            ),
        );
    }

    /// The four walls. The west and east walls cover the corners; the north
    /// and east walls each have a door in their middle.
    fn add_room(&mut self) {
        let inner = ROOM_HALF_SIZE;
        let outer = ROOM_HALF_SIZE + WALL_THICKNESS;
        let door = DOOR_HALF_WIDTH;

        self.add(
            BlockKind::Structure,
            Vec3::new(-outer, -outer, 0.0),
            Vec3::new(-inner, outer, ROOM_HEIGHT),
        );
        self.add(
            BlockKind::Structure,
            Vec3::new(-inner, -outer, 0.0),
            Vec3::new(inner, -inner, ROOM_HEIGHT),
        );

        for (from, to) in [(-outer, -door), (door, outer)] {
            self.add(
                BlockKind::Structure,
                Vec3::new(inner, from, 0.0),
                Vec3::new(outer, to, ROOM_HEIGHT),
            );
        }
        self.add(
            BlockKind::Structure,
            Vec3::new(inner, -door, DOOR_HEIGHT),
            Vec3::new(outer, door, ROOM_HEIGHT),
        );

        for (from, to) in [(-inner, -door), (door, inner)] {
            self.add(
                BlockKind::Structure,
                Vec3::new(from, inner, 0.0),
                Vec3::new(to, outer, ROOM_HEIGHT),
            );
        }
        self.add(
            BlockKind::Structure,
            Vec3::new(-door, inner, DOOR_HEIGHT),
            Vec3::new(door, outer, ROOM_HEIGHT),
        );

        self.add(
            BlockKind::Silhouette,
            Vec3::new(ROOM_SILHOUETTE.0, ROOM_SILHOUETTE.1, 0.0),
            Vec3::new(
                ROOM_SILHOUETTE.0 + SILHOUETTE_WIDTH,
                ROOM_SILHOUETTE.1 + SILHOUETTE_THICKNESS,
                SILHOUETTE_HEIGHT,
            ),
        );
    }

    /// The slab above the room, with an opening above the staircase, and the
    /// parapet around it.
    fn add_terrace(&mut self) {
        let inner = ROOM_HALF_SIZE;
        let outer = ROOM_HALF_SIZE + WALL_THICKNESS;
        let stair_edge = -inner + STAIR_WIDTH;
        let top = TERRACE_HEIGHT + PARAPET_HEIGHT;

        let slab_pieces = [
            ((-outer, -outer), (-inner, outer)),
            ((-inner, -outer), (stair_edge, -STAIR_HALF_LENGTH)),
            ((-inner, STAIR_HALF_LENGTH), (stair_edge, outer)),
            ((stair_edge, -outer), (outer, outer)),
        ];
        for ((x_from, y_from), (x_to, y_to)) in slab_pieces {
            self.add(
                BlockKind::Structure,
                Vec3::new(x_from, y_from, ROOM_HEIGHT),
                Vec3::new(x_to, y_to, TERRACE_HEIGHT),
            );
        }

        let parapet_pieces = [
            ((-outer, -outer), (-inner, outer)),
            ((inner, -outer), (outer, outer)),
            ((-inner, -outer), (inner, -inner)),
            ((-inner, inner), (inner, outer)),
        ];
        for ((x_from, y_from), (x_to, y_to)) in parapet_pieces {
            self.add(
                BlockKind::Structure,
                Vec3::new(x_from, y_from, TERRACE_HEIGHT),
                Vec3::new(x_to, y_to, top),
            );
        }
    }

    /// Solid steps along the west wall, climbing northwards to the terrace.
    fn add_staircase(&mut self) {
        let wall = -ROOM_HALF_SIZE;
        let edge = |step: u16| -STAIR_HALF_LENGTH + STEP_RUN * f32::from(step);
        for step in 0..STEP_COUNT {
            self.add(
                BlockKind::Stair,
                Vec3::new(wall, edge(step), 0.0),
                Vec3::new(
                    wall + STAIR_WIDTH,
                    edge(step + 1),
                    STEP_RISE * f32::from(step + 1),
                ),
            );
        }
    }

    fn add_crates(&mut self) {
        for corner in CRATE_CORNERS {
            self.add(BlockKind::Crate, corner, corner + Vec3::splat(CRATE_SIZE));
        }
        self.add(
            BlockKind::Crate,
            SMALL_CRATE_CORNER,
            SMALL_CRATE_CORNER + Vec3::splat(SMALL_CRATE_SIZE),
        );
        self.add(
            BlockKind::UntexturedCrate,
            UNTEXTURED_CRATE_CORNER,
            UNTEXTURED_CRATE_CORNER + Vec3::splat(CRATE_SIZE),
        );
    }

    /// A covered corridor from the north door towards the firing lane.
    fn add_corridor(&mut self) {
        let start = ROOM_HALF_SIZE + WALL_THICKNESS;
        let end = corridor_end();
        let inner = CORRIDOR_HALF_WIDTH;
        let outer = CORRIDOR_HALF_WIDTH + WALL_THICKNESS;

        for (from, to) in [(-outer, -inner), (inner, outer)] {
            self.add(
                BlockKind::Structure,
                Vec3::new(from, start, 0.0),
                Vec3::new(to, end, CORRIDOR_HEIGHT),
            );
        }
        self.add(
            BlockKind::Structure,
            Vec3::new(-outer, start, CORRIDOR_HEIGHT),
            Vec3::new(outer, end, CORRIDOR_HEIGHT + SLAB_THICKNESS),
        );
    }

    /// The outdoor lane: firing line, side walls, distance posts, silhouettes
    /// and the backstop.
    fn add_firing_lane(&mut self) {
        let start = lane_start();
        let end = lane_end();
        let inner = LANE_HALF_WIDTH;
        let outer = LANE_HALF_WIDTH + WALL_THICKNESS;

        self.add(
            BlockKind::Marker,
            Vec3::new(-inner, start - FIRING_LINE_SIZE, 0.0),
            Vec3::new(inner, start, FIRING_LINE_SIZE),
        );
        for (from, to) in [(-outer, -inner), (inner, outer)] {
            self.add(
                BlockKind::Structure,
                Vec3::new(from, start, 0.0),
                Vec3::new(to, end, LANE_SIDE_WALL_HEIGHT),
            );
        }
        self.add(
            BlockKind::Structure,
            Vec3::new(-outer, end, 0.0),
            Vec3::new(outer, end + BACKSTOP_THICKNESS, BACKSTOP_HEIGHT),
        );

        for post in 1..=DISTANCE_POST_COUNT {
            let far = start + DISTANCE_POST_SPACING * f32::from(post);
            for (from, to) in [
                (-inner, -inner + DISTANCE_POST_WIDTH),
                (inner - DISTANCE_POST_WIDTH, inner),
            ] {
                self.add(
                    BlockKind::Marker,
                    Vec3::new(from, far - DISTANCE_POST_WIDTH, 0.0),
                    Vec3::new(to, far, DISTANCE_POST_HEIGHT),
                );
            }
        }

        for (distance, offset) in LANE_SILHOUETTES {
            let far = start + distance;
            self.add(
                BlockKind::Silhouette,
                Vec3::new(
                    offset - SILHOUETTE_WIDTH / 2.0,
                    far - SILHOUETTE_THICKNESS,
                    0.0,
                ),
                Vec3::new(offset + SILHOUETTE_WIDTH / 2.0, far, SILHOUETTE_HEIGHT),
            );
        }
    }
}

/// Where the corridor opens on the outside, along Y.
fn corridor_end() -> f32 {
    ROOM_HALF_SIZE + WALL_THICKNESS + CORRIDOR_LENGTH
}

/// Where the firing line is, along Y.
fn lane_start() -> f32 {
    corridor_end() + LANE_APRON
}

/// Where the backstop begins, along Y.
fn lane_end() -> f32 {
    lane_start() + LANE_LENGTH
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE: f32 = 1e-4;
    const BOX_VERTEX_COUNT: usize = 24;

    fn blocks_of(ground: &TestGround, kind: BlockKind) -> Vec<Aabb> {
        ground
            .blocks()
            .iter()
            .filter(|block| block.kind == kind)
            .map(|block| block.bounds)
            .collect()
    }

    #[test]
    fn every_block_has_a_volume() {
        for block in TestGround::generate().blocks() {
            assert!(block.bounds.size().min_element() > 0.0, "{block:?}");
        }
    }

    #[test]
    fn no_two_blocks_share_volume() {
        let ground = TestGround::generate();
        let blocks = ground.blocks();
        for (index, first) in blocks.iter().enumerate() {
            for second in &blocks[index + 1..] {
                assert!(
                    !first.bounds.overlaps(second.bounds),
                    "{first:?} overlaps {second:?}"
                );
            }
        }
    }

    #[test]
    fn nothing_but_the_ground_sinks_below_the_floor() {
        let ground = TestGround::generate();
        for block in ground.blocks() {
            if block.kind == BlockKind::Ground {
                assert!(block.bounds.max().z.abs() < TOLERANCE);
            } else {
                assert!(block.bounds.min().z >= 0.0, "{block:?}");
            }
        }
    }

    #[test]
    fn every_kind_of_block_is_present() {
        let ground = TestGround::generate();
        for kind in BlockKind::ALL {
            assert!(!blocks_of(&ground, kind).is_empty(), "{kind:?}");
        }
    }

    #[test]
    fn the_staircase_rises_evenly_up_to_the_terrace() {
        let steps = blocks_of(&TestGround::generate(), BlockKind::Stair);
        assert_eq!(steps.len(), usize::from(STEP_COUNT));
        for pair in steps.windows(2) {
            assert!((pair[1].max().z - pair[0].max().z - STEP_RISE).abs() < TOLERANCE);
            assert!((pair[1].min().y - pair[0].max().y).abs() < TOLERANCE);
        }
        let top = steps.last().unwrap().max().z;
        assert!((top - TERRACE_HEIGHT).abs() < TOLERANCE);
    }

    #[test]
    fn the_room_is_ten_metres_wide_inside() {
        let ground = TestGround::generate();
        let walls = blocks_of(&ground, BlockKind::Structure);
        let west = walls[0];
        let south = walls[1];
        assert!((west.max().x + ROOM_HALF_SIZE).abs() < TOLERANCE);
        assert!((south.size().x - 10.0).abs() < TOLERANCE);
    }

    #[test]
    fn the_firing_lane_is_a_hundred_metres_long() {
        let ground = TestGround::generate();
        let markers = blocks_of(&ground, BlockKind::Marker);
        let firing_line = markers[0].max().y;
        let last_post = markers.last().unwrap().max().y;
        assert!((last_post - firing_line - 100.0).abs() < TOLERANCE);
    }

    #[test]
    fn the_viewer_starts_inside_the_room_clear_of_any_block() {
        let ground = TestGround::generate();
        let start = ground.start().position;
        assert!(start.x.abs() < ROOM_HALF_SIZE && start.y.abs() < ROOM_HALF_SIZE);
        let eye = Aabb::from_corners(start - Vec3::splat(0.1), start + Vec3::splat(0.1));
        for block in ground.blocks() {
            assert!(!block.bounds.overlaps(eye), "{block:?}");
        }
    }

    #[test]
    fn a_mesh_holds_every_block_of_its_kind() {
        let ground = TestGround::generate();
        for kind in BlockKind::ALL {
            let mesh = ground.mesh_of(kind).unwrap();
            assert_eq!(
                mesh.vertices().len(),
                blocks_of(&ground, kind).len() * BOX_VERTEX_COUNT
            );
        }
    }
}
