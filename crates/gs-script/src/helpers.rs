//! The questions and moves the engine answers for a game, as `hl` calls.

use std::ffi::{c_int, CStr};

use gs_hooks::surface::{CvarRef, EngineApi};
use luajit_sys::*;

use crate::api::{arg_bytes, engine, guarded};
use crate::world::{ent_at, float, push_trace, push_vector, queue_touches, vars, vector};

/// The point at `idx`, `idx + 1` and `idx + 2`.
///
/// SAFETY: `l` is a running state.
unsafe fn point(l: *mut lua_State, idx: c_int, what: &str) -> Result<[f32; 3], String> {
    Ok([
        float(l, idx, what)?,
        float(l, idx + 1, what)?,
        float(l, idx + 2, what)?,
    ])
}

/// SAFETY: `l` is a running state.
unsafe fn index(l: *mut lua_State, idx: c_int, what: &str) -> Result<usize, String> {
    let n = float(l, idx, what)?;
    if n.fract() != 0.0 || !(0.0..=1024.0).contains(&n) {
        return Err(format!("hl.{what}: a number from 0 up is expected"));
    }
    Ok(n as usize)
}

/// `hl.set_object_box(ent, x1, y1, z1, x2, y2, z2)`
unsafe extern "C-unwind" fn set_object_box(l: *mut lua_State) -> lua_Ret {
    const WHAT: &str = "set_object_box";
    guarded(l, |host, l| {
        let ent = ent_at(host, l, 1, WHAT)?;
        let (low, high) = (point(l, 2, WHAT)?, point(l, 5, WHAT)?);
        if (0..3).any(|i| low[i] > high[i]) {
            return Err(format!("hl.{WHAT}: the first corner is the lower one"));
        }
        let eng = engine(host)?;
        let origin = vars(eng, ent, WHAT)?.origin;
        if ent == 0 {
            return Err(format!("hl.{WHAT}: the world has no box to set"));
        }
        eng.set_object_box(ent, low, high);
        // The box is used from the next link on.
        eng.set_origin(ent, origin);
        Ok(0)
    })
}

/// `hl.set_collide(a, b, collide)`
unsafe extern "C-unwind" fn set_collide(l: *mut lua_State) -> lua_Ret {
    const WHAT: &str = "set_collide";
    guarded(l, |host, l| {
        let a = ent_at(host, l, 1, WHAT)?;
        let b = ent_at(host, l, 2, WHAT)?;
        let collide = lua_toboolean(l, 3) != 0;
        let eng = engine(host)?;
        vars(eng, a, WHAT)?;
        vars(eng, b, WHAT)?;
        if !eng.set_collide(a, b, collide) {
            return Err(format!("hl.{WHAT}: no more pairs fit"));
        }
        Ok(0)
    })
}

/// Pushes the three numbers of a point, or nil.
///
/// SAFETY: `l` is a running state.
unsafe fn push_point(l: *mut lua_State, at: Option<[f32; 3]>) -> c_int {
    let Some(at) = at else {
        lua_pushnil(l);
        return 1;
    };
    for c in at {
        lua_pushnumber(l, f64::from(c));
    }
    3
}

/// `hl.bone_position(ent, bone)`
unsafe extern "C-unwind" fn bone_position(l: *mut lua_State) -> lua_Ret {
    const WHAT: &str = "bone_position";
    guarded(l, |host, l| {
        let ent = ent_at(host, l, 1, WHAT)?;
        let bone = index(l, 2, WHAT)?;
        let eng = engine(host)?;
        vars(eng, ent, WHAT)?;
        Ok(push_point(l, eng.bone_position(ent, bone)))
    })
}

/// `hl.attachment(ent, index)`
unsafe extern "C-unwind" fn attachment(l: *mut lua_State) -> lua_Ret {
    const WHAT: &str = "attachment";
    guarded(l, |host, l| {
        let ent = ent_at(host, l, 1, WHAT)?;
        let n = index(l, 2, WHAT)?;
        let eng = engine(host)?;
        vars(eng, ent, WHAT)?;
        Ok(push_point(l, eng.attachment(ent, n)))
    })
}

/// `hl.entities_in_pvs(ent)`
unsafe extern "C-unwind" fn entities_in_pvs(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let ent = ent_at(host, l, 1, "entities_in_pvs")?;
        let eng = engine(host)?;
        vars(eng, ent, "entities_in_pvs")?;
        let seen = eng.entities_in_pvs(ent);
        lua_createtable(l, seen.len() as c_int, 0);
        for (i, e) in seen.iter().enumerate() {
            lua_pushnumber(l, f64::from(*e));
            lua_rawseti(l, -2, i as c_int + 1);
        }
        Ok(1)
    })
}

/// `hl.client_in_pvs(ent)`
unsafe extern "C-unwind" fn client_in_pvs(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let ent = ent_at(host, l, 1, "client_in_pvs")?;
        let eng = engine(host)?;
        vars(eng, ent, "client_in_pvs")?;
        match eng.find_client_in_pvs(ent) {
            Some(player) => lua_pushnumber(l, f64::from(player)),
            None => lua_pushnil(l),
        }
        Ok(1)
    })
}

fn angle_mod(a: f32) -> f32 {
    const STEPS: f64 = 65536.0 / 360.0;
    ((f64::from(a) * STEPS) as i64 & 65535) as f32 * (360.0 / 65536.0)
}

/// Turns angle `axis` of the object towards `ideal`, by at most `speed`.
fn turn(eng: &mut dyn EngineApi, ent: u16, axis: usize, what: &str) -> Result<(), String> {
    let v = vars(eng, ent, what)?;
    let (ideal, speed) = if axis == 1 {
        (v.ideal_yaw, v.yaw_speed)
    } else {
        (v.idealpitch, v.pitch_speed)
    };
    let current = angle_mod(v.angles[axis]);
    if current == ideal {
        return Ok(());
    }
    let mut step = ideal - current;
    if step >= 180.0 {
        step -= 360.0;
    } else if step <= -180.0 {
        step += 360.0;
    }
    let step = step.clamp(-speed.abs(), speed.abs());
    if let Some(v) = eng.ent_mut(ent) {
        v.angles[axis] = angle_mod(current + step);
    }
    Ok(())
}

/// `hl.change_yaw(ent)`
unsafe extern "C-unwind" fn change_yaw(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let ent = ent_at(host, l, 1, "change_yaw")?;
        turn(engine(host)?, ent, 1, "change_yaw")?;
        Ok(0)
    })
}

/// `hl.change_pitch(ent)`
unsafe extern "C-unwind" fn change_pitch(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let ent = ent_at(host, l, 1, "change_pitch")?;
        turn(engine(host)?, ent, 0, "change_pitch")?;
        Ok(0)
    })
}

/// `hl.move_to_origin(ent, x, y, z, dist, strafe)`: one step of a monster towards a point.
/// Strafing, it steps straight at the point. Otherwise it walks along its ideal yaw, and
/// when that is blocked takes another direction towards the point, as the engine does.
unsafe extern "C-unwind" fn move_to_origin(l: *mut lua_State) -> lua_Ret {
    const WHAT: &str = "move_to_origin";
    guarded(l, |host, l| {
        let ent = ent_at(host, l, 1, WHAT)?;
        let goal = point(l, 2, WHAT)?;
        let dist = float(l, 5, WHAT)?;
        let strafe = lua_toboolean(l, 6) != 0;
        let eng = engine(host)?;
        if ent <= eng.max_clients() {
            return Err(format!(
                "hl.{WHAT}: the world and players do not walk this way"
            ));
        }
        vars(eng, ent, WHAT)?;
        let mut touched = Vec::new();
        let moved = eng.move_to_origin(ent, goal, dist, strafe, &mut touched);
        queue_touches(host, touched)?;
        lua_pushboolean(l, c_int::from(moved));
        Ok(1)
    })
}

/// `hl.trace_toss(ent [, ignore])`: where the object would first hit if it were thrown as it
/// is now, followed for up to ten seconds.
unsafe extern "C-unwind" fn trace_toss(l: *mut lua_State) -> lua_Ret {
    const WHAT: &str = "trace_toss";
    const STEP: f32 = 0.05;
    guarded(l, |host, l| {
        let ent = ent_at(host, l, 1, WHAT)?;
        let ignore = if lua_gettop(l) < 2 || lua_type(l, 2) == LUA_TNIL {
            ent
        } else {
            ent_at(host, l, 2, WHAT)?
        };
        let eng = engine(host)?;
        let v = vars(eng, ent, WHAT)?;
        let (mut at, mut velocity, own) = (v.origin, v.velocity, v.gravity);
        let gravity =
            eng.cvar_get_float(CvarRef::Name("sv_gravity")) * if own == 0.0 { 1.0 } else { own };
        let mut steps = 0;
        let hit = loop {
            velocity[2] -= gravity * STEP;
            let end = [0, 1, 2].map(|i| at[i] + velocity[i] * STEP);
            let t = eng.trace_monster_hull(ent, at, end, 0, Some(ignore));
            at = t.end_pos;
            steps += 1;
            if t.fraction < 1.0 || t.all_solid || steps == 200 {
                break t;
            }
        };
        push_trace(l, &hit);
        push_vector(l, velocity);
        lua_setfield(l, -2, c"velocity".as_ptr());
        Ok(1)
    })
}

/// `hl.trace_texture(ent, from, to)`
unsafe extern "C-unwind" fn trace_texture(l: *mut lua_State) -> lua_Ret {
    const WHAT: &str = "trace_texture";
    guarded(l, |host, l| {
        let ent = ent_at(host, l, 1, WHAT)?;
        let (from, to) = (vector(l, 2, WHAT)?, vector(l, 3, WHAT)?);
        let eng = engine(host)?;
        vars(eng, ent, WHAT)?;
        match eng.trace_texture(ent, from, to) {
            Some(name) => crate::life::push_text(l, &name),
            None => lua_pushnil(l),
        }
        Ok(1)
    })
}

/// `hl.ambient_sound(ent, x, y, z, sample [, volume, attenuation, flags, pitch])`
unsafe extern "C-unwind" fn ambient_sound(l: *mut lua_State) -> lua_Ret {
    const WHAT: &str = "ambient_sound";
    guarded(l, |host, l| {
        let ent = ent_at(host, l, 1, WHAT)?;
        let at = point(l, 2, WHAT)?;
        let sample = gs_proto::text::decode(arg_bytes(l, 5)?).into_owned();
        let top = lua_gettop(l);
        let number = |idx: c_int, or: f32| {
            if idx > top || lua_type(l, idx) == LUA_TNIL {
                Ok(or)
            } else {
                // SAFETY: the running state of this call.
                unsafe { float(l, idx, WHAT) }
            }
        };
        let volume = number(6, 1.0)?.clamp(0.0, 1.0);
        let attenuation = number(7, 0.8)?.clamp(0.0, 4.0);
        let flags = number(8, 0.0)? as i32;
        let pitch = number(9, 100.0)?.clamp(0.0, 255.0) as i32;
        let eng = engine(host)?;
        vars(eng, ent, WHAT)?;
        eng.emit_ambient_sound(ent, at, &sample, volume, attenuation, flags, pitch);
        Ok(0)
    })
}

pub(crate) const FUNCTIONS: [(&CStr, lua_CFunction); 12] = [
    (c"set_object_box", set_object_box),
    (c"set_collide", set_collide),
    (c"bone_position", bone_position),
    (c"attachment", attachment),
    (c"entities_in_pvs", entities_in_pvs),
    (c"client_in_pvs", client_in_pvs),
    (c"change_yaw", change_yaw),
    (c"change_pitch", change_pitch),
    (c"move_to_origin", move_to_origin),
    (c"trace_toss", trace_toss),
    (c"trace_texture", trace_texture),
    (c"ambient_sound", ambient_sound),
];
