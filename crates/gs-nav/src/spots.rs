//! Where to hide, and who stands where.

use crate::area::{
    NavArea, SpotEncounter, ATTR_CROUCH, SPOT_GOOD_SNIPER, SPOT_IDEAL_SNIPER, SPOT_IN_COVER,
};
use crate::geom::{diff, length_squared, stored, Vec3, HUMAN_HEIGHT};
use crate::mesh::{AreaId, NavMesh, SpotId, BENEATH_LIMIT};
use crate::places::{Place, UNDEFINED_PLACE};
use crate::search::{pick, NavSearch};
use crate::world::NavWorld;

/// True when someone else is at that position, a player or a hostage.
pub fn is_spot_occupied(me: Option<u16>, pos: Vec3, world: &mut dyn NavWorld) -> bool {
    const CLOSE_RANGE: f64 = 75.0;
    let is_near = |who, range| Some(who) != me && range < CLOSE_RANGE;
    let player = world.closest_player(pos, None);
    player.is_some_and(|(who, range)| is_near(who, f64::from(range)))
        || (world.closest_hostage(pos)).is_some_and(|(who, range)| is_near(who, range))
}

/// The hiding spots that will do.
#[derive(Clone, Copy)]
struct Wanted {
    me: Option<u16>,
    /// How far from where. `None` is no limit.
    within: Option<(Vec3, f32)>,
    /// One of these must be set.
    flags: u8,
    place: Place,
    use_crouch_areas: bool,
}

impl Wanted {
    const MAX_SPOTS: usize = 256;

    /// Hiding spots with cover within the range. A range of 0 or less is no limit.
    fn near(me: Option<u16>, pos: Vec3, range: f32) -> Self {
        Wanted {
            me,
            within: (range > 0.0).then_some((pos, range)),
            flags: SPOT_IN_COVER,
            place: UNDEFINED_PLACE,
            use_crouch_areas: true,
        }
    }

    fn is_ok(&self, mesh: &NavMesh, spot: SpotId, world: &mut dyn NavWorld) -> bool {
        let spot = &mesh[spot];
        let in_range = |(from, range): (Vec3, f32)| {
            length_squared(diff(spot.pos, from)) <= f64::from(range).powi(2)
        };
        let in_crouch_area = || {
            let area = mesh.area_at(spot.pos, BENEATH_LIMIT);
            area.is_some_and(|area| mesh[area].attributes & ATTR_CROUCH != 0)
        };
        self.flags & spot.flags != 0
            && self.within.is_none_or(in_range)
            && (self.use_crouch_areas || !in_crouch_area())
            && !is_spot_occupied(self.me, spot.pos, world)
    }

    /// Adds the spots of one area. False when the list is full.
    fn collect(
        &self,
        mesh: &NavMesh,
        area: AreaId,
        spots: &mut Vec<SpotId>,
        world: &mut dyn NavWorld,
    ) -> bool {
        if self.place != UNDEFINED_PLACE && mesh[area].place != self.place {
            return true;
        }
        for &spot in &mesh[area].hiding_spots {
            if spots.len() == Self::MAX_SPOTS {
                break;
            }
            if self.is_ok(mesh, spot, world) {
                spots.push(spot);
            }
        }
        spots.len() < Self::MAX_SPOTS
    }

    fn collect_around(
        &self,
        search: &mut NavSearch,
        mesh: &NavMesh,
        pos: Vec3,
        start: AreaId,
        max_range: f32,
        world: &mut dyn NavWorld,
    ) -> Vec<SpotId> {
        let mut spots = Vec::with_capacity(Self::MAX_SPOTS);
        search.surrounding(mesh, start, pos, max_range, &mut |area, _| {
            self.collect(mesh, area, &mut spots, world)
        });
        spots
    }
}

/// The first kind of spot that `find` finds any of, the best kind for a sniper first. Returns
/// the spots and their kind.
fn find_best_kind(is_sniper: bool, mut find: impl FnMut(u8) -> Vec<SpotId>) -> (Vec<SpotId>, u8) {
    let kinds: &[u8] = if is_sniper {
        &[SPOT_IDEAL_SNIPER, SPOT_GOOD_SNIPER]
    } else {
        &[]
    };
    for &kind in kinds {
        let spots = find(kind);
        if !spots.is_empty() {
            return (spots, kind);
        }
    }
    (find(SPOT_IN_COVER), SPOT_IN_COVER)
}

/// A free hiding spot within the range, at random. `nearest` takes the closest one instead, but
/// not for a sniper with a sniper spot.
#[allow(clippy::too_many_arguments)]
pub fn find_nearby_hiding_spot(
    search: &mut NavSearch,
    mesh: &NavMesh,
    me: Option<u16>,
    pos: Vec3,
    start: AreaId,
    max_range: f32,
    sniper: bool,
    nearest: bool,
    world: &mut dyn NavWorld,
) -> Option<SpotId> {
    let near = Wanted::near(me, pos, max_range);
    let (spots, kind) = find_best_kind(sniper, |flags| {
        let wanted = Wanted { flags, ..near };
        wanted.collect_around(search, mesh, pos, start, max_range, world)
    });
    if !nearest || kind != SPOT_IN_COVER {
        return pick(&spots, world);
    }
    let mut closest = None;
    let mut close_range = 9_999_999_999.9;
    for spot in spots {
        let range = length_squared(diff(mesh[spot].pos, pos)) as f32;
        if range < close_range {
            close_range = range;
            closest = Some(spot);
        }
    }
    closest
}

/// A free hiding spot anywhere in that place, at random.
pub fn find_random_hiding_spot(
    mesh: &NavMesh,
    me: Option<u16>,
    place: Place,
    sniper: bool,
    world: &mut dyn NavWorld,
) -> Option<SpotId> {
    let anywhere = Wanted {
        place,
        ..Wanted::near(me, [0.0; 3], -1.0)
    };
    let (spots, _) = find_best_kind(sniper, |flags| {
        let wanted = Wanted { flags, ..anywhere };
        let mut spots = Vec::with_capacity(Wanted::MAX_SPOTS);
        for (area, _) in mesh.areas() {
            if !wanted.collect(mesh, area, &mut spots, world) {
                break;
            }
        }
        spots
    });
    pick(&spots, world)
}

/// A free hiding spot within the range, at random, with nobody's line of fire on the straight
/// way there and no player of `avoid_team` close by. 0 avoids no team.
#[allow(clippy::too_many_arguments)]
pub fn find_nearby_retreat_spot(
    search: &mut NavSearch,
    mesh: &NavMesh,
    me: Option<u16>,
    start_pos: Vec3,
    start: AreaId,
    max_range: f32,
    avoid_team: i32,
    use_crouch_areas: bool,
    world: &mut dyn NavWorld,
) -> Option<SpotId> {
    const DANGER_RANGE: f32 = 150.0;
    let wanted = Wanted {
        use_crouch_areas,
        ..Wanted::near(me, start_pos, max_range)
    };
    let mut spots = wanted.collect_around(search, mesh, start_pos, start, max_range, world);
    // RemoveSpot in the original.
    spots.retain(|&spot| {
        let pos = mesh[spot].pos;
        if is_crossing_line_of_fire(start_pos, pos, me, 0, world) {
            return false;
        }
        let is_near = |(_, range)| range < DANGER_RANGE;
        avoid_team == 0
            || !world
                .closest_player(pos, Some(avoid_team))
                .is_some_and(is_near)
    });
    pick(&spots, world)
}

/// The height of `start_a` to `end_a` where it crosses `start_b` to `end_b`, seen from above. For a
/// point of the first on the line through the second the original says yes without a position, and
/// its caller goes on with the zero vector.
fn intersect_2d(start_a: Vec3, end_a: Vec3, start_b: Vec3, end_b: [f64; 3]) -> Option<f64> {
    let (a, apart) = (diff(end_a, start_a), diff(start_a, start_b));
    let b = [0, 1].map(|i| end_b[i] - f64::from(start_b[i]));
    // The published game keeps the first step along X in a register, and the others not.
    let short = stored(a).map(f64::from);
    let denom = a[0] * b[1] - short[1] * b[0];
    if denom == 0.0 {
        return None;
    }
    let num_s = apart[1] * b[0] - apart[0] * b[1];
    if num_s == 0.0 {
        return Some(0.0);
    }
    let num_t = apart[1] * short[0] - apart[0] * short[1];
    let (s, t) = (num_s / denom, num_t / denom);
    let on_segment = |x: f64| (0.0..=1.0).contains(&x);
    (on_segment(s) && on_segment(t)).then(|| f64::from(start_a[2]) + s * a[2])
}

/// True when the straight way from `start` to `finish` crosses the aim of a live player. 0
/// ignores no team.
pub fn is_crossing_line_of_fire(
    start: Vec3,
    finish: Vec3,
    ignore: Option<u16>,
    ignore_team: i32,
    world: &mut dyn NavWorld,
) -> bool {
    const LONG_RANGE: f64 = 5000.0;
    let low = f64::from(start[2].min(finish[2]));
    let high = f64::from(start[2].max(finish[2])) + f64::from(HUMAN_HEIGHT);
    (1..=world.max_clients()).any(|slot| {
        let Some(player) = world.player(slot) else {
            return false;
        };
        if Some(player.entity) == ignore || (ignore_team != 0 && player.team == ignore_team) {
            return false;
        }
        let target = [0, 1, 2]
            .map(|i| f64::from(player.origin[i]) + LONG_RANGE * f64::from(player.forward[i]));
        intersect_2d(start, finish, player.origin, target)
            .is_some_and(|height| (low..=high).contains(&height))
    })
}

impl NavMesh {
    /// How many live players of the team are in the area. 0 counts every team.
    pub fn player_count(
        &self,
        area: AreaId,
        team: i32,
        ignore: Option<u16>,
        world: &mut dyn NavWorld,
    ) -> u32 {
        let players = (1..=world.max_clients()).filter_map(|slot| world.player(slot));
        let inside = players.filter(|player| {
            Some(player.entity) != ignore
                && (team == 0 || player.team == team)
                && self.contains(area, player.origin)
        });
        inside.count() as u32
    }
}

impl NavArea {
    /// The spots that come into view on the way through this area. The original has
    /// HasSpotEncounter to find out whether its pointer still lives. A borrow always does.
    pub fn spot_encounter(&self, from: AreaId, to: AreaId) -> Option<&SpotEncounter> {
        let mut encounters = self.encounters.iter();
        encounters.find(|e| e.from == Some(from) && e.to == Some(to))
    }
}
