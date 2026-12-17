//! The local player's character and the first-person view drawn from it.

use coriolis_core::math::{Vec3, ViewAngles, WORLD_UP};
use coriolis_samples::StartPoint;
use coriolis_sim::MovementTuning;
use coriolis_sim::character::{CharacterState, Locomotion, MovementIntent, step_character};
use coriolis_sim::collision::CollisionWorld;

use crate::input::turned_by_mouse;

/// What is drawn of the character after a simulation step.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Drawn {
    /// Lowest point of the character's volume.
    bottom: Vec3,
    /// Where the scene is seen from.
    eye: Vec3,
}

/// The character the user plays, with the view that follows it.
///
/// The character advances in fixed simulation steps and is blended between
/// the last two steps for drawing; the view angles follow the mouse directly.
/// On stairs the character rises a whole step at once: the eye catches up
/// over a short time instead, so the view does not jolt.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Player {
    start: StartPoint,
    state: CharacterState,
    view: ViewAngles,
    /// How far above its real place the eye is drawn, in metres; negative
    /// when it is drawn below.
    eye_lag: f32,
    previous: Drawn,
    current: Drawn,
}

impl Player {
    /// A character standing still at `start`.
    pub(crate) fn new(start: StartPoint, tuning: &MovementTuning) -> Self {
        let state = CharacterState::standing_at(start.position);
        let drawn = Drawn {
            bottom: state.position,
            eye: state.eye_position(tuning),
        };
        Self {
            start,
            state,
            view: start.angles,
            eye_lag: 0.0,
            previous: drawn,
            current: drawn,
        }
    }

    /// Puts the character back where it started, standing still.
    pub(crate) fn return_to_start(&mut self, tuning: &MovementTuning) {
        *self = Self::new(self.start, tuning);
    }

    /// Turns the view by a mouse movement.
    pub(crate) fn look(&mut self, mouse_delta: (f32, f32), sensitivity: f32) {
        self.view = turned_by_mouse(self.view, mouse_delta, sensitivity);
    }

    /// Advances the character by one simulation step of `seconds`.
    ///
    /// `step_smoothing_time` is the time the eye takes to catch up with about
    /// two thirds of a stair step.
    pub(crate) fn step(
        &mut self,
        intent: &MovementIntent,
        tuning: &MovementTuning,
        world: &dyn CollisionWorld,
        seconds: f32,
        step_smoothing_time: f32,
    ) {
        let next = step_character(&self.state, intent, tuning, world, seconds).state;
        let stays_on_the_ground = self.state.locomotion == Locomotion::Grounded
            && next.locomotion == Locomotion::Grounded;
        if stays_on_the_ground {
            self.eye_lag -= next.position.z - self.state.position.z;
        }
        // The eye never trails by more than the tallest step that is walked
        // over, so a long climb cannot leave it far behind.
        let most = tuning.ground.step_height;
        self.eye_lag = (self.eye_lag * (-seconds / step_smoothing_time).exp()).clamp(-most, most);
        self.state = next;
        self.previous = self.current;
        self.current = Drawn {
            bottom: next.position,
            eye: next.eye_position(tuning) + WORLD_UP * self.eye_lag,
        };
    }

    /// Whether the character fell below `height`.
    pub(crate) fn is_below(&self, height: f32) -> bool {
        self.state.position.z < height
    }

    /// The character as the simulation sees it.
    pub(crate) fn state(&self) -> &CharacterState {
        &self.state
    }

    /// Direction the user looks in.
    pub(crate) fn view(&self) -> ViewAngles {
        self.view
    }

    /// Where to draw the scene from, `interpolation` of the way from the
    /// previous step (0) to the latest one (1).
    pub(crate) fn eye_at(&self, interpolation: f32) -> Vec3 {
        self.previous.eye.lerp(self.current.eye, interpolation)
    }

    /// Lowest point of the character's volume, blended like [`Self::eye_at`].
    pub(crate) fn bottom_at(&self, interpolation: f32) -> Vec3 {
        self.previous
            .bottom
            .lerp(self.current.bottom, interpolation)
    }
}

#[cfg(test)]
mod tests {
    use coriolis_core::data::parse_record;
    use coriolis_core::math::Aabb;
    use coriolis_core::solid::Solid;
    use coriolis_physics::StaticCollisionWorld;

    use super::*;
    use crate::app::BUILT_IN_MOVEMENT;

    const STEP: f32 = 1.0 / 60.0;
    const SMOOTHING_TIME: f32 = 0.08;
    const STAIR_HEIGHT: f32 = 0.2;
    const TOLERANCE: f32 = 0.01;

    fn tuning() -> MovementTuning {
        parse_record(BUILT_IN_MOVEMENT).unwrap()
    }

    /// A floor with one stair step across the way north of the origin.
    fn world() -> StaticCollisionWorld {
        let floor = Aabb::from_corners(Vec3::new(-10.0, -10.0, -1.0), Vec3::new(10.0, 10.0, 0.0));
        let stair = Aabb::from_corners(
            Vec3::new(-10.0, 2.0, 0.0),
            Vec3::new(10.0, 10.0, STAIR_HEIGHT),
        );
        StaticCollisionWorld::new([Solid::Box(floor), Solid::Box(stair)]).unwrap()
    }

    fn start() -> StartPoint {
        StartPoint {
            position: Vec3::ZERO,
            angles: ViewAngles::default(),
        }
    }

    fn walking_north() -> MovementIntent {
        MovementIntent {
            forward: 1.0,
            ..MovementIntent::default()
        }
    }

    #[test]
    fn the_view_rises_smoothly_when_the_character_climbs_a_step() {
        let (tuning, world) = (tuning(), world());
        let mut player = Player::new(start(), &tuning);
        let (mut largest_jump, mut largest_eye_rise) = (0.0_f32, 0.0_f32);
        for _ in 0..90 {
            let (bottom, eye) = (player.bottom_at(1.0), player.eye_at(1.0));
            player.step(&walking_north(), &tuning, &world, STEP, SMOOTHING_TIME);
            largest_jump = largest_jump.max(player.bottom_at(1.0).z - bottom.z);
            largest_eye_rise = largest_eye_rise.max(player.eye_at(1.0).z - eye.z);
        }
        assert!(largest_jump > 0.0);
        assert!(largest_eye_rise < largest_jump / 2.0);
        let settled = player.state().eye_position(&tuning);
        assert!((player.eye_at(1.0).z - settled.z).abs() < TOLERANCE);
        assert!(settled.z > tuning.stances.standing.eye_height + STAIR_HEIGHT - TOLERANCE);
    }

    #[test]
    fn drawing_blends_the_last_two_steps() {
        let (tuning, world) = (tuning(), world());
        let mut player = Player::new(start(), &tuning);
        for _ in 0..30 {
            player.step(&walking_north(), &tuning, &world, STEP, SMOOTHING_TIME);
        }
        let (before, after) = (player.bottom_at(0.0), player.bottom_at(1.0));
        assert!(after.y > before.y);
        assert!(
            player
                .bottom_at(0.5)
                .abs_diff_eq(before.midpoint(after), 1e-5)
        );
    }

    #[test]
    fn returning_to_the_start_stops_the_character_there() {
        let (tuning, world) = (tuning(), world());
        let mut player = Player::new(start(), &tuning);
        player.look((250.0, 40.0), 0.002);
        for _ in 0..30 {
            player.step(&walking_north(), &tuning, &world, STEP, SMOOTHING_TIME);
        }
        player.return_to_start(&tuning);
        assert_eq!(player, Player::new(start(), &tuning));
    }

    #[test]
    fn a_character_under_the_fall_limit_is_noticed() {
        let tuning = tuning();
        let player = Player::new(start(), &tuning);
        assert!(player.is_below(1.0));
        assert!(!player.is_below(-1.0));
    }
}
