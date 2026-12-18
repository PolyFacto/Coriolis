//! The grey test ground: a room, a staircase, a corridor, a firing lane and
//! a movement course.
//!
//! Layout, seen from above with +Y pointing up the page: the room is centred
//! on the origin; its north door opens on a corridor that leads to the firing
//! lane, which runs north; its east door opens straight outside, on the
//! movement course. A staircase along the west wall climbs to the terrace on
//! top of the room.
//!
//! The movement course, east of the room: straight ahead of the east door, a
//! gentle ramp climbs to a platform with a steep ramp on its north side; to
//! the north, two walls to climb; to the south, two low passages.

use coriolis_core::math::{Aabb, StartPoint, Vec3, ViewAngles};
use coriolis_core::mesh::{Mesh, MeshTooLarge};
use coriolis_core::solid::{Heading, Solid, Wedge};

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

/// Length of the firing lane, from the firing line to the backstop: the
/// farthest silhouette and some room behind it.
const LANE_LENGTH: f32 = 310.0;

/// Half the width of the firing lane, between its side walls: room for the
/// silhouettes on one side and for targets to walk across.
const LANE_HALF_WIDTH: f32 = 8.0;

/// Height of the low walls along the firing lane.
const LANE_SIDE_WALL_HEIGHT: f32 = 0.5;

/// Depth and height of the kerb that marks the firing line.
const FIRING_LINE_SIZE: f32 = 0.05;

/// Distance between two distance posts along the lane.
const DISTANCE_POST_SPACING: f32 = 25.0;

/// Number of distance posts on each side of the lane: the last ones stand
/// at 300 m.
const DISTANCE_POST_COUNT: u16 = 12;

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

/// Sideways offset of the lane silhouettes from the middle of the lane:
/// they stand in a row on its west side, clear of the moving targets.
const LANE_SILHOUETTE_OFFSET: f32 = -6.0;

/// Distance of each lane silhouette from the firing line: the distances a
/// weapon can be zeroed at.
const LANE_SILHOUETTES: [f32; 4] = [50.0, 100.0, 200.0, 300.0];

/// Where each target of the lane walks: its distance from the firing line,
/// the sideways offsets it walks between, and how fast. A target that
/// sprints needs a metre or so to turn back: the offsets leave it that
/// room before the silhouettes and before the east wall.
const LANE_TARGETS: [(f32, (f32, f32), TargetPace); 3] = [
    (25.0, (2.0, 2.0), TargetPace::Still),
    (50.0, (-4.0, 6.0), TargetPace::Walking),
    (100.0, (-4.0, 6.0), TargetPace::Sprinting),
];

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

/// Where the first character starts on the floor of the room: the east end
/// of the row of start points closest to the south wall.
const FIRST_START_POSITION: (f32, f32) = (0.0, -3.5);

/// Number of start points in a row, and number of rows. Rows run westwards
/// from the first start point and follow each other northwards.
const START_ROW_SIZE: u16 = 4;

/// Number of start points, one for each player a server takes.
pub const START_POINT_COUNT: usize = (START_ROW_SIZE * START_ROW_SIZE) as usize;

/// Distance between two neighbouring start points, wide enough for two
/// characters to stand side by side without touching.
const START_SPACING: f32 = 1.0;

/// Height below which whatever fell off the scene is lost.
const FALL_LIMIT: f32 = -20.0;

/// Thickness of the walls to climb, enough to stand on comfortably.
const CLIMB_WALL_THICKNESS: f32 = 0.4;

/// Length of each wall to climb.
const CLIMB_WALL_LENGTH: f32 = 3.0;

/// Where the south face of the walls to climb is, along Y.
const CLIMB_WALLS_SOUTH: f32 = 4.0;

/// West end along X and height of the wall that can be climbed.
const CLIMBABLE_WALL: (f32, f32) = (8.0, 1.5);

/// West end along X and height of the wall that is too tall to climb.
const TOO_TALL_WALL: (f32, f32) = (12.0, 2.2);

/// Width of a low passage, between its side walls.
const PASSAGE_WIDTH: f32 = 1.2;

/// South and north ends of the low passages, along Y.
const PASSAGE_SPAN: (f32, f32) = (-6.0, -4.0);

/// West inner side along X and headroom of the passage that takes crouching.
const CROUCH_PASSAGE: (f32, f32) = (8.0, 1.3);

/// West inner side along X and headroom of the passage that takes going
/// prone.
const PRONE_PASSAGE: (f32, f32) = (11.0, 0.7);

/// West side of the platform the ramps lead to, along X.
const PLATFORM_WEST: f32 = 16.0;

/// Half the side of the platform; it is centred on the east door's axis.
const PLATFORM_HALF_SIZE: f32 = 1.0;

/// Height of the platform.
const PLATFORM_HEIGHT: f32 = 1.5;

/// Slope of the ramp that can be walked up, in radians.
const GENTLE_RAMP_SLOPE: f32 = 20.0_f32.to_radians();

/// Slope of the ramp that is too steep to stand on, in radians.
const STEEP_RAMP_SLOPE: f32 = 55.0_f32.to_radians();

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
    /// A ramp.
    Ramp,
}

impl BlockKind {
    /// Every kind of block, in a fixed order.
    pub const ALL: [Self; 8] = [
        Self::Ground,
        Self::Structure,
        Self::Stair,
        Self::Crate,
        Self::UntexturedCrate,
        Self::Marker,
        Self::Silhouette,
        Self::Ramp,
    ];
}

/// How fast a target of the firing lane goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetPace {
    /// It stands where it starts.
    Still,
    /// It walks.
    Walking,
    /// It sprints.
    Sprinting,
}

/// Where a target of the firing lane goes: to and fro between two points
/// on the ground. It starts at the first one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TargetTrack {
    /// Where it starts.
    pub from: Vec3,
    /// Where it turns back.
    pub to: Vec3,
    /// How fast it goes.
    pub pace: TargetPace,
}

/// One solid piece of the test ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Block {
    /// What the block stands for.
    pub kind: BlockKind,
    /// The volume the block fills.
    pub solid: Solid,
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
        ground.add_climb_walls();
        ground.add_low_passages();
        ground.add_ramps();
        ground
    }

    /// Every solid piece of the scene.
    #[must_use]
    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// Every volume to collide against.
    pub fn solids(&self) -> impl Iterator<Item = Solid> {
        self.blocks.iter().map(|block| block.solid)
    }

    /// Where characters start: standing in the room in rows, facing north.
    /// From the first one the north door, the corridor and the firing lane
    /// are straight ahead.
    #[must_use]
    pub fn start_points(&self) -> Vec<StartPoint> {
        (0..START_ROW_SIZE)
            .flat_map(|row| (0..START_ROW_SIZE).map(move |column| (row, column)))
            .map(|(row, column)| StartPoint {
                position: Vec3::new(
                    FIRST_START_POSITION.0 - START_SPACING * f32::from(column),
                    FIRST_START_POSITION.1 + START_SPACING * f32::from(row),
                    0.0,
                ),
                angles: ViewAngles::default(),
            })
            .collect()
    }

    /// Where the targets of the firing lane go: one that stands still, one
    /// that walks across the lane and one that sprints across it, each
    /// farther than the one before.
    #[must_use]
    pub fn target_tracks(&self) -> Vec<TargetTrack> {
        LANE_TARGETS
            .into_iter()
            .map(|(distance, (from, to), pace)| {
                let far = lane_start() + distance;
                TargetTrack {
                    from: Vec3::new(from, far, 0.0),
                    to: Vec3::new(to, far, 0.0),
                    pace,
                }
            })
            .collect()
    }

    /// Height below which whatever fell off the scene is lost and should be
    /// put back at a start point.
    #[must_use]
    pub fn fall_limit(&self) -> f32 {
        FALL_LIMIT
    }

    /// Builds one mesh out of every block of the given kind.
    ///
    /// # Errors
    ///
    /// Fails when the blocks need more vertices than a mesh can index.
    pub fn mesh_of(&self, kind: BlockKind) -> Result<Mesh, MeshTooLarge> {
        let mut mesh = Mesh::default();
        for block in self.blocks.iter().filter(|block| block.kind == kind) {
            mesh.push_solid(block.solid)?;
        }
        Ok(mesh)
    }

    fn add(&mut self, kind: BlockKind, a: Vec3, b: Vec3) {
        self.blocks.push(Block {
            kind,
            solid: Solid::Box(Aabb::from_corners(a, b)),
        });
    }

    fn add_ramp(&mut self, a: Vec3, b: Vec3, rise: Heading) {
        self.blocks.push(Block {
            kind: BlockKind::Ramp,
            solid: Solid::Wedge(Wedge::new(Aabb::from_corners(a, b), rise)),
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

        let offset = LANE_SILHOUETTE_OFFSET;
        for distance in LANE_SILHOUETTES {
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

impl TestGround {
    /// Two outdoor walls north of the east door: one that can be climbed and
    /// one just too tall for it.
    fn add_climb_walls(&mut self) {
        for (west, height) in [CLIMBABLE_WALL, TOO_TALL_WALL] {
            self.add(
                BlockKind::Structure,
                Vec3::new(west, CLIMB_WALLS_SOUTH, 0.0),
                Vec3::new(
                    west + CLIMB_WALL_LENGTH,
                    CLIMB_WALLS_SOUTH + CLIMB_WALL_THICKNESS,
                    height,
                ),
            );
        }
    }

    /// Two covered passages south of the east door, running north to south:
    /// one that takes crouching and one that takes going prone.
    fn add_low_passages(&mut self) {
        let (south, north) = PASSAGE_SPAN;
        for (west, headroom) in [CROUCH_PASSAGE, PRONE_PASSAGE] {
            let east = west + PASSAGE_WIDTH;
            for (from, to) in [(west - WALL_THICKNESS, west), (east, east + WALL_THICKNESS)] {
                self.add(
                    BlockKind::Structure,
                    Vec3::new(from, south, 0.0),
                    Vec3::new(to, north, headroom),
                );
            }
            self.add(
                BlockKind::Structure,
                Vec3::new(west - WALL_THICKNESS, south, headroom),
                Vec3::new(east + WALL_THICKNESS, north, headroom + SLAB_THICKNESS),
            );
        }
    }

    /// A platform straight east of the east door, with a gentle ramp up its
    /// west side and a steep one down its north side.
    fn add_ramps(&mut self) {
        let half = PLATFORM_HALF_SIZE;
        let east = PLATFORM_WEST + 2.0 * half;
        self.add(
            BlockKind::Structure,
            Vec3::new(PLATFORM_WEST, -half, 0.0),
            Vec3::new(east, half, PLATFORM_HEIGHT),
        );
        self.add_ramp(
            Vec3::new(PLATFORM_WEST - ramp_run(GENTLE_RAMP_SLOPE), -half, 0.0),
            Vec3::new(PLATFORM_WEST, half, PLATFORM_HEIGHT),
            Heading::East,
        );
        self.add_ramp(
            Vec3::new(PLATFORM_WEST, half, 0.0),
            Vec3::new(east, half + ramp_run(STEEP_RAMP_SLOPE), PLATFORM_HEIGHT),
            Heading::South,
        );
    }
}

/// Horizontal length of a ramp of the given slope that reaches the platform.
fn ramp_run(slope: f32) -> f32 {
    PLATFORM_HEIGHT / slope.tan()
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
            .map(|block| block.solid.bounds())
            .collect()
    }

    #[test]
    fn every_block_has_a_volume() {
        for block in TestGround::generate().blocks() {
            assert!(block.solid.bounds().size().min_element() > 0.0, "{block:?}");
        }
    }

    #[test]
    fn no_two_blocks_share_volume() {
        let ground = TestGround::generate();
        let blocks = ground.blocks();
        for (index, first) in blocks.iter().enumerate() {
            for second in &blocks[index + 1..] {
                assert!(
                    !first.solid.bounds().overlaps(second.solid.bounds()),
                    "{first:?} overlaps {second:?}"
                );
            }
        }
    }

    #[test]
    fn nothing_but_the_ground_sinks_below_the_floor() {
        let ground = TestGround::generate();
        for block in ground.blocks() {
            let bounds = block.solid.bounds();
            if block.kind == BlockKind::Ground {
                assert!(bounds.max().z.abs() < TOLERANCE);
            } else {
                assert!(bounds.min().z >= 0.0, "{block:?}");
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
    fn the_firing_lane_has_posts_up_to_three_hundred_metres() {
        let ground = TestGround::generate();
        let markers = blocks_of(&ground, BlockKind::Marker);
        let firing_line = markers[0].max().y;
        let last_post = markers.last().unwrap().max().y;
        assert!((last_post - firing_line - 300.0).abs() < TOLERANCE);
    }

    #[test]
    fn silhouettes_stand_at_each_zeroing_distance_in_front_of_the_backstop() {
        let ground = TestGround::generate();
        let firing_line = blocks_of(&ground, BlockKind::Marker)[0].max().y;
        let distances: Vec<f32> = blocks_of(&ground, BlockKind::Silhouette)
            .into_iter()
            .map(|silhouette| silhouette.max().y - firing_line)
            .filter(|distance| *distance > 0.0)
            .collect();
        assert_eq!(distances.len(), 4);
        for (distance, expected) in distances.iter().zip([50.0, 100.0, 200.0, 300.0]) {
            assert!((distance - expected).abs() < TOLERANCE, "{distance}");
        }
        // The backstop stands behind the farthest one.
        let backstop = blocks_of(&ground, BlockKind::Structure)
            .into_iter()
            .map(|block| block.max().y)
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(backstop - firing_line > 300.0);
    }

    #[test]
    fn targets_walk_inside_the_lane_clear_of_every_block() {
        const PERSON_HALF_WIDTH: f32 = 0.5;
        const PERSON_HEIGHT: f32 = 2.0;
        let ground = TestGround::generate();
        let tracks = ground.target_tracks();
        let paces: Vec<TargetPace> = tracks.iter().map(|track| track.pace).collect();
        assert_eq!(
            paces,
            [
                TargetPace::Still,
                TargetPace::Walking,
                TargetPace::Sprinting
            ]
        );
        for track in tracks {
            assert!(track.from.y > lane_start() && track.from.y < lane_end());
            assert!((track.from.y - track.to.y).abs() < TOLERANCE);
            let swept = Aabb::from_corners(
                track.from.min(track.to) - Vec3::new(PERSON_HALF_WIDTH, PERSON_HALF_WIDTH, 0.0),
                track.from.max(track.to)
                    + Vec3::new(PERSON_HALF_WIDTH, PERSON_HALF_WIDTH, PERSON_HEIGHT),
            );
            assert!(swept.min().x > -LANE_HALF_WIDTH && swept.max().x < LANE_HALF_WIDTH);
            for block in ground.blocks() {
                assert!(!block.solid.bounds().overlaps(swept), "{block:?}");
            }
        }
    }

    #[test]
    fn characters_start_on_the_floor_of_the_room_clear_of_any_block() {
        const PERSON_HALF_WIDTH: f32 = 0.5;
        const PERSON_HEIGHT: f32 = 2.0;
        let ground = TestGround::generate();
        assert!(ground.fall_limit() < -GROUND_THICKNESS);
        let starts = ground.start_points();
        assert_eq!(starts.len(), START_POINT_COUNT);
        assert_eq!(starts[0].position, Vec3::new(0.0, -3.5, 0.0));
        for start in &starts {
            let start = start.position;
            assert!(start.x.abs() < ROOM_HALF_SIZE && start.y.abs() < ROOM_HALF_SIZE);
            assert!(start.z.abs() < TOLERANCE);
            let person = Aabb::from_corners(
                start - Vec3::new(PERSON_HALF_WIDTH, PERSON_HALF_WIDTH, 0.0),
                start + Vec3::new(PERSON_HALF_WIDTH, PERSON_HALF_WIDTH, PERSON_HEIGHT),
            );
            for block in ground.blocks() {
                assert!(!block.solid.bounds().overlaps(person), "{block:?}");
            }
        }
    }

    #[test]
    fn two_characters_on_neighbouring_start_points_do_not_touch() {
        const PERSON_WIDTH: f32 = 0.6;
        let starts = TestGround::generate().start_points();
        for (index, first) in starts.iter().enumerate() {
            for second in &starts[index + 1..] {
                assert!(first.position.distance(second.position) > PERSON_WIDTH + 0.1);
            }
        }
    }

    #[test]
    fn a_mesh_holds_every_block_of_its_kind() {
        let ground = TestGround::generate();
        for kind in BlockKind::ALL {
            let mesh = ground.mesh_of(kind).unwrap();
            let is_made_of_boxes = kind != BlockKind::Ramp;
            assert!(!mesh.is_empty());
            if is_made_of_boxes {
                assert_eq!(
                    mesh.vertices().len(),
                    blocks_of(&ground, kind).len() * BOX_VERTEX_COUNT
                );
            }
        }
    }

    #[test]
    fn the_movement_course_has_the_heights_and_slopes_it_is_built_for() {
        let ground = TestGround::generate();
        let ramps: Vec<Wedge> = ground
            .blocks()
            .iter()
            .filter_map(|block| match block.solid {
                Solid::Wedge(wedge) => Some(wedge),
                Solid::Box(_) => None,
            })
            .collect();
        let slopes: Vec<f32> = ramps
            .iter()
            .map(|ramp| (ramp.height() / ramp.run()).atan().to_degrees())
            .collect();
        assert_eq!(slopes.len(), 2);
        assert!((slopes[0] - 20.0).abs() < 0.01 && (slopes[1] - 55.0).abs() < 0.01);

        let structure_tops = |x: f32, y: f32| -> Vec<f32> {
            blocks_of(&ground, BlockKind::Structure)
                .into_iter()
                .filter(|bounds| {
                    bounds.min().x <= x
                        && x <= bounds.max().x
                        && bounds.min().y <= y
                        && y <= bounds.max().y
                })
                .map(|bounds| bounds.max().z)
                .collect()
        };
        let wall_y = CLIMB_WALLS_SOUTH + CLIMB_WALL_THICKNESS / 2.0;
        assert_eq!(structure_tops(CLIMBABLE_WALL.0 + 1.0, wall_y), [1.5]);
        assert_eq!(structure_tops(TOO_TALL_WALL.0 + 1.0, wall_y), [2.2]);
        let passage_y = f32::midpoint(PASSAGE_SPAN.0, PASSAGE_SPAN.1);
        let headroom = |west: f32| {
            blocks_of(&ground, BlockKind::Structure)
                .into_iter()
                .filter(|bounds| {
                    let x = west + PASSAGE_WIDTH / 2.0;
                    bounds.min().x <= x
                        && x <= bounds.max().x
                        && bounds.min().y <= passage_y
                        && passage_y <= bounds.max().y
                })
                .map(|bounds| bounds.min().z)
                .fold(f32::INFINITY, f32::min)
        };
        assert!((headroom(CROUCH_PASSAGE.0) - 1.3).abs() < TOLERANCE);
        assert!((headroom(PRONE_PASSAGE.0) - 0.7).abs() < TOLERANCE);
    }
}
