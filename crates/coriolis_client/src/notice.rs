//! What the client tells the user about its connection, in the middle of
//! the screen: that it is connecting, or why it is not connected.
//!
//! Like the debug panel, this is development text, in English in the code.

use coriolis_net::{ConnectionFailure, ConnectionState};

/// Colour of the frame around a notice that reports a failure.
const FAILURE_COLOR: egui::Color32 = egui::Color32::from_rgb(255, 110, 90);

/// Something to tell the user about the connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Notice {
    /// What to tell.
    pub(crate) text: String,
    /// Whether the connection failed, as opposed to being under way.
    pub(crate) is_failure: bool,
}

/// What to tell the user about a connection to `server`, if anything.
/// `has_players` says whether the server already described the players.
pub(crate) fn notice(state: &ConnectionState, server: &str, has_players: bool) -> Option<Notice> {
    let (text, is_failure) = match state {
        ConnectionState::Connecting => (format!("Connecting to {server}..."), false),
        ConnectionState::Connected { .. } if has_players => return None,
        ConnectionState::Connected { .. } => (format!("Connected to {server}, entering..."), false),
        ConnectionState::Failed(ConnectionFailure::NoAnswer) => (
            format!(
                "No answer from {server}.\nCheck the address, that the server is running and \
                 that a firewall does not block it.\nEscape: quit"
            ),
            true,
        ),
        ConnectionState::Failed(ConnectionFailure::Refused(reason)) => (
            format!("{server} refused the connection: {reason}.\nEscape: quit"),
            true,
        ),
        ConnectionState::Lost => (
            format!("The connection to {server} was lost.\nEscape: quit"),
            true,
        ),
        ConnectionState::Closed => return None,
    };
    Some(Notice { text, is_failure })
}

/// Draws a notice in the middle of the screen.
pub(crate) fn show(ui: &egui::Ui, notice: &Notice) {
    egui::Area::new(egui::Id::new("connection notice"))
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            let mut frame = egui::Frame::popup(ui.style());
            if notice.is_failure {
                frame.stroke.color = FAILURE_COLOR;
            }
            frame.show(ui, |ui| ui.heading(&notice.text));
        });
}

#[cfg(test)]
mod tests {
    use coriolis_net::{PlayerId, RefusalReason};

    use super::*;

    const SERVER: &str = "192.168.1.20:27015";

    #[test]
    fn nothing_is_said_once_the_players_are_known() {
        let connected = ConnectionState::Connected {
            player: PlayerId(0),
            steps_per_second: 60,
            raid_seed: 0,
            scene: "test_ground".to_owned(),
        };
        assert_eq!(notice(&connected, SERVER, true), None);
        assert!(!notice(&connected, SERVER, false).unwrap().is_failure);
    }

    #[test]
    fn connecting_names_the_server_and_is_not_a_failure() {
        let notice = notice(&ConnectionState::Connecting, SERVER, false).unwrap();
        assert!(notice.text.contains(SERVER));
        assert!(!notice.is_failure);
    }

    #[test]
    fn every_failure_is_explained() {
        let unanswered = ConnectionState::Failed(ConnectionFailure::NoAnswer);
        let full = ConnectionState::Failed(ConnectionFailure::Refused(RefusalReason::ServerFull));
        for (state, words) in [
            (unanswered, "No answer"),
            (full, "the server is full"),
            (ConnectionState::Lost, "lost"),
        ] {
            let notice = notice(&state, SERVER, false).unwrap();
            assert!(notice.is_failure);
            assert!(notice.text.contains(words), "{}", notice.text);
        }
    }
}
