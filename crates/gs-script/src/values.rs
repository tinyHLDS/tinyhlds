//! The plain values a hook passes to a script and takes back, and their checks.

use std::ffi::{c_char, c_int};

use gs_hooks::surface::EngineApi;
use luajit_sys::*;

/// The type of an argument or a result, as far as a script is concerned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kind {
    Unit,
    U8,
    /// Every `u16` of a hook is an entity number.
    Ent,
    U32,
    I32,
    F32,
    Bool,
    /// A borrowed string: a script reads it and cannot replace it.
    Str,
    Vec3,
    OptStr,
    OptEnt,
    OptVec3,
}

/// A checked value from a script.
pub(crate) enum Value {
    Nil,
    Bool(bool),
    Num(f64),
    Str(String),
    Vec3([f32; 3]),
}

/// A hook argument or result type.
pub(crate) trait LuaValue: Sized {
    const KIND: Kind;
    /// Pushes the value and returns how many stack slots it took.
    ///
    /// SAFETY: `l` is an open state with stack room.
    unsafe fn push(&self, l: *mut lua_State) -> c_int;
    /// The typed value of a `Value` read for `KIND`.
    fn take(v: Value) -> Option<Self>;
    /// The entity a value names, for the class filter.
    fn entity(&self) -> Option<u16> {
        None
    }
    /// The bytes of a byte-slice value.
    fn byte_slice(&self) -> Option<&[u8]> {
        None
    }
}

impl LuaValue for () {
    const KIND: Kind = Kind::Unit;
    unsafe fn push(&self, _l: *mut lua_State) -> c_int {
        0
    }
    fn take(_: Value) -> Option<()> {
        Some(())
    }
}

macro_rules! number {
    ($($t:ty => $kind:ident),*) => {$(
        impl LuaValue for $t {
            const KIND: Kind = Kind::$kind;
            fn entity(&self) -> Option<u16> {
                matches!(Kind::$kind, Kind::Ent).then_some(*self as u16)
            }
            unsafe fn push(&self, l: *mut lua_State) -> c_int {
                lua_pushnumber(l, f64::from(*self));
                1
            }
            fn take(v: Value) -> Option<Self> {
                match v {
                    // `read` checked the range.
                    Value::Num(n) => Some(n as $t),
                    _ => None,
                }
            }
        }
    )*};
}
number!(u8 => U8, u16 => Ent, u32 => U32, i32 => I32, f32 => F32);

impl LuaValue for bool {
    const KIND: Kind = Kind::Bool;
    unsafe fn push(&self, l: *mut lua_State) -> c_int {
        lua_pushboolean(l, c_int::from(*self));
        1
    }
    fn take(v: Value) -> Option<bool> {
        match v {
            Value::Bool(b) => Some(b),
            _ => None,
        }
    }
}

unsafe fn push_str(l: *mut lua_State, s: &str) -> c_int {
    crate::life::push_text(l, s);
    1
}

impl LuaValue for &str {
    const KIND: Kind = Kind::Str;
    unsafe fn push(&self, l: *mut lua_State) -> c_int {
        push_str(l, self)
    }
    fn take(_: Value) -> Option<Self> {
        None
    }
}

impl LuaValue for &[u8] {
    const KIND: Kind = Kind::Str;
    fn byte_slice(&self) -> Option<&[u8]> {
        Some(self)
    }
    unsafe fn push(&self, l: *mut lua_State) -> c_int {
        // SAFETY: the pointer and the length are of one live slice, and the caller's state
        // has room.
        unsafe { lua_pushlstring(l, self.as_ptr() as *const c_char, self.len()) };
        1
    }
    fn take(_: Value) -> Option<Self> {
        None
    }
}

impl LuaValue for Option<&str> {
    const KIND: Kind = Kind::Str;
    unsafe fn push(&self, l: *mut lua_State) -> c_int {
        match self {
            // SAFETY: as for this method.
            Some(s) => unsafe { push_str(l, s) },
            None => {
                // SAFETY: the caller's state has room.
                unsafe { lua_pushnil(l) };
                1
            }
        }
    }
    fn take(_: Value) -> Option<Self> {
        None
    }
}

impl LuaValue for Option<&[u8]> {
    const KIND: Kind = Kind::Str;
    unsafe fn push(&self, l: *mut lua_State) -> c_int {
        match self {
            // SAFETY: as for this method.
            Some(s) => unsafe { s.push(l) },
            None => {
                // SAFETY: the caller's state has room.
                unsafe { lua_pushnil(l) };
                1
            }
        }
    }
    fn take(_: Value) -> Option<Self> {
        None
    }
}

impl LuaValue for [f32; 3] {
    const KIND: Kind = Kind::Vec3;
    unsafe fn push(&self, l: *mut lua_State) -> c_int {
        for c in self {
            lua_pushnumber(l, f64::from(*c));
        }
        3
    }
    fn take(v: Value) -> Option<Self> {
        match v {
            Value::Vec3(v) => Some(v),
            _ => None,
        }
    }
}

macro_rules! optional {
    ($($t:ty => $kind:ident, $slots:literal);*) => {$(
        impl LuaValue for Option<$t> {
            const KIND: Kind = Kind::$kind;
            unsafe fn push(&self, l: *mut lua_State) -> c_int {
                match self {
                    Some(v) => v.push(l),
                    None => {
                        for _ in 0..$slots {
                            lua_pushnil(l);
                        }
                        $slots
                    }
                }
            }
            fn take(v: Value) -> Option<Self> {
                match v {
                    Value::Nil => Some(None),
                    v => <$t as LuaValue>::take(v).map(Some),
                }
            }
        }
    )*};
}
optional!(u16 => OptEnt, 1; [f32; 3] => OptVec3, 3);

impl LuaValue for String {
    const KIND: Kind = Kind::Str;
    unsafe fn push(&self, l: *mut lua_State) -> c_int {
        push_str(l, self)
    }
    fn take(v: Value) -> Option<Self> {
        match v {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
}

impl LuaValue for Option<String> {
    const KIND: Kind = Kind::OptStr;
    unsafe fn push(&self, l: *mut lua_State) -> c_int {
        match self {
            Some(s) => push_str(l, s),
            None => {
                lua_pushnil(l);
                1
            }
        }
    }
    fn take(v: Value) -> Option<Self> {
        match v {
            Value::Nil => Some(None),
            Value::Str(s) => Some(Some(s)),
            _ => None,
        }
    }
}

impl LuaValue for Option<std::sync::Arc<str>> {
    const KIND: Kind = Kind::OptStr;
    unsafe fn push(&self, l: *mut lua_State) -> c_int {
        match self {
            Some(s) => push_str(l, s),
            None => {
                lua_pushnil(l);
                1
            }
        }
    }
    fn take(v: Value) -> Option<Self> {
        <Option<String> as LuaValue>::take(v).map(|s| s.map(Into::into))
    }
}

/// The finite number at `idx`, which must be a Lua number, not a numeric string.
unsafe fn number(l: *mut lua_State, idx: c_int) -> Result<f64, String> {
    if lua_type(l, idx) != LUA_TNUMBER {
        return Err("a number is expected".to_string());
    }
    let n = lua_tonumberx(l, idx, std::ptr::null_mut());
    if !n.is_finite() {
        return Err("a finite number is expected".to_string());
    }
    Ok(n)
}

unsafe fn whole(l: *mut lua_State, idx: c_int, min: f64, max: f64) -> Result<f64, String> {
    let n = number(l, idx)?;
    if n.fract() != 0.0 || n < min || n > max {
        return Err(format!("a whole number from {min} to {max} is expected"));
    }
    Ok(n)
}

unsafe fn float(l: *mut lua_State, idx: c_int) -> Result<f32, String> {
    let f = number(l, idx)? as f32;
    if !f.is_finite() {
        return Err("the number is too large".to_string());
    }
    Ok(f)
}

/// Reads the value of `kind` that starts at the positive index `idx`. A vector is three
/// numbers from `idx`; a missing value reads as the wrong type, except where nil is allowed.
///
/// SAFETY: `l` is a running state.
pub(crate) unsafe fn read(
    l: *mut lua_State,
    idx: c_int,
    kind: Kind,
    eng: &mut dyn EngineApi,
) -> Result<Value, String> {
    let nil = lua_type(l, idx) == LUA_TNIL;
    Ok(match kind {
        Kind::Unit => Value::Nil,
        Kind::OptStr | Kind::OptEnt | Kind::OptVec3 if nil => Value::Nil,
        Kind::U8 => Value::Num(whole(l, idx, 0.0, f64::from(u8::MAX))?),
        Kind::U32 => Value::Num(whole(l, idx, 0.0, f64::from(u32::MAX))?),
        Kind::I32 => Value::Num(whole(l, idx, f64::from(i32::MIN), f64::from(i32::MAX))?),
        Kind::Ent | Kind::OptEnt => {
            let n = whole(l, idx, 0.0, f64::from(u16::MAX))?;
            if eng.ent(n as u16).is_none() {
                return Err(format!("there is no entity {n}"));
            }
            Value::Num(n)
        }
        Kind::F32 => Value::Num(f64::from(float(l, idx)?)),
        Kind::Bool => {
            if lua_type(l, idx) != LUA_TBOOLEAN {
                return Err("a boolean is expected".to_string());
            }
            Value::Bool(lua_toboolean(l, idx) != 0)
        }
        Kind::Str | Kind::OptStr => {
            if lua_type(l, idx) != LUA_TSTRING {
                return Err("a string is expected".to_string());
            }
            let mut len = 0;
            let p = lua_tolstring(l, idx, &mut len);
            // SAFETY: a string value: `p` points at `len` bytes while it is on the stack.
            let bytes = std::slice::from_raw_parts(p as *const u8, len);
            Value::Str(gs_proto::text::decode(bytes).into_owned())
        }
        Kind::Vec3 | Kind::OptVec3 => {
            Value::Vec3([float(l, idx)?, float(l, idx + 1)?, float(l, idx + 2)?])
        }
    })
}
