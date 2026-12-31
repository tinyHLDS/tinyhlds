//! Text whose bytes need not be UTF-8, held in `str`.
//!
//! The original keeps every string as bytes: a cp1251 `hostname`, a Latin-1 `targetname`. Here a
//! string is a `str`, so bytes pass through one mapping at the borders. [`decode`] takes bytes in:
//! valid UTF-8 stays as it is, and each other byte `b` (0x80-0xFF) becomes one of the last 128
//! characters of the private use plane 16, U+10FF80 + (`b` - 0x80), which no real text has.
//! [`Text::raw`] gives the bytes back. UTF-8 that spells one of those characters is taken byte by
//! byte too, so `decode(b).raw == b` for all bytes, and joined strings give joined bytes.
//!
//! On Windows file names are Unicode, not bytes. The rule there: the name of a file is the text
//! that [`decode`] makes of the bytes. UTF-8 names are themselves, and each other byte is its
//! stand-in character in the name, so the bytes come back from a name that the program made.
//! A file that somebody else put there has the UTF-8 bytes of its Unicode name.
//!
//! A length or a cut that the original counts in bytes is made on `raw`, not on the `str`.

use std::borrow::Cow;
use std::ffi::{OsStr, OsString};
#[cfg(unix)]
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::path::Path;

/// The character that stands for the byte 0x80; the last one, U+10FFFF, for 0xFF.
const FIRST: u32 = 0x10_FF80;

/// The lead byte of every UTF-8 sequence from U+100000, the stand-ins among them.
const LEAD: u8 = 0xF4;

fn stands_for_a_byte(c: char) -> bool {
    u32::from(c) >= FIRST
}

/// The character that stands for `byte`, which is 0x80 or more.
fn stand_in(byte: u8) -> char {
    char::from_u32(FIRST + u32::from(byte & 0x7F)).unwrap_or(char::REPLACEMENT_CHARACTER)
}

/// The text of `bytes`. It borrows when they are UTF-8 with no stand-in character.
pub fn decode(bytes: &[u8]) -> Cow<'_, str> {
    if let Ok(text) = std::str::from_utf8(bytes) {
        if !bytes.contains(&LEAD) || !text.chars().any(stands_for_a_byte) {
            return Cow::Borrowed(text);
        }
    }
    let mut out = String::with_capacity(bytes.len() + bytes.len() / 2);
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            if stands_for_a_byte(c) {
                let mut utf8 = [0; 4];
                out.extend(c.encode_utf8(&mut utf8).bytes().map(stand_in));
            } else {
                out.push(c);
            }
        }
        out.extend(chunk.invalid().iter().copied().map(stand_in));
    }
    Cow::Owned(out)
}

/// [`decode`] of an owned buffer, which is kept when it can be.
pub fn decode_vec(bytes: Vec<u8>) -> String {
    match decode(&bytes) {
        Cow::Owned(text) => text,
        // Borrowed means that the bytes are UTF-8.
        Cow::Borrowed(_) => String::from_utf8(bytes).unwrap_or_default(),
    }
}

/// The file name or path that has the bytes of `text`.
#[cfg(unix)]
pub fn path(text: &str) -> Cow<'_, Path> {
    match text.raw() {
        Cow::Borrowed(bytes) => Cow::Borrowed(Path::new(OsStr::from_bytes(bytes))),
        Cow::Owned(bytes) => Cow::Owned(OsString::from_vec(bytes).into()),
    }
}

/// The file name or path that has the bytes of `text`: see the rule for Windows above.
#[cfg(not(unix))]
pub fn path(text: &str) -> Cow<'_, Path> {
    if is_utf8(text) {
        return Cow::Borrowed(Path::new(text));
    }
    // Stand-ins that together spell a character become that character, as on other systems.
    Cow::Owned(OsString::from(decode(&text.raw()).into_owned()).into())
}

/// [`decode`] of a file name or a path from the system.
#[cfg(unix)]
pub fn of_os(name: &(impl AsRef<OsStr> + ?Sized)) -> Cow<'_, str> {
    decode(name.as_ref().as_bytes()) // lossy: the bytes of an OsStr, all kept
}

/// The text of a file name or a path from the system, which is Unicode here: see the rule for
/// Windows above.
#[cfg(not(unix))]
pub fn of_os(name: &(impl AsRef<OsStr> + ?Sized)) -> Cow<'_, str> {
    // Only a name with a lone surrogate, which this program never makes, loses anything.
    name.as_ref().to_string_lossy()
}

/// The bytes of a text that [`decode`] made, or that the program wrote itself.
pub trait Text {
    /// The bytes that the original has for this text.
    fn raw(&self) -> Cow<'_, [u8]>;
}

impl Text for str {
    fn raw(&self) -> Cow<'_, [u8]> {
        let bytes = self.as_bytes();
        if !bytes.contains(&LEAD) || !self.chars().any(stands_for_a_byte) {
            return Cow::Borrowed(bytes);
        }
        let mut out = Vec::with_capacity(bytes.len());
        for c in self.chars() {
            if stands_for_a_byte(c) {
                out.push((u32::from(c) - FIRST) as u8 | 0x80);
            } else {
                out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
            }
        }
        Cow::Owned(out)
    }
}

/// Whether the bytes of `text` are UTF-8 as they stand, as Q_UnicodeValidate asks.
pub fn is_utf8(text: &str) -> bool {
    !text.as_bytes().contains(&LEAD) || !text.chars().any(stands_for_a_byte)
}

/// `text` cut to `max` bytes of its own, as `Q_strncpy` cuts it: a character may be cut in two,
/// and its first bytes stay.
pub fn cut(text: &str, max: usize) -> Cow<'_, str> {
    match text.raw() {
        bytes if bytes.len() <= max => Cow::Borrowed(text),
        bytes => Cow::Owned(decode(&bytes[..max]).into_owned()),
    }
}

/// The longest prefix of whole characters that has at most `max` bytes, for the limits that are the
/// program's own and not the original's.
pub fn cut_whole(text: &str, max: usize) -> &str {
    let mut bytes = 0;
    for (at, c) in text.char_indices() {
        bytes += if stands_for_a_byte(c) {
            1
        } else {
            c.len_utf8()
        };
        if bytes > max {
            return &text[..at];
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_and_utf8_are_the_same_text_and_bytes() {
        for text in [
            "",
            "de_dust2",
            "Сервер \u{e9}\u{ff03}",
            "\u{f780}\u{10ff7f}\u{fffd}",
        ] {
            assert!(matches!(decode(text.as_bytes()), Cow::Borrowed(t) if t == text));
            assert!(matches!(text.raw(), Cow::Borrowed(b) if b == text.as_bytes()));
            assert!(is_utf8(text));
        }
    }

    #[test]
    fn every_byte_comes_back() {
        // Every pair of bytes, so all cut and broken sequences of two.
        for a in 0..=255u8 {
            for b in 0..=255u8 {
                let bytes = [b'x', a, b, b'y'];
                assert_eq!(*decode(&bytes).raw(), bytes, "{bytes:?}");
            }
        }
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(*decode(&all).raw(), all[..]);
        assert_eq!(decode_vec(all.clone()).raw(), all);
    }

    #[test]
    fn utf8_of_a_stand_in_keeps_its_bytes() {
        let bytes = "a\u{10ff80}\u{10ffff}z".as_bytes();
        let text = decode(bytes);
        assert_eq!(*text.raw(), *bytes);
        assert!(is_utf8(&decode(b"ok")));
    }

    #[test]
    fn a_text_that_is_not_utf8_is_told_and_joins_by_bytes() {
        let cp1251 = decode(b"\xd1\xe5\xf0");
        assert!(!is_utf8(&cp1251));
        assert_eq!(*format!("<{cp1251}>").raw(), *b"<\xd1\xe5\xf0>");
        // The two halves of one UTF-8 character make it again.
        let joined = decode(b"\xc3").into_owned() + &decode(b"\xa9");
        assert_eq!(*joined.raw(), *"\u{e9}".as_bytes());
    }

    #[test]
    fn a_name_on_disk_keeps_the_bytes() {
        for bytes in [&b"de_dust2"[..], b"caf\xe9.wad", "\u{e9}".as_bytes()] {
            let text = decode(bytes);
            assert_eq!(*of_os(path(&text).as_os_str()).raw(), *bytes);
        }
    }

    #[test]
    fn a_cut_counts_bytes_and_keeps_a_part_of_a_character() {
        assert_eq!(cut("abc", 5), "abc");
        assert_eq!(*cut("ab\u{e9}c", 3).raw(), *b"ab\xc3");
        assert_eq!(*cut(&decode(b"\xff\xfe\xfd"), 2).raw(), *b"\xff\xfe");
    }
}
