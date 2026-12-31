//! Builds the staticlib, compiles tests/c/smoke.c against it with the system `cc`, and runs
//! it: start, one second, stop. No build-dependency is added for this. The staticlib is
//! built by a nested cargo into `<target>/c-smoke`, because `cargo test` does not build it.

use std::path::{Path, PathBuf};
use std::process::Command;

fn cc_available() -> bool {
    Command::new("cc")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

/// `<target>` from the test binary's path, which is `<target>/<profile>/deps/<name>`.
fn target_dir() -> PathBuf {
    let exe = std::env::current_exe().expect("test binary path");
    exe.parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .expect("target dir above the test binary")
        .to_path_buf()
}

#[test]
fn a_c_program_starts_a_server_and_stops_it() {
    let Some(bsp) = std::env::var_os("TINYHLDS_DE_DUST2").map(PathBuf::from) else {
        eprintln!("skipped: TINYHLDS_DE_DUST2 is not set");
        return;
    };
    if !cc_available() {
        eprintln!("skipped: no cc on PATH");
        return;
    }
    let game = bsp
        .parent()
        .and_then(Path::parent)
        .expect("TINYHLDS_DE_DUST2 is maps/<name>.bsp under the game folder");

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = target_dir().join("c-smoke");
    std::fs::create_dir_all(&out).expect("create the c-smoke dir");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let release = !cfg!(debug_assertions);
    let ffi_target = out.join("cargo-target");
    let mut build = Command::new(cargo);
    build
        .current_dir(&root)
        .args(["build", "-q", "-p", "tinyhlds-ffi", "--target-dir"])
        .arg(&ffi_target);
    if release {
        build.arg("--release");
    }
    assert!(
        build.status().expect("run cargo").success(),
        "building the staticlib failed"
    );
    let profile = if release { "release" } else { "debug" };
    let lib = ffi_target.join(profile).join("libtinyhlds_ffi.a");
    assert!(lib.is_file(), "no staticlib at {}", lib.display());

    let exe = out.join("smoke");
    let compile = Command::new("cc")
        .args(["-std=c99", "-Wall", "-Werror"])
        .arg("-I")
        .arg(root.join("include"))
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/c/smoke.c"))
        .arg(&lib)
        .args(["-lpthread", "-ldl", "-lm"])
        .arg("-o")
        .arg(&exe)
        .output()
        .expect("run cc");
    assert!(
        compile.status.success(),
        "cc failed:\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );

    let json = format!(
        r#"{{"game": "{}", "map": "de_dust2", "port": 0}}"#,
        game.display()
    );
    let run = Command::new(&exe).arg(json).output().expect("run smoke");
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert!(
        run.status.success(),
        "smoke failed:\n{stdout}\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(stdout.contains("listening for queries"), "{stdout}");
    assert!(stdout.contains("stopped"), "{stdout}");
}
