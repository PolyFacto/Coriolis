//! Rounds that go through matter and bounce off it: what a server tells
//! its clients and the rules, and the list of surface types it follows
//! while it runs.

use std::fmt::Write as _;
use std::fs;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use coriolis_core::math::{Aabb, StartPoint, Vec3, ViewAngles};
use coriolis_core::solid::{Heading, Solid, SurfacedSolid, Wedge};
use coriolis_net::{
    CharacterId, ConnectionState, Hit, RaidEvent, ShotEnd, ShotOutcome, ShotPassage,
};
use coriolis_server::{
    BUILT_IN_SHOOTING, BUILT_IN_SURFACE_TYPES, HitEvent, RaidControl, Rules, Scene,
};
use coriolis_sim::character::MovementIntent;
use coriolis_sim::penetration::{impact_draw, round_seed};
use coriolis_sim::projectile::{Passage, PassageKind};
use coriolis_sim::surface::{Crossing, Ricochet, SurfaceId, SurfaceTypes};

use crate::common::{
    HAND_MADE_SCENE, NORTH, Player, RAID_SEED, Raid, facing, shipped_settings, shipped_surfaces,
};

/// Longest wait for a saved file to reach the clients, as for the other
/// sets of values.
const PATIENCE: Duration = Duration::from_secs(15);

/// Pause between two steps while waiting for the file to be noticed.
const POLL_INTERVAL: Duration = Duration::from_millis(5);

/// Height of the eye of a standing character, and of the middle of its
/// torso, in metres.
const EYE_HEIGHT: f32 = 1.7;
const TORSO_HEIGHT: f32 = 1.17;

/// How far north of the shooter the target stands, and the panel between
/// them.
const TARGET_DISTANCE: f32 = 20.0;
const PANEL_DISTANCE: f32 = 10.0;

/// Seconds given to a round to end.
const FLIGHT_SECONDS: f32 = 0.5;

/// Where the fire mode that fires for as long as the trigger is held is in
/// the list of the shipped weapon.
const AUTOMATIC: u8 = 2;

/// Rules that only remember the hits they were told.
struct Recorder(Arc<Mutex<Vec<HitEvent>>>);

impl Rules for Recorder {
    fn player_joined(&mut self, _player: CharacterId, _raid: &mut RaidControl<'_>) {}

    fn player_left(&mut self, _player: CharacterId, _raid: &mut RaidControl<'_>) {}

    fn drive_characters(&mut self, _raid: &mut RaidControl<'_>) {}

    fn judge(&mut self, hits: &[HitEvent], _raid: &mut RaidControl<'_>) {
        self.0.lock().unwrap().extend_from_slice(hits);
    }

    fn switch_lights(&mut self, _raid: &mut RaidControl<'_>) {}

    fn status(&self, _player: CharacterId) -> Vec<u8> {
        Vec::new()
    }
}

/// Flat ground with a shooter at the origin, a target north of it, and
/// `between` them.
fn range(between: SurfacedSolid) -> Scene {
    let ground = Aabb::from_corners(Vec3::new(-20.0, -10.0, -1.0), Vec3::new(20.0, 60.0, 0.0));
    let start = |y: f32| StartPoint {
        position: Vec3::new(0.0, y, 0.0),
        angles: ViewAngles::default(),
    };
    Scene::new(
        HAND_MADE_SCENE,
        [SurfacedSolid::from(Solid::Box(ground)), between],
        vec![start(0.0), start(TARGET_DISTANCE)],
        -5.0,
    )
    .unwrap()
}

/// A panel across the way of the round, of the surface type named
/// `surface` and `thickness` metres thick.
fn panel(surface: &'static str, thickness: f32) -> SurfacedSolid {
    SurfacedSolid {
        solid: Solid::Box(Aabb::from_corners(
            Vec3::new(-2.0, PANEL_DISTANCE, 0.0),
            Vec3::new(2.0, PANEL_DISTANCE + thickness, 3.0),
        )),
        surface: Some(surface),
    }
}

/// A shooter and a target on a range, and what the rules were told.
struct Range {
    raid: Raid,
    shooter: Player,
    target: Player,
    judged: Arc<Mutex<Vec<HitEvent>>>,
}

impl Range {
    fn new(test: &str, between: SurfacedSolid) -> Self {
        let judged = Arc::new(Mutex::new(Vec::new()));
        let mut raid = Raid::with_rules(
            test,
            shipped_settings(),
            range(between),
            Box::new(Recorder(Arc::clone(&judged))),
            BUILT_IN_SHOOTING,
        );
        let shooter = raid.join();
        let target = raid.join();
        Self {
            raid,
            shooter,
            target,
            judged,
        }
    }

    /// The intent of the shooter aiming at the torso of the target.
    fn aim() -> MovementIntent {
        let drop = TORSO_HEIGHT - EYE_HEIGHT;
        MovementIntent {
            view: ViewAngles::new(0.0, (drop / TARGET_DISTANCE).atan()),
            ..MovementIntent::default()
        }
    }

    fn step(&mut self, shooter: MovementIntent) {
        self.raid.step(&mut [
            (&mut self.shooter, shooter),
            (&mut self.target, facing(NORTH)),
        ]);
    }

    /// Fires one round at the target and waits for it to end. Returns what
    /// the shooter was told of it: what it went through, and its end.
    fn shoot(&mut self) -> (Vec<Passage>, ShotEnd) {
        let told = self.shooter.events.len();
        let aim = Self::aim();
        self.step(MovementIntent { fire: true, ..aim });
        let mut elapsed = 0.0;
        while elapsed < FLIGHT_SECONDS {
            self.step(aim);
            elapsed += crate::common::STEP.as_secs_f32();
        }
        let events = &self.shooter.events[told..];
        let passages = events
            .iter()
            .filter_map(|event| match event {
                RaidEvent::Passage(passed) => Some(passed.passage),
                _ => None,
            })
            .collect();
        let ends: Vec<ShotEnd> = events
            .iter()
            .filter_map(|event| match event {
                RaidEvent::ShotEnded(end) => Some(*end),
                _ => None,
            })
            .collect();
        assert_eq!(ends.len(), 1, "{events:?}");
        (passages, ends[0])
    }

    /// Steps the raid in real time until `done` holds; panics when it
    /// takes too long.
    fn step_until(&mut self, done: impl Fn(&Raid, &Player) -> bool) {
        let start = Instant::now();
        while !done(&self.raid, &self.shooter) {
            assert!(start.elapsed() < PATIENCE, "the file was not applied");
            thread::sleep(POLL_INTERVAL);
            self.step(facing(NORTH));
        }
    }

    /// Saves `text` as the file of surface types and waits for the
    /// shooter to hold the list it gives, as the revision `revision`.
    fn save_surfaces(&mut self, text: &str, revision: u32) {
        fs::write(&self.raid.surfaces_path, text).unwrap();
        self.step_until(|raid, shooter| {
            matches!(&shooter.surfaces, Some((told, list))
                if *told == revision && list == raid.server.surfaces())
        });
    }
}

fn hit_of(end: &ShotEnd) -> Hit {
    match end.outcome {
        ShotOutcome::Hit(hit) => hit,
        other => panic!("the round should have hit the target, not {other:?}"),
    }
}

fn id_of(surfaces: &SurfaceTypes, name: &str) -> SurfaceId {
    surfaces.id_of(name).unwrap()
}

/// The shipped list with one line changed.
fn surfaces_with(from: &str, to: &str) -> String {
    let changed = BUILT_IN_SURFACE_TYPES.replace(from, to);
    assert_ne!(changed, BUILT_IN_SURFACE_TYPES, "{from}");
    changed
}

#[test]
fn a_round_through_a_panel_is_told_to_every_client_and_to_the_rules() {
    let mut range = Range::new("matter_through", panel("wood", 0.05));
    let (passages, end) = range.shoot();

    // Five centimetres of wood at 15 m/s per centimetre.
    let wood = id_of(&shipped_surfaces(), "wood");
    assert_eq!(passages.len(), 1, "{passages:?}");
    let passage = passages[0];
    assert_eq!(passage.surface, wood);
    let PassageKind::Crossed { thickness } = passage.kind else {
        panic!("the round should have crossed, not {:?}", passage.kind);
    };
    assert!((thickness - 0.05).abs() < 1e-3, "{thickness}");
    assert!((passage.entry.y - PANEL_DISTANCE).abs() < 1e-3);
    assert!((passage.exit.y - PANEL_DISTANCE - 0.05).abs() < 1e-3);
    assert!(passage.speed_in > 880.0 && passage.speed_in < 900.0);
    let lost = passage.speed_in - passage.velocity_out.length();
    assert!((lost - 75.0).abs() < 1.5, "{lost}");

    // The hit says what the round went through before.
    let hit = hit_of(&end);
    assert_eq!(hit.target, CharacterId::from(range.target.id));
    assert_eq!((hit.crossings, hit.bounces), (1, 0));
    assert!((hit.speed_lost - lost).abs() < 1e-3);
    assert!(hit.speed < passage.velocity_out.length());
    // The engine reports and leaves damage alone.
    assert!((hit.damage - 35.0).abs() < 1e-3);

    // Every client is told the same, and the rules get the whole list.
    let passed = |player: &Player| -> Vec<ShotPassage> {
        player
            .events
            .iter()
            .filter_map(|event| match event {
                RaidEvent::Passage(passed) => Some(*passed),
                _ => None,
            })
            .collect()
    };
    assert_eq!(passed(&range.target), passed(&range.shooter));
    assert_eq!(
        passed(&range.shooter)[0].shooter,
        CharacterId::from(range.shooter.id)
    );
    assert_eq!(passed(&range.shooter)[0].shot, end.shot);
    let judged = range.judged.lock().unwrap();
    assert_eq!(judged.len(), 1);
    assert_eq!(judged[0].hit, hit);
    assert_eq!(judged[0].passages, passages);
}

#[test]
fn a_round_that_stays_in_a_panel_says_in_what_and_how_deep() {
    let mut range = Range::new("matter_stuck", panel("concrete", 0.20));
    let (passages, end) = range.shoot();
    assert!(passages.is_empty(), "{passages:?}");
    let ShotOutcome::Scenery { surface, depth } = end.outcome else {
        panic!(
            "the round should have stayed in the panel, not {:?}",
            end.outcome
        );
    };
    assert_eq!(surface, id_of(&shipped_surfaces(), "concrete"));
    // About 890 m/s down to the 100 m/s under which a round is spent, at
    // 60 m/s per centimetre.
    assert!(depth > 0.12 && depth < 0.14, "{depth}");
    // Its end is told where it went in, which is where a mark shows.
    assert!((end.point.y - PANEL_DISTANCE).abs() < 2e-3, "{end:?}");
    assert!(range.judged.lock().unwrap().is_empty());
}

#[test]
fn saving_the_surface_file_changes_the_fate_of_the_next_shot() {
    let mut range = Range::new("matter_saved", panel("wood", 0.05));
    assert_eq!(range.shooter.surfaces, Some((1, shipped_surfaces())));
    let (passages, end) = range.shoot();
    assert_eq!(passages.len(), 1);
    assert_eq!(hit_of(&end).crossings, 1);

    // Wood becomes as hard as steel: the server and its clients have the
    // new value, and the next round stays in the panel.
    let hard = surfaces_with("SpeedLossPerCm(15.0)", "SpeedLossPerCm(600.0)");
    range.save_surfaces(&hard, 2);
    let wood = id_of(range.raid.server.surfaces(), "wood");
    assert_eq!(
        range.raid.server.surfaces().get(wood).crossing,
        Crossing::SpeedLossPerCm(600.0)
    );
    let (passages, end) = range.shoot();
    assert!(passages.is_empty());
    assert!(matches!(end.outcome, ShotOutcome::Scenery { surface, .. } if surface == wood));

    // A file that cannot be used keeps the values everywhere.
    let sent = range.shooter.surface_packets;
    for bad in [
        "(default: oops".to_owned(),
        surfaces_with("chance: 0.8", "chance: 1.8"),
    ] {
        fs::write(&range.raid.surfaces_path, bad).unwrap();
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(600) {
            thread::sleep(POLL_INTERVAL);
            range.step(facing(NORTH));
        }
        assert!(range.raid.server.surfaces_status().last_error.is_some());
        assert_eq!(
            range.raid.server.surfaces().get(wood).crossing,
            Crossing::SpeedLossPerCm(600.0)
        );
        assert_eq!(range.shooter.surface_packets, sent);
    }

    // A value alone changes without anything else being sent again.
    let soft = surfaces_with("SpeedLossPerCm(15.0)", "SpeedLossPerCm(1.0)");
    range.save_surfaces(&soft, 3);
    let (passages, end) = range.shoot();
    assert_eq!(passages.len(), 1);
    assert!((hit_of(&end).speed_lost - 5.0).abs() < 0.5);
    assert_eq!(range.shooter.tuning_messages, 1);
}

#[test]
fn a_list_that_outgrows_one_packet_arrives_whole() {
    /// Most surface types a list holds besides the default one.
    const MOST_TYPES: usize = 255;
    let file_of = |count: usize| {
        let types = (0..count).fold(String::new(), |mut types, index| {
            write!(
                types,
                "(name: \"surface_type_number_{index}\", colour: (0.25, 0.5, 0.75), crossing: \
                 SpeedLossPerCm(12.5), ricochet: Below(angle_degrees: 12.5, chance: 0.25, \
                 speed_kept: 0.75)),"
            )
            .unwrap();
            types
        });
        format!("(default: (name: \"default\", colour: (0.5, 0.5, 0.5)), types: [{types}])")
    };
    let mut range = Range::new("matter_long_list", panel("wood", 0.05));
    let sent = range.shooter.surface_packets;
    assert_eq!(sent, 1);

    range.save_surfaces(&file_of(MOST_TYPES), 2);
    let (_, received) = range.shooter.surfaces.clone().unwrap();
    assert_eq!(received.types.len(), MOST_TYPES);
    let last = id_of(&received, "surface_type_number_254");
    assert_eq!(usize::from(last.place()), MOST_TYPES);
    assert_eq!(
        received.get(last).ricochet,
        Ricochet::Below {
            angle_degrees: 12.5,
            chance: 0.25,
            speed_kept: 0.75
        }
    );
    // It took many packets, and they stop once the client has the list.
    assert!(range.shooter.surface_packets > sent + 10);
    let sent = range.shooter.surface_packets;
    range.raid.run(
        &mut [
            (&mut range.shooter, facing(NORTH)),
            (&mut range.target, facing(NORTH)),
        ],
        1.0,
    );
    assert_eq!(range.shooter.surface_packets, sent);

    // One type more is one too many: the list is refused as a whole.
    fs::write(&range.raid.surfaces_path, file_of(MOST_TYPES + 1)).unwrap();
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(600) {
        thread::sleep(POLL_INTERVAL);
        range.step(facing(NORTH));
    }
    assert!(range.raid.server.surfaces_status().last_error.is_some());
    assert_eq!(range.raid.server.surfaces().types.len(), MOST_TYPES);
}

#[test]
fn a_type_added_while_running_is_resolved_again_and_disturbs_nobody() {
    // The panel names a type the list does not have yet: it has the
    // default one, which nothing goes through.
    let mut range = Range::new("matter_added", panel("rubber", 0.05));
    let (passages, end) = range.shoot();
    assert!(passages.is_empty());
    assert_eq!(
        end.outcome,
        ShotOutcome::Scenery {
            surface: SurfaceId::DEFAULT,
            depth: 0.0
        }
    );

    let before = [range.shooter.own().state, range.target.own().state];
    let with_rubber = surfaces_with(
        "types: [",
        "types: [\n        (name: \"rubber\", colour: (0.1, 0.1, 0.1), crossing: SpeedLossPerCm(5.0)),",
    );
    range.save_surfaces(&with_rubber, 2);
    // Every type after the new one moved by one place, and what is
    // collided against follows.
    let rubber = id_of(range.raid.server.surfaces(), "rubber");
    assert_eq!(rubber.place(), 1);
    let (passages, end) = range.shoot();
    assert_eq!(passages.len(), 1);
    assert_eq!(passages[0].surface, rubber);
    assert!((hit_of(&end).speed_lost - 25.0).abs() < 1.0);
    // Nobody fell or was thrown while the scene was built again: each
    // stands where it stood, to within what a character at rest settles
    // by.
    let after = [range.shooter.own().state, range.target.own().state];
    for (before, after) in before.iter().zip(&after) {
        assert!(
            before.position.distance(after.position) < 1e-4,
            "{before:?} then {after:?}"
        );
        assert_eq!(after.velocity, Vec3::ZERO);
        assert_eq!(after.locomotion, before.locomotion);
    }
}

#[test]
fn the_draw_of_a_ricochet_is_the_one_anybody_computes_from_the_seed_of_the_raid() {
    /// Slope of the plate, under the 20 degrees shipped for metal.
    const SLOPE_DEGREES: f32 = 15.0;
    /// Chance shipped for metal.
    const CHANCE: f32 = 0.8;
    // A thick metal plate that climbs away from the shooter, met by a
    // level shot at the angle of its slope.
    let run = 4.0;
    let plate = Aabb::from_corners(
        Vec3::new(-2.0, 5.0, 1.0),
        Vec3::new(2.0, 5.0 + run, 1.0 + run * SLOPE_DEGREES.to_radians().tan()),
    );
    let mut range = Range::new(
        "matter_draw",
        SurfacedSolid {
            solid: Solid::Wedge(Wedge::new(plate, Heading::North)),
            surface: Some("metal"),
        },
    );
    // A client is told the seed when it is admitted.
    assert!(matches!(
        range.shooter.connection.state(),
        ConnectionState::Connected { raid_seed, .. } if *raid_seed == RAID_SEED
    ));
    let metal = id_of(&shipped_surfaces(), "metal");

    let press = MovementIntent {
        cycle_fire_mode: true,
        ..facing(NORTH)
    };
    for _ in 0..AUTOMATIC {
        range.step(press);
        range.step(facing(NORTH));
    }
    let firing = MovementIntent {
        fire: true,
        ..facing(NORTH)
    };
    for _ in 0..4 * 60 {
        range.step(firing);
    }
    for _ in 0..60 {
        range.step(facing(NORTH));
    }

    let shooter = CharacterId::from(range.shooter.id);
    let mut bounced = Vec::new();
    let mut stopped = Vec::new();
    for event in &range.shooter.events {
        match event {
            RaidEvent::Passage(passed) => {
                let PassageKind::Bounced { angle } = passed.passage.kind else {
                    panic!("nothing goes through that much metal: {passed:?}");
                };
                assert_eq!(passed.passage.surface, metal);
                assert!((angle.to_degrees() - SLOPE_DEGREES).abs() < 1.0, "{angle}");
                // It left upwards, with the share of its speed metal keeps.
                let kept = passed.passage.velocity_out.length() / passed.passage.speed_in;
                assert!((kept - 0.7).abs() < 1e-3, "{kept}");
                assert!(passed.passage.velocity_out.z > 0.0);
                bounced.push(passed.shot);
            }
            RaidEvent::ShotEnded(ShotEnd {
                shot,
                outcome: ShotOutcome::Scenery { surface, .. },
                ..
            }) => {
                assert_eq!(*surface, metal);
                stopped.push(*shot);
            }
            _ => {}
        }
    }
    assert!(
        bounced.len() + stopped.len() >= 39,
        "{bounced:?} {stopped:?}"
    );
    assert!(!bounced.is_empty() && !stopped.is_empty());
    for shot in bounced.iter().chain(&stopped) {
        let draw = impact_draw(round_seed(RAID_SEED, u32::from(shooter.0), *shot), 0);
        assert_eq!(draw < CHANCE, bounced.contains(shot), "shot {shot}: {draw}");
    }
}
