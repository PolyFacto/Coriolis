//! One link between a client and a server: packet numbers, what the other
//! side received, and what that says about the link.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::packet::{Ack, ChannelHeader};

/// Number of packets, before the latest one received, that every packet
/// reports as received or not.
const ACK_WINDOW: u16 = 32;

/// Number of sent packets the share of losses is measured over.
const LOSS_SAMPLE_COUNT: usize = 256;

/// Most sent packets remembered while waiting to learn their fate.
const MAX_UNSETTLED_PACKETS: usize = 1024;

/// Weight of a new measure of the ping against the previous ones.
const PING_SMOOTHING: f32 = 0.1;

/// Time over which a data rate is measured.
const RATE_WINDOW: Duration = Duration::from_secs(1);

/// What is known about a link.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LinkStats {
    /// Time a packet takes to go to the other side and for the answer to
    /// come back, less the time the other side held it. Nothing before the
    /// first answer.
    pub ping: Option<Duration>,
    /// Share of the recently sent packets the other side never reported,
    /// from 0 to 1.
    pub loss: f32,
    /// Data sent, in bytes per second.
    pub sent_per_second: f32,
    /// Data received, in bytes per second.
    pub received_per_second: f32,
}

/// Whether packet number `a` was sent after packet number `b`. Numbers wrap
/// around, so a number is after another when it is less than half the range
/// ahead of it.
fn is_newer(a: u16, b: u16) -> bool {
    a != b && a.wrapping_sub(b) < u16::MAX / 2
}

/// A packet that was sent, until its fate is known.
#[derive(Debug, Clone, Copy)]
struct SentPacket {
    sequence: u16,
    sent_at: Instant,
    is_acked: bool,
}

/// Bytes counted over the latest full window of time.
#[derive(Debug, Clone, Copy)]
struct RateMeter {
    window_start: Instant,
    bytes: f32,
    per_second: f32,
}

impl RateMeter {
    fn new(now: Instant) -> Self {
        Self {
            window_start: now,
            bytes: 0.0,
            per_second: 0.0,
        }
    }

    fn add(&mut self, bytes: usize, now: Instant) {
        self.roll(now);
        // A datagram is far shorter than what 16 bits count.
        self.bytes += f32::from(u16::try_from(bytes).unwrap_or(u16::MAX));
    }

    fn per_second(&mut self, now: Instant) -> f32 {
        self.roll(now);
        self.per_second
    }

    /// Closes the window when it is over and opens the next one.
    fn roll(&mut self, now: Instant) {
        let elapsed = now.saturating_duration_since(self.window_start);
        if elapsed >= RATE_WINDOW {
            self.per_second = self.bytes / elapsed.as_secs_f32();
            self.bytes = 0.0;
            self.window_start = now;
        }
    }
}

/// The state of one link, on one of its two sides.
#[derive(Debug, Clone)]
pub(crate) struct Channel {
    next_sequence: u16,
    /// Packets sent whose fate is not known yet, oldest first.
    unsettled: VecDeque<SentPacket>,
    /// Whether each of the latest packets whose fate is known was lost.
    losses: VecDeque<bool>,
    /// Number of the latest packet received and when it arrived.
    latest_received: Option<(u16, Instant)>,
    /// Which packets before the latest were received, as in [`Ack`].
    earlier_received: u32,
    ping: Option<Duration>,
    last_heard: Instant,
    sent: RateMeter,
    received: RateMeter,
}

impl Channel {
    /// A link on which nothing was exchanged yet; it counts as heard from
    /// at `now`.
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            next_sequence: 0,
            unsettled: VecDeque::new(),
            losses: VecDeque::new(),
            latest_received: None,
            earlier_received: 0,
            ping: None,
            last_heard: now,
            sent: RateMeter::new(now),
            received: RateMeter::new(now),
        }
    }

    /// The header of the next packet to send.
    pub(crate) fn next_header(&mut self, now: Instant) -> ChannelHeader {
        let sequence = self.next_sequence;
        self.next_sequence = sequence.wrapping_add(1);
        if self.unsettled.len() >= MAX_UNSETTLED_PACKETS {
            self.settle_oldest();
        }
        self.unsettled.push_back(SentPacket {
            sequence,
            sent_at: now,
            is_acked: false,
        });
        ChannelHeader {
            sequence,
            ack: self.latest_received.map(|(latest, received_at)| Ack {
                sequence: latest,
                earlier: self.earlier_received,
                delay: now.saturating_duration_since(received_at),
            }),
        }
    }

    /// Counts a datagram of `bytes` bytes that was sent.
    pub(crate) fn count_sent(&mut self, bytes: usize, now: Instant) {
        self.sent.add(bytes, now);
    }

    /// Takes a received packet into account. Returns whether it is new: a
    /// packet that arrives twice, or far too late, is not.
    pub(crate) fn receive(&mut self, header: &ChannelHeader, bytes: usize, now: Instant) -> bool {
        self.last_heard = now;
        self.received.add(bytes, now);
        if let Some(ack) = header.ack {
            self.take_ack(ack, now);
        }
        self.note_received(header.sequence, now)
    }

    /// Records the number of a received packet; returns whether it is new.
    fn note_received(&mut self, sequence: u16, now: Instant) -> bool {
        let Some((latest, _)) = self.latest_received else {
            self.latest_received = Some((sequence, now));
            return true;
        };
        if is_newer(sequence, latest) {
            let ahead = u32::from(sequence.wrapping_sub(latest));
            // The previous latest becomes the bit just before the gap.
            self.earlier_received = self.earlier_received.checked_shl(ahead).unwrap_or(0)
                | 1_u32.checked_shl(ahead - 1).unwrap_or(0);
            self.latest_received = Some((sequence, now));
            return true;
        }
        let behind = latest.wrapping_sub(sequence);
        if behind == 0 || behind > ACK_WINDOW {
            return false;
        }
        let bit = 1_u32 << (behind - 1);
        let is_new = self.earlier_received & bit == 0;
        self.earlier_received |= bit;
        is_new
    }

    /// Learns from the other side which sent packets it received.
    fn take_ack(&mut self, ack: Ack, now: Instant) {
        for packet in &mut self.unsettled {
            let behind = ack.sequence.wrapping_sub(packet.sequence);
            let is_reported = match behind {
                0 => true,
                1..=ACK_WINDOW => ack.earlier & (1_u32 << (behind - 1)) != 0,
                _ => false,
            };
            if !is_reported || packet.is_acked {
                continue;
            }
            packet.is_acked = true;
            if behind == 0 {
                let round_trip = now
                    .saturating_duration_since(packet.sent_at)
                    .saturating_sub(ack.delay);
                self.ping = Some(match self.ping {
                    Some(ping) => {
                        ping.mul_f32(1.0 - PING_SMOOTHING) + round_trip.mul_f32(PING_SMOOTHING)
                    }
                    None => round_trip,
                });
            }
        }
        // The fate of a packet is known once it was reported, or once the
        // other side no longer reports packets that old.
        while let Some(oldest) = self.unsettled.front() {
            let behind = ack.sequence.wrapping_sub(oldest.sequence);
            let is_out_of_window = is_newer(ack.sequence, oldest.sequence) && behind > ACK_WINDOW;
            if !(oldest.is_acked || is_out_of_window) {
                break;
            }
            self.settle_oldest();
        }
    }

    /// Records the fate of the oldest packet whose fate was not known.
    fn settle_oldest(&mut self) {
        if let Some(packet) = self.unsettled.pop_front() {
            if self.losses.len() >= LOSS_SAMPLE_COUNT {
                self.losses.pop_front();
            }
            self.losses.push_back(!packet.is_acked);
        }
    }

    /// How long the other side has been silent.
    pub(crate) fn silence(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.last_heard)
    }

    /// What is known about the link.
    pub(crate) fn stats(&mut self, now: Instant) -> LinkStats {
        let lost = self.losses.iter().filter(|is_lost| **is_lost).count();
        // Both counts are at most the number of samples, which a float
        // holds exactly.
        let share = |count: usize| f32::from(u16::try_from(count).unwrap_or(u16::MAX));
        LinkStats {
            ping: self.ping,
            loss: if self.losses.is_empty() {
                0.0
            } else {
                share(lost) / share(self.losses.len())
            },
            sent_per_second: self.sent.per_second(now),
            received_per_second: self.received.per_second(now),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DATAGRAM: usize = 100;

    /// Two sides of a link and the time shared by both.
    struct Link {
        near: Channel,
        far: Channel,
        now: Instant,
    }

    impl Link {
        fn new() -> Self {
            let now = Instant::now();
            Self {
                near: Channel::new(now),
                far: Channel::new(now),
                now,
            }
        }

        fn wait(&mut self, duration: Duration) {
            self.now += duration;
        }

        /// The near side sends a packet; it arrives unless `is_lost`.
        fn near_sends(&mut self, is_lost: bool) {
            let header = self.near.next_header(self.now);
            self.near.count_sent(DATAGRAM, self.now);
            if !is_lost {
                assert!(self.far.receive(&header, DATAGRAM, self.now));
            }
        }

        /// The far side sends a packet, which always arrives.
        fn far_sends(&mut self) {
            let header = self.far.next_header(self.now);
            assert!(self.near.receive(&header, DATAGRAM, self.now));
        }
    }

    #[test]
    fn packet_numbers_wrap_around() {
        assert!(is_newer(1, 0));
        assert!(!is_newer(0, 1));
        assert!(!is_newer(5, 5));
        assert!(is_newer(2, u16::MAX - 2));
        assert!(!is_newer(u16::MAX - 2, 2));
    }

    #[test]
    fn a_packet_that_arrives_twice_or_far_too_late_is_not_new() {
        let now = Instant::now();
        let mut channel = Channel::new(now);
        let header = |sequence| ChannelHeader {
            sequence,
            ack: None,
        };
        assert!(channel.receive(&header(10), DATAGRAM, now));
        assert!(!channel.receive(&header(10), DATAGRAM, now));
        assert!(channel.receive(&header(12), DATAGRAM, now));
        assert!(channel.receive(&header(11), DATAGRAM, now));
        assert!(!channel.receive(&header(11), DATAGRAM, now));
        assert!(!channel.receive(&header(10), DATAGRAM, now));
        assert!(channel.receive(&header(200), DATAGRAM, now));
        assert!(!channel.receive(&header(12), DATAGRAM, now));
        let ack = channel.next_header(now).ack.unwrap();
        assert_eq!(ack.sequence, 200);
        assert_eq!(ack.earlier, 0);
    }

    #[test]
    fn the_header_reports_what_was_received() {
        let mut link = Link::new();
        assert_eq!(link.far.next_header(link.now).ack, None);
        link.near_sends(false);
        link.near_sends(true);
        link.near_sends(false);
        link.near_sends(false);
        link.wait(Duration::from_millis(3));
        let ack = link.far.next_header(link.now).ack.unwrap();
        assert_eq!(ack.sequence, 3);
        assert_eq!(ack.earlier, 0b101);
        assert_eq!(ack.delay, Duration::from_millis(3));
    }

    #[test]
    fn the_ping_leaves_out_the_time_the_other_side_held_the_packet() {
        let mut link = Link::new();
        assert_eq!(link.near.stats(link.now).ping, None);
        for _ in 0..50 {
            link.near_sends(false);
            link.wait(Duration::from_millis(16));
            link.far_sends();
        }
        // Nothing takes time on this link but the far side holding packets.
        let ping = link.near.stats(link.now).ping.unwrap();
        assert!(ping < Duration::from_millis(1), "{ping:?}");
    }

    #[test]
    fn the_ping_is_the_time_there_and_back() {
        let now = Instant::now();
        let mut channel = Channel::new(now);
        let sent = channel.next_header(now);
        let answer = ChannelHeader {
            sequence: 0,
            ack: Some(Ack {
                sequence: sent.sequence,
                earlier: 0,
                delay: Duration::from_millis(5),
            }),
        };
        channel.receive(&answer, DATAGRAM, now + Duration::from_millis(45));
        let stats = channel.stats(now + Duration::from_millis(45));
        assert_eq!(stats.ping, Some(Duration::from_millis(40)));
    }

    #[test]
    fn lost_packets_show_in_the_share_of_losses() {
        let mut link = Link::new();
        for index in 0..400 {
            link.near_sends(index % 4 == 0);
            link.far_sends();
        }
        let loss = link.near.stats(link.now).loss;
        assert!((loss - 0.25).abs() < 0.02, "{loss}");

        let mut clean = Link::new();
        for _ in 0..100 {
            clean.near_sends(false);
            clean.far_sends();
        }
        assert!(clean.near.stats(clean.now).loss.abs() < f32::EPSILON);
    }

    #[test]
    fn packets_sent_into_silence_end_up_counted_as_lost() {
        let now = Instant::now();
        let mut channel = Channel::new(now);
        for _ in 0..MAX_UNSETTLED_PACKETS + LOSS_SAMPLE_COUNT {
            channel.next_header(now);
        }
        assert!(channel.unsettled.len() <= MAX_UNSETTLED_PACKETS);
        assert!((channel.stats(now).loss - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn data_rates_are_measured_over_a_second() {
        let mut link = Link::new();
        for _ in 0..120 {
            link.near_sends(false);
            link.wait(Duration::from_millis(10));
        }
        let near = link.near.stats(link.now);
        let far = link.far.stats(link.now);
        assert!((near.sent_per_second - 10_000.0).abs() < 200.0, "{near:?}");
        assert!(
            (far.received_per_second - 10_000.0).abs() < 200.0,
            "{far:?}"
        );
        assert!(near.received_per_second.abs() < f32::EPSILON);
    }

    #[test]
    fn silence_is_measured_from_the_last_packet_received() {
        let mut link = Link::new();
        link.wait(Duration::from_secs(2));
        assert_eq!(link.near.silence(link.now), Duration::from_secs(2));
        link.far_sends();
        link.wait(Duration::from_secs(1));
        assert_eq!(link.near.silence(link.now), Duration::from_secs(1));
    }
}
