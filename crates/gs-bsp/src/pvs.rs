//! Leaf lookup, fat PVS/PAS sets, entity leaf lists and the visibility test.
//!
//! Node and leaf codes follow the BSP layout: a child code `c >= 0` is a node
//! index, and `c < 0` is leaf `-1 - c`. Leaf 0 is the solid outside leaf.
//! Leaf-list entries are `leaf - 1`, the bit used by the PVS rows.

use crate::bsp::{Bsp, Plane};
use crate::error::BspError;
use crate::hull::CONTENTS_SOLID;
use crate::mathlib::dot;
use crate::vis::Tables;

/// The original MAX_ENT_LEAFS: an entity lists at most this many leaves.
pub const MAX_ENT_LEAFS: usize = 48;

/// The original MAX_MAP_LEAFS. The fat sets hold `MAX_MAP_LEAFS / 8` bytes.
pub const MAX_MAP_LEAFS: usize = 32767;

/// The leaf list of one entity, as SV_LinkEdict and SV_CheckVisibility keep it
/// in `edict_t`. `num_leafs` is 0..=48 once linked; `headnode` is -1 unless the
/// entity overflowed the list and uses a BSP subtree instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntLeafs {
    pub num_leafs: i32,
    pub leafnums: [i16; MAX_ENT_LEAFS],
    pub headnode: i32,
}

/// Returns the leaf index that holds `p`.
pub fn point_in_leaf(bsp: &Bsp, p: [f32; 3]) -> Result<usize, BspError> {
    if bsp.nodes.is_empty() {
        return Err(BspError::Ref {
            what: "node",
            index: 0,
            limit: 0,
        });
    }
    let mut code = 0i32;
    while code >= 0 {
        let node = &bsp.nodes[code as usize];
        let plane = &bsp.planes[node.plane as usize];
        let along = if plane.kind >= 3 {
            dot(plane.normal, p)
        } else {
            p[usize::from(plane.kind)]
        };
        code = if along - plane.dist <= 0.0 {
            node.children[1]
        } else {
            node.children[0]
        };
    }
    Ok((-1 - code) as usize)
}

/// Mod_PointInLeaf never returns NULL here, so the result is `point_in_leaf`.
pub fn point_leafnum(bsp: &Bsp, p: [f32; 3]) -> Result<usize, BspError> {
    point_in_leaf(bsp, p)
}

/// The size of a fat set is the size of a row of the tables (gPVSRowBytes). Checks it, and
/// that the caller's buffer holds it.
fn check_fat(t: &Tables, out: &[u8]) -> Result<usize, BspError> {
    let bytes = t.stride;
    if bytes >= MAX_MAP_LEAFS / 8 {
        return Err(BspError::Ref {
            what: "fat set bytes",
            index: bytes as i64,
            limit: MAX_MAP_LEAFS / 8,
        });
    }
    if out.len() < bytes {
        return Err(BspError::Ref {
            what: "fat set buffer",
            index: bytes as i64,
            limit: out.len(),
        });
    }
    Ok(bytes)
}

/// Writes the union of the PVS rows of every leaf that `org` reaches into `out[..n]` and
/// returns `n`, the fat set size. Leaf 0 sees everything (Mod_LeafPVS).
pub fn fat_pvs(bsp: &Bsp, org: [f32; 3], out: &mut [u8]) -> Result<usize, BspError> {
    let tables = bsp.tables()?;
    let bytes = check_fat(tables, out)?;
    out[..bytes].fill(0);
    add_to_fat_pvs(bsp, tables, org, 0, &mut out[..bytes]);
    Ok(bytes)
}

/// The distance of `org` from `plane` as the fat set walks compare it with 8: they sum it on
/// the x87 unit and store nothing.
fn fat_dist(plane: &Plane, org: [f32; 3]) -> f64 {
    let along = |i: usize| f64::from(plane.normal[i]) * f64::from(org[i]);
    along(2) + along(1) + along(0) - f64::from(plane.dist)
}

fn add_to_fat_pvs(bsp: &Bsp, t: &Tables, org: [f32; 3], mut code: i32, out: &mut [u8]) {
    while code >= 0 {
        let node = &bsp.nodes[code as usize];
        let d = fat_dist(&bsp.planes[node.plane as usize], org);
        if d <= 8.0 {
            if d >= -8.0 {
                add_to_fat_pvs(bsp, t, org, node.children[0], out);
            }
            code = node.children[1];
        } else {
            code = node.children[0];
        }
    }
    let idx = (-1 - code) as usize;
    if bsp.leaves[idx].contents == CONTENTS_SOLID {
        return;
    }
    if idx == 0 {
        out.iter_mut().for_each(|b| *b = 0xFF);
        return;
    }
    let row = &t.pvs[idx * t.stride..][..t.stride];
    out.iter_mut().zip(row).for_each(|(b, bits)| *b |= bits);
}

/// The PAS counterpart of `fat_pvs`: the union of the PAS rows of the leaves
/// that `org` reaches.
pub fn fat_pas(bsp: &Bsp, org: [f32; 3], out: &mut [u8]) -> Result<usize, BspError> {
    let tables = bsp.tables()?;
    let bytes = check_fat(tables, out)?;
    out[..bytes].fill(0);
    add_to_fat_pas(bsp, tables, org, 0, &mut out[..bytes]);
    Ok(bytes)
}

fn add_to_fat_pas(bsp: &Bsp, t: &Tables, org: [f32; 3], mut code: i32, out: &mut [u8]) {
    while code >= 0 {
        let node = &bsp.nodes[code as usize];
        let d = fat_dist(&bsp.planes[node.plane as usize], org);
        if d > 8.0 {
            code = node.children[0];
        } else if d < -8.0 {
            code = node.children[1];
        } else {
            add_to_fat_pas(bsp, t, org, node.children[0], out);
            code = node.children[1];
        }
    }
    let idx = (-1 - code) as usize;
    if bsp.leaves[idx].contents == CONTENTS_SOLID {
        return;
    }
    let row = &t.pas[idx * t.stride..][..t.stride];
    out.iter_mut().zip(row).for_each(|(b, bits)| *b |= bits);
}

/// Returns 1 if the box is wholly in front of the plane, 2 if wholly behind, and 3 if it straddles.
/// The sign bits come from the normal, as the original stores them in `mplane_t`.
pub fn box_on_plane_side(mins: [f32; 3], maxs: [f32; 3], plane: &Plane) -> i32 {
    let n = plane.normal;
    // The near corner takes mins on the negative axes, the far one the other end.
    let near = std::array::from_fn(|k| if n[k] < 0.0 { mins[k] } else { maxs[k] });
    let far = std::array::from_fn(|k| if n[k] < 0.0 { maxs[k] } else { mins[k] });
    let mut sides = 0;
    if dot(n, near) >= plane.dist {
        sides = 1;
    }
    if dot(n, far) < plane.dist {
        sides |= 2;
    }
    sides
}

/// The BOX_ON_PLANE_SIDE macro. Axial planes (kind < 3) compare the box against the plane's
/// coordinate directly; the others call `box_on_plane_side`.
pub fn box_on_plane(mins: [f32; 3], maxs: [f32; 3], plane: &Plane) -> i32 {
    if plane.kind < 3 {
        let k = usize::from(plane.kind);
        if plane.dist <= mins[k] {
            1
        } else if plane.dist >= maxs[k] {
            2
        } else {
            3
        }
    } else {
        box_on_plane_side(mins, maxs, plane)
    }
}

/// Adds the leaves that the box touches to `ent`. Once the list holds 48
/// leaves, the count becomes 49 and no more leaves are stored. `topnode` is
/// set to the first node whose plane splits the box.
fn find_touched_leafs(
    bsp: &Bsp,
    mins: [f32; 3],
    maxs: [f32; 3],
    code: i32,
    ent: &mut EntLeafs,
    topnode: &mut i32,
) {
    if code < 0 {
        let idx = (-1 - code) as usize;
        if bsp.leaves[idx].contents == CONTENTS_SOLID {
            return;
        }
        if ent.num_leafs > MAX_ENT_LEAFS as i32 - 1 {
            ent.num_leafs = MAX_ENT_LEAFS as i32 + 1;
        } else {
            ent.leafnums[ent.num_leafs as usize] = (idx as i32 - 1) as i16;
            ent.num_leafs += 1;
        }
        return;
    }
    let node = &bsp.nodes[code as usize];
    let plane = &bsp.planes[node.plane as usize];
    let sides = box_on_plane(mins, maxs, plane);
    if sides == 3 && *topnode == -1 {
        *topnode = code;
    }
    if sides & 1 != 0 {
        find_touched_leafs(bsp, mins, maxs, node.children[0], ent, topnode);
    }
    if sides & 2 != 0 {
        find_touched_leafs(bsp, mins, maxs, node.children[1], ent, topnode);
    }
}

/// Leaf-list part of SV_LinkEdict. The area tree and the triggers are not ported. Computes the leaf
/// list of a box. A follow entity copies the list of `follow` (MOVETYPE_FOLLOW with an aiment).
/// `has_model` is `modelindex != 0`; without a model the list stays empty. A list that overflows
/// MAX_ENT_LEAFS is replaced by the headnode of the first split node. The entity starts from an
/// empty list, as `link_box` in the recording driver does.
pub fn link_leafs(
    bsp: &Bsp,
    mins: [f32; 3],
    maxs: [f32; 3],
    has_model: bool,
    follow: Option<&EntLeafs>,
) -> EntLeafs {
    if let Some(aiment) = follow {
        return *aiment;
    }
    let mut ent = EntLeafs {
        num_leafs: 0,
        leafnums: [0; MAX_ENT_LEAFS],
        headnode: -1,
    };
    let mut topnode = -1;
    if has_model && !bsp.nodes.is_empty() {
        find_touched_leafs(bsp, mins, maxs, 0, &mut ent, &mut topnode);
    }
    if ent.num_leafs > MAX_ENT_LEAFS as i32 {
        ent.leafnums = [-1; MAX_ENT_LEAFS];
        ent.num_leafs = 0;
        ent.headnode = topnode;
    }
    ent
}

/// Tests bit `leaf` of a fat set. A negative leaf (leaf 0 in a list, which C
/// reads at index -1) and an index past the set count as not visible.
fn pset_bit(pset: &[u8], leaf: i32) -> bool {
    if leaf < 0 {
        return false;
    }
    let leaf = leaf as usize;
    pset.get(leaf >> 3)
        .is_some_and(|b| b & (1 << (leaf & 7)) != 0)
}

/// Walks the subtree at `code` and stops at the first non-solid leaf whose
/// bit is set in `visbits`. That leaf is written to `first`. The walk is the
/// same as the C loop: children[0] recursively, then children[1] in place.
fn headnode_visible(bsp: &Bsp, mut code: i32, visbits: &[u8], first: &mut i32) -> bool {
    loop {
        if code >= 0 {
            let node = &bsp.nodes[code as usize];
            if headnode_visible(bsp, node.children[0], visbits, first) {
                return true;
            }
            code = node.children[1];
        } else {
            let idx = (-1 - code) as usize;
            if bsp.leaves[idx].contents == CONTENTS_SOLID {
                return false;
            }
            let leafnum = idx as i32 - 1;
            if !pset_bit(visbits, leafnum) {
                return false;
            }
            *first = leafnum;
            return true;
        }
    }
}

/// Returns 1 if a listed leaf is in the fat set, 2 if the headnode walk found a
/// visible leaf (the leaf is then cached in `ent`, which advances its cursor
/// modulo 48), and 0 otherwise. `pset` is a fat PVS set from `fat_pvs`.
pub fn check_visibility(bsp: &Bsp, ent: &mut EntLeafs, pset: &[u8]) -> i32 {
    if ent.headnode < 0 {
        for &leaf in &ent.leafnums[..ent.num_leafs as usize] {
            if pset_bit(pset, i32::from(leaf)) {
                return 1;
            }
        }
        return 0;
    }
    for &leaf in &ent.leafnums {
        if leaf == -1 {
            break;
        }
        if pset_bit(pset, i32::from(leaf)) {
            return 1;
        }
    }
    let mut leaf = 0;
    if headnode_visible(bsp, ent.headnode, pset, &mut leaf) {
        ent.leafnums[ent.num_leafs as usize] = leaf as i16;
        ent.num_leafs = (ent.num_leafs + 1) % MAX_ENT_LEAFS as i32;
        return 2;
    }
    0
}
