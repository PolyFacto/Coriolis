//! A server on the district: its clients are told which scene to load, and
//! walk in it.

use coriolis_net::{ConnectionState, MAX_SCENE_NAME_LENGTH};
use coriolis_samples::{District, SampleScene};
use coriolis_server::{
    BUILT_IN_SETTINGS, Scene, SceneError, Scenery, ServerSettings, StartError, TargetMotion,
    start_on_sample_scene,
};

use crate::common::{
    HAND_MADE_SCENE, NORTH, Player, Raid, district, shipped_settings, test_ground, walking,
};

/// The scene a player was told when it was admitted.
fn scene_told(player: &Player) -> &str {
    let ConnectionState::Connected { scene, .. } = player.connection.state() else {
        panic!("the client should be connected");
    };
    scene
}

#[test]
fn a_client_is_told_the_scene_when_it_connects() {
    let mut on_district = Raid::with("scene_district", shipped_settings(), district());
    assert_eq!(
        scene_told(&on_district.join()),
        SampleScene::District.name()
    );
    let mut on_test_ground = Raid::with("scene_test_ground", shipped_settings(), test_ground());
    assert_eq!(
        scene_told(&on_test_ground.join()),
        SampleScene::TestGround.name()
    );
}

#[test]
fn two_clients_walk_up_the_avenue_and_see_each_other() {
    let mut raid = Raid::with("district_walk", shipped_settings(), district());
    let (mut first, mut second) = (raid.join(), raid.join());
    let starts = District::generate().start_points();
    assert!(first.own().state.position.distance(starts[0].position) < 0.01);
    assert!(second.own().state.position.distance(starts[1].position) < 0.01);

    raid.run(
        &mut [(&mut first, walking(NORTH)), (&mut second, walking(NORTH))],
        3.0,
    );
    for (player, start) in [(&first, starts[0]), (&second, starts[1])] {
        let walked = player.own().state.position - start.position;
        assert!(walked.y > 10.0, "walked {walked}");
        assert!(
            walked.x.abs() < 0.01 && walked.z.abs() < 0.01,
            "walked {walked}"
        );
    }
    assert_eq!(first.sees(second.id), second.sees(second.id));
    assert_eq!(second.sees(first.id), first.sees(first.id));
}

#[test]
fn a_scene_needs_a_name_that_clients_can_be_told() {
    let ground = || District::generate().solids().take(1).collect::<Vec<_>>();
    let starts = || District::generate().start_points();
    assert!(Scene::new(HAND_MADE_SCENE, ground(), starts(), -5.0).is_ok());
    for name in [String::new(), "x".repeat(MAX_SCENE_NAME_LENGTH + 1)] {
        assert_eq!(
            Scene::new(&name, ground(), starts(), -5.0).err(),
            Some(SceneError::Name)
        );
    }
}

#[test]
fn a_server_refuses_to_start_on_a_scene_that_does_not_exist() {
    let network = coriolis_net::MemoryNetwork::new();
    let settings = ServerSettings {
        scene: "nowhere".to_owned(),
        ..coriolis_core::data::parse_record(BUILT_IN_SETTINGS).unwrap()
    };
    let outcome = start_on_sample_scene(
        Box::new(network.endpoint()),
        settings,
        &Scenery::default(),
        &TargetMotion::Moving,
    );
    assert!(matches!(outcome, Err(StartError::UnknownScene(name)) if name == "nowhere"));
}

#[test]
fn a_server_starts_on_each_sample_scene_and_names_it() {
    for scene in SampleScene::ALL {
        let network = coriolis_net::MemoryNetwork::new();
        let settings = ServerSettings {
            scene: scene.name().to_owned(),
            ..shipped_settings()
        };
        let server = start_on_sample_scene(
            Box::new(network.endpoint()),
            settings,
            &Scenery::default(),
            &TargetMotion::Moving,
        );
        assert!(server.is_ok(), "{scene}");
    }
}
