//! The buy zone and the buy rules: the buy signal of a func_buyzone (CBuyZone::BuyTouch), the buy
//! part of HandleSignals with mp_buy_anywhere and the implied zone of OLD_CheckBuyZone, the buyzone
//! StatusIcon, and CanPlayerBuy. The buy commands are in buy/commands.rs.

use gs_hooks::surface::{CvarRef, EngineApi, MsgDest};

use crate::actors::Actors;
use crate::multiplay::Rules;
use crate::pathtrack::unrounded;
use crate::player::hud::{self, HUD_PRINTCENTER};
use crate::player::usermsg::Msg;
use crate::player::{is_dead, signals, Ids, Player, Team};
use crate::spawnpoints::SpawnPoint;
use crate::toggle::length_f64;

#[cfg(test)]
pub(crate) mod tests;

pub(crate) mod commands;

/// `SIGNAL_BUY`: the player is in a buy zone.
pub(crate) const SIGNAL_BUY: u32 = 1 << 0;
/// `MIN_BUY_TIME`: the least mp_buytime, in seconds.
const MIN_BUY_TIME: i32 = 0;
/// `UNASSIGNED`: a zone with no team sells to everyone.
const UNASSIGNED: i32 = 0;
/// The buyzone StatusIcon colour.
const BUYZONE_RGB: [u8; 3] = [0, 160, 0];

/// A player that touches a zone of its team, or a zone with no team, gets the buy signal, if the
/// map (its `buying` value) lets its team buy. With mp_buytime 0 there is no buy zone.
pub(crate) fn buy_touch(
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    buying: i32,
    zone_team: i32,
    other: u16,
) {
    if eng.cvar_get_float(CvarRef::Handle(actors.rules.cvars.buytime)) == 0.0 {
        return;
    }
    if !crate::questions::asked_player(actors.hooks, eng, other) {
        return;
    }
    let Some(player) = actors.players.get_mut(&other) else {
        return;
    };
    if (zone_team == UNASSIGNED || zone_team == i32::from(player.team_index()))
        && team_can_buy(player, buying)
    {
        player.signals.signal(SIGNAL_BUY);
    }
}

/// With no func_buyzone on the map, a player within 200 units of a spawn spot of its team gets
/// the buy signal, if the map (its `buying` value) lets its team buy. The Terrorists use the
/// deathmatch spots and the CTs the start spots.
pub(crate) fn old_check_buy_zone(
    player: &mut Player,
    origin: [f32; 3],
    spawns: &[SpawnPoint],
    buying: i32,
) {
    if !team_can_buy(player, buying) {
        return;
    }
    let deathmatch = match player.team {
        Some(Team::Terrorist) => true,
        Some(Team::CounterTerrorist) => false,
        None => return,
    };
    let live = spawns
        .iter()
        .filter(|s| s.deathmatch == deathmatch && !s.removed);
    for spot in live {
        if length_f64(unrounded(spot.origin, origin)) < 200.0 {
            player.signals.signal(SIGNAL_BUY);
            break;
        }
    }
}

/// The buy part of HandleSignals: mp_buy_anywhere gives a living player of its teams the buy
/// signal, then the implied buy zone of a map with no func_buyzone is checked. mp_buytime 0 turns
/// both off.
pub(crate) fn buy_signals(
    eng: &dyn EngineApi,
    actors: &mut Actors,
    buying: i32,
    spawns: &[SpawnPoint],
    ent: u16,
) {
    let cvars = &actors.rules.cvars;
    if eng.cvar_get_float(CvarRef::Handle(cvars.buytime)) == 0.0 {
        return;
    }
    let buy_anywhere = eng.cvar_get_float(CvarRef::Handle(cvars.buy_anywhere));
    let map_has_buy_zone = actors.rules.map_has_buy_zone();
    let Some(player) = actors.players.get_mut(&ent) else {
        return;
    };
    if buy_anywhere != 0.0
        && player.team.is_some()
        && !is_dead(eng, ent)
        && player.signals.get_signal() & SIGNAL_BUY == 0
        && team_can_buy(player, buying)
        // 1 = both teams. 2 = Terrorists. 3 = Counter-Terrorists.
        && (buy_anywhere == 1.0
            || (buy_anywhere == 2.0 && player.team == Some(Team::Terrorist))
            || (buy_anywhere == 3.0 && player.team == Some(Team::CounterTerrorist)))
    {
        player.signals.signal(SIGNAL_BUY);
    }
    if !map_has_buy_zone {
        let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
        old_check_buy_zone(player, origin, spawns, buying);
    }
}

pub(crate) fn buy_zone_icon_set(eng: &mut dyn EngineApi, ids: &Ids, ent: u16) {
    hud::status_icon_show(eng, MsgDest::One(ent), ids, "buyzone", BUYZONE_RGB);
}

/// The buyzone StatusIcon is hidden, then an open buy menu closes.
pub(crate) fn buy_zone_icon_clear(eng: &mut dyn EngineApi, actors: &mut Actors, ent: u16) {
    hud::status_icon_hide(eng, MsgDest::One(ent), actors.ids, "buyzone");
    // The text menu of a VGUI client closes through BuyClose too: the client has the VGUI one open.
    if actors
        .players
        .get(&ent)
        .is_some_and(|p| p.vgui_menus && signals::is_buy_text_menu(p.menu))
    {
        eng.message(MsgDest::One(ent), actors.ids.get(Msg::BuyClose), &[]);
    }
    signals::close_buy_menu(eng, actors, ent);
}

/// The team can't-buy flags of a map's `buying` value: 1 is CTs only (so the Terrorists cannot
/// buy), 2 is Terrorists only, 3 is no one. Anything else lets everyone buy. The result is (CTs
/// cannot buy, Terrorists cannot buy).
pub(crate) fn cant_buy_flags(buying: i32) -> (bool, bool) {
    match buying {
        1 => (false, true),
        2 => (true, false),
        3 => (true, true),
        _ => (false, false),
    }
}

/// Whether the map's `buying` value (see `cant_buy_flags`) lets the player's team buy. Nobody
/// buys on a map where neither team can.
fn team_can_buy(player: &Player, buying: i32) -> bool {
    let (ct_cant, t_cant) = cant_buy_flags(buying);
    match player.team {
        Some(Team::CounterTerrorist) if ct_cant => false,
        Some(Team::Terrorist) if t_cant => false,
        _ => !(ct_cant && t_cant),
    }
}

/// A center print to one client, with its parameters (ClientPrint).
pub(crate) fn print_center(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    msg: &str,
    params: &[&str],
) {
    let body = hud::text_msg_body(HUD_PRINTCENTER, msg, params);
    eng.message(MsgDest::One(ent), ids.get(Msg::TextMsg), &body);
}

/// The account blinks twice on the HUD.
pub(crate) fn blink_account(eng: &mut dyn EngineApi, ids: &Ids, ent: u16) {
    eng.message(MsgDest::One(ent), ids.get(Msg::BlinkAcct), &[2]);
}

/// (the `display` argument) `buying` is the map's buying value (see `cant_buy_flags`). With
/// `display` the refusal is printed, except the silent one for being out of the zone or dead, as in
/// the original. In training, `CHalfLifeTraining::PlayerCanBuy` only asks whether the committed
/// `SIGNAL_BUY` bit is set.
pub(crate) fn can_player_buy(
    rules: &Rules,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &Player,
    buying: i32,
    display: bool,
) -> bool {
    // CHalfLifeTraining::PlayerCanBuy only asks for SIGNAL_BUY.
    if !rules.is_multiplayer() {
        return player.signals.get_state() & SIGNAL_BUY != 0;
    }
    if is_dead(&*eng, ent) {
        return false;
    }
    if player.signals.get_state() & SIGNAL_BUY == 0 {
        return false;
    }
    // mp_buytime -1 is a buy time with no end.
    let minutes = eng.cvar_get_float(CvarRef::Name("mp_buytime"));
    if minutes != -1.0 {
        // The product and the age of the round stay on the x87 stack, not rounded.
        let mut buy_time = (f64::from(minutes) * 60.0) as i32;
        if buy_time < MIN_BUY_TIME {
            buy_time = MIN_BUY_TIME;
            eng.cvar_set_float(CvarRef::Name("mp_buytime"), MIN_BUY_TIME as f32 / 60.0);
        }
        if f64::from(eng.time()) - f64::from(rules.round_start_time()) > f64::from(buy_time) {
            if display {
                print_center(eng, ids, ent, "#Cant_buy", &[&buy_time.to_string()]);
            }
            return false;
        }
    }
    if player.is_vip {
        if display {
            print_center(eng, ids, ent, "#VIP_cant_buy", &[]);
        }
        return false;
    }
    let (ct_cant, t_cant) = cant_buy_flags(buying);
    if ct_cant && player.team == Some(Team::CounterTerrorist) {
        if display {
            print_center(eng, ids, ent, "#CT_cant_buy", &[]);
        }
        return false;
    }
    if t_cant && player.team == Some(Team::Terrorist) {
        if display {
            print_center(eng, ids, ent, "#Terrorist_cant_buy", &[]);
        }
        return false;
    }
    true
}
