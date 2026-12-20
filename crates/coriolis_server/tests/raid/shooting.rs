//! Shooting: what a server fires, where it ends, who it tells, and what
//! the rules of the test ground make of it.

use coriolis_core::data::parse_record;
use coriolis_core::math::{Aabb, StartPoint, Vec3, ViewAngles};
use coriolis_core::solid::Solid;
use coriolis_net::{CharacterId, Hit, MAX_PLAYERS, RaidEvent, ShotEnd, ShotEvent, ShotOutcome};
use coriolis_samples::{TargetPace, TargetTrack, TestGround};
use coriolis_server::{BUILT_IN_SHOOTING, Scene, TestGroundNotice, TestGroundStatus};
use coriolis_sim::character::MovementIntent;
use coriolis_sim::hit_zones::HitZone;
use coriolis_sim::surface::SurfaceId;

use crate::common::{
    HAND_MADE_SCENE, NORTH, Player, Raid, STEP, WEST, facing, lone_platform, shipped_settings,
    test_ground, test_ground_rules, walking,
};

/// Where the fire mode that fires for as long as the trigger is held is in
/// the list of the shipped weapon.
const AUTOMATIC: u8 = 2;

/// Rounds the shipped weapon fires in a second.
const ROUNDS_PER_SECOND: usize = 10;

/// Seconds after which a round that met nothing is removed, as shipped.
const MAX_FLIGHT_SECONDS: usize = 5;

/// Damage of the shipped munition to the torso, the head and the legs.
const TORSO_DAMAGE: f32 = 35.0;
const HEAD_DAMAGE: f32 = 140.0;
const LEGS_DAMAGE: f32 = 21.0;

/// Pitches, in radians, at which a standing character hits the head, the
/// torso and the legs of another one who stands 1 m away.
const HEAD_PITCH: f32 = 0.0;
const TORSO_PITCH: f32 = -0.3;
const LEGS_PITCH: f32 = -0.9;

/// Where the backstop of the firing lane is, along Y.
const BACKSTOP_Y: f32 = 325.2;

/// An intent that looks in a direction, up or down by `pitch` radians.
fn aiming(yaw_degrees: f32, pitch: f32) -> MovementIntent {
    MovementIntent {
        view: ViewAngles::new(yaw_degrees.to_radians(), pitch),
        ..MovementIntent::default()
    }
}

/// The same intent with the trigger held.
fn firing(intent: MovementIntent) -> MovementIntent {
    MovementIntent {
        fire: true,
        ..intent
    }
}

/// The events of a player that every client is told alike: not what only a
/// shooter learns of its own rounds, nor the clock told on arrival.
fn public_events(player: &Player) -> Vec<RaidEvent> {
    player
        .events
        .iter()
        // The clock a client is told on arrival is referred to the step it
        // arrived at, so clients that arrived apart hear it differently.
        .filter(|event| {
            !matches!(
                event,
                RaidEvent::Compensation(_) | RaidEvent::JudgedTarget(_) | RaidEvent::Clock(_)
            )
        })
        .cloned()
        .collect()
}

fn shots(player: &Player) -> Vec<ShotEvent> {
    player
        .events
        .iter()
        .filter_map(|event| match event {
            RaidEvent::Shot(shot) => Some(*shot),
            _ => None,
        })
        .collect()
}

fn ends(player: &Player) -> Vec<ShotEnd> {
    player
        .events
        .iter()
        .filter_map(|event| match event {
            RaidEvent::ShotEnded(end) => Some(*end),
            _ => None,
        })
        .collect()
}

fn hits(player: &Player) -> Vec<Hit> {
    ends(player)
        .into_iter()
        .filter_map(|end| match end.outcome {
            ShotOutcome::Hit(hit) => Some(hit),
            _ => None,
        })
        .collect()
}

fn notices(player: &Player) -> Vec<TestGroundNotice> {
    player
        .events
        .iter()
        .filter_map(|event| match event {
            RaidEvent::Notice(notice) => Some(TestGroundNotice::decode(notice).unwrap()),
            _ => None,
        })
        .collect()
}

/// The life the test ground tells a player it has left.
fn life(player: &Player) -> f32 {
    let status = &player.snapshot.as_ref().unwrap().status;
    TestGroundStatus::decode(status).unwrap().life
}

/// Presses the key that changes the fire mode until the weapon is on
/// automatic.
fn select_automatic(raid: &mut Raid, player: &mut Player) {
    let press = MovementIntent {
        cycle_fire_mode: true,
        ..facing(NORTH)
    };
    for _ in 0..AUTOMATIC {
        raid.step(&mut [(&mut *player, press)]);
        raid.step(&mut [(&mut *player, facing(NORTH))]);
    }
    raid.run(&mut [(&mut *player, facing(NORTH))], 0.1);
    assert_eq!(
        player.snapshot.as_ref().unwrap().weapon.fire_mode_index(),
        AUTOMATIC
    );
}

/// Pulls the trigger of `shooter` once with `aim`, then waits for the
/// round to end.
fn shoot_once(raid: &mut Raid, shooter: &mut Player, aim: MovementIntent, other: &mut Player) {
    raid.step(&mut [(&mut *shooter, firing(aim)), (&mut *other, facing(NORTH))]);
    raid.run(
        &mut [(&mut *shooter, aim), (&mut *other, facing(NORTH))],
        0.2,
    );
}

#[test]
fn a_shot_is_told_to_every_client_with_where_it_ends() {
    let mut raid = Raid::new("shot_told");
    let mut shooter = raid.join();
    let mut witness = raid.join();
    assert_eq!(
        shooter.shooting,
        Some((1, parse_record(BUILT_IN_SHOOTING).unwrap()))
    );
    // On single shots, holding the trigger fires once.
    raid.run(
        &mut [
            (&mut shooter, firing(facing(NORTH))),
            (&mut witness, facing(NORTH)),
        ],
        1.0,
    );
    let fired = shots(&shooter);
    assert_eq!(fired.len(), 1);
    let shot = fired[0];
    assert_eq!(
        (shot.shooter, shot.shot),
        (CharacterId::from(shooter.id), 1)
    );
    // From the muzzle: ahead of the eye, a little to its right and below.
    let eye = shooter.own().state.position + Vec3::new(0.0, 0.0, 1.7);
    assert!(
        shot.origin.distance(eye + Vec3::new(0.05, 0.4, -0.1)) < 1e-3,
        "{shot:?}"
    );
    assert!((shot.velocity.length() - 900.0).abs() < 0.1);
    // Through the door and the corridor, down the lane, into the backstop.
    let ended = ends(&shooter);
    assert_eq!(ended.len(), 1);
    assert_eq!((ended[0].shooter, ended[0].shot), (shot.shooter, 1));
    assert_eq!(
        ended[0].outcome,
        ShotOutcome::Scenery {
            surface: SurfaceId::DEFAULT,
            depth: 0.0
        }
    );
    assert!(
        (ended[0].point.y - BACKSTOP_Y).abs() < 0.01,
        "{:?}",
        ended[0]
    );
    assert!(
        ended[0].point.z > 0.5 && ended[0].point.z < 1.6,
        "{:?}",
        ended[0]
    );
    assert_eq!(public_events(&witness), public_events(&shooter));
    assert_eq!(raid.server.projectile_count(), 0);
}

#[test]
fn a_weapon_fires_at_its_own_rate_whatever_the_client_sends() {
    let mut raid = Raid::new("shot_rate");
    let mut honest = raid.join();
    let mut cheater = raid.join();
    select_automatic(&mut raid, &mut honest);
    select_automatic(&mut raid, &mut cheater);
    let seconds = 3;
    for _ in 0..seconds * 60 {
        // The cheater sends the keys of three steps during each step, and
        // says it displays a moment that makes no sense.
        cheater.display_behind(if honest.events.len().is_multiple_of(2) {
            1e6
        } else {
            0.0
        });
        for _ in 0..2 {
            cheater.send(firing(facing(NORTH)), raid.now);
        }
        raid.step(&mut [
            (&mut honest, firing(facing(NORTH))),
            (&mut cheater, firing(facing(NORTH))),
        ]);
    }
    raid.run(
        &mut [(&mut honest, facing(NORTH)), (&mut cheater, facing(NORTH))],
        1.0,
    );
    let count = |shooter: &Player| {
        shots(&honest)
            .iter()
            .filter(|shot| shot.shooter == CharacterId::from(shooter.id))
            .count()
    };
    let expected = seconds * ROUNDS_PER_SECOND;
    assert!(
        (expected..=expected + 1).contains(&count(&honest)),
        "{}",
        count(&honest)
    );
    // The trigger of the cheater stays held a little longer, for the keys
    // that waited; the rate is the same.
    let longest = expected + shipped_settings().intent_queue_length / 6 + 1;
    assert!(
        (expected..=longest).contains(&count(&cheater)),
        "{}",
        count(&cheater)
    );
    let numbers: Vec<u32> = shots(&honest)
        .iter()
        .filter(|shot| shot.shooter == CharacterId::from(cheater.id))
        .map(|shot| shot.shot)
        .collect();
    assert!(numbers.windows(2).all(|pair| pair[1] == pair[0] + 1));
    // Two rounds of the same weapon never leave closer than its rate allows.
    let moments: Vec<f64> = shots(&honest)
        .iter()
        .filter(|shot| shot.shooter == CharacterId::from(cheater.id))
        .map(|shot| f64::from(shot.step) + f64::from(shot.moment))
        .collect();
    for pair in moments.windows(2) {
        assert!(pair[1] - pair[0] > 5.99, "{pair:?}");
    }
}

#[test]
fn a_weapon_key_press_survives_a_lost_packet_and_counts_once() {
    let mut raid = Raid::new("shot_press");
    let mut player = raid.join();
    let weapon = |player: &Player| player.snapshot.as_ref().unwrap().weapon;
    // The shipped weapon starts on single shots, zeroed at 100 m: the
    // second of its four distances.
    assert_eq!(
        (
            weapon(&player).fire_mode_index(),
            weapon(&player).zeroing_index()
        ),
        (0, 1)
    );
    for (press, expected) in [
        (
            MovementIntent {
                zeroing_up: true,
                ..facing(NORTH)
            },
            (0, 2),
        ),
        (
            MovementIntent {
                cycle_fire_mode: true,
                ..facing(NORTH)
            },
            (1, 2),
        ),
        (
            MovementIntent {
                zeroing_down: true,
                ..facing(NORTH)
            },
            (1, 1),
        ),
    ] {
        // The packet that holds the press never arrives; the next repeats it.
        let _lost = player.next_message(press);
        raid.advance(&mut [(&mut player, facing(NORTH))]);
        raid.run(&mut [(&mut player, facing(NORTH))], 0.5);
        assert_eq!(
            (
                weapon(&player).fire_mode_index(),
                weapon(&player).zeroing_index()
            ),
            expected
        );
    }
    // The zeroing keys stop at the ends of the list.
    let up = MovementIntent {
        zeroing_up: true,
        ..facing(NORTH)
    };
    for _ in 0..6 {
        raid.step(&mut [(&mut player, up)]);
    }
    raid.run(&mut [(&mut player, facing(NORTH))], 0.1);
    assert_eq!(weapon(&player).zeroing_index(), 3);
}

#[test]
fn events_arrive_exactly_once_whatever_packets_are_lost() {
    let mut raid = Raid::new("shot_loss");
    let mut lossy = raid.join();
    let mut witness = raid.join();
    select_automatic(&mut raid, &mut lossy);
    for step in 0..8 * 60 {
        let fires = step < 3 * 60;
        let is_bad = step < 6 * 60;
        let intent = if fires {
            firing(facing(NORTH))
        } else {
            facing(NORTH)
        };
        // Two packets out of three from the client are lost, and three out
        // of four from the server.
        if is_bad && step % 3 != 0 {
            let _lost = lossy.next_message(intent);
        } else {
            lossy.send(intent, raid.now);
        }
        witness.send(facing(NORTH), raid.now);
        raid.now += STEP;
        raid.server.step(raid.now);
        witness.receive(raid.now);
        if is_bad && step % 4 != 0 {
            lossy.lose_received(raid.now);
        } else {
            lossy.receive(raid.now);
        }
    }
    let fired = shots(&witness);
    assert!(fired.len() > 2 * ROUNDS_PER_SECOND, "{}", fired.len());
    assert_eq!(ends(&witness).len(), fired.len());
    assert_eq!(public_events(&lossy), public_events(&witness));
    // Nothing is sent any more once everything was reported.
    let (lossy_packets, witness_packets) = (lossy.event_messages, witness.event_messages);
    raid.run(
        &mut [(&mut lossy, facing(NORTH)), (&mut witness, facing(NORTH))],
        1.0,
    );
    assert_eq!(
        (lossy.event_messages, witness.event_messages),
        (lossy_packets, witness_packets)
    );
}

#[test]
fn rounds_in_flight_stay_bounded_and_every_one_ends() {
    /// Looking up, so that rounds fly until they are removed.
    const UP: f32 = 0.8;
    let mut raid = Raid::with("shot_bounded", shipped_settings(), lone_platform());
    let mut player = raid.join();
    select_automatic(&mut raid, &mut player);
    let mut most = 0;
    for _ in 0..8 * 60 {
        raid.step(&mut [(&mut player, firing(aiming(NORTH, UP)))]);
        let in_flight = raid.server.projectile_count();
        assert_eq!(
            usize::from(player.snapshot.as_ref().unwrap().projectiles),
            in_flight
        );
        most = most.max(in_flight);
    }
    let expected = ROUNDS_PER_SECOND * MAX_FLIGHT_SECONDS;
    assert!((expected - 1..=expected + 1).contains(&most), "{most}");
    raid.run(&mut [(&mut player, aiming(NORTH, UP))], 6.0);
    assert_eq!(raid.server.projectile_count(), 0);
    let fired = shots(&player);
    let ended = ends(&player);
    assert!(fired.len() >= 8 * ROUNDS_PER_SECOND);
    assert_eq!(ended.len(), fired.len());
    assert!(ended.iter().all(|end| end.outcome == ShotOutcome::Expired));
}

#[test]
fn a_hit_says_who_where_from_how_far_and_how_hard() {
    let mut raid = Raid::new("shot_hit");
    let mut shooter = raid.join();
    let mut target = raid.join();
    // The second start point is 1 m west of the first.
    for (pitch, zone, damage) in [
        (HEAD_PITCH, HitZone::Head, HEAD_DAMAGE),
        (TORSO_PITCH, HitZone::Torso, TORSO_DAMAGE),
        (LEGS_PITCH, HitZone::Legs, LEGS_DAMAGE),
    ] {
        let before = hits(&shooter).len();
        shoot_once(&mut raid, &mut shooter, aiming(WEST, pitch), &mut target);
        let all = hits(&shooter);
        assert_eq!(all.len(), before + 1, "{zone}");
        let hit = all[before];
        assert_eq!(hit.target, CharacterId::from(target.id));
        assert_eq!(hit.zone, zone);
        assert!((hit.damage - damage).abs() < 1e-3, "{hit:?}");
        assert!(hit.distance > 0.1 && hit.distance < 1.5, "{hit:?}");
        assert!(hit.flight_time < 0.01 && hit.speed > 890.0, "{hit:?}");
    }
    // Nobody is ever hit by their own round, and without rules a hit
    // changes nothing.
    assert!(
        hits(&shooter)
            .iter()
            .all(|hit| hit.target != CharacterId::from(shooter.id))
    );
    assert_eq!(public_events(&target), public_events(&shooter));
    assert_eq!(target.snapshot.as_ref().unwrap().placement.count, 0);
    assert!(shooter.snapshot.as_ref().unwrap().status.is_empty());
}

#[test]
fn on_the_test_ground_hits_take_life_and_running_out_sends_back_to_a_start_point() {
    /// Looking down enough to hit the torso from 1 m to 3 m away.
    const PITCH: f32 = -0.2;
    let rules = test_ground_rules("rules_life", Vec::new());
    let mut raid = Raid::with_rules(
        "rules_life",
        shipped_settings(),
        test_ground(),
        rules,
        BUILT_IN_SHOOTING,
    );
    let mut shooter = raid.join();
    let mut target = raid.join();
    let start = target.own().state.position;
    assert!((life(&shooter) - 100.0).abs() < 1e-3 && (life(&target) - 100.0).abs() < 1e-3);
    // The target walks away from its start point, west of the shooter.
    raid.run(
        &mut [(&mut shooter, facing(WEST)), (&mut target, walking(WEST))],
        0.5,
    );
    raid.run(
        &mut [(&mut shooter, facing(WEST)), (&mut target, facing(WEST))],
        0.5,
    );
    assert!(target.own().state.position.distance(start) > 1.0);

    for expected in [65.0, 30.0] {
        shoot_once(&mut raid, &mut shooter, aiming(WEST, PITCH), &mut target);
        assert!((life(&target) - expected).abs() < 1e-3, "{}", life(&target));
        assert!((life(&shooter) - 100.0).abs() < 1e-3);
    }
    assert!(notices(&shooter).is_empty());
    assert_eq!(target.snapshot.as_ref().unwrap().placement.count, 0);

    shoot_once(&mut raid, &mut shooter, aiming(WEST, PITCH), &mut target);
    let notice = TestGroundNotice::Kill {
        killer: CharacterId::from(shooter.id),
        victim: CharacterId::from(target.id),
    };
    assert_eq!(notices(&shooter), [notice]);
    assert_eq!(notices(&target), [notice]);
    assert!((life(&target) - 100.0).abs() < 1e-3);
    assert_eq!(target.snapshot.as_ref().unwrap().placement.count, 1);
    assert!(target.own().state.position.distance(start) < 0.01);
    assert_eq!(hits(&shooter).len(), 3);
}

#[test]
fn a_target_that_runs_out_of_life_starts_again_and_everyone_is_told() {
    /// Looking down a little, to hit the torso of a target 33 m away.
    const PITCH: f32 = -0.01;
    let track = TargetTrack {
        from: Vec3::new(0.0, 30.0, 0.0),
        to: Vec3::new(0.0, 30.0, 0.0),
        pace: TargetPace::Still,
    };
    let rules = test_ground_rules("rules_target", vec![track]);
    let mut raid = Raid::with_rules(
        "rules_target",
        shipped_settings(),
        test_ground(),
        rules,
        BUILT_IN_SHOOTING,
    );
    let mut shooter = raid.join();
    let mut witness = raid.join();
    let target = CharacterId(u8::try_from(MAX_PLAYERS).unwrap());
    assert_eq!(shooter.others.1.len(), 1);
    assert_eq!(shooter.others.1[0].character, target);
    assert!(shooter.others.1[0].state.position.distance(track.from) < 0.05);

    for _ in 0..3 {
        shoot_once(&mut raid, &mut shooter, aiming(NORTH, PITCH), &mut witness);
    }
    let all = hits(&witness);
    assert_eq!(all.len(), 3);
    for hit in all {
        assert_eq!((hit.target, hit.zone), (target, HitZone::Torso));
        assert!((hit.damage - TORSO_DAMAGE).abs() < 1e-3);
        assert!((hit.distance - 32.8).abs() < 0.3, "{hit:?}");
    }
    assert_eq!(
        notices(&witness),
        [TestGroundNotice::Kill {
            killer: CharacterId::from(shooter.id),
            victim: target,
        }]
    );
    // A fourth hit finds it with its whole life again.
    shoot_once(&mut raid, &mut shooter, aiming(NORTH, PITCH), &mut witness);
    assert_eq!(notices(&witness).len(), 1);
    let position = raid.server.character_of(target).unwrap().position;
    assert!(position.distance(track.from) < 0.05, "{position}");
    assert!((life(&shooter) - 100.0).abs() < 1e-3);
}

#[test]
fn the_targets_of_the_lane_walk_to_and_fro_and_take_no_seat() {
    /// How far past the end of its track a target may go while it turns.
    const TURNING_ROOM: f32 = 1.5;
    let tracks = TestGround::generate().target_tracks();
    let rules = test_ground_rules("rules_lane", tracks.clone());
    let mut raid = Raid::with_rules(
        "rules_lane",
        shipped_settings(),
        test_ground(),
        rules,
        BUILT_IN_SHOOTING,
    );
    // A full server: the targets are there on top of its sixteen players.
    let mut players: Vec<Player> = (0..MAX_PLAYERS).map(|_| raid.join()).collect();
    {
        let mut stepping: Vec<(&mut Player, MovementIntent)> = players
            .iter_mut()
            .map(|player| (player, facing(NORTH)))
            .collect();
        raid.step(&mut stepping);
    }
    assert_eq!(raid.server.player_count(), MAX_PLAYERS);
    let targets: Vec<CharacterId> = players[0]
        .others
        .1
        .iter()
        .map(|other| other.character)
        .collect();
    assert_eq!(targets.len(), 3);
    assert!(targets.iter().all(|target| target.player().is_none()));
    assert_eq!(players[0].seen().len(), MAX_PLAYERS);

    let mut reached = [[false; 2]; 3];
    let mut turns = [0_u32; 3];
    let mut heading_east = [true; 3];
    for _ in 0..14 * 60 {
        let mut stepping: Vec<(&mut Player, MovementIntent)> = players
            .iter_mut()
            .map(|player| (player, facing(NORTH)))
            .collect();
        raid.step(&mut stepping);
        for (index, (target, track)) in targets.iter().zip(&tracks).enumerate() {
            let state = raid.server.character_of(*target).unwrap();
            let (west, east) = (track.from.x.min(track.to.x), track.from.x.max(track.to.x));
            // Turning back takes a sprinter a metre or so.
            assert!(
                state.position.x > west - TURNING_ROOM && state.position.x < east + TURNING_ROOM,
                "{target} at {}",
                state.position
            );
            assert!((state.position.y - track.from.y).abs() < 0.05);
            reached[index][0] |= (state.position.x - track.from.x).abs() < 0.5;
            reached[index][1] |= (state.position.x - track.to.x).abs() < 0.5;
            let goes_east = state.velocity.x > 0.5;
            let goes_west = state.velocity.x < -0.5;
            if (goes_east && !heading_east[index]) || (goes_west && heading_east[index]) {
                heading_east[index] = goes_east;
                turns[index] += 1;
            }
        }
    }
    // The first one stands still; the two others went to the far end of
    // their track and back more than once, the sprinter more often.
    assert_eq!(turns[0], 0);
    assert_eq!(reached, [[true; 2]; 3]);
    assert!(turns[1] >= 3, "{turns:?}");
    assert!(turns[2] > turns[1], "{turns:?}");
    // What clients are told matches.
    let told = &players[MAX_PLAYERS - 1].others.1;
    for target in &targets {
        let seen = told
            .iter()
            .find(|other| other.character == *target)
            .unwrap();
        assert_eq!(seen.state, *raid.server.character_of(*target).unwrap());
    }
}

#[test]
fn a_target_that_something_blocks_turns_around() {
    // A strip of ground with a wall across it, 8 m along the track of a
    // target that would walk 13 m.
    let ground = Aabb::from_corners(Vec3::new(-10.0, -3.0, -1.0), Vec3::new(10.0, 3.0, 0.0));
    let wall = Aabb::from_corners(Vec3::new(3.0, -3.0, 0.0), Vec3::new(3.4, 3.0, 2.0));
    let start = StartPoint {
        position: Vec3::new(-8.0, 2.0, 0.0),
        angles: ViewAngles::default(),
    };
    let scene = Scene::new(
        HAND_MADE_SCENE,
        [Solid::Box(ground), Solid::Box(wall)],
        vec![start],
        -5.0,
    )
    .unwrap();
    let track = TargetTrack {
        from: Vec3::new(-5.0, 0.0, 0.0),
        to: Vec3::new(8.0, 0.0, 0.0),
        pace: TargetPace::Walking,
    };
    let rules = test_ground_rules("rules_blocked", vec![track]);
    let mut raid = Raid::with_rules(
        "rules_blocked",
        shipped_settings(),
        scene,
        rules,
        BUILT_IN_SHOOTING,
    );
    let target = CharacterId(u8::try_from(MAX_PLAYERS).unwrap());
    let mut farthest: f32 = -5.0;
    let mut came_back_at = None;
    let mut left_again = false;
    for step in 0..12 * 60 {
        raid.advance(&mut []);
        let x = raid.server.character_of(target).unwrap().position.x;
        farthest = farthest.max(x);
        if came_back_at.is_none() && farthest > 2.0 && x < -4.5 {
            came_back_at = Some(step);
        }
        left_again |= came_back_at.is_some() && x > 0.0;
    }
    // It reached the wall, never passed it, went back to where it starts
    // and set off again.
    assert!(farthest > 2.5 && farthest < 3.0, "{farthest}");
    assert!(came_back_at.is_some());
    assert!(left_again);
}
