//! MDL version 10 models: bone setup and hitboxes for Half-Life studio models.
//!
//! `Model::parse` checks the header and every table it later indexes, so a malformed file is an
//! error, not a panic. `Model::bone_transforms_into` poses the bones (the blending interface's
//! setup, from the original game), and `Model::hitboxes_into` builds the hitbox hulls through them
//! (the original engine); `Hull::trace` traces a segment through one hull. The hull and bone
//! functions write into the caller's buffers. `player_blend` is R_StudioPlayerBlend. The tests
//! compare the results bit for bit with recorded results of the original.
//!
//! The `testmodel` cargo feature (off by default) adds `testmodel`, a builder
//! for minimal in-memory models for tests in this and other crates.

use std::fmt;

mod blend;
mod bones;
mod bounds;
mod data;
mod hitbox;
mod mdl;
#[cfg(feature = "testmodel")]
pub mod testmodel;

pub use blend::player_blend;
pub use bones::{BoneMatrix, Drawn, LastSequence, Pose, Stance};
pub use data::Blocks;
pub use hitbox::Hull;
pub use mdl::{body_variations, BoneController, Model, SeqDesc, StudioEvent};

/// Why a model could not be parsed or posed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StudioError {
    /// The file does not start with the IDST magic.
    BadMagic,
    /// The header version is not 10.
    BadVersion { found: i32 },
    /// A read of `len` bytes at `offset` runs past the end of the file.
    Truncated { offset: usize, len: usize },
    /// A count or index in the file is out of range.
    Malformed(&'static str),
    /// The pose asks for something the model cannot pose.
    BadPose(&'static str),
}

impl fmt::Display for StudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StudioError::BadMagic => write!(f, "not an IDST studio model"),
            StudioError::BadVersion { found } => write!(f, "studio version {found}, expected 10"),
            StudioError::Truncated { offset, len } => {
                write!(
                    f,
                    "{len} bytes at offset {offset} run past the end of the file"
                )
            }
            StudioError::Malformed(what) => write!(f, "malformed model: {what}"),
            StudioError::BadPose(what) => write!(f, "bad pose: {what}"),
        }
    }
}

impl std::error::Error for StudioError {}
