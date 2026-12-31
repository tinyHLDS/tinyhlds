//! Phrases: `lang/<code>.toml`, one folder shared by all plugins and one per plugin.

use std::collections::BTreeMap;
use std::path::Path;

use gs_hooks::surface::EngineApi;

use crate::cfg::{self, Val};
use crate::manager::Addon;

/// The files of one `lang` folder.
const MAX_FILES: usize = 64;

/// By language code, the texts by key.
pub(crate) type Phrases = BTreeMap<String, BTreeMap<String, String>>;

/// Adds the files of `dir` to `into`; a later folder wins. Errors are lines to log.
pub(crate) fn read(dir: &Path, into: &mut Phrases) -> Vec<String> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml") && p.is_file())
        .collect();
    files.sort();
    files.truncate(MAX_FILES);
    let mut errors = Vec::new();
    for path in files {
        let code = path.file_stem().and_then(|s| s.to_str());
        let Some(code) = code.map(str::to_ascii_lowercase) else {
            continue;
        };
        match cfg::read_text(&path).and_then(|t| t.map(|t| cfg::parse(&t)).transpose()) {
            Ok(Some(doc)) => {
                let texts = into.entry(code).or_default();
                for (key, item) in doc {
                    if let Val::Str(text) = item.value {
                        texts.insert(key, text);
                    }
                }
            }
            Ok(None) => {}
            Err(e) => errors.push(format!("{}: {e}", path.display())),
        }
    }
    errors
}

/// The server's own text `key` in the language of `player`, with `arg` for `{1}`.
pub(crate) fn server_text(
    addon: &Addon,
    eng: &mut dyn EngineApi,
    player: u16,
    key: &str,
    default: &str,
    arg: &str,
) -> String {
    let doc = addon.doc("configs/th.toml");
    let server = match doc.as_ref().and_then(|d| d.get("language")) {
        Some(cfg::Item {
            value: Val::Str(code),
            ..
        }) => code.to_ascii_lowercase(),
        _ => "en".to_string(),
    };
    let own = match player {
        0 => String::new(),
        p => eng.info_key_value(p, "lang").to_ascii_lowercase(),
    };
    let text = addon.phrase(&[&own, &server, "en"], key);
    let text = text.unwrap_or_else(|| default.to_string());
    let arg: String = arg.chars().filter(|c| !c.is_control()).collect();
    text.replace("{1}", &arg)
}
