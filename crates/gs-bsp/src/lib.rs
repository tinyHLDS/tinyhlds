//! BSP30 loader, hulls, traces and PVS/PAS for GoldSrc maps.
//!
//! `Bsp::parse` decodes the 15 lumps and checks every index and tree that later code follows, so a
//! malformed file is an error, not a panic. Hull traces (`Hull::trace`) and point tests
//! (`Hull::point_contents`) then run without further checks. The tests compare the
//! results with recorded results of the original engine.

mod bsp;
mod entities;
mod error;
mod hull;
pub mod libm;
pub mod mathlib;
mod pvs;
mod vis;
pub mod x87;

pub use bsp::{
    Bsp, Clipnode, Face, Leaf, MipTex, Model, Node, Plane, TexInfo, BSP_VERSION, LUMP_COUNT,
    MAX_TREE_DEPTH,
};
pub use entities::{parse_entities, Entity};
pub use error::BspError;
pub use hull::{
    fraction_point, take_backups, FilledBox, Hull, Trace, CONTENTS_CURRENT_0,
    CONTENTS_CURRENT_DOWN, CONTENTS_EMPTY, CONTENTS_SOLID, CONTENTS_TRANSLUCENT, CONTENTS_WATER,
};
pub use pvs::{
    box_on_plane, box_on_plane_side, check_visibility, fat_pas, fat_pvs, link_leafs, point_in_leaf,
    point_leafnum, EntLeafs, MAX_ENT_LEAFS, MAX_MAP_LEAFS,
};
