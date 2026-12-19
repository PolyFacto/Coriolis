//! The client's side of the protocol: getting admitted by a server and
//! exchanging messages with it.

use std::fmt;
use std::time::{Duration, Instant};

use thiserror::Error;

use crate::channel::{Channel, LinkStats};
use crate::packet::{
    ClientMessage, MAX_DATAGRAM_SIZE, Packet, PlayerId, RefusalReason, ServerMessage, Version,
    session_token,
};
use crate::transport::{PeerAddress, Transport};

/// Number of times a client says it is closing. Nothing confirms that the
/// server heard it, so it is said more than once.
const DISCONNECT_REPEATS: usize = 3;

/// How a client connects and when it gives up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionSettings {
    /// How long to keep asking a server that does not answer.
    pub connect_timeout: Duration,
    /// Time between two attempts while the server does not answer.
    pub retry_interval: Duration,
    /// How long the server may stay silent before the connection counts as
    /// lost.
    pub silence_timeout: Duration,
    /// The version announced to the server.
    pub version: Version,
}

/// Why a connection was never established.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ConnectionFailure {
    /// The server never answered.
    #[error("the server did not answer")]
    NoAnswer,
    /// The server answered that it does not admit this client.
    #[error("{0}")]
    Refused(RefusalReason),
}

/// Where a connection stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionState {
    /// Asking the server, which has not admitted the client yet.
    Connecting,
    /// Admitted.
    Connected {
        /// The number the server gave this client.
        player: PlayerId,
        /// The server's simulation rate.
        steps_per_second: u16,
        /// The seed the draws of the raid come from, the same for the
        /// server and every client: see
        /// [`coriolis_sim::penetration::round_seed`].
        raid_seed: u64,
        /// The name of the scene the server simulates.
        scene: String,
    },
    /// Never established.
    Failed(ConnectionFailure),
    /// Established, then the server fell silent.
    Lost,
    /// Closed by this client.
    Closed,
}

impl fmt::Display for ConnectionState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Connecting => f.write_str("connecting"),
            Self::Connected { .. } => f.write_str("connected"),
            Self::Failed(failure) => write!(f, "connection failed: {failure}"),
            Self::Lost => f.write_str("connection lost"),
            Self::Closed => f.write_str("closed"),
        }
    }
}

/// The random number of a client could not be drawn.
#[derive(Debug, Error)]
#[error("no random number could be drawn for the connection: {0}")]
pub struct RandomnessError(#[from] getrandom::Error);

/// How far the handshake has gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Handshake {
    /// The request is sent until the server answers with its number.
    Requesting,
    /// The proof is sent until the server accepts or refuses.
    Proving { token: u64 },
}

/// A client's end of its link with a server.
pub struct ClientConnection {
    transport: Box<dyn Transport>,
    server: PeerAddress,
    settings: ConnectionSettings,
    state: ConnectionState,
    handshake: Handshake,
    client_salt: u64,
    started_at: Instant,
    last_attempt: Option<Instant>,
    /// The session number and the link, once admitted.
    session: Option<(u64, Channel)>,
    buffer: Vec<u8>,
}

impl ClientConnection {
    /// Starts connecting to `server` through `transport`. Nothing is sent
    /// before the first call to [`ClientConnection::poll`].
    ///
    /// # Errors
    ///
    /// Fails when the operating system cannot provide a random number.
    pub fn connect(
        transport: Box<dyn Transport>,
        server: PeerAddress,
        settings: ConnectionSettings,
        now: Instant,
    ) -> Result<Self, RandomnessError> {
        Ok(Self {
            transport,
            server,
            settings,
            state: ConnectionState::Connecting,
            handshake: Handshake::Requesting,
            client_salt: getrandom::u64()?,
            started_at: now,
            last_attempt: None,
            session: None,
            // One byte more than the longest packet, so that a datagram
            // that is too long is seen as such instead of being cut.
            buffer: vec![0; MAX_DATAGRAM_SIZE + 1],
        })
    }

    /// The server this connection is with.
    #[must_use]
    pub fn server(&self) -> PeerAddress {
        self.server
    }

    /// Where the connection stands.
    #[must_use]
    pub fn state(&self) -> &ConnectionState {
        &self.state
    }

    /// What is known about the link; nothing before being admitted.
    pub fn stats(&mut self, now: Instant) -> Option<LinkStats> {
        let (_, channel) = self.session.as_mut()?;
        Some(channel.stats(now))
    }

    /// Reads everything that arrived, moves the handshake forward and
    /// returns the messages of the server, in the order they arrived.
    pub fn poll(&mut self, now: Instant) -> Vec<ServerMessage> {
        let mut messages = Vec::new();
        while let Some((from, length)) = self.transport.receive(&mut self.buffer) {
            // Only the server is listened to, and what cannot be read is
            // ignored.
            let packet = self.buffer.get(..length).map(Packet::decode);
            if let (true, Some(Ok(packet))) = (from == self.server, packet) {
                self.handle(packet, length, now, &mut messages);
            }
        }
        match self.state {
            ConnectionState::Connecting => self.keep_asking(now),
            ConnectionState::Connected { .. } => {
                let is_silent = self.session.as_ref().is_some_and(|(_, channel)| {
                    channel.silence(now) > self.settings.silence_timeout
                });
                if is_silent {
                    self.state = ConnectionState::Lost;
                }
            }
            ConnectionState::Failed(_) | ConnectionState::Lost | ConnectionState::Closed => {}
        }
        messages
    }

    /// Sends a message to the server. Nothing happens unless connected.
    pub fn send(&mut self, message: ClientMessage, now: Instant) {
        if !matches!(self.state, ConnectionState::Connected { .. }) {
            return;
        }
        let Some((token, channel)) = self.session.as_mut() else {
            return;
        };
        let datagram = Packet::FromClient {
            token: *token,
            header: channel.next_header(now),
            message,
        }
        .encode();
        channel.count_sent(datagram.len(), now);
        self.transport.send(self.server, &datagram);
    }

    /// Tells the server that this client is closing, and stops talking.
    pub fn close(&mut self, now: Instant) {
        for _ in 0..DISCONNECT_REPEATS {
            self.send(ClientMessage::Disconnect, now);
        }
        self.state = ConnectionState::Closed;
    }

    /// Sends the current packet of the handshake again when it is time to,
    /// and gives up when the server has not answered for too long.
    fn keep_asking(&mut self, now: Instant) {
        if now.saturating_duration_since(self.started_at) >= self.settings.connect_timeout {
            self.state = ConnectionState::Failed(ConnectionFailure::NoAnswer);
            return;
        }
        let is_due = self
            .last_attempt
            .is_none_or(|last| now.saturating_duration_since(last) >= self.settings.retry_interval);
        if !is_due {
            return;
        }
        self.last_attempt = Some(now);
        let packet = match self.handshake {
            Handshake::Requesting => Packet::ConnectRequest {
                version: self.settings.version.clone(),
                client_salt: self.client_salt,
            },
            Handshake::Proving { token } => Packet::ChallengeResponse { token },
        };
        self.transport.send(self.server, &packet.encode());
    }

    fn handle(
        &mut self,
        packet: Packet,
        length: usize,
        now: Instant,
        messages: &mut Vec<ServerMessage>,
    ) {
        let is_connecting = self.state == ConnectionState::Connecting;
        match packet {
            Packet::Challenge {
                client_salt,
                server_salt,
            } if is_connecting
                && self.handshake == Handshake::Requesting
                && client_salt == self.client_salt =>
            {
                self.handshake = Handshake::Proving {
                    token: session_token(client_salt, server_salt),
                };
                // The proof is sent at once rather than at the next attempt.
                self.last_attempt = None;
            }
            Packet::Accepted {
                token,
                player,
                steps_per_second,
                raid_seed,
                scene,
            } if is_connecting && self.handshake == (Handshake::Proving { token }) => {
                self.session = Some((token, Channel::new(now)));
                self.state = ConnectionState::Connected {
                    player,
                    steps_per_second,
                    raid_seed,
                    scene,
                };
            }
            Packet::Refused {
                client_salt,
                reason,
            } if is_connecting && client_salt == self.client_salt => {
                self.state = ConnectionState::Failed(ConnectionFailure::Refused(reason));
            }
            Packet::FromServer {
                token,
                header,
                message,
            } => {
                if let (ConnectionState::Connected { .. }, Some((session, channel))) =
                    (&self.state, self.session.as_mut())
                    && *session == token
                    && channel.receive(&header, length, now)
                {
                    messages.push(message);
                }
            }
            // Anything else is late, repeated, forged or not for a client.
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::{ClientReport, IntentAck, Placement, SentIntent, ServerStats, Snapshot};
    use crate::server::{EndpointSettings, LeaveReason, ServerEndpoint, ServerEvent};
    use crate::transport::{MemoryNetwork, MemoryTransport};

    const STEP: Duration = Duration::from_millis(16);
    const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
    const SILENCE_TIMEOUT: Duration = Duration::from_secs(5);
    const SCENE: &str = "somewhere";
    const RAID_SEED: u64 = 0x0123_4567_89AB_CDEF;

    fn connection_settings() -> ConnectionSettings {
        ConnectionSettings {
            connect_timeout: CONNECT_TIMEOUT,
            retry_interval: Duration::from_millis(250),
            silence_timeout: SILENCE_TIMEOUT,
            version: Version::current(),
        }
    }

    /// A server endpoint, the network it listens on and a shared clock.
    struct Bench {
        network: MemoryNetwork,
        server: ServerEndpoint,
        server_address: PeerAddress,
        now: Instant,
    }

    impl Bench {
        fn with_places(max_players: usize) -> Self {
            let network = MemoryNetwork::new();
            let transport = network.endpoint();
            let server_address = transport.address();
            Self {
                server: ServerEndpoint::new(
                    Box::new(transport),
                    EndpointSettings {
                        max_players,
                        silence_timeout: SILENCE_TIMEOUT,
                        steps_per_second: 60,
                        version: Version::current(),
                        scene: SCENE.to_owned(),
                        raid_seed: RAID_SEED,
                    },
                ),
                network,
                server_address,
                now: Instant::now(),
            }
        }

        fn client(&self) -> ClientConnection {
            self.client_with(connection_settings())
        }

        fn client_with(&self, settings: ConnectionSettings) -> ClientConnection {
            ClientConnection::connect(
                Box::new(self.network.endpoint()),
                self.server_address,
                settings,
                self.now,
            )
            .unwrap()
        }

        /// Lets time pass, both sides reading and answering at each step.
        /// Returns what the server saw happen.
        fn run(&mut self, clients: &mut [&mut ClientConnection], steps: usize) -> Vec<ServerEvent> {
            let mut events = Vec::new();
            for _ in 0..steps {
                self.now += STEP;
                for client in clients.iter_mut() {
                    client.poll(self.now);
                }
                events.extend(self.server.poll(self.now));
            }
            events
        }

        /// A connected client, with the number the server gave it.
        fn connected_client(&mut self) -> (ClientConnection, PlayerId) {
            let mut client = self.client();
            self.run(&mut [&mut client], 4);
            let ConnectionState::Connected { player, .. } = *client.state() else {
                panic!("the client should be connected, not {}", client.state());
            };
            (client, player)
        }
    }

    fn snapshot(step: u32) -> ServerMessage {
        ServerMessage::Snapshot(Snapshot {
            step,
            stats: ServerStats::default(),
            placement: Placement::default(),
            intents: IntentAck::default(),
            weapon: coriolis_sim::weapon::WeaponState::default(),
            projectiles: 0,
            status: Vec::new(),
            players: Vec::new(),
        })
    }

    fn intents(newest: u32) -> ClientMessage {
        ClientMessage::Intents {
            newest,
            intents: vec![SentIntent::default()],
            report: ClientReport::default(),
        }
    }

    #[test]
    fn a_client_is_admitted_and_told_its_number_the_step_rate_the_seed_and_the_scene() {
        let mut bench = Bench::with_places(4);
        let mut client = bench.client();
        assert_eq!(*client.state(), ConnectionState::Connecting);
        let events = bench.run(&mut [&mut client], 4);
        assert_eq!(
            *client.state(),
            ConnectionState::Connected {
                player: PlayerId(0),
                steps_per_second: 60,
                raid_seed: RAID_SEED,
                scene: SCENE.to_owned(),
            }
        );
        assert!(matches!(
            events[..],
            [ServerEvent::Joined {
                player: PlayerId(0),
                ..
            }]
        ));
        assert_eq!(bench.server.player_count(), 1);
    }

    #[test]
    fn messages_travel_both_ways_once_admitted() {
        let mut bench = Bench::with_places(4);
        let (mut client, player) = bench.connected_client();
        client.send(intents(1), bench.now);
        let events = bench.server.poll(bench.now);
        assert_eq!(
            events,
            [ServerEvent::Received {
                player,
                message: intents(1)
            }]
        );
        bench.server.send(player, snapshot(7), bench.now);
        assert_eq!(client.poll(bench.now), [snapshot(7)]);
        assert!(client.stats(bench.now).is_some());
        assert!(bench.server.stats(player, bench.now).is_some());
    }

    #[test]
    fn each_client_gets_its_own_number_and_a_freed_number_is_reused() {
        let mut bench = Bench::with_places(4);
        let (mut first, first_number) = bench.connected_client();
        let (_second, second_number) = bench.connected_client();
        assert_ne!(first_number, second_number);
        first.close(bench.now);
        let events = bench.server.poll(bench.now);
        assert!(matches!(
            events[..],
            [ServerEvent::Left {
                reason: LeaveReason::Closed,
                ..
            }]
        ));
        assert_eq!(*first.state(), ConnectionState::Closed);
        let (_third, third_number) = bench.connected_client();
        assert_eq!(third_number, first_number);
    }

    #[test]
    fn a_full_server_refuses_the_next_client_and_says_why() {
        let mut bench = Bench::with_places(1);
        let (_admitted, _) = bench.connected_client();
        let mut late = bench.client();
        let events = bench.run(&mut [&mut late], 4);
        assert_eq!(
            *late.state(),
            ConnectionState::Failed(ConnectionFailure::Refused(RefusalReason::ServerFull))
        );
        assert!(matches!(
            events[..],
            [ServerEvent::Refused {
                reason: RefusalReason::ServerFull,
                ..
            }]
        ));
        assert_eq!(bench.server.player_count(), 1);
        assert!(late.state().to_string().contains("full"));
    }

    #[test]
    fn a_client_of_another_version_is_refused_and_told_the_servers() {
        let mut bench = Bench::with_places(4);
        for version in [
            Version {
                protocol: Version::current().protocol + 1,
                ..Version::current()
            },
            Version {
                build: "0.0.0-other".to_owned(),
                ..Version::current()
            },
        ] {
            let mut client = bench.client_with(ConnectionSettings {
                version,
                ..connection_settings()
            });
            bench.run(&mut [&mut client], 4);
            assert_eq!(
                *client.state(),
                ConnectionState::Failed(ConnectionFailure::Refused(
                    RefusalReason::VersionMismatch {
                        server: Version::current()
                    }
                ))
            );
            assert!(client.state().to_string().contains("version"));
        }
        assert_eq!(bench.server.player_count(), 0);
    }

    #[test]
    fn a_client_gives_up_when_nobody_answers() {
        let network = MemoryNetwork::new();
        let nobody = network.endpoint().address();
        let start = Instant::now();
        let mut client = ClientConnection::connect(
            Box::new(network.endpoint()),
            nobody,
            connection_settings(),
            start,
        )
        .unwrap();
        client.poll(start + CONNECT_TIMEOUT / 2);
        assert_eq!(*client.state(), ConnectionState::Connecting);
        client.poll(start + CONNECT_TIMEOUT);
        assert_eq!(
            *client.state(),
            ConnectionState::Failed(ConnectionFailure::NoAnswer)
        );
    }

    #[test]
    fn a_client_keeps_asking_until_the_server_is_there() {
        let network = MemoryNetwork::new();
        let mut listener = network.endpoint();
        let start = Instant::now();
        let mut client = ClientConnection::connect(
            Box::new(network.endpoint()),
            listener.address(),
            connection_settings(),
            start,
        )
        .unwrap();
        for step in 0..63 {
            client.poll(start + STEP * step);
        }
        // One second at one attempt every quarter of a second.
        let mut buffer = [0; MAX_DATAGRAM_SIZE];
        let mut attempts = 0;
        while listener.receive(&mut buffer).is_some() {
            attempts += 1;
        }
        assert_eq!(attempts, 4);
    }

    #[test]
    fn a_silent_client_is_dropped_after_the_timeout() {
        let mut bench = Bench::with_places(4);
        let (_client, player) = bench.connected_client();
        bench.now += SILENCE_TIMEOUT / 2;
        assert_eq!(bench.server.poll(bench.now), []);
        bench.now += SILENCE_TIMEOUT;
        let events = bench.server.poll(bench.now);
        assert!(matches!(
            events[..],
            [ServerEvent::Left {
                player: left,
                reason: LeaveReason::Silent,
                ..
            }] if left == player
        ));
        assert_eq!(bench.server.player_count(), 0);
    }

    #[test]
    fn a_client_notices_a_silent_server() {
        let mut bench = Bench::with_places(4);
        let (mut client, _) = bench.connected_client();
        client.poll(bench.now + SILENCE_TIMEOUT / 2);
        assert!(matches!(client.state(), ConnectionState::Connected { .. }));
        client.poll(bench.now + SILENCE_TIMEOUT + STEP);
        assert_eq!(*client.state(), ConnectionState::Lost);
        // Nothing is sent on a lost connection.
        client.send(intents(1), bench.now);
        assert_eq!(bench.server.poll(bench.now), []);
    }

    /// Sends a raw packet from an endpoint, as a forger would.
    fn forge(from: &mut MemoryTransport, to: PeerAddress, packet: &Packet) {
        from.send(to, &packet.encode());
    }

    #[test]
    fn a_request_that_cannot_answer_the_challenge_is_not_admitted() {
        let mut bench = Bench::with_places(4);
        let mut forger = bench.network.endpoint();
        let request = Packet::ConnectRequest {
            version: Version::current(),
            client_salt: 42,
        };
        forge(&mut forger, bench.server_address, &request);
        assert_eq!(bench.server.poll(bench.now), []);
        // The forger never reads the challenge, as when it gave an address
        // that is not its own, and guesses.
        for guess in [0, 42, u64::MAX] {
            let proof = Packet::ChallengeResponse { token: guess };
            forge(&mut forger, bench.server_address, &proof);
        }
        assert_eq!(bench.server.poll(bench.now), []);
        assert_eq!(bench.server.player_count(), 0);
    }

    #[test]
    fn the_proof_of_one_address_does_not_admit_another() {
        let mut bench = Bench::with_places(4);
        let mut honest = bench.network.endpoint();
        let mut forger = bench.network.endpoint();
        let request = Packet::ConnectRequest {
            version: Version::current(),
            client_salt: 42,
        };
        forge(&mut honest, bench.server_address, &request);
        bench.server.poll(bench.now);
        let mut buffer = [0; MAX_DATAGRAM_SIZE];
        let (_, length) = honest.receive(&mut buffer).unwrap();
        let Ok(Packet::Challenge {
            client_salt,
            server_salt,
        }) = Packet::decode(&buffer[..length])
        else {
            panic!("the server should have sent a challenge");
        };
        let proof = Packet::ChallengeResponse {
            token: session_token(client_salt, server_salt),
        };
        forge(&mut forger, bench.server_address, &proof);
        assert_eq!(bench.server.poll(bench.now), []);
        forge(&mut honest, bench.server_address, &proof);
        assert!(matches!(
            bench.server.poll(bench.now)[..],
            [ServerEvent::Joined { .. }]
        ));
    }

    #[test]
    fn messages_under_a_wrong_session_number_or_address_are_ignored() {
        let mut bench = Bench::with_places(4);
        let (mut client, _) = bench.connected_client();
        let mut forger = bench.network.endpoint();
        let header = crate::packet::ChannelHeader {
            sequence: 0,
            ack: None,
        };
        let disconnect = Packet::FromClient {
            token: 1234,
            header,
            message: ClientMessage::Disconnect,
        };
        forge(&mut forger, bench.server_address, &disconnect);
        assert_eq!(bench.server.poll(bench.now), []);
        assert_eq!(bench.server.player_count(), 1);

        // A forger that pretends to be the server is not listened to either.
        let from_nowhere = Packet::FromServer {
            token: 1234,
            header,
            message: snapshot(1),
        };
        let client_address = PeerAddress::Memory(1);
        forge(&mut forger, client_address, &from_nowhere);
        assert_eq!(client.poll(bench.now), []);
    }

    #[test]
    fn a_message_that_arrives_twice_is_delivered_once() {
        // The client talks to the server through a relay that repeats every
        // datagram, as a network can.
        let mut bench = Bench::with_places(4);
        let mut relay = bench.network.endpoint();
        let mut client = ClientConnection::connect(
            Box::new(bench.network.endpoint()),
            relay.address(),
            connection_settings(),
            bench.now,
        )
        .unwrap();
        let server_address = bench.server_address;
        let mut client_address = None;
        let mut relay_everything_twice = |relay: &mut MemoryTransport| {
            let mut buffer = [0; MAX_DATAGRAM_SIZE];
            while let Some((from, length)) = relay.receive(&mut buffer) {
                let to = if from == server_address {
                    client_address
                } else {
                    client_address = Some(from);
                    Some(server_address)
                };
                for _ in 0..2 {
                    if let Some(to) = to {
                        relay.send(to, &buffer[..length]);
                    }
                }
            }
        };
        let mut events = Vec::new();
        for _ in 0..6 {
            bench.now += STEP;
            client.poll(bench.now);
            relay_everything_twice(&mut relay);
            events.extend(bench.server.poll(bench.now));
            relay_everything_twice(&mut relay);
        }
        let [ServerEvent::Joined { player, .. }] = events[..] else {
            panic!("the client should have joined once: {events:?}");
        };

        client.send(intents(1), bench.now);
        relay_everything_twice(&mut relay);
        assert_eq!(bench.server.poll(bench.now).len(), 1);
        bench.server.send(player, snapshot(1), bench.now);
        relay_everything_twice(&mut relay);
        assert_eq!(client.poll(bench.now), [snapshot(1)]);
    }

    #[test]
    fn an_admitted_client_that_asks_again_is_told_again_and_keeps_its_place() {
        let mut bench = Bench::with_places(1);
        let mut raw = bench.network.endpoint();
        let request = Packet::ConnectRequest {
            version: Version::current(),
            client_salt: 7,
        };
        forge(&mut raw, bench.server_address, &request);
        forge(&mut raw, bench.server_address, &request);
        bench.server.poll(bench.now);
        let mut buffer = [0; MAX_DATAGRAM_SIZE];
        let mut challenges = Vec::new();
        while let Some((_, length)) = raw.receive(&mut buffer) {
            challenges.push(Packet::decode(&buffer[..length]).unwrap());
        }
        // The same request gets the same challenge.
        assert_eq!(challenges.len(), 2);
        assert_eq!(challenges[0], challenges[1]);
        let Packet::Challenge { server_salt, .. } = challenges[0] else {
            panic!("the server should have sent a challenge");
        };
        let proof = Packet::ChallengeResponse {
            token: session_token(7, server_salt),
        };
        forge(&mut raw, bench.server_address, &proof);
        forge(&mut raw, bench.server_address, &proof);
        let events = bench.server.poll(bench.now);
        assert_eq!(events.len(), 1);
        let mut answers = Vec::new();
        while let Some((_, length)) = raw.receive(&mut buffer) {
            answers.push(Packet::decode(&buffer[..length]).unwrap());
        }
        assert_eq!(answers.len(), 2);
        assert!(matches!(answers[0], Packet::Accepted { .. }));
        assert_eq!(answers[0], answers[1]);
    }
}
