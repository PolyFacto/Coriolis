//! The server's side of the protocol: admitting clients and exchanging
//! messages with them.

use std::time::{Duration, Instant};

use crate::channel::{Channel, LinkStats};
use crate::packet::{
    ClientMessage, MAX_DATAGRAM_SIZE, Packet, PlayerId, RefusalReason, ServerMessage, Version,
    session_token,
};
use crate::transport::{PeerAddress, Transport};

/// Most clients remembered between their request and their proof. Beyond
/// it the oldest is forgotten and has to ask again.
const MAX_PENDING_HANDSHAKES: usize = 64;

/// How long a client has to prove itself after its request.
const HANDSHAKE_LIFETIME: Duration = Duration::from_secs(5);

/// Most datagrams read in one call, so that a flood cannot hold a
/// simulation step for long.
const MAX_DATAGRAMS_PER_POLL: usize = 2048;

/// How an endpoint admits clients.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointSettings {
    /// Most clients admitted at once.
    pub max_players: usize,
    /// How long a client may stay silent before it is dropped.
    pub silence_timeout: Duration,
    /// Simulation rate told to the clients.
    pub steps_per_second: u16,
    /// The version clients must have.
    pub version: Version,
    /// The name of the scene, told to the clients: at most
    /// [`crate::MAX_SCENE_NAME_LENGTH`] bytes.
    pub scene: String,
    /// The seed the draws of the raid come from, told to the clients.
    pub raid_seed: u64,
}

/// Why a client is no longer connected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeaveReason {
    /// It said it was closing.
    Closed,
    /// It stayed silent for too long.
    Silent,
    /// The same address connected again.
    Reconnected,
}

/// Something that happened on the network since the last call.
#[derive(Debug, Clone, PartialEq)]
pub enum ServerEvent {
    /// A client was admitted.
    Joined {
        /// The number it was given.
        player: PlayerId,
        /// Where it connects from.
        address: PeerAddress,
    },
    /// A client is no longer connected.
    Left {
        /// The number it had.
        player: PlayerId,
        /// Where it connected from.
        address: PeerAddress,
        /// Why.
        reason: LeaveReason,
    },
    /// A client was not admitted.
    Refused {
        /// Where it asked from.
        address: PeerAddress,
        /// Why.
        reason: RefusalReason,
    },
    /// An admitted client sent a message.
    Received {
        /// Who sent it.
        player: PlayerId,
        /// The message.
        message: ClientMessage,
    },
}

/// A client between its request and its proof.
#[derive(Debug, Clone, Copy)]
struct PendingHandshake {
    address: PeerAddress,
    client_salt: u64,
    server_salt: u64,
    asked_at: Instant,
}

/// An admitted client.
#[derive(Debug)]
struct Client {
    address: PeerAddress,
    token: u64,
    player: PlayerId,
    channel: Channel,
}

/// The server's end of every link with its clients.
pub struct ServerEndpoint {
    transport: Box<dyn Transport>,
    settings: EndpointSettings,
    pending: Vec<PendingHandshake>,
    clients: Vec<Client>,
    buffer: Vec<u8>,
}

impl ServerEndpoint {
    /// An endpoint with no client, listening on `transport`.
    #[must_use]
    pub fn new(transport: Box<dyn Transport>, settings: EndpointSettings) -> Self {
        Self {
            transport,
            settings,
            pending: Vec::new(),
            clients: Vec::new(),
            // One byte more than the longest packet, so that a datagram
            // that is too long is seen as such instead of being cut.
            buffer: vec![0; MAX_DATAGRAM_SIZE + 1],
        }
    }

    /// Number of clients admitted.
    #[must_use]
    pub fn player_count(&self) -> usize {
        self.clients.len()
    }

    /// The clients admitted, in no particular order.
    pub fn players(&self) -> impl Iterator<Item = PlayerId> {
        self.clients.iter().map(|client| client.player)
    }

    /// What is known about the link with a client.
    pub fn stats(&mut self, player: PlayerId, now: Instant) -> Option<LinkStats> {
        let client = self.clients.iter_mut().find(|c| c.player == player)?;
        Some(client.channel.stats(now))
    }

    /// Reads everything that arrived and reports what happened, in order.
    /// Clients that stayed silent for too long are dropped.
    pub fn poll(&mut self, now: Instant) -> Vec<ServerEvent> {
        let mut events = Vec::new();
        for _ in 0..MAX_DATAGRAMS_PER_POLL {
            let Some((from, length)) = self.transport.receive(&mut self.buffer) else {
                break;
            };
            // Anything that cannot be read is ignored: it may be noise, an
            // attack or another program.
            let packet = self.buffer.get(..length).map(Packet::decode);
            if let Some(Ok(packet)) = packet {
                self.handle(from, packet, length, now, &mut events);
            }
        }
        self.pending
            .retain(|pending| now.saturating_duration_since(pending.asked_at) < HANDSHAKE_LIFETIME);
        let timeout = self.settings.silence_timeout;
        self.clients.retain(|client| {
            let is_silent = client.channel.silence(now) > timeout;
            if is_silent {
                events.push(ServerEvent::Left {
                    player: client.player,
                    address: client.address,
                    reason: LeaveReason::Silent,
                });
            }
            !is_silent
        });
        events
    }

    /// Sends a message to a client. Nothing happens when the player is not
    /// connected.
    pub fn send(&mut self, player: PlayerId, message: ServerMessage, now: Instant) {
        let Some(client) = self.clients.iter_mut().find(|c| c.player == player) else {
            return;
        };
        let datagram = Packet::FromServer {
            token: client.token,
            header: client.channel.next_header(now),
            message,
        }
        .encode();
        client.channel.count_sent(datagram.len(), now);
        self.transport.send(client.address, &datagram);
    }

    fn handle(
        &mut self,
        from: PeerAddress,
        packet: Packet,
        length: usize,
        now: Instant,
        events: &mut Vec<ServerEvent>,
    ) {
        match packet {
            Packet::ConnectRequest {
                version,
                client_salt,
            } => self.handle_request(from, &version, client_salt, now, events),
            Packet::ChallengeResponse { token } => self.handle_proof(from, token, now, events),
            Packet::FromClient {
                token,
                header,
                message,
            } => {
                let Some(index) = self.client_index(from, token) else {
                    return;
                };
                let Some(client) = self.clients.get_mut(index) else {
                    return;
                };
                if !client.channel.receive(&header, length, now) {
                    return;
                }
                let player = client.player;
                if message == ClientMessage::Disconnect {
                    self.clients.swap_remove(index);
                    events.push(ServerEvent::Left {
                        player,
                        address: from,
                        reason: LeaveReason::Closed,
                    });
                } else {
                    events.push(ServerEvent::Received { player, message });
                }
            }
            // What only a server sends is not for a server to read.
            Packet::Challenge { .. }
            | Packet::Accepted { .. }
            | Packet::Refused { .. }
            | Packet::FromServer { .. } => {}
        }
    }

    /// A client asks to be admitted: it is sent a number to prove that it
    /// receives what is sent to its address.
    fn handle_request(
        &mut self,
        from: PeerAddress,
        version: &Version,
        client_salt: u64,
        now: Instant,
        events: &mut Vec<ServerEvent>,
    ) {
        if *version != self.settings.version {
            let reason = RefusalReason::VersionMismatch {
                server: self.settings.version.clone(),
            };
            self.refuse(from, client_salt, reason, events);
            return;
        }
        let known = self
            .pending
            .iter()
            .find(|pending| pending.address == from && pending.client_salt == client_salt);
        let server_salt = if let Some(known) = known {
            known.server_salt
        } else {
            let Ok(server_salt) = getrandom::u64() else {
                tracing::error!("no random number could be drawn: {from} cannot be admitted");
                return;
            };
            self.pending.retain(|pending| pending.address != from);
            if self.pending.len() >= MAX_PENDING_HANDSHAKES {
                self.pending.remove(0);
            }
            self.pending.push(PendingHandshake {
                address: from,
                client_salt,
                server_salt,
                asked_at: now,
            });
            server_salt
        };
        let challenge = Packet::Challenge {
            client_salt,
            server_salt,
        };
        self.transport.send(from, &challenge.encode());
    }

    /// A client sends its proof: it is admitted when the proof is right and
    /// a place is free.
    fn handle_proof(
        &mut self,
        from: PeerAddress,
        token: u64,
        now: Instant,
        events: &mut Vec<ServerEvent>,
    ) {
        // The acceptance may have been lost: it is sent again.
        if let Some(client) = self
            .client_index(from, token)
            .and_then(|i| self.clients.get(i))
        {
            let accepted = self.accepted(client);
            self.transport.send(from, &accepted.encode());
            return;
        }
        let Some(index) = self.pending.iter().position(|pending| {
            pending.address == from
                && session_token(pending.client_salt, pending.server_salt) == token
        }) else {
            return;
        };
        let pending = self.pending.swap_remove(index);
        if let Some(previous) = self.clients.iter().position(|c| c.address == from) {
            let previous = self.clients.swap_remove(previous);
            events.push(ServerEvent::Left {
                player: previous.player,
                address: from,
                reason: LeaveReason::Reconnected,
            });
        }
        let free_number = (0..=u8::MAX)
            .map(PlayerId)
            .find(|number| self.clients.iter().all(|c| c.player != *number));
        let player = match free_number {
            Some(player) if self.clients.len() < self.settings.max_players => player,
            _ => {
                self.refuse(from, pending.client_salt, RefusalReason::ServerFull, events);
                return;
            }
        };
        let client = Client {
            address: from,
            token,
            player,
            channel: Channel::new(now),
        };
        let accepted = self.accepted(&client);
        self.transport.send(from, &accepted.encode());
        self.clients.push(client);
        events.push(ServerEvent::Joined {
            player,
            address: from,
        });
    }

    fn accepted(&self, client: &Client) -> Packet {
        Packet::Accepted {
            token: client.token,
            player: client.player,
            steps_per_second: self.settings.steps_per_second,
            raid_seed: self.settings.raid_seed,
            scene: self.settings.scene.clone(),
        }
    }

    fn refuse(
        &mut self,
        address: PeerAddress,
        client_salt: u64,
        reason: RefusalReason,
        events: &mut Vec<ServerEvent>,
    ) {
        let refused = Packet::Refused {
            client_salt,
            reason: reason.clone(),
        };
        self.transport.send(address, &refused.encode());
        events.push(ServerEvent::Refused { address, reason });
    }

    /// Where the client with this address and this session number is.
    fn client_index(&self, address: PeerAddress, token: u64) -> Option<usize> {
        self.clients
            .iter()
            .position(|client| client.address == address && client.token == token)
    }
}
