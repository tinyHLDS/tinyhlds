//! The one reader of C numbers and of the words of a text: Q_atoi, Q_atof and COM_Parse.
//!
//! The engine and the game read every cvar, command, map key and file with them, so a second reader
//! is a second behaviour. `scripts/lint_port.py` refuses one. `tests/the recording.rs` compares
//! these with the 32-bit C library and with the engine.

use crate::text::Text as _;

/// COM_TOKEN_LEN: the size of com_token, its NUL included.
pub const COM_TOKEN_LEN: usize = 2048;

/// The C library's atoi: (int)strtol(s, NULL, 10). Leading C whitespace,
/// a sign, then decimal digits; 0 when there are none. A value past the 32-bit
/// long of the i386 build saturates, as strtol does.
pub fn atoi(s: impl AsRef<[u8]>) -> i32 {
    let b = s.as_ref();
    let mut i = skip_space(b);
    let neg = match b.get(i) {
        Some(b'-') => {
            i += 1;
            true
        }
        Some(b'+') => {
            i += 1;
            false
        }
        _ => false,
    };
    let mut n: i64 = 0;
    while let Some(d) = b.get(i).filter(|c| c.is_ascii_digit()) {
        n = (n * 10 + i64::from(d - b'0')).min(i64::from(u32::MAX));
        i += 1;
    }
    let n = if neg { -n } else { n };
    n.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// The number that the C library's `strtoul(text, &end, 10)` of a 32-bit server gives as an int,
/// when it reads the whole text.
pub fn strtoul(text: &str) -> Option<i32> {
    let text = text.trim_start_matches([' ', '\t', '\n', '\x0b', '\x0c', '\r']);
    // lossy: only a sign or a digit is read
    let (negative, digits) = match text.as_bytes().first()? {
        b'-' => (true, &text[1..]),
        b'+' => (false, &text[1..]),
        _ => (false, text),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // A number that is too big gives ULONG_MAX, with any sign.
    let Ok(value) = digits.parse::<u32>() else {
        return Some(-1);
    };
    Some(if negative {
        value.wrapping_neg()
    } else {
        value
    } as i32)
}

/// The C library's atof: strtod's double, rounded once to the float the
/// caller stores.
pub fn atof(s: impl AsRef<[u8]>) -> f32 {
    atof_f64(s) as f32
}

/// Q_atof's double, for a caller that computes in double before it stores a float.
pub fn atof_f64(s: impl AsRef<[u8]>) -> f64 {
    strtod(s.as_ref())
}

/// The C isspace set, which strtod and strtol skip.
fn skip_space(b: &[u8]) -> usize {
    b.iter()
        .position(|c| !matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r'))
        .unwrap_or(b.len())
}

/// strtod in the C locale: the longest prefix after whitespace that is a decimal
/// or hex float, `inf`, `infinity` or `nan`, correctly rounded; 0 when there is none.
fn strtod(b: &[u8]) -> f64 {
    let b = &b[skip_space(b)..];
    let (neg, body) = match b.first() {
        Some(b'-') => (true, &b[1..]),
        Some(b'+') => (false, &b[1..]),
        _ => (false, b),
    };
    // No conversion (no digit, `.digit`, inf or nan after the sign) gives +0.0: glibc
    // strtod returns 0 with the end at the start, so "-" is not -0.0.
    let lower3 = body.get(..3).map(|p| p.to_ascii_lowercase());
    let converts = body.first().is_some_and(u8::is_ascii_digit)
        || (body.first() == Some(&b'.') && body.get(1).is_some_and(u8::is_ascii_digit))
        || matches!(lower3.as_deref(), Some(b"inf") | Some(b"nan"));
    if !converts {
        return 0.0;
    }
    let x = unsigned_strtod(body);
    if neg {
        -x
    } else {
        x
    }
}

fn unsigned_strtod(b: &[u8]) -> f64 {
    let lower = |n: usize| b.get(..n).map(|p| p.to_ascii_lowercase());
    if lower(8).as_deref() == Some(b"infinity") || lower(3).as_deref() == Some(b"inf") {
        return f64::INFINITY;
    }
    if lower(3).as_deref() == Some(b"nan") {
        return f64::NAN;
    }
    if lower(2).as_deref() == Some(b"0x") {
        if let Some(x) = hex_float(&b[2..]) {
            return x;
        }
        // "0x" with no hex digit after it reads as the 0 before the x.
        return 0.0;
    }
    let digits = |from: usize| b[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    let int = digits(0);
    let mut end = int;
    let mut frac = 0;
    if b.get(end) == Some(&b'.') {
        frac = digits(end + 1);
        end += 1 + frac;
    }
    if int + frac == 0 {
        return 0.0;
    }
    if matches!(b.get(end), Some(b'e' | b'E')) {
        let mut e = end + 1;
        if matches!(b.get(e), Some(b'+' | b'-')) {
            e += 1;
        }
        let exp = digits(e);
        if exp > 0 {
            end = e + exp;
        }
    }
    // Rust's parse rounds correctly, as glibc's strtod does; it takes "1." and ".5".
    std::str::from_utf8(&b[..end])
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0.0)
}

/// The hex float after "0x": hex digits, an optional `.` and more, then an
/// optional binary exponent `p`. None when there is no hex digit.
fn hex_float(b: &[u8]) -> Option<f64> {
    let mut mant: u64 = 0;
    let mut sticky = false;
    let mut exp: i64 = 0;
    let mut any = false;
    let mut i = 0;
    let mut seen_point = false;
    loop {
        match b.get(i) {
            Some(&c) if c.is_ascii_hexdigit() => {
                any = true;
                let d = u64::from((c as char).to_digit(16).unwrap_or(0));
                if mant >> 56 == 0 {
                    mant = mant << 4 | d;
                    if seen_point {
                        exp -= 4;
                    }
                } else {
                    sticky |= d != 0;
                    if !seen_point {
                        exp += 4;
                    }
                }
            }
            Some(b'.') if !seen_point => seen_point = true,
            _ => break,
        }
        i += 1;
    }
    if !any {
        return None;
    }
    if matches!(b.get(i), Some(b'p' | b'P')) {
        let mut e = i + 1;
        let neg = match b.get(e) {
            Some(b'-') => {
                e += 1;
                true
            }
            Some(b'+') => {
                e += 1;
                false
            }
            _ => false,
        };
        let start = e;
        let mut p: i64 = 0;
        while let Some(d) = b.get(e).filter(|c| c.is_ascii_digit()) {
            p = (p * 10 + i64::from(d - b'0')).min(100_000);
            e += 1;
        }
        if e > start {
            exp += if neg { -p } else { p };
        }
    }
    if mant == 0 && !sticky {
        // A zero mantissa is 0 whatever the exponent: 0x0p1024 is 0, not 0 * inf.
        return Some(0.0);
    }
    // 60 significant bits and a sticky bit round once, as the exact value would.
    let m = mant | u64::from(sticky);
    let exp = exp.clamp(-2000, 2000) as i32;
    if 64 - m.leading_zeros() as i32 + exp < -1021 {
        // Below the normal numbers the bits of a double count the units of 2^-1074.
        let shift = -1074 - exp;
        let units = match shift {
            ..=0 => m << -shift,
            1..=63 => {
                let (whole, rest, half) = (m >> shift, m & ((1 << shift) - 1), 1 << (shift - 1));
                whole + u64::from(rest > half || rest == half && whole & 1 == 1)
            }
            _ => 0,
        };
        return Some(f64::from_bits(units));
    }
    // In two steps, because 2^exp alone can be too small for a double.
    Some(m as f64 * 2f64.powi(exp / 2) * 2f64.powi(exp - exp / 2))
}

/// The string that the engine and ALLOC_STRING keep for a value of a map: the two characters `\n`
/// become a newline, and every other backslash stays. A value of 2047 bytes or more stops the
/// original engine with a Sys_Error. Here the text goes to the log, and the value is kept.
pub fn alloc_string(value: &str) -> String {
    if let Some(error) = too_long(value) {
        eprintln!("{error}");
    }
    value.replace("\\n", "\n")
}

/// The Sys_Error of the original for a value that does not fit in its 2048 bytes; the NUL counts,
/// and just 2048 is too much too.
fn too_long(value: &str) -> Option<String> {
    (value.raw().len() + 1 >= COM_TOKEN_LEN)
        .then(|| format!("Ed_StrPool_Alloc: Too long string allocated: {value}"))
}

/// The characters that are a word of their own. Only the reader of liblist.gam sets
/// com_ignorecolons, which takes the colon out.
fn is_single(c: u8) -> bool {
    matches!(c, b'{' | b'}' | b')' | b'(' | b'\'' | b',' | b':')
}

/// The next word of `data` from `pos`, into `token`, and where the one after it starts. None at
/// the end of the text, which a NUL byte is too. `quotes` is com_last_in_quotes_data: a quoted
/// word is cut at COM_TOKEN_LEN - 1 bytes, and the next call reads its rest.
pub fn com_parse(
    data: &[u8],
    mut pos: usize,
    quotes: &mut bool,
    token: &mut Vec<u8>,
) -> Option<usize> {
    let at = |i: usize| data.get(i).copied().unwrap_or(0);
    token.clear();
    if !std::mem::take(quotes) {
        loop {
            while at(pos) <= b' ' {
                if at(pos) == 0 {
                    return None;
                }
                pos += 1;
            }
            if at(pos) != b'/' || at(pos + 1) != b'/' {
                break;
            }
            while at(pos) != 0 && at(pos) != b'\n' {
                pos += 1;
            }
        }
        if at(pos) != b'"' {
            loop {
                let c = at(pos);
                token.push(c);
                pos += 1;
                let next = at(pos);
                if is_single(c)
                    || is_single(next)
                    || next <= b' '
                    || token.len() == COM_TOKEN_LEN - 1
                {
                    return Some(pos);
                }
            }
        }
        pos += 1;
    }
    loop {
        match at(pos) {
            0 => return Some(pos),
            b'"' => return Some(pos + 1),
            c => token.push(c),
        }
        pos += 1;
        if token.len() == COM_TOKEN_LEN - 1 {
            *quotes = true;
            return Some(pos);
        }
    }
}

/// It asks whether non-whitespace remains before the end of this C line.
/// `isalnum` is redundant in the C condition because an alphanumeric byte is
/// never `isspace`, including the high bytes that arrive from a command file.
pub fn token_waiting(buffer: &[u8]) -> bool {
    buffer
        .iter()
        .take_while(|&&c| c != b'\n' && c != 0)
        .any(|&c| !matches!(c, b' ' | b'\t' | 0x0b | 0x0c | b'\r'))
}

/// The lines of a text: each up to a control character that is no tab, cut at
/// COM_TOKEN_LEN - 1 bytes. A NUL byte ends the text. Only the first line can be empty, because
/// the engine skips every line end after a line.
pub fn com_lines(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let text = data.split(|&b| b == 0).next().unwrap_or_default();
    let end = |b: &u8| *b < b' ' && *b != b'\t';
    let empty = text.first().is_some_and(end).then_some(&text[..0]);
    let lines = text.split(end);
    (empty.into_iter()).chain(lines.flat_map(|line| line.chunks(COM_TOKEN_LEN - 1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alloc_string_turns_a_backslash_n_into_a_newline_and_keeps_other_escapes() {
        assert_eq!(alloc_string("a\\nb"), "a\nb");
        assert_eq!(alloc_string("a\\tb"), "a\\tb");
        assert_eq!(alloc_string("a\\\\b"), "a\\\\b");
        // Only the second backslash belongs to the n.
        assert_eq!(alloc_string("a\\\\nb"), "a\\\nb");
        assert_eq!(alloc_string("end\\"), "end\\");
        assert_eq!(alloc_string("plain"), "plain");
    }

    /// The longest value that the original engine keeps has 2046 bytes.
    #[test]
    fn a_value_too_long_for_the_string_pool_is_told_and_kept() {
        assert_eq!(too_long(&"a".repeat(2046)), None);
        let long = "a".repeat(2047);
        let error = format!("Ed_StrPool_Alloc: Too long string allocated: {long}");
        assert_eq!(too_long(&long), Some(error));
        assert_eq!(alloc_string(&long), long);
    }

    #[test]
    fn atoi_stops_at_the_limits() {
        assert_eq!(atoi(b"  12abc"), 12);
        assert_eq!(atoi(b"-7"), -7);
        assert_eq!(atoi(b"x"), 0);
        assert_eq!(atoi(b"4294967295"), i32::MAX);
        assert_eq!(atoi(b"-99999999999999999999"), i32::MIN);
    }

    #[test]
    fn strtoul_reads_a_whole_text_or_nothing() {
        assert_eq!(strtoul(" +12"), Some(12));
        assert_eq!(strtoul("-1"), Some(-1));
        assert_eq!(strtoul("4294967295"), Some(-1));
        assert_eq!(strtoul("99999999999999999999"), Some(-1));
        for text in ["", "-", "12abc", "x"] {
            assert_eq!(strtoul(text), None, "{text:?}");
        }
    }

    #[test]
    fn token_waiting_stops_at_a_c_line_end() {
        assert!(!token_waiting(b" \t\x0b\x0c\r\nnext"));
        assert!(!token_waiting(b" \t\0next"));
        assert!(token_waiting(b" \tword"));
        assert!(token_waiting(&[0xff]));
    }
}
