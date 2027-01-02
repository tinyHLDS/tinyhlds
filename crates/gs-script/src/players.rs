//! What `prelude.lua` needs from Rust: facts about players, user messages, the local time,
//! and the state all plugins share (who hears steps, hit zones, menus, HUD slots).
//! The functions are in the table `core`, which only the prelude sees.

use crate::hub::Held;
use std::collections::BTreeMap;
use std::ffi::{c_char, c_int, CStr};
use std::sync::{Arc, Mutex};

use gs_hooks::surface::MsgDest;
use gs_hooks::{Status, PRIORITY_DEFAULT};
use gs_mod::Registrar;
use luajit_sys::*;

use crate::api::{arg_bytes, engine, guarded};
use crate::cmds::{arg_player, arg_text};
use crate::life::{push, push_text};
use crate::vm::HostState;

/// The named HUD slots of all plugins: the game has four channels for them.
const HUD_CHANNELS: usize = 4;
const MUTED: u8 = 1;
const SPEAKS_TO_ALL: u8 = 2;
const HEARS_ALL: u8 = 4;
/// The data of one user message.
const MAX_MESSAGE: usize = 192;

/// What the plugins of one server share about players. Every part is bounded by the
/// player slots.
#[derive(Default)]
pub(crate) struct Common {
    /// The players whose steps make no sound, a bit per player number.
    silent: u64,
    /// The hit groups `attacker` can hit on `victim`, a bit each; 0 stands for everybody.
    zones: BTreeMap<(u16, u16), u32>,
    /// What `set_listen` set, by receiver and sender.
    listens: BTreeMap<(u16, u16), bool>,
    /// What `set_speak` set, by player: [`MUTED`], [`SPEAKS_TO_ALL`], [`HEARS_ALL`].
    speak: BTreeMap<u16, u8>,
    /// The camera that follows each player: its handle and where it stands.
    pub(crate) cameras: BTreeMap<u16, (u64, u8)>,
    no_knives: bool,
    /// Counts the menus each player was shown.
    menus: [u32; 32],
    /// The names of the HUD slots, the last used at the end, and their channels.
    huds: Vec<(String, u8)>,
    /// What `hl.stats` counts, for all plugins together.
    pub(crate) stats: crate::stats::Shared,
}

pub(crate) type Shared = Arc<Mutex<Common>>;

pub(crate) fn lock(common: &Shared) -> Held<'_, Common> {
    crate::hub::lock(common)
}

impl Common {
    fn zone(&self, attacker: u16, victim: u16) -> u32 {
        [(attacker, victim), (attacker, 0), (0, victim), (0, 0)]
            .iter()
            .find_map(|k| self.zones.get(k))
            .copied()
            .unwrap_or(u32::MAX)
    }

    /// Whether `receiver` hears `sender`; None leaves it to the game. A muted sender
    /// comes first, then the speak modes, then `set_listen`.
    fn hears(&self, receiver: u16, sender: u16) -> Option<bool> {
        let mode = |p| self.speak.get(&p).copied().unwrap_or(0);
        if mode(sender) & MUTED != 0 {
            Some(false)
        } else if mode(sender) & SPEAKS_TO_ALL != 0 || mode(receiver) & HEARS_ALL != 0 {
            Some(true)
        } else {
            self.listens.get(&(receiver, sender)).copied()
        }
    }

    /// Gives the engine every answer about `player`, as speaker and as listener.
    fn apply_voice(&self, eng: &mut dyn gs_hooks::surface::EngineApi, player: u16) {
        for other in 1..=eng.max_clients() {
            for (receiver, sender) in [(player, other), (other, player)] {
                eng.set_listen_override(receiver, sender, self.hears(receiver, sender));
            }
        }
    }

    fn hud(&mut self, name: &str) -> u8 {
        let channel = match self.huds.iter().position(|h| h.0 == name) {
            Some(at) => self.huds.remove(at).1,
            None if self.huds.len() < HUD_CHANNELS => self.huds.len() as u8 + 1,
            // The one used longest ago gives its place.
            None => self.huds.remove(0).1,
        };
        self.huds.push((name.to_string(), channel));
        channel
    }
}

/// The hooks that make the settings act. A server with no script plugin has none of them.
pub(crate) fn hooks<G: 'static>(reg: &mut Registrar<'_, G>, common: &Shared) {
    // A host without the game's damage chains has no such calls to change.
    if reg.has_combat() {
        chains(reg, common);
    }
    let c = Arc::clone(common);
    reg.pre_client_disconnect(PRIORITY_DEFAULT, move |_, eng, a| {
        let mut common = lock(&c);
        let gone = a.ent;
        common.silent &= !(1 << gone);
        common.zones.retain(|k, _| k.0 != gone && k.1 != gone);
        let voice = common.speak.remove(&gone).is_some() || !common.speak.is_empty();
        common.listens.retain(|&(receiver, sender), _| {
            let theirs = receiver == gone || sender == gone;
            if theirs {
                eng.set_listen_override(receiver, sender, None);
            }
            !theirs
        });
        if voice {
            for other in 1..=eng.max_clients() {
                eng.set_listen_override(gone, other, None);
                eng.set_listen_override(other, gone, None);
            }
        }
        Status::Ignored
    });
    let c = Arc::clone(common);
    reg.pre_client_put_in_server(PRIORITY_DEFAULT, move |_, eng, a| {
        let common = lock(&c);
        if !common.speak.is_empty() {
            common.apply_voice(eng, a.ent);
        }
        Status::Ignored
    });
}

fn chains<G: 'static>(reg: &mut Registrar<'_, G>, common: &Shared) {
    let c = Arc::clone(common);
    reg.pre_pm_play_step_sound(PRIORITY_DEFAULT, move |_, a| {
        match lock(&c).silent >> a.player & 1 {
            0 => Status::Ignored,
            _ => Status::Supercede(()),
        }
    });
    let c = Arc::clone(common);
    reg.pre_trace_attack(PRIORITY_DEFAULT, move |_, a| {
        let group = a.hitgroup.clamp(0, 31);
        match lock(&c).zone(a.attacker, a.victim) >> group & 1 {
            0 => Status::Supercede(()),
            _ => Status::Ignored,
        }
    });
    let c = Arc::clone(common);
    reg.pre_give_named_item(PRIORITY_DEFAULT, move |_, a| {
        if a.classname == "weapon_knife" && lock(&c).no_knives {
            Status::Supercede(None)
        } else {
            Status::Ignored
        }
    });
}

pub(crate) const FUNCTIONS: [(&CStr, lua_CFunction); 24] = [
    (c"interpret", interpret),
    (c"camera", crate::objects::camera),
    (c"info", info),
    (c"userid", userid),
    (c"identity", identity),
    (c"is_bot", is_bot),
    (c"user_info", user_info),
    (c"set_user_info", set_user_info),
    (c"aim", aim),
    (c"send", send),
    (c"listen", listen),
    (c"silent", silent),
    (c"zones", zones),
    (c"no_knives", no_knives),
    (c"now", now),
    (c"date", date),
    (c"mktime", mktime),
    (c"menu_claim", menu_claim),
    (c"menu_serial", menu_serial),
    (c"hud", hud),
    (c"setting", setting),
    (c"map", map),
    (c"phrases", phrases),
    (c"thing", thing),
];

unsafe fn number(l: *mut lua_State, idx: c_int) -> Result<f64, String> {
    let mut isnum = 0;
    let n = lua_tonumberx(l, idx, &mut isnum);
    if isnum == 0 || !n.is_finite() {
        return Err("hl: a number is expected".to_string());
    }
    Ok(n)
}

unsafe fn field_num(l: *mut lua_State, name: &CStr, n: f64) {
    lua_pushnumber(l, n);
    lua_setfield(l, -2, name.as_ptr());
}

unsafe fn field_text(l: *mut lua_State, name: &CStr, s: &str) {
    push_text(l, s);
    lua_setfield(l, -2, name.as_ptr());
}

unsafe fn field_bool(l: *mut lua_State, name: &CStr, b: bool) {
    lua_pushboolean(l, c_int::from(b));
    lua_setfield(l, -2, name.as_ptr());
}

/// `core.userid(player)`: the number of the connection, nil for no client. Lists of players
/// ask this first, as `core.info` reads much more.
unsafe extern "C-unwind" fn userid(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let p = arg_player(l, 1)?;
        let userid = engine(host)?.player_userid(p);
        if p == 0 || userid <= 0 {
            lua_pushnil(l);
        } else {
            lua_pushnumber(l, userid.into());
        }
        Ok(1)
    })
}

/// `core.identity(player)`: `{ kind, protocol, confirmed }`, nil for a bot and for no client.
unsafe extern "C-unwind" fn identity(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let p = arg_player(l, 1)?;
        let known = engine(host)?.client_identity(p);
        match known.filter(|_| p != 0) {
            Some(who) => {
                lua_createtable(l, 0, 3);
                field_text(l, c"kind", who.kind);
                field_num(l, c"protocol", who.protocol.into());
                field_bool(l, c"confirmed", who.confirmed);
            }
            None => lua_pushnil(l),
        }
        Ok(1)
    })
}

/// `core.is_bot(player)`: the `bot` field of `core.info` alone, for the lists of players.
unsafe extern "C-unwind" fn is_bot(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let p = arg_player(l, 1)?;
        lua_pushboolean(l, c_int::from(engine(host)?.player_auth_id(p) == "BOT"));
        Ok(1)
    })
}

/// `core.interpret(fn)`: the function is never compiled. For code that runs once when a
/// key is pressed: compiling it takes longer in that frame than running it.
unsafe extern "C-unwind" fn interpret(l: *mut lua_State) -> lua_Ret {
    guarded(l, |_, l| {
        if lua_isfunction(l, 1) {
            // SAFETY: a function is at index 1.
            luaJIT_setmode(l, 1, LUAJIT_MODE_ALLFUNC | LUAJIT_MODE_OFF);
        }
        Ok(0)
    })
}

/// `core.info(player)`: nil for a number with no client.
unsafe extern "C-unwind" fn info(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let p = arg_player(l, 1)?;
        let eng = engine(host)?;
        let userid = eng.player_userid(p);
        if p == 0 || userid <= 0 {
            lua_pushnil(l);
            return Ok(1);
        }
        let auth = eng.player_auth_id(p);
        let (ping, loss, secs) = eng.client_stats(p).unwrap_or_default();
        let proxy = eng.info_key_value(p, "*hltv").parse::<i32>().unwrap_or(0) != 0;
        lua_createtable(l, 0, 12);
        field_num(l, c"player", p.into());
        field_num(l, c"userid", userid.into());
        field_text(l, c"name", &eng.info_key_value(p, "name"));
        field_bool(l, c"bot", auth == "BOT");
        field_bool(l, c"hltv", proxy || auth == "HLTV");
        field_text(l, c"steam_id", &auth);
        if let Some(a) = eng.player_address(p) {
            field_text(l, c"ip", &a.ip().to_string());
            field_num(l, c"port", a.port().into());
        }
        field_num(l, c"ping", ping.into());
        field_num(l, c"loss", loss.into());
        field_num(l, c"time", secs);
        let alive = eng
            .ent(p)
            .is_some_and(|v| v.deadflag == 0 && v.health > 0.0);
        field_bool(l, c"alive", alive);
        Ok(1)
    })
}

unsafe extern "C-unwind" fn user_info(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let p = arg_player(l, 1)?;
        let key = arg_text(l, 2)?;
        let value = engine(host)?.info_key_value(p, &key);
        push_text(l, &value);
        Ok(1)
    })
}

unsafe extern "C-unwind" fn set_user_info(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let p = arg_player(l, 1)?;
        let key = arg_text(l, 2)?;
        let value = arg_text(l, 3)?;
        let plain = |s: &str| s.len() < 128 && !s.contains(['\\', '"', '\0']);
        if key.is_empty() || key.starts_with('*') || !plain(&key) || !plain(&value) {
            return Err("hl: a user info key and value hold no \\ or \" and are short".into());
        }
        let eng = engine(host)?;
        if eng.player_userid(p) > 0 {
            eng.set_client_key_value(p, &key, &value);
        }
        Ok(0)
    })
}

/// `core.aim(player)`: what the player looks at.
unsafe extern "C-unwind" fn aim(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let p = arg_player(l, 1)?;
        let eng = engine(host)?;
        let Some(v) = eng.ent(p).filter(|_| p != 0) else {
            lua_pushnil(l);
            return Ok(1);
        };
        let from = [0, 1, 2].map(|i| v.origin[i] + v.view_ofs[i]);
        let (pitch, yaw) = (v.v_angle[0].to_radians(), v.v_angle[1].to_radians());
        // Ours, so that the trace ends at the same point on every system.
        let (pitch_sin, pitch_cos) = gs_bsp::libm::sincosf(pitch);
        let (yaw_sin, yaw_cos) = gs_bsp::libm::sincosf(yaw);
        let dir = [pitch_cos * yaw_cos, pitch_cos * yaw_sin, -pitch_sin];
        let to = [0, 1, 2].map(|i| from[i] + dir[i] * 9999.0);
        let t = eng.trace_line(from, to, 0, Some(p));
        let distance: f32 = (0..3).map(|i| (t.end_pos[i] - from[i]).powi(2)).sum();
        lua_createtable(l, 0, 6);
        field_num(l, c"entity", t.hit.into());
        field_num(l, c"x", t.end_pos[0].into());
        field_num(l, c"y", t.end_pos[1].into());
        field_num(l, c"z", t.end_pos[2].into());
        field_num(l, c"hitgroup", t.hitgroup.into());
        field_num(l, c"distance", distance.sqrt().into());
        Ok(1)
    })
}

/// `core.send(player, name_or_id, bytes[, listen, reach, x, y, z])`: 0 sends to everybody. False when the game has
/// no such message.
unsafe extern "C-unwind" fn send(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let p = arg_player(l, 1)?;
        let engine_message = lua_type(l, 2) == LUA_TNUMBER;
        let body = arg_bytes(l, 3)?.to_vec();
        // A user message is short; the engine's own messages for texts are longer.
        let limit = if engine_message { 640 } else { MAX_MESSAGE };
        if body.len() > limit {
            return Err(format!("hl: a message holds at most {limit} bytes"));
        }
        let kind = if engine_message {
            let kind = number(l, 2)?;
            // The engine's own messages that show something and change no state.
            // A light style and the crosshair change only what the one client shows.
            let fits = match kind as i64 {
                23 | 51 => true,
                12 => body.len() >= 2 && body[0] < 64 && body.ends_with(&[0]),
                47 => body.len() == 2,
                // A particle burst and a sound fade: a moment's effect.
                18 => body.len() == 11,
                48 => body.len() == 4,
                // A static entity, which only the sign-on of a later client keeps.
                20 => (14..=18).contains(&body.len()) && crate::act::number(l, 5) == Some(5.0),
                _ => false,
            };
            if kind.fract() != 0.0 || !fits {
                return Err("hl: send takes the name of a user message".to_string());
            }
            kind as u8
        } else {
            let name = arg_text(l, 2)?;
            engine(host)?.reg_user_msg(&name, -1)
        };
        let eng = engine(host)?;
        let sent = kind != 0 && (p == 0 || eng.player_userid(p) > 0);
        if sent {
            let at = |i| crate::act::number(l, i).unwrap_or_default() as f32;
            let origin = [at(6), at(7), at(8)];
            let dest = match (crate::act::number(l, 5).map(|n| n as u8), p) {
                (Some(1), p) if p != 0 => MsgDest::OneUnreliable(p),
                (Some(2), _) => MsgDest::Broadcast,
                (Some(3), _) => MsgDest::Pvs(origin),
                (Some(4), _) => MsgDest::Pas(origin),
                (Some(5), _) if engine_message && crate::act::number(l, 2) == Some(20.0) => {
                    MsgDest::Init
                }
                (_, 0) => MsgDest::All,
                (_, p) => MsgDest::One(p),
            };
            // A send inside a listener reaches the listeners only when asked.
            let listen = lua_toboolean(l, 4) != 0;
            let taps = eng.taps();
            if let Some(taps) =
                (taps.as_ref()).filter(|_| lua_type(l, 4) == LUA_TBOOLEAN && !listen)
            {
                // `false` itself keeps the send from listeners and blocks everywhere.
                taps.inside(|| eng.message(dest, kind, &body));
                lua_pushboolean(l, 1);
                return Ok(1);
            }
            let outer = taps.as_ref().map(|t| t.set_listen(listen));
            eng.message(dest, kind, &body);
            if let (Some(taps), Some(outer)) = (&taps, outer) {
                taps.set_listen(outer);
            }
        }
        lua_pushboolean(l, c_int::from(sent));
        Ok(1)
    })
}

/// `core.listen(receiver, sender[, hears])`: sets with a third argument (nil gives it back
/// to the game), and returns what is set.
unsafe extern "C-unwind" fn listen(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let key = (arg_player(l, 1)?, arg_player(l, 2)?);
        if key.0 == 0 || key.1 == 0 {
            return Err("hl: a player number is expected".to_string());
        }
        if lua_gettop(l) > 2 {
            let value = (lua_type(l, 3) > LUA_TNIL).then(|| lua_toboolean(l, 3) != 0);
            let common = Arc::clone(&host.common);
            let eng = engine(host)?;
            let mut common = lock(&common);
            match value {
                Some(v) => common.listens.insert(key, v),
                None => common.listens.remove(&key),
            };
            eng.set_listen_override(key.0, key.1, common.hears(key.0, key.1));
        }
        match lock(&host.common).listens.get(&key) {
            Some(&v) => lua_pushboolean(l, c_int::from(v)),
            None => lua_pushnil(l),
        }
        Ok(1)
    })
}

/// `hl.set_speak(player, ...)`: `muted`, `all` (everybody hears them), `listen_all`
/// (they hear everybody), any of them together; none is the game's own rule.
pub(crate) unsafe extern "C-unwind" fn set_speak(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let p = arg_player(l, 1)?;
        let mut mode = 0;
        for i in 2..=lua_gettop(l) {
            mode |= match arg_bytes(l, i)? {
                b"muted" => MUTED,
                b"all" => SPEAKS_TO_ALL,
                b"listen_all" => HEARS_ALL,
                _ => return Err("hl.set_speak: muted, all or listen_all".to_string()),
            };
        }
        let common = Arc::clone(&host.common);
        let eng = engine(host)?;
        if p == 0 || eng.player_userid(p) < 0 {
            return Err("hl.set_speak: a connected player is expected".to_string());
        }
        let mut common = lock(&common);
        match mode {
            0 => common.speak.remove(&p),
            _ => common.speak.insert(p, mode),
        };
        common.apply_voice(eng, p);
        Ok(0)
    })
}

/// `hl.speak(player)`: the words `set_speak` set.
pub(crate) unsafe extern "C-unwind" fn speak(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let p = arg_player(l, 1)?;
        let mode = lock(&host.common).speak.get(&p).copied().unwrap_or(0);
        let mut n = 0;
        for (bit, word) in [
            (MUTED, "muted"),
            (SPEAKS_TO_ALL, "all"),
            (HEARS_ALL, "listen_all"),
        ] {
            if mode & bit != 0 {
                lua_pushlstring(l, word.as_ptr() as *const c_char, word.len());
                n += 1;
            }
        }
        Ok(n)
    })
}

unsafe extern "C-unwind" fn silent(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let p = arg_player(l, 1)?;
        let mut common = lock(&host.common);
        if lua_gettop(l) > 1 {
            common.silent &= !(1 << p);
            common.silent |= u64::from(lua_toboolean(l, 2) != 0) << p;
        }
        lua_pushboolean(l, c_int::from(common.silent >> p & 1 != 0));
        Ok(1)
    })
}

/// `core.zones(attacker, victim[, mask])`: 0 stands for everybody.
unsafe extern "C-unwind" fn zones(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let key = (arg_player(l, 1)?, arg_player(l, 2)?);
        let mut common = lock(&host.common);
        if lua_gettop(l) > 2 {
            if lua_type(l, 3) <= LUA_TNIL {
                common.zones.remove(&key);
            } else {
                common.zones.insert(key, number(l, 3)? as u32);
            }
        }
        lua_pushnumber(l, f64::from(common.zone(key.0, key.1)));
        Ok(1)
    })
}

unsafe extern "C-unwind" fn no_knives(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let mut common = lock(&host.common);
        if lua_gettop(l) > 0 {
            common.no_knives = lua_toboolean(l, 1) != 0;
        }
        lua_pushboolean(l, c_int::from(common.no_knives));
        Ok(1)
    })
}

unsafe extern "C-unwind" fn now(l: *mut lua_State) -> lua_Ret {
    guarded(l, |_, l| {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        lua_pushnumber(l, secs as f64);
        Ok(1)
    })
}

/// `core.date(format, seconds)`: in the server's time zone.
unsafe extern "C-unwind" fn date(l: *mut lua_State) -> lua_Ret {
    guarded(l, |_, l| {
        let format = arg_text(l, 1)?;
        let secs = number(l, 2)?;
        if format.len() > 128 || format.contains('\0') {
            return Err("hl: the date format is too long".to_string());
        }
        push_text(l, &local_format(&format, secs as i64));
        Ok(1)
    })
}

/// `core.mktime(year, month, day, hour, minute, second)`: the seconds of a local time.
unsafe extern "C-unwind" fn mktime(l: *mut lua_State) -> lua_Ret {
    guarded(l, |_, l| {
        let mut part = [0i32; 6];
        for (i, v) in part.iter_mut().enumerate() {
            *v = number(l, i as c_int + 1)?.clamp(-100_000.0, 100_000.0) as i32;
        }
        match local_seconds(part) {
            Some(secs) => lua_pushnumber(l, secs as f64),
            None => lua_pushnil(l),
        }
        Ok(1)
    })
}

#[cfg(unix)]
fn local_format(format: &str, secs: i64) -> String {
    let Ok(format) = std::ffi::CString::new(format) else {
        return String::new();
    };
    let t = secs as libc::time_t;
    // SAFETY: a zeroed tm is valid, both pointers are live, and strftime writes at most
    // the length it is given.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        let mut out = [0u8; 256];
        let n = libc::strftime(out.as_mut_ptr().cast(), out.len(), format.as_ptr(), &tm);
        gs_proto::text::decode(&out[..n]).into_owned()
    }
}

#[cfg(unix)]
fn local_seconds([year, month, day, hour, minute, second]: [i32; 6]) -> Option<i64> {
    // SAFETY: a zeroed tm is valid and mktime only reads and normalizes it.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        tm.tm_year = year - 1900;
        tm.tm_mon = month - 1;
        tm.tm_mday = day;
        tm.tm_hour = hour;
        tm.tm_min = minute;
        tm.tm_sec = second;
        tm.tm_isdst = -1;
        let t = libc::mktime(&mut tm);
        (t != -1).then_some(t as i64)
    }
}

#[cfg(windows)]
use crate::win::{local_format, local_seconds};

unsafe fn serial(l: *mut lua_State, claim: bool) -> lua_Ret {
    guarded(l, |host, l| {
        let p = usize::from(arg_player(l, 1)?).saturating_sub(1);
        let mut common = lock(&host.common);
        if claim {
            common.menus[p] = common.menus[p].wrapping_add(1);
        }
        lua_pushnumber(l, f64::from(common.menus[p]));
        Ok(1)
    })
}

unsafe extern "C-unwind" fn menu_claim(l: *mut lua_State) -> lua_Ret {
    serial(l, true)
}

unsafe extern "C-unwind" fn menu_serial(l: *mut lua_State) -> lua_Ret {
    serial(l, false)
}

unsafe extern "C-unwind" fn hud(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let mut name = arg_text(l, 1)?;
        name.truncate(gs_proto::text::cut_whole(&name, 64).len());
        lua_pushnumber(l, f64::from(lock(&host.common).hud(&name)));
        Ok(1)
    })
}

/// `core.setting(key)` of `addons/th/configs/th.toml`.
unsafe extern "C-unwind" fn setting(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host: &mut HostState, l| {
        let key = arg_text(l, 1)?;
        let doc = host
            .data
            .as_ref()
            .and_then(|d| d.addon.doc("configs/th.toml"));
        match doc.as_ref().and_then(|d| d.get(&key)) {
            Some(item) => push(l, &item.value),
            None => lua_pushnil(l),
        }
        Ok(1)
    })
}

/// `core.map()`: a number that changes at each map start.
unsafe extern "C-unwind" fn map(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        lua_pushnumber(l, f64::from(host.map_serial));
        Ok(1)
    })
}

/// `core.phrases()`: the languages as a set. `core.phrases(code)`: the texts of one, or nil.
unsafe extern "C-unwind" fn phrases(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        if lua_type(l, 1) <= LUA_TNIL {
            lua_createtable(l, 0, host.phrases.len() as c_int);
            for code in host.phrases.keys() {
                push_text(l, code);
                lua_pushboolean(l, 1);
                lua_rawset(l, -3);
            }
            return Ok(1);
        }
        let code = arg_text(l, 1)?;
        match host.phrases.get(&code) {
            // Pushed once and kept by the script's state.
            Some(texts) => {
                lua_getfield(l, LUA_REGISTRYINDEX, c"gs_phrases".as_ptr());
                push_text(l, &code);
                lua_rawget(l, -2);
                if lua_type(l, -1) <= LUA_TNIL {
                    lua_settop(l, -2);
                    lua_createtable(l, 0, texts.len() as c_int);
                    for (key, text) in texts {
                        push_text(l, key);
                        push_text(l, text);
                        lua_rawset(l, -3);
                    }
                    push_text(l, &code);
                    lua_pushvalue(l, -2);
                    lua_rawset(l, -4);
                }
            }
            None => lua_pushnil(l),
        }
        Ok(1)
    })
}

/// `core.thing(ent)`: the values of a hostage, armoury, weapon box or planted bomb.
unsafe extern "C-unwind" fn thing(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let ent = number(l, 1)? as u16;
        let data = engine(host)?.plugin_data();
        match data.and_then(|d| d.things.get(&ent)) {
            Some(values) => {
                lua_createtable(l, 0, values.len() as c_int);
                for &(name, value) in values {
                    push_text(l, name);
                    lua_pushnumber(l, value);
                    lua_rawset(l, -3);
                }
            }
            None => lua_pushnil(l),
        }
        Ok(1)
    })
}
