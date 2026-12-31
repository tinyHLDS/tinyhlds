//! Hull point tests and line traces through a clip tree.
//!
//! The arithmetic follows the published Linux build of the original engine bit for bit. The steps
//! between the calls of `mathlib` run on the x87 unit, which rounds a value only when it is stored;
//! f64 below stands for a value that is not stored. The tests compare
//! recorded results bit for bit, so the order of operations below matters.

use std::cell::Cell;

use crate::bsp::{Clipnode, Plane};
use crate::mathlib::{dot, vector_ma};

/// Solid leaf.
pub const CONTENTS_SOLID: i32 = -2;
/// Empty leaf.
pub const CONTENTS_EMPTY: i32 = -1;
/// Water leaf.
pub const CONTENTS_WATER: i32 = -3;
/// Translucent leaf (not water for trace purposes).
pub const CONTENTS_TRANSLUCENT: i32 = -15;
/// First current contents code (`CONTENTS_CURRENT_0`).
pub const CONTENTS_CURRENT_0: i32 = -9;
/// Last current contents code (`CONTENTS_CURRENT_DOWN`).
pub const CONTENTS_CURRENT_DOWN: i32 = -14;

/// Distance a crossing point is kept on the near side of a plane.
const DIST_EPSILON: f64 = 0.03125;

thread_local! {
    /// How often a trace backed up to its own start since `take_backups`.
    static BACKUPS: Cell<u32> = const { Cell::new(0) };
}

/// How many traces on this thread backed up to their start since the last call. The engine
/// tells the developer's console of each ("backup past 0"); this crate has no console.
pub fn take_backups() -> u32 {
    BACKUPS.take()
}

/// Result of a hull trace (`trace_t` without the entity).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trace {
    pub all_solid: bool,
    pub start_solid: bool,
    pub in_open: bool,
    pub in_water: bool,
    /// Fraction of the segment covered before the hit; 1.0 when nothing was hit.
    pub fraction: f32,
    pub end_pos: [f32; 3],
    pub plane_normal: [f32; 3],
    pub plane_dist: f32,
}

impl Trace {
    /// The default trace from SV_SingleClipMoveToEntity: all solid, no hit, ends at `end`.
    fn new(end: [f32; 3]) -> Trace {
        Trace {
            all_solid: true,
            start_solid: false,
            in_open: false,
            in_water: false,
            fraction: 1.0,
            end_pos: end,
            plane_normal: [0.0; 3],
            plane_dist: 0.0,
        }
    }
}

/// The low and the high corner of a box.
pub type FilledBox = ([f32; 3], [f32; 3]);

/// One hull of one model: the planes, the clip nodes and the root.
#[derive(Clone, Copy, Debug)]
pub struct Hull<'a> {
    planes: &'a [Plane],
    nodes: &'a [Clipnode],
    head: i32,
}

/// Signed distance of `p` from `plane`, before it is stored in a float.
fn side_dist(plane: &Plane, p: [f32; 3]) -> f64 {
    let along = if plane.kind < 3 {
        p[plane.kind as usize]
    } else {
        dot(plane.normal, p)
    };
    f64::from(along) - f64::from(plane.dist)
}

/// Point on the segment `p1..p2` at `frac`: VectorSubtract, then VectorMA.
pub fn fraction_point(p1: [f32; 3], p2: [f32; 3], frac: f32) -> [f32; 3] {
    vector_ma(p1, frac, std::array::from_fn(|i| p2[i] - p1[i]))
}

/// IS_NAN: the exponent bits are all set (also true for inf).
fn is_nan_bits(f: f32) -> bool {
    (f.to_bits() & 0x7F80_0000) == 0x7F80_0000
}

impl<'a> Hull<'a> {
    /// A hull over validated tables. Only `Bsp::hull` builds one.
    pub fn new(planes: &'a [Plane], nodes: &'a [Clipnode], head: i32) -> Hull<'a> {
        Hull {
            planes,
            nodes,
            head,
        }
    }

    /// The planes of this hull's clip tree.
    pub fn planes(&self) -> &'a [Plane] {
        self.planes
    }

    /// The clip nodes of this hull's tree. The original's `lastclipnode` is the last index.
    pub fn clipnodes(&self) -> &'a [Clipnode] {
        self.nodes
    }

    /// The root of this hull's tree (`firstclipnode` in the original's `hull_t`).
    pub fn root(&self) -> i32 {
        self.head
    }

    /// A box around every leaf of this hull that is not empty space. A point outside it is
    /// in empty space, and a trace that stays more than a unit outside it hits nothing: each
    /// point where the walk enters a leaf is within DIST_EPSILON, and the rounding, of the
    /// right side of the planes above the leaf. Only planes across an axis make the box
    /// smaller, so a side without one is infinite.
    pub(crate) fn filled_box(&self) -> FilledBox {
        const EVERYWHERE: FilledBox = ([f32::NEG_INFINITY; 3], [f32::INFINITY; 3]);
        let (mut mins, mut maxs) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        let mut open = vec![(self.head, EVERYWHERE)];
        // A tree may share nodes between its branches: stop when that makes the walk long.
        let mut steps = 4 * self.nodes.len();
        while let Some((num, (low, high))) = open.pop() {
            if num >= 0 {
                if steps == 0 {
                    return EVERYWHERE;
                }
                steps -= 1;
                let node = &self.nodes[num as usize];
                let plane = &self.planes[node.plane as usize];
                let (mut front, mut back) = ((low, high), (low, high));
                if plane.kind < 3 {
                    let k = plane.kind as usize;
                    front.0[k] = low[k].max(plane.dist);
                    back.1[k] = high[k].min(plane.dist);
                }
                open.push((node.children[0], front));
                open.push((node.children[1], back));
            } else if num != CONTENTS_EMPTY && (0..3).all(|k| low[k] <= high[k] + 1.0) {
                // A leaf with no room between its planes can still be entered by the rounding.
                for k in 0..3 {
                    mins[k] = mins[k].min(low[k]);
                    maxs[k] = maxs[k].max(high[k]);
                }
            }
        }
        (mins, maxs)
    }

    /// Contents at `p` (SV_HullPointContents from the head of this hull).
    pub fn point_contents(&self, p: [f32; 3]) -> i32 {
        self.contents_from(self.head, p)
    }

    fn contents_from(&self, mut num: i32, p: [f32; 3]) -> i32 {
        while num >= 0 {
            let node = self.nodes[num as usize];
            let plane = &self.planes[node.plane as usize];
            let d = side_dist(plane, p);
            num = if d < 0.0 {
                node.children[1]
            } else {
                node.children[0]
            };
        }
        num
    }

    /// Traces the segment `start..end` through this hull. The world case of
    /// SV_SingleClipMoveToEntity: the hull check, then the original sets endpos from the fraction,
    /// so endpos is not the recursion's own mid point.
    pub fn trace(&self, start: [f32; 3], end: [f32; 3]) -> Trace {
        let mut tr = self.walk(start, end);
        if tr.fraction != 1.0 {
            tr.end_pos = fraction_point(start, end, tr.fraction);
        }
        tr
    }

    /// The trace as SV_RecursiveHullCheck leaves it: endpos is its own mid point.
    pub fn walk(&self, start: [f32; 3], end: [f32; 3]) -> Trace {
        let mut tr = Trace::new(end);
        self.recursive_check(self.head, 0.0, 1.0, start, end, &mut tr);
        tr
    }

    /// Returns false when the trace
    /// stops (a hit was recorded, or the search gave up).
    fn recursive_check(
        &self,
        num: i32,
        p1f: f32,
        p2f: f32,
        p1: [f32; 3],
        p2: [f32; 3],
        tr: &mut Trace,
    ) -> bool {
        if num < 0 {
            if num != CONTENTS_SOLID {
                tr.all_solid = false;
                if num == CONTENTS_EMPTY {
                    tr.in_open = true;
                } else if num != CONTENTS_TRANSLUCENT {
                    tr.in_water = true;
                }
            } else {
                tr.start_solid = true;
            }
            return true;
        }

        let node = self.nodes[num as usize];
        let plane = self.planes[node.plane as usize];
        let pdif = f64::from(p2f - p1f);

        // Only t1 is stored in its float before the division.
        let t1 = f64::from(side_dist(&plane, p1) as f32);
        let t2 = side_dist(&plane, p2);

        if t1 >= 0.0 && t2 >= 0.0 {
            return self.recursive_check(node.children[0], p1f, p2f, p1, p2, tr);
        }
        if t1 < 0.0 && t2 < 0.0 {
            return self.recursive_check(node.children[1], p1f, p2f, p1, p2, tr);
        }

        // Put the crossing point DIST_EPSILON on the near side.
        let mut frac = if t1 < 0.0 {
            (t1 + DIST_EPSILON) / (t1 - t2)
        } else {
            (t1 - DIST_EPSILON) / (t1 - t2)
        }
        .clamp(0.0, 1.0) as f32;
        if is_nan_bits(frac) {
            return false;
        }

        let mut midf = (pdif * f64::from(frac) + f64::from(p1f)) as f32;
        let mut mid = fraction_point(p1, p2, frac);
        let side = usize::from(t1 < 0.0);

        // Move up to the node.
        if !self.recursive_check(node.children[side], p1f, midf, p1, mid, tr) {
            return false;
        }
        if self.contents_from(node.children[side ^ 1], mid) != CONTENTS_SOLID {
            // Go past the node.
            return self.recursive_check(node.children[side ^ 1], midf, p2f, mid, p2, tr);
        }
        if tr.all_solid {
            // Never got out of the solid area.
            return false;
        }

        // The far side of the node is solid: this is the impact point.
        if side == 0 {
            tr.plane_normal = plane.normal;
            tr.plane_dist = plane.dist;
        } else {
            tr.plane_normal = [-plane.normal[0], -plane.normal[1], -plane.normal[2]];
            tr.plane_dist = -plane.dist;
        }

        while self.contents_from(self.head, mid) == CONTENTS_SOLID {
            // Shouldn't happen, but it does: back up along the segment.
            frac -= 0.1;
            if frac < 0.0 {
                tr.fraction = midf;
                tr.end_pos = mid;
                BACKUPS.set(BACKUPS.get() + 1);
                return false;
            }
            midf = (pdif * f64::from(frac) + f64::from(p1f)) as f32;
            mid = fraction_point(p1, p2, frac);
        }

        tr.fraction = midf;
        tr.end_pos = mid;
        false
    }
}
