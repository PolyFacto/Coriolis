//! The fixed views of the sample scenes that the reference images show, as
//! `data/reference_views.ron` lists them.

use coriolis_core::data::{InvalidValue, Record, require};
use coriolis_core::math::{Vec3, ViewAngles};
use coriolis_render::DebugView;
use coriolis_samples::SampleScene;
use coriolis_sim::calendar::CalendarDate;
use coriolis_sim::clock::{HOURS_PER_DAY, WorldTime};
use serde::Deserialize;

/// The file of the views, relative to the directory the client is started
/// in.
pub(crate) const VIEWS_FILE: &str = "data/reference_views.ron";

/// Smallest and largest share of its track a target may be held at.
const TRACK_SHARES: (f32, f32) = (0.0, 1.0);

/// One view as the file writes it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct ViewRecord {
    /// Its name, which names its image too.
    name: String,
    /// The sample scene it looks at.
    scene: String,
    /// What the scene is drawn as, by the name the debug panel gives it.
    mode: String,
    /// Where the eye is, in metres: X east, Y north, Z up.
    position: (f32, f32, f32),
    /// Where it looks: yaw and pitch in radians.
    yaw: f32,
    pitch: f32,
    /// The date and the hour of the world it is drawn at, whatever the
    /// server's clock says.
    date: CalendarDate,
    hour: f64,
}

/// The values of `data/reference_views.ron`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct ViewsRecord {
    /// How much a channel of a pixel, from 0 to 255, may change before the
    /// pixel counts as changed.
    channel_threshold: u8,
    /// How many pixels of a view may change before the view counts as
    /// changed.
    pixel_threshold: u64,
    /// Where each target of the firing lane is held, in the order of the
    /// lane, as a share of its track.
    target_points: Vec<f32>,
    /// Where the searchlight of the firing lane is held, as a share of its
    /// rail.
    searchlight_point: f32,
    /// How far the shutter of the test ground's pair of rooms is held
    /// closed, from 0 open to 1 closed.
    shutter_point: f32,
    /// The views, in the order they are drawn and shown.
    views: Vec<ViewRecord>,
}

/// Whether a name can name a view and its image: lower-case letters,
/// digits and underscores.
fn is_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().all(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
        })
}

impl Record for ViewsRecord {
    fn validate(&self) -> Result<(), InvalidValue> {
        for (place, view) in self.views.iter().enumerate() {
            require(
                is_file_name(&view.name),
                "views",
                &format!(
                    "have names made of lower-case letters, digits and underscores: {:?} is not one",
                    view.name
                ),
            )?;
            require(
                self.views[..place]
                    .iter()
                    .all(|earlier| earlier.name != view.name),
                "views",
                &format!("have names of their own: {} is given twice", view.name),
            )?;
            require(
                SampleScene::from_name(&view.scene).is_some(),
                "views",
                &format!(
                    "name a scene, {}: {} is not one, in the view {}",
                    SampleScene::names(),
                    view.scene,
                    view.name
                ),
            )?;
            require(
                DebugView::from_name(&view.mode).is_some(),
                "views",
                &format!(
                    "name a view mode, {}: {} is not one, in the view {}",
                    DebugView::ALL.map(DebugView::name).join(", "),
                    view.mode,
                    view.name
                ),
            )?;
            let (x, y, z) = view.position;
            require(
                [x, y, z, view.yaw, view.pitch]
                    .iter()
                    .all(|value| value.is_finite()),
                "views",
                &format!("be placed and turned by numbers, in the view {}", view.name),
            )?;
        }
        for view in &self.views {
            view.date.validate_as("views")?;
            require(
                (0.0..HOURS_PER_DAY).contains(&view.hour),
                "views",
                &format!(
                    "be drawn at an hour from 0 to {HOURS_PER_DAY}, in the view {}",
                    view.name
                ),
            )?;
        }
        require(!self.views.is_empty(), "views", "list at least one view")?;
        let (first, last) = TRACK_SHARES;
        require(
            self.target_points
                .iter()
                .all(|share| (first..=last).contains(share)),
            "target_points",
            "each be a share of its track, from 0 at its start to 1 at its far end",
        )?;
        require(
            (first..=last).contains(&self.searchlight_point),
            "searchlight_point",
            "be a share of its rail, from 0 at its start to 1 at its far end",
        )?;
        require(
            (first..=last).contains(&self.shutter_point),
            "shutter_point",
            "be how far the shutter is closed, from 0 open to 1 closed",
        )
    }
}

/// One fixed view of a sample scene.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReferenceView {
    /// Its name, which names its image too.
    pub(crate) name: String,
    /// The scene it looks at.
    pub(crate) scene: SampleScene,
    /// What the scene is drawn as.
    pub(crate) mode: DebugView,
    /// Where the eye is, in metres.
    pub(crate) position: Vec3,
    /// Where it looks.
    pub(crate) angles: ViewAngles,
    /// The moment of the world it shows, which places the sun, the moon
    /// and the stars.
    pub(crate) time: WorldTime,
}

/// What a pixel and a view may change before they count as changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Thresholds {
    /// How much a channel of a pixel may change before the pixel counts as
    /// changed.
    pub(crate) channel: u8,
    /// How many pixels may change before the view counts as changed.
    pub(crate) pixels: u64,
}

/// Every view, with what a view may change and where the targets stand.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReferenceViews {
    /// The views, in the order of the file.
    pub(crate) views: Vec<ReferenceView>,
    /// What a pixel and a view may change.
    pub(crate) thresholds: Thresholds,
    /// Where each target of the firing lane is held, as a share of its
    /// track.
    pub(crate) target_points: Vec<f32>,
    /// Where the searchlight of the firing lane is held, as a share of its
    /// rail.
    pub(crate) searchlight_point: f32,
    /// How far the shutter of the test ground's pair of rooms is held
    /// closed, from 0 open to 1 closed.
    pub(crate) shutter_point: f32,
}

/// Where what moves on the test ground stands still in the pictures.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct HeldPoints<'a> {
    /// Where each target of the firing lane is held, in the order of the
    /// lane, as a share of its track.
    pub(crate) targets: &'a [f32],
    /// Where the searchlight of the firing lane is held, as a share of its
    /// rail.
    pub(crate) searchlight: f32,
    /// How far the shutter of the pair of rooms is held closed, from 0 open
    /// to 1 closed.
    pub(crate) shutter: f32,
}

impl ReferenceViews {
    /// The views of a valid file.
    fn from_record(record: ViewsRecord) -> Self {
        let views = record
            .views
            .into_iter()
            .filter_map(|view| {
                let (x, y, z) = view.position;
                Some(ReferenceView {
                    scene: SampleScene::from_name(&view.scene)?,
                    mode: DebugView::from_name(&view.mode)?,
                    position: Vec3::new(x, y, z),
                    angles: ViewAngles::new(view.yaw, view.pitch),
                    time: WorldTime {
                        date: view.date,
                        hour: view.hour,
                    },
                    name: view.name,
                })
            })
            .collect();
        Self {
            views,
            thresholds: Thresholds {
                channel: record.channel_threshold,
                pixels: record.pixel_threshold,
            },
            target_points: record.target_points,
            searchlight_point: record.searchlight_point,
            shutter_point: record.shutter_point,
        }
    }

    /// Where what moves on the test ground is held in the pictures.
    pub(crate) fn held_points(&self) -> HeldPoints<'_> {
        HeldPoints {
            targets: &self.target_points,
            searchlight: self.searchlight_point,
            shutter: self.shutter_point,
        }
    }

    /// Reads and checks the file of the views.
    pub(crate) fn load() -> Result<Self, coriolis_core::data::DataError> {
        coriolis_core::data::load_record(std::path::Path::new(VIEWS_FILE)).map(Self::from_record)
    }

    /// Reads and checks the text of a file of views.
    #[cfg(test)]
    pub(crate) fn parse(text: &str) -> Result<Self, coriolis_core::data::DataError> {
        coriolis_core::data::parse_record(text).map(Self::from_record)
    }

    /// The views named `names`, in the order of the file, or the first
    /// name that is not a view.
    pub(crate) fn named<'a>(
        &'a self,
        names: &'a [String],
    ) -> Result<Vec<&'a ReferenceView>, &'a str> {
        if let Some(unknown) = names
            .iter()
            .find(|name| self.views.iter().all(|view| view.name != **name))
        {
            return Err(unknown);
        }
        Ok(self
            .views
            .iter()
            .filter(|view| names.contains(&view.name))
            .collect())
    }

    /// The names of every view, as a sentence lists them.
    pub(crate) fn names(&self) -> String {
        self.views
            .iter()
            .map(|view| view.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[cfg(test)]
mod tests {
    use coriolis_core::content::MapSettings;
    use coriolis_core::data::{DataError, parse_record};
    use coriolis_core::solid::Solid;
    use coriolis_samples::{District, TestGround};
    use coriolis_sim::astronomy::sky_bodies;

    use super::*;
    use crate::sky::FIXED_AFTERNOON;

    const SHIPPED: &str = include_str!("../../../../data/reference_views.ron");

    fn read(text: &str) -> Result<ReferenceViews, DataError> {
        parse_record::<ViewsRecord>(text).map(ReferenceViews::from_record)
    }

    fn refused_field(text: &str) -> Option<&'static str> {
        match read(text) {
            Err(DataError::OutOfRange { field, .. }) => Some(field),
            _ => None,
        }
    }

    #[test]
    fn the_shipped_views_are_twenty_four_views_of_both_scenes_without_tolerance() {
        let views = read(SHIPPED).unwrap();
        assert_eq!(views.views.len(), 24);
        assert_eq!(views.thresholds, Thresholds::default());
        for scene in SampleScene::ALL {
            assert!(
                views.views.iter().any(|view| view.scene == scene),
                "{scene}"
            );
        }
        assert!(
            views
                .views
                .iter()
                .any(|view| view.mode == DebugView::Clusters)
        );
        // The LOD alley is watched in the colours of the levels.
        assert!(views.views.iter().any(|view| view.mode == DebugView::Lods));
        // The layered wall of the material gallery is watched close.
        assert!(views.views.iter().any(|view| view.name == "layered_wall"));
        // Foliage and glass are watched against the sun.
        assert!(
            views
                .views
                .iter()
                .any(|view| view.name == "foliage_and_glass")
        );
        // The wire fence of the test ground is watched for anti-aliasing.
        assert!(
            views
                .views
                .iter()
                .any(|view| view.name == "fence" && view.scene == SampleScene::TestGround)
        );
        let overview = views
            .views
            .iter()
            .find(|view| view.name == "overview")
            .unwrap();
        assert!(overview.position.distance(Vec3::new(55.0, -20.0, 45.0)) < 1e-4);
    }

    fn view<'a>(views: &'a ReferenceViews, name: &str) -> &'a ReferenceView {
        views.views.iter().find(|view| view.name == name).unwrap()
    }

    #[test]
    fn the_views_of_daylight_share_one_afternoon_and_the_others_show_other_hours() {
        let views = read(SHIPPED).unwrap();
        let district: MapSettings =
            parse_record(include_str!("../../../../content/maps/district.ron")).unwrap();
        let other_hours = [
            "dawn",
            "dusk",
            "night",
            "searchlight",
            "street_night",
            "avenue_night",
            "room_night",
            "low_sun_ground",
            "low_sun_stairs",
        ];
        for view in &views.views {
            if !other_hours.contains(&view.name.as_str()) {
                assert_eq!(view.time, FIXED_AFTERNOON, "{}", view.name);
            }
        }
        let sky_of = |name: &str| {
            let time = view(&views, name).time;
            assert_eq!(view(&views, name).scene, SampleScene::District);
            sky_bodies(time.date, time.hour, &district)
        };
        let height = |direction: Vec3| direction.normalize().z.asin().to_degrees();
        // The sun grazes the district at dawn and has just set at dusk.
        let dawn = sky_of("dawn");
        assert!((0.0..5.0).contains(&height(dawn.direction_to_sun)));
        let dusk = sky_of("dusk");
        assert!((-3.0..0.0).contains(&height(dusk.direction_to_sun)));
        // A moon nearly full, high in a sky without the sun.
        let night = sky_of("night");
        assert!(height(night.direction_to_sun) < -18.0);
        assert!(height(night.direction_to_moon) > 45.0);
        assert!(night.moon_illuminated_fraction > 0.98);
        // The view of the night looks at its moon.
        let night_view = view(&views, "night").angles.forward();
        assert!(
            night_view
                .angle_between(night.direction_to_moon)
                .to_degrees()
                < 30.0
        );
        assert_eq!(view(&views, "room_by_day").time, FIXED_AFTERNOON);
        // The searchlight shines in a night without moon.
        let test_ground: MapSettings =
            parse_record(include_str!("../../../../content/maps/test_ground.ron")).unwrap();
        let searchlight = view(&views, "searchlight");
        assert_eq!(searchlight.scene, SampleScene::TestGround);
        let dark = sky_bodies(searchlight.time.date, searchlight.time.hour, &test_ground);
        assert!(height(dark.direction_to_sun) < -18.0);
        assert!(
            height(dark.direction_to_moon) < 0.0 || dark.moon_illuminated_fraction < 0.05,
            "{dark:?}"
        );
        // The district's street and avenue, and the test ground's room, are
        // seen under their lamps in the same night without moon.
        for name in ["street_night", "avenue_night", "room_night"] {
            assert_eq!(view(&views, name).time, searchlight.time, "{name}");
        }
        assert_eq!(view(&views, "street_night").scene, SampleScene::District);
        assert_eq!(view(&views, "avenue_night").scene, SampleScene::District);
        assert_eq!(view(&views, "room_night").scene, SampleScene::TestGround);
        let district_dark = sky_bodies(searchlight.time.date, searchlight.time.hour, &district);
        assert!(height(district_dark.direction_to_sun) < -18.0);
        assert!(
            height(district_dark.direction_to_moon) < 0.0
                || district_dark.moon_illuminated_fraction < 0.05,
            "{district_dark:?}"
        );
        // The low sun of the test ground grazes it at about 8 degrees.
        for name in ["low_sun_ground", "low_sun_stairs"] {
            let low = view(&views, name);
            assert_eq!(low.scene, SampleScene::TestGround, "{name}");
            let sky = sky_bodies(low.time.date, low.time.hour, &test_ground);
            assert!((7.0..9.0).contains(&height(sky.direction_to_sun)), "{name}");
        }
    }

    #[test]
    fn an_hour_or_a_date_out_of_range_is_refused() {
        let late = SHIPPED.replacen("hour: 13.7", "hour: 24.0", 1);
        assert_ne!(late, SHIPPED);
        assert_eq!(refused_field(&late), Some("views"));
        let no_day = SHIPPED.replacen("month: 8, day: 21", "month: 2, day: 30", 1);
        assert_ne!(no_day, SHIPPED);
        assert_eq!(refused_field(&no_day), Some("views"));
    }

    #[test]
    fn an_unknown_scene_or_mode_and_a_name_given_twice_are_refused() {
        let first = SHIPPED.find("scene: \"district\"").unwrap();
        let mut unknown_scene = SHIPPED.to_owned();
        unknown_scene.replace_range(
            first..first + "scene: \"district\"".len(),
            "scene: \"moon\"",
        );
        assert_eq!(refused_field(&unknown_scene), Some("views"));
        let unknown_mode = SHIPPED.replacen("mode: \"clusters\"", "mode: \"wireframe\"", 1);
        assert_ne!(unknown_mode, SHIPPED);
        assert_eq!(refused_field(&unknown_mode), Some("views"));
        let twice = SHIPPED.replacen("name: \"street\"", "name: \"avenue\"", 1);
        assert_ne!(twice, SHIPPED);
        assert_eq!(refused_field(&twice), Some("views"));
        let bad_name = SHIPPED.replacen("name: \"street\"", "name: \"Street view\"", 1);
        assert_eq!(refused_field(&bad_name), Some("views"));
    }

    #[test]
    fn no_curtain_hangs_in_the_rooms_seen_from_inside_by_day() {
        let views = read(SHIPPED).unwrap();
        let district = District::generate();
        for name in ["room", "room_by_day"] {
            let eye = view(&views, name).position;
            // Farther than the width of the room.
            assert!(
                district
                    .lit_curtains()
                    .iter()
                    .flatten()
                    .all(|curtain| curtain.center().distance(eye) > 5.0),
                "{name}"
            );
        }
    }

    #[test]
    fn a_target_point_outside_its_track_is_refused() {
        let views = read(SHIPPED).unwrap();
        assert!(!views.target_points.is_empty());
        let start = SHIPPED.find("target_points: [").unwrap();
        let end = start + SHIPPED[start..].find(']').unwrap() + 1;
        for points in [
            "target_points: [0.0, 1.5, 0.5]",
            "target_points: [-0.1, 0.5, 0.5]",
        ] {
            let mut text = SHIPPED.to_owned();
            text.replace_range(start..end, points);
            assert_eq!(refused_field(&text), Some("target_points"), "{points}");
        }
    }

    #[test]
    fn a_searchlight_point_outside_its_rail_is_refused() {
        let views = read(SHIPPED).unwrap();
        assert!((0.0..=1.0).contains(&views.searchlight_point));
        let start = SHIPPED.find("searchlight_point: ").unwrap();
        let end = start + SHIPPED[start..].find(',').unwrap();
        for point in ["searchlight_point: 1.5", "searchlight_point: -0.1"] {
            let mut text = SHIPPED.to_owned();
            text.replace_range(start..end, point);
            assert_eq!(refused_field(&text), Some("searchlight_point"), "{point}");
        }
    }

    #[test]
    fn a_shutter_point_outside_its_travel_is_refused() {
        let views = read(SHIPPED).unwrap();
        assert!((0.0..=1.0).contains(&views.shutter_point));
        assert!((views.held_points().shutter - views.shutter_point).abs() < f32::EPSILON);
        let start = SHIPPED.find("shutter_point: ").unwrap();
        let end = start + SHIPPED[start..].find(',').unwrap();
        for point in ["shutter_point: 1.5", "shutter_point: -0.1"] {
            let mut text = SHIPPED.to_owned();
            text.replace_range(start..end, point);
            assert_eq!(refused_field(&text), Some("shutter_point"), "{point}");
        }
    }

    /// Whether a ray from `from` along `direction` meets something the
    /// test ground collides with.
    fn meets_the_test_ground(ground: &TestGround, from: Vec3, direction: Vec3) -> bool {
        ground.solids().any(|solid| {
            solid
                .solid
                .line_span(from, direction)
                .is_some_and(|(_, leaves)| leaves > 0.0)
        })
    }

    #[test]
    fn the_leak_rooms_are_seen_from_the_dark_doorway_while_the_sun_comes_in_through_the_bay() {
        const EYE_HEIGHT: f32 = 1.7;
        // How far inside the lit room's walls the sunlit floor lies.
        const WELL_INSIDE: f32 = 0.4;
        const PATCH_STEPS: u16 = 4;
        let views = read(SHIPPED).unwrap();
        let leak = view(&views, "leak_rooms");
        assert_eq!(leak.scene, SampleScene::TestGround);
        assert_eq!(leak.mode, DebugView::Lit);
        assert_eq!(leak.time, FIXED_AFTERNOON);
        assert_eq!(
            views.views.last().map(|last| last.name.as_str()),
            Some("leak_rooms")
        );
        let ground = TestGround::generate();
        let rooms = ground.leak_rooms();
        // The eye stands in the doorway of the dark room.
        let doorway = rooms.doorway;
        let eye = leak.position;
        assert!((eye.z - EYE_HEIGHT).abs() < 1e-4);
        assert!(eye.x > doorway.min().x && eye.x < doorway.max().x);
        assert!(eye.y >= doorway.min().y && eye.y <= doorway.max().y);
        // It looks at the foot of the common wall, at its middle.
        let foot = Vec3::new(rooms.common_wall.max().x, rooms.common_wall.center().y, 0.0);
        let aim = leak.angles.forward().angle_between(foot - eye).to_degrees();
        assert!(aim < 1.0, "{aim}");
        // The sun, about 46 degrees high in the south-west, comes in
        // through the bay and lights a patch of the lit room's floor well
        // inside its walls; the open shutter leaves it be, the closed one
        // stops it.
        let test_ground: MapSettings =
            parse_record(include_str!("../../../../content/maps/test_ground.ron")).unwrap();
        let sun = sky_bodies(leak.time.date, leak.time.hour, &test_ground).direction_to_sun;
        let height = sun.z.asin().to_degrees();
        assert!((44.0..50.0).contains(&height), "{height}");
        assert!(sun.x < 0.0 && sun.y < 0.0, "{sun}");
        let shutter = ground.shutter();
        let (open, closed) = (shutter.panel_at(0.0), shutter.panel_at(1.0));
        let bay = rooms.bay;
        let room = rooms.lit_room;
        let mut lit = 0;
        for across in 0..=PATCH_STEPS {
            for up in 0..PATCH_STEPS {
                let share = |step: u16| (f32::from(step) + 0.5) / f32::from(PATCH_STEPS + 1);
                // Through the middle of the thickness of the wall.
                let through = Vec3::new(
                    bay.min().x + bay.size().x * share(across),
                    bay.center().y,
                    bay.size().z * share(up),
                );
                let floor = through - sun * (through.z / sun.z);
                let inside = floor.x > room.min().x + WELL_INSIDE
                    && floor.x < room.max().x - WELL_INSIDE
                    && floor.y > room.min().y + WELL_INSIDE
                    && floor.y < room.max().y - WELL_INSIDE;
                if !inside {
                    continue;
                }
                lit += 1;
                let above = floor + Vec3::Z * 1e-3;
                assert!(!meets_the_test_ground(&ground, above, sun), "{floor}");
                assert!(Solid::Box(open).line_span(above, sun).is_none(), "{floor}");
                assert!(
                    Solid::Box(closed).line_span(above, sun).is_some(),
                    "{floor}"
                );
            }
        }
        // At least half of the bay lights the floor well inside the room.
        assert!(2 * lit >= (PATCH_STEPS + 1) * PATCH_STEPS, "{lit}");
        // No sun on the floor of the dark room.
        for x in 0..=PATCH_STEPS {
            for y in 0..=PATCH_STEPS {
                let share = |step: u16| f32::from(step) / f32::from(PATCH_STEPS);
                let floor = Vec3::new(
                    rooms.dark_room.min().x + rooms.dark_room.size().x * share(x),
                    rooms.dark_room.min().y + rooms.dark_room.size().y * share(y),
                    1e-3,
                );
                assert!(meets_the_test_ground(&ground, floor, sun), "{floor}");
            }
        }
    }

    #[test]
    fn views_are_named_and_an_unknown_name_is_given_back() {
        let views = read(SHIPPED).unwrap();
        let asked = ["street".to_owned(), "avenue".to_owned()];
        let named = views.named(&asked).unwrap();
        // In the order of the file, whatever the order asked.
        let in_order: Vec<&str> = named.iter().map(|view| view.name.as_str()).collect();
        assert_eq!(in_order, ["avenue", "street"]);
        let unknown = ["street".to_owned(), "roof".to_owned()];
        assert_eq!(views.named(&unknown), Err("roof"));
        assert!(views.names().starts_with("avenue, "));
    }
}
