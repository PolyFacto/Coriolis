//! The sample scenes as the renderer sees them: meshes, textures and light.

use std::f32::consts::PI;
use std::time::Instant;

use coriolis_core::image::{Image, Rgba8};
use coriolis_core::math::{Aabb, Mat4, StartPoint, Vec3, ViewAngles, WORLD_UP};
use coriolis_core::mesh::Mesh;
use coriolis_geometry::{DetailedMesh, ReductionSettings};
use coriolis_physics::StaticCollisionWorld;
use coriolis_render::{Instance, LevelSettings, Lighting, MeshHandle, Renderer, TextureHandle};
use coriolis_samples::{
    BlockKind, District, DistrictKind, ObjectModel, SampleScene, TestGround, prototype_grid_texture,
};
use coriolis_sim::HitZonesTuning;
use coriolis_sim::collision::{Capsule, PlacedCapsule};
use coriolis_sim::hit_zones::{HitZone, HitZones};

use crate::app::ClientError;

/// Direction from the scene towards the sun, before normalisation: high in
/// the sky, to the south-west, so that each face of a box gets its own shade.
const DIRECTION_TO_SUN: Vec3 = Vec3::new(-0.45, -0.6, 0.8);

/// Light received by a surface that faces the sun, in linear colour.
const SUN_RADIANCE: Vec3 = Vec3::new(0.72, 0.68, 0.6);

/// Light received by every surface, in linear colour.
const AMBIENT_RADIANCE: Vec3 = Vec3::new(0.24, 0.27, 0.32);

/// Colour of the sky, in linear colour.
const SKY_COLOR: Vec3 = Vec3::new(0.35, 0.55, 0.85);

/// The light of the sample scenes: a fixed sun and ambient light, no
/// shadows.
pub(crate) const LIGHTING: Lighting = Lighting {
    direction_to_sun: DIRECTION_TO_SUN,
    sun_radiance: SUN_RADIANCE,
    ambient_radiance: AMBIENT_RADIANCE,
    sky_color: SKY_COLOR,
};

/// Tint of the ground, a dull green.
const GROUND_TINT: Vec3 = Vec3::new(0.55, 0.62, 0.5);

/// Tint of walls and slabs: the prototype grid as it is.
const STRUCTURE_TINT: Vec3 = Vec3::ONE;

/// Tint of the staircase, a pale sand.
const STAIR_TINT: Vec3 = Vec3::new(0.95, 0.85, 0.7);

/// Tint of the ramps, a pale blue that sets them apart from the stairs.
const RAMP_TINT: Vec3 = Vec3::new(0.7, 0.82, 0.95);

/// Tint of the crates, a light wood.
const CRATE_TINT: Vec3 = Vec3::new(0.9, 0.68, 0.42);

/// Tint of the untextured crate: the missing-texture pattern as it is.
const UNTEXTURED_TINT: Vec3 = Vec3::ONE;

/// Tint of distance posts and the firing line, a signal yellow.
const MARKER_TINT: Vec3 = Vec3::new(1.0, 0.75, 0.15);

/// Tint of the person-sized silhouettes, a red that stands out at range.
const SILHOUETTE_TINT: Vec3 = Vec3::new(0.9, 0.25, 0.2);

/// Tint of the test panels and plates rounds are fired through and at.
/// Their surface types are told apart in the "surface types" view.
const PANEL_TINT: Vec3 = Vec3::new(0.55, 0.6, 0.65);

/// Tint of the other characters' volume while nothing says where their hit
/// zones are, an orange no part of the test ground has.
const PLAYER_TINT: Vec3 = Vec3::new(1.0, 0.45, 0.1);

/// Tint of the head of the other characters, a bright red.
const HEAD_TINT: Vec3 = Vec3::new(1.0, 0.15, 0.1);

/// Tint of the torso of the other characters: the orange of their volume.
const TORSO_TINT: Vec3 = PLAYER_TINT;

/// Tint of the legs of the other characters, a yellow.
const LEGS_TINT: Vec3 = Vec3::new(1.0, 0.8, 0.15);

/// Tint of the mark that shows where another player looks, a light blue
/// that stands out against the volume it sticks out of.
const VIEW_MARK_TINT: Vec3 = Vec3::new(0.3, 0.85, 1.0);

/// Half the size of the mark that shows where another player looks, in
/// metres: across, along the view and upwards.
const VIEW_MARK_HALF_SIZE: Vec3 = Vec3::new(0.09, 0.14, 0.05);

/// Tint of the roadway of the district, an asphalt grey.
const ROAD_TINT: Vec3 = Vec3::new(0.34, 0.35, 0.38);

/// Tint of the pavements and the yards, a pale concrete.
const PAVEMENT_TINT: Vec3 = Vec3::new(0.66, 0.66, 0.62);

/// Tint of the outer walls of the buildings, a warm plaster.
const FACADE_TINT: Vec3 = Vec3::new(0.86, 0.74, 0.58);

/// Tint of the walls inside the buildings: the prototype grid as it is.
const PARTITION_TINT: Vec3 = Vec3::ONE;

/// Tint of the floors and the roofs, a cool grey.
const SLAB_TINT: Vec3 = Vec3::new(0.6, 0.64, 0.7);

/// Tint of the street lamps, the bollards and the skips: painted metal,
/// dark, green-grey and green.
const LAMP_TINT: Vec3 = Vec3::new(0.25, 0.27, 0.3);
const BOLLARD_TINT: Vec3 = Vec3::new(0.45, 0.5, 0.48);
const SKIP_TINT: Vec3 = Vec3::new(0.2, 0.45, 0.3);

/// Tint of the barrels, a signal blue.
const BARREL_TINT: Vec3 = Vec3::new(0.2, 0.4, 0.75);

/// Tint of the wooden furniture: benches, tables and chairs, then the
/// darker cabinets and shelves.
const WOOD_TINT: Vec3 = CRATE_TINT;
const DARK_WOOD_TINT: Vec3 = Vec3::new(0.6, 0.42, 0.26);

/// Tint of the beds, a faded red.
const BED_TINT: Vec3 = Vec3::new(0.75, 0.4, 0.38);

/// Radius and height of the round meshes as given to the renderer. Drawing scales them
/// to the size of each character.
const UNIT: f32 = 1.0;

/// Width and height of the plain white texture, in texels.
const WHITE_TEXTURE_SIZE: u32 = 1;

/// Opaque white.
const WHITE: Rgba8 = [u8::MAX; 4];

/// Milliseconds in a second, to log durations.
const MILLISECONDS_PER_SECOND: f64 = 1000.0;

/// How a kind of block is drawn.
struct Appearance {
    /// Whether the block carries the prototype grid. Without it, the
    /// engine's missing-texture pattern shows.
    has_texture: bool,
    /// Linear colour multiplied with the texture.
    tint: Vec3,
}

/// How a kind of block of the district is tinted.
fn district_tint(kind: DistrictKind) -> Vec3 {
    match kind {
        DistrictKind::Road => ROAD_TINT,
        DistrictKind::Pavement => PAVEMENT_TINT,
        DistrictKind::Facade => FACADE_TINT,
        DistrictKind::Partition => PARTITION_TINT,
        DistrictKind::Slab => SLAB_TINT,
        DistrictKind::Stair => STAIR_TINT,
    }
}

/// How a model of repeated object is tinted.
fn model_tint(model: ObjectModel) -> Vec3 {
    match model {
        ObjectModel::StreetLamp => LAMP_TINT,
        ObjectModel::Barrel => BARREL_TINT,
        ObjectModel::Bollard => BOLLARD_TINT,
        ObjectModel::Skip => SKIP_TINT,
        ObjectModel::Bench | ObjectModel::Table | ObjectModel::Chair => WOOD_TINT,
        ObjectModel::Bed => BED_TINT,
        ObjectModel::Cabinet | ObjectModel::Shelf => DARK_WOOD_TINT,
    }
}

fn appearance_of(kind: BlockKind) -> Appearance {
    let (has_texture, tint) = match kind {
        BlockKind::Ground => (true, GROUND_TINT),
        BlockKind::Structure => (true, STRUCTURE_TINT),
        BlockKind::Stair => (true, STAIR_TINT),
        BlockKind::Ramp => (true, RAMP_TINT),
        BlockKind::Crate => (true, CRATE_TINT),
        BlockKind::UntexturedCrate => (false, UNTEXTURED_TINT),
        BlockKind::Marker => (true, MARKER_TINT),
        BlockKind::Silhouette => (true, SILHOUETTE_TINT),
        BlockKind::Panel => (true, PANEL_TINT),
    };
    Appearance { has_texture, tint }
}

/// What the renderer holds to draw the other players.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PlayerMeshes {
    /// Half a sphere of radius 1, pole up, rim on the origin's plane.
    dome: MeshHandle,
    /// The side of a cylinder of radius 1 from the origin up to 1.
    tube: MeshHandle,
    /// The mark that shows where a player looks, centred on the origin and
    /// pointing along +Y.
    view_mark: MeshHandle,
    texture: TextureHandle,
}

/// How a hit zone is tinted.
fn zone_tint(zone: HitZone) -> Vec3 {
    match zone {
        HitZone::Head => HEAD_TINT,
        HitZone::Torso => TORSO_TINT,
        HitZone::Legs => LEGS_TINT,
    }
}

/// The volumes that draw a character whose collision volume is `collision`
/// with its lowest point at `bottom`, each with its tint: its hit zones as
/// the server judges them, `body_height` tall, once `zones` says where
/// they are, and its collision volume until then.
pub(crate) fn body_volumes(
    collision: Capsule,
    bottom: Vec3,
    body_height: f32,
    zones: Option<&HitZonesTuning>,
) -> Vec<(PlacedCapsule, Vec3)> {
    let Some(zones) = zones else {
        let whole = PlacedCapsule {
            capsule: Capsule {
                radius: collision.radius,
                height: body_height,
            },
            bottom,
        };
        return vec![(whole, PLAYER_TINT)];
    };
    let placed = HitZones::placed(bottom, body_height, collision.radius, zones);
    HitZone::ALL
        .map(|zone| (placed.zone(zone), zone_tint(zone)))
        .to_vec()
}

/// Another character to draw.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DrawnPlayer {
    /// The volumes that make its body, each with its tint.
    pub(crate) volumes: Vec<(PlacedCapsule, Vec3)>,
    /// Radius of the character's collision volume.
    pub(crate) radius: f32,
    /// Where the character sees from.
    pub(crate) eye: Vec3,
    /// Direction the character looks in.
    pub(crate) view: ViewAngles,
}

impl PlayerMeshes {
    fn instance(&self, mesh: MeshHandle, tint: Vec3, world_from_local: Mat4) -> Instance {
        Instance {
            mesh,
            texture: Some(self.texture),
            tint,
            world_from_local,
            levels: LevelSettings::default(),
        }
    }

    /// Adds to `instances` what draws an upright capsule.
    fn draw_capsule(&self, placed: PlacedCapsule, tint: Vec3, instances: &mut Vec<Instance>) {
        let Capsule { radius, height } = placed.capsule;
        let lower_center = placed.bottom + WORLD_UP * radius;
        let upper_center = placed.bottom + WORLD_UP * (height - radius);
        let side_height = (height - 2.0 * radius).max(0.0);
        instances.push(self.instance(
            self.tube,
            tint,
            Mat4::from_translation(lower_center)
                * Mat4::from_scale(Vec3::new(radius, radius, side_height)),
        ));
        instances.push(self.instance(
            self.dome,
            tint,
            Mat4::from_translation(upper_center) * Mat4::from_scale(Vec3::splat(radius)),
        ));
        instances.push(self.instance(
            self.dome,
            tint,
            Mat4::from_translation(lower_center)
                * Mat4::from_rotation_x(PI)
                * Mat4::from_scale(Vec3::splat(radius)),
        ));
    }

    /// Adds to `instances` what draws a character: its body, and a mark at
    /// eye height that sticks out of it towards where the character looks.
    pub(crate) fn draw(&self, player: &DrawnPlayer, instances: &mut Vec<Instance>) {
        for (volume, tint) in &player.volumes {
            self.draw_capsule(*volume, *tint, instances);
        }
        let (forward, right) = (player.view.forward(), player.view.right());
        let center = player.eye + forward * player.radius;
        instances.push(self.instance(
            self.view_mark,
            VIEW_MARK_TINT,
            Mat4::from_cols(
                right.extend(0.0),
                forward.extend(0.0),
                right.cross(forward).extend(0.0),
                center.extend(1.0),
            ),
        ));
    }
}

/// Something the scenery generated by code draws.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Generated {
    /// What draws it.
    pub(crate) instance: Instance,
    /// The name of the surface type it is made of, when it names one.
    pub(crate) surface: Option<&'static str>,
}

impl Generated {
    /// Something that names no surface type.
    fn plain(instance: Instance) -> Self {
        Self {
            instance,
            surface: None,
        }
    }
}

/// A scene loaded for drawing and for prediction. What draws it is in the
/// renderer.
pub(crate) struct LoadedScene {
    /// What draws it, before what its map places.
    pub(crate) instances: Vec<Generated>,
    /// What characters collide with in it.
    pub(crate) scenery: StaticCollisionWorld,
    /// Its first start point, where the scene is seen from while there is
    /// no character to follow.
    pub(crate) first_start: Vec3,
}

/// Gives the renderer the prototype grid, which every sample scene and the
/// players wear.
pub(crate) fn upload_grid(renderer: &mut Renderer) -> Result<TextureHandle, ClientError> {
    Ok(renderer.add_texture(&prototype_grid_texture())?)
}

/// Gives the renderer a plain white texture, which the parts of imported
/// models that have no texture wear: they show the colour of their tint.
pub(crate) fn upload_white(renderer: &mut Renderer) -> Result<TextureHandle, ClientError> {
    Ok(renderer.add_texture(&Image::plain(WHITE_TEXTURE_SIZE, WHITE_TEXTURE_SIZE, WHITE))?)
}

/// Cuts a mesh into clusters and gives it to the renderer whole, without
/// lighter levels: the players, which move, are always drawn so.
fn add_mesh(renderer: &mut Renderer, mesh: &Mesh) -> Result<MeshHandle, ClientError> {
    Ok(renderer.add_mesh(&DetailedMesh::whole(mesh)?)?)
}

/// Makes the levels of detail of a mesh of the scenery, cuts each into
/// clusters and gives them to the renderer. The engine's settings apply,
/// as for an imported model without a settings file.
fn add_scenery_mesh(renderer: &mut Renderer, mesh: &Mesh) -> Result<MeshHandle, ClientError> {
    Ok(renderer.add_mesh(&DetailedMesh::build(mesh, ReductionSettings::default())?)?)
}

/// Something of the scenery generated by code, at the engine's level
/// settings.
fn scenery_instance(
    mesh: MeshHandle,
    texture: Option<TextureHandle>,
    tint: Vec3,
    world_from_local: Mat4,
) -> Instance {
    Instance {
        mesh,
        texture,
        tint,
        world_from_local,
        levels: LevelSettings::default(),
    }
}

/// Gives the renderer the shapes of the players, textured with `grid`.
pub(crate) fn upload_players(
    renderer: &mut Renderer,
    grid: TextureHandle,
) -> Result<PlayerMeshes, ClientError> {
    let (mut dome, mut tube, mut view_mark) = (Mesh::default(), Mesh::default(), Mesh::default());
    dome.push_dome(UNIT)?;
    tube.push_tube(UNIT, UNIT)?;
    view_mark.push_box(Aabb::from_corners(
        -VIEW_MARK_HALF_SIZE,
        VIEW_MARK_HALF_SIZE,
    ))?;
    Ok(PlayerMeshes {
        dome: add_mesh(renderer, &dome)?,
        tube: add_mesh(renderer, &tube)?,
        view_mark: add_mesh(renderer, &view_mark)?,
        texture: grid,
    })
}

/// Builds a sample scene and gives it to the renderer, textured with
/// `grid`. Its meshes are generated by code, given their levels of detail
/// and cut into clusters here, when the scene loads; the models its map
/// places are imported once and come from the cache (see `content.rs`).
pub(crate) fn load(
    renderer: &mut Renderer,
    scene: SampleScene,
    grid: TextureHandle,
) -> Result<LoadedScene, ClientError> {
    let started = Instant::now();
    let (instances, scenery, start_points) = match scene {
        SampleScene::TestGround => test_ground(renderer, grid)?,
        SampleScene::District => district(renderer, grid)?,
    };
    tracing::info!(
        "the meshes of {scene} were built, given their levels of detail and cut into clusters \
         in {:.0} ms",
        started.elapsed().as_secs_f64() * MILLISECONDS_PER_SECOND
    );
    let drawn: Vec<Instance> = instances
        .iter()
        .map(|generated| generated.instance)
        .collect();
    renderer.set_scene(&drawn)?;
    Ok(LoadedScene {
        instances,
        scenery,
        first_start: first_position(&start_points),
    })
}

/// What a scene is made of: what draws it, what characters collide with,
/// and where they start.
type SceneParts = (Vec<Generated>, StaticCollisionWorld, Vec<StartPoint>);

/// The test ground: one mesh per kind of block, and one per surface type
/// for the panels and plates, which name theirs.
fn test_ground(renderer: &mut Renderer, grid: TextureHandle) -> Result<SceneParts, ClientError> {
    let ground = TestGround::generate();
    let mut instances = Vec::new();
    for kind in BlockKind::ALL {
        let appearance = appearance_of(kind);
        let mut add = |mesh: &Mesh, surface: Option<&'static str>| {
            let instance = scenery_instance(
                add_scenery_mesh(renderer, mesh)?,
                appearance.has_texture.then_some(grid),
                appearance.tint,
                Mat4::IDENTITY,
            );
            instances.push(Generated { instance, surface });
            Ok::<(), ClientError>(())
        };
        if kind == BlockKind::Panel {
            for surface in ground.panel_surfaces() {
                add(&ground.mesh_of_surface(surface)?, Some(surface))?;
            }
        } else {
            add(&ground.mesh_of(kind)?, None)?;
        }
    }
    Ok((
        instances,
        StaticCollisionWorld::new(ground.solids())?,
        ground.start_points(),
    ))
}

/// The district: one mesh per kind of block, then each repeated object as
/// an instance of the mesh of its model.
fn district(renderer: &mut Renderer, grid: TextureHandle) -> Result<SceneParts, ClientError> {
    let district = District::generate();
    let mut instances = Vec::new();
    for kind in DistrictKind::ALL {
        instances.push(Generated::plain(scenery_instance(
            add_scenery_mesh(renderer, &district.mesh_of(kind)?)?,
            Some(grid),
            district_tint(kind),
            Mat4::IDENTITY,
        )));
    }
    let mut models = Vec::new();
    for model in ObjectModel::ALL {
        models.push(add_scenery_mesh(renderer, &model.mesh()?)?);
    }
    for object in district.objects() {
        if let Some(mesh) = models.get(object.model.index()) {
            instances.push(Generated::plain(scenery_instance(
                *mesh,
                Some(grid),
                model_tint(object.model),
                object.world_from_local(),
            )));
        }
    }
    Ok((
        instances,
        StaticCollisionWorld::new(district.solids())?,
        district.start_points(),
    ))
}

/// Where the first start point of a scene is.
fn first_position(start_points: &[StartPoint]) -> Vec3 {
    start_points
        .first()
        .map_or(Vec3::ZERO, |start| start.position)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_untextured_crate_shows_the_missing_texture() {
        for kind in BlockKind::ALL {
            assert_eq!(
                appearance_of(kind).has_texture,
                kind != BlockKind::UntexturedCrate
            );
        }
    }

    #[test]
    fn a_character_is_drawn_whole_until_its_hit_zones_are_known() {
        let collision = Capsule {
            radius: 0.3,
            height: 1.8,
        };
        let bottom = Vec3::new(2.0, 3.0, 0.5);
        let whole = body_volumes(collision, bottom, 1.8, None);
        assert_eq!(whole.len(), 1);
        assert_eq!(whole[0].0.capsule, collision);
        assert_eq!(whole[0].1, PLAYER_TINT);

        let shooting: coriolis_sim::ShootingTuning =
            coriolis_core::data::parse_record(coriolis_server::BUILT_IN_SHOOTING).unwrap();
        let zones = body_volumes(collision, bottom, 1.8, Some(&shooting.hit_zones));
        let tints: Vec<Vec3> = zones.iter().map(|(_, tint)| *tint).collect();
        assert_eq!(tints, [HEAD_TINT, TORSO_TINT, LEGS_TINT]);
        // The zones stand on each other from the feet to the top of the head.
        let lowest = zones
            .iter()
            .map(|(zone, _)| zone.bottom.z)
            .fold(f32::INFINITY, f32::min);
        let highest = zones
            .iter()
            .map(|(zone, _)| zone.bottom.z + zone.capsule.height)
            .fold(f32::NEG_INFINITY, f32::max);
        assert!((lowest - bottom.z).abs() < 1e-4 && (highest - bottom.z - 1.8).abs() < 1e-4);
    }

    #[test]
    fn kinds_of_blocks_of_the_district_are_told_apart_by_their_tint() {
        for (index, kind) in DistrictKind::ALL.into_iter().enumerate() {
            for other in &DistrictKind::ALL[index + 1..] {
                assert_ne!(
                    district_tint(kind),
                    district_tint(*other),
                    "{kind:?} {other:?}"
                );
            }
        }
        // Objects stand out against the pavement they stand on.
        for model in ObjectModel::ALL {
            assert_ne!(model_tint(model), PAVEMENT_TINT, "{model:?}");
        }
    }

    #[test]
    fn light_never_exceeds_what_the_screen_can_show() {
        assert!((SUN_RADIANCE + AMBIENT_RADIANCE).max_element() <= 1.0);
    }
}
