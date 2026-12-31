//! What a bot sees of the other players, and how long it takes to notice it.
//!
//! Each full think looks at every player once. What that scan finds goes into a queue, and the
//! bot acts on an entry of it that is as old as its reaction time.

use std::collections::BTreeMap;

use gs_hooks::surface::{CvarRef, EngineApi};
use gs_nav::{Place, Vec3, IGNORE_GLASS, IGNORE_MONSTERS};

use super::gamestate::length_squared_between;
use super::host::World;
use super::path::{self, direction, direction_by_float, length_squared, sub, Parts};
use super::profile::FULL_THINK_INTERVAL;
use super::senses::{team_number, Body, Senses};
use super::tasks::FL_NOTARGET;
use super::zones::Level;
use super::{body, util, BotManager};
use crate::consts::{EF_NODRAW, FL_DUCKING};
use crate::player::Player;
use crate::weapons::alias::{weapon_class, WeaponClass};

/// MAX_CLIENTS.
pub(super) const MAX_CLIENTS: usize = 32;
/// MAX_ENEMY_QUEUE.
const MAX_ENEMY_QUEUE: usize = 20;
/// How far away a player that is in no list is.
const VERY_FAR: f32 = 99_999_999_999.9;
/// smokeRadius.
const SMOKE_RADIUS: f32 = 115.0;

/// An entry of m_enemyQueue.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Snapshot {
    threat: Option<u16>,
    is_reloading: bool,
    is_shielded: bool,
}

/// What CCSBot keeps about the players it sees.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Vision {
    /// m_watchInfo of each slot: when the bot last saw that player, and whether as an enemy.
    watched: [(f32, bool); MAX_CLIENTS],
    /// m_enemyQueue, m_enemyQueueIndex, m_enemyQueueCount and m_enemyQueueAttendIndex.
    queue: [Snapshot; MAX_ENEMY_QUEUE],
    next: usize,
    count: usize,
    attended: usize,
    /// m_attentionInterval: when the bot last looked. None is never.
    last_look: Option<f32>,
}

impl Vision {
    /// The part of CCSBot::ResetValues. The attention interval goes on.
    pub(super) fn clear(&mut self) {
        *self = Vision {
            last_look: self.last_look,
            ..Vision::default()
        };
    }

    /// The player `ent` left the server, so nothing holds it any more.
    pub(super) fn forget(&mut self, ent: u16) {
        for seen in &mut self.queue {
            seen.threat = seen.threat.filter(|&threat| threat != ent);
        }
    }

    /// The threat that the last scan found.
    fn current_threat(&self) -> Option<u16> {
        self.queue[(self.next + MAX_ENEMY_QUEUE - 1) % MAX_ENEMY_QUEUE].threat
    }

    /// With IsRecognizedEnemyReloading and IsRecognizedEnemyProtectedByShield.
    fn recognized(&self) -> Snapshot {
        if self.attended >= self.count {
            return Snapshot::default();
        }
        self.queue[self.attended]
    }

    /// The queue of CCSBot::UpdateReactionQueue
    fn push(&mut self, seen: Snapshot, reaction_time: f32) {
        let now = self.next;
        self.queue[now] = seen;
        // queue is round-robin
        self.next = (now + 1) % MAX_ENEMY_QUEUE;
        self.count = (self.count + 1).min(MAX_ENEMY_QUEUE);
        // clamp reaction time to enemy queue size
        let interval = f64::from(FULL_THINK_INTERVAL);
        let longest = (MAX_ENEMY_QUEUE as f64 * interval - f64::from(0.01_f32)) as f32;
        let reaction_time = if reaction_time > longest {
            longest
        } else {
            reaction_time
        };
        // "rewind" time back to our reaction time
        let steps = (f64::from(reaction_time) / interval + 0.5) as i32;
        let mut attended = now as i32 - steps;
        if attended < 0 {
            attended += MAX_ENEMY_QUEUE as i32;
        }
        // byte(i): a negative number is far behind the last entry.
        self.attended = usize::from(attended as u8);
    }

    /// GetNearbyEnemyCount and GetNearbyFriendCount, before the players that are left limit
    /// them: whom the bot saw in the last three seconds.
    fn nearby(&self, now: f32) -> (i32, i32) {
        let (mut enemies, mut friends) = (0, 0);
        for (time, is_enemy) in self.watched {
            if time > 0.0 && f64::from(now) - f64::from(time) < 3.0 {
                *(if is_enemy { &mut enemies } else { &mut friends }) += 1;
            }
        }
        (enemies, friends)
    }
}

/// Looks at all players, and returns the enemy that the bot is conscious of now.
pub(super) fn look(
    world: &mut World<'_>,
    (ent, senses): (u16, &Senses),
    body: &mut Body,
) -> Option<u16> {
    // The scan has the players, so the bot's own part comes out for that time.
    let mut vision = std::mem::take(&mut world.actors.players.get_mut(&ent)?.bot.as_mut()?.vision);
    // zombies dont see any threats
    if senses.bot_zombie <= 0.0 || senses.bot_zombie.is_nan() {
        let threat = find_threat(world, (ent, senses), &mut vision, body);
        vision.last_look = Some(senses.time);
        let seen = threat.and_then(|threat| {
            let player = world.actors.players.get(&threat)?;
            let active = player.active.and_then(|it| world.state.weapons.get(it));
            Some(Snapshot {
                threat: Some(threat),
                is_reloading: active.is_some_and(|weapon| weapon.in_reload),
                is_shielded: is_shielded(player),
            })
        });
        let bot = world.actors.players.get(&ent)?.bot.as_ref()?;
        vision.push(seen.unwrap_or_default(), bot.profile.reaction_time);
    }
    let recognized = vision.recognized();
    body.is_threat_reloading = recognized.is_reloading;
    body.is_threat_shielded = recognized.is_shielded;
    world.actors.players.get_mut(&ent)?.bot.as_mut()?.vision = vision;
    recognized.threat
}

/// IsProtectedByShield.
fn is_shielded(player: &Player) -> bool {
    player.owns_shield && player.shield_drawn
}

/// The sniper among the enemies that matters most.
struct Sniper {
    ent: u16,
    range_sq: f32,
    faces_me: bool,
}

/// Without m_firstSawEnemyTimestamp and m_closestVisibleFriend, which nothing reads.
fn find_threat(
    world: &mut World<'_>,
    (ent, senses): (u16, &Senses),
    vision: &mut Vision,
    body: &mut Body,
) -> Option<u16> {
    let current = vision.current_threat();
    let me = [senses.x, senses.y, senses.z];
    let eyes = [senses.eye_x, senses.eye_y, senses.eye_z];
    (body.bomber, body.human_friend, body.sees_sniper) = (0, 0, false);
    let free_for_all = world.eng.cvar_get_float(CvarRef::Name("mp_freeforall")) != 0.0;
    let smokes = &world.state.bots.smokes;
    let players = &*world.actors.players;
    let (hooks, eng) = (world.actors.hooks, &mut *world.eng);

    let mut sniper: Option<Sniper> = None;
    let mut friend_range_sq = VERY_FAR;
    // all visible threats, sorted by increasing distance
    let mut threats = [(0_u16, 0.0_f32); MAX_CLIENTS];
    let mut count = 0;
    for (&other, player) in players {
        if !crate::questions::asked_player(hooks, eng, other)
            || other == ent
            || player.netname.is_empty()
            || crate::multiplay::is_dormant(eng, other)
            || !crate::questions::asked_alive(hooks, eng, other)
        {
            continue;
        }
        let Some((origin, flags, effects)) = eng.ent(other).map(|v| (v.origin, v.flags, v.effects))
        else {
            continue;
        };
        let watched = usize::from(other) - 1;
        if flags & FL_NOTARGET != 0 || effects & EF_NODRAW != 0 || watched >= MAX_CLIENTS {
            continue;
        }
        let range_sq = length_squared_between(me, origin) as f32;
        // is it an enemy?
        if !free_for_all && team_number(player) == senses.team {
            let trace = eng.trace_line(eyes, origin, IGNORE_MONSTERS | IGNORE_GLASS, Some(ent));
            if trace.fraction == 1.0 {
                vision.watched[watched] = (senses.time, false);
                // keep track of our closest human friend
                if !crate::questions::asked_bot(hooks, eng, other, player)
                    && range_sq < friend_range_sq
                {
                    (body.human_friend, friend_range_sq) = (other.into(), range_sq);
                }
            }
            continue;
        }
        let parts = path::visible_parts(eng, smokes, (ent, senses), other, true);
        // do we notice this enemy? (always notice current enemy)
        if parts == Parts::NONE
            || (current != Some(other) && !is_noticable(eng, senses, vision, other, parts))
        {
            continue;
        }
        vision.watched[watched] = (senses.time, true);
        // note if we see the bomber
        if player.has_c4 {
            body.bomber = other.into();
        }
        let weapon = player.active.and_then(|it| world.state.weapons.get(it));
        if weapon.is_some_and(|w| weapon_class(w.id as i32) == WeaponClass::SniperRifle) {
            body.sees_sniper = true;
            let faces_me = is_looking_at_me(hooks, eng, smokes, (ent, senses), other);
            // Keep the closest one of those that face us, else the closest one.
            let is_better = sniper
                .as_ref()
                .is_none_or(|it| match (it.faces_me, faces_me) {
                    (false, true) => true,
                    (true, false) => false,
                    _ => range_sq < it.range_sq,
                });
            if is_better {
                sniper = Some(Sniper {
                    ent: other,
                    range_sq,
                    faces_me,
                });
            }
        }
        // find insertion point
        let at = threats[..count].iter().position(|it| range_sq < it.1);
        let at = at.unwrap_or(count);
        threats.copy_within(at..count, at + 1);
        threats[at] = (other, range_sq);
        count += 1;
    }

    // track the maximum enemy and friend counts we've seen recently
    let (enemies, friends) = vision.nearby(senses.time);
    if (enemies, friends) != (body.nearby_enemies, body.nearby_friends) {
        let name = players.get(&ent).map_or("", |player| &player.netname);
        if senses.is_watched {
            let text = format!("Nearby friends = {friends}, enemies = {enemies}\n");
            body::print_if_watched(eng, name, &text);
        }
        (body.nearby_enemies, body.nearby_friends) = (enemies, friends);
    }

    let threats = &threats[..count];
    body.enemy_place = common_place(&world.state.bots, players, hooks, eng, threats) as i32;
    let (closest, _) = *threats.first()?;
    // Stay with the current threat while nobody is significantly closer.
    let current_seen = current.filter(|&it| threats.iter().any(|&(threat, _)| threat == it));
    if let Some(current) = current_seen {
        let origin_of = |other: u16| eng.ent(other).map_or(me, |v| v.origin);
        let limit = path::distance(me, origin_of(current)) * f64::from(0.7_f32);
        let is_closer = |&(threat, _): &(u16, f32)| {
            threat != current && path::distance(me, origin_of(threat)) < limit
        };
        if !threats.iter().any(is_closer) {
            return Some(current);
        }
    }
    // if we are a sniper and we see a sniper threat, attack it unless there are other close
    // enemies facing me
    if let Some(sniper) = sniper.filter(|_| senses.is_sniper) {
        // The original compares the square of the range with 500.
        let close = threats.iter().find(|&&(threat, range_sq)| {
            range_sq < 500.0 && is_looking_at_me(hooks, eng, smokes, (ent, senses), threat)
        });
        return Some(close.map_or(sniper.ent, |&(threat, _)| threat));
    }
    // otherwise, find the closest threat that without using shield
    let mut unshielded = threats
        .iter()
        .filter(|(threat, _)| players.get(threat).is_some_and(|p| !is_shielded(p)));
    Some(unshielded.next().map_or(closest, |&(threat, _)| threat))
}

/// The place where most of the enemies are that the bot sees, or 0. Of two such places it is the
/// one that had that many first.
fn common_place(
    bots: &BotManager,
    players: &BTreeMap<u16, Player>,
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    threats: &[(u16, f32)],
) -> Place {
    let nav = &bots.map.nav;
    let mut places = [(0, 0); MAX_CLIENTS];
    let mut count = 0;
    let mut common = (0, 0);
    for (threat, _) in threats {
        // find the area the player/bot is standing on
        let bot = players
            .get(threat)
            .filter(|player| crate::questions::asked_bot(hooks, eng, *threat, player))
            .and_then(|player| player.bot.as_ref());
        let area = match bot {
            Some(bot) => gs_nav::AreaId::from_number(bot.body.last_known_area as u32),
            None => eng.ent(*threat).map(|v| v.origin).and_then(|origin| {
                nav.nearest_area(origin, false, &mut Level::of(eng, &bots.phrases))
            }),
        };
        let place = area.and_then(|id| nav.get(id)).map_or(0, |area| area.place);
        if place == 0 {
            continue;
        }
        let at = places[..count].iter().position(|it| it.0 == place);
        let at = at.unwrap_or(count);
        count = count.max(at + 1);
        places[at] = (place, places[at].1 + 1);
        // keep track of the most common place
        if places[at].1 > common.1 {
            common = places[at];
        }
    }
    common.0
}

/// Whether the bot notices a player of whom it sees `parts`. Nobody overlooks a runner.
fn is_noticable(
    eng: &mut dyn EngineApi,
    senses: &Senses,
    vision: &Vision,
    other: u16,
    parts: Parts,
) -> bool {
    let Some(v) = eng.ent(other) else {
        return false;
    };
    // IntervalTimer::GetElapsedTime
    let passed = vision.last_look.map_or(f64::from(99_999.9_f32), |at| {
        f64::from(senses.time) - f64::from(at)
    });
    let range = path::distance(v.origin, [senses.x, senses.y, senses.z]);
    // farther away players are harder to notice, depending on what they are doing
    let far = if range < 300.0 {
        0.0
    } else if range > 1000.0 {
        1.0
    } else {
        (range - 300.0) / 700.0
    };
    let is_crouching = v.flags & FL_DUCKING != 0;
    let speed_sq = length_squared_between(v.velocity, [0.0; 3]);
    let (close_chance, far_chance) = if speed_sq > 200.0 * 200.0 {
        return true;
    } else if speed_sq > 30.0 * 30.0 {
        // walking players are less noticable far away
        if is_crouching {
            (90.0, 60.0)
        } else {
            (100.0, 75.0)
        }
    } else if is_crouching {
        // crouching and motionless - very tough to notice
        (80.0, 5.0)
    } else {
        (100.0, 10.0)
    };
    let posture = close_chance + (far_chance - close_chance) * far;
    let chance = posture * f64::from(parts.cover()) / 100.0;
    let chance = chance * (0.5 + 0.5 * f64::from(senses.skill));
    let chance = (chance * (passed / 0.25)) as f32;
    // there must always be a chance of detecting the enemy
    let chance = if chance < 0.1 { 0.1 } else { chance };
    eng.random_float(0.0, 100.0) < f64::from(chance)
}

pub(super) fn is_facing_me(eng: &dyn EngineApi, senses: &Senses, other: u16) -> bool {
    eng.ent(other).is_some_and(|v| {
        let [forward, ..] = crate::make_vectors([0, 1, 2].map(|i| v.v_angle[i] + v.punchangle[i]));
        let part = |i: usize, me: f32| f64::from(forward[i]) * f64::from(v.origin[i] - me);
        part(0, senses.x) + part(1, senses.y) < 0.0
    })
}

pub(super) fn is_looking_at_me(
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    smokes: &Smokes,
    (ent, senses): (u16, &Senses),
    other: u16,
) -> bool {
    let Some(v) = eng.ent(other) else {
        return false;
    };
    let (to_other, _) = direction(sub(v.origin, [senses.x, senses.y, senses.z]));
    let [forward, ..] = crate::make_vectors([0, 1, 2].map(|i| v.v_angle[i] + v.punchangle[i]));
    let eyes = [0, 1, 2].map(|i| v.origin[i] + v.view_ofs[i]);
    let part = |i: usize| f64::from(forward[i]) * f64::from(to_other[i]);
    // other player must be pointing nearly right at us to be "looking at" us
    // The `<` form: a view that is no number looks at nobody.
    part(0) + part(1) < f64::from(-0.9_f32) && {
        let eyes = crate::questions::eye_position(hooks, eng, other, eyes);
        path::is_visible(eng, smokes, (ent, senses), eyes, false)
    }
}

/// A smoke grenade that went off: ActiveGrenade.
#[derive(Clone, Debug, PartialEq)]
struct Smoke {
    /// The grenade, for as long as there is one.
    grenade: Option<u16>,
    at: Vec3,
    /// m_dieTimestamp: when the cloud is gone, once the grenade is.
    ends: f32,
}

/// m_activeGrenadeList. Only smoke ever gets into it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Smokes(Vec<Smoke>);

impl Smokes {
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    pub(crate) fn add(&mut self, grenade: u16, at: Vec3) {
        self.0.push(Smoke {
            grenade: Some(grenade),
            at,
            ends: 0.0,
        });
    }

    /// The cloud lingers for four seconds after its grenade.
    pub(crate) fn remove(&mut self, now: f32, grenade: u16) {
        for smoke in &mut self.0 {
            if smoke.grenade == Some(grenade) {
                smoke.grenade = None;
                smoke.ends = crate::plus(now, 4.0);
            }
        }
    }

    /// The `bot_debug 5` part: a post over each cloud that lasts, and two half circles of its
    /// radius across it. The source drops the clouds that no longer last on the way; here every
    /// reader checks that itself, and `expire` drops them after the bots think.
    pub(crate) fn draw(&self, eng: &mut dyn EngineApi, sprite: u16) {
        let now = eng.time();
        for smoke in self.0.iter().filter(|smoke| smoke.lasts(now)) {
            let [x, y, z] = smoke.at;
            util::draw_beam_points(eng, sprite, [smoke.at, [x, y, z + 50.0]], 1, [255, 100, 0]);
            // smokeRadius * BotCOS(angle) + pos: the x87 product is not rounded before the sum.
            let around = |center: f32, f: fn(f32) -> f32, angle: f32| {
                (f64::from(SMOKE_RADIUS) * f64::from(f(angle)) + f64::from(center)) as f32
            };
            let (cos, sin) = (gs_nav::bot_cos, gs_nav::bot_sin);
            for across_y in [false, true] {
                let mut last = match across_y {
                    false => [SMOKE_RADIUS + x, y, z],
                    true => [x, SMOKE_RADIUS + y, z],
                };
                let mut angle = 0.0_f32;
                while angle <= 180.0 {
                    let edge = match across_y {
                        false => [around(x, cos, angle), y, around(z, sin, angle)],
                        true => [x, around(y, cos, angle), around(z, sin, angle)],
                    };
                    util::draw_beam_points(eng, sprite, [edge, last], 1, [255, 50, 0]);
                    last = edge;
                    angle += 22.5;
                }
            }
        }
    }

    pub(super) fn expire(&mut self, now: f32) {
        self.0.retain(|smoke| smoke.lasts(now));
    }

    /// Return true if line intersects smoke volume
    pub(crate) fn block(&self, now: f32, from: Vec3, to: Vec3) -> bool {
        if self.0.is_empty() {
            return false;
        }
        // distance along line of sight covered by smoke
        let mut covered = 0.0_f32;
        let (ray, length) = direction_by_float(sub(to, from));
        for smoke in self.0.iter().filter(|smoke| smoke.lasts(now)) {
            covered = (f64::from(covered) + smoke.cover(from, to, (ray, length))) as f32;
        }
        // even if we only see a small amount, its enough to block
        covered > 0.7 * SMOKE_RADIUS
    }

    pub(crate) fn contains(&self, now: f32, pos: Vec3) -> bool {
        self.0.iter().any(|smoke| {
            smoke.lasts(now)
                && length_squared_between(smoke.at, pos) < f64::from(SMOKE_RADIUS * SMOKE_RADIUS)
        })
    }
}

impl Smoke {
    fn lasts(&self, now: f32) -> bool {
        self.grenade.is_some() || now <= self.ends
    }

    /// How much of the line from `from` to `to` is in the cloud.
    fn cover(&self, from: Vec3, to: Vec3, (ray, length): (Vec3, f64)) -> f64 {
        let along_ray = |v: [f64; 3]| -> f64 { (0..3).map(|i| v[i] * f64::from(ray[i])).sum() };
        let radius_sq = f64::from(SMOKE_RADIUS * SMOKE_RADIUS);
        let to_smoke = sub(self.at, from);
        let along = along_ray(to_smoke);
        // find closest point to the cloud along line of sight
        let close = if along < 0.0 {
            from
        } else if along >= length {
            to
        } else {
            let along = f64::from(along as f32);
            [0, 1, 2].map(|i| (f64::from(from[i]) + f64::from(ray[i]) * along) as f32)
        };
        let close_sq = length_squared_between(close, self.at);
        if close_sq >= radius_sq {
            return 0.0;
        }
        // some portion of the ray intersects the cloud
        let half = (radius_sq - close_sq).sqrt();
        // one part of this difference is put away as a float before it is used again
        let [dx, dy, dz] = to_smoke;
        let is_from_inside = length_squared([dx, f64::from(dy as f32), dz]) < radius_sq;
        let is_to_inside = length_squared_between(self.at, to) < radius_sq;
        // Half of the way through the cloud, and the rest up to the end that is in it, on
        // whichever side of the closest point that is.
        let from_end = |end: Vec3, is_ahead: bool| {
            let rest = path::distance(close, end);
            if is_ahead {
                half + rest
            } else {
                half - rest
            }
        };
        match (is_from_inside, is_to_inside) {
            (true, true) => path::distance(to, from),
            (true, false) => from_end(from, along > 0.0),
            (false, true) => from_end(to, along_ray(sub(to, self.at)) > 0.0),
            (false, false) => 2.0 * half,
        }
    }
}
