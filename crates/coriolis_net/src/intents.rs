//! Sending intents so that a lost packet loses no key press.

use std::collections::VecDeque;

use crate::packet::{ClientMessage, ClientReport, MAX_INTENTS_PER_PACKET, SentIntent};

/// Numbers the intents of a client, one per simulation step, and repeats
/// the latest ones in every packet.
///
/// The server uses each intent once, by its number. Repeating the previous
/// intents means that one lost packet, or several in a row up to the number
/// of repeats, loses nothing.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct IntentSender {
    /// Number of the latest intent.
    newest: u32,
    /// The latest intents, oldest first.
    recent: VecDeque<SentIntent>,
}

impl IntentSender {
    /// A sender that has sent nothing yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of the latest intent sent; the first one is number 1.
    #[must_use]
    pub fn newest(&self) -> u32 {
        self.newest
    }

    /// Takes the intent of a new step and builds the message that carries
    /// it after the `repeats` intents before it; a packet never carries more
    /// than [`MAX_INTENTS_PER_PACKET`] intents. `report` is what the client
    /// says of itself with them.
    pub fn message(
        &mut self,
        intent: SentIntent,
        repeats: usize,
        report: ClientReport,
    ) -> ClientMessage {
        let kept = repeats.saturating_add(1).min(MAX_INTENTS_PER_PACKET);
        self.newest = self.newest.wrapping_add(1);
        self.recent.push_back(intent);
        while self.recent.len() > kept {
            self.recent.pop_front();
        }
        ClientMessage::Intents {
            newest: self.newest,
            intents: self.recent.iter().copied().collect(),
            report,
        }
    }
}

#[cfg(test)]
mod tests {
    use coriolis_sim::character::MovementIntent;

    use super::*;
    use crate::packet::ServerMoment;

    fn walking(forward: f32) -> SentIntent {
        SentIntent {
            intent: MovementIntent {
                forward,
                ..MovementIntent::default()
            },
            displayed: Some(ServerMoment {
                step: 12,
                part: forward,
            }),
        }
    }

    #[test]
    fn each_message_carries_the_new_intent_after_the_previous_ones() {
        let mut sender = IntentSender::new();
        let report = ClientReport {
            tuning_revisions: [5, 6, 7, 4, 2],
            return_requests: 1,
            clock_scroll: 0,
            events_received: 9,
        };
        let messages =
            [0.1, 0.2, 0.3, 0.4].map(|forward| sender.message(walking(forward), 2, report));
        assert_eq!(
            messages[0],
            ClientMessage::Intents {
                newest: 1,
                intents: vec![walking(0.1)],
                report,
            }
        );
        let ClientMessage::Intents {
            newest, intents, ..
        } = messages[3].clone()
        else {
            panic!("the sender builds intent messages");
        };
        assert_eq!(newest, 4);
        assert_eq!(sender.newest(), 4);
        assert_eq!(intents, [walking(0.2), walking(0.3), walking(0.4)]);
    }

    #[test]
    fn a_message_never_carries_more_intents_than_a_packet_can() {
        let mut sender = IntentSender::new();
        let mut last = None;
        for _ in 0..3 * MAX_INTENTS_PER_PACKET {
            last = Some(sender.message(walking(1.0), usize::MAX, ClientReport::default()));
        }
        let Some(ClientMessage::Intents { intents, .. }) = last else {
            panic!("the sender builds intent messages");
        };
        assert_eq!(intents.len(), MAX_INTENTS_PER_PACKET);
    }
}
