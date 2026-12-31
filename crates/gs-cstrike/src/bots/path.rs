//! The heavy part of how a bot walks: the search for a path and what it costs, and the traces
//! that find the way along it. The mind (`lua/bots/path.lua`) says when each of them runs.

use crate::questions;
use gs_hooks::surface::EngineApi;
use gs_nav::{
    ground_height, simple_ground_height, traverse_dir, ApproachInfo, AreaId, BotPath, DangerMap,
    Extent, Feelers, From, NavMesh, NavWorld, Vec3, Walker, ATTR_CROUCH, ATTR_JUMP, ATTR_PRECISE,
    HALF_HUMAN_HEIGHT, IGNORE_GLASS, IGNORE_MONSTERS, STEP_HEIGHT,
};

use super::gamestate::length_squared_between;
use super::host::World;
use super::senses::{team_number, Body, Paths, Senses, MAX_PATH_LENGTH};
use super::sight::Smokes;
use super::tasks::FL_NOTARGET;
use super::util;
use super::zones::{Level, MapKnowledge};
use super::BotManager;
use crate::actors::Actors;
use crate::consts::{EF_NODRAW, FL_DUCKING};
use crate::entity::GameState;
use crate::toggle::{length_2d_f64, length_f64};

/// MAX_APPROACH_POINTS.
pub(super) const MAX_APPROACH_POINTS: usize = 16;
/// MAX_CHECKED_SPOTS.
const MAX_CHECKED_SPOTS: usize = 64;
/// The clients of the biggest server.
const MAX_FRIENDS: usize = 32;

/// RouteType.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route {
    Fastest,
    Safest,
}

impl Route {
    pub(super) fn of(is_fastest: bool) -> Route {
        if is_fastest {
            Route::Fastest
        } else {
            Route::Safest
        }
    }
}

/// How a bot means to go: the route, and what else of its mind decides about the cost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Trip {
    pub(super) route: Route,
    /// Hostages follow the bot.
    pub(super) has_hostages: bool,
    /// m_isAttacking
    pub(super) is_attacking: bool,
}

impl Trip {
    pub(super) fn new(is_fastest: bool, body: &Body) -> Trip {
        Trip {
            route: Route::of(is_fastest),
            has_hostages: body.escort_count != 0,
            is_attacking: body.is_attacking,
        }
    }
}

/// What [`PathCost`] knows of the bot.
#[derive(Clone, Copy, Debug)]
struct Traveller {
    trip: Trip,
    aggression: f32,
    health: f32,
    /// 0 for the Terrorists and 1 for the others.
    team: usize,
    is_zombie: bool,
    now: f32,
}

/// What the way to an area costs a bot. Where the friends stand is asked once per search.
pub(super) struct PathCost<'a> {
    mesh: &'a NavMesh,
    danger: &'a mut DangerMap,
    bot: Traveller,
    friends: [Vec3; MAX_FRIENDS],
    friend_count: usize,
}

impl PathCost<'_> {
    pub(super) fn cost(&mut self, area: AreaId, from: Option<From>) -> f64 {
        let bot = self.bot;
        let is_fastest = bot.trip.route == Route::Fastest;
        let danger_factor = (1.0 - f64::from(0.95_f32) * f64::from(bot.aggression)) * 100.0;
        let Some(from) = from else {
            if is_fastest {
                return 0.0;
            }
            // first area in path, cost is just danger
            return danger_factor * f64::from(self.danger.get(area, bot.team, bot.now));
        };
        let (here, before) = (&self.mesh[area], &self.mesh[from.area]);
        // cannot actually walk in jump areas - disallow moving from jump area to jump area
        if before.attributes & here.attributes & ATTR_JUMP != 0 {
            return -1.0;
        }
        let distance = match from.ladder {
            Some(ladder) => f64::from(self.mesh[ladder].length),
            None => length_f64(sub(here.center, before.center)),
        };
        let cost = distance + f64::from(from.cost_so_far);
        // zombies ignore all path penalties
        if bot.is_zombie {
            return cost;
        }
        // The published build rounds here and below to keep a number over a call. That decides
        // between paths of the same length.
        let (distance, mut cost) = (stored(distance), stored(cost));
        // add cost of "jump down" pain unless we're jumping into water
        if !self.mesh.is_connected(area, from.area, None) {
            let damage = fall_damage(-self.mesh.height_change(from.area, area));
            if damage > 0.0 {
                if damage + 10.0 >= f64::from(bot.health) {
                    return -1.0;
                }
                let tolerance = 15.0 * f64::from(bot.aggression) + 10.0;
                if !is_fastest || damage > tolerance {
                    cost += 100.0 * damage * damage;
                }
            }
        }
        if here.attributes & ATTR_CROUCH != 0 {
            // these areas are very slow to move through, and hostages slow them further
            let penalty = if is_fastest { 20.0 } else { 5.0 };
            cost += if bot.trip.has_hostages {
                3.0 * penalty
            } else {
                penalty
            } * distance;
        }
        if here.attributes & ATTR_JUMP != 0 {
            cost += distance;
        }
        if !is_fastest {
            let danger = self.danger.get(area, bot.team, bot.now);
            cost = stored(cost) + stored(distance * danger_factor) * f64::from(danger);
        }
        cost = stored(cost);
        // add in cost of teammates in the way, which a bot that attacks ignores
        let size = (here.extent.size_x() + here.extent.size_y()) / 2.0;
        if size >= 1.0 {
            let size = stored(size);
            let friends = &self.friends[..self.friend_count];
            let inside = friends.iter().filter(|&&pos| self.mesh.contains(area, pos));
            let count = inside.count();
            if count > 0 {
                cost += 50000.0 * count as f64 / size;
            }
        }
        cost
    }
}

fn stored(x: f64) -> f64 {
    f64::from(x as f32)
}

fn fall_damage(height: f64) -> f64 {
    // empirically discovered height values
    (f64::from(0.2178_f32) * height - 26.0).max(0.0)
}

impl MapKnowledge {
    /// A search for the bot `ent` that takes its danger and its friends into account.
    pub(super) fn path_cost<'a>(
        mesh: &'a NavMesh,
        danger: &'a mut DangerMap,
        world: (&Actors<'_>, &dyn EngineApi),
        (ent, senses): (u16, &Senses),
        trip: Trip,
    ) -> PathCost<'a> {
        let (actors, eng) = world;
        let mut friends = [[0.0; 3]; MAX_FRIENDS];
        let mut friend_count = 0;
        let is_zombie = senses.bot_zombie > 0.0;
        let counts = !is_zombie && !trip.is_attacking;
        for (&friend, player) in actors.players.iter().filter(|_| counts) {
            if friend == ent || team_number(player) != senses.team || !util::is_alive(eng, friend) {
                continue;
            }
            if let (Some(v), true) = (eng.ent(friend), friend_count < MAX_FRIENDS) {
                friends[friend_count] = v.origin;
                friend_count += 1;
            }
        }
        PathCost {
            mesh,
            danger,
            bot: Traveller {
                trip,
                aggression: senses.aggression,
                health: senses.health,
                team: usize::from(senses.team == 2),
                is_zombie,
                now: senses.time,
            },
            friends,
            friend_count,
        }
    }
}

/// The length of a new path, how it went as `BotPath`, and where the bot goes first.
pub(super) struct NewPath {
    pub(super) found: i32,
    pub(super) length: i32,
    pub(super) goal: Vec3,
}

/// The part of CCSBot::ComputePath, after its timer: the path of the bot `ent` to a point, or to
/// anywhere in an area. Copies it to the column of the bot.
pub(super) fn compute(
    world: &mut World<'_>,
    (ent, senses): (u16, &Senses),
    start: Option<AreaId>,
    (goal_area, goal): (Option<AreaId>, Option<Vec3>),
    trip: Trip,
    paths: &mut Paths,
) -> NewPath {
    let none = NewPath {
        found: 0,
        length: 0,
        goal: [0.0; 3],
    };
    let bots = &mut world.state.bots;
    let map = &mut bots.map;
    let player = world.actors.players.get_mut(&ent);
    let (Some(start), Some(bot)) = (start, player.and_then(|p| p.bot.as_mut())) else {
        return none;
    };
    let mut path = std::mem::take(&mut bot.path);
    let cost_world = (&world.actors, &*world.eng);
    let mut cost =
        MapKnowledge::path_cost(&map.nav, &mut map.danger, cost_world, (ent, senses), trip);
    let mut level = Level::of(world.eng, &bots.phrases);
    let found = path.compute_for_bot(
        &mut map.search,
        &map.nav,
        (start, [senses.x, senses.y, senses.z]),
        goal_area,
        goal,
        &mut |area, from| cost.cost(area, from),
        &mut level,
    );
    let segments = path.segments();
    let first = usize::from(ent) * MAX_PATH_LENGTH;
    for (i, step) in segments.iter().enumerate() {
        let i = first + i;
        [paths.x[i], paths.y[i], paths.z[i]] = step.pos;
        paths.area[i] = step.area.number() as i32;
        paths.attributes[i] = map.nav[step.area].attributes.into();
        paths.ladder[i] = step.ladder.map_or(0, |ladder| ladder.number() as i32);
        paths.how[i] = step.how.map_or(NO_TRAVERSE, |how| how.number().into());
    }
    let next = segments.get(1).map_or([0.0; 3], |step| step.pos);
    let (found, goal) = match found {
        BotPath::None => (0, next),
        BotPath::Straight(end) => (1, end),
        BotPath::Found => (2, next),
        BotPath::Broken => (3, next),
    };
    let new = NewPath {
        found,
        length: segments.len() as i32,
        goal,
    };
    let player = world.actors.players.get_mut(&ent);
    if let Some(bot) = player.and_then(|p| p.bot.as_mut()) {
        bot.path = path;
    }
    new
}

/// NUM_TRAVERSE_TYPES: no way in.
const NO_TRAVERSE: i32 = 7;

/// The index of the zone with the shortest path to it.
pub(super) fn closest_zone(
    world: &mut World<'_>,
    bot: (u16, &Senses),
    start: AreaId,
    trip: Trip,
) -> Option<u8> {
    let map = &mut world.state.bots.map;
    let cost_world = (&world.actors, &*world.eng);
    let mut cost = MapKnowledge::path_cost(&map.nav, &mut map.danger, cost_world, bot, trip);
    let (mut closest, mut closest_distance) = (None, 99999999.9_f32);
    for zone in &map.zones {
        // zone has no areas
        let Some(&area) = zone.areas.first() else {
            continue;
        };
        let cost = &mut |area, from| cost.cost(area, from);
        let distance = map.search.travel_distance(&map.nav, start, area, cost);
        if distance >= 0.0 && distance < f64::from(closest_distance) {
            (closest, closest_distance) = (Some(zone.index), distance as f32);
        }
    }
    closest
}

/// Where the feet are: CBot::GetFeetZ.
fn feet(senses: &Senses, body: &Body) -> Vec3 {
    let height = if body.crouching {
        STEP_HEIGHT
    } else {
        HALF_HUMAN_HEIGHT
    };
    [senses.x, senses.y, senses.z - height]
}

/// The bot as something that walks a path.
fn walker(senses: &Senses, body: &Body) -> Walker {
    let feet = feet(senses, body);
    Walker {
        feet,
        eyes: [feet[0], feet[1], feet[2] + HALF_HUMAN_HEIGHT],
        centroid: [senses.x, senses.y, senses.z],
        is_crouching: body.crouching,
    }
}

/// A point up to `range` ahead on the path, if the bot sees it. Changes `index` to the node
/// that the bot goes to, and returns the one behind it.
pub(super) fn find_path_point(
    world: &mut World<'_>,
    (ent, senses): (u16, &Senses),
    body: &Body,
    index: &mut usize,
    range: f32,
    goal: &mut Vec3,
) -> i32 {
    let bots = &mut world.state.bots;
    let player = world.actors.players.get(&ent);
    let Some(bot) = player.and_then(|p| p.bot.as_ref()) else {
        return -1;
    };
    let walker = walker(senses, body);
    let mut level = Level::of(world.eng, &bots.phrases);
    let path = bot.path.segments();
    let behind =
        gs_nav::find_path_point(path, index, &walker, &bots.map.nav, &mut level, range, goal);
    behind.map_or(-1, |index| index as i32)
}

/// Moves the goal to the side when something is in the way on the other side.
/// `bot_traceview 10` draws the feelers. The 1 that draws them for the player of a listen
/// server who watches the bot draws nothing here.
pub(super) fn avoid_obstacles(
    world: &mut World<'_>,
    senses: &Senses,
    body: &Body,
    area: Option<AreaId>,
    angle: f32,
    goal: &mut Vec3,
) {
    let bots = &mut world.state.bots;
    let area = area.and_then(|area| bots.map.nav.get(area));
    // if we are in a "precise" area, do not do feeler adjustments
    if area.is_some_and(|area| area.attributes & ATTR_PRECISE != 0) {
        return;
    }
    let sprite = world.state.hostage_beam_sprite;
    let mut level = Level::of(world.eng, &bots.phrases).drawn(sprite);
    let eyes = [senses.eye_x, senses.eye_y, senses.eye_z];
    let Some((_, normal)) = simple_ground_height(&mut level, eyes) else {
        return;
    };
    let (offset, length, avoid_range) = match (body.crouching, body.running) {
        (true, _) => (15.0, 20.0, 150.0),
        (false, true) => (20.0, 50.0, 300.0),
        (false, false) => (20.0, 30.0, 300.0),
    };
    let feelers = Feelers {
        feet: feet(senses, body),
        side: [-gs_nav::bot_sin(angle), gs_nav::bot_cos(angle), 0.0],
        normal,
        offset,
        length,
        avoid_range,
        is_drawn: senses.bot_traceview == DRAWS_PATH,
    };
    gs_nav::avoid_obstacles(&feelers, &mut level, goal);
}

/// The height and the normal of the ground below a point, where the area the bot was in last
/// is ground too.
pub(super) fn ground_at(
    world: &mut World<'_>,
    area: Option<AreaId>,
    pos: Vec3,
) -> Option<(f32, Vec3)> {
    let bots = &world.state.bots;
    let mut level = Level::of(world.eng, &bots.phrases);
    let (height, normal) = simple_ground_height(&mut level, pos)?;
    let area = area.and_then(|area| bots.map.nav.get(area));
    let floor = area.filter(|area| area.is_overlapping_point(pos));
    let floor = floor.map_or(height, |area| area.z_at(pos[0], pos[1]) as f32);
    Some((height.max(floor), normal))
}

/// The search of CCSBot::IsFriendInTheWay
pub(super) fn is_friend_in_the_way(
    world: &mut World<'_>,
    (ent, senses): (u16, &Senses),
    goal: Vec3,
) -> bool {
    // BotRelationship: nobody is a friend then
    if world
        .eng
        .cvar_get_float(gs_hooks::surface::CvarRef::Name("mp_freeforall"))
        != 0.0
    {
        return false;
    }
    let origin = [senses.x, senses.y, senses.z];
    let way = sub(goal, origin);
    let distance = f64::from(length_f64(way) as f32);
    let dir = if distance > 0.0 {
        way.map(|d| (d / distance) as f32)
    } else {
        [0.0, 0.0, 1.0]
    };
    world.actors.players.iter().any(|(&friend, player)| {
        // asked of everybody, the bot and its enemies too
        if !crate::questions::asked_alive(world.actors.hooks, world.eng, friend)
            || team_number(player) != senses.team
            || friend == ent
        {
            return false;
        }
        let Some(friend) = world.eng.ent(friend) else {
            return false;
        };
        let to_friend = sub(friend.origin, origin);
        // check if friend is in our "personal space"
        if length_squared(to_friend) > 100.0 * 100.0 {
            return false;
        }
        // find distance of friend along our movement path
        let along: f64 = (0..3).map(|i| to_friend[i] * f64::from(dir[i])).sum();
        if along <= 0.0 {
            return false;
        }
        // constrain the point to the segment, and see if the friend overlaps it
        let apart = [0, 1, 2].map(|i| {
            let pos = if along >= distance {
                f64::from(goal[i])
            } else {
                f64::from(origin[i]) + along * f64::from(dir[i])
            };
            pos - f64::from(friend.origin[i])
        });
        length_squared(apart) < 30.0 * 30.0
    })
}

/// The places from where somebody can come to the area the bot is in, as they were seen from
/// where the bot stood. A bot that walks asks for new ones all the time and looks at almost
/// none, and each time takes up to a few hundred traces. So they are found when somebody reads
/// them, or when something they depend on is about to change: [`before_brush_change`].
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct ApproachPoints {
    points: Vec<Vec3>,
    wanted: Option<Wanted>,
}

/// The area and the place to find the points for, and the box that the traces stay in.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Wanted {
    area: AreaId,
    eye: Vec3,
    reach: Extent,
}

impl ApproachPoints {
    pub(super) fn clear(&mut self) {
        self.points.clear();
        self.wanted = None;
    }

    fn find(&mut self, eng: &mut dyn EngineApi, bots: &BotManager, ent: u16) {
        let Some(Wanted { area, eye, .. }) = self.wanted.take() else {
            return;
        };
        let mesh = &bots.map.nav;
        let mut level = Level::of(eng, &bots.phrases);
        for info in mesh.get(area).iter().flat_map(|area| &area.approach) {
            if self.points.len() == MAX_APPROACH_POINTS {
                break;
            }
            if let Some(point) = approach_spot(mesh, info) {
                let seen = bend_line_of_sight(&mut level, ent, eye, point);
                self.points.extend(seen);
            }
        }
    }
}

pub(super) fn find_approach_points(
    world: &mut World<'_>,
    ent: u16,
    eye: Vec3,
    area: Option<AreaId>,
) {
    let player = world.actors.players.get_mut(&ent);
    let Some(bot) = player.and_then(|p| p.bot.as_mut()) else {
        return;
    };
    bot.approach.clear();
    let bots = &world.state.bots;
    let mesh = &bots.map.nav;
    let Some(id) = area else { return };
    let Some(area) = mesh.get(id) else { return };
    // `bend_line_of_sight` looks no further than the points are away, from 91 units above
    // them (`ground_height`) down to the ground.
    let (mut range, mut top) = (0.0_f32, eye[2]);
    for point in area
        .approach
        .iter()
        .filter_map(|info| approach_spot(mesh, info))
    {
        range = range.max(length_2d_f64(rounded(sub(point, eye))) as f32);
        top = top.max(point[2]);
    }
    range += 1.0;
    let reach = Extent {
        lo: [eye[0] - range, eye[1] - range, f32::NEG_INFINITY],
        hi: [eye[0] + range, eye[1] + range, top + 92.0],
    };
    bot.approach.wanted = Some(Wanted {
        area: id,
        eye,
        reach,
    });
    if bots.map.has_moving_brush(&reach) {
        bot.approach.find(world.eng, bots, ent);
    }
}

pub(super) fn clear_approach_points(world: &mut World<'_>, ent: u16) {
    let player = world.actors.players.get_mut(&ent);
    if let Some(bot) = player.and_then(|p| p.bot.as_mut()) {
        bot.approach.clear();
    }
}

/// The points of the last `find_approach_points`.
pub(super) fn approach_points<'a>(world: &'a mut World<'_>, ent: u16) -> &'a [Vec3] {
    let player = world.actors.players.get_mut(&ent);
    let Some(bot) = player.and_then(|p| p.bot.as_mut()) else {
        return &[];
    };
    bot.approach.find(world.eng, &world.state.bots, ent);
    &bot.approach.points
}

/// Where to look from `from` to see somebody who comes by the approach point that is nearest to
/// `target`.
pub(super) fn bend_to_approach_point(
    world: &mut World<'_>,
    ent: u16,
    from: Vec3,
    target: Vec3,
) -> Option<Vec3> {
    let (mut nearest, mut range_sq) = (None, f64::from(1e11_f32));
    for &point in approach_points(world, ent) {
        let distance_sq = length_squared_between(point, target);
        if distance_sq < range_sq {
            (nearest, range_sq) = (Some(point), distance_sq);
        }
    }
    let mut level = Level::of(world.eng, &world.state.bots.phrases);
    bend_line_of_sight(&mut level, ent, from, nearest?)
}

/// To call before a brush entity stops to block the way: finds the approach points that are
/// still to be found near it.
pub(crate) fn before_brush_change(
    state: &GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    brush: u16,
) {
    let Some(v) = eng.ent(brush) else { return };
    let (lo, hi) = (v.absmin, v.absmax);
    for (&ent, player) in actors.players.iter_mut() {
        let Some(bot) = player.bot.as_mut() else {
            continue;
        };
        let wanted = &bot.approach.wanted;
        if wanted.is_some_and(|it| it.reach.touches(lo, hi)) {
            bot.approach.find(eng, &state.bots, ent);
        }
    }
}

/// Where somebody comes out of the area `info.here`.
fn approach_spot(mesh: &NavMesh, info: &ApproachInfo) -> Option<Vec3> {
    let (here, prev) = (&mesh[info.here?], &mesh[info.prev?]);
    Some(match traverse_dir(info.prev_to_here) {
        Some(dir) => {
            let ([x, y], _) = prev.portal_center(here, dir);
            [x, y, here.z_at(x, y) as f32]
        }
        None => here.center,
    })
}

/// Where to look to see somebody who comes from `point`: the point, or the last place on the
/// way around one corner that the bot does see.
fn bend_line_of_sight(world: &mut dyn NavWorld, ent: u16, eye: Vec3, point: Vec3) -> Option<Vec3> {
    const STEP: f32 = 50.0;
    let chest = |pos: Vec3| [pos[0], pos[1], pos[2] + HALF_HUMAN_HEIGHT];
    let trace = world.trace_line(eye, chest(point), IGNORE_MONSTERS, Some(ent));
    if trace.fraction == 1.0 && !trace.start_solid {
        return Some(point);
    }
    let to_point = rounded(sub(point, eye));
    let start_angle = crate::hostage::vec_to_yaw(to_point);
    let length = f64::from(length_2d_f64(to_point) as f32);
    // rotate the line until it is free, to both sides
    for step in 1..=13_u8 {
        let angle = 10.0 * f32::from(step);
        for actual_angle in [start_angle - angle, start_angle + angle] {
            let (dx, dy) = (gs_nav::bot_cos(actual_angle), gs_nav::bot_sin(actual_angle));
            let turned = [
                (f64::from(eye[0]) + length * f64::from(dx)) as f32,
                (f64::from(eye[1]) + length * f64::from(dy)) as f32,
                point[2],
            ];
            let trace = world.trace_line(eye, chest(turned), IGNORE_MONSTERS, Some(ent));
            // if started in solid, rotate the line more
            if trace.start_solid {
                continue;
            }
            let (ray, ray_length) = direction(sub(turned, eye));
            let visible = ray_length * f64::from(trace.fraction);
            if visible < f64::from(STEP) {
                continue;
            }
            // step along the ray, checking if the point is visible from there
            let mut bend = STEP;
            while bend <= visible as f32 {
                let at =
                    |i: usize| (f64::from(eye[i]) + f64::from(bend) * f64::from(ray[i])) as f32;
                let mut pos = [at(0), at(1), at(2)];
                let trace = world.trace_line(pos, chest(point), IGNORE_MONSTERS, Some(ent));
                if trace.fraction == 1.0 && !trace.start_solid {
                    // bend the line of sight down to the ground
                    pos[2] = ground_height(world, pos).map_or(point[2], |(height, _)| height);
                    return Some(pos);
                }
                bend += STEP;
            }
        }
    }
    None
}

/// The form with a place. Only a monster's Look calls the other one.
fn visible_from(
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    ent: u16,
    eyes: Vec3,
    place: Vec3,
) -> bool {
    let flags = IGNORE_MONSTERS | IGNORE_GLASS;
    questions::fvec_visible(hooks, eng, ent, place, |eng| {
        let eyes = questions::eye_position(hooks, eng, ent, eyes);
        eng.trace_line(eyes, place, flags, Some(ent)).fraction == 1.0
    })
}

/// The spot on the path where the bot loses sight of it, held 50 units off the walls on X and Y.
/// `index` and `length` are m_pathIndex and m_pathLength. As in the original, a path that the bot
/// sees to its end reads the node after it, left from an older path.
pub(super) fn grenade_toss_target(
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    (ent, senses): (u16, &Senses),
    paths: &Paths,
    index: i32,
    length: i32,
) -> Option<Vec3> {
    let (Ok(index), Ok(length)) = (usize::try_from(index), usize::try_from(length)) else {
        return None;
    };
    // HasPath; the original path holds at most MAX_PATH_LENGTH nodes.
    if length == 0 || length >= MAX_PATH_LENGTH {
        return None;
    }
    let first = usize::from(ent) * MAX_PATH_LENGTH;
    let node = |i: usize| [paths.x[first + i], paths.y[first + i], paths.z[first + i]];
    let eyes = [senses.eye_x, senses.eye_y, senses.eye_z];
    // find farthest point we can see on the path
    let mut i = index;
    while i < length {
        let [x, y, z] = node(i);
        if !visible_from(hooks, eng, ent, eyes, [x, y, z + HALF_HUMAN_HEIGHT]) {
            break;
        }
        i += 1;
    }
    if i == index {
        return None;
    }
    // find exact spot where we lose sight
    let (from, to) = (node(i - 1), node(i));
    let (dir, length) = direction_by_float(sub(to, from));
    let mut spot = from;
    let mut t = 0.0_f32;
    while f64::from(t) < length {
        let at = |i: usize| f64::from(from[i]) + f64::from(t) * f64::from(dir[i]);
        let p = rounded([at(0), at(1), at(2) + f64::from(HALF_HUMAN_HEIGHT)]);
        if !visible_from(hooks, eng, ent, eyes, p) {
            break;
        }
        spot = p;
        t += 25.0;
    }
    // massage the location a bit
    spot[2] += 10.0;
    const BUFFER_RANGE: f64 = 50.0;
    // +X, -X, +Y and -Y, each from the spot as the one before left it.
    for axis in 0..2 {
        // The end of the second line is counted from the place before it is rounded.
        let mut place = f64::from(spot[axis]);
        for sign in [1.0, -1.0] {
            let mut check = spot;
            check[axis] = (place + sign * f64::from(999.9_f32)) as f32;
            let trace = eng.trace_line(spot, check, IGNORE_GLASS, Some(ent));
            let end = f64::from(trace.end_pos[axis]);
            if trace.fraction < 1.0 && sign * (end - f64::from(spot[axis])) < BUFFER_RANGE {
                place = end - sign * BUFFER_RANGE;
                spot[axis] = place as f32;
            }
        }
    }
    Some(spot)
}

pub(super) fn is_visible(
    eng: &mut dyn EngineApi,
    smokes: &Smokes,
    (ent, senses): (u16, &Senses),
    pos: Vec3,
    check_fov: bool,
) -> bool {
    if senses.is_blind {
        return false;
    }
    if check_fov && !is_in_view_cone(eng, (ent, senses), pos) {
        return false;
    }
    let eyes = [senses.eye_x, senses.eye_y, senses.eye_z];
    // check line of sight against smoke
    if smokes.block(senses.time, eyes, pos) {
        return false;
    }
    let flags = IGNORE_MONSTERS | IGNORE_GLASS;
    eng.trace_line(eyes, pos, flags, Some(ent)).fraction == 1.0
}

/// The parts of a player that a bot sees, as the bits of VisiblePartType.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Parts(pub(super) u8);

impl Parts {
    pub(super) const NONE: Parts = Parts(0);
    /// CHEST, HEAD, FEET, LEFT_SIDE and RIGHT_SIDE, in the order that IsVisible looks, each with
    /// the percentage of the player that it is (IsNoticable).
    const EACH: [(u8, f32); 5] = [(1, 40.0), (2, 10.0), (16, 10.0), (4, 20.0), (8, 20.0)];

    /// How much of the player that is, in percent.
    pub(super) fn cover(self) -> f32 {
        let seen = Parts::EACH.iter().filter(|(bit, _)| self.0 & bit != 0);
        seen.map(|(_, percent)| percent).sum()
    }
}

/// The parts of a player that the bot sees.
pub(super) fn visible_parts(
    eng: &mut dyn EngineApi,
    smokes: &Smokes,
    (ent, senses): (u16, &Senses),
    other: u16,
    check_fov: bool,
) -> Parts {
    let mut seen = Parts::NONE;
    let spots = part_spots(eng, senses, other);
    for (spot, (bit, _)) in spots.into_iter().flatten().zip(Parts::EACH) {
        if is_visible(eng, smokes, (ent, senses), spot, check_fov) {
            seen.0 |= bit;
        }
    }
    seen
}

/// Whether the bot sees any part of a player in front of it.
pub(super) fn is_player_visible(
    eng: &mut dyn EngineApi,
    smokes: &Smokes,
    (ent, senses): (u16, &Senses),
    other: u16,
) -> bool {
    let mut spots = part_spots(eng, senses, other).into_iter().flatten();
    spots.any(|spot| is_visible(eng, smokes, (ent, senses), spot, true))
}

/// Where the parts of a player are, for one that a bot can see at all.
fn part_spots(eng: &dyn EngineApi, senses: &Senses, other: u16) -> Option<[Vec3; 5]> {
    /// The edges of a player are this far from its middle.
    const EDGE: f64 = 13.0;
    let v = eng.ent(other)?;
    if v.flags & FL_NOTARGET != 0 || v.effects & EF_NODRAW != 0 {
        return None;
    }
    let [x, y, z] = v.origin;
    let feet = if v.flags & FL_DUCKING != 0 {
        14.0
    } else {
        34.0
    };
    let [dx, dy, _] = sub(v.origin, [senses.x, senses.y, senses.z]);
    let range = (dx * dx + dy * dy).sqrt();
    // Vector2D::NormalizeInPlace: straight above or below, the way there is along x
    let (dx, dy) = if range > 0.0 {
        (1.0 / range * dx, 1.0 / range * dy)
    } else {
        (1.0, 0.0)
    };
    // Only the second edge is counted from the rounded steps.
    let edge = [-dy * EDGE, dx * EDGE];
    let beside = |pos: f32, step: f64| (f64::from(pos) + step) as f32;
    let back = edge.map(|step| -f64::from(step as f32));
    Some([
        [x, y, z],
        [x, y, z + 25.0],
        [x, y, z - feet],
        [beside(x, edge[0]), beside(y, edge[1]), z],
        [beside(x, back[0]), beside(y, back[1]), z],
    ])
}

/// with the VIEW_FIELD_WIDE that a bot has.
fn is_in_view_cone(eng: &dyn EngineApi, (ent, senses): (u16, &Senses), pos: Vec3) -> bool {
    let Some(angles) = eng.ent(ent).map(|v| v.angles) else {
        return false;
    };
    let [forward, ..] = crate::make_vectors(angles);
    let [dx, dy] = [pos[0] - senses.x, pos[1] - senses.y];
    let range = length_2d_f64([dx, dy, 0.0]);
    if range == 0.0 {
        return false;
    }
    let part = |d: f32| f64::from((f64::from(d) * (1.0 / range)) as f32);
    part(dx) * f64::from(forward[0]) + part(dy) * f64::from(forward[1]) > 0.5
}

/// The hiding spots that a bot looked at, and when: m_checkedHidingSpot.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct CheckedSpots(Vec<(gs_nav::SpotId, f32)>);

impl CheckedSpots {
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    fn time(&self, spot: gs_nav::SpotId) -> f32 {
        let checked = self.0.iter().find(|&&(id, _)| id == spot);
        checked.map_or(-999999.9, |&(_, time)| time)
    }

    /// With every place taken, the spot that was checked first gives up its own.
    fn check(&mut self, spot: gs_nav::SpotId, now: f32) {
        if let Some(checked) = self.0.iter_mut().find(|(id, _)| *id == spot) {
            checked.1 = now;
            return;
        }
        if self.0.len() < MAX_CHECKED_SPOTS {
            self.0.push((spot, now));
            return;
        }
        let (mut oldest, mut oldest_time) = (0, now + 1.0);
        for (i, &(_, time)) in self.0.iter().enumerate() {
            if time < oldest_time {
                (oldest, oldest_time) = (i, time);
            }
        }
        self.0[oldest] = (spot, now);
    }
}

/// The value of `bot_traceview` that draws the paths and the feelers of all bots.
const DRAWS_PATH: f32 = 10.0;

/// The path and the point of it closest to the bot. Then the end of UpdatePathMovement: the node
/// `index` that the bot goes to, and its goal with and without the feelers.
pub(super) fn draw_path(
    world: &mut World<'_>,
    (ent, senses): (u16, &Senses),
    body: &Body,
    index: usize,
    adjusted_goal: Vec3,
) {
    let player = world.actors.players.get(&ent);
    let Some(bot) = player.and_then(|p| p.bot.as_ref()) else {
        return;
    };
    let path = bot.path.segments();
    let sprite = world.state.hostage_beam_sprite;
    let level = &mut Level::of(world.eng, &world.state.bots.phrases).drawn(sprite);
    for step in path.windows(2) {
        level.beam(step[0].pos, step[1].pos, 2, [255, 75, 0]);
    }
    let raised = |[x, y, z]: Vec3, by: f32| [x, y, z + by];
    let closest = gs_nav::find_our_position(path, index, &walker(senses, body), level);
    if let Some((_, close)) = closest {
        let [x, y, z] = close;
        let green = [0, 255, 0];
        level.beam(raised(close, 25.0), close, 1, green);
        level.beam([x + 25.0, y, z], [x - 25.0, y, z], 1, green);
        level.beam([x, y + 25.0, z], [x, y - 25.0, z], 1, green);
    }
    if let Some(node) = path.get(index) {
        level.beam(node.pos, raised(node.pos, 50.0), 1, [255, 255, 0]);
    }
    let (over_goal, magenta) = (raised(adjusted_goal, 50.0), [255, 0, 255]);
    level.beam(adjusted_goal, over_goal, 1, magenta);
    level.beam([senses.x, senses.y, senses.z], over_goal, 1, magenta);
}

pub(super) fn draw_approach_points(world: &mut World<'_>, ent: u16) {
    let points = approach_points(world, ent).to_vec();
    let sprite = world.state.hostage_beam_sprite;
    for [x, y, z] in points {
        let ends = [[x, y, z], [x, y, z + 50.0]];
        util::draw_beam_points(world.eng, sprite, ends, 3, [0, 255, 255]);
    }
}

/// The way through the area, and a line from where the bot sees each spot first to that spot.
pub(super) fn draw_encounter(world: &mut World<'_>, body: &Body) {
    let mesh = &world.state.bots.map.nav;
    let Some((area, index)) = encounter(mesh, body) else {
        return;
    };
    let encounter = &mesh[area].encounters[index];
    let gs_nav::Ray { from, to } = encounter.path;
    let sprite = world.state.hostage_beam_sprite;
    let mut draw = |ends, color| util::draw_beam_points(world.eng, sprite, ends, 3, color);
    draw([from, to], [0, 0, 255]);
    let delta = rounded(sub(to, from));
    let length = length_f64(delta.map(f64::from));
    // Without a length, all spots come into view at `from`.
    let factor = if length > 0.0 { 1.0 / length } else { 0.0 };
    let dir = delta.map(|c| (factor * f64::from(c)) as f32);
    for order in &encounter.spots {
        // The original has no answer to a spot that the file does not have.
        let Some(spot) = order.spot else { continue };
        let along = f64::from(order.t) * f64::from(length as f32);
        let seen_from = [0, 1, 2].map(|i| (f64::from(from[i]) + along * f64::from(dir[i])) as f32);
        draw([seen_from, mesh[spot].pos], [0, 255, 255]);
    }
}

/// The spots along the way through the area `area` that the encounter `index` names.
fn encounter(mesh: &NavMesh, body: &Body) -> Option<(AreaId, usize)> {
    let area = AreaId::from_number(body.encounter_area as u32)?;
    let index = usize::try_from(body.encounter_index).ok()?;
    mesh.get(area)?.encounters.get(index)?;
    Some((area, index))
}

/// The loop of CCSBot::UpdatePeripheralVision. Notes each hiding spot on the way that the bot sees
/// now.
pub(super) fn check_encounter_spots(
    world: &mut World<'_>,
    (ent, senses): (u16, &Senses),
    body: &Body,
) {
    let mesh = &world.state.bots.map.nav;
    let smokes = &world.state.bots.smokes;
    let player = world.actors.players.get_mut(&ent);
    let Some(bot) = player.and_then(|p| p.bot.as_mut()) else {
        return;
    };
    let Some((area, index)) = encounter(mesh, body) else {
        return;
    };
    for order in &mesh[area].encounters[index].spots {
        let Some(spot) = order.spot else { continue };
        let [x, y, z] = mesh[spot].pos;
        let chest = [x, y, z + HALF_HUMAN_HEIGHT];
        if is_visible(world.eng, smokes, (ent, senses), chest, true) {
            // can see hiding spot, remember when we saw it last
            bot.checked.check(spot, senses.time);
        }
    }
}

/// The choice in CCSBot::UpdateLookAround. A spot near the bot that it has not looked at for a
/// while.
pub(super) fn pick_encounter_spot(
    world: &mut World<'_>,
    (ent, senses): (u16, &Senses),
    body: &Body,
) -> Option<Vec3> {
    const MAX_DANGER_SPOTS: usize = 8;
    let mesh = &world.state.bots.map.nav;
    let checked = &mut world.actors.players.get_mut(&ent)?.bot.as_mut()?.checked;
    let (area, index) = encounter(mesh, body)?;
    let encounter = &mesh[area].encounters[index];
    let from = encounter.path.from;
    let delta = rounded(sub(encounter.path.to, from));
    // how far the bot is along the path segment
    let along = if delta[0].abs() > delta[1].abs() {
        (f64::from(senses.x) - f64::from(from[0])) / f64::from(delta[0])
    } else {
        (f64::from(senses.y) - f64::from(from[1])) / f64::from(delta[1])
    };
    // look a little ahead
    let t = (along + 50.0 / length_f64(delta.map(f64::from))).clamp(0.0, 1.0);
    // collect the unchecked spots so far
    let mut spots = [None; MAX_DANGER_SPOTS];
    let mut seen = 0;
    for order in &encounter.spots {
        let Some(spot) = order.spot else { continue };
        // if we have seen this spot recently, we don't need to look at it
        if f64::from(senses.time) - f64::from(checked.time(spot)) <= 10.0 {
            continue;
        }
        if f64::from(order.t) > t {
            break;
        }
        // circular buffer
        spots[seen % MAX_DANGER_SPOTS] = Some(spot);
        seen += 1;
    }
    let last = seen.min(MAX_DANGER_SPOTS).checked_sub(1)?;
    // pick one of the spots at random
    let which = world.eng.random_long(0, last as i32);
    let spot = spots[which as usize]?;
    checked.check(spot, senses.time);
    let [x, y, z] = mesh[spot].pos;
    Some([x, y, z + HALF_HUMAN_HEIGHT])
}

/// Whether a line may cross a box: no side of the box has both ends beyond it.
pub(super) fn is_intersecting_box(start: Vec3, end: Vec3, lo: Vec3, hi: Vec3) -> bool {
    (0..3).all(|i| !(start[i] < lo[i] && end[i] < lo[i]) && !(start[i] > hi[i] && end[i] > hi[i]))
}

/// The length of `a - b`, not rounded.
pub(super) fn distance(a: Vec3, b: Vec3) -> f64 {
    length_f64(sub(a, b))
}

pub(super) fn sub(a: Vec3, b: Vec3) -> [f64; 3] {
    [0, 1, 2].map(|i| f64::from(a[i]) - f64::from(b[i]))
}

fn rounded(v: [f64; 3]) -> Vec3 {
    v.map(|c| c as f32)
}

pub(super) fn length_squared([x, y, z]: [f64; 3]) -> f64 {
    x * x + y * y + z * z
}

/// `direction`, where the reference puts the length away as a float and divides by that.
pub(super) fn direction_by_float(v: [f64; 3]) -> (Vec3, f64) {
    let length = f64::from(length_f64(v) as f32);
    if length == 0.0 {
        return ([0.0, 0.0, 1.0], 0.0);
    }
    (v.map(|c| (c / length) as f32), length)
}

/// The direction and the length of a difference that the original keeps in registers.
pub(super) fn direction(v: [f64; 3]) -> (Vec3, f64) {
    let length = length_f64(v);
    if length == 0.0 {
        return ([0.0, 0.0, 1.0], 0.0);
    }
    (v.map(|c| (c / length) as f32), length)
}
