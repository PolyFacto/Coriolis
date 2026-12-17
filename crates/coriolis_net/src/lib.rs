//! The Coriolis network protocol.
//!
//! A client and a server exchange datagrams through a [`Transport`]: UDP
//! between machines, memory inside one program and in headless tests. On top
//! of it this crate provides the packet formats, written by hand with
//! explicit byte layouts, the handshake that admits a client, and for each
//! link its ping, its losses, its data rates and how long it has been
//! silent.
//!
//! Nothing here is reliable or ordered: a datagram may be lost, repeated or
//! arrive late. What must not be lost is repeated by its sender until the
//! other side says it has it.
//!
//! Step 3a limits, accepted by the owner: nothing is encrypted and players
//! are not identified, so a server must stay on one machine or a local
//! network.

mod channel;
mod client;
mod intents;
mod packet;
mod server;
mod simulator;
mod transport;

pub use channel::LinkStats;
pub use client::{
    ClientConnection, ConnectionFailure, ConnectionSettings, ConnectionState, RandomnessError,
};
pub use intents::IntentSender;
pub use packet::{
    ClientMessage, IntentAck, MAX_INTENTS_PER_PACKET, MAX_PLAYERS, MAX_TUNING_TEXT_LENGTH,
    Placement, PlayerId, PlayerSnapshot, RefusalReason, ServerMessage, ServerStats, Snapshot,
    Version,
};
pub use server::{EndpointSettings, LeaveReason, ServerEndpoint, ServerEvent};
pub use simulator::{LinkConditions, SimulatedTransport, SimulatorControl};
pub use transport::{MemoryNetwork, MemoryTransport, PeerAddress, Transport, UdpTransport};
