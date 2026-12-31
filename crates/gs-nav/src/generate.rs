//! From points on the floor to areas: cover the points with rectangles, connect them, merge them,
//! and cut the long ones into pieces (the generation half of).

use crate::area::{NavArea, ATTR_JUMP};
use crate::geom::{
    add_direction_vector, dot, raise, snap_to_grid, Extent, NavDir, Vec3, DEATH_DROP,
    HALF_HUMAN_HEIGHT, HUMAN_HEIGHT, JUMP_CROUCH_HEIGHT, MAX_UNIT_Z_SLOPE, STEP,
};
use crate::mesh::{AreaId, NavMesh};
use crate::node::{NodeId, Nodes};
use crate::world::{NavWorld, IGNORE_MONSTERS};

/// The corners of an area, as in `NavCornerType`.
const NW: usize = 0;
const NE: usize = 1;
const SE: usize = 2;
const SW: usize = 3;

/// The two corners on each side of an area, by [`NavDir`]. The corners of opposite sides are in
/// the same order.
const SIDE_CORNERS: [[usize; 2]; 4] = [[NW, NE], [NE, SE], [SW, SE], [NW, SW]];

/// The mesh while it grows out of the points.
struct Generator<'a> {
    mesh: &'a mut NavMesh,
    nodes: &'a mut Nodes,
    /// The corner points of each area, by [`AreaId`].
    corners: Vec<[NodeId; 4]>,
    world: &'a mut dyn NavWorld,
}

impl NavMesh {
    /// The mesh must be empty.
    pub(crate) fn generate(&mut self, nodes: &mut Nodes, world: &mut dyn NavWorld) {
        debug_assert!(self.areas.is_empty());
        let mut generator = Generator {
            mesh: self,
            nodes,
            corners: Vec::new(),
            world,
        };
        generator.cover_nodes();
        if generator.mesh.order.is_empty() {
            self.grid.initialize([0.0; 2], [0.0; 2]);
            return;
        }

        let areas = generator.mesh.areas().map(|(_, area)| area.extent);
        let (mut min, mut max) = ([9999999999.9_f32; 2], [-9999999999.9_f32; 2]);
        for Extent { lo, hi } in areas {
            for i in 0..2 {
                min[i] = min[i].min(lo[i]);
                max[i] = max[i].max(hi[i]);
            }
        }
        generator.mesh.grid.initialize(min, max);
        let ids = generator.mesh.order.clone();
        generator.mesh.add_to_grid(&ids);

        generator.connect_areas();
        generator.merge_areas();
        self.square_up_areas();
        self.mark_jump_areas();
    }

    /// The pieces are square already, so it does not matter that the original meets some of them
    /// again at the end of its list.
    fn square_up_areas(&mut self) {
        for area in self.order.clone() {
            let extent = &self[area].extent;
            let along_x = extent.size_x() <= extent.size_y();
            self.split_until_square(area, along_x);
        }
    }

    fn split_until_square(&mut self, area: AreaId, along_x: bool) {
        const EPSILON: f32 = 0.1;
        let extent = self[area].extent;
        if is_roughly_square(&extent) {
            return;
        }
        let i = usize::from(along_x);
        let (lo, hi) = (extent.lo[i], extent.hi[i]);
        let split = snap_to_grid((hi - lo) / 2.0 + lo);
        if (split - lo).abs() < EPSILON || (split - hi).abs() < EPSILON {
            return;
        }
        if let Some(pieces) = self.split_edit(area, along_x, split) {
            for piece in pieces {
                self.split_until_square(piece, along_x);
            }
        }
    }

    /// Cuts an area in two at `edge`, with a cut along X or along Y. The new areas get its
    /// connections, and the old one is deleted. `None` when the edge is not inside the area.
    pub(crate) fn split_edit(
        &mut self,
        area: AreaId,
        along_x: bool,
        edge: f32,
    ) -> Option<[AreaId; 2]> {
        let parent = self[area].clone();
        let Extent { lo, hi } = parent.extent;
        let i = usize::from(along_x);
        if edge <= lo[i] + 1.0 || edge >= hi[i] - 1.0 {
            return None;
        }
        let z_at = |pos: Vec3| parent.z_at(pos[0], pos[1]) as f32;
        let (mut alpha, mut beta) = (parent.extent, parent.extent);
        alpha.hi[i] = edge;
        alpha.hi[2] = z_at(alpha.hi);
        beta.lo[i] = edge;
        beta.lo[2] = z_at(beta.lo);

        let pieces = [alpha, beta].map(|extent| {
            let ne_z = z_at([extent.hi[0], extent.lo[1], 0.0]);
            let sw_z = z_at([extent.lo[0], extent.hi[1], 0.0]);
            let piece = NavArea::new(self.take_area_id(), extent, ne_z, sw_z);
            self.push_area(NavArea {
                attributes: parent.attributes,
                place: parent.place,
                ..piece
            })
        });
        let cut = if along_x { NavDir::South } else { NavDir::East };
        self.connect(pieces[0], pieces[1], cut);
        self.connect(pieces[1], pieces[0], cut.opposite());
        self.finish_split_edit(area, &parent, pieces[0], cut);
        self.finish_split_edit(area, &parent, pieces[1], cut.opposite());
        self.delete_area(area);
        Some(pieces)
    }

    /// Gives a piece the connections of the whole, except on the side of the cut.
    fn finish_split_edit(&mut self, whole: AreaId, parent: &NavArea, piece: AreaId, cut: NavDir) {
        for dir in NavDir::ALL.into_iter().filter(|&dir| dir != cut) {
            for &next in parent.connect[dir as usize].iter().flatten() {
                let overlaps = match dir {
                    NavDir::North | NavDir::South => self[piece].is_overlapping_x(&self[next]),
                    NavDir::East | NavDir::West => self[piece].is_overlapping_y(&self[next]),
                };
                if overlaps {
                    self.connect(piece, next, dir);
                    if self.is_connected(next, whole, Some(dir.opposite())) {
                        self.connect(next, piece, dir.opposite());
                    }
                }
            }
        }
        self.add_to_grid(&[piece]);
    }

    fn mark_jump_areas(&mut self) {
        for area in self.areas.iter_mut().flatten() {
            if area.slope() < f64::from(MAX_UNIT_Z_SLOPE) {
                area.attributes |= ATTR_JUMP;
            }
        }
    }
}

fn is_roughly_square(extent: &Extent) -> bool {
    const MAX_ASPECT: f32 = 3.01;
    const MIN_ASPECT: f32 = 1.0 / MAX_ASPECT;
    let aspect = extent.size_x() / extent.size_y();
    !(aspect < f64::from(MIN_ASPECT) || aspect > f64::from(MAX_ASPECT))
}

impl Generator<'_> {
    /// Covers the points with areas, the largest ones first.
    fn cover_nodes(&mut self) {
        const MAX_SIZE: usize = 50;
        let (mut width, mut height) = (MAX_SIZE, MAX_SIZE);
        while width > 0 && height > 0 {
            for node in self.nodes.newest_first() {
                if !self.nodes[node].is_covered && self.test_area(node, width, height) {
                    self.build_area(node, width, height);
                }
            }
            if width >= height {
                width -= 1;
            } else {
                height -= 1;
            }
        }
    }

    /// True when a rectangle of `width` by `height` cells fits on the points from its
    /// north-west corner on: all free, all alike, all on one plane.
    fn test_area(&self, node: NodeId, width: usize, height: usize) -> bool {
        const OFF_PLANE_TOLERANCE: f32 = 5.0;
        let first = &self.nodes[node];
        let d = -dot(first.normal, first.pos) as f32;
        let next = |node: NodeId, dir: NavDir| {
            let next = self.nodes[node].to[dir as usize]?;
            let is_on_plane = || {
                (dot(self.nodes[next].pos, first.normal) + f64::from(d)).abs()
                    <= OFF_PLANE_TOLERANCE.into()
            };
            ((width == 1 && height == 1) || is_on_plane()).then_some(next)
        };

        let mut row = node;
        for _ in 0..height {
            let mut cell = row;
            for _ in 0..width {
                let here = &self.nodes[cell];
                if here.attributes != first.attributes
                    || here.is_covered
                    || !self.nodes.is_closed_cell(cell)
                {
                    return false;
                }
                let Some(east) = next(cell, NavDir::East) else {
                    return false;
                };
                cell = east;
            }
            let Some(south) = next(row, NavDir::South) else {
                return false;
            };
            row = south;
        }
        // The southern edge.
        let edge = (0..width).try_fold(row, |cell, _| next(cell, NavDir::East));
        edge.is_some()
    }

    /// Makes an area of a rectangle that passed [`Self::test_area`], so the original error for a
    /// missing corner cannot happen.
    fn build_area(&mut self, nw: NodeId, width: usize, height: usize) {
        let corner = |from: NodeId, dir: NavDir, steps: usize| {
            let corner = self.nodes.walk(from, dir, steps);
            corner.expect("test_area walked here")
        };
        let ne = corner(nw, NavDir::East, width);
        let sw = corner(nw, NavDir::South, height);
        let se = corner(sw, NavDir::East, width);
        let corners = [nw, ne, se, sw];

        let mut area = self.mesh.new_area(corners.map(|node| self.nodes[node].pos));
        area.attributes = self.nodes[nw].attributes;
        let id = self.mesh.push_area(area);
        self.corners.push(corners);
        self.assign_nodes(corners, id);
    }

    /// Gives the cells between these corners to an area.
    fn assign_nodes(&mut self, corners: [NodeId; 4], area: AreaId) {
        let mut row_end = Some(corners[NE]);
        let rows = self
            .nodes
            .line(Some(corners[NW]), Some(corners[SW]), NavDir::South);
        let mut cells = Vec::new();
        for row in rows {
            cells.extend(self.nodes.line(Some(row), row_end, NavDir::East));
            row_end = row_end.and_then(|end| self.nodes[end].to[NavDir::South as usize]);
        }
        for cell in cells {
            self.nodes[cell].area = Some(area);
            self.nodes[cell].is_covered = true;
        }
    }

    /// Connects each area to its neighbours, and to the areas it can jump down to.
    fn connect_areas(&mut self) {
        self.world
            .console_echo("  Connecting navigation areas...\n");
        for area in self.mesh.order.clone() {
            let [nw, ne, se, sw] = self.corners[area.index()];
            let before = |node: NodeId, dir: NavDir| self.nodes[node].to[dir as usize];
            // The points of the southern and the eastern edge belong to the neighbours, so the
            // walk goes along the last row and the last column.
            let edges = [
                (NavDir::North, Some(nw), Some(ne), NavDir::East),
                (NavDir::West, Some(nw), Some(sw), NavDir::South),
                (
                    NavDir::South,
                    before(sw, NavDir::North),
                    before(se, NavDir::North),
                    NavDir::East,
                ),
                (
                    NavDir::East,
                    before(ne, NavDir::West),
                    before(se, NavDir::West),
                    NavDir::South,
                ),
            ];
            for (side, from, end, along) in edges {
                let edge: Vec<NodeId> = self.nodes.line(from, end, along).collect();
                for node in edge {
                    let next = self.nodes[node].to[side as usize].map(|next| &self.nodes[next]);
                    let next = next
                        .filter(|next| next.to[side.opposite() as usize] == Some(node))
                        .and_then(|next| next.area);
                    let pos = self.nodes[node].pos;
                    let to = next.or_else(|| self.jump_down_area(pos, side));
                    if let Some(to) = to.filter(|&to| to != area) {
                        self.mesh.connect(area, to, side);
                    }
                }
            }
        }
    }

    /// The area that a jump from `from` in this direction lands on.
    fn jump_down_area(&mut self, from: Vec3, dir: NavDir) -> Option<AreaId> {
        let mut start = raise(from, HALF_HUMAN_HEIGHT);
        add_direction_vector(&mut start, dir, STEP / 2.0);
        let found =
            self.mesh
                .first_area_in_direction(self.world, start, dir, 4.0 * STEP, DEATH_DROP, None);
        let (area, to) = found?;
        can_jump_down(self.world, from, to).then_some(area)
    }

    /// Joins two areas that share a whole edge and lie on one plane, until there are none left.
    fn merge_areas(&mut self) {
        self.world.console_echo("  Merging navigation areas...\n");
        while let Some((area, adjacent, side)) = self.find_merge() {
            let adjacent_corners = self.corners[adjacent.index()];
            for corner in SIDE_CORNERS[side as usize] {
                self.corners[area.index()][corner] = adjacent_corners[corner];
            }
            self.finish_merge(area, adjacent, adjacent_corners);
        }
    }

    /// The first area that can take in a neighbour, and that neighbour.
    fn find_merge(&self) -> Option<(AreaId, AreaId, NavDir)> {
        const SIDES: [NavDir; 4] = [NavDir::North, NavDir::South, NavDir::West, NavDir::East];
        for (id, area) in self.mesh.areas() {
            let corners = &self.corners[id.index()];
            for side in SIDES {
                let ours = SIDE_CORNERS[side as usize];
                let theirs = SIDE_CORNERS[side.opposite() as usize];
                for &adjacent in area.connect[side as usize].iter().flatten() {
                    let other = &self.mesh[adjacent];
                    let other_corners = &self.corners[adjacent.index()];
                    if (0..2).all(|i| corners[ours[i]] == other_corners[theirs[i]])
                        && area.attributes == other.attributes
                        && area.is_coplanar(other)
                    {
                        return Some((id, adjacent, side));
                    }
                }
            }
        }
        None
    }

    /// Stretches `area` to its new corner points and deletes `adjacent`. The grid keeps the old
    /// size of `area`, as in the original.
    fn finish_merge(&mut self, area: AreaId, adjacent: AreaId, adjacent_corners: [NodeId; 4]) {
        let [lo, ne, hi, sw] = self.corners[area.index()].map(|node| self.nodes[node].pos);
        let grown = self.mesh.area_mut(area);
        grown.set_extent(Extent { lo, hi });
        (grown.ne_z, grown.sw_z) = (ne[2], sw[2]);
        self.assign_nodes(adjacent_corners, area);
        self.merge_connections(area, adjacent);
        self.mesh.delete_area(adjacent);
    }

    /// `area` takes over the connections from and to `adjacent`.
    fn merge_connections(&mut self, area: AreaId, adjacent: AreaId) {
        let connect = std::mem::take(&mut self.mesh.area_mut(adjacent).connect);
        for (dir, side) in NavDir::ALL.into_iter().zip(connect) {
            for to in side.into_iter().flatten() {
                if to != adjacent && to != area {
                    self.mesh.connect(area, to, dir);
                }
            }
        }
        self.mesh.disconnect(area, adjacent);
        for id in self.mesh.order.clone() {
            if id == area || id == adjacent {
                continue;
            }
            for side in &mut self.mesh.area_mut(id).connect {
                if side.contains(&Some(adjacent)) {
                    side.retain(|&to| to != Some(adjacent) && to != Some(area));
                    side.push(Some(area));
                }
            }
        }
    }
}

/// True when a bot can jump down from `from` to `to`, a fall that it survives but cannot climb
/// back.
fn can_jump_down(world: &mut dyn NavWorld, from: Vec3, to: Vec3) -> bool {
    let drop = from[2] - to[2];
    if drop <= JUMP_CROUCH_HEIGHT || drop >= DEATH_DROP {
        return false;
    }
    let start = [from[0], from[1], from[2] + HUMAN_HEIGHT];
    let over = [to[0], to[1], start[2]];
    let mut is_clear = |start: Vec3, end: Vec3| {
        let result = world.trace_line(start, end, IGNORE_MONSTERS, None);
        result.fraction == 1.0 && !result.start_solid
    };
    is_clear(start, over) && is_clear(over, [to[0], to[1], to[2] + 2.0])
}
