//! The place a player is in, which its team reads on the radar and in the chat.

use std::collections::BTreeMap;

use gs_hooks::surface::{CvarRef, EngineApi, MsgDest};
use gs_nav::UNDEFINED_PLACE;

use super::{is_dead, Ids, Msg, Player};
use crate::bots::BotManager;

/// What fits in `m_lastLocation[32]`, without the NUL.
const MAX_LOCATION: usize = 31;

/// `m_lastLocation` and `m_flLastUpdateTime` of a player.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LastLocation {
    /// The place with a `#` before it, cut to `MAX_LOCATION` bytes. Empty for none.
    name: Vec<u8>,
    time: f32,
}

impl LastLocation {
    /// The place without the `#` before it. Empty for none.
    pub(crate) fn place(&self) -> &[u8] {
        self.name.strip_prefix(b"#").unwrap_or(&self.name)
    }

    /// `m_flLastUpdateTime`.
    pub(crate) fn time(&self) -> f32 {
        self.time
    }

    /// The next update sends the place again.
    pub(crate) fn clear(&mut self) {
        self.name.clear();
    }

    /// Sends the place of the player `ent`, if it has one.
    pub(crate) fn send(&self, eng: &mut dyn EngineApi, ids: &Ids, to: MsgDest, ent: u16) {
        if self.name.is_empty() {
            return;
        }
        let mut body = [0; MAX_LOCATION + 2];
        body[0] = ent as u8;
        body[1..=self.name.len()].copy_from_slice(&self.name);
        eng.message(to, ids.get(Msg::Location), &body[..self.name.len() + 2]);
    }

    /// Tells the team of `ent` and the spectators in which place it is, when that changed. With
    /// `force`, at a spawn and a team change, it does not wait two seconds after the last change,
    /// and the other team hears that the place is unknown. `receivers` are all players with their
    /// team index, in slot order.
    /// A name that was cut is never equal to its place, so it goes out every two seconds.
    pub(crate) fn update(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        bots: &BotManager,
        (ent, team): (u16, u8),
        force: bool,
        receivers: impl Iterator<Item = (u16, u8)>,
    ) {
        let time = eng.time();
        if !force && f64::from(self.time) > f64::from(time) - 2.0 {
            return;
        }
        let wanted = |eng: &dyn EngineApi| {
            let area_info = eng.cvar_get_float(CvarRef::Name("mp_location_area_info"));
            area_info == 1.0 || area_info == 3.0
        };
        // A map without a mesh has no places, which is the common case without bots.
        if !bots.map.nav.is_valid() || is_dead(eng, ent) || !(bots.allowed() || wanted(eng)) {
            return;
        }
        let Some(origin) = eng.ent(ent).map(|v| v.origin) else {
            return;
        };
        let place = bots.place_at(eng, origin);
        if place == UNDEFINED_PLACE {
            return;
        }
        let Some(name) = bots.place_name(place).filter(|name| !name.is_empty()) else {
            return;
        };
        if self.name.get(1..) == Some(name) {
            return;
        }
        self.time = time;
        self.name.clear();
        self.name.push(b'#');
        self.name.extend(name.iter().take(MAX_LOCATION - 1));
        let mut body = [0; MAX_LOCATION + 2];
        body[0] = ent as u8;
        body[1..=self.name.len()].copy_from_slice(&self.name);
        let known = &body[..self.name.len() + 2];
        for (dest, other) in receivers {
            let body = if other == team || other == 3 {
                known
            } else if force {
                &[ent as u8, 0]
            } else {
                continue;
            };
            eng.message(MsgDest::One(dest), ids.get(Msg::Location), body);
        }
    }
}

/// [`LastLocation::update`] for a player in the game.
pub(crate) fn update(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    bots: &BotManager,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    force: bool,
) {
    let Some(player) = players.get_mut(&ent) else {
        return;
    };
    let team = player.team_index();
    let mut location = std::mem::take(&mut player.location);
    let receivers = players.iter().map(|(&dest, p)| (dest, p.team_index()));
    location.update(eng, ids, bots, (ent, team), force, receivers);
    if let Some(player) = players.get_mut(&ent) {
        player.location = location;
    }
}
