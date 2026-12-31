//! Userinfo handling for admitted clients: the name rules and duplicate check of
//! SV_ExtractFromUserinfo, and the reads of `rate`, `cl_lw` and `cl_updaterate`.

use gs_hooks::unicode;
use gs_proto::info::{info_set_value_for_key, info_value_for_key, MAX_INFO_STRING};
use gs_proto::strtools::atoi;
use gs_proto::text::Text as _;

pub const MIN_RATE: f64 = 1000.0;
pub const MAX_RATE: f64 = 100_000.0;
pub const DEFAULT_RATE: f64 = 30_000.0;

/// MAX_NAME from the engine headers: names are kept to MAX_NAME - 1 bytes.
pub(crate) const MAX_NAME: usize = 32;

/// The name part of SV_ExtractFromUserinfo: the name is cleaned, and an empty name, `console`
/// or a name with `..` becomes `unnamed`.
pub fn extract_name(userinfo: &mut Vec<u8>) {
    let val = info_value_for_key(userinfo, b"name");
    let name = clean_name(val);
    if is_refused(&name) {
        set_name(userinfo, b"unnamed");
    } else if name != val {
        set_name(userinfo, &name);
    }
}

/// The characters of a name that the client or the engine would read as more than text, as
/// full-width ones: `#`, `%`, `&`, and a letter or digit after a `+`. The name is cut to
/// MAX_NAME - 1 bytes.
fn replace_special_characters(old: &[u8]) -> Vec<u8> {
    let mut new = Vec::with_capacity(MAX_NAME);
    for &c in old {
        let left = MAX_NAME - 1 - new.len();
        if left == 0 {
            break;
        }
        let after_plus = new.last() == Some(&b'+') && c.is_ascii_alphanumeric();
        if !matches!(c, b'#' | b'%' | b'&') && !after_plus {
            new.push(c);
            continue;
        }
        if left < 3 {
            break;
        }
        let code = c - 0x20;
        new.extend([0xEF, 0xBC | (code & 0x40) >> 6, 0x80 + (code & 0x3F)]);
    }
    new
}

/// The name `old` as SV_CheckUserInfo_internal and SV_ExtractFromUserinfo clean it.
fn clean_name(old: &[u8]) -> Vec<u8> {
    let mut name = replace_special_characters(old);
    unicode::strip_unprintable_name(&mut name);
    if !unicode::is_valid(&name) {
        name = unicode::repair(&name);
    }
    name
}

/// Whether a cleaned name becomes `unnamed`.
fn is_refused(name: &[u8]) -> bool {
    name.is_empty()
        || name.eq_ignore_ascii_case(b"console")
        || name.windows(2).any(|pair| pair == b"..")
}

/// `others` holds the names of the other admitted clients. A name another client holds gets
/// `(n)` in front, counting up from 1, cut to MAX_NAME - 1 bytes or a little less, so that no
/// character is cut in half.
pub fn check_duplicate_names(userinfo: &mut Vec<u8>, others: &[Vec<u8>]) {
    let mut current = info_value_for_key(userinfo, b"name").to_vec();
    let raw: Vec<u8> = current.iter().take(MAX_NAME - 1).copied().collect();
    let mut dupc = 0;
    while others.iter().any(|o| o.eq_ignore_ascii_case(&current)) {
        dupc += 1;
        // "(%d)%.*s" with a precision of MAX_NAME - 4 bytes.
        let mut newname = format!("({dupc})").raw().into_owned();
        newname.extend(raw.iter().take(MAX_NAME - 4));
        newname.truncate(MAX_NAME - 1);
        if !unicode::is_valid(&newname) {
            newname = unicode::repair(&newname);
        }
        // Two clients without room for a name would be counted up forever.
        if !set_name(userinfo, &newname) {
            return;
        }
        current = info_value_for_key(userinfo, b"name").to_vec();
    }
}

/// The `rate` key clamped to MIN_RATE..MAX_RATE, and DEFAULT_RATE when the key is
/// absent or empty.
pub fn client_rate(userinfo: &[u8]) -> f64 {
    let val = info_value_for_key(userinfo, b"rate");
    if val.is_empty() {
        return DEFAULT_RATE;
    }
    (f64::from(atoi(val))).clamp(MIN_RATE, MAX_RATE)
}

/// The `cl_lw` read: an empty key is 0, else whether the key atoi's to a nonzero value.
pub fn client_lw(userinfo: &[u8]) -> bool {
    let val = info_value_for_key(userinfo, b"cl_lw");
    !val.is_empty() && atoi(val) != 0
}

/// The `cl_lc` read: an empty key is 0, else whether the key atoi's to a nonzero value.
pub fn client_lc(userinfo: &[u8]) -> bool {
    let val = info_value_for_key(userinfo, b"cl_lc");
    !val.is_empty() && atoi(val) != 0
}

/// `cl->proxy` (SV_ExtractFromUserinfo): the `*hltv` key equals TYPE_PROXY, which is 1.
pub fn client_proxy(userinfo: &[u8]) -> bool {
    let val = info_value_for_key(userinfo, b"*hltv");
    !val.is_empty() && atoi(val) == 1
}

/// The name part of SV_CheckUserInfo_internal: the name SV_ConnectClient logs. The userinfo takes
/// `unnamed` for an empty name, `console` or a name with `..`, but the returned name stays as it
/// was cleaned, unless SV_CheckForDuplicateNames then changes the userinfo: the name is then the
/// userinfo's. `others` are the names of the other admitted clients. The userinfo keeps the
/// changes, for SV_ExtractFromUserinfo (`extract_name`) to run on.
pub fn check_user_info_name(info: &mut Vec<u8>, others: &[Vec<u8>]) -> Vec<u8> {
    let name = clean_name(info_value_for_key(info, b"name"));
    set_name(info, if is_refused(&name) { b"unnamed" } else { &name });
    // SV_CheckForDuplicateNames returns TRUE when it sets the name.
    let before = info_value_for_key(info, b"name").to_vec();
    check_duplicate_names(info, others);
    let after = info_value_for_key(info, b"name");
    if after == before {
        return name;
    }
    after[..after.len().min(MAX_NAME - 1)].to_vec()
}

/// Replaces the `name` key. False when the other keys leave no room: the name is then gone.
fn set_name(userinfo: &mut Vec<u8>, name: &[u8]) -> bool {
    info_set_value_for_key(userinfo, b"name", name, MAX_INFO_STRING).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_comes_from_userinfo_and_is_clamped() {
        assert_eq!(client_rate(b"\\name\\x"), DEFAULT_RATE);
        assert_eq!(client_rate(b"\\rate\\5"), MIN_RATE);
        assert_eq!(client_rate(b"\\rate\\999999"), MAX_RATE);
        assert_eq!(client_rate(b"\\rate\\25000"), 25_000.0);
        // atoi stops at the largest int.
        assert_eq!(client_rate(b"\\rate\\4294967301"), MAX_RATE);
    }

    fn name_of(userinfo: &[u8]) -> Vec<u8> {
        info_value_for_key(userinfo, b"name").to_vec()
    }

    #[test]
    fn special_characters_of_a_name_become_full_width_ones() {
        for (name, cleaned) in [
            ("#a%b&c ", "\u{ff03}a\u{ff05}b\u{ff06}c"),
            ("w+forward +1", "w+\u{ff46}orward +\u{ff11}"),
            (" \u{a0}x\u{200b} ", "x"),
            // Two bytes are left after the 29 letters, so the '%' ends the name.
            (
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaa%b",
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            ),
        ] {
            let mut u = format!("\\name\\{name}\\rate\\5000").into_bytes();
            extract_name(&mut u);
            assert_eq!(name_of(&u), cleaned.as_bytes(), "{name:?}");
            assert_eq!(client_rate(&u), 5000.0);
        }
    }

    /// The engine cleaner sees UTF-16 units, trims both kinds of end space, then its following
    /// Q_UnicodeRepair removes invalid UTF-8.  SV_ReplaceSpecialCharactersInName has already
    /// limited the source to MAX_NAME - 1 bytes before that write-back.
    #[test]
    fn names_use_the_engine_unicode_cleaner_and_its_byte_limit() {
        let name = |raw: Vec<u8>| {
            let mut userinfo = [b"\\name\\".as_slice(), raw.as_slice()].concat();
            extract_name(&mut userinfo);
            name_of(&userinfo)
        };

        assert_eq!(name(" a\u{2026}\u{a0}".into()), b"a");
        assert_eq!(name("\u{a0}\u{3000}".into()), b"unnamed");
        assert_eq!(name(b"a\xffb".to_vec()), b"ab");
        assert_eq!(name(b"a\xed\xa0\xbd\xed\xb8\x80b".to_vec()), b"ab");
        assert_eq!(name("a\u{fffe}b".into()), b"ab");

        let mut limited = vec![b'a'; MAX_NAME - 2];
        limited.push(7);
        limited.push(b'z');
        assert_eq!(name(limited), vec![b'a'; MAX_NAME - 2]);
    }

    #[test]
    fn empty_and_console_names_become_unnamed() {
        let mut u = b"\\name\\   \\rate\\5000".to_vec();
        extract_name(&mut u);
        assert_eq!(name_of(&u), b"unnamed");
        let mut u = b"\\name\\CONSOLE".to_vec();
        extract_name(&mut u);
        assert_eq!(name_of(&u), b"unnamed");
        let mut u = b"\\rate\\5000".to_vec();
        extract_name(&mut u);
        assert_eq!(name_of(&u), b"unnamed");
    }

    #[test]
    fn name_is_cut_to_31_bytes() {
        let mut u = format!("\\name\\{}", "x".repeat(40)).into_bytes();
        extract_name(&mut u);
        assert_eq!(name_of(&u), vec![b'x'; 31]);
    }

    #[test]
    fn duplicate_names_get_a_counter() {
        let others = vec![b"bob".to_vec(), b"(1)BOB".to_vec()];
        let mut u = b"\\name\\bob".to_vec();
        check_duplicate_names(&mut u, &others);
        assert_eq!(name_of(&u), b"(2)bob");

        let mut u = b"\\name\\carol".to_vec();
        check_duplicate_names(&mut u, &others);
        assert_eq!(name_of(&u), b"carol");
    }

    #[test]
    fn a_duplicate_name_is_not_cut_inside_a_character() {
        // 31 bytes: 'x' and 15 letters of two bytes each. 28 of them fit after "(1)".
        let name = format!("x{}", "\u{fc}".repeat(15));
        let mut u = format!("\\name\\{name}").into_bytes();
        check_duplicate_names(&mut u, &[name.into_bytes()]);
        let cut = format!("(1)x{}", "\u{fc}".repeat(13));
        assert_eq!(name_of(&u), cut.as_bytes());
    }

    #[test]
    fn two_clients_without_room_for_a_name_do_not_hang_the_server() {
        let mut u = [&b"\\*a\\"[..], &[b'x'; 120], b"\\*b\\", &[b'x'; 125]].concat();
        extract_name(&mut u);
        check_duplicate_names(&mut u, &[Vec::new()]);
        assert_eq!(name_of(&u), b"");
    }

    #[test]
    fn a_name_with_dots_is_unnamed() {
        let mut u = b"\\name\\a..b".to_vec();
        extract_name(&mut u);
        assert_eq!(name_of(&u), b"unnamed");
    }
}
