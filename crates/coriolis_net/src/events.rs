//! Events that every client must learn exactly once, whatever packets are
//! lost: shots, impacts, what a game announces.
//!
//! A server keeps one [`EventOutbox`] per client. It numbers the events
//! and sends each one again, after the time an answer takes to come back,
//! until the client reports it. A client reports, with every packet it
//! sends, the last number it holds with every number before it, and its
//! [`EventInbox`] hands each event over once, in order.
//!
//! One packet carries a limited number of bytes of events; what does not
//! fit waits for the next packet.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use coriolis_core::counter::is_later;

use crate::packet::{EVENTS_BUDGET, MAX_EVENTS_PER_PACKET, RaidEvent, ServerMessage};

/// Most events kept for one client that does not report them. Beyond it
/// the oldest are given up: the client never learns them.
const MAX_PENDING_EVENTS: usize = 4096;

/// Most events a client keeps while it waits for one that comes before
/// them.
const MAX_EVENTS_AHEAD: usize = 4096;

/// An event a client has not reported yet.
#[derive(Debug, Clone, PartialEq)]
struct Pending {
    number: u32,
    event: RaidEvent,
    /// Bytes it takes in a packet.
    size: usize,
    /// When it was last sent; never, before the first time.
    sent_at: Option<Instant>,
}

/// The events a server still owes one client.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EventOutbox {
    /// Number of the latest event; the first one is number 1.
    newest: u32,
    /// The events the client has not reported, oldest first.
    pending: VecDeque<Pending>,
}

impl EventOutbox {
    /// An outbox that owes nothing.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of events the client has not reported yet.
    #[must_use]
    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    /// Adds an event to send to the client.
    pub fn push(&mut self, event: RaidEvent) {
        self.newest = self.newest.wrapping_add(1);
        if self.pending.len() >= MAX_PENDING_EVENTS {
            self.pending.pop_front();
        }
        self.pending.push_back(Pending {
            number: self.newest,
            size: event.size_in_packet(),
            event,
            sent_at: None,
        });
    }

    /// Takes into account that the client holds every event up to number
    /// `received`. A number that was never given to an event is ignored.
    pub fn acknowledge(&mut self, received: u32) {
        if is_later(received, self.newest) {
            return;
        }
        while self
            .pending
            .front()
            .is_some_and(|oldest| !is_later(oldest.number, received))
        {
            self.pending.pop_front();
        }
    }

    /// The message that carries the events due at `now`: those never
    /// sent, and those sent more than `resend_after` ago that the client
    /// still has not reported. Nothing when none is due.
    pub fn message(&mut self, resend_after: Duration, now: Instant) -> Option<ServerMessage> {
        let oldest = self.pending.front()?.number;
        let mut budget = EVENTS_BUDGET;
        let mut events = Vec::new();
        for pending in &mut self.pending {
            let is_due = pending
                .sent_at
                .is_none_or(|sent_at| now.saturating_duration_since(sent_at) >= resend_after);
            if !is_due {
                continue;
            }
            if pending.size > budget || events.len() >= MAX_EVENTS_PER_PACKET {
                break;
            }
            budget -= pending.size;
            pending.sent_at = Some(now);
            events.push((pending.number, pending.event.clone()));
        }
        (!events.is_empty()).then_some(ServerMessage::Events { oldest, events })
    }
}

/// The events a client received, handed over once each and in order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EventInbox {
    /// Number of the last event handed over; zero before the first.
    received: u32,
    /// Events that arrived before one that comes before them.
    ahead: HashMap<u32, RaidEvent>,
}

impl EventInbox {
    /// An inbox that received nothing.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of the last event received with every event before it, for
    /// the server; zero before the first.
    #[must_use]
    pub fn received(&self) -> u32 {
        self.received
    }

    /// Takes the content of a [`ServerMessage::Events`] and returns the
    /// events that can now be handed over, in order: each event is returned
    /// by one call only, however many times it arrives.
    pub fn take(&mut self, oldest: u32, events: Vec<(u32, RaidEvent)>) -> Vec<RaidEvent> {
        // What the server no longer holds will never come: it is skipped.
        let before_oldest = oldest.wrapping_sub(1);
        if is_later(before_oldest, self.received) {
            self.received = before_oldest;
            let received = self.received;
            self.ahead.retain(|number, _| is_later(*number, received));
        }
        for (number, event) in events {
            if is_later(number, self.received) && self.ahead.len() < MAX_EVENTS_AHEAD {
                self.ahead.entry(number).or_insert(event);
            }
        }
        let mut ready = Vec::new();
        while let Some(event) = self.ahead.remove(&self.received.wrapping_add(1)) {
            self.received = self.received.wrapping_add(1);
            ready.push(event);
        }
        ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RESEND: Duration = Duration::from_millis(100);

    fn notice(value: u8) -> RaidEvent {
        RaidEvent::Notice(vec![value])
    }

    /// The content of the message an outbox sends at `now`.
    fn sent(outbox: &mut EventOutbox, now: Instant) -> (u32, Vec<(u32, RaidEvent)>) {
        match outbox.message(RESEND, now) {
            Some(ServerMessage::Events { oldest, events }) => (oldest, events),
            None => (0, Vec::new()),
            Some(other) => panic!("an outbox only sends events, not {other:?}"),
        }
    }

    fn numbers(events: &[(u32, RaidEvent)]) -> Vec<u32> {
        events.iter().map(|(number, _)| *number).collect()
    }

    #[test]
    fn an_event_is_sent_once_then_again_only_after_the_resend_time() {
        let start = Instant::now();
        let mut outbox = EventOutbox::new();
        assert_eq!(outbox.message(RESEND, start), None);
        outbox.push(notice(1));
        outbox.push(notice(2));
        let (oldest, events) = sent(&mut outbox, start);
        assert_eq!(oldest, 1);
        assert_eq!(events, [(1, notice(1)), (2, notice(2))]);
        // Not reported yet, but not due either.
        assert_eq!(outbox.message(RESEND, start + RESEND / 2), None);
        outbox.push(notice(3));
        let (_, events) = sent(&mut outbox, start + RESEND / 2);
        assert_eq!(numbers(&events), [3]);
        let (_, events) = sent(&mut outbox, start + RESEND);
        assert_eq!(numbers(&events), [1, 2]);
    }

    #[test]
    fn a_reported_event_is_never_sent_again() {
        let start = Instant::now();
        let mut outbox = EventOutbox::new();
        for value in 1..=4 {
            outbox.push(notice(value));
        }
        sent(&mut outbox, start);
        outbox.acknowledge(3);
        assert_eq!(outbox.pending(), 1);
        let (oldest, events) = sent(&mut outbox, start + RESEND);
        assert_eq!((oldest, numbers(&events)), (4, vec![4]));
        // A report of what was never sent is not believed.
        outbox.acknowledge(1_000);
        assert_eq!(outbox.pending(), 1);
        outbox.acknowledge(4);
        assert_eq!(outbox.message(RESEND, start + RESEND * 2), None);
    }

    #[test]
    fn what_does_not_fit_in_a_packet_waits_for_the_next_one() {
        let start = Instant::now();
        let mut outbox = EventOutbox::new();
        let size = notice(0).size_in_packet();
        let per_packet = (EVENTS_BUDGET / size).min(MAX_EVENTS_PER_PACKET);
        let total = per_packet * 2 + 5;
        for _ in 0..total {
            outbox.push(notice(0));
        }
        let (_, first) = sent(&mut outbox, start);
        let (_, second) = sent(&mut outbox, start);
        let (_, third) = sent(&mut outbox, start);
        assert_eq!(first.len(), per_packet);
        assert_eq!(second.len(), per_packet);
        assert_eq!(third.len(), 5);
        assert_eq!(second[0].0, first[per_packet - 1].0 + 1);
        assert_eq!(outbox.message(RESEND, start), None);
    }

    #[test]
    fn a_client_that_never_reports_does_not_make_the_outbox_grow_for_ever() {
        let mut outbox = EventOutbox::new();
        for _ in 0..MAX_PENDING_EVENTS + 10 {
            outbox.push(notice(0));
        }
        assert_eq!(outbox.pending(), MAX_PENDING_EVENTS);
        let (oldest, _) = sent(&mut outbox, Instant::now());
        assert_eq!(oldest, 11);
    }

    #[test]
    fn an_inbox_hands_each_event_over_once_and_in_order() {
        let mut inbox = EventInbox::new();
        assert_eq!(inbox.received(), 0);
        // Event 1 is lost; 2 and 3 arrive first and wait for it.
        assert_eq!(inbox.take(1, vec![(2, notice(2)), (3, notice(3))]), []);
        assert_eq!(inbox.received(), 0);
        // The packet arrives twice.
        assert_eq!(inbox.take(1, vec![(2, notice(2)), (3, notice(3))]), []);
        let ready = inbox.take(1, vec![(1, notice(1)), (2, notice(2))]);
        assert_eq!(ready, [notice(1), notice(2), notice(3)]);
        assert_eq!(inbox.received(), 3);
        // Sent again because the report was slow to arrive: nothing new.
        assert_eq!(inbox.take(1, vec![(1, notice(1)), (3, notice(3))]), []);
        assert_eq!(inbox.take(4, vec![(4, notice(4))]), [notice(4)]);
    }

    #[test]
    fn an_inbox_skips_what_the_server_no_longer_holds() {
        let mut inbox = EventInbox::new();
        assert_eq!(inbox.take(1, vec![(3, notice(3))]), []);
        // The server gave up on everything before event 6.
        let ready = inbox.take(6, vec![(7, notice(7)), (6, notice(6))]);
        assert_eq!(ready, [notice(6), notice(7)]);
        assert_eq!(inbox.received(), 7);
    }

    #[test]
    fn with_lost_packets_every_event_arrives_exactly_once() {
        // Three packets out of four are lost on the way to the client, and
        // its reports are lost as often on the way back.
        let start = Instant::now();
        let step = Duration::from_millis(16);
        let mut outbox = EventOutbox::new();
        let mut inbox = EventInbox::new();
        let mut delivered = Vec::new();
        for tick in 0..2_000_u32 {
            let now = start + step * tick;
            if tick < 600 {
                outbox.push(notice(u8::try_from(tick % 251).unwrap_or(0)));
            }
            let message = outbox.message(RESEND, now);
            if let (Some(ServerMessage::Events { oldest, events }), true) = (message, tick % 4 == 0)
            {
                delivered.extend(inbox.take(oldest, events));
            }
            if tick % 4 == 2 {
                outbox.acknowledge(inbox.received());
            }
        }
        let expected: Vec<RaidEvent> = (0..600_u32)
            .map(|tick| notice(u8::try_from(tick % 251).unwrap_or(0)))
            .collect();
        assert_eq!(delivered, expected);
        assert_eq!(outbox.pending(), 0);
    }

    #[test]
    fn event_numbers_wrap_around() {
        let start = Instant::now();
        let mut outbox = EventOutbox {
            newest: u32::MAX - 1,
            pending: VecDeque::new(),
        };
        let mut inbox = EventInbox {
            received: u32::MAX - 1,
            ahead: HashMap::new(),
        };
        for value in 1..=3 {
            outbox.push(notice(value));
        }
        let (oldest, events) = sent(&mut outbox, start);
        assert_eq!(numbers(&events), [u32::MAX, 0, 1]);
        assert_eq!(
            inbox.take(oldest, events),
            [notice(1), notice(2), notice(3)]
        );
        assert_eq!(inbox.received(), 1);
        outbox.acknowledge(inbox.received());
        assert_eq!(outbox.pending(), 0);
    }
}
