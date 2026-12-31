//! Errors from parsing a BSP30 file. Every malformed input maps to one of
//! these; the loader never panics on file contents.

use std::fmt;

/// Why a BSP file was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BspError {
    /// The file is shorter than the header.
    Truncated { len: usize },
    /// The header version is not 30.
    Version { found: i32 },
    /// A lump offset or length is negative or runs past the end of the file.
    LumpRange {
        lump: &'static str,
        offset: i64,
        len: i64,
        file_len: usize,
    },
    /// A lump length is not a whole number of records.
    LumpSize {
        lump: &'static str,
        len: usize,
        record: usize,
    },
    /// An index or count points outside the table it refers to.
    Ref {
        what: &'static str,
        index: i64,
        limit: usize,
    },
    /// A plane type is not in 0..=5.
    PlaneType { plane: usize, kind: i32 },
    /// A hull tree has a cycle, so a trace could never finish.
    TreeCycle { hull: usize },
    /// A hull tree is deeper than the trace recursion limit allows.
    TreeDepth { hull: usize, depth: usize },
    /// The entity lump is not a sequence of `{ "key" "value" ... }` blocks. The text is the
    /// Host_Error of the original.
    Entities(String),
    /// The visibility data for a leaf is truncated.
    Vis { leaf: usize, reason: &'static str },
}

impl fmt::Display for BspError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BspError::Truncated { len } => {
                write!(f, "file too short for a BSP header ({len} bytes)")
            }
            BspError::Version { found } => write!(f, "BSP version {found}, expected 30"),
            BspError::LumpRange {
                lump,
                offset,
                len,
                file_len,
            } => {
                write!(
                    f,
                    "lump {lump} at {offset} length {len} does not fit in {file_len} bytes"
                )
            }
            BspError::LumpSize { lump, len, record } => {
                write!(f, "lump {lump} length {len} is not a multiple of {record}")
            }
            BspError::Ref { what, index, limit } => {
                write!(f, "{what} {index} out of range 0..{limit}")
            }
            BspError::PlaneType { plane, kind } => {
                write!(f, "plane {plane} has type {kind}, expected 0..=5")
            }
            BspError::TreeCycle { hull } => write!(f, "hull {hull} clip tree has a cycle"),
            BspError::TreeDepth { hull, depth } => {
                write!(f, "hull {hull} clip tree depth {depth} is too deep")
            }
            BspError::Entities(reason) => f.write_str(reason),
            BspError::Vis { leaf, reason } => write!(f, "visibility for leaf {leaf}: {reason}"),
        }
    }
}

impl std::error::Error for BspError {}
