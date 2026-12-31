//! The engine: the server loop, clients and their signon, the network thread, edicts,
//! physics, snapshots, cvars, commands and the file system.

/// The version of tinyhlds: the name of the release, which its workflow sets, or the one of the crate.
pub const VERSION: &str = match option_env!("TINYHLDS_VERSION") {
    Some(release) => release,
    None => env!("CARGO_PKG_VERSION"),
};

pub mod buildnum;
pub mod clc_move;
pub mod cmd;
pub mod connect;
pub mod connectionless;
pub mod consistency;
pub mod custom;
pub mod cvars;
pub mod decals;
mod dlfile;
pub mod edict;
pub mod entity_image;
pub mod events;
pub mod filecheck;
pub mod frame_stats;
pub mod frames;
pub mod fs;
mod fs_os;
pub mod hashpak;
pub mod idle;
pub mod ipfilter;
pub mod log;
pub mod messages;
pub mod mod_known;
mod monster_move;
pub mod movevars;
pub mod multicast;
pub mod net;
pub mod netthread;
pub mod phys;
pub mod pm_links;
pub mod precache;
mod queries;
pub mod random;
pub mod rcon;
pub mod resources;
pub mod rng;
pub mod save;
mod save_write;
mod security;
pub mod server;
pub mod server_log;
pub mod shutdown;
pub mod signon;
pub mod sound;
pub mod spawn;
pub mod stdin;
pub mod studio_trace;
pub mod svcmd;
pub mod terminal;
#[cfg(test)]
mod text_borders_tests;
pub mod textconsole;
mod texture;
pub mod tick;
pub mod unlag;
mod upload;
pub mod user_cmd;
pub mod userban;
pub mod userinfo;
pub mod version;
mod voice;
#[cfg(windows)]
mod win;
pub mod world;
