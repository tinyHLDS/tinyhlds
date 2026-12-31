//! What `stats.lua` sees: one function, `core.stats(op, ...)`.

use gs_proto::text::Text as _;
use std::ffi::{c_void, CStr};
use std::os::raw::c_int;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

use gs_hooks::surface::EngineApi;
use luajit_sys::*;

use crate::api::{arg_bytes, engine, guarded};
use crate::cmds::arg_player;
use crate::hub::lock;
use crate::saving::push_bytes;
use crate::stats::{self, shared_lock, Board, Counts, Custom, Key, Kind, Pair, Row, Shared, Who};
use crate::stats_hooks::{free_for_all, save, who};
use crate::vm::{Fault, HostState, Runtime};

const MAX_NAME: usize = 64;
const MAX_TOP: usize = 1000;
const NAMES: [&CStr; stats::BODY] = [
    c"kills",
    c"deaths",
    c"headshots",
    c"team_kills",
    c"shots",
    c"hits",
    c"damage",
    c"plants",
    c"explosions",
    c"defuse_attempts",
    c"defuses",
];
const PARTS: [&CStr; stats::PARTS] = [
    c"generic",
    c"head",
    c"chest",
    c"stomach",
    c"left_arm",
    c"right_arm",
    c"left_leg",
    c"right_leg",
];

/// What a plugin that asked for statistics keeps.
#[derive(Default)]
pub(crate) struct Use {
    /// The last event its script was told.
    pub(crate) seen: Arc<AtomicU64>,
    /// The function of `stats.lua` that calls the listeners.
    pub(crate) handler: Option<c_int>,
    /// The owner's score of a record.
    formula: Option<c_int>,
    board: Arc<Mutex<Board>>,
}

unsafe fn number(l: *mut lua_State, idx: c_int) -> Option<f64> {
    crate::act::number(l, idx).filter(|n| n.is_finite())
}

unsafe fn whole(
    l: *mut lua_State,
    idx: c_int,
    range: std::ops::Range<usize>,
) -> Result<usize, String> {
    number(l, idx)
        .map(|n| n as usize)
        .filter(|n| range.contains(n))
        .ok_or_else(|| {
            format!(
                "hl.stats: a number from {} to {} is expected",
                range.start,
                range.end - 1
            )
        })
}

unsafe fn push_counts(l: *mut lua_State, counts: &Counts) {
    lua_checkstack(l, 6);
    lua_createtable(l, 0, 12);
    for (name, n) in NAMES.iter().zip(counts.0) {
        lua_pushnumber(l, n.into());
        lua_setfield(l, -2, name.as_ptr());
    }
    lua_createtable(l, 0, stats::PARTS as c_int);
    for (name, n) in PARTS.iter().zip(&counts.0[stats::BODY..]) {
        lua_pushnumber(l, (*n).into());
        lua_setfield(l, -2, name.as_ptr());
    }
    lua_setfield(l, -2, c"body".as_ptr());
}

/// The number the owner's formula gave, on top of the stack, which it takes off.
unsafe fn score(l: *mut lua_State) -> Result<f64, String> {
    let score = number(l, -1);
    lua_pop(l, 1);
    score.ok_or_else(|| "hl.stats: the formula gives no number".to_string())
}

/// Puts up to `limit` changed records back into the ranking. A record that the formula
/// fails on stays changed, so the next call that reads the ranking says why.
fn rank_changed(
    board: &Mutex<Board>,
    tracker: &Shared,
    limit: usize,
    mut scored: impl FnMut(&Counts) -> Result<f64, String>,
) -> Result<(), String> {
    let keys = lock(board).take(limit);
    let mut done = Vec::with_capacity(keys.len());
    let mut failed = Ok(());
    for key in keys {
        if failed.is_err() {
            lock(board).mark(key);
            continue;
        }
        let value = shared_lock(tracker).record(&key);
        let Some((counts, name)) = value.as_deref().and_then(stats::decode) else {
            done.push((key, None));
            continue;
        };
        // No lock is held here: the formula is the owner's code.
        match scored(&counts) {
            Ok(score) => {
                let name = name.to_vec();
                let row = Row {
                    key: key.clone(),
                    score,
                    counts,
                    name,
                };
                done.push((key, Some(row)));
            }
            Err(why) => {
                lock(board).mark(key);
                failed = Err(why);
            }
        }
    }
    lock(board).put(done);
    failed
}

/// The plugin's ranking with every change in it, for a call of its script.
unsafe fn ranking(
    host: &mut HostState,
    l: *mut lua_State,
    tracker: &Shared,
) -> Result<Arc<Mutex<Board>>, String> {
    let used = host.stats.as_ref().ok_or("hl.stats: not asked for")?;
    let (board, formula) = (Arc::clone(&used.board), used.formula);
    rank_changed(&board, tracker, usize::MAX, |counts| {
        let Some(formula) = formula else {
            return Ok(counts.score());
        };
        lua_checkstack(l, 8);
        lua_rawgeti(l, LUA_REGISTRYINDEX, formula);
        push_counts(l, counts);
        if lua_pcall(l, 1, 1, 0) != 0 {
            let why = arg_bytes(l, -1).map(gs_proto::text::decode);
            let why = why.unwrap_or_default().into_owned();
            lua_pop(l, 1);
            return Err(format!("hl.stats: the formula failed: {why}"));
        }
        score(l)
    })?;
    Ok(board)
}

/// The same outside a call of the script, after the plugin has loaded and in its frames.
/// Each call of the formula has a deadline of its own.
pub(crate) fn rank_between_calls(
    rt: &Runtime,
    eng: &mut dyn EngineApi,
    tracker: &Shared,
    limit: usize,
) {
    let Some(used) = rt.host().stats.as_ref() else {
        return;
    };
    let (board, formula) = (Arc::clone(&used.board), used.formula);
    let mut fault = None;
    // A failure is told by the call that reads the ranking; a deadline pauses the plugin.
    let _ = rank_changed(&board, tracker, limit, |counts| {
        let Some(formula) = formula else {
            return Ok(counts.score());
        };
        // SAFETY: the state is open and the original is of this state.
        unsafe {
            let l = rt.l;
            lua_checkstack(l, 8);
            lua_rawgeti(l, LUA_REGISTRYINDEX, formula);
            push_counts(l, counts);
            match rt.exec_plain(eng, 1, 1) {
                Ok(()) => score(l),
                Err(f) => {
                    fault = Some(f);
                    Err(String::new())
                }
            }
        }
    });
    if let Some(f @ Fault::Deadline) = fault {
        rt.fault("the ranking formula", f);
    }
}

/// `{ place, name, id, score, stats }`
unsafe fn push_ranked(l: *mut lua_State, place: usize, r: &Row) {
    lua_checkstack(l, 8);
    lua_createtable(l, 0, 5);
    lua_pushnumber(l, place as f64);
    lua_setfield(l, -2, c"place".as_ptr());
    push_bytes(l, &r.name);
    lua_setfield(l, -2, c"name".as_ptr());
    push_bytes(l, r.key.get(2..).unwrap_or_default());
    lua_setfield(l, -2, c"id".as_ptr());
    lua_pushnumber(l, r.score);
    lua_setfield(l, -2, c"score".as_ptr());
    push_counts(l, &r.counts);
    lua_setfield(l, -2, c"stats".as_ptr());
}

/// The plugin's first `hl.stats()`: what it says about the records, and their file.
unsafe fn start(host: &mut HostState, l: *mut lua_State, tracker: &Shared) -> Result<(), String> {
    let first = host.stats.is_none();
    if first {
        if !host.loading {
            return Err("hl.stats: call it while the plugin loads".to_string());
        }
        host.stats = Some(Box::default());
    }
    let mut t = shared_lock(tracker);
    if lua_type(l, 2) > LUA_TNIL {
        t.options.key = match arg_bytes(l, 2)? {
            b"steamid" => Key::SteamId,
            b"name" => Key::Name,
            b"ip" => Key::Ip,
            _ => return Err("hl.stats: key is steamid, name or ip".to_string()),
        };
    }
    if lua_type(l, 3) > LUA_TNIL {
        t.options.bots = lua_toboolean(l, 3) != 0;
    }
    if lua_type(l, 4) > LUA_TNIL {
        t.options.max_entries = whole(l, 4, 1..stats::MAX_ENTRIES + 1)?;
    }
    if lua_type(l, 5) > LUA_TNIL {
        t.options.keep_days = whole(l, 5, 0..100_000)? as u32;
    }
    let formula = lua_type(l, 6) == LUA_TFUNCTION;
    if formula {
        if !host.loading {
            return Err("hl.stats: give the formula while the plugin loads".to_string());
        }
        lua_pushvalue(l, 6);
        let used = host.stats.as_mut().ok_or("hl.stats: not asked for")?;
        if let Some(old) = used.formula.replace(luaL_ref(l, LUA_REGISTRYINDEX)) {
            luaL_unref(l, LUA_REGISTRYINDEX, old);
        }
    }
    if let (None, Some(data)) = (&t.ranks, &host.data) {
        let folder = data.addon.root().join("data").join(".stats");
        let stores = Arc::clone(&data.addon.hub.ranks);
        let store = stores
            .open(&folder, "ranks", &data.addon.host_log())
            .map_err(|e| format!("hl.stats: {e}"))?;
        t.ranks = Some((store, stores));
        t.prune();
    }
    if first || formula {
        let used = host.stats.as_ref().ok_or("hl.stats: not asked for")?;
        t.watch(&used.board);
    }
    Ok(())
}

unsafe extern "C-unwind" fn call(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let op = arg_bytes(l, 1)?.to_vec();
        let tracker = crate::players::lock(&host.common).stats.clone();
        if op == b"use" {
            start(host, l, &tracker)?;
            return Ok(0);
        }
        if host.stats.is_none() {
            return Err("hl.stats: call hl.stats() first".to_string());
        }
        match op.as_slice() {
            b"handler" => {
                lua_pushvalue(l, 2);
                let used = host.stats.as_mut().ok_or("hl.stats: not asked for")?;
                used.handler = Some(luaL_ref(l, LUA_REGISTRYINDEX));
                Ok(0)
            }
            b"get" => {
                let player = arg_player(l, 2)?;
                let scope = arg_bytes(l, 3)?.to_vec();
                let weapon = match lua_type(l, 4) {
                    t if t <= LUA_TNIL => 0,
                    _ => whole(l, 4, 0..stats::WEAPONS)?,
                };
                if weapon != 0 && (scope == b"life") {
                    return Err("hl.stats: a life has no numbers by weapon".to_string());
                }
                let Some(w) = who(engine(host)?, player) else {
                    return Ok(0);
                };
                let t = shared_lock(&tracker);
                let p = t.player(w.slot, w.userid);
                let counts = match scope.as_slice() {
                    b"life" => p.map(|p| p.life),
                    b"round" => p.map(|p| p.round(weapon)),
                    b"map" => p.map(|p| p.map(weapon)),
                    _ => return Err("hl.stats: the scope is life, round or map".to_string()),
                };
                drop(t);
                push_counts(l, &counts.unwrap_or_default());
                Ok(1)
            }
            b"pair" => {
                let victims = arg_bytes(l, 2)? == b"victims";
                let player = arg_player(l, 3)?;
                let other = whole(l, 4, 0..stats::PLAYERS)?;
                let Some(w) = who(engine(host)?, player) else {
                    return Ok(0);
                };
                let pair: Option<Pair> =
                    shared_lock(&tracker)
                        .player(w.slot, w.userid)
                        .and_then(|p| {
                            let table = if victims { &p.victims } else { &p.attackers };
                            table.get(other).copied()
                        });
                let Some(pair) = pair.filter(|p| !p.counts.empty()) else {
                    return Ok(0);
                };
                push_counts(l, &pair.counts);
                lua_pushnumber(l, pair.weapon.into());
                Ok(2)
            }
            b"reset" => {
                let player = arg_player(l, 2)?;
                let eng = engine(host)?;
                if let Some(w) = who(eng, player) {
                    save(&tracker, eng, false);
                    shared_lock(&tracker).reset(w.slot, w.userid);
                }
                Ok(0)
            }
            b"rank" => {
                let player = arg_player(l, 2)?;
                let eng = engine(host)?;
                save(&tracker, eng, false);
                let who = who(eng, player);
                let (known, by) = {
                    let t = shared_lock(&tracker);
                    let known = who.and_then(|w| t.player(w.slot, w.userid)?.key.clone());
                    (known, t.options.key)
                };
                let key = known.or_else(|| crate::stats_hooks::key_of(eng, player, by));
                let Some(key) = key else {
                    return Ok(0);
                };
                if shared_lock(&tracker).record(&key).is_none() {
                    return Ok(0);
                }
                let board = ranking(host, l, &tracker)?;
                let found = {
                    let board = lock(&board);
                    board
                        .place(&key)
                        .map(|at| (at, Arc::clone(&board.rows()[at])))
                };
                let Some((at, row)) = found else {
                    return Ok(0);
                };
                push_ranked(l, at + 1, &row);
                Ok(1)
            }
            b"top" => {
                let count = whole(l, 2, 0..MAX_TOP + 1)?;
                let from = whole(l, 3, 1..stats::MAX_ENTRIES + 1)?;
                if host.eng.is_some() {
                    save(&tracker, engine(host)?, false);
                }
                let board = ranking(host, l, &tracker)?;
                let rows: Vec<Arc<Row>> = {
                    let board = lock(&board);
                    let rows = board.rows().iter().skip(from - 1).take(count);
                    rows.cloned().collect()
                };
                lua_createtable(l, count as c_int, 0);
                for (i, r) in (from - 1..).zip(&rows) {
                    push_ranked(l, i + 1, r);
                    lua_rawseti(l, -2, (i + 2 - from) as c_int);
                }
                Ok(1)
            }
            b"count" => {
                lua_pushnumber(l, shared_lock(&tracker).count() as f64);
                Ok(1)
            }
            b"clear" => {
                shared_lock(&tracker).clear_records();
                Ok(0)
            }
            b"add_weapon" => {
                let name = gs_proto::text::decode(arg_bytes(l, 2)?).into_owned();
                let melee = lua_toboolean(l, 3) != 0;
                let log_name = gs_proto::text::decode(arg_bytes(l, 4)?).into_owned();
                if name.is_empty() || name.len() > MAX_NAME || log_name.len() > MAX_NAME {
                    return Err(format!(
                        "hl.stats: a weapon's name has 1 to {MAX_NAME} bytes"
                    ));
                }
                let mut t = shared_lock(&tracker);
                let at = match t.custom.iter().position(|c| c.name == name) {
                    Some(at) => at,
                    None if t.custom.len() < stats::WEAPONS - stats::FIRST_CUSTOM => {
                        t.custom.push(Custom {
                            name,
                            log_name,
                            melee,
                        });
                        t.custom.len() - 1
                    }
                    None => return Ok(0),
                };
                lua_pushnumber(l, (stats::FIRST_CUSTOM + at) as f64);
                Ok(1)
            }
            b"weapon" => {
                let id = whole(l, 2, 0..stats::WEAPONS)?;
                let t = shared_lock(&tracker);
                let custom = id
                    .checked_sub(stats::FIRST_CUSTOM)
                    .and_then(|i| t.custom.get(i));
                let Some(c) = custom else {
                    return Ok(0);
                };
                push_bytes(l, &c.name.raw());
                push_bytes(l, &c.log_name.raw());
                lua_pushboolean(l, c_int::from(c.melee));
                Ok(3)
            }
            b"shot" | b"damage" => {
                let id = whole(l, 2, stats::FIRST_CUSTOM..stats::WEAPONS)?;
                if id - stats::FIRST_CUSTOM >= shared_lock(&tracker).custom.len() {
                    return Err("hl.stats: there is no such weapon of a script".to_string());
                }
                let id = id as u8;
                let player = arg_player(l, 3)?;
                let attacker =
                    who(engine(host)?, player).ok_or("hl.stats: there is no such player")?;
                if op == b"shot" {
                    shared_lock(&tracker).shot(attacker, id);
                } else {
                    custom_damage(host, l, &tracker, id, attacker)?;
                }
                Ok(0)
            }
            b"next" => {
                let seen = host
                    .stats
                    .as_ref()
                    .ok_or("hl.stats: not asked for")?
                    .seen
                    .clone();
                let Some((n, event)) = shared_lock(&tracker).next_event(seen.load(SeqCst)) else {
                    return Ok(0);
                };
                seen.store(n, SeqCst);
                push_bytes(l, &event.kind.name().raw());
                for v in &event.args[..event.len] {
                    lua_pushnumber(l, (*v).into());
                }
                Ok(1 + event.len as c_int)
            }
            _ => Err("hl.stats: unknown call".to_string()),
        }
    })
}

/// `custom_damage(weapon, attacker, victim, damage, part)`: damage that the script dealt
/// itself, counted as a hit, and as a kill when the victim is dead now.
unsafe fn custom_damage(
    host: &mut HostState,
    l: *mut lua_State,
    tracker: &Shared,
    weapon: u8,
    attacker: Who,
) -> Result<(), String> {
    let victim = arg_player(l, 4)?;
    let damage = whole(l, 5, 1..1_000_000)? as u32;
    let part = match lua_type(l, 6) {
        t if t <= LUA_TNIL => 0,
        _ => whole(l, 6, 0..stats::PARTS)? as u8,
    };
    let eng = engine(host)?;
    let victim = who(eng, victim).ok_or("hl.stats: there is no such player")?;
    let dead = eng
        .ent(victim.slot)
        .is_some_and(|v| v.deadflag != 0 || v.health <= 0.0);
    let team = stats::Tracker::team_attack(attacker, victim, free_for_all(eng));
    let mut t = shared_lock(tracker);
    let args = [
        attacker.slot.into(),
        victim.slot.into(),
        damage as i32,
        weapon.into(),
        part.into(),
        team.into(),
    ];
    t.emit(Kind::Damage, &args);
    t.hit(attacker, victim, weapon, damage, part);
    // The game's death of this player may be counted already, as a suicide of nobody's.
    let counted = t.player(victim.slot, victim.userid).is_some_and(|p| p.dead);
    if dead && !counted {
        let args = [args[0], args[1], args[3], args[4], args[5]];
        t.emit(Kind::Death, &args);
        t.death(attacker, victim, (weapon, 0), part == stats::HEAD, team);
    }
    Ok(())
}

/// Runs `stats.lua` with `hl` and the function only it sees.
///
/// SAFETY: `l` is an open state with `hl`, and `host` is the box of its `HostState`.
pub(crate) unsafe fn prelude(l: *mut lua_State, host: *mut HostState) -> bool {
    const SOURCE: &str = include_str!("stats.lua");
    if !crate::vm::load_built_in(l, SOURCE) {
        return false;
    }
    lua_getglobal(l, c"hl".as_ptr());
    lua_pushlightuserdata(l, host as *mut c_void);
    lua_pushcclosure(l, call, 1);
    lua_pcall(l, 2, 0, 0) == 0
}
