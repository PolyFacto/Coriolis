//! What is touched: the collisions import produces, walked on and shot at
//! with the real collision queries and the values shipped with the engine.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use coriolis_core::content::{
    ChannelResponse, ContentFolders, MaterialFiles, MaterialSettings, ModelCollision,
    MovementShape, PlacedCollision, PlacedObject,
};
use coriolis_core::data::load_record;
use coriolis_core::math::{Aabb, Mat4, Vec3, ViewAngles};
use coriolis_core::solid::Solid;
use coriolis_import::{ImportOutcome, ImportProblem, MapReader, SourceProblem, TexturePace};
use coriolis_physics::StaticCollisionWorld;
use coriolis_samples::TestGround;
use coriolis_sim::character::{CharacterState, Locomotion, MovementIntent, step_character};
use coriolis_sim::collision::CollisionWorld;
use coriolis_sim::projectile::{
    Impact, Passage, PassageKind, Projectile, ProjectileStep, Struck, Surroundings, step_projectile,
};
use coriolis_sim::surface::{MaterialSurface, MaterialSurfaces, SurfaceId, SurfaceTypes};
use coriolis_sim::{MovementTuning, ShootingTuning};

use crate::common::{
    GltfBuilder, Project, VOLUME_HIGH, VOLUME_LOW, box_volume, path, square, two_material_model,
};

/// Where the test models of the material gallery are, in the content.
const CALIBRATION_FOLDER: &str = "samples/calibration/";

/// Duration of one simulation step, in seconds.
const STEP: f32 = 1.0 / 60.0;

/// Slack on where a ray or a character ends up, in metres.
const TOLERANCE: f32 = 0.02;

/// Yaw that faces -X, in degrees.
const WEST: f32 = 90.0;

/// Yaw that faces +Y, in degrees.
const NORTH: f32 = 0.0;

/// How far above the floor a test places its model, in metres.
const LIFT: f32 = 0.5;

/// Fastest a character moves by itself, in metres per second, with room
/// to spare: anything faster was thrown.
const THROWN_SPEED: f32 = 15.0;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The content of the repository, imported into the cache of a test.
fn sample_folders(project: &Project) -> ContentFolders {
    project.copy_shipped_content();
    project.folders()
}

fn shipped_movement() -> MovementTuning {
    load_record(&repository().join("data/movement.ron")).unwrap()
}

fn shipped_types() -> SurfaceTypes {
    load_record(&repository().join("data/surface_types.ron")).unwrap()
}

fn shipped_shooting() -> ShootingTuning {
    load_record(&repository().join("data/shooting.ron")).unwrap()
}

/// Most steps a round of these tests is flown for: more than its life.
const MAX_FLIGHT_STEPS: usize = 600;

/// Flies a round that leaves `origin` at `velocity` through `world` with
/// the values shipped with the engine. Returns what it went through, and
/// where it stopped if it did.
fn fly(
    world: &dyn CollisionWorld,
    types: &SurfaceTypes,
    origin: Vec3,
    velocity: Vec3,
) -> (Vec<Passage>, Option<Impact>) {
    let tuning = shipped_shooting();
    let flight = tuning.flight(f32::NEG_INFINITY, types);
    let surroundings = Surroundings {
        world,
        bodies: &[],
        shooter: None,
    };
    let mut round = Projectile::fired(origin, velocity);
    let mut passages = Vec::new();
    for _ in 0..MAX_FLIGHT_STEPS {
        match step_projectile(&round, &flight, &surroundings, STEP, &mut passages) {
            ProjectileStep::Flying(next) => round = next,
            ProjectileStep::Stopped(impact) => return (passages, Some(impact)),
            ProjectileStep::Expired => break,
        }
    }
    (passages, None)
}

/// A floor whose top is at height 0.
fn floor() -> StaticCollisionWorld {
    let floor = Aabb::from_corners(Vec3::new(-50.0, -50.0, -1.0), Vec3::new(50.0, 50.0, 0.0));
    StaticCollisionWorld::new([Solid::Box(floor)]).unwrap()
}

/// Imports a model of a project and reads what it is collided against.
fn imported_collision(folders: &ContentFolders, source: &str) -> ModelCollision {
    let source = path(source);
    coriolis_import::Importer::new(folders.clone())
        .import(&source)
        .unwrap();
    folders
        .cached_collision(&source.without_extension())
        .unwrap()
        .collision
}

/// A model placed in the world.
fn placed(collision: ModelCollision, world_from_local: Mat4) -> PlacedCollision {
    PlacedCollision {
        model: path("placed"),
        world_from_local,
        collision: Arc::new(collision),
        identity: coriolis_core::fingerprint::Fingerprint::of(b"placed"),
        disappears: coriolis_core::content::Disappearance::Auto,
    }
}

fn at(x: f32, y: f32, z: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(x, y, z))
}

/// The floor with models placed on it, every material of the default
/// surface type.
fn floor_with(models: &[PlacedCollision]) -> StaticCollisionWorld {
    floor()
        .with_models(models, &|_| MaterialSurface::default())
        .unwrap()
}

fn walking(yaw_degrees: f32) -> MovementIntent {
    MovementIntent {
        forward: 1.0,
        view: ViewAngles::new(yaw_degrees.to_radians(), 0.0),
        ..MovementIntent::default()
    }
}

/// Steps a character for a duration and returns each state it went
/// through.
fn run(
    world: &dyn CollisionWorld,
    state: &mut CharacterState,
    intent: &MovementIntent,
    seconds: f32,
) -> Vec<CharacterState> {
    let tuning = shipped_movement();
    let mut states = Vec::new();
    let mut elapsed = 0.0;
    while elapsed < seconds {
        *state = step_character(state, intent, &tuning, world, &[], STEP).state;
        states.push(*state);
        elapsed += STEP;
    }
    states
}

/// Where a shot from `from` towards `to` first meets the scenery, and
/// what that surface is made of.
fn shot(world: &dyn CollisionWorld, from: Vec3, to: Vec3) -> Option<(Vec3, SurfaceId)> {
    let surroundings = Surroundings {
        world,
        bodies: &[],
        shooter: None,
    };
    surroundings.first_met(from, to).map(|(share, struck)| {
        let Struck::Scenery(surface) = struck else {
            panic!("there is nobody to hit");
        };
        (from.lerp(to, share), surface)
    })
}

/// A model whose only material is `material`: a square on the ground.
fn square_model(material: &str) -> GltfBuilder {
    let mut gltf = GltfBuilder::default();
    let material = gltf.material(material, [1.0; 3], None);
    let primitive = square(&mut gltf, Some(material));
    let mesh = gltf.mesh("Mesh", &[primitive]);
    gltf.node("Object", mesh, "");
    gltf
}

#[test]
fn objects_named_ucx_become_volumes_and_the_rest_becomes_triangles() {
    let project = Project::new("touch_volumes");
    project.write("crate.glb", &two_material_model().glb());
    project.write("sheet.glb", &square_model("wood").glb());

    let collision = imported_collision(&project.folders(), "crate.glb");
    // The volume: the eight corners of its box. It is not drawn, and is
    // not part of the triangles either.
    assert_eq!(collision.hulls().len(), 1);
    assert_eq!(collision.hulls()[0].len(), 8);
    let runs: Vec<(&str, u32)> = collision
        .mesh()
        .materials()
        .iter()
        .map(|run| (run.material.as_str(), run.triangle_count))
        .collect();
    assert_eq!(runs, [("wood", 2), ("metal", 1)]);
    assert_eq!(collision.mesh().triangles().len(), 3);
    assert!(matches!(
        collision.movement_shape(),
        MovementShape::Hulls(_)
    ));
    assert_eq!(project.import("crate.glb").triangle_count(), 3);

    // Without a volume, movement falls back on what is drawn.
    let sheet = imported_collision(&project.folders(), "sheet.glb");
    assert!(sheet.hulls().is_empty());
    assert!(matches!(
        sheet.movement_shape(),
        MovementShape::Triangles(_)
    ));
    assert!(sheet.shot_mesh().is_some());
}

#[test]
fn the_settings_file_of_a_model_sets_each_channel_and_is_followed() {
    let project = Project::new("touch_settings");
    let folders = project.folders();
    project.write("grass.glb", &two_material_model().glb());
    let mut importer = project.importer();
    let mut import = || importer.import(&path("grass.glb"));
    let settings = || {
        folders
            .cached_collision(&path("grass"))
            .unwrap()
            .collision
            .settings()
    };

    // No file: everything blocks.
    assert_eq!(import().unwrap().outcome, ImportOutcome::Imported);
    assert_eq!(settings().movement, ChannelResponse::Block);
    assert_eq!(settings().shots, ChannelResponse::Block);

    // The file appears: the model is imported again.
    project.write(
        "grass.ron",
        b"(collision: (movement: Ignore, shots: Ignore))",
    );
    assert_eq!(import().unwrap().outcome, ImportOutcome::Imported);
    assert_eq!(settings().movement, ChannelResponse::Ignore);
    assert_eq!(settings().shots, ChannelResponse::Ignore);
    assert_eq!(import().unwrap().outcome, ImportOutcome::UpToDate);

    // One channel only.
    project.write("grass.ron", b"(collision: (shots: Ignore))");
    assert_eq!(import().unwrap().outcome, ImportOutcome::Imported);
    assert_eq!(settings().movement, ChannelResponse::Block);
    assert_eq!(settings().shots, ChannelResponse::Ignore);

    // A badly written file is an error that names it, and the cache keeps
    // what it held.
    project.write("grass.ron", b"(collision: (shots: Sometimes))");
    let error = import().unwrap_err();
    assert!(
        matches!(&error.problem, ImportProblem::Settings { file, .. } if file == "grass.ron"),
        "{error}"
    );
    assert_eq!(settings().shots, ChannelResponse::Ignore);

    // The file goes away: back to the defaults.
    std::fs::remove_file(path("grass.ron").under(&folders.content)).unwrap();
    assert_eq!(import().unwrap().outcome, ImportOutcome::Imported);
    assert_eq!(settings().shots, ChannelResponse::Block);
}

#[test]
fn a_volume_that_is_not_convex_is_replaced_by_its_hull_and_says_so() {
    let project = Project::new("touch_convex");
    let mut gltf = square_model("wood");
    // Two boxes in an L: lying along X, and standing at its low end.
    let volume = [
        box_volume(&mut gltf, [0.0, 0.0, 0.0], [2.0, 1.0, 1.0]),
        box_volume(&mut gltf, [0.0, 0.0, 0.0], [1.0, 1.0, 2.0]),
    ];
    let mesh = gltf.mesh("Hull", &volume);
    gltf.node("UCX_Corner", mesh, "");
    project.write("corner.glb", &gltf.glb());
    let imported = project.importer().import(&path("corner.glb")).unwrap();
    assert_eq!(imported.warnings.len(), 1, "{:?}", imported.warnings);
    assert!(imported.warnings[0].contains("UCX_Corner"));
    assert!(imported.warnings[0].contains("not convex"));

    // The inner corner of the L is filled: a character is stopped there,
    // where nothing was modelled.
    let collision = imported_collision(&project.folders(), "corner.glb");
    let world = floor_with(&[placed(collision, at(0.0, 0.0, 0.0))]);
    let down = world
        .cast_movement_ray(Vec3::new(1.4, 0.5, 5.0), Vec3::NEG_Z, 10.0)
        .unwrap();
    assert!((5.0 - down.distance - 1.6).abs() < TOLERANCE, "{down:?}");

    // A volume that encloses nothing is refused, with its name.
    let mut flat = square_model("wood");
    let sheet = [square(&mut flat, None)];
    let mesh = flat.mesh("Hull", &sheet);
    flat.node("UCX_Sheet", mesh, "");
    project.write("flat.glb", &flat.glb());
    let error = project.importer().import(&path("flat.glb")).unwrap_err();
    assert_eq!(
        error.problem,
        ImportProblem::Source(SourceProblem::FlatVolume("UCX_Sheet".to_owned()))
    );
}

#[test]
fn shots_meet_what_is_drawn_and_movement_meets_the_volume() {
    let project = Project::new("touch_channels");
    project.write("crate.glb", &two_material_model().glb());
    let collision = imported_collision(&project.folders(), "crate.glb");
    let types = shipped_types();
    let named = |surface: &str| Ok(Some(MaterialSettings::of_surface(surface)));
    let surfaces = MaterialSurfaces::resolve(
        &MaterialFiles {
            materials: vec![
                ("wood".to_owned(), named("wood")),
                ("metal".to_owned(), named("metal")),
            ],
        },
        &types,
    );
    // The model: a wooden square on the ground, a metal triangle standing
    // on the plane Y = 0 between X = 0 and X = 1, and a box volume around
    // both, 1 m high. It is placed 1 m above the floor.
    let world = floor()
        .with_models(&[placed(collision, at(0.0, 0.0, 1.0))], &|material| {
            surfaces.of(material)
        })
        .unwrap();
    assert_eq!(
        (VOLUME_LOW, VOLUME_HIGH),
        ([-1.0, -1.0, 0.0], [1.0, 1.0, 1.0])
    );

    // Through the volume where nothing is drawn: a shot passes, a
    // character does not.
    let (from, to) = (Vec3::new(-0.5, -5.0, 1.5), Vec3::new(-0.5, 5.0, 1.5));
    assert_eq!(shot(&world, from, to), None);
    let stopped = world.cast_movement_ray(from, Vec3::Y, 10.0).unwrap();
    assert!((stopped.distance - 4.0).abs() < TOLERANCE, "{stopped:?}");

    // On the triangle: the shot stops on it and names its material's type.
    let (from, to) = (Vec3::new(0.25, -5.0, 1.25), Vec3::new(0.25, 5.0, 1.25));
    let (point, surface) = shot(&world, from, to).unwrap();
    assert!(
        point.abs_diff_eq(Vec3::new(0.25, 0.0, 1.25), TOLERANCE),
        "{point}"
    );
    assert_eq!(Some(surface), types.id_of("metal"));
    // From behind as well: a triangle stops a shot from both sides.
    let (point, _) = shot(&world, to, from).unwrap();
    assert!(
        point.abs_diff_eq(Vec3::new(0.25, 0.0, 1.25), TOLERANCE),
        "{point}"
    );

    // On the square, from above, and beside the model on the floor.
    let (point, surface) = shot(
        &world,
        Vec3::new(-0.5, -0.5, 5.0),
        Vec3::new(-0.5, -0.5, -5.0),
    )
    .unwrap();
    assert!((point.z - 1.0).abs() < TOLERANCE, "{point}");
    assert_eq!(Some(surface), types.id_of("wood"));
    let (point, surface) =
        shot(&world, Vec3::new(3.0, 3.0, 5.0), Vec3::new(3.0, 3.0, -5.0)).unwrap();
    assert!(point.z.abs() < TOLERANCE, "{point}");
    assert_eq!(surface, SurfaceId::DEFAULT);
}

#[test]
fn a_model_set_to_ignore_a_channel_is_not_there_for_it() {
    let project = Project::new("touch_ignore");
    project.write("ghost.glb", &two_material_model().glb());
    project.write(
        "ghost.ron",
        b"(collision: (movement: Ignore, shots: Ignore))",
    );
    project.write("fence.glb", &two_material_model().glb());
    project.write("fence.ron", b"(collision: (shots: Ignore))");
    let ghost = imported_collision(&project.folders(), "ghost.glb");
    let fence = imported_collision(&project.folders(), "fence.glb");
    let world = floor_with(&[
        placed(ghost, at(0.0, 3.0, 0.0)),
        placed(fence, at(10.0, 3.0, 0.0)),
    ]);

    // A character walks through the first and is stopped by the second.
    let mut through = CharacterState::standing_at(Vec3::new(0.0, 0.0, 0.0));
    run(&world, &mut through, &walking(NORTH), 2.0);
    assert!(through.position.y > 5.0, "{}", through.position);
    let mut stopped = CharacterState::standing_at(Vec3::new(10.0, 0.0, 0.0));
    run(&world, &mut stopped, &walking(NORTH), 2.0);
    assert!(stopped.position.y < 2.0, "{}", stopped.position);

    // Shots cross both, where each has its triangle.
    for x in [0.25, 10.25] {
        let (from, to) = (Vec3::new(x, -2.0, 0.25), Vec3::new(x, 8.0, 0.25));
        assert_eq!(shot(&world, from, to), None, "{x}");
    }
}

#[test]
fn a_placed_model_is_turned_and_scaled_for_both_collisions() {
    let project = Project::new("touch_placed");
    project.write("crate.glb", &two_material_model().glb());
    let collision = imported_collision(&project.folders(), "crate.glb");
    // Twice as long along its own X, turned an eighth of a turn and
    // lifted half a metre: its square and its volume reach 2 m from its
    // origin along one diagonal, and 1 m along the other.
    let object = PlacedObject {
        model: "crate".to_owned(),
        position: (10.0, 0.0, LIFT),
        rotation: (0.0, 0.0, 45.0),
        scale: (2.0, 1.0, 1.0),
        detail: None,
        lod_count: None,
        fade: None,
        disappears: None,
        lights: Vec::new(),
    };
    let world = floor_with(&[placed(collision, object.world_from_local())]);
    let heights = |along: Vec3| {
        let origin = Vec3::new(10.0, 0.0, 5.0) + along;
        let movement = world.cast_movement_ray(origin, Vec3::NEG_Z, 10.0).unwrap();
        let shot = world.cast_shot_ray(origin, Vec3::NEG_Z, 10.0).unwrap();
        (5.0 - movement.distance, 5.0 - shot.hit.distance)
    };
    let near = |(movement, shot): (f32, f32), expected: (f32, f32)| {
        (movement - expected.0).abs() < TOLERANCE && (shot - expected.1).abs() < TOLERANCE
    };
    let diagonal = Vec3::new(1.0, 1.0, 0.0).normalize();
    let other_diagonal = Vec3::new(1.0, -1.0, 0.0).normalize();
    // 1.6 m along the long diagonal: on the model. Movement meets the top
    // of the volume, 1 m above the square a shot meets.
    assert!(near(heights(diagonal * 1.6), (LIFT + 1.0, LIFT)));
    // As far along the other diagonal, or where the model would reach if
    // it were not turned: beside it, on the floor.
    assert!(near(heights(other_diagonal * 1.6), (0.0, 0.0)));
    assert!(near(heights(Vec3::X * 1.9), (0.0, 0.0)));
    // Closer on the other diagonal: on the model again.
    assert!(near(heights(other_diagonal * 0.8), (LIFT + 1.0, LIFT)));
}

/// What the map of the test ground places, read as the client reads it,
/// and what the content says of the materials it wears.
fn test_ground_map(project: &Project) -> (Vec<PlacedCollision>, MaterialFiles) {
    let folders = sample_folders(project);
    let update = MapReader::new(folders.clone(), "test_ground", TexturePace::FastThenHigh).read();
    // What the panel says of the content is only of how it is drawn: two
    // sample models export `M_Cube` in two colours, five test models of the
    // gallery have normal maps without tangents and one has glass with a
    // volume, as they are made to.
    let mut said: Vec<(&str, &str)> = update
        .problems
        .iter()
        .map(|problem| (problem.file.as_str(), problem.reason.as_str()))
        .collect();
    said.sort_unstable();
    let compare_alpha_coverage = "samples/calibration/CompareAlphaCoverage/CompareAlphaCoverage";
    let plant = "samples/calibration/DiffuseTransmissionPlant/DiffuseTransmissionPlant";
    let expected = [
        ("samples/SM_Cube", "M_Cube"),
        (compare_alpha_coverage, "fur floor"),
        (compare_alpha_coverage, "fur_blend"),
        (compare_alpha_coverage, "fur_mask"),
        (compare_alpha_coverage, "fur_opaque"),
        (plant, "base"),
        (plant, "leaves"),
        (plant, "wings"),
        (
            "samples/calibration/GlassBrokenWindow/GlassBrokenWindow",
            "tangents",
        ),
        ("samples/calibration/NormalTangentTest", "tangents"),
        (
            "samples/calibration/TransmissionOrderTest/TransmissionOrderTest",
            "volume",
        ),
    ];
    assert_eq!(said.len(), expected.len(), "{said:?}");
    for ((file, reason), (expected_file, word)) in said.iter().zip(expected) {
        assert_eq!(*file, expected_file);
        assert!(reason.contains(word), "{reason}");
    }
    // The three sample models, the two wall lamps of the room, the seven ice
    // axes of the LOD alley and its copy at a tenth of the size, and the
    // twelve models of the material gallery with its layered wall and its
    // window.
    assert_eq!(update.collisions.len(), 26);
    // The test models of the gallery are only there to be looked at: their
    // materials have no file, and they stand away from what is touched.
    let mut collisions = update.collisions;
    collisions.retain(|placed| !placed.model.as_str().starts_with(CALIBRATION_FOLDER));
    let files = MaterialFiles::of_placed(&folders.content, &collisions);
    (collisions, files)
}

/// The test ground with `placed` on it, their materials as `files` set
/// them.
fn test_ground_with(
    placed: &[PlacedCollision],
    files: &MaterialFiles,
    types: &SurfaceTypes,
) -> StaticCollisionWorld {
    let surfaces = MaterialSurfaces::resolve(files, types);
    // Every sample material has its file, and names a type of the list.
    assert!(surfaces.unset.is_empty(), "{:?}", surfaces.unset);
    assert!(surfaces.problems.is_empty(), "{:?}", surfaces.problems);
    StaticCollisionWorld::new(TestGround::generate().solids())
        .unwrap()
        .with_solid_surfaces(&|name| types.id_of(name).unwrap())
        .with_models(placed, &|material| surfaces.of(material))
        .unwrap()
}

/// The test ground with what its map places.
fn test_ground_with_its_map(project: &Project) -> (StaticCollisionWorld, SurfaceTypes) {
    let (placed, files) = test_ground_map(project);
    let types = shipped_types();
    (test_ground_with(&placed, &files, &types), types)
}

#[test]
fn the_sample_stairs_are_climbed_on_their_ramp_and_shot_on_their_steps() {
    let project = Project::new("touch_stairs");
    let (world, types) = test_ground_with_its_map(&project);
    // The stairs are placed at (25, 10, 0) and climb westwards, from the
    // ground at X = 28.7 to 3.9 m at X = 22.2.
    let mut climber = CharacterState::standing_at(Vec3::new(30.0, 10.0, 0.0));
    let mut states = Vec::new();
    while climber.position.x > 22.6 && states.len() < 600 {
        states.extend(run(&world, &mut climber, &walking(WEST), STEP));
    }
    assert!(climber.position.x <= 22.6, "{}", climber.position);
    assert!(climber.position.z > 3.5, "{}", climber.position);
    // On a ramp: never in the air, and never slowed to a crawl as steps
    // of 20 cm taken one by one would do.
    assert!(
        states
            .iter()
            .all(|state| state.locomotion == Locomotion::Grounded)
    );
    // 7.4 m at walking pace take under two seconds; three leave room.
    assert!(states.len() < 180, "{} steps", states.len());

    // A shot along the stairs at 1.08 m stops on the riser of a step, at
    // X = 26.97, and not on the ramp, which it would meet 15 cm earlier.
    let (from, to) = (Vec3::new(35.0, 10.0, 1.08), Vec3::new(15.0, 10.0, 1.08));
    let (point, surface) = shot(&world, from, to).unwrap();
    assert!((point.x - 26.97).abs() < TOLERANCE, "{point}");
    assert_eq!(Some(surface), types.id_of("concrete"));
    let ramp = world.cast_movement_ray(from, Vec3::NEG_X, 20.0).unwrap();
    assert!((35.0 - ramp.distance - 27.13).abs() < TOLERANCE, "{ramp:?}");
}

#[test]
fn the_sample_crate_is_stood_on_and_names_its_wood() {
    let project = Project::new("touch_crate");
    let (world, types) = test_ground_with_its_map(&project);
    // The crate is 2 m high and stands at (10, 10): dropped from just
    // above it, a character lands on its top.
    let mut state = CharacterState::standing_at(Vec3::new(10.0, 10.0, 2.4));
    run(&world, &mut state, &MovementIntent::default(), 1.0);
    assert_eq!(state.locomotion, Locomotion::Grounded);
    assert!(
        (state.position.z - 2.0).abs() < TOLERANCE,
        "{}",
        state.position
    );
    // And walking into it from the south stops a character.
    let mut walker = CharacterState::standing_at(Vec3::new(10.0, 6.0, 0.0));
    run(&world, &mut walker, &walking(NORTH), 2.0);
    assert!(walker.position.y < 9.0, "{}", walker.position);

    // The panels of the crate are set back 10 cm in their frame, which
    // its volume does not model: a shot goes that much farther than a
    // character does.
    let (from, to) = (Vec3::new(10.0, 5.0, 1.0), Vec3::new(10.0, 15.0, 1.0));
    let (point, surface) = shot(&world, from, to).unwrap();
    assert!((point.y - 9.1).abs() < TOLERANCE, "{point}");
    assert_eq!(Some(surface), types.id_of("wood"));
    let volume = world.cast_movement_ray(from, Vec3::Y, 10.0).unwrap();
    assert!(
        (5.0 + volume.distance - 9.0).abs() < TOLERANCE,
        "{volume:?}"
    );
}

#[test]
fn a_round_goes_through_both_planks_of_the_sample_crate_unless_its_wood_is_solid() {
    let project = Project::new("touch_crate_planks");
    let (placed, mut files) = test_ground_map(&project);
    let types = shipped_types();
    let wood = types.id_of("wood").unwrap();
    let (origin, velocity) = (Vec3::new(10.0, 5.0, 1.0), Vec3::Y * 900.0);

    // The material of the crate is a sheet 2 cm thick: the round goes
    // through the plank it meets at Y = 9.1, flies inside the crate and
    // goes through the plank at Y = 10.9, each for 2 cm of wood.
    let world = test_ground_with(&placed, &files, &types);
    let (passages, _) = fly(&world, &types, origin, velocity);
    let planks: Vec<&Passage> = passages
        .iter()
        .filter(|passage| passage.surface == wood)
        .collect();
    assert_eq!(planks.len(), 2, "{passages:?}");
    for (plank, y) in planks.iter().zip([9.1, 10.9]) {
        assert!((plank.entry.y - y).abs() < TOLERANCE, "{plank:?}");
        let PassageKind::Crossed { thickness } = plank.kind else {
            panic!("the round bounced: {plank:?}");
        };
        assert!((thickness - 0.02).abs() < 1e-4, "{plank:?}");
        // 15 m/s lost per centimetre of wood: 30 m/s for each plank.
        let lost = plank.speed_in - plank.velocity_out.length();
        assert!((lost - 30.0).abs() < 0.1, "{lost}");
    }

    // Without that line of its file the same shell is 1.8 m of solid
    // wood, which no round comes out of.
    for (material, read) in &mut files.materials {
        if material == "M_Cube" {
            let settings = read.as_mut().unwrap().as_mut().unwrap();
            assert!(settings.sheet_thickness_cm.take().is_some());
        }
    }
    let world = test_ground_with(&placed, &files, &types);
    let (passages, stopped) = fly(&world, &types, origin, velocity);
    assert!(passages.is_empty(), "{passages:?}");
    let stopped = stopped.unwrap();
    assert_eq!(stopped.struck, Struck::Scenery(wood));
    assert!((stopped.point.y - 9.1).abs() < TOLERANCE, "{stopped:?}");
    assert!(stopped.depth > 0.3 && stopped.depth < 1.0, "{stopped:?}");
}

#[test]
fn the_sample_without_a_volume_is_walked_on_its_triangles_and_names_two_types() {
    let project = Project::new("touch_two_materials");
    let (world, types) = test_ground_with_its_map(&project);
    // The object has no UCX_ volume: movement meets what is drawn. It
    // spans X 12.64 to 16.08 around Y = 10, and is 3 m high.
    let mut walker = CharacterState::standing_at(Vec3::new(14.5, 6.0, 0.0));
    let states = run(&world, &mut walker, &walking(NORTH), 2.0);
    assert!(walker.position.y < 9.2, "{}", walker.position);
    assert!(states.iter().all(|state| state.position.is_finite()));

    // Its two materials are two surface types, on one model.
    let hit = |x: f32, z: f32| {
        shot(&world, Vec3::new(x, 5.0, z), Vec3::new(x, 15.0, z)).map(|(_, surface)| surface)
    };
    let found: std::collections::HashSet<Option<SurfaceId>> = (0..40_u8)
        .flat_map(|column| (0..30_u8).map(move |row| (f32::from(column), f32::from(row))))
        .filter_map(|(column, row)| hit(12.7 + column * 0.085, 0.1 + row * 0.1))
        .map(Some)
        .collect();
    assert!(found.contains(&types.id_of("wood")), "{found:?}");
    assert!(found.contains(&types.id_of("metal")), "{found:?}");
    assert!(!found.contains(&Some(SurfaceId::DEFAULT)), "{found:?}");
}

#[test]
fn a_character_caught_in_geometry_that_appears_neither_falls_nor_is_thrown() {
    let project = Project::new("touch_appearing");
    let folders = sample_folders(&project);
    let cube = imported_collision(&folders, "samples/SM_Cube.glb");
    let ball = imported_collision(&folders, "samples/SM_2_Mat_Object.glb");
    let empty = floor();
    // The character stands still; then a crate with a volume, or an
    // object collided by its triangles, appears around it.
    for (name, appearing) in [
        ("volume", placed(cube, at(0.0, 0.0, 1.0))),
        ("triangles", placed(ball, at(1.6, 0.0, -0.2))),
    ] {
        let mut state = CharacterState::standing_at(Vec3::new(0.0, 0.0, 0.0));
        run(&empty, &mut state, &MovementIntent::default(), 0.5);
        let world = empty
            .with_models(std::slice::from_ref(&appearing), &|_| {
                MaterialSurface::default()
            })
            .unwrap();
        let mut states = run(&world, &mut state, &MovementIntent::default(), 1.0);
        for yaw in [NORTH, WEST, 180.0, -90.0] {
            states.extend(run(&world, &mut state, &walking(yaw), 1.0));
        }
        for state in &states {
            assert!(state.position.is_finite(), "{name}");
            assert!(state.position.z > -TOLERANCE, "{name}: {}", state.position);
            assert!(state.position.z < 4.0, "{name}: {}", state.position);
            assert!(
                state.velocity.length() < THROWN_SPEED,
                "{name}: {}",
                state.velocity
            );
        }
    }
}
