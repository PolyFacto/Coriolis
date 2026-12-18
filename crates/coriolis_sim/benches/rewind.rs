//! Cost of finding sixteen characters where they were a moment ago, for
//! one step of one projectile: what lag compensation adds to each round in
//! flight on a full server.

#![expect(
    clippy::unwrap_used,
    reason = "a benchmark that cannot be prepared should fail"
)]

use std::hint::black_box;
use std::path::Path;

use coriolis_core::data::load_record;
use coriolis_core::math::Vec3;
use coriolis_sim::character::CharacterState;
use coriolis_sim::hit_zones::HitZones;
use coriolis_sim::projectile::Projectile;
use coriolis_sim::rewind::StateHistory;
use coriolis_sim::{DEFAULT_STEPS_PER_SECOND, FixedStepClock, MovementTuning, ShootingTuning};
use criterion::{Criterion, criterion_group, criterion_main};

/// Number of characters looked up: a full raid.
const CHARACTER_COUNT: u8 = 16;

/// Number of steps each character remembers: a rewind of 350 ms and the
/// margin a server keeps.
const REMEMBERED_STEPS: u32 = 23;

/// How far back the characters are looked up, in steps, between two of
/// them: what a ping of 150 ms asks for.
const REWIND_STEPS: f32 = 18.4;

/// Distance between two characters, in metres, and how far each runs
/// during a step.
const CHARACTER_SPACING: f32 = 6.0;
const RUN_PER_STEP: f32 = 0.11;

/// Height and speed of the projectile, which flies along the row.
const FLIGHT_HEIGHT: f32 = 1.4;
const MUZZLE_SPEED: f32 = 900.0;

fn data_file<T: coriolis_core::data::Record>(name: &str) -> T {
    load_record(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../data")
            .join(name),
    )
    .unwrap()
}

fn rewind(criterion: &mut Criterion) {
    let movement: MovementTuning = data_file("movement.ron");
    let shooting: ShootingTuning = data_file("shooting.ron");
    let seconds = FixedStepClock::new(DEFAULT_STEPS_PER_SECOND)
        .step()
        .as_secs_f32();
    let capacity = usize::try_from(REMEMBERED_STEPS).unwrap();
    let histories: Vec<StateHistory> = (0..CHARACTER_COUNT)
        .map(|index| {
            let mut history = StateHistory::new(capacity);
            for step in 0..REMEMBERED_STEPS {
                let across = RUN_PER_STEP * f32::from(u8::try_from(step).unwrap());
                let along = CHARACTER_SPACING * f32::from(index + 1);
                let state = CharacterState::standing_at(Vec3::new(across, along, 0.0));
                history.record(step, 0, state);
            }
            history
        })
        .collect();
    let projectile = Projectile::fired(Vec3::new(0.0, 0.0, FLIGHT_HEIGHT), Vec3::Y * MUZZLE_SPEED);
    let mut bodies: Vec<HitZones> = Vec::with_capacity(histories.len());

    criterion.bench_function("rewind 16 characters for one projectile step", |bencher| {
        bencher.iter(|| {
            bodies.clear();
            for history in &histories {
                // As a server does: where the character was at the end of
                // the step, then where it was when the projectile went by.
                let Some(body) = history.body(black_box(REWIND_STEPS), &movement) else {
                    continue;
                };
                let earlier = projectile.passing(body.bottom, seconds).time_left;
                if let Some(body) = history.body(REWIND_STEPS + earlier / seconds, &movement) {
                    bodies.push(HitZones::placed(
                        body.bottom,
                        body.body_height,
                        movement.stances.radius,
                        &shooting.hit_zones,
                    ));
                }
            }
            black_box(bodies.len())
        });
    });
}

criterion_group!(benches, rewind);
criterion_main!(benches);
