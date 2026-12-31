//! CUnifiedSignals: the signal bits the world sets on a player during a frame, which HandleSignals
//! reads and turns into the HUD state every 0.5 seconds. The zone signals the world sets on a
//! player during a frame.

use std::collections::BTreeMap;

use gs_hooks::surface::{CvarRef, EngineApi, EntField, MsgDest};

use super::hint;
use super::hud;
use super::{Ids, Menu, Msg, Player, Team};
use crate::actors::Actors;
use crate::buy::SIGNAL_BUY;
use crate::hostage::MAX_HOSTAGES_RESCUE_RADIUS;
use crate::pathtrack::unrounded;
use crate::spawnpoints::SpawnPoint;
use crate::toggle::length_f64;

/// STATUSICON_SHOW.
const STATUSICON_SHOW: u8 = 1;
/// STATUSICON_FLASH.
const STATUSICON_FLASH: u8 = 2;
/// SIGNAL_BOMB: the player stands in a bomb target zone.
pub(crate) const SIGNAL_BOMB: u32 = 1 << 1;
/// SIGNAL_RESCUE: the player stands in a rescue zone.
pub(crate) const SIGNAL_RESCUE: u32 = 1 << 2;
/// SIGNAL_ESCAPE: the player stands in an escape zone.
pub(crate) const SIGNAL_ESCAPE: u32 = 1 << 3;
/// SIGNAL_VIPSAFETY.
pub(crate) const SIGNAL_VIPSAFETY: u32 = 1 << 4;
/// DHF_IN_VIPSAFETY_ZONE: the VIP safety zone hint has been shown.
const DHF_IN_VIPSAFETY_ZONE: i32 = 1 << 19;
/// The rescue zone's StatusIcon colour.
const RESCUE_RGB: [u8; 3] = [0, 160, 0];
/// The hint for a CT in a rescue zone, once.
const HINT_RESCUE_ZONE: &str = "#Hint_hostage_rescue_zone";
/// DHF_IN_ESCAPE_ZONE.
const DHF_IN_ESCAPE_ZONE: i32 = 1 << 18;
/// The hint for a CT in an escape zone.
const HINT_ESCAPE_ZONE: &str = "#Hint_terrorist_escape_zone";
/// The hint shown on the first entry into a zone with the C4 (hint text).
const HINT_IN_TARGET_ZONE: &str = "#Hint_you_are_in_targetzone";
/// DHF_IN_TARGET_ZONE: the hint for the zone has been shown.
pub(crate) const DHF_IN_TARGET_ZONE: i32 = 1 << 16;
/// The period of HandleSignals.
pub(crate) const HANDLE_SIGNALS_PERIOD: f32 = 0.5;

/// CUnifiedSignals. The signal is what the world has set since the last update, and the state is
/// what was set at the last one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Signals {
    signal: u32,
    state: u32,
}

impl Signals {
    /// Signal(flags): the bits are added to the signal.
    pub(crate) fn signal(&mut self, flags: u32) {
        self.signal |= flags;
    }

    /// GetSignal.
    pub(crate) fn get_signal(&self) -> u32 {
        self.signal
    }

    /// GetState.
    pub(crate) fn get_state(&self) -> u32 {
        self.state
    }

    /// Update: the signal becomes the state and the signal is cleared.
    pub(crate) fn update(&mut self) {
        self.state = self.signal;
        self.signal = 0;
    }
}

/// The C4 icon is shown green (0, 160, 0) and flashes when `flash` is set while the player
/// has the C4; without it the icon is hidden. The score state then goes to every player.
pub(crate) fn set_bomb_icon(eng: &mut dyn EngineApi, actors: &Actors, ent: u16, flash: bool) {
    set_bomb_icon_in(eng, actors.ids, actors.players, ent, flash, actors.hooks);
}

/// SetBombIcon with the parts it reads, for the callers that hold no Actors (the drop and the
/// make-bomber paths of the round).
pub(crate) fn set_bomb_icon_in(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &BTreeMap<u16, Player>,
    ent: u16,
    flash: bool,
    hooks: &gs_hooks::CombatHooks,
) {
    let has_c4 = players.get(&ent).is_some_and(|p| p.has_c4);
    if has_c4 {
        let state = if flash {
            STATUSICON_FLASH
        } else {
            STATUSICON_SHOW
        };
        let mut body = vec![state];
        body.extend_from_slice(b"c4\0");
        body.extend_from_slice(&[0, 160, 0]);
        eng.message(MsgDest::One(ent), ids.get(Msg::StatusIcon), &body);
    } else {
        hud::status_icon_hide(eng, MsgDest::One(ent), ids, "c4");
    }
    crate::rules::broadcast_score(eng, ids, ent, players, hooks);
}

/// The first entry into a zone with the C4 shows the hint once (DHF_IN_TARGET_ZONE), and the
/// icon flashes.
fn bomb_target_flash_set(eng: &mut dyn EngineApi, actors: &mut Actors, ent: u16) {
    if let Some(p) = actors.players.get_mut(&ent) {
        if p.has_c4 && p.display_history & DHF_IN_TARGET_ZONE == 0 {
            p.display_history |= DHF_IN_TARGET_ZONE;
            hint::hint_message(actors.hooks, eng, ent, p, HINT_IN_TARGET_ZONE);
        }
    }
    set_bomb_icon(eng, actors, ent, true);
}

/// The icon stops flashing.
fn bomb_target_flash_clear(eng: &mut dyn EngineApi, actors: &Actors, ent: u16) {
    set_bomb_icon(eng, actors, ent, false);
}

/// With no func_bomb_target on the map, a player within 256 units of an info_bomb_target gets
/// the bomb signal.
fn old_check_bomb_target(eng: &mut dyn EngineApi, player: &mut Player, origin: [f32; 3]) {
    let mut last = None;
    while let Some(spot) = eng.find_entity_by_string(last, EntField::ClassName, "info_bomb_target")
    {
        last = Some(spot);
        let Some(v) = eng.ent(spot) else {
            continue;
        };
        if length_f64(unrounded(v.origin, origin)) <= 256.0 {
            player.signals.signal(SIGNAL_BOMB);
            break;
        }
    }
}

/// The rescue StatusIcon is shown, and a CT gets the rescue zone hint once (DHF_IN_RESCUE_ZONE).
fn rescue_zone_icon_set(eng: &mut dyn EngineApi, actors: &mut Actors, ent: u16) {
    hud::status_icon_show(eng, MsgDest::One(ent), actors.ids, "rescue", RESCUE_RGB);
    if let Some(p) = actors.players.get_mut(&ent) {
        if p.team == Some(Team::CounterTerrorist)
            && p.display_history & hint::DHF_IN_RESCUE_ZONE == 0
        {
            p.display_history |= hint::DHF_IN_RESCUE_ZONE;
            hint::hint_message(actors.hooks, eng, ent, p, HINT_RESCUE_ZONE);
        }
    }
}

/// The rescue StatusIcon is hidden, then an open buy menu closes.
fn rescue_zone_icon_clear(eng: &mut dyn EngineApi, actors: &mut Actors, ent: u16) {
    hud::status_icon_hide(eng, MsgDest::One(ent), actors.ids, "rescue");
    close_buy_menu(eng, actors, ent);
}

/// With no func_hostage_rescue on the map, a player within MAX_HOSTAGES_RESCUE_RADIUS of an
/// info_hostage_rescue gets the rescue signal.
fn old_check_rescue_zone(eng: &mut dyn EngineApi, player: &mut Player, origin: [f32; 3]) {
    let mut from = None;
    while let Some(spot) =
        eng.find_entity_by_string(from, EntField::ClassName, "info_hostage_rescue")
    {
        let p = eng.ent(spot).map_or([0.0; 3], |v| v.origin);
        if length_f64(unrounded(p, origin)) <= f64::from(MAX_HOSTAGES_RESCUE_RADIUS) {
            player.signals.signal(SIGNAL_RESCUE);
            break;
        }
        from = Some(spot);
    }
}

/// The buy signals come first (mp_buy_anywhere and the implied buy zone), then
/// mp_plant_c4_anywhere, then with no func_bomb_target the implied bomb target
/// (OLD_CheckBombTarget). Then the signals are updated, and each changed bit sets or clears its
/// icon: the buy zone, then the bomb target flash. `buying` is the map's buying value, 0 without an
/// info_map_parameters.
pub(crate) fn handle_signals(
    eng: &mut dyn EngineApi,
    actors: &mut Actors,
    spawns: &[SpawnPoint],
    buying: i32,
    ent: u16,
) {
    // Training skips the multiplayer-only implied zones, but CUnifiedSignals::Update and its HUD
    // changes are below the branch in CBasePlayer::HandleSignals.
    if actors.rules.is_multiplayer() {
        crate::buy::buy_signals(eng, actors, buying, spawns, ent);
        let plant_anywhere =
            eng.cvar_get_float(CvarRef::Handle(actors.rules.cvars.plant_c4_anywhere)) != 0.0;
        let map_has_bomb_zone = actors.rules.map_has_bomb_zone();
        let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
        let has_c4 = actors.players.get(&ent).is_some_and(|p| p.has_c4);
        let alive =
            plant_anywhere && has_c4 && crate::questions::asked_alive(actors.hooks, eng, ent);
        let Some(player) = actors.players.get_mut(&ent) else {
            return;
        };
        if alive && player.team.is_some() {
            player.signals.signal(SIGNAL_BOMB);
        }
        if !map_has_bomb_zone {
            old_check_bomb_target(eng, player, origin);
        }
        if !actors.rules.map_has_rescue_zone() {
            old_check_rescue_zone(eng, player, origin);
        }
    }
    let Some(player) = actors.players.get_mut(&ent) else {
        return;
    };
    let state = player.signals.get_signal();
    let changed = player.signals.get_state() ^ state;
    player.signals.update();
    if changed & SIGNAL_BUY != 0 {
        if state & SIGNAL_BUY != 0 {
            crate::buy::buy_zone_icon_set(eng, actors.ids, ent);
        } else {
            crate::buy::buy_zone_icon_clear(eng, actors, ent);
        }
    }
    if changed & SIGNAL_BOMB != 0 {
        if state & SIGNAL_BOMB != 0 {
            bomb_target_flash_set(eng, actors, ent);
        } else {
            bomb_target_flash_clear(eng, actors, ent);
        }
    }
    if changed & SIGNAL_RESCUE != 0 {
        if state & SIGNAL_RESCUE != 0 {
            rescue_zone_icon_set(eng, actors, ent);
        } else {
            rescue_zone_icon_clear(eng, actors, ent);
        }
    }
    if changed & SIGNAL_ESCAPE != 0 {
        if state & SIGNAL_ESCAPE != 0 {
            escape_zone_icon_set(eng, actors, ent);
        } else {
            escape_zone_icon_clear(eng, actors, ent);
        }
    }
    if changed & SIGNAL_VIPSAFETY != 0 {
        if state & SIGNAL_VIPSAFETY != 0 {
            vip_safety_zone_icon_set(eng, actors, ent);
        } else {
            vip_safety_zone_icon_clear(eng, actors, ent);
        }
    }
}

fn escape_zone_icon_set(eng: &mut dyn EngineApi, actors: &mut Actors, ent: u16) {
    hud::status_icon_show(eng, MsgDest::One(ent), actors.ids, "escape", RESCUE_RGB);
    if let Some(p) = actors.players.get_mut(&ent) {
        if p.team == Some(Team::CounterTerrorist) && p.display_history & DHF_IN_ESCAPE_ZONE == 0 {
            p.display_history |= DHF_IN_ESCAPE_ZONE;
            hint::hint_message(actors.hooks, eng, ent, p, HINT_ESCAPE_ZONE);
        }
    }
}

/// The StatusIcon is hidden, then an open buy menu closes.
fn escape_zone_icon_clear(eng: &mut dyn EngineApi, actors: &mut Actors, ent: u16) {
    hud::status_icon_hide(eng, MsgDest::One(ent), actors.ids, "escape");
    close_buy_menu(eng, actors, ent);
}

/// Whether `menu` is one of the menus from Menu_Buy to Menu_BuyItem.
pub(crate) fn is_buy_text_menu(menu: Menu) -> bool {
    matches!(
        menu,
        Menu::Buy
            | Menu::BuyPistol
            | Menu::BuyRifle
            | Menu::BuyMachineGun
            | Menu::BuyShotgun
            | Menu::BuySubMachineGun
            | Menu::BuyItem
    )
}

/// The buy-menu close of the zone icon clears: a buy menu closes through `slot10`, the legacy
/// ClientBuy menu receives BuyClose.
pub(crate) fn close_buy_menu(eng: &mut dyn EngineApi, actors: &mut Actors, ent: u16) {
    match actors.players.get(&ent).map(|p| p.menu) {
        Some(menu) if is_buy_text_menu(menu) => eng.stuff_cmd(ent, "slot10\n"),
        Some(Menu::ClientBuy) => eng.message(MsgDest::One(ent), actors.ids.get(Msg::BuyClose), &[]),
        _ => {}
    }
}

/// The StatusIcon is shown green, and the first entry gives a CT or a Terrorist its hint once
/// (DHF_IN_VIPSAFETY_ZONE).
fn vip_safety_zone_icon_set(eng: &mut dyn EngineApi, actors: &mut Actors, ent: u16) {
    hud::status_icon_show(eng, MsgDest::One(ent), actors.ids, "vipsafety", RESCUE_RGB);
    if let Some(p) = actors.players.get_mut(&ent) {
        if p.display_history & DHF_IN_VIPSAFETY_ZONE == 0 {
            let hint = match p.team {
                Some(Team::CounterTerrorist) => Some("#Hint_ct_vip_zone"),
                Some(Team::Terrorist) => Some("#Hint_terrorist_vip_zone"),
                None => None,
            };
            if let Some(hint) = hint {
                p.display_history |= DHF_IN_VIPSAFETY_ZONE;
                // HintMessage(text, TRUE): a dead player gets it too.
                hint::hint_message_ex(
                    actors.hooks,
                    eng,
                    ent,
                    p,
                    hint,
                    hint::HINT_DURATION,
                    true,
                    false,
                );
            }
        }
    }
}

/// The StatusIcon is hidden. A buy menu closes through `slot10`; the legacy ClientBuy menu receives
/// BuyClose.
fn vip_safety_zone_icon_clear(eng: &mut dyn EngineApi, actors: &mut Actors, ent: u16) {
    hud::status_icon_hide(eng, MsgDest::One(ent), actors.ids, "vipsafety");
    close_buy_menu(eng, actors, ent);
}

/// HandleSignals on UpdateClientData's half-second timer: it runs when the time is past
/// `next_handle_signals`, which then moves half a second on.
pub(crate) fn handle_signals_due(
    eng: &mut dyn EngineApi,
    actors: &mut Actors,
    spawns: &[SpawnPoint],
    buying: i32,
    ent: u16,
    now: f32,
) {
    let due = actors.players.get_mut(&ent).is_some_and(|p| {
        if now > p.next_handle_signals {
            p.next_handle_signals = now + HANDLE_SIGNALS_PERIOD;
            true
        } else {
            false
        }
    });
    if due {
        handle_signals(eng, actors, spawns, buying, ent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actors::Tables;
    use crate::double::Double;

    /// A T with the C4 who enters a func_bomb_target gets the c4 icon flash, and the flash clears
    /// when he leaves. The original BombTargetTouch sets SIGNAL_BOMB for him, HandleSignals sets or
    /// clears the flash when that bit changes, and it runs every half second. The next frame
    /// without the touch clears the bit. The icon is the StatusIcon message to the player.
    #[test]
    fn entering_a_bomb_target_with_the_c4_flashes_the_icon_and_leaving_clears_it() {
        let mut eng = Double::new(16);
        let mut tables = Tables::with_players(&[2]);
        tables.players.get_mut(&2).expect("a player").has_c4 = true;
        let state = crate::entity::GameState::default();
        {
            let mut actors = tables.actors();
            crate::brush::bomb_target_touch(&state, &mut actors, &mut eng, 5, 2);
            handle_signals(&mut eng, &mut actors, &[], 0, 2);
        }
        // The states of the c4 StatusIcon messages to player 2, in order. The icon's body is its
        // state byte, then the name "c4" with a terminator.
        let icon_states = |eng: &Double, _tables: &Tables| -> Vec<u8> {
            eng.sent
                .iter()
                .filter(|(dest, _, _)| *dest == MsgDest::One(2))
                .filter(|(_, _, body)| body.get(1..4) == Some(&b"c4\0"[..]))
                .filter_map(|(_, _, body)| body.first().copied())
                .collect()
        };
        assert_eq!(icon_states(&eng, &tables), [STATUSICON_FLASH]);
        assert_eq!(tables.players[&2].cur_bomb_target, Some(5));

        eng.sent.clear();
        {
            let mut actors = tables.actors();
            handle_signals(&mut eng, &mut actors, &[], 0, 2);
        }
        // Still carrying the C4, the icon goes back to showing without the flash (SetBombIcon with
        // no flash and BombTargetFlash_Clear).
        assert_eq!(icon_states(&eng, &tables), [STATUSICON_SHOW]);
    }

    /// A CT in an escape zone receives its green escape icon and the zone hint once.
    #[test]
    fn a_ct_in_an_escape_zone_sees_the_icon_and_hint_once() {
        let mut eng = Double::new(16);
        eng.ent_mut(2).expect("edict").health = 100.0;
        let mut tables = Tables::with_players(&[2]);
        tables.players.get_mut(&2).expect("player").team = Some(Team::CounterTerrorist);
        {
            let mut actors = tables.actors();
            crate::brush::escape_touch(&mut actors, &mut eng, 2);
            handle_signals(&mut eng, &mut actors, &[], 0, 2);
            crate::brush::escape_touch(&mut actors, &mut eng, 2);
            handle_signals(&mut eng, &mut actors, &[], 0, 2);
        }
        let escape_icons = eng
            .sent
            .iter()
            .filter(|(dest, _, body)| {
                *dest == MsgDest::One(2) && body.windows(7).any(|w| w == b"escape\0")
            })
            .count();
        assert_eq!(escape_icons, 1);
        assert_eq!(tables.players[&2].hint_queue.queued(), 1);
    }

    #[test]
    fn leaving_a_vip_zone_closes_a_buy_menu() {
        let mut eng = Double::new(16);
        let mut tables = Tables::with_players(&[2]);
        tables.players.get_mut(&2).expect("a player").menu = Menu::Buy;
        vip_safety_zone_icon_clear(&mut eng, &mut tables.actors(), 2);
        assert_eq!(eng.stuffs, [(2, "slot10\n".into())]);
    }

    /// A CT who leaves an escape zone with a buy menu open has it closed (EscapeZoneIcon_Clear).
    #[test]
    fn leaving_an_escape_zone_closes_a_buy_menu() {
        let mut eng = Double::new(16);
        eng.ent_mut(2).expect("edict").health = 100.0;
        let mut tables = Tables::with_players(&[2]);
        tables.players.get_mut(&2).expect("player").team = Some(Team::CounterTerrorist);
        {
            let mut actors = tables.actors();
            crate::brush::escape_touch(&mut actors, &mut eng, 2);
            handle_signals(&mut eng, &mut actors, &[], 0, 2);
        }
        tables.players.get_mut(&2).expect("player").menu = Menu::BuyRifle;
        handle_signals(&mut eng, &mut tables.actors(), &[], 0, 2);
        assert_eq!(eng.stuffs, [(2, "slot10\n".into())]);
    }

    /// The client-side buy UI reports `client_buy_open`; when any zone clears, the original sends
    /// BuyClose rather than stuffing slot10.
    #[test]
    fn leaving_each_zone_closes_the_legacy_client_buy_menu() {
        for clear in [
            buy_zone_clear as fn(&mut Double, &mut Tables),
            rescue_zone_clear,
            escape_zone_clear,
            vip_zone_clear,
        ] {
            let mut eng = Double::new(16);
            let mut tables = Tables::with_players(&[2]);
            tables.players.get_mut(&2).expect("player").menu = Menu::ClientBuy;
            clear(&mut eng, &mut tables);
            assert_eq!(
                eng.sent.last(),
                Some(&(MsgDest::One(2), tables.ids.get(Msg::BuyClose), vec![]))
            );
        }
    }

    fn buy_zone_clear(eng: &mut Double, tables: &mut Tables) {
        crate::buy::buy_zone_icon_clear(eng, &mut tables.actors(), 2);
    }

    fn rescue_zone_clear(eng: &mut Double, tables: &mut Tables) {
        rescue_zone_icon_clear(eng, &mut tables.actors(), 2);
    }

    fn escape_zone_clear(eng: &mut Double, tables: &mut Tables) {
        escape_zone_icon_clear(eng, &mut tables.actors(), 2);
    }

    fn vip_zone_clear(eng: &mut Double, tables: &mut Tables) {
        vip_safety_zone_icon_clear(eng, &mut tables.actors(), 2);
    }
}
