//! Info strings: the `\key\value\key\value` format of userinfo and serverinfo.
//!
//! The strings are byte buffers without the NUL at the end. A string that does not start with a
//! backslash holds nothing.

use crate::strtools::atoi;
use crate::unicode;

/// Keys and values are shorter than this (MAX_KV_LEN).
pub const MAX_KV_LEN: usize = 127;
/// The size of a userinfo with its NUL (MAX_INFO_STRING).
pub const MAX_INFO_STRING: usize = 256;

/// One `\key\value` of an info string.
struct Pair<'a> {
    key: &'a [u8],
    value: &'a [u8],
    /// Where the pair starts, and where the next one does.
    range: std::ops::Range<usize>,
}

/// The pair that starts at `at`: None at the end, Err for a key without a value.
fn pair_at(s: &[u8], at: usize) -> Result<Option<Pair<'_>>, ()> {
    let Some(rest) = s.get(at..).and_then(|rest| rest.strip_prefix(b"\\")) else {
        return Ok(None);
    };
    let slash = |text: &[u8]| text.iter().position(|&c| c == b'\\');
    let key_len = slash(rest).ok_or(())?;
    let (key, value) = (&rest[..key_len], &rest[key_len + 1..]);
    let value = &value[..slash(value).unwrap_or(value.len())];
    let end = at + 2 + key.len() + value.len();
    Ok(Some(Pair {
        key,
        value,
        range: at..end,
    }))
}

/// The pairs of `s` up to a key without a value.
fn pairs(s: &[u8]) -> impl Iterator<Item = Pair<'_>> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let pair = pair_at(s, at).ok()??;
        at = pair.range.end;
        Some(pair)
    })
}

/// The value of the first key equal to `lookup`, cut to `MAX_KV_LEN - 1` bytes, and empty
/// without such a key.
pub fn info_value_for_key<'a>(s: &'a [u8], lookup: &[u8]) -> &'a [u8] {
    let value = pairs(s).find(|pair| pair.key == lookup);
    value.map_or(&[], |pair| {
        &pair.value[..pair.value.len().min(MAX_KV_LEN - 1)]
    })
}

/// Removes the first pair with this key.
pub fn info_remove_key(s: &mut Vec<u8>, lookup: &[u8]) {
    let found = pairs(s).find(|pair| pair.key == lookup).map(|p| p.range);
    if let Some(range) = found {
        s.drain(range);
    }
}

pub fn info_remove_prefixed_keys(s: &mut Vec<u8>, prefix: u8) {
    let mut at = 0;
    while let Ok(Some(pair)) = pair_at(s, at) {
        // An empty key has the backslash after it here.
        if pair.key.first().unwrap_or(&b'\\') == &prefix {
            s.drain(pair.range);
        } else {
            at = pair.range.end;
        }
    }
}

/// Whether the string may come from a client: pairs of printable text, none empty or of
/// MAX_KV_LEN bytes, no quote, no `..`, no key twice, and nothing behind the last value.
pub fn info_is_valid(s: &[u8]) -> bool {
    let fits = |text: &[u8]| !text.is_empty() && text.len() < MAX_KV_LEN;
    if !unicode::is_valid(s)
        || s.windows(2).any(|two| two == b"..")
        || s.iter().any(|c| *c == b'"' || c.is_ascii_control())
    {
        return false;
    }
    // `existingKeys[MAX_INFO_STRING * 2 / 4]`: a pair after 128 remembered keys is refused,
    // unless it is the last one, which is never remembered.
    const MAX_KEYS: usize = 128;
    let mut at = 0;
    let mut stored = 0;
    while let Ok(Some(pair)) = pair_at(s, at) {
        let before = pairs(&s[..at]).any(|old| old.key == pair.key);
        if !fits(pair.key) || !fits(pair.value) || before {
            return false;
        }
        at = pair.range.end;
        if at == s.len() {
            return true;
        }
        if stored == MAX_KEYS {
            return false;
        }
        stored += 1;
    }
    false
}

/// How much a key matters when the info string runs out of room, the lowest goes first
/// (InfoKeyPriority).
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Priority {
    /// Set by players or plugins for one server.
    Unknown,
    /// The client sets these from its own cvars, and the game has a default without them.
    Low,
    High,
}

/// The known keys without the ones that start with `*`, and whether each holds a number
/// (g_info_important_fields).
const KNOWN_KEYS: [(&[u8], bool); 10] = [
    (b"name", false),
    (b"model", false),
    (b"topcolor", true),
    (b"bottomcolor", true),
    (b"rate", true),
    (b"cl_updaterate", true),
    (b"cl_lw", true),
    (b"cl_lc", true),
    (b"_vgui_menus", true),
    (b"_cl_autowepswitch", true),
];

fn key_priority(key: &[u8]) -> Priority {
    if key.starts_with(b"*") || KNOWN_KEYS.iter().any(|&(known, _)| known == key) {
        Priority::High
    } else if key.starts_with(b"_") {
        Priority::Low
    } else {
        Priority::Unknown
    }
}

/// The key of the largest pair of this priority, the first of equal ones. None when that key is
/// empty or a key at the end has no value.
fn largest_of_priority(s: &[u8], priority: Priority) -> Option<Vec<u8>> {
    let mut largest: Option<Pair<'_>> = None;
    let mut at = 0;
    while let Some(pair) = pair_at(s, at).ok()? {
        at = pair.range.end;
        let least = largest.as_ref().map_or(2, |old| old.range.len());
        if pair.range.len() > least
            && pair.key.len() < MAX_KV_LEN
            && key_priority(pair.key) == priority
        {
            largest = Some(pair);
        }
    }
    largest
        .map(|pair| pair.key.to_vec())
        .filter(|key| !key.is_empty())
}

/// Sets a key that may not start with `*`. The error is the line for the server console.
pub fn info_set_value_for_key(
    s: &mut Vec<u8>,
    key: &[u8],
    value: &[u8],
    maxsize: usize,
) -> Result<(), &'static str> {
    if key.starts_with(b"*") {
        return Err("Can't set * keys\n");
    }
    info_set_value_for_star_key(s, key, value, maxsize)
}

/// Puts `key` with `value` at the end of `s`, or removes the key when `value` is empty. The old
/// value goes first, so it is gone too when there is no room. Keys of a lower priority make room,
/// the lowest priority first and the largest first, and they stay gone when that is not enough.
/// The error is the line for the server console.
pub fn info_set_value_for_star_key(
    s: &mut Vec<u8>,
    key: &[u8],
    value: &[u8],
    maxsize: usize,
) -> Result<(), &'static str> {
    let has = |c: u8| key.contains(&c) || value.contains(&c);
    let dots = |text: &[u8]| text.windows(2).any(|two| two == b"..");
    let controls = |text: &[u8]| text.iter().any(u8::is_ascii_control);
    if key.is_empty() {
        return Err("Keys can't be an empty string\n");
    }
    if has(b'\\') {
        return Err("Can't use keys or values with a \\\n");
    }
    if has(b'"') {
        return Err("Can't use keys or values with a \"\n");
    }
    if dots(key) || dots(value) {
        return Err("Can't use keys or values with a ..\n");
    }
    if controls(key) {
        return Err("Can't use keys with ASCII control characters\n");
    }
    if controls(value) {
        return Err("Can't use values with ASCII control characters\n");
    }
    if key.len() >= MAX_KV_LEN || value.len() >= MAX_KV_LEN {
        return Err("Keys and values must be < 127 characters\n");
    }
    if !unicode::is_valid(key) || !unicode::is_valid(value) {
        return Err("Keys and values must be valid utf8 text\n");
    }

    info_remove_key(s, key);
    if value.is_empty() {
        return Ok(());
    }
    let needed = 2 + key.len() + value.len();
    for priority in [Priority::Unknown, Priority::Low] {
        while s.len() + needed >= maxsize && priority < key_priority(key) {
            let Some(largest) = largest_of_priority(s, priority) else {
                break;
            };
            info_remove_key(s, &largest);
        }
    }
    if s.len() + needed >= maxsize {
        return Err("Info string length exceeded\n");
    }
    s.push(b'\\');
    s.extend_from_slice(key);
    s.push(b'\\');
    s.extend_from_slice(value);
    if key == b"team" {
        let start = s.len() - value.len();
        s[start..].make_ascii_lowercase();
    }
    Ok(())
}

/// The keys of a userinfo that the other clients get (`sv_tinyhlds_userinfo_transmitted_fields`),
/// each with whether its value is a number. Without any, they get all but the keys with a `_`.
#[derive(Clone, Debug, Default)]
pub struct TransmittedFields(Vec<(Vec<u8>, bool)>);

impl TransmittedFields {
    /// Reads the value of the cvar, keys with backslashes between them, and gives the lines for
    /// the server console.
    pub fn new(cvar: &[u8]) -> (Self, Vec<String>) {
        let mut fields: Vec<(Vec<u8>, bool)> = Vec::new();
        let mut refused = Vec::new();
        let cvar = &cvar[..cvar.len().min(511)];
        for key in cvar.split(|&c| c == b'\\').filter(|key| !key.is_empty()) {
            let name = crate::text::decode(key);
            if key.starts_with(b"_") {
                refused.push(format!(
                    "Info_SetFieldsToTransmit: private key '{name}' couldn't be transmitted.\n"
                ));
            } else if key.len() >= MAX_KV_LEN {
                refused.push(format!(
                    "Info_SetFieldsToTransmit: key '{name}' is too long (should be < {MAX_KV_LEN} characters)\n"
                ));
            } else if !fields.iter().any(|(old, _)| old == key) {
                let known = KNOWN_KEYS.iter().find(|(known, _)| *known == key);
                let number = key == b"*hltv" || known.is_some_and(|&(_, number)| number);
                fields.push((key.to_vec(), number));
            }
        }
        (Self(fields), refused)
    }

    /// What the other clients get of the userinfo `info`.
    pub fn collect(&self, info: &[u8]) -> Vec<u8> {
        if self.0.is_empty() {
            let mut out = info[..info.len().min(MAX_INFO_STRING - 1)].to_vec();
            info_remove_prefixed_keys(&mut out, b'_');
            return out;
        }
        let mut out = Vec::new();
        for (key, number) in &self.0 {
            let value = info_value_for_key(info, key);
            let digits = atoi(value).to_string();
            // lossy: digits
            let value = if *number { digits.as_bytes() } else { value };
            let nothing = value.is_empty() || (*number && value == b"0");
            if !nothing && out.len() + 2 + key.len() + value.len() < MAX_INFO_STRING {
                for part in [b"\\", &key[..], b"\\", value] {
                    out.extend_from_slice(part);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: Vec<u8>) -> String {
        String::from_utf8(s).expect("utf-8")
    }

    // Test: Info.PrefixedKeysRemove
    #[test]
    fn the_private_keys_go_and_the_others_stay() {
        for (info, want) in [

( "", "" ),
( "\\key\\value", "\\key\\value" ),
( "\\_key\\value", "" ),
( "\\k\\v\\_u\\t\\y\\z", "\\k\\v\\y\\z" ),
( "\\_k\\v\\u\\t\\y\\z", "\\u\\t\\y\\z" ),
( "\\k\\v\\u\\t\\_y\\z", "\\k\\v\\u\\t" ),
( "\\k\\v\\_u\\t\\*yyyyyyy\\zzzzzzz", "\\k\\v\\*yyyyyyy\\zzzzzzz" ),
( "\\cl_updaterate\\60\\topcolor\\30\\_vgui_menus\\1\\_ah\\1\\_gm\\1ba5\\rate\\30000\\name\\aiaiaiaiaia\\*sid\\42893935\\model\\urban", "\\cl_updaterate\\60\\topcolor\\30\\rate\\30000\\name\\aiaiaiaiaia\\*sid\\42893935\\model\\urban" )
        ] {
            let mut s = info.as_bytes().to_vec();
            info_remove_prefixed_keys(&mut s, b'_');
            assert_eq!(text(s), want, "{info}");
        }
    }

    /// The table has two more cases, a null key and a null value. A slice is never null.
    // Test: Info.SetValueForStarKey
    #[test]
    fn a_key_that_is_set_goes_to_the_end_and_a_bad_one_changes_nothing() {
        for (info, key, value, want) in [

// Behavior
( "\\a\\b", "c", "d", "\\a\\b\\c\\d" ),
( "\\a\\b\\c\\d", "b", "f", "\\a\\b\\c\\d\\b\\f" ),
( "\\a\\b\\c\\d", "c", "", "\\a\\b" ),
( "\\a\\b\\c\\d\\e\\f", "c", "", "\\a\\b\\e\\f" ),
( "\\a\\b\\c\\d\\e\\f", "z", "", "\\a\\b\\c\\d\\e\\f" ),
( "\\a\\b\\c\\d", "a", "e", "\\c\\d\\a\\e" ),
( "\\a\\b\\c\\d", "e", "f", "\\a\\b\\c\\d\\e\\f" ),
( "\\a\\b\\c\\d", "b", "c", "\\a\\b\\c\\d\\b\\c" ),
( "\\a\\b\\c\\d", "team", "aBcD", "\\a\\b\\c\\d\\team\\abcd" ),

// Invalid keys/values
( "\\a\\b", "c", "d..", "\\a\\b" ),
( "\\a\\b", "..c", "d", "\\a\\b" ),
( "\\a\\b", "c\"", "d", "\\a\\b" ),
( "\\a\\b", "c", "d\"", "\\a\\b" ),
( "\\a\\b", "c\\", "d", "\\a\\b" ),
( "\\a\\b", "c", "d\\", "\\a\\b" ),

//limits
( //do nothing since 'team' is not important key
"\\cl_updaterate\\100\\topcolor\\60\\name\\abcdefghijklmnop\\*sid\\12332432525345\\_vgui_menus\\1\\model\\urban\\somelargeuselesskey\\12312321321323123123123213123123123123123123123123123123123123123dasdsad\\_cl_autowepswitch\\1",
"team",
"1234567890123456789012345678901234567890",
"\\cl_updaterate\\100\\topcolor\\60\\name\\abcdefghijklmnop\\*sid\\12332432525345\\_vgui_menus\\1\\model\\urban\\somelargeuselesskey\\12312321321323123123123213123123123123123123123123123123123123123dasdsad\\_cl_autowepswitch\\1",
),

(
"\\cl_updaterate\\100\\topcolor\\60\\name\\abcdefghijklmnop\\*sid\\12332432525345\\_vgui_menus\\1\\model\\urban\\somelargeuselesskey\\12312321321323123123123213123123123123123123123123123123123123123dasdsad\\_cl_autowepswitch\\1",
"*team",
"12345678901234567890123456789012345678",
"\\cl_updaterate\\100\\topcolor\\60\\name\\abcdefghijklmnop\\*sid\\12332432525345\\_vgui_menus\\1\\model\\urban\\_cl_autowepswitch\\1\\*team\\12345678901234567890123456789012345678",
),

(
"\\cl_updaterate\\100\\topcolor\\60\\name\\abcdefghijklmnop\\*sid\\12332432525345\\_vgui_menus\\1\\model\\urban\\somelargeuselesskey\\12312321321323123123123213123123123123123123123123123123123123123dasdsad\\_cl_autowepswitch\\1",
"*team",
"1234567890123456789012345678901234567",
"\\cl_updaterate\\100\\topcolor\\60\\name\\abcdefghijklmnop\\*sid\\12332432525345\\_vgui_menus\\1\\model\\urban\\somelargeuselesskey\\12312321321323123123123213123123123123123123123123123123123123123dasdsad\\_cl_autowepswitch\\1\\*team\\1234567890123456789012345678901234567",
)
        ] {
            let mut s = info.as_bytes().to_vec();
            // The string decides here, the answer in the next test.
            let _ = info_set_value_for_star_key(&mut s, key.as_bytes(), value.as_bytes(), 256);
            assert!(s.len() < 256);
            assert_eq!(text(s), want, "{key} = {value} in {info}");
        }
    }

    /// The table has two more cases, a null key and a null value. A slice is never null.
    // Test: Info.SetValueForStarKeyResult
    #[test]
    fn a_bad_key_or_value_is_refused() {
        for (info, key, value, want) in [
            // Behavior
            ("\\a\\b", "c", "d", true),
            ("\\a\\b\\c\\d", "b", "f", true),
            ("\\a\\b\\c\\d", "b", "c", true),
            // Invalid keys/values
            ("\\a\\b", "c", "d..", false),
            ("\\a\\b", "..c", "d", false),
            ("\\a\\b", "c\"", "d", false),
            ("\\a\\b", "c", "d\"", false),
            ("\\a\\b", "c\\", "d", false),
            ("\\a\\b", "c", "d\\", false),
        ] {
            let mut s = info.as_bytes().to_vec();
            let set = info_set_value_for_star_key(&mut s, key.as_bytes(), value.as_bytes(), 256);
            assert_eq!(set.is_ok(), want, "{key} = {value} in {info}");
        }
    }

    // Test: Info.RemoveKeyValue
    #[test]
    fn only_the_whole_key_is_removed() {
        for (info, key, want) in [
            ("", "a", ""),
            ("\\a\\b", "a", ""),
            ("\\a\\b\\c\\d\\e\\f", "d", "\\a\\b\\c\\d\\e\\f"),
            ("\\a\\b\\c\\d\\e\\f", "c", "\\a\\b\\e\\f"),
            ("\\abc\\def\\x\\y\\ab\\cd", "ab", "\\abc\\def\\x\\y"),
            ("\\ab\\cd", "abc", "\\ab\\cd"),
        ] {
            let mut s = info.as_bytes().to_vec();
            info_remove_key(&mut s, key.as_bytes());
            assert_eq!(text(s), want, "{key} of {info}");
        }
    }

    // Test: Info.GetKeyValue
    #[test]
    fn a_key_gives_its_value() {
        for (info, key, want) in [
            ("", "a", ""),
            ("\\a\\b", "a", "b"),
            ("\\a\\", "a", ""),
            ("\\a\\\\", "a", ""),
            ("\\a", "a", ""),
            ("\\a\\b\\c\\d\\e\\f", "d", ""),
            ("\\a\\b\\c\\d\\e\\f", "c", "d"),
            ("\\a\\b\\c\\d\\e\\f", "e", "f"),
        ] {
            let value = info_value_for_key(info.as_bytes(), key.as_bytes());
            assert_eq!(value, want.as_bytes(), "{key} of {info}");
        }
    }

    // Test: Info.FindLargestKey
    #[test]
    fn the_largest_key_is_never_an_important_one() {
        for (info, want) in [
            ("", ""),
            ("\\name\\a\\model\\b", ""),
            ("\\name\\a\\model\\b\\c\\d", "c"),
            (
                "\\name\\a\\1234567890abcdef\\b\\model\\c\\1234567890abcdefghi\\d\\rate\\1000",
                "1234567890abcdefghi",
            ),
            (
                "\\name\\a\\1234567890abcdefghi\\b\\model\\c\\1234567890abcdef\\d\\rate\\1000",
                "1234567890abcdefghi",
            ),
        ] {
            let largest = largest_of_priority(info.as_bytes(), Priority::Unknown);
            assert_eq!(text(largest.unwrap_or_default()), want, "{info}");
        }
    }

    // Test: Info.InfoIsValid
    #[test]
    fn only_whole_pairs_of_clean_text_are_valid() {
        for (info, want) in [

( "", false ), // by original design
( "a\\b", false ),
( "\\a\\b", true ),
( "\\a\\b\\c", false ),
( "\\a\\b\\c\\", false ),
( "\\a\\b\\c\\\\", false ),
( "\\a\\b\\\\d", false ),
( "\\a\\b\\\\d\\", false ),
( "\\a\\b..c", false ),
( "\\a\\b\"c", false ),
( "\\a..b\\c", false ),
( "\\a\"b\\c", false ),
( "\\a\\bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", false ),
( "\\bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\\c", false ),
( "\\a\\b\\c\\d\\a\\e", false ),
( "\\aaab\\b\\c\\d\\aaa\\e", true ),
( "\\aaa\\b\\c\\d\\aaab\\e", true )
        ] {
            assert_eq!(info_is_valid(info.as_bytes()), want, "{info}");
        }
    }

    // Test: Info.InfoCollectFields
    #[test]
    fn the_other_clients_get_the_keys_that_the_cvar_names() {
        for (info, cvar, want) in [

( "\\cl_updaterate\\100\\topcolor\\60\\name\\abcdefghijklmnop\\*sid\\12332432525345\\_vgui_menus\\1\\model\\urban\\anykey\\1", "", "\\cl_updaterate\\100\\topcolor\\60\\name\\abcdefghijklmnop\\*sid\\12332432525345\\model\\urban\\anykey\\1" ),
( "\\cl_updaterate\\100\\topcolor\\60\\name\\abcdefghijklmnop\\*sid\\12332432525345\\_vgui_menus\\1\\model\\urban", "rate", "" ),
( "\\cl_updaterate\\100\\topcolor\\60\\name\\abcdefghijklmnop\\*sid\\12332432525345\\_vgui_menus\\1\\model\\urban", "topcolor\\*sid\\_vgui_menus", "\\topcolor\\60\\*sid\\12332432525345" ),
( "\\*hltv\\1dsgs", "*hltv", "\\*hltv\\1" ),
( "\\name\\player", "bottomcolor\\name", "\\name\\player" ),
        ] {
            let (fields, _) = TransmittedFields::new(cvar.as_bytes());
            assert_eq!(text(fields.collect(info.as_bytes())), want, "{cvar} of {info}");
        }
    }

    // Test: Info.Info_IsKeyImportant
    #[test]
    fn the_keys_of_the_engine_are_important() {
        for (key, want) in [
            ("bottomcolor", true),
            ("bot", false),
            ("*any", true),
            ("_any", false),
            ("model2", false),
        ] {
            let important = key_priority(key.as_bytes()) == Priority::High;
            assert_eq!(important, want, "{key}");
        }
    }

    /// Info_SetBufferValue_api is Info_SetValueForStarKey with the size of the buffer, here the
    /// userinfo of a player.
    // Test: Info.InfoBufferSetValue
    #[test]
    fn a_userinfo_takes_keys_and_loses_them() {
        let mut s = b"\\name\\player".to_vec();
        let mut set = |key: &[u8], value: &[u8]| {
            let set = info_set_value_for_star_key(&mut s, key, value, MAX_INFO_STRING);
            (set.is_ok(), text(s.clone()))
        };
        assert!(set(b"model", b"urban").0);
        let both = "\\name\\player\\model\\urban\\*sid\\12345".to_string();
        assert_eq!(set(b"*sid", b"12345"), (true, both.clone()));
        assert_eq!(set(b"bad\\key", b"1"), (false, both));
        let one = "\\name\\player\\*sid\\12345".to_string();
        assert_eq!(set(b"model", b""), (true, one));
    }

    /// A full userinfo loses the keys of players and plugins first, then those of the client's
    /// own cvars, each time the largest, and never the ones the engine needs.
    // Test: Info.SetValueForStarKeyPriority
    #[test]
    fn a_full_info_string_loses_the_least_important_keys_first() {
        let d = |n: usize| "0123456789".repeat(10)[..n].to_string();
        let name = "\\name\\abcdefghijklmnopqrstuvwxyz012345678";
        let (d26, d40, d44, d45) = (d(26), d(40), d(44), d(45));
        let (d10, d50, d60, d70, d100) = (d(10), d(50), d(60), d(70), d(100));
        for (info, key, value, want) in [
            (
                format!("{name}\\model\\urban\\_cl_autowepswitch\\0\\_ah\\0\\junk1\\{d60}\\junk2\\{d40}\\rate\\100000\\cl_updaterate\\101"),
                "*sid",
                &d40,
                format!("{name}\\model\\urban\\_cl_autowepswitch\\0\\_ah\\0\\junk2\\{d40}\\rate\\100000\\cl_updaterate\\101\\*sid\\{d40}"),
            ),
            (
                format!("{name}\\model\\{d100}\\_cl_autowepswitch\\0\\_ah\\0\\j\\1\\cl_updaterate\\101\\rate\\100000"),
                "*sid",
                &d50,
                format!("{name}\\model\\{d100}\\_cl_autowepswitch\\0\\cl_updaterate\\101\\rate\\100000\\*sid\\{d50}"),
            ),
            (
                format!("{name}\\model\\{d100}\\_cl_autowepswitch\\0\\junk\\{d10}\\cl_updaterate\\101\\rate\\100000\\topcolor\\{d26}"),
                "_ah",
                &d(1),
                format!("{name}\\model\\{d100}\\_cl_autowepswitch\\0\\cl_updaterate\\101\\rate\\100000\\topcolor\\{d26}\\_ah\\0"),
            ),
            (
                format!("{name}\\_pw\\{d70}\\junk1\\{d45}\\model\\urban\\rate\\100000\\cl_updaterate\\101\\topcolor\\{d10}"),
                "*sid",
                &d44,
                format!("{name}\\_pw\\{d70}\\model\\urban\\rate\\100000\\cl_updaterate\\101\\topcolor\\{d10}\\*sid\\{d44}"),
            ),
        ] {
            let mut info = info.into_bytes();
            let (key, value) = (key.as_bytes(), value.as_bytes());
            assert_eq!(info_set_value_for_star_key(&mut info, key, value, 256), Ok(()));
            assert_eq!(String::from_utf8(info).unwrap(), want);
        }
    }

    #[test]
    fn a_refused_key_leaves_the_string_and_names_the_reason() {
        for (key, value, why) in [
            ("", "1", "Keys can't be an empty string\n"),
            ("*sid", "1", "Can't set * keys\n"),
            ("a", "b\"c", "Can't use keys or values with a \"\n"),
            ("a\\", "b", "Can't use keys or values with a \\\n"),
            ("a", "..", "Can't use keys or values with a ..\n"),
            (
                "a\x1f",
                "b",
                "Can't use keys with ASCII control characters\n",
            ),
            (
                "a",
                "b\x7f",
                "Can't use values with ASCII control characters\n",
            ),
            (
                "a",
                &"b".repeat(127),
                "Keys and values must be < 127 characters\n",
            ),
        ] {
            let mut s = b"\\a\\1".to_vec();
            let (key, value) = (key.as_bytes(), value.as_bytes());
            assert_eq!(info_set_value_for_key(&mut s, key, value, 256), Err(why));
            assert_eq!(s, b"\\a\\1");
        }
        let mut s = b"\\a\\1".to_vec();
        assert_eq!(
            info_set_value_for_key(&mut s, b"a", b"\xff", 256),
            Err("Keys and values must be valid utf8 text\n")
        );
        assert_eq!(
            info_set_value_for_key(&mut s, b"a", b"23", 5),
            Err("Info string length exceeded\n")
        );
        assert!(s.is_empty(), "the old value is gone");
    }

    #[test]
    fn a_string_with_more_than_128_keys_before_its_last_is_invalid() {
        let keys = |n: usize| (0..n).map(|i| format!("\\k{i}\\1")).collect::<String>();
        assert!(
            info_is_valid(keys(129).as_bytes()),
            "128 kept, the last one free"
        );
        assert!(!info_is_valid(keys(130).as_bytes()));
    }

    #[test]
    fn a_number_stops_at_the_limits_of_an_int() {
        assert_eq!(atoi(b" -12x"), -12);
        assert_eq!(atoi(b"+7"), 7);
        assert_eq!(atoi(b"abc"), 0);
        assert_eq!(atoi(b"4294967301"), i32::MAX);
        assert_eq!(atoi(b"-4294967301"), i32::MIN);
    }
}
