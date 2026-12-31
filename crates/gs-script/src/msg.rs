//! `hl.writer` and `hl.reader`: the message writer and reader of [`gs_hooks::msg`] as Lua
//! objects.
//!
//! An object is a userdata that holds a pointer to its [`Object`]. It is the only userdata a
//! script can have: `newproxy` and `ffi` are not in the sandbox, and `hl`'s other markers are
//! light userdata. The userdata is as large as the buffer, so the collector counts it.

use std::ffi::{c_char, c_int, c_void, CStr};

use gs_hooks::msg::{MsgReader, MsgWriter, UserCmdImage, USERCMD_EXTENT};
use gs_hooks::surface::{EngineApi, ServerBlock};
use luajit_sys::*;

use crate::act::{call, number};
use crate::vm::HostState;

const DEFAULT_SIZE: usize = 4096;

enum Object {
    Writer(MsgWriter),
    Reader(MsgReader),
}

const WRITER_TABLE: &CStr = c"hl.writer";
const READER_TABLE: &CStr = c"hl.reader";

/// The usercmd fields of a Lua table: name, offset, bytes, and whether it is a float.
const USERCMD: [(&CStr, usize, usize, bool); 15] = [
    (c"lerp_msec", 0, 2, false),
    (c"msec", 2, 1, false),
    (c"pitch", 4, 4, true),
    (c"yaw", 8, 4, true),
    (c"roll", 12, 4, true),
    (c"forwardmove", 16, 4, true),
    (c"sidemove", 20, 4, true),
    (c"upmove", 24, 4, true),
    (c"lightlevel", 28, 1, false),
    (c"buttons", 30, 2, false),
    (c"impulse", 32, 1, false),
    (c"impact_index", 36, 4, false),
    (c"impact_x", 40, 4, true),
    (c"impact_y", 44, 4, true),
    (c"impact_z", 48, 4, true),
];

/// The arguments of a method, from the one after the object.
struct Args {
    l: *mut lua_State,
    host: *mut HostState,
}

impl Args {
    fn num(&self, i: c_int) -> Result<f64, String> {
        // SAFETY: `l` is the running state of the method call.
        unsafe { number(self.l, i + 1) }.ok_or_else(|| "hl: a number is expected".to_string())
    }

    /// A whole number of 32 bits, signed or not.
    fn int(&self, i: c_int) -> Result<i64, String> {
        let n = self.num(i)?;
        if n.fract() == 0.0 && (f64::from(i32::MIN)..=f64::from(u32::MAX)).contains(&n) {
            Ok(n as i64)
        } else {
            Err("hl: a whole number of 32 bits is expected".to_string())
        }
    }

    fn i32(&self, i: c_int) -> Result<i32, String> {
        Ok(self.int(i)? as i32)
    }

    fn len(&self, i: c_int) -> Result<usize, String> {
        usize::try_from(self.int(i)?).map_err(|_| "hl: a length of 0 or more is expected".into())
    }

    fn f32(&self, i: c_int) -> Result<f32, String> {
        Ok(self.num(i)? as f32)
    }

    fn vec3(&self, i: c_int) -> Result<[f32; 3], String> {
        Ok([self.f32(i)?, self.f32(i + 1)?, self.f32(i + 2)?])
    }

    fn there(&self, i: c_int) -> bool {
        // SAFETY: `l` is the running state of the method call.
        unsafe { i < lua_gettop(self.l) && lua_type(self.l, i + 1) != LUA_TNIL }
    }

    /// The string, which stays on the stack while the slice is used.
    fn bytes(&self, i: c_int) -> Result<&[u8], String> {
        // SAFETY: `l` is running, and argument strings stay on the stack for the whole call.
        unsafe {
            if lua_type(self.l, i + 1) != LUA_TSTRING {
                return Err("hl: a string is expected".to_string());
            }
            let mut len = 0;
            let p = lua_tolstring(self.l, i + 1, &mut len);
            Ok(std::slice::from_raw_parts(p as *const u8, len))
        }
    }

    fn engine(&self) -> Result<&dyn EngineApi, String> {
        // SAFETY: `host` is the live `HostState` box; `eng` is set only during a call that
        // holds the engine borrow.
        unsafe {
            (*self.host)
                .eng
                .map(|p| &*p as &dyn EngineApi)
                .ok_or_else(|| "hl host calls work only inside a hook or callback".to_string())
        }
    }

    fn usercmd(&self, i: c_int) -> Result<UserCmdImage, String> {
        let mut img = [0; USERCMD_EXTENT];
        if !self.there(i) {
            return Ok(img);
        }
        // SAFETY: `l` is running; each field is popped after it is read.
        unsafe {
            if lua_type(self.l, i + 1) != LUA_TTABLE {
                return Err("hl: a usercmd table is expected".to_string());
            }
            for (name, at, size, float) in USERCMD {
                // Raw: a metamethod would run script code inside this host call
                // (see `act::call`).
                lua_pushlstring(self.l, name.as_ptr(), name.to_bytes().len());
                lua_rawget(self.l, i + 1);
                let n = match lua_type(self.l, -1) {
                    LUA_TNIL => Some(0.0),
                    _ => number(self.l, -1),
                };
                lua_pop(self.l, 1);
                let n = n.ok_or_else(|| "hl: a usercmd field is not a number".to_string())?;
                let raw = if float {
                    (n as f32).to_le_bytes()
                } else {
                    (n as i32).to_le_bytes()
                };
                img[at..at + size].copy_from_slice(&raw[..size]);
            }
        }
        Ok(img)
    }

    fn push_num(&self, n: f64) -> c_int {
        // SAFETY: `l` is running and has room for the results of a method.
        unsafe { lua_pushnumber(self.l, n) };
        1
    }

    fn push_bool(&self, b: bool) -> c_int {
        // SAFETY: as in `push_num`.
        unsafe { lua_pushboolean(self.l, c_int::from(b)) };
        1
    }

    fn push_bytes(&self, b: &[u8]) -> c_int {
        // SAFETY: as in `push_num`; Lua copies the bytes.
        unsafe { lua_pushlstring(self.l, b.as_ptr() as *const c_char, b.len()) };
        1
    }

    fn push_vec3(&self, v: [f32; 3]) -> c_int {
        v.iter().map(|&c| self.push_num(c.into())).sum()
    }

    fn push_usercmd(&self, img: &UserCmdImage) -> c_int {
        // SAFETY: `l` is running; the table takes two slots at a time.
        unsafe {
            lua_createtable(self.l, 0, USERCMD.len() as c_int);
            for (name, at, size, float) in USERCMD {
                let mut raw = [0; 4];
                raw[..size].copy_from_slice(&img[at..at + size]);
                // lerp_msec is signed; the other short fields are not.
                let n = if float {
                    f32::from_le_bytes(raw).into()
                } else if name == c"lerp_msec" {
                    f64::from(i16::from_le_bytes([raw[0], raw[1]]))
                } else {
                    f64::from(i32::from_le_bytes(raw))
                };
                lua_pushnumber(self.l, n);
                lua_setfield(self.l, -2, name.as_ptr());
            }
        }
        1
    }
}

type Method<T> = fn(&mut T, &Args) -> Result<c_int, String>;

fn text(e: gs_hooks::msg::MsgError) -> String {
    format!("hl: {e}")
}

macro_rules! write {
    (|$w:ident, $a:ident| $call:expr) => {
        |$w: &mut MsgWriter, $a: &Args| {
            $call.map_err(text)?;
            Ok(0)
        }
    };
}

const WRITER: &[(&CStr, Method<MsgWriter>)] = &[
    (c"bytes", |w, a| Ok(a.push_bytes(w.bytes()))),
    (c"overflowed", |w, a| Ok(a.push_bool(w.overflowed()))),
    (c"clear", |w, _| {
        w.clear();
        Ok(0)
    }),
    (c"space", write!(|w, a| w.space(a.len(1)?).map(|_| ()))),
    (c"write", write!(|w, a| w.write(a.bytes(1)?))),
    (c"print", write!(|w, a| w.print(a.bytes(1)?))),
    (c"byte", write!(|w, a| w.byte(a.i32(1)?))),
    (c"char", write!(|w, a| w.byte(a.i32(1)?))),
    (c"short", write!(|w, a| w.short(a.i32(1)?))),
    (c"long", write!(|w, a| w.long(a.i32(1)?))),
    (c"float", write!(|w, a| w.float(a.f32(1)?))),
    (c"string", write!(|w, a| w.string(a.bytes(1)?))),
    (c"angle", write!(|w, a| w.angle(a.f32(1)?))),
    (c"hires_angle", write!(|w, a| w.hires_angle(a.f32(1)?))),
    (c"coord", write!(|w, a| w.coord(a.f32(1)?))),
    (c"vec3_coord", write!(|w, a| w.vec3_coord(a.vec3(1)?))),
    (c"usercmd", |w, a| {
        let (to, from) = (a.usercmd(1)?, a.usercmd(2)?);
        let table = a.engine()?.usercmd_delta();
        let table = table.ok_or("hl: there is no usercmd table yet")?;
        w.usercmd(table, &to, &from).map_err(text)?;
        Ok(0)
    }),
    (c"server_block", |w, a| {
        let block = match a.bytes(1)? {
            b"user_reg" => ServerBlock::UserReg,
            b"delta_descriptions" => ServerBlock::DeltaDescriptions,
            b"movevars" => ServerBlock::Movevars,
            _ => return Err("hl: user_reg, delta_descriptions or movevars is expected".into()),
        };
        let bytes = a.engine()?.server_block(block);
        let bytes = bytes.ok_or("hl: the server does not have these bytes now")?;
        w.write(&bytes).map_err(text)?;
        Ok(0)
    }),
    (c"start_bits", |w, _| {
        w.start_bits();
        Ok(0)
    }),
    (
        c"is_bit_writing",
        |w, a| Ok(a.push_bool(w.is_bit_writing())),
    ),
    (c"end_bits", |w, _| {
        w.end_bits().map_err(text)?;
        Ok(0)
    }),
    (c"one_bit", write!(|w, a| w.one_bit(a.i32(1)?))),
    (c"bits", write!(|w, a| w.bits(a.int(1)? as u32, a.i32(2)?))),
    (c"sbits", write!(|w, a| w.sbits(a.i32(1)?, a.i32(2)?))),
    (c"bit_string", write!(|w, a| w.bit_string(a.bytes(1)?))),
    (c"bit_data", write!(|w, a| w.bit_data(a.bytes(1)?))),
    (
        c"bit_angle",
        write!(|w, a| w.bit_angle(a.f32(1)?, a.i32(2)?)),
    ),
    (c"bit_coord", write!(|w, a| w.bit_coord(a.f32(1)?))),
    (
        c"bit_vec3_coord",
        write!(|w, a| w.bit_vec3_coord(a.vec3(1)?)),
    ),
];

/// The three numbers of a vec3 coord read, over the ones the caller gave.
fn read_vec3(r: &mut MsgReader, a: &Args, inside_run: bool) -> Result<c_int, String> {
    let mut v = if a.there(1) { a.vec3(1)? } else { [0.0; 3] };
    if inside_run {
        r.bit_vec3_coord(&mut v).map_err(text)?;
    } else {
        r.vec3_coord(&mut v).map_err(text)?;
    }
    Ok(a.push_vec3(v))
}

const READER: &[(&CStr, Method<MsgReader>)] = &[
    (c"begin", |r, _| {
        r.begin();
        Ok(0)
    }),
    (c"read_count", |r, a| Ok(a.push_num(r.read_count() as f64))),
    (c"bad_read", |r, a| Ok(a.push_bool(r.bad_read()))),
    (c"byte", |r, a| Ok(a.push_num(r.byte().into()))),
    (c"char", |r, a| Ok(a.push_num(r.char().into()))),
    (c"short", |r, a| Ok(a.push_num(r.short().into()))),
    (c"long", |r, a| Ok(a.push_num(r.long().into()))),
    (c"float", |r, a| Ok(a.push_num(r.float().into()))),
    (c"buf", |r, a| {
        let len = a.len(1)?;
        Ok(match r.buf(len) {
            Some(b) => a.push_bytes(b),
            None => 0,
        })
    }),
    (c"string", |r, a| Ok(a.push_bytes(r.string()))),
    (c"string_line", |r, a| Ok(a.push_bytes(&r.string_line()))),
    (c"angle", |r, a| Ok(a.push_num(r.angle().into()))),
    (
        c"hires_angle",
        |r, a| Ok(a.push_num(r.hires_angle().into())),
    ),
    (c"coord", |r, a| Ok(a.push_num(r.coord().into()))),
    (c"vec3_coord", |r, a| read_vec3(r, a, false)),
    (c"usercmd", |r, a| {
        let from = a.usercmd(1)?;
        let table = a.engine()?.usercmd_delta();
        let table = table.ok_or("hl: there is no usercmd table yet")?;
        let to = r.usercmd(table, &from).map_err(text)?;
        Ok(a.push_usercmd(&to))
    }),
    (c"start_bits", |r, _| {
        r.start_bits();
        Ok(0)
    }),
    (
        c"is_bit_reading",
        |r, a| Ok(a.push_bool(r.is_bit_reading())),
    ),
    (c"end_bits", |r, _| {
        r.end_bits().map_err(text)?;
        Ok(0)
    }),
    (c"current_bit", |r, a| {
        Ok(a.push_num(r.current_bit().map_err(text)?.into()))
    }),
    (c"one_bit", |r, a| {
        Ok(a.push_num(r.one_bit().map_err(text)?.into()))
    }),
    (c"bits", |r, a| {
        Ok(a.push_num(r.bits(a.i32(1)?).map_err(text)?.into()))
    }),
    (c"peek_bits", |r, a| {
        Ok(a.push_num(r.peek_bits(a.i32(1)?).map_err(text)?.into()))
    }),
    (c"sbits", |r, a| {
        Ok(a.push_num(r.sbits(a.i32(1)?).map_err(text)?.into()))
    }),
    (c"bit_string", |r, a| {
        Ok(a.push_bytes(&r.bit_string().map_err(text)?))
    }),
    (c"bit_data", |r, a| {
        Ok(a.push_bytes(&r.bit_data(a.len(1)?).map_err(text)?))
    }),
    (c"bit_angle", |r, a| {
        Ok(a.push_num(r.bit_angle(a.i32(1)?).map_err(text)?.into()))
    }),
    (c"bit_coord", |r, a| {
        Ok(a.push_num(r.bit_coord().map_err(text)?.into()))
    }),
    (c"bit_vec3_coord", |r, a| read_vec3(r, a, true)),
];

/// Pushes a new userdata for `object`, of `size` bytes and the metatable `table`.
///
/// SAFETY: `l` is a running state whose registry holds `table` (see [`install`]).
unsafe fn push(l: *mut lua_State, object: Object, size: usize, table: &CStr) {
    let size = size.max(std::mem::size_of::<*mut Object>());
    let p = lua_newuserdata(l, size) as *mut *mut Object;
    // No Lua call comes before the metatable, so the box cannot be left without its __gc.
    p.write(std::ptr::null_mut());
    lua_getfield(l, LUA_REGISTRYINDEX, table.as_ptr());
    lua_setmetatable(l, -2);
    p.write(Box::into_raw(Box::new(object)));
}

/// The object at `idx`.
///
/// SAFETY: `l` is a running state; the result is used only while the userdata is on the stack.
unsafe fn object<'a>(l: *mut lua_State, idx: c_int) -> Option<&'a mut Object> {
    if lua_type(l, idx) != LUA_TUSERDATA {
        return None;
    }
    // SAFETY: every full userdata in the sandbox is one of `push`'s.
    let p = lua_touserdata(l, idx) as *mut *mut Object;
    (*p).as_mut()
}

unsafe extern "C-unwind" fn collect(l: *mut lua_State) -> lua_Ret {
    if lua_type(l, 1) == LUA_TUSERDATA {
        // SAFETY: the userdata is one of `push`'s, and the pointer is cleared once dropped.
        let p = lua_touserdata(l, 1) as *mut *mut Object;
        let held = p.replace(std::ptr::null_mut());
        if !held.is_null() {
            drop(Box::from_raw(held));
        }
    }
    0
}

/// Method `upvalue 2` of the writer table.
unsafe extern "C-unwind" fn writer_method(l: *mut lua_State) -> lua_Ret {
    call(l, |host, l| {
        // SAFETY: `install` made upvalue 2 an index of `WRITER`.
        let index = lua_tonumberx(l, lua_upvalueindex(2), std::ptr::null_mut()) as usize;
        // An object may be written by its handle, as its number.
        // SAFETY: `call` gave the state's box and the running state.
        unsafe { crate::world::deref(host, l)? };
        match object(l, 1) {
            Some(Object::Writer(w)) => WRITER[index].1(w, &Args { l, host }),
            _ => Err("hl: call a writer method as writer:name()".to_string()),
        }
    })
}

unsafe extern "C-unwind" fn reader_method(l: *mut lua_State) -> lua_Ret {
    call(l, |host, l| {
        // SAFETY: `install` made upvalue 2 an index of `READER`.
        let index = lua_tonumberx(l, lua_upvalueindex(2), std::ptr::null_mut()) as usize;
        match object(l, 1) {
            Some(Object::Reader(r)) => READER[index].1(r, &Args { l, host }),
            _ => Err("hl: call a reader method as reader:name()".to_string()),
        }
    })
}

/// `hl.writer([size [, allow_overflow]])`
unsafe extern "C-unwind" fn writer(l: *mut lua_State) -> lua_Ret {
    call(l, |host, l| {
        let a = Args { l, host };
        let size = if a.there(0) { a.len(0)? } else { DEFAULT_SIZE };
        let allow = lua_toboolean(l, 2) != 0;
        let w = MsgWriter::new(size, allow).map_err(text)?;
        push(l, Object::Writer(w), size, WRITER_TABLE);
        Ok(1)
    })
}

/// `hl.reader(bytes)`
unsafe extern "C-unwind" fn reader(l: *mut lua_State) -> lua_Ret {
    call(l, |host, l| {
        let data = Args { l, host }.bytes(0)?.to_vec();
        let size = data.len();
        let r = MsgReader::new(data).map_err(text)?;
        push(l, Object::Reader(r), size, READER_TABLE);
        Ok(1)
    })
}

/// The names of a writer's methods, for the original.
#[cfg(test)]
pub(crate) fn writer_methods() -> Vec<&'static str> {
    WRITER
        .iter()
        .map(|m| m.0.to_str().unwrap_or_default())
        .collect()
}

/// The names of a reader's methods, for the original.
#[cfg(test)]
pub(crate) fn reader_methods() -> Vec<&'static str> {
    READER
        .iter()
        .map(|m| m.0.to_str().unwrap_or_default())
        .collect()
}

/// Makes the two metatables and sets `writer` and `reader` in the `hl` table on the stack.
///
/// SAFETY: `l` is an open state with `hl` on top, and `host` is the box of its `HostState`.
pub(crate) unsafe fn install(l: *mut lua_State, host: *mut HostState) {
    type Table = (&'static CStr, lua_CFunction, Vec<&'static CStr>);
    let tables: [Table; 2] = [
        (
            WRITER_TABLE,
            writer_method,
            WRITER.iter().map(|m| m.0).collect(),
        ),
        (
            READER_TABLE,
            reader_method,
            READER.iter().map(|m| m.0).collect(),
        ),
    ];
    for (table, method, names) in tables {
        lua_newtable(l);
        lua_pushcfunction(l, collect);
        lua_setfield(l, -2, c"__gc".as_ptr());
        // Keeps `getmetatable` from giving a script the __gc function.
        lua_pushboolean(l, 0);
        lua_setfield(l, -2, c"__metatable".as_ptr());
        lua_newtable(l);
        for (index, name) in names.into_iter().enumerate() {
            lua_pushlightuserdata(l, host as *mut c_void);
            lua_pushnumber(l, index as f64);
            lua_pushcclosure(l, method, 2);
            lua_setfield(l, -2, name.as_ptr());
        }
        lua_setfield(l, -2, c"__index".as_ptr());
        lua_setfield(l, LUA_REGISTRYINDEX, table.as_ptr());
    }
    for (name, f) in [(c"writer", writer as lua_CFunction), (c"reader", reader)] {
        lua_pushlightuserdata(l, host as *mut c_void);
        lua_pushcclosure(l, f, 1);
        lua_setfield(l, -2, name.as_ptr());
    }
}
