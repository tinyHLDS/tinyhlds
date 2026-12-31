//! Walking along a path (CNavPathFollower and CStuckMonitor). The hostages do it this way. The
//! bots have their own way, and share [`NavPath`].

use crate::area::{ATTR_CROUCH, ATTR_JUMP, ATTR_PRECISE};
use crate::geom::{
    cross, diff, direction, dot, length, length_2d, length_squared, length_squared_2d, normalize,
    normalize_in_place, raise, stored, Vec3, HALF_HUMAN_HEIGHT, JUMP_CROUCH_HEIGHT, STEP_HEIGHT,
};
use crate::mesh::{AreaId, LadderId, NavMesh};
use crate::path::{NavPath, PathSegment};
use crate::search::Traverse;
use crate::trig::{bot_cos, bot_sin};
use crate::world::{
    is_walkable_trace_line_clear, NavWorld, WALK_THRU_BREAKABLES, WALK_THRU_EVERYTHING,
};

/// Where a walker is, for [`find_path_point`].
#[derive(Clone, Copy, Debug)]
pub struct Walker {
    pub feet: Vec3,
    pub eyes: Vec3,
    pub centroid: Vec3,
    pub is_crouching: bool,
}

/// What a walker feels for with [`avoid_obstacles`].
#[derive(Clone, Copy, Debug)]
pub struct Feelers {
    pub feet: Vec3,
    /// The level way to the left.
    pub side: Vec3,
    /// The normal of the floor.
    pub normal: Vec3,
    /// How far apart from the middle, and how long the feelers are.
    pub offset: f32,
    pub length: f32,
    /// How far the goal moves to the side.
    pub avoid_range: f32,
    /// Draws the feelers.
    pub is_drawn: bool,
}

/// Why a walk ended before the goal (IImprovEvent::MoveToFailureType).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveFailure {
    InvalidPath,
    Stuck,
    FellOff,
}

/// Who walks: the part of CImprov that a follower uses.
pub trait Improv {
    fn feet(&self) -> Vec3;
    fn centroid(&self) -> Vec3;
    fn eyes(&self) -> Vec3;
    /// The direction of the movement, in degrees.
    fn move_angle(&self) -> f32;
    fn is_running(&self) -> bool;
    fn is_crouching(&self) -> bool;
    fn is_jumping(&self) -> bool;
    fn is_using_ladder(&self) -> bool;
    fn last_known_area(&self) -> Option<AreaId>;
    /// GetSimpleGroundHeightWithFloor: the height and the normal of the ground.
    fn ground_with_floor(&mut self, pos: Vec3, world: &mut dyn NavWorld) -> Option<(f32, Vec3)>;
    fn crouch(&mut self);
    fn stand_up(&mut self, world: &mut dyn NavWorld);
    /// Moves toward a point close by.
    fn track_path(&mut self, goal: Vec3, delta: f32);
    /// `approach` is the point before the ladder, and `depart` the one after it.
    fn start_ladder(
        &mut self,
        ladder: LadderId,
        how: Traverse,
        approach: Option<Vec3>,
        depart: Option<Vec3>,
    );
    /// Moves along the ladder. True when done.
    fn traverse_ladder(
        &mut self,
        ladder: LadderId,
        how: Traverse,
        approach: Option<Vec3>,
        depart: Option<Vec3>,
        delta: f32,
    ) -> bool;
    fn on_move_to_success(&mut self, goal: Vec3);
    fn on_move_to_failure(&mut self, goal: Vec3, reason: MoveFailure);
}

/// The path and the walker stay with the caller.
#[derive(Clone, Debug, Default)]
pub struct PathFollower {
    /// The point to walk to. The path can turn before it, so the goal can be another one.
    index: usize,
    /// The point just behind the walker. `None` when the walker is nowhere near the path.
    behind: Option<usize>,
    is_ladder_started: bool,
    is_debug: bool,
    stuck: StuckMonitor,
}

impl PathFollower {
    pub fn new() -> Self {
        Self::default()
    }

    /// For a new path.
    pub fn reset(&mut self) {
        self.index = 1;
        self.is_ladder_started = false;
        self.stuck.reset();
    }

    /// Draws the path and the feelers.
    pub fn set_debug(&mut self, on: bool) {
        self.is_debug = on;
    }

    pub fn is_stuck(&self) -> bool {
        self.stuck.is_stuck()
    }

    pub fn reset_stuck(&mut self) {
        self.stuck.reset();
    }

    pub fn stuck_duration(&self, now: f32) -> f64 {
        self.stuck.duration(now)
    }

    /// Moves the walker along the path. At the end, or on a failure, the path becomes invalid.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        path: &mut NavPath,
        improv: &mut dyn Improv,
        mesh: &NavMesh,
        world: &mut dyn NavWorld,
        now: f32,
        delta: f32,
        avoid_obstacles: bool,
    ) {
        let Some(endpoint) = path.endpoint() else {
            return;
        };
        let step = self.follow(path, improv, mesh, world, now, avoid_obstacles);
        match step {
            Step::Ladder => self.climb(path.segments(), improv, delta),
            Step::Walk(goal) => improv.track_path(goal, delta),
            Step::Arrived => {
                improv.on_move_to_success(endpoint);
                path.invalidate();
            }
            Step::Failed(reason) => {
                improv.on_move_to_failure(endpoint, reason);
                path.invalidate();
            }
        }
    }

    fn follow(
        &mut self,
        path: &NavPath,
        improv: &mut dyn Improv,
        mesh: &NavMesh,
        world: &mut dyn NavWorld,
        now: f32,
        avoid_obstacles: bool,
    ) -> Step {
        const CLOSE_RANGE: f32 = 20.0;
        const AHEAD_RANGE: f32 = 300.0;
        const GIVE_UP_TIME: f64 = 2.0;

        let segments = path.segments();
        let Some(&node) = segments.get(self.index) else {
            return Step::Failed(MoveFailure::InvalidPath);
        };
        if node.ladder.is_some() {
            return Step::Ladder;
        }
        self.is_ladder_started = false;

        let to_node = diff(improv.feet(), node.pos);
        if length_squared(to_node) < f64::from(CLOSE_RANGE * CLOSE_RANGE) {
            self.index += 1;
            if self.index >= segments.len() {
                return Step::Arrived;
            }
        }
        let mut goal = node.pos;
        let walker = Walker {
            feet: improv.feet(),
            eyes: improv.eyes(),
            centroid: improv.centroid(),
            is_crouching: improv.is_crouching(),
        };
        let index = &mut self.index;
        self.behind = find_path_point(
            segments,
            index,
            &walker,
            mesh,
            world,
            AHEAD_RANGE,
            &mut goal,
        );
        let is_jump_ahead = !improv.is_using_ladder() && self.crouch(segments, improv, mesh, world);

        if self.is_debug {
            path.draw(world);
            let (from, to) = (improv.centroid(), raise(goal, STEP_HEIGHT));
            world.beam(from, to, 1, [255, 0, 255]);
            world.beam(to, from, 1, [255, 0, 255]);
        }

        self.stuck.update(improv, now);
        if self.stuck.duration(now) > GIVE_UP_TIME {
            return Step::Failed(MoveFailure::Stuck);
        }
        if self.fell_off(segments, improv.feet(), goal) {
            return Step::Failed(MoveFailure::FellOff);
        }
        if avoid_obstacles
            && !is_jump_ahead
            && !improv.is_jumping()
            && self.index < segments.len() - 1
        {
            self.avoid_obstacles(improv, mesh, world, &mut goal);
        }
        Step::Walk(goal)
    }

    fn climb(&mut self, segments: &[PathSegment], improv: &mut dyn Improv, delta: f32) {
        let node = segments[self.index];
        let (Some(ladder), Some(how)) = (node.ladder, node.how) else {
            return;
        };
        let pos = |i: usize| segments.get(i).map(|segment| segment.pos);
        let approach = self.index.checked_sub(1).and_then(pos);
        let depart = pos(self.index + 1);
        if !self.is_ladder_started {
            improv.start_ladder(ladder, how, approach, depart);
            self.is_ladder_started = true;
        }
        if improv.traverse_ladder(ladder, how, approach, depart, delta) {
            self.index += 1;
        }
    }

    /// Crouches in a crouch area and close to the next one, and stands up elsewhere. Returns
    /// whether a jump area comes first: crouching would spoil the jump.
    fn crouch(
        &self,
        segments: &[PathSegment],
        improv: &mut dyn Improv,
        mesh: &NavMesh,
        world: &mut dyn NavWorld,
    ) -> bool {
        const CROUCH_RANGE: f32 = 50.0;
        let attributes = |area: AreaId| mesh[area].attributes;
        let here = improv.last_known_area().map_or(0, attributes);
        if here & (ATTR_CROUCH | ATTR_JUMP) == ATTR_CROUCH {
            improv.crouch();
        }
        let mut is_jump_ahead = false;
        for segment in &segments[self.index..] {
            let area = &mesh[segment.area];
            if area.attributes & ATTR_JUMP != 0 {
                is_jump_ahead = true;
                break;
            }
            let way = diff(area.closest_point(improv.centroid()), improv.feet());
            if length_squared_2d(way) > f64::from(CROUCH_RANGE * CROUCH_RANGE) {
                break;
            }
            if area.attributes & ATTR_CROUCH != 0 {
                improv.crouch();
                return false;
            }
        }
        if !improv.is_jumping() {
            improv.stand_up(world);
        }
        is_jump_ahead
    }

    /// True when the goal is out of reach above the walker, and so is the next point. Only the
    /// goal is too high in the middle of a jump down.
    fn fell_off(&self, segments: &[PathSegment], feet: Vec3, goal: Vec3) -> bool {
        const CLOSE_RANGE: f32 = 75.0;
        let too_high = |pos: Vec3| diff(pos, feet)[2] > f64::from(JUMP_CROUCH_HEIGHT);
        let is_near = length_squared_2d(diff(feet, goal)) < f64::from(CLOSE_RANGE * CLOSE_RANGE);
        let next = self.behind.and_then(|behind| segments.get(behind + 1));
        too_high(goal) && is_near && next.is_none_or(|next| too_high(next.pos))
    }

    /// Feels for obstacles left and right. When only one side hits something, the goal moves to
    /// the other side.
    fn avoid_obstacles(
        &self,
        improv: &mut dyn Improv,
        mesh: &NavMesh,
        world: &mut dyn NavWorld,
        goal: &mut Vec3,
    ) {
        let is_precise = |area: AreaId| mesh[area].attributes & ATTR_PRECISE != 0;
        if improv.last_known_area().is_some_and(is_precise) {
            return;
        }
        let (offset, length, avoid_range) = if improv.is_crouching() {
            (20.0, 20.0, 150.0)
        } else if improv.is_running() {
            (25.0, 50.0, 300.0)
        } else {
            (25.0, 30.0, 300.0)
        };

        let angle = improv.move_angle();
        let mut dir = [bot_cos(angle), bot_sin(angle), 0.0];
        normalize_in_place(&mut dir);
        let side = [-dir[1], dir[0], 0.0];
        // The feelers follow the slope of the floor.
        let Some((_, normal)) = improv.ground_with_floor(improv.eyes(), world) else {
            return;
        };
        let feelers = Feelers {
            feet: improv.feet(),
            side,
            normal,
            offset,
            length,
            avoid_range,
            is_drawn: self.is_debug,
        };
        avoid_obstacles(&feelers, world, goal);
    }
}

/// The closest point of the path that the walker can see, and the point of the path before it. The
/// original can also look at the whole path, but nobody asks for that.
pub fn find_our_position(
    segments: &[PathSegment],
    index: usize,
    walker: &Walker,
    world: &mut dyn NavWorld,
) -> Option<(usize, Vec3)> {
    let &Walker { feet, eyes, .. } = walker;
    let first = index.saturating_sub(3).max(1);
    let end = (index + 3).min(segments.len());
    let mut close_dist_sq = 1.0e10;
    let mut closest = None;
    for i in first..end {
        let (from, to) = (segments[i - 1].pos, segments[i].pos);
        let (along, length) = direction(diff(to, from));
        let close_length = dot(diff(feet, from), along);
        let pos = if close_length <= 0.0 {
            from
        } else if close_length >= length {
            to
        } else {
            stored([0, 1, 2].map(|i| along[i] * close_length + f64::from(from[i])))
        };
        let dist_sq = length_squared(diff(pos, feet));
        if dist_sq < f64::from(close_dist_sq) {
            let probe = raise(pos, HALF_HUMAN_HEIGHT);
            if is_walkable_trace_line_clear(world, eyes, probe, WALK_THRU_EVERYTHING) {
                close_dist_sq = dist_sq as f32;
                closest = Some((i - 1, pos));
            }
        }
    }
    closest
}

/// Moves the goal to a point up to `ahead_range` along the path, and `index` to the next
/// point of the path. Returns the point just behind the walker. Off the path or before its first point, both stay.
pub fn find_path_point(
    segments: &[PathSegment],
    index: &mut usize,
    walker: &Walker,
    mesh: &NavMesh,
    world: &mut dyn NavWorld,
    ahead_range: f32,
    goal: &mut Vec3,
) -> Option<usize> {
    /// A point closer than this is as good as reached. Going for it makes a bot wiggle.
    const CLOSE_EPSILON: f32 = 20.0;
    let (behind, close) = find_our_position(segments, *index, walker, world)?;
    if behind == 0 {
        return Some(0);
    }
    let last = segments.len() - 1;
    let must_stop = |i: usize| {
        let PathSegment { ladder, area, .. } = segments[i];
        ladder.is_some() || mesh[area].attributes & ATTR_JUMP != 0
    };

    // In 2D, because the next point can float in the air before a jump down.
    let is_close = |i: &usize| {
        length_squared_2d(diff(segments[*i].pos, close)) < (CLOSE_EPSILON * CLOSE_EPSILON).into()
    };
    let next = (behind + 1..=last).find(|i| !is_close(i));
    let reached = next.map_or(last, |next| next - 1);
    let next = next.unwrap_or(last);
    if walker.is_crouching {
        // Follow the path exactly.
        (*index, *goal) = (next, segments[next].pos);
    } else if reached > *index && must_stop(reached) {
        (*index, *goal) = (reached, segments[reached].pos);
    } else if must_stop(next) {
        (*index, *goal) = (next, segments[next].pos);
    } else {
        let ahead = look_ahead(segments, next, walker, world, ahead_range, must_stop);
        (*index, *goal) = ahead;
    }
    Some(behind)
}

/// The second half of FeelerReflexAdjustment: when only one of two feelers along the floor hits
/// something, the goal moves to the other side.
pub fn avoid_obstacles(feelers: &Feelers, world: &mut dyn NavWorld, goal: &mut Vec3) {
    /// The walker steps over anything lower.
    const FEELER_HEIGHT: f32 = STEP_HEIGHT + 0.1;
    let (dir, left) = along_floor(feelers.side, feelers.normal);
    let feet = feelers.feet.map(f64::from);
    let feet = [feet[0], feet[1], feet[2] + f64::from(FEELER_HEIGHT)];
    let sideways = left.map(|c| f64::from(c) * f64::from(feelers.offset));
    let ahead = dir.map(|c| f64::from(c) * f64::from(feelers.length));
    let mut is_clear = |from: [f64; 3], to: [f64; 3]| {
        let (from, to) = (stored(from), stored(to));
        let is_clear = is_walkable_trace_line_clear(world, from, to, WALK_THRU_EVERYTHING);
        if feelers.is_drawn {
            let color = if is_clear { [0, 255, 0] } else { [255, 0, 0] };
            world.beam(from, to, 1, color);
        }
        is_clear
    };
    // The published game rounds some of these sums on the way and not others.
    let from = [0, 1, 2].map(|i| feet[i] + sideways[i]);
    let start = [from[0] as f32, from[1] as f32].map(f64::from);
    let to = [start[0] + ahead[0], start[1] + ahead[1], from[2] + ahead[2]];
    let left_clear = is_clear(from, to);

    let (feet, sideways, ahead) = (stored(feet), stored(sideways), stored(ahead));
    let from = diff(feet, sideways);
    let start = [from[0], from[1], f64::from(from[2] as f32)];
    let to = [0, 1, 2].map(|i| start[i] + f64::from(ahead[i]));
    let right_clear = is_clear(from, to);

    let veer = match (left_clear, right_clear) {
        (true, false) => f64::from(feelers.avoid_range),
        (false, true) => -f64::from(feelers.avoid_range),
        _ => return,
    };
    *goal = [0, 1, 2].map(|i| (f64::from(goal[i]) + f64::from(left[i]) * veer) as f32);
}

/// The way forward along a floor, and the way to the left of it, from a level way to the left.
/// The second cross product uses the X and Y of the first before they are rounded.
fn along_floor(side: Vec3, normal: Vec3) -> (Vec3, Vec3) {
    let normal = normal.map(f64::from);
    let mut dir = cross(side.map(f64::from), normal);
    dir[2] = f64::from(dir[2] as f32);
    (stored(dir), stored(cross(dir, normal)))
}

/// What [`PathFollower::follow`] wants to happen.
enum Step {
    Ladder,
    Walk(Vec3),
    Arrived,
    Failed(MoveFailure),
}

/// The second half of FindPathPoint: a point up to `ahead_range` along the path that the walker
/// can see, and the index of the next point of the path. `start` is that index, above 0, and
/// changes only when the point is too close.
fn look_ahead(
    segments: &[PathSegment],
    start: usize,
    walker: &Walker,
    world: &mut dyn NavWorld,
    ahead_range: f32,
    must_stop: impl Fn(usize) -> bool,
) -> (usize, Vec3) {
    /// A goal closer than this makes the walker stop and wiggle.
    const MIN_RANGE: f32 = 50.0;
    let &Walker {
        feet,
        eyes,
        centroid,
        ..
    } = walker;
    let last = segments.len() - 1;
    let way_to = |i: usize| diff(segments[i].pos, segments[i - 1].pos);
    let start_dir = stored(direction(way_to(start)).0);

    // Go along the path up to the range, a turn, a wall, or a point to stop at.
    let mut prev_dir = start_dir;
    let mut range_so_far = 0.0;
    let mut is_visible = true;
    let mut is_corner = false;
    let mut after = last;
    for i in start..=last {
        let [x, y, z] = normalize(way_to(i));
        let dir = stored([x, y, z]);
        let is_turning_back = dot([dir[0].into(), dir[1].into(), z], start_dir) < 0.0;
        is_corner = !is_turning_back && dot(dir, prev_dir) < 0.5;
        if is_turning_back || is_corner {
            after = start.max(i - 1);
            break;
        }
        prev_dir = dir;
        let probe = raise(segments[i].pos, HALF_HUMAN_HEIGHT);
        is_visible = is_walkable_trace_line_clear(world, eyes, probe, WALK_THRU_BREAKABLES);
        if !is_visible || must_stop(i) {
            after = i;
            break;
        }
        let from = if i == start {
            feet
        } else {
            segments[i - 1].pos
        };
        let along = diff(segments[i].pos, from);
        let range = f64::from(range_so_far) + length_2d(along);
        range_so_far = range as f32;
        if range >= ahead_range.into() {
            after = i;
            break;
        }
    }

    let before = segments[after - 1].pos;
    let way = way_to(after);
    let too_far = f64::from(range_so_far) - f64::from(ahead_range);
    let part = ((1.0 - too_far / length_2d(way)) as f32).clamp(0.0, 1.0);
    let ahead = stored(way).map(|c| f64::from(c) * f64::from(part));
    let ahead = [0, 1, 2].map(|i| f64::from(before[i]) + ahead[i]);
    let mut point = stored(ahead);
    if !is_visible {
        // The original moves the point back until it is in sight, but looks at the same place each
        // time. So it stays, or goes back all the way.
        let height = (ahead[2] + f64::from(HALF_HUMAN_HEIGHT)) as f32;
        let probe = [point[0] + 0.0, point[1] + 0.0, height];
        let is_hidden =
            |world| !is_walkable_trace_line_clear(world, eyes, probe, WALK_THRU_BREAKABLES);
        if part <= 0.0 || (part > 0.0 && is_hidden(world)) {
            point = before;
        }
    }
    if is_corner {
        return (start, point);
    }

    // Further down the path when the point is behind the walker or too close.
    let [x, y, _] = diff(point, centroid);
    let is_behind = x * f64::from(start_dir[0]) + y * f64::from(start_dir[1]) < 0.0;
    let range_sq = |pos: Vec3| length_squared_2d(diff(pos, centroid));
    if !is_behind && range_sq(point) >= (MIN_RANGE * MIN_RANGE).into() {
        return (start, point);
    }
    let is_far = |i: usize| range_sq(segments[i].pos) > (MIN_RANGE * MIN_RANGE).into();
    let next = (start..last)
        .find(|&i| must_stop(i) || is_far(i))
        .unwrap_or(last);
    (next, segments[next].pos)
}

const VEL_SAMPLES: usize = 5;

/// Notices that a walker does not get anywhere.
#[derive(Clone, Debug, Default)]
pub struct StuckMonitor {
    is_stuck: bool,
    stuck_spot: Vec3,
    stuck_time: f32,
    last_centroid: Vec3,
    last_time: f32,
    /// The latest speeds, oldest at `vel_index` once all are there.
    vel: [f32; VEL_SAMPLES],
    vel_index: usize,
    vel_count: usize,
}

impl StuckMonitor {
    pub fn reset(&mut self) {
        self.is_stuck = false;
        self.vel_index = 0;
        self.vel_count = 0;
    }

    pub fn update(&mut self, improv: &dyn Improv, now: f32) {
        const UNSTUCK_RANGE: f32 = 75.0;
        let centroid = improv.centroid();
        if self.is_stuck {
            let way = diff(centroid, self.stuck_spot);
            if length_squared(way) > (UNSTUCK_RANGE * UNSTUCK_RANGE).into() {
                self.reset();
            }
        } else {
            let [x, y, z] = diff(centroid, self.last_centroid);
            let z = if improv.is_using_ladder() { z } else { 0.0 };
            let way = [f64::from(x as f32), f64::from(y as f32), z];
            let delta = f64::from(now) - f64::from(self.last_time);
            if delta <= 0.0 {
                return;
            }
            self.last_time = now;
            self.vel[self.vel_index] = (length(way) / delta) as f32;
            self.vel_index = (self.vel_index + 1) % VEL_SAMPLES;
            if self.vel_count < VEL_SAMPLES {
                self.vel_count += 1;
            } else {
                let sum: f64 = self.vel.iter().copied().map(f64::from).sum();
                let average = (sum / VEL_SAMPLES as f64) as f32;
                // Down a ladder is slow.
                let stuck_vel = if improv.is_using_ladder() { 10.0 } else { 20.0 };
                if average < stuck_vel {
                    self.is_stuck = true;
                    self.stuck_spot = centroid;
                    self.stuck_time = now;
                }
            }
        }
        self.last_centroid = centroid;
    }

    pub fn is_stuck(&self) -> bool {
        self.is_stuck
    }

    /// How long the walker has been stuck.
    pub fn duration(&self, now: f32) -> f64 {
        if !self.is_stuck {
            0.0
        } else if self.stuck_time > 0.0 {
            f64::from(now) - f64::from(self.stuck_time)
        } else {
            // IntervalTimer::GetElapsedTime of a timer that did not start.
            f64::from(99999.9_f32)
        }
    }
}
