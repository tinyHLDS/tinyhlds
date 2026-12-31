//! The `map` and `changelevel` console commands: the original messages, and the level change they
//! leave pending for the sim thread.

use std::fs;
use std::path::PathBuf;

use gs_engine::cmd::{Console, Env};
use gs_engine::cvars::Cvars;
use gs_engine::fs::GameFs;
use gs_engine::svcmd::{LevelChange, SvView};

/// A game folder under the test target directory, with one empty map in `maps/`.
fn game_dir(name: &str, maps: &[&str]) -> GameFs {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("maps")).unwrap();
    for map in maps {
        fs::write(dir.join(format!("maps/{map}.bsp")), b"bsp").unwrap();
    }
    GameFs::new(vec![dir])
}

/// Runs one console line against `sv`, returning what it printed.
fn run(files: &GameFs, sv: &mut SvView, line: &str) -> String {
    let mut console = Console::new();
    let mut cvars = Cvars::engine();
    let mut out = String::new();
    {
        let mut env = Env {
            cvars: &mut cvars,
            files: Some(files),
            out: &mut out,
            sv: Some(sv),
            meta: None,
            game: None,
            engine_hooks: None,
        };
        console.execute_string(&mut env, line.as_bytes());
    }
    out
}

fn active() -> SvView {
    SvView {
        active: true,
        map: "de_dust2".into(),
        ..Default::default()
    }
}

#[test]
fn map_with_no_argument_prints_its_usage_and_changes_nothing() {
    let files = game_dir("map-usage", &["de_dust2"]);
    let mut sv = active();
    assert_eq!(
        run(&files, &mut sv, "map"),
        "map <levelname> : changes server to specified map\n"
    );
    assert_eq!(sv.level_change, None);
}

#[test]
fn map_of_a_missing_map_says_not_found_and_changes_nothing() {
    let files = game_dir("map-missing", &["de_dust2"]);
    let mut sv = active();
    assert_eq!(
        run(&files, &mut sv, "map de_nope"),
        "map change failed: 'de_nope' not found on server.\n"
    );
    assert_eq!(sv.level_change, None);
}

#[test]
fn map_strips_a_bsp_extension_before_the_check() {
    let files = game_dir("map-bsp", &["de_aztec"]);
    let mut sv = active();
    assert_eq!(run(&files, &mut sv, "map de_aztec.BSP"), "");
    assert_eq!(
        sv.level_change,
        Some(LevelChange::Map("de_aztec".to_string()))
    );
}

#[test]
fn map_with_a_real_map_leaves_a_map_change_pending() {
    let files = game_dir("map-real", &["de_dust2", "de_aztec"]);
    let mut sv = active();
    assert_eq!(run(&files, &mut sv, "map de_aztec"), "");
    assert_eq!(
        sv.level_change,
        Some(LevelChange::Map("de_aztec".to_string()))
    );
}

#[test]
fn map_with_a_command_string_over_54_bytes_is_refused() {
    let files = game_dir("map-long", &["de_dust2"]);
    let mut sv = active();
    let long = "x".repeat(55);
    assert_eq!(
        run(&files, &mut sv, &format!("map {long}")),
        "map change failed: command string is too long.\n"
    );
    assert_eq!(sv.level_change, None);
}

#[test]
fn changelevel_with_no_argument_prints_its_usage() {
    let files = game_dir("changelevel-usage", &["de_dust2"]);
    let mut sv = active();
    assert_eq!(
        run(&files, &mut sv, "changelevel"),
        "changelevel <levelname> : continue game on a new level\n"
    );
    assert_eq!(sv.level_change, None);
}

#[test]
fn changelevel_of_a_missing_map_says_not_found_and_changes_nothing() {
    let files = game_dir("changelevel-missing", &["de_dust2"]);
    let mut sv = active();
    assert_eq!(
        run(&files, &mut sv, "changelevel de_nope"),
        "changelevel failed: 'de_nope' not found on server.\n"
    );
    assert_eq!(sv.level_change, None);
}

#[test]
fn changelevel_does_not_strip_a_bsp_extension() {
    let files = game_dir("changelevel-bsp", &["de_aztec"]);
    let mut sv = active();
    assert_eq!(
        run(&files, &mut sv, "changelevel de_aztec.bsp"),
        "changelevel failed: 'de_aztec.bsp' not found on server.\n"
    );
    assert_eq!(sv.level_change, None);
}

#[test]
fn changelevel_with_a_real_map_leaves_a_changelevel_pending() {
    let files = game_dir("changelevel-real", &["de_dust2", "de_aztec"]);
    let mut sv = active();
    assert_eq!(run(&files, &mut sv, "changelevel de_aztec"), "");
    assert_eq!(
        sv.level_change,
        Some(LevelChange::Changelevel("de_aztec".to_string()))
    );
}

#[test]
fn changelevel_without_a_server_says_only_the_server_may_changelevel() {
    let files = game_dir("changelevel-inactive", &["de_aztec"]);
    let mut sv = SvView::default();
    assert_eq!(
        run(&files, &mut sv, "changelevel de_aztec"),
        "Only the server may changelevel\n"
    );
    assert_eq!(sv.level_change, None);
}
