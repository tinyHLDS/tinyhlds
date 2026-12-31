//! The entvars keys of a map entity, applied as the game reads each key.
//!
//! The original applies these in DispatchKeyValue, through EntvarsKeyvalue, before any class
//! KeyValue sees the key, so a later key or spawn reads the value, and a class never sees a key
//! that names an entvars field. `pitch` is not an entvars key: CLight::KeyValue and
//! CAmbientGeneric::KeyValue handle it.

pub(crate) use gs_hooks::strtools::{alloc_string, atof, atof_f64, atoi};
use gs_hooks::surface::{EngineApi, EntVars};
use gs_proto::text::Text as _;

/// The type of an entvars field in g_EntvarsDescription, which picks the parser EntvarsKeyvalue
/// uses for it.
#[derive(Clone, Copy)]
enum Field {
    /// FIELD_STRING, FIELD_MODELNAME, FIELD_SOUNDNAME: ALLOC_STRING of the value.
    Str,
    /// FIELD_FLOAT, FIELD_TIME: Q_atof (atof) stored as a float.
    Float,
    /// FIELD_INTEGER: Q_atoi (atoi) stored as an int.
    Int,
    /// FIELD_VECTOR, FIELD_POSITION_VECTOR: UTIL_StringToVector.
    Vector,
    /// FIELD_EDICT: "Bad field in entity!!", nothing written, the key still handled.
    Edict,
}

/// A key's value, parsed for its field.
enum Parsed {
    Str(String),
    Float(f32),
    Int(i32),
    Vector([f32; 3]),
    Nothing,
}

/// g_EntvarsDescription, in its order.
const ENTVARS: &[(&str, Field)] = {
    use Field::{Edict as E, Float as F, Int as I, Str as S, Vector as V};
    &[
        ("classname", S),
        ("globalname", S),
        ("origin", V),
        ("oldorigin", V),
        ("velocity", V),
        ("basevelocity", V),
        ("movedir", V),
        ("angles", V),
        ("avelocity", V),
        ("punchangle", V),
        ("v_angle", V),
        ("fixangle", F),
        ("idealpitch", F),
        ("pitch_speed", F),
        ("ideal_yaw", F),
        ("yaw_speed", F),
        ("modelindex", I),
        ("model", S),
        ("viewmodel", S),
        ("weaponmodel", S),
        ("absmin", V),
        ("absmax", V),
        ("mins", V),
        ("maxs", V),
        ("size", V),
        ("ltime", F),
        ("nextthink", F),
        ("solid", I),
        ("movetype", I),
        ("skin", I),
        ("body", I),
        ("effects", I),
        ("gravity", F),
        ("friction", F),
        ("light_level", F),
        ("frame", F),
        ("scale", F),
        ("sequence", I),
        ("animtime", F),
        ("framerate", F),
        ("controller", I),
        ("blending", I),
        ("rendermode", I),
        ("renderamt", F),
        ("rendercolor", V),
        ("renderfx", I),
        ("health", F),
        ("frags", F),
        ("weapons", I),
        ("takedamage", F),
        ("deadflag", F),
        ("view_ofs", V),
        ("button", I),
        ("impulse", I),
        ("chain", E),
        ("dmg_inflictor", E),
        ("enemy", E),
        ("aiment", E),
        ("owner", E),
        ("groundentity", E),
        ("spawnflags", I),
        ("flags", F),
        ("colormap", I),
        ("team", I),
        ("max_health", F),
        ("teleport_time", F),
        ("armortype", F),
        ("armorvalue", F),
        ("waterlevel", I),
        ("watertype", I),
        ("target", S),
        ("targetname", S),
        ("netname", S),
        ("message", S),
        ("dmg_take", F),
        ("dmg_save", F),
        ("dmg", F),
        ("dmgtime", F),
        ("noise", S),
        ("noise1", S),
        ("noise2", S),
        ("noise3", S),
        ("speed", F),
        ("air_finished", F),
        ("pain_finished", F),
        ("radsuit_finished", F),
    ]
};

/// Applies `key` to edict `ent` if it names an entvars field, matched with
/// Q_stricmp and parsed by the field's type. True if it did; the class's KeyValue
/// then does not see the key.
pub(crate) fn apply(eng: &mut dyn EngineApi, ent: u16, key: &str, value: &str) -> bool {
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    let Some(&(field, ty)) = ENTVARS.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)) else {
        return false;
    };
    let parsed = match ty {
        Field::Str => Parsed::Str(alloc_string(value)),
        Field::Float => Parsed::Float(atof(value)),
        Field::Int => Parsed::Int(atoi(value)),
        Field::Vector => Parsed::Vector(string_to_vector(value)),
        Field::Edict => Parsed::Nothing,
    };
    store(v, field, parsed);
    true
}

/// Writes the parsed value into the field. A FIELD_FLOAT that the C struct holds
/// as an int (`fixangle`, `deadflag`, `flags`) gets the float's bits, as the store
/// through a `float *` does; a FIELD_INTEGER into a byte array (`controller`,
/// `blending`) writes the int's little-endian bytes from the array's start.
fn store(v: &mut EntVars, field: &str, parsed: Parsed) {
    use Parsed::{Float as F, Int as I, Str as S, Vector as V};
    match (field, parsed) {
        ("classname", S(s)) => v.classname = s,
        ("globalname", S(s)) => v.globalname = s,
        ("origin", V(x)) => v.origin = x,
        ("oldorigin", V(x)) => v.oldorigin = x,
        ("velocity", V(x)) => v.velocity = x,
        ("basevelocity", V(x)) => v.basevelocity = x,
        ("movedir", V(x)) => v.movedir = x,
        ("angles", V(x)) => v.angles = x,
        ("avelocity", V(x)) => v.avelocity = x,
        ("punchangle", V(x)) => v.punchangle = x,
        ("v_angle", V(x)) => v.v_angle = x,
        ("fixangle", F(x)) => v.fixangle = x.to_bits() as i32,
        ("idealpitch", F(x)) => v.idealpitch = x,
        ("pitch_speed", F(x)) => v.pitch_speed = x,
        ("ideal_yaw", F(x)) => v.ideal_yaw = x,
        ("yaw_speed", F(x)) => v.yaw_speed = x,
        // Tinyhlds keeps the model index in 16 bits, as the protocol sends it.
        ("modelindex", I(x)) => v.modelindex = x as u16,
        ("model", S(s)) => v.model = s,
        ("viewmodel", S(s)) => v.viewmodel = s,
        // Tinyhlds's weaponmodel is a model index, not a string, so a
        // map's weaponmodel key is handled and dropped.
        ("weaponmodel", S(_)) => {}
        ("absmin", V(x)) => v.absmin = x,
        ("absmax", V(x)) => v.absmax = x,
        ("mins", V(x)) => v.mins = x,
        ("maxs", V(x)) => v.maxs = x,
        ("size", V(x)) => v.size = x,
        ("ltime", F(x)) => v.ltime = x,
        ("nextthink", F(x)) => v.nextthink = x,
        // solid and movetype are ints in C; tinyhlds's u8 keeps the low byte.
        ("solid", I(x)) => v.solid = x as u8,
        ("movetype", I(x)) => v.movetype = x as u8,
        ("skin", I(x)) => v.skin = x,
        ("body", I(x)) => v.body = x,
        ("effects", I(x)) => v.effects = x,
        ("gravity", F(x)) => v.gravity = x,
        ("friction", F(x)) => v.friction = x,
        ("light_level", F(x)) => v.light_level = x,
        ("frame", F(x)) => v.frame = x,
        ("scale", F(x)) => v.scale = x,
        ("sequence", I(x)) => v.sequence = x,
        ("animtime", F(x)) => v.animtime = x,
        ("framerate", F(x)) => v.framerate = x,
        ("controller", I(x)) => v.controller = x.to_le_bytes(),
        // The int's last two bytes land in the padding after blending[2].
        ("blending", I(x)) => {
            let b = x.to_le_bytes();
            v.blending = [b[0], b[1]];
        }
        ("rendermode", I(x)) => v.rendermode = x,
        ("renderamt", F(x)) => v.renderamt = x,
        ("rendercolor", V(x)) => v.rendercolor = x,
        ("renderfx", I(x)) => v.renderfx = x,
        ("health", F(x)) => v.health = x,
        ("frags", F(x)) => v.frags = x,
        ("weapons", I(x)) => v.weapons = x,
        // takedamage is a float in C; tinyhlds keeps DAMAGE_NO, YES and AIM in a u8.
        ("takedamage", F(x)) => v.takedamage = x as u8,
        // deadflag is an int in C that takes the float's bits; tinyhlds's u8 keeps
        // the low byte of them.
        ("deadflag", F(x)) => v.deadflag = x.to_bits() as u8,
        ("view_ofs", V(x)) => v.view_ofs = x,
        ("button", I(x)) => v.button = x,
        ("impulse", I(x)) => v.impulse = x,
        ("spawnflags", I(x)) => v.spawnflags = x,
        ("flags", F(x)) => v.flags = x.to_bits(),
        ("colormap", I(x)) => v.colormap = x,
        ("team", I(x)) => v.team = x,
        ("max_health", F(x)) => v.max_health = x,
        ("teleport_time", F(x)) => v.teleport_time = x,
        ("armortype", F(x)) => v.armortype = x,
        ("armorvalue", F(x)) => v.armorvalue = x,
        ("waterlevel", I(x)) => v.waterlevel = x,
        ("watertype", I(x)) => v.watertype = x,
        ("target", S(s)) => v.target = s,
        ("targetname", S(s)) => v.targetname = s,
        ("netname", S(s)) => v.netname = s,
        ("message", S(s)) => v.message = s,
        ("dmg_take", F(x)) => v.dmg_take = x,
        ("dmg_save", F(x)) => v.dmg_save = x,
        ("dmg", F(x)) => v.dmg = x,
        ("dmgtime", F(x)) => v.dmgtime = x,
        ("noise", S(s)) => v.noise = s,
        ("noise1", S(s)) => v.noise1 = s,
        ("noise2", S(s)) => v.noise2 = s,
        ("noise3", S(s)) => v.noise3 = s,
        ("speed", F(x)) => v.speed = x,
        ("air_finished", F(x)) => v.air_finished = x,
        ("pain_finished", F(x)) => v.pain_finished = x,
        ("radsuit_finished", F(x)) => v.radsuit_finished = x,
        // chain, dmg_inflictor, enemy, aiment, owner, groundentity.
        (_, Parsed::Nothing) => {}
        (field, _) => unreachable!("entvars field {field} parsed as another type"),
    }
}

/// Whether `key` names an entvars field. The match is case-insensitive, as
/// Q_stricmp in EntvarsKeyvalue is.
pub(crate) fn is_entvars_key(key: &str) -> bool {
    ENTVARS.iter().any(|(k, _)| k.eq_ignore_ascii_case(key))
}

/// Each component is atof from the start of its word, the words split at single
/// spaces in the first 127 bytes; components past the string's end are 0. So
/// "1  2 3" (two spaces) reads (1, 2, 2), and "1 2" reads (1, 2, 0).
pub fn string_to_vector(value: &str) -> [f32; 3] {
    // Q_strlcpy into char tempString[128].
    let b = &*gs_proto::text::cut(value, 127).raw().into_owned();
    let mut out = [0.0f32; 3];
    let mut pstr = 0;
    let mut front = 0;
    for slot in &mut out {
        *slot = atof(&b[front..]);
        while pstr < b.len() && b[pstr] != b' ' {
            pstr += 1;
        }
        if pstr >= b.len() {
            break;
        }
        pstr += 1;
        front = pstr;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atof_without_digits_is_positive_zero_and_a_zero_hex_mantissa_is_zero() {
        // glibc: atof("-") and atof("-x") are +0.0, atof("-0") and atof("-0x") are -0.0,
        // atof("0x0p1024") is 0.
        for s in ["-", "- 1", "-x", "+", ""] {
            assert_eq!(atof(s).to_bits(), 0, "{s:?}");
        }
        for s in ["-0", "-0x"] {
            assert_eq!(atof(s).to_bits(), (-0.0f32).to_bits(), "{s:?}");
        }
        assert_eq!(atof("0x0p1024").to_bits(), 0);
    }

    fn applied(pairs: &[(&str, &str)]) -> EntVars {
        let mut eng = crate::double::Double::new(2);
        for (k, v) in pairs {
            assert!(apply(&mut eng, 1, k, v), "{k} is an entvars key");
        }
        eng.ent(1).expect("edict 1").clone()
    }

    #[test]
    fn targetname_and_target_are_set_as_strings() {
        let v = applied(&[("targetname", "door1"), ("target", "door1_relay")]);
        assert_eq!(v.targetname, "door1");
        assert_eq!(v.target, "door1_relay");
    }

    #[test]
    fn speed_health_and_gravity_reach_entvars_as_atof_reads_them() {
        let v = applied(&[
            ("speed", " 150.5abc"),
            ("health", "-3e1"),
            ("gravity", "x0.5"),
        ]);
        assert_eq!(v.speed, 150.5);
        assert_eq!(v.health, -30.0);
        assert_eq!(v.gravity, 0.0);
        // Q_stricmp matches the key whatever its case.
        assert_eq!(applied(&[("SPEED", "40")]).speed, 40.0);
    }

    #[test]
    fn a_vector_key_reads_as_util_string_to_vector_does() {
        assert_eq!(
            applied(&[("rendercolor", "255 128 64")]).rendercolor,
            [255.0, 128.0, 64.0]
        );
        // Two spaces: the second word starts at the second space, the third at "2".
        assert_eq!(applied(&[("movedir", "1  2 3")]).movedir, [1.0, 2.0, 2.0]);
        assert_eq!(applied(&[("movedir", "1 2")]).movedir, [1.0, 2.0, 0.0]);
        assert_eq!(
            applied(&[("movedir", "x 7q 1e400")]).movedir,
            [0.0, 7.0, f32::INFINITY]
        );
        assert_eq!(applied(&[("movedir", "")]).movedir, [0.0, 0.0, 0.0]);
        // Only a space splits the words; atof skips the tab but stops at the next one.
        assert_eq!(
            applied(&[("origin", "\t-8\t16 4")]).origin,
            [-8.0, 4.0, 0.0]
        );
    }

    #[test]
    fn integer_keys_read_as_atoi_and_saturate() {
        let v = applied(&[
            ("spawnflags", " 12abc"),
            ("skin", "-99999999999"),
            ("body", "3.9"),
        ]);
        assert_eq!(v.spawnflags, 12);
        assert_eq!(v.skin, i32::MIN);
        assert_eq!(v.body, 3);
        assert_eq!(applied(&[("controller", "258")]).controller, [2, 1, 0, 0]);
    }

    #[test]
    fn float_keys_into_int_fields_store_the_float_bits() {
        let v = applied(&[("flags", "1"), ("fixangle", "1")]);
        assert_eq!(v.flags, 1.0f32.to_bits());
        assert_eq!(v.fixangle, 1.0f32.to_bits() as i32);
    }

    #[test]
    fn an_edict_key_is_handled_and_writes_nothing() {
        let v = applied(&[("owner", "1"), ("enemy", "2")]);
        assert_eq!(v.owner, None);
    }

    #[test]
    fn strings_keep_ed_new_string_escapes() {
        let v = applied(&[("message", "a\\nb\\tc\\"), ("netname", "plain")]);
        assert_eq!(v.message, "a\nb\\tc\\");
        assert_eq!(v.netname, "plain");
    }

    #[test]
    fn atoi_and_atof_read_the_leading_number() {
        assert_eq!(atoi("-16"), -16);
        assert_eq!(atoi("12abc"), 12);
        assert_eq!(atoi("abc"), 0);
        assert_eq!(atoi("+7"), 7);
        assert_eq!(atoi("4294967296"), i32::MAX);
        assert_eq!(atof("-60"), -60.0);
        assert_eq!(atof(" 0.5 x"), 0.5);
        assert_eq!(atof("1e"), 1.0);
        assert_eq!(atof(".5"), 0.5);
        assert_eq!(atof("."), 0.0);
        assert_eq!(atof("0x1.8p1"), 3.0);
        assert_eq!(atof("0x"), 0.0);
        assert_eq!(atof("-inf"), f32::NEG_INFINITY);
        assert!(atof("nan").is_nan());
        // The double rounds to the float once: 0.1 is the f32 nearest the f64 0.1.
        assert_eq!(atof("0.1"), 0.1f64 as f32);
    }
}
