//! The district: an avenue crossed by streets, blocks of buildings with
//! real rooms, and thousands of repeated objects.
//!
//! It is the scene the renderer is judged on: a long sight line, interiors
//! seen from the street, and enough repeated objects to tell a renderer
//! that scales from one that does not. It is walked on foot as well: its
//! walls, floors and stairs are solids, and each object collides as a box.
//!
//! Layout, seen from above with +Y pointing up the page: the district is a
//! square centred on the origin. The avenue runs south to north through its
//! middle, and the streets cross it from west to east. Between them, on
//! both sides of the avenue, are the blocks: a pavement, and on it two or
//! three buildings around a yard. In each block one building lines the
//! avenue, its corridor running north to south; the others stand behind
//! it, along the streets.

mod building;
mod lamps;
mod models;
mod windows;

use coriolis_core::math::{Aabb, StartPoint, Vec3, ViewAngles};
use coriolis_core::mesh::{Mesh, MeshTooLarge};
use coriolis_core::solid::{Heading, Solid};

pub use building::{Axis, Building};
pub use lamps::{
    STREET_LAMP_GLOW, STREET_LAMP_SWITCH, STREET_LAMPS_SUN_ALTITUDE, street_lamp_glow_nits,
    street_lamps_lit,
};
pub use models::{ObjectModel, PlacedObject};
pub use windows::{LIT_CURTAIN, lit_curtain_nits};

use building::{BUILDING_DEPTH, Site};

/// Half the side of the district.
const HALF_SIZE: f32 = 150.0;

/// Half the width of the avenue, between its kerbs.
const AVENUE_HALF_WIDTH: f32 = 8.0;

/// Half the width of a street, between its kerbs.
const STREET_HALF_WIDTH: f32 = 5.0;

/// Where the middle of each street is, along Y.
const STREET_CENTERS: [f32; 3] = [-75.0, 0.0, 75.0];

/// Height of the pavement of a block above the roadway.
const PAVEMENT_HEIGHT: f32 = 0.15;

/// How far the ground extends beyond the district on every side.
const GROUND_MARGIN: f32 = 20.0;

/// Thickness of the ground.
const GROUND_THICKNESS: f32 = 0.5;

/// Height below which whatever fell off the scene is lost.
const FALL_LIMIT: f32 = -20.0;

/// A building of a block, placed from the corner of the block that touches
/// the avenue and its southern street.
struct Plot {
    /// Distance of the building from the avenue side of the block.
    out: f32,
    /// Distance of the building from the south side of the block.
    north: f32,
    /// The axis its corridor runs along.
    along: Axis,
    /// Number of rooms along each side of its corridor.
    bays: u16,
}

/// A block of three buildings: one along the avenue and two behind it, one
/// along each street.
const THREE_BUILDINGS: &[Plot] = &[
    Plot {
        out: 4.0,
        north: 11.4,
        along: Axis::Y,
        bays: 10,
    },
    Plot {
        out: 28.0,
        north: 4.0,
        along: Axis::X,
        bays: 12,
    },
    Plot {
        out: 28.0,
        north: 48.2,
        along: Axis::X,
        bays: 12,
    },
];

/// A block of two buildings: a long one along the avenue and a longer one
/// in the middle of the block.
const TWO_BUILDINGS: &[Plot] = &[
    Plot {
        out: 4.0,
        north: 7.0,
        along: Axis::Y,
        bays: 12,
    },
    Plot {
        out: 40.0,
        north: 26.0,
        along: Axis::X,
        bays: 14,
    },
];

/// The ways a block is built; blocks take them in turn.
const BLOCK_PLANS: [&[Plot]; 2] = [THREE_BUILDINGS, TWO_BUILDINGS];

/// Number of buildings of the district.
pub const BUILDING_COUNT: usize =
    BLOCK_COUNT / BLOCK_PLANS.len() * (THREE_BUILDINGS.len() + TWO_BUILDINGS.len());

/// Number of blocks: one on each side of the avenue between two streets,
/// and before the first street and after the last.
const BLOCK_COUNT: usize = 2 * (STREET_CENTERS.len() + 1);

/// Number of storeys of the buildings, which take them in turn.
const STOREY_CYCLE: [u16; 5] = [4, 3, 5, 6, 3];

/// Distance between two street lamps along a kerb.
const LAMP_SPACING: f32 = 25.0;

/// Distance of the first street lamp of a kerb from where the kerb starts.
const FIRST_LAMP: f32 = 12.5;

/// Number of street lamps along each kerb of the avenue.
const AVENUE_LAMP_COUNT: u16 = 12;

/// Number of street lamps along each kerb of a street, on each side of the
/// avenue.
const STREET_LAMP_COUNT: u16 = 6;

/// Distance of a street lamp from the kerb, on the pavement.
const LAMP_SETBACK: f32 = 1.0;

/// Distance between two bollards along the kerbs of the avenue.
const BOLLARD_SPACING: f32 = 5.0;

/// Distance of the first bollard from the south end of the avenue.
const FIRST_BOLLARD: f32 = 2.5;

/// Number of places for a bollard along each kerb of the avenue; those in
/// front of a street stay empty.
const BOLLARD_PLACES: u16 = 60;

/// Distance of a bollard from the kerb, on the pavement.
const BOLLARD_SETBACK: f32 = 0.4;

/// Distance of the benches of a block from the kerb of the avenue.
const BENCH_SETBACK: f32 = 3.0;

/// Where the benches of a block are, from its south side.
const BENCHES: [f32; 2] = [20.0, 45.0];

/// Where the skips of a block are, in its yard: their distance from the
/// avenue side of the block, then from its south side.
const SKIPS: [(f32, f32); 2] = [(21.0, 25.0), (21.0, 40.0)];

/// Where the barrels left in the yard of a block are, as the skips.
const YARD_BARRELS: [(f32, f32); 3] = [(23.0, 24.2), (23.0, 25.0), (22.8, 40.6)];

/// Where the first character starts on the avenue: the east end of the
/// southernmost row of start points.
const FIRST_START_POSITION: (f32, f32) = (1.5, -142.0);

/// Number of start points in a row, and number of rows. Rows run westwards
/// from the first start point and follow each other northwards.
const START_ROW_SIZE: u16 = 4;

/// Distance between two neighbouring start points.
const START_SPACING: f32 = 1.0;

/// What a block of the district stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DistrictKind {
    /// The ground, which shows as the roadway of the avenue and streets.
    Road,
    /// The pavement of a block.
    Pavement,
    /// An outer wall of a building.
    Facade,
    /// A wall inside a building.
    Partition,
    /// A floor or a roof.
    Slab,
    /// A step or a landing of a staircase.
    Stair,
}

impl DistrictKind {
    /// Every kind of block, in a fixed order.
    pub const ALL: [Self; 6] = [
        Self::Road,
        Self::Pavement,
        Self::Facade,
        Self::Partition,
        Self::Slab,
        Self::Stair,
    ];
}

/// A pane of glass in a window of a facade: drawn, never collided with, so
/// that characters and rounds go through it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pane {
    /// Its corners, one after the other around it.
    pub corners: [Vec3; 4],
    /// The direction it faces: out of its building.
    pub outwards: Vec3,
}

impl Pane {
    /// Its area, in square metres.
    #[must_use]
    pub fn area(&self) -> f32 {
        let [first, second, third, fourth] = self.corners;
        // Half the parallelogram of each of its two triangles.
        f32::midpoint(
            (second - first).cross(third - first).length(),
            (third - first).cross(fourth - first).length(),
        )
    }
}

/// One solid piece of the district.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DistrictBlock {
    /// What the block stands for.
    pub kind: DistrictKind,
    /// The volume the block fills.
    pub solid: Solid,
}

/// A block of buildings: which side of the avenue it is on, and where it
/// extends along Y.
#[derive(Debug, Clone, Copy)]
struct CityBlock {
    /// 1 east of the avenue, -1 west of it.
    side: f32,
    south: f32,
    north: f32,
}

impl CityBlock {
    /// Where something that extends `extent` along X, `out` away from the
    /// avenue side of the block, begins along X.
    fn x_start(&self, out: f32, extent: f32) -> f32 {
        if self.side > 0.0 {
            AVENUE_HALF_WIDTH + out
        } else {
            -AVENUE_HALF_WIDTH - out - extent
        }
    }

    /// A point of the pavement, `out` away from the avenue side of the
    /// block and `north` away from its south side.
    fn on_pavement(&self, out: f32, north: f32) -> Vec3 {
        Vec3::new(self.x_start(out, 0.0), self.south + north, PAVEMENT_HEIGHT)
    }

    /// The direction that points away from the avenue.
    fn away_from_avenue(&self) -> Heading {
        if self.side > 0.0 {
            Heading::East
        } else {
            Heading::West
        }
    }
}

/// The blocks of the district, from south to north, the west one before
/// the east one.
fn city_blocks() -> Vec<CityBlock> {
    let mut souths = vec![-HALF_SIZE];
    let mut norths = Vec::new();
    for street in STREET_CENTERS {
        norths.push(street - STREET_HALF_WIDTH);
        souths.push(street + STREET_HALF_WIDTH);
    }
    norths.push(HALF_SIZE);
    souths
        .into_iter()
        .zip(norths)
        .flat_map(|(south, north)| [-1.0, 1.0].map(|side| CityBlock { side, south, north }))
        .collect()
}

/// Whether a point of a kerb of the avenue is in front of a street.
fn faces_a_street(y: f32) -> bool {
    STREET_CENTERS
        .iter()
        .any(|street| (y - street).abs() <= STREET_HALF_WIDTH)
}

/// The district.
#[derive(Debug, Clone, PartialEq)]
pub struct District {
    blocks: Vec<DistrictBlock>,
    objects: Vec<PlacedObject>,
    buildings: Vec<Building>,
    /// The panes of each building, in the order of `buildings`.
    panes: Vec<Vec<Pane>>,
    /// The curtains lit at night of each building, in the same order.
    lit_curtains: Vec<Vec<Aabb>>,
}

impl District {
    /// Builds the district. It is the same every time.
    #[must_use]
    pub fn generate() -> Self {
        let mut district = Self {
            blocks: Vec::new(),
            objects: Vec::new(),
            buildings: Vec::new(),
            panes: Vec::new(),
            lit_curtains: Vec::new(),
        };
        district.add_ground();
        for (index, block) in city_blocks().into_iter().enumerate() {
            district.add_city_block(index, block);
        }
        district.add_street_furniture();
        district
    }

    /// Every solid piece of the scenery, the repeated objects aside.
    #[must_use]
    pub fn blocks(&self) -> &[DistrictBlock] {
        &self.blocks
    }

    /// Every repeated object.
    #[must_use]
    pub fn objects(&self) -> &[PlacedObject] {
        &self.objects
    }

    /// Every building.
    #[must_use]
    pub fn buildings(&self) -> &[Building] {
        &self.buildings
    }

    /// The panes of the windows of each building, in the order of
    /// [`District::buildings`]. They are only drawn: nothing collides with
    /// them.
    #[must_use]
    pub fn panes(&self) -> &[Vec<Pane>] {
        &self.panes
    }

    /// One mesh per building out of the panes of its windows, each pane a
    /// single quad facing out of the building, so that sorting what is
    /// seen through goes building by building.
    ///
    /// # Errors
    ///
    /// Fails when the panes of a building need more vertices than a mesh
    /// can index.
    pub fn glass_meshes(&self) -> Result<Vec<Mesh>, MeshTooLarge> {
        self.panes
            .iter()
            .map(|panes| {
                let mut mesh = Mesh::default();
                for pane in panes {
                    mesh.push_quad(pane.corners, pane.outwards)?;
                }
                Ok(mesh)
            })
            .collect()
    }

    /// The curtains of each building that are lit at night, in the order of
    /// [`District::buildings`]: a closed volume each, just behind the pane
    /// of its window. They are only drawn, as the panes.
    #[must_use]
    pub fn lit_curtains(&self) -> &[Vec<Aabb>] {
        &self.lit_curtains
    }

    /// One mesh per building that has lit curtains.
    ///
    /// # Errors
    ///
    /// Fails when the curtains of a building need more vertices than a mesh
    /// can index.
    pub fn lit_curtain_meshes(&self) -> Result<Vec<Mesh>, MeshTooLarge> {
        self.lit_curtains
            .iter()
            .filter(|curtains| !curtains.is_empty())
            .map(|curtains| Mesh::from_solids(curtains.iter().copied().map(Solid::Box)))
            .collect()
    }

    /// Every volume to collide against: the scenery, then each repeated
    /// object as one box. The panes and the curtains of the windows are not
    /// among them.
    pub fn solids(&self) -> impl Iterator<Item = Solid> {
        let scenery = self.blocks.iter().map(|block| block.solid);
        scenery.chain(
            self.objects
                .iter()
                .map(|object| Solid::Box(object.bounds())),
        )
    }

    /// Where characters start: at the south end of the avenue in rows,
    /// facing north, with the whole length of the avenue ahead.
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
    pub fn mesh_of(&self, kind: DistrictKind) -> Result<Mesh, MeshTooLarge> {
        Mesh::from_solids(
            self.blocks
                .iter()
                .filter(|block| block.kind == kind)
                .map(|block| block.solid),
        )
    }

    fn add_ground(&mut self) {
        let reach = HALF_SIZE + GROUND_MARGIN;
        self.blocks.push(DistrictBlock {
            kind: DistrictKind::Road,
            solid: Solid::Box(Aabb::from_corners(
                Vec3::new(-reach, -reach, -GROUND_THICKNESS),
                Vec3::new(reach, reach, 0.0),
            )),
        });
    }

    fn add_object(&mut self, model: ObjectModel, position: Vec3, back: Heading) {
        self.objects.push(PlacedObject {
            model,
            position,
            back,
        });
    }

    /// The pavement of a block, its buildings, and what stands in its yard
    /// and along the avenue.
    fn add_city_block(&mut self, index: usize, block: CityBlock) {
        let width = HALF_SIZE - AVENUE_HALF_WIDTH;
        let west = block.x_start(0.0, width);
        self.blocks.push(DistrictBlock {
            kind: DistrictKind::Pavement,
            solid: Solid::Box(Aabb::from_corners(
                Vec3::new(west, block.south, 0.0),
                Vec3::new(west + width, block.north, PAVEMENT_HEIGHT),
            )),
        });

        // Blocks that face each other across the avenue or a street differ.
        let row = index / 2;
        let plan = BLOCK_PLANS[(row + index) % BLOCK_PLANS.len()];
        for plot in plan {
            let length = Building::length_of(plot.bays);
            let extent_x = match plot.along {
                Axis::X => length,
                Axis::Y => BUILDING_DEPTH,
            };
            let origin = Vec3::new(
                block.x_start(plot.out, extent_x),
                block.south + plot.north,
                PAVEMENT_HEIGHT,
            );
            let storeys = STOREY_CYCLE[self.buildings.len() % STOREY_CYCLE.len()];
            let number = u16::try_from(self.buildings.len()).unwrap_or(u16::MAX);
            let building = Building::new(origin, plot.along, plot.bays, storeys, number);
            let (mut panes, mut curtains) = (Vec::new(), Vec::new());
            building.build(&mut Site {
                blocks: &mut self.blocks,
                objects: &mut self.objects,
                panes: &mut panes,
                curtains: &mut curtains,
            });
            self.buildings.push(building);
            self.panes.push(panes);
            self.lit_curtains.push(curtains);
        }

        let away = block.away_from_avenue();
        for north in BENCHES {
            self.add_object(
                ObjectModel::Bench,
                block.on_pavement(BENCH_SETBACK, north),
                away,
            );
        }
        for (out, north) in SKIPS {
            self.add_object(ObjectModel::Skip, block.on_pavement(out, north), away);
        }
        for (out, north) in YARD_BARRELS {
            self.add_object(ObjectModel::Barrel, block.on_pavement(out, north), away);
        }
    }

    /// The street lamps along the avenue and the streets, and the bollards
    /// along the kerbs of the avenue.
    fn add_street_furniture(&mut self) {
        for side in [-1.0, 1.0] {
            let lamp_x = side * (AVENUE_HALF_WIDTH + LAMP_SETBACK);
            for lamp in 0..AVENUE_LAMP_COUNT {
                let y = -HALF_SIZE + FIRST_LAMP + LAMP_SPACING * f32::from(lamp);
                self.add_object(
                    ObjectModel::StreetLamp,
                    Vec3::new(lamp_x, y, PAVEMENT_HEIGHT),
                    Heading::North,
                );
            }
            let bollard_x = side * (AVENUE_HALF_WIDTH + BOLLARD_SETBACK);
            for place in 0..BOLLARD_PLACES {
                let y = -HALF_SIZE + FIRST_BOLLARD + BOLLARD_SPACING * f32::from(place);
                if !faces_a_street(y) {
                    self.add_object(
                        ObjectModel::Bollard,
                        Vec3::new(bollard_x, y, PAVEMENT_HEIGHT),
                        Heading::North,
                    );
                }
            }
            for street in STREET_CENTERS {
                for kerb in [-1.0, 1.0] {
                    let y = street + kerb * (STREET_HALF_WIDTH + LAMP_SETBACK);
                    for lamp in 0..STREET_LAMP_COUNT {
                        let from_avenue = FIRST_LAMP + LAMP_SPACING * f32::from(lamp);
                        self.add_object(
                            ObjectModel::StreetLamp,
                            Vec3::new(side * (AVENUE_HALF_WIDTH + from_avenue), y, PAVEMENT_HEIGHT),
                            Heading::North,
                        );
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE: f32 = 1e-3;
    const PERSON_HALF_WIDTH: f32 = 0.5;
    const PERSON_HEIGHT: f32 = 2.0;

    /// Every pair of boxes that share some volume, found by sweeping them
    /// in the order they begin along X.
    fn overlapping_pairs(boxes: &[Aabb]) -> Vec<(Aabb, Aabb)> {
        let mut sorted: Vec<Aabb> = boxes.to_vec();
        sorted.sort_by(|a, b| a.min().x.total_cmp(&b.min().x));
        let mut pairs = Vec::new();
        for (index, first) in sorted.iter().enumerate() {
            for second in &sorted[index + 1..] {
                if second.min().x >= first.max().x {
                    break;
                }
                // Boxes that only touch may differ by a rounding error.
                let shrunk = Aabb::from_corners(first.min() + TOLERANCE, first.max() - TOLERANCE);
                if shrunk.overlaps(*second) {
                    pairs.push((*first, *second));
                }
            }
        }
        pairs
    }

    /// Whether a point is inside a box, further than a rounding error from
    /// its faces.
    fn holds(solid: Aabb, point: Vec3) -> bool {
        (solid.min() + TOLERANCE).cmplt(point).all() && (solid.max() - TOLERANCE).cmpgt(point).all()
    }

    /// Whether a point is above or below a box, whatever its height.
    fn carries(floor: Aabb, point: Vec3) -> bool {
        let point = point.truncate();
        floor.min().truncate().cmple(point).all() && floor.max().truncate().cmpge(point).all()
    }

    #[test]
    fn the_district_is_the_same_every_time() {
        assert_eq!(District::generate(), District::generate());
    }

    #[test]
    fn every_block_has_a_volume_and_stays_inside_the_district() {
        let district = District::generate();
        let reach = HALF_SIZE + TOLERANCE;
        for block in district.blocks() {
            let bounds = block.solid.bounds();
            assert!(bounds.size().min_element() > 0.0, "{block:?}");
            if block.kind != DistrictKind::Road {
                assert!(bounds.min().truncate().min_element() >= -reach, "{block:?}");
                assert!(bounds.max().truncate().max_element() <= reach, "{block:?}");
                assert!(bounds.min().z >= 0.0, "{block:?}");
            }
        }
    }

    #[test]
    fn no_two_solids_share_volume() {
        let district = District::generate();
        let boxes: Vec<Aabb> = district.solids().map(Solid::bounds).collect();
        let pairs = overlapping_pairs(&boxes);
        assert!(
            pairs.is_empty(),
            "{} pairs, first {:?}",
            pairs.len(),
            pairs[0]
        );
    }

    #[test]
    fn every_window_of_a_facade_has_a_pane_that_nothing_collides_with() {
        let district = District::generate();
        assert_eq!(district.panes().len(), BUILDING_COUNT);
        let meshes = district.glass_meshes().unwrap();
        assert_eq!(meshes.len(), BUILDING_COUNT);
        let boxes: Vec<Aabb> = district.solids().map(Solid::bounds).collect();
        for ((building, panes), mesh) in district
            .buildings()
            .iter()
            .zip(district.panes())
            .zip(&meshes)
        {
            assert!(!panes.is_empty());
            // Two triangles a pane.
            assert_eq!(mesh.triangle_count(), 2 * panes.len());
            let bounds = building.bounds();
            for pane in panes {
                // In its building, in an opening: no solid holds its centre.
                let centre = pane.corners.iter().sum::<Vec3>() / 4.0;
                assert!(holds(bounds, centre), "{pane:?}");
                assert!(!boxes.iter().any(|solid| holds(*solid, centre)), "{pane:?}");
            }
        }
        // The panes add nothing to collide with.
        assert_eq!(
            district.solids().count(),
            district.blocks().len() + district.objects().len()
        );
    }

    #[test]
    fn a_few_windows_have_a_curtain_lit_at_night_just_behind_their_pane() {
        let district = District::generate();
        assert_eq!(district.lit_curtains().len(), BUILDING_COUNT);
        let boxes: Vec<Aabb> = district.solids().map(Solid::bounds).collect();
        let mut lit = 0;
        for ((building, panes), curtains) in district
            .buildings()
            .iter()
            .zip(district.panes())
            .zip(district.lit_curtains())
        {
            lit += curtains.len();
            let bounds = building.bounds();
            for curtain in curtains {
                // A closed volume within the wall, clear of every solid.
                assert!(curtain.size().min_element() > 0.0, "{curtain:?}");
                assert!(curtain.size().min_element() < 0.1, "{curtain:?}");
                assert!(holds(bounds, curtain.center()), "{curtain:?}");
                let inside =
                    Aabb::from_corners(curtain.min() + TOLERANCE, curtain.max() - TOLERANCE);
                assert!(!boxes.iter().any(|solid| solid.overlaps(inside)));
                // Exactly one pane in front of it, as large, on its outer side.
                let covered = panes
                    .iter()
                    .filter(|pane| {
                        let centre = pane.corners.iter().sum::<Vec3>() / 4.0;
                        let out = centre - curtain.center();
                        out.dot(pane.outwards) > 0.0 && out.length() < 0.1
                    })
                    .count();
                assert_eq!(covered, 1, "{curtain:?}");
            }
        }
        // Sparse: between one window in eighty and one in twenty.
        let windows: usize = district.panes().iter().map(Vec::len).sum();
        assert!(
            (windows / 80..=windows / 20).contains(&lit),
            "{lit} of {windows}"
        );
        // Not gathered in a few buildings.
        let dark = district
            .lit_curtains()
            .iter()
            .filter(|c| c.is_empty())
            .count();
        assert!(dark <= BUILDING_COUNT / 2, "{dark}");
        let meshes = district.lit_curtain_meshes().unwrap();
        assert_eq!(meshes.len(), BUILDING_COUNT - dark);
        assert_eq!(
            meshes.iter().map(Mesh::triangle_count).sum::<usize>(),
            lit * 12
        );
    }

    #[test]
    fn it_has_the_buildings_its_plans_say_three_to_six_storeys_tall() {
        let district = District::generate();
        assert_eq!(BUILDING_COUNT, 20);
        assert_eq!(district.buildings().len(), BUILDING_COUNT);
        let storeys: Vec<u16> = district.buildings().iter().map(Building::storeys).collect();
        assert_eq!(storeys.iter().min(), Some(&3));
        assert_eq!(storeys.iter().max(), Some(&6));
        for building in district.buildings() {
            let bounds = building.bounds();
            assert!(bounds.min().truncate().min_element() >= -HALF_SIZE);
            assert!(bounds.max().truncate().max_element() <= HALF_SIZE);
            // Clear of the avenue and of every street.
            assert!(bounds.min().x >= AVENUE_HALF_WIDTH || bounds.max().x <= -AVENUE_HALF_WIDTH);
            for street in STREET_CENTERS {
                let is_clear = bounds.min().y >= street + STREET_HALF_WIDTH
                    || bounds.max().y <= street - STREET_HALF_WIDTH;
                assert!(is_clear, "{building:?}");
            }
        }
        // Both ways of turning a building are in use.
        for along in [Axis::X, Axis::Y] {
            assert!(district.buildings().iter().any(|b| b.along() == along));
        }
    }

    #[test]
    fn it_holds_about_five_thousand_objects_of_ten_models() {
        let district = District::generate();
        let mut counts = [0_usize; ObjectModel::ALL.len()];
        for object in district.objects() {
            counts[object.model.index()] += 1;
        }
        assert!(counts.iter().all(|count| *count > 0), "{counts:?}");
        let total = district.objects().len();
        assert!(
            (4_500..=5_500).contains(&total),
            "{total} objects: {counts:?}"
        );

        // Street furniture is counted from the constants that place it.
        let kerbs = 2;
        let blocks = BLOCK_COUNT;
        let avenue_lamps = kerbs * usize::from(AVENUE_LAMP_COUNT);
        let street_lamps = STREET_CENTERS.len() * 2 * kerbs * usize::from(STREET_LAMP_COUNT);
        assert_eq!(
            counts[ObjectModel::StreetLamp.index()],
            avenue_lamps + street_lamps
        );
        assert_eq!(counts[ObjectModel::Bench.index()], blocks * BENCHES.len());
        assert_eq!(counts[ObjectModel::Skip.index()], blocks * SKIPS.len());
        let bollards = (0..BOLLARD_PLACES)
            .map(|place| -HALF_SIZE + FIRST_BOLLARD + BOLLARD_SPACING * f32::from(place))
            .filter(|y| !faces_a_street(*y))
            .count();
        assert_eq!(counts[ObjectModel::Bollard.index()], kerbs * bollards);
    }

    #[test]
    fn every_object_stands_on_a_floor() {
        let district = District::generate();
        let floors: Vec<Aabb> = district
            .blocks()
            .iter()
            .filter(|block| matches!(block.kind, DistrictKind::Pavement | DistrictKind::Slab))
            .map(|block| block.solid.bounds())
            .collect();
        for object in district.objects() {
            let feet = object.bounds();
            let is_carried = floors.iter().any(|floor| {
                (floor.max().z - feet.min().z).abs() < TOLERANCE
                    && carries(*floor, feet.min() + TOLERANCE)
                    && carries(*floor, feet.max() - TOLERANCE)
            });
            assert!(is_carried, "{object:?}");
        }
    }

    #[test]
    fn the_avenue_is_a_clear_sight_line_from_one_end_to_the_other() {
        let district = District::generate();
        let avenue = Aabb::from_corners(
            Vec3::new(-AVENUE_HALF_WIDTH, -HALF_SIZE, TOLERANCE),
            Vec3::new(AVENUE_HALF_WIDTH, HALF_SIZE, 100.0),
        );
        assert!((avenue.size().y - 300.0).abs() < TOLERANCE);
        for solid in district.solids() {
            assert!(!solid.bounds().overlaps(avenue), "{solid:?}");
        }
        for street in STREET_CENTERS {
            let roadway = Aabb::from_corners(
                Vec3::new(-HALF_SIZE, street - STREET_HALF_WIDTH, TOLERANCE),
                Vec3::new(HALF_SIZE, street + STREET_HALF_WIDTH, 100.0),
            );
            for solid in district.solids() {
                assert!(!solid.bounds().overlaps(roadway), "{solid:?}");
            }
        }
    }

    #[test]
    fn characters_start_on_the_avenue_clear_of_everything_and_of_each_other() {
        const PERSON_WIDTH: f32 = 0.6;
        let district = District::generate();
        assert!(district.fall_limit() < -GROUND_THICKNESS);
        let starts = district.start_points();
        assert_eq!(starts.len(), usize::from(START_ROW_SIZE * START_ROW_SIZE));
        let solids: Vec<Aabb> = district.solids().map(Solid::bounds).collect();
        for (index, start) in starts.iter().enumerate() {
            let position = start.position;
            assert!(position.x.abs() < AVENUE_HALF_WIDTH && position.y.abs() < HALF_SIZE);
            assert!(position.z.abs() < TOLERANCE);
            let person = Aabb::from_corners(
                position - Vec3::new(PERSON_HALF_WIDTH, PERSON_HALF_WIDTH, -TOLERANCE),
                position + Vec3::new(PERSON_HALF_WIDTH, PERSON_HALF_WIDTH, PERSON_HEIGHT),
            );
            assert!(solids.iter().all(|solid| !solid.overlaps(person)));
            for other in &starts[index + 1..] {
                assert!(position.distance(other.position) > PERSON_WIDTH + 0.1);
            }
        }
    }

    #[test]
    fn a_mesh_holds_every_block_of_its_kind() {
        const BOX_VERTEX_COUNT: usize = 24;
        let district = District::generate();
        let mut vertices = 0;
        for kind in DistrictKind::ALL {
            let mesh = district.mesh_of(kind).unwrap();
            assert!(!mesh.is_empty(), "{kind:?}");
            vertices += mesh.vertices().len();
        }
        assert_eq!(vertices, district.blocks().len() * BOX_VERTEX_COUNT);
    }

    #[test]
    fn the_walk_to_the_top_of_a_building_stays_on_floors_clear_of_everything() {
        let district = District::generate();
        let solids: Vec<Aabb> = district.solids().map(Solid::bounds).collect();
        for building in district.buildings() {
            let route = building.route_to_top_floor();
            let top = route.last().unwrap().z;
            let expected = building.bounds().max().z - building.bounds().min().z;
            assert!(top > PAVEMENT_HEIGHT && top < PAVEMENT_HEIGHT + expected);
            for point in &route {
                // Something carries the point, and nothing stands on it.
                let is_carried = solids.iter().any(|solid| {
                    (solid.max().z - point.z).abs() < TOLERANCE && carries(*solid, *point)
                });
                assert!(is_carried, "{point} of {building:?}");
                let narrow = Vec3::new(0.3, 0.3, 0.0);
                let person = Aabb::from_corners(
                    *point - narrow + Vec3::Z * TOLERANCE,
                    *point + narrow + Vec3::Z * 1.8,
                );
                assert!(
                    solids.iter().all(|solid| !solid.overlaps(person)),
                    "{point}"
                );
            }
        }
    }
}
