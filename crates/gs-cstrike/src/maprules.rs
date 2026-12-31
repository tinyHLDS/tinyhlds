//! The game_* classes: CRuleEntity and its point and brush bases, and the eleven classes on them.

use crate::questions;
use gs_proto::text::Text as _;
use std::collections::BTreeMap;

use gs_hooks::surface::{AlertType, EngineApi, EntField, MsgDest};

use crate::actors::Actors;
use crate::combat::damage::HITGROUP_GENERIC;
use crate::combat::killed::{killed, Gib};
use crate::combat::multidamage;
use crate::consts::{
    DMG_GENERIC, EF_NODRAW, FL_DUCKING, FL_SPECTATOR, MOVETYPE_NONE, SOLID_NOT, SVC_TEMPENTITY,
};
use crate::entity::GameState;
use crate::entvars::{alloc_string, atof, atoi, is_entvars_key};
use crate::factory::Keys;
use crate::fire;
use crate::kind::{Kind, UseType};
use crate::player::{death, hud, join, time_damage, Ids, Joining, Player, Team};
use crate::restrict;
use crate::toggle;

/// TE_TEXTMESSAGE.
const TE_TEXTMESSAGE: u8 = 29;
/// MAX_EQUIP: the most items a game_player_equip gives.
const MAX_EQUIP: usize = 32;

/// The spawnflags. Each class reads bit 0 or 1 under its own name.
const SF_SCORE_NEGATIVE: i32 = 1 << 0;
const SF_SCORE_TEAM: i32 = 1 << 1;
const SF_ENVTEXT_ALLPLAYERS: i32 = 1 << 0;
const SF_TEAMMASTER_FIREONCE: i32 = 1 << 0;
const SF_TEAMMASTER_ANYTEAM: i32 = 1 << 1;
const SF_TEAMSET_FIREONCE: i32 = 1 << 0;
const SF_TEAMSET_CLEARTEAM: i32 = 1 << 1;
const SF_GAME_PZONE_ONLY_ALIVE: i32 = 1 << 0;
const SF_PKILL_FIREONCE: i32 = 1 << 0;
const SF_GAMECOUNT_FIREONCE: i32 = 1 << 0;
const SF_GAMECOUNT_RESET: i32 = 1 << 1;
const SF_GAMECOUNT_OVER_LIMIT: i32 = 1 << 2;
const SF_GAMECOUNTSET_FIREONCE: i32 = 1 << 0;
const SF_PLAYEREQUIP_USEONLY: i32 = 1 << 0;
const SF_PLAYEREQUIP_REMOVEWEAPONS: i32 = 1 << 1;
const SF_PTEAM_FIREONCE: i32 = 1 << 0;
const SF_PTEAM_KILL: i32 = 1 << 1;
const SF_PTEAM_GIB: i32 = 1 << 2;

/// The hulls UTIL_TraceModel takes for a standing and a ducked player: human_hull and head_hull.
const HUMAN_HULL: i32 = 1;
const HEAD_HULL: i32 = 3;

/// hudtextparms_t, the game_text keys. The colours are bytes, as the struct holds them: the int
/// array UTIL_StringToIntArray fills is cut to a byte on the copy.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct TextParms {
    pub(crate) channel: i32,
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) effect: i32,
    pub(crate) color1: [u8; 4],
    pub(crate) color2: [u8; 4],
    pub(crate) fade_in: f32,
    pub(crate) fade_out: f32,
    pub(crate) hold: f32,
    pub(crate) fx: f32,
}

/// The fields of one game_* class beyond CRuleEntity's master.
#[derive(Debug, PartialEq)]
pub(crate) enum RuleData {
    /// A class whose fields are all on its entvars.
    Plain,
    /// game_text: its parms. The text is pev->message.
    Text(Box<TextParms>),
    /// game_team_master: m_teamIndex and m_triggerType.
    TeamMaster { team_index: i32, trigger: UseType },
    /// game_zone_player: the in and out targets, and the in and out count targets.
    Zone {
        in_target: String,
        out_target: String,
        in_count: String,
        out_count: String,
    },
    /// game_player_equip: each item and its count, in key order.
    Equip(Vec<(String, i32)>),
}

/// One game_* entity: CRuleEntity's m_iszMaster and its class's fields.
#[derive(Debug, PartialEq)]
pub(crate) struct Rule {
    pub(crate) master: Option<String>,
    pub(crate) data: RuleData,
}

/// The last value of `name`: the engine applies each key in turn, so the last one stays.
fn last<'a>(keys: &'a Keys, name: &str) -> Option<&'a str> {
    keys.iter()
        .rev()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

/// The master, through ALLOC_STRING. The entvars keys (frags, health, message) are on the edict
/// already: DispatchKeyValue applied them, matched without case (EntvarsKeyvalue).
fn rule_keys(keys: &Keys) -> Option<String> {
    last(keys, "master").map(alloc_string)
}

fn rule_entity_spawn(eng: &mut dyn EngineApi, ent: u16) {
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_NOT;
        v.movetype = MOVETYPE_NONE;
        v.effects = EF_NODRAW;
    }
}

fn rule_point_spawn(eng: &mut dyn EngineApi, ent: u16) {
    rule_entity_spawn(eng, ent);
    if let Some(v) = eng.ent_mut(ent) {
        v.frame = 0.0;
        v.model = String::new();
    }
}

fn rule_brush_spawn(eng: &mut dyn EngineApi, ent: u16) {
    let model = eng.ent(ent).map(|v| v.model.clone()).unwrap_or_default();
    eng.set_model(ent, &model);
    rule_entity_spawn(eng, ent);
}

/// Keeps `ent` as `kind` with its row.
fn keep(state: &mut GameState, ent: u16, kind: Kind, master: Option<String>, data: RuleData) {
    state.set_kind(ent, kind);
    state.map_rules.insert(ent, Rule { master, data });
}

/// A point class with no fields of its own and CRulePointEntity::Spawn.
fn plain_point(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
    kind: Kind,
) -> bool {
    let master = rule_keys(keys);
    keep(state, ent, kind, master, RuleData::Plain);
    rule_point_spawn(eng, ent);
    true
}

/// `points` is pev->frags.
pub(crate) fn game_score_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let master = rule_keys(keys);
    // The keys run in map order, so the later of `frags` (an entvars key, any case) and
    // `points` stays.
    for (k, v) in keys {
        let points = if k == "points" {
            atoi(v) as f32
        } else if k.eq_ignore_ascii_case("frags") {
            atof(v)
        } else {
            continue;
        };
        if let Some(e) = eng.ent_mut(ent) {
            e.frags = points;
        }
    }
    keep(state, ent, Kind::GameScore, master, RuleData::Plain);
    rule_point_spawn(eng, ent);
    true
}

/// game_end: CRulePointEntity::Spawn.
pub(crate) fn game_end_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    plain_point(state, eng, ent, keys, Kind::GameEnd)
}

/// Spawn does not call CRulePointEntity::Spawn, so the edict keeps its solid, movetype and
/// effects. A text whose target is its own name loses the target, because its Use would never
/// end. Two empty names are the same name, so the warning comes for them too.
pub(crate) fn game_text_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let master = rule_keys(keys);
    let mut p = TextParms::default();
    for (k, v) in keys {
        match k.as_str() {
            "channel" => p.channel = atoi(v),
            "x" => p.x = atof(v),
            "y" => p.y = atof(v),
            "effect" => p.effect = atoi(v),
            "color" => p.color1 = string_to_int_array(v).map(|c| c as u8),
            "color2" => p.color2 = string_to_int_array(v).map(|c| c as u8),
            "fadein" => p.fade_in = atof(v),
            "fadeout" => p.fade_out = atof(v),
            "holdtime" => p.hold = atof(v),
            "fxtime" => p.fx = atof(v),
            _ => {}
        }
    }
    if let Some(v) = eng.ent_mut(ent).filter(|v| v.target == v.targetname) {
        v.target.clear();
        let text = format!(
            "{} \"{}\" the target applies to itself.\n",
            v.classname, v.targetname
        );
        eng.alert_message(AlertType::Warning, &text.raw());
    }
    keep(
        state,
        ent,
        Kind::GameText,
        master,
        RuleData::Text(Box::new(p)),
    );
    true
}

/// Four ints, read from the first 127 bytes of `s` (Q_strlcpy into char[128]), one per
/// space-separated field. The fields after the last one read are 0.
fn string_to_int_array(s: &str) -> [i32; 4] {
    let bytes = &*gs_proto::text::cut(s, 127).raw().into_owned();
    let mut out = [0; 4];
    let mut front = 0;
    for slot in &mut out {
        *slot = atoi(&bytes[front..]);
        let Some(space) = bytes[front..].iter().position(|&b| b == b' ') else {
            break;
        };
        front += space + 1;
    }
    out
}

/// game_team_master: CRulePointEntity::Spawn.
pub(crate) fn game_team_master_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let master = rule_keys(keys);
    // m_teamIndex and m_triggerType start at 0 (USE_OFF): the private data is zeroed.
    let mut team_index = 0;
    let mut trigger = UseType::Off;
    for (k, v) in keys {
        match k.as_str() {
            "teamindex" => team_index = atoi(v),
            "triggerstate" => {
                trigger = match atoi(v) {
                    0 => UseType::Off,
                    2 => UseType::Toggle,
                    _ => UseType::On,
                }
            }
            _ => {}
        }
    }
    keep(
        state,
        ent,
        Kind::GameTeamMaster,
        master,
        RuleData::TeamMaster {
            team_index,
            trigger,
        },
    );
    rule_point_spawn(eng, ent);
    true
}

/// game_team_set: CRulePointEntity::Spawn.
pub(crate) fn game_team_set_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    plain_point(state, eng, ent, keys, Kind::GameTeamSet)
}

/// game_zone_player: CRuleBrushEntity::Spawn.
pub(crate) fn game_zone_player_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let master = rule_keys(keys);
    let get = |name| alloc_string(last(keys, name).unwrap_or(""));
    let data = RuleData::Zone {
        in_target: get("intarget"),
        out_target: get("outtarget"),
        in_count: get("incount"),
        out_count: get("outcount"),
    };
    keep(state, ent, Kind::GameZonePlayer, master, data);
    rule_brush_spawn(eng, ent);
    true
}

/// game_player_hurt: CRulePointEntity::Spawn. Its damage is pev->dmg.
pub(crate) fn game_player_hurt_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    plain_point(state, eng, ent, keys, Kind::GamePlayerHurt)
}

/// The count is pev->frags, the limit pev->health, and the initial count, kept in pev->dmg,
/// is int(frags).
pub(crate) fn game_counter_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let master = rule_keys(keys);
    if let Some(v) = eng.ent_mut(ent) {
        v.dmg = (v.frags as i32) as f32;
    }
    keep(state, ent, Kind::GameCounter, master, RuleData::Plain);
    rule_point_spawn(eng, ent);
    true
}

/// game_counter_set: CRulePointEntity::Spawn. Its value is pev->frags.
pub(crate) fn game_counter_set_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    plain_point(state, eng, ent, keys, Kind::GameCounterSet)
}

/// game_player_equip: CRulePointEntity::Spawn. Every key that is neither an entvars field nor
/// `master` is an item, cut at a '#' (UTIL_StripToken), with a count of at least 1. Keys past the
/// 32nd item are dropped.
pub(crate) fn game_player_equip_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let master = rule_keys(keys);
    let mut items = Vec::new();
    for (k, v) in keys {
        if k == "master" || is_entvars_key(k) || items.len() >= MAX_EQUIP {
            continue;
        }
        let name: String = k
            .split('#')
            .next()
            .unwrap_or("")
            .chars()
            .take(128)
            .collect();
        items.push((alloc_string(&name), atoi(v).max(1)));
    }
    keep(
        state,
        ent,
        Kind::GamePlayerEquip,
        master,
        RuleData::Equip(items),
    );
    rule_point_spawn(eng, ent);
    true
}

/// game_player_team: CRulePointEntity::Spawn.
pub(crate) fn game_player_team_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    plain_point(state, eng, ent, keys, Kind::GamePlayerTeam)
}

/// A player matches when its m_iTeam is the master's team index.
fn team_match(
    players: &BTreeMap<u16, Player>,
    team_index: i32,
    spawnflags: i32,
    activator: Option<u16>,
    is_player: impl FnOnce(u16) -> bool,
) -> bool {
    if team_index < 0 && spawnflags & SF_TEAMMASTER_ANYTEAM != 0 {
        return true;
    }
    activator
        .filter(|&a| is_player(a))
        .and_then(|a| players.get(&a))
        .is_some_and(|p| i32::from(p.team_index()) == team_index)
}

/// m_teamIndex of the game_team_master `ent`.
fn team_index_of(state: &GameState, ent: u16) -> i32 {
    match state.map_rules.get(&ent).map(|r| &r.data) {
        Some(RuleData::TeamMaster { team_index, .. }) => *team_index,
        _ => 0,
    }
}

/// The game_team_master `ent` as another entity's master: its TeamMatch for the activator.
/// The masters are read with no hooks at hand, so no listener is asked whether it is a player.
pub(crate) fn team_master_triggered(
    state: &GameState,
    players: &BTreeMap<u16, Player>,
    eng: &dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) -> bool {
    let team_index = team_index_of(state, ent);
    let flags = spawnflags(eng, ent);
    team_match(players, team_index, flags, activator, |a| {
        is_player(eng, players, a)
    })
}

/// UTIL_IsMasterTriggered of the master for the activator.
fn can_fire_for_activator(
    state: &GameState,
    players: &BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) -> bool {
    let Some(master) = state.map_rules.get(&ent).and_then(|r| r.master.as_deref()) else {
        return true;
    };
    toggle::master_triggered(state, players, eng, master, activator)
}

fn spawnflags(eng: &dyn EngineApi, ent: u16) -> i32 {
    eng.ent(ent).map_or(0, |v| v.spawnflags)
}

/// CBasePlayer::IsPlayer: a player that is not a spectator.
fn asked_player(
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    players: &BTreeMap<u16, Player>,
    e: u16,
) -> bool {
    let own = is_player(eng, players, e);
    // A claimed player with no player behind it would index no row.
    crate::questions::is_player(hooks, eng, e, own) && players.contains_key(&e)
}

fn is_player(eng: &dyn EngineApi, players: &BTreeMap<u16, Player>, e: u16) -> bool {
    players.contains_key(&e) && eng.ent(e).is_some_and(|v| v.flags & FL_SPECTATOR == 0)
}

/// The Use of each game_* class, run inside the fire with the players.
pub(crate) fn rule_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
    use_type: UseType,
) {
    let Some(kind) = state.kind(ent) else {
        return;
    };
    match kind {
        Kind::GameTeamMaster => team_master_use(state, actors, eng, ent, activator, use_type),
        Kind::GameTeamSet => team_set_use(state, actors, eng, ent, activator),
        Kind::GameCounter => counter_use(state, actors, eng, ent, activator, use_type),
        Kind::GameCounterSet => counter_set_use(state, actors, eng, ent, activator),
        Kind::GamePlayerTeam => player_team_use(state, actors, eng, ent, activator),
        Kind::GameScore => score_use(state, actors, eng, ent, activator),
        Kind::GameEnd => end_use(state, actors, eng, ent, activator),
        Kind::GameText => text_use(state, actors, eng, ent, activator),
        Kind::GameZonePlayer => zone_use(state, actors, eng, ent, activator, use_type),
        Kind::GamePlayerHurt => hurt_use(state, actors, eng, ent, activator, use_type),
        Kind::GamePlayerEquip => equip_player(state, actors, eng, ent, activator),
        _ => {}
    }
}

fn score_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) {
    let Some(a) = activator else {
        return;
    };
    if !can_fire_for_activator(state, actors.players, eng, ent, activator) {
        return;
    }
    if !asked_player(actors.hooks, eng, actors.players, a) {
        return;
    }
    let flags = spawnflags(eng, ent);
    let points = eng.ent(ent).map_or(0, |v| c_int(v.frags));
    let negative = flags & SF_SCORE_NEGATIVE != 0;
    if flags & SF_SCORE_TEAM != 0 {
        add_points_to_team(
            eng,
            actors.ids,
            actors.players,
            a,
            points,
            negative,
            actors.hooks,
        );
    } else {
        add_points(
            eng,
            actors.ids,
            actors.players,
            a,
            points,
            negative,
            actors.hooks,
        );
    }
}

/// add_points: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn add_points(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &BTreeMap<u16, Player>,
    ent: u16,
    score: i32,
    allow_negative: bool,
    hooks: &gs_hooks::CombatHooks,
) {
    hooks.add_points.dispatch(
        &mut (),
        eng,
        ent,
        score,
        allow_negative,
        |_, eng, a_player, a_score, a_allow_negative| {
            add_points_port(eng, ids, players, a_player, a_score, a_allow_negative)
        },
    )
}

/// The frags change and the ScoreInfo goes to everybody.
fn add_points_port(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &BTreeMap<u16, Player>,
    ent: u16,
    mut score: i32,
    allow_negative: bool,
) {
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    if score < 0 && !allow_negative {
        if v.frags < 0.0 {
            return;
        }
        if score.wrapping_neg() as f32 > v.frags {
            score = c_int(-v.frags);
        }
    }
    v.frags += score as f32;
    let frags = c_int(v.frags);
    let (deaths, team) = players
        .get(&ent)
        .map_or((0, 0), |p| (p.deaths, u16::from(p.team_index())));
    hud::score_info(eng, ids, MsgDest::All, ent, frags, deaths, team);
}

/// add_points_to_team: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn add_points_to_team(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &BTreeMap<u16, Player>,
    ent: u16,
    score: i32,
    allow_negative: bool,
    hooks: &gs_hooks::CombatHooks,
) {
    hooks.add_points_to_team.dispatch(
        &mut (),
        eng,
        ent,
        score,
        allow_negative,
        |_, eng, a_player, a_score, a_allow_negative| {
            add_points_to_team_port(
                eng,
                ids,
                players,
                a_player,
                a_score,
                a_allow_negative,
                hooks,
            )
        },
    )
}

/// Every other player on the same m_iTeam (PlayerRelationship) gets the points, in index order. The
/// player itself gets none, and neither does a spectator (IsPlayer,).
fn add_points_to_team_port(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &BTreeMap<u16, Player>,
    ent: u16,
    score: i32,
    allow_negative: bool,
    hooks: &gs_hooks::CombatHooks,
) {
    let Some(team) = players.get(&ent).map(Player::team_index) else {
        return;
    };
    for i in 1..=eng.max_clients() {
        if i == ent || eng.ent(i).is_none() {
            continue;
        }
        if !is_player(eng, players, i) {
            continue;
        }
        if players.get(&i).is_some_and(|p| p.team_index() == team) {
            add_points(eng, ids, players, i, score, allow_negative, hooks);
        }
    }
}

/// EndMultiplayerGame is GoToIntermission.
fn end_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) {
    if !can_fire_for_activator(state, actors.players, eng, ent, activator) {
        return;
    }
    let now = eng.time();
    actors.rules.go_to_intermission(eng, actors.hooks, now);
}

/// To every player with SF_ENVTEXT_ALLPLAYERS, else to the activator if it is a client. Then
/// the targets fire.
fn text_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) {
    if !can_fire_for_activator(state, actors.players, eng, ent, activator) {
        return;
    }
    let Some(RuleData::Text(parms)) = state.map_rules.get(&ent).map(|r| &r.data) else {
        return;
    };
    let message = eng.ent(ent).map(|v| v.message.clone()).unwrap_or_default();
    if spawnflags(eng, ent) & SF_ENVTEXT_ALLPLAYERS != 0 {
        hud_message_all(actors.hooks, eng, actors.players, parms, &message);
        let text = format!("HUD-MSG to all: \"{message}\"\n");
        eng.alert_message(AlertType::AiConsole, &text.raw());
    } else if let Some(a) = activator.filter(|&a| a != 0) {
        let net = actors.players.get(&a).is_some_and(|p| {
            crate::questions::is_net_player(actors.hooks, eng, a, p.bot.is_none())
        });
        if let Some(p) = actors.players.get(&a).filter(|_| net) {
            hud_message(actors.hooks, eng, actors.players, a, parms, &message);
            let text = format!("HUD-MSG to \"{}\": \"{message}\"\n", p.netname);
            eng.alert_message(AlertType::AiConsole, &text.raw());
        }
    } else {
        let name = eng.ent(ent).map_or("", |v| &v.targetname);
        let text = format!("Game_text \"{name}\" got no activator for activator-only message.\n");
        eng.alert_message(AlertType::Console, &text.raw());
    }
    fire::use_targets(state, actors, eng, ent, activator, UseType::Toggle);
}

/// The C float to int conversion (cvttss2si): it truncates, and NaN or a value out of the
/// int range is INT_MIN, where Rust's `as` saturates.
pub(crate) fn c_int(x: impl Into<f64>) -> i32 {
    let x = x.into();
    if x.is_nan() || !(-2_147_483_648.0..2_147_483_648.0).contains(&x) {
        i32::MIN
    } else {
        x as i32
    }
}

fn fixed_signed16(value: f32, scale: f32) -> i16 {
    c_int(value * scale).clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
}

pub(crate) fn fixed_unsigned16(value: f32, scale: f32) -> u16 {
    c_int(value * scale).clamp(0, i32::from(u16::MAX)) as u16
}

/// The TE_TEXTMESSAGE temp entity, MSG_ONE to the player `ent`. Only a client
/// (IsNetClient, a player row with no bot) gets it. A message of 512 bytes or more is cut to 511.
pub(crate) fn hud_message(
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    players: &BTreeMap<u16, Player>,
    ent: u16,
    p: &TextParms,
    message: &str,
) {
    let Some(own) = players.get(&ent).map(|p| p.bot.is_none()) else {
        return;
    };
    if !crate::questions::is_net_player(hooks, eng, ent, own) {
        return;
    }
    let mut body = vec![TE_TEXTMESSAGE, (p.channel & 0xFF) as u8];
    body.extend(fixed_signed16(p.x, 8192.0).to_le_bytes());
    body.extend(fixed_signed16(p.y, 8192.0).to_le_bytes());
    body.push(p.effect as u8);
    body.extend(p.color1);
    body.extend(p.color2);
    body.extend(fixed_unsigned16(p.fade_in, 256.0).to_le_bytes());
    body.extend(fixed_unsigned16(p.fade_out, 256.0).to_le_bytes());
    body.extend(fixed_unsigned16(p.hold, 256.0).to_le_bytes());
    if p.effect == 2 {
        body.extend(fixed_unsigned16(p.fx, 256.0).to_le_bytes());
    }
    let bytes = message.raw();
    body.extend(&bytes[..bytes.len().min(511)]);
    body.push(0);
    eng.message(MsgDest::One(ent), SVC_TEMPENTITY, &body);
}

/// Every player slot that has a player, in index order.
pub(crate) fn hud_message_all(
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    players: &BTreeMap<u16, Player>,
    p: &TextParms,
    message: &str,
) {
    for i in 1..=eng.max_clients() {
        if eng.ent(i).is_some() {
            hud_message(hooks, eng, players, i, p, message);
        }
    }
}

/// USE_SET sets the team: -1 for a negative value or an activator that is no player, else the
/// activator's team. Otherwise a TeamMatch fires the targets with m_triggerType.
fn team_master_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
    use_type: UseType,
) {
    if activator.is_none() || !can_fire_for_activator(state, actors.players, eng, ent, activator) {
        return;
    }
    let Some(Rule {
        data: RuleData::TeamMaster {
            team_index,
            trigger,
        },
        ..
    }) = state.map_rules.get_mut(&ent)
    else {
        return;
    };
    if let UseType::Set(value) = use_type {
        let team = activator
            .filter(|&a| value >= 0.0 && asked_player(actors.hooks, eng, actors.players, a))
            .and_then(|a| actors.players.get(&a));
        *team_index = team.map_or(-1, |p| i32::from(p.team_index()));
        return;
    }
    let (team_index, trigger) = (*team_index, *trigger);
    let flags = spawnflags(eng, ent);
    let matches = team_match(actors.players, team_index, flags, activator, |a| {
        asked_player(actors.hooks, eng, actors.players, a)
    });
    if matches {
        fire::use_targets(state, actors, eng, ent, activator, trigger);
        if flags & SF_TEAMMASTER_FIREONCE != 0 {
            fire::util_remove(state, eng, ent);
        }
    }
}

fn team_set_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) {
    if !can_fire_for_activator(state, actors.players, eng, ent, activator) {
        return;
    }
    let flags = spawnflags(eng, ent);
    let value = if flags & SF_TEAMSET_CLEARTEAM != 0 {
        -1.0
    } else {
        0.0
    };
    fire::use_targets(state, actors, eng, ent, activator, UseType::Set(value));
    if flags & SF_TEAMSET_FIREONCE != 0 {
        fire::util_remove(state, eng, ent);
    }
}

/// Each player slot with a player that is in the world (and alive, with `only_alive`) is in or
/// out of the brush `zone`; `each` sees it with the answer as the walk reaches it, in index
/// order, so what `each` does is seen by the later players.
pub(crate) fn count_players_in_brush_volume(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    only_alive: bool,
    zone: u16,
    mut each: impl FnMut(&mut GameState, &mut Actors<'_>, &mut dyn EngineApi, bool, u16),
) -> (i32, i32) {
    let (mut inside, mut outside) = (0, 0);
    for i in 1..=eng.max_clients() {
        let Some(in_volume) =
            in_brush_volume(actors.hooks, eng, actors.players, only_alive, zone, i)
        else {
            continue;
        };
        if in_volume {
            inside += 1;
        } else {
            outside += 1;
        }
        each(state, actors, eng, in_volume, i);
    }
    (inside, outside)
}

/// Whether the player in slot `i` is in the brush `zone`, or None when the walk skips it.
fn in_brush_volume(
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    players: &BTreeMap<u16, Player>,
    only_alive: bool,
    zone: u16,
    i: u16,
) -> Option<bool> {
    let max_speed = crate::gib::sv_maxvelocity(eng);
    eng.ent(i).filter(|_| players.contains_key(&i))?;
    if !crate::gib::in_world(hooks, eng, i, max_speed) {
        return None;
    }
    if only_alive && !crate::questions::asked_alive(hooks, eng, i) {
        return None;
    }
    let v = eng.ent(i)?;
    let hull = if v.flags & FL_DUCKING != 0 {
        HEAD_HULL
    } else {
        HUMAN_HULL
    };
    let at = v.origin;
    Some(eng.trace_model(at, at, hull, zone).start_solid)
}

/// Each player in the brush fires the in target and each one out of it the out target, with the
/// player as activator and the Use's activator as caller (CGameZonePlayerVolumeListener), as the
/// count reaches it. Then the count targets get USE_SET with the counts.
fn zone_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
    use_type: UseType,
) {
    if !can_fire_for_activator(state, actors.players, eng, ent, activator) {
        return;
    }
    let Some(RuleData::Zone {
        in_target,
        out_target,
        in_count,
        out_count,
    }) = state.map_rules.get(&ent).map(|r| &r.data)
    else {
        return;
    };
    let (in_target, out_target) = (in_target.clone(), out_target.clone());
    let (in_count, out_count) = (in_count.clone(), out_count.clone());
    let only_alive = spawnflags(eng, ent) & SF_GAME_PZONE_ONLY_ALIVE != 0;
    let (inside, outside) = count_players_in_brush_volume(
        state,
        actors,
        eng,
        only_alive,
        ent,
        |state, actors, eng, in_volume, p| {
            let target = if in_volume { &in_target } else { &out_target };
            if !target.is_empty() {
                fire::fire_targets(state, actors, eng, target, Some(p), activator, use_type);
            }
        },
    );
    if !in_count.is_empty() {
        fire::fire_targets(
            state,
            actors,
            eng,
            &in_count,
            activator,
            Some(ent),
            UseType::Set(inside as f32),
        );
    }
    if !out_count.is_empty() {
        fire::fire_targets(
            state,
            actors,
            eng,
            &out_count,
            activator,
            Some(ent),
            UseType::Set(outside as f32),
        );
    }
}

/// A negative pev->dmg heals the player (TakeHealth); otherwise it is DMG_GENERIC damage
/// from the entity itself. The targets fire with the Use's type either way.
fn hurt_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
    use_type: UseType,
) {
    let Some(a) = activator else {
        return;
    };
    if !can_fire_for_activator(state, actors.players, eng, ent, activator) {
        return;
    }
    if asked_player(actors.hooks, eng, actors.players, a) {
        let dmg = eng.ent(ent).map_or(0.0, |v| v.dmg);
        if dmg < 0.0 {
            if let Some(player) = actors.players.get_mut(&a) {
                time_damage::take_health(eng, player, a, -dmg, DMG_GENERIC, actors.hooks);
            }
        } else {
            multidamage::take_damage(state, actors, eng, a, ent, ent, dmg, DMG_GENERIC);
        }
    }
    fire::use_targets(state, actors, eng, ent, activator, use_type);
    if spawnflags(eng, ent) & SF_PKILL_FIREONCE != 0 {
        fire::util_remove(state, eng, ent);
    }
}

/// The count is pev->frags: On and Toggle count up, Off down, Set sets int(value). At the limit
/// (int(frags) == int(health)) the targets fire with USE_TOGGLE. With SF_GAMECOUNT_OVER_LIMIT they
/// fire above the limit too.
fn counter_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
    use_type: UseType,
) {
    if !can_fire_for_activator(state, actors.players, eng, ent, activator) {
        return;
    }
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    match use_type {
        UseType::On | UseType::Toggle => v.frags += 1.0,
        UseType::Off => v.frags -= 1.0,
        UseType::Set(value) => v.frags = c_int(value) as f32,
    }
    let (count, limit) = (c_int(v.frags), c_int(v.health));
    let over = v.spawnflags & SF_GAMECOUNT_OVER_LIMIT != 0 && count > limit;
    if count != limit && !over {
        return;
    }
    let flags = v.spawnflags;
    fire::use_targets(state, actors, eng, ent, activator, UseType::Toggle);
    if flags & SF_GAMECOUNT_FIREONCE != 0 {
        fire::util_remove(state, eng, ent);
    }
    if flags & SF_GAMECOUNT_RESET != 0 {
        if let Some(v) = eng.ent_mut(ent) {
            v.frags = v.dmg;
        }
    }
}

fn counter_set_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) {
    if !can_fire_for_activator(state, actors.players, eng, ent, activator) {
        return;
    }
    let value = eng.ent(ent).map_or(0.0, |v| v.frags);
    fire::use_targets(state, actors, eng, ent, activator, UseType::Set(value));
    if spawnflags(eng, ent) & SF_GAMECOUNTSET_FIREONCE != 0 {
        fire::util_remove(state, eng, ent);
    }
}

/// With CanEquipOverTouch: the master and SF_PLAYEREQUIP_USEONLY gate it. The entity is SOLID_NOT,
/// so only the spawn equip (OnSpawnEquip) touches it.
pub(crate) fn equip_touch(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    other: u16,
) -> bool {
    if !can_fire_for_activator(state, actors.players, eng, ent, Some(other)) {
        return false;
    }
    if spawnflags(eng, ent) & SF_PLAYEREQUIP_USEONLY != 0 {
        return false;
    }
    equip_player(state, actors, eng, ent, Some(other));
    true
}

/// Use checks no master. With SF_PLAYEREQUIP_REMOVEWEAPONS the player's items go first
/// (RemoveAllItems(FALSE)); then each item is given its count of times. One that the player does
/// not take goes away (GiveNamedItemEx).
fn equip_player(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    target: Option<u16>,
) {
    let Some(p) = target.filter(|&p| asked_player(actors.hooks, eng, actors.players, p)) else {
        return;
    };
    if spawnflags(eng, ent) & SF_PLAYEREQUIP_REMOVEWEAPONS != 0 {
        crate::weapons::inventory::remove_all_items(state, actors, eng, p, false);
    }
    let Actors {
        players,
        rules,
        ids,
        ..
    } = actors;
    let Some(RuleData::Equip(items)) = state.map_rules.get(&ent).map(|r| &r.data) else {
        return;
    };
    for (name, count) in items.clone() {
        let kind = restrict::ITEM_TYPE_EQUIPPED;
        let restricted = restrict::item_id_by_name(&name)
            .is_some_and(|id| restrict::has_restrict_item(eng, p, id, kind, actors.hooks));
        if restricted {
            continue;
        }
        for _ in 0..count {
            crate::weapons::inventory::give_named_item_ex(
                state,
                eng,
                ids,
                rules,
                players,
                p,
                &name,
                actors.hooks,
            );
        }
    }
}

/// The team index of the first game_team_master with the name `target`. A negative one is no
/// team: its name is empty.
pub(crate) fn target_team(
    hooks: &gs_hooks::CombatHooks,
    state: &GameState,
    eng: &mut dyn EngineApi,
    target: &str,
) -> Option<i32> {
    let mut last = None;
    while let Some(e) = eng.find_entity_by_string(last, EntField::TargetName, target) {
        if eng
            .ent(e)
            .is_some_and(|v| v.classname == "game_team_master")
        {
            return Some(questions::team_id(hooks, eng, e, team_index_of(state, e)));
        }
        last = Some(e);
    }
    None
}

/// The activator goes to the team of the game_team_master that is the target.
fn player_team_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) {
    if !can_fire_for_activator(state, actors.players, eng, ent, activator) {
        return;
    }
    let flags = spawnflags(eng, ent);
    if let Some(a) = activator.filter(|&a| asked_player(actors.hooks, eng, actors.players, a)) {
        let target = eng.ent(ent).map_or_else(String::new, |v| v.target.clone());
        if let Some(team) = target_team(actors.hooks, state, eng, &target) {
            let gib = if flags & SF_PTEAM_GIB != 0 {
                Gib::Always
            } else {
                Gib::Never
            };
            let kill = (flags & SF_PTEAM_KILL != 0).then_some(gib);
            change_player_team(state, actors, eng, a, team, kill);
        }
    }
    if flags & SF_PTEAM_FIREONCE != 0 {
        fire::util_remove(state, eng, ent);
    }
}

/// A living player that has joined and has a team goes to the team `team`. With `kill` it dies
/// first and gets back the frag that this costs. A team index that is no team changes nothing.
fn change_player_team(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    team: i32,
    kill: Option<Gib>,
) {
    if !actors.players.contains_key(&ent) || !(1..=3).contains(&team) {
        return;
    }
    let alive = crate::questions::asked_alive(actors.hooks, eng, ent);
    let Some(player) = actors.players.get_mut(&ent) else {
        return;
    };
    let (new_team, spectator) = match team {
        1 => (Some(Team::Terrorist), false),
        2 => (Some(Team::CounterTerrorist), false),
        3 => (None, true),
        _ => return,
    };
    let old = i32::from(player.team_index());
    if !alive || player.joining != Joining::Joined || old == 0 || old == team {
        return;
    }
    if let Some(gib) = kill {
        player.last_hit_group = HITGROUP_GENERIC;
        if let Some(v) = eng.ent_mut(ent) {
            v.health = 0.0;
        }
        killed(state, actors, eng, ent, None, ent, gib);
        if let Some(v) = eng.ent_mut(ent) {
            v.frags += 1.0;
        }
    }
    let Some(player) = actors.players.get_mut(&ent) else {
        return;
    };
    player.team = new_team;
    player.spectator = spectator;
    let model = player.model;
    let current = eng.info_key_value(ent, "model");
    death::set_player_model(eng, ent, &current, new_team, model, actors.hooks);
    join::team_change_update(actors.players, eng, actors.ids, ent, actors.hooks);
    actors
        .rules
        .check_win_conditions(eng, actors.ids, actors.players, actors.hooks);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actors::{living, Tables};
    use crate::double::Double;
    use crate::player::{Msg, Team};

    /// Enters `ent` as a map entity: the entvars keys, then the class spawn.
    fn spawn(state: &mut GameState, eng: &mut Double, ent: u16, keys: &[(&str, &str)]) {
        let keys: Vec<(String, String)> = keys
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        for (k, v) in &keys {
            crate::entvars::apply(eng, ent, k, v);
        }
        assert!(crate::factory::spawn(
            &Default::default(),
            state,
            eng,
            ent,
            &keys
        ));
    }

    /// A game_counter named `name` with a limit it never reaches, to count the Uses it gets.
    fn counter(state: &mut GameState, eng: &mut Double, ent: u16, name: &str) {
        let keys = [
            ("classname", "game_counter"),
            ("targetname", name),
            ("health", "1000"),
        ];
        spawn(state, eng, ent, &keys);
    }

    fn frags(eng: &Double, ent: u16) -> f32 {
        eng.ent(ent).expect("an edict").frags
    }

    fn use_it(
        state: &mut GameState,
        tables: &mut Tables,
        eng: &mut Double,
        ent: u16,
        activator: Option<u16>,
        use_type: UseType,
    ) {
        let mut actors = tables.actors();
        rule_use(state, &mut actors, eng, ent, activator, use_type);
    }

    /// Players 1 and 2 are T, 3 is CT; each is a living player edict.
    fn three_players(eng: &mut Double) -> Tables {
        let mut tables = Tables::with_players(&[1, 2, 3]);
        for (e, team) in [
            (1, Team::Terrorist),
            (2, Team::Terrorist),
            (3, Team::CounterTerrorist),
        ] {
            tables.players.get_mut(&e).expect("player").team = Some(team);
            living(eng, e);
        }
        tables
    }

    fn score_info(ent: u8, frags: i16, team: u16) -> Vec<u8> {
        let mut b = vec![ent];
        b.extend(frags.to_le_bytes());
        b.extend(0i16.to_le_bytes());
        b.extend(0i16.to_le_bytes());
        b.extend(team.to_le_bytes());
        b
    }

    /// CRulePointEntity::Spawn leaves the entity not solid, not drawn and without a model.
    #[test]
    fn a_point_rule_is_not_solid_and_not_drawn() {
        let mut state = GameState::default();
        let mut eng = Double::new(32);
        let keys = [("classname", "game_end"), ("model", "x.mdl")];
        spawn(&mut state, &mut eng, 20, &keys);
        let v = eng.ent(20).expect("edict");
        assert_eq!(
            (v.solid, v.movetype, v.effects),
            (SOLID_NOT, MOVETYPE_NONE, EF_NODRAW)
        );
        assert_eq!(v.model, "");
        assert_eq!(state.kind(20), Some(Kind::GameEnd));
    }

    /// CGameScore::Use gives the points to the activator and sends its ScoreInfo to everybody
    /// (AddPoints).
    #[test]
    fn game_score_adds_the_points_and_broadcasts_score_info() {
        let mut state = GameState::default();
        let mut eng = Double::new(32);
        let mut tables = three_players(&mut eng);
        let keys = [("classname", "game_score"), ("points", "3")];
        spawn(&mut state, &mut eng, 20, &keys);
        use_it(
            &mut state,
            &mut tables,
            &mut eng,
            20,
            Some(1),
            UseType::Toggle,
        );
        assert_eq!(frags(&eng, 1), 3.0);
        let id = tables.ids.get(Msg::ScoreInfo);
        assert_eq!(eng.sent, vec![(MsgDest::All, id, score_info(1, 3, 1))]);
    }

    /// Without SF_SCORE_NEGATIVE a loss stops at 0 frags; with it the frags go below 0.
    #[test]
    fn game_score_takes_frags_down_to_zero_unless_negative() {
        let mut state = GameState::default();
        let mut eng = Double::new(32);
        let mut tables = three_players(&mut eng);
        eng.ent_mut(1).expect("edict").frags = 2.0;
        let keys = [("classname", "game_score"), ("points", "-5")];
        spawn(&mut state, &mut eng, 20, &keys);
        use_it(
            &mut state,
            &mut tables,
            &mut eng,
            20,
            Some(1),
            UseType::Toggle,
        );
        assert_eq!(frags(&eng, 1), 0.0);
        let keys = [
            ("classname", "game_score"),
            ("points", "-5"),
            ("spawnflags", "1"),
        ];
        spawn(&mut state, &mut eng, 21, &keys);
        use_it(
            &mut state,
            &mut tables,
            &mut eng,
            21,
            Some(1),
            UseType::Toggle,
        );
        assert_eq!(frags(&eng, 1), -5.0);
    }

    /// A game_score's integer conversion is the C cvttss2si conversion, and an INT_MIN loss follows
    /// the x86 wrapping negation in AddPoints.
    #[test]
    fn game_score_int_min_loss_reaches_the_player() {
        let mut state = GameState::default();
        let mut eng = Double::new(32);
        let mut tables = three_players(&mut eng);
        eng.ent_mut(1).expect("edict").frags = 1.0;
        let keys = [("classname", "game_score"), ("points", "-2147483648")];
        spawn(&mut state, &mut eng, 20, &keys);
        use_it(
            &mut state,
            &mut tables,
            &mut eng,
            20,
            Some(1),
            UseType::Toggle,
        );
        assert_eq!(frags(&eng, 1), -2_147_483_648.0);
    }

    /// With SF_SCORE_TEAM the points go to every teammate but not to the activator
    /// (AddPointsToTeam), and not to the other team.
    #[test]
    fn game_score_team_gives_the_points_to_the_teammates_only() {
        let mut state = GameState::default();
        let mut eng = Double::new(32);
        let mut tables = three_players(&mut eng);
        let keys = [
            ("classname", "game_score"),
            ("points", "2"),
            ("spawnflags", "2"),
        ];
        spawn(&mut state, &mut eng, 20, &keys);
        use_it(
            &mut state,
            &mut tables,
            &mut eng,
            20,
            Some(1),
            UseType::Toggle,
        );
        assert_eq!(
            [frags(&eng, 1), frags(&eng, 2), frags(&eng, 3)],
            [0.0, 2.0, 0.0]
        );
        let id = tables.ids.get(Msg::ScoreInfo);
        assert_eq!(eng.sent, vec![(MsgDest::All, id, score_info(2, 2, 1))]);
    }

    /// A spectator is no teammate (IsPlayer in PlayerRelationship), so the team points skip it.
    #[test]
    fn game_score_team_skips_a_spectator() {
        let mut state = GameState::default();
        let mut eng = Double::new(32);
        let mut tables = three_players(&mut eng);
        eng.ent_mut(2).expect("edict").flags |= FL_SPECTATOR;
        let keys = [
            ("classname", "game_score"),
            ("points", "2"),
            ("spawnflags", "2"),
        ];
        spawn(&mut state, &mut eng, 20, &keys);
        use_it(
            &mut state,
            &mut tables,
            &mut eng,
            20,
            Some(1),
            UseType::Toggle,
        );
        assert_eq!(frags(&eng, 2), 0.0);
        assert!(eng.sent.is_empty());
    }

    /// The entvars keys match without case (Q_stricmp in EntvarsKeyvalue): FRAGS and Health set a
    /// game_counter's count and limit, and a Frags after `points` wins.
    #[test]
    fn entvars_keys_in_any_case_reach_the_rules() {
        let mut state = GameState::default();
        let mut eng = Double::new(32);
        let keys = [
            ("classname", "game_counter"),
            ("FRAGS", "3"),
            ("Health", "5"),
        ];
        spawn(&mut state, &mut eng, 20, &keys);
        let v = eng.ent(20).expect("edict");
        assert_eq!((v.frags, v.health, v.dmg), (3.0, 5.0, 3.0));
        let keys = [("classname", "game_score"), ("points", "7"), ("Frags", "2")];
        spawn(&mut state, &mut eng, 21, &keys);
        assert_eq!(frags(&eng, 21), 2.0);
    }

    /// FixedSigned16 and FixedUnsigned16 convert with C's float to int: NaN and a value past the
    /// int range are INT_MIN, which then clamps to the low end.
    #[test]
    fn fixed_point_takes_nan_and_huge_values_to_int_min() {
        assert_eq!(fixed_signed16(f32::NAN, 8192.0), i16::MIN);
        assert_eq!(fixed_signed16(1e10, 8192.0), i16::MIN);
        assert_eq!(fixed_signed16(-1e10, 8192.0), i16::MIN);
        assert_eq!(fixed_signed16(10.0, 8192.0), i16::MAX);
        assert_eq!(fixed_unsigned16(f32::NAN, 256.0), 0);
        assert_eq!(fixed_unsigned16(1e10, 256.0), 0);
        assert_eq!(fixed_unsigned16(1000.0, 256.0), u16::MAX);
    }

    /// FireTargets runs the Use inside the fire: the frag is there at once.
    #[test]
    fn a_fired_game_score_scores_inside_the_fire() {
        let mut state = GameState::default();
        let mut eng = Double::new(32);
        let mut tables = three_players(&mut eng);
        let keys = [
            ("classname", "game_score"),
            ("targetname", "s"),
            ("points", "1"),
        ];
        spawn(&mut state, &mut eng, 20, &keys);
        fire::fire_targets(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            "s",
            Some(3),
            None,
            UseType::Toggle,
        );
        assert_eq!(frags(&eng, 3), 1.0);
    }

    /// CGameEnd::Use ends the game: GoToIntermission.
    #[test]
    fn game_end_goes_to_the_intermission() {
        let mut state = GameState::default();
        let mut eng = Double::new(32);
        let mut tables = three_players(&mut eng);
        spawn(&mut state, &mut eng, 20, &[("classname", "game_end")]);
        assert!(!tables.rules.is_game_over());
        use_it(&mut state, &mut tables, &mut eng, 20, None, UseType::Toggle);
        assert!(tables.rules.is_game_over());
    }

    fn text_keys(flags: &'static str) -> [(&'static str, &'static str); 13] {
        [
            ("classname", "game_text"),
            ("spawnflags", flags),
            ("channel", "2"),
            ("x", "-1"),
            ("y", "0.25"),
            ("effect", "2"),
            ("color", "255 128 0 255"),
            ("color2", "0 0 255"),
            ("fadein", "0.5"),
            ("fadeout", "1"),
            ("holdtime", "3.5"),
            ("fxtime", "0.25"),
            ("message", "Hi"),
        ]
    }

    /// The TE_TEXTMESSAGE of UTIL_HudMessage for the `text_keys` parms: x -1 is -8192, y 0.25 is
    /// 2048, the times are 1/256 units, and effect 2 adds the fx time.
    fn text_bytes() -> Vec<u8> {
        vec![
            29, 2, 0x00, 0xE0, 0x00, 0x08, 2, 255, 128, 0, 255, 0, 0, 255, 0, 128, 0, 0, 1, 0x80,
            0x03, 64, 0, b'H', b'i', 0,
        ]
    }

    /// CGameText::Use sends the activator one TE_TEXTMESSAGE, byte for byte.
    #[test]
    fn game_text_sends_the_text_message_to_the_activator() {
        let mut state = GameState::default();
        let mut eng = Double::new(32);
        let mut tables = three_players(&mut eng);
        spawn(&mut state, &mut eng, 20, &text_keys("0"));
        use_it(
            &mut state,
            &mut tables,
            &mut eng,
            20,
            Some(2),
            UseType::Toggle,
        );
        assert_eq!(
            eng.sent,
            vec![(MsgDest::One(2), SVC_TEMPENTITY, text_bytes())]
        );
    }

    /// The text is pev->message as ALLOC_STRING kept it (ED_NewString): a `\n` in the map is one
    /// newline byte, and a backslash before any other character stays.
    #[test]
    fn game_text_sends_the_escaped_message() {
        let mut state = GameState::default();
        let mut eng = Double::new(32);
        let mut tables = three_players(&mut eng);
        let mut keys = text_keys("0");
        keys[12] = ("message", "a\\nb\\tc");
        spawn(&mut state, &mut eng, 20, &keys);
        use_it(
            &mut state,
            &mut tables,
            &mut eng,
            20,
            Some(2),
            UseType::Toggle,
        );
        let body = &eng.sent[0].2;
        assert!(body.ends_with(b"a\nb\\tc\0"), "{body:?}");
    }

    /// SF_ENVTEXT_ALLPLAYERS sends it to every player in index order (UTIL_HudMessageAll).
    #[test]
    fn game_text_all_players_sends_it_to_each_player() {
        let mut state = GameState::default();
        let mut eng = Double::new(32);
        let mut tables = three_players(&mut eng);
        spawn(&mut state, &mut eng, 20, &text_keys("1"));
        use_it(&mut state, &mut tables, &mut eng, 20, None, UseType::Toggle);
        let want: Vec<_> = [1, 2, 3]
            .map(|e| (MsgDest::One(e), SVC_TEMPENTITY, text_bytes()))
            .into();
        assert_eq!(eng.sent, want);
    }

    /// Without effect 2 there is no fx time, the fields clamp, and a text of 512 bytes or more
    /// is cut to 511.
    #[test]
    fn hud_message_cuts_a_long_text_and_skips_the_fx_time() {
        let mut eng = Double::new(32);
        let tables = Tables::with_players(&[1]);
        let parms = TextParms {
            effect: 1,
            fx: 9.0,
            x: 10.0,
            fade_in: -1.0,
            ..TextParms::default()
        };
        hud_message(
            &Default::default(),
            &mut eng,
            &tables.players,
            1,
            &parms,
            &"a".repeat(600),
        );
        let body = &eng.sent[0].2;
        assert_eq!(&body[2..4], &[0xFF, 0x7F], "x clamps to 32767");
        assert_eq!(&body[15..17], &[0, 0], "a negative fade in clamps to 0");
        assert_eq!(body.len(), 21 + 511 + 1);
        assert_eq!(body[21], b'a');
        assert_eq!(body.last(), Some(&0));
    }

    #[test]
    fn string_to_int_array_fills_the_missing_fields_with_zero() {
        assert_eq!(string_to_int_array("255 128"), [255, 128, 0, 0]);
        assert_eq!(string_to_int_array("1 2 3 4 5"), [1, 2, 3, 4]);
        assert_eq!(string_to_int_array(""), [0; 4]);
    }

    /// CGameTeamMaster::Use: an activator of the team fires the targets with m_triggerType, and
    /// SF_TEAMMASTER_FIREONCE removes the master.
    #[test]
    fn game_team_master_fires_its_trigger_type_once() {
        let mut state = GameState::default();
        let mut eng = Double::new(32);
        let mut tables = three_players(&mut eng);
        counter(&mut state, &mut eng, 21, "c");
        let keys = [
            ("classname", "game_team_master"),
            ("target", "c"),
            ("teamindex", "1"),
            ("triggerstate", "1"),
            ("spawnflags", "1"),
        ];
        spawn(&mut state, &mut eng, 20, &keys);
        use_it(&mut state, &mut tables, &mut eng, 20, Some(3), UseType::Off);
        assert_eq!(frags(&eng, 21), 0.0, "player 3 is a counter-terrorist");
        use_it(&mut state, &mut tables, &mut eng, 20, Some(1), UseType::Off);
        assert_eq!(frags(&eng, 21), 1.0, "USE_ON counts up");
        assert!(eng.marked_for_removal(20));
        // Without an activator the Use does nothing.
        let keys = [("classname", "game_team_master"), ("target", "c")];
        spawn(&mut state, &mut eng, 22, &keys);
        use_it(&mut state, &mut tables, &mut eng, 22, None, UseType::On);
        assert_eq!(frags(&eng, 21), 1.0);
    }

    /// The master gate (CanFireForActivator) with a game_team_master master: it needs an activator
    /// of its team; after USE_SET -1 the index is -1, so with SF_TEAMMASTER_ANYTEAM no activator is
    /// needed.
    #[test]
    fn a_game_team_master_master_gates_on_the_activator_and_any_team() {
        let mut state = GameState::default();
        let mut eng = Double::new(32);
        let mut tables = three_players(&mut eng);
        counter(&mut state, &mut eng, 21, "c");
        let keys = [
            ("classname", "game_team_master"),
            ("targetname", "tm"),
            ("teamindex", "1"),
            ("spawnflags", "2"),
        ];
        spawn(&mut state, &mut eng, 20, &keys);
        let keys = [
            ("classname", "game_team_set"),
            ("target", "c"),
            ("master", "tm"),
        ];
        spawn(&mut state, &mut eng, 22, &keys);
        eng.ent_mut(21).expect("edict").frags = 5.0;
        use_it(&mut state, &mut tables, &mut eng, 22, None, UseType::Toggle);
        assert_eq!(frags(&eng, 21), 5.0, "the gate holds without an activator");
        // A spectator is no player, whatever its team
        eng.ent_mut(1).expect("edict").flags |= FL_SPECTATOR;
        use_it(
            &mut state,
            &mut tables,
            &mut eng,
            22,
            Some(1),
            UseType::Toggle,
        );
        assert_eq!(frags(&eng, 21), 5.0, "a spectator does not open it");
        eng.ent_mut(1).expect("edict").flags &= !FL_SPECTATOR;
        use_it(
            &mut state,
            &mut tables,
            &mut eng,
            22,
            Some(1),
            UseType::Toggle,
        );
        assert_eq!(frags(&eng, 21), 0.0, "an activator opens it: USE_SET 0");
        eng.ent_mut(21).expect("edict").frags = 5.0;
        use_it(
            &mut state,
            &mut tables,
            &mut eng,
            20,
            Some(1),
            UseType::Set(-1.0),
        );
        use_it(&mut state, &mut tables, &mut eng, 22, None, UseType::Toggle);
        assert_eq!(frags(&eng, 21), 0.0, "any team at index -1 opens it");
    }

    /// CGameTeamSet::Use: USE_SET 0, or -1 with SF_TEAMSET_CLEARTEAM, then removed with
    /// SF_TEAMSET_FIREONCE.
    #[test]
    fn game_team_set_sets_the_targets_and_fires_once() {
        let mut state = GameState::default();
        let mut eng = Double::new(32);
        let mut tables = three_players(&mut eng);
        counter(&mut state, &mut eng, 21, "c");
        let keys = [
            ("classname", "game_team_set"),
            ("target", "c"),
            ("spawnflags", "3"),
        ];
        spawn(&mut state, &mut eng, 20, &keys);
        use_it(
            &mut state,
            &mut tables,
            &mut eng,
            20,
            Some(1),
            UseType::Toggle,
        );
        assert_eq!(frags(&eng, 21), -1.0);
        assert!(eng.marked_for_removal(20));
    }

    /// CGameCounter::Use: On and Toggle count up, Off down, Set sets the int value; at the limit
    /// the targets get USE_TOGGLE and SF_GAMECOUNT_RESET puts the count back.
    #[test]
    fn game_counter_counts_to_its_limit_and_resets() {
        let mut state = GameState::default();
        let mut eng = Double::new(32);
        let mut tables = three_players(&mut eng);
        counter(&mut state, &mut eng, 21, "hits");
        let keys = [
            ("classname", "game_counter"),
            ("target", "hits"),
            ("frags", "1.75"),
            ("health", "3"),
            ("spawnflags", "2"),
        ];
        spawn(&mut state, &mut eng, 20, &keys);
        assert_eq!(
            eng.ent(20).expect("edict").dmg,
            1.0,
            "the start is int(frags)"
        );
        use_it(&mut state, &mut tables, &mut eng, 20, None, UseType::Off);
        assert_eq!(frags(&eng, 20), 0.75);
        use_it(
            &mut state,
            &mut tables,
            &mut eng,
            20,
            None,
            UseType::Set(2.9),
        );
        assert_eq!(frags(&eng, 20), 2.0);
        assert_eq!(frags(&eng, 21), 0.0);
        use_it(&mut state, &mut tables, &mut eng, 20, None, UseType::On);
        assert_eq!(frags(&eng, 21), 1.0, "the limit fires the target");
        assert_eq!(frags(&eng, 20), 1.0, "and resets the count");
        assert!(eng.removed.is_empty());
    }

    /// SF_GAMECOUNT_FIREONCE marks the counter at its limit, but SF_GAMECOUNT_RESET still writes
    /// the start value before the engine's free pass.
    #[test]
    fn game_counter_fire_once_still_resets_at_its_limit() {
        let mut state = GameState::default();
        let mut eng = Double::new(32);
        let mut tables = three_players(&mut eng);
        let keys = [
            ("classname", "game_counter"),
            ("frags", "1"),
            ("health", "2"),
            ("spawnflags", "3"),
        ];
        spawn(&mut state, &mut eng, 20, &keys);
        use_it(&mut state, &mut tables, &mut eng, 20, None, UseType::Toggle);
        assert!(eng.marked_for_removal(20));
        assert_eq!(frags(&eng, 20), 1.0, "ResetCount runs after UTIL_Remove");
    }

    /// CGameCounterSet::Use sets the targets to its frags.
    #[test]
    fn game_counter_set_sets_the_target_count_and_fires_once() {
        let mut state = GameState::default();
        let mut eng = Double::new(32);
        let mut tables = three_players(&mut eng);
        counter(&mut state, &mut eng, 21, "c");
        let keys = [
            ("classname", "game_counter_set"),
            ("target", "c"),
            ("frags", "7"),
            ("spawnflags", "1"),
        ];
        spawn(&mut state, &mut eng, 20, &keys);
        use_it(&mut state, &mut tables, &mut eng, 20, None, UseType::Toggle);
        assert_eq!(frags(&eng, 21), 7.0);
        assert!(eng.marked_for_removal(20));
    }

    /// CGamePlayerTeam::Use: a player that is on the team of the target already keeps it.
    /// SF_PTEAM_FIREONCE removes the entity, and only past its master.
    #[test]
    fn game_player_team_keeps_the_same_team_and_fires_once() {
        let mut state = GameState::default();
        let mut eng = Double::new(32);
        let mut tables = three_players(&mut eng);
        let keys = [
            ("classname", "game_team_master"),
            ("targetname", "tm"),
            ("teamindex", "2"),
        ];
        spawn(&mut state, &mut eng, 21, &keys);
        let keys = [
            ("classname", "game_player_team"),
            ("target", "tm"),
            ("spawnflags", "1"),
            ("master", "tm"),
        ];
        spawn(&mut state, &mut eng, 20, &keys);
        use_it(&mut state, &mut tables, &mut eng, 20, None, UseType::Toggle);
        assert!(eng.removed.is_empty(), "the master holds");
        use_it(
            &mut state,
            &mut tables,
            &mut eng,
            20,
            Some(3),
            UseType::Toggle,
        );
        assert!(eng.marked_for_removal(20));
        assert_eq!(tables.players[&3].team, Some(Team::CounterTerrorist));
        assert!(eng.sent.is_empty());
    }

    /// CGamePlayerZone::Use: each player in the brush fires the in target and each one out of it
    /// the out target; the count targets get USE_SET with the counts. With SF_GAME_PZONE_ONLY_ALIVE
    /// a dead player is not counted.
    #[test]
    fn game_zone_player_counts_the_players_in_and_out() {
        let mut state = GameState::default();
        let mut eng = Double::new(32);
        let mut tables = three_players(&mut eng);
        for (ent, name) in [(21, "in"), (22, "out"), (23, "nin"), (24, "nout")] {
            counter(&mut state, &mut eng, ent, name);
        }
        let keys = [
            ("classname", "game_zone_player"),
            ("targetname", "z"),
            ("model", "*1"),
            ("intarget", "in"),
            ("outtarget", "out"),
            ("incount", "nin"),
            ("outcount", "nout"),
            ("spawnflags", "1"),
        ];
        spawn(&mut state, &mut eng, 20, &keys);
        {
            let z = eng.ent_mut(20).expect("edict");
            z.mins = [-100.0; 3];
            z.maxs = [100.0; 3];
        }
        // Player 1 is in, 2 is just out (past 100 + 16 on x), and 3 is in but dead.
        eng.ent_mut(2).expect("edict").origin = [116.5, 0.0, 0.0];
        eng.ent_mut(3).expect("edict").health = 0.0;
        fire::fire_targets(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            "z",
            Some(1),
            None,
            UseType::On,
        );
        let got = [21, 22, 23, 24].map(|e| frags(&eng, e));
        assert_eq!(got, [1.0, 1.0, 1.0, 1.0]);
        // Without the flag the dead player is in too, and 2 ducks: the head hull is in.
        eng.ent_mut(20).expect("edict").spawnflags = 0;
        let v = eng.ent_mut(2).expect("edict");
        v.origin = [115.0, 0.0, 117.0];
        v.flags |= FL_DUCKING;
        use_it(&mut state, &mut tables, &mut eng, 20, Some(1), UseType::On);
        let got = [21, 22, 23, 24].map(|e| frags(&eng, e));
        assert_eq!(got, [4.0, 1.0, 3.0, 0.0]);
    }

    /// A zone sees an origin just within the world (and a NaN velocity, which fails no compare),
    /// but skips the inclusive origin limit of CBaseEntity::IsInWorld. The game-fix speed limit is
    /// exclusive: -2000 is in, and past sv_maxvelocity is out.
    #[test]
    fn game_zone_player_skips_players_at_world_limits() {
        let mut state = GameState::default();
        let mut eng = Double::new(32);
        let mut tables = three_players(&mut eng);
        for (ent, name) in [(21, "in"), (22, "nin")] {
            counter(&mut state, &mut eng, ent, name);
        }
        spawn(
            &mut state,
            &mut eng,
            20,
            &[
                ("classname", "game_zone_player"),
                ("targetname", "z"),
                ("model", "*1"),
                ("intarget", "in"),
                ("incount", "nin"),
            ],
        );
        let zone = eng.ent_mut(20).expect("edict");
        zone.mins = [-5000.0; 3];
        zone.maxs = [5000.0; 3];
        eng.ent_mut(1).expect("edict").origin[0] = 4095.999;
        eng.ent_mut(1).expect("edict").velocity[2] = f32::NAN;
        eng.ent_mut(2).expect("edict").origin[0] = 4096.0;
        eng.ent_mut(3).expect("edict").velocity[1] = -2000.0;
        let fire = |state: &mut GameState, tables: &mut Tables, eng: &mut Double| {
            fire::fire_targets(
                state,
                &mut tables.actors(),
                eng,
                "z",
                Some(1),
                None,
                UseType::On,
            );
        };
        fire(&mut state, &mut tables, &mut eng);
        assert_eq!([frags(&eng, 21), frags(&eng, 22)], [2.0, 2.0]);

        eng.ent_mut(3).expect("edict").velocity[1] = -2000.001;
        fire(&mut state, &mut tables, &mut eng);
        assert_eq!([frags(&eng, 21), frags(&eng, 22)], [3.0, 1.0]);
    }

    /// A hull that only touches the brush is in it: the box test is inclusive, as the start
    /// solid of a hull trace on the brush's face is.
    #[test]
    fn a_player_on_the_zone_boundary_is_in_it() {
        let mut eng = Double::new(32);
        let mut state = GameState::default();
        let mut tables = three_players(&mut eng);
        spawn(
            &mut state,
            &mut eng,
            20,
            &[("classname", "game_zone_player"), ("model", "*1")],
        );
        {
            let z = eng.ent_mut(20).expect("edict");
            z.mins = [-100.0; 3];
            z.maxs = [100.0; 3];
        }
        eng.ent_mut(2).expect("edict").origin = [116.0, 0.0, 0.0];
        eng.ent_mut(3).expect("edict").origin = [-116.0, 0.0, 0.0];
        let mut seen = Vec::new();
        let counts = count_players_in_brush_volume(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            false,
            20,
            |_, _, _, in_volume, p| seen.push((in_volume, p)),
        );
        assert_eq!(counts, (3, 0));
        assert_eq!(seen, [(true, 1), (true, 2), (true, 3)]);
    }

    /// The listener fires as the walk reaches each player, so a fire that kills a later player
    /// takes it out of an only-alive count.
    #[test]
    fn the_zone_walk_sees_what_an_earlier_fire_did() {
        let mut eng = Double::new(32);
        let mut state = GameState::default();
        let mut tables = three_players(&mut eng);
        spawn(
            &mut state,
            &mut eng,
            20,
            &[("classname", "game_zone_player"), ("model", "*1")],
        );
        {
            let z = eng.ent_mut(20).expect("edict");
            z.mins = [-100.0; 3];
            z.maxs = [100.0; 3];
        }
        let counts = count_players_in_brush_volume(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            true,
            20,
            |_, _, eng, _, p| {
                if p == 1 {
                    eng.ent_mut(2).expect("edict").health = 0.0;
                }
            },
        );
        assert_eq!(counts, (2, 0), "player 2 died before the walk reached it");
    }

    /// The listener can UTIL_Remove the zone. Its FL_KILLME mark does not free it during this walk,
    /// so UTIL_TraceModel still counts every remaining player.
    #[test]
    fn the_zone_walk_keeps_counting_after_its_zone_is_removed() {
        let mut eng = Double::new(32);
        let mut state = GameState::default();
        let mut tables = three_players(&mut eng);
        spawn(
            &mut state,
            &mut eng,
            20,
            &[("classname", "game_zone_player"), ("model", "*1")],
        );
        {
            let z = eng.ent_mut(20).expect("edict");
            z.mins = [-100.0; 3];
            z.maxs = [100.0; 3];
        }

        let counts = count_players_in_brush_volume(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            false,
            20,
            |state, _, eng, _, p| {
                if p == 1 {
                    fire::util_remove(state, eng, 20);
                }
            },
        );

        assert_eq!(counts, (3, 0));
        assert!(eng.marked_for_removal(20));
    }

    /// CGamePlayerHurt::Use: pev->dmg of DMG_GENERIC damage to the activator, or a heal for a
    /// negative dmg; the targets fire, and SF_PKILL_FIREONCE removes it.
    #[test]
    fn game_player_hurt_damages_or_heals_the_activator() {
        let mut state = GameState::default();
        let mut eng = Double::new(32);
        let mut tables = three_players(&mut eng);
        eng.ent_mut(1).expect("edict").max_health = 100.0;
        counter(&mut state, &mut eng, 21, "c");
        let keys = [
            ("classname", "game_player_hurt"),
            ("dmg", "30"),
            ("target", "c"),
            ("spawnflags", "1"),
        ];
        spawn(&mut state, &mut eng, 20, &keys);
        use_it(&mut state, &mut tables, &mut eng, 20, Some(1), UseType::On);
        assert_eq!(eng.ent(1).expect("edict").health, 70.0);
        assert_eq!(frags(&eng, 21), 1.0);
        assert!(eng.marked_for_removal(20));
        let keys = [("classname", "game_player_hurt"), ("dmg", "-10")];
        spawn(&mut state, &mut eng, 22, &keys);
        use_it(&mut state, &mut tables, &mut eng, 22, Some(1), UseType::On);
        assert_eq!(eng.ent(1).expect("edict").health, 80.0);
    }

    /// CGamePlayerEquip::KeyValue: an item name stops at '#', and a count is at least 1.
    #[test]
    fn game_player_equip_reads_its_items_in_key_order() {
        let mut state = GameState::default();
        let mut eng = Double::new(32);
        let keys = [
            ("classname", "game_player_equip"),
            ("weapon_flashbang#2", "2"),
            ("master", "m"),
            ("weapon_knife", "0"),
        ];
        spawn(&mut state, &mut eng, 20, &keys);
        let rule = &state.map_rules[&20];
        assert_eq!(rule.master.as_deref(), Some("m"));
        assert_eq!(
            rule.data,
            RuleData::Equip(vec![
                ("weapon_flashbang".to_string(), 2),
                ("weapon_knife".to_string(), 1)
            ])
        );
    }
}
