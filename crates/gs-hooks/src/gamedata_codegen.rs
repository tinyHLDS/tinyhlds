//! Generates the rows of [`gs_hooks::gamedata`] from `gamedata.toml`, and fails the
//! build on a row that does not fit its type.

use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Doc {
    player: Vec<DataRow>,
    weapon: Vec<DataRow>,
    rules: Vec<DataRow>,
    entity: Vec<Row>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DataRow {
    name: String,
    #[serde(rename = "type")]
    ty: String,
    field: Option<String>,
    get: Option<String>,
    ro: Option<String>,
    min: Option<f64>,
    max: Option<f64>,
}

/// The kind of a row of the player, weapon and rules groups.
fn data_kind(r: &DataRow) -> Result<&'static str, String> {
    let kind = match r.ty.as_str() {
        "num" => "Num",
        "int" => "Int",
        "bool" => "Bool",
        "ent" => "Ent",
        "text" => "Text",
        // The snapshot holds one word a row.
        other => return Err(format!("{}: there is no type {other}", r.name)),
    };
    let ranged = r.min.is_some() && r.max.is_some();
    match (kind, r.ro.is_some(), ranged) {
        ("Num" | "Int", false, false) => Err(format!("{}: a range is needed", r.name)),
        ("Ent", false, _) => Err(format!("{}: read only is needed", r.name)),
        ("Bool", _, true) => Err(format!("{}: a bool has no range", r.name)),
        ("Text", false, _) => Err(format!("{}: read only is needed", r.name)),
        _ => Ok(kind),
    }
}

/// The code of gs-cstrike: the copy of each group into its values, and the store of a
/// written value into the game's field. The rows with `get` and no `ro` have no store
/// arm; the caller stores them by name.
#[allow(dead_code)] // Each build script uses one of the two generators.
pub fn generate_game(text: &str) -> Result<String, String> {
    let doc: Doc = toml::from_str(text).map_err(|e| format!("gamedata.toml: {e}"))?;
    let groups = [
        (
            "player",
            &doc.player,
            "p: &Player, ammo: &[i32; 14], texts: &mut Vec<String>",
            "p: &mut Player",
            "p",
        ),
        (
            "weapon",
            &doc.weapon,
            "w: &Weapon, info: &ItemInfo",
            "w: &mut Weapon",
            "w",
        ),
        (
            "rules",
            &doc.rules,
            "r: &Rules, s: &GameState, eng: &dyn EngineApi",
            "r: &mut Rules",
            "r",
        ),
    ];
    let mut out = String::new();
    for (group, rows, read, write, var) in groups {
        let (mut copy, mut store) = (String::new(), String::new());
        let mut texts = 0;
        for (i, r) in rows.iter().enumerate() {
            let kind = data_kind(r)?;
            let field = r.field.as_deref().unwrap_or(&r.name);
            if kind == "Text" {
                let (Some(get), "player") = (&r.get, group) else {
                    return Err(format!("{}: a text is a player row with `get`", r.name));
                };
                // The word of a text row is its place among the texts.
                copy.push_str(&format!(
                    "text(texts, {texts}, {get});\nout[{i}] = {texts};\n"
                ));
                texts += 1;
                continue;
            }
            match &r.get {
                Some(get) => copy.push_str(&format!("Cell::cell(&({get}), &mut out[{i}]);\n")),
                None => {
                    copy.push_str(&format!("Cell::cell(&{var}.{field}, &mut out[{i}]);\n"));
                    if r.ro.is_none() {
                        store.push_str(&format!("{i} => Store::store(&mut {var}.{field}, x),\n"));
                    }
                }
            }
        }
        out.push_str(&format!(
            "#[allow(clippy::unnecessary_cast)]\n\
             pub(crate) fn copy_{group}({read}, out: &mut [u32]) {{\n{copy}}}\n\
             fn store_{group}({write}, i: usize, x: &Value) {{\n\
             match i {{\n{store}_ => {{}}\n}}\n}}\n"
        ));
    }
    Ok(out)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    name: String,
    #[serde(rename = "type")]
    ty: String,
    field: Option<String>,
    ro: Option<String>,
    min: Option<f64>,
    max: Option<f64>,
    mask: Option<i64>,
    rule: Option<String>,
}

fn pascal(s: &str) -> String {
    s.split('_')
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(first) => first.to_ascii_uppercase().to_string() + c.as_str(),
                None => String::new(),
            }
        })
        .collect()
}

/// The Rust source of `FIELDS`, the three other groups, `find` and the typed accessors.
#[allow(dead_code)] // Each build script uses one of the two generators.
pub fn generate(text: &str) -> Result<String, String> {
    let doc: Doc = toml::from_str(text).map_err(|e| format!("gamedata.toml: {e}"))?;
    let (mut rows, mut arms, mut typed) = (String::new(), String::new(), String::new());
    let mut seen = std::collections::HashSet::new();
    for (id, r) in doc.entity.iter().enumerate() {
        let name = &r.name;
        if !seen.insert(name) {
            return Err(format!("{name}: a second row"));
        }
        let place = format!("v.{}", r.field.as_deref().unwrap_or(name));
        let (kind, rust) = match r.ty.as_str() {
            "num" => ("Num", "f32"),
            "int" => ("Int", "i32"),
            "vec3" => ("Vec3", "[f32; 3]"),
            "text" => ("Text", "String"),
            "ent" => ("Ent", "Option<u16>"),
            other => return Err(format!("{name}: there is no type {other}")),
        };
        if (r.min.is_some() || r.max.is_some()) && !matches!(kind, "Num" | "Int" | "Vec3") {
            return Err(format!("{name}: a range needs a number"));
        }
        if r.mask.is_some() && kind != "Int" {
            return Err(format!("{name}: a mask needs an int"));
        }
        let rule = r.rule.as_deref().map_or("None".to_string(), pascal);
        let (get, put) = match kind {
            "Text" => (
                format!("Value::Text({place}.clone())"),
                format!("if let Value::Text(x) = x {{ {place} = x }}"),
            ),
            "Ent" => (
                format!("Value::Int({place}.map_or(-1, i32::from))"),
                format!("if let Value::Int(x) = x {{ {place} = u16::try_from(x).ok() }}"),
            ),
            "Int" => (
                format!("Value::Int({place}.to_int())"),
                format!("if let Value::Int(x) = x {{ IntField::put(&mut {place}, x) }}"),
            ),
            _ => (
                format!("Value::{kind}({place})"),
                format!("if let Value::{kind}(x) = x {{ {place} = x }}"),
            ),
        };
        let text = match kind {
            "Text" => format!("|v| Some(&{place})"),
            _ => "|_| None".to_string(),
        };
        let number = |n: Option<f64>, or: &str| n.map_or(or.to_string(), |n| format!("{n:?}"));
        rows.push_str(&format!(
            "Field {{ name: {name:?}, kind: Kind::{kind}, read_only: {:?}, min: {}, max: {}, \
             mask: {:?}, rule: Rule::{rule}, get: |v| {get}, text: {text}, \
             put: |v, x| {put} }},\n",
            r.ro,
            number(r.min, "-MAX_NUMBER"),
            number(r.max, "MAX_NUMBER"),
            r.mask.map(|m| m as i32),
        ));
        arms.push_str(&format!("{name:?} => {id},\n"));

        let read = match kind {
            "Num" => "Value::Num(x) => Ok(x)",
            "Int" => "Value::Int(x) => Ok(x)",
            "Vec3" => "Value::Vec3(x) => Ok(x)",
            "Text" => "Value::Text(x) => Ok(x)",
            _ => "Value::Int(x) => Ok(u16::try_from(x).ok())",
        };
        typed.push_str(&format!(
            "/// The `{name}` of entity `e`.\n\
             pub fn {name}(eng: &dyn EngineApi, e: u16) -> Result<{rust}, String> {{\n\
             match get(eng, e, {id})? {{ {read}, _ => Err(wrong_type({id})) }}\n}}\n"
        ));
        if r.ro.is_none() {
            let (arg, value) = match kind {
                "Text" => ("&str", "Value::Text(x.to_string())"),
                "Ent" => (rust, "Value::Int(x.map_or(-1, i32::from))"),
                "Num" => (rust, "Value::Num(x)"),
                "Int" => (rust, "Value::Int(x)"),
                _ => (rust, "Value::Vec3(x)"),
            };
            // A write of a score is told to the clients by an action the caller runs.
            let (ret, end) = match rule.as_str() {
                "Score" => ("Option<Action>", ""),
                _ => ("()", ".map(drop)"),
            };
            typed.push_str(&format!(
                "/// Writes the `{name}` of entity `e`.\n\
                 pub fn set_{name}(eng: &mut dyn EngineApi, e: u16, x: {arg}) \
                 -> Result<{ret}, String> {{\nset(eng, e, {id}, {value}){end}\n}}\n"
            ));
        }
    }
    let mut groups = String::new();
    for (group, base, list) in [
        ("PLAYER", "PLAYER_BASE", &doc.player),
        ("WEAPON", "WEAPON_BASE", &doc.weapon),
        ("RULES", "0", &doc.rules),
    ] {
        let mut names = std::collections::HashSet::new();
        let mut rows = String::new();
        for (i, r) in list.iter().enumerate() {
            let kind = data_kind(r)?;
            let name = &r.name;
            // hl.get takes a name of an entity, a player or a weapon.
            let new = match group {
                "RULES" => names.insert(name),
                _ => seen.insert(name),
            };
            if !new {
                return Err(format!("{name}: a second row"));
            }
            let (min, max) = match kind {
                "Bool" => (0.0, 1.0),
                _ => (r.min.unwrap_or(0.0), r.max.unwrap_or(0.0)),
            };
            rows.push_str(&format!(
                "Data {{ name: {name:?}, kind: Kind::{}, read_only: {:?}, min: {min:?}, \
                 max: {max:?} }},\n",
                if kind == "Bool" { "Int" } else { kind },
                r.ro,
            ));
            if group != "RULES" {
                let id = match i {
                    0 => base.to_string(),
                    _ => format!("{base} + {i}"),
                };
                arms.push_str(&format!("{name:?} => {id},\n"));
            }
        }
        groups.push_str(&format!(
            "/// The rows of this group, by their place in gamedata.toml.\n\
             pub static {group}: [Data; {n}] = [\n{rows}];\n",
            n = list.len(),
        ));
        if group == "RULES" {
            let arms: String = (list.iter().enumerate())
                .map(|(i, r)| format!("{:?} => {i},\n", r.name))
                .collect();
            groups.push_str(&format!(
                "/// The id of the value of the rules `name`.\n\
                 pub fn find_rule(name: &str) -> Option<usize> {{\n\
                 Some(match name {{\n{arms}_ => return None,\n}})\n}}\n"
            ));
        }
    }
    Ok(format!(
        "{groups}/// Every field, by id.\npub static FIELDS: [Field; {n}] = [\n{rows}];\n\n\
         /// The id of the field `name`.\npub fn find(name: &str) -> Option<usize> {{\n\
         Some(match name {{\n{arms}_ => return None,\n}})\n}}\n\n\
         /// One typed read, and write where allowed, for each field.\n\
         pub mod entity {{\nuse super::*;\n{typed}}}\n",
        n = doc.entity.len(),
    ))
}
