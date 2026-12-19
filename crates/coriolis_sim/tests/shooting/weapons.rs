//! The weapon: fire modes, rate of fire, what stops it firing, and where
//! its shots leave from.

use coriolis_core::math::{Aabb, Vec3, ViewAngles};
use coriolis_core::solid::Solid;
use coriolis_physics::StaticCollisionWorld;
use coriolis_sim::character::{CharacterState, MovementIntent, step_character};
use coriolis_sim::hit_zones::HitZone;
use coriolis_sim::projectile::{Struck, Surroundings};
use coriolis_sim::surface::SurfaceId;
use coriolis_sim::weapon::{Shot, WeaponState, aim, launch, step_weapon};
use coriolis_sim::{FireMode, WeaponTuning};

use crate::common::{
    STEP, assert_near, body_at, open_ground, shipped_movement, shipped_shooting, shooting_with,
};

/// The trigger held.
fn firing() -> MovementIntent {
    MovementIntent {
        fire: true,
        ..MovementIntent::default()
    }
}

/// A weapon being fired step by step.
struct Bench {
    tuning: WeaponTuning,
    state: WeaponState,
    /// Every round fired, with the number of the step it left in.
    shots: Vec<(usize, Shot)>,
    steps: usize,
}

impl Bench {
    fn new(tuning: WeaponTuning) -> Self {
        Self {
            state: WeaponState::new(&tuning),
            tuning,
            shots: Vec::new(),
            steps: 0,
        }
    }

    /// The shipped weapon set on a fire mode.
    fn in_mode(mode: FireMode) -> Self {
        let mut bench = Self::new(shipped_shooting().weapon);
        while bench.mode() != mode {
            bench.step(&MovementIntent {
                cycle_fire_mode: true,
                ..MovementIntent::default()
            });
        }
        bench
    }

    fn mode(&self) -> FireMode {
        self.tuning.fire_mode(self.state.fire_mode_index()).unwrap()
    }

    fn step(&mut self, intent: &MovementIntent) {
        self.step_if(intent, true);
    }

    fn step_if(&mut self, intent: &MovementIntent, may_fire: bool) {
        let step = step_weapon(&self.state, intent, may_fire, &self.tuning, STEP);
        self.state = step.state;
        self.shots
            .extend(step.shots.into_iter().map(|shot| (self.steps, shot)));
        self.steps += 1;
    }

    fn run(&mut self, intent: &MovementIntent, steps: usize) {
        for _ in 0..steps {
            self.step(intent);
        }
    }

    /// When each round left, in seconds from the first step.
    fn times(&self) -> Vec<f64> {
        self.shots
            .iter()
            .map(|(step, shot)| {
                (f64::from(u32::try_from(*step).unwrap()) + f64::from(shot.moment))
                    * f64::from(STEP)
            })
            .collect()
    }
}

#[test]
fn single_shot_fires_once_per_pull_of_the_trigger() {
    let mut bench = Bench::in_mode(FireMode::Single);
    bench.run(&firing(), 60);
    assert_eq!(bench.shots.len(), 1);
    bench.run(&MovementIntent::default(), 10);
    bench.run(&firing(), 60);
    assert_eq!(bench.shots.len(), 2);
    assert_eq!(bench.shots[1].1.number, 2);
    assert_eq!(bench.state.shots_fired(), 2);
}

#[test]
fn automatic_fires_at_the_exact_rate_on_average_even_when_it_does_not_divide_a_step() {
    for rounds_per_minute in ["600.0", "700.0", "847.0", "3600.0", "7200.0"] {
        let shooting = shooting_with(
            "rounds_per_minute: 600.0",
            &format!("rounds_per_minute: {rounds_per_minute}"),
        );
        let mut bench = Bench::new(shooting.tuning().weapon.clone());
        bench.run(
            &MovementIntent {
                cycle_fire_mode: true,
                ..MovementIntent::default()
            },
            2,
        );
        assert_eq!(bench.mode(), FireMode::Automatic);
        // One minute of fire.
        bench.run(&firing(), 3600);
        let expected: f32 = rounds_per_minute.parse().unwrap();
        #[expect(
            clippy::cast_precision_loss,
            reason = "a few thousand rounds are counted exactly"
        )]
        let fired = bench.shots.len() as f32;
        assert!(
            (fired - expected).abs() <= 1.0,
            "{fired} rounds at {expected}"
        );
        // Rounds are evenly spaced, whatever part of a step they fall in.
        let interval = f64::from(bench.tuning.shot_interval());
        for pair in bench.times().windows(2) {
            assert!(
                (pair[1] - pair[0] - interval).abs() < 1e-4,
                "{} at {expected}",
                pair[1] - pair[0]
            );
        }
        for (_, shot) in &bench.shots {
            assert!((0.0..1.0).contains(&shot.moment));
        }
    }
}

#[test]
fn a_burst_that_started_finishes_after_the_trigger_is_released() {
    let mut bench = Bench::in_mode(FireMode::Burst(3));
    bench.step(&firing());
    bench.run(&MovementIntent::default(), 60);
    assert_eq!(bench.shots.len(), 3);
    let times = bench.times();
    let interval = f64::from(bench.tuning.shot_interval());
    assert!((times[2] - times[0] - 2.0 * interval).abs() < 1e-4);

    // Holding the trigger does not start another burst; pulling it again
    // does.
    bench.run(&firing(), 120);
    assert_eq!(bench.shots.len(), 6);
    bench.step(&MovementIntent::default());
    bench.run(&firing(), 120);
    assert_eq!(bench.shots.len(), 9);
}

#[test]
fn the_mode_key_cycles_through_the_modes_of_the_weapon() {
    let mut bench = Bench::new(shipped_shooting().weapon);
    let press = MovementIntent {
        cycle_fire_mode: true,
        ..MovementIntent::default()
    };
    let mut seen = vec![bench.mode()];
    for _ in 0..3 {
        bench.step(&press);
        bench.step(&MovementIntent::default());
        seen.push(bench.mode());
    }
    assert_eq!(
        seen,
        [
            FireMode::Single,
            FireMode::Burst(3),
            FireMode::Automatic,
            FireMode::Single
        ]
    );
}

#[test]
fn pulling_the_trigger_faster_does_not_fire_faster_than_the_weapon() {
    // One second of a trigger pulled and released at every other step, in
    // each mode: thirty pulls a second against ten rounds a second.
    for mode in [FireMode::Single, FireMode::Burst(3), FireMode::Automatic] {
        let mut bench = Bench::in_mode(mode);
        for step in 0..60 {
            let intent = if step % 2 == 0 {
                firing()
            } else {
                MovementIntent::default()
            };
            bench.step(&intent);
        }
        assert!(bench.shots.len() <= 11, "{} in {mode}", bench.shots.len());
        let interval = f64::from(bench.tuning.shot_interval());
        for pair in bench.times().windows(2) {
            assert!(pair[1] - pair[0] > interval - 1e-4);
        }
    }
}

#[test]
fn a_weapon_that_may_not_fire_does_not_and_a_burst_is_cut_short() {
    let mut bench = Bench::in_mode(FireMode::Automatic);
    for _ in 0..30 {
        bench.step_if(&firing(), false);
    }
    assert!(bench.shots.is_empty());
    // The trigger is still held when firing becomes possible again.
    bench.run(&firing(), 6);
    assert_eq!(bench.shots.len(), 1);

    let mut burst = Bench::in_mode(FireMode::Burst(3));
    burst.step(&firing());
    burst.step_if(&MovementIntent::default(), false);
    burst.run(&MovementIntent::default(), 60);
    assert_eq!(burst.shots.len(), 1);
}

/// A floor and a low wall, 1 m tall, whose near face is at Y = 0.5.
fn ground_with_a_low_wall() -> StaticCollisionWorld {
    let floor = Aabb::from_corners(Vec3::new(-20.0, -20.0, -1.0), Vec3::new(20.0, 20.0, 0.0));
    let wall = Aabb::from_corners(Vec3::new(-5.0, 0.5, 0.0), Vec3::new(5.0, 1.5, 1.0));
    StaticCollisionWorld::new([Solid::Box(floor), Solid::Box(wall)]).unwrap()
}

#[test]
fn the_weapon_does_not_fire_while_sprinting_or_vaulting_unless_its_values_say_so() {
    let movement = shipped_movement();
    let weapon = shipped_shooting().weapon;
    let world = ground_with_a_low_wall();
    let standing = CharacterState::standing_at(Vec3::ZERO);
    let walking = MovementIntent {
        forward: 1.0,
        ..firing()
    };
    let sprinting = MovementIntent {
        sprint: true,
        ..walking
    };
    assert!(weapon.fires_for(&standing, &walking));
    assert!(!weapon.fires_for(&standing, &sprinting));
    // The sprint key held while walking backwards is not a sprint.
    let backwards = MovementIntent {
        forward: -1.0,
        ..sprinting
    };
    assert!(weapon.fires_for(&standing, &backwards));

    let jump = MovementIntent {
        jump: true,
        ..walking
    };
    let vaulting = step_character(&standing, &jump, &movement, &world, &[], STEP).state;
    assert!(vaulting.is_vaulting());
    assert!(!weapon.fires_for(&vaulting, &firing()));

    let permissive = shooting_with(
        "fires_while_sprinting: false",
        "fires_while_sprinting: true",
    );
    assert!(permissive.tuning().weapon.fires_for(&standing, &sprinting));
    let permissive = shooting_with("fires_while_vaulting: false", "fires_while_vaulting: true");
    assert!(permissive.tuning().weapon.fires_for(&vaulting, &firing()));
}

#[test]
fn the_muzzle_is_placed_from_the_eye_and_zero_offsets_give_a_shot_from_the_eye() {
    let weapon = shipped_shooting().weapon;
    let eye = Vec3::new(3.0, -2.0, 1.7);
    // Looking along +Y: right is +X, up is +Z.
    let level = aim(eye, ViewAngles::default(), &weapon, 0.0, [0.0; 2]);
    assert!(
        level
            .muzzle
            .abs_diff_eq(eye + Vec3::new(0.05, 0.40, -0.10), 1e-6)
    );
    assert!(level.direction.abs_diff_eq(Vec3::Y, 1e-6));
    // Looking elsewhere, the muzzle turns with the view.
    let view = ViewAngles::new(1.0, 0.4);
    let turned = aim(eye, view, &weapon, 0.0, [0.0; 2]);
    assert_near((turned.muzzle - eye).dot(view.forward()), 0.40, 1e-5);
    assert_near((turned.muzzle - eye).dot(view.right()), 0.05, 1e-5);
    assert!(turned.direction.abs_diff_eq(view.forward(), 1e-6));

    let from_the_eye = shooting_with(
        "muzzle: (down: 0.10, right: 0.05, forward: 0.40)",
        "muzzle: (down: 0.0, right: 0.0, forward: 0.0)",
    );
    let aim = aim(eye, view, &from_the_eye.tuning().weapon, 0.0, [0.0; 2]);
    assert_eq!(aim.muzzle, eye);
}

#[test]
fn what_stands_between_the_eye_and_the_muzzle_takes_the_bullet() {
    let weapon = shipped_shooting().weapon;
    let world = ground_with_a_low_wall();
    // Crouched behind the low wall, the eye just above it and the muzzle,
    // 10 cm lower, behind it: the view is clear, the barrel is not.
    let eye = Vec3::new(0.0, 0.3, 1.05);
    let aim_over_wall = aim(eye, ViewAngles::default(), &weapon, 0.0, [0.0; 2]);
    let surroundings = Surroundings {
        world: &world,
        bodies: &[],
        shooter: None,
    };
    let blocked = launch(&aim_over_wall, 900.0, &surroundings);
    let obstruction = blocked.obstruction.unwrap();
    assert_eq!(obstruction.struck, Struck::Scenery(SurfaceId::DEFAULT));
    assert_near(obstruction.point.y, 0.5, 1e-3);
    assert_eq!(blocked.projectile.origin, eye);

    // Standing clear of the wall: the bullet leaves from the muzzle.
    let clear = Vec3::new(0.0, -3.0, 1.7);
    let aim_clear = aim(clear, ViewAngles::default(), &weapon, 0.0, [0.0; 2]);
    let free = launch(&aim_clear, 900.0, &surroundings);
    assert_eq!(free.obstruction, None);
    assert_eq!(free.projectile.origin, aim_clear.muzzle);
    assert!(free.projectile.velocity.abs_diff_eq(Vec3::Y * 900.0, 1e-3));

    // Another character pressed against the shooter takes it too, but the
    // shooter itself does not.
    let open = open_ground();
    let bodies = [body_at(0.0, -3.0), body_at(0.0, -2.7)];
    let crowded = Surroundings {
        world: &open,
        bodies: &bodies,
        shooter: Some(0),
    };
    let chest = Vec3::new(0.0, -3.0, 1.4);
    let aim_chest = aim(chest, ViewAngles::default(), &weapon, 0.0, [0.0; 2]);
    let obstruction = launch(&aim_chest, 900.0, &crowded).obstruction.unwrap();
    assert_eq!(
        obstruction.struck,
        Struck::Body {
            index: 1,
            zone: HitZone::Torso
        }
    );
}

/// Numbers from 0 to 1 that cover a cone of spread: its axis, its edge, and
/// every way around it.
const SAMPLES: [f32; 7] = [0.0, 0.1, 0.25, 0.5, 0.75, 0.9, 0.999];

#[test]
fn no_spread_gives_identical_shots_and_a_spread_stays_inside_its_cone() {
    let eye = Vec3::new(0.0, 0.0, 1.7);
    let view = ViewAngles::new(-0.7, 0.2);

    let exact = shipped_shooting().weapon;
    let reference = aim(eye, view, &exact, 0.0, [0.0; 2]);
    for off_axis in SAMPLES {
        for around in SAMPLES {
            assert_eq!(aim(eye, view, &exact, 0.0, [off_axis, around]), reference);
        }
    }

    let scattered = shooting_with("spread_degrees: 0.0", "spread_degrees: 2.0");
    let weapon = &scattered.tuning().weapon;
    let mut widest: f32 = 0.0;
    for off_axis in SAMPLES {
        for around in SAMPLES {
            let direction = aim(eye, view, weapon, 0.0, [off_axis, around]).direction;
            assert_near(direction.length(), 1.0, 1e-5);
            let angle = direction.angle_between(reference.direction);
            assert!(angle <= weapon.spread() + 1e-4, "{angle}");
            widest = widest.max(angle);
        }
    }
    assert!(widest > weapon.spread() * 0.99, "{widest}");
}
