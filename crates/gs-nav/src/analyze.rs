//! What map learning finds out about the finished areas: where to hide, where to snipe, where
//! enemies come from, and where to look on the way (the analysis half of).

use std::collections::HashMap;

use crate::area::{
    ApproachInfo, HidingSpot, SpotEncounter, SpotOrder, ATTR_CROUCH, ATTR_JUMP, MAX_APPROACH_AREAS,
    SPOT_GOOD_SNIPER, SPOT_IDEAL_SNIPER, SPOT_IN_COVER,
};
use crate::geom::{
    add, diff, dot, length, length_squared, raise, stored, Extent, NavDir, Ray, Vec3,
    GENERATION_STEP_SIZE, HALF_HUMAN_HEIGHT, HUMAN_HEIGHT, STEP,
};
use crate::mesh::{AreaId, NavMesh, SpotId};
use crate::search::{step_length, From, NavSearch, Traverse};
use crate::world::{ground_height, NavWorld, IGNORE_GLASS, IGNORE_MONSTERS};

/// `NUM_TRAVERSE_TYPES`: how a path enters its first area.
const NOT_ENTERED: u8 = 7;

/// Hiding spots and snipers.
impl NavMesh {
    /// A hiding spot is a corner of the area where two walls meet.
    pub(crate) fn compute_hiding_spots(&mut self, id: AreaId, world: &mut dyn NavWorld) {
        const CORNER_SIZE: f32 = 20.0;
        const OFFSET: f32 = STEP / 2.0;
        let area = &self[id];
        if area.attributes & ATTR_JUMP != 0 {
            return;
        }

        // The number of sides with a wall at the corner, as in `NavArea::corners`.
        let mut walls = [0; 4];
        for dir in NavDir::ALL {
            let (along, [low, high]) = match dir {
                NavDir::North => (0, [0, 1]),
                NavDir::South => (0, [3, 2]),
                NavDir::East => (1, [1, 2]),
                NavDir::West => (1, [0, 3]),
            };
            let (mut open_lo, mut open_hi) = (999999.9, -999999.9);
            for &next in area.connect[dir as usize].iter().flatten() {
                let other = &self[next];
                if self.is_connected(next, id, Some(dir.opposite()))
                    && other.attributes & ATTR_JUMP == 0
                {
                    open_lo = other.extent.lo[along].min(open_lo);
                    open_hi = other.extent.hi[along].max(open_hi);
                }
            }
            walls[low] += u32::from(open_lo - area.extent.lo[along] >= CORNER_SIZE);
            walls[high] += u32::from(area.extent.hi[along] - open_hi >= CORNER_SIZE);
        }

        let corners = area.corners();
        // North-west, north-east, south-west, south-east.
        for (corner, x, y) in [
            (0, 1.0, 1.0),
            (1, -1.0, 1.0),
            (3, 1.0, -1.0),
            (2, -1.0, -1.0),
        ] {
            let pos = add(corners[corner], [x * OFFSET, y * OFFSET, 0.0]);
            if walls[corner] != 2 || self.is_hiding_spot_collision(id, pos) {
                continue;
            }
            let flags = if is_in_cover(world, pos) {
                SPOT_IN_COVER
            } else {
                0
            };
            let spot = SpotId::new(self.spots.len());
            self.spots.push(HidingSpot {
                id: self.next_spot_id,
                pos,
                flags,
            });
            self.next_spot_id = self.next_spot_id.wrapping_add(1);
            self.area_mut(id).hiding_spots.push(spot);
        }
    }

    /// True when the area has another hiding spot close by.
    fn is_hiding_spot_collision(&self, area: AreaId, pos: Vec3) -> bool {
        const COLLISION_RANGE: f32 = 30.0;
        self[area].hiding_spots.iter().any(|&spot| {
            let away = diff(self[spot].pos, pos);
            length_squared(away) < f64::from(COLLISION_RANGE * COLLISION_RANGE)
        })
    }

    pub(crate) fn compute_sniper_spots(&mut self, area: AreaId, world: &mut dyn NavWorld) {
        for spot in self[area].hiding_spots.clone() {
            let flags = self.sniper_flags(self[spot].pos, world);
            self.spots[spot.index()].flags |= flags;
        }
    }

    /// The `SPOT_*_SNIPER` bit of a spot that sees a place more than 1000 units away. The original
    /// traces to every place. Only one that is further than all before it changes the result, so
    /// only those are traced here.
    fn sniper_flags(&self, spot: Vec3, world: &mut dyn NavWorld) -> u8 {
        const MIN_RANGE: f64 = 1000.0;
        const LONG_RANGE: f32 = 1500.0;
        const MIN_IDEAL_AREA: f64 = 200.0 * 200.0;
        const HALF_STEP: f64 = GENERATION_STEP_SIZE / 2.0;
        let eye = raise(spot, HALF_HUMAN_HEIGHT);
        let mut farthest = 0.0f32;
        let mut seen: Option<Extent> = None;
        for (_, area) in self.areas() {
            let Extent { lo, hi } = area.extent;
            let steps = |from: f32, to: f32| {
                let first = (f64::from(from) + HALF_STEP) as f32;
                let next = |&at: &f32| Some((f64::from(at) + GENERATION_STEP_SIZE) as f32);
                // A damaged file can hold a place so far out that a step does not move.
                let on = move |&at: &f32| at < to && next(&at) != Some(at);
                std::iter::successors(Some(first), next).take_while(on)
            };
            for y in steps(lo[1], hi[1]) {
                for x in steps(lo[0], hi[0]) {
                    let place = [
                        x,
                        y,
                        (area.z_at(x, y) + f64::from(HALF_HUMAN_HEIGHT)) as f32,
                    ];
                    // Only the farthest range is rounded, so a place just as far can count too.
                    let range = length_squared(diff(eye, place));
                    if !(range >= MIN_RANGE * MIN_RANGE && range > f64::from(farthest)) {
                        continue;
                    }
                    let flags = IGNORE_MONSTERS | IGNORE_GLASS;
                    let result = world.trace_line(eye, place, flags, None);
                    if result.fraction != 1.0 || result.start_solid {
                        continue;
                    }
                    farthest = range as f32;
                    let seen = seen.get_or_insert(Extent {
                        lo: place,
                        hi: place,
                    });
                    for i in 0..2 {
                        seen.lo[i] = seen.lo[i].min(place[i]);
                        seen.hi[i] = seen.hi[i].max(place[i]);
                    }
                }
            }
        }
        match seen {
            None => 0,
            Some(seen) if seen.area() >= MIN_IDEAL_AREA || farthest >= LONG_RANGE * LONG_RANGE => {
                SPOT_IDEAL_SNIPER
            }
            Some(_) => SPOT_GOOD_SNIPER,
        }
    }
}

/// True when something is close above the spot or on half of the sides.
fn is_in_cover(world: &mut dyn NavWorld, spot: Vec3) -> bool {
    const COVER_RANGE: f64 = 100.0;
    const HALF_COVER: usize = 8;
    const INCREMENT: f32 = (std::f64::consts::PI / 8.0) as f32;
    let eye = [0.0, 0.0, f64::from(HALF_HUMAN_HEIGHT)];
    let exact = [0, 1, 2].map(|i| f64::from(spot[i]) + eye[i]);
    let from = stored(exact);
    let mut is_blocked = |to: [f64; 3]| {
        let result = world.trace_line(from, stored(to), IGNORE_MONSTERS, None);
        result.fraction != 1.0
    };
    if is_blocked([exact[0], exact[1], exact[2] + 20.0]) {
        return true;
    }
    let angles = std::iter::successors(Some(0.0_f32), |angle| Some(angle + INCREMENT))
        .take_while(|&angle| f64::from(angle) < 2.0 * std::f64::consts::PI);
    let covered = angles.filter(|&angle| {
        let (sin, cos) = f64::from(angle).sin_cos();
        let way = [cos, sin].map(|part| COVER_RANGE * f64::from(part as f32));
        let start = from.map(f64::from);
        is_blocked([start[0] + way[0], start[1] + way[1], start[2] + eye[2]])
    });
    covered.count() >= HALF_COVER
}

/// What to look at on the way through an area.
impl NavMesh {
    /// One encounter for each way in and out. The first half of an analysis cleared the old ones.
    /// The original crashes on a connection to an area that does not exist.
    pub(crate) fn compute_spot_encounters(&mut self, area: AreaId, world: &mut dyn NavWorld) {
        let sides = NavDir::ALL.into_iter().zip(&self[area].connect);
        let doors = sides.flat_map(|(dir, side)| side.iter().flatten().map(move |&to| (to, dir)));
        let doors: Vec<(AreaId, NavDir)> = doors.collect();
        let mut encounters = Vec::new();
        for (i, &from) in doors.iter().enumerate() {
            for (j, &to) in doors.iter().enumerate() {
                if i != j {
                    encounters.push(self.spot_encounter(area, from, to, world));
                }
            }
        }
        self.area_mut(area).encounters = encounters;
    }

    /// The hiding spots that come into view on a straight walk through the area, to the left
    /// or the right. A spot that is in view at the start or straight ahead does not count.
    fn spot_encounter(
        &self,
        area: AreaId,
        (from, from_dir): (AreaId, NavDir),
        (to, to_dir): (AreaId, NavDir),
        world: &mut dyn NavWorld,
    ) -> SpotEncounter {
        const SEE_SPOT_RANGE: f32 = 2000.0;
        // Not exactly the half of a right angle: the original has these four digits.
        #[allow(clippy::approx_constant)]
        const SIDEWAYS: f32 = 0.7071;
        let door = |next: AreaId, dir: NavDir| {
            let next = &self[next];
            let ([x, y], _) = self[area].portal_center(next, dir);
            let z = next.z_at(x, y) + f64::from(HALF_HUMAN_HEIGHT);
            [x.into(), y.into(), z]
        };
        let end: [f64; 3] = door(to, to_dir);
        let path = Ray {
            from: door(from, from_dir).map(|c| c as f32),
            to: end.map(|c| c as f32),
        };
        // The published build has not rounded the height of the end yet, but it has rounded
        // the length before it divides by it.
        let way = [0, 1, 2].map(|i| end[i] - f64::from(path.from[i]));
        let length = length(way) as f32;
        let dir = unit(way, length.into()).map(|c| c as f32);

        let in_cover = |&(_, spot): &(usize, &HidingSpot)| spot.flags & SPOT_IN_COVER != 0;
        let spots = self.spots.iter().enumerate().filter(in_cover);
        // The spots that nobody has seen yet.
        let mut hidden: Vec<(usize, &HidingSpot)> = spots.collect();
        let mut seen = Vec::new();
        let mut along = 0.0;
        loop {
            let is_last = along >= length;
            if is_last {
                along = length;
            }
            let eye = [0, 1, 2]
                .map(|i| (f64::from(path.from[i]) + f64::from(along) * f64::from(dir[i])) as f32);
            hidden.retain(|&(index, spot)| {
                let [x, y, z] = spot.pos.map(f64::from);
                let target = [x, y, z + f64::from(HALF_HUMAN_HEIGHT)];
                let delta = [0, 1, 2].map(|i| target[i] - f64::from(eye[i]));
                let distance_sq = length_squared(delta);
                if distance_sq > f64::from(SEE_SPOT_RANGE * SEE_SPOT_RANGE) {
                    return true;
                }
                let target = target.map(|c| c as f32);
                let flags = IGNORE_MONSTERS | IGNORE_GLASS;
                if world.trace_line(eye, target, flags, None).fraction != 1.0 {
                    return true;
                }
                let distance = f64::from(distance_sq as f32).sqrt();
                let to_spot = unit(delta.map(|c| f64::from(c as f32)), distance);
                let ahead = dot(dir, to_spot);
                if ahead.abs() < f64::from(SIDEWAYS) && along > 0.0 {
                    seen.push(SpotOrder {
                        t: along / length,
                        spot: Some(SpotId::new(index)),
                    });
                }
                false
            });
            if is_last {
                break;
            }
            along += STEP;
        }
        SpotEncounter {
            from: Some(from),
            from_dir: from_dir as u8,
            to: Some(to),
            to_dir: to_dir as u8,
            path,
            spots: seen,
        }
    }
}

/// Where enemies come from.
impl NavMesh {
    /// The areas that are large enough to matter for [`Self::compute_approach_areas`].
    pub(crate) fn good_sized_areas(&self) -> Vec<AreaId> {
        const MIN_SIZE: f64 = 200.0;
        let is_small = |extent: &Extent| extent.size_x() < MIN_SIZE || extent.size_y() < MIN_SIZE;
        let areas = self.areas().filter(|(_, area)| !is_small(&area.extent));
        areas.map(|(id, _)| id).collect()
    }

    /// Finds the last areas in view on the paths between this area and each of the `far` ones.
    /// After each path, the first area out of view is closed, to find another way around. The
    /// caller cleared the old result.
    pub(crate) fn compute_approach_areas(
        &mut self,
        id: AreaId,
        far: &[AreaId],
        search: &mut NavSearch,
        world: &mut dyn NavWorld,
    ) {
        let area = &self[id];
        let Some((ground, _)) = ground_height(world, area.center) else {
            return;
        };
        let height = if area.attributes & ATTR_CROUCH != 0 {
            0.9 * HALF_HUMAN_HEIGHT
        } else {
            0.9 * HUMAN_HEIGHT
        };
        let mut view = View {
            mesh: self,
            eye: [area.center[0], area.center[1], ground + height],
            known: HashMap::new(),
            world,
        };
        let mut approach = Vec::new();
        for starts_here in [true, false] {
            for &far in far {
                if view.sees(far) {
                    continue;
                }
                let ends = if starts_here { (id, far) } else { (far, id) };
                if let Err(Overflow) = view.approach_from(far, ends, search, &mut approach) {
                    let number = self[id].id;
                    world.console_echo(&format!(
                        "Overflow computing approach areas for area #{number}.\n"
                    ));
                    self.area_mut(id).approach = approach;
                    return;
                }
            }
        }
        self.area_mut(id).approach = approach;
    }
}

/// More than 256 closed areas.
struct Overflow;

/// What can be seen from one point.
struct View<'a> {
    mesh: &'a NavMesh,
    eye: Vec3,
    /// The answers so far. Nothing moves in between.
    known: HashMap<AreaId, bool>,
    world: &'a mut dyn NavWorld,
}

impl View<'_> {
    /// True when one of the corners is in view.
    fn sees(&mut self, area: AreaId) -> bool {
        if let Some(&answer) = self.known.get(&area) {
            return answer;
        }
        let answer = self.mesh[area].corners().into_iter().any(|corner| {
            let corner = [corner[0], corner[1], corner[2] + 0.75 * HUMAN_HEIGHT];
            let result = self
                .world
                .trace_line(self.eye, corner, IGNORE_MONSTERS, None);
            result.fraction == 1.0
        });
        self.known.insert(area, answer);
        answer
    }

    /// Adds the approach areas on all the ways between the `far` area and the eye. `ends` are
    /// the same two areas in the direction of the search.
    fn approach_from(
        &mut self,
        far: AreaId,
        ends: (AreaId, AreaId),
        search: &mut NavSearch,
        approach: &mut Vec<ApproachInfo>,
    ) -> Result<(), Overflow> {
        const MAX_PATH_LENGTH: usize = 256;
        const MAX_BLOCKED_AREAS: usize = 256;
        let mesh = self.mesh;
        let mut blocked: Vec<u32> = Vec::new();
        while approach.len() < MAX_APPROACH_AREAS {
            let mut cost =
                |area: AreaId, from: Option<From>| approach_cost(mesh, &blocked, area, from);
            if !search
                .build_path_sorted(mesh, ends.0, Some(ends.1), None, &mut cost, |total| total)
                .0
            {
                break;
            }
            let parent = |&(area, _): &(AreaId, _)| path_step(search, search.parent(area)?.0);
            let steps = std::iter::successors(path_step(search, ends.1), parent);
            let mut path: Vec<(AreaId, u8)> = steps.take(MAX_PATH_LENGTH).collect();
            if path.len() <= 2 {
                break;
            }
            // The path goes away from the eye.
            if ends.1 == far {
                path.reverse();
            }

            let Some(hidden) = (1..path.len()).find(|&i| {
                let is_next_to_eye = i == 1 && path[i].0 == far;
                !self.sees(path[i].0) && !is_next_to_eye
            }) else {
                // The original would look for the same path for ever.
                break;
            };
            if blocked.len() == MAX_BLOCKED_AREAS {
                return Err(Overflow);
            }
            // The far area itself stays open, to find the other ways to it.
            let block = if path[hidden].0 == far {
                hidden - 1
            } else {
                hidden
            };
            blocked.push(mesh[path[block].0].id);
            let (here, prev_to_here) = path[block - 1];
            if approach.iter().all(|known| known.here != Some(here)) {
                let (next, here_to_next) = path[block];
                approach.push(ApproachInfo {
                    here: Some(here),
                    prev: block.checked_sub(2).map(|prev| path[prev].0),
                    prev_to_here,
                    next: Some(next),
                    here_to_next,
                });
            }
        }
        Ok(())
    }
}

/// An area of the last path, and how the search entered it.
fn path_step(search: &NavSearch, area: AreaId) -> Option<(AreaId, u8)> {
    let how = search.parent(area).map(|(_, how)| Traverse::number(how));
    Some((area, how.unwrap_or(NOT_ENTERED)))
}

/// The walking distance, without the closed areas (ApproachAreaCost).
fn approach_cost(mesh: &NavMesh, blocked: &[u32], area: AreaId, from: Option<From>) -> f64 {
    if blocked.contains(&mesh[area].id) {
        return -1.0;
    }
    from.map_or(0.0, |from| {
        step_length(mesh, area, from) + f64::from(from.cost_so_far)
    })
}

/// `v` with a length of one. A zero vector becomes straight up.
fn unit(v: [f64; 3], length: f64) -> [f64; 3] {
    if length > 0.0 {
        v.map(|c| c / length)
    } else {
        [0.0, 0.0, 1.0]
    }
}
