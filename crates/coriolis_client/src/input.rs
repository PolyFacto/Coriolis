//! Keyboard state turned into what the user asks of the camera.

use std::collections::HashSet;

use winit::keyboard::KeyCode;

use crate::free_camera::CameraIntent;

/// Something the user can ask of the camera by holding a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Action {
    Forward,
    Backward,
    Left,
    Right,
    Up,
    Down,
    Fast,
}

/// The action a key triggers, if any.
///
/// Keys are identified by their position on the keyboard, so the movement
/// keys sit under the same fingers on every layout: W, A, S, D on a QWERTY
/// keyboard are Z, Q, S, D on an AZERTY one.
fn action_of(key: KeyCode) -> Option<Action> {
    match key {
        KeyCode::KeyW => Some(Action::Forward),
        KeyCode::KeyS => Some(Action::Backward),
        KeyCode::KeyA => Some(Action::Left),
        KeyCode::KeyD => Some(Action::Right),
        KeyCode::Space => Some(Action::Up),
        KeyCode::ControlLeft => Some(Action::Down),
        KeyCode::ShiftLeft => Some(Action::Fast),
        _ => None,
    }
}

/// The actions currently held down.
#[derive(Debug, Default)]
pub(crate) struct InputState {
    held: HashSet<Action>,
}

impl InputState {
    /// Records that a key went down or up.
    pub(crate) fn set_key(&mut self, key: KeyCode, is_pressed: bool) {
        let Some(action) = action_of(key) else {
            return;
        };
        if is_pressed {
            self.held.insert(action);
        } else {
            self.held.remove(&action);
        }
    }

    /// Forgets every held key, as when the window loses focus.
    pub(crate) fn release_all(&mut self) {
        self.held.clear();
    }

    /// What the held keys ask of the camera.
    pub(crate) fn intent(&self) -> CameraIntent {
        CameraIntent {
            forward: self.axis(Action::Forward, Action::Backward),
            right: self.axis(Action::Right, Action::Left),
            up: self.axis(Action::Up, Action::Down),
            fast: self.held.contains(&Action::Fast),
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
    use super::*;

    #[test]
    fn no_key_asks_for_nothing() {
        assert_eq!(InputState::default().intent(), CameraIntent::default());
    }

    #[test]
    fn held_keys_become_an_intent() {
        let mut input = InputState::default();
        input.set_key(KeyCode::KeyW, true);
        input.set_key(KeyCode::KeyA, true);
        input.set_key(KeyCode::ControlLeft, true);
        input.set_key(KeyCode::ShiftLeft, true);
        input.set_key(KeyCode::KeyP, true);
        assert_eq!(
            input.intent(),
            CameraIntent {
                forward: 1.0,
                right: -1.0,
                up: -1.0,
                fast: true,
            }
        );
    }

    #[test]
    fn opposite_keys_cancel_out_and_released_keys_stop() {
        let mut input = InputState::default();
        input.set_key(KeyCode::KeyW, true);
        input.set_key(KeyCode::KeyS, true);
        input.set_key(KeyCode::Space, true);
        input.set_key(KeyCode::Space, false);
        assert_eq!(input.intent(), CameraIntent::default());
    }

    #[test]
    fn losing_focus_releases_every_key() {
        let mut input = InputState::default();
        input.set_key(KeyCode::KeyD, true);
        input.release_all();
        assert_eq!(input.intent(), CameraIntent::default());
    }
}
