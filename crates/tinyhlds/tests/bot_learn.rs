//! A running server with a map that has no .nav file: the first bot learns the map, writes
//! maps/NAME.nav, loads it, and the round restarts.
//!
//! The maps are our own (testdata/maps). The files in testdata/nav are the ones that the original server with its
//! wrote for the same maps, when `bot_add_ct` added its first bot. The areas depend on where the
//! bot stands, not on how the work is cut into frames, so the bytes are the same on every run.
//!
//! Every game folder here is a copy in the test's temporary folder. The models, sounds and
//! bot profiles come from the game of TINYHLDS_DE_DUST2; without it, or in a game without
//! BotProfile.db, the tests are skipped.

#[allow(dead_code)]
mod common;
#[allow(dead_code)]
mod play;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use play::Server;
use tinyhlds::Options;

fn testdata(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata")
        .join(file)
}

/// The game folder of TINYHLDS_DE_DUST2 when it has the bot profiles.
fn game_with_bots_or_skip(test: &str) -> Option<PathBuf> {
    let game = common::game_dir_or_skip(test)?;
    if !game.join("BotProfile.db").is_file() {
        eprintln!("skipped {test}: the game has no BotProfile.db");
        return None;
    }
    Some(game)
}

/// Copies the files below `from`, also those that are links, into real files below `to`.
/// A folder that `from` does not have is left out.
fn copy(from: &Path, to: &Path) {
    let Ok(entries) = std::fs::read_dir(from) else {
        return;
    };
    std::fs::create_dir_all(to).expect("a folder");
    for entry in entries {
        let entry = entry.expect("an entry");
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).expect("copy a game file");
        }
    }
}

/// A new game folder of the test's own with `map`, no .nav file, and copies of what the
/// game loads for a map and a bot from the folder `real`.
fn game_folder(real: &Path, dir: &str, map: &str) -> PathBuf {
    let game = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(dir);
    let maps = game.join("maps");
    if game.exists() {
        // An older run may have left the folder read-only.
        set_mode(&maps, 0o755);
        std::fs::remove_dir_all(&game).expect("an empty folder");
    }
    std::fs::create_dir_all(&maps).expect("the maps folder");
    // The game's own files go over those of the base game.
    for from in [real.join("../valve"), real.to_path_buf()] {
        for part in ["models", "sprites", "sound", "events"] {
            copy(&from.join(part), &game.join(part));
        }
    }
    for file in ["delta.lst", "decals.wad", "BotProfile.db"] {
        std::fs::copy(real.join(file), game.join(file)).expect("copy a game file");
    }
    std::fs::write(game.join("gfx.wad"), "WAD3").expect("gfx.wad");
    std::fs::write(game.join("game_init.cfg"), "bot_enable 1\n").expect("game_init.cfg");
    let bsp = format!("maps/{map}.bsp");
    std::fs::copy(testdata(&bsp), game.join(&bsp)).expect("the map");
    std::fs::copy(testdata("wads/testmap.wad"), game.join("testmap.wad")).expect("testmap.wad");
    game
}

/// Windows has no mode that stops writing into a folder: the test that needs one skips
/// itself there, since its write goes through.
#[cfg(not(unix))]
fn set_mode(_: &Path, _: u32) {}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    if path.exists() {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod");
    }
}

/// Starts the server on `map` and adds one bot.
fn start(game: &Path, map: &str) -> Server {
    let server = Server::with(Options {
        game: Some(game.to_path_buf()),
        cvars: vec![
            ("map".to_string(), map.to_string()),
            ("maxplayers".to_string(), "4".to_string()),
        ],
        ..common::dust2(game.to_path_buf(), 0)
    });
    for line in [
        "log on",
        "mp_logecho 1",
        "bot_join_after_player 0",
        "bot_add_ct",
    ] {
        server.console(line);
    }
    server
}

fn has(lines: &[(bool, String)], text: &str) -> bool {
    lines.iter().any(|(_, line)| line.contains(text))
}

/// Runs until a line has `text`, and says what the server logged when none comes.
fn wait_for(server: &mut Server, text: &str) {
    let mut seen = String::new();
    let found = server.run_until(120, |_, lines, _| {
        let found = has(lines, text);
        if !found {
            seen = lines.iter().map(|(_, line)| line.as_str()).collect();
        }
        found
    });
    assert!(found, "no {text:?} in:\n{seen}");
}

/// Runs for two seconds more, and gives all the lines of the server.
fn finish(mut server: Server) -> Vec<(bool, String)> {
    let until = Instant::now() + Duration::from_secs(2);
    server.run_until(3, |_, _, _| Instant::now() >= until);
    server.stop()
}

fn names_in(folder: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder).expect("the folder");
    let mut names: Vec<String> = entries
        .map(|e| {
            e.expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

#[test]
fn the_first_bot_learns_the_map_and_a_second_start_uses_the_file() {
    let test = "the_first_bot_learns_the_map_and_a_second_start_uses_the_file";
    let Some(real) = game_with_bots_or_skip(test) else {
        return;
    };
    for map in ["testroom", "laddertest", "wedge"] {
        let game = game_folder(&real, &format!("bot-learn-{map}"), map);
        let nav = game.join(format!("maps/{map}.nav"));
        let saved = format!("maps/{map}.nav' saved.");

        let mut server = start(&game, map);
        wait_for(&mut server, &saved);
        // The original restarts the round only when the new file loads.
        wait_for(&mut server, "Restart_Round");
        finish(server);
        let expected = std::fs::read(testdata(&format!("nav/{map}.nav"))).expect("reference");
        let ours = std::fs::read(&nav).expect("the server wrote the file");
        assert_eq!(ours, expected, "{map}");
        let names = names_in(&game.join("maps"));
        assert_eq!(names, [format!("{map}.bsp"), format!("{map}.nav")]);
        let first = std::fs::metadata(&nav).expect("the file");

        let mut server = start(&game, map);
        wait_for(&mut server, "joined team");
        let lines = finish(server);
        assert!(!has(&lines, "Size of bsp file"), "{map} was learned again");
        assert!(!has(&lines, "navigation map!"), "{map} did not load");
        assert!(!has(&lines, "Restart_Round"), "{map}");
        let second = std::fs::metadata(&nav).expect("the file");
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(first.ino(), second.ino(), "{map} was written again");
        }
        assert_eq!(
            first.modified().expect("a time"),
            second.modified().expect("a time"),
            "{map} was written again"
        );
        std::fs::remove_dir_all(&game).expect("remove the test's folder");
    }
}

#[test]
fn a_read_only_maps_folder_does_not_stop_the_server() {
    let test = "a_read_only_maps_folder_does_not_stop_the_server";
    let Some(real) = game_with_bots_or_skip(test) else {
        return;
    };
    let game = game_folder(&real, "bot-learn-read-only", "testroom");
    let maps = game.join("maps");
    set_mode(&maps, 0o555);
    if std::fs::write(maps.join("probe"), "").is_ok() {
        eprintln!("skipped: this user writes every folder");
        set_mode(&maps, 0o755);
        return;
    }
    let mut server = start(&game, "testroom");
    wait_for(&mut server, "Merging navigation areas");
    // The server still runs and takes commands.
    server.console("echo still here");
    wait_for(&mut server, "still here");
    let lines = finish(server);
    set_mode(&maps, 0o755);
    // The original does not look at whether the save worked: it says "saved" all the same,
    // and only a file that loads restarts the round.
    assert!(!has(&lines, "Size of bsp file"));
    assert!(!has(&lines, "Restart_Round"));
    assert_eq!(names_in(&maps), ["testroom.bsp"]);
    std::fs::remove_dir_all(&game).expect("remove the test's folder");
}
