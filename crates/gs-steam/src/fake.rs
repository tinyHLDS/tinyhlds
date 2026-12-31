//! A stand-in for `steamclient.so`, for tests. It writes each call it gets to
//! `<library>.log`, and takes what Steam should report next from `<library>.cmd`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

const SOURCE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/fake/steamclient.cpp");

/// Builds the library into `dir`, which must exist. Panics when the compiler fails.
/// `TINYHLDS_FAKE_STEAM` names a library that was built before, for a system without a
/// compiler; it is copied into `dir`.
pub fn build(dir: &Path) -> PathBuf {
    let out = dir.join(crate::LIBRARY);
    if let Some(built) = std::env::var_os("TINYHLDS_FAKE_STEAM") {
        std::fs::copy(built, &out).expect("the fake Steam library is copied");
        return out;
    }
    let system: &[&str] = if cfg!(windows) {
        &["-static", "-o"]
    } else {
        &["-fPIC", "-o"]
    };
    let status = Command::new(std::env::var("CXX").unwrap_or_else(|_| "c++".into()))
        .args(["-shared", "-O1", "-fno-exceptions", "-fno-rtti"])
        .args(system)
        .arg(&out)
        .arg(SOURCE)
        .args((!cfg!(windows)).then_some("-ldl"))
        .status()
        .expect("the C++ compiler runs");
    assert!(status.success(), "the fake Steam library compiles");
    out
}

/// Has the library report `command` at its next callback poll.
pub fn command(library: &Path, command: &str) {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(with_suffix(library, ".cmd"))
        .expect("the command file opens");
    writeln!(file, "{command}").expect("the command is written");
}

/// The calls the library has had.
pub fn log(library: &Path) -> String {
    std::fs::read_to_string(with_suffix(library, ".log")).unwrap_or_default()
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}
