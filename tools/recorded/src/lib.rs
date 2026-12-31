//! The expected results in `testdata/recorded`, for the tests. Each file is the output of one
//! run of the original game's own functions, over random but fixed inputs.

use std::io::Read;
use std::path::{Path, PathBuf};

pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(name: &str) -> Option<String> {
    let path = repo_root().join(format!("testdata/recorded/{name}.bz2"));
    let file = std::fs::File::open(path).ok()?;
    let mut text = String::new();
    bzip2::read::BzDecoder::new(file)
        .read_to_string(&mut text)
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    Some(text)
}

/// The recording of this name.
pub fn recorded(name: &str) -> String {
    read(name).unwrap_or_else(|| panic!("testdata/recorded/{name}.bz2 is missing"))
}

/// The recording of `kind` on one of our maps.
pub fn on_map(kind: &str, map: &Path) -> String {
    let map = map.file_stem().expect("a map file").to_string_lossy();
    recorded(&format!("{kind}-{map}"))
}

/// The recording of `kind` for a model of the game, or None for another version of the file.
pub fn on_model(kind: &str, model: &[u8]) -> Option<String> {
    // FNV-1a, which names the file.
    let hash = model.iter().fold(0xcbf2_9ce4_8422_2325, |hash: u64, &b| {
        (hash ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    });
    let text = read(&format!("{kind}-{hash:016x}"));
    if text.is_none() {
        eprintln!("skipping: no recording of {kind} for this version of the model");
    }
    text
}

/// Our maps that have recordings.
pub fn maps() -> [(&'static str, PathBuf); 4] {
    ["testroom", "wedge", "watertest", "laddertest"]
        .map(|name| (name, repo_root().join(format!("testdata/maps/{name}.bsp"))))
}
