//! Generates the C ABI's hook ids and header text from hooks.toml.
//!
//! A `[[hook]]` with `c_id = N` gets a hook id and a handler typedef. A hook
//! without one is listed in the header as left out of ABI v1, with the reason.
//! The output goes to OUT_DIR. Nothing here writes into the source tree: the
//! committed `include/tinyhlds_plugin.h` is checked by the test in `src/lib.rs`.

use std::collections::BTreeMap;
use std::{env, fs, path::PathBuf};

use serde::Deserialize;

#[derive(Deserialize)]
struct Doc {
    #[serde(default)]
    hook: Vec<Hook>,
}

#[derive(Deserialize)]
struct Hook {
    owner: String,
    method: String,
    #[serde(default)]
    args: Vec<(String, String)>,
    #[serde(default = "unit")]
    ret: String,
    #[serde(default)]
    c_id: Option<u32>,
}

fn unit() -> String {
    "()".to_string()
}

/// The C type of a hook argument, or None when ABI v1 has no form for it.
fn c_type(ty: &str) -> Option<&'static str> {
    Some(match ty {
        "u8" => "uint8_t",
        "u16" => "uint16_t",
        "u32" => "uint32_t",
        "i32" => "int32_t",
        "f32" => "float",
        "bool" => "bool",
        "&str" => "ThStr",
        _ => return None,
    })
}

/// Whether the hook's arguments and return map to C.
fn maps(h: &Hook) -> bool {
    matches!(h.ret.as_str(), "()" | "bool" | "u32")
        && h.args.iter().all(|(_, ty)| c_type(ty).is_some())
}

/// `start_frame` to `StartFrame`.
fn pascal(snake: &str) -> String {
    snake
        .split('_')
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(first) => first.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect()
}

fn generate(text: &str, template: &str) -> Result<(String, String), String> {
    let doc: Doc = toml::from_str(text).map_err(|e| format!("hooks.toml: {e}"))?;
    let mut with_id: Vec<(u32, &Hook)> = Vec::new();
    let mut seen: BTreeMap<u32, &str> = BTreeMap::new();
    let mut left_out: Vec<String> = Vec::new();
    for h in &doc.hook {
        let name = format!("{}.{}", h.owner, h.method);
        match h.c_id {
            Some(id) => {
                if h.owner != "GameDll" {
                    return Err(format!("{name}: c_id is only for GameDll hooks"));
                }
                if !maps(h) {
                    return Err(format!(
                        "{name}: c_id, but its args or return have no C form"
                    ));
                }
                if let Some(other) = seen.insert(id, &h.method) {
                    return Err(format!("c_id {id} is used by {other} and {name}"));
                }
                with_id.push((id, h));
            }
            None => {
                let why = if h.owner == "Engine" {
                    "engine-owned"
                } else if h.owner == "Combat" {
                    "Rust and Lua plugins only"
                } else if !maps(h) {
                    "args or return have no C form"
                } else {
                    "not exposed by gs-mod's Registrar"
                };
                left_out.push(format!("{name} ({why})"));
            }
        }
    }
    with_id.sort_by_key(|(id, _)| *id);

    let mut ids_rs = String::new();
    let mut defines = String::new();
    let mut handlers = String::new();
    for (id, h) in &with_id {
        let upper = h.method.to_uppercase();
        ids_rs.push_str(&format!("pub const HOOK_{upper}: u32 = {id};\n"));
        defines.push_str(&format!("#define TH_HOOK_{upper} {id}u\n"));
        let mut params = vec!["void *user".to_string(), "ThEng *eng".to_string()];
        for (arg, ty) in &h.args {
            params.push(format!("{} {arg}", c_type(ty).unwrap_or("void")));
        }
        params.push("ThValue prev".to_string());
        handlers.push_str(&format!(
            "typedef ThStatus (*ThHandler_{})({});\n",
            pascal(&h.method),
            params.join(", ")
        ));
    }
    let mut comment = String::from("/* Hooks not in ABI v1, and why:\n");
    for line in &left_out {
        comment.push_str(&format!(" *   {line}\n"));
    }
    comment.push_str(" */");
    handlers = format!("{comment}\n{}", handlers.trim_end());
    let header = template
        .replace("@HOOK_IDS@", defines.trim_end())
        .replace("@HANDLERS@", &handlers);
    Ok((ids_rs, header))
}

/// The `TH_DATA_*` and `TH_RULE_*` ids: the rows of gamedata.toml, by their place.
fn data_ids(text: &str) -> Result<(String, String), String> {
    #[derive(Deserialize)]
    struct Rows {
        entity: Vec<Row>,
        player: Vec<Row>,
        weapon: Vec<Row>,
        rules: Vec<Row>,
    }
    #[derive(Deserialize)]
    struct Row {
        name: String,
    }
    let rows: Rows = toml::from_str(text).map_err(|e| format!("gamedata.toml: {e}"))?;
    let (mut rs, mut h) = (String::new(), String::new());
    // The bases are those of gs_hooks::gamedata.
    let groups = [
        ("DATA", 0, &rows.entity),
        ("DATA", 1000, &rows.player),
        ("DATA", 2000, &rows.weapon),
        ("RULE", 0, &rows.rules),
    ];
    for (prefix, base, rows) in groups {
        for (i, row) in rows.iter().enumerate() {
            let (upper, id) = (row.name.to_uppercase(), base + i);
            rs.push_str(&format!("pub const {prefix}_{upper}: u32 = {id};\n"));
            h.push_str(&format!("#define TH_{prefix}_{upper} {id}u\n"));
        }
    }
    Ok((rs, h))
}

fn main() {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    let toml_path = root.join("hooks.toml");
    println!("cargo:rerun-if-changed={}", toml_path.display());
    println!("cargo:rerun-if-changed=src/header.h.in");
    let text = fs::read_to_string(&toml_path)
        .unwrap_or_else(|e| panic!("read {}: {e}", toml_path.display()));
    let template = fs::read_to_string("src/header.h.in").expect("read src/header.h.in");
    let (ids_rs, header) = match generate(&text, &template) {
        Ok(out) => out,
        Err(e) => panic!("plugin ABI generation failed:\n{e}"),
    };
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let data_path = root.join("gamedata.toml");
    println!("cargo:rerun-if-changed={}", data_path.display());
    let data = fs::read_to_string(&data_path)
        .unwrap_or_else(|e| panic!("read {}: {e}", data_path.display()));
    let (data_rs, data_h) = data_ids(&data).unwrap_or_else(|e| panic!("{e}"));
    let header = header.replace("@DATA_IDS@", data_h.trim_end());
    fs::write(out_dir.join("data_ids.rs"), data_rs).expect("write data_ids.rs");
    fs::write(out_dir.join("hook_ids.rs"), ids_rs).expect("write hook_ids.rs");
    fs::write(out_dir.join("tinyhlds_plugin.h"), header).expect("write tinyhlds_plugin.h");
}
