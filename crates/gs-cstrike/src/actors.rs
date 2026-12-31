//! The tables a weapon or a player think reads and writes together: the players, the rules
//! and the message ids. The game holds them as fields, and a frame borrows them as one value.

use std::collections::BTreeMap;

use gs_hooks::CombatHooks;

use crate::multiplay::Rules;
use crate::player::{Ids, Player};

/// The players, the round rules, the message ids and the damage chains, borrowed for one frame.
pub struct Actors<'a> {
    pub(crate) players: &'a mut BTreeMap<u16, Player>,
    pub(crate) rules: &'a mut Rules,
    pub(crate) ids: &'a Ids,
    /// The damage chains the TraceAttack, TakeDamage and Killed ports run through.
    pub(crate) hooks: &'a CombatHooks,
}

/// The tables a test owns, with a player at each given edict.
#[cfg(test)]
pub(crate) struct Tables {
    pub(crate) players: BTreeMap<u16, Player>,
    pub(crate) rules: Rules,
    pub(crate) ids: Ids,
    pub(crate) hooks: CombatHooks,
}

#[cfg(test)]
impl Tables {
    /// Tables with the rules and ids at their defaults and a player at each of `ents`.
    pub(crate) fn with_players(ents: &[u16]) -> Self {
        Self {
            players: ents.iter().map(|&e| (e, Player::default())).collect(),
            rules: Rules::default(),
            ids: Ids::default(),
            hooks: CombatHooks::default(),
        }
    }

    /// The borrowed view a frame takes.
    pub(crate) fn actors(&mut self) -> Actors<'_> {
        Actors {
            players: &mut self.players,
            rules: &mut self.rules,
            ids: &self.ids,
            hooks: &self.hooks,
        }
    }
}

/// Sets a test edict to a living player's health: 100 and takedamage YES.
#[cfg(test)]
pub(crate) fn living(eng: &mut crate::double::Double, e: u16) {
    use gs_hooks::surface::EngineApi;
    let v = eng.ent_mut(e).expect("an edict");
    v.health = 100.0;
    v.takedamage = crate::consts::DAMAGE_YES;
}
