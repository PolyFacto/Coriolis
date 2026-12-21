//! What the client shows of shooting: the rounds in flight, where rounds
//! ended, and what its own rounds hit.
//!
//! The server decides everything about a round and tells it as events,
//! which take time to arrive. So the client does not wait for them to show
//! its own rounds: at the very step the weapon fires, it flies a round of
//! its own with the function the server flies the real one with, against
//! the same scenery and against the other characters where it draws them.
//! Its tracer and its impact are therefore immediate. The server's events
//! for that round are then matched to it by its number: they say whether
//! the hit counts, and the two verdicts are compared and counted.
//!
//! The rounds of the others are shown from the server's events, at the
//! moment the client displays the others at, so that a tracer leaves from
//! its shooter as drawn.
//!
//! A round goes through matter and bounces off it: every round shown is
//! flown with the list of surface types of the server and the seed of the
//! raid, so its path bends and carries on by itself, as the server's does.
//! What the server then says its own rounds went through is compared with
//! what the client flew, and the rounds that differ are counted.

use std::collections::VecDeque;
use std::mem;
use std::time::Instant;

use coriolis_core::counter::is_later;
use coriolis_core::math::{Vec3, ViewAngles};
use coriolis_net::{
    CharacterId, Compensation, Hit, JudgedTarget, RaidEvent, ShotEnd, ShotOutcome, ShotPassage,
};
use coriolis_sim::collision::CollisionWorld;
use coriolis_sim::hit_zones::{HitZone, HitZones};
use coriolis_sim::penetration::round_seed;
use coriolis_sim::projectile::{
    Ballistics, Impact, Passage, PassageKind, Projectile, ProjectileStep, Struck, Surroundings,
    step_projectile,
};
use coriolis_sim::surface::{SurfaceId, SurfaceTypes};
use coriolis_sim::weapon::{Shot, WeaponState};
use coriolis_sim::{Shooting, ShootingTuning};

use crate::settings::ShotDisplaySettings;

/// Most rounds shown in flight at once; beyond that the oldest are not
/// shown any more.
const MAX_TRACERS: usize = 1024;

/// Most marks of ended rounds shown at once; beyond that the oldest go.
const MAX_MARKS: usize = 512;

/// Most paths of ended rounds shown at once; beyond that the oldest go.
const MAX_TRAILS: usize = 48;

/// Most of the client's own rounds remembered while the server has not
/// said everything about them; beyond that the oldest are forgotten.
const MAX_OWN_SHOTS: usize = 256;

/// Most targets kept where the server judged them.
const MAX_JUDGED_TARGETS: usize = 32;

/// Distance, in metres, between two points kept of the path of a round.
const TRAIL_SPACING: f32 = 10.0;

/// Most points kept of the path of one round; a round that flies farther
/// keeps the start of its path.
const MAX_TRAIL_POINTS: usize = 128;

/// The values of the server every round is flown with.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RoundValues<'a> {
    /// The shooting values.
    pub(crate) shooting: &'a ShootingTuning,
    /// The list of surface types, with what each does to a round.
    pub(crate) surfaces: &'a SurfaceTypes,
    /// The seed the draws of the raid come from.
    pub(crate) raid_seed: u64,
}

impl RoundValues<'_> {
    /// The round number `shot` of `shooter` as it leaves `origin` at
    /// `velocity`, with the draws the server gives it.
    fn round(&self, shooter: CharacterId, shot: u32, origin: Vec3, velocity: Vec3) -> Projectile {
        let seed = round_seed(self.raid_seed, u32::from(shooter.0), shot);
        Projectile::fired(origin, velocity).with_seed(seed)
    }
}

/// A round of another character, shown in flight from what the server said.
#[derive(Debug, Clone, PartialEq)]
struct Tracer {
    shooter: CharacterId,
    shot: u32,
    projectile: Projectile,
    /// Where it has been, from where it left.
    path: Vec<Vec3>,
    /// The moment displayed from which it is shown, while it waits for it.
    shown_from: Option<f64>,
    /// Length of the way it has flown, in metres.
    flown: f32,
    /// The length of the way the server said the round flew up to where
    /// it last left a surface, and that place.
    served: (f32, Vec3),
    /// What the server said the round went through that the round shown
    /// has not reached yet, each with the length of the way to it.
    passages: Vec<(f32, Passage)>,
    /// Where and how the server said it ended, once it did, with the
    /// length of the way to there.
    end: Option<(ShotEnd, f32)>,
}

/// The length of the way of a round that flew from `from` through
/// `passages` to `to`, as the straight pieces between them.
fn way_length(from: Vec3, passages: &[Passage], to: Vec3) -> f32 {
    let (length, last) = passages
        .iter()
        .fold((0.0, from), |(length, last), passage| {
            (length + last.distance(passage.entry), passage.exit)
        });
    length + last.distance(to)
}

/// One of the client's own rounds, flown ahead of the server.
#[derive(Debug, Clone, PartialEq)]
struct OwnRound {
    shot: u32,
    projectile: Projectile,
    /// Seconds its next step advances it by: what was left of the step it
    /// was fired in, then a whole step each time.
    seconds_due: Option<f32>,
    /// Seconds it flew during the step it was fired in, before the moment
    /// it was aimed at: the other characters are looked up that much later
    /// for its whole flight, as the server does.
    head_start: f32,
    /// Whether a line shows it.
    leaves_tracer: bool,
    path: Vec<Vec3>,
}

/// What the client saw of one of its own rounds.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Seen {
    /// It still flies.
    Flying,
    /// It ended without reaching a character.
    Nothing,
    /// It reached a character where it was drawn.
    Character(CharacterId, HitZone),
}

/// What a round did to a surface it did not stop on, without where or
/// how fast: what the client and the server must agree on.
type Met = (bool, SurfaceId);

/// Whether a passage is a bounce, and its surface type.
fn met(passage: &Passage) -> Met {
    let is_bounce = matches!(passage.kind, PassageKind::Bounced { .. });
    (is_bounce, passage.surface)
}

/// One of the client's own rounds until the server has said how it ended.
#[derive(Debug, Clone, PartialEq)]
struct OwnShot {
    shot: u32,
    seen: Seen,
    /// Whether a mark shows where it ended.
    is_marked: bool,
    /// What the round the client flew went through, in order.
    met: Vec<Met>,
    /// Where the server's round left from and at what velocity, once told.
    served: Option<(Vec3, Vec3)>,
    /// What the server said its round went through so far, in order.
    served_passages: Vec<Passage>,
}

impl OwnShot {
    /// Whether what the client flew went through something else than the
    /// server's round, which ended as `counted` says: another surface,
    /// a bounce for a crossing, or more or fewer of them. A round one end
    /// alone stopped on a character went through less by that alone: only
    /// what both flew is then compared, as for a round the client still
    /// flies.
    fn differs(&self, counted: Option<&Hit>) -> bool {
        let served = self.served_passages.iter().map(met);
        let is_same_start = self
            .met
            .iter()
            .copied()
            .zip(served)
            .all(|(own, served)| own == served);
        let ended_on_scenery = self.seen == Seen::Nothing && counted.is_none();
        !is_same_start || (ended_on_scenery && self.met.len() != self.served_passages.len())
    }
}

/// One of the client's own rounds as the server flew it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ServedShot {
    /// What it went through, in order.
    pub(crate) passages: Vec<Passage>,
    /// Where and how it ended.
    pub(crate) end: ShotEnd,
}

/// The whole path of a round that ended.
#[derive(Debug, Clone, PartialEq)]
struct Trail {
    points: Vec<Vec3>,
    ended_at: Instant,
}

/// How far `point` is from the straight piece between `from` and `to`.
fn distance_to_piece(point: Vec3, from: Vec3, to: Vec3) -> f32 {
    let piece = to - from;
    let along = (point - from).dot(piece) / piece.length_squared().max(f32::MIN_POSITIVE);
    point.distance(from + piece * along.clamp(0.0, 1.0))
}

/// Keeps the path of a round that ended at `end`, without what the round
/// shown flew beyond that point before the server said where it ended:
/// the path is cut at its piece that passes nearest to the end, which may
/// be after a bounce.
fn keep_trail(trails: &mut VecDeque<Trail>, mut points: Vec<Vec3>, end: Vec3, now: Instant) {
    if points.is_empty() {
        return;
    }
    let nearest = points
        .windows(2)
        .map(|piece| distance_to_piece(end, piece[0], piece[1]))
        .enumerate()
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((piece, to_piece)) = nearest {
        // Beyond the last point kept, the round was still flying on.
        let last = points
            .last()
            .map_or(f32::INFINITY, |last| last.distance(end));
        if to_piece < last {
            points.truncate(piece + 1);
        }
    }
    points.push(end);
    if trails.len() >= MAX_TRAILS {
        trails.pop_front();
    }
    trails.push_back(Trail {
        points,
        ended_at: now,
    });
}

/// Adds to the path of a round where it went into and out of what it went
/// through, or where it bounced.
fn bend_path(path: &mut Vec<Vec3>, passages: &[Passage]) {
    for passage in passages {
        let is_crossing = matches!(passage.kind, PassageKind::Crossed { .. });
        let points = [Some(passage.entry), is_crossing.then_some(passage.exit)];
        for point in points.into_iter().flatten() {
            if path.len() < MAX_TRAIL_POINTS {
                path.push(point);
            }
        }
    }
}

/// Adds the place of a round in flight to its path when it is far enough
/// from the last one kept.
fn extend_path(path: &mut Vec<Vec3>, position: Vec3) {
    let is_far_enough = path
        .last()
        .is_some_and(|last| last.distance(position) >= TRAIL_SPACING);
    if is_far_enough && path.len() < MAX_TRAIL_POINTS {
        path.push(position);
    }
}

/// The path of a round that left `origin` at `velocity`, went through
/// `passages` and ended at `end`: each leg is flown again, with the
/// function every round flies with, from where and how the server said
/// the round left to where it said the round met something next.
fn flown_path(
    origin: Vec3,
    velocity: Vec3,
    passages: &[Passage],
    end: Vec3,
    ballistics: Ballistics,
    step_seconds: f32,
) -> Vec<Vec3> {
    let mut points = Vec::new();
    let mut leg = |from: Vec3, velocity: Vec3, to: Vec3| {
        let reach = from.distance(to);
        let mut round = Projectile::fired(from, velocity);
        points.push(from);
        while points.len() < MAX_TRAIL_POINTS {
            round = round.advanced(ballistics, step_seconds);
            if from.distance(round.position) >= reach {
                break;
            }
            points.push(round.position);
        }
        points.push(to);
    };
    let mut leaves = (origin, velocity);
    for passage in passages {
        leg(leaves.0, leaves.1, passage.entry);
        leaves = (passage.exit, passage.velocity_out);
    }
    leg(leaves.0, leaves.1, end);
    points
}

/// The line that shows a round in flight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DrawnTracer {
    /// Where the round is.
    pub(crate) head: Vec3,
    /// Where the line ends behind it.
    pub(crate) tail: Vec3,
}

impl DrawnTracer {
    /// The line of a round, at most `length` long and never reaching
    /// behind where the round left from.
    fn of(projectile: &Projectile, length: f32) -> Self {
        let length = length.min(projectile.position.distance(projectile.origin));
        Self {
            head: projectile.position,
            tail: projectile.position - projectile.velocity.normalize_or_zero() * length,
        }
    }
}

/// What a round did where it left a mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MarkKind {
    /// It stopped on a character.
    Character,
    /// It stopped on a surface nothing goes through.
    Scenery,
    /// It went into matter it came out of.
    Entry,
    /// It came out of matter.
    Exit,
    /// It bounced.
    Ricochet,
    /// It went into matter and stayed there.
    StoppedInMatter,
}

impl MarkKind {
    /// The mark of a round that stopped `depth` metres into the scenery.
    fn stopped(depth: f32) -> Self {
        if depth > 0.0 {
            Self::StoppedInMatter
        } else {
            Self::Scenery
        }
    }

    /// The mark the end of a round leaves; none when it met nothing.
    fn of_end(outcome: &ShotOutcome) -> Option<Self> {
        match outcome {
            ShotOutcome::Expired => None,
            ShotOutcome::Scenery { depth, .. } => Some(Self::stopped(*depth)),
            ShotOutcome::Hit(_) => Some(Self::Character),
        }
    }
}

/// Where a round met something.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ImpactMark {
    /// Where.
    pub(crate) point: Vec3,
    /// What the round did there.
    pub(crate) kind: MarkKind,
    made_at: Instant,
}

/// A character where the server judged it when one of the client's own
/// rounds hit it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct JudgedMark {
    /// Lowest point of its volume.
    pub(crate) bottom: Vec3,
    /// Height of its body, in metres.
    pub(crate) body_height: f32,
    made_at: Instant,
}

/// How often the client and the server agreed on what the client's own
/// rounds hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct HitTally {
    /// Hits the server counted.
    pub(crate) counted: u32,
    /// Impacts on a character the client saw that the server did not
    /// count as such: nothing, another character or another zone.
    pub(crate) refused: u32,
    /// Hits the server counted that the client had not seen as such.
    pub(crate) unannounced: u32,
    /// Rounds the client flew through other surfaces than the server:
    /// another type, a bounce for a crossing, more or fewer of them.
    pub(crate) differing: u32,
}

/// What one simulation step of the client's own rounds is computed from.
#[derive(Clone, Copy)]
pub(crate) struct OwnStep<'a> {
    /// The rounds that leave the weapon during the step.
    pub(crate) shots: &'a [Shot],
    /// Where the character sees from once it has moved.
    pub(crate) eye: Vec3,
    /// Where it looks.
    pub(crate) view: ViewAngles,
    /// Its weapon after the step.
    pub(crate) weapon: &'a WeaponState,
    /// The shooting values of the server.
    pub(crate) shooting: &'a Shooting,
    /// The list of surface types of the server.
    pub(crate) surfaces: &'a SurfaceTypes,
    /// The seed the draws of the raid come from.
    pub(crate) raid_seed: u64,
    /// The client's own character, which fires the rounds.
    pub(crate) shooter: CharacterId,
    /// The scenery, the same as the server's.
    pub(crate) scenery: &'a dyn CollisionWorld,
    /// The other characters.
    pub(crate) others: &'a [CharacterId],
    /// The lowest point of one of `others`, given by its place in the
    /// list, and what can be hit of it, where it is drawn a number of
    /// seconds before the moment of the step, or after it when that number
    /// is negative. Nothing for a character that is not drawn.
    pub(crate) body: &'a dyn Fn(usize, f32) -> Option<(Vec3, HitZones)>,
    /// Duration of a step, in seconds.
    pub(crate) seconds: f32,
    /// Whether an impact on a character is marked at once.
    pub(crate) marks_characters: bool,
}

impl OwnStep<'_> {
    /// Fills `bodies` with what a round can hit of the other characters
    /// and `owners` with whose it is. With `passing`, a round and the
    /// seconds it flies during the step, each character is where it is
    /// drawn when that round goes by, as the server judges it, rather
    /// than at the end of the step. That moment is counted as if the round
    /// had left when it was aimed, at the end of the step it was fired in.
    fn gather(
        &self,
        passing: Option<(&OwnRound, f32)>,
        bodies: &mut Vec<HitZones>,
        owners: &mut Vec<CharacterId>,
    ) {
        bodies.clear();
        owners.clear();
        for (index, owner) in self.others.iter().enumerate() {
            let body = (self.body)(index, 0.0).and_then(|(bottom, zones)| {
                let Some((round, seconds)) = passing else {
                    return Some(zones);
                };
                let earlier = round.projectile.passing(bottom, seconds).time_left;
                (self.body)(index, earlier - round.head_start).map(|(_, zones)| zones)
            });
            if let Some(body) = body {
                bodies.push(body);
                owners.push(*owner);
            }
        }
    }
}

/// What the client shows of shooting.
#[derive(Debug, Default)]
pub(crate) struct Shots {
    tracers: VecDeque<Tracer>,
    own_rounds: Vec<OwnRound>,
    /// The client's own rounds the server has not said the end of, oldest
    /// first.
    awaited: VecDeque<OwnShot>,
    /// Number of the latest round of its own the client showed.
    last_own_shot: Option<u32>,
    trails: VecDeque<Trail>,
    marks: VecDeque<ImpactMark>,
    /// The paths of the client's own rounds as the server flew them.
    server_trails: VecDeque<Trail>,
    judged: VecDeque<JudgedMark>,
    tally: HitTally,
    /// How far back the server judged the latest of the client's rounds.
    compensation: Option<Compensation>,
    /// The latest hit of the client's own rounds, and when it was told.
    own_hit: Option<(Hit, Instant)>,
    /// The latest of the client's own rounds the server said the end of,
    /// as the server flew it.
    last_served: Option<ServedShot>,
    /// What a round went through during the step being flown, reused from
    /// one round to the next.
    passages: Vec<Passage>,
    /// The latest notice of the game, and when it was told.
    notice: Option<(Vec<u8>, Instant)>,
    /// When the rounds in flight were last advanced.
    advanced_at: Option<Instant>,
    /// What a round of the client's own can hit of the other characters,
    /// and whose it is, rebuilt for each round.
    bodies: Vec<HitZones>,
    body_owners: Vec<CharacterId>,
}

impl Shots {
    fn mark(&mut self, point: Vec3, kind: MarkKind, now: Instant) {
        if self.marks.len() >= MAX_MARKS {
            self.marks.pop_front();
        }
        self.marks.push_back(ImpactMark {
            point,
            kind,
            made_at: now,
        });
    }

    /// Marks where a round went into and out of what it went through, or
    /// where it bounced.
    fn mark_passage(&mut self, passage: &Passage, now: Instant) {
        match passage.kind {
            PassageKind::Crossed { .. } => {
                self.mark(passage.entry, MarkKind::Entry, now);
                self.mark(passage.exit, MarkKind::Exit, now);
            }
            PassageKind::Bounced { .. } => self.mark(passage.entry, MarkKind::Ricochet, now),
        }
    }

    /// Marks where the server said a round ended, unless it met nothing.
    fn mark_end(&mut self, end: &ShotEnd, now: Instant) {
        if let Some(kind) = MarkKind::of_end(&end.outcome) {
            self.mark(end.point, kind, now);
        }
    }

    /// Takes an event of the server into account. `own` is the client's
    /// own character, `values` what rounds are flown with once received,
    /// and `step_seconds` the duration of a step. `shown_from` is the
    /// moment displayed from which a round of another character is shown;
    /// with none it is shown at once.
    pub(crate) fn take(
        &mut self,
        event: RaidEvent,
        own: Option<CharacterId>,
        values: Option<RoundValues<'_>>,
        step_seconds: f32,
        shown_from: Option<f64>,
        now: Instant,
    ) {
        match event {
            RaidEvent::Shot(shot) => {
                let is_own = Some(shot.shooter) == own;
                if is_own && self.served(shot.shot, shot.origin, shot.velocity) {
                    return;
                }
                let shown = values.filter(|values| values.shooting.weapon.leaves_tracer(shot.shot));
                if let Some(values) = shown {
                    if self.tracers.len() >= MAX_TRACERS {
                        self.tracers.pop_front();
                    }
                    self.tracers.push_back(Tracer {
                        shooter: shot.shooter,
                        shot: shot.shot,
                        projectile: values.round(
                            shot.shooter,
                            shot.shot,
                            shot.origin,
                            shot.velocity,
                        ),
                        path: vec![shot.origin],
                        shown_from: shown_from.filter(|_| !is_own),
                        flown: 0.0,
                        served: (0.0, shot.origin),
                        passages: Vec::new(),
                        end: None,
                    });
                }
            }
            RaidEvent::Passage(passed) => {
                let known = (Some(passed.shooter) == own)
                    .then(|| {
                        self.awaited
                            .iter_mut()
                            .find(|known| known.shot == passed.shot)
                    })
                    .flatten();
                match known {
                    // The client marked what its own round went through
                    // when it flew it.
                    Some(known) => known.served_passages.push(passed.passage),
                    None => self.other_passed(&passed, now),
                }
            }
            RaidEvent::ShotEnded(end) => {
                if Some(end.shooter) == own {
                    self.own_ended(
                        &end,
                        values.map(|values| values.shooting),
                        step_seconds,
                        now,
                    );
                } else {
                    self.other_ended(end, now);
                }
            }
            RaidEvent::Notice(notice) => self.notice = Some((notice, now)),
            // What the server collides against and the world's clock are the
            // game's to follow, and show nothing of shooting.
            RaidEvent::Scenery(_) | RaidEvent::Clock(_) | RaidEvent::Switches(_) => {}
            RaidEvent::Compensation(compensation) => self.compensation = Some(compensation),
            RaidEvent::JudgedTarget(JudgedTarget {
                bottom,
                body_height,
                ..
            }) => {
                if self.judged.len() >= MAX_JUDGED_TARGETS {
                    self.judged.pop_front();
                }
                self.judged.push_back(JudgedMark {
                    bottom,
                    body_height,
                    made_at: now,
                });
            }
        }
    }

    /// Notes that the server fired the client's own round number `shot`.
    /// Returns whether the client had shown that round already.
    ///
    /// The server tells the rounds of a weapon in order: the ones the
    /// client showed before this one and the server never told were never
    /// fired by it. Whatever they showed did not count.
    fn served(&mut self, shot: u32, origin: Vec3, velocity: Vec3) -> bool {
        let tally = &mut self.tally;
        self.awaited.retain(|known| {
            let was_fired = known.served.is_some() || !is_later(shot, known.shot);
            if !was_fired && matches!(known.seen, Seen::Character(..)) {
                tally.refused += 1;
            }
            was_fired
        });
        let known = self.awaited.iter_mut().find(|known| known.shot == shot);
        known.is_some_and(|known| {
            known.served = Some((origin, velocity));
            true
        })
    }

    /// Takes into account where and how the server says one of the
    /// client's own rounds ended, and compares it with what the client saw.
    fn own_ended(
        &mut self,
        end: &ShotEnd,
        shooting: Option<&ShootingTuning>,
        step_seconds: f32,
        now: Instant,
    ) {
        let counted = match end.outcome {
            ShotOutcome::Hit(hit) => Some(hit),
            ShotOutcome::Scenery { .. } | ShotOutcome::Expired => None,
        };
        let known = self
            .awaited
            .iter()
            .position(|known| known.shot == end.shot)
            .and_then(|index| self.awaited.remove(index));
        // The round the client flies is not needed any more.
        let flying = self
            .own_rounds
            .iter()
            .position(|round| round.shot == end.shot)
            .map(|index| self.own_rounds.swap_remove(index));
        if let Some(round) = flying {
            keep_trail(&mut self.trails, round.path, end.point, now);
        }
        let Some(known) = known else {
            // A round the client never showed: it is shown as the server
            // tells it, like the round of another character.
            self.other_ended(*end, now);
            if let Some(hit) = counted {
                self.tally.counted += 1;
                self.tally.unannounced += 1;
                self.own_hit = Some((hit, now));
            }
            return;
        };
        if known.differs(counted.as_ref()) {
            self.tally.differing += 1;
        }
        // What the server's round went through beyond what the client
        // flew is marked on the server's word.
        for passage in known.served_passages.iter().skip(known.met.len()) {
            self.mark_passage(passage, now);
        }
        let seen = match known.seen {
            Seen::Character(target, zone) => Some((target, zone)),
            Seen::Flying | Seen::Nothing => None,
        };
        let judged = counted.map(|hit| (hit.target, hit.zone));
        if seen.is_some() && seen != judged {
            self.tally.refused += 1;
        }
        if let Some(hit) = counted {
            self.tally.counted += 1;
            if seen != judged {
                self.tally.unannounced += 1;
            }
            self.own_hit = Some((hit, now));
        }
        let is_marked_right = known.is_marked && seen.is_some() == counted.is_some();
        if !is_marked_right {
            self.mark_end(end, now);
        }
        if let (Some((origin, velocity)), Some(shooting)) = (known.served, shooting) {
            if self.server_trails.len() >= MAX_TRAILS {
                self.server_trails.pop_front();
            }
            self.server_trails.push_back(Trail {
                points: flown_path(
                    origin,
                    velocity,
                    &known.served_passages,
                    end.point,
                    shooting.ballistics(),
                    step_seconds,
                ),
                ended_at: now,
            });
        }
        self.last_served = Some(ServedShot {
            passages: known.served_passages,
            end: *end,
        });
    }

    /// Takes into account what the server says the round of another
    /// character went through. A round still shown in flight leaves its
    /// marks when it gets there; one that is not shown leaves them at
    /// once.
    fn other_passed(&mut self, passed: &ShotPassage, now: Instant) {
        let passage = passed.passage;
        let shown = self
            .tracers
            .iter_mut()
            .find(|tracer| (tracer.shooter, tracer.shot) == (passed.shooter, passed.shot));
        match shown {
            Some(tracer) => {
                let (length, last) = tracer.served;
                let length = length + last.distance(passage.entry);
                tracer.served = (length, passage.exit);
                tracer.passages.push((length, passage));
            }
            None => self.mark_passage(&passage, now),
        }
    }

    /// Takes into account where and how the server says the round of
    /// another character ended. A round still shown in flight ends when it
    /// gets there; one that is not shown leaves its mark at once.
    fn other_ended(&mut self, end: ShotEnd, now: Instant) {
        let shown = self
            .tracers
            .iter_mut()
            .find(|tracer| (tracer.shooter, tracer.shot) == (end.shooter, end.shot));
        if let Some(tracer) = shown {
            let (length, last) = tracer.served;
            tracer.end = Some((end, length + last.distance(end.point)));
        } else {
            self.mark_end(&end, now);
        }
    }

    /// Runs one simulation step of the client's own rounds, as the server
    /// will: the rounds that leave the weapon are fired, then every round
    /// in flight advances, the new ones by what is left of the step.
    ///
    /// A round is shown once: one whose number was already shown, which a
    /// correction of the weapon can ask for again, is not fired here.
    pub(crate) fn step_own(&mut self, step: &OwnStep<'_>, now: Instant) {
        let mut bodies = mem::take(&mut self.bodies);
        let mut owners = mem::take(&mut self.body_owners);
        let tuning = step.shooting.tuning();
        for shot in step.shots {
            let is_new = self
                .last_own_shot
                .is_none_or(|last| is_later(shot.number, last));
            if !is_new {
                continue;
            }
            self.last_own_shot = Some(shot.number);
            if self.awaited.len() >= MAX_OWN_SHOTS {
                self.awaited.pop_front();
            }
            self.awaited.push_back(OwnShot {
                shot: shot.number,
                seen: Seen::Flying,
                is_marked: false,
                met: Vec::new(),
                served: None,
                served_passages: Vec::new(),
            });
            // The client does not know where in the spread of the weapon
            // the server will send the round: it shows it along the barrel.
            step.gather(None, &mut bodies, &mut owners);
            let surroundings = Surroundings {
                world: step.scenery,
                bodies: &bodies,
                shooter: None,
            };
            let mut launch =
                step.shooting
                    .fire(step.eye, step.view, step.weapon, [0.0; 2], &surroundings);
            let seed = round_seed(step.raid_seed, u32::from(step.shooter.0), shot.number);
            launch.projectile = launch.projectile.with_seed(seed);
            if let Some(impact) = launch.obstruction {
                self.own_stopped(shot.number, &impact, &owners, step.marks_characters, now);
                continue;
            }
            if self.own_rounds.len() >= MAX_TRACERS {
                self.own_rounds.swap_remove(0);
            }
            self.own_rounds.push(OwnRound {
                shot: shot.number,
                projectile: launch.projectile,
                seconds_due: Some(shot.seconds_left(step.seconds)),
                head_start: shot.seconds_left(step.seconds),
                leaves_tracer: tuning.weapon.leaves_tracer(shot.number),
                path: vec![launch.projectile.origin],
            });
        }

        let flight = tuning.flight(f32::NEG_INFINITY, step.surfaces);
        let mut passages = mem::take(&mut self.passages);
        let mut rounds = mem::take(&mut self.own_rounds);
        rounds.retain_mut(|round| {
            let seconds = round.seconds_due.take().unwrap_or(step.seconds);
            step.gather(Some((&*round, seconds)), &mut bodies, &mut owners);
            let surroundings = Surroundings {
                world: step.scenery,
                bodies: &bodies,
                shooter: None,
            };
            passages.clear();
            let outcome = step_projectile(
                &round.projectile,
                &flight,
                &surroundings,
                seconds,
                &mut passages,
            );
            self.own_passed(round.shot, &passages, now);
            bend_path(&mut round.path, &passages);
            let end = match outcome {
                ProjectileStep::Flying(projectile) => {
                    round.projectile = projectile;
                    extend_path(&mut round.path, projectile.position);
                    return true;
                }
                ProjectileStep::Stopped(impact) => {
                    self.own_stopped(round.shot, &impact, &owners, step.marks_characters, now);
                    impact.point
                }
                ProjectileStep::Expired => {
                    self.own_saw(round.shot, Seen::Nothing, false);
                    round.projectile.position
                }
            };
            keep_trail(&mut self.trails, mem::take(&mut round.path), end, now);
            false
        });
        self.own_rounds = rounds;
        self.passages = passages;
        self.bodies = bodies;
        self.body_owners = owners;
    }

    /// The client's own round number `shot` went through `passages`:
    /// they are marked at once, like where the round ends, and remembered
    /// to be compared with the server's.
    fn own_passed(&mut self, shot: u32, passages: &[Passage], now: Instant) {
        for passage in passages {
            self.mark_passage(passage, now);
        }
        if let Some(known) = self.awaited.iter_mut().find(|known| known.shot == shot) {
            known.met.extend(passages.iter().map(met));
        }
    }

    /// Notes what the client saw of its own round number `shot`.
    fn own_saw(&mut self, shot: u32, seen: Seen, is_marked: bool) {
        if let Some(known) = self.awaited.iter_mut().find(|known| known.shot == shot) {
            known.seen = seen;
            known.is_marked = is_marked;
        }
    }

    /// One of the client's own rounds stopped on something, a character
    /// of `owners` when it is one: it leaves its mark at once, unless it
    /// is a character and the user asked to wait for the server.
    fn own_stopped(
        &mut self,
        shot: u32,
        impact: &Impact,
        owners: &[CharacterId],
        marks_characters: bool,
        now: Instant,
    ) {
        let target = match impact.struck {
            Struck::Scenery(_) => None,
            Struck::Body { index, zone } => owners.get(index).map(|owner| (*owner, zone)),
        };
        let is_marked = target.is_none() || marks_characters;
        if is_marked {
            let kind = match target {
                Some(_) => MarkKind::Character,
                None => MarkKind::stopped(impact.depth),
            };
            self.mark(impact.point, kind, now);
        }
        let seen = target.map_or(Seen::Nothing, |(owner, zone)| Seen::Character(owner, zone));
        self.own_saw(shot, seen, is_marked);
    }

    /// Flies the rounds of the others up to `now`, and forgets the marks
    /// and the paths that stayed long enough. `displayed` is the moment of
    /// the server's time the other characters are drawn at: a round waits
    /// for it to be shown. A round shown goes through the scenery and
    /// bounces off it as the server's does, leaves the marks the server
    /// told as it gets to them, and ends where the server said the real
    /// one ended once it has flown that far, or on the scenery.
    pub(crate) fn advance(
        &mut self,
        values: &RoundValues<'_>,
        scenery: &dyn CollisionWorld,
        settings: &ShotDisplaySettings,
        displayed: Option<f64>,
        now: Instant,
    ) {
        let seconds = self.advanced_at.replace(now).map_or(0.0, |before| {
            now.saturating_duration_since(before).as_secs_f32()
        });
        let flight = values.shooting.flight(f32::NEG_INFINITY, values.surfaces);
        let surroundings = Surroundings {
            world: scenery,
            bodies: &[],
            shooter: None,
        };
        let mut passages = mem::take(&mut self.passages);
        let mut tracers = mem::take(&mut self.tracers);
        tracers.retain_mut(|tracer| {
            let waits = tracer
                .shown_from
                .zip(displayed)
                .is_some_and(|(from, displayed)| displayed < from);
            if waits {
                return true;
            }
            tracer.shown_from = None;
            passages.clear();
            let step = step_projectile(
                &tracer.projectile,
                &flight,
                &surroundings,
                seconds,
                &mut passages,
            );
            let reached = match step {
                ProjectileStep::Flying(projectile) => Some(projectile.position),
                ProjectileStep::Stopped(impact) => Some(impact.point),
                ProjectileStep::Expired => None,
            };
            // Without an end of its own to this step the round shown has
            // flown as far as anything the server can say.
            tracer.flown = reached.map_or(f32::INFINITY, |reached| {
                tracer.flown + way_length(tracer.projectile.position, &passages, reached)
            });
            bend_path(&mut tracer.path, &passages);
            let is_flying = matches!(step, ProjectileStep::Flying(_));
            let told = tracer
                .end
                .filter(|(_, length)| !is_flying || tracer.flown >= *length);
            // The marks of what the server said it went through and it
            // got to; all of them once it ends.
            let reach = if told.is_some() || !is_flying {
                f32::INFINITY
            } else {
                tracer.flown
            };
            tracer.passages.retain(|(length, passage)| {
                let is_reached = *length <= reach;
                if is_reached {
                    self.mark_passage(passage, now);
                }
                !is_reached
            });
            let end = match (told, step) {
                (Some((end, _)), _) => {
                    self.mark_end(&end, now);
                    end.point
                }
                (None, ProjectileStep::Flying(projectile)) => {
                    tracer.projectile = projectile;
                    extend_path(&mut tracer.path, projectile.position);
                    return true;
                }
                (None, ProjectileStep::Stopped(impact)) => impact.point,
                (None, ProjectileStep::Expired) => tracer.projectile.position,
            };
            keep_trail(&mut self.trails, mem::take(&mut tracer.path), end, now);
            false
        });
        self.tracers = tracers;
        self.passages = passages;
        let is_recent =
            |since: Instant, time: f32| now.saturating_duration_since(since).as_secs_f32() < time;
        self.trails
            .retain(|trail| is_recent(trail.ended_at, settings.trajectory_time));
        self.marks
            .retain(|mark| is_recent(mark.made_at, settings.impact_mark_time));
        self.server_trails
            .retain(|trail| is_recent(trail.ended_at, settings.server_view_time));
        self.judged
            .retain(|judged| is_recent(judged.made_at, settings.server_view_time));
    }

    /// The lines that show the rounds in flight, each at most `length`
    /// long and never reaching behind where the round left from.
    pub(crate) fn tracers(&self, length: f32) -> impl Iterator<Item = DrawnTracer> {
        let own = self
            .own_rounds
            .iter()
            .filter(|round| round.leaves_tracer)
            .map(|round| &round.projectile);
        let others = self
            .tracers
            .iter()
            .filter(|tracer| tracer.shown_from.is_none())
            .map(|tracer| &tracer.projectile);
        own.chain(others)
            .map(move |projectile| DrawnTracer::of(projectile, length))
    }

    /// The paths of the rounds in flight, up to where each is, and of the
    /// rounds that ended lately, as the pieces of line that draw them.
    pub(crate) fn trajectories(&self) -> impl Iterator<Item = (Vec3, Vec3)> {
        let flying = self
            .own_rounds
            .iter()
            .map(|round| (&round.path, round.projectile.position))
            .chain(
                self.tracers
                    .iter()
                    .filter(|tracer| tracer.shown_from.is_none())
                    .map(|tracer| (&tracer.path, tracer.projectile.position)),
            )
            .flat_map(|(path, position)| {
                let head = path.last().copied().zip(Some(position));
                path.windows(2).map(|pair| (pair[0], pair[1])).chain(head)
            });
        flying.chain(pieces(&self.trails))
    }

    /// The paths of the client's own rounds as the server flew them, as
    /// the pieces of line that draw them.
    pub(crate) fn server_trajectories(&self) -> impl Iterator<Item = (Vec3, Vec3)> {
        pieces(&self.server_trails)
    }

    /// The characters the client's own rounds hit lately, where the server
    /// judged them.
    pub(crate) fn judged_targets(&self) -> impl Iterator<Item = &JudgedMark> {
        self.judged.iter()
    }

    /// Where rounds ended lately.
    pub(crate) fn marks(&self) -> impl Iterator<Item = &ImpactMark> {
        self.marks.iter()
    }

    /// How often the client and the server agreed on what the client's own
    /// rounds hit.
    pub(crate) fn tally(&self) -> HitTally {
        self.tally
    }

    /// How far back the server judged the latest of the client's rounds.
    pub(crate) fn compensation(&self) -> Option<&Compensation> {
        self.compensation.as_ref()
    }

    /// The latest hit of the client's own rounds.
    pub(crate) fn own_hit(&self) -> Option<&Hit> {
        self.own_hit.as_ref().map(|(hit, _)| hit)
    }

    /// The latest of the client's own rounds the server said the end of,
    /// as the server flew it.
    pub(crate) fn last_served(&self) -> Option<&ServedShot> {
        self.last_served.as_ref()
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

/// The pieces of line that draw paths.
fn pieces(trails: &VecDeque<Trail>) -> impl Iterator<Item = (Vec3, Vec3)> {
    trails
        .iter()
        .flat_map(|trail| trail.points.windows(2).map(|pair| (pair[0], pair[1])))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use coriolis_core::data::parse_record;
    use coriolis_core::math::Aabb;
    use coriolis_core::solid::{Solid, SurfacedSolid};
    use coriolis_net::ShotEvent;
    use coriolis_physics::StaticCollisionWorld;
    use coriolis_server::{BUILT_IN_SHOOTING, BUILT_IN_SURFACE_TYPES};

    use super::*;
    use crate::settings::{BUILT_IN_SETTINGS, ClientSettings};

    const OWN: CharacterId = CharacterId(0);
    const OTHER: CharacterId = CharacterId(1);
    const TARGET: CharacterId = CharacterId(16);
    const FRAME: Duration = Duration::from_millis(10);
    const STEP_SECONDS: f32 = 1.0 / 60.0;

    /// The seed the draws of the tests come from.
    const RAID_SEED: u64 = 0x5EED;

    /// How the server says a round ended on a surface nothing goes through.
    const ON_SCENERY: ShotOutcome = ShotOutcome::Scenery {
        surface: SurfaceId::DEFAULT,
        depth: 0.0,
    };

    /// Where rounds leave from, looking north.
    const EYE: Vec3 = Vec3::new(0.0, 0.0, 1.5);

    /// Where the target stands: a round fired from `EYE` reaches its torso
    /// during its second step.
    const TARGET_BOTTOM: Vec3 = Vec3::new(0.0, 20.0, 0.0);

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

    /// The same wall behind a wood panel 2 cm thick, 20 m away, which a
    /// round goes through.
    fn panel_and_wall(types: &SurfaceTypes) -> StaticCollisionWorld {
        let panel = Aabb::from_corners(Vec3::new(-5.0, 20.0, -5.0), Vec3::new(5.0, 20.02, 5.0));
        let wall = Aabb::from_corners(Vec3::new(-5.0, 50.0, -5.0), Vec3::new(5.0, 51.0, 5.0));
        let solids = [
            SurfacedSolid {
                solid: Solid::Box(panel),
                surface: Some("wood"),
            },
            SurfacedSolid::from(Solid::Box(wall)),
        ];
        StaticCollisionWorld::new(solids)
            .unwrap()
            .with_solid_surfaces(&|name| types.id_of(name).unwrap())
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

    fn end_at(shooter: CharacterId, number: u32, y: f32, outcome: ShotOutcome) -> RaidEvent {
        RaidEvent::ShotEnded(ShotEnd {
            shooter,
            shot: number,
            point: Vec3::new(0.0, y, 1.5),
            outcome,
        })
    }

    fn end(shooter: CharacterId, number: u32, outcome: ShotOutcome) -> RaidEvent {
        end_at(shooter, number, 50.0, outcome)
    }

    fn hit_in(zone: HitZone) -> Hit {
        Hit {
            target: TARGET,
            zone,
            distance: 50.0,
            flight_time: 0.06,
            speed: 840.0,
            damage: 35.0,
            crossings: 0,
            bounces: 0,
            speed_lost: 0.0,
        }
    }

    fn hit() -> Hit {
        hit_in(HitZone::Torso)
    }

    /// What the tests show shots with.
    struct Stage {
        shots: Shots,
        tuning: ShootingTuning,
        shooting: Shooting,
        surfaces: SurfaceTypes,
        wall: StaticCollisionWorld,
        settings: ShotDisplaySettings,
        start: Instant,
    }

    impl Stage {
        fn new() -> Self {
            Self {
                shots: Shots::default(),
                tuning: shooting(),
                shooting: Shooting::new(shooting()).unwrap(),
                surfaces: parse_record(BUILT_IN_SURFACE_TYPES).unwrap(),
                wall: wall(),
                settings: settings(),
                start: Instant::now(),
            }
        }

        /// The same with a wood panel before the wall.
        fn with_panel() -> Self {
            let stage = Self::new();
            Self {
                wall: panel_and_wall(&stage.surfaces),
                ..stage
            }
        }

        /// What a server says of the round `number` of `shooter`, flown
        /// through the scenery alone: that it left, what it went through
        /// and how it ended.
        fn served(&self, shooter: CharacterId, number: u32) -> Vec<RaidEvent> {
            let values = RoundValues {
                shooting: &self.tuning,
                surfaces: &self.surfaces,
                raid_seed: RAID_SEED,
            };
            let mut round = values.round(shooter, number, EYE, Vec3::new(0.0, 900.0, 0.0));
            let flight = self.tuning.flight(f32::NEG_INFINITY, &self.surfaces);
            let surroundings = Surroundings {
                world: &self.wall,
                bodies: &[],
                shooter: None,
            };
            let mut events = vec![shot(shooter, number)];
            let mut passages = Vec::new();
            let (point, outcome) = loop {
                passages.clear();
                let step =
                    step_projectile(&round, &flight, &surroundings, STEP_SECONDS, &mut passages);
                events.extend(passages.iter().map(|passage| {
                    RaidEvent::Passage(ShotPassage {
                        shooter,
                        shot: number,
                        passage: *passage,
                    })
                }));
                match step {
                    ProjectileStep::Flying(next) => round = next,
                    ProjectileStep::Stopped(impact) => {
                        let Struck::Scenery(surface) = impact.struck else {
                            panic!("nobody stands there: {impact:?}");
                        };
                        let depth = impact.depth;
                        break (impact.point, ShotOutcome::Scenery { surface, depth });
                    }
                    ProjectileStep::Expired => break (round.position, ShotOutcome::Expired),
                }
            };
            events.push(RaidEvent::ShotEnded(ShotEnd {
                shooter,
                shot: number,
                point,
                outcome,
            }));
            events
        }

        /// What each mark says its round did, oldest first.
        fn kinds(&self) -> Vec<MarkKind> {
            self.shots.marks().map(|mark| mark.kind).collect()
        }

        /// Takes an event of the server, shown at once.
        fn take(&mut self, event: RaidEvent, now: Instant) {
            let values = RoundValues {
                shooting: &self.tuning,
                surfaces: &self.surfaces,
                raid_seed: RAID_SEED,
            };
            self.shots
                .take(event, Some(OWN), Some(values), STEP_SECONDS, None, now);
        }

        /// Flies the rounds of the others up to `now`.
        fn advance(&mut self, now: Instant) {
            let values = RoundValues {
                shooting: &self.tuning,
                surfaces: &self.surfaces,
                raid_seed: RAID_SEED,
            };
            self.shots
                .advance(&values, &self.wall, &self.settings, None, now);
        }

        /// Runs one step of the client's own rounds, in which the rounds
        /// numbered `fired` leave, with or without the target in the way.
        fn step_own(&mut self, fired: &[u32], has_target: bool, marks_characters: bool) {
            let fired: Vec<Shot> = fired
                .iter()
                .map(|number| Shot {
                    number: *number,
                    moment: 0.0,
                })
                .collect();
            let zones = HitZones::placed(TARGET_BOTTOM, 1.8, 0.3, &self.tuning.hit_zones);
            let others = if has_target { &[TARGET][..] } else { &[] };
            self.shots.step_own(
                &OwnStep {
                    shots: &fired,
                    eye: EYE,
                    view: ViewAngles::default(),
                    weapon: &WeaponState::new(&self.tuning.weapon),
                    shooting: &self.shooting,
                    surfaces: &self.surfaces,
                    raid_seed: RAID_SEED,
                    shooter: OWN,
                    scenery: &self.wall,
                    others,
                    body: &|_, _| Some((TARGET_BOTTOM, zones)),
                    seconds: STEP_SECONDS,
                    marks_characters,
                },
                self.start,
            );
        }

        /// Fires one of the client's own rounds and flies it to its end.
        fn fire_own(&mut self, number: u32, has_target: bool) {
            self.step_own(&[number], has_target, true);
            for _ in 0..4 {
                self.step_own(&[], has_target, true);
            }
        }

        /// What the server says of one of the client's own rounds.
        fn judge_own(&mut self, number: u32, outcome: ShotOutcome) {
            self.take(shot(OWN, number), self.start);
            self.take(end(OWN, number, outcome), self.start);
        }

        /// Whether each mark is that of a round on a character.
        fn marks(&self) -> Vec<bool> {
            self.shots
                .marks()
                .map(|mark| mark.kind == MarkKind::Character)
                .collect()
        }

        fn tally(&self) -> (u32, u32, u32) {
            let tally = self.shots.tally();
            (tally.counted, tally.refused, tally.unannounced)
        }
    }

    #[test]
    fn a_round_is_shown_flying_until_it_meets_the_scenery() {
        let mut stage = Stage::new();
        let (start, length) = (stage.start, stage.settings.tracer_length);
        stage.advance(start);
        stage.take(shot(OTHER, 1), start);
        // Right after it left, its line is no longer than its flight.
        stage.advance(start + FRAME);
        let drawn: Vec<DrawnTracer> = stage.shots.tracers(length).collect();
        assert_eq!(drawn.len(), 1);
        assert!((drawn[0].head.y - 9.0).abs() < 0.2, "{:?}", drawn[0]);
        assert!(drawn[0].tail.y >= 0.0 && drawn[0].tail.y < drawn[0].head.y);
        // Later the line has its full length.
        stage.advance(start + FRAME * 4);
        let drawn: Vec<DrawnTracer> = stage.shots.tracers(length).collect();
        assert!((drawn[0].head.distance(drawn[0].tail) - length).abs() < 1e-3);
        // It never shows beyond the wall, even with no news of the server.
        stage.advance(start + FRAME * 8);
        assert_eq!(stage.shots.tracers(length).count(), 0);
    }

    #[test]
    fn the_round_of_another_waits_for_the_moment_the_others_are_drawn_at() {
        let mut stage = Stage::new();
        let start = stage.start;
        let (tuning, surfaces) = (stage.tuning.clone(), stage.surfaces.clone());
        let values = RoundValues {
            shooting: &tuning,
            surfaces: &surfaces,
            raid_seed: RAID_SEED,
        };
        stage.shots.take(
            shot(OTHER, 1),
            Some(OWN),
            Some(values),
            STEP_SECONDS,
            Some(10.0),
            start,
        );
        let mut advance = |displayed: f64, now: Instant| {
            let (wall, settings) = (&stage.wall, &stage.settings);
            stage
                .shots
                .advance(&values, wall, settings, Some(displayed), now);
            (
                stage.shots.tracers(1.0).count(),
                stage.shots.trajectories().count(),
            )
        };
        // The others are still drawn before the shot: nothing shows.
        assert_eq!(advance(8.0, start), (0, 0));
        assert_eq!(advance(9.9, start + FRAME), (0, 0));
        // Its shooter is now drawn firing: the round leaves, from the
        // muzzle and not from where it would be by now.
        assert_eq!(advance(10.2, start + FRAME * 2).0, 1);
        let head = stage.shots.tracers(1.0).next().unwrap().head;
        assert!((head.y - 9.0).abs() < 0.2, "{head:?}");
    }

    #[test]
    fn the_whole_path_of_a_round_stays_drawn_for_a_while_after_it_ended() {
        let mut stage = Stage::new();
        let start = stage.start;
        stage.advance(start);
        stage.take(shot(OTHER, 1), start);
        // In flight, the path goes from where the round left to where it is.
        stage.advance(start + FRAME * 3);
        let flying: Vec<(Vec3, Vec3)> = stage.shots.trajectories().collect();
        assert_eq!(flying[0].0, Vec3::new(0.0, 0.0, 1.5));
        let head = stage.shots.tracers(1.0).next().unwrap().head;
        assert_eq!(flying[flying.len() - 1].1, head);
        // The round shown flies on while the server says the real one ended
        // earlier: the path stops where the server says.
        let ended_at = start + FRAME * 5;
        stage.advance(ended_at);
        let end_point = Vec3::new(0.0, 30.0, 1.5);
        stage.take(end_at(OTHER, 1, 30.0, ShotOutcome::Hit(hit())), ended_at);
        stage.advance(ended_at);
        let path: Vec<(Vec3, Vec3)> = stage.shots.trajectories().collect();
        assert_eq!(path[0].0, Vec3::new(0.0, 0.0, 1.5));
        assert_eq!(path[path.len() - 1].1, end_point);
        // One unbroken line that only goes forwards.
        assert!(path.windows(2).all(|pair| pair[0].1 == pair[1].0));
        assert!(path.iter().all(|(from, to)| to.y > from.y));

        let stays = Duration::from_secs_f32(stage.settings.trajectory_time);
        stage.advance(ended_at + stays / 2);
        assert_eq!(stage.shots.trajectories().count(), path.len());
        stage.advance(ended_at + stays + FRAME);
        assert_eq!(stage.shots.trajectories().count(), 0);
    }

    #[test]
    fn a_round_that_stops_on_the_scenery_leaves_its_path_up_to_there() {
        let mut stage = Stage::new();
        let start = stage.start;
        stage.advance(start);
        stage.take(shot(OTHER, 1), start);
        for frame in 1..=8 {
            stage.advance(start + FRAME * frame);
        }
        assert_eq!(stage.shots.tracers(1.0).count(), 0);
        let path: Vec<(Vec3, Vec3)> = stage.shots.trajectories().collect();
        assert!((path[path.len() - 1].1.y - 50.0).abs() < 1e-2, "{path:?}");
        // The round drops on its way: the path is not a straight line.
        assert!(path[path.len() - 1].1.z < 1.5);
    }

    #[test]
    fn the_round_of_another_ends_where_the_server_said_once_it_gets_there() {
        let mut stage = Stage::new();
        let start = stage.start;
        stage.advance(start);
        stage.take(shot(OTHER, 1), start);
        // The server's word comes before the round shown is there.
        stage.take(end_at(OTHER, 1, 30.0, ShotOutcome::Hit(hit())), start);
        stage.advance(start + FRAME * 2);
        assert_eq!(
            (stage.shots.tracers(1.0).count(), stage.marks().len()),
            (1, 0)
        );
        stage.advance(start + FRAME * 4);
        assert_eq!(stage.shots.tracers(1.0).count(), 0);
        assert_eq!(stage.marks(), [true]);
        // The hits of the others are not the user's.
        assert_eq!(stage.shots.own_hit(), None);

        // A round that is not shown leaves its mark at once, unless it
        // ended in the air.
        stage.take(end(OTHER, 2, ON_SCENERY), start);
        stage.take(end(OTHER, 3, ShotOutcome::Expired), start);
        assert_eq!(stage.marks(), [true, false]);
        let later = start + Duration::from_secs_f32(stage.settings.impact_mark_time + 1.0);
        stage.advance(later);
        assert_eq!(stage.marks().len(), 0);
    }

    #[test]
    fn its_own_round_flies_at_once_and_the_server_adds_nothing_to_it() {
        let mut stage = Stage::new();
        stage.step_own(&[1], false, true);
        // Already a step of flight away, before any word of the server.
        let drawn: Vec<DrawnTracer> = stage.shots.tracers(1.0).collect();
        assert_eq!(drawn.len(), 1);
        assert!((drawn[0].head.y - 15.4).abs() < 0.2, "{:?}", drawn[0]);
        // A correction of the weapon fires the same round again: it is not
        // shown twice.
        stage.step_own(&[1], false, true);
        assert_eq!(stage.shots.tracers(1.0).count(), 1);
        for _ in 0..3 {
            stage.step_own(&[], false, true);
        }
        assert_eq!(stage.shots.tracers(1.0).count(), 0);
        assert_eq!(stage.marks(), [false]);
        let path = stage.shots.trajectories().count();
        assert!(path > 0);

        // The server then tells that round: nothing more is shown.
        stage.judge_own(1, ON_SCENERY);
        assert_eq!(stage.shots.tracers(1.0).count(), 0);
        assert_eq!(stage.marks(), [false]);
        assert_eq!(stage.shots.trajectories().count(), path);
        assert_eq!(stage.tally(), (0, 0, 0));
        assert_eq!(stage.shots.own_hit(), None);
    }

    #[test]
    fn what_its_own_rounds_hit_is_compared_with_what_the_server_counted() {
        let mut stage = Stage::new();
        // Shown hitting the torso, counted as such.
        stage.fire_own(1, true);
        assert_eq!(stage.marks(), [true]);
        assert_eq!(stage.shots.own_hit(), None);
        stage.judge_own(1, ShotOutcome::Hit(hit()));
        assert_eq!(stage.tally(), (1, 0, 0));
        assert_eq!(stage.marks(), [true]);
        assert_eq!(stage.shots.own_hit(), Some(&hit()));
        assert!(stage.shots.has_hit_within(0.25, stage.start + FRAME));
        assert!(
            !stage
                .shots
                .has_hit_within(0.25, stage.start + Duration::from_secs(1))
        );
        // Shown hitting, not counted.
        stage.fire_own(2, true);
        stage.judge_own(2, ON_SCENERY);
        assert_eq!(stage.tally(), (1, 1, 0));
        // Shown hitting the torso, counted in the head.
        stage.fire_own(3, true);
        stage.judge_own(3, ShotOutcome::Hit(hit_in(HitZone::Head)));
        assert_eq!(stage.tally(), (2, 2, 1));
        // Shown missing, counted.
        stage.fire_own(4, false);
        stage.judge_own(4, ShotOutcome::Hit(hit()));
        assert_eq!(stage.tally(), (3, 2, 2));
        // Shown hitting, but the server never fired that round: it tells
        // the next one.
        stage.fire_own(5, true);
        stage.fire_own(6, false);
        stage.judge_own(6, ON_SCENERY);
        assert_eq!(stage.tally(), (3, 3, 2));
        // A round the client never showed, counted.
        stage.judge_own(7, ShotOutcome::Hit(hit()));
        assert_eq!(stage.tally(), (4, 3, 3));
    }

    #[test]
    fn with_impacts_once_confirmed_a_hit_is_marked_by_the_server_alone() {
        let mut stage = Stage::new();
        stage.step_own(&[1], true, false);
        for _ in 0..4 {
            stage.step_own(&[], true, false);
        }
        assert_eq!(stage.shots.tracers(1.0).count(), 0);
        assert_eq!(stage.marks().len(), 0);
        stage.judge_own(1, ShotOutcome::Hit(hit()));
        assert_eq!(stage.marks(), [true]);
        assert_eq!(stage.tally(), (1, 0, 0));
    }

    #[test]
    fn what_the_server_judged_of_its_own_rounds_is_kept_for_a_while() {
        let mut stage = Stage::new();
        let start = stage.start;
        stage.fire_own(1, true);
        let compensation = Compensation {
            shot: 1,
            seconds: 0.2,
            is_cut: false,
        };
        stage.take(RaidEvent::Compensation(compensation), start);
        stage.take(shot(OWN, 1), start);
        let judged = JudgedTarget {
            shot: 1,
            target: TARGET,
            bottom: TARGET_BOTTOM,
            body_height: 1.8,
        };
        stage.take(RaidEvent::JudgedTarget(judged), start);
        stage.take(end_at(OWN, 1, 20.0, ShotOutcome::Hit(hit())), start);
        assert_eq!(stage.shots.compensation(), Some(&compensation));
        let places: Vec<Vec3> = stage
            .shots
            .judged_targets()
            .map(|judged| judged.bottom)
            .collect();
        assert_eq!(places, [TARGET_BOTTOM]);
        // The path of the server's round, from where it left to where it
        // ended.
        let path: Vec<(Vec3, Vec3)> = stage.shots.server_trajectories().collect();
        assert_eq!(path[0].0, Vec3::new(0.0, 0.0, 1.5));
        assert_eq!(path[path.len() - 1].1, Vec3::new(0.0, 20.0, 1.5));
        assert!(path.windows(2).all(|pair| pair[0].1 == pair[1].0));

        let stays = Duration::from_secs_f32(stage.settings.server_view_time);
        stage.advance(start + stays / 2);
        assert_eq!(stage.shots.judged_targets().count(), 1);
        stage.advance(start + stays + FRAME);
        assert_eq!(stage.shots.judged_targets().count(), 0);
        assert_eq!(stage.shots.server_trajectories().count(), 0);
    }

    #[test]
    fn a_notice_is_kept_for_a_while() {
        let mut shots = Shots::default();
        let start = Instant::now();
        assert_eq!(shots.notice_within(4.0, start), None);
        let notice = RaidEvent::Notice(vec![1, 2, 3]);
        shots.take(notice, Some(OWN), None, STEP_SECONDS, None, start);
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
        let mut stage = Stage::new();
        let start = stage.start;
        for number in 0..u32::try_from(MAX_MARKS + 10).unwrap() {
            stage.take(end(OTHER, number, ON_SCENERY), start);
        }
        assert_eq!(stage.marks().len(), MAX_MARKS);
        for number in 0..u32::try_from(MAX_TRACERS + 10).unwrap() {
            stage.take(shot(OTHER, number), start);
        }
        assert_eq!(stage.shots.tracers(1.0).count(), MAX_TRACERS);
        // All of them fly into the wall.
        stage.advance(start);
        stage.advance(start + FRAME * 8);
        assert_eq!(stage.shots.tracers(1.0).count(), 0);
        assert_eq!(stage.shots.trajectories().count(), MAX_TRAILS);
        // Its own rounds too, whatever is fired and judged.
        for number in 1..=u32::try_from(MAX_OWN_SHOTS + 10).unwrap() {
            stage.step_own(&[number], false, true);
            stage.take(
                RaidEvent::JudgedTarget(JudgedTarget {
                    shot: number,
                    target: TARGET,
                    bottom: TARGET_BOTTOM,
                    body_height: 1.8,
                }),
                start,
            );
        }
        assert_eq!(stage.shots.awaited.len(), MAX_OWN_SHOTS);
        assert_eq!(stage.shots.judged_targets().count(), MAX_JUDGED_TARGETS);
        // Without the shooting values nothing says which rounds show.
        let mut shots = Shots::default();
        shots.take(shot(OTHER, 1), Some(OWN), None, STEP_SECONDS, None, start);
        assert_eq!(shots.tracers(1.0).count(), 0);
    }

    #[test]
    fn the_round_of_another_goes_through_a_panel_and_marks_it_as_it_gets_there() {
        use MarkKind::{Entry, Exit, Scenery};

        let mut stage = Stage::with_panel();
        let (start, length) = (stage.start, stage.settings.tracer_length);
        stage.advance(start);
        // The server says all of it before the round shown has left.
        for event in stage.served(OTHER, 1) {
            stage.take(event, start);
        }
        // Some 9 m flown: the panel is 20 m away.
        stage.advance(start + FRAME);
        assert_eq!(stage.kinds(), []);
        // Past the panel, it shows where it went in and where it came out,
        // and flies on.
        stage.advance(start + FRAME * 3);
        assert_eq!(stage.kinds(), [Entry, Exit]);
        assert_eq!(stage.shots.tracers(length).count(), 1);
        let marks: Vec<Vec3> = stage.shots.marks().map(|mark| mark.point).collect();
        assert!((marks[0].y - 20.0).abs() < 1e-3, "{marks:?}");
        assert!((marks[1].y - 20.02).abs() < 1e-3, "{marks:?}");
        // Then the wall stops it, and its whole path stays, through the
        // panel.
        stage.advance(start + FRAME * 8);
        assert_eq!(stage.kinds(), [Entry, Exit, Scenery]);
        assert_eq!(stage.shots.tracers(length).count(), 0);
        let path: Vec<(Vec3, Vec3)> = stage.shots.trajectories().collect();
        let is_through_the_panel = |(from, to): &(Vec3, Vec3)| {
            from.distance(marks[0]) < 1e-3 && to.distance(marks[1]) < 1e-3
        };
        assert!(path.iter().any(is_through_the_panel), "{path:?}");
        let (_, end) = path[path.len() - 1];
        assert!((end.y - 50.0).abs() < 1e-3, "{end:?}");
    }

    #[test]
    fn a_round_that_is_not_shown_flying_leaves_its_marks_as_the_server_tells_them() {
        use MarkKind::{Entry, Exit, Scenery};

        let mut stage = Stage::with_panel();
        // Every other round leaves a tracer, and round 1 is not one.
        stage.tuning.weapon.tracer_interval = 2;
        let start = stage.start;
        for event in stage.served(OTHER, 1) {
            stage.take(event, start);
        }
        assert_eq!(stage.kinds(), [Entry, Exit, Scenery]);
    }

    #[test]
    fn what_its_own_rounds_go_through_is_marked_at_once_and_compared_with_the_servers() {
        use MarkKind::{Entry, Exit, Scenery};

        let mut stage = Stage::with_panel();
        let start = stage.start;
        // The client's round goes through the panel and stops on the wall
        // without waiting for anybody.
        stage.fire_own(1, false);
        assert_eq!(stage.kinds(), [Entry, Exit, Scenery]);
        // The server says the same: nothing is marked twice, nothing is
        // counted, and its word is kept for the panel.
        for event in stage.served(OWN, 1) {
            stage.take(event, start);
        }
        assert_eq!(stage.kinds(), [Entry, Exit, Scenery]);
        assert_eq!(stage.shots.tally().differing, 0);
        let served = stage.shots.last_served().unwrap();
        assert_eq!(served.passages.len(), 1);
        assert!(matches!(served.end.outcome, ShotOutcome::Scenery { .. }));
        // Its path goes through the panel in two legs.
        let path: Vec<(Vec3, Vec3)> = stage.shots.server_trajectories().collect();
        assert!(path.iter().any(|(_, to)| (to.y - 20.0).abs() < 1e-3));
        assert!(path.iter().any(|(from, _)| (from.y - 20.02).abs() < 1e-3));

        // A server whose round met no panel on its way to the wall.
        stage.fire_own(2, false);
        stage.judge_own(2, ON_SCENERY);
        assert_eq!(stage.shots.tally().differing, 1);

        // A server whose round bounced where the client's went through.
        stage.fire_own(3, false);
        for mut event in stage.served(OWN, 3) {
            if let RaidEvent::Passage(passed) = &mut event {
                passed.passage.kind = PassageKind::Bounced { angle: 0.1 };
            }
            stage.take(event, start);
        }
        assert_eq!(stage.shots.tally().differing, 2);

        // A round only one of the two stopped on a character went through
        // less for that alone: the two counters of hits say it.
        stage.fire_own(4, true);
        for event in stage.served(OWN, 4) {
            stage.take(event, start);
        }
        let tally = stage.shots.tally();
        assert_eq!((tally.differing, tally.refused), (2, 1));
    }

    #[test]
    fn the_path_of_the_server_is_flown_again_leg_by_leg_through_a_bounce() {
        let ballistics = shooting().ballistics();
        let bounce = Vec3::new(0.0, 20.0, 1.5);
        let passage = Passage {
            kind: PassageKind::Bounced { angle: 0.2 },
            surface: SurfaceId::DEFAULT,
            entry: bounce,
            exit: bounce,
            speed_in: 880.0,
            velocity_out: Vec3::new(0.0, 0.0, 600.0),
        };
        let end = Vec3::new(0.0, 20.0, 31.5);
        let path = flown_path(
            EYE,
            Vec3::new(0.0, 900.0, 0.0),
            &[passage],
            end,
            ballistics,
            STEP_SECONDS,
        );
        assert_eq!(path[0], EYE);
        assert_eq!(path[path.len() - 1], end);
        let turn = path.iter().position(|point| *point == bounce).unwrap();
        // Northwards to the bounce, then straight up from it.
        assert!(
            path[..turn]
                .iter()
                .all(|point| point.y < 20.0 && point.z < 1.6)
        );
        assert!(
            path[turn..]
                .iter()
                .all(|point| (point.y - 20.0).abs() < 1e-3)
        );
        assert!(path[turn..].windows(2).all(|pair| pair[1].z >= pair[0].z));
    }

    #[test]
    fn a_path_is_cut_where_it_passes_nearest_to_the_end_even_after_a_bounce() {
        let start = Instant::now();
        // Northwards, then back over the shooter after a bounce.
        let points = vec![
            Vec3::ZERO,
            Vec3::new(0.0, 10.0, 0.0),
            Vec3::new(0.0, 2.0, 1.0),
            Vec3::new(0.0, -5.0, 2.0),
        ];
        let end = Vec3::new(0.0, 0.0, 9.0 / 7.0);
        let mut trails = VecDeque::new();
        keep_trail(&mut trails, points.clone(), end, start);
        assert_eq!(trails[0].points, [points[0], points[1], points[2], end]);

        // A round that had not got to its end yet keeps all of its path.
        let mut trails = VecDeque::new();
        let beyond = Vec3::new(0.0, -12.0, 3.0);
        keep_trail(&mut trails, points.clone(), beyond, start);
        assert_eq!(trails[0].points.len(), points.len() + 1);
    }
}
