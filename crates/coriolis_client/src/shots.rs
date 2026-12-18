//! What the client shows of shooting: the rounds in flight, where rounds
//! ended, and what its own rounds hit.
//!
//! The server decides everything about a round and tells it as events. The
//! client only draws: from the event that says a round left, it flies a
//! round of its own along the same path, for the eye, until the event that
//! says where the real one ended.

use std::collections::VecDeque;
use std::mem;
use std::time::Instant;

use coriolis_core::math::Vec3;
use coriolis_net::{CharacterId, Hit, RaidEvent, ShotOutcome};
use coriolis_sim::ShootingTuning;
use coriolis_sim::collision::CollisionWorld;
use coriolis_sim::projectile::{Projectile, ProjectileStep, Surroundings, step_projectile};

use crate::settings::ShotDisplaySettings;

/// Most rounds shown in flight at once; beyond that the oldest are not
/// shown any more.
const MAX_TRACERS: usize = 1024;

/// Most marks of ended rounds shown at once; beyond that the oldest go.
const MAX_MARKS: usize = 512;

/// Most paths of ended rounds shown at once; beyond that the oldest go.
const MAX_TRAILS: usize = 48;

/// Distance, in metres, between two points kept of the path of a round.
const TRAIL_SPACING: f32 = 10.0;

/// Most points kept of the path of one round; a round that flies farther
/// keeps the start of its path.
const MAX_TRAIL_POINTS: usize = 128;

/// A round shown in flight.
#[derive(Debug, Clone, PartialEq)]
struct Tracer {
    shooter: CharacterId,
    shot: u32,
    projectile: Projectile,
    /// Where it has been, from where it left.
    path: Vec<Vec3>,
}

/// The whole path of a round that ended.
#[derive(Debug, Clone, PartialEq)]
struct Trail {
    points: Vec<Vec3>,
    ended_at: Instant,
}

/// Keeps the path of a round that ended at `end`, without what the round
/// shown flew beyond that point before the server said where it ended.
fn keep_trail(trails: &mut VecDeque<Trail>, mut points: Vec<Vec3>, end: Vec3, now: Instant) {
    let Some(&origin) = points.first() else {
        return;
    };
    let reach = origin.distance(end);
    points.retain(|point| origin.distance(*point) < reach);
    points.push(end);
    if trails.len() >= MAX_TRAILS {
        trails.pop_front();
    }
    trails.push_back(Trail {
        points,
        ended_at: now,
    });
}

/// The line that shows a round in flight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DrawnTracer {
    /// Where the round is.
    pub(crate) head: Vec3,
    /// Where the line ends behind it.
    pub(crate) tail: Vec3,
}

/// Where a round ended.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ImpactMark {
    /// Where.
    pub(crate) point: Vec3,
    /// Whether it ended on a character rather than on the scenery.
    pub(crate) is_hit: bool,
    made_at: Instant,
}

/// What the client shows of shooting.
#[derive(Debug, Default)]
pub(crate) struct Shots {
    tracers: VecDeque<Tracer>,
    trails: VecDeque<Trail>,
    marks: VecDeque<ImpactMark>,
    /// The latest hit of the client's own rounds, and when it was told.
    own_hit: Option<(Hit, Instant)>,
    /// The latest notice of the game, and when it was told.
    notice: Option<(Vec<u8>, Instant)>,
    /// When the rounds in flight were last advanced.
    advanced_at: Option<Instant>,
}

impl Shots {
    /// Takes an event of the server into account. `own` is the client's
    /// own character, and `shooting` the shooting values once received.
    pub(crate) fn take(
        &mut self,
        event: RaidEvent,
        own: Option<CharacterId>,
        shooting: Option<&ShootingTuning>,
        now: Instant,
    ) {
        match event {
            RaidEvent::Shot(shot) => {
                let leaves_tracer =
                    shooting.is_some_and(|shooting| shooting.weapon.leaves_tracer(shot.shot));
                if leaves_tracer {
                    if self.tracers.len() >= MAX_TRACERS {
                        self.tracers.pop_front();
                    }
                    self.tracers.push_back(Tracer {
                        shooter: shot.shooter,
                        shot: shot.shot,
                        projectile: Projectile::fired(shot.origin, shot.velocity),
                        path: vec![shot.origin],
                    });
                }
            }
            RaidEvent::ShotEnded(end) => {
                let shown = self
                    .tracers
                    .iter()
                    .position(|tracer| (tracer.shooter, tracer.shot) == (end.shooter, end.shot))
                    .and_then(|index| self.tracers.remove(index));
                if let Some(tracer) = shown {
                    keep_trail(&mut self.trails, tracer.path, end.point, now);
                }
                let hit = match end.outcome {
                    ShotOutcome::Expired => return,
                    ShotOutcome::Scenery => None,
                    ShotOutcome::Hit(hit) => Some(hit),
                };
                if self.marks.len() >= MAX_MARKS {
                    self.marks.pop_front();
                }
                self.marks.push_back(ImpactMark {
                    point: end.point,
                    is_hit: hit.is_some(),
                    made_at: now,
                });
                if let (Some(hit), true) = (hit, Some(end.shooter) == own) {
                    self.own_hit = Some((hit, now));
                }
            }
            RaidEvent::Notice(notice) => self.notice = Some((notice, now)),
        }
    }

    /// Flies the rounds shown up to `now`, and forgets the marks and the
    /// paths that stayed long enough. A round shown stops being so on the scenery; the
    /// server says where the real one ended.
    pub(crate) fn advance(
        &mut self,
        shooting: &ShootingTuning,
        scenery: &dyn CollisionWorld,
        settings: &ShotDisplaySettings,
        now: Instant,
    ) {
        let seconds = self.advanced_at.replace(now).map_or(0.0, |before| {
            now.saturating_duration_since(before).as_secs_f32()
        });
        let ballistics = shooting.ballistics();
        let limits = shooting.flight_limits(f32::NEG_INFINITY);
        let surroundings = Surroundings {
            world: scenery,
            bodies: &[],
            shooter: None,
        };
        let trails = &mut self.trails;
        self.tracers.retain_mut(|tracer| {
            let step = step_projectile(
                &tracer.projectile,
                ballistics,
                limits,
                &surroundings,
                seconds,
            );
            let end = match step {
                ProjectileStep::Flying(projectile) => {
                    tracer.projectile = projectile;
                    let is_far_enough = tracer
                        .path
                        .last()
                        .is_some_and(|last| last.distance(projectile.position) >= TRAIL_SPACING);
                    if is_far_enough && tracer.path.len() < MAX_TRAIL_POINTS {
                        tracer.path.push(projectile.position);
                    }
                    return true;
                }
                ProjectileStep::Stopped(impact) => impact.point,
                ProjectileStep::Expired => tracer.projectile.position,
            };
            keep_trail(trails, mem::take(&mut tracer.path), end, now);
            false
        });
        self.trails.retain(|trail| {
            now.saturating_duration_since(trail.ended_at).as_secs_f32() < settings.trajectory_time
        });
        self.marks.retain(|mark| {
            now.saturating_duration_since(mark.made_at).as_secs_f32() < settings.impact_mark_time
        });
    }

    /// The lines that show the rounds in flight, each at most `length`
    /// long and never reaching behind where the round left from.
    pub(crate) fn tracers(&self, length: f32) -> impl Iterator<Item = DrawnTracer> {
        self.tracers.iter().map(move |tracer| {
            let Projectile {
                origin,
                position,
                velocity,
                ..
            } = tracer.projectile;
            let length = length.min(position.distance(origin));
            DrawnTracer {
                head: position,
                tail: position - velocity.normalize_or_zero() * length,
            }
        })
    }

    /// The paths of the rounds in flight, up to where each is, and of the
    /// rounds that ended lately, as the pieces of line that draw them.
    pub(crate) fn trajectories(&self) -> impl Iterator<Item = (Vec3, Vec3)> {
        let flying = self.tracers.iter().flat_map(|tracer| {
            let head = (tracer.path.last().copied()).zip(Some(tracer.projectile.position));
            tracer
                .path
                .windows(2)
                .map(|pair| (pair[0], pair[1]))
                .chain(head)
        });
        let ended = self
            .trails
            .iter()
            .flat_map(|trail| trail.points.windows(2).map(|pair| (pair[0], pair[1])));
        flying.chain(ended)
    }

    /// Where rounds ended lately.
    pub(crate) fn marks(&self) -> impl Iterator<Item = &ImpactMark> {
        self.marks.iter()
    }

    /// The latest hit of the client's own rounds.
    pub(crate) fn own_hit(&self) -> Option<&Hit> {
        self.own_hit.as_ref().map(|(hit, _)| hit)
    }

    /// Whether one of the client's own rounds hit less than `seconds` ago.
    pub(crate) fn has_hit_within(&self, seconds: f32, now: Instant) -> bool {
        self.own_hit
            .as_ref()
            .is_some_and(|(_, at)| now.saturating_duration_since(*at).as_secs_f32() < seconds)
    }

    /// The latest notice of the game, when it was told less than `seconds`
    /// ago.
    pub(crate) fn notice_within(&self, seconds: f32, now: Instant) -> Option<&[u8]> {
        self.notice
            .as_ref()
            .filter(|(_, at)| now.saturating_duration_since(*at).as_secs_f32() < seconds)
            .map(|(notice, _)| notice.as_slice())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use coriolis_core::data::parse_record;
    use coriolis_core::math::Aabb;
    use coriolis_core::solid::Solid;
    use coriolis_net::{ShotEnd, ShotEvent};
    use coriolis_physics::StaticCollisionWorld;
    use coriolis_server::BUILT_IN_SHOOTING;
    use coriolis_sim::hit_zones::HitZone;

    use super::*;
    use crate::settings::{BUILT_IN_SETTINGS, ClientSettings};

    const OWN: CharacterId = CharacterId(0);
    const OTHER: CharacterId = CharacterId(1);
    const FRAME: Duration = Duration::from_millis(10);

    fn shooting() -> ShootingTuning {
        parse_record(BUILT_IN_SHOOTING).unwrap()
    }

    fn settings() -> ShotDisplaySettings {
        parse_record::<ClientSettings>(BUILT_IN_SETTINGS)
            .unwrap()
            .shooting
    }

    /// A wall across the way of a round fired northwards, 50 m away.
    fn wall() -> StaticCollisionWorld {
        let wall = Aabb::from_corners(Vec3::new(-5.0, 50.0, -5.0), Vec3::new(5.0, 51.0, 5.0));
        StaticCollisionWorld::new([Solid::Box(wall)]).unwrap()
    }

    fn shot(shooter: CharacterId, number: u32) -> RaidEvent {
        RaidEvent::Shot(ShotEvent {
            shooter,
            shot: number,
            step: 0,
            moment: 0.0,
            origin: Vec3::new(0.0, 0.0, 1.5),
            velocity: Vec3::new(0.0, 900.0, 0.0),
        })
    }

    fn end(shooter: CharacterId, number: u32, outcome: ShotOutcome) -> RaidEvent {
        RaidEvent::ShotEnded(ShotEnd {
            shooter,
            shot: number,
            point: Vec3::new(0.0, 50.0, 1.5),
            outcome,
        })
    }

    fn hit() -> Hit {
        Hit {
            target: CharacterId(16),
            zone: HitZone::Torso,
            distance: 50.0,
            flight_time: 0.06,
            speed: 840.0,
            damage: 35.0,
        }
    }

    #[test]
    fn a_round_is_shown_flying_until_it_meets_the_scenery() {
        let (shooting, wall, settings) = (shooting(), wall(), settings());
        let mut shots = Shots::default();
        let start = Instant::now();
        shots.advance(&shooting, &wall, &settings, start);
        shots.take(shot(OTHER, 1), Some(OWN), Some(&shooting), start);
        // Right after it left, its line is no longer than its flight.
        shots.advance(&shooting, &wall, &settings, start + FRAME);
        let drawn: Vec<DrawnTracer> = shots.tracers(settings.tracer_length).collect();
        assert_eq!(drawn.len(), 1);
        assert!((drawn[0].head.y - 9.0).abs() < 0.2, "{:?}", drawn[0]);
        assert!(drawn[0].tail.y >= 0.0 && drawn[0].tail.y < drawn[0].head.y);
        // Later the line has its full length.
        shots.advance(&shooting, &wall, &settings, start + FRAME * 4);
        let drawn: Vec<DrawnTracer> = shots.tracers(settings.tracer_length).collect();
        assert!((drawn[0].head.distance(drawn[0].tail) - settings.tracer_length).abs() < 1e-3);
        // It never shows beyond the wall, even with no news of the server.
        shots.advance(&shooting, &wall, &settings, start + FRAME * 8);
        assert_eq!(shots.tracers(settings.tracer_length).count(), 0);
    }

    #[test]
    fn the_whole_path_of_a_round_stays_drawn_for_a_while_after_it_ended() {
        let (shooting, wall, settings) = (shooting(), wall(), settings());
        let mut shots = Shots::default();
        let start = Instant::now();
        shots.advance(&shooting, &wall, &settings, start);
        shots.take(shot(OTHER, 1), Some(OWN), Some(&shooting), start);
        // In flight, the path goes from where the round left to where it is.
        shots.advance(&shooting, &wall, &settings, start + FRAME * 3);
        let flying: Vec<(Vec3, Vec3)> = shots.trajectories().collect();
        assert_eq!(flying[0].0, Vec3::new(0.0, 0.0, 1.5));
        let head = shots.tracers(1.0).next().unwrap().head;
        assert_eq!(flying[flying.len() - 1].1, head);
        // The round shown flies on while the server says the real one ended
        // earlier: the path stops where the server says.
        shots.advance(&shooting, &wall, &settings, start + FRAME * 5);
        let ended_at = start + FRAME * 5;
        let end_point = Vec3::new(0.0, 30.0, 1.49);
        let ended = RaidEvent::ShotEnded(ShotEnd {
            shooter: OTHER,
            shot: 1,
            point: end_point,
            outcome: ShotOutcome::Hit(hit()),
        });
        shots.take(ended, Some(OWN), Some(&shooting), ended_at);
        let path: Vec<(Vec3, Vec3)> = shots.trajectories().collect();
        assert_eq!(path[0].0, Vec3::new(0.0, 0.0, 1.5));
        assert_eq!(path[path.len() - 1].1, end_point);
        // One unbroken line that only goes forwards.
        assert!(path.windows(2).all(|pair| pair[0].1 == pair[1].0));
        assert!(path.iter().all(|(from, to)| to.y > from.y));

        let stays = Duration::from_secs_f32(settings.trajectory_time);
        shots.advance(&shooting, &wall, &settings, ended_at + stays / 2);
        assert_eq!(shots.trajectories().count(), path.len());
        shots.advance(&shooting, &wall, &settings, ended_at + stays + FRAME);
        assert_eq!(shots.trajectories().count(), 0);
    }

    #[test]
    fn a_round_that_stops_on_the_scenery_leaves_its_path_up_to_there() {
        let (shooting, wall, settings) = (shooting(), wall(), settings());
        let mut shots = Shots::default();
        let start = Instant::now();
        shots.advance(&shooting, &wall, &settings, start);
        shots.take(shot(OTHER, 1), Some(OWN), Some(&shooting), start);
        for frame in 1..=8 {
            shots.advance(&shooting, &wall, &settings, start + FRAME * frame);
        }
        assert_eq!(shots.tracers(1.0).count(), 0);
        let path: Vec<(Vec3, Vec3)> = shots.trajectories().collect();
        assert!((path[path.len() - 1].1.y - 50.0).abs() < 1e-2, "{path:?}");
        // The round drops on its way: the path is not a straight line.
        assert!(path[path.len() - 1].1.z < 1.5);
    }

    #[test]
    fn the_end_of_a_round_removes_it_and_leaves_a_mark_for_a_while() {
        let (shooting, wall, settings) = (shooting(), wall(), settings());
        let mut shots = Shots::default();
        let start = Instant::now();
        shots.take(shot(OTHER, 1), Some(OWN), Some(&shooting), start);
        shots.take(shot(OTHER, 2), Some(OWN), Some(&shooting), start);
        shots.take(shot(OTHER, 3), Some(OWN), Some(&shooting), start);
        shots.take(
            end(OTHER, 1, ShotOutcome::Scenery),
            Some(OWN),
            Some(&shooting),
            start,
        );
        shots.take(
            end(OTHER, 2, ShotOutcome::Hit(hit())),
            Some(OWN),
            Some(&shooting),
            start,
        );
        shots.take(
            end(OTHER, 3, ShotOutcome::Expired),
            Some(OWN),
            Some(&shooting),
            start,
        );
        assert_eq!(shots.tracers(1.0).count(), 0);
        let marks: Vec<bool> = shots.marks().map(|mark| mark.is_hit).collect();
        assert_eq!(marks, [false, true]);
        let later = start + Duration::from_secs_f32(settings.impact_mark_time + 1.0);
        shots.advance(&shooting, &wall, &settings, later);
        assert_eq!(shots.marks().count(), 0);
    }

    #[test]
    fn only_the_hits_of_its_own_rounds_are_told_to_the_user() {
        let shooting = shooting();
        let mut shots = Shots::default();
        let start = Instant::now();
        shots.take(
            end(OTHER, 1, ShotOutcome::Hit(hit())),
            Some(OWN),
            Some(&shooting),
            start,
        );
        assert_eq!(shots.own_hit(), None);
        shots.take(
            end(OWN, 1, ShotOutcome::Scenery),
            Some(OWN),
            Some(&shooting),
            start,
        );
        assert_eq!(shots.own_hit(), None);
        shots.take(
            end(OWN, 2, ShotOutcome::Hit(hit())),
            Some(OWN),
            Some(&shooting),
            start,
        );
        assert_eq!(shots.own_hit(), Some(&hit()));
        assert!(shots.has_hit_within(0.25, start + FRAME));
        assert!(!shots.has_hit_within(0.25, start + Duration::from_secs(1)));
    }

    #[test]
    fn a_notice_is_kept_for_a_while() {
        let mut shots = Shots::default();
        let start = Instant::now();
        assert_eq!(shots.notice_within(4.0, start), None);
        shots.take(RaidEvent::Notice(vec![1, 2, 3]), Some(OWN), None, start);
        assert_eq!(
            shots.notice_within(4.0, start + FRAME),
            Some(&[1, 2, 3][..])
        );
        assert_eq!(
            shots.notice_within(4.0, start + Duration::from_secs(5)),
            None
        );
    }

    #[test]
    fn what_is_shown_stays_bounded_whatever_the_server_sends() {
        let shooting = shooting();
        let mut shots = Shots::default();
        let start = Instant::now();
        for number in 0..u32::try_from(MAX_TRACERS + MAX_MARKS).unwrap() {
            shots.take(shot(OTHER, number), Some(OWN), Some(&shooting), start);
            shots.take(
                end(OTHER, number, ShotOutcome::Scenery),
                Some(OWN),
                Some(&shooting),
                start,
            );
        }
        assert_eq!(shots.tracers(1.0).count(), 0);
        assert_eq!(shots.marks().count(), MAX_MARKS);
        assert_eq!(shots.trajectories().count(), MAX_TRAILS);
        for number in 0..u32::try_from(MAX_TRACERS + 10).unwrap() {
            shots.take(shot(OTHER, number), Some(OWN), Some(&shooting), start);
        }
        assert_eq!(shots.tracers(1.0).count(), MAX_TRACERS);
        // Without the shooting values nothing says which rounds show.
        let mut shots = Shots::default();
        shots.take(shot(OTHER, 1), Some(OWN), None, start);
        assert_eq!(shots.tracers(1.0).count(), 0);
    }
}
