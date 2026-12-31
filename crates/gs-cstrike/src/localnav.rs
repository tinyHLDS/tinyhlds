//! CLocalNav, the hostage's local path finder: a best-first search over a grid of 26-unit steps
//! from the hostage to a point near its goal. Every step is checked with the monster-hull trace of
//! the owner's box, so a path is a walk the hostage can actually take.
//!
//! The static queue (Think, RequestNav, Reset, HostagePrethink) is in `queue`. The static
//! m_flStepSize is the per-nav `step_size`, which the queue writes into every hostage's nav,
//! and the static m_NodeValue is passed in by the queue on each FindPath.

use std::collections::BTreeMap;

use gs_hooks::surface::{CvarRef, EngineApi, TraceResult};

use crate::hostage::{self, Hostage};
use crate::pathtrack::unrounded;
use crate::toggle::{length_2d_f64, length_f64};
use crate::weapons::base::since;
use gs_bsp::mathlib::vector_angles;

/// MAX_NODES.
pub(crate) const MAX_NODES: usize = 100;
/// HOSTAGE_STEPSIZE.
pub(crate) const HOSTAGE_STEPSIZE: f32 = 26.0;
/// MaxUnitZSlope.
pub(crate) const MAX_UNIT_Z_SLOPE: f32 = 0.7;
/// CONTENTS_LADDER.
#[allow(dead_code)] // Only ladder_hit reads it.
const CONTENTS_LADDER: i32 = -16;
/// m_flStepSize's initial value (sv_stepsize by default).
const DEFAULT_STEP_SIZE: f32 = 18.0;

/// A node index into the node table. `NODE_INVALID_EMPTY` is the null index.
pub(crate) type NodeIndex = i32;
/// NODE_INVALID_EMPTY.
pub(crate) const NODE_INVALID_EMPTY: NodeIndex = -1;

/// PathTraversAble.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PathTraversAble {
    Empty,
    Slope,
    Step,
    StepJumpable,
}

/// localnode_t.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct LocalNode {
    pub(crate) vec_loc: [f32; 3],
    pub(crate) offset_x: i32,
    pub(crate) offset_y: i32,
    pub(crate) b_depth: u8,
    pub(crate) f_searched: bool,
    pub(crate) nindex_parent: NodeIndex,
}

/// CLocalNav, the per-hostage path finder.
#[derive(Debug, PartialEq)]
pub(crate) struct LocalNav {
    owner: u16,
    /// m_pTargetEnt. Nothing sets it yet: SetTargetEnt is the queue PR's.
    target: Option<u16>,
    /// m_fTargetEntHit, set by PathClear when the trace hits `target`.
    target_hit: bool,
    /// m_nodeArr, allocated once in the constructor and reused by every FindPath.
    nodes: Box<[LocalNode; MAX_NODES]>,
    /// m_nindexAvailableNode: the next free node, and the count of nodes in use.
    next_free: NodeIndex,
    /// m_vecStartingLoc: the start of the search in progress.
    starting_loc: [f32; 3],
    /// m_flStepSize. The queue writes the shared value (sv_stepsize) into every nav.
    pub(crate) step_size: f32,
}

/// Vector operator+ and operator-, componentwise.
fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// Vector operator*(float), componentwise.
#[allow(dead_code)] // Only ladder_hit calls it.
fn scale(v: [f32; 3], k: f32) -> [f32; 3] {
    [v[0] * k, v[1] * k, v[2] * k]
}

/// The value LocalNav adds to m_NodeValue for a search that ends with `count` nodes in use (the
/// chain at the end of FindPath).
fn node_value_for(count: NodeIndex) -> i32 {
    const TABLE: [(NodeIndex, i32); 16] = [
        (10, 2),
        (20, 4),
        (30, 8),
        (40, 13),
        (50, 19),
        (60, 26),
        (70, 34),
        (80, 43),
        (90, 53),
        (100, 64),
        (110, 76),
        (120, 89),
        (130, 103),
        (140, 118),
        (150, 134),
        (160, 151),
    ];
    TABLE
        .iter()
        .find(|(limit, _)| count <= *limit)
        .map_or(169, |&(_, value)| value)
}

impl LocalNav {
    /// The static registration of the hostage (m_hHostages) is the queue PR's.
    pub(crate) fn new(owner: u16) -> Self {
        LocalNav {
            owner,
            target: None,
            target_hit: false,
            nodes: Box::new([LocalNode::default(); MAX_NODES]),
            next_free: 0,
            starting_loc: [0.0; 3],
            step_size: DEFAULT_STEP_SIZE,
        }
    }

    /// CLocalNav::SetTargetEnt: the entity the search is for.
    pub(crate) fn set_target_ent(&mut self, target: Option<u16>) {
        self.target = target;
    }

    pub(crate) fn add_node(
        &mut self,
        nindex_parent: NodeIndex,
        vec_loc: [f32; 3],
        offset_x: i32,
        offset_y: i32,
        b_depth: u8,
    ) -> NodeIndex {
        if self.next_free as usize == MAX_NODES {
            return NODE_INVALID_EMPTY;
        }
        let index = self.next_free;
        self.nodes[index as usize] = LocalNode {
            vec_loc,
            offset_x,
            offset_y,
            b_depth,
            f_searched: false,
            nindex_parent,
        };
        self.next_free += 1;
        index
    }

    pub(crate) fn get_node(&self, nindex: NodeIndex) -> &LocalNode {
        &self.nodes[nindex as usize]
    }

    /// The last node in use at these offsets, or NODE_INVALID_EMPTY.
    pub(crate) fn node_exists(&self, offset_x: i32, offset_y: i32) -> NodeIndex {
        (0..self.next_free)
            .rev()
            .find(|&i| {
                let node = &self.nodes[i as usize];
                node.offset_x == offset_x && node.offset_y == offset_y
            })
            .unwrap_or(NODE_INVALID_EMPTY)
    }

    pub(crate) fn add_path_nodes(
        &mut self,
        eng: &mut dyn EngineApi,
        nindex_source: NodeIndex,
        no_monsters: bool,
    ) {
        for (dx, dy) in [
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (1, -1),
            (-1, 1),
            (-1, -1),
        ] {
            self.add_path_node(eng, nindex_source, dx, dy, no_monsters);
        }
    }

    pub(crate) fn add_path_node(
        &mut self,
        eng: &mut dyn EngineApi,
        nindex_source: NodeIndex,
        offset_x: i32,
        offset_y: i32,
        no_monsters: bool,
    ) {
        let mut nindex_source = nindex_source;
        let offset_x_abs;
        let offset_y_abs;
        let b_depth;
        let mut vec_source;
        let mut vec_dest;

        if nindex_source == NODE_INVALID_EMPTY {
            b_depth = 1;
            offset_x_abs = offset_x;
            offset_y_abs = offset_y;
            vec_source = self.starting_loc;
            vec_dest = add(
                vec_source,
                [
                    offset_x as f32 * HOSTAGE_STEPSIZE,
                    offset_y as f32 * HOSTAGE_STEPSIZE,
                    0.0,
                ],
            );
        } else {
            let mut current = *self.get_node(nindex_source);
            offset_x_abs = offset_x + current.offset_x;
            offset_y_abs = offset_y + current.offset_y;

            // A node already at these offsets is not added again.
            if self.node_exists(offset_x_abs, offset_y_abs) != NODE_INVALID_EMPTY {
                return;
            }

            vec_source = current.vec_loc;
            vec_dest = add(
                vec_source,
                [
                    offset_x as f32 * HOSTAGE_STEPSIZE,
                    offset_y as f32 * HOSTAGE_STEPSIZE,
                    0.0,
                ],
            );

            // Walk the nodes in use from the newest down. The newest parent that reaches the
            // new point (within one step in x and y) becomes the parent.
            for i in (0..self.next_free).rev() {
                let candidate = self.nodes[i as usize];
                let dx = candidate.offset_x - offset_x_abs;
                let dy = candidate.offset_y - offset_y_abs;
                if dx.abs() > 1 || dy.abs() > 1 {
                    continue;
                }
                if self.path_traversable(eng, candidate.vec_loc, &mut vec_dest, no_monsters)
                    != PathTraversAble::Empty
                {
                    current = candidate;
                    nindex_source = i;
                }
            }

            vec_source = current.vec_loc;
            b_depth = current.b_depth.wrapping_add(1);
        }

        if self.path_traversable(eng, vec_source, &mut vec_dest, no_monsters)
            != PathTraversAble::Empty
        {
            self.add_node(nindex_source, vec_dest, offset_x_abs, offset_y_abs, b_depth);
        }
    }

    /// The unsearched node with the lowest cost to `dest`, or NODE_INVALID_EMPTY.
    pub(crate) fn get_best_node(&self, dest: [f32; 3]) -> NodeIndex {
        let mut best = NODE_INVALID_EMPTY;
        // No cost is rounded: the original keeps them in registers.
        let mut best_val = 1_000_000.0_f64;

        for i in 0..self.next_free {
            let node = &self.nodes[i as usize];
            if node.f_searched {
                continue;
            }
            let to_dest = unrounded(node.vec_loc, dest);
            let z_diff = if to_dest[2].abs() <= f64::from(self.step_size) {
                1.0
            } else {
                1.25
            };
            let walked = f64::from(node.b_depth) * f64::from(HOSTAGE_STEPSIZE);
            let cur_val = z_diff * (walked + length_f64(to_dest));
            if cur_val < best_val {
                best_val = cur_val;
                best = i;
            }
        }

        best
    }

    /// Writes the chain from `nindex` back to its root into `nodes`, newest first, and returns
    /// the count. The caller's array must hold the whole chain.
    pub(crate) fn setup_path_nodes(&self, nindex: NodeIndex, nodes: &mut [[f32; 3]]) -> usize {
        let mut current = nindex;
        let mut count = 0;
        while current != NODE_INVALID_EMPTY {
            let node = self.get_node(current);
            nodes[count] = node.vec_loc;
            count += 1;
            current = node.nindex_parent;
        }
        count
    }

    /// The first node of `nodes` that the path from `start` reaches. `nodes` is the whole count
    /// (nTotalNodes). Each PathTraversable call may move that node, as in the original.
    pub(crate) fn get_furthest_traversable_node(
        &mut self,
        eng: &mut dyn EngineApi,
        start: [f32; 3],
        nodes: &mut [[f32; 3]],
        no_monsters: bool,
    ) -> NodeIndex {
        for (i, node) in nodes.iter_mut().enumerate() {
            if self.path_traversable(eng, start, node, no_monsters) != PathTraversAble::Empty {
                return i as NodeIndex;
            }
        }
        NODE_INVALID_EMPTY
    }

    /// The node of the path to `dest` that the hostage walks to next, or NODE_INVALID_EMPTY.
    /// `node_value` is the static m_NodeValue the search adds its cost to.
    pub(crate) fn find_path(
        &mut self,
        eng: &mut dyn EngineApi,
        start: [f32; 3],
        dest: [f32; 3],
        target_radius: f32,
        no_monsters: bool,
        node_value: &mut i32,
    ) -> NodeIndex {
        let mut best = self.find_direct_path(eng, start, dest, target_radius, no_monsters);
        if best != NODE_INVALID_EMPTY {
            return best;
        }

        self.starting_loc = start;
        self.next_free = 0;

        self.add_path_nodes(eng, NODE_INVALID_EMPTY, no_monsters);
        best = self.get_best_node(dest);

        while best != NODE_INVALID_EMPTY {
            let node = &mut self.nodes[best as usize];
            node.f_searched = true;
            let node_loc = node.vec_loc;

            let dist_to_dest = length_2d_f64(unrounded(dest, node_loc));
            if dist_to_dest <= f64::from(target_radius) {
                break;
            }
            if dist_to_dest <= f64::from(HOSTAGE_STEPSIZE) {
                break;
            }
            if (dist_to_dest - f64::from(target_radius))
                > f64::from(MAX_NODES as i32 - self.next_free) * f64::from(HOSTAGE_STEPSIZE)
                || self.next_free as usize == MAX_NODES
            {
                best = NODE_INVALID_EMPTY;
                break;
            }

            self.add_path_nodes(eng, best, no_monsters);
            best = self.get_best_node(dest);
        }

        *node_value += node_value_for(self.next_free);

        best
    }

    /// A straight line of nodes from `start` toward `dest`, or NODE_INVALID_EMPTY when the
    /// line is blocked or too short to make a node.
    pub(crate) fn find_direct_path(
        &mut self,
        eng: &mut dyn EngineApi,
        start: [f32; 3],
        dest: [f32; 3],
        target_radius: f32,
        no_monsters: bool,
    ) -> NodeIndex {
        // The original keeps the unit vector, the point where the line ends and the walking point
        // in registers. Only the stored copies are rounded: the direction, the end point, and each
        // node.
        let d = unrounded(dest, start);
        let len = length_f64(d);
        let unit = if len == 0.0 {
            [0.0; 3]
        } else {
            let inv = 1.0 / len;
            d.map(|c| c * inv)
        };
        let path_dir = unit.map(|c| c as f32);
        let radius = f64::from(target_radius);
        let mut actual_dest = [0, 1, 2].map(|i| (f64::from(dest[i]) - radius * unit[i]) as f32);

        if self.path_traversable(eng, start, &mut actual_dest, no_monsters)
            == PathTraversAble::Empty
        {
            return NODE_INVALID_EMPTY;
        }

        let mut last = NODE_INVALID_EMPTY;
        let mut node_loc = start.map(f64::from);
        self.next_free = 0;

        let step = f64::from(HOSTAGE_STEPSIZE);
        loop {
            let x = node_loc[0] - f64::from(actual_dest[0]);
            let y = node_loc[1] - f64::from(actual_dest[1]);
            if (x * x + y * y).sqrt() < step {
                break;
            }
            let parent = last;
            for (at, dir) in node_loc.iter_mut().zip(path_dir) {
                *at += f64::from(dir) * step;
            }
            last = self.add_node(parent, node_loc.map(|c| c as f32), 0, 0, 0);
            if last == NODE_INVALID_EMPTY {
                break;
            }
        }

        last
    }

    /// The three-argument overload: the trace is dropped. The original's hostage code never calls
    /// it.
    #[allow(dead_code)]
    pub(crate) fn path_clear(
        &mut self,
        eng: &mut dyn EngineApi,
        source: [f32; 3],
        dest: [f32; 3],
        no_monsters: bool,
    ) -> bool {
        self.path_clear_tr(eng, source, dest, no_monsters).0
    }

    /// The trace is returned with the flag, as the original's `tr` out-parameter is.
    pub(crate) fn path_clear_tr(
        &mut self,
        eng: &mut dyn EngineApi,
        origin: [f32; 3],
        dest: [f32; 3],
        no_monsters: bool,
    ) -> (bool, TraceResult) {
        let tr = eng.trace_monster_hull(
            self.owner,
            origin,
            dest,
            i32::from(no_monsters),
            Some(self.owner),
        );
        if tr.start_solid {
            return (false, tr);
        }
        if tr.fraction == 1.0 {
            return (true, tr);
        }
        if self.target == Some(tr.hit) {
            self.target_hit = true;
            return (true, tr);
        }
        (false, tr)
    }

    /// Walks from `source` toward `dest` in steps, and writes the point it reached into `dest`
    /// (vecDest is a reference in the original). Returns how the walk got over the floor.
    pub(crate) fn path_traversable(
        &mut self,
        eng: &mut dyn EngineApi,
        source: [f32; 3],
        dest: &mut [f32; 3],
        no_monsters: bool,
    ) -> PathTraversAble {
        let mut retval = PathTraversAble::Empty;
        let mut src_tmp = source;
        // vecDestTmp starts as the delta, so a walk of 1 unit or less writes the delta,
        // not the point, back into vecDest. The original keeps the delta, both lengths
        // and each step's product in x87 registers: only the stored delta, the direction and the
        // step's end are rounded.
        let wide = unrounded(*dest, source);
        let mut dest_tmp = wide.map(|c| c as f32);
        let len = length_f64(wide);
        let dir = if len == 0.0 {
            [0.0; 2]
        } else {
            let inv = 1.0 / len;
            [(wide[0] * inv) as f32, (wide[1] * inv) as f32]
        };
        let mut total = length_2d_f64(wide);
        let step = f64::from(self.step_size);

        while total > 1.0 {
            if total >= step {
                dest_tmp = [
                    (f64::from(src_tmp[0]) + f64::from(dir[0]) * step) as f32,
                    (f64::from(src_tmp[1]) + f64::from(dir[1]) * step) as f32,
                    src_tmp[2],
                ];
            } else {
                dest_tmp = *dest;
            }

            self.target_hit = false;

            let (clear, tr) = self.path_clear_tr(eng, src_tmp, dest_tmp, no_monsters);
            if clear {
                dest_tmp = tr.end_pos;
                if retval == PathTraversAble::Empty {
                    retval = PathTraversAble::Slope;
                }
            } else {
                if tr.start_solid {
                    return PathTraversAble::Empty;
                }

                // A hostage is not walked through: it is the one thing a path may not hit.
                if !no_monsters
                    && eng
                        .ent(tr.hit)
                        .is_some_and(|v| v.classname == "hostage_entity")
                {
                    return PathTraversAble::Empty;
                }

                src_tmp = tr.end_pos;

                if tr.plane_normal[2] <= MAX_UNIT_Z_SLOPE {
                    if self.step_traversable(eng, src_tmp, &mut dest_tmp, no_monsters) {
                        if retval == PathTraversAble::Empty {
                            retval = PathTraversAble::Step;
                        }
                    } else {
                        if !self.step_jumpable(eng, src_tmp, &mut dest_tmp, no_monsters) {
                            return PathTraversAble::Empty;
                        }
                        if retval == PathTraversAble::Empty {
                            retval = PathTraversAble::StepJumpable;
                        }
                    }
                } else {
                    if !self.slope_traversable(
                        eng,
                        src_tmp,
                        &mut dest_tmp,
                        no_monsters,
                        tr.plane_normal,
                    ) {
                        return PathTraversAble::Empty;
                    }
                    if retval == PathTraversAble::Empty {
                        retval = PathTraversAble::Slope;
                    }
                }
            }

            // Drop the point onto the floor. A floor that is not there means no path.
            let drop_dest = sub(dest_tmp, [0.0, 0.0, 300.0]);
            let (drop_clear, drop_tr) = self.path_clear_tr(eng, dest_tmp, drop_dest, no_monsters);
            if drop_clear {
                return PathTraversAble::Empty;
            }
            if !drop_tr.start_solid {
                dest_tmp = drop_tr.end_pos;
            }

            src_tmp = dest_tmp;

            if self.target_hit {
                break;
            }

            total = length_2d_f64(unrounded(*dest, dest_tmp));
        }

        *dest = dest_tmp;
        retval
    }

    /// `plane_normal` is the normal of the face the step hit (tr.vecPlaneNormal in the original).
    pub(crate) fn slope_traversable(
        &mut self,
        eng: &mut dyn EngineApi,
        source: [f32; 3],
        dest: &mut [f32; 3],
        no_monsters: bool,
        plane_normal: [f32; 3],
    ) -> bool {
        let mut slope_end = *dest;
        let down = sub(*dest, source);

        let angles = vector_angles(plane_normal);
        // The double expression of the original line, rounded to real_t before Q_tan (tan).
        let slope_angle =
            ((90.0_f64 - f64::from(angles[0])) * (std::f64::consts::PI / 180.0)) as f32;
        // The product and the sum stay in an x87 register: one rounding at the store.
        slope_end[2] = (f64::from(length_2d_f64(down) as f32) * f64::from(slope_angle.tan())
            + f64::from(source[2])) as f32;

        let (clear, tr) = self.path_clear_tr(eng, source, slope_end, no_monsters);
        if !clear {
            if tr.start_solid {
                return false;
            }
            if length_2d_f64(unrounded(tr.end_pos, source)) < 1.0 {
                return false;
            }
        }

        slope_end = tr.end_pos;

        let mut down_end = slope_end;
        down_end[2] -= self.step_size;

        let (clear_down, tr_down) = self.path_clear_tr(eng, slope_end, down_end, no_monsters);
        if !clear_down && tr_down.start_solid {
            *dest = slope_end;
            return true;
        }

        *dest = tr_down.end_pos;
        true
    }

    /// `tr` is the trace the step ended on, read before its own PathClear. `source` is unused in
    /// the original and not taken. PathTraversable never calls this (only the slope and step
    /// checks), so it is dead code here, as in the original.
    #[allow(dead_code)]
    pub(crate) fn ladder_traversable(
        &mut self,
        eng: &mut dyn EngineApi,
        dest: &mut [f32; 3],
        no_monsters: bool,
        tr: &TraceResult,
    ) -> bool {
        let mut step_start = tr.end_pos;
        let mut step_dest = step_start;
        step_dest[2] += HOSTAGE_STEPSIZE;

        let (clear, t) = self.path_clear_tr(eng, step_start, step_dest, no_monsters);
        if !clear {
            if t.start_solid {
                return false;
            }
            if length_f64(unrounded(t.end_pos, step_start)) < 1.0 {
                return false;
            }
        }

        step_start = t.end_pos;
        dest[2] = t.end_pos[2];

        // the original returns the PathTraversAble enum as a BOOL: any kind but EMPTY is TRUE.
        self.path_traversable(eng, step_start, dest, no_monsters) != PathTraversAble::Empty
    }

    /// A step of at most one step height up and down, from `source` to `dest`.
    pub(crate) fn step_traversable(
        &mut self,
        eng: &mut dyn EngineApi,
        source: [f32; 3],
        dest: &mut [f32; 3],
        no_monsters: bool,
    ) -> bool {
        let mut step_start = source;
        let mut step_dest = *dest;

        step_start[2] += self.step_size;
        step_dest[2] = step_start[2];

        let (clear, tr) = self.path_clear_tr(eng, step_start, step_dest, no_monsters);
        if !clear {
            if tr.start_solid {
                return false;
            }
            if length_f64(unrounded(tr.end_pos, step_start)) < 1.0 {
                return false;
            }
        }

        step_start = tr.end_pos;

        step_dest = step_start;
        step_dest[2] -= self.step_size;

        let (clear_down, tr_down) = self.path_clear_tr(eng, step_start, step_dest, no_monsters);
        if !clear_down && tr_down.start_solid {
            *dest = step_start;
            return true;
        }

        *dest = tr_down.end_pos;
        true
    }

    /// A jump of up to 40 units from `source`, over a face a step cannot climb.
    pub(crate) fn step_jumpable(
        &mut self,
        eng: &mut dyn EngineApi,
        source: [f32; 3],
        dest: &mut [f32; 3],
        no_monsters: bool,
    ) -> bool {
        let mut jump_height: f32 = self.step_size + 1.0;
        let mut step_start = source;
        step_start[2] += jump_height;

        while jump_height < 40.0 {
            let mut step_dest = *dest;
            step_dest[2] = step_start[2];

            let (clear, tr) = self.path_clear_tr(eng, step_start, step_dest, no_monsters);
            if !clear {
                if tr.start_solid {
                    break;
                }
                if length_2d_f64(unrounded(tr.end_pos, step_start)) < 1.0 {
                    jump_height += 10.0;
                    step_start[2] += 10.0;
                    continue;
                }
            }

            step_start = tr.end_pos;
            let mut down_dest = step_start;
            down_dest[2] -= self.step_size;

            let (clear_down, tr_down) = self.path_clear_tr(eng, step_start, down_dest, no_monsters);
            if !clear_down && tr_down.start_solid {
                *dest = step_start;
                return true;
            }

            *dest = tr_down.end_pos;
            return true;
        }

        false
    }

    /// Whether one of six points around the hit face is ladder contents. `source` and `dest` are
    /// unused in the original and not taken here. The original never calls it.
    #[allow(dead_code)]
    pub(crate) fn ladder_hit(&self, eng: &mut dyn EngineApi, tr: &TraceResult) -> bool {
        let neg_normal = [
            -tr.plane_normal[0],
            -tr.plane_normal[1],
            -tr.plane_normal[2],
        ];
        let angles = vector_angles(neg_normal);
        let [fwd, right, up] = gs_bsp::mathlib::angle_vectors(angles);

        // The points are summed as the original does: end + fwd*15, then the right and up terms.
        let at = |r: f32, u: f32| -> [f32; 3] {
            let base = add(tr.end_pos, scale(fwd, 15.0));
            let base = add(base, scale(right, r));
            add(base, scale(up, u))
        };
        let points = [
            at(0.0, 36.0),
            at(0.0, -36.0),
            at(16.0, 36.0),
            at(-16.0, 36.0),
            at(16.0, -36.0),
            // the original's sixth point is the fourth one again.
            at(-16.0, 36.0),
        ];
        points
            .iter()
            .any(|&p| eng.point_contents(p) == CONTENTS_LADDER)
    }
}

/// MAX_HOSTAGES_NAV: the size of the registration list and of the request ring.
pub(crate) const MAX_HOSTAGES_NAV: usize = 20;

/// The static state of CLocalNav: the registration list, the request ring, m_NodeValue,
/// m_flStepSize and the two times. It lives once, in GameState.
#[derive(Debug)]
pub(crate) struct NavQueue {
    /// m_hHostages: the hostages that made a nav, in creation order.
    hostages: [Option<u16>; MAX_HOSTAGES_NAV],
    num_hostages: usize,
    /// m_hQueue: the ring of hostages that asked for a path.
    queue: [Option<u16>; MAX_HOSTAGES_NAV],
    cur_request: usize,
    num_request: usize,
    /// m_NodeValue: the cost of the searches, which decays 250 a second.
    pub(crate) node_value: i32,
    /// m_flStepSize: sv_stepsize as the last cvar check read it, 18 before the first.
    pub(crate) step_size: f32,
    next_cvar_check: f32,
    last_think_time: f32,
}

impl Default for NavQueue {
    fn default() -> Self {
        NavQueue {
            hostages: [None; MAX_HOSTAGES_NAV],
            num_hostages: 0,
            queue: [None; MAX_HOSTAGES_NAV],
            cur_request: 0,
            num_request: 0,
            node_value: 0,
            step_size: DEFAULT_STEP_SIZE,
            next_cvar_check: 0.0,
            last_think_time: 0.0,
        }
    }
}

impl NavQueue {
    /// The registration in the CLocalNav constructor.
    pub(crate) fn register(&mut self, owner: u16) {
        if self.num_hostages >= MAX_HOSTAGES_NAV {
            return;
        }
        self.hostages[self.num_hostages] = Some(owner);
        self.num_hostages += 1;
    }

    /// The step size is read once a second and written into every hostage's nav, the static
    /// m_flStepSize of the original. Then HostagePrethink, the decay of m_NodeValue, and one
    /// request served while the value is at most 17.
    pub(crate) fn think(&mut self, hostages: &mut BTreeMap<u16, Hostage>, eng: &mut dyn EngineApi) {
        let time = eng.time();
        if time >= self.next_cvar_check {
            self.step_size = eng.cvar_get_float(CvarRef::Name("sv_stepsize"));
            for h in hostages.values_mut() {
                if let Some(nav) = h.nav.as_mut() {
                    nav.step_size = self.step_size;
                }
            }
            self.next_cvar_check = time + 1.0;
        }

        self.hostage_prethink(hostages, eng);

        let elapsed = since(time, self.last_think_time);
        // `m_NodeValue -= flElapsedTime * 250`: the result is cut to an int before it is rounded.
        self.node_value = (f64::from(self.node_value) - elapsed * 250.0) as i32;
        self.last_think_time = time;

        if self.node_value < 0 {
            self.node_value = 0;
        } else if self.node_value > 17 {
            return;
        }

        if self.num_request == 0 {
            return;
        }
        let mut hostage = self.queue[self.cur_request];
        while !Self::is_valid(hostages, hostage) && self.num_request > 0 {
            self.cur_request = (self.cur_request + 1) % MAX_HOSTAGES_NAV;
            self.num_request -= 1;
            if self.num_request == 0 {
                hostage = None;
                break;
            }
            hostage = self.queue[self.cur_request];
        }
        if let Some(e) = hostage.filter(|e| hostages.contains_key(e)) {
            self.cur_request = (self.cur_request + 1) % MAX_HOSTAGES_NAV;
            self.num_request -= 1;
            hostage::nav_ready(hostages, &mut self.node_value, eng, e);
        }
    }

    /// The caller gets NavReady at once when the value is low and nothing waits. Otherwise it
    /// joins the ring, unless it is already in it.
    pub(crate) fn request_nav(
        &mut self,
        hostages: &mut BTreeMap<u16, Hostage>,
        eng: &mut dyn EngineApi,
        caller: u16,
    ) {
        let mut curr = self.cur_request;
        if self.node_value <= 17 && self.num_request == 0 {
            hostage::nav_ready(hostages, &mut self.node_value, eng, caller);
            return;
        }
        if self.num_request >= MAX_HOSTAGES_NAV {
            return;
        }
        for _ in 0..self.num_request {
            if self.queue[curr] == Some(caller) {
                return;
            }
            curr = (curr + 1) % MAX_HOSTAGES_NAV;
        }
        self.queue[curr] = Some(caller);
        self.num_request += 1;
    }

    /// The registration list is only counted down, as in the original, and the step size is kept.
    pub(crate) fn reset(&mut self) {
        self.next_cvar_check = 0.0;
        self.last_think_time = 0.0;
        self.num_request = 0;
        self.cur_request = 0;
        self.num_hostages = 0;
        self.node_value = 0;
    }

    fn hostage_prethink(&self, hostages: &mut BTreeMap<u16, Hostage>, eng: &mut dyn EngineApi) {
        for handle in self.hostages[..self.num_hostages].iter().copied() {
            if let Some(e) = handle.filter(|e| hostages.contains_key(e)) {
                hostage::pre_think(hostages, eng, e);
            }
        }
    }

    /// An EHANDLE is valid while its hostage is still a hostage (not freed).
    fn is_valid(hostages: &BTreeMap<u16, Hostage>, handle: Option<u16>) -> bool {
        handle.is_some_and(|e| hostages.contains_key(&e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::hostage::{VEC_HOSTAGE_HULL_MAX, VEC_HOSTAGE_HULL_MIN};

    /// The floor under the test world: its top is z 0, so a hostage standing at z 0 is on it.
    const FLOOR: ([f32; 3], [f32; 3]) = ([-2000.0, -2000.0, -64.0], [2000.0, 2000.0, 0.0]);

    /// A world with the floor and `walls`, and the owner (edict 1) standing on the floor at the
    /// origin with the hostage box. While the search cost is above 17, RequestNav queues the
    /// callers in order and a caller already in the ring is not added again.
    #[test]
    fn request_nav_queues_each_caller_once_in_order() {
        let mut eng = world(&[]);
        let mut hostages = BTreeMap::new();
        let mut q = NavQueue {
            node_value: 100,
            ..NavQueue::default()
        };
        q.request_nav(&mut hostages, &mut eng, 5);
        q.request_nav(&mut hostages, &mut eng, 6);
        q.request_nav(&mut hostages, &mut eng, 5);
        assert_eq!(q.num_request, 2);
        assert_eq!(&q.queue[..2], &[Some(5), Some(6)]);
    }

    fn world(walls: &[([f32; 3], [f32; 3])]) -> Double {
        let mut eng = Double::new(4);
        eng.walls.push(FLOOR);
        eng.walls.extend_from_slice(walls);
        eng.set_size(1, VEC_HOSTAGE_HULL_MIN, VEC_HOSTAGE_HULL_MAX);
        eng.set_origin(1, [0.0, 0.0, 0.0]);
        eng
    }

    /// A tall wall whose near face is at x = 100 for the hostage box (its half-width is 10).
    const WALL_AT_100: ([f32; 3], [f32; 3]) = ([100.0, -60.0, 0.0], [120.0, 60.0, 200.0]);

    /// PathClear reports a clear run across the floor.
    #[test]
    fn path_clear_crosses_open_floor() {
        let mut eng = world(&[]);
        let mut nav = LocalNav::new(1);
        assert!(nav.path_clear(&mut eng, [0.0; 3], [100.0, 0.0, 0.0], false));
        assert!(!nav.target_hit);
    }

    /// PathClear stops at a wall in the way.
    #[test]
    fn path_clear_stops_at_a_wall() {
        let mut eng = world(&[WALL_AT_100]);
        let mut nav = LocalNav::new(1);
        assert!(!nav.path_clear(&mut eng, [0.0; 3], [200.0, 0.0, 0.0], false));
    }

    /// PathTraversable on open floor walks the whole way and leaves the point on the
    /// floor. The first clear step makes the result SLOPE.
    #[test]
    fn path_traversable_open_floor_is_slope() {
        let mut eng = world(&[]);
        let mut nav = LocalNav::new(1);
        let mut dest = [100.0, 0.0, 0.0];
        let kind = nav.path_traversable(&mut eng, [0.0; 3], &mut dest, false);
        assert_eq!(kind, PathTraversAble::Slope);
        assert_eq!(dest[2], 0.0);
        assert!((dest[0] - 100.0).abs() < 1e-3, "dest {dest:?}");
    }

    /// A walk of 1 unit or less never enters the loop, so the original returns PTRAVELS_EMPTY and
    /// writes the delta back into vecDest.
    #[test]
    fn path_traversable_writes_the_delta_for_a_short_walk() {
        let mut eng = world(&[]);
        let mut nav = LocalNav::new(1);
        let mut dest = [100.5, 50.0, 0.0];
        let kind = nav.path_traversable(&mut eng, [100.0, 50.0, 0.0], &mut dest, false);
        assert_eq!(kind, PathTraversAble::Empty);
        assert_eq!(dest, [0.5, 0.0, 0.0]);
    }

    /// A step of 18 units in the way gives PTRAVELS_STEP.
    #[test]
    fn path_traversable_steps_over_an_18_unit_ledge() {
        let mut eng = world(&[([20.0, -100.0, 0.0], [40.0, 100.0, 18.0])]);
        let mut nav = LocalNav::new(1);
        let mut dest = [200.0, 0.0, 0.0];
        assert_eq!(
            nav.path_traversable(&mut eng, [0.0; 3], &mut dest, false),
            PathTraversAble::Step
        );
    }

    /// a 30-unit ledge is climbed by a jump (StepJumpable heights 19, 29, 39 under the
    /// 40 cap), so the result is PTRAVELS_STEPJUMPABLE.
    #[test]
    fn path_traversable_jumps_a_30_unit_ledge() {
        let mut eng = world(&[([20.0, -100.0, 0.0], [40.0, 100.0, 30.0])]);
        let mut nav = LocalNav::new(1);
        let mut dest = [200.0, 0.0, 0.0];
        assert_eq!(
            nav.path_traversable(&mut eng, [0.0; 3], &mut dest, false),
            PathTraversAble::StepJumpable
        );
    }

    /// A wall too tall to jump makes the path fail (the jump gives up at 40, and
    /// PathTraversable returns PTRAVELS_EMPTY).
    #[test]
    fn path_traversable_fails_at_a_wall_too_tall_to_jump() {
        let mut eng = world(&[([20.0, -100.0, 0.0], [40.0, 100.0, 200.0])]);
        let mut nav = LocalNav::new(1);
        let mut dest = [200.0, 0.0, 0.0];
        assert_eq!(
            nav.path_traversable(&mut eng, [0.0; 3], &mut dest, false),
            PathTraversAble::Empty
        );
    }

    /// FindPath on open floor takes the straight line of FindDirectPath: nodes
    /// every 26 units from the start, stopping once the next one would be within a step of the
    /// point the radius leaves short of the goal.
    #[test]
    fn find_path_open_floor_finds_the_destination() {
        let mut eng = world(&[]);
        let mut nav = LocalNav::new(1);
        let best = nav.find_path(&mut eng, [0.0; 3], [100.0, 0.0, 0.0], 10.0, false, &mut 0);
        assert_ne!(best, NODE_INVALID_EMPTY);

        let mut chain = [[0.0; 3]; MAX_NODES];
        let n = nav.setup_path_nodes(best, &mut chain);
        assert_eq!(n, 3, "chain {:?}", &chain[..n]);
        assert!((chain[0][0] - 78.0).abs() < 1e-3, "chain {:?}", &chain[..n]);
        assert!((chain[2][0] - 26.0).abs() < 1e-3, "chain {:?}", &chain[..n]);
    }

    /// with a wall between the hostage and its goal, the straight line is blocked, so
    /// FindPath searches the grid (AddPathNodes at 106, GetBestNode at 216) and returns a chain
    /// that goes around the wall. GetFurthestTraversableNode then picks the first node in the
    /// chain that the path from the start reaches.
    #[test]
    fn find_path_goes_around_a_wall() {
        let mut eng = world(&[WALL_AT_100]);
        let mut nav = LocalNav::new(1);
        let start = [0.0; 3];
        let dest = [200.0, 0.0, 0.0];
        let best = nav.find_path(&mut eng, start, dest, 10.0, false, &mut 0);
        assert_ne!(best, NODE_INVALID_EMPTY);

        let mut chain = [[0.0; 3]; MAX_NODES];
        let n = nav.setup_path_nodes(best, &mut chain);
        assert!(n >= 3, "chain {:?}", &chain[..n]);
        assert!(
            chain[..n].iter().any(|p| p[1].abs() > 60.0),
            "the chain does not leave the wall's sides: {:?}",
            &chain[..n]
        );
        assert!(length_2d_f64(unrounded(dest, chain[0])) <= f64::from(HOSTAGE_STEPSIZE));

        let furthest = nav.get_furthest_traversable_node(&mut eng, start, &mut chain[..n], false);
        assert_ne!(furthest, NODE_INVALID_EMPTY);
        let furthest = furthest as usize;
        assert!(furthest > 0, "the chain's first node is across the wall");
        for (i, node) in chain[..furthest].iter().enumerate() {
            let mut copy = *node;
            assert_eq!(
                nav.path_traversable(&mut eng, start, &mut copy, false),
                PathTraversAble::Empty,
                "node {i} before the furthest is already reachable"
            );
        }
        let mut copy = chain[furthest];
        assert_ne!(
            nav.path_traversable(&mut eng, start, &mut copy, false),
            PathTraversAble::Empty
        );
    }

    /// GetBestNode compares costs that were never rounded: the second node is closer by less than a
    /// float at 100 can tell.
    #[test]
    fn get_best_node_tells_apart_costs_that_round_to_the_same_float() {
        let mut nav = LocalNav::new(1);
        nav.add_node(NODE_INVALID_EMPTY, [100.0, 0.0, 0.0], 0, 0, 0);
        nav.add_node(NODE_INVALID_EMPTY, [99.999_99, 0.0363, 0.0], 1, 0, 0);
        assert_eq!(nav.get_best_node([0.0; 3]), 1);
    }

    /// FindDirectPath walks the line in x87 registers: each node is the unrounded sum rounded once,
    /// not a sum of rounded steps.
    #[test]
    fn find_direct_path_rounds_each_node_once() {
        let mut eng = world(&[]);
        let mut nav = LocalNav::new(1);
        let last = nav.find_direct_path(&mut eng, [0.0; 3], [300.7, 170.3, 0.0], 30.0, false);
        let mut chain = [[0.0; 3]; MAX_NODES];
        let n = nav.setup_path_nodes(last, &mut chain);
        assert_eq!(n, 12);
        // An f32 accumulator gives 271.48431 and 113.11847 here.
        assert_eq!(chain[0], [271.484_34, 153.753_85, 0.0]);
        assert_eq!(chain[7], [113.118_484, 64.064_1, 0.0]);
    }

    /// AddNode stops at MAX_NODES, and NodeExists (88) finds a node by its offsets.
    #[test]
    fn add_node_stops_at_max_nodes_and_node_exists_finds_by_offset() {
        let mut nav = LocalNav::new(1);
        for i in 0..MAX_NODES as i32 {
            assert_eq!(nav.add_node(NODE_INVALID_EMPTY, [0.0; 3], i, -i, 0), i);
        }
        assert_eq!(
            nav.add_node(NODE_INVALID_EMPTY, [0.0; 3], 0, 0, 0),
            NODE_INVALID_EMPTY
        );
        assert_eq!(nav.node_exists(3, -3), 3);
        assert_eq!(nav.node_exists(3, 3), NODE_INVALID_EMPTY);
    }
}
