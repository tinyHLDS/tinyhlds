//! The searches behind the tasks of a bot: where to hide, whom to follow, and whom it leads.

use gs_nav::{
    closest_player, far_away_cost, find_minimum_cost_area, find_nearby_hiding_spot,
    find_random_hiding_spot, is_spot_occupied, shortest_path_cost, AreaId, From, NavWorld, Vec3,
    HALF_HUMAN_HEIGHT, IGNORE_GLASS, IGNORE_MONSTERS, UNDEFINED_PLACE,
};

use super::gamestate::{self, length_squared_between};
use super::host::World;
use super::path::Trip;
use super::senses::{team_number, Senses};
use super::util;
use super::zones::{Level, MapKnowledge, People, MAX_PLAYERS};
use crate::consts::DEAD_DEAD;

/// FL_NOTARGET.
pub(super) const FL_NOTARGET: u32 = 1 << 7;
/// FollowTargetCollector::MAX_TARGET_AREAS.
const MAX_TARGET_AREAS: usize = 128;
/// CollectRetreatSpotsFunctor::MAX_SPOTS.
const MAX_RETREAT_SPOTS: usize = 256;

/// What a way costs, for [`travel_distance`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Way {
    /// PathCost of the bot.
    Own(Trip),
    /// ShortestPathCost.
    Shortest,
}

/// FindNearbyHidingSpot, with everybody in the game.
pub(super) fn nearby_hiding_spot(
    world: &mut World<'_>,
    (ent, senses): (u16, &Senses),
    (pos, start): (Vec3, AreaId),
    range: f32,
    nearest: bool,
) -> Option<Vec3> {
    let people = People::of(world);
    let bots = &mut world.state.bots;
    let (map, sniper) = (&mut bots.map, senses.is_sniper);
    let level = &mut Level::of(world.eng, &bots.phrases).with(&people);
    let search = &mut map.search;
    let spot = find_nearby_hiding_spot(
        search,
        &map.nav,
        Some(ent),
        pos,
        start,
        range,
        sniper,
        nearest,
        level,
    )?;
    Some(map.nav[spot].pos)
}

/// FindRandomHidingSpot in the place that `pos` is in.
pub(super) fn random_hiding_spot(
    world: &mut World<'_>,
    (ent, senses): (u16, &Senses),
    pos: Vec3,
) -> Option<Vec3> {
    let people = People::of(world);
    let bots = &world.state.bots;
    let level = &mut Level::of(world.eng, &bots.phrases).with(&people);
    let nav = &bots.map.nav;
    let place = nav.place_at(pos, level);
    if place == UNDEFINED_PLACE {
        return None;
    }
    let spot = find_random_hiding_spot(nav, Some(ent), place, senses.is_sniper, level)?;
    Some(nav[spot].pos)
}

/// Whether one of the team, each with its eyes, has a free line to the spot. The eyes are
/// asked for as the line is traced.
fn is_visible_to_team(
    level: &mut Level<'_>,
    hooks: &gs_hooks::CombatHooks,
    team: &[(u16, Vec3)],
    spot: Vec3,
) -> bool {
    let flags = IGNORE_MONSTERS | IGNORE_GLASS;
    let mut lines = team.iter();
    lines.any(|&(ent, eyes)| {
        let eyes = crate::questions::eye_position(hooks, &mut *level.eng, ent, eyes);
        level.trace_line(eyes, spot, flags, Some(ent)).fraction == 1.0
    })
}

/// With CollectRetreatSpotsFunctor: one at random of the hiding spots near the bot that no enemy
/// sees, and that no enemy is closest to.
pub(super) fn retreat_spot(
    world: &mut World<'_>,
    (ent, senses): (u16, &Senses),
    start: AreaId,
    range: f32,
) -> Option<Vec3> {
    let people = People::of(world);
    let hooks = world.actors.hooks;
    let players = &*world.actors.players;
    let team = |ent: u16| players.get(&ent).map_or(0, team_number);
    // OtherTeam
    let other_team = 3 - senses.team;
    let (mut enemies, mut enemy_count) = ([(0, [0.0; 3]); MAX_PLAYERS], 0);
    for &(other, origin) in people.players() {
        if let (true, Some(v)) = (team(other) == other_team, world.eng.ent(other)) {
            let eyes = [0, 1, 2].map(|i| origin[i] + v.view_ofs[i]);
            enemies[enemy_count] = (other, eyes);
            enemy_count += 1;
        }
    }
    let enemies = &enemies[..enemy_count];

    let bots = &mut world.state.bots;
    let MapKnowledge { nav, search, .. } = &mut bots.map;
    let mut level = Level::of(&mut *world.eng, &bots.phrases).with(&people);
    let origin = [senses.x, senses.y, senses.z];
    // A fixed array like the original one: no allocation per think.
    let (mut spots, mut count) = ([[0.0; 3]; MAX_RETREAT_SPOTS], 0);
    search.surrounding(nav, start, origin, range, &mut |area, _| {
        for &spot in &nav[area].hiding_spots {
            if count >= MAX_RETREAT_SPOTS {
                break;
            }
            let [x, y, z] = nav[spot].pos;
            let is_near = length_squared_between([x, y, z], origin) <= f64::from(range).powi(2);
            // The original asks for the closest player last. It is the cheap question.
            let owner = closest_player(people.players().iter().copied(), [x, y, z]);
            let is_enemys = owner.is_some_and(|(owner, _)| team(owner) != senses.team);
            if is_near
                && !is_enemys
                && !is_spot_occupied(Some(ent), [x, y, z], &mut level)
                && !is_visible_to_team(&mut level, hooks, enemies, [x, y, z + HALF_HUMAN_HEIGHT])
            {
                spots[count] = [x, y, z];
                count += 1;
            }
        }
        count < MAX_RETREAT_SPOTS
    });
    // select a hiding spot at random
    let last = count.checked_sub(1)?;
    Some(spots[world.eng.random_long(0, last as i32) as usize])
}

/// The closest living player to a point, and how far it is.
pub(super) fn closest_living_player(world: &World<'_>, pos: Vec3) -> Option<(u16, f32)> {
    closest_player(People::of(world).players().iter().copied(), pos)
}

/// NavAreaTravelDistance between two areas, or -1.
pub(super) fn travel_distance(
    world: &mut World<'_>,
    bot: (u16, &Senses),
    (start, goal): (AreaId, AreaId),
    way: Way,
) -> f64 {
    let MapKnowledge {
        nav,
        search,
        danger,
        ..
    } = &mut world.state.bots.map;
    match way {
        Way::Shortest => {
            let cost = &mut |area, from: Option<From>| shortest_path_cost(nav, area, from);
            search.travel_distance(nav, start, goal, cost)
        }
        Way::Own(trip) => {
            let cost_world = (&world.actors, &*world.eng);
            let mut cost = MapKnowledge::path_cost(nav, danger, cost_world, bot, trip);
            let cost = &mut |area, from| cost.cost(area, from);
            search.travel_distance(nav, start, goal, cost)
        }
    }
}

/// FindMinimumCostArea with FarAwayFromPositionFunctor.
pub(super) fn far_away_area(world: &mut World<'_>, pos: Vec3) -> Option<AreaId> {
    let bots = &world.state.bots;
    let nav = &bots.map.nav;
    let cost = &mut |area| far_away_cost(nav, pos, area);
    find_minimum_cost_area(nav, cost, &mut Level::of(world.eng, &bots.phrases))
}

/// The hostages that follow the bot `ent`.
fn escorted<'a>(world: &'a World<'_>, ent: u16) -> impl Iterator<Item = u16> + 'a {
    let hostages = &world.state.hostages;
    let all = hostages.keys().copied();
    all.filter(move |&it| gamestate::leader_of(hostages, it) == Some(ent))
}

/// The count of CCSBot::UpdateHostageEscortCount
pub(super) fn escort_count(world: &mut World<'_>, ent: u16) -> i32 {
    let hostages = &world.state.hostages;
    let mut count = 0;
    for &it in hostages.keys() {
        // every hostage is asked, then whether it follows
        let alive = gamestate::asked_alive(world.actors.hooks, world.eng, it);
        count += i32::from(alive && gamestate::leader_of(hostages, it) == Some(ent));
    }
    count
}

/// -1 without a hostage.
pub(super) fn farthest_escorted(world: &mut World<'_>, (ent, senses): (u16, &Senses)) -> f32 {
    let me = [senses.x, senses.y, senses.z];
    let mut far = -1.0_f32;
    let hostages: Vec<u16> = escorted(world, ent).collect();
    for it in hostages {
        let Some(v) = world.eng.ent(it) else { continue };
        // ForEachHostage, skips the dead
        if v.deadflag == DEAD_DEAD {
            continue;
        }
        // CBaseEntity::Center
        let center =
            [0, 1, 2].map(|i| ((f64::from(v.absmax[i]) + f64::from(v.absmin[i])) * 0.5) as f32);
        let center = crate::questions::center(world.actors.hooks, world.eng, it, center);
        let range = length_squared_between(center, me).sqrt();
        if range > f64::from(far) {
            far = range as f32;
        }
    }
    far
}

pub(super) fn follow_count(world: &mut World<'_>, leader: u16) -> i32 {
    let ents: Vec<u16> = util::in_game(world.eng, world.actors.players)
        .map(|(ent, _)| ent)
        .collect();
    let mut count = 0;
    for ent in ents {
        let Some(player) = world.actors.players.get(&ent) else {
            continue;
        };
        let (hooks, eng) = (world.actors.hooks, &mut *world.eng);
        if !crate::questions::asked_bot(hooks, eng, ent, player) {
            continue;
        }
        if !crate::questions::asked_alive(hooks, eng, ent) {
            continue;
        }
        let follows = crate::questions::asked_bot(hooks, eng, ent, player)
            && player.bot.as_ref().map(|b| b.body.leader) == Some(i32::from(leader));
        count += i32::from(follows);
    }
    count
}

/// The areas near a leader to walk to. One at random, or the closest one to the bot.
/// FollowTargetCollector, and its use, with the debug drawing of the areas found.
pub(super) fn follow_area(
    world: &mut World<'_>,
    senses: &Senses,
    leader: u16,
    range: f32,
    any: bool,
) -> Option<AreaId> {
    const WALK_SPEED: f64 = 100.0;
    let (origin, velocity) = world.eng.ent(leader).map(|v| (v.origin, v.velocity))?;
    let bots = &mut world.state.bots;
    let debug = bots.cvar(world.eng, |c| c.debug) > 0.0;
    let zdraw = bots.cvar(world.eng, |c| c.nav_zdraw);
    let level = &mut Level::of(world.eng, &bots.phrases);
    let MapKnowledge { nav, search, .. } = &mut bots.map;
    let start = nav.nearest_area(origin, false, level)?;

    let [vx, vy] = [velocity[0], velocity[1]].map(f64::from);
    let speed = f64::from((vx * vx + vy * vy).sqrt() as f32);
    let is_slow = speed < WALK_SPEED;
    let ahead = [vx, vy].map(|c| {
        if is_slow {
            0.0
        } else {
            (1.0 / (vx * vx + vy * vy).sqrt() * c) as f32
        }
    });
    let reach = if is_slow { 0.0 } else { 1.5 * speed.min(200.0) };
    let cutoff = [0, 1].map(|i| (f64::from(origin[i]) + reach * f64::from(ahead[i])) as f32);

    // A fixed array like the original one: no allocation per think.
    let (mut targets, mut count) = ([None; MAX_TARGET_AREAS], 0);
    search.surrounding(nav, start, origin, range, &mut |area, parent| {
        if count >= MAX_TARGET_AREAS {
            return false;
        }
        // only use two-way connections
        if parent.is_none_or(|parent| nav.is_connected(area, parent, None)) {
            // collect areas in the direction of the player's forward motion
            let center = nav[area].center;
            let [x, y] = [0, 1].map(|i| f64::from(center[i] - cutoff[i]));
            let length = (x * x + y * y).sqrt();
            let [x, y] = if length > 0.0 {
                [x, y].map(|c| f64::from((1.0 / length * c) as f32))
            } else {
                [0.0, 0.0]
            };
            let dot = x * f64::from(ahead[0]) + y * f64::from(ahead[1]);
            // The original literal 0.7071f, not 1/sqrt(2).
            #[allow(clippy::approx_constant)]
            let ahead_cos = f64::from(0.7071_f32);
            if is_slow || dot > ahead_cos {
                targets[count] = Some(area);
                count += 1;
            }
        }
        count < MAX_TARGET_AREAS
    });
    let targets = targets[..count].iter().flatten().copied();
    if debug {
        for area in targets.clone() {
            let sprite = world.state.hostage_beam_sprite;
            util::draw_area(world.eng, sprite, &nav[area], zdraw, 2, [255, 0, 0]);
        }
    }
    let last = count.checked_sub(1)?;
    if any {
        let pick = world.eng.random_long(0, last as i32);
        return targets.clone().nth(pick as usize);
    }
    // find closest area to where we are
    let me = [senses.x, senses.y, senses.z];
    let (mut close, mut close_range_sq) = (None, 9_999_999_999.9_f32);
    for area in targets {
        let range_sq = length_squared_between(me, nav[area].closest_point(me));
        if range_sq < f64::from(close_range_sq) {
            (close, close_range_sq) = (Some(area), range_sq as f32);
        }
    }
    close
}

/// The yaw of HideState::OnUpdate: where the bot sees furthest from where it hides.
pub(super) fn open_yaw(world: &mut World<'_>, (ent, senses): (u16, &Senses)) -> f32 {
    let along = |from: f32, part: f32| (f64::from(from) + 1000.0 * f64::from(part)) as f32;
    let eyes = [senses.eye_x, senses.eye_y, senses.eye_z];
    let (mut best, mut far) = (0.0, 0.0);
    for step in 0..8_u8 {
        let yaw = f32::from(step) * 45.0;
        let to = [
            along(eyes[0], gs_nav::bot_cos(yaw)),
            along(eyes[1], gs_nav::bot_sin(yaw)),
            eyes[2],
        ];
        let flags = IGNORE_MONSTERS | IGNORE_GLASS;
        let fraction = world.eng.trace_line(eyes, to, flags, Some(ent)).fraction;
        if fraction > far {
            (best, far) = (yaw, fraction);
        }
    }
    best
}
