//! The world trace of the movement code: the world iteration of PM_PlayerTrace and the hull walk
//! PM_RecursiveHullCheck. It differs from the server's SV_RecursiveHullCheck in the crossing point,
//! the solid test, the back-off and the plane sign, so it is not the server's trace.
//!
//! The published engine runs these on the x87 unit, which rounds a value only
//! when it is stored as a float. `x87!` gives that float.

use super::exact::{along, x87};
use gs_bsp::mathlib::dot;
use gs_bsp::{Clipnode, Hull, Trace, CONTENTS_EMPTY, CONTENTS_SOLID};

/// `DIST_EPSILON`, a local of PM_RecursiveHullCheck.
const DIST_EPSILON: f64 = 0.03125;

/// The hull walk of one physent, as _PM_PlayerTrace runs it: the walk over `start_l`..`end_l` in
/// the physent's frame, then `settle`.
pub(crate) fn hull_trace(
    hull: &Hull<'_>,
    start_l: [f32; 3],
    end_l: [f32; 3],
    start: [f32; 3],
    end: [f32; 3],
) -> Trace {
    let mut total = sweep(hull, start_l, end_l, end);
    settle(&mut total, start, end);
    total
}

/// The trace of a player's line through the hitboxes of a studio physent, and the number of
/// the box that decided it. No boxes stop nothing.
pub(crate) fn hitbox_trace(
    boxes: &[gs_studio::Hull],
    start: [f32; 3],
    end: [f32; 3],
) -> Option<(Trace, usize)> {
    let mut nearest: Option<(Trace, usize)> = None;
    for (j, planes) in boxes.iter().map(|b| &b.planes).enumerate() {
        let test = sweep(&Hull::new(planes, &BOX_NODES, 0), start, end, end);
        nearest = match nearest {
            Some((total, closest))
                if !(test.all_solid || test.start_solid || test.fraction < total.fraction) =>
            {
                Some((total, closest))
            }
            // A start in an earlier box is remembered.
            Some((total, _)) => Some((
                Trace {
                    start_solid: test.start_solid || total.start_solid,
                    ..test
                },
                j,
            )),
            None => Some((test, j)),
        };
    }
    let (mut total, closest) = nearest?;
    settle(&mut total, start, end);
    Some((total, closest))
}

/// The clip nodes of a box: node i is a face on the axis `i >> 1`, the outside of it is
/// empty and the inside goes on to the next node. The inside of the last is solid.
pub(crate) const BOX_NODES: [Clipnode; 6] = {
    let mut nodes = [Clipnode {
        plane: 0,
        children: [CONTENTS_EMPTY; 2],
    }; 6];
    let mut i = 0;
    while i < 6 {
        nodes[i].plane = i as u32;
        nodes[i].children[(i & 1) ^ 1] = if i < 5 { i as i32 + 1 } else { CONTENTS_SOLID };
        i += 1;
    }
    nodes
};

/// The walk of one hull for a trace to `end` in the world.
fn sweep(hull: &Hull<'_>, start_l: [f32; 3], end_l: [f32; 3], end: [f32; 3]) -> Trace {
    // `total` starts as a miss that is all solid.
    let mut total = Trace {
        all_solid: true,
        start_solid: false,
        in_open: false,
        in_water: false,
        fraction: 1.0,
        end_pos: end,
        plane_normal: [0.0; 3],
        plane_dist: 0.0,
    };
    recursive_hull_check(hull, hull.root(), 0.0, 1.0, start_l, end_l, &mut total);
    total
}

/// The start-solid fixups of a physent's trace, and its end point in the world.
fn settle(total: &mut Trace, start: [f32; 3], end: [f32; 3]) {
    if total.all_solid {
        total.start_solid = true;
    }
    if total.start_solid {
        total.fraction = 0.0;
    }
    if total.fraction != 1.0 {
        total.end_pos = along(start, end, total.fraction);
    }
}

/// The contents of `p` from clip node `num`: a negative code is a leaf,
/// CONTENTS_SOLID is -2.
pub(crate) fn hull_point_contents(hull: &Hull<'_>, num: i32, p: [f32; 3]) -> i32 {
    if is_flat(hull) {
        return CONTENTS_EMPTY;
    }
    contents_from(hull, num, p)
}

/// `hull->firstclipnode >= hull->lastclipnode`: the tree has no node to walk.
fn is_flat(hull: &Hull<'_>) -> bool {
    hull.root() >= hull.clipnodes().len() as i32 - 1
}

/// The walk of PM_HullPointContents. The sign of `p[type] - dist` is the order of the
/// two floats: a difference kept in a wider register is never rounded to 0.
#[allow(clippy::neg_cmp_op_on_partial_ord)] // A NaN goes to the back, as in the game's object.
fn contents_from(hull: &Hull<'_>, mut num: i32, p: [f32; 3]) -> i32 {
    let (nodes, planes) = (hull.clipnodes(), hull.planes());
    while num >= 0 {
        let node = &nodes[num as usize];
        let plane = &planes[node.plane as usize];
        let along = match plane.kind {
            kind @ 0..=2 => p[kind as usize],
            _ => dot(p, plane.normal),
        };
        num = node.children[usize::from(!(along >= plane.dist))];
    }
    num
}

/// Walks the clip tree from `num` along p1..p2 (fractions p1f..p2f). Returns
/// true when the walk should go on, and false when it stops: a hit was
/// recorded or the trace gave up.
fn recursive_hull_check(
    hull: &Hull<'_>,
    mut num: i32,
    mut p1f: f32,
    p2f: f32,
    mut p1: [f32; 3],
    p2: [f32; 3],
    trace: &mut Trace,
) -> bool {
    let (nodes, planes) = (hull.clipnodes(), hull.planes());
    if num >= 0 && is_flat(hull) {
        trace.all_solid = false;
        trace.in_open = true;
        return true;
    }

    loop {
        if num < 0 {
            if num == CONTENTS_SOLID {
                trace.start_solid = true;
            } else {
                trace.all_solid = false;
                if num == CONTENTS_EMPTY {
                    trace.in_open = true;
                } else {
                    trace.in_water = true;
                }
            }
            return true;
        }

        let node = &nodes[num as usize];
        let plane = &planes[node.plane as usize];
        let (d1, d2) = match plane.kind {
            kind @ 0..=2 => (p1[kind as usize], p2[kind as usize]),
            _ => (dot(p1, plane.normal), dot(p2, plane.normal)),
        };
        // `t1 >= 0` and `t2 < 0` of the source, on the floats they come from.
        let front = d1 >= plane.dist;
        if front && d2 >= plane.dist {
            num = node.children[0];
            continue;
        }
        if !front && d2 < plane.dist {
            num = node.children[1];
            continue;
        }

        let mut midf = crossing(d1, d2, plane.dist, plane.kind >= 3, front);
        let mut frac = x87!((w(p2f) - p1f) * midf + p1f);
        let mut mid = along(p1, p2, midf);

        // `side` is 1 when t1 is negative (or NaN): the walk starts on the far side.
        let side = usize::from(!front);
        if !recursive_hull_check(hull, node.children[side], p1f, frac, p1, mid, trace) {
            return false;
        }
        if contents_from(hull, node.children[side ^ 1], mid) != CONTENTS_SOLID {
            num = node.children[side ^ 1];
            p1f = frac;
            p1 = mid;
            continue;
        }

        if trace.all_solid {
            return false;
        }

        // The plane of the impact. The far side is `vec3_origin - normal`, a float
        // subtraction, so a zero component stays +0.
        if side != 0 {
            trace.plane_normal = plane.normal.map(|n| 0.0 - n);
            trace.plane_dist = -plane.dist;
        } else {
            trace.plane_normal = plane.normal;
            trace.plane_dist = plane.dist;
        }

        if contents_from(hull, hull.root(), mid) != CONTENTS_SOLID {
            trace.fraction = frac;
            trace.end_pos = mid;
            return false;
        }

        // The impact point is solid: back up along the segment in steps of 0.05.
        let pdif = p2f - p1f;
        loop {
            midf = x87!(w(midf) - 0.05);
            if midf < 0.0 {
                break;
            }
            // From here the source reads `pdif` back from its float.
            frac = x87!(w(pdif) * midf + p1f);
            mid = along(p1, p2, midf);
            if contents_from(hull, hull.root(), mid) != CONTENTS_SOLID {
                break;
            }
        }
        trace.fraction = frac;
        trace.end_pos = mid;
        return false;
    }
}

/// `midf`: where the segment crosses the plane, DIST_EPSILON on the near side and held in
/// 0..1. `d1` and `d2` are its ends along the normal.
fn crossing(d1: f32, d2: f32, dist: f32, tilted: bool, front: bool) -> f32 {
    let epsilon = if front { -DIST_EPSILON } else { DIST_EPSILON };
    let midf = if tilted {
        // The second _DotProduct call makes the source store `t1` first.
        let t1 = d1 - dist;
        x87!((w(t1) + epsilon) / (w(t1) - (w(d2) - dist)))
    } else {
        x87!((w(d1) - dist + epsilon) / (w(d1) - dist - (w(d2) - dist)))
    };
    // Also 0 for a NaN.
    if midf >= 0.0 {
        midf.min(1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gs_bsp::Plane;

    /// A hull whose root is the last clip node of its map has no tree to walk: the contents are
    /// empty and a trace goes through, also where that node is solid.
    #[test]
    fn a_hull_of_one_clipnode_is_empty() {
        let planes = [Plane {
            normal: [1.0, 0.0, 0.0],
            dist: 0.0,
            kind: 0,
        }];
        let nodes = [Clipnode {
            plane: 0,
            children: [CONTENTS_EMPTY, CONTENTS_SOLID],
        }];
        let hull = Hull::new(&planes, &nodes, 0);
        let (start, end) = ([8.0, 0.0, 0.0], [-8.0, 0.0, 0.0]);
        assert_eq!(hull_point_contents(&hull, 0, end), CONTENTS_EMPTY);
        let trace = hull_trace(&hull, start, end, start, end);
        assert_eq!((trace.fraction, trace.end_pos), (1.0, end));
        assert!(trace.in_open && !trace.all_solid && !trace.start_solid);
    }
}
