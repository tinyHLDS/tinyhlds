//! Which game paths are safe to hand to Windows.
//!
//! Players, plugins and game files name files. Windows gives some names another meaning than
//! the text has: `CON` and `NUL` are devices in every folder, `name:stream` is a second stream
//! of a file, `C:` starts at a drive, a dot or a space at the end is dropped, and `\\` is a
//! separator as `/` is. Such a path is refused, so that the file that opens is the one that
//! was checked.

/// Whether `rel` may name a file here: always, except on Windows, where [`is_plain`] decides.
pub fn allowed(rel: &str) -> bool {
    !cfg!(windows) || is_plain(rel)
}

/// Whether every part of `rel` means to Windows what it says. `.` and `..` are left to the
/// caller, which refuses the second where it must.
pub fn is_plain(rel: &str) -> bool {
    rel.split(['/', '\\'])
        .all(|part| matches!(part, "" | "." | "..") || is_plain_name(part))
}

fn is_plain_name(name: &str) -> bool {
    if name.ends_with(['.', ' '])
        || name.contains(|c: char| c < ' ' || matches!(c, ':' | '<' | '>' | '"' | '|' | '?' | '*'))
    {
        return false;
    }
    // A device name stays one with any extension, and with spaces before the dot.
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    let is = |device: &str| stem.eq_ignore_ascii_case(device);
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$", "CLOCK$"]
        .iter()
        .any(|device| is(device))
    {
        return false;
    }
    let mut chars = stem.chars();
    let prefix: String = chars.by_ref().take(3).collect();
    let port = prefix.eq_ignore_ascii_case("COM") || prefix.eq_ignore_ascii_case("LPT");
    let number = matches!(
        chars.next(),
        Some('0'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}')
    );
    !(port && number && chars.next().is_none())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_paths_are_plain() {
        for path in [
            "maps/de_dust2.bsp",
            "/models/hostage.mdl",
            "gfx\\env\\desertbk.tga",
            "./sound/../x",
            "console.log",
            "com10.txt",
            "nullable",
            "a.b.c",
            "Сервер.txt",
            "",
        ] {
            assert!(is_plain(path), "{path:?}");
        }
    }

    #[test]
    fn devices_streams_drives_and_dropped_ends_are_not() {
        for path in [
            "CON",
            "nul",
            "maps/Nul.bsp",
            "aux .txt",
            "com1",
            "LPT9.log",
            "com\u{b9}",
            "conin$",
            "server.cfg.",
            "server.cfg ",
            "server.cfg::$DATA",
            "server.cfg:stream",
            "C:/windows/win.ini",
            "c:win.ini",
            "\\\\?\\C:\\x",
            ".. /x",
            ".../x",
            "a\0b",
            "a\nb",
            "a|b",
            "a*",
            "a?",
        ] {
            assert!(!is_plain(path), "{path:?}");
        }
    }
}
