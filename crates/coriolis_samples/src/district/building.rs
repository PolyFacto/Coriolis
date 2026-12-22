//! One building of the district: storeys of rooms on both sides of a
//! corridor, a staircase, and door and window openings.
//!
//! A building is laid out in its own space: `u` runs along the corridor,
//! `v` across it and `z` up, from the corner of the building with the
//! smallest coordinates. Along `v` come the outer wall, a row of rooms, the
//! corridor between its two walls, a second row of rooms and the other
//! outer wall. Along `u` the rooms follow each other, one per bay.
//!
//! The staircase takes the place of one room. Seen from its door, a strip
//! of floor runs along the corridor wall; from its left end a flight climbs
//! to a landing against the outer wall, half a storey up, and a second
//! flight comes back from the landing to the right end of the strip of the
//! storey above.

use coriolis_core::math::{Aabb, Vec3};
use coriolis_core::solid::{Heading, Solid};

use super::models::{ObjectModel, PlacedObject};
use super::windows::{CURTAIN_GAP, CURTAIN_THICKNESS, has_lit_curtain};
use super::{DistrictBlock, DistrictKind, Pane};

/// Thickness of every wall.
const WALL_THICKNESS: f32 = 0.2;

/// Width of a room, along the corridor.
const ROOM_WIDTH: f32 = 4.0;

/// Depth of a room, from the corridor wall to the outer wall.
const ROOM_DEPTH: f32 = 5.0;

/// Width of the corridor, between its walls.
const CORRIDOR_WIDTH: f32 = 2.0;

/// Height of a storey, floor to ceiling.
const CEILING_HEIGHT: f32 = 3.0;

/// Thickness of the slab between two storeys, and of the roof.
const SLAB_THICKNESS: f32 = 0.2;

/// Height from one floor to the next.
const STOREY_RISE: f32 = CEILING_HEIGHT + SLAB_THICKNESS;

/// Distance along the corridor from one room to the next.
const BAY_PITCH: f32 = ROOM_WIDTH + WALL_THICKNESS;

/// Width of a door opening.
const DOOR_WIDTH: f32 = 1.0;

/// Height of a door opening.
const DOOR_HEIGHT: f32 = 2.1;

/// Width of a window opening.
const WINDOW_WIDTH: f32 = 1.6;

/// Height of the bottom of a window opening above the floor.
const WINDOW_SILL: f32 = 0.9;

/// Height of the top of a window opening above the floor.
const WINDOW_HEAD: f32 = 2.1;

/// Where the first row of rooms begins, across the building.
const SOUTH_ROOMS_V: f32 = WALL_THICKNESS;

/// Where the wall between the first row of rooms and the corridor begins.
const SOUTH_CORRIDOR_WALL_V: f32 = SOUTH_ROOMS_V + ROOM_DEPTH;

/// Where the corridor begins.
const CORRIDOR_V: f32 = SOUTH_CORRIDOR_WALL_V + WALL_THICKNESS;

/// Where the wall between the corridor and the second row of rooms begins.
const NORTH_CORRIDOR_WALL_V: f32 = CORRIDOR_V + CORRIDOR_WIDTH;

/// Where the second row of rooms begins.
const NORTH_ROOMS_V: f32 = NORTH_CORRIDOR_WALL_V + WALL_THICKNESS;

/// Where the outer wall behind the second row of rooms begins.
const NORTH_WALL_V: f32 = NORTH_ROOMS_V + ROOM_DEPTH;

/// Extent of a building across its corridor.
pub(super) const BUILDING_DEPTH: f32 = NORTH_WALL_V + WALL_THICKNESS;

/// The middle of the corridor, across the building.
const CORRIDOR_MIDDLE_V: f32 = CORRIDOR_V + CORRIDOR_WIDTH / 2.0;

/// The bay whose room of the second row is the staircase.
const STAIR_BAY: u16 = 0;

/// Number of steps of each of the two flights between two storeys.
const FLIGHT_STEPS: u16 = 8;

/// Height gained by each step.
const STEP_RISE: f32 = STOREY_RISE / (2 * FLIGHT_STEPS) as f32;

/// Depth of each step.
const STEP_RUN: f32 = 0.3;

/// Thickness of a step, from its top down: the flights are slabs, with
/// room to walk under them.
const STEP_THICKNESS: f32 = 0.4;

/// Width of a flight.
const FLIGHT_WIDTH: f32 = 1.8;

/// Depth of the strip of floor in front of the flights, and of the landing
/// between them. The two and a flight fill the depth of a room.
const LANDING_DEPTH: f32 = 1.3;

/// Where the flights end and the landing begins, from the corridor wall.
const LANDING_START: f32 = LANDING_DEPTH + STEP_RUN * FLIGHT_STEPS as f32;

/// How far in front of its door the walk to the top of a building starts.
const ENTRANCE_APPROACH: f32 = 2.0;

/// Which axis of the world the corridor of a building runs along.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Axis {
    /// The corridor runs east to west.
    X,
    /// The corridor runs north to south.
    Y,
}

/// Where a building stands and how it is turned.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Frame {
    /// The corner of the building with the smallest coordinates, on the
    /// ground it stands on.
    origin: Vec3,
    /// The axis of the world its corridor runs along.
    along: Axis,
}

impl Frame {
    /// A point of the building in the world.
    fn point(&self, u: f32, v: f32, height: f32) -> Vec3 {
        let across = match self.along {
            Axis::X => Vec3::new(u, v, height),
            Axis::Y => Vec3::new(v, u, height),
        };
        self.origin + across
    }

    /// A direction of the building in the world: east is along `u` and
    /// north along `v`.
    fn heading(&self, local: Heading) -> Heading {
        match (self.along, local) {
            (Axis::X, heading) => heading,
            (Axis::Y, Heading::East) => Heading::North,
            (Axis::Y, Heading::North) => Heading::East,
            (Axis::Y, Heading::West) => Heading::South,
            (Axis::Y, Heading::South) => Heading::West,
        }
    }
}

/// From where to where something extends along one axis.
type Span = (f32, f32);

/// A door or window opening in a wall.
#[derive(Debug, Clone, Copy)]
struct Opening {
    /// Where its middle is along the wall.
    center: f32,
    width: f32,
    /// Height of its bottom above the floor.
    sill: f32,
    /// Height of its top above the floor.
    head: f32,
}

impl Opening {
    fn door(center: f32) -> Self {
        Self {
            center,
            width: DOOR_WIDTH,
            sill: 0.0,
            head: DOOR_HEIGHT,
        }
    }

    fn window(center: f32) -> Self {
        Self {
            center,
            width: WINDOW_WIDTH,
            sill: WINDOW_SILL,
            head: WINDOW_HEAD,
        }
    }
}

/// Which way a wall runs in the space of its building.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WallRun {
    /// Along the corridor.
    AlongU,
    /// Across the building.
    AlongV,
}

/// Which way the back of a piece of furniture is turned in its room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Back {
    /// To the corridor.
    Corridor,
    /// To the outer wall and its window.
    Outside,
    /// To the room before it along the corridor.
    West,
    /// To the room after it along the corridor.
    East,
}

/// A piece of furniture in a room.
struct Furniture {
    model: ObjectModel,
    /// Where the middle of its footprint is: along the corridor from the
    /// side of the room, then away from the corridor wall.
    at: (f32, f32),
    back: Back,
}

/// A bedroom: a bed under the window, a cabinet and a chair.
const BEDROOM: &[Furniture] = &[
    Furniture {
        model: ObjectModel::Bed,
        at: (0.55, 3.9),
        back: Back::Outside,
    },
    Furniture {
        model: ObjectModel::Cabinet,
        at: (3.7, 3.0),
        back: Back::East,
    },
    Furniture {
        model: ObjectModel::Chair,
        at: (3.6, 4.4),
        back: Back::East,
    },
];

/// An office: a table between two chairs, and a cabinet.
const OFFICE: &[Furniture] = &[
    Furniture {
        model: ObjectModel::Table,
        at: (2.0, 3.4),
        back: Back::Outside,
    },
    Furniture {
        model: ObjectModel::Chair,
        at: (2.0, 2.6),
        back: Back::Corridor,
    },
    Furniture {
        model: ObjectModel::Chair,
        at: (2.0, 4.2),
        back: Back::Outside,
    },
    Furniture {
        model: ObjectModel::Cabinet,
        at: (0.3, 3.0),
        back: Back::West,
    },
];

/// A store room: two barrels and a shelf unit.
const STORE_ROOM: &[Furniture] = &[
    Furniture {
        model: ObjectModel::Barrel,
        at: (0.5, 4.5),
        back: Back::Outside,
    },
    Furniture {
        model: ObjectModel::Barrel,
        at: (1.3, 4.5),
        back: Back::Outside,
    },
    Furniture {
        model: ObjectModel::Shelf,
        at: (3.75, 3.5),
        back: Back::East,
    },
];

/// The ways a room is furnished; rooms take them in turn, and one room in
/// four stays empty.
const ROOM_PLANS: [&[Furniture]; 4] = [BEDROOM, OFFICE, STORE_ROOM, &[]];

/// How much the plan of a room shifts from one storey to the next, so that
/// rooms above each other differ.
const ROOM_PLAN_STOREY_SHIFT: usize = 2;

/// One of the two rows of rooms of a building.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    /// The row before the corridor.
    South,
    /// The row after the corridor, which holds the staircase.
    North,
}

impl Row {
    /// Where the face of its corridor wall is on the side of the rooms, and
    /// which way the rooms extend from it.
    fn corridor_face(self) -> (f32, f32) {
        match self {
            Self::South => (SOUTH_CORRIDOR_WALL_V, -1.0),
            Self::North => (NORTH_ROOMS_V, 1.0),
        }
    }

    /// Where a point is across the building, `depth` away from the corridor
    /// wall of the row.
    fn v_at(self, depth: f32) -> f32 {
        let (face, away) = self.corridor_face();
        face + away * depth
    }

    /// The direction of the building a piece of furniture turns its back
    /// to.
    fn heading(self, back: Back) -> Heading {
        match (back, self) {
            (Back::West, _) => Heading::West,
            (Back::East, _) => Heading::East,
            (Back::Corridor, Self::North) | (Back::Outside, Self::South) => Heading::South,
            (Back::Corridor, Self::South) | (Back::Outside, Self::North) => Heading::North,
        }
    }

    fn index(self) -> usize {
        match self {
            Self::South => 0,
            Self::North => 1,
        }
    }
}

/// How the room of a bay, a row and a storey is furnished.
fn room_plan(bay: u16, row: Row, storey: u16) -> &'static [Furniture] {
    let turn = usize::from(bay) + row.index() + usize::from(storey) * ROOM_PLAN_STOREY_SHIFT;
    ROOM_PLANS[turn % ROOM_PLANS.len()]
}

/// Where the room of a bay begins along the corridor.
fn bay_start(bay: u16) -> f32 {
    WALL_THICKNESS + BAY_PITCH * f32::from(bay)
}

/// Where the middle of the room of a bay is along the corridor: that of its
/// door and of its window too.
fn bay_middle(bay: u16) -> f32 {
    bay_start(bay) + ROOM_WIDTH / 2.0
}

/// Height of the floor of a storey above the ground the building stands on.
fn floor_height(storey: u16) -> f32 {
    STOREY_RISE * f32::from(storey)
}

/// A building of the district.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Building {
    frame: Frame,
    bays: u16,
    storeys: u16,
    /// Its place among the buildings of the district, which decides what
    /// windows are lit.
    number: u16,
}

/// Where the pieces of a building are added while it is built.
pub(super) struct Site<'a> {
    pub(super) blocks: &'a mut Vec<DistrictBlock>,
    pub(super) objects: &'a mut Vec<PlacedObject>,
    /// The panes of the windows of the facades of the building.
    pub(super) panes: &'a mut Vec<Pane>,
    /// The curtains of the windows of the building that are lit at night.
    pub(super) curtains: &'a mut Vec<Aabb>,
}

impl Building {
    /// A building whose corner with the smallest coordinates is at
    /// `origin`, with `bays` rooms along each side of its corridor, the
    /// `number`th of the district.
    pub(super) fn new(origin: Vec3, along: Axis, bays: u16, storeys: u16, number: u16) -> Self {
        Self {
            frame: Frame { origin, along },
            bays,
            storeys,
            number,
        }
    }

    /// Extent of a building of `bays` bays along its corridor.
    pub(super) fn length_of(bays: u16) -> f32 {
        WALL_THICKNESS + BAY_PITCH * f32::from(bays)
    }

    /// Number of storeys.
    #[must_use]
    pub fn storeys(&self) -> u16 {
        self.storeys
    }

    /// Number of rooms on each side of the corridor of a storey, the
    /// staircase counting as one.
    #[must_use]
    pub fn bays(&self) -> u16 {
        self.bays
    }

    /// The axis of the world the corridor runs along.
    #[must_use]
    pub fn along(&self) -> Axis {
        self.frame.along
    }

    /// The box the building fits in, from the ground it stands on to the
    /// top of its roof.
    #[must_use]
    pub fn bounds(&self) -> Aabb {
        Aabb::from_corners(
            self.frame.origin,
            self.frame.point(
                Self::length_of(self.bays),
                BUILDING_DEPTH,
                floor_height(self.storeys),
            ),
        )
    }

    /// The points of a walk from the street to the top floor: in front of
    /// the door at the end of the corridor, to the staircase, up every
    /// flight and out into the corridor of the top floor. Each point is on
    /// a floor, and a straight line joins it to the next.
    #[must_use]
    pub fn route_to_top_floor(&self) -> Vec<Vec3> {
        let stair_start = bay_start(STAIR_BAY);
        let door_u = stair_start + ROOM_WIDTH / 2.0;
        let strip_v = NORTH_ROOMS_V + LANDING_DEPTH / 2.0;
        let landing_v = NORTH_WALL_V - LANDING_DEPTH / 2.0;
        let up_u = stair_start + FLIGHT_WIDTH / 2.0;
        let down_u = stair_start + ROOM_WIDTH - FLIGHT_WIDTH / 2.0;
        let mut route = vec![
            (-ENTRANCE_APPROACH, CORRIDOR_MIDDLE_V, 0.0),
            (door_u, CORRIDOR_MIDDLE_V, 0.0),
            (door_u, strip_v, 0.0),
        ];
        for storey in 0..self.storeys.saturating_sub(1) {
            let floor = floor_height(storey);
            let landing = floor + STOREY_RISE / 2.0;
            route.extend([
                (up_u, strip_v, floor),
                (up_u, landing_v, landing),
                (down_u, landing_v, landing),
                (down_u, strip_v, floor + STOREY_RISE),
            ]);
        }
        let top = floor_height(self.storeys.saturating_sub(1));
        route.extend([(door_u, strip_v, top), (door_u, CORRIDOR_MIDDLE_V, top)]);
        route
            .into_iter()
            .map(|(u, v, z)| self.frame.point(u, v, z))
            .collect()
    }

    /// Adds the walls, floors, stairs and furniture of the building.
    pub(super) fn build(&self, site: &mut Site<'_>) {
        for storey in 0..self.storeys {
            self.add_walls(site, storey);
            self.add_slab(site, storey);
            self.add_stairs(site, storey);
            self.add_lit_curtains(site, storey);
        }
        self.add_furniture(site);
        // The wall between the two flights, over the whole height.
        let stair_start = bay_start(STAIR_BAY);
        self.add(
            site,
            DistrictKind::Partition,
            (
                stair_start + FLIGHT_WIDTH,
                stair_start + ROOM_WIDTH - FLIGHT_WIDTH,
            ),
            (NORTH_ROOMS_V + LANDING_DEPTH, NORTH_ROOMS_V + LANDING_START),
            (0.0, floor_height(self.storeys) - SLAB_THICKNESS),
        );
    }

    fn add(&self, site: &mut Site<'_>, kind: DistrictKind, u: Span, v: Span, z: Span) {
        site.blocks.push(DistrictBlock {
            kind,
            solid: Solid::Box(Aabb::from_corners(
                self.frame.point(u.0, v.0, z.0),
                self.frame.point(u.1, v.1, z.1),
            )),
        });
    }

    /// Adds the curtains drawn behind the windows of the rooms of a storey
    /// that are lit at night, each filling its opening just behind the pane.
    /// The staircase, whose bay has no window, has none.
    fn add_lit_curtains(&self, site: &mut Site<'_>, storey: u16) {
        let floor = floor_height(storey);
        // From the pane, in the middle of the outer wall, into the room.
        let (near, far) = (CURTAIN_GAP, CURTAIN_GAP + CURTAIN_THICKNESS);
        for (number, row) in (0..).zip([Row::South, Row::North]) {
            let (pane, inwards) = match row {
                Row::South => (WALL_THICKNESS / 2.0, 1.0),
                Row::North => (NORTH_WALL_V + WALL_THICKNESS / 2.0, -1.0),
            };
            for bay in 0..self.bays {
                let is_staircase = row == Row::North && bay == STAIR_BAY;
                if is_staircase || !has_lit_curtain(self.number, storey, number, bay) {
                    continue;
                }
                let window = Opening::window(bay_middle(bay));
                let half_width = window.width / 2.0;
                site.curtains.push(Aabb::from_corners(
                    self.frame.point(
                        window.center - half_width,
                        pane + inwards * near,
                        floor + window.sill,
                    ),
                    self.frame.point(
                        window.center + half_width,
                        pane + inwards * far,
                        floor + window.head,
                    ),
                ));
            }
        }
    }

    /// Adds a wall of one storey, pierced by `openings`, which follow each
    /// other along the wall without touching. `along` is its extent in the
    /// direction it runs in and `across` its thickness. The windows of a
    /// facade get a pane in the middle of the wall's thickness.
    #[expect(
        clippy::too_many_arguments,
        reason = "what a wall is: where it goes, how thick, on which floor, and its openings"
    )]
    fn add_wall(
        &self,
        site: &mut Site<'_>,
        kind: DistrictKind,
        run: WallRun,
        along: Span,
        across: Span,
        floor: f32,
        openings: &[Opening],
    ) {
        let mut piece = |along: Span, z: Span| {
            let (u, v) = match run {
                WallRun::AlongU => (along, across),
                WallRun::AlongV => (across, along),
            };
            self.add(site, kind, u, v, (floor + z.0, floor + z.1));
        };
        let mut pier_start = along.0;
        let mut panes = Vec::new();
        for opening in openings {
            let sides = (
                opening.center - opening.width / 2.0,
                opening.center + opening.width / 2.0,
            );
            piece((pier_start, sides.0), (0.0, CEILING_HEIGHT));
            if opening.sill > 0.0 {
                piece(sides, (0.0, opening.sill));
                if kind == DistrictKind::Facade {
                    panes.push(self.pane(run, sides, across, floor, opening));
                }
            }
            piece(sides, (opening.head, CEILING_HEIGHT));
            pier_start = sides.1;
        }
        piece((pier_start, along.1), (0.0, CEILING_HEIGHT));
        site.panes.extend(panes);
    }

    /// The pane of a window of a facade, in the middle of the thickness of
    /// its wall, facing out of the building.
    fn pane(&self, run: WallRun, sides: Span, across: Span, floor: f32, opening: &Opening) -> Pane {
        let middle = f32::midpoint(across.0, across.1);
        let (bottom, top) = (floor + opening.sill, floor + opening.head);
        let (corners, inwards) = match run {
            WallRun::AlongU => (
                [
                    (sides.0, middle, bottom),
                    (sides.1, middle, bottom),
                    (sides.1, middle, top),
                    (sides.0, middle, top),
                ],
                self.frame.point(0.0, BUILDING_DEPTH / 2.0, 0.0)
                    - self.frame.point(0.0, middle, 0.0),
            ),
            WallRun::AlongV => (
                [
                    (middle, sides.0, bottom),
                    (middle, sides.1, bottom),
                    (middle, sides.1, top),
                    (middle, sides.0, top),
                ],
                self.frame.point(Self::length_of(self.bays) / 2.0, 0.0, 0.0)
                    - self.frame.point(middle, 0.0, 0.0),
            ),
        };
        Pane {
            corners: corners.map(|(u, v, z)| self.frame.point(u, v, z)),
            outwards: -inwards.normalize_or_zero(),
        }
    }

    /// The walls of a storey: the two ends, with a door on the ground floor
    /// and a window above; the two long sides, with a window per room; the
    /// two walls of the corridor, with a door per room; and the walls
    /// between rooms.
    fn add_walls(&self, site: &mut Site<'_>, storey: u16) {
        let floor = floor_height(storey);
        let length = Self::length_of(self.bays);
        let inside = (WALL_THICKNESS, length - WALL_THICKNESS);

        let end_opening = if storey == 0 {
            Opening::door(CORRIDOR_MIDDLE_V)
        } else {
            Opening::window(CORRIDOR_MIDDLE_V)
        };
        for across in [(0.0, WALL_THICKNESS), (inside.1, length)] {
            self.add_wall(
                site,
                DistrictKind::Facade,
                WallRun::AlongV,
                (0.0, BUILDING_DEPTH),
                across,
                floor,
                &[end_opening],
            );
        }

        let windows = |has_staircase: bool| -> Vec<Opening> {
            (0..self.bays)
                .filter(|bay| !(has_staircase && *bay == STAIR_BAY))
                .map(|bay| Opening::window(bay_middle(bay)))
                .collect()
        };
        let doors: Vec<Opening> = (0..self.bays)
            .map(|bay| Opening::door(bay_middle(bay)))
            .collect();
        let long_walls = [
            (DistrictKind::Facade, (0.0, SOUTH_ROOMS_V), windows(false)),
            (
                DistrictKind::Facade,
                (NORTH_WALL_V, BUILDING_DEPTH),
                windows(true),
            ),
            (
                DistrictKind::Partition,
                (SOUTH_CORRIDOR_WALL_V, CORRIDOR_V),
                doors.clone(),
            ),
            (
                DistrictKind::Partition,
                (NORTH_CORRIDOR_WALL_V, NORTH_ROOMS_V),
                doors,
            ),
        ];
        for (kind, across, openings) in long_walls {
            self.add_wall(
                site,
                kind,
                WallRun::AlongU,
                inside,
                across,
                floor,
                &openings,
            );
        }

        for bay in 1..self.bays {
            let u = (bay_start(bay) - WALL_THICKNESS, bay_start(bay));
            for v in [
                (SOUTH_ROOMS_V, SOUTH_CORRIDOR_WALL_V),
                (NORTH_ROOMS_V, NORTH_WALL_V),
            ] {
                self.add(
                    site,
                    DistrictKind::Partition,
                    u,
                    v,
                    (floor, floor + CEILING_HEIGHT),
                );
            }
        }
    }

    /// The slab above a storey: the roof above the last one, else the floor
    /// of the next, open above the flights and their landing.
    fn add_slab(&self, site: &mut Site<'_>, storey: u16) {
        let z = (
            floor_height(storey) + CEILING_HEIGHT,
            floor_height(storey + 1),
        );
        let length = Self::length_of(self.bays);
        if storey + 1 == self.storeys {
            self.add(
                site,
                DistrictKind::Slab,
                (0.0, length),
                (0.0, BUILDING_DEPTH),
                z,
            );
            return;
        }
        let opening_u = (bay_start(STAIR_BAY), bay_start(STAIR_BAY) + ROOM_WIDTH);
        let opening_v = (NORTH_ROOMS_V + LANDING_DEPTH, NORTH_WALL_V);
        let pieces = [
            ((0.0, length), (0.0, opening_v.0)),
            ((0.0, opening_u.0), (opening_v.0, BUILDING_DEPTH)),
            ((opening_u.1, length), (opening_v.0, BUILDING_DEPTH)),
            (opening_u, (opening_v.1, BUILDING_DEPTH)),
        ];
        for (u, v) in pieces {
            self.add(site, DistrictKind::Slab, u, v, z);
        }
    }

    /// The two flights and the landing that lead from a storey to the next.
    /// On the top floor, a wall closes the side the next flight would start
    /// from.
    fn add_stairs(&self, site: &mut Site<'_>, storey: u16) {
        let floor = floor_height(storey);
        let stair_start = bay_start(STAIR_BAY);
        let up_u = (stair_start, stair_start + FLIGHT_WIDTH);
        let down_u = (
            stair_start + ROOM_WIDTH - FLIGHT_WIDTH,
            stair_start + ROOM_WIDTH,
        );
        let flights_v = (NORTH_ROOMS_V + LANDING_DEPTH, NORTH_ROOMS_V + LANDING_START);
        if storey + 1 == self.storeys {
            self.add(
                site,
                DistrictKind::Partition,
                up_u,
                (flights_v.0, flights_v.0 + WALL_THICKNESS),
                (floor, floor + CEILING_HEIGHT),
            );
            return;
        }
        let landing_height = floor + STOREY_RISE / 2.0;
        for step in 0..FLIGHT_STEPS {
            let (before, after) = (STEP_RUN * f32::from(step), STEP_RUN * f32::from(step + 1));
            let gained = STEP_RISE * f32::from(step + 1);
            let slab = |top: f32| ((top - STEP_THICKNESS).max(0.0), top);
            self.add(
                site,
                DistrictKind::Stair,
                up_u,
                (flights_v.0 + before, flights_v.0 + after),
                slab(floor + gained),
            );
            self.add(
                site,
                DistrictKind::Stair,
                down_u,
                (flights_v.1 - after, flights_v.1 - before),
                slab(landing_height + gained),
            );
        }
        self.add(
            site,
            DistrictKind::Stair,
            (stair_start, stair_start + ROOM_WIDTH),
            (flights_v.1, NORTH_WALL_V),
            (landing_height - SLAB_THICKNESS, landing_height),
        );
    }

    /// Every room of the building, as its storey, its bay and its row. The
    /// staircase is not one.
    fn rooms(&self) -> impl Iterator<Item = (u16, u16, Row)> {
        let bays = self.bays;
        (0..self.storeys)
            .flat_map(move |storey| (0..bays).map(move |bay| (storey, bay)))
            .flat_map(|(storey, bay)| [Row::South, Row::North].map(|row| (storey, bay, row)))
            .filter(|(_, bay, row)| !(*row == Row::North && *bay == STAIR_BAY))
    }

    /// The furniture of every room.
    fn add_furniture(&self, site: &mut Site<'_>) {
        for (storey, bay, row) in self.rooms() {
            for furniture in room_plan(bay, row, storey) {
                let (across, depth) = furniture.at;
                site.objects.push(PlacedObject {
                    model: furniture.model,
                    position: self.frame.point(
                        bay_start(bay) + across,
                        row.v_at(depth),
                        floor_height(storey),
                    ),
                    back: self.frame.heading(row.heading(furniture.back)),
                });
            }
        }
    }

    /// Number of rooms, the staircase not being one.
    #[must_use]
    pub fn room_count(&self) -> usize {
        self.rooms().count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE: f32 = 1e-5;

    #[test]
    fn the_staircase_fills_the_depth_of_a_room_and_reaches_the_next_floor() {
        assert!((LANDING_START + LANDING_DEPTH - ROOM_DEPTH).abs() < TOLERANCE);
        assert!((STEP_RISE * f32::from(2 * FLIGHT_STEPS) - STOREY_RISE).abs() < TOLERANCE);
        const { assert!(2.0 * FLIGHT_WIDTH < ROOM_WIDTH) };
    }

    #[test]
    fn a_building_turned_the_other_way_swaps_its_axes() {
        let origin = Vec3::new(10.0, 20.0, 0.5);
        let straight = Frame {
            origin,
            along: Axis::X,
        };
        let turned = Frame {
            origin,
            along: Axis::Y,
        };
        assert_eq!(straight.point(1.0, 2.0, 3.0), Vec3::new(11.0, 22.0, 3.5));
        assert_eq!(turned.point(1.0, 2.0, 3.0), Vec3::new(12.0, 21.0, 3.5));
        for heading in [Heading::East, Heading::North, Heading::West, Heading::South] {
            assert_eq!(straight.heading(heading), heading);
            let direction = heading.direction();
            let swapped = Vec3::new(direction.y, direction.x, 0.0);
            assert_eq!(turned.heading(heading).direction(), swapped);
        }
    }

    #[test]
    fn a_wall_with_a_window_is_made_of_two_piers_a_sill_and_a_lintel() {
        let building = Building::new(Vec3::ZERO, Axis::X, 2, 3, 0);
        let (mut blocks, mut objects, mut panes) = (Vec::new(), Vec::new(), Vec::new());
        let mut site = Site {
            blocks: &mut blocks,
            objects: &mut objects,
            panes: &mut panes,
            curtains: &mut Vec::new(),
        };
        building.add_wall(
            &mut site,
            DistrictKind::Facade,
            WallRun::AlongU,
            (0.0, 10.0),
            (0.0, WALL_THICKNESS),
            0.0,
            &[Opening::window(5.0)],
        );
        assert_eq!(blocks.len(), 4);
        // Its pane fills the opening, in the middle of the wall, and faces
        // out of the building: south, since the wall is its south side.
        assert_eq!(panes.len(), 1);
        let pane = panes[0];
        assert_eq!(pane.outwards, Vec3::NEG_Y);
        for corner in pane.corners {
            assert!((corner.y - WALL_THICKNESS / 2.0).abs() < TOLERANCE);
            assert!((corner.x - 5.0).abs() <= WINDOW_WIDTH / 2.0 + TOLERANCE);
            assert!(corner.z >= WINDOW_SILL - TOLERANCE && corner.z <= WINDOW_HEAD + TOLERANCE);
        }
        assert!((pane.area() - WINDOW_WIDTH * (WINDOW_HEAD - WINDOW_SILL)).abs() < 1e-4);
        let volume: f32 = blocks
            .iter()
            .map(|block| block.solid.bounds().size().element_product())
            .sum();
        let wall = 10.0 * CEILING_HEIGHT;
        let opening = WINDOW_WIDTH * (WINDOW_HEAD - WINDOW_SILL);
        assert!((volume - (wall - opening) * WALL_THICKNESS).abs() < 1e-4);
    }

    #[test]
    fn every_room_but_the_staircase_is_furnished_in_turn() {
        const BAYS: u16 = 8;
        const STOREYS: u16 = 4;
        let building = Building::new(Vec3::ZERO, Axis::Y, BAYS, STOREYS, 0);
        let rooms = usize::from(STOREYS) * (2 * usize::from(BAYS) - 1);
        assert_eq!(building.room_count(), rooms);
        let (mut blocks, mut objects, mut panes) = (Vec::new(), Vec::new(), Vec::new());
        building.build(&mut Site {
            blocks: &mut blocks,
            objects: &mut objects,
            panes: &mut panes,
            curtains: &mut Vec::new(),
        });
        // A window per room on the facades, the staircase's side aside, and
        // one at each end of the corridor above the ground floor.
        let side_windows = usize::from(STOREYS) * (2 * usize::from(BAYS) - 1);
        let end_windows = 2 * usize::from(STOREYS - 1);
        assert_eq!(panes.len(), side_windows + end_windows);
        // Every pane faces away from the middle of the building.
        let middle = building.bounds().center();
        for pane in &panes {
            let centre = pane.corners.iter().sum::<Vec3>() / 4.0;
            assert!((centre - middle).dot(pane.outwards) > 0.0);
            assert!(pane.outwards.z.abs() < TOLERANCE);
        }
        let expected: usize = building
            .rooms()
            .map(|(storey, bay, row)| room_plan(bay, row, storey).len())
            .sum();
        assert_eq!(objects.len(), expected);
        // Plans alternate: about as many rooms of each.
        let furnished = ROOM_PLANS.iter().map(|plan| plan.len()).sum::<usize>();
        let average = furnished * rooms / ROOM_PLANS.len();
        assert!(objects.len().abs_diff(average) <= furnished);
    }
}
