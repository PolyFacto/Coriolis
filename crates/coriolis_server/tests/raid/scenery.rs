//! The models a map places: a server reads them from the cache of
//! imported content, refuses to start without them, tells its clients
//! what it collides against, and takes new ones between two steps.

use std::fs;
use std::path::PathBuf;

use coriolis_core::content::{
    COLLISION_KIND, CollisionMesh, CollisionSettings, ContentFolders, ContentPath, Dependency,
    DependencyReading, FileFingerprints, MaterialFiles, MaterialRun, ModelCollision,
    cache_file_bytes, scenery_fingerprint,
};
use coriolis_core::fingerprint::Fingerprint;
use coriolis_core::math::Vec3;
use coriolis_net::{MemoryNetwork, RaidEvent};
use coriolis_samples::{SampleScene, TestGround};
use coriolis_server::{Scenery, StartError, TargetMotion, imported_scenery, start_on_sample_scene};

use crate::common::{
    NORTH, Player, Raid, facing, shipped_settings, shipped_surfaces, test_ground, walking,
};

/// The model the maps of these tests place.
const WALL: &str = "props/wall";

/// Half the size of that model along each axis, in metres: a wall 6 m
/// wide, 1 m thick and 4 m high around its origin.
const WALL_HALF_SIZE: Vec3 = Vec3::new(3.0, 0.5, 2.0);

/// How far north of the first start point the wall is placed, in metres.
const WALL_DISTANCE: f32 = 3.0;

/// Fastest a character moves by itself, in metres per second, with room
/// to spare: anything faster was thrown.
const THROWN_SPEED: f32 = 15.0;

/// The triangles of a box, as corners numbered by their bits: X, Y, Z.
const BOX_TRIANGLES: [[u32; 3]; 12] = [
    [0, 2, 1],
    [1, 2, 3],
    [4, 5, 6],
    [5, 7, 6],
    [0, 1, 4],
    [1, 5, 4],
    [2, 6, 3],
    [3, 6, 7],
    [0, 4, 2],
    [2, 4, 6],
    [1, 3, 5],
    [3, 7, 5],
];

/// The wall as import would have left it: a volume for movement, and the
/// triangles of the same box for shots.
fn wall() -> ModelCollision {
    let corners: Vec<Vec3> = (0..8)
        .map(|corner| {
            let side = |bit: u32| if corner & bit == 0 { -1.0 } else { 1.0 };
            WALL_HALF_SIZE * Vec3::new(side(1), side(2), side(4))
        })
        .collect();
    let materials = vec![MaterialRun {
        material: "M_Wall".to_owned(),
        triangle_count: 12,
    }];
    let mesh = CollisionMesh::new(corners.clone(), BOX_TRIANGLES.to_vec(), materials).unwrap();
    ModelCollision::new(vec![corners], mesh, CollisionSettings::default()).unwrap()
}

/// The folders of a test, emptied.
fn folders_of(test: &str) -> ContentFolders {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("scenery")
        .join(test);
    if root.exists() {
        fs::remove_dir_all(&root).unwrap();
    }
    ContentFolders {
        content: root.join("content"),
        imported: root.join("imported"),
    }
}

fn write(path: PathBuf, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

/// Where the wall goes: across the way of whoever walks north from the
/// first start point of the test ground.
fn wall_position() -> Vec3 {
    let start = TestGround::generate().start_points()[0].position;
    start + Vec3::new(0.0, WALL_DISTANCE, WALL_HALF_SIZE.z)
}

/// Writes the map of the test ground: the wall, once.
fn write_map(folders: &ContentFolders) {
    let at = wall_position();
    let object = format!(
        "(model: \"{WALL}\", position: ({}, {}, {}))",
        at.x, at.y, at.z
    );
    let file = format!("maps/{}/wall.ron", SampleScene::TestGround.name());
    write(folders.content.join(file), object.as_bytes());
}

/// Writes the collision of the wall to the cache, as made from the files
/// in `dependencies`.
fn write_cache(folders: &ContentFolders, dependencies: &[Dependency]) {
    let bytes = cache_file_bytes(COLLISION_KIND, dependencies, &wall().to_bytes());
    let model = ContentPath::new(WALL).unwrap();
    write(folders.collision_file(&model), &bytes);
}

/// The source of the wall in the content, and what import would have
/// noted of it.
fn write_source(folders: &ContentFolders, bytes: &[u8]) -> Dependency {
    let file = ContentPath::new(&format!("{WALL}.glb")).unwrap();
    let path = file.under(&folders.content);
    write(path.clone(), bytes);
    Dependency {
        fingerprint: Some(FileFingerprints::default().of(&path).unwrap()),
        file,
        reading: DependencyReading::Whole,
    }
}

/// The fingerprint of a scenery, as a server tells it.
fn fingerprint_of(scenery: &Scenery) -> Fingerprint {
    scenery_fingerprint(&scenery.placed, &scenery.materials)
}

/// The fingerprint of a scene no model is placed in.
fn empty_scenery() -> Fingerprint {
    fingerprint_of(&Scenery::default())
}

/// What a server answers when asked to start on these folders.
fn refusal(folders: &ContentFolders) -> String {
    match imported_scenery(folders, SampleScene::TestGround.name()) {
        Err(StartError::Content(refusal)) => refusal.to_string(),
        other => panic!("the server should have refused: {other:?}"),
    }
}

/// The fingerprints of what the server said it collides against, in the
/// order it said so.
fn sceneries_told(player: &Player) -> Vec<Fingerprint> {
    player
        .events
        .iter()
        .filter_map(|event| match event {
            RaidEvent::Scenery(scenery) => Some(*scenery),
            _ => None,
        })
        .collect()
}

#[test]
fn a_server_refuses_to_start_when_a_placed_model_was_never_imported() {
    let folders = folders_of("never_imported");
    write_map(&folders);
    write_source(&folders, b"a model");
    let text = refusal(&folders);
    assert!(text.contains("props/wall: it was never imported"), "{text}");
    assert!(
        text.contains("Launch the client once, or run coriolis_import"),
        "{text}"
    );
}

#[test]
fn a_server_refuses_to_start_when_a_model_changed_since_it_was_imported() {
    let folders = folders_of("changed_since");
    write_map(&folders);
    let imported_from = write_source(&folders, b"a model");
    write_cache(&folders, std::slice::from_ref(&imported_from));
    assert!(imported_scenery(&folders, SampleScene::TestGround.name()).is_ok());

    // The artist exports again: the cache no longer is what the content
    // says.
    write_source(&folders, b"the model, exported again");
    let text = refusal(&folders);
    assert!(
        text.contains("props/wall: its source changed since it was imported"),
        "{text}"
    );

    // A cache file that cannot be read is no better.
    write_source(&folders, b"a model");
    write(
        folders.collision_file(&ContentPath::new(WALL).unwrap()),
        b"not a collision",
    );
    let text = refusal(&folders);
    assert!(text.contains("props/wall: "), "{text}");
}

#[test]
fn a_server_refuses_to_start_on_a_map_file_it_cannot_read() {
    let folders = folders_of("bad_map");
    write_map(&folders);
    write_cache(&folders, &[]);
    let file = format!("maps/{}/broken.ron", SampleScene::TestGround.name());
    write(folders.content.join(&file), b"(model: ");
    let text = refusal(&folders);
    assert!(text.contains(&file), "{text}");
}

#[test]
fn a_server_without_the_sources_trusts_the_cache_and_collides_against_it() {
    let folders = folders_of("delivery");
    // A delivery: the map and the cache, and no source of the model.
    write_map(&folders);
    write_cache(
        &folders,
        &[Dependency {
            file: ContentPath::new(&format!("{WALL}.glb")).unwrap(),
            fingerprint: Some(Fingerprint::of(b"what it was imported from")),
            reading: DependencyReading::Whole,
        }],
    );
    let scenery = imported_scenery(&folders, SampleScene::TestGround.name()).unwrap();
    assert_eq!(scenery.placed.len(), 1);
    // Nobody wrote a file for its material: it has the default type.
    assert_eq!(
        scenery.materials.materials,
        [("M_Wall".to_owned(), Ok(None))]
    );

    // A server with no map at all starts too: an empty scenery.
    let bare = folders_of("no_map");
    assert_eq!(
        imported_scenery(&bare, SampleScene::TestGround.name()).unwrap(),
        Scenery::default()
    );

    let walked = |test: &str, scenery: &Scenery| {
        let mut scene = test_ground();
        scene
            .place(&scenery.placed, &scenery.materials, &shipped_surfaces())
            .unwrap();
        assert_eq!(scene.scenery(), fingerprint_of(scenery));
        let mut raid = Raid::with(test, shipped_settings(), scene);
        let mut player = raid.join();
        let start = player.own().state.position;
        raid.run(&mut [(&mut player, walking(NORTH))], 3.0);
        // Every client is told what the server collides against.
        assert_eq!(sceneries_told(&player), [fingerprint_of(scenery)]);
        player.own().state.position.y - start.y
    };
    let free = walked("delivery_free", &Scenery::default());
    let blocked = walked("delivery_blocked", &scenery);
    assert!(free > 2.0 * WALL_DISTANCE, "{free}");
    assert!(blocked < WALL_DISTANCE - WALL_HALF_SIZE.y, "{blocked}");
    assert_ne!(fingerprint_of(&scenery), empty_scenery());

    // The program starts the same way.
    let network = MemoryNetwork::new();
    let server = start_on_sample_scene(
        Box::new(network.endpoint()),
        shipped_settings(),
        &scenery,
        &TargetMotion::Moving,
    )
    .unwrap();
    assert_eq!(server.scenery(), fingerprint_of(&scenery));
}

#[test]
fn models_placed_between_two_steps_are_told_and_throw_nobody() {
    let folders = folders_of("between_steps");
    write_map(&folders);
    write_cache(&folders, &[]);
    let scenery = imported_scenery(&folders, SampleScene::TestGround.name()).unwrap();

    let mut raid = Raid::new("between_steps");
    let mut player = raid.join();
    let start = player.own().state.position;
    // The player walks to where the wall is about to be.
    while player.own().state.position.y < start.y + WALL_DISTANCE {
        raid.step(&mut [(&mut player, walking(NORTH))]);
    }
    raid.run(&mut [(&mut player, facing(NORTH))], 0.5);
    assert_eq!(sceneries_told(&player), [empty_scenery()]);

    // The wall appears around the character.
    raid.server
        .place_models(&scenery.placed, &scenery.materials)
        .unwrap();
    let mut states = Vec::new();
    for yaw in [NORTH, 90.0, 180.0, -90.0] {
        for intent in [facing(yaw), walking(yaw)] {
            for _ in 0..60 {
                raid.step(&mut [(&mut player, intent)]);
                states.push(player.own().state);
            }
        }
    }
    for state in &states {
        assert!(state.position.z > start.z - 0.05, "{}", state.position);
        assert!(
            state.position.z < start.z + 2.0 * WALL_HALF_SIZE.z + 0.5,
            "{}",
            state.position
        );
        assert!(state.velocity.length() < THROWN_SPEED, "{}", state.velocity);
    }
    assert_eq!(
        sceneries_told(&player),
        [empty_scenery(), fingerprint_of(&scenery)]
    );

    // And taken away again: the server says so, and the way is free.
    raid.server
        .place_models(&[], &MaterialFiles::default())
        .unwrap();
    raid.run(&mut [(&mut player, walking(NORTH))], 3.0);
    assert_eq!(sceneries_told(&player).len(), 3);
    assert!(
        player.own().state.position.y > start.y + WALL_DISTANCE + 2.0 * WALL_HALF_SIZE.y,
        "{}",
        player.own().state.position
    );
}
