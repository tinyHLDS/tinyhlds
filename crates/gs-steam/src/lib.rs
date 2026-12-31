//! The connection to Steam. Steam's own library, `steamclient.so` or `steamclient64.dll`, is
//! loaded at run time when the owner of the server has it; it is never shipped. All its calls run on one thread
//! ([`Worker`]), and the server only exchanges messages with that thread.

mod callbacks;
mod config;
#[cfg(feature = "fake")]
pub mod fake;
mod ffi;
#[cfg(windows)]
mod win;
mod worker;

use std::path::{Path, PathBuf};

pub use config::{Config, SHIPPED};
pub use worker::{Details, Event, PacketSink, Session, Verdict, Worker};

/// The name of Steam's library.
pub const LIBRARY: &str = if cfg!(windows) {
    "steamclient64.dll"
} else {
    "steamclient.so"
};

/// Where the library is looked for when steam.toml names none. `server` is the folder that
/// holds the game folder. On Windows: beside the program, then where Steam is installed.
/// Elsewhere: linux64/ beside the game folder, then ~/.steam/sdk64/.
pub fn places(server: Option<&Path>) -> Vec<PathBuf> {
    #[cfg(windows)]
    let folders = {
        let _ = server;
        let program = std::env::current_exe().ok();
        let program = program.and_then(|exe| exe.parent().map(Path::to_path_buf));
        program.into_iter().chain(win::steam_folders())
    };
    #[cfg(not(windows))]
    let folders = {
        let home = std::env::var_os("HOME");
        let home = home.map(|home| PathBuf::from(home).join(".steam/sdk64"));
        server
            .map(|dir| dir.join("linux64"))
            .into_iter()
            .chain(home)
    };
    folders.map(|dir| dir.join(LIBRARY)).collect()
}
