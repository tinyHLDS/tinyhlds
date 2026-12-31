//! The hooks of `hl.stats`. Only a plugin that asks for statistics adds them, so without
//! one the shot and damage paths run nothing of this.

use gs_proto::text::Text as _;
use std::os::raw::c_int;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::Arc;

use gs_hooks::surface::{CvarRef, EngineApi};
use gs_hooks::{Status, PRIORITY_DEFAULT, PRIORITY_LOW};
use gs_mod::Registrar;
use luajit_sys::*;

use crate::cmds::int_of;
use crate::rights::trusted_id;
use crate::stats::{self, shared_lock, Frame, Grenade, Key, Kind, Shared, Tracker, Who};
use crate::stats_lua;
use crate::vm::Runtime;

const FL_FAKECLIENT: u32 = 1 << 13;
/// Counts wait this long before they go to the saved records.
const GATHER: f64 = 0.5;
const MAX_FRAMES: usize = 8;
/// Changed records one plugin puts back into its ranking in one frame.
const RANKED_PER_FRAME: usize = 64;

/// The player in slot `ent`, or None.
pub(crate) fn who(eng: &mut dyn EngineApi, ent: u16) -> Option<Who> {
    if ent == 0 || ent > eng.max_clients() || usize::from(ent) >= stats::PLAYERS {
        return None;
    }
    let userid = eng.player_userid(ent);
    if userid <= 0 {
        return None;
    }
    Some(Who {
        slot: ent,
        userid,
        bot: eng.ent(ent).is_some_and(|v| v.flags & FL_FAKECLIENT != 0),
        team: int_of(eng, ent, "player_team").map_or(0, |t| t as u8),
    })
}

/// The weapon number of what `player` holds, or 0.
fn held(eng: &dyn EngineApi, player: u16) -> u8 {
    int_of(eng, player, "active_item")
        .and_then(|item| int_of(eng, u16::try_from(item).ok()?, "weapon_id"))
        .map_or(0, |id| id.clamp(0, stats::FIRST_CUSTOM as i32 - 1) as u8)
}

/// The name a player's saved record has, and the name it shows. None while the id of the
/// account is still on its way, unless this is the `last` chance to save.
fn record_key(
    eng: &mut dyn EngineApi,
    player: u16,
    by: Key,
    last: bool,
) -> Option<(Vec<u8>, String)> {
    let name = eng.info_key_value(player, "name");
    let auth = eng.player_auth_id(player);
    let bot = auth == "BOT"
        || eng
            .ent(player)
            .is_some_and(|v| v.flags & FL_FAKECLIENT != 0);
    let own = if bot {
        Some(format!("b:{name}"))
    } else {
        match by {
            Key::Name => None,
            Key::SteamId if trusted_id(&auth) => Some(format!("s:{auth}")),
            Key::SteamId if auth == "STEAM_ID_PENDING" && !last => return None,
            Key::SteamId => None,
            Key::Ip => eng.player_address(player).map(|a| format!("i:{}", a.ip())),
        }
    };
    let key = own.unwrap_or_else(|| format!("n:{name}"));
    let mut key = key.raw().into_owned();
    key.truncate(crate::store::MAX_KEY);
    Some((key, name))
}

/// The record name of a player who has nothing pending.
pub(crate) fn key_of(eng: &mut dyn EngineApi, player: u16, by: Key) -> Option<Vec<u8>> {
    who(eng, player)?;
    record_key(eng, player, by, true).map(|k| k.0)
}

/// Adds what is pending of `slot` to its saved record. The engine is asked for the name
/// and the id with the tracker unlocked: a handler of a script may answer, and it may
/// call `hl.stats`.
fn save_slot(tracker: &Shared, eng: &mut dyn EngineApi, slot: u16, userid: i32, last: bool) {
    if eng.player_userid(slot) != userid {
        return;
    }
    // A save from inside such a handler leaves this slot to the one that asks. The last
    // save of a player asks again, as nothing comes after it.
    let bit = 1u64 << slot;
    let (known, by) = {
        let mut t = shared_lock(tracker);
        if t.ranks.is_none() || (!last && t.asking & bit != 0) {
            return;
        }
        let known = match t.player(slot, userid) {
            Some(p) if !p.pending.empty() => p.key.clone(),
            _ => return,
        };
        t.asking |= bit;
        (known, t.options.key)
    };
    let found = match known {
        Some(key) => Some((key, eng.info_key_value(slot, "name"))),
        None => record_key(eng, slot, by, last),
    };
    let mut t = shared_lock(tracker);
    t.asking &= !bit;
    if let Some((key, name)) = found {
        if t.player(slot, userid).is_some() {
            t.save(slot, key, &name);
        }
    }
}

/// Writes every player's counts to the saved records.
pub(crate) fn save(tracker: &Shared, eng: &mut dyn EngineApi, last: bool) {
    let slots: Vec<(u16, i32)> = {
        let mut t = shared_lock(tracker);
        t.dirty_since = None;
        t.slots().collect()
    };
    for (slot, userid) in slots {
        save_slot(tracker, eng, slot, userid, last);
    }
}

pub(crate) fn free_for_all(eng: &dyn EngineApi) -> bool {
    eng.cvar_get_float(CvarRef::Name("mp_freeforall")) != 0.0
}

/// A death of `victim`, with the event and the numbers. The bomb's deaths are reported
/// but not counted.
fn died(
    t: &mut Tracker,
    eng: &mut dyn EngineApi,
    (attacker, victim): (Who, Who),
    (weapon, held): (u8, u8),
    part: u8,
) {
    let team = Tracker::team_attack(attacker, victim, free_for_all(eng));
    let args = [
        attacker.slot.into(),
        victim.slot.into(),
        weapon.into(),
        part.into(),
        team.into(),
    ];
    t.emit(Kind::Death, &args);
    if weapon != stats::C4 {
        t.death(attacker, victim, (weapon, held), part == stats::HEAD, team);
    }
}

/// The after side of a damage call: what the victim lost, and by whom.
fn damaged(t: &mut Tracker, eng: &mut dyn EngineApi, frame: Frame, inflictor: u16, attacker: u16) {
    let Some(victim) = who(eng, frame.victim) else {
        return;
    };
    // The health left is read after the game's work; a death leaves nothing, whatever a
    // plugin did with the player since.
    let left = match eng.ent(victim.slot) {
        Some(v) if !frame.died => v.health.max(0.0),
        _ => 0.0,
    };
    let lost = (frame.health.max(0.0).ceil() - left.ceil()).max(0.0) as u32;
    if lost == 0 && !frame.died {
        return;
    }
    let traced = std::mem::take(&mut t.traced[usize::from(victim.slot)]);
    let grenade = t.grenades.iter().find(|g| g.ent == inflictor);
    let grenade = grenade.map(|g| (g.slot, g.userid));
    let other = inflictor != attacker && inflictor > eng.max_clients();
    let (by, weapon, part) = if let Some((slot, userid)) = grenade {
        // A thrower who left is nobody, even when another player has the slot now.
        let by = who(eng, slot).filter(|w| w.userid == userid);
        (by.unwrap_or(victim), stats::GRENADE, 0)
    } else if t.bomb {
        (victim, stats::C4, 0)
    } else {
        match who(eng, attacker) {
            // Something of a plugin or the map: the attacker's, but no weapon's.
            Some(by) if other => (by, 0, 0),
            Some(by) => {
                let part = if traced.0 == attacker { traced.1 } else { 0 };
                (by, held(eng, attacker), part)
            }
            None => (victim, 0, 0),
        }
    };
    if lost > 0 {
        let team = Tracker::team_attack(by, victim, free_for_all(eng));
        let args = [
            by.slot.into(),
            victim.slot.into(),
            lost.min(i32::MAX as u32) as i32,
            weapon.into(),
            part.into(),
            team.into(),
        ];
        t.emit(Kind::Damage, &args);
        if weapon != stats::C4 {
            t.hit(by, victim, weapon, lost, part);
        }
    }
    if frame.died {
        died(t, eng, (by, victim), (weapon, frame.victim_weapon), part);
    }
}

/// One plugin's hooks. All plugins share the tracker: the first that runs counts, and
/// each then tells its own script.
struct Bound {
    rt: Arc<Runtime>,
    tracker: Shared,
    alive: Arc<()>,
    seen: Arc<AtomicU64>,
}

impl Bound {
    fn leads(&self) -> bool {
        shared_lock(&self.tracker).leads(&self.alive)
    }

    /// `count` runs with the tracker locked: it must not ask the engine for anything that
    /// a script can answer.
    fn hook(&self, eng: &mut dyn EngineApi, count: impl FnOnce(&mut Tracker, &mut dyn EngineApi)) {
        {
            let mut t = shared_lock(&self.tracker);
            if t.leads(&self.alive) {
                count(&mut t, eng);
                if t.dirty_since.is_none() && t.ranks.is_some() {
                    t.dirty_since = Some(eng.real_time());
                }
            }
        }
        self.deliver(eng);
    }

    fn deliver(&self, eng: &mut dyn EngineApi) {
        let Some(handler) = self.rt.host().stats.as_ref().and_then(|s| s.handler) else {
            return;
        };
        loop {
            // The lock is let go before the script runs: it may damage and kill.
            let next = shared_lock(&self.tracker).next_event(self.seen.load(SeqCst));
            let Some((number, event)) = next else {
                return;
            };
            self.seen.store(number, SeqCst);
            let l = self.rt.l;
            // SAFETY: the state is open and the original is of this state.
            unsafe {
                let base = lua_gettop(l);
                lua_checkstack(l, 12);
                lua_rawgeti(l, LUA_REGISTRYINDEX, handler);
                let name = event.kind.name();
                lua_pushlstring(l, name.as_ptr().cast(), name.len());
                for n in &event.args[..event.len] {
                    lua_pushnumber(l, (*n).into());
                }
                if let Err(f) = self.rt.exec_plain(eng, 1 + event.len as c_int, 0) {
                    self.rt.fault("a statistics listener", f);
                }
                lua_settop(l, base);
            }
        }
    }
}

/// Adds the hooks of a plugin that called `hl.stats()`.
pub(crate) fn bind<G: 'static>(reg: &mut Registrar<'_, G>, rt: &Arc<Runtime>) {
    let Some(seen) = rt.host().stats.as_ref().map(|s| Arc::clone(&s.seen)) else {
        return;
    };
    let tracker = crate::players::lock(&rt.common()).stats.clone();
    let alive = Arc::new(());
    let from = shared_lock(&tracker).subscribe(&alive, rt.host().pause.clone());
    seen.store(from, SeqCst);
    let b = Arc::new(Bound {
        rt: Arc::clone(rt),
        tracker,
        alive,
        seen,
    });

    macro_rules! on {
        ($hook:ident, |$t:ident, $eng:ident, $a:ident| $body:block, $back:expr) => {{
            let b = Arc::clone(&b);
            reg.$hook(PRIORITY_DEFAULT, move |eng, $a| {
                b.hook(eng, |$t, $eng| $body);
                $back
            });
        }};
    }
    // The same for a handler after the call, which also sees its result.
    macro_rules! after {
        ($hook:ident, |$t:ident, $eng:ident, $a:ident, $r:ident| $body:block) => {{
            let b = Arc::clone(&b);
            reg.$hook(PRIORITY_DEFAULT, move |eng, $a, $r| {
                b.hook(eng, |$t, $eng| $body);
                Status::Ignored
            });
        }};
    }

    on!(
        pre_take_damage,
        |t, eng, a| {
            let victim = a.victim;
            if victim > 0 && victim <= eng.max_clients() && t.frames.len() < MAX_FRAMES {
                if let Some(v) = eng.ent(victim) {
                    t.frames.push(Frame {
                        victim,
                        health: if v.deadflag == 0 { v.health } else { 0.0 },
                        died: false,
                        victim_weapon: 0,
                    });
                }
            }
        },
        Status::Ignored
    );
    after!(post_take_damage, |t, eng, a, _r| {
        if let Some(i) = t.frames.iter().rposition(|f| f.victim == a.victim) {
            let frame = t.frames.remove(i);
            damaged(t, eng, frame, a.inflictor, a.attacker);
        }
    });
    after!(post_trace_attack, |t, _eng, a, _r| {
        if let Some(slot) = t.traced.get_mut(usize::from(a.victim)) {
            *slot = (
                a.attacker,
                a.hitgroup.clamp(0, stats::PARTS as i32 - 1) as u8,
            );
        }
    });
    after!(post_killed, |t, eng, a, _r| {
        let dead = eng
            .ent(a.victim)
            .is_some_and(|v| v.deadflag != 0 || v.health <= 0.0);
        let Some(victim) = who(eng, a.victim).filter(|_| dead) else {
            return;
        };
        let weapon = held(eng, a.victim);
        match t.frames.iter_mut().rev().find(|f| f.victim == a.victim) {
            // The damage call counts it, after the hit.
            Some(frame) => {
                frame.died = true;
                frame.victim_weapon = weapon;
            }
            None => {
                let already = t.player(victim.slot, victim.userid).is_some_and(|p| p.dead);
                if !already {
                    let by = who(eng, a.attacker).unwrap_or(victim);
                    let with = if by.slot == victim.slot {
                        0
                    } else {
                        held(eng, by.slot)
                    };
                    died(t, eng, (by, victim), (with, weapon), 0);
                }
            }
        }
    });
    after!(post_fire_bullets3, |t, eng, a, _r| {
        if let Some(w) = who(eng, a.entity) {
            t.shot(w, held(eng, a.entity));
        }
    });
    after!(post_fire_buckshots, |t, eng, a, _r| {
        if let Some(w) = who(eng, a.entity) {
            t.shot(w, held(eng, a.entity));
        }
    });
    macro_rules! swing {
        ($hook:ident) => {
            after!($hook, |t, eng, a, _r| {
                if int_of(eng, a.item, "weapon_id") != Some(stats::KNIFE.into()) {
                    return;
                }
                let item = Some(i32::from(a.item));
                let by = (1..=eng.max_clients()).find(|&p| int_of(eng, p, "active_item") == item);
                if let Some(w) = by.and_then(|p| who(eng, p)) {
                    t.shot(w, stats::KNIFE);
                }
            })
        };
    }
    swing!(post_weapon_primary_attack);
    swing!(post_weapon_secondary_attack);
    macro_rules! throw {
        ($hook:ident, $weapon:expr) => {
            after!($hook, |t, eng, a, made| {
                let (Some(ent), Some(w)) = (*made, who(eng, a.owner)) else {
                    return;
                };
                if $weapon == stats::GRENADE {
                    t.thrown(Grenade {
                        ent,
                        slot: w.slot,
                        userid: w.userid,
                    });
                } else {
                    t.grenades.retain(|g| g.ent != ent);
                }
                t.emit(Kind::Grenade, &[w.slot.into(), ent.into(), $weapon.into()]);
            })
        };
    }
    throw!(post_throw_he_grenade, stats::GRENADE);
    throw!(post_throw_flashbang, 25u8);
    throw!(post_throw_smoke_grenade, 9u8);
    after!(post_explode_he_grenade, |t, _eng, a, _r| {
        t.grenades.retain(|g| g.ent != a.grenade);
    });
    after!(post_plant_bomb, |t, eng, a, made| {
        if let (Some(_), Some(w)) = (*made, who(eng, a.owner)) {
            (t.planter, t.defuser) = (Some((w.slot, w.userid)), None);
            t.emit(Kind::Planted, &[w.slot.into()]);
            t.objective(w, stats::PLANTS);
        }
    });
    on!(
        pre_explode_bomb,
        |t, _eng, _a| {
            t.bomb = true;
        },
        Status::Ignored
    );
    after!(post_explode_bomb, |t, eng, _a, _r| {
        t.bomb = false;
        let mut there = |p: Option<(u16, i32)>| {
            p.and_then(|(slot, userid)| who(eng, slot).filter(|w| w.userid == userid))
        };
        let (planter, defuser) = (there(t.planter), there(t.defuser));
        let slot = |w: Option<Who>| w.map_or(0, |w| i32::from(w.slot));
        t.emit(Kind::Exploded, &[slot(planter), slot(defuser)]);
        if let Some(w) = planter {
            t.objective(w, stats::EXPLOSIONS);
        }
    });
    after!(post_defuse_bomb_start, |t, eng, a, _r| {
        if let Some(w) = who(eng, a.player) {
            t.defuser = Some((w.slot, w.userid));
            t.emit(Kind::Defusing, &[w.slot.into()]);
            t.objective(w, stats::DEFUSE_ATTEMPTS);
        }
    });
    after!(post_defuse_bomb_end, |t, eng, a, _r| {
        if let Some(w) = who(eng, a.player).filter(|_| a.defused) {
            t.emit(Kind::Defused, &[w.slot.into()]);
            t.objective(w, stats::DEFUSES);
        }
    });
    let c = Arc::clone(&b);
    reg.pre_restart_round(PRIORITY_DEFAULT, move |eng, _a| {
        if c.leads() {
            save(&c.tracker, eng, false);
        }
        c.hook(eng, |t, _| t.new_round());
        Status::Ignored
    });
    after!(post_player_spawn, |t, _eng, a, _r| {
        t.new_life(a.player);
    });

    // The ranking of the saved records is built here, while the plugin loads.
    stats_lua::rank_between_calls(&b.rt, reg.eng(), &b.tracker, usize::MAX);

    let c = Arc::clone(&b);
    // After the scripts, which may still read the leaving player's numbers.
    reg.pre_client_disconnect(PRIORITY_LOW, move |_, eng, a| {
        let slot = a.ent;
        if c.leads() {
            let userid = eng.player_userid(slot);
            save_slot(&c.tracker, eng, slot, userid, true);
        }
        c.hook(eng, |t, _| t.forget(slot));
        Status::Ignored
    });
    let c = Arc::clone(&b);
    reg.post_client_put_in_server(PRIORITY_DEFAULT, move |_, eng, a, _| {
        let slot = a.ent;
        c.hook(eng, |t, _| t.forget(slot));
        Status::Ignored
    });
    let c = Arc::clone(&b);
    reg.post_start_frame(PRIORITY_DEFAULT, move |_, eng, _, _| {
        let due = c.leads()
            && shared_lock(&c.tracker)
                .dirty_since
                .is_some_and(|since| eng.real_time() - since >= GATHER);
        if due {
            save(&c.tracker, eng, false);
        }
        c.hook(eng, |t, _| t.frames.clear());
        stats_lua::rank_between_calls(&c.rt, eng, &c.tracker, RANKED_PER_FRAME);
        Status::Ignored
    });
    let c = Arc::clone(&b);
    reg.pre_server_deactivate(PRIORITY_DEFAULT, move |_, eng, _| {
        if c.leads() {
            save(&c.tracker, eng, true);
        }
        c.hook(eng, |t, _| {
            t.prune();
            t.new_map();
        });
        Status::Ignored
    });
}
