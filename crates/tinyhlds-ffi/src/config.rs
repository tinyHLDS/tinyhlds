//! The JSON config of `tinyhlds_start`. Parsed by hand: the one shape is small, and the
//! crate keeps no dependencies.
//!
//! `{"game": DIR, "map": NAME, "port": N, "maxplayers": N, "cvars": {NAME: VALUE}}`
//! - `game` and `map` are required.
//! - `port` (0..=65535, default 27015) becomes `Options::port`.
//! - `maxplayers` (1..=32, default 32) and `map` become the `map` and `maxplayers` pairs
//!   in `Options::cvars`, followed by the `cvars` pairs in document order.
//! - Other top-level keys are ignored and returned in `Parsed::unknown` for the caller to log.

use std::path::PathBuf;

use tinyhlds::Options;

const DEFAULT_PORT: u16 = 27015;
const DEFAULT_MAXPLAYERS: i64 = 32;
const MAX_DEPTH: usize = 32;

#[derive(Debug, PartialEq)]
enum Value {
    Null,
    Bool(bool),
    /// The number's text, as written.
    Number(String),
    Str(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}

/// A config after parsing. `unknown` names the top-level keys that were ignored.
#[derive(Debug)]
pub struct Parsed {
    pub options: Options,
    pub unknown: Vec<String>,
}

/// Parses the config text and maps it onto `Options`.
pub fn parse(text: &str) -> Result<Parsed, String> {
    let mut p = Parser {
        // lossy: the JSON of the embedder is UTF-8
        s: text.as_bytes(),
        i: 0,
    };
    let top = p.value(0)?;
    p.skip_ws();
    if p.i != p.s.len() {
        return Err(format!("trailing data at byte {}", p.i));
    }
    match top {
        Value::Object(fields) => map_fields(fields),
        _ => Err("the config must be a JSON object".into()),
    }
}

fn map_fields(fields: Vec<(String, Value)>) -> Result<Parsed, String> {
    let mut game = None;
    let mut map = None;
    let mut port = DEFAULT_PORT;
    let mut maxplayers = DEFAULT_MAXPLAYERS;
    let mut cvars = Vec::new();
    let mut unknown = Vec::new();
    for (key, value) in fields {
        match key.as_str() {
            "game" => game = Some(string_field(&key, value)?),
            "map" => map = Some(string_field(&key, value)?),
            "port" => port = integer_field(&key, &value, 0, 65535)? as u16,
            "maxplayers" => maxplayers = integer_field(&key, &value, 1, 32)?,
            "cvars" => cvars = cvar_pairs(value)?,
            _ => unknown.push(key),
        }
    }
    let game = game.ok_or("\"game\" is required")?;
    let map = map.ok_or("\"map\" is required")?;
    let mut pairs = vec![
        ("map".to_string(), map),
        ("maxplayers".to_string(), maxplayers.to_string()),
    ];
    pairs.extend(cvars);
    Ok(Parsed {
        options: Options {
            game: Some(PathBuf::from(game)),
            port: Some(port),
            cvars: pairs,
            ..Options::default()
        },
        unknown,
    })
}

fn string_field(key: &str, value: Value) -> Result<String, String> {
    match value {
        Value::Str(s) => Ok(s),
        _ => Err(format!("\"{key}\" must be a string")),
    }
}

fn integer_field(key: &str, value: &Value, lo: i64, hi: i64) -> Result<i64, String> {
    if let Value::Number(text) = value {
        if let Ok(n) = text.parse::<i64>() {
            if (lo..=hi).contains(&n) {
                return Ok(n);
            }
        }
    }
    Err(format!("\"{key}\" must be an integer in {lo}..={hi}"))
}

fn cvar_pairs(value: Value) -> Result<Vec<(String, String)>, String> {
    let Value::Object(fields) = value else {
        return Err("\"cvars\" must be an object".into());
    };
    let mut pairs = Vec::with_capacity(fields.len());
    for (name, value) in fields {
        if name == "map" || name == "maxplayers" {
            return Err(format!(
                "\"{name}\" is set by its own key, not in \"cvars\""
            ));
        }
        let text = match value {
            Value::Str(s) => s,
            Value::Number(n) => n,
            Value::Bool(b) => if b { "1" } else { "0" }.to_string(),
            _ => return Err(format!("cvar \"{name}\" must be a string, number or bool")),
        };
        pairs.push((name, text));
    }
    Ok(pairs)
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn skip_ws(&mut self) {
        while matches!(self.s.get(self.i), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.i += 1;
        }
    }

    fn err<T>(&self, what: &str) -> Result<T, String> {
        Err(format!("{what} at byte {}", self.i))
    }

    fn value(&mut self, depth: usize) -> Result<Value, String> {
        if depth > MAX_DEPTH {
            return self.err("nesting too deep");
        }
        self.skip_ws();
        match self.s.get(self.i) {
            Some(b'{') => self.object(depth),
            Some(b'[') => self.array(depth),
            Some(b'"') => self.string().map(Value::Str),
            Some(b't') => self.literal("true", Value::Bool(true)),
            Some(b'f') => self.literal("false", Value::Bool(false)),
            Some(b'n') => self.literal("null", Value::Null),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => self.err("unexpected byte"),
        }
    }

    fn literal(&mut self, word: &str, value: Value) -> Result<Value, String> {
        // lossy: a keyword
        if self.s[self.i..].starts_with(word.as_bytes()) {
            self.i += word.len();
            Ok(value)
        } else {
            self.err("bad literal")
        }
    }

    fn number(&mut self) -> Result<Value, String> {
        let start = self.i;
        if self.s.get(self.i) == Some(&b'-') {
            self.i += 1;
        }
        let digits = |p: &mut Self| {
            let from = p.i;
            while matches!(p.s.get(p.i), Some(b'0'..=b'9')) {
                p.i += 1;
            }
            p.i > from
        };
        if !digits(self) {
            return self.err("bad number");
        }
        if self.s.get(self.i) == Some(&b'.') {
            self.i += 1;
            if !digits(self) {
                return self.err("bad number");
            }
        }
        if matches!(self.s.get(self.i), Some(b'e' | b'E')) {
            self.i += 1;
            if matches!(self.s.get(self.i), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if !digits(self) {
                return self.err("bad number");
            }
        }
        // The bytes are ASCII digits, signs and punctuation, so this is valid UTF-8.
        // lossy: only the ASCII bytes of a number
        let text = String::from_utf8_lossy(&self.s[start..self.i]).into_owned();
        Ok(Value::Number(text))
    }

    fn string(&mut self) -> Result<String, String> {
        self.i += 1; // the opening quote
        let mut out: Vec<u8> = Vec::new();
        loop {
            let Some(&b) = self.s.get(self.i) else {
                return self.err("unterminated string");
            };
            self.i += 1;
            match b {
                b'"' => break,
                b'\\' => {
                    let Some(&e) = self.s.get(self.i) else {
                        return self.err("unterminated escape");
                    };
                    self.i += 1;
                    let c = match e {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => self.unicode_escape()?,
                        _ => return self.err("bad escape"),
                    };
                    let mut buf = [0u8; 4];
                    // lossy: one character of the JSON
                    out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                }
                0..=0x1f => return self.err("control character in string"),
                _ => out.push(b),
            }
        }
        // The input is a &str and escapes are encoded above, so this is valid UTF-8.
        String::from_utf8(out).map_err(|_| "invalid UTF-8 in string".to_string())
    }

    /// Reads the four hex digits after `\u`, and the low half of a surrogate pair.
    fn unicode_escape(&mut self) -> Result<char, String> {
        let high = self.hex4()?;
        let code = if (0xd800..0xdc00).contains(&high) {
            if self.s.get(self.i..self.i + 2) != Some(b"\\u") {
                return self.err("lone surrogate");
            }
            self.i += 2;
            let low = self.hex4()?;
            if !(0xdc00..0xe000).contains(&low) {
                return self.err("lone surrogate");
            }
            0x10000 + ((high - 0xd800) << 10) + (low - 0xdc00)
        } else {
            high
        };
        char::from_u32(code).map_or_else(|| self.err("bad code point"), Ok)
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let mut v = 0u32;
        for _ in 0..4 {
            let digit = self.s.get(self.i).and_then(|&b| (b as char).to_digit(16));
            let Some(d) = digit else {
                return self.err("bad \\u escape");
            };
            v = v * 16 + d;
            self.i += 1;
        }
        Ok(v)
    }

    fn array(&mut self, depth: usize) -> Result<Value, String> {
        self.i += 1;
        let mut items = Vec::new();
        self.skip_ws();
        if self.s.get(self.i) == Some(&b']') {
            self.i += 1;
            return Ok(Value::Array(items));
        }
        loop {
            items.push(self.value(depth + 1)?);
            self.skip_ws();
            match self.s.get(self.i) {
                Some(b',') => self.i += 1,
                Some(b']') => {
                    self.i += 1;
                    return Ok(Value::Array(items));
                }
                _ => return self.err("expected , or ]"),
            }
        }
    }

    fn object(&mut self, depth: usize) -> Result<Value, String> {
        self.i += 1;
        let mut fields = Vec::new();
        self.skip_ws();
        if self.s.get(self.i) == Some(&b'}') {
            self.i += 1;
            return Ok(Value::Object(fields));
        }
        loop {
            self.skip_ws();
            if self.s.get(self.i) != Some(&b'"') {
                return self.err("expected a key");
            }
            let key = self.string()?;
            self.skip_ws();
            if self.s.get(self.i) != Some(&b':') {
                return self.err("expected :");
            }
            self.i += 1;
            let value = self.value(depth + 1)?;
            fields.push((key, value));
            self.skip_ws();
            match self.s.get(self.i) {
                Some(b',') => self.i += 1,
                Some(b'}') => {
                    self.i += 1;
                    return Ok(Value::Object(fields));
                }
                _ => return self.err("expected , or }"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cvars_of(p: &Parsed) -> Vec<(&str, &str)> {
        p.options
            .cvars
            .iter()
            .map(|(n, v)| (n.as_str(), v.as_str()))
            .collect()
    }

    #[test]
    fn a_full_config_maps_onto_options() {
        let p = parse(
            r#"{"game": "/games/cstrike", "map": "de_dust2", "port": 27016,
                "maxplayers": 16, "cvars": {"sv_gravity": 400, "sv_cheats": true, "hostname": "a b"}}"#,
        )
        .expect("parses");
        assert_eq!(p.options.game, Some(PathBuf::from("/games/cstrike")));
        assert_eq!(p.options.port, Some(27016));
        assert!(p.unknown.is_empty());
        assert_eq!(
            cvars_of(&p),
            [
                ("map", "de_dust2"),
                ("maxplayers", "16"),
                ("sv_gravity", "400"),
                ("sv_cheats", "1"),
                ("hostname", "a b"),
            ]
        );
    }

    #[test]
    fn missing_optional_fields_take_their_defaults() {
        let p = parse(r#"{"game": "/g", "map": "de_dust2"}"#).expect("parses");
        assert_eq!(p.options.port, Some(27015));
        assert_eq!(cvars_of(&p), [("map", "de_dust2"), ("maxplayers", "32")]);
    }

    #[test]
    fn game_and_map_are_required() {
        assert!(parse(r#"{"map": "de_dust2"}"#)
            .unwrap_err()
            .contains("game"));
        assert!(parse(r#"{"game": "/g"}"#).unwrap_err().contains("map"));
    }

    #[test]
    fn bad_types_and_ranges_are_errors() {
        for bad in [
            r#"{"game": 5, "map": "m"}"#,
            r#"{"game": "/g", "map": "m", "port": "27015"}"#,
            r#"{"game": "/g", "map": "m", "port": 70000}"#,
            r#"{"game": "/g", "map": "m", "port": 1.5}"#,
            r#"{"game": "/g", "map": "m", "maxplayers": 0}"#,
            r#"{"game": "/g", "map": "m", "maxplayers": 33}"#,
            r#"{"game": "/g", "map": "m", "cvars": [1]}"#,
            r#"{"game": "/g", "map": "m", "cvars": {"sv_gravity": null}}"#,
            r#"{"game": "/g", "map": "m", "cvars": {"map": "x"}}"#,
            r#"[1, 2]"#,
        ] {
            assert!(parse(bad).is_err(), "accepted {bad}");
        }
    }

    #[test]
    fn malformed_json_is_an_error() {
        for bad in [
            "",
            "{",
            r#"{"game": "/g" "map": "m"}"#,
            r#"{"game": "/g", "map": "m"} trailing"#,
            "{\"game\": \"a\nb\", \"map\": \"m\"}",
            r#"{"game": "\q", "map": "m"}"#,
            r#"{"game": "\ud800", "map": "m"}"#,
            r#"{"game": "/g", "map": "m", "x": 01e}"#,
        ] {
            assert!(parse(bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn unknown_keys_are_ignored_and_reported() {
        let p = parse(r#"{"game": "/g", "map": "m", "foo": 1, "bar": {"x": [1, null]}}"#)
            .expect("parses");
        assert_eq!(p.unknown, ["foo", "bar"]);
        assert_eq!(cvars_of(&p), [("map", "m"), ("maxplayers", "32")]);
    }

    #[test]
    fn string_escapes_decode() {
        let p = parse(r#"{"game": "/gé\n", "map": "😀"}"#).expect("parses");
        assert_eq!(p.options.game, Some(PathBuf::from("/g\u{e9}\n")));
        assert_eq!(p.options.cvars[0].1, "\u{1f600}");
    }
}
