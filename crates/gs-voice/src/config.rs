//! `addons/th/configs/voice.toml`.

use crate::Kind;

/// The file as shipped, with every setting at its default.
pub const SHIPPED: &str = include_str!("../../../plugins/th/configs/voice.toml");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    pub enabled: bool,
    /// What a client is taken to understand until it says otherwise.
    pub default_codec: Kind,
    /// What an HLTV proxy gets.
    pub hltv_codec: Kind,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            default_codec: Kind::Speex,
            hltv_codec: Kind::Opus,
        }
    }
}

impl Config {
    /// Reads the text of the file. What is wrong in it keeps its default and gives one line
    /// for the console.
    pub fn parse(text: &str) -> (Self, Vec<String>) {
        let mut config = Self::default();
        let table = match text.parse::<toml::Table>() {
            Ok(table) => table,
            Err(error) => {
                let line = error
                    .span()
                    .map_or(1, |s| text[..s.start].matches('\n').count() + 1);
                let why = error.message().lines().next().unwrap_or_default();
                return (config, vec![format!("voice.toml: line {line}: {why}")]);
            }
        };
        let mut wrong = Vec::new();
        for (key, value) in &table {
            let codec = match value.as_str() {
                Some("speex") => Some(Kind::Speex),
                Some("opus") => Some(Kind::Opus),
                _ => None,
            };
            let ok = match key.as_str() {
                "enabled" => value.as_bool().map(|v| config.enabled = v).is_some(),
                "default_codec" => codec.map(|v| config.default_codec = v).is_some(),
                "hltv_codec" => codec.map(|v| config.hltv_codec = v).is_some(),
                _ => {
                    wrong.push(format!("voice.toml: {key:?}: no such setting"));
                    continue;
                }
            };
            if !ok {
                let want = if key == "enabled" {
                    "true or false"
                } else {
                    "\"speex\" or \"opus\""
                };
                wrong.push(format!(
                    "voice.toml: {key}: must be {want}, using the default"
                ));
            }
        }
        (config, wrong)
    }
}
