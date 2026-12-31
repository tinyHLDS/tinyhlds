//! The observer (spectator) mode: the target search, the mode changes, the per-frame observer
//! think, and the HUD it feeds, with the progress bar of the observed player.
//!
//! The observer's entity holds its mode in iuser1 and its target in iuser2. The target is also kept
//! as an entity index in `Player::observer_target`, which is the original's m_hObserverTarget
//! EHandle. The C API hook wrappers (LINK_HOOK_*) are not ported.

use gs_proto::text::Text as _;
use std::collections::BTreeMap;

use gs_hooks::surface::{CvarRef, EngineApi, MsgDest};

use super::death::DEAD_DYING;
use super::hud::{client_print, HUD_PRINTCENTER, STATUSICON_HIDE, STATUSICON_SHOW};
use super::signals::SIGNAL_BOMB;
use super::usermsg::{Ids, Msg};
use super::{
    Player, DEAD_DEAD, DEAD_RESPAWNABLE, DEFAULT_FOV, OBS_CHASE_FREE, OBS_CHASE_LOCKED, OBS_IN_EYE,
    OBS_MAP_CHASE, OBS_MAP_FREE, OBS_NONE, OBS_ROAMING,
};
use crate::combat::flash::screen_fade_body;
use crate::consts::{EF_NODRAW, IN_JUMP};
use crate::rules::FADETOBLACK_STAY;
use crate::weapons::Weapons;

/// `CAMERA_MODE_SPEC_ANYONE`: any player may be watched.
pub(crate) const CAMERA_MODE_SPEC_ANYONE: i32 = 0;
/// `CAMERA_MODE_SPEC_ONLY_TEAM`: only the observer's team may be watched.
const CAMERA_MODE_SPEC_ONLY_TEAM: i32 = 1;
/// `CAMERA_MODE_SPEC_ONLY_FIRST_PERSON`: only in-eye views are allowed.
const CAMERA_MODE_SPEC_ONLY_FIRST_PERSON: i32 = 2;
/// `STATUS_NIGHTVISION_OFF`.
const STATUS_NIGHTVISION_OFF: u8 = 0;
/// `STATUS_NIGHTVISION_ON`.
const STATUS_NIGHTVISION_ON: u8 = 1;
/// `STATUSICON_FLASH`.
const STATUSICON_FLASH: i32 = 2;
/// `IN_ATTACK`.
const IN_ATTACK: i32 = 1 << 0;
/// `IN_ATTACK2`.
const IN_ATTACK2: i32 = 1 << 11;
/// The fade color of the observer's blindness, Vector(255, 255, 255).
const WHITE: [u8; 3] = [255, 255, 255];
/// The C4 and defuser icons' colour, RGB(0, 160, 0).
const ICON_RGB: [u8; 3] = [0, 160, 0];

/// A WRITE_BYTE of an int: the low byte.
fn byte(v: i32) -> u8 {
    v as u8
}

/// The camera mode the observers are held to: mp_forcechasecam, and mp_forcecamera when that is
/// 0 (CAMERA_MODE_SPEC_ANYONE). With fadetoblack set to stay, the first-person mode is forced.
pub(crate) fn get_force_camera(
    eng: &mut dyn EngineApi,
    observer: u16,
    hooks: &gs_hooks::CombatHooks,
) -> i32 {
    hooks
        .get_force_camera
        .dispatch(&mut (), eng, observer, |_, eng, _| force_camera(eng))
}

fn force_camera(eng: &dyn EngineApi) -> i32 {
    if eng.cvar_get_float(CvarRef::Name("mp_fadetoblack")) != FADETOBLACK_STAY {
        let mut ret = eng.cvar_get_float(CvarRef::Name("mp_forcechasecam")) as i32;
        if ret == CAMERA_MODE_SPEC_ANYONE {
            ret = eng.cvar_get_float(CvarRef::Name("mp_forcecamera")) as i32;
        }
        ret
    } else {
        CAMERA_MODE_SPEC_ONLY_FIRST_PERSON
    }
}

/// The player in slot `index` that `observer` may watch, if it is one: a connected player other
/// than the observer, not an observer, not hidden, not unassigned, and on the observer's team
/// when `same_team` is set. A disconnected player has no entry in `players`, so it is no target.
pub(crate) fn is_valid_target(
    players: &BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    observer: u16,
    index: i32,
    same_team: bool,
    hooks: &gs_hooks::CombatHooks,
) -> Option<u16> {
    hooks.observer_is_valid_target.dispatch(
        &mut (),
        eng,
        observer,
        index,
        same_team,
        |_, eng, observer, index, same_team| valid_target(players, eng, observer, index, same_team),
    )
}

fn valid_target(
    players: &BTreeMap<u16, Player>,
    eng: &dyn EngineApi,
    observer: u16,
    index: i32,
    same_team: bool,
) -> Option<u16> {
    if index > i32::from(eng.max_clients()) || index < 1 {
        return None;
    }
    let idx = index as u16;
    let player = players.get(&idx)?;
    if idx == observer {
        return None;
    }
    let v = eng.ent(idx)?;
    if v.iuser1 != OBS_NONE {
        return None;
    }
    if v.effects & EF_NODRAW != 0 {
        return None;
    }
    let me = players.get(&observer)?;
    if player.team_index() == 0 || (same_team && player.team_index() != me.team_index()) {
        return None;
    }
    Some(idx)
}

/// UTIL_ScreenFade, to one client: the ScreenFade message `body` (see `screen_fade_body` for its
/// layout). A fake client gets none.
pub(crate) fn send_screen_fade(eng: &mut dyn EngineApi, ids: &Ids, ent: u16, body: [u8; 10]) {
    if !crate::effects::is_net_client(eng, ent) {
        return;
    }
    eng.message(MsgDest::One(ent), ids.get(Msg::ScreenFade), &body);
}

/// The progress bar of `ent` runs for `time` seconds, `elapsed` of them already gone (0 clears
/// it). The bar goes to `ent` and to each player that observes it in-eye (iuser1 OBS_IN_EYE,
/// iuser2 the slot), as BarTime2 with the time and the percent elapsed.
pub(crate) fn set_progress_bar_time2(
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    time: i32,
    mut elapsed: f32,
) {
    let now = eng.time();
    if let Some(p) = players.get_mut(&ent) {
        if time != 0 {
            p.progress_start = now - elapsed;
            let end = f64::from(time) + f64::from(now) - f64::from(elapsed);
            p.progress_end = end as f32;
        } else {
            elapsed = 0.0;
            p.progress_start = 0.0;
            p.progress_end = 0.0;
        }
    }
    // `short iTimeElapsed = (timeElapsed * 100.0 / (m_progressEnd - m_progressStart))`: both
    // times are taken before they are rounded, so their difference is `time`. A bar of no length
    // is 0 / 0, which the x87 converts to the smallest short.
    let percent = match time {
        0 => i16::MIN,
        _ => (f64::from(elapsed) * 100.0 / f64::from(time)) as i16,
    };
    let mut bytes = Vec::with_capacity(4);
    bytes.extend_from_slice(&(time as i16).to_le_bytes());
    bytes.extend_from_slice(&percent.to_le_bytes());
    eng.message(MsgDest::One(ent), ids.get(Msg::BarTime2), &bytes);
    send_to_in_eye_observers(players, eng, ids, ent, Msg::BarTime2, &bytes);
}

/// The observer loop of SetProgressBarTime and SetProgressBarTime2: `msg` with `bytes` goes to each
/// player whose observer is in-eye (iuser1 OBS_IN_EYE) on `ent` (iuser2 the slot).
pub(crate) fn send_to_in_eye_observers(
    players: &BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    msg: Msg,
    bytes: &[u8],
) {
    for idx in players.keys().copied().collect::<Vec<_>>() {
        if is_observing_player(eng, idx, ent) {
            eng.message(MsgDest::One(idx), ids.get(msg), bytes);
        }
    }
}

pub(crate) fn is_observing_player(eng: &dyn EngineApi, observer: u16, ent: u16) -> bool {
    eng.ent(observer)
        .is_some_and(|v| v.iuser1 == OBS_IN_EYE && v.iuser2 == i32::from(ent))
}

/// The effects an observer gets from the player it watches in-eye: its progress bar, its
/// blindness fade and its night vision. Leaving in-eye clears them. `old_mode` is the mode the
/// observer was in before the change.
pub(crate) fn update_client_effects(
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    observer: u16,
    old_mode: i32,
    hooks: &gs_hooks::CombatHooks,
) {
    let now = eng.time();
    let blindness_ok = eng.cvar_get_float(CvarRef::Name("mp_fadetoblack")) != FADETOBLACK_STAY;
    let mode = eng.ent(observer).map_or(OBS_NONE, |v| v.iuser1);
    let mut clear_progress = false;
    let mut clear_blindness = false;
    let mut clear_nightvision = false;

    if mode == OBS_IN_EYE {
        clear_progress = true;
        clear_blindness = true;
        clear_nightvision = true;
        let target = players.get(&observer).and_then(|p| p.observer_target);
        let target = target.filter(|&t| crate::questions::asked_player(hooks, eng, t));
        if let Some(t) = target.and_then(|t| players.get(&t)) {
            let (pstart, pend) = (t.progress_start, t.progress_end);
            let (bstart, bfade, bhold, balpha) = (
                t.blind_start_time,
                t.blind_fade_time,
                t.blind_hold_time,
                t.blind_alpha,
            );
            let t_nv = t.night_vision_on;
            if pstart != 0.0 && pend != 0.0 && pend > pstart && pend > now {
                let percent_remaining = now - pstart;
                set_progress_bar_time2(
                    players,
                    eng,
                    ids,
                    observer,
                    (f64::from(pend) - f64::from(pstart)) as i32,
                    percent_remaining,
                );
                clear_progress = false;
            }
            if blindness_ok && bstart != 0.0 && bfade != 0.0 {
                // The sums are rounded to a float once, at the end.
                let [fade, hold, start] = [bfade, bhold, bstart].map(f64::from);
                let end_time = (fade + hold + start) as f32;
                if end_time > now {
                    clear_blindness = false;
                    let mut fade_time = bfade;
                    let mut alpha = balpha as f32;
                    let mut hold_time = (hold + start - f64::from(now)) as f32;
                    if hold_time <= 0.0 {
                        hold_time = 0.0;
                        let left = f64::from(end_time) - f64::from(now);
                        let ratio = (left / fade) as f32;
                        alpha = balpha as f32 * ratio;
                        fade_time *= ratio;
                    }
                    let body = screen_fade_body(WHITE, fade_time, hold_time, alpha as i32, 0);
                    send_screen_fade(eng, ids, observer, body);
                }
            }
            clear_nightvision = false;
            let me_nv = players.get(&observer).is_some_and(|p| p.night_vision_on);
            if t_nv != me_nv {
                let status = if t_nv {
                    STATUS_NIGHTVISION_ON
                } else {
                    STATUS_NIGHTVISION_OFF
                };
                eng.message(MsgDest::One(observer), ids.get(Msg::NVGToggle), &[status]);
                if let Some(p) = players.get_mut(&observer) {
                    p.night_vision_on = t_nv;
                }
            }
        }
    } else if old_mode == OBS_IN_EYE {
        clear_progress = true;
        clear_blindness = true;
        clear_nightvision = true;
    }

    if clear_progress {
        // SetProgressBarTime(0): the BarTime message for the observer.
        crate::weapons::c4::set_progress_bar_time(eng, players, ids, observer, 0);
    }
    if blindness_ok && clear_blindness {
        // UTIL_ScreenFade(pPlayer, black, 0.001, 0, 0, FFADE_IN), the flags 0 of FFADE_IN.
        let body = screen_fade_body([0, 0, 0], 0.001, 0.0, 0, 0);
        send_screen_fade(eng, ids, observer, body);
    }
    if clear_nightvision {
        eng.message(
            MsgDest::One(observer),
            ids.get(Msg::NVGToggle),
            &[STATUS_NIGHTVISION_OFF],
        );
        if let Some(p) = players.get_mut(&observer) {
            p.night_vision_on = false;
        }
    }
}

/// The next player `observer` may watch, in slot order from its current target, backwards when
/// `reverse` is set, or the one called `name` when given (`names` maps slots to names). It
/// moves the observer to the target, sends the target's health and moves its iuser2. It does
/// nothing within 0.25 s of the last search.
pub(crate) fn find_next_player(
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    observer: u16,
    reverse: bool,
    name: Option<(&str, &BTreeMap<u16, String>)>,
    hooks: &gs_hooks::CombatHooks,
) {
    let names = name.map(|(_, names)| names);
    hooks.observer_find_next_player.dispatch(
        &mut (),
        eng,
        observer,
        reverse,
        name.is_some(),
        name.map_or("", |(wanted, _)| wanted),
        |_, eng, observer, reverse, by_name, wanted| {
            let wanted = by_name.then_some(wanted);
            next_player(players, eng, ids, observer, reverse, (wanted, names), hooks);
        },
    )
}

/// The search itself. A handler that asks for a name where the caller had none is matched
/// against the players' own `netname`.
fn next_player(
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    observer: u16,
    reverse: bool,
    (name, names): (Option<&str>, Option<&BTreeMap<u16, String>>),
    hooks: &gs_hooks::CombatHooks,
) {
    let now = eng.time();
    let Some(me) = players.get(&observer) else {
        return;
    };
    if me.next_follow_time != 0.0 && me.next_follow_time > now {
        return;
    }
    let force = get_force_camera(eng, observer, hooks);
    let spectator = me.spectator;
    let start = me.observer_target.unwrap_or(observer);
    if let Some(p) = players.get_mut(&observer) {
        p.next_follow_time = now + 0.25;
        p.observer_target = None;
    }
    let mut current = i32::from(start);
    let dir = if reverse { -1 } else { 1 };
    let same_team = force != CAMERA_MODE_SPEC_ANYONE && !spectator;
    let max = i32::from(eng.max_clients());
    loop {
        current += dir;
        // Loop through the clients.
        if current > max {
            current = 1;
        } else if current < 1 {
            current = max;
        }
        let target = is_valid_target(players, eng, observer, current, same_team, hooks);
        if let Some(p) = players.get_mut(&observer) {
            p.observer_target = target;
        }
        if let Some(t) = target {
            match name {
                None => break,
                Some(wanted) => {
                    let netname = match names {
                        Some(names) => names.get(&t),
                        None => players.get(&t).map(|p| &p.netname),
                    };
                    if netname.is_some_and(|n| n == wanted) {
                        break;
                    }
                }
            }
        }
        if current == i32::from(start) {
            break;
        }
    }

    let Some(target) = players.get(&observer).and_then(|p| p.observer_target) else {
        return;
    };
    // Move to the target.
    let target_origin = eng.ent(target).map_or([0.0; 3], |v| v.origin);
    eng.set_origin(observer, target_origin);
    let mut health = eng.ent(target).map_or(0.0, |v| v.health);
    if health < 0.0 {
        health = 0.0;
        if let Some(v) = eng.ent_mut(target) {
            v.health = 0.0;
        }
    }
    // SpecHealth2: the target's health, then its slot, both bytes.
    let spec = [byte(health as i32), target as u8];
    eng.message(MsgDest::One(observer), ids.get(Msg::SpecHealth2), &spec);
    let mode = eng.ent(observer).map_or(OBS_NONE, |v| v.iuser1);
    // Store the target in pev so the physics DLL can get to it.
    if mode != OBS_ROAMING {
        if let Some(v) = eng.ent_mut(observer) {
            v.iuser2 = i32::from(target);
        }
    }
    update_client_effects(players, eng, ids, observer, mode, hooks);
}

/// The observer's buttons: jump steps the mode (chase to in-eye to roaming to map), attack and
/// attack2 move to the next and the previous player. Each press waits 0.2 s before the next.
pub(crate) fn handle_buttons(
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    observer: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    let now = eng.time();
    let Some(p) = players.get(&observer) else {
        return;
    };
    // Slow down mouse clicks.
    if p.next_observer_input > now {
        return;
    }
    let pressed = p.button_pressed;
    let mode = eng.ent(observer).map_or(OBS_NONE, |v| v.iuser1);

    // Jump changes from modes. The default is the auto director's mode, set by spec_set_ad and
    // cleared at the first InitHUD.
    if pressed & IN_JUMP != 0 {
        let auto_director = p.observer_auto_director;
        let next = match mode {
            OBS_CHASE_LOCKED | OBS_CHASE_FREE => OBS_IN_EYE,
            OBS_IN_EYE => OBS_ROAMING,
            OBS_ROAMING => OBS_MAP_FREE,
            OBS_MAP_FREE => OBS_MAP_CHASE,
            _ if auto_director => OBS_CHASE_LOCKED,
            _ => OBS_CHASE_FREE,
        };
        set_mode(players, eng, ids, observer, next, hooks);
        if let Some(p) = players.get_mut(&observer) {
            p.next_observer_input = now + 0.2;
        }
    }
    // Attack moves to the next player.
    if pressed & IN_ATTACK != 0 {
        find_next_player(players, eng, ids, observer, false, None, hooks);
        if let Some(p) = players.get_mut(&observer) {
            p.next_observer_input = now + 0.2;
        }
    }
    // Attack2 moves to the prev player.
    if pressed & IN_ATTACK2 != 0 {
        find_next_player(players, eng, ids, observer, true, None, hooks);
        if let Some(p) = players.get_mut(&observer) {
            p.next_observer_input = now + 0.2;
        }
    }
}

/// HasTimePassedSinceDeath: `gpGlobals->time > m_fDeadTime + duration`, for the player in slot
/// `ent`.
fn has_time_passed_since_death(
    players: &BTreeMap<u16, Player>,
    eng: &dyn EngineApi,
    ent: u16,
    duration: f32,
) -> bool {
    let dead_time = players.get(&ent).map_or(0.0, |p| p.dead_time);
    f64::from(eng.time()) > f64::from(dead_time) + f64::from(duration)
}

/// Keeps the observer on a target that can be watched: a new one when the target is gone,
/// respawning, hidden, or dead for 2 s, and roaming when there is none. A hidden target that
/// still dies stays the target. A roaming observer whose
/// target dies follows the next living player, then goes back to its mode (m_bWasFollowing).
pub(crate) fn check_target(
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    observer: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    let mode = eng.ent(observer).map_or(OBS_NONE, |v| v.iuser1);
    let was_following = players.get(&observer).is_some_and(|p| p.was_following);
    if mode == OBS_ROAMING && !was_following {
        return;
    }
    if was_following {
        find_next_player(players, eng, ids, observer, false, None, hooks);
        if players
            .get(&observer)
            .and_then(|p| p.observer_target)
            .is_some()
        {
            let last = players.get(&observer).map_or(0, |p| p.observer_last_mode);
            set_mode(players, eng, ids, observer, last, hooks);
        }
        return;
    }

    // Try to find a target if we have no current one.
    if players
        .get(&observer)
        .and_then(|p| p.observer_target)
        .is_none()
    {
        find_next_player(players, eng, ids, observer, false, None, hooks);
    }
    if let Some(target) = players.get(&observer).and_then(|p| p.observer_target) {
        let deadflag = eng.ent(target).map_or(0, |v| i32::from(v.deadflag));
        let effects = eng.ent(target).map_or(0, |v| v.effects);
        if !players.contains_key(&target) || deadflag == DEAD_RESPAWNABLE {
            // The target is gone or respawning: find another.
            find_next_player(players, eng, ids, observer, false, None, hooks);
        } else if effects & EF_NODRAW != 0 {
            let still_dying = deadflag == DEAD_DYING
                || (deadflag == DEAD_DEAD
                    && !has_time_passed_since_death(players, eng, target, 2.0));
            if !still_dying || players.get(&target).is_some_and(|p| p.observer_locked) {
                find_next_player(players, eng, ids, observer, false, None, hooks);
            }
        } else if deadflag == DEAD_DEAD && has_time_passed_since_death(players, eng, target, 2.0) {
            // 2 secs after death change target.
            find_next_player(players, eng, ids, observer, false, None, hooks);
            if players
                .get(&observer)
                .and_then(|p| p.observer_target)
                .is_none()
            {
                let last = eng.ent(observer).map_or(0, |v| v.iuser1);
                set_mode(players, eng, ids, observer, OBS_ROAMING, hooks);
                if let Some(p) = players.get_mut(&observer) {
                    p.observer_last_mode = last;
                    p.was_following = true;
                }
            }
        }
    } else {
        // No target found at all: roam, keeping the mode.
        let last = eng.ent(observer).map_or(0, |v| v.iuser1);
        set_mode(players, eng, ids, observer, OBS_ROAMING, hooks);
        if let Some(p) = players.get_mut(&observer) {
            p.observer_last_mode = last;
        }
    }
}

/// A StatusIcon to one client: the state byte, the icon's name, and for a shown icon its RGB. A
/// hidden icon is the state and the name only.
fn send_icon(eng: &mut dyn EngineApi, ids: &Ids, ent: u16, state: u8, name: &str, rgb: [u8; 3]) {
    let mut body = vec![state];
    body.extend_from_slice(&name.raw());
    body.push(0);
    if state != STATUSICON_HIDE {
        body.extend_from_slice(&rgb);
    }
    eng.message(MsgDest::One(ent), ids.get(Msg::StatusIcon), &body);
}

/// The HUD the observer gets from its in-eye target: the target's FOV and weapon, its C4 and
/// its defuser. Without an in-eye target the observer's FOV is the default and its icons go.
pub(crate) fn check_properties(
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    weapons: &Weapons,
    observer: u16,
) {
    let mode = eng.ent(observer).map_or(OBS_NONE, |v| v.iuser1);
    let target = players.get(&observer).and_then(|p| p.observer_target);
    if let (OBS_IN_EYE, Some(t)) = (mode, target) {
        let Some(tp) = players.get(&t) else {
            return;
        };
        let weapon = tp
            .active
            .and_then(|w| weapons.get(w))
            .map_or(0, |w| w.id as i32);
        let (fov, has_c4, has_defuser) = (tp.hud.fov, tp.has_c4, tp.has_defuser);
        let bomb_state = tp.signals.get_state();
        let mut target_bomb_state = i32::from(STATUSICON_HIDE);
        if has_c4 {
            target_bomb_state = if bomb_state & SIGNAL_BOMB != 0 {
                STATUSICON_FLASH
            } else {
                i32::from(STATUSICON_SHOW)
            };
        }

        // Use the FOV of the tracked client.
        let (cur_fov, cur_weapon) = players
            .get(&observer)
            .map_or((0, 0), |p| (p.hud.fov, p.observer_weapon));
        if cur_fov != fov || cur_weapon != weapon {
            if let Some(p) = players.get_mut(&observer) {
                p.hud.client_fov = fov;
                p.hud.fov = fov;
                p.observer_weapon = weapon;
            }
            // The FOV goes before the weapon, so the zoomed crosshair is set right.
            eng.message(MsgDest::One(observer), ids.get(Msg::SetFOV), &[byte(fov)]);
            eng.message(
                MsgDest::One(observer),
                ids.get(Msg::CurWeapon),
                &[1, byte(weapon), 0],
            );
        }

        let cur_c4 = players.get(&observer).map_or(0, |p| p.observer_c4_state);
        if cur_c4 != target_bomb_state {
            if let Some(p) = players.get_mut(&observer) {
                p.observer_c4_state = target_bomb_state;
            }
            let state = target_bomb_state as u8;
            if target_bomb_state != 0 {
                send_icon(eng, ids, observer, state, "c4", ICON_RGB);
            } else {
                send_icon(eng, ids, observer, STATUSICON_HIDE, "c4", ICON_RGB);
            }
        }

        let cur_defuser = players
            .get(&observer)
            .is_some_and(|p| p.observer_has_defuser);
        if cur_defuser != has_defuser {
            if let Some(p) = players.get_mut(&observer) {
                p.observer_has_defuser = has_defuser;
            }
            let state = if has_defuser {
                STATUSICON_SHOW
            } else {
                STATUSICON_HIDE
            };
            send_icon(eng, ids, observer, state, "defuser", ICON_RGB);
        }
        return;
    }

    // No in-eye target: the default FOV, and the weapon and icons go.
    if let Some(p) = players.get_mut(&observer) {
        p.hud.fov = DEFAULT_FOV;
    }
    let weapon = players.get(&observer).map_or(0, |p| p.observer_weapon);
    if weapon != 0 {
        if let Some(p) = players.get_mut(&observer) {
            p.observer_weapon = 0;
        }
        eng.message(MsgDest::One(observer), ids.get(Msg::CurWeapon), &[1, 0, 0]);
    }
    let c4 = players.get(&observer).map_or(0, |p| p.observer_c4_state);
    if c4 != 0 {
        if let Some(p) = players.get_mut(&observer) {
            p.observer_c4_state = 0;
        }
        send_icon(eng, ids, observer, STATUSICON_HIDE, "c4", ICON_RGB);
    }
    let defuser = players
        .get(&observer)
        .is_some_and(|p| p.observer_has_defuser);
    if defuser {
        if let Some(p) = players.get_mut(&observer) {
            p.observer_has_defuser = false;
        }
        send_icon(eng, ids, observer, STATUSICON_HIDE, "defuser", ICON_RGB);
    }
}

/// Changes the observer's mode: a mode outside the chase and map modes is in-eye, the force
/// camera settings may change it, and the target is checked again. A mode that needs a target
/// finds one, or roams with the "no target" hint. The observer moves to its target.
pub(crate) fn set_mode(
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    observer: u16,
    mode: i32,
    hooks: &gs_hooks::CombatHooks,
) {
    hooks
        .observer_set_mode
        .dispatch(&mut (), eng, observer, mode, |_, eng, observer, mode| {
            change_mode(players, eng, ids, observer, mode, hooks);
        })
}

fn change_mode(
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    observer: u16,
    mut mode: i32,
    hooks: &gs_hooks::CombatHooks,
) {
    let cur = eng.ent(observer).map_or(OBS_NONE, |v| v.iuser1);
    // Just abort if we're changing to the mode we're already in.
    if mode == cur {
        return;
    }
    let force = get_force_camera(eng, observer, hooks);
    // Is valid mode?
    if !(OBS_CHASE_LOCKED..=OBS_MAP_CHASE).contains(&mode) {
        mode = OBS_IN_EYE;
    }
    let spectator = players.get(&observer).is_some_and(|p| p.spectator);
    if !spectator {
        if force == CAMERA_MODE_SPEC_ONLY_TEAM {
            if mode == OBS_ROAMING {
                mode = OBS_MAP_FREE;
            }
        } else if force == CAMERA_MODE_SPEC_ONLY_FIRST_PERSON {
            mode = OBS_IN_EYE;
        }
    }

    if let Some(t) = players.get(&observer).and_then(|p| p.observer_target) {
        let same_team = force != CAMERA_MODE_SPEC_ANYONE;
        let target = is_valid_target(players, eng, observer, i32::from(t), same_team, hooks);
        if let Some(p) = players.get_mut(&observer) {
            p.observer_target = target;
        }
    }

    // Set spectator mode.
    if let Some(v) = eng.ent_mut(observer) {
        v.iuser1 = mode;
    }

    // If we are not roaming, we need a valid target to track.
    let has_target = |players: &BTreeMap<u16, Player>| {
        players
            .get(&observer)
            .and_then(|p| p.observer_target)
            .is_some()
    };
    if mode != OBS_ROAMING && !has_target(players) {
        find_next_player(players, eng, ids, observer, false, None, hooks);
        // If we didn't find a valid target, switch to roaming.
        if !has_target(players) {
            client_print(eng, ids, observer, HUD_PRINTCENTER, "#Spec_NoTarget");
            if let Some(v) = eng.ent_mut(observer) {
                v.iuser1 = OBS_ROAMING;
            }
        }
    }
    let cur_mode = eng.ent(observer).map_or(OBS_NONE, |v| v.iuser1);
    let target = players.get(&observer).and_then(|p| p.observer_target);

    // Set the target if not roaming, then clear the second target from the death cam.
    let iuser2 = if cur_mode == OBS_ROAMING {
        0
    } else {
        target.map_or(0, i32::from)
    };
    if let Some(v) = eng.ent_mut(observer) {
        v.iuser2 = iuser2;
        v.iuser3 = 0;
    }
    if let Some(t) = target {
        let origin = eng.ent(t).map_or([0.0; 3], |v| v.origin);
        eng.set_origin(observer, origin);
    }

    // There is no Crosshair message here.
    update_client_effects(players, eng, ids, observer, cur, hooks);

    // Print the spectator mode on the client's screen.
    let modemsg = format!("#Spec_Mode{cur_mode}");
    client_print(eng, ids, observer, HUD_PRINTCENTER, &modemsg);

    if let Some(p) = players.get_mut(&observer) {
        p.observer_last_mode = mode;
        p.was_following = false;
    }
}

/// One observer frame: the buttons, the target, then the HUD of the target.
pub(crate) fn think(
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    weapons: &Weapons,
    observer: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    hooks
        .observer_think
        .dispatch(&mut (), eng, observer, |_, eng, observer| {
            observer_frame(players, eng, ids, weapons, observer, hooks);
        })
}

fn observer_frame(
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    weapons: &Weapons,
    observer: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    handle_buttons(players, eng, ids, observer, hooks);
    check_target(players, eng, ids, observer, hooks);
    check_properties(players, eng, ids, weapons, observer);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::entity::GameState;
    use crate::multiplay::Rules;
    use crate::player::{death, Team};

    /// Players 1 and 2 are Terrorists, 3 and 4 Counter-Terrorists, all alive, each at its slot's
    /// x coordinate. Nothing is observing yet.
    fn world() -> (Double, BTreeMap<u16, Player>, Ids) {
        let mut eng = Double::new(8);
        eng.set_time(10.0);
        let mut players = BTreeMap::new();
        for ent in 1..=4u16 {
            let team = if ent <= 2 {
                Team::Terrorist
            } else {
                Team::CounterTerrorist
            };
            players.insert(
                ent,
                Player {
                    team: Some(team),
                    ..Player::default()
                },
            );
            if let Some(v) = eng.ent_mut(ent) {
                v.origin = [f32::from(ent) * 100.0, 0.0, 0.0];
                v.health = 100.0;
            }
        }
        (eng, players, Ids::default())
    }

    /// Puts `observer` in observer `mode` with its observer flag and mode switching on.
    fn observe(eng: &mut Double, players: &mut BTreeMap<u16, Player>, observer: u16, mode: i32) {
        if let Some(v) = eng.ent_mut(observer) {
            v.iuser1 = mode;
        }
        if let Some(p) = players.get_mut(&observer) {
            p.observer_locked = true;
            p.can_switch_observer_modes = true;
        }
    }

    /// A killed player becomes an observer in its last mode, watching a living player
    /// (StartObserver, and Observer_SetMode(m_iObserverLastMode)).
    #[test]
    fn a_killed_player_observes_in_its_last_mode_on_a_living_target() {
        let (mut eng, mut players, _) = world();
        let ids = crate::player::usermsg::link(&mut eng);
        let mut game = GameState::default();
        players.get_mut(&1).unwrap().observer_last_mode = OBS_CHASE_FREE;
        death::start_observer(
            &mut game,
            &mut players,
            &Rules::default(),
            &mut eng,
            &ids,
            1,
            death::ObserverStart {
                origin: [0.0; 3],
                angles: [0.0; 3],
            },
            false,
            &Default::default(),
        );
        assert_eq!(eng.ent(1).unwrap().iuser1, OBS_CHASE_FREE);
        assert!(players[&1].observer_locked);
        let target = players[&1].observer_target.expect("a living target");
        assert_ne!(target, 1);
        assert_eq!(eng.ent(target).unwrap().deadflag, 0);
        assert_eq!(eng.ent(1).unwrap().iuser2, i32::from(target));
        // the game fixes send no Crosshair from Observer_SetMode.
        let crosshair = ids.get(Msg::Crosshair);
        assert!(eng.sent.iter().all(|(_, k, _)| *k != crosshair));
    }

    /// follownext 0 cycles the players in slot order and wraps; follownext 1 goes backward and
    /// wraps (Observer_FindNextPlayer(arg != 0)). Each search waits the 0.25 s, so the test steps
    /// one second.
    #[test]
    fn follownext_cycles_and_wraps_in_both_directions() {
        let (mut eng, mut players, ids) = world();
        observe(&mut eng, &mut players, 1, OBS_CHASE_FREE);
        let mut seen = Vec::new();
        for _ in 0..4 {
            find_next_player(
                &mut players,
                &mut eng,
                &ids,
                1,
                false,
                None,
                &Default::default(),
            );
            seen.push(players[&1].observer_target.unwrap());
            let now = eng.time() + 1.0;
            eng.set_time(now);
        }
        assert_eq!(seen, vec![2, 3, 4, 2]);

        let (mut eng, mut players, ids) = world();
        observe(&mut eng, &mut players, 1, OBS_CHASE_FREE);
        let mut seen = Vec::new();
        for _ in 0..4 {
            find_next_player(
                &mut players,
                &mut eng,
                &ids,
                1,
                true,
                None,
                &Default::default(),
            );
            seen.push(players[&1].observer_target.unwrap());
            let now = eng.time() + 1.0;
            eng.set_time(now);
        }
        assert_eq!(seen, vec![4, 3, 2, 4]);
    }

    /// With mp_forcecamera 1 a team observer only follows its own team, so follownext skips the
    /// other team (GetForceCamera, and bForceSameTeam).
    #[test]
    fn mp_forcecamera_one_makes_follownext_skip_the_other_team() {
        let (mut eng, mut players, ids) = world();
        eng.cvar_register("mp_forcecamera", "1", 0);
        observe(&mut eng, &mut players, 1, OBS_CHASE_FREE);
        for _ in 0..3 {
            find_next_player(
                &mut players,
                &mut eng,
                &ids,
                1,
                false,
                None,
                &Default::default(),
            );
            // Player 2 is the only Terrorist besides the observer, so it is the only target.
            assert_eq!(players[&1].observer_target, Some(2));
            let now = eng.time() + 1.0;
            eng.set_time(now);
        }
    }

    /// When the observed player has been dead for 2 s the observer moves on, and not before
    /// (Observer_CheckTarget, and HasTimePassedSinceDeath(2.0f)).
    #[test]
    fn observer_moves_on_when_its_target_has_been_dead_for_two_seconds() {
        let (mut eng, mut players, ids) = world();
        observe(&mut eng, &mut players, 1, OBS_CHASE_FREE);
        find_next_player(
            &mut players,
            &mut eng,
            &ids,
            1,
            false,
            None,
            &Default::default(),
        );
        assert_eq!(players[&1].observer_target, Some(2));

        // Player 2 dies at time 10.
        eng.ent_mut(2).unwrap().deadflag = DEAD_DEAD as u8;
        players.get_mut(&2).unwrap().dead_time = 10.0;

        eng.set_time(11.0);
        check_target(&mut players, &mut eng, &ids, 1, &Default::default());
        assert_eq!(players[&1].observer_target, Some(2));

        eng.set_time(12.5);
        check_target(&mut players, &mut eng, &ids, 1, &Default::default());
        assert_eq!(players[&1].observer_target, Some(3));
    }

    /// The jump cycle from OBS_MAP_CHASE, the one mode its default case takes (the switch is on
    /// IN_JUMP). Without spec_set_ad the observer lands in OBS_CHASE_FREE; with spec_set_ad 1 it
    /// lands in OBS_CHASE_LOCKED.
    #[test]
    fn the_auto_director_makes_the_jump_default_chase_locked() {
        for (auto_director, want) in [(false, OBS_CHASE_FREE), (true, OBS_CHASE_LOCKED)] {
            let (mut eng, mut players, ids) = world();
            observe(&mut eng, &mut players, 1, OBS_MAP_CHASE);
            if let Some(p) = players.get_mut(&1) {
                p.observer_auto_director = auto_director;
                p.button_pressed = IN_JUMP;
            }
            handle_buttons(&mut players, &mut eng, &ids, 1, &Default::default());
            assert_eq!(eng.ent(1).unwrap().iuser1, want);
        }
    }

    /// SetProgressBarTime (the BarTime message to the player and to each in-eye observer of it, and
    /// the bar's start and end): the planter's bar runs from 10 s to 15 s, and observer 3 in-eye on
    /// player 1 gets the same BarTime message.
    #[test]
    fn a_bar_time_reaches_the_in_eye_observers_of_the_player() {
        let (mut eng, mut players, ids) = world();
        observe(&mut eng, &mut players, 3, OBS_IN_EYE);
        if let Some(v) = eng.ent_mut(3) {
            v.iuser2 = 1;
        }
        crate::weapons::c4::set_progress_bar_time(&mut eng, &mut players, &ids, 1, 5);
        let bar = ids.get(Msg::BarTime);
        let to: Vec<u16> = eng
            .sent
            .iter()
            .filter(|(_, id, body)| *id == bar && body == &[5, 0])
            .filter_map(|(dest, _, _)| match dest {
                MsgDest::One(e) => Some(*e),
                _ => None,
            })
            .collect();
        assert_eq!(to, vec![1, 3]);
        assert_eq!(players[&1].progress_start, 10.0);
        assert_eq!(players[&1].progress_end, 15.0);
    }

    /// The percent of a bar takes the length as it was given, not the difference of the stored
    /// times: 1.4499998 s of 5 are 28.999996 percent.
    #[test]
    fn the_percent_of_a_bar_is_of_its_given_length() {
        let (mut eng, mut players, ids) = world();
        eng.set_time(12.5);
        set_progress_bar_time2(&mut players, &mut eng, &ids, 1, 5, 1.449_999_8);
        let (_, _, body) = eng.sent.last().expect("a message");
        assert_eq!(body, &[5, 0, 28, 0]);
        set_progress_bar_time2(&mut players, &mut eng, &ids, 1, 0, 1.0);
        let (_, _, body) = eng.sent.last().expect("a message");
        assert_eq!(body, &[0, 0, 0, 0x80]);
    }
}
