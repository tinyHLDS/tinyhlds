//! Shared setup for the tinyhlds integration tests.

use std::path::PathBuf;

use tinyhlds::{Level, Log, Options};

/// The game folder of `TINYHLDS_DE_DUST2` (`<game>/maps/de_dust2.bsp`), or None with a
/// message saying the test is skipped.
pub fn game_dir_or_skip(test: &str) -> Option<PathBuf> {
    let Some(bsp) = std::env::var_os("TINYHLDS_DE_DUST2").map(PathBuf::from) else {
        eprintln!("skipped {test}: TINYHLDS_DE_DUST2 is not set");
        return None;
    };
    let game = bsp.parent()?.parent()?.to_path_buf();
    Some(game)
}

/// Options for de_dust2 on `port` (0 for a free one), with the game folder `game`.
pub fn dust2(game: PathBuf, port: u16) -> Options {
    Options {
        game: Some(game),
        ip: Some(std::net::Ipv4Addr::LOCALHOST),
        port: Some(port),
        cvars: vec![
            ("map".to_string(), "de_dust2".to_string()),
            ("maxplayers".to_string(), "32".to_string()),
        ],
        ..Options::default()
    }
}

/// The line about one slow frame, which a debug build or a busy machine may log. The line
/// about a plugin that was paused for it is not one: its hooks no longer run.
#[allow(dead_code)]
pub fn slow_frame(line: &str) -> bool {
    line.contains("over budget") && !line.contains("paused after")
}

/// A sink that drops everything.
pub fn quiet() -> Log {
    Box::new(|_: Level, _: &str| {})
}
