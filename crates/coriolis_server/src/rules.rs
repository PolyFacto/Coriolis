//! Where a game plugs its rules into a server.
//!
//! The engine simulates characters, weapons and projectiles, and says who
//! was hit, where and how hard. What that means is not its business: health,
//! death, scores and whatever else a game decides live behind [`Rules`].
//! Rules are told the hits of each step and may place characters; they may
//! also add characters of their own and say what those ask for at each
//! step. What they want clients to know travels as bytes the engine carries
//! without reading them: a short status with each snapshot, and notices.

use coriolis_core::ecs::World;
use coriolis_core::math::StartPoint;
use coriolis_net::{CharacterId, Hit, MAX_NOTICE_LENGTH, RaidEvent};
use coriolis_sim::MovementTuning;
use coriolis_sim::character::{CharacterState, MovementIntent};
use coriolis_sim::projectile::Passage;

use crate::simulation::{self, Simulation};

/// A character hit by a round, as the server judged it. The engine
/// reports what the round went through on its way and decides nothing
/// about what that does to damage: that is the game's.
#[derive(Debug, Clone, PartialEq)]
pub struct HitEvent {
    /// Whose weapon fired the round.
    pub shooter: CharacterId,
    /// Who was hit, where, from how far, how fast and how hard.
    pub hit: Hit,
    /// Every surface of the scenery the round went through or bounced off
    /// before it hit, in order, each with its surface type, the matter
    /// crossed or the angle, and the speeds.
    pub passages: Vec<Passage>,
}

/// The rules a game adds to a server.
pub trait Rules: Send {
    /// Called when the character of a player has just been added.
    fn player_joined(&mut self, player: CharacterId, raid: &mut RaidControl<'_>);

    /// Called when the character of a player has just been removed.
    fn player_left(&mut self, player: CharacterId, raid: &mut RaidControl<'_>);

    /// Called at each step before the characters move: the moment to say
    /// what the characters the rules added ask for.
    fn drive_characters(&mut self, raid: &mut RaidControl<'_>);

    /// Called at each step once every projectile has flown, with the hits
    /// of the step in the order they happened.
    fn judge(&mut self, hits: &[HitEvent], raid: &mut RaidControl<'_>);

    /// What the client of `player` is told with each snapshot, at most
    /// [`coriolis_net::MAX_STATUS_LENGTH`] bytes.
    fn status(&self, player: CharacterId) -> Vec<u8>;
}

/// Rules that add nothing: a server that only simulates.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoRules;

impl Rules for NoRules {
    fn player_joined(&mut self, _player: CharacterId, _raid: &mut RaidControl<'_>) {}

    fn player_left(&mut self, _player: CharacterId, _raid: &mut RaidControl<'_>) {}

    fn drive_characters(&mut self, _raid: &mut RaidControl<'_>) {}

    fn judge(&mut self, _hits: &[HitEvent], _raid: &mut RaidControl<'_>) {}

    fn status(&self, _player: CharacterId) -> Vec<u8> {
        Vec::new()
    }
}

/// What rules can see and do in a raid.
pub struct RaidControl<'a> {
    pub(crate) world: &'a mut World,
    pub(crate) simulation: &'a mut Simulation,
}

impl RaidControl<'_> {
    /// Duration of one simulation step, in seconds.
    #[must_use]
    pub fn step_seconds(&self) -> f32 {
        self.simulation.seconds
    }

    /// The movement values in use.
    #[must_use]
    pub fn movement(&self) -> &MovementTuning {
        &self.simulation.tuning
    }

    /// Every character of the raid, players' and others.
    #[must_use]
    pub fn characters(&self) -> Vec<CharacterId> {
        simulation::characters(self.world)
            .map(|(_, character)| character)
            .collect()
    }

    /// A character, when it is in the raid.
    #[must_use]
    pub fn character(&self, character: CharacterId) -> Option<&CharacterState> {
        self.world
            .get(simulation::entity_of(self.world, character)?)
    }

    /// Puts a character back at a free start point of the scene, standing
    /// still. The client of a player is told which way to look.
    pub fn place_at_start(&mut self, character: CharacterId) {
        if let Some(entity) = simulation::entity_of(self.world, character) {
            self.simulation.place_at_start(self.world, entity);
        }
    }

    /// Puts a character at `start`, standing still. The client of a player
    /// is told which way to look.
    pub fn place_at(&mut self, character: CharacterId, start: StartPoint) {
        if let Some(entity) = simulation::entity_of(self.world, character) {
            simulation::place(self.world, entity, start);
        }
    }

    /// Adds a character that is no player's, standing still at `start`. It
    /// moves like a player's, blocks and is blocked like one, and can be
    /// hit like one. Nothing is added, and nothing returned, when the raid
    /// already holds as many of them as clients can be told about.
    pub fn add_character(&mut self, start: StartPoint) -> Option<CharacterId> {
        simulation::add_other_character(self.world, start)
    }

    /// Removes a character the rules added. Returns whether it was there;
    /// the character of a player is never removed.
    pub fn remove_character(&mut self, character: CharacterId) -> bool {
        character.player().is_none()
            && simulation::entity_of(self.world, character)
                .is_some_and(|entity| self.world.despawn(entity))
    }

    /// Says what a character the rules added asks for, from the next move
    /// until told otherwise. The intents of players come from their
    /// clients and cannot be replaced.
    pub fn set_intent(&mut self, character: CharacterId, intent: MovementIntent) {
        if character.player().is_some() {
            return;
        }
        if let Some(entity) = simulation::entity_of(self.world, character) {
            simulation::set_intent(self.world, entity, intent);
        }
    }

    /// Tells every client something, exactly once each, as at most
    /// [`MAX_NOTICE_LENGTH`] bytes that only the game reads. A longer
    /// notice is not sent.
    pub fn announce(&mut self, notice: Vec<u8>) {
        if notice.len() <= MAX_NOTICE_LENGTH {
            self.simulation.events.push(RaidEvent::Notice(notice));
        } else {
            tracing::error!(
                "a notice of {} bytes is longer than the {MAX_NOTICE_LENGTH} a client can be sent",
                notice.len()
            );
        }
    }
}
