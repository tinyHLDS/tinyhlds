//! The ladders of the map, and the areas they connect.

use crate::area::LadderDirection;
use crate::geom::{
    add_direction_vector, diff, length, raise, stored, to_int, NavDir, Vec3, GENERATION_STEP_SIZE,
    HALF_HUMAN_WIDTH, HUMAN_HEIGHT, STEP,
};
use crate::mesh::{AreaId, LadderId, NavMesh, BENEATH_LIMIT};
use crate::world::{LadderBox, NavWorld, IGNORE_MONSTERS};
use gs_hooks::shared_util::fmt_g;

/// One ladder (CNavLadder).
#[derive(Clone, Debug, PartialEq)]
pub struct NavLadder {
    pub entity: u16,
    pub top: Vec3,
    pub bottom: Vec3,
    /// From before `top` moves to the height of the areas at the top.
    pub length: f32,
    /// The side a player climbs on.
    pub dir: NavDir,
    pub bottom_area: Option<AreaId>,
    /// The areas at the top, seen by a climbing player: straight on, left, right and behind.
    pub top_forward: Option<AreaId>,
    pub top_left: Option<AreaId>,
    pub top_right: Option<AreaId>,
    pub top_behind: Option<AreaId>,
    /// The bottom is too high above its area to climb on.
    pub is_dangling: bool,
}

impl NavLadder {
    /// The areas at the top: forward, left, right, behind.
    pub fn tops(&self) -> [Option<AreaId>; 4] {
        [
            self.top_forward,
            self.top_left,
            self.top_right,
            self.top_behind,
        ]
    }

    /// CNavLadder::OnDestroyNotify.
    pub(crate) fn forget(&mut self, dead: AreaId) {
        for area in [
            &mut self.top_forward,
            &mut self.top_left,
            &mut self.top_right,
            &mut self.top_behind,
            &mut self.bottom_area,
        ] {
            if *area == Some(dead) {
                *area = None;
            }
        }
    }
}

/// The first point on the way from `start` along `step`, at most `length` away, where a bot
/// fits next to the ladder. `start` when there is none.
fn first_clear(
    world: &mut dyn NavWorld,
    entity: u16,
    dir: NavDir,
    start: Vec3,
    along: Vec3,
    length: f32,
) -> Vec3 {
    const CLEARANCE: f64 = 32.0;
    let mut t = 0.0;
    while t <= length {
        let exact = [0, 1, 2].map(|i| f64::from(start[i]) + f64::from(t) * f64::from(along[i]));
        let on = stored(exact);
        let mut out = exact;
        add_direction_vector(&mut out, dir, CLEARANCE);
        let out = stored(out);
        let result = world.trace_line(on, out, IGNORE_MONSTERS, Some(entity));
        if result.fraction == 1.0 && !result.start_solid {
            return on;
        }
        t += 10.0;
    }
    start
}

/// The middle of a bot on the ladder, half a step above `end`.
fn bot_at(end: Vec3, dir: NavDir) -> Vec3 {
    let mut center = raise(end, STEP);
    add_direction_vector(&mut center, dir, HALF_HUMAN_WIDTH);
    center
}

impl NavMesh {
    /// Finds the ladders of the map again and connects them to the areas. The original leaves the
    /// old ladders in the lists of the areas. Nothing can call it on such a mesh.
    pub fn build_ladders(&mut self, world: &mut dyn NavWorld) {
        self.destroy_ladders();
        for ladder in world.ladders() {
            self.build_ladder(world, &ladder);
        }
    }

    fn destroy_ladders(&mut self) {
        self.ladders.clear();
        for area in self.areas.iter_mut().flatten() {
            area.ladders = Default::default();
        }
    }

    fn build_ladder(&mut self, world: &mut dyn NavWorld, ladder: &LadderBox) {
        let LadderBox {
            entity,
            abs_min,
            abs_max,
        } = *ladder;
        let middle = |i: usize| (f64::from(abs_min[i]) + f64::from(abs_max[i])) / 2.0;
        let (x, y) = (middle(0), middle(1));
        let mut top = [x as f32, y as f32, abs_max[2]];
        let mut bottom = [x as f32, y as f32, abs_min[2]];

        // A wall on one side says which way a ladder faces. The trace starts and ends a step
        // inside, in case the ladder touches the floor or the ceiling.
        let size = diff(abs_max, abs_min);
        let north_south = size[0] > size[1];
        let (x, y) = if north_south {
            (x, y + GENERATION_STEP_SIZE)
        } else {
            (x + GENERATION_STEP_SIZE, y)
        };
        let from = [x as f32, y as f32, bottom[2] + STEP];
        let to = [x as f32, y as f32, top[2] - STEP];
        let result = world.trace_line(from, to, IGNORE_MONSTERS, Some(entity));
        let blocked = result.fraction != 1.0 || result.start_solid;
        let dir = match (north_south, blocked) {
            (true, true) => NavDir::North,
            (true, false) => NavDir::South,
            (false, true) => NavDir::West,
            (false, false) => NavDir::East,
        };

        // Move both ends past blockages. A crate stands in front of a ladder in cs_office.
        let way = diff(top, bottom);
        let full = length(way) as f32;
        let along = if full > 0.0 {
            stored(way.map(|c| c / f64::from(full)))
        } else {
            [0.0, 0.0, 1.0]
        };
        bottom = first_clear(world, entity, dir, bottom, along, full);
        top = first_clear(world, entity, dir, top, along.map(|c| -c), full);
        let length = length(diff(top, bottom)) as f32;

        let id = LadderId::new(self.ladders.len());
        let bottom_area = self.nearest_area(bot_at(bottom, dir), true, world);
        match bottom_area {
            Some(area) => self.hang(area, LadderDirection::Up, id),
            None => world.alert_console(&unconnected("bottom", bottom)),
        }

        const NEAR: f32 = 75.0;
        let center = bot_at(top, dir);
        let mut find = |dir: NavDir, range: f32| {
            self.first_area_in_direction(world, center, dir, range, BENEATH_LIMIT, Some(entity))
                .map(|(area, _)| area)
                .filter(|&area| Some(area) != bottom_area)
        };
        let top_forward = find(dir.opposite(), NEAR);
        let top_left = find(dir.left(), NEAR);
        let top_right = find(dir.right(), NEAR);
        // Further, because the ladder hangs on the other side of the wall.
        let top_behind = find(dir, 2.0 * NEAR);

        // Nobody climbs up to the area behind, so it does not count here.
        if [top_forward, top_left, top_right] == [None; 3] {
            world.alert_console(&unconnected("top", top));
        }
        let tops = [top_forward, top_left, top_right, top_behind];
        for area in tops.into_iter().flatten() {
            self.hang(area, LadderDirection::Down, id);
        }

        // The ladder ends at the highest area around its top.
        let mut top_z = -99999.9;
        let mut adjusted = false;
        for area in tops.into_iter().flatten() {
            let z = self[area].closest_point(top)[2];
            if top_z < z {
                top_z = z;
                adjusted = true;
            }
        }
        if adjusted {
            top[2] = top_z;
        }

        let is_dangling = bottom_area.is_some_and(|area| {
            diff(bottom, self[area].closest_point(bottom))[2] > HUMAN_HEIGHT.into()
        });
        self.ladders.push(NavLadder {
            entity,
            top,
            bottom,
            length,
            dir,
            bottom_area,
            top_forward,
            top_left,
            top_right,
            top_behind,
            is_dangling,
        });
    }

    /// AddLadderUp and AddLadderDown.
    fn hang(&mut self, area: AreaId, dir: LadderDirection, ladder: LadderId) {
        self.area_mut(area).ladders[dir as usize].push(ladder);
    }

    /// Steps from `start` until it finds an area or hits a wall. Returns the area and the point
    /// on it.
    pub(crate) fn first_area_in_direction(
        &self,
        world: &mut dyn NavWorld,
        start: Vec3,
        dir: NavDir,
        range: f32,
        beneath_limit: f32,
        ignore: Option<u16>,
    ) -> Option<(AreaId, Vec3)> {
        let steps = to_int(f64::from(range) / GENERATION_STEP_SIZE + 0.5);
        let mut pos = start;
        for _ in 0..steps {
            add_direction_vector(&mut pos, dir, STEP);
            let result = world.trace_line(start, pos, IGNORE_MONSTERS, ignore);
            if result.fraction != 1.0 {
                return None;
            }
            if let Some(area) = self.area_at(pos, beneath_limit) {
                return Some((
                    area,
                    [pos[0], pos[1], self[area].z_at(pos[0], pos[1]) as f32],
                ));
            }
        }
        None
    }
}

fn unconnected(end: &str, at: Vec3) -> String {
    let [x, y, z] = at.map(|c| fmt_g(c.into()));
    format!("ERROR: Unconnected ladder {end} at ({x}, {y}, {z})\n")
}
