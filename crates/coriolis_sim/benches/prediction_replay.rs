//! Cost of one correction of a predicted character: restarting from the
//! server's state and replaying the intents it has not applied yet, with
//! the real collision queries, among the other players of a full raid.

#![expect(
    clippy::unwrap_used,
    reason = "a benchmark that cannot be prepared should fail"
)]
use std::hint::black_box;
use std::path::Path;

use coriolis_core::data::load_record;
use coriolis_core::math::Vec3;
use coriolis_physics::StaticCollisionWorld;
use coriolis_samples::TestGround;
use coriolis_sim::character::{CharacterState, MovementIntent, step_character};
use coriolis_sim::collision::PlacedCapsule;
use coriolis_sim::prediction::PredictionHistory;
use coriolis_sim::{DEFAULT_STEPS_PER_SECOND, FixedStepClock, MovementTuning};
use criterion::{BatchSize, Criterion, criterion_group, criterion_main};

/// Where the character starts, on the open ground west of the room.
const START: Vec3 = Vec3::new(-12.0, 0.0, 0.0);

/// Number of steps replayed: what a client is ahead of its server by at a
/// ping of 300 ms.
const REPLAYED_STEPS: usize = 20;

/// Number of other players: a full raid of 16 less the character itself.
const OTHER_PLAYERS: u8 = 15;

/// Radius of the ring the other players stand on around the start, in
/// metres: close enough for the character to walk into one.
const RING_RADIUS: f32 = 2.0;

/// How far the server's state is from the predicted one, in metres.
const PREDICTION_ERROR: f32 = 0.1;

fn prediction_replay(criterion: &mut Criterion) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/movement.ron");
    let tuning: MovementTuning = load_record(&path).unwrap();
    let world = StaticCollisionWorld::new(TestGround::generate().solids()).unwrap();
    let seconds = FixedStepClock::new(DEFAULT_STEPS_PER_SECOND)
        .step()
        .as_secs_f32();
    let start = CharacterState::standing_at(START);
    let others: Vec<PlacedCapsule> = (0..OTHER_PLAYERS)
        .map(|index| {
            let angle = std::f32::consts::TAU * f32::from(index) / f32::from(OTHER_PLAYERS);
            PlacedCapsule {
                capsule: start.capsule(&tuning),
                bottom: START + Vec3::new(angle.cos(), angle.sin(), 0.0) * RING_RADIUS,
            }
        })
        .collect();
    let step = |state: &CharacterState, intent: &MovementIntent| {
        step_character(state, intent, &tuning, &world, &others, seconds).state
    };
    let walking = MovementIntent {
        forward: 1.0,
        ..MovementIntent::default()
    };

    let mut history = PredictionHistory::new(0, start, REPLAYED_STEPS);
    for _ in 0..REPLAYED_STEPS {
        history.predict(walking, step);
    }
    let mut server = start;
    server.position.x += PREDICTION_ERROR;

    criterion.bench_function(
        "prediction replay of 20 steps among 15 players",
        |bencher| {
            bencher.iter_batched(
                || history.clone(),
                |mut history| history.reconcile(0, black_box(&server), step),
                BatchSize::SmallInput,
            );
        },
    );
}

criterion_group!(benches, prediction_replay);
criterion_main!(benches);
