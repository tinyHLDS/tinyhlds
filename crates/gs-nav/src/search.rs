//! The searches over the mesh: the shortest path (A*), the areas around a place, and the cheapest
//! areas of the map.
//!
//! The original keeps the state of a search in the areas, so there is one search at a time.
//! [`NavSearch`] keeps it outside, and the mesh stays read-only.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, VecDeque};

use crate::area::{LadderDirection, ATTR_CROUCH, ATTR_JUMP};
use crate::geom::{diff, length, length_squared_2d, NavDir, Vec3};
use crate::ladder::NavLadder;
use crate::mesh::{AreaId, LadderId, NavMesh};
use crate::world::NavWorld;

/// How a path enters an area: the NavTraverseType values that a search produces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Traverse {
    Floor(NavDir),
    LadderUp,
    LadderDown,
}

impl Traverse {
    /// The number in the original.
    pub fn number(self) -> u8 {
        match self {
            Traverse::Floor(dir) => dir as u8,
            Traverse::LadderUp => 4,
            Traverse::LadderDown => 5,
        }
    }
}

/// Where a step of the search comes from.
#[derive(Clone, Copy, Debug)]
pub struct From {
    pub area: AreaId,
    pub cost_so_far: f32,
    pub ladder: Option<LadderId>,
}

/// The cost of a path up to an area. Below zero: no path goes through here. `None` is the start.
/// The search compares it before it rounds it, which decides between paths of the same length.
pub type CostFn<'a> = dyn FnMut(AreaId, Option<From>) -> f64 + 'a;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Closed,
    Open,
}

/// What the running search knows of an area.
#[derive(Clone, Copy, Debug, Default)]
struct Node {
    /// The search that wrote this. Anything else is left over from an earlier one.
    search: u32,
    state: State,
    parent: Option<(AreaId, Traverse)>,
    cost_so_far: f32,
    total: f32,
    /// [`OpenEntry::order`] of the entry that counts.
    order: i32,
}

/// An area on the open list. The list is a heap: when the cost of an area sinks, the old entry
/// stays in there, and its `order` tells that it no longer counts.
#[derive(Clone, Copy, Debug)]
struct OpenEntry {
    total: f32,
    /// Of two areas with the same cost, the original takes the one that got that cost first. Below
    /// zero: the area went in front of the ones with the same cost.
    order: i32,
    area: AreaId,
}

impl Ord for OpenEntry {
    /// The heap gives the greatest entry first: the cheapest, and then the oldest.
    fn cmp(&self, other: &Self) -> Ordering {
        let by_total = other.total.total_cmp(&self.total);
        by_total.then(other.order.cmp(&self.order))
    }
}

impl PartialOrd for OpenEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for OpenEntry {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for OpenEntry {}

/// The scratch memory of a search. Reuse one: after the first searches of a map it does not
/// allocate.
#[derive(Debug, Default)]
pub struct NavSearch {
    /// Indexed by [`AreaId`].
    nodes: Vec<Node>,
    /// The number of the running search.
    search: u32,
    open: BinaryHeap<OpenEntry>,
    order: i32,
    /// The areas to visit, for the searches that go outward without a cost.
    /// Each with the one it was reached from.
    queue: VecDeque<(AreaId, Option<AreaId>)>,
}

impl NavSearch {
    pub(crate) fn begin(&mut self, mesh: &NavMesh) {
        self.search = self.search.wrapping_add(1);
        if self.search == 0 {
            self.nodes.clear();
            self.search = 1;
        }
        self.nodes.resize(mesh.areas.len(), Node::default());
        self.open.clear();
        self.order = 0;
        self.queue.clear();
    }

    fn node(&self, area: AreaId) -> Option<&Node> {
        let node = self.nodes.get(area.index())?;
        (node.search == self.search).then_some(node)
    }

    /// The original looks for the place with `total`, and stores it rounded, as `node.total`.
    fn put_on_open_list(&mut self, area: AreaId, node: Node, total: f64) {
        let search = self.search;
        let is_in_front = total < f64::from(node.total);
        let order = match self.node(area) {
            // It stays where it is among the areas of the same cost.
            Some(old) if old.state == State::Open && old.total == node.total && !is_in_front => {
                old.order
            }
            _ => {
                self.order += 1;
                let order = if is_in_front { -self.order } else { self.order };
                let total = node.total;
                self.open.push(OpenEntry { total, order, area });
                order
            }
        };
        self.nodes[area.index()] = Node {
            search,
            state: State::Open,
            order,
            ..node
        };
    }

    /// Takes the cheapest area, which is closed from now on.
    fn pop_open_list(&mut self) -> Option<(AreaId, f32)> {
        while let Some(OpenEntry { area, order, .. }) = self.open.pop() {
            let node = &mut self.nodes[area.index()];
            if node.state == State::Open && node.order == order {
                node.state = State::Closed;
                return Some((area, node.cost_so_far));
            }
        }
        None
    }

    /// Returns whether there is a path, and the area on it closest to the goal. Follow
    /// [`NavSearch::parent`] from there to the start. Without a `goal` the path leads as close
    /// to `goal_pos` as possible, and none is complete. Without a `goal_pos` the centre of
    /// `goal` counts.
    pub fn build_path(
        &mut self,
        mesh: &NavMesh,
        start: AreaId,
        goal: Option<AreaId>,
        goal_pos: Option<Vec3>,
        cost: &mut CostFn,
    ) -> (bool, Option<AreaId>) {
        self.build_path_sorted(mesh, start, goal, goal_pos, cost, |total| {
            total as f32 as f64
        })
    }

    /// [`NavSearch::build_path`], where `sort_by` gives the cost that decides the place on the open
    /// list. The published build rounds it, except, where the compiler put the list code into the
    /// search.
    pub(crate) fn build_path_sorted(
        &mut self,
        mesh: &NavMesh,
        start: AreaId,
        goal: Option<AreaId>,
        goal_pos: Option<Vec3>,
        cost: &mut CostFn,
        sort_by: fn(f64) -> f64,
    ) -> (bool, Option<AreaId>) {
        let Some(target) = goal_pos.or_else(|| goal.map(|goal| mesh[goal].center)) else {
            return (false, None);
        };
        self.begin(mesh);
        if goal == Some(start) {
            return (true, goal);
        }

        let mut closest_distance = length(diff(mesh[start].center, target)) as f32;
        let mut closest = start;
        let cost_so_far = cost(start, None);
        if cost_so_far < 0.0 {
            return (false, None);
        }
        let node = Node {
            cost_so_far: cost_so_far as f32,
            total: closest_distance,
            ..Node::default()
        };
        self.put_on_open_list(start, node, f64::from(node.total));

        while let Some((area, cost_so_far)) = self.pop_open_list() {
            if goal == Some(area) {
                return (true, goal);
            }
            let mut step = |to: AreaId, how: Traverse, ladder: Option<LadderId>| {
                if to == area {
                    return;
                }
                let from = From {
                    area,
                    cost_so_far,
                    ladder,
                };
                let cost_so_far = cost(to, Some(from));
                let is_worse = |old: &Node| f64::from(old.cost_so_far) <= cost_so_far;
                if cost_so_far < 0.0 || self.node(to).is_some_and(is_worse) {
                    return;
                }
                let remaining = length(diff(mesh[to].center, target));
                if remaining < f64::from(closest_distance) {
                    closest = to;
                    closest_distance = remaining as f32;
                }
                let total = cost_so_far + remaining;
                let node = Node {
                    parent: Some((area, how)),
                    cost_so_far: cost_so_far as f32,
                    total: total as f32,
                    ..Node::default()
                };
                self.put_on_open_list(to, node, sort_by(total));
            };

            for dir in NavDir::ALL {
                for &to in mesh[area].connect[dir as usize].iter().flatten() {
                    step(to, Traverse::Floor(dir), None);
                }
            }
            let [up, down] = &mesh[area].ladders;
            // The original counts through the sides of the first ladder and never starts again, so
            // it finds nothing on the other ladders.
            if let Some(&id) = up.iter().find(|&&id| !mesh[id].is_dangling) {
                for to in exits_up(&mesh[id]) {
                    step(to, Traverse::LadderUp, Some(id));
                }
            }
            for &id in down {
                if let Some(to) = mesh[id].bottom_area {
                    step(to, Traverse::LadderDown, Some(id));
                }
            }
        }
        (false, Some(closest))
    }

    /// The area before this one on the path of the last search.
    pub fn parent(&self, area: AreaId) -> Option<(AreaId, Traverse)> {
        self.node(area)?.parent
    }

    /// The cost of the path to this area in the last search.
    pub fn cost_so_far(&self, area: AreaId) -> f32 {
        self.node(area).map_or(0.0, |node| node.cost_so_far)
    }

    /// The length of the path between the centres of two areas. -1 without a path.
    pub fn travel_distance(
        &mut self,
        mesh: &NavMesh,
        start: AreaId,
        goal: AreaId,
        cost: &mut CostFn,
    ) -> f64 {
        if !self.build_path(mesh, start, Some(goal), None, cost).0 {
            return -1.0;
        }
        let mut distance = 0.0;
        let mut at = goal;
        while let Some((parent, _)) = self.parent(at) {
            distance += length(diff(mesh[at].center, mesh[parent].center));
            at = parent;
        }
        distance
    }

    /// The length of the path to a position. -1 without a path.
    pub fn travel_distance_to(
        &mut self,
        mesh: &NavMesh,
        start_pos: Vec3,
        start: AreaId,
        goal_pos: Vec3,
        cost: &mut CostFn,
        world: &mut dyn NavWorld,
    ) -> f64 {
        let goal = mesh.nearest_area(goal_pos, false, world);
        let (true, Some(goal)) = self.build_path(mesh, start, goal, Some(goal_pos), cost) else {
            return -1.0;
        };
        let Some((mut at, _)) = self.parent(goal) else {
            return length(diff(goal_pos, start_pos));
        };
        let mut distance = length(diff(goal_pos, mesh[at].center));
        while let Some((parent, _)) = self.parent(at) {
            distance += length(diff(mesh[at].center, mesh[parent].center));
            at = parent;
        }
        distance
    }

    /// Puts an area on the list to visit, unless it has been there.
    pub(crate) fn visit_later(&mut self, area: AreaId, from: Option<AreaId>, cost_so_far: f32) {
        self.mark(area, cost_so_far);
        self.queue.push_back((area, from));
    }

    fn mark(&mut self, area: AreaId, cost_so_far: f32) {
        self.nodes[area.index()] = Node {
            search: self.search,
            cost_so_far,
            ..Node::default()
        };
    }

    pub(crate) fn is_marked(&self, area: AreaId) -> bool {
        self.node(area).is_some()
    }

    pub(crate) fn next_visit(&mut self) -> Option<(AreaId, Option<AreaId>)> {
        self.queue.pop_front()
    }

    /// Visits the areas from `start` outward, those that overlap the range, each with the one
    /// it was reached from. `visit` returns whether to go on from that area. A `max_range` of 0
    /// or less is no limit.
    pub fn surrounding(
        &mut self,
        mesh: &NavMesh,
        start: AreaId,
        pos: Vec3,
        max_range: f32,
        visit: &mut dyn FnMut(AreaId, Option<AreaId>) -> bool,
    ) {
        self.begin(mesh);
        self.visit_later(start, None, 0.0);
        while let Some((area, from)) = self.next_visit() {
            if !visit(area, from) {
                continue;
            }
            for &to in mesh[area].connect.iter().flatten().flatten() {
                self.add_surrounding(mesh, to, area, pos, max_range);
            }
            for &ladder in &mesh[area].ladders[LadderDirection::Up as usize] {
                let ladder = &mesh[ladder];
                if !ladder.is_dangling {
                    for to in exits_up(ladder) {
                        self.add_surrounding(mesh, to, area, pos, max_range);
                    }
                }
            }
            for &ladder in &mesh[area].ladders[LadderDirection::Down as usize] {
                if let Some(to) = mesh[ladder].bottom_area {
                    self.add_surrounding(mesh, to, area, pos, max_range);
                }
            }
        }
    }

    fn add_surrounding(
        &mut self,
        mesh: &NavMesh,
        area: AreaId,
        parent: AreaId,
        pos: Vec3,
        max_range: f32,
    ) {
        if self.is_marked(area) {
            return;
        }
        let mut distance = 0.0;
        if max_range > 0.0 {
            let to_area = diff(mesh[area].closest_point(pos), pos);
            let is_near = length_squared_2d(to_area) < f64::from(max_range).powi(2);
            // The way there counts too. Large areas need some slack.
            let step = diff(mesh[area].center, mesh[parent].center);
            let exact = f64::from(self.cost_so_far(parent)) + length(step);
            distance = exact as f32;
            if !is_near || exact > 1.5 * f64::from(max_range) {
                self.mark(area, distance);
                return;
            }
        }
        self.visit_later(area, Some(parent), distance);
    }
}

/// The areas to leave a ladder to at the top. Nobody can reach the one behind it.
fn exits_up(ladder: &NavLadder) -> impl Iterator<Item = AreaId> {
    let exits = [ladder.top_forward, ladder.top_left, ladder.top_right];
    exits.into_iter().flatten()
}

/// The length of the last step of a path.
pub(crate) fn step_length(mesh: &NavMesh, area: AreaId, from: From) -> f64 {
    match from.ladder {
        Some(ladder) => f64::from(mesh[ladder].length),
        None => length(diff(mesh[area].center, mesh[from.area].center)),
    }
}

/// The distance, with a penalty for a crouch or a jump.
pub fn shortest_path_cost(mesh: &NavMesh, area: AreaId, from: Option<From>) -> f64 {
    let Some(from) = from else { return 0.0 };
    let distance = step_length(mesh, area, from);
    let mut cost = distance + f64::from(from.cost_so_far);
    if mesh[area].attributes & ATTR_CROUCH != 0 {
        cost += 20.0 * distance;
    }
    if mesh[area].attributes & ATTR_JUMP != 0 {
        cost += 5.0 * distance;
    }
    cost
}

/// The lowest cost for the farthest area, for [`find_minimum_cost_area`].
pub fn far_away_cost(mesh: &NavMesh, pos: Vec3, area: AreaId) -> f32 {
    (1.0 / length(diff(pos, mesh[area].center))) as f32
}

/// One of the 32 cheapest areas of a decent size. Without any such area, one of all areas.
pub fn find_minimum_cost_area(
    mesh: &NavMesh,
    cost: &mut dyn FnMut(AreaId) -> f32,
    world: &mut dyn NavWorld,
) -> Option<AreaId> {
    const MIN_SIZE: f64 = 150.0;
    const CHEAP_AREAS: usize = 32;
    // On the stack: a bot asks for it as it decides.
    let (mut ids, mut costs) = ([None; CHEAP_AREAS], [0.0_f32; CHEAP_AREAS]);
    let mut count = 0;
    for (id, area) in mesh.areas() {
        if area.extent.size_x() < MIN_SIZE || area.extent.size_y() < MIN_SIZE {
            continue;
        }
        let cost = cost(id);
        if count < CHEAP_AREAS {
            (ids[count], costs[count]) = (Some(id), cost);
            count += 1;
            continue;
        }
        let mut expensive = 0;
        for i in 1..CHEAP_AREAS {
            if costs[i] > costs[expensive] {
                expensive = i;
            }
        }
        if costs[expensive] > cost {
            (ids[expensive], costs[expensive]) = (Some(id), cost);
        }
    }
    if count == 0 {
        return pick(&mesh.order, world);
    }
    pick(&ids[..count], world).flatten()
}

/// One of the items at random. The original reads past the end of an empty list.
pub(crate) fn pick<T: Copy>(items: &[T], world: &mut dyn NavWorld) -> Option<T> {
    if items.is_empty() {
        return None;
    }
    let which = world.random_long(0, items.len() as i32 - 1);
    items.get(usize::try_from(which).ok()?).copied()
}
