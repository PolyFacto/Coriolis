//! Packet formats, written by hand.
//!
//! Every packet starts with a fixed number that identifies the protocol,
//! then one byte that says what the packet is. Numbers are little-endian
//! and nothing is padded, except the two packets a client sends before it is
//! admitted: they are padded to a fixed size at least as long as any answer,
//! so a server can never be used to send someone more data than it received.
//!
//! Reading a packet never trusts it: anything that is too short, too long
//! or holds a value that cannot be is refused as a whole.

use std::fmt;
use std::time::Duration;

use coriolis_core::ENGINE_BUILD;
use coriolis_core::bytes::{ByteError, ByteReader, ByteWriter};
use coriolis_core::content::MAX_SWITCH_NAME_LENGTH;
use coriolis_core::fingerprint::Fingerprint;
use coriolis_core::math::{Vec3, ViewAngles};
use coriolis_sim::character::{CharacterState, MovementIntent};
use coriolis_sim::clock::WorldClock;
use coriolis_sim::hit_zones::HitZone;
use coriolis_sim::projectile::{Passage, PassageKind};
use coriolis_sim::surface::SurfaceId;
use coriolis_sim::weapon::WeaponState;
use coriolis_sim::{LightSwitch, LightSwitches};

/// First bytes of every packet: "CORI" in ASCII.
const MAGIC: u32 = u32::from_le_bytes(*b"CORI");

/// Version of the packet formats. It changes with any change to them.
const PROTOCOL_VERSION: u16 = 16;

/// Longest datagram ever sent, in bytes: it fits in one Ethernet frame with
/// the headers of UDP and of either version of IP.
pub(crate) const MAX_DATAGRAM_SIZE: usize = 1400;

/// Size the packets of a client that is not admitted yet are padded to.
const HANDSHAKE_SIZE: usize = 128;

/// Longest build identification carried in a packet, in bytes.
const MAX_BUILD_LENGTH: usize = 32;

/// Longest name of a scene a server can tell its clients, in bytes.
pub const MAX_SCENE_NAME_LENGTH: usize = 32;

/// Most players a snapshot can describe, and so most players of a server.
/// A snapshot of that many players fits in one datagram whatever they do.
pub const MAX_PLAYERS: usize = 16;

/// Most characters that are not players a server can describe: as many as
/// players, so that they fit in one datagram whatever they do.
pub const MAX_OTHER_CHARACTERS: usize = MAX_PLAYERS;

/// Most intents one packet can carry.
pub const MAX_INTENTS_PER_PACKET: usize = 8;

/// Longest status a game attaches to the snapshot of a client, in bytes.
pub const MAX_STATUS_LENGTH: usize = 16;

/// Longest notice a game sends to clients as an event, in bytes.
pub const MAX_NOTICE_LENGTH: usize = 32;

/// Most events one packet can carry.
pub(crate) const MAX_EVENTS_PER_PACKET: usize = 255;

/// Room taken in a datagram by what surrounds the events of a packet: the
/// start of every packet from the server, then what the list starts with.
const EVENTS_ENVELOPE_SIZE: usize = 32;

/// Most bytes the events of one packet take, each with its number.
pub(crate) const EVENTS_BUDGET: usize = MAX_DATAGRAM_SIZE - EVENTS_ENVELOPE_SIZE;

/// Room kept in a datagram for what surrounds a part of the text of
/// tuning values.
const TUNING_ENVELOPE_SIZE: usize = 64;

/// Longest part of the text of tuning values one packet carries, in bytes.
pub const MAX_TUNING_PART_LENGTH: usize = MAX_DATAGRAM_SIZE - TUNING_ENVELOPE_SIZE;

/// Most parts the text of one set of tuning values is cut in. A list of
/// as many surface types as there can be fits in them.
pub const MAX_TUNING_PARTS: usize = 64;

/// Longest text of tuning values a server can hand to its clients, in
/// bytes.
pub const MAX_TUNING_TEXT_LENGTH: usize = MAX_TUNING_PART_LENGTH * MAX_TUNING_PARTS;

/// Duration one unit of the delay written in a packet header stands for.
const ACK_DELAY_UNIT: Duration = Duration::from_micros(100);

const CONNECT_REQUEST: u8 = 1;
const CHALLENGE: u8 = 2;
const CHALLENGE_RESPONSE: u8 = 3;
const ACCEPTED: u8 = 4;
const REFUSED: u8 = 5;
const FROM_CLIENT: u8 = 6;
const FROM_SERVER: u8 = 7;

const REFUSED_SERVER_FULL: u8 = 1;
const REFUSED_VERSION_MISMATCH: u8 = 2;

const CLIENT_INTENTS: u8 = 1;
const CLIENT_DISCONNECT: u8 = 2;

const SERVER_SNAPSHOT: u8 = 1;
const SERVER_TUNING: u8 = 2;
const SERVER_CHARACTERS: u8 = 3;
const SERVER_EVENTS: u8 = 4;

const EVENT_SHOT: u8 = 1;
const EVENT_SHOT_END: u8 = 2;
const EVENT_NOTICE: u8 = 3;
const EVENT_COMPENSATION: u8 = 4;
const EVENT_JUDGED_TARGET: u8 = 5;
const EVENT_SCENERY: u8 = 6;
const EVENT_PASSAGE: u8 = 7;
const EVENT_CLOCK: u8 = 8;
const EVENT_SWITCHES: u8 = 9;

/// Most switches one event carries: more are told in several events.
pub const MAX_SWITCHES_PER_EVENT: usize = 32;

/// Most bytes one switch takes in an event: its name, its length first,
/// whether it is on and its intensity.
const SWITCH_SIZE: usize = 1 + MAX_SWITCH_NAME_LENGTH + 1 + size_of::<f32>();

/// Bytes an event of switches takes besides its switches: its number, its
/// kind and its count.
const SWITCHES_EVENT_ENVELOPE: usize = size_of::<u32>() + 1 + 1;

// The most switches an event carries always fit in a packet of events.
const _: () =
    assert!(SWITCHES_EVENT_ENVELOPE + MAX_SWITCHES_PER_EVENT * SWITCH_SIZE <= EVENTS_BUDGET);

const PASSAGE_CROSSED: u8 = 0;
const PASSAGE_BOUNCED: u8 = 1;

/// Number of parts a simulation step is cut in to write a moment within
/// it in a packet.
const STEP_PARTS: f32 = 65_536.0;

const OUTCOME_EXPIRED: u8 = 0;
const OUTCOME_SCENERY: u8 = 1;
const OUTCOME_HIT: u8 = 2;

/// Writes `switches`, at most [`MAX_SWITCHES_PER_EVENT`] of them, their
/// count first.
fn encode_switches(writer: &mut ByteWriter, switches: &[(String, LightSwitch)]) {
    let switches = switches.get(..MAX_SWITCHES_PER_EVENT).unwrap_or(switches);
    writer.u8(u8::try_from(switches.len()).unwrap_or(u8::MAX));
    for (name, switch) in switches {
        encode_text(writer, name, MAX_SWITCH_NAME_LENGTH);
        writer.bool(switch.on);
        writer.f32(switch.intensity);
    }
}

/// Reads what [`encode_switches`] wrote, refusing a name or an intensity a
/// switch cannot have.
fn decode_switches(reader: &mut ByteReader<'_>) -> Result<Vec<(String, LightSwitch)>, ByteError> {
    let count = usize::from(reader.u8()?);
    if count > MAX_SWITCHES_PER_EVENT {
        return Err(ByteError::Invalid("number of switches"));
    }
    let mut switches = LightSwitches::new();
    let mut told = Vec::with_capacity(count);
    for _ in 0..count {
        let name = decode_text(reader, MAX_SWITCH_NAME_LENGTH, "name of a switch")?;
        let switch = LightSwitch {
            on: reader.bool()?,
            intensity: reader.f32()?,
        };
        switches
            .set(&name, switch)
            .map_err(|_| ByteError::Invalid("switch"))?;
        told.push((name, switch));
    }
    Ok(told)
}

/// Writes a short text: its length in bytes, then its bytes. A text longer
/// than `max_length` bytes is cut.
fn encode_text(writer: &mut ByteWriter, text: &str, max_length: usize) {
    let bytes = text.as_bytes();
    let bytes = bytes.get(..max_length).unwrap_or(bytes);
    writer.u8(u8::try_from(bytes.len()).unwrap_or(u8::MAX));
    writer.raw(bytes);
}

/// Reads a short text of at most `max_length` bytes; `what` names it when
/// it cannot be read.
fn decode_text(
    reader: &mut ByteReader<'_>,
    max_length: usize,
    what: &'static str,
) -> Result<String, ByteError> {
    let length = usize::from(reader.u8()?);
    if length > max_length {
        return Err(ByteError::Invalid(what));
    }
    std::str::from_utf8(reader.raw(length)?)
        .map(str::to_owned)
        .map_err(|_| ByteError::Invalid(what))
}

/// What a program must share with another to talk to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// Version of the packet formats.
    pub protocol: u16,
    /// Identification of the engine build.
    pub build: String,
}

impl Version {
    /// The version of the running program.
    #[must_use]
    pub fn current() -> Self {
        Self {
            protocol: PROTOCOL_VERSION,
            build: ENGINE_BUILD.version.to_owned(),
        }
    }

    fn encode(&self, writer: &mut ByteWriter) {
        writer.u16(self.protocol);
        encode_text(writer, &self.build, MAX_BUILD_LENGTH);
    }

    fn decode(reader: &mut ByteReader<'_>) -> Result<Self, ByteError> {
        Ok(Self {
            protocol: reader.u16()?,
            build: decode_text(reader, MAX_BUILD_LENGTH, "build identification")?,
        })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "build {}, protocol {}", self.build, self.protocol)
    }
}

/// Number a server gives each of its players, reused after a player left.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PlayerId(pub u8);

impl fmt::Display for PlayerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "player {}", self.0)
    }
}

/// Number of a character of a raid. The character of a player has the
/// number of its player; the others, which a game adds, are numbered from
/// [`MAX_PLAYERS`] up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CharacterId(pub u8);

impl CharacterId {
    /// The player whose character it is, when it is one.
    #[must_use]
    pub fn player(self) -> Option<PlayerId> {
        (usize::from(self.0) < MAX_PLAYERS).then_some(PlayerId(self.0))
    }
}

impl From<PlayerId> for CharacterId {
    fn from(player: PlayerId) -> Self {
        Self(player.0)
    }
}

impl fmt::Display for CharacterId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.player() {
            Some(player) => player.fmt(f),
            None => write!(f, "character {}", self.0),
        }
    }
}

/// A set of tuning values a server hands to its clients.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TuningRecord {
    /// The movement values.
    Movement,
    /// The shooting values.
    Shooting,
    /// The list of surface types, with what each does to a round.
    Surfaces,
    /// What may be left out of the picture when it looks small and far.
    Visibility,
    /// The values of exposure and bloom.
    Lighting,
}

impl TuningRecord {
    /// Every set of values, in the order clients acknowledge them.
    pub const ALL: [Self; 5] = [
        Self::Movement,
        Self::Shooting,
        Self::Surfaces,
        Self::Visibility,
        Self::Lighting,
    ];

    /// Where the set is in [`TuningRecord::ALL`], which is also the byte
    /// that stands for it in a packet.
    #[must_use]
    pub fn index(self) -> usize {
        match self {
            Self::Movement => 0,
            Self::Shooting => 1,
            Self::Surfaces => 2,
            Self::Visibility => 3,
            Self::Lighting => 4,
        }
    }

    fn decode(reader: &mut ByteReader<'_>) -> Result<Self, ByteError> {
        let code = usize::from(reader.u8()?);
        Self::ALL
            .get(code)
            .copied()
            .ok_or(ByteError::Invalid("tuning record"))
    }
}

impl fmt::Display for TuningRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Movement => "movement",
            Self::Shooting => "shooting",
            Self::Surfaces => "surface",
            Self::Visibility => "visibility",
            Self::Lighting => "lighting",
        })
    }
}

/// What a client tells the server about itself with every packet of
/// intents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ClientReport {
    /// Revision of the latest values the client received of each set of
    /// tuning values, in the order of [`TuningRecord::ALL`]; zero before
    /// it received any.
    pub tuning_revisions: [u32; TuningRecord::ALL.len()],
    /// How many times the player asked to be put back at a start point
    /// since connecting. The count wraps around.
    pub return_requests: u16,
    /// How many minutes, in all, the player asked to move the world's clock
    /// forwards since connecting, those asked backwards taken away. The
    /// count wraps around; the server moves the clock by the difference
    /// with the count it last saw.
    pub clock_scroll: u16,
    /// Number of the last event the client received with every event
    /// before it; zero before the first.
    pub events_received: u32,
}

/// Why a server does not admit a client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefusalReason {
    /// Every place is taken.
    ServerFull,
    /// The client is not the same version as the server.
    VersionMismatch {
        /// The server's version.
        server: Version,
    },
}

impl fmt::Display for RefusalReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ServerFull => f.write_str("the server is full"),
            Self::VersionMismatch { server } => write!(
                f,
                "the server is another version ({server}) than this program ({})",
                Version::current()
            ),
        }
    }
}

/// What the receiver of a packet learns about the packets it sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ack {
    /// Number of the latest packet the sender received.
    pub(crate) sequence: u16,
    /// Which of the 32 packets before that one it received: bit 0 for the
    /// one just before, bit 1 for the one before that, and so on.
    pub(crate) earlier: u32,
    /// How long the sender held the latest packet before sending this one.
    pub(crate) delay: Duration,
}

/// Start of every packet exchanged once a client is admitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ChannelHeader {
    /// Number of this packet, one more than the previous one.
    pub(crate) sequence: u16,
    /// What the sender received so far; nothing before its first packet.
    pub(crate) ack: Option<Ack>,
}

impl ChannelHeader {
    fn encode(&self, writer: &mut ByteWriter) {
        writer.u16(self.sequence);
        writer.bool(self.ack.is_some());
        let ack = self.ack.unwrap_or(Ack {
            sequence: 0,
            earlier: 0,
            delay: Duration::ZERO,
        });
        let delay_units = ack.delay.as_micros() / ACK_DELAY_UNIT.as_micros();
        writer.u16(ack.sequence);
        writer.u32(ack.earlier);
        writer.u16(u16::try_from(delay_units).unwrap_or(u16::MAX));
    }

    fn decode(reader: &mut ByteReader<'_>) -> Result<Self, ByteError> {
        let sequence = reader.u16()?;
        let has_ack = reader.bool()?;
        let ack = Ack {
            sequence: reader.u16()?,
            earlier: reader.u32()?,
            delay: ACK_DELAY_UNIT * u32::from(reader.u16()?),
        };
        Ok(Self {
            sequence,
            ack: has_ack.then_some(ack),
        })
    }
}

/// A moment of a server's time: a simulation step and how far into the
/// following one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ServerMoment {
    /// Number of the step, as snapshots carry it.
    pub step: u32,
    /// How far towards the next step, from 0 to 1 excluded.
    pub part: f32,
}

impl ServerMoment {
    fn encode(self, writer: &mut ByteWriter) {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a share of a step, brought between 0 and the number of parts just before"
        )]
        let parts = (self.part * STEP_PARTS).clamp(0.0, STEP_PARTS - 1.0) as u16;
        writer.u32(self.step);
        writer.u16(parts);
    }

    fn decode(reader: &mut ByteReader<'_>) -> Result<Self, ByteError> {
        Ok(Self {
            step: reader.u32()?,
            part: f32::from(reader.u16()?) / STEP_PARTS,
        })
    }
}

/// What a client sends for one simulation step.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SentIntent {
    /// What the player asks of their character.
    pub intent: MovementIntent,
    /// The moment of the server's time at which the client was drawing the
    /// other characters during that step; nothing while it draws none. The
    /// server judges the shots of the step against the characters as they
    /// were then, once it has checked that the claim is plausible.
    pub displayed: Option<ServerMoment>,
}

impl SentIntent {
    fn encode(&self, writer: &mut ByteWriter) {
        self.intent.encode(writer);
        writer.bool(self.displayed.is_some());
        self.displayed
            .unwrap_or(ServerMoment { step: 0, part: 0.0 })
            .encode(writer);
    }

    fn decode(reader: &mut ByteReader<'_>) -> Result<Self, ByteError> {
        let intent = MovementIntent::decode(reader)?;
        let has_displayed = reader.bool()?;
        let displayed = ServerMoment::decode(reader)?;
        Ok(Self {
            intent,
            displayed: has_displayed.then_some(displayed),
        })
    }
}

/// What a client tells the server it is admitted to.
#[derive(Debug, Clone, PartialEq)]
pub enum ClientMessage {
    /// What the player asks of their character.
    Intents {
        /// Number of the last intent of the list; each intent is numbered
        /// one more than the one before it.
        newest: u32,
        /// The latest intents, oldest first. Recent ones are repeated from
        /// packet to packet so that a lost packet loses no key press.
        intents: Vec<SentIntent>,
        /// What the client says of itself.
        report: ClientReport,
    },
    /// The client is closing.
    Disconnect,
}

impl ClientMessage {
    fn encode(&self, writer: &mut ByteWriter) {
        match self {
            Self::Intents {
                newest,
                intents,
                report,
            } => {
                let first = intents.len().saturating_sub(MAX_INTENTS_PER_PACKET);
                let intents = intents.get(first..).unwrap_or(intents);
                writer.u8(CLIENT_INTENTS);
                writer.u32(*newest);
                for revision in report.tuning_revisions {
                    writer.u32(revision);
                }
                writer.u16(report.return_requests);
                writer.u16(report.clock_scroll);
                writer.u32(report.events_received);
                writer.u8(u8::try_from(intents.len()).unwrap_or(u8::MAX));
                for intent in intents {
                    intent.encode(writer);
                }
            }
            Self::Disconnect => writer.u8(CLIENT_DISCONNECT),
        }
    }

    fn decode(reader: &mut ByteReader<'_>) -> Result<Self, ByteError> {
        match reader.u8()? {
            CLIENT_INTENTS => {
                let newest = reader.u32()?;
                let mut report = ClientReport::default();
                for revision in &mut report.tuning_revisions {
                    *revision = reader.u32()?;
                }
                report.return_requests = reader.u16()?;
                report.clock_scroll = reader.u16()?;
                report.events_received = reader.u32()?;
                let count = usize::from(reader.u8()?);
                if count == 0 || count > MAX_INTENTS_PER_PACKET {
                    return Err(ByteError::Invalid("number of intents"));
                }
                let intents = (0..count)
                    .map(|_| SentIntent::decode(reader))
                    .collect::<Result<_, _>>()?;
                Ok(Self::Intents {
                    newest,
                    intents,
                    report,
                })
            }
            CLIENT_DISCONNECT => Ok(Self::Disconnect),
            _ => Err(ByteError::Invalid("client message")),
        }
    }
}

/// One player as a snapshot describes them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerSnapshot {
    /// Who it is.
    pub player: PlayerId,
    /// Their character.
    pub state: CharacterState,
    /// Where they look.
    pub view: ViewAngles,
}

/// A character that is not a player's, as a server describes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CharacterSnapshot {
    /// Which one it is.
    pub character: CharacterId,
    /// The character.
    pub state: CharacterState,
    /// Where it looks.
    pub view: ViewAngles,
}

/// Writes a character of a snapshot, under its number.
fn encode_character(writer: &mut ByteWriter, number: u8, state: &CharacterState, view: ViewAngles) {
    writer.u8(number);
    state.encode(writer);
    writer.view_angles(view);
}

/// Reads a character of a snapshot, with its number.
fn decode_character(
    reader: &mut ByteReader<'_>,
) -> Result<(u8, CharacterState, ViewAngles), ByteError> {
    Ok((
        reader.u8()?,
        CharacterState::decode(reader)?,
        reader.view_angles()?,
    ))
}

/// A round that was fired.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShotEvent {
    /// Whose weapon fired.
    pub shooter: CharacterId,
    /// Number of the round for that weapon.
    pub shot: u32,
    /// The simulation step it left in.
    pub step: u32,
    /// When it left, as a share of that step, from 0 to 1 excluded.
    pub moment: f32,
    /// Where it left from.
    pub origin: Vec3,
    /// Its velocity as it left, in metres per second.
    pub velocity: Vec3,
}

/// A character hit by a round.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    /// Who was hit.
    pub target: CharacterId,
    /// Where.
    pub zone: HitZone,
    /// Distance from where the round was fired, in metres.
    pub distance: f32,
    /// Seconds the round flew.
    pub flight_time: f32,
    /// Speed at which it arrived, in metres per second.
    pub speed: f32,
    /// Damage: that of the munition times the multiplier of the zone.
    pub damage: f32,
    /// Number of surfaces of the scenery the round went through before.
    pub crossings: u8,
    /// Number of times it bounced before.
    pub bounces: u8,
    /// Speed it lost in matter and at bounces, in metres per second.
    pub speed_lost: f32,
}

/// How the flight of a round ended.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ShotOutcome {
    /// It met nothing and was removed.
    Expired,
    /// It stopped on the scenery, or in it.
    Scenery {
        /// The surface type of what stopped it, as its place in the list
        /// of surface types the server sent.
        surface: SurfaceId,
        /// How deep in matter it stopped, in metres; zero on a surface
        /// nothing goes through.
        depth: f32,
    },
    /// It hit a character.
    Hit(Hit),
}

/// A surface of the scenery a round went through or bounced off.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShotPassage {
    /// Whose weapon fired the round.
    pub shooter: CharacterId,
    /// Number of the round for that weapon.
    pub shot: u32,
    /// What happened, where and at which speeds. The surface type is its
    /// place in the list of surface types the server sent.
    pub passage: Passage,
}

/// The end of the flight of a round.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShotEnd {
    /// Whose weapon fired it.
    pub shooter: CharacterId,
    /// Number of the round for that weapon.
    pub shot: u32,
    /// Where it ended: for a round that stayed in matter, where it went
    /// in.
    pub point: Vec3,
    /// How.
    pub outcome: ShotOutcome,
}

/// How far back in time a server judged a round, told to its shooter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Compensation {
    /// Number of the round for the shooter's weapon.
    pub shot: u32,
    /// How long before the round left the other characters were where it
    /// is judged against them, in seconds.
    pub seconds: f32,
    /// Whether the shooter was displaying an older moment still, which the
    /// server did not go back to.
    pub is_cut: bool,
}

/// Where a server judged a character to be when a round hit it, told to
/// the shooter by a server that allows development requests.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JudgedTarget {
    /// Number of the round for the shooter's weapon.
    pub shot: u32,
    /// Who was hit.
    pub target: CharacterId,
    /// Lowest point of the volume of the character as it was judged.
    pub bottom: Vec3,
    /// Height of its body as it was judged, in metres.
    pub body_height: f32,
}

/// Something that happened in a raid and that the clients it concerns must
/// learn exactly once, whatever packets are lost.
#[derive(Debug, Clone, PartialEq)]
pub enum RaidEvent {
    /// A round was fired.
    Shot(ShotEvent),
    /// The flight of a round ended.
    ShotEnded(ShotEnd),
    /// Something the game says, which the engine carries without reading
    /// it; at most [`MAX_NOTICE_LENGTH`] bytes.
    Notice(Vec<u8>),
    /// How far back in time one of the receiver's own rounds is judged.
    Compensation(Compensation),
    /// Where the character one of the receiver's own rounds hit was judged
    /// to be.
    JudgedTarget(JudgedTarget),
    /// What the server collides against besides the generated scenery, as
    /// one fingerprint: told to a client when it arrives, and again when
    /// it changes. A client that finds another one for its own content
    /// does not collide against the same thing.
    Scenery(Fingerprint),
    /// A round went through a surface of the scenery or bounced off it,
    /// and flies on.
    Passage(ShotPassage),
    /// The world's clock: told to a client when it arrives, and again
    /// whenever it is set or moved.
    Clock(WorldClock),
    /// What switches of lights say, by name, at most
    /// [`MAX_SWITCHES_PER_EVENT`]: every switch set is told to a client
    /// when it arrives, and each again whenever it changes.
    Switches(Vec<(String, LightSwitch)>),
}

impl RaidEvent {
    fn encode(&self, writer: &mut ByteWriter) {
        match self {
            Self::Shot(shot) => {
                writer.u8(EVENT_SHOT);
                writer.u8(shot.shooter.0);
                writer.u32(shot.shot);
                writer.u32(shot.step);
                writer.f32(shot.moment);
                writer.vec3(shot.origin);
                writer.vec3(shot.velocity);
            }
            Self::ShotEnded(end) => {
                writer.u8(EVENT_SHOT_END);
                writer.u8(end.shooter.0);
                writer.u32(end.shot);
                writer.vec3(end.point);
                match end.outcome {
                    ShotOutcome::Expired => writer.u8(OUTCOME_EXPIRED),
                    ShotOutcome::Scenery { surface, depth } => {
                        writer.u8(OUTCOME_SCENERY);
                        writer.u8(surface.place());
                        writer.f32(depth);
                    }
                    ShotOutcome::Hit(hit) => {
                        writer.u8(OUTCOME_HIT);
                        writer.u8(hit.target.0);
                        hit.zone.encode(writer);
                        writer.f32(hit.distance);
                        writer.f32(hit.flight_time);
                        writer.f32(hit.speed);
                        writer.f32(hit.damage);
                        writer.u8(hit.crossings);
                        writer.u8(hit.bounces);
                        writer.f32(hit.speed_lost);
                    }
                }
            }
            Self::Notice(notice) => {
                let notice = notice.get(..MAX_NOTICE_LENGTH).unwrap_or(notice);
                writer.u8(EVENT_NOTICE);
                writer.u8(u8::try_from(notice.len()).unwrap_or(u8::MAX));
                writer.raw(notice);
            }
            Self::Compensation(compensation) => {
                writer.u8(EVENT_COMPENSATION);
                writer.u32(compensation.shot);
                writer.f32(compensation.seconds);
                writer.bool(compensation.is_cut);
            }
            Self::JudgedTarget(judged) => {
                writer.u8(EVENT_JUDGED_TARGET);
                writer.u32(judged.shot);
                writer.u8(judged.target.0);
                writer.vec3(judged.bottom);
                writer.f32(judged.body_height);
            }
            Self::Scenery(fingerprint) => {
                writer.u8(EVENT_SCENERY);
                writer.u64(fingerprint.number());
            }
            Self::Passage(passed) => {
                let passage = &passed.passage;
                let (kind, measure) = match passage.kind {
                    PassageKind::Crossed { thickness } => (PASSAGE_CROSSED, thickness),
                    PassageKind::Bounced { angle } => (PASSAGE_BOUNCED, angle),
                };
                writer.u8(EVENT_PASSAGE);
                writer.u8(passed.shooter.0);
                writer.u32(passed.shot);
                writer.u8(kind);
                writer.f32(measure);
                writer.u8(passage.surface.place());
                writer.vec3(passage.entry);
                writer.vec3(passage.exit);
                writer.f32(passage.speed_in);
                writer.vec3(passage.velocity_out);
            }
            Self::Clock(clock) => {
                writer.u8(EVENT_CLOCK);
                clock.encode(writer);
            }
            Self::Switches(switches) => {
                writer.u8(EVENT_SWITCHES);
                encode_switches(writer, switches);
            }
        }
    }

    fn decode(reader: &mut ByteReader<'_>) -> Result<Self, ByteError> {
        match reader.u8()? {
            EVENT_SHOT => {
                let shot = ShotEvent {
                    shooter: CharacterId(reader.u8()?),
                    shot: reader.u32()?,
                    step: reader.u32()?,
                    moment: reader.f32()?,
                    origin: reader.vec3()?,
                    velocity: reader.vec3()?,
                };
                if (0.0..1.0).contains(&shot.moment) {
                    Ok(Self::Shot(shot))
                } else {
                    Err(ByteError::Invalid("moment of a shot"))
                }
            }
            EVENT_SHOT_END => Ok(Self::ShotEnded(ShotEnd {
                shooter: CharacterId(reader.u8()?),
                shot: reader.u32()?,
                point: reader.vec3()?,
                outcome: match reader.u8()? {
                    OUTCOME_EXPIRED => ShotOutcome::Expired,
                    OUTCOME_SCENERY => ShotOutcome::Scenery {
                        surface: SurfaceId::at_place(reader.u8()?),
                        depth: reader.f32()?,
                    },
                    OUTCOME_HIT => ShotOutcome::Hit(Hit {
                        target: CharacterId(reader.u8()?),
                        zone: HitZone::decode(reader)?,
                        distance: reader.f32()?,
                        flight_time: reader.f32()?,
                        speed: reader.f32()?,
                        damage: reader.f32()?,
                        crossings: reader.u8()?,
                        bounces: reader.u8()?,
                        speed_lost: reader.f32()?,
                    }),
                    _ => return Err(ByteError::Invalid("outcome of a shot")),
                },
            })),
            EVENT_NOTICE => {
                let length = usize::from(reader.u8()?);
                if length > MAX_NOTICE_LENGTH {
                    return Err(ByteError::Invalid("notice"));
                }
                Ok(Self::Notice(reader.raw(length)?.to_vec()))
            }
            EVENT_COMPENSATION => {
                let compensation = Compensation {
                    shot: reader.u32()?,
                    seconds: reader.f32()?,
                    is_cut: reader.bool()?,
                };
                if compensation.seconds >= 0.0 {
                    Ok(Self::Compensation(compensation))
                } else {
                    Err(ByteError::Invalid("compensated delay"))
                }
            }
            EVENT_JUDGED_TARGET => Ok(Self::JudgedTarget(JudgedTarget {
                shot: reader.u32()?,
                target: CharacterId(reader.u8()?),
                bottom: reader.vec3()?,
                body_height: reader.f32()?,
            })),
            EVENT_SCENERY => Ok(Self::Scenery(Fingerprint::from_number(reader.u64()?))),
            EVENT_PASSAGE => {
                let shooter = CharacterId(reader.u8()?);
                let shot = reader.u32()?;
                let kind = reader.u8()?;
                let measure = reader.f32()?;
                let kind = match kind {
                    PASSAGE_CROSSED => PassageKind::Crossed { thickness: measure },
                    PASSAGE_BOUNCED => PassageKind::Bounced { angle: measure },
                    _ => return Err(ByteError::Invalid("kind of passage")),
                };
                Ok(Self::Passage(ShotPassage {
                    shooter,
                    shot,
                    passage: Passage {
                        kind,
                        surface: SurfaceId::at_place(reader.u8()?),
                        entry: reader.vec3()?,
                        exit: reader.vec3()?,
                        speed_in: reader.f32()?,
                        velocity_out: reader.vec3()?,
                    },
                }))
            }
            EVENT_CLOCK => Ok(Self::Clock(WorldClock::decode(reader)?)),
            EVENT_SWITCHES => Ok(Self::Switches(decode_switches(reader)?)),
            _ => Err(ByteError::Invalid("event")),
        }
    }

    /// The events that tell every switch of `switches`, as many as it
    /// takes, in the order of their names; none when no switch is set.
    #[must_use]
    pub fn switches(switches: &LightSwitches) -> Vec<Self> {
        let told: Vec<(String, LightSwitch)> = switches
            .iter()
            .map(|(name, switch)| (name.to_owned(), switch))
            .collect();
        told.chunks(MAX_SWITCHES_PER_EVENT)
            .map(|chunk| Self::Switches(chunk.to_vec()))
            .collect()
    }

    /// Number of bytes the event takes in a packet, with its number.
    pub(crate) fn size_in_packet(&self) -> usize {
        let mut writer = ByteWriter::new();
        self.encode(&mut writer);
        size_of::<u32>() + writer.len()
    }
}

/// What a server says of its own health.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ServerStats {
    /// Time one simulation step takes to compute, averaged over a moment.
    pub step_time: Duration,
    /// Number of steps the server really runs each second.
    pub steps_per_second: f32,
}

/// The last time a server put the character of a client somewhere: when it
/// arrived, when it asked to return to a start point, when it fell out of
/// the scene.
///
/// The view belongs to the client, so the server cannot turn it; it says
/// here which way the character was put, for the client to look that way.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Placement {
    /// How many times the character was placed. The count wraps around.
    pub count: u16,
    /// The direction to look in after the latest time.
    pub view: ViewAngles,
}

/// What a server did with the intents of the client it writes to.
///
/// The client predicts its own character: the first number tells it which
/// of its predictions the server's state answers, the second whether its
/// intents arrive just in time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct IntentAck {
    /// Number of the last intent the server applied to the character;
    /// nothing before the first one.
    pub applied: Option<u32>,
    /// How many intents were waiting when the step took one. Zero means
    /// that the step had none and made the held keys act once more.
    pub waiting: u8,
}

/// Every player after one simulation step of the server, as sent to one of
/// them.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    /// Number of the step; each step is numbered one more than the last.
    pub step: u32,
    /// The server's health.
    pub stats: ServerStats,
    /// The last time the receiver's own character was placed.
    pub placement: Placement,
    /// What the server did with the receiver's intents.
    pub intents: IntentAck,
    /// The weapon the receiver's own character holds, after the same
    /// intent as the character.
    pub weapon: WeaponState,
    /// Number of projectiles in flight on the server.
    pub projectiles: u16,
    /// What the game says to the receiver, which the engine carries without
    /// reading it; at most [`MAX_STATUS_LENGTH`] bytes.
    pub status: Vec<u8>,
    /// The players, at most [`MAX_PLAYERS`].
    pub players: Vec<PlayerSnapshot>,
}

/// A part of one set of tuning values, which travel as the text of a data
/// file cut in as many parts as it needs packets. See
/// [`crate::TuningAssembly`] for putting it back together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TuningPart {
    /// Which set of values.
    pub record: TuningRecord,
    /// Number of this version of the values; never zero.
    pub revision: u32,
    /// Which part of the text this is, from 0.
    pub index: u8,
    /// How many parts the text is cut in: at least one, at most
    /// [`MAX_TUNING_PARTS`].
    pub count: u8,
    /// The bytes of the part, at most [`MAX_TUNING_PART_LENGTH`]. A part
    /// may end in the middle of a character.
    pub bytes: Vec<u8>,
}

/// What a server tells a client it admitted.
#[derive(Debug, Clone, PartialEq)]
pub enum ServerMessage {
    /// Every player after a step.
    Snapshot(Snapshot),
    /// A part of one set of the tuning values in use.
    Tuning(TuningPart),
    /// The characters that are not players, after a step.
    Characters {
        /// Number of the step, as in [`Snapshot::step`].
        step: u32,
        /// The characters, at most [`MAX_OTHER_CHARACTERS`].
        characters: Vec<CharacterSnapshot>,
    },
    /// Events, each with its number: every event sent to a client is
    /// numbered one more than the one before, from 1. An event is sent
    /// again until the client reports it, so the same one may arrive more
    /// than once.
    Events {
        /// Number of the oldest event the server still holds for the
        /// client: none before it will be sent again.
        oldest: u32,
        /// The events, in order.
        events: Vec<(u32, RaidEvent)>,
    },
}

impl ServerMessage {
    fn encode(&self, writer: &mut ByteWriter) {
        match self {
            Self::Snapshot(snapshot) => {
                let players = &snapshot.players;
                let players = players.get(..MAX_PLAYERS).unwrap_or(players);
                let step_micros = snapshot.stats.step_time.as_micros();
                writer.u8(SERVER_SNAPSHOT);
                writer.u32(snapshot.step);
                writer.u32(u32::try_from(step_micros).unwrap_or(u32::MAX));
                writer.f32(snapshot.stats.steps_per_second);
                writer.u16(snapshot.placement.count);
                writer.view_angles(snapshot.placement.view);
                writer.bool(snapshot.intents.applied.is_some());
                writer.u32(snapshot.intents.applied.unwrap_or(0));
                writer.u8(snapshot.intents.waiting);
                snapshot.weapon.encode(writer);
                writer.u16(snapshot.projectiles);
                let status = &snapshot.status;
                let status = status.get(..MAX_STATUS_LENGTH).unwrap_or(status);
                writer.u8(u8::try_from(status.len()).unwrap_or(u8::MAX));
                writer.raw(status);
                writer.u8(u8::try_from(players.len()).unwrap_or(u8::MAX));
                for player in players {
                    encode_character(writer, player.player.0, &player.state, player.view);
                }
            }
            Self::Characters { step, characters } => {
                let characters = characters.get(..MAX_OTHER_CHARACTERS).unwrap_or(characters);
                writer.u8(SERVER_CHARACTERS);
                writer.u32(*step);
                writer.u8(u8::try_from(characters.len()).unwrap_or(u8::MAX));
                for character in characters {
                    encode_character(
                        writer,
                        character.character.0,
                        &character.state,
                        character.view,
                    );
                }
            }
            Self::Events { oldest, events } => {
                let events = events.get(..MAX_EVENTS_PER_PACKET).unwrap_or(events);
                writer.u8(SERVER_EVENTS);
                writer.u32(*oldest);
                writer.u8(u8::try_from(events.len()).unwrap_or(u8::MAX));
                for (number, event) in events {
                    writer.u32(*number);
                    event.encode(writer);
                }
            }
            Self::Tuning(part) => {
                let bytes = &part.bytes;
                let bytes = bytes.get(..MAX_TUNING_PART_LENGTH).unwrap_or(bytes);
                writer.u8(SERVER_TUNING);
                writer.u8(u8::try_from(part.record.index()).unwrap_or(u8::MAX));
                writer.u32(part.revision);
                writer.u8(part.index);
                writer.u8(part.count);
                writer.u16(u16::try_from(bytes.len()).unwrap_or(u16::MAX));
                writer.raw(bytes);
            }
        }
    }

    fn decode(reader: &mut ByteReader<'_>) -> Result<Self, ByteError> {
        match reader.u8()? {
            SERVER_SNAPSHOT => {
                let step = reader.u32()?;
                let health = ServerStats {
                    step_time: Duration::from_micros(u64::from(reader.u32()?)),
                    steps_per_second: reader.f32()?,
                };
                let placement = Placement {
                    count: reader.u16()?,
                    view: reader.view_angles()?,
                };
                let has_applied = reader.bool()?;
                let applied = reader.u32()?;
                let intents = IntentAck {
                    applied: has_applied.then_some(applied),
                    waiting: reader.u8()?,
                };
                let weapon = WeaponState::decode(reader)?;
                let projectiles = reader.u16()?;
                let status_length = usize::from(reader.u8()?);
                if status_length > MAX_STATUS_LENGTH {
                    return Err(ByteError::Invalid("status"));
                }
                let status = reader.raw(status_length)?.to_vec();
                let count = usize::from(reader.u8()?);
                if count > MAX_PLAYERS {
                    return Err(ByteError::Invalid("number of players"));
                }
                let players = (0..count)
                    .map(|_| {
                        let (number, state, view) = decode_character(reader)?;
                        Ok(PlayerSnapshot {
                            player: PlayerId(number),
                            state,
                            view,
                        })
                    })
                    .collect::<Result<_, ByteError>>()?;
                Ok(Self::Snapshot(Snapshot {
                    step,
                    stats: health,
                    placement,
                    intents,
                    weapon,
                    projectiles,
                    status,
                    players,
                }))
            }
            SERVER_CHARACTERS => {
                let step = reader.u32()?;
                let count = usize::from(reader.u8()?);
                if count > MAX_OTHER_CHARACTERS {
                    return Err(ByteError::Invalid("number of characters"));
                }
                let characters = (0..count)
                    .map(|_| {
                        let (number, state, view) = decode_character(reader)?;
                        Ok(CharacterSnapshot {
                            character: CharacterId(number),
                            state,
                            view,
                        })
                    })
                    .collect::<Result<_, ByteError>>()?;
                Ok(Self::Characters { step, characters })
            }
            SERVER_EVENTS => {
                let oldest = reader.u32()?;
                let count = usize::from(reader.u8()?);
                let events = (0..count)
                    .map(|_| Ok((reader.u32()?, RaidEvent::decode(reader)?)))
                    .collect::<Result<_, ByteError>>()?;
                Ok(Self::Events { oldest, events })
            }
            SERVER_TUNING => {
                let record = TuningRecord::decode(reader)?;
                let revision = reader.u32()?;
                let index = reader.u8()?;
                let count = reader.u8()?;
                let length = usize::from(reader.u16()?);
                let is_possible = revision != 0
                    && index < count
                    && usize::from(count) <= MAX_TUNING_PARTS
                    && length <= MAX_TUNING_PART_LENGTH;
                if !is_possible {
                    return Err(ByteError::Invalid("tuning values"));
                }
                Ok(Self::Tuning(TuningPart {
                    record,
                    revision,
                    index,
                    count,
                    bytes: reader.raw(length)?.to_vec(),
                }))
            }
            _ => Err(ByteError::Invalid("server message")),
        }
    }
}

/// Everything that travels in a datagram.
///
/// A client is admitted in four packets. It sends a request with a number
/// it drew; the server answers with a number of its own, unpredictable; the
/// client sends back both numbers combined, which proves that it receives
/// what is sent to the address it claims; the server accepts or refuses.
/// The combined number then accompanies every packet of the session.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Packet {
    /// A client asks to be admitted.
    ConnectRequest { version: Version, client_salt: u64 },
    /// The server asks the client to prove it receives its answers.
    Challenge { client_salt: u64, server_salt: u64 },
    /// The client proves it.
    ChallengeResponse { token: u64 },
    /// The server admits the client, names the scene it simulates and
    /// gives the seed the draws of its raid come from.
    Accepted {
        token: u64,
        player: PlayerId,
        steps_per_second: u16,
        raid_seed: u64,
        scene: String,
    },
    /// The server does not admit the client.
    Refused {
        client_salt: u64,
        reason: RefusalReason,
    },
    /// An admitted client talks to the server.
    FromClient {
        token: u64,
        header: ChannelHeader,
        message: ClientMessage,
    },
    /// The server talks to an admitted client.
    FromServer {
        token: u64,
        header: ChannelHeader,
        message: ServerMessage,
    },
}

/// The number that accompanies every packet of a session.
pub(crate) fn session_token(client_salt: u64, server_salt: u64) -> u64 {
    client_salt ^ server_salt
}

impl Packet {
    /// The bytes of the datagram that carries the packet.
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut writer = ByteWriter::new();
        writer.u32(MAGIC);
        match self {
            Self::ConnectRequest {
                version,
                client_salt,
            } => {
                writer.u8(CONNECT_REQUEST);
                version.encode(&mut writer);
                writer.u64(*client_salt);
                writer.pad_to(HANDSHAKE_SIZE);
            }
            Self::Challenge {
                client_salt,
                server_salt,
            } => {
                writer.u8(CHALLENGE);
                writer.u64(*client_salt);
                writer.u64(*server_salt);
            }
            Self::ChallengeResponse { token } => {
                writer.u8(CHALLENGE_RESPONSE);
                writer.u64(*token);
                writer.pad_to(HANDSHAKE_SIZE);
            }
            Self::Accepted {
                token,
                player,
                steps_per_second,
                raid_seed,
                scene,
            } => {
                writer.u8(ACCEPTED);
                writer.u64(*token);
                writer.u8(player.0);
                writer.u16(*steps_per_second);
                writer.u64(*raid_seed);
                encode_text(&mut writer, scene, MAX_SCENE_NAME_LENGTH);
            }
            Self::Refused {
                client_salt,
                reason,
            } => {
                writer.u8(REFUSED);
                writer.u64(*client_salt);
                match reason {
                    RefusalReason::ServerFull => writer.u8(REFUSED_SERVER_FULL),
                    RefusalReason::VersionMismatch { server } => {
                        writer.u8(REFUSED_VERSION_MISMATCH);
                        server.encode(&mut writer);
                    }
                }
            }
            Self::FromClient {
                token,
                header,
                message,
            } => {
                writer.u8(FROM_CLIENT);
                writer.u64(*token);
                header.encode(&mut writer);
                message.encode(&mut writer);
            }
            Self::FromServer {
                token,
                header,
                message,
            } => {
                writer.u8(FROM_SERVER);
                writer.u64(*token);
                header.encode(&mut writer);
                message.encode(&mut writer);
            }
        }
        writer.into_bytes()
    }

    /// Reads the packet a datagram carries.
    pub(crate) fn decode(datagram: &[u8]) -> Result<Self, ByteError> {
        if datagram.len() > MAX_DATAGRAM_SIZE {
            return Err(ByteError::TooLong);
        }
        let mut reader = ByteReader::new(datagram);
        if reader.u32()? != MAGIC {
            return Err(ByteError::Invalid("protocol"));
        }
        let kind = reader.u8()?;
        let is_padded = matches!(kind, CONNECT_REQUEST | CHALLENGE_RESPONSE);
        if is_padded && datagram.len() != HANDSHAKE_SIZE {
            return Err(ByteError::Invalid("handshake size"));
        }
        let packet = match kind {
            CONNECT_REQUEST => Self::ConnectRequest {
                version: Version::decode(&mut reader)?,
                client_salt: reader.u64()?,
            },
            CHALLENGE => Self::Challenge {
                client_salt: reader.u64()?,
                server_salt: reader.u64()?,
            },
            CHALLENGE_RESPONSE => Self::ChallengeResponse {
                token: reader.u64()?,
            },
            ACCEPTED => Self::Accepted {
                token: reader.u64()?,
                player: PlayerId(reader.u8()?),
                steps_per_second: reader.u16()?,
                raid_seed: reader.u64()?,
                scene: decode_text(&mut reader, MAX_SCENE_NAME_LENGTH, "scene name")?,
            },
            REFUSED => Self::Refused {
                client_salt: reader.u64()?,
                reason: match reader.u8()? {
                    REFUSED_SERVER_FULL => RefusalReason::ServerFull,
                    REFUSED_VERSION_MISMATCH => RefusalReason::VersionMismatch {
                        server: Version::decode(&mut reader)?,
                    },
                    _ => return Err(ByteError::Invalid("refusal reason")),
                },
            },
            FROM_CLIENT => Self::FromClient {
                token: reader.u64()?,
                header: ChannelHeader::decode(&mut reader)?,
                message: ClientMessage::decode(&mut reader)?,
            },
            FROM_SERVER => Self::FromServer {
                token: reader.u64()?,
                header: ChannelHeader::decode(&mut reader)?,
                message: ServerMessage::decode(&mut reader)?,
            },
            _ => return Err(ByteError::Invalid("packet kind")),
        };
        if !is_padded {
            reader.finish()?;
        }
        Ok(packet)
    }
}

#[cfg(test)]
mod tests {
    use coriolis_core::math::Vec3;
    use coriolis_sim::calendar::CalendarDate;
    use coriolis_sim::character::{Locomotion, Stance, StanceState};
    use coriolis_sim::clock::WorldTime;

    use super::*;
    use coriolis_sim::MAX_SWITCH_INTENSITY;

    const HEADER: ChannelHeader = ChannelHeader {
        sequence: 40_000,
        ack: Some(Ack {
            sequence: 123,
            earlier: 0b1011,
            delay: Duration::from_micros(2_500),
        }),
    };

    fn intents(count: usize) -> ClientMessage {
        ClientMessage::Intents {
            newest: 77,
            intents: vec![
                SentIntent {
                    intent: MovementIntent {
                        forward: 1.0,
                        jump: true,
                        view: ViewAngles::new(0.5, 0.1),
                        ..MovementIntent::default()
                    },
                    displayed: Some(ServerMoment {
                        step: 4_000_000_001,
                        part: 0.25,
                    }),
                };
                count
            ],
            report: ClientReport {
                tuning_revisions: [3, 8, 2, 5, 6],
                return_requests: 2,
                clock_scroll: 65_000,
                events_received: 1_000,
            },
        }
    }

    fn clock() -> WorldClock {
        WorldClock {
            start: WorldTime {
                date: CalendarDate {
                    year: 2026,
                    month: 6,
                    day: 21,
                },
                hour: 15.25,
            },
            step: 4_000_000_000,
            speed: 12.0,
            frozen: false,
        }
    }

    fn character() -> CharacterState {
        CharacterState {
            position: Vec3::new(1.0, 2.0, 3.0),
            velocity: Vec3::new(-1.0, 0.5, 0.0),
            stance: StanceState::settled(Stance::Crouched),
            locomotion: Locomotion::Airborne,
        }
    }

    fn shot() -> ShotEvent {
        ShotEvent {
            shooter: CharacterId(3),
            shot: 4_000_000_000,
            step: 9_000,
            moment: 0.75,
            origin: Vec3::new(1.0, 2.0, 1.6),
            velocity: Vec3::new(0.0, 900.0, 1.5),
        }
    }

    fn hit() -> Hit {
        Hit {
            target: CharacterId(17),
            zone: HitZone::Head,
            distance: 299.5,
            flight_time: 0.41,
            speed: 600.0,
            damage: 140.0,
            crossings: 2,
            bounces: 1,
            speed_lost: 250.5,
        }
    }

    fn stopped_in_scenery() -> ShotOutcome {
        ShotOutcome::Scenery {
            surface: SurfaceId::at_place(u8::MAX),
            depth: 0.03,
        }
    }

    fn passage(kind: PassageKind) -> ShotPassage {
        ShotPassage {
            shooter: CharacterId(3),
            shot: 4_000_000_000,
            passage: Passage {
                kind,
                surface: SurfaceId::at_place(4),
                entry: Vec3::new(1.0, 25.0, 1.5),
                exit: Vec3::new(1.0, 25.1, 1.5),
                speed_in: 880.0,
                velocity_out: Vec3::new(0.0, 280.0, -0.5),
            },
        }
    }

    fn compensation() -> Compensation {
        Compensation {
            shot: 4_000_000_000,
            seconds: 0.25,
            is_cut: true,
        }
    }

    fn judged_target() -> JudgedTarget {
        JudgedTarget {
            shot: 4_000_000_000,
            target: CharacterId(17),
            bottom: Vec3::new(1.0, 300.0, 0.01),
            body_height: 1.8,
        }
    }

    fn shot_end(outcome: ShotOutcome) -> ShotEnd {
        ShotEnd {
            shooter: CharacterId(3),
            shot: 4_000_000_000,
            point: Vec3::new(1.0, 300.0, 1.2),
            outcome,
        }
    }

    /// A character that vaults, the longest to describe. It is taken from
    /// a real packet, since a vault cannot be built by hand.
    fn vaulting_character() -> CharacterState {
        let mut writer = ByteWriter::new();
        writer.vec3(Vec3::ZERO);
        writer.vec3(Vec3::ZERO);
        writer.raw(&[2, 2, 0, 0, 0x80, 0x3F, 2]);
        writer.vec3(Vec3::ZERO);
        writer.vec3(Vec3::ONE);
        for value in [1.0, 0.5, 1.0] {
            writer.f32(value);
        }
        let bytes = writer.into_bytes();
        let vaulting = CharacterState::decode(&mut ByteReader::new(&bytes)).unwrap();
        assert!(matches!(vaulting.locomotion, Locomotion::Vaulting(_)));
        vaulting
    }

    /// A weapon that has fired. It is taken from a packet, since a weapon
    /// cannot be built by hand.
    fn weapon() -> WeaponState {
        let mut writer = ByteWriter::new();
        writer.raw(&[2, 3]);
        writer.f32(0.05);
        writer.u8(1);
        writer.u32(4_000_000_000);
        writer.bool(true);
        let bytes = writer.into_bytes();
        WeaponState::decode(&mut ByteReader::new(&bytes)).unwrap()
    }

    fn snapshot(player_count: u8) -> ServerMessage {
        let state = character();
        ServerMessage::Snapshot(Snapshot {
            step: 9_000,
            stats: ServerStats {
                step_time: Duration::from_micros(350),
                steps_per_second: 59.5,
            },
            placement: Placement {
                count: 3,
                view: ViewAngles::new(-2.0, 0.25),
            },
            intents: IntentAck {
                applied: Some(4_000_000_000),
                waiting: 3,
            },
            weapon: weapon(),
            projectiles: 700,
            status: vec![0xAB; MAX_STATUS_LENGTH],
            players: (0..player_count)
                .map(|index| PlayerSnapshot {
                    player: PlayerId(index),
                    state,
                    view: ViewAngles::new(1.0, -0.5),
                })
                .collect(),
        })
    }

    fn samples() -> Vec<Packet> {
        vec![
            Packet::ConnectRequest {
                version: Version::current(),
                client_salt: 0x1122_3344_5566_7788,
            },
            Packet::Challenge {
                client_salt: 1,
                server_salt: 2,
            },
            Packet::ChallengeResponse { token: 3 },
            Packet::Accepted {
                token: 3,
                player: PlayerId(5),
                steps_per_second: 60,
                raid_seed: 0x8877_6655_4433_2211,
                scene: "district".to_owned(),
            },
            Packet::Refused {
                client_salt: 1,
                reason: RefusalReason::ServerFull,
            },
            Packet::Refused {
                client_salt: 1,
                reason: RefusalReason::VersionMismatch {
                    server: Version {
                        protocol: 11,
                        build: "9.9.9".to_owned(),
                    },
                },
            },
            Packet::FromClient {
                token: 3,
                header: HEADER,
                message: intents(3),
            },
            Packet::FromClient {
                token: 3,
                header: ChannelHeader {
                    sequence: 0,
                    ack: None,
                },
                message: ClientMessage::Disconnect,
            },
            Packet::FromServer {
                token: 3,
                header: HEADER,
                message: snapshot(2),
            },
            Packet::FromServer {
                token: 3,
                header: HEADER,
                message: ServerMessage::Tuning(TuningPart {
                    record: TuningRecord::Surfaces,
                    revision: 4,
                    index: 1,
                    count: 3,
                    bytes: b"(speed: 4.0)".to_vec(),
                }),
            },
            Packet::FromServer {
                token: 3,
                header: HEADER,
                message: ServerMessage::Characters {
                    step: 9_000,
                    characters: vec![CharacterSnapshot {
                        character: CharacterId(16),
                        state: character(),
                        view: ViewAngles::new(1.0, -0.5),
                    }],
                },
            },
            Packet::FromServer {
                token: 3,
                header: HEADER,
                message: ServerMessage::Events {
                    oldest: 40,
                    events: vec![
                        (41, RaidEvent::Shot(shot())),
                        (42, RaidEvent::ShotEnded(shot_end(ShotOutcome::Hit(hit())))),
                        (43, RaidEvent::ShotEnded(shot_end(stopped_in_scenery()))),
                        (44, RaidEvent::ShotEnded(shot_end(ShotOutcome::Expired))),
                        (45, RaidEvent::Notice(vec![7; MAX_NOTICE_LENGTH])),
                        (46, RaidEvent::Compensation(compensation())),
                        (47, RaidEvent::JudgedTarget(judged_target())),
                        (48, RaidEvent::Scenery(Fingerprint::of(b"scenery"))),
                        (
                            49,
                            RaidEvent::Passage(passage(PassageKind::Crossed { thickness: 0.1 })),
                        ),
                        (
                            50,
                            RaidEvent::Passage(passage(PassageKind::Bounced { angle: 0.2 })),
                        ),
                        (51, RaidEvent::Clock(clock())),
                        (52, switches()),
                    ],
                },
            },
        ]
    }

    fn switches() -> RaidEvent {
        RaidEvent::Switches(vec![
            ("street_lamps".to_owned(), LightSwitch::ON),
            (
                "s".repeat(MAX_SWITCH_NAME_LENGTH),
                LightSwitch {
                    on: true,
                    intensity: 0.25,
                },
            ),
            ("porch".to_owned(), LightSwitch::OFF),
        ])
    }

    /// A sequence of numbers that looks random and is the same on every
    /// run.
    fn noise(seed: u32) -> impl Iterator<Item = u8> {
        let mut state = seed;
        std::iter::repeat_with(move || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            state.to_le_bytes()[3]
        })
    }

    #[test]
    fn every_packet_is_read_back_as_it_was_written() {
        for packet in samples() {
            assert_eq!(Packet::decode(&packet.encode()), Ok(packet));
        }
    }

    #[test]
    fn the_packets_of_a_client_not_admitted_yet_are_longer_than_any_answer() {
        let version = Version {
            protocol: u16::MAX,
            build: "x".repeat(MAX_BUILD_LENGTH + 10),
        };
        let longest_answer = Packet::Refused {
            client_salt: u64::MAX,
            reason: RefusalReason::VersionMismatch {
                server: version.clone(),
            },
        };
        let request = Packet::ConnectRequest {
            version,
            client_salt: u64::MAX,
        };
        assert_eq!(request.encode().len(), HANDSHAKE_SIZE);
        assert_eq!(
            Packet::ChallengeResponse { token: 1 }.encode().len(),
            HANDSHAKE_SIZE
        );
        assert!(longest_answer.encode().len() <= HANDSHAKE_SIZE);
        let longest_acceptance = Packet::Accepted {
            token: u64::MAX,
            player: PlayerId(u8::MAX),
            steps_per_second: u16::MAX,
            raid_seed: u64::MAX,
            scene: "x".repeat(MAX_SCENE_NAME_LENGTH + 10),
        };
        assert!(longest_acceptance.encode().len() <= HANDSHAKE_SIZE);
        let short_request = &request.encode()[..HANDSHAKE_SIZE - 1];
        assert!(Packet::decode(short_request).is_err());
    }

    #[test]
    fn the_largest_snapshot_fits_in_one_datagram() {
        let ServerMessage::Snapshot(mut snapshot) = snapshot(u8::try_from(MAX_PLAYERS).unwrap())
        else {
            unreachable!("the helper builds a snapshot");
        };
        let vaulting = vaulting_character();
        for player in &mut snapshot.players {
            player.state = vaulting;
        }
        let packet = Packet::FromServer {
            token: 1,
            header: HEADER,
            message: ServerMessage::Snapshot(snapshot),
        };
        let datagram = packet.encode();
        assert!(datagram.len() <= MAX_DATAGRAM_SIZE, "{}", datagram.len());
        assert_eq!(Packet::decode(&datagram), Ok(packet));
    }

    #[test]
    fn the_longest_part_of_tuning_values_fits_in_one_datagram() {
        let part = |index: u8, count: usize, length: usize| Packet::FromServer {
            token: 1,
            header: HEADER,
            message: ServerMessage::Tuning(TuningPart {
                record: TuningRecord::Surfaces,
                revision: u32::MAX,
                index,
                count: u8::try_from(count).unwrap(),
                bytes: vec![b'x'; length],
            }),
        };
        let last = u8::try_from(MAX_TUNING_PARTS - 1).unwrap();
        let packet = part(last, MAX_TUNING_PARTS, MAX_TUNING_PART_LENGTH);
        let datagram = packet.encode();
        assert!(datagram.len() <= MAX_DATAGRAM_SIZE);
        assert_eq!(Packet::decode(&datagram), Ok(packet));
        // A part that is not one of its text, or of a text in more parts
        // than there can be, is refused.
        for impossible in [
            part(0, 0, 4),
            part(3, 3, 4),
            part(0, MAX_TUNING_PARTS + 1, 4),
        ] {
            assert!(Packet::decode(&impossible.encode()).is_err());
        }
    }

    #[test]
    fn too_many_intents_are_cut_to_the_latest_and_none_is_refused() {
        let packet = Packet::FromClient {
            token: 1,
            header: HEADER,
            message: intents(MAX_INTENTS_PER_PACKET + 3),
        };
        let Ok(Packet::FromClient {
            message: ClientMessage::Intents { intents: kept, .. },
            ..
        }) = Packet::decode(&packet.encode())
        else {
            panic!("the packet should be readable");
        };
        assert_eq!(kept.len(), MAX_INTENTS_PER_PACKET);

        let empty = Packet::FromClient {
            token: 1,
            header: HEADER,
            message: intents(0),
        };
        assert!(Packet::decode(&empty.encode()).is_err());
    }

    #[test]
    fn a_truncated_packet_is_refused_wherever_it_is_cut() {
        for packet in samples() {
            let datagram = packet.encode();
            let is_padded = datagram.len() == HANDSHAKE_SIZE;
            for length in 0..datagram.len() {
                let cut = &datagram[..length];
                assert!(Packet::decode(cut).is_err(), "{packet:?} cut to {length}");
            }
            if !is_padded {
                let mut longer = datagram.clone();
                longer.push(0);
                assert!(Packet::decode(&longer).is_err());
            }
        }
    }

    #[test]
    fn a_packet_with_changed_bytes_never_panics() {
        for (index, packet) in samples().into_iter().enumerate() {
            let datagram = packet.encode();
            let mut noise = noise(u32::try_from(index).unwrap());
            for _ in 0..2_000 {
                let mut changed = datagram.clone();
                let position = usize::from(noise.next().unwrap()) % changed.len();
                changed[position] = noise.next().unwrap();
                let _ = Packet::decode(&changed);
            }
        }
    }

    #[test]
    fn random_bytes_never_panic_and_are_refused_without_the_protocol_number() {
        for seed in 0..500 {
            let length = usize::try_from(seed * 3).unwrap();
            let datagram: Vec<u8> = noise(seed).take(length).collect();
            assert!(Packet::decode(&datagram).is_err());
            // The same bytes behind a valid start reach deeper into the
            // reading code.
            for kind in 0..=8 {
                let mut writer = ByteWriter::new();
                writer.u32(MAGIC);
                writer.u8(kind);
                writer.raw(&datagram);
                let _ = Packet::decode(writer.as_slice());
            }
        }
        let oversized = vec![0; MAX_DATAGRAM_SIZE + 1];
        assert_eq!(Packet::decode(&oversized), Err(ByteError::TooLong));
    }

    #[test]
    fn an_impossible_intent_makes_the_whole_packet_refused() {
        let packet = Packet::FromClient {
            token: 1,
            header: HEADER,
            message: ClientMessage::Intents {
                newest: 1,
                intents: vec![SentIntent {
                    intent: MovementIntent {
                        forward: 50.0,
                        ..MovementIntent::default()
                    },
                    displayed: None,
                }],
                report: ClientReport::default(),
            },
        };
        assert!(Packet::decode(&packet.encode()).is_err());
    }

    #[test]
    fn the_most_characters_that_are_not_players_fit_in_one_datagram() {
        let vaulting = vaulting_character();
        let packet = Packet::FromServer {
            token: 1,
            header: HEADER,
            message: ServerMessage::Characters {
                step: u32::MAX,
                characters: (0..MAX_OTHER_CHARACTERS)
                    .map(|index| CharacterSnapshot {
                        character: CharacterId(u8::try_from(MAX_PLAYERS + index).unwrap()),
                        state: vaulting,
                        view: ViewAngles::new(1.0, -0.5),
                    })
                    .collect(),
            },
        };
        let datagram = packet.encode();
        assert!(datagram.len() <= MAX_DATAGRAM_SIZE, "{}", datagram.len());
        assert_eq!(Packet::decode(&datagram), Ok(packet));
    }

    #[test]
    fn events_within_their_budget_fit_in_one_datagram() {
        // The longest event, as many times as the budget allows.
        let longest = RaidEvent::Passage(passage(PassageKind::Crossed { thickness: 0.1 }));
        for other in [
            RaidEvent::Shot(shot()),
            RaidEvent::Passage(passage(PassageKind::Bounced { angle: 0.2 })),
            RaidEvent::ShotEnded(shot_end(stopped_in_scenery())),
            RaidEvent::ShotEnded(shot_end(ShotOutcome::Hit(hit()))),
            RaidEvent::Notice(vec![0; MAX_NOTICE_LENGTH]),
            RaidEvent::Compensation(compensation()),
            RaidEvent::JudgedTarget(judged_target()),
        ] {
            assert!(other.size_in_packet() <= longest.size_in_packet());
        }
        let count = EVENTS_BUDGET / longest.size_in_packet();
        assert!(count <= MAX_EVENTS_PER_PACKET);
        let packet = Packet::FromServer {
            token: 1,
            header: HEADER,
            message: ServerMessage::Events {
                oldest: u32::MAX,
                events: (0..count)
                    .map(|index| (u32::try_from(index).unwrap(), longest.clone()))
                    .collect(),
            },
        };
        let datagram = packet.encode();
        assert!(datagram.len() <= MAX_DATAGRAM_SIZE, "{}", datagram.len());
        assert!(datagram.len() + longest.size_in_packet() > MAX_DATAGRAM_SIZE);
        assert_eq!(Packet::decode(&datagram), Ok(packet));
    }

    #[test]
    fn a_displayed_moment_survives_a_packet_to_a_fraction_of_a_millisecond() {
        /// Finest share of a step a packet tells.
        const PRECISION: f32 = 1.0 / STEP_PARTS;
        for part in [0.0, 0.25, 0.333_33, 0.999_999] {
            let moment = ServerMoment {
                step: u32::MAX,
                part,
            };
            let mut writer = ByteWriter::new();
            moment.encode(&mut writer);
            let bytes = writer.into_bytes();
            let read = ServerMoment::decode(&mut ByteReader::new(&bytes)).unwrap();
            assert_eq!(read.step, u32::MAX);
            assert!((read.part - part).abs() <= PRECISION, "{part}");
            assert!((0.0..1.0).contains(&read.part));
        }
    }

    #[test]
    fn a_character_number_tells_a_player_from_another_character() {
        let player = CharacterId::from(PlayerId(15));
        assert_eq!(player.player(), Some(PlayerId(15)));
        assert_eq!(player.to_string(), "player 15");
        let other = CharacterId(16);
        assert_eq!(other.player(), None);
        assert_eq!(other.to_string(), "character 16");
    }

    #[test]
    fn an_event_that_cannot_be_is_refused() {
        let encoded = |event: RaidEvent| {
            let mut writer = ByteWriter::new();
            event.encode(&mut writer);
            writer.into_bytes()
        };
        let late = encoded(RaidEvent::Shot(ShotEvent {
            moment: 1.0,
            ..shot()
        }));
        assert!(RaidEvent::decode(&mut ByteReader::new(&late)).is_err());
        let mut unknown_zone = encoded(RaidEvent::ShotEnded(shot_end(ShotOutcome::Hit(hit()))));
        unknown_zone[20] = 9;
        assert!(RaidEvent::decode(&mut ByteReader::new(&unknown_zone)).is_err());
        let mut long_notice = encoded(RaidEvent::Notice(vec![1; MAX_NOTICE_LENGTH]));
        long_notice[1] = u8::MAX;
        assert!(RaidEvent::decode(&mut ByteReader::new(&long_notice)).is_err());
        let forwards = encoded(RaidEvent::Compensation(Compensation {
            seconds: -0.1,
            ..compensation()
        }));
        assert!(RaidEvent::decode(&mut ByteReader::new(&forwards)).is_err());
        // The kind of a passage follows the event, the shooter and the
        // number of the round.
        let mut unknown_kind = encoded(RaidEvent::Passage(passage(PassageKind::Bounced {
            angle: 0.2,
        })));
        unknown_kind[6] = 9;
        assert!(RaidEvent::decode(&mut ByteReader::new(&unknown_kind)).is_err());
    }

    /// The bytes of an event of switches with one switch named `name`, said
    /// `on` at `intensity`, written by hand.
    fn one_switch(count: u8, name: &[u8], intensity: f32) -> Vec<u8> {
        let mut writer = ByteWriter::new();
        writer.u8(EVENT_SWITCHES);
        writer.u8(count);
        writer.u8(u8::try_from(name.len()).unwrap());
        writer.raw(name);
        writer.bool(true);
        writer.f32(intensity);
        writer.into_bytes()
    }

    #[test]
    fn a_switch_that_cannot_be_is_refused() {
        let decoded = |bytes: Vec<u8>| RaidEvent::decode(&mut ByteReader::new(&bytes));
        assert_eq!(
            decoded(one_switch(1, b"street_lamps", 0.5)),
            Ok(RaidEvent::Switches(vec![(
                "street_lamps".to_owned(),
                LightSwitch {
                    on: true,
                    intensity: 0.5
                }
            )]))
        );
        assert!(decoded(one_switch(1, b"", 1.0)).is_err());
        assert!(decoded(one_switch(1, &[b's'; MAX_SWITCH_NAME_LENGTH + 1], 1.0)).is_err());
        assert!(decoded(one_switch(1, &[0xFF, 0xFE], 1.0)).is_err());
        assert!(decoded(one_switch(1, b"porch", -1.0)).is_err());
        assert!(decoded(one_switch(1, b"porch", f32::NAN)).is_err());
        assert!(decoded(one_switch(1, b"porch", MAX_SWITCH_INTENSITY * 2.0)).is_err());
        // More switches than an event carries, and fewer than it says.
        let too_many = u8::try_from(MAX_SWITCHES_PER_EVENT + 1).unwrap();
        assert!(decoded(one_switch(too_many, b"porch", 1.0)).is_err());
        assert!(decoded(one_switch(2, b"porch", 1.0)).is_err());
        let mut not_a_bool = one_switch(1, b"porch", 1.0);
        not_a_bool[2 + 1 + 5] = 7;
        assert!(decoded(not_a_bool).is_err());
    }

    #[test]
    fn many_switches_are_told_in_as_many_events_as_fit_in_a_packet() {
        let mut switches = LightSwitches::new();
        assert!(RaidEvent::switches(&switches).is_empty());
        let total = MAX_SWITCHES_PER_EVENT * 2 + 3;
        for index in 0..total {
            // The longest names a switch may have.
            let name = format!("{index:0>MAX_SWITCH_NAME_LENGTH$}");
            switches.set(&name, LightSwitch::ON).unwrap();
        }
        let events = RaidEvent::switches(&switches);
        let counts: Vec<usize> = events
            .iter()
            .map(|event| match event {
                RaidEvent::Switches(told) => told.len(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(counts, [MAX_SWITCHES_PER_EVENT, MAX_SWITCHES_PER_EVENT, 3]);
        // The fullest of them fits in one packet with nothing else.
        let packet = Packet::FromServer {
            token: 1,
            header: HEADER,
            message: ServerMessage::Events {
                oldest: u32::MAX,
                events: vec![(u32::MAX, events[0].clone())],
            },
        };
        assert!(events[0].size_in_packet() <= EVENTS_BUDGET);
        let datagram = packet.encode();
        assert!(datagram.len() <= MAX_DATAGRAM_SIZE, "{}", datagram.len());
        assert_eq!(Packet::decode(&datagram), Ok(packet));
    }
}
