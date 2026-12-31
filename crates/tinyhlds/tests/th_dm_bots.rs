//! 32 bots in deathmatch on the server itself, by scripts/dm_bots.sh.

#![cfg(all(unix, feature = "scripts"))]

#[allow(dead_code)]
mod common;

use std::path::Path;
use std::process::Command;

/// Runs the script for `seconds` of game time against this build's server and checks what
/// it prints.
fn run(test: &str, seconds: u32, mode: &str) {
    let Some(game) = common::game_dir_or_skip(test) else {
        eprintln!("skipped {test}: no game folder");
        return;
    };
    if !game.join("BotProfile.db").is_file() {
        eprintln!("skipped {test}: the game folder has no bots");
        return;
    }
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/dm_bots.sh");
    let out = Command::new(script)
        .arg(seconds.to_string())
        .arg(&game)
        .env("TINYHLDS_BIN", env!("CARGO_BIN_EXE_tinyhlds"))
        .env("DM_MODE", mode)
        .output()
        .expect("the script runs");
    let text = String::from_utf8_lossy(&out.stdout);
    println!("{text}");
    assert!(out.status.success(), "{text}");
    assert!(text.contains("script errors: 0\n"), "{text}");
    assert!(text.contains("crashes: no\n"), "{text}");
    let total = text
        .lines()
        .find(|l| l.starts_with("DM total:"))
        .expect("a total");
    let teams = text
        .lines()
        .find(|l| l.starts_with("DM teams:"))
        .expect("the teams");
    let value = |key: &str| -> f64 {
        let mut words = total.split(' ').chain(teams.split(' '));
        let word = words.find_map(|w| w.strip_prefix(key));
        word.and_then(|v| v.parse().ok()).expect("a number")
    };
    assert!(value("kills=") > 0.0 && value("respawns=") > 0.0, "{total}");
    assert!(value("longest_dead_seconds=") < 5.0, "{total}");
    assert_eq!(value("most_overlapping="), 0.0, "{total}");
    if mode == "ffa" {
        // Kills inside a team happen and count as any other.
        assert!(value("team_kills=") > 0.0, "{teams}");
        for none in ["penalised=", "punished=", "left=", "team_changes="] {
            assert_eq!(value(none), 0.0, "{teams}");
        }
    }
}

#[test]
fn t4_deathmatch_32_bots_for_a_minute() {
    run("dm-bots-short", 60, "teams");
}

#[test]
#[ignore = "ten minutes"]
fn t4_deathmatch_32_bots_for_ten_minutes() {
    run("dm-bots-long", 600, "teams");
}

#[test]
fn t4_deathmatch_free_for_all_32_bots_for_a_minute() {
    run("dm-bots-ffa", 60, "ffa");
}
