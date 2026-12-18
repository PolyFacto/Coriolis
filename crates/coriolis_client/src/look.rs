//! When the mouse turns the view.
//!
//! With the character the mouse is captured, as in any first-person game:
//! it turns the view without any button, until Escape frees the cursor to
//! reach the debug panel. With the free camera, as later in the editor, the
//! cursor stays free and the view turns while the right button is held.

use crate::app::ViewMode;

/// What a press of the left mouse button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LeftPress {
    /// It pulls the trigger.
    Fire,
    /// It gives the mouse back to the character, and fires nothing.
    Capture,
    /// Nothing.
    Ignored,
}

/// Who has the mouse: the view or the cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LookControl {
    /// Whether the character has the mouse when it is the one driven.
    is_captured: bool,
    /// Whether the right button is held.
    is_right_held: bool,
}

impl Default for LookControl {
    /// A client starts with the mouse given to the character.
    fn default() -> Self {
        Self {
            is_captured: true,
            is_right_held: false,
        }
    }
}

impl LookControl {
    /// Whether moving the mouse turns the view; the cursor is then hidden
    /// and kept inside the window.
    pub(crate) fn is_looking(self, mode: ViewMode) -> bool {
        match mode {
            ViewMode::Character => self.is_captured,
            ViewMode::FreeCamera => self.is_right_held,
        }
    }

    /// The key that frees the cursor was pressed: with the character it
    /// frees the cursor, or gives the mouse back to the character.
    pub(crate) fn toggle_capture(&mut self, mode: ViewMode) {
        if mode == ViewMode::Character {
            self.is_captured = !self.is_captured;
        }
    }

    /// The window lost the keyboard: the cursor is free until a click in
    /// the window.
    pub(crate) fn focus_lost(&mut self) {
        self.is_captured = false;
        self.is_right_held = false;
    }

    /// The right button was pressed or released.
    pub(crate) fn set_right_button(&mut self, is_held: bool) {
        self.is_right_held = is_held;
    }

    /// The left button was pressed, on the scene when `is_on_overlay` is
    /// false. Says what the press does.
    pub(crate) fn left_pressed(&mut self, mode: ViewMode, is_on_overlay: bool) -> LeftPress {
        match mode {
            ViewMode::Character if self.is_captured => LeftPress::Fire,
            ViewMode::Character if !is_on_overlay => {
                self.is_captured = true;
                LeftPress::Capture
            }
            ViewMode::Character | ViewMode::FreeCamera => LeftPress::Ignored,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_the_character_the_mouse_turns_the_view_without_any_button() {
        let mut look = LookControl::default();
        assert!(look.is_looking(ViewMode::Character));
        assert_eq!(
            look.left_pressed(ViewMode::Character, false),
            LeftPress::Fire
        );
        // The right button changes nothing there.
        look.set_right_button(true);
        look.set_right_button(false);
        assert!(look.is_looking(ViewMode::Character));
    }

    #[test]
    fn escape_frees_the_cursor_and_a_click_on_the_scene_takes_it_back() {
        let mut look = LookControl::default();
        look.toggle_capture(ViewMode::Character);
        assert!(!look.is_looking(ViewMode::Character));
        // A click on the panel stays a click on the panel.
        assert_eq!(
            look.left_pressed(ViewMode::Character, true),
            LeftPress::Ignored
        );
        assert!(!look.is_looking(ViewMode::Character));
        // A click on the scene captures the mouse and fires nothing.
        assert_eq!(
            look.left_pressed(ViewMode::Character, false),
            LeftPress::Capture
        );
        assert!(look.is_looking(ViewMode::Character));
        // Escape again gives the mouse back as well.
        look.toggle_capture(ViewMode::Character);
        look.toggle_capture(ViewMode::Character);
        assert!(look.is_looking(ViewMode::Character));
    }

    #[test]
    fn a_window_that_loses_the_keyboard_frees_the_cursor() {
        let mut look = LookControl::default();
        look.set_right_button(true);
        look.focus_lost();
        assert!(!look.is_looking(ViewMode::Character));
        assert!(!look.is_looking(ViewMode::FreeCamera));
    }

    #[test]
    fn the_free_camera_turns_only_while_the_right_button_is_held() {
        let mut look = LookControl::default();
        assert!(!look.is_looking(ViewMode::FreeCamera));
        look.set_right_button(true);
        assert!(look.is_looking(ViewMode::FreeCamera));
        assert_eq!(
            look.left_pressed(ViewMode::FreeCamera, false),
            LeftPress::Ignored
        );
        look.set_right_button(false);
        assert!(!look.is_looking(ViewMode::FreeCamera));
        // Escape belongs to the character.
        look.toggle_capture(ViewMode::FreeCamera);
        assert!(look.is_looking(ViewMode::Character));
    }
}
