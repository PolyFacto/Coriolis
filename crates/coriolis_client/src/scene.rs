//! The sample scenes as the renderer sees them: meshes, materials and
//! light.

use std::f32::consts::PI;
use std::time::Instant;

use coriolis_core::content::{Compression, PlacedLight};
use coriolis_core::encoded_texture::EncodedTexture;
use coriolis_core::image::Image;
use coriolis_core::math::{Aabb, Mat4, StartPoint, Vec2, Vec3, ViewAngles, WORLD_UP};
use coriolis_core::mesh::Mesh;
use coriolis_core::texture::{MipChain, TextureRole};
use coriolis_geometry::{DetailedMesh, ReductionSettings};
use coriolis_import::{CompressionQuality, encode, encoding_for};
use coriolis_physics::StaticCollisionWorld;
use coriolis_render::{
    EMISSIVE_AS_MATERIAL, Instance, LevelSettings, Material, MaterialMap, MeshHandle, Renderer,
    Transmission,
};
use coriolis_samples::{
    BlockKind, District, DistrictKind, GeneratedMaterial, LIT_CURTAIN, ObjectModel,
    STREET_LAMP_GLOW, STREET_LAMP_SWITCH, SampleScene, Shutter, SpotRail, TestGround,
    lit_curtain_nits, prototype_grid_texture, street_lamp_glow_nits,
};
use coriolis_sim::HitZonesTuning;
use coriolis_sim::collision::{Capsule, PlacedCapsule};
use coriolis_sim::hit_zones::{HitZone, HitZones};

use crate::app::ClientError;
use crate::lights::Glow;

/// The tint that leaves a material as it is.
const PLAIN: Vec3 = Vec3::ONE;

/// Tint of the ground, a dull green.
const GROUND_TINT: Vec3 = Vec3::new(0.55, 0.62, 0.5);

/// Tint of the staircase, a pale sand.
const STAIR_TINT: Vec3 = Vec3::new(0.95, 0.85, 0.7);

/// Tint of the ramps, a pale blue that sets them apart from the stairs.
const RAMP_TINT: Vec3 = Vec3::new(0.7, 0.82, 0.95);

/// Tint of the crates, a light wood.
const CRATE_TINT: Vec3 = Vec3::new(0.9, 0.68, 0.42);

/// Tint of distance posts and the firing line, a signal yellow.
const MARKER_TINT: Vec3 = Vec3::new(1.0, 0.75, 0.15);

/// Tint of the person-sized silhouettes, a red that stands out at range.
const SILHOUETTE_TINT: Vec3 = Vec3::new(0.9, 0.25, 0.2);

/// Tint of the test panels and plates rounds are fired through and at.
/// Their surface types are told apart in the "surface types" view.
const PANEL_TINT: Vec3 = Vec3::new(0.55, 0.6, 0.65);

/// Base colour of the frosted lens of a street lamp, an off-white.
const LENS_COLOUR: Vec3 = Vec3::splat(0.8);

/// Roughness of the frosted lens of a street lamp.
const LENS_ROUGHNESS: f32 = 0.4;

/// Base colour of the curtains of the district that are lit at night, a
/// plain unbleached fabric by day.
const CURTAIN_COLOUR: Vec3 = Vec3::new(0.6, 0.55, 0.45);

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

/// Tint of the roadway of the district: concrete darkened to asphalt.
const ROAD_TINT: Vec3 = Vec3::new(0.5, 0.5, 0.54);

/// Tint of the floors and the roofs: a cooler concrete.
const SLAB_TINT: Vec3 = Vec3::new(0.85, 0.9, 1.0);

/// Tint of the stairs of the district: a warmer concrete.
const DISTRICT_STAIR_TINT: Vec3 = Vec3::new(1.0, 0.92, 0.8);

/// Tint of the street lamps, the bollards and the skips: painted metal,
/// dark, green-grey and green.
const LAMP_TINT: Vec3 = Vec3::new(0.25, 0.27, 0.3);
const BOLLARD_TINT: Vec3 = Vec3::new(0.45, 0.5, 0.48);
const SKIP_TINT: Vec3 = Vec3::new(0.2, 0.45, 0.3);

/// Tint of the barrels, a signal blue.
const BARREL_TINT: Vec3 = Vec3::new(0.2, 0.4, 0.75);

/// Tint of the darker wooden furniture: cabinets and shelves.
const DARK_WOOD_TINT: Vec3 = Vec3::new(0.62, 0.55, 0.5);

/// Tint of the beds, a faded red.
const BED_TINT: Vec3 = Vec3::new(0.75, 0.4, 0.38);

/// Radius and height of the round meshes as given to the renderer. Drawing scales them
/// to the size of each character.
const UNIT: f32 = 1.0;

/// Colour that clean window glass of the district gives what is seen
/// through it: the faint green of float glass.
const WINDOW_GLASS_TINT: Vec3 = Vec3::new(0.9, 0.96, 0.94);

/// How much of what lies behind the window glass of the district it hides,
/// from 0, none, to 1, all.
const WINDOW_GLASS_OPACITY: f32 = 0.05;

/// Roughness of the window glass of the district: polished.
const WINDOW_GLASS_ROUGHNESS: f32 = 0.05;

/// Name of the window glass of the district, as the debug panel shows it.
const WINDOW_GLASS_MATERIAL: &str = "generated/window_glass";

/// Name of the material of the prototype grid, as the debug panel shows it.
const GRID_MATERIAL: &str = "generated/prototype_grid";

/// Name of the material that shows the missing-texture pattern.
const MISSING_MATERIAL: &str = "generated/missing_texture";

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

/// What a kind of block of the district is made of, and how it is tinted.
fn district_look(kind: DistrictKind) -> (GeneratedMaterial, Vec3) {
    match kind {
        DistrictKind::Road => (GeneratedMaterial::Concrete, ROAD_TINT),
        DistrictKind::Pavement => (GeneratedMaterial::Concrete, PLAIN),
        DistrictKind::Facade => (GeneratedMaterial::Brick, PLAIN),
        DistrictKind::Partition => (GeneratedMaterial::Plaster, PLAIN),
        DistrictKind::Slab => (GeneratedMaterial::Concrete, SLAB_TINT),
        DistrictKind::Stair => (GeneratedMaterial::Concrete, DISTRICT_STAIR_TINT),
    }
}

/// What a model of repeated object is made of, and how it is tinted.
fn model_look(model: ObjectModel) -> (GeneratedMaterial, Vec3) {
    match model {
        ObjectModel::StreetLamp => (GeneratedMaterial::PaintedMetal, LAMP_TINT),
        ObjectModel::Barrel => (GeneratedMaterial::PaintedMetal, BARREL_TINT),
        ObjectModel::Bollard => (GeneratedMaterial::PaintedMetal, BOLLARD_TINT),
        ObjectModel::Skip => (GeneratedMaterial::PaintedMetal, SKIP_TINT),
        ObjectModel::Bench | ObjectModel::Table | ObjectModel::Chair => {
            (GeneratedMaterial::Wood, PLAIN)
        }
        ObjectModel::Bed => (GeneratedMaterial::Plaster, BED_TINT),
        ObjectModel::Cabinet | ObjectModel::Shelf => (GeneratedMaterial::Wood, DARK_WOOD_TINT),
    }
}

fn appearance_of(kind: BlockKind) -> Appearance {
    let (has_texture, tint) = match kind {
        BlockKind::Ground => (true, GROUND_TINT),
        BlockKind::Structure => (true, PLAIN),
        BlockKind::Stair => (true, STAIR_TINT),
        BlockKind::Ramp => (true, RAMP_TINT),
        BlockKind::Crate => (true, CRATE_TINT),
        BlockKind::UntexturedCrate => (false, PLAIN),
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
    material: Material,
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
            material: self.material.into(),
            tint,
            emissive: EMISSIVE_AS_MATERIAL,
            emissive_bounces: true,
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
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Generated {
    /// What draws it.
    pub(crate) instance: Instance,
    /// The name of its material, as the debug panel shows it.
    pub(crate) material: &'static str,
    /// The name of the surface type it is made of, when it names one.
    pub(crate) surface: Option<&'static str>,
    /// What it glows with: its light, when it is the glowing part of a model
    /// with lights, or a switch alone.
    pub(crate) glow: Option<Glow>,
}

/// The materials of what code generates, in the renderer.
#[derive(Debug, Clone)]
pub(crate) struct SceneMaterials {
    /// The prototype grid, which the test ground and the players wear.
    grid: Material,
    /// The missing-texture pattern, which the untextured crate wears.
    missing: Material,
    /// Plain white, which the view of surface types tints.
    pub(crate) white: Material,
    /// The materials of the scenery generated by code, in the order of
    /// [`GeneratedMaterial::SCENERY`].
    generated: Vec<Material>,
    /// The clean glass of the windows of the district.
    window_glass: Material,
    /// The lens of the street lamps, which glows with their light.
    street_lamp_glow: Material,
    /// The curtains of the district lit at night.
    lit_curtain: Material,
}

impl SceneMaterials {
    /// The material of the scenery generated by code made of `kind`.
    fn generated(&self, kind: GeneratedMaterial) -> Material {
        GeneratedMaterial::SCENERY
            .iter()
            .position(|known| *known == kind)
            .and_then(|place| self.generated.get(place))
            .copied()
            .unwrap_or(self.missing)
    }
}

/// The material that shows the missing-texture pattern: what wears a base
/// colour texture that cannot be used.
pub(crate) fn missing_material() -> Material {
    Material {
        base_colour_map: Some(MaterialMap {
            texture: None,
            second_uv: false,
        }),
        ..Material::plain(PLAIN)
    }
}

/// A texture made by code or read whole, with its smaller versions,
/// compressed at high quality as an imported texture finally is.
pub(crate) fn encoded_at_high_quality(
    image: Image,
    role: TextureRole,
) -> Result<EncodedTexture, ClientError> {
    encode(
        &MipChain::build(image, role, None),
        encoding_for(role, Compression::Automatic),
        CompressionQuality::High,
    )
    .map_err(ClientError::GeneratedTexture)
}

/// Gives the renderer a texture made by code, compressed as
/// [`encoded_at_high_quality`] does.
fn upload_texture(
    renderer: &mut Renderer,
    image: Image,
    role: TextureRole,
) -> Result<MaterialMap, ClientError> {
    let texture = encoded_at_high_quality(image, role)?;
    Ok(MaterialMap {
        texture: Some(renderer.add_texture(&texture, role)?),
        second_uv: false,
    })
}

/// Gives the renderer the materials of what code generates: the prototype
/// grid, which every sample scene and the players wear, and the materials
/// of the district and of the fittings of the test ground.
pub(crate) fn upload_materials(renderer: &mut Renderer) -> Result<SceneMaterials, ClientError> {
    let grid = Material {
        base_colour_map: Some(upload_texture(
            renderer,
            prototype_grid_texture(),
            TextureRole::BaseColour,
        )?),
        ..Material::plain(PLAIN)
    };
    let missing = missing_material();
    let mut generated = Vec::with_capacity(GeneratedMaterial::SCENERY.len());
    for kind in GeneratedMaterial::SCENERY {
        let textures = kind.textures();
        let orm = upload_texture(renderer, textures.orm, TextureRole::Data)?;
        generated.push(Material {
            base_colour_map: Some(upload_texture(
                renderer,
                textures.base_colour,
                TextureRole::BaseColour,
            )?),
            normal_map: Some(upload_texture(
                renderer,
                textures.normal,
                TextureRole::Normal,
            )?),
            occlusion: 1.0,
            occlusion_map: Some(orm),
            // The map holds the roughness and the metal: these multiply it.
            roughness: 1.0,
            metal: 1.0,
            roughness_metal_map: Some(orm),
            tiling: Vec2::splat(kind.tiling()),
            ..Material::plain(PLAIN)
        });
    }
    Ok(SceneMaterials {
        grid,
        missing,
        white: Material::plain(PLAIN),
        generated,
        window_glass: window_glass(),
        street_lamp_glow: Material {
            roughness: LENS_ROUGHNESS,
            emissive_nits: street_lamp_glow_nits(),
            ..Material::plain(LENS_COLOUR)
        },
        lit_curtain: Material {
            emissive_nits: lit_curtain_nits(),
            ..Material::plain(CURTAIN_COLOUR)
        },
    })
}

/// The clean glass of the windows of the district: no dirt covers it, so
/// it lets through all it does not reflect, tinted, and is seen from both
/// sides.
fn window_glass() -> Material {
    Material {
        // How much dirt covers it: none.
        opacity: 0.0,
        roughness: WINDOW_GLASS_ROUGHNESS,
        two_sided: true,
        transmission: Transmission::Glass {
            tint: WINDOW_GLASS_TINT,
            opacity: WINDOW_GLASS_OPACITY,
            tinted_by_base_colour: false,
        },
        ..Material::plain(PLAIN)
    }
}

/// A scene loaded for drawing and for prediction. What draws it is in the
/// renderer.
pub(crate) struct LoadedScene {
    /// What draws it, before what its map places.
    pub(crate) instances: Vec<Generated>,
    /// What characters collide with in it.
    pub(crate) scenery: StaticCollisionWorld,
    /// The lights the scene generated by code brings, in the world.
    pub(crate) lights: Vec<PlacedLight>,
    /// The searchlight that runs along its rail, on the test ground.
    pub(crate) searchlight: Option<SpotRail>,
    /// The shutter of the bay of the pair of rooms, on the test ground.
    pub(crate) shutter: Option<DrawnShutter>,
    /// Its first start point, where the scene is seen from while there is
    /// no character to follow.
    pub(crate) first_start: Vec3,
}

/// The shutter of the test ground and what draws it where it stands closed.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DrawnShutter {
    /// Where it slides and when.
    pub(crate) shutter: Shutter,
    /// What draws it closed: moved along by [`Shutter::placed_at`].
    pub(crate) closed: Instance,
}

impl DrawnShutter {
    /// What draws it when it is `share` closed, from 0 open to 1 closed.
    pub(crate) fn instance_at(&self, share: f32) -> Instance {
        Instance {
            world_from_local: self.shutter.placed_at(share),
            ..self.closed.clone()
        }
    }
}

/// Gives the renderer the shutter of the test ground, whole as what moves
/// always is, in the look of the walls it slides along.
fn upload_shutter(
    renderer: &mut Renderer,
    materials: &SceneMaterials,
) -> Result<DrawnShutter, ClientError> {
    let shutter = TestGround::generate().shutter();
    let closed = scenery_instance(
        add_mesh(renderer, &shutter.mesh()?)?,
        materials.grid,
        appearance_of(BlockKind::Structure).tint,
        Mat4::IDENTITY,
    );
    Ok(DrawnShutter { shutter, closed })
}

/// Cuts a mesh into clusters and gives it to the renderer whole, without
/// lighter levels: the players, which move, are always drawn so, and so are
/// the fittings that ask for it.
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
    material: Material,
    tint: Vec3,
    world_from_local: Mat4,
) -> Instance {
    Instance {
        mesh,
        material: material.into(),
        tint,
        emissive: EMISSIVE_AS_MATERIAL,
        emissive_bounces: true,
        world_from_local,
        levels: LevelSettings::default(),
    }
}

/// Gives the renderer the shapes of the players, which wear the prototype
/// grid.
pub(crate) fn upload_players(
    renderer: &mut Renderer,
    materials: &SceneMaterials,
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
        material: materials.grid,
    })
}

/// Builds a sample scene and gives it to the renderer, in `materials`. Its meshes are generated by code, given their levels of detail
/// and cut into clusters here, when the scene loads; the models its map
/// places are imported once and come from the cache (see `content.rs`).
pub(crate) fn load(
    renderer: &mut Renderer,
    scene: SampleScene,
    materials: &SceneMaterials,
) -> Result<LoadedScene, ClientError> {
    let started = Instant::now();
    let (instances, scenery, start_points, lights) = match scene {
        SampleScene::TestGround => test_ground(renderer, materials)?,
        SampleScene::District => district(renderer, materials)?,
    };
    let (searchlight, shutter) = match scene {
        SampleScene::TestGround => (
            Some(TestGround::generate().spot_rail()),
            Some(upload_shutter(renderer, materials)?),
        ),
        SampleScene::District => (None, None),
    };
    tracing::info!(
        "the meshes of {scene} were built, given their levels of detail and cut into clusters \
         in {:.0} ms",
        started.elapsed().as_secs_f64() * MILLISECONDS_PER_SECOND
    );
    let drawn: Vec<Instance> = instances
        .iter()
        .map(|generated| generated.instance.clone())
        .collect();
    renderer.set_scene(&drawn)?;
    Ok(LoadedScene {
        instances,
        scenery,
        lights,
        searchlight,
        shutter,
        first_start: first_position(&start_points),
    })
}

/// What a scene is made of: what draws it, what characters collide with,
/// where they start, and the lights it brings.
type SceneParts = (
    Vec<Generated>,
    StaticCollisionWorld,
    Vec<StartPoint>,
    Vec<PlacedLight>,
);

/// The test ground: one mesh per kind of block, one per surface type for
/// the panels and plates, which name theirs, and one per fitting.
fn test_ground(
    renderer: &mut Renderer,
    materials: &SceneMaterials,
) -> Result<SceneParts, ClientError> {
    let ground = TestGround::generate();
    let mut instances = Vec::new();
    for kind in BlockKind::ALL {
        let appearance = appearance_of(kind);
        let (material, name) = if appearance.has_texture {
            (materials.grid, GRID_MATERIAL)
        } else {
            (materials.missing, MISSING_MATERIAL)
        };
        let mut add = |mesh: &Mesh, surface: Option<&'static str>| {
            let instance = scenery_instance(
                add_scenery_mesh(renderer, mesh)?,
                material,
                appearance.tint,
                Mat4::IDENTITY,
            );
            instances.push(Generated {
                instance,
                material: name,
                surface,
                glow: None,
            });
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
    for fitting in ground.fittings()? {
        let mesh = if fitting.whole {
            add_mesh(renderer, &fitting.mesh)?
        } else {
            add_scenery_mesh(renderer, &fitting.mesh)?
        };
        let instance = scenery_instance(
            mesh,
            materials.generated(fitting.material),
            PLAIN,
            Mat4::IDENTITY,
        );
        instances.push(Generated {
            instance,
            material: fitting.material.name(),
            surface: fitting.surface,
            glow: None,
        });
    }
    Ok((
        instances,
        StaticCollisionWorld::new(ground.solids())?,
        ground.start_points(),
        Vec::new(),
    ))
}

/// The district: one mesh per kind of block, then each repeated object as
/// an instance of the mesh of its model, then the curtains lit at night and
/// the panes of each building as one mesh each, which nothing collides with.
fn district(
    renderer: &mut Renderer,
    materials: &SceneMaterials,
) -> Result<SceneParts, ClientError> {
    let district = District::generate();
    let mut instances = Vec::new();
    let generated = |(kind, tint): (GeneratedMaterial, Vec3), mesh, world_from_local| Generated {
        instance: scenery_instance(mesh, materials.generated(kind), tint, world_from_local),
        material: kind.name(),
        surface: None,
        glow: None,
    };
    for kind in DistrictKind::ALL {
        let mesh = add_scenery_mesh(renderer, &district.mesh_of(kind)?)?;
        instances.push(generated(district_look(kind), mesh, Mat4::IDENTITY));
    }
    let mut models = Vec::new();
    for model in ObjectModel::ALL {
        let glow = match model.glow_mesh()? {
            Some(glow) => Some(add_scenery_mesh(renderer, &glow)?),
            None => None,
        };
        models.push((add_scenery_mesh(renderer, &model.mesh()?)?, glow));
    }
    let mut lights = Vec::new();
    for object in district.objects() {
        let Some((mesh, glow_mesh)) = models.get(object.model.index()) else {
            continue;
        };
        let world_from_local = object.world_from_local();
        instances.push(generated(model_look(object.model), *mesh, world_from_local));
        let placed: Vec<PlacedLight> = object
            .model
            .lights()
            .iter()
            .map(|light| light.placed(world_from_local))
            .collect();
        if let Some(glow_mesh) = glow_mesh {
            instances.push(Generated {
                instance: scenery_instance(
                    *glow_mesh,
                    materials.street_lamp_glow,
                    PLAIN,
                    world_from_local,
                ),
                material: STREET_LAMP_GLOW,
                surface: None,
                glow: Glow::of_material(STREET_LAMP_GLOW, &placed),
            });
        }
        lights.extend(placed);
    }
    for curtains in district.lit_curtain_meshes()? {
        let mesh = add_scenery_mesh(renderer, &curtains)?;
        instances.push(Generated {
            instance: scenery_instance(mesh, materials.lit_curtain, PLAIN, Mat4::IDENTITY),
            material: LIT_CURTAIN,
            surface: None,
            // Lit with the street lamps, but by no light of its own: it
            // lights what is around it through the probes.
            glow: Some(Glow::alone(STREET_LAMP_SWITCH)),
        });
    }
    for panes in district.glass_meshes()? {
        let mesh = add_scenery_mesh(renderer, &panes)?;
        instances.push(Generated {
            instance: scenery_instance(mesh, materials.window_glass, PLAIN, Mat4::IDENTITY),
            material: WINDOW_GLASS_MATERIAL,
            surface: None,
            glow: None,
        });
    }
    Ok((
        instances,
        StaticCollisionWorld::new(district.solids())?,
        district.start_points(),
        lights,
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
    fn every_glowing_part_of_a_district_model_follows_one_of_its_lights() {
        let mut glowing = 0;
        for model in ObjectModel::ALL {
            if model.glow_mesh().unwrap().is_none() {
                continue;
            }
            glowing += 1;
            let placed: Vec<PlacedLight> = model
                .lights()
                .iter()
                .map(|light| light.placed(Mat4::IDENTITY))
                .collect();
            assert!(
                Glow::of_material(STREET_LAMP_GLOW, &placed).is_some(),
                "{model:?}"
            );
        }
        assert!(glowing > 0);
    }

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
    fn kinds_of_blocks_of_the_district_are_told_apart_by_their_look() {
        for (index, kind) in DistrictKind::ALL.into_iter().enumerate() {
            for other in &DistrictKind::ALL[index + 1..] {
                assert_ne!(
                    district_look(kind),
                    district_look(*other),
                    "{kind:?} {other:?}"
                );
            }
        }
        // Objects stand out against the pavement they stand on.
        for model in ObjectModel::ALL {
            assert_ne!(
                model_look(model),
                district_look(DistrictKind::Pavement),
                "{model:?}"
            );
        }
    }
}
