//! `--scripts DIR`: the example scripts load with no error, and a bad script is logged and
//! skipped while the server keeps running. Needs `--features scripts` and TINYHLDS_DE_DUST2.

#![cfg(feature = "scripts")]

#[allow(dead_code)]
mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tinyhlds::{start, Level, Log, Options};

/// Starts de_dust2 with `dir` as the scripts folder. Returns the error lines logged.
fn start_with_scripts(game: PathBuf, dir: &Path) -> Vec<String> {
    let errors = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&errors);
    let log: Log = Box::new(move |level: Level, msg: &str| {
        if matches!(level, Level::Error) {
            sink.lock().unwrap().push(msg.to_string());
        }
    });
    let opts = Options {
        scripts: Some(dir.to_path_buf()),
        ..common::dust2(game, 0)
    };
    let running = start(opts, log).expect("server starts");
    running.stop().expect("server stops");
    let lines = errors.lock().unwrap().clone();
    lines
}

fn examples_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/scripts/examples")
}

#[test]
fn the_example_scripts_load_without_errors() {
    let Some(game) = common::game_dir_or_skip("the_example_scripts_load_without_errors") else {
        return;
    };
    let errors = start_with_scripts(game, &examples_dir());
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
}

#[test]
fn a_bad_script_is_logged_and_skipped() {
    let Some(game) = common::game_dir_or_skip("a_bad_script_is_logged_and_skipped") else {
        return;
    };
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("bad-scripts");
    std::fs::create_dir_all(&dir).expect("create dir");
    std::fs::write(dir.join("a_bad.lua"), "this is not lua(").expect("write bad");
    std::fs::write(dir.join("b_good.lua"), "hl.on_think(function() end)").expect("write good");
    let errors = start_with_scripts(game, &dir);
    assert_eq!(errors.len(), 1, "errors: {errors:?}");
    assert!(
        errors[0].contains("a_bad.lua") && errors[0].contains("skipped"),
        "{}",
        errors[0]
    );
}

#[test]
fn t12_a_description_file_in_the_scripts_folder_is_not_run() {
    let Some(game) = common::game_dir_or_skip("t12_a_description_file_in_the_scripts_folder")
    else {
        return;
    };
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("described-scripts");
    std::fs::create_dir_all(&dir).expect("create dir");
    std::fs::write(dir.join("bank.d.lua"), "this is not lua(").expect("write");
    let errors = start_with_scripts(game, &dir);
    assert!(errors.is_empty(), "errors: {errors:?}");
}

#[test]
fn a_missing_scripts_dir_is_logged_and_the_server_still_starts() {
    let Some(game) = common::game_dir_or_skip("a_missing_scripts_dir_is_logged") else {
        return;
    };
    let errors = start_with_scripts(game, Path::new("/nonexistent/tinyhlds-scripts"));
    assert_eq!(errors.len(), 1, "errors: {errors:?}");
    assert!(
        errors[0].contains("cannot read scripts dir"),
        "{}",
        errors[0]
    );
}
