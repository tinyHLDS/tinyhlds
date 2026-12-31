//! Voice between old clients, which speak and hear Speex frames, and new Steam clients,
//! which speak and hear Opus in Steam voice packets.
//!
//! `addons/th/configs/voice.toml` turns it on. The engine passes packets on as they are to
//! listeners of the speaker's kind, and has the [`Worker`] convert them for the others.

mod codec;
mod config;
mod convert;
pub mod packet;
mod rate;
mod worker;

pub use codec::{
    OpusDecoder, OpusEncoder, SpeexDecoder, SpeexEncoder, FRAME, SAMPLE_RATE, SPEEX_FRAME_BYTES,
};
pub use config::{Config, SHIPPED};
pub use convert::Converter;
pub use rate::Rate;
pub use worker::{Done, Job, Worker};

/// What a client speaks and understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Bare Speex frames, as old clients do.
    Speex,
    /// Steam voice packets with Opus.
    Opus,
}

/// The first game build that speaks Opus is the one above this.
const LAST_SPEEX_BUILD: i64 = 4554;

/// The kind of a client that gave `version` as its `sv_version`: the build number stands
/// behind the last comma. None when it says nothing new.
pub fn kind_of_version(version: &str) -> Option<Kind> {
    let (_, build) = version.rsplit_once(',')?;
    let digits = build.trim_start();
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    let build: i64 = digits[..end].parse().ok()?;
    (build > LAST_SPEEX_BUILD).then_some(Kind::Opus)
}
