//! What the bot code asks about the clients in the game.

use std::collections::BTreeMap;

use gs_hooks::surface::{EngineApi, MsgDest};
use gs_nav::{Extent, NavArea, ATTR_CROUCH, ATTR_JUMP, ATTR_NO_JUMP, ATTR_PRECISE};

use super::profile::BotProfile;
use crate::consts::SVC_TEMPENTITY;
use crate::multiplay::is_dormant;
use crate::player::{Joining, Player, Team, FL_PROXY};

/// TE_BEAMPOINTS.
const TE_BEAMPOINTS: u8 = 0;

pub(crate) fn echo(eng: &mut dyn EngineApi, text: &str) {
    eng.server_print(&crate::chat::cut(text, 1023));
}

/// `sprite` is s_iBeamSprite, which BotPrecache sets.
pub(crate) fn draw_beam_points(
    eng: &mut dyn EngineApi,
    sprite: u16,
    [start, end]: [[f32; 3]; 2],
    lifetime: u8,
    color: [u8; 3],
) {
    let mut body = vec![TE_BEAMPOINTS];
    for axis in [start, end].into_iter().flatten() {
        body.extend(crate::decal::coord(axis));
    }
    body.extend(sprite.to_le_bytes());
    body.extend([
        0, 0, // frame start and frame rate
        lifetime, 10, // width
        0,  // noise
        color[0], color[1], color[2], 255, 0,
    ]);
    eng.message(MsgDest::Pvs(start), SVC_TEMPENTITY, &body);
}

/// Each edge of `extent` is a beam in both directions.
pub(crate) fn draw_box(
    eng: &mut dyn EngineApi,
    sprite: u16,
    extent: &Extent,
    lifetime: u8,
    color: [u8; 3],
) {
    let (lo, hi) = (extent.lo, extent.hi);
    let ring = |z| {
        [
            [lo[0], lo[1], z],
            [hi[0], lo[1], z],
            [hi[0], hi[1], z],
            [lo[0], hi[1], z],
        ]
    };
    let (bottom, top) = (ring(lo[2]), ring(hi[2]));
    let around = |ring: [[f32; 3]; 4]| (0..4).map(move |i| (ring[i], ring[(i + 1) % 4]));
    let edges = around(bottom)
        .chain(around(top))
        .chain(bottom.into_iter().zip(top));
    for (from, to) in edges {
        draw_beam_points(eng, sprite, [from, to], lifetime, color);
        draw_beam_points(eng, sprite, [to, from], lifetime, color);
    }
}

/// The outline of `area`, `zdraw` (bot_nav_zdraw) above it and two units inside, and the
/// marks of its attributes.
pub(crate) fn draw_area(
    eng: &mut dyn EngineApi,
    sprite: u16,
    area: &NavArea,
    zdraw: f32,
    lifetime: u8,
    color: [u8; 3],
) {
    const BORDER: f32 = 2.0;
    let (lo, hi) = (area.extent.lo, area.extent.hi);
    let nw = [lo[0] + BORDER, lo[1] + BORDER, lo[2] + zdraw];
    let ne = [hi[0] - BORDER, lo[1] + BORDER, area.ne_z + zdraw];
    let sw = [lo[0] + BORDER, hi[1] - BORDER, area.sw_z + zdraw];
    let se = [hi[0] - BORDER, hi[1] - BORDER, hi[2] + zdraw];
    let mut line = |from, to| draw_beam_points(eng, sprite, [from, to], lifetime, color);
    line(nw, ne);
    line(ne, se);
    line(se, sw);
    line(sw, nw);
    if area.attributes & ATTR_CROUCH != 0 {
        line(nw, se);
    }
    if area.attributes & ATTR_JUMP != 0 {
        line(nw, se);
        line(ne, sw);
    }
    const SIZE: f32 = 8.0;
    let [x, y, z] = area.center;
    let z = z + zdraw;
    let (up, down) = ([x, y - SIZE, z], [x, y + SIZE, z]);
    let (left, right) = ([x - SIZE, y, z], [x + SIZE, y, z]);
    if area.attributes & ATTR_PRECISE != 0 {
        line(up, down);
        line(left, right);
    }
    if area.attributes & ATTR_NO_JUMP != 0 {
        line(up, right);
        line(right, down);
        line(down, left);
        line(left, up);
    }
}

/// The players every bot loop visits, in slot order: valid, with a name.
pub(crate) fn in_game<'a>(
    eng: &'a dyn EngineApi,
    players: &'a BTreeMap<u16, Player>,
) -> impl Iterator<Item = (u16, &'a Player)> {
    players
        .iter()
        .map(|(&ent, player)| (ent, player))
        .filter(|&(ent, player)| !is_dormant(eng, ent) && !player.netname.is_empty())
}

/// A bot takes the name of its profile, with no prefix.
pub(crate) fn is_name_taken(
    eng: &dyn EngineApi,
    players: &BTreeMap<u16, Player>,
    name: &str,
    ignore_humans: bool,
) -> bool {
    in_game(eng, players).any(|(_, player)| match &player.bot {
        Some(bot) => bot.profile.name == name,
        None => !ignore_humans && player.netname == name,
    })
}

/// The names that `is_name_taken` finds, for a search through all profiles.
pub(crate) fn taken_names(eng: &dyn EngineApi, players: &BTreeMap<u16, Player>) -> Vec<String> {
    let names = in_game(eng, players).map(|(_, player)| match &player.bot {
        Some(bot) => bot.profile.name.clone(),
        None => player.netname.clone(),
    });
    names.collect()
}

pub(crate) fn humans_in_game(
    eng: &dyn EngineApi,
    players: &BTreeMap<u16, Player>,
    ignore_spectators: bool,
    ignore_unassigned: bool,
) -> i32 {
    let counts = |&(ent, player): &(u16, &Player)| {
        let proxy = eng.ent(ent).is_some_and(|v| v.flags & FL_PROXY != 0);
        let joined = player.team.is_some() && player.joining == Joining::Joined;
        let unassigned = player.team.is_none() && !player.spectator;
        player.bot.is_none()
            && !(ignore_spectators && (proxy || !joined))
            && !(ignore_unassigned && unassigned)
    };
    in_game(eng, players).filter(counts).count() as i32
}

pub(crate) fn spectators_in_game(eng: &dyn EngineApi, players: &BTreeMap<u16, Player>) -> i32 {
    let counts = |&(ent, player): &(u16, &Player)| {
        player.bot.is_none()
            && player.spectator
            && eng.ent(ent).is_some_and(|v| v.flags & FL_PROXY == 0)
    };
    in_game(eng, players).filter(counts).count() as i32
}

pub(crate) fn bots_in_game(eng: &dyn EngineApi, players: &BTreeMap<u16, Player>) -> i32 {
    let bots = in_game(eng, players).filter(|(_, player)| player.bot.is_some());
    bots.count() as i32
}

/// The first dead bot of the team leaves, else the first living one. `None` is UNASSIGNED.
/// Returns whether there was one.
pub(crate) fn kick_bot_from_team(
    eng: &mut dyn EngineApi,
    players: &BTreeMap<u16, Player>,
    team: Option<Team>,
) -> bool {
    let on_team = |(_, player): &(u16, &Player)| {
        player.bot.is_some() && player.team == team && !player.spectator
    };
    let name = {
        let eng = &*eng;
        let dead = in_game(eng, players).filter(on_team);
        let mut dead = dead.filter(|&(ent, _)| !is_alive(eng, ent));
        let found = dead.next().or_else(|| in_game(eng, players).find(on_team));
        found.map(|(_, player)| player.netname.clone())
    };
    if let Some(name) = &name {
        kick(eng, name);
    }
    name.is_some()
}

/// CBaseEntity::IsAlive.
pub(crate) fn is_alive(eng: &dyn EngineApi, ent: u16) -> bool {
    eng.ent(ent)
        .is_some_and(|v| i32::from(v.deadflag) == 0 && v.health > 0.0)
}

/// `SERVER_COMMAND(UTIL_VarArgs("kick \"%s\"\n", ...))`.
pub(crate) fn kick(eng: &mut dyn EngineApi, name: &str) {
    eng.server_command(&format!("kick \"{name}\"\n"));
}

/// The name a bot connects with: the cvar `bot_prefix` and the name of the profile, in a
/// `char[64]`.
pub(crate) fn construct_net_name(prefix: &str, profile: &BotProfile) -> String {
    let name = if prefix.is_empty() {
        profile.name.clone()
    } else {
        format!("{prefix} {}", profile.name)
    };
    crate::chat::cut(&name, 63).to_string()
}
