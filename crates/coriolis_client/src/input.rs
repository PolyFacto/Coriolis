//! Keyboard and mouse turned into what the user asks of the character or of
//! the free camera.

use std::collections::HashSet;

use coriolis_core::math::ViewAngles;
use coriolis_sim::character::MovementIntent;
use winit::dpi::PhysicalPosition;
use winit::event::MouseScrollDelta;
use winit::keyboard::KeyCode;

use crate::free_camera::CameraIntent;

/// Something the user can ask for with a key. The character and the free
/// camera share keys, so an action is named after what the character does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Action {
    Forward,
    Backward,
    Left,
    Right,
    /// Jump or vault; the free camera flies up.
    Jump,
    /// The free camera flies down.
    Descend,
    /// Sprint; the free camera flies faster.
    Sprint,
    Crouch,
    Prone,
    /// The trigger of the weapon.
    Fire,
    /// Change the fire mode of the weapon.
    FireMode,
    /// Zero the weapon at the next distance, farther or nearer.
    ZeroingUp,
    ZeroingDown,
    /// While held, the mouse wheel asks to move the world's hour.
    ScrollClock,
}

/// Pixels a wheel or a touchpad that reports pixels moves for one notch of
/// a wheel that reports lines: the step Windows counts in.
const PIXELS_PER_NOTCH: f64 = 120.0;

/// The action a key triggers, if any.
///
/// Keys are identified by their position on the keyboard, so they sit under
/// the same fingers on every layout: W, A, S, D on a QWERTY keyboard are
/// Z, Q, S, D on an AZERTY one.
fn action_of(key: KeyCode) -> Option<Action> {
    match key {
        KeyCode::KeyW => Some(Action::Forward),
        KeyCode::KeyS => Some(Action::Backward),
        KeyCode::KeyA => Some(Action::Left),
        KeyCode::KeyD => Some(Action::Right),
        KeyCode::Space => Some(Action::Jump),
        KeyCode::ControlLeft => Some(Action::Descend),
        KeyCode::ShiftLeft => Some(Action::Sprint),
        KeyCode::KeyC => Some(Action::Crouch),
        KeyCode::KeyX => Some(Action::Prone),
        KeyCode::KeyB => Some(Action::FireMode),
        KeyCode::PageUp => Some(Action::ZeroingUp),
        KeyCode::PageDown => Some(Action::ZeroingDown),
        KeyCode::KeyT => Some(Action::ScrollClock),
        _ => None,
    }
}

/// The notches a turn of the mouse wheel stands for: positive away from the
/// user, negative towards them.
pub(crate) fn wheel_notches(delta: MouseScrollDelta) -> f32 {
    match delta {
        MouseScrollDelta::LineDelta(_, lines) => lines,
        MouseScrollDelta::PixelDelta(PhysicalPosition { y, .. }) => {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "a wheel turns a few notches at a time"
            )]
            let notches = (y / PIXELS_PER_NOTCH) as f32;
            notches
        }
    }
}

/// The view turned by a mouse movement: right turns right, down looks down.
pub(crate) fn turned_by_mouse(
    view: ViewAngles,
    (mouse_delta_x, mouse_delta_y): (f32, f32),
    sensitivity: f32,
) -> ViewAngles {
    view.turned(-mouse_delta_x * sensitivity, -mouse_delta_y * sensitivity)
}

/// The actions currently held down, and those that went down since the
/// simulation last asked.
#[derive(Debug, Default)]
pub(crate) struct InputState {
    held: HashSet<Action>,
    pressed: HashSet<Action>,
}

impl InputState {
    /// Records that a key went down or up. A key that repeats while held
    /// counts as one press.
    pub(crate) fn set_key(&mut self, key: KeyCode, is_pressed: bool) {
        if let Some(action) = action_of(key) {
            self.set_action(action, is_pressed);
        }
    }

    /// Records that the mouse button that pulls the trigger went down or
    /// up.
    pub(crate) fn set_trigger(&mut self, is_pressed: bool) {
        self.set_action(Action::Fire, is_pressed);
    }

    fn set_action(&mut self, action: Action, is_pressed: bool) {
        if !is_pressed {
            self.held.remove(&action);
        } else if self.held.insert(action) {
            self.pressed.insert(action);
        }
    }

    /// Forgets every held key, as when the window loses focus.
    pub(crate) fn release_all(&mut self) {
        self.held.clear();
        self.pressed.clear();
    }

    /// Forgets the keys that went down, so that they do not act later.
    pub(crate) fn forget_presses(&mut self) {
        self.pressed.clear();
    }

    /// Whether the key that makes the mouse wheel move the world's hour is
    /// held.
    pub(crate) fn scrolls_clock(&self) -> bool {
        self.held.contains(&Action::ScrollClock)
    }

    /// What the held keys ask of the free camera.
    pub(crate) fn camera_intent(&self) -> CameraIntent {
        CameraIntent {
            forward: self.axis(Action::Forward, Action::Backward),
            right: self.axis(Action::Right, Action::Left),
            up: self.axis(Action::Jump, Action::Descend),
            fast: self.held.contains(&Action::Sprint),
        }
    }

    /// What the keys ask of the character for one simulation step, looking
    /// along `view`. A key press is handed out once: the next step does not
    /// see it again.
    pub(crate) fn movement_intent(&mut self, view: ViewAngles) -> MovementIntent {
        let pressed = std::mem::take(&mut self.pressed);
        MovementIntent {
            forward: self.axis(Action::Forward, Action::Backward),
            right: self.axis(Action::Right, Action::Left),
            sprint: self.held.contains(&Action::Sprint),
            jump: pressed.contains(&Action::Jump),
            toggle_crouch: pressed.contains(&Action::Crouch),
            toggle_prone: pressed.contains(&Action::Prone),
            fire: self.held.contains(&Action::Fire),
            cycle_fire_mode: pressed.contains(&Action::FireMode),
            zeroing_up: pressed.contains(&Action::ZeroingUp),
            zeroing_down: pressed.contains(&Action::ZeroingDown),
            view,
        }
    }

    /// 1 when only `positive` is held, -1 when only `negative` is, else 0.
    fn axis(&self, positive: Action, negative: Action) -> f32 {
        let amount = |action| f32::from(u8::from(self.held.contains(&action)));
        amount(positive) - amount(negative)
    }
}

#[cfg(test)]
mod tests {
    use coriolis_core::math::{WORLD_RIGHT, WORLD_UP};

    use super::*;

    const SENSITIVITY: f32 = 0.002;

    #[test]
    fn no_key_asks_for_nothing() {
        let mut input = InputState::default();
        assert_eq!(input.camera_intent(), CameraIntent::default());
        assert_eq!(
            input.movement_intent(ViewAngles::default()),
            MovementIntent::default()
        );
    }

    #[test]
    fn held_keys_become_a_camera_intent() {
        let mut input = InputState::default();
        input.set_key(KeyCode::KeyW, true);
        input.set_key(KeyCode::KeyA, true);
        input.set_key(KeyCode::ControlLeft, true);
        input.set_key(KeyCode::ShiftLeft, true);
        input.set_key(KeyCode::KeyP, true);
        assert_eq!(
            input.camera_intent(),
            CameraIntent {
                forward: 1.0,
                right: -1.0,
                up: -1.0,
                fast: true,
            }
        );
    }

    #[test]
    fn held_keys_become_a_movement_intent() {
        let mut input = InputState::default();
        input.set_key(KeyCode::KeyS, true);
        input.set_key(KeyCode::KeyD, true);
        input.set_key(KeyCode::ShiftLeft, true);
        let intent = input.movement_intent(ViewAngles::default());
        assert_eq!(
            intent,
            MovementIntent {
                forward: -1.0,
                right: 1.0,
                sprint: true,
                ..MovementIntent::default()
            }
        );
    }

    #[test]
    fn a_press_acts_on_one_step_only_even_when_the_key_repeats() {
        let mut input = InputState::default();
        input.set_key(KeyCode::Space, true);
        input.set_key(KeyCode::KeyC, true);
        input.set_key(KeyCode::KeyX, true);
        let first = input.movement_intent(ViewAngles::default());
        assert!(first.jump && first.toggle_crouch && first.toggle_prone);

        input.set_key(KeyCode::Space, true);
        let second = input.movement_intent(ViewAngles::default());
        assert!(!second.jump && !second.toggle_crouch && !second.toggle_prone);

        input.set_key(KeyCode::Space, false);
        input.set_key(KeyCode::Space, true);
        assert!(input.movement_intent(ViewAngles::default()).jump);
    }

    #[test]
    fn the_trigger_acts_for_as_long_as_it_is_held_and_weapon_keys_act_once() {
        let mut input = InputState::default();
        input.set_trigger(true);
        input.set_key(KeyCode::KeyB, true);
        input.set_key(KeyCode::PageUp, true);
        input.set_key(KeyCode::PageDown, true);
        let first = input.movement_intent(ViewAngles::default());
        assert!(first.fire && first.cycle_fire_mode && first.zeroing_up && first.zeroing_down);
        let second = input.movement_intent(ViewAngles::default());
        assert!(second.fire);
        assert!(!second.cycle_fire_mode && !second.zeroing_up && !second.zeroing_down);
        input.set_trigger(false);
        assert!(!input.movement_intent(ViewAngles::default()).fire);
        input.set_trigger(true);
        input.release_all();
        assert!(!input.movement_intent(ViewAngles::default()).fire);
    }

    #[test]
    fn forgotten_presses_do_not_act_later() {
        let mut input = InputState::default();
        input.set_key(KeyCode::Space, true);
        input.forget_presses();
        assert!(!input.movement_intent(ViewAngles::default()).jump);
    }

    #[test]
    fn opposite_keys_cancel_out_and_released_keys_stop() {
        let mut input = InputState::default();
        input.set_key(KeyCode::KeyW, true);
        input.set_key(KeyCode::KeyS, true);
        input.set_key(KeyCode::Space, true);
        input.set_key(KeyCode::Space, false);
        assert_eq!(input.camera_intent(), CameraIntent::default());
    }

    #[test]
    fn losing_focus_releases_every_key() {
        let mut input = InputState::default();
        input.set_key(KeyCode::KeyD, true);
        input.set_key(KeyCode::Space, true);
        input.release_all();
        assert_eq!(input.camera_intent(), CameraIntent::default());
        assert!(!input.movement_intent(ViewAngles::default()).jump);
    }

    #[test]
    fn the_wheel_moves_the_clock_only_while_its_key_is_held() {
        let mut input = InputState::default();
        assert!(!input.scrolls_clock());
        input.set_key(KeyCode::KeyT, true);
        assert!(input.scrolls_clock());
        assert_eq!(
            input.movement_intent(ViewAngles::default()),
            MovementIntent::default()
        );
        input.set_key(KeyCode::KeyT, false);
        assert!(!input.scrolls_clock());
        let lines = wheel_notches(MouseScrollDelta::LineDelta(0.0, -2.0));
        assert!((lines + 2.0).abs() < f32::EPSILON, "{lines}");
        let pixels =
            MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, PIXELS_PER_NOTCH / 2.0));
        let half = wheel_notches(pixels);
        assert!((half - 0.5).abs() < f32::EPSILON, "{half}");
    }

    #[test]
    fn moving_the_mouse_right_and_down_turns_right_and_down() {
        let view = turned_by_mouse(ViewAngles::default(), (100.0, 100.0), SENSITIVITY);
        assert!(view.forward().dot(WORLD_RIGHT) > 0.0);
        assert!(view.forward().dot(WORLD_UP) < 0.0);
    }
}
