//! The HUD messages CBasePlayer::UpdateClientData sends each frame from the player's
//! state. The m_fInitHUD block runs first, in `init_hud_block`. The ammo and the items
//! come later.

use crate::questions;
use std::collections::BTreeMap;

use gs_hooks::surface::{CvarRef, EngineApi, EntField, MsgDest};
use gs_hooks::CombatHooks;

use super::impulse::{flashlight_is_on, flashlight_turn_off, FLASH_DRAIN_TIME, WEAPON_SUIT_BIT};
use super::{
    hud, is_dead, statusbar, Ids, Msg, Player, FLASH_CHARGE_TIME, HIDEHUD_CROSSHAIR,
    HIDEHUD_FLASHLIGHT, HIDEHUD_HEALTH, HIDEHUD_MONEY, HIDEHUD_OBSERVER_CROSSHAIR, HIDEHUD_TIMER,
    OBS_ROAMING, TRAIN_NEW,
};
use crate::actors::Actors;
use crate::consts::{DMG_FALL, DMG_SHOWNHUD, DMG_TIMEBASED};
use crate::decal::coord;
use crate::entity::GameState;
use crate::fire::fire_targets;
use crate::kind::UseType;
use crate::multiplay::Rules;
use crate::pathtrack::unrounded;
use crate::rules;
use crate::toggle::length_f64;
use crate::weapons::base;
use crate::weapons::info::ITEM_FLAG_EXHAUSTIBLE;
use crate::weapons::Weapons;

/// Partial port of the m_fInitHUD block of CBasePlayer::UpdateClientData
///
/// The block runs when the player is marked m_fInitHUD (Spawn). It sends ResetHUD, then, on the
/// first block of the player, InitHUD (`rules::init_hud`) and the observer resets, with the first
/// env_fog's Fog message after InitHUD. Then Money, the c4 icon, the round timer, the hostage radar
/// positions, the weather and the team scores.
fn init_hud_block(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    players: &mut BTreeMap<u16, Player>,
    state: &mut GameState,
    rules: &mut Rules,
    hooks: &CombatHooks,
) {
    let to = MsgDest::One(ent);
    let Some(player) = players.get_mut(&ent) else {
        return;
    };
    if !player.init_hud {
        return;
    }
    // m_fInitHUD = FALSE, then ResetHUD, an empty message.
    player.init_hud = false;
    player.signals = Default::default();
    let first = !player.game_hud_initialized;
    eng.message(to, ids.get(Msg::ResetHUD), &[]);

    if first {
        // InitHUD, an empty message, followed by the first map fog.
        eng.message(to, ids.get(Msg::InitHUD), &[]);
        if let Some(body) = crate::trigger_misc::fog_message(state, eng) {
            eng.message(to, ids.get(Msg::Fog), &body);
        }
        // What a script changed of the weapons since the map's WeaponList.
        crate::weapons::info::write_changed(eng, ent, ids, &state.registry);
        rules::init_hud(eng, ids, ent, players, rules, state, hooks);
        if let Some(p) = players.get_mut(&ent) {
            p.game_hud_initialized = true;
        }
        // FireTargets "game_playerjoin", only in multiplay.
        if rules.is_multiplayer() {
            fire_targets(
                state,
                &mut Actors {
                    players: &mut *players,
                    rules: &mut *rules,
                    ids,
                    hooks,
                },
                eng,
                "game_playerjoin",
                Some(ent),
                Some(ent),
                UseType::Toggle,
            );
        }
        // The observer resets: m_iObserverLastMode = OBS_ROAMING. m_iObserverC4State = 0,
        // m_bObserverHasDefuser = false, and SetObserverAutoDirector (the flag is only assigned).
        if let Some(p) = players.get_mut(&ent) {
            p.observer_last_mode = OBS_ROAMING;
            p.observer_c4_state = 0;
            p.observer_has_defuser = false;
            p.observer_auto_director = false;
        }
    }
    // Money: m_iAccount as a long, then a byte 0.
    let account = players.get(&ent).map_or(0, |p| p.account);
    super::money::send_money(eng, ids, ent, account, false);

    if players.get(&ent).is_some_and(|p| p.has_defuser) {
        hud::status_icon_show(eng, to, ids, "defuser", [0, 160, 0]);
    }
    super::signals::set_bomb_icon_in(eng, ids, players, ent, false, hooks);
    if let Some(player) = players.get_mut(&ent) {
        rules.sync_round_timer(eng, ids, &mut player.hud, ent, state);
    }

    // SendHostagePos: the joining client gets every hostage's current radar position and the icon
    // of their number.
    crate::hostage::send_all_positions(state, eng, ids, rules, ent, hooks);

    // SendWeatherInfo: ReceiveW 1 for rain, 2 for snow, nothing otherwise.
    let weather = if has_class(eng, "env_rain") || has_class(eng, "func_rain") {
        1
    } else if has_class(eng, "env_snow") || has_class(eng, "func_snow") {
        2
    } else {
        0
    };
    if weather != 0 {
        eng.message(to, ids.get(Msg::ReceiveW), &[weather]);
    }

    // TeamScore CT then TERRORIST, in multiplay.
    if rules.is_multiplayer() {
        hud::team_score(eng, ids, to, "CT", rules.ct_wins);
        hud::team_score(eng, ids, to, "TERRORIST", rules.t_wins);
    }
    if flashlight_is_on(eng, ent) {
        let battery = players.get(&ent).map_or(0, |p| p.hud.flash_battery);
        eng.message(to, ids.get(Msg::Flashlight), &[1, battery as u8]);
    }
}

/// Whether the map has an entity of this classname.
fn has_class(eng: &mut dyn EngineApi, name: &str) -> bool {
    eng.find_entity_by_string(None, EntField::ClassName, name)
        .is_some()
}

/// The m_fInitHUD block, the data that changed, the zone icons, the radar and the scoreboard.
pub(crate) fn update_client_data(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let hooks = actors.hooks;
    hooks
        .update_client_data
        .dispatch(&mut (), eng, ent, |_, eng, ent| {
            client_data(state, actors, eng, ent);
        })
}

fn client_data(state: &mut GameState, actors: &mut Actors<'_>, eng: &mut dyn EngineApi, ent: u16) {
    let ids = actors.ids;
    init_hud_block(
        eng,
        ids,
        ent,
        actors.players,
        state,
        actors.rules,
        actors.hooks,
    );
    let Some(player) = actors.players.get_mut(&ent) else {
        return;
    };
    let title = &mut state.world.display_title;
    send_changes(
        actors.hooks,
        eng,
        ids,
        ent,
        player,
        &mut state.weapons,
        title,
    );
    // The player is taken out of the map while the status bar looks at the others (it never
    // aims at itself).
    if player.next_sbar_update_time < eng.time() {
        if let Some(mut player) = actors.players.remove(&ent) {
            let hostages = &state.hostages;
            statusbar::update_status_bar_timed(
                eng,
                ids,
                ent,
                &mut player,
                actors.players,
                hostages,
                &state.bots.smokes,
                actors.hooks,
            );
            actors.players.insert(ent, player);
        }
    }
    if let Some(player) = actors.players.get_mut(&ent) {
        out_of_ammo_hint(
            actors.hooks,
            eng,
            ent,
            player,
            &state.weapons,
            &state.registry,
        );
    }
    // HandleSignals.
    let now = eng.time();
    let buying = state.map_buying();
    super::signals::handle_signals_due(eng, actors, &state.spawn_points, buying, ent, now);
    scoreboard_updates(eng, actors, ent);
}

/// The client forgets what it knew and gets its HUD, the server name, the room type, the items
/// and what it shows about every player again.
pub(crate) fn force_client_dll_update(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let ids = actors.ids;
    let to = MsgDest::One(ent);
    let Some(player) = actors.players.get_mut(&ent) else {
        return;
    };
    player.hud.client_hide_hud = -1;
    player.next_sbar_update_time = -1.0;
    player.sbar_disappear_delay = 0.0;
    player.sbar_string0 = "";
    player.hud.next_account_health_update = -1.0;
    player.hud.client_health = -1;
    player.hud.client_battery = -1;
    player.fweapon = false;
    player.init_hud = true;
    player.hud.train |= TRAIN_NEW;
    update_client_data(state, actors, eng, ent);
    let buying = state.map_buying();
    super::signals::handle_signals(eng, actors, &state.spawn_points, buying, ent);

    let Some(player) = actors.players.get_mut(&ent) else {
        return;
    };
    player.ammo_last = [-1; 32];
    crate::rules::send_server_name(eng, ids, to);
    let room_type = eng.cvar_get_float(CvarRef::Name("room_type"));
    crate::ambient::send_room_type(eng, ent, room_type);
    crate::buy::commands::send_item_status(eng, ids, ent, player);

    let me_team = player.team_index();
    let alive = !is_dead(eng, ent);
    let free_for_all = crate::rules::is_free_for_all(eng);
    let shadow = i32::from(state.shadow_model).to_le_bytes();
    for (&i, other) in actors.players.iter() {
        if crate::multiplay::is_dormant(eng, i) {
            continue;
        }
        let team = other.team_index();
        if alive {
            if team == me_team {
                let origin = match eng.ent(i) {
                    Some(v) if !free_for_all => v.origin,
                    _ => [0.0; 3],
                };
                let mut body = [i as u8; 7];
                for (bytes, axis) in body[1..].as_chunks_mut::<2>().0.iter_mut().zip(origin) {
                    *bytes = coord(axis);
                }
                eng.message(to, ids.get(Msg::Radar), &body);
            }
            if team == me_team || team == 3 {
                other.location.send(eng, ids, to, i);
            }
        }
        hud::team_info(eng, ids, to, i, team);
        let frags = eng.ent(i).map_or(0, |v| v.frags as i32);
        hud::score_info(eng, ids, to, i, frags, other.deaths, u16::from(team));
        eng.message(to, ids.get(Msg::ShadowIdx), &shadow);
        let score = crate::rules::score_state(eng, (i, other), (ent, me_team), actors.hooks);
        hud::score_attrib(eng, ids, to, i, score);
    }
}

/// Each check sends its message to the client `ent` when the game's value differs from the
/// client's copy, and then updates the copy.
pub(crate) fn send_changes(
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &mut Player,
    weapons: &mut Weapons,
    display_title: &mut bool,
) {
    let (health, origin, armor) = eng
        .ent(ent)
        .map_or((0.0, [0.0; 3], 0.0), |v| (v.health, v.origin, v.armorvalue));
    let now = eng.time();
    let h = &mut player.hud;

    // HideWeapon and Crosshair.
    if h.hide_hud != h.client_hide_hud {
        eng.message(
            MsgDest::One(ent),
            ids.get(Msg::HideWeapon),
            &[h.hide_hud as u8],
        );
        if h.hide_hud != 0 && h.hide_hud & HIDEHUD_OBSERVER_CROSSHAIR == 0 {
            let changed = h.client_hide_hud.max(0) ^ h.hide_hud;
            let hides = HIDEHUD_FLASHLIGHT
                | HIDEHUD_HEALTH
                | HIDEHUD_TIMER
                | HIDEHUD_MONEY
                | HIDEHUD_CROSSHAIR;
            if changed & hides != 0 {
                eng.message(MsgDest::One(ent), ids.get(Msg::Crosshair), &[0]);
            }
        }
        h.client_hide_hud = h.hide_hud;
    }

    // SetFOV, with its copy for the HLTV proxies. pev->fov takes m_iFOV first.
    if h.fov != h.client_fov {
        if let Some(v) = eng.ent_mut(ent) {
            v.fov = h.fov as f32;
        }
        eng.message(MsgDest::One(ent), ids.get(Msg::SetFOV), &[h.fov as u8]);
        let copy = [ent as u8, h.fov as u8];
        eng.message(MsgDest::Spec, ids.get(Msg::HLTV), &copy);
    }

    // ShowGameTitle. It is global, so the first player data update sends it once, then clears the
    // CWorld flag.
    if *display_title {
        eng.message(MsgDest::One(ent), ids.get(Msg::GameTitle), &[0]);
        *display_title = false;
    }

    // Health. A health between 0 and 1 shows as 1.
    if health as i32 != h.client_health {
        let mut shown = (health as i32).clamp(0, 255);
        if health > 0.0 && health <= 1.0 {
            shown = 1;
        }
        eng.message(MsgDest::One(ent), ids.get(Msg::Health), &[shown as u8]);
        h.client_health = health as i32;
    }

    // Battery.
    if armor as i32 != h.client_battery {
        h.client_battery = armor as i32;
        eng.message(
            MsgDest::One(ent),
            ids.get(Msg::Battery),
            &(armor as i32 as i16).to_le_bytes(),
        );
    }

    // Damage. The coords are where the damage came from: the centre of the inflictor, the player's
    // own origin when there is none, and zero for a fall on itself.
    let (dmg_take, dmg_save, inflictor) = eng.ent(ent).map_or((0.0, 0.0, None), |v| {
        (v.dmg_take, v.dmg_save, v.dmg_inflictor)
    });
    if dmg_take != 0.0 || dmg_save != 0.0 || h.hud_damage != h.damage_type {
        let damage_origin = match inflictor {
            None => origin,
            Some(other) if other == ent && h.damage_type & DMG_FALL != 0 => [0.0; 3],
            Some(other) => {
                let own = eng
                    .ent(other)
                    .map(|v| [0, 1, 2].map(|i| (v.absmin[i] + v.absmax[i]) * 0.5));
                match own {
                    Some(own) => questions::center(hooks, eng, other, own),
                    None => origin,
                }
            }
        };
        // Layout: save byte, take byte, the visible bits as a long, then three coords.
        let mut body = [0u8; 12];
        body[0] = dmg_save as i32 as u8;
        body[1] = dmg_take as i32 as u8;
        body[2..6].copy_from_slice(&(h.damage_type & DMG_SHOWNHUD).to_le_bytes());
        for (i, c) in damage_origin.iter().enumerate() {
            body[6 + 2 * i..8 + 2 * i].copy_from_slice(&coord(*c));
        }
        eng.message(MsgDest::One(ent), ids.get(Msg::Damage), &body);
        if let Some(v) = eng.ent_mut(ent) {
            v.dmg_take = 0.0;
            v.dmg_save = 0.0;
        }
        h.hud_damage = h.damage_type;
        // Clears the damage that has no time base: only DMG_TIMEBASED bits stay.
        h.damage_type &= DMG_TIMEBASED;
    }

    // FlashBat: a lit flashlight drains one unit per FLASH_DRAIN_TIME and turns itself off at 0; a
    // dark one charges one unit per FLASH_CHARGE_TIME up to 100.
    if h.flash_light_time != 0.0 && h.flash_light_time <= now {
        if flashlight_is_on(eng, ent) {
            if h.flash_battery != 0 {
                h.flash_light_time = now + FLASH_DRAIN_TIME;
                h.flash_battery -= 1;
                if h.flash_battery <= 0 {
                    flashlight_turn_off(eng, ids, ent, h);
                }
            }
        } else if h.flash_battery < 100 {
            h.flash_light_time = now + FLASH_CHARGE_TIME;
            h.flash_battery += 1;
        } else {
            h.flash_light_time = 0.0;
        }
        eng.message(
            MsgDest::One(ent),
            ids.get(Msg::FlashBat),
            &[h.flash_battery as u8],
        );
    }

    // Train. TRAIN_NEW is cleared after the message.
    if h.train & TRAIN_NEW != 0 {
        eng.message(
            MsgDest::One(ent),
            ids.get(Msg::Train),
            &[(h.train & 0xF) as u8],
        );
        h.train &= !TRAIN_NEW;
    }

    // SendAmmoUpdate, then the weapons: each slot's head sends its own data and then its list. The
    // FOV copy is taken after those, as the original does.
    crate::weapons::ammo::send_ammo_update(eng, ids, ent, player);
    let heads = player.items;
    for item in heads.into_iter().flatten() {
        base::update_client_data(hooks, eng, ids, ent, player, weapons, item);
    }
    player.client_active = player.active;
    player.hud.client_fov = player.hud.fov;
}

fn out_of_ammo_hint(
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    weapons: &Weapons,
    registry: &crate::weapons::info::Registry,
) {
    // The first active, non-exhaustible weapon with neither clip nor reserve ammo gives this
    // one-time hint, queued after the status bar's hints. AmmoInventory returns -1 for no ammo
    // type, which also counts as empty.
    let unseen = player.display_history & super::hint::DHF_AMMO_EXHAUSTED == 0;
    let active = player
        .active
        .filter(|&item| unseen && crate::questions::is_weapon(hooks, eng, item));
    let exhausted = unseen
        && active
            .and_then(|item| weapons.get(item))
            .is_some_and(|weapon| {
                registry
                    .info(weapon.id)
                    .is_none_or(|info| info.flags & ITEM_FLAG_EXHAUSTIBLE == 0)
                    && weapon.clip == 0
                    && usize::try_from(weapon.primary_ammo)
                        .map_or(-1, |slot| player.ammo.get(slot).copied().unwrap_or(0))
                        < 1
            });
    if exhausted {
        player.display_history |= super::hint::DHF_AMMO_EXHAUSTED;
        super::hint::hint_message(hooks, eng, ent, player, "#Hint_out_of_ammo");
    }
}

/// The radar and the scoreboard part of UpdateClientData for the player in slot `ent`. The radar,
/// tells the living teammates where `ent` is, once a second and only after it moved 64 units. The
/// HealthInfo and Account messages, go to every player each 5 s or when the money or the health
/// changed. mp_scoreboard_showmoney and mp_scoreboard_showhealth -1 send nothing.
fn scoreboard_updates(eng: &mut dyn EngineApi, actors: &mut Actors, ent: u16) {
    let (ids, players) = (actors.ids, &mut *actors.players);
    let now = eng.time();
    let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
    let dead = is_dead(eng, ent);
    // The radar: `time > m_tmNextRadarUpdate` for a living player. The next check is 1.0f later (a
    // float literal), and m_vLastOrigin takes the origin each check.
    let (me_team, radar) = {
        let Some(me) = players.get_mut(&ent) else {
            return;
        };
        let me_team = me.team_index();
        let mut radar = false;
        if !dead && now > me.hud.next_radar_update {
            me.hud.next_radar_update = now + 1.0;
            radar = length_f64(unrounded(origin, me.hud.last_origin)) >= 64.0;
            me.hud.last_origin = origin;
        }
        (me_team, radar)
    };
    if radar {
        // Each other living player on this team gets the origin.
        let shown = if crate::rules::is_free_for_all(eng) {
            [0.0; 3]
        } else {
            origin
        };
        let mut body = [ent as u8; 7];
        for (bytes, axis) in body[1..].as_chunks_mut::<2>().0.iter_mut().zip(shown) {
            *bytes = coord(axis);
        }
        for (&i, other) in players.iter() {
            if i == ent || is_dead(eng, i) || other.team_index() != me_team {
                continue;
            }
            eng.message(MsgDest::One(i), ids.get(Msg::Radar), &body);
        }
    }

    // HealthInfo and Account: only for a CT or a TERRORIST, when the money or the health moved, or
    // 5 s have passed since the last send.
    let Some(me) = players.get(&ent) else {
        return;
    };
    let team = me.team_index();
    let account = me.account;
    let health = me.hud.client_health;
    let due = (team == 1 || team == 2)
        && (me.hud.last_account != account
            || me.hud.last_client_health != health
            || me.hud.next_account_health_update < now);
    if !due {
        return;
    }
    let show_money = eng.cvar_get_float(CvarRef::Handle(actors.rules.cvars.scoreboard_showmoney));
    let show_health = eng.cvar_get_float(CvarRef::Handle(actors.rules.cvars.scoreboard_showhealth));
    if show_money == -1.0 && show_health == -1.0 {
        return;
    }
    if let Some(me) = players.get_mut(&ent) {
        me.hud.next_account_health_update = now + 5.0;
    }
    for (&i, player) in players.iter() {
        let receiver = player.team_index();
        if show_health != -1.0 {
            let shown = rules::should_show(&*eng, show_health as i32, team, receiver);
            let body = rules::entity_long(ent, if shown { health } else { -1 });
            eng.message(MsgDest::One(i), ids.get(Msg::HealthInfo), &body);
        }
        if show_money != -1.0 {
            let shown = rules::should_show(&*eng, show_money as i32, team, receiver);
            let body = rules::entity_long(ent, if shown { account } else { -1 });
            eng.message(MsgDest::One(i), ids.get(Msg::Account), &body);
        }
    }
    if let Some(me) = players.get_mut(&ent) {
        me.hud.last_account = account;
        me.hud.last_client_health = health;
    }
}

/// The radiation range goes to the client `ent` at most once every 0.25 s, and only when its
/// byte changes. Each gate that passes draws RANDOM_LONG(0, 3); on a 0 the range resets to 1000.
pub(crate) fn update_geiger_counter(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    players: &mut BTreeMap<u16, Player>,
) {
    let now = eng.time();
    let Some(player) = players.get_mut(&ent) else {
        return;
    };
    let h = &mut player.hud;
    // The delay is per update, so the message is not flooded.
    if now < h.geiger_delay {
        return;
    }
    // m_flgeigerDelay = time + 0.25: a double sum, rounded once to the float.
    h.geiger_delay = (f64::from(now) + 0.25) as f32;
    // range = byte(m_flgeigerRange / 4.0). The range is at most 1000.
    let range = (f64::from(h.geiger_range) / 4.0) as u8;
    if i32::from(range) != h.geiger_range_prev {
        h.geiger_range_prev = i32::from(range);
        eng.message(MsgDest::One(ent), ids.get(Msg::Geiger), &[range]);
    }
    // The counter resets on a 0 from RANDOM_LONG(0, 3).
    if eng.random_long(0, 3) == 0 {
        if let Some(player) = players.get_mut(&ent) {
            player.hud.geiger_range = 1000.0;
        }
    }
}

/// Only a player with the suit runs the geiger counter. The training-only tail after the
/// multiplayer return has no observable work in CS: `SetSuitUpdate` is an empty body, so its
/// sentence queue is never populated.
pub(crate) fn check_suit_update(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    players: &mut BTreeMap<u16, Player>,
) {
    let has_suit = eng
        .ent(ent)
        .is_some_and(|v| v.weapons & WEAPON_SUIT_BIT != 0);
    if !has_suit {
        return;
    }
    update_geiger_counter(eng, ids, ent, players);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::player::usermsg::link;
    use crate::player::{Team, FL_CLIENT};

    /// Slot 1 a CT and slot 2 a TERRORIST, both at `origin`.
    fn two_players(eng: &mut Double, origin: [f32; 3]) -> BTreeMap<u16, Player> {
        let mut players = BTreeMap::new();
        for (ent, team) in [(1u16, Team::CounterTerrorist), (2, Team::Terrorist)] {
            let v = eng.ent_mut(ent).expect("edict");
            v.flags = FL_CLIENT;
            v.origin = origin;
            players.insert(
                ent,
                Player {
                    team: Some(team),
                    ..Default::default()
                },
            );
        }
        players
    }

    /// `scoreboard_updates` with mp_scoreboard_showmoney and mp_scoreboard_showhealth at 3.
    fn scoreboard(eng: &mut Double, ids: &Ids, ent: u16, players: &mut BTreeMap<u16, Player>) {
        let mut rules = Rules::default();
        rules.cvars = crate::multiplay::Cvars::register(eng);
        let mut actors = Actors {
            players,
            rules: &mut rules,
            ids,
            hooks: &Default::default(),
        };
        scoreboard_updates(eng, &mut actors, ent);
    }

    /// The (destination, body) of each sent message of kind `kind`.
    fn sent_of(eng: &Double, kind: u8) -> Vec<(MsgDest, Vec<u8>)> {
        eng.sent
            .iter()
            .filter(|(_, k, _)| *k == kind)
            .map(|(d, _, b)| (*d, b.clone()))
            .collect()
    }

    /// gDisplayTitle is consumed by the first UpdateClientData and its ShowGameTitle body is one
    /// zero byte.
    #[test]
    fn game_title_is_sent_once_with_a_zero_byte() {
        let mut eng = Double::new(1);
        let ids = link(&mut eng);
        let title = ids.get(Msg::GameTitle);
        let mut player = Player::default();
        let mut weapons = Weapons::default();
        let mut display_title = true;

        send_changes(
            &Default::default(),
            &mut eng,
            &ids,
            1,
            &mut player,
            &mut weapons,
            &mut display_title,
        );
        assert_eq!(sent_of(&eng, title), vec![(MsgDest::One(1), vec![0])]);
        assert!(!display_title);

        eng.sent.clear();
        send_changes(
            &Default::default(),
            &mut eng,
            &ids,
            1,
            &mut player,
            &mut weapons,
            &mut display_title,
        );
        assert!(sent_of(&eng, title).is_empty());
    }

    /// An empty non-exhaustible weapon queues "#Hint_out_of_ammo" once; an empty grenade
    /// (ITEM_FLAG_EXHAUSTIBLE) does not.
    #[test]
    fn out_of_ammo_hint_is_queued_once_and_not_for_a_grenade() {
        use crate::weapons::base::Weapon;
        let mut eng = Double::new(8);
        eng.ent_mut(1).expect("player").health = 100.0;
        let mut weapons = Weapons::default();
        let run = |eng: &mut Double, weapons: &mut Weapons, player: &mut Player| {
            out_of_ammo_hint(
                &Default::default(),
                eng,
                1,
                player,
                weapons,
                &Default::default(),
            );
        };

        let mut grenade = Weapon::new(crate::weapons::WeaponId::HeGrenade);
        grenade.primary_ammo = 12;
        weapons.set(5, grenade);
        let mut player = Player {
            show_hints: true,
            active: Some(5),
            ..Player::default()
        };
        run(&mut eng, &mut weapons, &mut player);
        assert_eq!(player.hint_queue.queued(), 0);
        assert_eq!(
            player.display_history & super::super::hint::DHF_AMMO_EXHAUSTED,
            0
        );

        let mut rifle = Weapon::new(crate::weapons::WeaponId::Ak47);
        rifle.primary_ammo = 2;
        weapons.set(6, rifle);
        player.active = Some(6);
        run(&mut eng, &mut weapons, &mut player);
        assert_eq!(player.hint_queue.queued(), 1);
        run(&mut eng, &mut weapons, &mut player);
        assert_eq!(player.hint_queue.queued(), 1, "the bit stops a second hint");
    }

    /// The first HUD setup sends InitHUD's map fog and every existing hostage position to the
    /// joining client.
    #[test]
    fn init_hud_sends_fog_and_hostage_radar_snapshot() {
        let mut eng = Double::new(8);
        let ids = link(&mut eng);
        let mut players = BTreeMap::new();
        players.insert(
            1,
            Player {
                init_hud: true,
                ..Player::default()
            },
        );
        let mut state = GameState::default();
        let fog = eng.ent_mut(3).expect("fog");
        fog.classname = "env_fog".into();
        fog.rendercolor = [1.0, 2.0, 3.0];
        state.fogs.insert(3, 0.002);
        let hostage = eng.ent_mut(4).expect("hostage");
        hostage.classname = "hostage_entity".into();
        hostage.origin = [8.0, 16.0, 24.0];
        state.hostages.insert(
            4,
            crate::hostage::Hostage {
                index: 2,
                ..Default::default()
            },
        );
        let mut rules = Rules::default();

        init_hud_block(
            &mut eng,
            &ids,
            1,
            &mut players,
            &mut state,
            &mut rules,
            &CombatHooks::default(),
        );

        assert_eq!(
            sent_of(&eng, ids.get(Msg::Fog)),
            vec![(MsgDest::One(1), vec![1, 2, 3, 111, 18, 3, 59])]
        );
        assert_eq!(
            sent_of(&eng, ids.get(Msg::HostagePos)),
            vec![(MsgDest::One(1), vec![1, 2, 64, 0, 128, 0, 192, 0])]
        );
    }

    /// HealthInfo and Account go to each client when the money moves, and again after 5 s with no
    /// change. The next send is `m_tmNextAccountHealthUpdate = time + 5.0f`, and a send needs
    /// `m_tmNextAccountHealthUpdate < time`.
    #[test]
    fn health_and_account_go_to_every_client_on_change_then_after_5s() {
        let mut eng = Double::new(4);
        let ids = link(&mut eng);
        let mut players = two_players(&mut eng, [0.0; 3]);
        let health_kind = ids.get(Msg::HealthInfo);
        let account_kind = ids.get(Msg::Account);

        // t=1: the money changes, so each of the two clients gets one of each for ent 1.
        eng.set_time(1.0);
        players.get_mut(&1).unwrap().account = 100;
        scoreboard(&mut eng, &ids, 1, &mut players);
        assert_eq!(sent_of(&eng, health_kind).len(), 2);
        assert_eq!(sent_of(&eng, account_kind).len(), 2);

        // t=3: nothing moved and 5 s have not passed.
        eng.sent.clear();
        eng.set_time(3.0);
        scoreboard(&mut eng, &ids, 1, &mut players);
        assert!(
            sent_of(&eng, health_kind).is_empty(),
            "no resend before 5 s"
        );

        // t=6.5: past the 6.0 that is 5 s after the t=1 send, so the periodic resend goes out.
        eng.set_time(6.5);
        scoreboard(&mut eng, &ids, 1, &mut players);
        assert_eq!(sent_of(&eng, health_kind).len(), 2, "the resend after 5 s");
    }

    /// The geiger range goes out on the schedule: at most once per 0.25 s, and only when the byte
    /// changes.
    #[test]
    fn the_geiger_range_is_sent_on_the_schedule_and_only_when_it_changes() {
        let mut eng = Double::new(3);
        let ids = link(&mut eng);
        let mut players = two_players(&mut eng, [0.0; 3]);
        let kind = ids.get(Msg::Geiger);
        // Precache sets the range to 1000 and the previous byte to 1000.
        players.get_mut(&1).unwrap().hud.geiger_range = 1000.0;
        players.get_mut(&1).unwrap().hud.geiger_range_prev = 1000;

        // t=0: the first gate sends 250 (1000 / 4), a byte the client has not seen.
        eng.set_time(0.0);
        update_geiger_counter(&mut eng, &ids, 1, &mut players);
        assert_eq!(sent_of(&eng, kind), vec![(MsgDest::One(1), vec![250])]);

        // t=0.1: the gate is shut, so nothing goes out even though the range changed.
        eng.sent.clear();
        eng.set_time(0.1);
        players.get_mut(&1).unwrap().hud.geiger_range = 500.0;
        update_geiger_counter(&mut eng, &ids, 1, &mut players);
        assert!(sent_of(&eng, kind).is_empty());

        // t=0.25: the gate opens and the byte is now 125, which differs, so it goes out.
        eng.set_time(0.25);
        update_geiger_counter(&mut eng, &ids, 1, &mut players);
        assert_eq!(sent_of(&eng, kind), vec![(MsgDest::One(1), vec![125])]);
    }

    /// CheckSuitUpdate, gates the geiger counter on the suit bit, which the original sets at spawn.
    #[test]
    fn the_geiger_counter_needs_the_suit() {
        let mut eng = Double::new(3);
        let ids = link(&mut eng);
        let mut players = two_players(&mut eng, [0.0; 3]);
        let kind = ids.get(Msg::Geiger);
        players.get_mut(&1).unwrap().hud.geiger_range_prev = 1000;
        eng.set_time(0.0);

        check_suit_update(&mut eng, &ids, 1, &mut players);
        assert!(sent_of(&eng, kind).is_empty(), "no suit, no geiger");

        eng.ent_mut(1).unwrap().weapons |= WEAPON_SUIT_BIT;
        check_suit_update(&mut eng, &ids, 1, &mut players);
        assert_eq!(
            sent_of(&eng, kind).len(),
            1,
            "the suit sends the geiger range"
        );
    }

    /// The radar goes to the living teammates once the player moved 64 units, at most once a
    /// second.
    #[test]
    fn the_radar_reaches_living_teammates_after_a_move() {
        let mut eng = Double::new(4);
        let ids = link(&mut eng);
        let mut players = two_players(&mut eng, [0.0; 3]);
        // A second CT, slot 3, alive.
        eng.ent_mut(3).unwrap().flags = FL_CLIENT;
        players.insert(
            3,
            Player {
                team: Some(Team::CounterTerrorist),
                ..Default::default()
            },
        );
        let kind = ids.get(Msg::Radar);

        // t=2, the origin 100 units from the last origin (zero): the radar goes to slot 3 only.
        eng.set_time(2.0);
        eng.ent_mut(1).unwrap().origin = [100.0, 0.0, 0.0];
        scoreboard(&mut eng, &ids, 1, &mut players);
        let radar = sent_of(&eng, kind);
        // The slot, then x, y and z in eighths of a unit: 100 is 800 or 0x0320.
        assert_eq!(radar, [(MsgDest::One(3), vec![1, 0x20, 0x03, 0, 0, 0, 0])]);
    }

    /// A dead player sends none, the time must be past the next check (not at it), each check sets
    /// the next one a second later, and 64 units are far enough.
    #[test]
    fn the_radar_waits_for_its_time_a_living_player_and_64_units() {
        let mut eng = Double::new(4);
        let ids = link(&mut eng);
        let mut players = two_players(&mut eng, [0.0; 3]);
        eng.ent_mut(3).unwrap().flags = FL_CLIENT;
        players.insert(
            3,
            Player {
                team: Some(Team::CounterTerrorist),
                ..Default::default()
            },
        );
        players.get_mut(&1).unwrap().hud.next_radar_update = 2.0;
        let kind = ids.get(Msg::Radar);
        let mut sent_at = |time: f32, x: f32, deadflag: u8| {
            eng.set_time(time);
            let me = eng.ent_mut(1).unwrap();
            me.origin = [x, 0.0, 0.0];
            me.deadflag = deadflag;
            let before = sent_of(&eng, kind).len();
            scoreboard(&mut eng, &ids, 1, &mut players);
            sent_of(&eng, kind).len() - before
        };
        assert_eq!(sent_at(2.5, 64.0, 2), 0, "dead");
        assert_eq!(sent_at(2.0, 64.0, 0), 0, "at the time of the check");
        assert_eq!(sent_at(2.5, 64.0, 0), 1, "past it, 64 units away");
        assert_eq!(sent_at(3.5, 264.0, 0), 0, "a second later, to the instant");
        assert_eq!(sent_at(3.75, 264.0, 0), 1, "more than a second later");
        assert_eq!(sent_at(5.0, 327.5, 0), 0, "63.5 units");
    }
}
