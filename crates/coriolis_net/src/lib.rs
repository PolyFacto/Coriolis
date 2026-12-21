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
mod events;
mod intents;
mod packet;
mod server;
mod simulator;
mod transport;
mod tuning;

pub use channel::LinkStats;
pub use client::{
    ClientConnection, ConnectionFailure, ConnectionSettings, ConnectionState, RandomnessError,
};
pub use events::{EventInbox, EventOutbox};
pub use intents::IntentSender;
pub use packet::{
    CharacterId, CharacterSnapshot, ClientMessage, ClientReport, Compensation, Hit, IntentAck,
    JudgedTarget, MAX_INTENTS_PER_PACKET, MAX_NOTICE_LENGTH, MAX_OTHER_CHARACTERS, MAX_PLAYERS,
    MAX_SCENE_NAME_LENGTH, MAX_STATUS_LENGTH, MAX_SWITCHES_PER_EVENT, MAX_TUNING_PART_LENGTH,
    MAX_TUNING_PARTS, MAX_TUNING_TEXT_LENGTH, Placement, PlayerId, PlayerSnapshot, RaidEvent,
    RefusalReason, SentIntent, ServerMessage, ServerMoment, ServerStats, ShotEnd, ShotEvent,
    ShotOutcome, ShotPassage, Snapshot, TuningPart, TuningRecord, Version,
};
pub use server::{EndpointSettings, LeaveReason, ServerEndpoint, ServerEvent};
pub use simulator::{LinkConditions, SimulatedTransport, SimulatorControl};
pub use transport::{MemoryNetwork, MemoryTransport, PeerAddress, Transport, UdpTransport};
pub use tuning::TuningAssembly;
