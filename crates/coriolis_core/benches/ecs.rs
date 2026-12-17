//! Cost of the entity-component store on the operations a simulation step
//! is made of, at the scale of a busy raid.

use std::hint::black_box;

use coriolis_core::ecs::{Component, DenseStorage, Schedule, World};
use criterion::{Criterion, criterion_group, criterion_main};

/// Number of entities in the measured world: players, NPCs and projectiles
/// of a raid, generously counted.
const ENTITY_COUNT: usize = 1000;

/// Duration of one simulation step, in seconds.
const STEP_SECONDS: f32 = 1.0 / 60.0;

struct Position([f32; 3]);

impl Component for Position {
    type Storage = DenseStorage<Self>;
}

struct Velocity([f32; 3]);

impl Component for Velocity {
    type Storage = DenseStorage<Self>;
}

/// A world where every entity has a position and one in two has a velocity.
fn populated() -> World {
    let mut world = World::new();
    for index in 0..ENTITY_COUNT {
        let entity = world.spawn();
        world.insert(entity, Position([0.0; 3]));
        if index % 2 == 0 {
            world.insert(entity, Velocity([1.0, 2.0, 3.0]));
        }
    }
    world
}

/// Moves every entity that has a velocity.
fn advance(world: &mut World, seconds: &mut f32) {
    for entity in world.entities_with::<Velocity>() {
        let Some(velocity) = world.get::<Velocity>(entity).map(|velocity| velocity.0) else {
            continue;
        };
        if let Some(position) = world.get_mut::<Position>(entity) {
            for (coordinate, speed) in position.0.iter_mut().zip(velocity) {
                *coordinate += speed * *seconds;
            }
        }
    }
}

fn ecs(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("ecs");
    group.bench_function("spawn entities with two components", |bencher| {
        bencher.iter(populated);
    });
    group.bench_function("read one component of every entity", |bencher| {
        let world = populated();
        bencher.iter(|| {
            world
                .iter::<Position>()
                .map(|(_, position)| position.0[0])
                .sum::<f32>()
        });
    });
    group.bench_function("run a system over two components", |bencher| {
        let mut world = populated();
        let schedule = Schedule::new().with("advance", advance);
        let mut seconds = STEP_SECONDS;
        bencher.iter(|| schedule.run(black_box(&mut world), &mut seconds));
    });
    group.bench_function("remove and recreate every entity", |bencher| {
        let mut world = populated();
        bencher.iter(|| {
            for entity in world.entities_with::<Position>() {
                world.despawn(entity);
            }
            for _ in 0..ENTITY_COUNT {
                let entity = world.spawn();
                world.insert(entity, Position([0.0; 3]));
            }
        });
    });
    group.finish();
}

criterion_group!(benches, ecs);
criterion_main!(benches);
