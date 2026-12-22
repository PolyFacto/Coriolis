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
//!
//! The firing lane also holds what penetration and ricochets are judged
//! on. Ten metres from the firing line, on either side of a band left
//! clear down its middle, stand rows of test panels: one row per surface
//! type, in growing thicknesses, each panel with a silhouette behind it
//! that a round marks when it came through. Beyond them, plates inclined
//! at several angles, each with a wall behind to catch what bounces. Far
//! down the lane stands one more concrete panel, the same as one of the
//! near ones, to see that distance counts.
//!
//! West of the open ground that lies west of the room, a fence of welded
//! wire mesh runs south, and south of it an overhead line of three cables
//! runs west to east between two tall poles: thin things, seen against the
//! ground and the sky, that anti-aliasing is judged on.
//!
//! In the south-east corner of the ground stand two rooms side by side
//! that measure how much light leaks through a wall: they share one wall
//! and one slab. The west one is open to the afternoon sun by a wide bay in
//! its south wall, which a shutter closes and opens again on a cycle; the
//! east one is closed, entered through a bent corridor that lets in neither
//! the sun nor a straight view of the sky. Every wall of theirs is a closed
//! volume 20 cm thick.

use coriolis_core::content::{LightColour, LightSettings, LightShape, Mobility, PlacedLight};
use coriolis_core::math::{Aabb, Mat4, StartPoint, Vec3, ViewAngles};
use coriolis_core::mesh::{Mesh, MeshTooLarge};
use coriolis_core::solid::{Heading, Solid, SurfacedSolid, Wedge};

use crate::fittings::{Fitting, OverheadLine, WireFence};
use crate::materials::GeneratedMaterial;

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

/// Height of the rail the searchlight of the lane runs along, above the
/// ground: well above a character, so that the shadows it casts stretch
/// and turn as the light passes.
const SPOT_RAIL_HEIGHT: f32 = 6.0;

/// Distances from the firing line between which the searchlight runs, to
/// and fro, down the middle of the lane: over the test panels and the
/// three targets.
const SPOT_RAIL_ENDS: (f32, f32) = (5.0, 105.0);

/// How fast the searchlight runs along its rail, in metres per second.
const SPOT_RAIL_SPEED: f32 = 4.0;

/// How far the searchlight is turned from pointing straight down towards
/// the far end of the lane, in degrees.
const SPOT_TILT: f32 = 45.0;

/// The light of the searchlight, in lumens: a strong projector.
const SPOT_LUMENS: f32 = 20_000.0;

/// The colour of the searchlight, in kelvins: a cold white.
const SPOT_TEMPERATURE: f32 = 5_600.0;

/// Half angles of the searchlight's cone in full light and whole, in
/// degrees: a narrow beam with a soft edge.
const SPOT_CONE: (f32, f32) = (12.0, 20.0);

/// How far the searchlight reaches, in metres: well beyond where its beam
/// meets the ground ahead.
const SPOT_REACH: f32 = 60.0;

/// Distance from the firing line to the near face of the test panels.
const PANEL_DISTANCE: f32 = 10.0;

/// Width of a test panel.
const PANEL_WIDTH: f32 = 0.4;

/// Height of a test panel.
const PANEL_HEIGHT: f32 = 2.0;

/// Distance between the middles of two neighbouring test panels.
const PANEL_SPACING: f32 = 0.5;

/// Half the width of the band the test panels leave clear down the middle
/// of the lane: from the mouth of the corridor, the silhouettes and the
/// targets are seen through it.
const PANEL_CLEAR_HALF_WIDTH: f32 = 2.3;

/// How far behind a test panel its silhouette stands.
const PANEL_SILHOUETTE_GAP: f32 = 0.5;

/// A row of test panels: the name of its surface type and the thickness
/// of each panel, in metres.
type PanelRow = (&'static str, &'static [f32]);

/// The rows west of the middle of the lane, from the middle outwards. With
/// the shipped values each row has panels a round fired from the firing
/// line goes through and at least one that stops it.
const WEST_PANEL_ROWS: [PanelRow; 3] = [
    ("wood", &[0.02, 0.10, 0.40, 0.60]),
    ("plasterboard", &[0.0125, 0.125, 1.0, 2.2]),
    ("glass", &[0.006, 0.05, 1.0]),
];

/// The rows east of the middle of the lane, from the middle outwards.
const EAST_PANEL_ROWS: [PanelRow; 2] = [
    ("concrete", &[0.05, 0.10, 0.15, 0.20]),
    ("metal", &[0.003, 0.006, 0.010, 0.015]),
];

/// Two thin boards one behind the other, as the two sides of a partition:
/// their surface type, the thickness of each and the air between them.
/// They stand after the last row east of the middle.
const PANEL_PAIR: (&str, f32, f32) = ("plasterboard", 0.0125, 0.10);

/// The panel that stands far down the lane, the same as one of the near
/// ones: its surface type, its thickness, its distance from the firing
/// line and its sideways offset from the middle of the lane. A round goes
/// through it from near and not from the firing line.
const FAR_PANEL: (&str, f32, f32, f32) = ("concrete", 0.10, 255.0, 6.9);

/// The plates for ricochets: the surface type of each, its slope and the
/// sideways offset of its middle from the middle of the lane. A level shot
/// meets a plate at the angle of its slope; for each type one plate is
/// under the angle the shipped values let a round bounce at, and one above.
const PLATES: [(&str, f32, f32); 4] = [
    ("metal", 15.0_f32.to_radians(), 4.4),
    ("metal", 25.0_f32.to_radians(), 5.8),
    ("concrete", 8.0_f32.to_radians(), -4.4),
    ("concrete", 16.0_f32.to_radians(), -5.8),
];

/// Distance from the firing line to the low end of the plates.
const PLATE_DISTANCE: f32 = 16.0;

/// Width of a plate.
const PLATE_WIDTH: f32 = 0.8;

/// Height of the low end of a plate, which rests on a base: a level shot
/// from a standing shooter meets the plate.
const PLATE_BASE_HEIGHT: f32 = 1.2;

/// Height a plate gains from its low end to its high end.
const PLATE_RISE: f32 = 0.6;

/// How far behind a plate the wall that catches what bounces stands, and
/// the width and height of that wall.
const PLATE_CATCH_GAP: f32 = 1.0;
const PLATE_CATCH_WIDTH: f32 = 1.2;
const PLATE_CATCH_HEIGHT: f32 = 4.5;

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

/// Where the first post of the wire fence stands, at its north end, along
/// X and Y: west of the open ground west of the room, where characters
/// walk, sprint and shoot to and fro, and south of where they shoot
/// westwards over the edge of the ground. Out of sight of the views of the
/// firing lane, the LOD alley and the sample models, and so is its shadow.
const FENCE_NORTH_END: (f32, f32) = (-22.0, -3.0);

/// Spans of the wire fence, between its posts: 20 m of fence, running
/// south from its first post.
const FENCE_SPANS: u16 = 8;

/// The feet of the two poles of the overhead line, along X and Y: 32 m
/// apart, south of the fence and of the open ground. Its cables run west
/// to east, so that seen along the fence they cross the sky.
const LINE_POLES: [(f32, f32); 2] = [(-34.0, -30.0), (-2.0, -30.0)];

/// The surface type of the mesh of the wire fence: a round goes through
/// it, losing on average what the wires it may meet cost.
const WIRE_MESH_SURFACE: &str = "wire_mesh";

/// West and south outer faces of the pair of rooms that measure light
/// leaking through a wall, along X and Y: in the south-east corner of the
/// ground, behind the views of the firing lane, the gallery and the
/// movement course, with open ground south of its bay for the sun of the
/// afternoon to come through.
const LEAK_ROOMS_CORNER: (f32, f32) = (19.5, -32.0);

/// Side of each room of the pair, inside its walls. They are as high as
/// the room of the test ground.
const LEAK_ROOM_SIZE: f32 = 6.0;

/// How far east of the west wall of the lit room its bay begins: the sun
/// of the afternoon, from the south-west, then falls through it onto the
/// floor clear of the common wall.
const BAY_WEST_OFFSET: f32 = 0.5;

/// Width and height of the bay of the lit room, which opens from the floor.
const BAY_SIZE: (f32, f32) = (4.0, 2.2);

/// Lengths of the two legs of the bent corridor into the dark room, inside
/// its walls: the first runs north from the outer face of the room's wall,
/// the second east from the side of the first, open at its far end. No
/// straight line from the room through its door reaches that end.
const BENT_CORRIDOR_LEGS: (f32, f32) = (3.5, 3.0);

/// How far from the common wall of the pair of rooms the points at its
/// foot lie, on either side.
const WALL_FOOT_DISTANCE: f32 = 0.3;

/// Thickness of the shutter of the bay.
const SHUTTER_THICKNESS: f32 = 0.1;

/// Gap between the shutter and the wall it slides along.
const SHUTTER_GAP: f32 = 0.02;

/// How far the closed shutter reaches beyond either side and the top of
/// the bay, so that no light passes at its edges.
const SHUTTER_OVERLAP: f32 = 0.2;

/// Seconds the shutter stays open, at the start of its cycle.
const SHUTTER_OPEN_SECONDS: f64 = 5.0;

/// Seconds the shutter takes to slide shut.
const SHUTTER_CLOSING_SECONDS: f64 = 0.5;

/// Seconds the shutter stays closed.
const SHUTTER_CLOSED_SECONDS: f64 = 5.0;

/// Seconds the shutter takes to slide open again, at the end of its cycle.
const SHUTTER_OPENING_SECONDS: f64 = 0.5;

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
    /// A test panel or a plate for ricochets: a block that names its
    /// surface type.
    Panel,
}

impl BlockKind {
    /// Every kind of block, in a fixed order.
    pub const ALL: [Self; 9] = [
        Self::Ground,
        Self::Structure,
        Self::Stair,
        Self::Crate,
        Self::UntexturedCrate,
        Self::Marker,
        Self::Silhouette,
        Self::Ramp,
        Self::Panel,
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

impl TargetTrack {
    /// The same track for a target that stands still at `share` of the
    /// way from its start to where it turns back, from 0 at the start to 1
    /// at the far end, still looking the way it would walk from the start.
    #[must_use]
    pub fn held_at(self, share: f32) -> Self {
        let from = self.from.lerp(self.to, share);
        Self {
            from,
            to: from + (self.to - self.from),
            pace: TargetPace::Still,
        }
    }
}

/// The searchlight of the firing lane: a mobile spot light marked as
/// priority that runs to and fro along a rail above the middle of the
/// lane, so that its shadows move. A test of lights that move, not of a
/// rule of the game.
#[derive(Debug, Clone, PartialEq)]
pub struct SpotRail {
    /// The light, in its own space: a spot pointing down and towards the
    /// far end of the lane.
    pub light: LightSettings,
    /// Where it starts, nearest the firing line.
    pub from: Vec3,
    /// Where it turns back.
    pub to: Vec3,
    /// How fast it runs, in metres per second.
    pub speed: f32,
}

impl SpotRail {
    /// How far along its rail it is `seconds` after it started: 0 where it
    /// starts, 1 where it turns back, going to and fro.
    #[must_use]
    pub fn share_at(&self, seconds: f64) -> f32 {
        let length = f64::from(self.from.distance(self.to));
        let travelled = (seconds * f64::from(self.speed)).rem_euclid(2.0 * length);
        let along = if travelled > length {
            2.0 * length - travelled
        } else {
            travelled
        };
        // Within the rail, far shorter than what an f32 holds exactly.
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a share from 0 to 1 needs no more than an f32"
        )]
        let share = (along / length) as f32;
        share
    }

    /// The light where it is at `share` of its rail, as
    /// [`SpotRail::share_at`] gives it.
    #[must_use]
    pub fn placed_at(&self, share: f32) -> PlacedLight {
        self.light
            .placed(Mat4::from_translation(self.from.lerp(self.to, share)))
    }
}

/// A point of a floor where light is measured: where it lies and the
/// unit normal of the floor there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloorPoint {
    /// Where it lies, on the floor, in metres.
    pub position: Vec3,
    /// The unit normal of the floor: up.
    pub normal: Vec3,
}

/// The pair of rooms of the test ground that measures how much light
/// leaks through a wall: two rooms side by side, west and east, sharing
/// one wall 20 cm thick under one slab 20 cm thick. The west one is lit,
/// open to the afternoon sun by a bay in its south wall; the east one is
/// dark, entered through a bent corridor from its north wall that lets in
/// neither the sun nor a straight view of the sky. A test of how light
/// is carried, not of a rule of the game.
///
/// Everything is in the world, in metres; the floors are the ground, at
/// height 0.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LeakRooms {
    /// Inside the lit room, from its floor to its ceiling.
    pub lit_room: Aabb,
    /// Inside the dark room, from its floor to its ceiling.
    pub dark_room: Aabb,
    /// The wall the rooms share, floor to ceiling.
    pub common_wall: Aabb,
    /// The opening of the bay of the lit room, through the thickness of
    /// its south wall.
    pub bay: Aabb,
    /// The opening of the door of the dark room, through the thickness of
    /// its north wall.
    pub doorway: Aabb,
    /// The middle of the floor of the lit room.
    pub lit_centre: FloorPoint,
    /// The middle of the floor of the dark room.
    pub dark_centre: FloorPoint,
    /// A point of the floor of the dark room 0.3 m from the foot of the
    /// common wall, at the middle of that wall: where light leaking
    /// through it would show first.
    pub dark_wall_foot: FloorPoint,
    /// The point matching [`LeakRooms::dark_wall_foot`] on the other side
    /// of the common wall, on the floor of the lit room.
    pub lit_wall_foot: FloorPoint,
}

/// How long each part of the cycle of the shutter lasts, in seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShutterCycle {
    /// Open, at rest, at the start of the cycle.
    pub open: f64,
    /// Sliding shut.
    pub closing: f64,
    /// Closed, at rest.
    pub closed: f64,
    /// Sliding open again.
    pub opening: f64,
}

impl ShutterCycle {
    /// The length of the whole cycle, in seconds.
    #[must_use]
    pub fn length(self) -> f64 {
        self.open + self.closing + self.closed + self.opening
    }
}

/// The shutter of the bay of the lit room of [`LeakRooms`]: a panel that
/// slides along the outside of the wall over the bay and back on a cycle,
/// so that how fast light follows an opening is measured without
/// destruction. Like the searchlight, it is placed by the server's time,
/// the same for every client; it is drawn and stops light, but nothing
/// collides with it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shutter {
    /// The panel where it stands closed, over the bay.
    pub closed: Aabb,
    /// How far it slides from where it stands closed to where it stands
    /// open, beside the bay.
    pub travel: Vec3,
    /// How long it stays open, slides, stays closed and slides back.
    pub cycle: ShutterCycle,
}

impl Shutter {
    /// How far it is closed `seconds` after it started: 0 open, 1 closed,
    /// in between while it slides, at a steady speed.
    #[must_use]
    pub fn share_at(&self, seconds: f64) -> f32 {
        let ShutterCycle {
            open,
            closing,
            closed,
            opening,
        } = self.cycle;
        let time = seconds.rem_euclid(self.cycle.length());
        let share = if time < open {
            0.0
        } else if time < open + closing {
            (time - open) / closing
        } else if time < open + closing + closed {
            1.0
        } else {
            1.0 - (time - open - closing - closed) / opening
        };
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a share from 0 to 1 needs no more than an f32"
        )]
        let share = share as f32;
        share
    }

    /// Where its mesh, [`Shutter::mesh`], is moved to when it is `share`
    /// closed, from 0 open to 1 closed.
    #[must_use]
    pub fn placed_at(&self, share: f32) -> Mat4 {
        Mat4::from_translation(self.offset_at(share))
    }

    /// The panel when it is `share` closed, from 0 open to 1 closed.
    #[must_use]
    pub fn panel_at(&self, share: f32) -> Aabb {
        let offset = self.offset_at(share);
        Aabb::from_corners(self.closed.min() + offset, self.closed.max() + offset)
    }

    /// The panel as a mesh, where it stands closed.
    ///
    /// # Errors
    ///
    /// Fails when a box needs more vertices than a mesh can index.
    pub fn mesh(&self) -> Result<Mesh, MeshTooLarge> {
        Mesh::from_solids([Solid::Box(self.closed)])
    }

    /// How far from where it stands closed it is when `share` closed.
    fn offset_at(&self, share: f32) -> Vec3 {
        self.travel * (1.0 - share.clamp(0.0, 1.0))
    }
}

/// One solid piece of the test ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Block {
    /// What the block stands for.
    pub kind: BlockKind,
    /// The volume the block fills.
    pub solid: Solid,
    /// The name of the surface type it is made of; none for the default
    /// type.
    pub surface: Option<&'static str>,
}

/// A test panel of the firing lane, which faces the firing line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TestPanel {
    /// The name of its surface type.
    pub surface: &'static str,
    /// Its thickness, in metres.
    pub thickness: f32,
    /// How many boards of that thickness stand one behind the other: one,
    /// or the two of a partition.
    pub boards: u8,
    /// The middle of the face it shows the firing line.
    pub face: Vec3,
    /// The middle of the face of the silhouette that stands behind it,
    /// which a round that came through marks.
    pub silhouette: Vec3,
}

/// A plate of the firing lane for ricochets: it climbs away from the
/// firing line, so that a level shot meets it at the angle of its slope.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TestPlate {
    /// The name of its surface type.
    pub surface: &'static str,
    /// Its slope, in radians.
    pub slope: f32,
    /// The middle of its sloped face.
    pub middle: Vec3,
}

/// The grey test ground reused by the first steps of the roadmap.
#[derive(Debug, Clone, PartialEq)]
pub struct TestGround {
    blocks: Vec<Block>,
    panels: Vec<TestPanel>,
    far_panel: Option<TestPanel>,
    plates: Vec<TestPlate>,
    fence: WireFence,
    line: OverheadLine,
}

impl TestGround {
    /// Builds the test ground.
    #[must_use]
    pub fn generate() -> Self {
        let [first_pole, second_pole] = LINE_POLES.map(|(x, y)| Vec3::new(x, y, 0.0));
        let mut ground = Self {
            blocks: Vec::new(),
            panels: Vec::new(),
            far_panel: None,
            plates: Vec::new(),
            fence: WireFence::new(
                Vec3::new(FENCE_NORTH_END.0, FENCE_NORTH_END.1, 0.0),
                Heading::South,
                FENCE_SPANS,
            ),
            line: OverheadLine::new(first_pole, second_pole),
        };
        ground.add_ground();
        ground.add_room();
        ground.add_terrace();
        ground.add_staircase();
        ground.add_crates();
        ground.add_corridor();
        ground.add_firing_lane();
        ground.add_test_panels();
        ground.add_ricochet_plates();
        ground.add_climb_walls();
        ground.add_low_passages();
        ground.add_ramps();
        ground.add_leak_rooms();
        ground
    }

    /// Every solid piece of the scene.
    #[must_use]
    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// Every volume to collide against, with the surface type it names:
    /// the blocks, the posts of the wire fence and the poles of the
    /// overhead line, and the mesh of the fence as one thin box, which
    /// rounds go through. The cables collide with nothing.
    pub fn solids(&self) -> impl Iterator<Item = SurfacedSolid> {
        let blocks = self.blocks.iter().map(|block| SurfacedSolid {
            solid: block.solid,
            surface: block.surface,
        });
        let posts = self
            .fence
            .post_bounds()
            .into_iter()
            .chain(self.line.pole_bounds())
            .map(|bounds| SurfacedSolid::from(Solid::Box(bounds)));
        let panel = SurfacedSolid {
            solid: Solid::Box(self.fence.panel()),
            surface: Some(WIRE_MESH_SURFACE),
        };
        blocks.chain(posts).chain([panel])
    }

    /// The fence of welded wire mesh west of the open ground.
    #[must_use]
    pub fn wire_fence(&self) -> WireFence {
        self.fence
    }

    /// The overhead line south of the fence.
    #[must_use]
    pub fn overhead_line(&self) -> OverheadLine {
        self.line
    }

    /// What is drawn from meshes of its own rather than from the blocks:
    /// the wires of the fence, which show the surface type of the mesh;
    /// its posts; the poles of the line with their cross-arms, all of
    /// galvanised metal; and the cables, of rubber. The wires and the
    /// cables are drawn whole; the posts and the poles have lighter levels
    /// of detail as the rest of the scenery.
    ///
    /// # Errors
    ///
    /// Fails when a part needs more vertices than a mesh can index.
    pub fn fittings(&self) -> Result<Vec<Fitting>, MeshTooLarge> {
        let steel = |mesh| Fitting {
            mesh,
            material: GeneratedMaterial::GalvanisedMetal,
            surface: None,
            whole: false,
        };
        Ok(vec![
            Fitting {
                mesh: self.fence.wire_mesh()?,
                material: GeneratedMaterial::GalvanisedMetal,
                surface: Some(WIRE_MESH_SURFACE),
                whole: true,
            },
            steel(self.fence.post_mesh()?),
            steel(self.line.pole_mesh()?),
            Fitting {
                mesh: self.line.cable_mesh()?,
                material: GeneratedMaterial::Rubber,
                surface: None,
                whole: true,
            },
        ])
    }

    /// The test panels near the firing line, row after row: the rows west
    /// of the middle of the lane, then those east of it, each from the
    /// middle outwards.
    #[must_use]
    pub fn panels(&self) -> &[TestPanel] {
        &self.panels
    }

    /// The panel that stands far down the lane, the same as one of the
    /// near ones.
    #[must_use]
    pub fn far_panel(&self) -> Option<TestPanel> {
        self.far_panel
    }

    /// The plates for ricochets.
    #[must_use]
    pub fn plates(&self) -> &[TestPlate] {
        &self.plates
    }

    /// The names of the surface types the panels and the plates are made
    /// of, each once, in the order of the names.
    #[must_use]
    pub fn panel_surfaces(&self) -> Vec<&'static str> {
        let mut names: Vec<&'static str> = self
            .blocks
            .iter()
            .filter_map(|block| block.surface)
            .collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    /// Builds one mesh out of every block made of the surface type named
    /// `surface`.
    ///
    /// # Errors
    ///
    /// Fails when the blocks need more vertices than a mesh can index.
    pub fn mesh_of_surface(&self, surface: &str) -> Result<Mesh, MeshTooLarge> {
        Mesh::from_solids(
            self.blocks
                .iter()
                .filter(|block| block.surface == Some(surface))
                .map(|block| block.solid),
        )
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

    /// The searchlight of the firing lane and its rail.
    #[must_use]
    pub fn spot_rail(&self) -> SpotRail {
        let (near, far) = SPOT_RAIL_ENDS;
        let (inner_angle, outer_angle) = SPOT_CONE;
        SpotRail {
            light: LightSettings {
                name: None,
                shape: LightShape::Spot {
                    inner_angle,
                    outer_angle,
                },
                position: (0.0, 0.0, 0.0),
                // Turned around X, the beam leans from straight down
                // towards +Y, the far end of the lane.
                rotation: (SPOT_TILT, 0.0, 0.0),
                lumens: SPOT_LUMENS,
                colour: LightColour::Temperature(SPOT_TEMPERATURE),
                attenuation_radius: SPOT_REACH,
                casts_shadow: true,
                mobility: Mobility::Mobile,
                priority: true,
                switch: None,
                glow: None,
                on: true,
            },
            from: Vec3::new(0.0, lane_start() + near, SPOT_RAIL_HEIGHT),
            to: Vec3::new(0.0, lane_start() + far, SPOT_RAIL_HEIGHT),
            speed: SPOT_RAIL_SPEED,
        }
    }

    /// The pair of rooms that measures light leaking through a wall.
    #[must_use]
    pub fn leak_rooms(&self) -> LeakRooms {
        leak_rooms_layout()
    }

    /// The shutter of the bay of the lit room of the pair.
    #[must_use]
    pub fn shutter(&self) -> Shutter {
        let bay = leak_rooms_layout().bay;
        let outside = bay.min().y - SHUTTER_GAP;
        let closed = Aabb::from_corners(
            Vec3::new(
                bay.min().x - SHUTTER_OVERLAP,
                outside - SHUTTER_THICKNESS,
                0.0,
            ),
            Vec3::new(
                bay.max().x + SHUTTER_OVERLAP,
                outside,
                bay.max().z + SHUTTER_OVERLAP,
            ),
        );
        Shutter {
            closed,
            // Eastwards, along the dark room's south wall, by its own width.
            travel: Vec3::X * closed.size().x,
            cycle: ShutterCycle {
                open: SHUTTER_OPEN_SECONDS,
                closing: SHUTTER_CLOSING_SECONDS,
                closed: SHUTTER_CLOSED_SECONDS,
                opening: SHUTTER_OPENING_SECONDS,
            },
        }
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
        Mesh::from_solids(
            self.blocks
                .iter()
                .filter(|block| block.kind == kind)
                .map(|block| block.solid),
        )
    }

    fn add(&mut self, kind: BlockKind, a: Vec3, b: Vec3) {
        self.blocks.push(Block {
            kind,
            solid: Solid::Box(Aabb::from_corners(a, b)),
            surface: None,
        });
    }

    fn add_ramp(&mut self, a: Vec3, b: Vec3, rise: Heading) {
        self.blocks.push(Block {
            kind: BlockKind::Ramp,
            solid: Solid::Wedge(Wedge::new(Aabb::from_corners(a, b), rise)),
            surface: None,
        });
    }

    /// Adds a test panel whose near face has its foot at `foot`, and the
    /// silhouette behind it.
    fn add_panel(
        &mut self,
        surface: &'static str,
        thickness: f32,
        boards: u8,
        foot: Vec3,
    ) -> TestPanel {
        let half_width = Vec3::X * (PANEL_WIDTH / 2.0);
        let (_, _, air) = PANEL_PAIR;
        let mut far = foot.y;
        for board in 0..boards {
            let near = foot.y + f32::from(board) * (thickness + air);
            far = near + thickness;
            self.blocks.push(Block {
                kind: BlockKind::Panel,
                solid: Solid::Box(Aabb::from_corners(
                    Vec3::new(foot.x, near, 0.0) - half_width,
                    Vec3::new(foot.x, far, PANEL_HEIGHT) + half_width,
                )),
                surface: Some(surface),
            });
        }
        let behind = far + PANEL_SILHOUETTE_GAP;
        self.add(
            BlockKind::Silhouette,
            Vec3::new(foot.x - SILHOUETTE_WIDTH / 2.0, behind, 0.0),
            Vec3::new(
                foot.x + SILHOUETTE_WIDTH / 2.0,
                behind + SILHOUETTE_THICKNESS,
                SILHOUETTE_HEIGHT,
            ),
        );
        TestPanel {
            surface,
            thickness,
            boards,
            face: Vec3::new(foot.x, foot.y, PANEL_HEIGHT / 2.0),
            silhouette: Vec3::new(foot.x, behind, SILHOUETTE_HEIGHT / 2.0),
        }
    }

    /// The rows of test panels on either side of the middle of the lane,
    /// and the panel far down the lane.
    fn add_test_panels(&mut self) {
        let near = lane_start() + PANEL_DISTANCE;
        let (pair_surface, pair_thickness, _) = PANEL_PAIR;
        for (side, rows, pairs) in [
            (-1.0, &WEST_PANEL_ROWS[..], 0_u8),
            (1.0, &EAST_PANEL_ROWS[..], 1),
        ] {
            let single = rows.iter().flat_map(|(surface, thicknesses)| {
                thicknesses
                    .iter()
                    .map(move |thickness| (*surface, *thickness, 1_u8))
            });
            let paired = (0..pairs).map(|_| (pair_surface, pair_thickness, 2_u8));
            let mut offset = PANEL_CLEAR_HALF_WIDTH + PANEL_SPACING / 2.0;
            for (surface, thickness, boards) in single.chain(paired) {
                let foot = Vec3::new(side * offset, near, 0.0);
                let panel = self.add_panel(surface, thickness, boards, foot);
                self.panels.push(panel);
                offset += PANEL_SPACING;
            }
        }
        let (surface, thickness, distance, offset) = FAR_PANEL;
        let foot = Vec3::new(offset, lane_start() + distance, 0.0);
        self.far_panel = Some(self.add_panel(surface, thickness, 1, foot));
    }

    /// The plates for ricochets: each a wedge of its surface type on a
    /// base, with a wall behind it to catch what bounces.
    fn add_ricochet_plates(&mut self) {
        let low_end = lane_start() + PLATE_DISTANCE;
        for (surface, slope, offset) in PLATES {
            let high_end = low_end + PLATE_RISE / slope.tan();
            let (west, east) = (offset - PLATE_WIDTH / 2.0, offset + PLATE_WIDTH / 2.0);
            let top = PLATE_BASE_HEIGHT + PLATE_RISE;
            self.add(
                BlockKind::Structure,
                Vec3::new(west, low_end, 0.0),
                Vec3::new(east, high_end, PLATE_BASE_HEIGHT),
            );
            let plate = Aabb::from_corners(
                Vec3::new(west, low_end, PLATE_BASE_HEIGHT),
                Vec3::new(east, high_end, top),
            );
            self.blocks.push(Block {
                kind: BlockKind::Panel,
                solid: Solid::Wedge(Wedge::new(plate, Heading::North)),
                surface: Some(surface),
            });
            let behind = high_end + PLATE_CATCH_GAP;
            self.add(
                BlockKind::Structure,
                Vec3::new(offset - PLATE_CATCH_WIDTH / 2.0, behind, 0.0),
                Vec3::new(
                    offset + PLATE_CATCH_WIDTH / 2.0,
                    behind + WALL_THICKNESS,
                    PLATE_CATCH_HEIGHT,
                ),
            );
            self.plates.push(TestPlate {
                surface,
                slope,
                middle: Vec3::new(
                    offset,
                    f32::midpoint(low_end, high_end),
                    f32::midpoint(PLATE_BASE_HEIGHT, top),
                ),
            });
        }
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

impl TestGround {
    /// The pair of rooms that measures light leaking through a wall: their
    /// walls, the slab over both and the bent corridor into the dark one.
    /// The west and east walls cover the corners; the common wall runs
    /// between the south and north walls.
    fn add_leak_rooms(&mut self) {
        let LeakRooms {
            lit_room,
            dark_room,
            common_wall,
            bay,
            doorway,
            ..
        } = leak_rooms_layout();
        let (west, east) = (lit_room.min().x, dark_room.max().x);
        let (south, north) = (lit_room.min().y, lit_room.max().y);
        let (thickness, height) = (WALL_THICKNESS, ROOM_HEIGHT);
        let mut wall = |(x_from, y_from, z_from): (f32, f32, f32), (x_to, y_to, z_to)| {
            self.add(
                BlockKind::Structure,
                Vec3::new(x_from, y_from, z_from),
                Vec3::new(x_to, y_to, z_to),
            );
        };
        wall(
            (west - thickness, south - thickness, 0.0),
            (west, north + thickness, height),
        );
        wall(
            (east, south - thickness, 0.0),
            (east + thickness, north + thickness, height),
        );
        wall(common_wall.min().into(), common_wall.max().into());
        // The south wall, with the bay and the lintel above it.
        wall((west, south - thickness, 0.0), (bay.min().x, south, height));
        wall((bay.max().x, south - thickness, 0.0), (east, south, height));
        wall(
            (bay.min().x, south - thickness, bay.max().z),
            (bay.max().x, south, height),
        );
        // The north wall, with the door of the dark room and its lintel.
        wall(
            (west, north, 0.0),
            (doorway.min().x, north + thickness, height),
        );
        wall(
            (doorway.max().x, north, 0.0),
            (east, north + thickness, height),
        );
        wall(
            (doorway.min().x, north, DOOR_HEIGHT),
            (doorway.max().x, north + thickness, height),
        );
        wall(
            (west - thickness, south - thickness, height),
            (east + thickness, north + thickness, height + SLAB_THICKNESS),
        );
        self.add_bent_corridor(doorway);
    }

    /// The corridor into the dark room from its door, `doorway`: a first
    /// leg north, a second east from its side, open at its end, both
    /// roofed.
    fn add_bent_corridor(&mut self, doorway: Aabb) {
        let (first, second) = BENT_CORRIDOR_LEGS;
        let (half_width, thickness) = (CORRIDOR_HALF_WIDTH, WALL_THICKNESS);
        let (height, roof) = (CORRIDOR_HEIGHT, CORRIDOR_HEIGHT + SLAB_THICKNESS);
        let middle = doorway.center().x;
        let start = doorway.max().y;
        // The inner face of the north wall of both legs.
        let far = start + first;
        // The inner face of the south wall of the second leg.
        let turn = far - 2.0 * half_width;
        let (west, east) = (middle - half_width, middle + half_width);
        let end = east + second;
        let pieces = [
            // The west wall of the first leg, round the corner.
            (
                (west - thickness, start, 0.0),
                (west, far + thickness, height),
            ),
            // The north wall of both legs.
            ((west, far, 0.0), (end, far + thickness, height)),
            // The east wall of the first leg, up to the second.
            (
                (east, start, 0.0),
                (east + thickness, turn - thickness, height),
            ),
            // The south wall of the second leg.
            ((east, turn - thickness, 0.0), (end, turn, height)),
            // The roof of the first leg, then of the second.
            (
                (west - thickness, start, height),
                (east + thickness, far + thickness, roof),
            ),
            (
                (east + thickness, turn - thickness, height),
                (end, far + thickness, roof),
            ),
        ];
        for ((x_from, y_from, z_from), (x_to, y_to, z_to)) in pieces {
            self.add(
                BlockKind::Structure,
                Vec3::new(x_from, y_from, z_from),
                Vec3::new(x_to, y_to, z_to),
            );
        }
    }
}

/// Where the pair of rooms that measures light leaking through a wall
/// stands, and where light is measured in it.
fn leak_rooms_layout() -> LeakRooms {
    let (west_face, south_face) = LEAK_ROOMS_CORNER;
    let thickness = WALL_THICKNESS;
    let (west, south) = (west_face + thickness, south_face + thickness);
    let north = south + LEAK_ROOM_SIZE;
    let room_from = |west: f32| {
        Aabb::from_corners(
            Vec3::new(west, south, 0.0),
            Vec3::new(west + LEAK_ROOM_SIZE, north, ROOM_HEIGHT),
        )
    };
    let lit_room = room_from(west);
    let dark_room = room_from(lit_room.max().x + thickness);
    let common_wall = Aabb::from_corners(
        Vec3::new(lit_room.max().x, south, 0.0),
        Vec3::new(dark_room.min().x, north, ROOM_HEIGHT),
    );
    let (bay_width, bay_height) = BAY_SIZE;
    let bay_west = west + BAY_WEST_OFFSET;
    let bay = Aabb::from_corners(
        Vec3::new(bay_west, south_face, 0.0),
        Vec3::new(bay_west + bay_width, south, bay_height),
    );
    let door_middle = dark_room.center().x;
    let doorway = Aabb::from_corners(
        Vec3::new(door_middle - DOOR_HALF_WIDTH, north, 0.0),
        Vec3::new(
            door_middle + DOOR_HALF_WIDTH,
            north + thickness,
            DOOR_HEIGHT,
        ),
    );
    let middle = lit_room.center().y;
    let on_floor = |x: f32| FloorPoint {
        position: Vec3::new(x, middle, 0.0),
        normal: Vec3::Z,
    };
    LeakRooms {
        lit_room,
        dark_room,
        common_wall,
        bay,
        doorway,
        lit_centre: on_floor(lit_room.center().x),
        dark_centre: on_floor(dark_room.center().x),
        dark_wall_foot: on_floor(common_wall.max().x + WALL_FOOT_DISTANCE),
        lit_wall_foot: on_floor(common_wall.min().x - WALL_FOOT_DISTANCE),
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
        // Those of the row along the west side: the others stand behind
        // the test panels.
        let distances: Vec<f32> = blocks_of(&ground, BlockKind::Silhouette)
            .into_iter()
            .filter(|silhouette| (silhouette.center().x - LANE_SILHOUETTE_OFFSET).abs() < TOLERANCE)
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
    fn the_searchlight_runs_to_and_fro_above_the_lane_lighting_down_its_length() {
        let ground = TestGround::generate();
        let rail = ground.spot_rail();
        let settings = coriolis_core::content::ModelSettings {
            lights: vec![rail.light.clone()],
            ..coriolis_core::content::ModelSettings::default()
        };
        coriolis_core::data::Record::validate(&settings).unwrap();
        assert!(rail.light.priority);
        assert_eq!(rail.light.mobility, Mobility::Mobile);
        let length = rail.from.distance(rail.to);
        let lap = f64::from(length / rail.speed);
        assert!(rail.share_at(0.0).abs() < 1e-6);
        assert!((rail.share_at(lap / 2.0) - 0.5).abs() < 1e-4);
        assert!((rail.share_at(lap) - 1.0).abs() < 1e-4);
        assert!((rail.share_at(1.5 * lap) - 0.5).abs() < 1e-4);
        assert!(rail.share_at(2.0 * lap).abs() < 1e-4);
        for share in [0.0, 0.5, 1.0] {
            let placed = rail.placed_at(share);
            assert!(placed.position.x.abs() < LANE_HALF_WIDTH);
            assert!(placed.position.z > SILHOUETTE_HEIGHT);
            // Down and towards the far end of the lane.
            assert!(placed.direction.z < 0.0 && placed.direction.y > 0.0);
            assert!(placed.direction.x.abs() < 1e-6);
        }
    }

    #[test]
    fn a_held_target_stands_still_on_its_track_looking_the_same_way() {
        for track in TestGround::generate().target_tracks() {
            for share in [0.0, 0.25, 1.0] {
                let held = track.held_at(share);
                assert_eq!(held.pace, TargetPace::Still);
                assert!(held.from.distance(track.from.lerp(track.to, share)) < 1e-5);
                assert!((held.to - held.from).distance(track.to - track.from) < 1e-5);
            }
        }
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
            let is_made_of_boxes = !matches!(kind, BlockKind::Ramp | BlockKind::Panel);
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
            .filter(|block| block.kind == BlockKind::Ramp)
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

    /// Whether the straight way from `from` to `to` passes through a
    /// block other than `but`.
    fn is_blocked(ground: &TestGround, from: Vec3, to: Vec3, but: Option<Aabb>) -> bool {
        let length = from.distance(to);
        let direction = (to - from) / length;
        ground.blocks().iter().any(|block| {
            Some(block.solid.bounds()) != but
                && block
                    .solid
                    .line_span(from, direction)
                    .is_some_and(|(enters, leaves)| enters < length && leaves > 0.0)
        })
    }

    #[test]
    fn each_row_of_panels_grows_in_thickness_and_has_its_silhouettes() {
        let ground = TestGround::generate();
        let panels = ground.panels();
        let single: Vec<&TestPanel> = panels.iter().filter(|panel| panel.boards == 1).collect();
        for surface in ["wood", "plasterboard", "glass", "concrete", "metal"] {
            let row: Vec<f32> = single
                .iter()
                .filter(|panel| panel.surface == surface)
                .map(|panel| panel.thickness)
                .collect();
            assert!(row.len() >= 3, "{surface}");
            assert!(row.is_sorted_by(|thin, thick| thin < thick), "{surface}");
        }
        assert_eq!(
            ground.panel_surfaces(),
            ["concrete", "glass", "metal", "plasterboard", "wood"]
        );
        // One partition of two boards.
        let pairs: Vec<&TestPanel> = panels.iter().filter(|panel| panel.boards == 2).collect();
        assert_eq!(pairs.len(), 1);

        let near = lane_start() + PANEL_DISTANCE;
        for panel in panels.iter().chain(&ground.far_panel()) {
            let is_far = Some(*panel) == ground.far_panel();
            assert!(is_far || (panel.face.y - near).abs() < TOLERANCE);
            assert!(panel.face.x.abs() + PANEL_WIDTH / 2.0 < LANE_HALF_WIDTH);
            // A level shot at the middle of the panel meets it first and,
            // behind whatever it is made of, its silhouette.
            let from = panel.face - Vec3::Y * 5.0;
            let blocks: Vec<&Block> = ground
                .blocks()
                .iter()
                .filter(|block| {
                    block
                        .solid
                        .line_span(from, Vec3::Y)
                        .is_some_and(|(enters, _)| enters > 0.0 && enters < 10.0)
                })
                .collect();
            assert_eq!(blocks.len(), usize::from(panel.boards) + 1, "{panel:?}");
            let (last, boards) = blocks.split_last().unwrap();
            assert!(boards.iter().all(|board| board.kind == BlockKind::Panel
                && board.surface == Some(panel.surface)
                && (board.solid.bounds().size().y - panel.thickness).abs() < TOLERANCE));
            assert_eq!(last.kind, BlockKind::Silhouette);
            assert!((last.solid.bounds().min().y - panel.silhouette.y).abs() < TOLERANCE);
        }
        // The far panel is one of the near ones, far away.
        let far = ground.far_panel().unwrap();
        assert!(single.iter().any(|panel| {
            panel.surface == far.surface && (panel.thickness - far.thickness).abs() < TOLERANCE
        }));
        assert!(far.face.y - lane_start() > 200.0 && far.face.y < lane_end());
    }

    #[test]
    fn plates_climb_away_from_the_firing_line_at_their_slope() {
        let ground = TestGround::generate();
        assert_eq!(ground.plates().len(), PLATES.len());
        for plate in ground.plates() {
            let wedge = ground
                .blocks()
                .iter()
                .find_map(|block| match block.solid {
                    Solid::Wedge(wedge)
                        if block.surface == Some(plate.surface)
                            && wedge.bounds().center().abs_diff_eq(plate.middle, TOLERANCE) =>
                    {
                        Some(wedge)
                    }
                    _ => None,
                })
                .unwrap();
            assert_eq!(wedge.rise(), Heading::North);
            assert!(((wedge.height() / wedge.run()).atan() - plate.slope).abs() < TOLERANCE);
            // A level shot from a standing shooter meets the slope.
            let bounds = wedge.bounds();
            assert!(bounds.min().z < 1.5 && bounds.max().z > 1.6);
            // What bounces off it, at twice the slope, is caught by the
            // wall behind, wherever on the plate it bounced.
            let catch = ground
                .blocks()
                .iter()
                .map(|block| block.solid.bounds())
                .find(|block| {
                    block.min().y > bounds.max().y
                        && block.min().y < bounds.max().y + 2.0 * PLATE_CATCH_GAP
                        && block.min().x <= bounds.min().x
                        && block.max().x >= bounds.max().x
                })
                .unwrap();
            let climb = (2.0 * plate.slope).tan();
            let highest = bounds.min().z + (catch.min().y - bounds.min().y) * climb;
            assert!(highest < catch.max().z, "{plate:?}: {highest}");
        }
        // For each type, one plate on either side of the angle its
        // shipped values let a round bounce under.
        for (surface, bounces_under) in [("metal", 20.0_f32), ("concrete", 12.0)] {
            let slopes: Vec<f32> = ground
                .plates()
                .iter()
                .filter(|plate| plate.surface == surface)
                .map(|plate| plate.slope.to_degrees())
                .collect();
            assert!(
                slopes.iter().any(|slope| *slope < bounces_under),
                "{surface}"
            );
            assert!(
                slopes.iter().any(|slope| *slope > bounces_under),
                "{surface}"
            );
        }
    }

    #[test]
    fn the_lines_of_fire_down_the_lane_stay_clear() {
        const EYE_HEIGHT: f32 = 1.6;
        let ground = TestGround::generate();
        // From anywhere across the mouth of the corridor, on the firing
        // line.
        for across in [-CORRIDOR_HALF_WIDTH, 0.0, CORRIDOR_HALF_WIDTH] {
            let eye = Vec3::new(across, lane_start(), EYE_HEIGHT);
            // The silhouettes along the west side.
            for distance in LANE_SILHOUETTES {
                let silhouette = ground
                    .blocks()
                    .iter()
                    .map(|block| block.solid.bounds())
                    .find(|block| {
                        (block.max().y - lane_start() - distance).abs() < TOLERANCE
                            && (block.center().x - LANE_SILHOUETTE_OFFSET).abs() < TOLERANCE
                    })
                    .unwrap();
                for side in [-0.2, 0.0, 0.2] {
                    let target = silhouette.center() + Vec3::X * side;
                    assert!(
                        !is_blocked(&ground, eye, target, Some(silhouette)),
                        "{across} to the silhouette at {distance} m"
                    );
                }
            }
            // The targets, wherever they are on their way, from head to
            // knee.
            for track in ground.target_tracks() {
                for share in [0.0, 0.25, 0.5, 0.75, 1.0] {
                    for height in [0.5, 1.0, 1.7] {
                        let target = track.from.lerp(track.to, share) + Vec3::Z * height;
                        assert!(
                            !is_blocked(&ground, eye, target, None),
                            "{across} to {target}"
                        );
                    }
                }
            }
        }
    }

    /// The box around every vertex of a mesh.
    fn bounds_of(mesh: &Mesh) -> Aabb {
        let points = mesh
            .vertices()
            .iter()
            .map(|vertex| Vec3::from_array(vertex.position));
        let low = points.clone().fold(Vec3::INFINITY, Vec3::min);
        let high = points.fold(Vec3::NEG_INFINITY, Vec3::max);
        Aabb::from_corners(low, high)
    }

    #[test]
    fn the_wires_of_the_fence_keep_their_thickness_and_spacing() {
        const WIRE: f32 = 0.003;
        const SPACING: f32 = 0.05;
        let (level, upright): (Vec<Aabb>, Vec<Aabb>) = TestGround::generate()
            .wire_fence()
            .wires()
            .into_iter()
            .partition(|wire| wire.size().y > wire.size().z);
        // Squares of 5 cm over 20 m and nearly 2 m.
        assert_eq!(level.len(), 40);
        assert_eq!(upright.len(), 401);
        for wire in &level {
            let size = wire.size();
            assert!((size.x - WIRE).abs() < TOLERANCE && (size.z - WIRE).abs() < TOLERANCE);
            assert!(size.y > 20.0, "{wire:?}");
        }
        for wire in &upright {
            let size = wire.size();
            assert!((size.x - WIRE).abs() < TOLERANCE && (size.y - WIRE).abs() < TOLERANCE);
            assert!(size.z > 1.9, "{wire:?}");
        }
        for pair in level.windows(2) {
            assert!((pair[1].center().z - pair[0].center().z - SPACING).abs() < TOLERANCE);
        }
        // The fence runs south from its first post.
        for pair in upright.windows(2) {
            assert!((pair[0].center().y - pair[1].center().y - SPACING).abs() < TOLERANCE);
        }
        // The upright wires lie against the level ones, as the two layers
        // of a welded panel, without sharing volume.
        for wire in &level {
            assert!(upright.iter().all(|other| !wire.overlaps(*other)));
            assert!((wire.max().x - upright[0].min().x).abs() < TOLERANCE);
        }
    }

    #[test]
    fn the_fence_spans_its_length_and_height_with_a_post_every_two_metres_and_a_half() {
        let ground = TestGround::generate();
        let fence = ground.wire_fence();
        let posts = fence.post_bounds();
        assert_eq!(posts.len(), 9);
        for post in &posts {
            let size = post.size();
            assert!((size.x - 0.06).abs() < TOLERANCE && (size.y - 0.06).abs() < TOLERANCE);
            assert!((size.z - 2.0).abs() < TOLERANCE && post.min().z.abs() < TOLERANCE);
        }
        for pair in posts.windows(2) {
            assert!((pair[0].center().y - pair[1].center().y - 2.5).abs() < TOLERANCE);
            assert!((pair[0].center().x - pair[1].center().x).abs() < TOLERANCE);
        }
        let panel = fence.panel();
        assert!((panel.size().y - 20.0).abs() < 0.01, "{panel:?}");
        assert!(panel.min().z < 0.1 && panel.max().z > 1.99, "{panel:?}");
        assert!(panel.size().x < 0.01, "{panel:?}");
        // Characters collide with the posts, the poles and the panel;
        // rounds go through the panel.
        let solids: Vec<SurfacedSolid> = ground.solids().collect();
        let poles = ground.overhead_line().pole_bounds();
        for post in posts.iter().chain(&poles) {
            assert!(solids.contains(&SurfacedSolid::from(Solid::Box(*post))));
        }
        assert!(solids.contains(&SurfacedSolid {
            solid: Solid::Box(panel),
            surface: Some("wire_mesh"),
        }));
        assert_eq!(
            solids.len(),
            ground.blocks().len() + posts.len() + poles.len() + 1
        );
    }

    #[test]
    fn the_cables_hang_between_their_poles_and_sag_within_bounds() {
        let line = TestGround::generate().overhead_line();
        let [first, second] = line.poles();
        let span = first.distance(second);
        assert!((30.0..=40.0).contains(&span), "{span}");
        for pole in line.pole_bounds() {
            assert!((pole.size().z - 8.0).abs() < TOLERANCE);
        }
        let cables = line.cables();
        assert_eq!(cables.len(), 3);
        for cable in &cables {
            let (start, end) = (cable[0], cable[cable.len() - 1]);
            // Each end rests near the top of a pole.
            for (end, pole) in [(start, first), (end, second)] {
                assert!((end - pole).truncate().length() < 1.0, "{end}");
                assert!((7.0..8.0).contains(&end.z), "{end}");
            }
            let lowest = cable
                .iter()
                .map(|point| point.z)
                .fold(f32::INFINITY, f32::min);
            let sag = start.z - lowest;
            assert!((0.3..=1.5).contains(&sag), "{sag}");
            // Lowest at its middle, out of anyone's reach.
            let middle = cable.len() / 2;
            assert!((cable[middle].z - lowest).abs() < TOLERANCE);
            assert!(
                cable[..=middle]
                    .windows(2)
                    .all(|pair| pair[1].z <= pair[0].z)
            );
            assert!(
                cable[middle..]
                    .windows(2)
                    .all(|pair| pair[1].z >= pair[0].z)
            );
            assert!(lowest > 6.0, "{lowest}");
        }
        for pair in cables.windows(2) {
            assert!(pair[0][0].distance(pair[1][0]) > 0.4);
        }
        // The line runs east: its cables, 1.5 cm thick, lie 50 cm apart
        // across it.
        let across = bounds_of(&line.cable_mesh().unwrap()).size().y;
        assert!((across - 1.0 - 0.015).abs() < 1e-3, "{across}");
    }

    #[test]
    fn the_fence_and_the_line_keep_clear_of_the_lane_the_searchlight_and_the_ways() {
        let ground = TestGround::generate();
        let lane_side = LANE_HALF_WIDTH + WALL_THICKNESS;
        let in_front_of_the_firing_line = lane_start() - FIRING_LINE_SIZE;
        let rail = ground.spot_rail();
        for end in [rail.from, rail.to] {
            assert!(end.y > in_front_of_the_firing_line && end.x.abs() < lane_side);
        }
        let (fence, line) = (ground.wire_fence(), ground.overhead_line());
        let parts = [
            fence.wire_mesh(),
            fence.post_mesh(),
            line.pole_mesh(),
            line.cable_mesh(),
        ];
        for part in parts {
            let bounds = bounds_of(&part.unwrap());
            // Behind the firing line or beside the lane, never over the
            // lane, which the searchlight's rail runs above.
            assert!(
                bounds.max().y < in_front_of_the_firing_line
                    || bounds.max().x < -lane_side
                    || bounds.min().x > lane_side,
                "{bounds:?}"
            );
            for block in ground.blocks() {
                if block.kind != BlockKind::Ground {
                    assert!(!block.solid.bounds().overlaps(bounds), "{block:?}");
                }
            }
        }
        // The open ground west of the room, where the tests of the client
        // walk, sprint and shoot, holds nothing but the ground, nor does
        // the way of their rounds westwards over the edge of the ground.
        let open_ground = [((-18.0, -26.0), (-8.5, 30.0)), ((-40.0, -1.0), (-8.5, 1.0))];
        for ((west, south), (east, north)) in open_ground {
            let open = Aabb::from_corners(Vec3::new(west, south, 0.0), Vec3::new(east, north, 3.0));
            for solid in ground.solids() {
                let bounds = solid.solid.bounds();
                assert!(bounds.max().z <= 0.0 || !bounds.overlaps(open), "{solid:?}");
            }
        }
    }

    #[test]
    fn the_fittings_are_drawn_in_few_triangles() {
        let fittings = TestGround::generate().fittings().unwrap();
        let triangles: usize = fittings
            .iter()
            .map(|fitting| fitting.mesh.triangle_count())
            .sum();
        assert!(triangles < 10_000, "{triangles}");
        assert_eq!(fittings[0].surface, Some("wire_mesh"));
        assert!(
            fittings[1..]
                .iter()
                .all(|fitting| fitting.surface.is_none())
        );
        // The wires and the cables are drawn whole, the posts and the
        // poles at their levels of detail.
        let whole: Vec<bool> = fittings.iter().map(|fitting| fitting.whole).collect();
        assert_eq!(whole, [true, false, false, true]);
    }

    /// Whether `point` lies inside `bounds`, at least `margin` from
    /// each of its faces.
    fn holds(bounds: Aabb, point: Vec3, margin: f32) -> bool {
        (bounds.min() + Vec3::splat(margin)).cmple(point).all()
            && point.cmple(bounds.max() - Vec3::splat(margin)).all()
    }

    /// The box around the pair of rooms, its corridor and its shutter
    /// wherever it slides.
    fn leak_rooms_bounds(ground: &TestGround) -> Aabb {
        let rooms = ground.leak_rooms();
        let shutter = ground.shutter();
        let parts = ground
            .blocks()
            .iter()
            .map(|block| block.solid.bounds())
            .filter(|bounds| {
                bounds.overlaps(Aabb::from_corners(
                    rooms.lit_room.min() - Vec3::new(1.0, 1.0, 0.0),
                    rooms.dark_room.max() + Vec3::new(1.0, 5.0, 1.0),
                ))
            })
            .chain([shutter.panel_at(0.0), shutter.panel_at(1.0)]);
        let (low, high) = parts.fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), part| {
            (low.min(part.min()), high.max(part.max()))
        });
        Aabb::from_corners(low, high)
    }

    /// The blocks of the pair of rooms.
    fn leak_room_blocks(ground: &TestGround) -> Vec<Aabb> {
        let bounds = leak_rooms_bounds(ground);
        ground
            .blocks()
            .iter()
            .filter(|block| block.kind != BlockKind::Ground)
            .map(|block| block.solid.bounds())
            .filter(|block| block.overlaps(bounds))
            .collect()
    }

    #[test]
    fn the_leak_rooms_share_one_wall_under_one_slab_and_every_wall_is_twenty_centimetres_thick() {
        let ground = TestGround::generate();
        let rooms = ground.leak_rooms();
        for room in [rooms.lit_room, rooms.dark_room] {
            assert!(
                room.size().abs_diff_eq(Vec3::new(6.0, 6.0, 3.0), TOLERANCE),
                "{room:?}"
            );
            assert!(room.min().z.abs() < TOLERANCE);
        }
        // Side by side, west and east, one wall 20 cm thick between them.
        let wall = rooms.common_wall;
        assert!((wall.size().x - 0.2).abs() < TOLERANCE);
        assert!((wall.min().x - rooms.lit_room.max().x).abs() < TOLERANCE);
        assert!((wall.max().x - rooms.dark_room.min().x).abs() < TOLERANCE);
        assert!((rooms.lit_room.min().y - rooms.dark_room.min().y).abs() < TOLERANCE);
        let blocks = leak_room_blocks(&ground);
        assert!(blocks.contains(&wall));
        // Walls and slabs are closed volumes 20 cm thick, never a plane.
        for block in &blocks {
            assert!(block.size().min_element() > 0.2 - TOLERANCE, "{block:?}");
        }
        // One slab 20 cm thick covers both rooms and the common wall.
        let slabs: Vec<&Aabb> = blocks
            .iter()
            .filter(|block| (block.min().z - ROOM_HEIGHT).abs() < TOLERANCE)
            .collect();
        assert_eq!(slabs.len(), 1);
        let slab = slabs[0];
        assert!((slab.size().z - 0.2).abs() < TOLERANCE);
        assert!(
            slab.min()
                .truncate()
                .cmple(rooms.lit_room.min().truncate())
                .all()
        );
        assert!(
            slab.max()
                .truncate()
                .cmpge(rooms.dark_room.max().truncate())
                .all()
        );
        // The bay: about 4 m by 2.2 m, from the floor, in the south wall.
        let bay = rooms.bay;
        assert!((bay.size().x - 4.0).abs() < TOLERANCE && (bay.size().z - 2.2).abs() < TOLERANCE);
        assert!((bay.max().y - rooms.lit_room.min().y).abs() < TOLERANCE);
        assert!(bay.min().x > rooms.lit_room.min().x && bay.max().x < rooms.lit_room.max().x);
        // Nothing stands in the bay or in the doorway.
        for opening in [bay, rooms.doorway] {
            assert!(
                blocks.iter().all(|block| !block.overlaps(opening)),
                "{opening:?}"
            );
        }
    }

    #[test]
    fn the_measure_points_lie_on_the_floors_where_their_names_say() {
        let ground = TestGround::generate();
        let rooms = ground.leak_rooms();
        let wall = rooms.common_wall;
        for (point, room) in [
            (rooms.lit_centre, rooms.lit_room),
            (rooms.dark_centre, rooms.dark_room),
            (rooms.lit_wall_foot, rooms.lit_room),
            (rooms.dark_wall_foot, rooms.dark_room),
        ] {
            assert_eq!(point.normal, Vec3::Z);
            assert!(point.position.z.abs() < TOLERANCE);
            assert!(
                holds(room, point.position + Vec3::Z * 0.1, 0.05),
                "{point:?}"
            );
            // Halfway along the common wall.
            assert!((point.position.y - wall.center().y).abs() < TOLERANCE);
            // Nothing stands on it.
            let above = point.position + Vec3::Z * 0.01;
            assert!(
                ground.blocks().iter().all(|block| {
                    let bounds = block.solid.bounds();
                    !holds(bounds, above, 0.0)
                }),
                "{point:?}"
            );
        }
        assert!((rooms.lit_centre.position.x - rooms.lit_room.center().x).abs() < TOLERANCE);
        assert!((rooms.dark_centre.position.x - rooms.dark_room.center().x).abs() < TOLERANCE);
        assert!((rooms.dark_wall_foot.position.x - wall.max().x - 0.3).abs() < TOLERANCE);
        assert!((wall.min().x - rooms.lit_wall_foot.position.x - 0.3).abs() < TOLERANCE);
    }

    /// Unit directions over the sky, from the horizon to the zenith.
    fn sky_directions() -> Vec<Vec3> {
        const STEPS_AROUND: u16 = 72;
        const STEPS_UP: u16 = 18;
        let mut directions = vec![Vec3::Z];
        for around in 0..STEPS_AROUND {
            let azimuth = f32::from(around) / f32::from(STEPS_AROUND) * std::f32::consts::TAU;
            for up in 0..STEPS_UP {
                let height = f32::from(up) / f32::from(STEPS_UP) * std::f32::consts::FRAC_PI_2;
                directions.push(Vec3::new(
                    azimuth.cos() * height.cos(),
                    azimuth.sin() * height.cos(),
                    height.sin(),
                ));
            }
        }
        directions
    }

    /// Whether a ray from `from` along `direction` meets a block within
    /// a kilometre.
    fn meets_a_block(ground: &TestGround, from: Vec3, direction: Vec3) -> bool {
        const REACH: f32 = 1_000.0;
        ground.blocks().iter().any(|block| {
            block
                .solid
                .line_span(from, direction)
                .is_some_and(|(enters, leaves)| enters < REACH && leaves > 0.0)
        })
    }

    /// Points spread through a room, above its floor and below its
    /// ceiling.
    fn points_in(room: Aabb) -> Vec<Vec3> {
        const MARGIN: f32 = 0.1;
        const SHARES: [f32; 3] = [0.0, 0.5, 1.0];
        let low = room.min() + Vec3::splat(MARGIN);
        let span = room.size() - Vec3::splat(2.0 * MARGIN);
        let mut points = Vec::new();
        for x in SHARES {
            for y in SHARES {
                for z in [0.0, 1.0] {
                    points.push(low + span * Vec3::new(x, y, z));
                }
            }
        }
        points
    }

    #[test]
    fn the_dark_room_sees_no_sky_and_the_lit_one_sees_it_through_its_bay() {
        let ground = TestGround::generate();
        let rooms = ground.leak_rooms();
        let directions = sky_directions();
        for point in points_in(rooms.dark_room) {
            for direction in &directions {
                assert!(
                    meets_a_block(&ground, point, *direction),
                    "{point} sees the sky along {direction}"
                );
            }
        }
        // Nor from the middle of its doorway, looking in or out.
        let threshold = rooms.doorway.center();
        for direction in &directions {
            assert!(meets_a_block(&ground, threshold, *direction), "{direction}");
        }
        // The lit room sees the sky, through its bay only.
        let mut escapes = 0;
        for point in points_in(rooms.lit_room) {
            for direction in &directions {
                if !meets_a_block(&ground, point, *direction) {
                    escapes += 1;
                    let span = Solid::Box(rooms.bay).line_span(point, *direction);
                    assert!(
                        span.is_some_and(|(_, leaves)| leaves > 0.0),
                        "{point} {direction}"
                    );
                }
            }
        }
        assert!(escapes > 0);
    }

    #[test]
    fn the_shutter_stays_open_slides_shut_stays_closed_and_slides_open() {
        let shutter = TestGround::generate().shutter();
        let cycle = shutter.cycle;
        assert_eq!(
            cycle,
            ShutterCycle {
                open: 5.0,
                closing: 0.5,
                closed: 5.0,
                opening: 0.5,
            }
        );
        let length = cycle.length();
        for (seconds, share) in [
            (0.0, 0.0),
            (4.9, 0.0),
            (5.25, 0.5),
            (5.5, 1.0),
            (10.4, 1.0),
            (10.75, 0.5),
            (length, 0.0),
            (length + 5.25, 0.5),
            (-0.25, 0.5),
        ] {
            assert!(
                (shutter.share_at(seconds) - share).abs() < 1e-4,
                "{seconds}: {}",
                shutter.share_at(seconds)
            );
        }
        // Open, it stands where it is drawn when placed open; closed, its
        // mesh where it was built.
        assert_eq!(shutter.placed_at(1.0), Mat4::IDENTITY);
        let open = shutter.panel_at(0.0);
        assert!(
            shutter
                .placed_at(0.0)
                .transform_point3(shutter.closed.min())
                .abs_diff_eq(open.min(), TOLERANCE)
        );
        assert!(
            bounds_of(&shutter.mesh().unwrap())
                .min()
                .abs_diff_eq(shutter.closed.min(), TOLERANCE)
        );
    }

    #[test]
    fn closed_the_shutter_covers_the_bay_beyond_its_edges_and_open_leaves_it_clear() {
        const STEPS: u16 = 8;
        let ground = TestGround::generate();
        let (rooms, shutter) = (ground.leak_rooms(), ground.shutter());
        let bay = rooms.bay;
        let closed = shutter.panel_at(1.0);
        // Over the bay and 20 cm beyond each side and its top, in front of
        // the wall without touching it.
        assert!(closed.min().x <= bay.min().x - 0.2 + TOLERANCE);
        assert!(closed.max().x >= bay.max().x + 0.2 - TOLERANCE);
        assert!(closed.max().z >= bay.max().z + 0.2 - TOLERANCE);
        assert!(closed.min().z.abs() < TOLERANCE);
        assert!(closed.max().y < bay.min().y);
        // From anywhere in the outer face of the bay, every way out to the
        // sky within 60 degrees of straight out meets the closed panel.
        let directions: Vec<Vec3> = sky_directions()
            .into_iter()
            .filter(|direction| direction.angle_between(Vec3::NEG_Y) <= 60.0_f32.to_radians())
            .collect();
        assert!(!directions.is_empty());
        for across in 0..=STEPS {
            for up in 1..=STEPS {
                let share = |step: u16| f32::from(step) / f32::from(STEPS);
                let point = Vec3::new(
                    bay.min().x + bay.size().x * share(across),
                    bay.min().y,
                    bay.size().z * share(up),
                );
                for direction in &directions {
                    let span = Solid::Box(closed).line_span(point, *direction);
                    assert!(
                        span.is_some_and(|(_, leaves)| leaves > 0.0),
                        "{point} {direction}"
                    );
                }
            }
        }
        // Open, it stands beside the bay, along the dark room's wall.
        let open = shutter.panel_at(0.0);
        assert!(open.min().x >= bay.max().x);
        assert!(open.max().x <= rooms.dark_room.max().x);
        // Wherever it slides it meets no block.
        let swept = Aabb::from_corners(closed.min(), open.max());
        for block in ground.blocks() {
            assert!(!block.solid.bounds().overlaps(swept), "{block:?}");
        }
    }

    #[test]
    fn the_leak_rooms_stand_clear_of_everything_else_on_the_test_ground() {
        const CLEARANCE: f32 = 5.0;
        // Around the origin of a model the map places, which none of them
        // outgrows.
        const MODEL_REACH: f32 = 10.0;
        let ground = TestGround::generate();
        let pair = leak_rooms_bounds(&ground);
        let around = Aabb::from_corners(
            pair.min() - Vec3::new(CLEARANCE, CLEARANCE, 0.0),
            pair.max() + Vec3::new(CLEARANCE, CLEARANCE, 0.0),
        );
        // On the ground, with room to walk round it.
        let floor = blocks_of(&ground, BlockKind::Ground)[0];
        assert!(floor.min().x < pair.min().x - 1.5 && floor.max().x > pair.max().x + 1.5);
        assert!(floor.min().y < pair.min().y - 1.5 && floor.max().y > pair.max().y + 1.5);
        // No other block, fitting, way of a target, rail or start point
        // nearby.
        let own = leak_room_blocks(&ground);
        for block in ground.blocks() {
            let bounds = block.solid.bounds();
            if block.kind != BlockKind::Ground && !own.contains(&bounds) {
                assert!(!bounds.overlaps(around), "{block:?}");
            }
        }
        for fitting in ground.fittings().unwrap() {
            assert!(!bounds_of(&fitting.mesh).overlaps(around));
        }
        let rail = ground.spot_rail();
        let tracks = ground.target_tracks();
        let ways = tracks
            .iter()
            .flat_map(|track| [track.from, track.to])
            .chain([rail.from, rail.to])
            .chain(
                ground
                    .start_points()
                    .into_iter()
                    .map(|start| start.position),
            );
        for point in ways {
            assert!(
                !holds(around, point.with_z(around.center().z), 0.0),
                "{point}"
            );
        }
        // Nor any model the map of the test ground places.
        let content = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content");
        let map = coriolis_core::content::read_map(&content, "test_ground");
        assert!(!map.files.is_empty());
        for file in &map.files {
            if let Ok(coriolis_core::content::MapEntry::Object(object)) = &file.entry {
                let (x, y, _) = object.position;
                let reach = Aabb::from_corners(
                    Vec3::new(x - MODEL_REACH, y - MODEL_REACH, pair.min().z),
                    Vec3::new(x + MODEL_REACH, y + MODEL_REACH, pair.max().z),
                );
                assert!(!reach.overlaps(pair), "{:?}", file.file);
            }
        }
    }
}
