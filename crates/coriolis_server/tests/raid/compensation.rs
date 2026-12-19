//! Lag compensation: a shot is judged against the characters where its
//! shooter says it saw them, as far as the server believes it.

use coriolis_core::math::{Aabb, StartPoint, Vec3, ViewAngles};
use coriolis_core::solid::Solid;
use coriolis_net::{
    CharacterId, Compensation, Hit, JudgedTarget, RaidEvent, ServerMoment, ShotOutcome,
};
use coriolis_server::{Scene, ServerSettings};
use coriolis_sim::character::MovementIntent;
use coriolis_sim::hit_zones::HitZone;

use crate::common::{EAST, HAND_MADE_SCENE, NORTH, Player, Raid, STEP, facing, shipped_settings};

/// Number of steps the target runs before the shot.
const RUN_UP_STEPS: usize = 90;

/// Number of steps back a shooter with a ping of about 100 ms displays the
/// others: 167 ms. A sprinting target covers more than a metre meanwhile.
const DISPLAY_STEPS: usize = 10;

/// Height of the eye of a standing character, and of the middle of its
/// torso, in metres.
const EYE_HEIGHT: f32 = 1.7;
const TORSO_HEIGHT: f32 = 1.17;

/// Seconds given to a round to end.
const FLIGHT_SECONDS: f32 = 0.5;

/// A wide stretch of flat ground: the shooter starts at the origin and the
/// target at `target_start`.
fn open_ground(target_start: StartPoint) -> Scene {
    let ground = Aabb::from_corners(Vec3::new(-60.0, -10.0, -1.0), Vec3::new(60.0, 130.0, 0.0));
    let shooter_start = StartPoint {
        position: Vec3::ZERO,
        angles: ViewAngles::default(),
    };
    Scene::new(
        HAND_MADE_SCENE,
        [Solid::Box(ground)],
        vec![shooter_start, target_start],
        -5.0,
    )
    .unwrap()
}

/// The intent of a standing shooter at `from` that aims at the torso of a
/// character standing at `target`, trigger released.
fn aiming_at(from: Vec3, target: Vec3) -> MovementIntent {
    let way = target + Vec3::new(0.0, 0.0, TORSO_HEIGHT) - (from + Vec3::new(0.0, 0.0, EYE_HEIGHT));
    MovementIntent {
        view: ViewAngles::new((-way.x).atan2(way.y), (way.z / way.length()).asin()),
        ..MovementIntent::default()
    }
}

/// A shooter who stands still and a target, with where the target was
/// after each step.
struct Duel {
    raid: Raid,
    shooter: Player,
    target: Player,
    track: Vec<Vec3>,
}

impl Duel {
    /// A duel whose target starts 20 m north and 15 m west of the shooter,
    /// facing east.
    fn new(test: &str, settings: ServerSettings) -> Self {
        let start = StartPoint {
            position: Vec3::new(-15.0, 20.0, 0.0),
            angles: ViewAngles::new(EAST.to_radians(), 0.0),
        };
        Self::at(test, settings, start)
    }

    fn at(test: &str, settings: ServerSettings, target_start: StartPoint) -> Self {
        let mut raid = Raid::with(test, settings, open_ground(target_start));
        let shooter = raid.join();
        let target = raid.join();
        Self {
            raid,
            shooter,
            target,
            track: Vec::new(),
        }
    }

    /// Runs one step and notes where the target is after it.
    fn step(&mut self, shooter: MovementIntent, target: MovementIntent) {
        self.raid
            .step(&mut [(&mut self.shooter, shooter), (&mut self.target, target)]);
        let position = self.raid.server.character(self.target.id).unwrap().position;
        self.track.push(position);
    }

    /// Lets the target sprint east across the shooter's front.
    fn run_up(&mut self) {
        let sprinting = MovementIntent {
            forward: 1.0,
            sprint: true,
            ..facing(EAST)
        };
        for _ in 0..RUN_UP_STEPS {
            self.step(facing(NORTH), sprinting);
        }
        let speed = self.track[RUN_UP_STEPS - 1].distance(self.track[RUN_UP_STEPS - 2]);
        assert!(speed / STEP.as_secs_f32() > 6.0, "the target sprints");
    }

    /// Where the target was `steps_back` steps before the step in which the
    /// round reaches it: the round is fired at the next step and gets there
    /// during the one after.
    fn seen(&self, steps_back: usize) -> Vec3 {
        self.track[self.track.len() + 1 - steps_back]
    }

    /// Where the target is after the latest step.
    fn newest(&self) -> Vec3 {
        self.track[self.track.len() - 1]
    }

    /// Fires one round at the torso of a character standing at `aim`, while
    /// the target does `target`, and waits for the round to end.
    fn shoot_at(&mut self, aim: Vec3, target: MovementIntent) {
        let aim = aiming_at(self.shooter.own().state.position, aim);
        let firing = MovementIntent { fire: true, ..aim };
        self.step(firing, target);
        let mut elapsed = 0.0;
        while elapsed < FLIGHT_SECONDS {
            self.step(aim, target);
            elapsed += STEP.as_secs_f32();
        }
    }

    /// The same while the target keeps sprinting east.
    fn shoot_at_runner(&mut self, aim: Vec3) {
        let sprinting = MovementIntent {
            forward: 1.0,
            sprint: true,
            ..facing(EAST)
        };
        self.shoot_at(aim, sprinting);
    }

    /// The hits of the shooter's rounds.
    fn hits(&self) -> Vec<Hit> {
        self.shooter
            .events
            .iter()
            .filter_map(|event| match event {
                RaidEvent::ShotEnded(end) => match end.outcome {
                    ShotOutcome::Hit(hit) => Some(hit),
                    ShotOutcome::Scenery { .. } | ShotOutcome::Expired => None,
                },
                _ => None,
            })
            .collect()
    }

    /// What the shooter was told of how its rounds were judged.
    fn compensations(&self) -> Vec<Compensation> {
        told_compensations(&self.shooter)
    }
}

fn told_compensations(player: &Player) -> Vec<Compensation> {
    player
        .events
        .iter()
        .filter_map(|event| match event {
            RaidEvent::Compensation(compensation) => Some(*compensation),
            _ => None,
        })
        .collect()
}

fn judged_targets(player: &Player) -> Vec<JudgedTarget> {
    player
        .events
        .iter()
        .filter_map(|event| match event {
            RaidEvent::JudgedTarget(judged) => Some(*judged),
            _ => None,
        })
        .collect()
}

/// Seconds a number of steps lasts.
fn seconds(steps: usize) -> f32 {
    STEP.as_secs_f32() * f32::from(u8::try_from(steps).unwrap())
}

/// Says that the shooter displays the others `steps` steps before the
/// step its next intent is applied in.
fn display(shooter: &mut Player, steps: usize) {
    shooter.display_behind(f32::from(u8::try_from(steps - 1).unwrap()));
}

#[test]
fn a_shot_aimed_at_where_a_sprinting_target_was_displayed_hits_it() {
    let mut duel = Duel::new("compensation_hit", shipped_settings());
    duel.run_up();
    display(&mut duel.shooter, DISPLAY_STEPS);
    let seen = duel.seen(DISPLAY_STEPS);
    let now = duel.newest();
    assert!(seen.distance(now) > 0.75, "the target moved on meanwhile");
    duel.shoot_at_runner(seen);

    let hits = duel.hits();
    assert_eq!(hits.len(), 1, "{:?}", duel.shooter.events);
    assert_eq!(hits[0].target, CharacterId::from(duel.target.id));
    assert_eq!(hits[0].zone, HitZone::Torso);
    // The shooter alone is told how far back its round was judged.
    let compensations = duel.compensations();
    assert_eq!(compensations.len(), 1);
    assert_eq!(compensations[0].shot, 1);
    assert!(
        (compensations[0].seconds - seconds(DISPLAY_STEPS)).abs() < 1e-3,
        "{compensations:?}"
    );
    assert!(!compensations[0].is_cut);
    assert!(told_compensations(&duel.target).is_empty());
    // And, on a server that allows development requests, where the target
    // was judged to be: where the shooter aimed.
    let judged = judged_targets(&duel.shooter);
    assert_eq!(judged.len(), 1);
    assert_eq!(
        (judged[0].shot, judged[0].target),
        (1, CharacterId::from(duel.target.id))
    );
    // Where the shooter saw it, to within what the target covers during
    // the step the round goes by in.
    let per_step = duel.track[RUN_UP_STEPS - 1].distance(duel.track[RUN_UP_STEPS - 2]);
    assert!(judged[0].bottom.distance(seen) <= per_step, "{judged:?}");
    assert!((judged[0].body_height - 1.8).abs() < 1e-3);
    assert!(judged_targets(&duel.target).is_empty());
}

#[test]
fn the_same_shot_from_a_client_that_displays_nothing_misses() {
    let mut duel = Duel::new("compensation_none", shipped_settings());
    duel.run_up();
    let seen = duel.seen(DISPLAY_STEPS);
    duel.shoot_at_runner(seen);
    assert!(duel.hits().is_empty());
    let compensations = duel.compensations();
    assert_eq!(compensations.len(), 1);
    assert!(compensations[0].seconds.abs() < f32::EPSILON && !compensations[0].is_cut);
}

#[test]
fn a_shot_aimed_at_where_the_target_is_now_hits_only_without_a_displayed_past() {
    // With no rewind, where the target is when the round arrives.
    let mut duel = Duel::new("compensation_present", shipped_settings());
    duel.run_up();
    let steps = duel.track.len();
    let per_step = duel.track[steps - 1] - duel.track[steps - 2];
    let ahead = duel.track[steps - 1] + per_step * 2.0;
    duel.shoot_at_runner(ahead);
    assert_eq!(duel.hits().len(), 1);

    // The same aim from a shooter who sees the target in the past passes
    // in front of what it sees.
    let mut duel = Duel::new("compensation_ahead", shipped_settings());
    duel.run_up();
    display(&mut duel.shooter, DISPLAY_STEPS);
    duel.shoot_at_runner(ahead);
    assert!(duel.hits().is_empty());
}

#[test]
fn the_server_goes_back_no_further_than_the_ceiling() {
    /// The ceiling of this server, 250 ms, in steps.
    const CEILING_STEPS: usize = 15;
    /// What the shooter displays: 500 ms in the past.
    const CLAIMED_STEPS: usize = 30;
    // A server that believes any display delay: only the ceiling bounds.
    let settings = || ServerSettings {
        max_rewind: seconds(CEILING_STEPS),
        max_display_delay: 1.0,
        ..shipped_settings()
    };

    let mut duel = Duel::new("compensation_ceiling_miss", settings());
    duel.run_up();
    display(&mut duel.shooter, CLAIMED_STEPS);
    let seen = duel.seen(CLAIMED_STEPS);
    duel.shoot_at_runner(seen);
    assert!(duel.hits().is_empty());
    let compensations = duel.compensations();
    assert!(
        (compensations[0].seconds - seconds(CEILING_STEPS)).abs() < 1e-3,
        "{compensations:?}"
    );
    assert!(compensations[0].is_cut);

    // The surplus is the shooter's to lead by: aiming where the target was
    // at the ceiling counts.
    let mut duel = Duel::new("compensation_ceiling_hit", settings());
    duel.run_up();
    display(&mut duel.shooter, CLAIMED_STEPS);
    let at_ceiling = duel.seen(CEILING_STEPS);
    duel.shoot_at_runner(at_ceiling);
    assert_eq!(duel.hits().len(), 1);
}

#[test]
fn a_displayed_moment_the_connection_does_not_explain_is_bounded() {
    /// What the shooter claims to display: 667 ms in the past, on a link
    /// with no latency.
    const CLAIMED_STEPS: usize = 40;
    // A ceiling so high that it does not bound anything here.
    let settings = ServerSettings {
        max_rewind: 1.0,
        ..shipped_settings()
    };
    let explained = settings.max_display_delay + settings.rewind_tolerance;
    let mut duel = Duel::new("compensation_unexplained", settings);
    duel.run_up();
    display(&mut duel.shooter, CLAIMED_STEPS);
    let seen = duel.seen(CLAIMED_STEPS);
    duel.shoot_at_runner(seen);
    assert!(duel.hits().is_empty());
    let compensations = duel.compensations();
    assert!(compensations[0].is_cut, "{compensations:?}");
    // The longest display delay and the tolerance, the intents that wait,
    // and a ping of a few milliseconds at most.
    assert!(
        compensations[0].seconds > explained && compensations[0].seconds < explained + seconds(4),
        "{compensations:?}"
    );
}

#[test]
fn a_displayed_moment_in_the_future_is_refused() {
    let mut duel = Duel::new("compensation_future", shipped_settings());
    duel.run_up();
    let newest = duel.shooter.snapshot.as_ref().unwrap().step;
    duel.shooter.displayed = Some(ServerMoment {
        step: newest + 5,
        part: 0.0,
    });
    let seen = duel.seen(DISPLAY_STEPS);
    duel.shoot_at_runner(seen);
    assert!(duel.hits().is_empty());
    let compensations = duel.compensations();
    assert!(compensations[0].seconds.abs() < f32::EPSILON && !compensations[0].is_cut);
}

#[test]
fn without_development_requests_the_shooter_is_not_told_where_the_target_was_judged() {
    let settings = ServerSettings {
        allow_development_requests: false,
        ..shipped_settings()
    };
    let mut duel = Duel::new("compensation_untold", settings);
    duel.run_up();
    display(&mut duel.shooter, DISPLAY_STEPS);
    let seen = duel.seen(DISPLAY_STEPS);
    duel.shoot_at_runner(seen);
    assert_eq!(duel.hits().len(), 1);
    assert_eq!(duel.compensations().len(), 1);
    assert!(judged_targets(&duel.shooter).is_empty());
}

/// A duel whose target starts 100 m north of the shooter, walks a few
/// metres east of its start point and stands there.
fn far_duel(test: &str) -> Duel {
    let start = StartPoint {
        position: Vec3::new(0.0, 100.0, 0.0),
        angles: ViewAngles::new(EAST.to_radians(), 0.0),
    };
    let mut duel = Duel::at(test, shipped_settings(), start);
    let walking = MovementIntent {
        forward: 1.0,
        ..facing(EAST)
    };
    for _ in 0..60 {
        duel.step(facing(NORTH), walking);
    }
    for _ in 0..60 {
        duel.step(facing(NORTH), facing(EAST));
    }
    let moved = duel.track[duel.track.len() - 1].distance(start.position);
    assert!(moved > 2.0, "the target left its start point: {moved}");
    duel
}

#[test]
fn a_target_placed_while_a_round_flies_is_not_hit_through_its_past() {
    // The round takes about seven steps to fly 100 m. The target stands
    // still: left alone, it is hit.
    let mut duel = far_duel("compensation_placed_control");
    display(&mut duel.shooter, DISPLAY_STEPS);
    let place = duel.newest();
    duel.shoot_at(place, facing(EAST));
    assert_eq!(duel.hits().len(), 1);

    // The same round while the target is put back at its start point just
    // after the shot: its past states are still where the round goes, and
    // must not count.
    let mut duel = far_duel("compensation_placed");
    display(&mut duel.shooter, DISPLAY_STEPS);
    let place = duel.newest();
    let aim = aiming_at(duel.shooter.own().state.position, place);
    duel.step(MovementIntent { fire: true, ..aim }, facing(EAST));
    duel.target.return_requests += 1;
    for _ in 0..30 {
        duel.step(aim, facing(EAST));
    }
    assert_eq!(duel.target.snapshot.as_ref().unwrap().placement.count, 1);
    assert!(duel.hits().is_empty(), "{:?}", duel.shooter.events);
    // Once it has lived on from its new place it can be hit there again.
    display(&mut duel.shooter, DISPLAY_STEPS);
    let place = duel.newest();
    duel.shoot_at(place, facing(EAST));
    assert_eq!(duel.hits().len(), 1);
}
