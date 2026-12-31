//! One function for each reader of outside input. Each takes any bytes, gives them to the
//! function that the server itself calls, and panics when the answer breaks a rule. It returns
//! whether the input got to the code that the target is for, past the checks in front of it.
//!
//! The fuzz targets call them, and so does `crates/tinyhlds/tests/fuzz_corpus.rs`, which runs
//! the committed corpus in the normal tests.

use gs_engine::cvars::Cvars;
use gs_engine::fs::GameFs;

mod files;
mod packets;
mod server;

pub use files::{decal, delta, delta_lst, hashpak, mdl, nav, spr, wad};
pub use packets::{netchan, query, rcon};
pub use server::{clc, connect, lists, moves};

pub type Target = fn(&[u8]) -> bool;

/// Every reader by the name of its target and of its corpus folder.
pub const TARGETS: [(&str, Target); 15] = [
    ("clc", clc),
    ("connect", connect),
    ("decal", decal),
    ("delta", delta),
    ("delta_lst", delta_lst),
    ("hashpak", hashpak),
    ("lists", lists),
    ("mdl", mdl),
    ("moves", moves),
    ("nav", nav),
    ("netchan", netchan),
    ("query", query),
    ("rcon", rcon),
    ("spr", spr),
    ("wad", wad),
];

/// Takes `N` bytes from the front, zeros where the input has ended.
fn take<const N: usize>(data: &mut &[u8]) -> [u8; N] {
    let (front, rest) = data.split_at(data.len().min(N));
    *data = rest;
    let mut out = [0; N];
    out[..front.len()].copy_from_slice(front);
    out
}

/// The next message of an input that holds several: a byte that the target reads, two bytes of
/// length, and the message. The last one may be shorter than its length.
fn step<'a>(data: &mut &'a [u8]) -> Option<(u8, &'a [u8])> {
    if data.is_empty() {
        return None;
    }
    let [kind, lo, hi] = take(data);
    let len = usize::from(u16::from_le_bytes([lo, hi])).min(data.len());
    let (message, rest) = data.split_at(len);
    *data = rest;
    Some((kind, message))
}

/// The committed `delta.lst`.
const DELTA_LST: &str = include_str!("../../testdata/delta.lst");

/// An empty game folder inside another empty folder, deleted at the end.
struct Folder {
    top: std::path::PathBuf,
}

impl Folder {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let top = std::env::temp_dir().join(format!("gs-fuzz-{}-{id}", std::process::id()));
        std::fs::create_dir_all(top.join("cstrike")).expect("a folder for the target");
        Self { top }
    }

    fn game(&self) -> std::path::PathBuf {
        self.top.join("cstrike")
    }

    fn fs(&self) -> GameFs {
        GameFs::new(vec![self.game()])
    }

    /// Nothing was written next to the game folder.
    fn check(&self) {
        let names = std::fs::read_dir(&self.top).expect("the folder of the target");
        assert_eq!(names.count(), 1, "a file outside the game folder");
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.top);
    }
}

/// The cvars of a server, with no text waiting for the console.
fn cvars() -> Cvars {
    let mut cvars = Cvars::engine();
    cvars.set_game_folder("cstrike");
    cvars
}
