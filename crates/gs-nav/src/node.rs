//! The points on the floor that map learning has walked, on a grid of 25 units.

use std::collections::HashMap;

use crate::geom::{to_int, NavDir, Vec3, GENERATION_STEP_SIZE};
use crate::mesh::AreaId;

/// A [`NavNode`] of [`Nodes`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NodeId(u32);

/// One point (CNavNode).
#[derive(Clone, Debug)]
pub(crate) struct NavNode {
    pub pos: Vec3,
    pub normal: Vec3,
    /// The next point in each direction, by [`NavDir`]. The way back may not exist.
    pub to: [Option<NodeId>; 4],
    /// `ATTR_*` bits.
    pub attributes: u8,
    /// A bit for each [`NavDir`] that learning has tried.
    visited: u8,
    /// Where learning came from.
    pub parent: Option<NodeId>,
    /// True when an area covers the cell to the south-east.
    pub is_covered: bool,
    /// The area that covers that cell.
    pub area: Option<AreaId>,
}

impl NavNode {
    pub fn mark_as_visited(&mut self, dir: NavDir) {
        self.visited |= 1 << dir as u8;
    }

    pub fn has_visited(&self, dir: NavDir) -> bool {
        self.visited & (1 << dir as u8) != 0
    }
}

/// All points of the map.
#[derive(Debug, Default)]
pub(crate) struct Nodes {
    list: Vec<NavNode>,
    /// The points at each (x, y), the oldest first.
    at: HashMap<[i32; 2], Vec<NodeId>>,
}

impl std::ops::Index<NodeId> for Nodes {
    type Output = NavNode;

    fn index(&self, id: NodeId) -> &NavNode {
        &self.list[id.0 as usize]
    }
}

impl std::ops::IndexMut<NodeId> for Nodes {
    fn index_mut(&mut self, id: NodeId) -> &mut NavNode {
        &mut self.list[id.0 as usize]
    }
}

impl Nodes {
    /// `pos` must be on the grid: X and Y are multiples of 25.
    pub fn add(&mut self, pos: Vec3, normal: Vec3, parent: Option<NodeId>) -> NodeId {
        let id = NodeId(self.list.len() as u32);
        self.list.push(NavNode {
            pos,
            normal,
            to: [None; 4],
            attributes: 0,
            visited: 0,
            parent,
            is_covered: false,
            area: None,
        });
        self.at.entry(cell(pos)).or_default().push(id);
        id
    }

    /// The point at `pos`, the newest one first. Points lie on a grid, so X and Y are either
    /// the same or too far away.
    pub fn find(&self, pos: Vec3) -> Option<NodeId> {
        const TOLERANCE: f32 = (0.45_f32 as f64 * GENERATION_STEP_SIZE) as f32;
        let here = self.at.get(&cell(pos))?;
        let near = |&id: &NodeId| (self[id].pos[2] - pos[2]).abs() < TOLERANCE;
        here.iter().copied().rev().find(near)
    }

    /// Every point, the newest first.
    pub fn newest_first(&self) -> impl Iterator<Item = NodeId> {
        (0..self.list.len() as u32).rev().map(NodeId)
    }

    fn is_bi_linked(&self, node: NodeId, dir: NavDir) -> bool {
        let next = self[node].to[dir as usize];
        next.is_some_and(|next| self[next].to[dir.opposite() as usize] == Some(node))
    }

    /// True when this point is the north-west corner of a square of points that all link to
    /// each other.
    pub fn is_closed_cell(&self, node: NodeId) -> bool {
        let [_, Some(east), Some(south), _] = self[node].to else {
            return false;
        };
        self.is_bi_linked(node, NavDir::South)
            && self.is_bi_linked(node, NavDir::East)
            && self.is_bi_linked(east, NavDir::South)
            && self.is_bi_linked(south, NavDir::East)
            && self[east].to[NavDir::South as usize] == self[south].to[NavDir::East as usize]
    }

    /// The point `steps` further in one direction.
    pub fn walk(&self, from: NodeId, dir: NavDir, steps: usize) -> Option<NodeId> {
        (0..steps).try_fold(from, |node, _| self[node].to[dir as usize])
    }

    /// The points from `from` up to, not including, `end`.
    pub fn line(
        &self,
        from: Option<NodeId>,
        end: Option<NodeId>,
        dir: NavDir,
    ) -> impl Iterator<Item = NodeId> + '_ {
        let next = move |&node: &NodeId| self[node].to[dir as usize];
        std::iter::successors(from, next).take_while(move |&node| Some(node) != end)
    }
}

fn cell(pos: Vec3) -> [i32; 2] {
    [0, 1].map(|i| to_int(f64::from(pos[i])))
}
