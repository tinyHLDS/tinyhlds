//! A path as a list of points to walk to (CNavPath).

use crate::area::LadderDirection;
use crate::geom::{
    add_direction_vector, add_length, diff, raise, NavDir, Vec3, HALF_HUMAN_HEIGHT,
    HALF_HUMAN_WIDTH,
};
use crate::mesh::{AreaId, LadderId, NavMesh, BENEATH_LIMIT};
use crate::search::{CostFn, NavSearch, Traverse};
use crate::world::{ground_height, NavWorld};

/// One point of a path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathSegment {
    pub area: AreaId,
    /// How to get here from the point before. `None` for the first and the last point.
    pub how: Option<Traverse>,
    pub pos: Vec3,
    /// The ladder, when `how` is one.
    pub ladder: Option<LadderId>,
}

/// What [`NavPath::compute_for_bot`] found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BotPath {
    None,
    /// Both ends are in one area. This is the end, at the height the bot asked for.
    Straight(Vec3),
    Found,
    /// The way uses a ladder that is not there.
    Broken,
}

/// Reuse one: it allocates once.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavPath {
    segments: Vec<PathSegment>,
}

impl NavPath {
    const MAX_SEGMENTS: usize = 256;

    /// The path from `start` to `goal`, or as close to it as possible. False without any. A
    /// path inside one area is always true, and empty when no area is close to the goal.
    pub fn compute(
        &mut self,
        search: &mut NavSearch,
        mesh: &NavMesh,
        start: Vec3,
        goal: Vec3,
        cost: &mut CostFn,
        world: &mut dyn NavWorld,
    ) -> bool {
        self.segments.clear();
        self.segments.reserve_exact(Self::MAX_SEGMENTS);
        let Some(start_area) = mesh.nearest_area(start, false, world) else {
            return false;
        };
        let goal_area = mesh.area_at(goal, BENEATH_LIMIT);
        if goal_area == Some(start_area) {
            self.build_trivial_path(mesh, start, goal, world);
            return true;
        }

        let ground = match goal_area {
            Some(area) => Some(mesh[area].z_at(goal[0], goal[1]) as f32),
            None => ground_height(world, goal).map(|(height, _)| height),
        };
        let end = [goal[0], goal[1], ground.unwrap_or(goal[2])];
        let (_, last_area) = search.build_path(mesh, start_area, goal_area, Some(goal), cost);
        let Some(last_area) = last_area else {
            return false;
        };

        self.follow_parents(search, mesh, last_area);
        if self.segments.len() == 1 {
            self.build_trivial_path(mesh, start, goal, world);
            return true;
        }
        if !self.compute_positions(mesh) {
            self.invalidate();
            return false;
        }
        self.push_end(last_area, end);
        true
    }

    /// The path of a bot in `start_area` to `goal`, or to anywhere in `goal_area`, or as close
    /// as it gets. A goal without an area is not on the mesh.
    #[allow(clippy::too_many_arguments)]
    pub fn compute_for_bot(
        &mut self,
        search: &mut NavSearch,
        mesh: &NavMesh,
        (start_area, start): (AreaId, Vec3),
        goal_area: Option<AreaId>,
        goal: Option<Vec3>,
        cost: &mut CostFn,
        world: &mut dyn NavWorld,
    ) -> BotPath {
        self.segments.clear();
        self.segments.reserve_exact(Self::MAX_SEGMENTS);
        let Some(mut end) = goal.or_else(|| Some(mesh[goal_area?].center)) else {
            return BotPath::None;
        };
        // make sure path end position is on the ground
        match goal_area {
            Some(area) => end[2] = mesh[area].z_at(end[0], end[1]) as f32,
            None => to_ground(&mut end, world),
        }
        // if we are already in the goal area, build trivial path
        if goal_area == Some(start_area) {
            return self.straight(mesh, start_area, start, end);
        }
        let (_, last_area) = search.build_path(mesh, start_area, goal_area, goal, cost);
        let Some(last_area) = last_area else {
            return BotPath::None;
        };
        self.follow_parents(search, mesh, last_area);
        if self.segments.len() == 1 {
            return self.straight(mesh, start_area, start, end);
        }
        if !self.compute_positions(mesh) {
            self.invalidate();
            return BotPath::Broken;
        }
        if goal.is_none() {
            let last = self.segments[self.segments.len() - 1];
            let center = mesh[last_area].center;
            match last.how {
                Some(Traverse::Floor(NavDir::North | NavDir::South)) => {
                    (end[0], end[1]) = (last.pos[0], center[1]);
                }
                Some(Traverse::Floor(_)) => (end[0], end[1]) = (center[0], last.pos[1]),
                _ => {}
            }
            to_ground(&mut end, world);
        }
        self.push_end(last_area, end);
        BotPath::Found
    }

    /// From where the bot stands to a point in the same area.
    fn straight(&mut self, mesh: &NavMesh, area: AreaId, start: Vec3, end: Vec3) -> BotPath {
        self.segments.clear();
        for [x, y, _] in [start, end] {
            self.push_end(area, [x, y, mesh[area].z_at(x, y) as f32]);
        }
        BotPath::Straight(end)
    }

    /// The areas from the goal back to the start, with their centres. A path that is too long
    /// loses its first areas. There is always room for an end point.
    fn follow_parents(&mut self, search: &NavSearch, mesh: &NavMesh, last_area: AreaId) {
        let mut next = Some((last_area, None));
        while let Some((area, _)) = next.filter(|_| self.segments.len() < Self::MAX_SEGMENTS - 1) {
            next = search.parent(area).map(|(parent, how)| (parent, Some(how)));
            self.segments.push(PathSegment {
                area,
                how: next.and_then(|(_, how)| how),
                pos: mesh[area].center,
                ladder: None,
            });
        }
        self.segments.reverse();
    }

    /// A point that the path does not enter from another one.
    fn push_end(&mut self, area: AreaId, pos: Vec3) {
        self.segments.push(PathSegment {
            area,
            how: None,
            pos,
            ladder: None,
        });
    }

    /// Straight from `start` to `goal`.
    fn build_trivial_path(
        &mut self,
        mesh: &NavMesh,
        start: Vec3,
        goal: Vec3,
        world: &mut dyn NavWorld,
    ) {
        self.segments.clear();
        let Some(start_area) = mesh.nearest_area(start, false, world) else {
            return;
        };
        let Some(goal_area) = mesh.nearest_area(goal, false, world) else {
            return;
        };
        for (area, [x, y, _]) in [(start_area, start), (goal_area, goal)] {
            self.push_end(area, [x, y, mesh[area].z_at(x, y) as f32]);
        }
    }

    /// Turns the areas into points to walk to. False when a ladder is missing.
    fn compute_positions(&mut self, mesh: &NavMesh) -> bool {
        // The first point is the centre of its area, however the path got there.
        self.segments[0].how = None;
        let mut i = 1;
        while i < self.segments.len() {
            let (from, to) = (self.segments[i - 1], self.segments[i]);
            match to.how {
                Some(Traverse::Floor(dir)) => {
                    let top = step_over(mesh, from, to, dir);
                    self.segments[i].pos = top;
                    if !mesh.is_connected(to.area, from.area, None) {
                        // A jump down. Go on beyond the edge, then down to the ground below.
                        let top = push_out(top, dir);
                        self.segments[i].pos = top;
                        if self.segments.len() < Self::MAX_SEGMENTS - 1 {
                            let [x, y, _] = push_out(top, dir);
                            let pos = [x, y, mesh[to.area].z_at(x, y) as f32];
                            i += 1;
                            self.segments.insert(i, PathSegment { pos, ..to });
                        }
                    }
                }
                Some(how) => {
                    let Some((ladder, pos)) = find_ladder(mesh, from.area, to.area, how) else {
                        return false;
                    };
                    self.segments[i].ladder = Some(ladder);
                    self.segments[i].pos = pos;
                }
                None => {}
            }
            i += 1;
        }
        true
    }

    pub fn segments(&self) -> &[PathSegment] {
        &self.segments
    }

    pub fn is_valid(&self) -> bool {
        !self.segments.is_empty()
    }

    pub fn invalidate(&mut self) {
        self.segments.clear();
    }

    /// The last point.
    pub fn endpoint(&self) -> Option<Vec3> {
        Some(self.segments.last()?.pos)
    }

    pub fn length(&self) -> f32 {
        let steps = self.segments.windows(2);
        steps.fold(0.0, |sum, step| {
            add_length(sum, diff(step[1].pos, step[0].pos))
        })
    }

    /// The last point that is not farther along the path than that. `None` without a path.
    pub fn segment_at(&self, distance: f32) -> Option<usize> {
        let last = self.segments.len().checked_sub(1)?;
        if distance <= 0.0 {
            return Some(0);
        }
        let mut so_far = 0.0;
        for (i, step) in self.segments.windows(2).enumerate() {
            so_far = add_length(so_far, diff(step[1].pos, step[0].pos));
            if so_far > distance {
                return Some(i);
            }
        }
        Some(last)
    }

    pub fn draw(&self, world: &mut dyn NavWorld) {
        for step in self.segments.windows(2) {
            let [from, to] = [0, 1].map(|i| raise(step[i].pos, HALF_HUMAN_HEIGHT));
            world.beam(from, to, 2, [255, 75, 0]);
        }
    }
}

/// Puts a point on the ground below it, if there is one.
fn to_ground(pos: &mut Vec3, world: &mut dyn NavWorld) {
    if let Some((height, _)) = ground_height(world, *pos) {
        pos[2] = height;
    }
}

/// A point just inside the next area, as straight ahead as possible, and at a height that
/// can be reached from this one.
fn step_over(mesh: &NavMesh, from: PathSegment, to: PathSegment, dir: NavDir) -> Vec3 {
    /// Less than the smallest area.
    const STEP_IN: f32 = 5.0;
    let [x, y] = mesh.closest_point_in_portal(from.area, to.area, dir, from.pos);
    let mut pos = [x, y, 0.0];
    add_direction_vector(&mut pos, dir, STEP_IN);
    pos[2] = mesh[from.area].z_at(pos[0], pos[1]) as f32;
    pos
}

/// Further out from an edge to jump down from.
fn push_out(pos: Vec3, dir: NavDir) -> Vec3 {
    const PUSH_DISTANCE: f32 = 25.0;
    let [x, y] = dir.vector();
    [
        pos[0] + PUSH_DISTANCE * x,
        pos[1] + PUSH_DISTANCE * y,
        pos[2],
    ]
}

/// The ladder between two areas, and where to stand to get on it.
fn find_ladder(
    mesh: &NavMesh,
    from: AreaId,
    to: AreaId,
    how: Traverse,
) -> Option<(LadderId, Vec3)> {
    let up = how == Traverse::LadderUp;
    let way = if up {
        LadderDirection::Up
    } else {
        LadderDirection::Down
    };
    let mut ladders = mesh[from].ladders[way as usize].iter();
    let &id = ladders.find(|&&id| {
        let ladder = &mesh[id];
        if up {
            [ladder.top_forward, ladder.top_left, ladder.top_right].contains(&Some(to))
        } else {
            ladder.bottom_area == Some(to)
        }
    })?;
    let ladder = &mesh[id];
    let (mut pos, dir) = if up {
        (ladder.bottom, ladder.dir)
    } else {
        (ladder.top, ladder.dir.opposite())
    };
    add_direction_vector(&mut pos, dir, 2.0 * HALF_HUMAN_WIDTH);
    Some((id, pos))
}
