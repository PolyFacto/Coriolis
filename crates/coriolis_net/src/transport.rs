//! Carrying datagrams between programs.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::io::{self, ErrorKind};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Most datagrams kept for an in-memory endpoint that does not read them.
/// Beyond it the oldest are dropped, as a full socket buffer would.
const MEMORY_INBOX_CAPACITY: usize = 4096;

/// Most errors skipped in a row when reading a socket before giving up
/// until the next call. See [`UdpTransport`] for which errors are skipped.
const MAX_SKIPPED_RECEIVE_ERRORS: usize = 64;

/// Where a datagram comes from or goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PeerAddress {
    /// A machine and a port on the network.
    Udp(SocketAddr),
    /// An endpoint of a [`MemoryNetwork`].
    Memory(u32),
}

impl fmt::Display for PeerAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Udp(address) => write!(f, "{address}"),
            Self::Memory(endpoint) => write!(f, "memory endpoint {endpoint}"),
        }
    }
}

/// Sends and receives datagrams without ever waiting.
pub trait Transport: Send {
    /// Sends one datagram. Nothing says whether it arrives: a datagram that
    /// cannot be sent is a datagram lost.
    fn send(&mut self, to: PeerAddress, datagram: &[u8]);

    /// Copies the next datagram that arrived into `buffer` and reports its
    /// sender and its length; a datagram longer than the buffer is cut.
    /// Returns nothing when none is waiting.
    fn receive(&mut self, buffer: &mut [u8]) -> Option<(PeerAddress, usize)>;
}

/// Datagrams waiting for each endpoint of a [`MemoryNetwork`].
#[derive(Debug, Default)]
struct Inboxes {
    next_endpoint: u32,
    waiting: HashMap<u32, VecDeque<(u32, Vec<u8>)>>,
}

/// A network that lives in memory and loses nothing, for headless tests and
/// for the server a client runs inside itself. It opens no port.
#[derive(Debug, Clone, Default)]
pub struct MemoryNetwork {
    inboxes: Arc<Mutex<Inboxes>>,
}

impl MemoryNetwork {
    /// A network with no endpoint.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an endpoint to the network.
    #[must_use]
    pub fn endpoint(&self) -> MemoryTransport {
        let mut inboxes = self.lock();
        let endpoint = inboxes.next_endpoint;
        inboxes.next_endpoint += 1;
        inboxes.waiting.insert(endpoint, VecDeque::new());
        MemoryTransport {
            network: self.clone(),
            endpoint,
        }
    }

    /// The inboxes. They hold plain data that no panic can leave half
    /// changed, so they stay usable after another thread panicked.
    fn lock(&self) -> MutexGuard<'_, Inboxes> {
        self.inboxes.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One endpoint of a [`MemoryNetwork`]. Datagrams sent to it after it is
/// dropped are lost.
#[derive(Debug)]
pub struct MemoryTransport {
    network: MemoryNetwork,
    endpoint: u32,
}

impl MemoryTransport {
    /// The address other endpoints reach this one at.
    #[must_use]
    pub fn address(&self) -> PeerAddress {
        PeerAddress::Memory(self.endpoint)
    }
}

impl Transport for MemoryTransport {
    fn send(&mut self, to: PeerAddress, datagram: &[u8]) {
        let PeerAddress::Memory(to) = to else {
            return;
        };
        let mut inboxes = self.network.lock();
        if let Some(inbox) = inboxes.waiting.get_mut(&to) {
            if inbox.len() >= MEMORY_INBOX_CAPACITY {
                inbox.pop_front();
            }
            inbox.push_back((self.endpoint, datagram.to_vec()));
        }
    }

    fn receive(&mut self, buffer: &mut [u8]) -> Option<(PeerAddress, usize)> {
        let (from, datagram) = self
            .network
            .lock()
            .waiting
            .get_mut(&self.endpoint)?
            .pop_front()?;
        let length = datagram.len().min(buffer.len());
        buffer
            .get_mut(..length)?
            .copy_from_slice(datagram.get(..length)?);
        Some((PeerAddress::Memory(from), length))
    }
}

impl Drop for MemoryTransport {
    fn drop(&mut self) {
        self.network.lock().waiting.remove(&self.endpoint);
    }
}

/// Datagrams over UDP, on a socket of the standard library that never
/// blocks.
///
/// On Windows, reading a socket reports an error when a datagram sent
/// earlier reached a machine where nobody listens. That says nothing about
/// the datagrams still waiting, so such errors are skipped.
#[derive(Debug)]
pub struct UdpTransport {
    socket: UdpSocket,
}

impl UdpTransport {
    /// Opens a socket on the given address of this machine.
    ///
    /// # Errors
    ///
    /// Fails when the operating system refuses, for example because the
    /// port is taken.
    pub fn bind(address: SocketAddr) -> io::Result<Self> {
        let socket = UdpSocket::bind(address)?;
        socket.set_nonblocking(true)?;
        Ok(Self { socket })
    }

    /// Opens a socket on a port chosen by the operating system, able to
    /// reach `peer`.
    ///
    /// # Errors
    ///
    /// Fails when the operating system refuses.
    pub fn bind_to_reach(peer: SocketAddr) -> io::Result<Self> {
        Self::bind(match peer {
            SocketAddr::V4(_) => SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)),
            SocketAddr::V6(_) => SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0)),
        })
    }

    /// The address and port the socket listens on.
    ///
    /// # Errors
    ///
    /// Fails when the operating system cannot tell.
    pub fn local_address(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }
}

impl Transport for UdpTransport {
    fn send(&mut self, to: PeerAddress, datagram: &[u8]) {
        let PeerAddress::Udp(to) = to else {
            return;
        };
        if let Err(error) = self.socket.send_to(datagram, to) {
            tracing::trace!("a datagram to {to} could not be sent: {error}");
        }
    }

    fn receive(&mut self, buffer: &mut [u8]) -> Option<(PeerAddress, usize)> {
        for _ in 0..MAX_SKIPPED_RECEIVE_ERRORS {
            match self.socket.recv_from(buffer) {
                Ok((length, from)) => return Some((PeerAddress::Udp(from), length)),
                Err(error) if error.kind() == ErrorKind::WouldBlock => return None,
                Err(error) => tracing::trace!("reading the socket failed: {error}"),
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;

    /// Longest wait for a datagram to cross the loopback interface.
    const PATIENCE: Duration = Duration::from_secs(10);

    #[test]
    fn memory_endpoints_exchange_datagrams_in_order() {
        let network = MemoryNetwork::new();
        let (mut first, mut second) = (network.endpoint(), network.endpoint());
        first.send(second.address(), &[1, 2, 3]);
        first.send(second.address(), &[4]);
        let mut buffer = [0; 8];
        assert_eq!(second.receive(&mut buffer), Some((first.address(), 3)));
        assert_eq!(buffer[..3], [1, 2, 3]);
        assert_eq!(second.receive(&mut buffer), Some((first.address(), 1)));
        assert_eq!(second.receive(&mut buffer), None);
        assert_eq!(first.receive(&mut buffer), None);
    }

    #[test]
    fn a_datagram_longer_than_the_buffer_is_cut() {
        let network = MemoryNetwork::new();
        let (mut first, mut second) = (network.endpoint(), network.endpoint());
        first.send(second.address(), &[1, 2, 3, 4]);
        let mut buffer = [0; 2];
        assert_eq!(second.receive(&mut buffer), Some((first.address(), 2)));
        assert_eq!(buffer, [1, 2]);
    }

    #[test]
    fn datagrams_to_an_endpoint_that_is_gone_are_lost() {
        let network = MemoryNetwork::new();
        let mut first = network.endpoint();
        let gone = network.endpoint().address();
        first.send(gone, &[1]);
        first.send(
            PeerAddress::Udp(SocketAddr::from((Ipv4Addr::LOCALHOST, 9))),
            &[1],
        );
        let mut buffer = [0; 2];
        assert_eq!(first.receive(&mut buffer), None);
    }

    #[test]
    fn an_endpoint_that_never_reads_keeps_only_the_latest_datagrams() {
        let network = MemoryNetwork::new();
        let (mut first, mut second) = (network.endpoint(), network.endpoint());
        for index in 0..=MEMORY_INBOX_CAPACITY {
            first.send(second.address(), &[u8::from(index == 0)]);
        }
        let mut buffer = [0; 1];
        let mut count = 0;
        while second.receive(&mut buffer).is_some() {
            assert_eq!(buffer, [0]);
            count += 1;
        }
        assert_eq!(count, MEMORY_INBOX_CAPACITY);
    }

    #[test]
    fn udp_sockets_exchange_datagrams_over_the_loopback_interface() {
        let any_port = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
        let mut first = UdpTransport::bind(any_port).unwrap();
        let mut second = UdpTransport::bind(any_port).unwrap();
        let first_address = PeerAddress::Udp(first.local_address().unwrap());
        let second_address = PeerAddress::Udp(second.local_address().unwrap());
        let mut buffer = [0; 16];
        assert_eq!(second.receive(&mut buffer), None);

        first.send(second_address, &[7, 8, 9]);
        let start = Instant::now();
        let received = loop {
            if let Some(received) = second.receive(&mut buffer) {
                break received;
            }
            assert!(start.elapsed() < PATIENCE, "the datagram never arrived");
            thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(received, (first_address, 3));
        assert_eq!(buffer[..3], [7, 8, 9]);
    }
}
