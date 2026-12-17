//! A transport that behaves like a bad connection, for development.
//!
//! It wraps another transport and holds every datagram back, in both
//! directions, for half the ping it adds, give or take an irregularity, and
//! drops a share of them. Datagrams held for different times overtake each
//! other, as on a real network.
//!
//! A transport knows nothing of time, so the simulator is told the time by
//! whoever owns it, through a [`SimulatorControl`]. Headless tests therefore
//! decide exactly when each datagram arrives, and the randomness comes from
//! a seeded generator, so a test sees the same delays and losses on every
//! run.
//!
//! This is a development tool: it must not exist in a build for players.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::packet::MAX_DATAGRAM_SIZE;
use crate::transport::{PeerAddress, Transport};

/// What the generator adds to its state at each draw: the odd number
/// closest to 2 to the power 64 divided by the golden ratio, as the
/// `SplitMix64` generator uses.
const RANDOM_INCREMENT: u64 = 0x9E37_79B9_7F4A_7C15;
/// First multiplier of the `SplitMix64` output mixing.
const RANDOM_FIRST_MULTIPLIER: u64 = 0xBF58_476D_1CE4_E5B9;
/// Second multiplier of the `SplitMix64` output mixing.
const RANDOM_SECOND_MULTIPLIER: u64 = 0x94D0_49BB_1331_11EB;
/// The three shifts of the `SplitMix64` output mixing.
const RANDOM_SHIFTS: [u32; 3] = [30, 27, 31];
/// Number of values a draw between 0 and 1 can take.
const RANDOM_UNIT_STEPS: f32 = 65_536.0;

/// How bad a simulated connection is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinkConditions {
    /// Time added to a round trip; each direction adds half of it.
    pub added_ping: Duration,
    /// How far from that half the delay of one datagram may be, either way.
    pub irregularity: Duration,
    /// Share of the datagrams dropped in each direction, from 0 to 1.
    pub loss: f32,
}

/// Numbers that look random and are the same for the same seed
/// (`SplitMix64`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct SeededRandom {
    state: u64,
}

impl SeededRandom {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next(&mut self) -> u64 {
        self.state = self.state.wrapping_add(RANDOM_INCREMENT);
        let mut mixed = self.state;
        mixed = (mixed ^ (mixed >> RANDOM_SHIFTS[0])).wrapping_mul(RANDOM_FIRST_MULTIPLIER);
        mixed = (mixed ^ (mixed >> RANDOM_SHIFTS[1])).wrapping_mul(RANDOM_SECOND_MULTIPLIER);
        mixed ^ (mixed >> RANDOM_SHIFTS[2])
    }

    /// A number from 0 included to 1 excluded.
    fn unit(&mut self) -> f32 {
        let [.., high, highest] = self.next().to_le_bytes();
        f32::from(u16::from_le_bytes([high, highest])) / RANDOM_UNIT_STEPS
    }
}

/// What the owner of a simulator tells it.
#[derive(Debug, Clone, Copy)]
struct Shared {
    now: Instant,
    /// Nothing while the simulator is switched off.
    conditions: Option<LinkConditions>,
}

/// The handle through which the owner of a [`SimulatedTransport`] tells it
/// the time and how bad the connection is, once the transport itself has
/// been handed to a connection.
#[derive(Debug, Clone)]
pub struct SimulatorControl {
    shared: Arc<Mutex<Shared>>,
}

impl SimulatorControl {
    /// Tells the simulator what time it is. Datagrams held until then are
    /// let through the next time the transport is used.
    pub fn set_time(&self, now: Instant) {
        self.lock().now = now;
    }

    /// Switches the simulator on with these conditions, or off with none.
    /// Switched off, it lets through at once everything it was holding.
    pub fn set_conditions(&self, conditions: Option<LinkConditions>) {
        self.lock().conditions = conditions;
    }

    /// The conditions in use; nothing while the simulator is off.
    #[must_use]
    pub fn conditions(&self) -> Option<LinkConditions> {
        self.lock().conditions
    }

    /// What was last told. It is plain data that no panic can leave half
    /// changed, so it stays usable after another thread panicked.
    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A datagram being held back.
#[derive(Debug)]
struct Held {
    release_at: Instant,
    peer: PeerAddress,
    datagram: Vec<u8>,
}

/// Datagrams being held back in one direction, the next to release first.
/// Those released at the same time stay in the order they came.
#[derive(Debug, Default)]
struct HeldQueue {
    held: VecDeque<Held>,
}

impl HeldQueue {
    fn hold(&mut self, release_at: Instant, peer: PeerAddress, datagram: &[u8]) {
        let position = self
            .held
            .partition_point(|held| held.release_at <= release_at);
        self.held.insert(
            position,
            Held {
                release_at,
                peer,
                datagram: datagram.to_vec(),
            },
        );
    }

    /// The next datagram to let through at `now`, or whatever is held when
    /// nothing has to be held any more.
    fn release(&mut self, now: Instant, is_holding: bool) -> Option<Held> {
        let is_due = self
            .held
            .front()
            .is_some_and(|held| !is_holding || held.release_at <= now);
        if is_due { self.held.pop_front() } else { None }
    }
}

/// A [`Transport`] that makes another one behave like a bad connection.
/// Switched off, which it is at first, it changes nothing.
pub struct SimulatedTransport {
    inner: Box<dyn Transport>,
    shared: Arc<Mutex<Shared>>,
    random: SeededRandom,
    outgoing: HeldQueue,
    incoming: HeldQueue,
    buffer: Vec<u8>,
}

impl SimulatedTransport {
    /// Wraps `inner`. The same `seed` gives the same delays and losses.
    /// Returns the transport and the handle that drives it.
    #[must_use]
    pub fn new(inner: Box<dyn Transport>, seed: u64, now: Instant) -> (Self, SimulatorControl) {
        let shared = Arc::new(Mutex::new(Shared {
            now,
            conditions: None,
        }));
        let control = SimulatorControl {
            shared: Arc::clone(&shared),
        };
        let transport = Self {
            inner,
            shared,
            random: SeededRandom::new(seed),
            outgoing: HeldQueue::default(),
            incoming: HeldQueue::default(),
            buffer: vec![0; MAX_DATAGRAM_SIZE + 1],
        };
        (transport, control)
    }

    fn shared(&self) -> Shared {
        *self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// When a datagram that shows up at `now` is let through, or nothing
    /// when it is dropped.
    fn fate(&mut self, conditions: LinkConditions, now: Instant) -> Option<Instant> {
        if self.random.unit() < conditions.loss {
            return None;
        }
        let half_ping = conditions.added_ping / 2;
        let spread = conditions.irregularity.mul_f32(self.random.unit() * 2.0);
        let delay = (half_ping + spread).saturating_sub(conditions.irregularity);
        Some(now + delay)
    }

    /// Hands the inner transport what was held long enough.
    fn release_outgoing(&mut self, shared: Shared) {
        while let Some(held) = self
            .outgoing
            .release(shared.now, shared.conditions.is_some())
        {
            self.inner.send(held.peer, &held.datagram);
        }
    }

    /// Takes in everything that reached the inner transport.
    fn collect_incoming(&mut self, shared: Shared) {
        while let Some((from, length)) = self.inner.receive(&mut self.buffer) {
            let release_at = match shared.conditions {
                Some(conditions) => self.fate(conditions, shared.now),
                None => Some(shared.now),
            };
            if let (Some(release_at), Some(datagram)) = (release_at, self.buffer.get(..length)) {
                self.incoming.hold(release_at, from, datagram);
            }
        }
    }
}

impl Transport for SimulatedTransport {
    fn send(&mut self, to: PeerAddress, datagram: &[u8]) {
        let shared = self.shared();
        self.release_outgoing(shared);
        match shared.conditions {
            Some(conditions) => {
                if let Some(release_at) = self.fate(conditions, shared.now) {
                    self.outgoing.hold(release_at, to, datagram);
                }
            }
            None => self.inner.send(to, datagram),
        }
    }

    fn receive(&mut self, buffer: &mut [u8]) -> Option<(PeerAddress, usize)> {
        let shared = self.shared();
        self.release_outgoing(shared);
        self.collect_incoming(shared);
        let held = self
            .incoming
            .release(shared.now, shared.conditions.is_some())?;
        let length = held.datagram.len().min(buffer.len());
        buffer
            .get_mut(..length)?
            .copy_from_slice(held.datagram.get(..length)?);
        Some((held.peer, length))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{MemoryNetwork, MemoryTransport};

    const TICK: Duration = Duration::from_millis(1);
    const NORMAL: LinkConditions = LinkConditions {
        added_ping: Duration::from_millis(150),
        irregularity: Duration::from_millis(20),
        loss: 0.02,
    };
    const DELAY_ONLY: LinkConditions = LinkConditions {
        added_ping: Duration::from_millis(100),
        irregularity: Duration::ZERO,
        loss: 0.0,
    };

    /// A simulated endpoint, a plain one it talks to, and the clock.
    struct Bench {
        near: SimulatedTransport,
        control: SimulatorControl,
        far: MemoryTransport,
        now: Instant,
    }

    impl Bench {
        fn new(seed: u64, conditions: Option<LinkConditions>) -> Self {
            let network = MemoryNetwork::new();
            let now = Instant::now();
            let (near, control) = SimulatedTransport::new(Box::new(network.endpoint()), seed, now);
            control.set_conditions(conditions);
            Self {
                near,
                control,
                far: network.endpoint(),
                now,
            }
        }

        fn wait(&mut self, duration: Duration) {
            self.now += duration;
            self.control.set_time(self.now);
        }

        /// Sends `count` numbered datagrams from the simulated side, one per
        /// millisecond, and returns how long each took to arrive, if it did.
        fn send_numbered(&mut self, count: u16) -> Vec<Option<Duration>> {
            let start = self.now;
            let mut arrivals = vec![None; usize::from(count)];
            let mut buffer = [0; 8];
            for tick in 0..count + 1_000 {
                if tick < count {
                    self.near.send(self.far.address(), &tick.to_le_bytes());
                }
                // Reading is what lets the simulator release what is due.
                assert_eq!(self.near.receive(&mut buffer), None);
                while let Some((_, length)) = self.far.receive(&mut buffer) {
                    assert_eq!(length, 2);
                    let number = u16::from_le_bytes([buffer[0], buffer[1]]);
                    let sent_at = TICK * u32::from(number);
                    arrivals[usize::from(number)] =
                        Some(self.now.duration_since(start).saturating_sub(sent_at));
                }
                self.wait(TICK);
            }
            arrivals
        }
    }

    #[test]
    fn switched_off_it_changes_nothing() {
        let mut bench = Bench::new(1, None);
        let mut buffer = [0; 8];
        bench.near.send(bench.far.address(), &[1, 2, 3]);
        let (near_address, _) = bench.far.receive(&mut buffer).unwrap();
        bench.far.send(near_address, &[4, 5]);
        assert_eq!(
            bench.near.receive(&mut buffer),
            Some((bench.far.address(), 2))
        );
        assert_eq!(buffer[..2], [4, 5]);
    }

    #[test]
    fn each_direction_is_delayed_by_half_the_added_ping() {
        let mut bench = Bench::new(1, Some(DELAY_ONLY));
        let mut buffer = [0; 8];
        bench.near.send(bench.far.address(), &[1]);
        bench.wait(Duration::from_millis(49));
        assert_eq!(bench.near.receive(&mut buffer), None);
        assert_eq!(bench.far.receive(&mut buffer), None);
        bench.wait(Duration::from_millis(1));
        assert_eq!(bench.near.receive(&mut buffer), None);
        let (near_address, _) = bench.far.receive(&mut buffer).unwrap();

        bench.far.send(near_address, &[2]);
        assert_eq!(bench.near.receive(&mut buffer), None);
        bench.wait(Duration::from_millis(49));
        assert_eq!(bench.near.receive(&mut buffer), None);
        bench.wait(Duration::from_millis(1));
        assert_eq!(
            bench.near.receive(&mut buffer),
            Some((bench.far.address(), 1))
        );
    }

    #[test]
    fn delay_irregularity_and_loss_match_the_settings() {
        const COUNT: u16 = 5_000;
        let arrivals = Bench::new(7, Some(NORMAL)).send_numbered(COUNT);
        let delays: Vec<Duration> = arrivals.iter().flatten().copied().collect();
        let arrived = f32::from(u16::try_from(delays.len()).unwrap());
        let loss = 1.0 - arrived / f32::from(COUNT);
        assert!((loss - NORMAL.loss).abs() < 0.006, "{loss}");

        let shortest = delays.iter().min().unwrap();
        let longest = delays.iter().max().unwrap();
        // Half the ping, 20 ms either way, seen at the next millisecond.
        assert!(*shortest >= Duration::from_millis(55), "{shortest:?}");
        assert!(*shortest <= Duration::from_millis(57), "{shortest:?}");
        assert!(*longest >= Duration::from_millis(94), "{longest:?}");
        assert!(*longest <= Duration::from_millis(96), "{longest:?}");
        let mean = delays.iter().sum::<Duration>() / u32::try_from(delays.len()).unwrap();
        assert!(mean.abs_diff(Duration::from_millis(75)) < Duration::from_millis(2));
    }

    #[test]
    fn irregular_delays_make_datagrams_overtake_each_other() {
        let mut bench = Bench::new(3, Some(NORMAL));
        let mut buffer = [0; 8];
        for number in 0..200_u8 {
            bench.near.send(bench.far.address(), &[number]);
            bench.wait(TICK);
        }
        bench.wait(Duration::from_secs(1));
        assert_eq!(bench.near.receive(&mut buffer), None);
        let mut order = Vec::new();
        while bench.far.receive(&mut buffer).is_some() {
            order.push(buffer[0]);
        }
        assert!(order.len() > 180);
        assert!(order.windows(2).any(|pair| pair[0] > pair[1]));
    }

    #[test]
    fn the_same_seed_gives_the_same_outcome_and_another_seed_another() {
        let first = Bench::new(11, Some(NORMAL)).send_numbered(500);
        let again = Bench::new(11, Some(NORMAL)).send_numbered(500);
        let other = Bench::new(12, Some(NORMAL)).send_numbered(500);
        assert_eq!(first, again);
        assert_ne!(first, other);
    }

    #[test]
    fn switching_it_off_delivers_what_was_held_back() {
        let mut bench = Bench::new(1, Some(DELAY_ONLY));
        let mut buffer = [0; 8];
        bench.near.send(bench.far.address(), &[0]);
        bench.wait(Duration::from_millis(60));
        assert_eq!(bench.near.receive(&mut buffer), None);
        let (near_address, _) = bench.far.receive(&mut buffer).unwrap();
        // One datagram held on its way out, one on its way in.
        bench.near.send(bench.far.address(), &[1]);
        bench.far.send(near_address, &[2]);
        assert_eq!(bench.near.receive(&mut buffer), None);
        assert_eq!(bench.far.receive(&mut buffer), None);

        bench.control.set_conditions(None);
        assert_eq!(bench.control.conditions(), None);
        assert_eq!(
            bench.near.receive(&mut buffer),
            Some((bench.far.address(), 1))
        );
        assert_eq!(buffer[0], 2);
        assert_eq!(bench.far.receive(&mut buffer), Some((near_address, 1)));
        assert_eq!(buffer[0], 1);
    }

    #[test]
    fn a_complete_cut_lets_nothing_through() {
        let cut = LinkConditions {
            loss: 1.0,
            ..NORMAL
        };
        let arrivals = Bench::new(5, Some(cut)).send_numbered(200);
        assert!(arrivals.iter().all(Option::is_none));
    }
}
