//! Shared helpers for the gs-studio tests and bench: the player model folder and
//! a zero pose. The in-memory models come from `gs_studio::testmodel`.
#![allow(dead_code)]

use gs_studio::Pose;
use std::path::{Path, PathBuf};

/// The folder named by `TINYHLDS_PLAYER_MODELS`, when it is a directory.
pub fn player_models_dir() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("TINYHLDS_PLAYER_MODELS")?);
    dir.is_dir().then_some(dir)
}

/// Every `.mdl` file under `dir`, recursively, in sorted order.
pub fn find_mdls(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "mdl") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// A pose with every input zero: the bone at its default, the origin at 0.
pub fn zero_pose() -> Pose {
    Pose {
        frame: 0.0,
        sequence: 0,
        angles: [0.0; 3],
        origin: [0.0; 3],
        controller: [0; 4],
        blending: [0; 2],
        yaw: 0.0,
        pitch: 0.0,
        gaitsequence: 0,
        gaityaw: None,
        drawn: None,
    }
}
