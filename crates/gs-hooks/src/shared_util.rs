//! The text helpers, used by the map cycle, the bot files and the navigation mesh.

/// `sizeof(s_shared_token) - 1`.
const TOKEN_MAX: usize = 1499;

fn is_single(b: u8) -> bool {
    matches!(b, b'{' | b'}' | b')' | b'(' | b'\'' | b',')
}

/// Reads the next token of `data` into `token`, which is SharedGetToken. Returns the text after the
/// token, or `None` at the end. A NUL byte or the end of the slice ends the text. The original
/// compares signed characters, so bytes from 0x80 count as white space.
pub fn shared_parse<'a>(data: &'a [u8], token: &mut Vec<u8>) -> Option<&'a [u8]> {
    token.clear();
    let at = |i: usize| data.get(i).copied().unwrap_or(0);
    let mut i = 0;
    loop {
        while (at(i) as i8) <= b' ' as i8 {
            if at(i) == 0 {
                return None;
            }
            i += 1;
        }
        if at(i) != b'/' || at(i + 1) != b'/' {
            break;
        }
        while at(i) != 0 && at(i) != b'\n' {
            i += 1;
        }
    }
    let rest = |i: usize| data.get(i..).unwrap_or_default();
    if at(i) == b'"' {
        loop {
            i += 1;
            if at(i) == b'"' || at(i) == 0 {
                return Some(rest(i + 1));
            }
            if token.len() < TOKEN_MAX {
                token.push(at(i));
            }
        }
    }
    if is_single(at(i)) {
        token.push(at(i));
        return Some(rest(i + 1));
    }
    loop {
        if token.len() < TOKEN_MAX {
            token.push(at(i));
        }
        i += 1;
        if is_single(at(i)) || (at(i) as i8) <= b' ' as i8 {
            return Some(rest(i));
        }
    }
}

/// The `%g` of printf: six digits, without zeros at the end.
pub fn fmt_g(v: f64) -> String {
    if !v.is_finite() {
        let text = if v.is_nan() { "nan" } else { "inf" };
        return format!("{}{text}", if v.is_sign_negative() { "-" } else { "" });
    }
    // Rust's `e` format rounds like C, and its exponent decides between the two forms.
    let scientific = format!("{v:.5e}");
    let (digits, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let trim = |s: &str| match s.contains('.') {
        true => s.trim_end_matches('0').trim_end_matches('.').to_owned(),
        false => s.to_owned(),
    };
    if (-4..6).contains(&exponent) {
        return trim(&format!("{v:.*}", (5 - exponent) as usize));
    }
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{}e{sign}{:02}", trim(digits), exponent.abs())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(text: &[u8]) -> Vec<Vec<u8>> {
        let (mut rest, mut token, mut all) = (text, Vec::new(), Vec::new());
        while let Some(after) = shared_parse(rest, &mut token) {
            all.push(token.clone());
            rest = after;
        }
        all
    }

    /// The original holds a token in 1500 bytes with the NUL, and cuts what does not fit.
    // Test: SharedParse.RegularWordOverflow, SharedParse.QuotedStringOverflow
    #[test]
    fn a_token_that_is_too_long_is_cut() {
        assert_eq!(tokens(&[b'A'; 5000]), [vec![b'A'; 1499]]);
        let quoted = [b"\"".as_slice(), &[b'B'; 5000], b"\""].concat();
        assert_eq!(tokens(&quoted), [vec![b'B'; 1499]]);
    }

    // Test: SharedParse.NormalTokensStillWork
    #[test]
    fn words_quoted_text_and_a_comma_are_tokens() {
        assert_eq!(
            tokens(b"  primaryWeapon   \"hello world\"  , "),
            [&b"primaryWeapon"[..], b"hello world", b","]
        );
    }

    #[test]
    fn tokens_comments_quotes_and_single_characters() {
        assert_eq!(
            tokens(b" 2 // two\n\"a b\" {x,\xff y\0z"),
            [&b"2"[..], b"a b", b"{", b"x", b",", b"y"]
        );
        assert_eq!(tokens(b"\"open"), [b"open"]);
        assert_eq!(tokens(b"\"\" a"), [&b""[..], b"a"]);
        assert_eq!(tokens(&[b'x'; 2000]), [vec![b'x'; 1499]]);
        assert!(tokens(b"// only a comment").is_empty());
    }

    #[test]
    fn fmt_g_prints_six_digits() {
        let cases = [
            (0.0, "0"),
            (-0.0, "-0"),
            (100.0, "100"),
            (-1520.5, "-1520.5"),
            (0.1f32 as f64, "0.1"),
            (999999.5, "1e+06"),
            (123456.7, "123457"),
            (0.0001, "0.0001"),
            (0.00001234, "1.234e-05"),
            (-2.5e20, "-2.5e+20"),
            (f64::INFINITY, "inf"),
            (-f64::NAN, "-nan"),
        ];
        for (value, text) in cases {
            assert_eq!(fmt_g(value), text);
        }
    }
}
