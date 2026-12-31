//! hostage_entity: the hostage a CT leads to a rescue zone, the one a Terrorist shoots, and the
//! money a rescue or a kill moves. With `hostage_ai_enable` on a map with a.nav file, `improv`
//! moves the hostage; without it, the original CHostage here does.
//!
//! Not ported: career events.

use std::collections::BTreeMap;

use gs_hooks::surface::{CvarRef, EngineApi, EntField, MsgDest};

use crate::actors::Actors;
use crate::bots::events::Deed;
use crate::bots::News;
use crate::combat::damage::is_player as asked_player;
use crate::combat::trace_attack::{
    HITGROUP_CHEST, HITGROUP_HEAD, HITGROUP_LEFTARM, HITGROUP_LEFTLEG,
};
use crate::combat::trace_attack::{HITGROUP_RIGHTARM, HITGROUP_RIGHTLEG, HITGROUP_STOMACH};
use crate::consts::{
    ATTN_NORM, CHAN_VOICE, DAMAGE_NO, DAMAGE_YES, DEAD_DEAD, EF_NODRAW, FL_MONSTER, FL_ONGROUND,
    IGNORE_MONSTERS, MOVETYPE_FLY, MOVETYPE_NONE, MOVETYPE_STEP, MOVETYPE_TOSS, PITCH_NORM,
    SOLID_NOT, SOLID_SLIDEBOX, VOL_NORM,
};
use crate::decal::coord;
use crate::entity::GameState;
use crate::factory::Keys;
use crate::kind::Kind;
use crate::localnav::{
    LocalNav, NodeIndex, PathTraversAble, HOSTAGE_STEPSIZE, MAX_NODES, MAX_UNIT_Z_SLOPE,
    NODE_INVALID_EMPTY,
};
use crate::multiplay::{broadcast, death, Rules};
use crate::pathtrack::{along, direction, pushed, unrounded};
use crate::player::anim::{
    dispatch_anim_events, lookup_activity, reset_sequence_info, studio_frame_advance, Anim,
    ACT_DIEBACKWARD, ACT_DIEFORWARD, ACT_DIESIMPLE, ACT_DIE_HEADSHOT, ACT_IDLE, ACT_INVALID,
    ACT_RUN, ACT_SMALL_FLINCH, ACT_WALK,
};
use crate::player::hint::{hint_message, hint_message_ex, DHF_HOSTAGE_CTMOVE, DHF_HOSTAGE_INJURED};
use crate::player::hint::{DHF_HOSTAGE_KILLED, DHF_HOSTAGE_USED, HINT_DURATION};
use crate::player::hud::{client_print, HUD_PRINTCENTER};
use crate::player::money::add_account;
use crate::player::{Ids, Msg, Player, Team, DEAD_RESPAWNABLE};
use crate::player_ents::set_controller;
use crate::toggle::{length_2d_f64, length_f64};
use crate::weapons::{base::since, WeaponId};
use gs_bsp::mathlib::vector_angles;
use improv::Improv;

mod animate;
pub(crate) mod chatter;
mod follow;
#[cfg(test)]
mod follow_tests;
mod improv;
#[cfg(test)]
mod improv_tests;
#[cfg(test)]
pub(crate) mod tests;

/// Sends an event to each improved hostage the manager keeps, in hostage-slot order. The
/// manager keeps the first MAX_HOSTAGES (CHostageManager::AddHostage). The arms of OnGameEvent
/// are the `on_*` methods of the Runner that the callers below pass.
fn each_improv(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    f: impl Fn(&mut improv::Runner<'_, '_>),
) {
    let mut last = 0;
    for _ in 0..improv::MAX_HOSTAGES {
        let Some((&hostage, _)) = state.hostages.range(last + 1..).next() else {
            return;
        };
        let _ = improv::with(state, actors, eng, hostage, |it| f(it));
        last = hostage;
    }
}

/// The hostage side of the audible game events. CCSBotManager sends them to the hostage manager as
/// well as its bot listeners.
pub(crate) fn on_deed(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    player: u16,
    deed: Deed,
) {
    let Some(source) = eng.ent(player).map(|v| v.origin) else {
        return;
    };
    match deed {
        Deed::Fired => {
            let weapon = actors
                .players
                .get(&player)
                .and_then(|p| p.active)
                .and_then(|item| state.weapons.get(item));
            let range = match weapon.map(|weapon| (weapon.id, weapon.weapon_state)) {
                Some((
                    WeaponId::HeGrenade
                    | WeaponId::SmokeGrenade
                    | WeaponId::Flashbang
                    | WeaponId::C4,
                    _,
                )) => return,
                Some((WeaponId::Knife | WeaponId::Tmp, _)) => 1000.0,
                Some((WeaponId::M4a1 | WeaponId::Usp, state)) if state & (1 << 0 | 1 << 2) != 0 => {
                    1000.0
                }
                Some((WeaponId::Awp, _)) => 99_999.0,
                Some(_) => 2000.0,
                None => return,
            };
            each_improv(state, actors, eng, |it| it.on_weapon_fired(source, range));
        }
        Deed::HeExploded => {
            each_improv(state, actors, eng, |it| {
                it.on_hostile_noise(source, 99_999.0, improv::Chatter::LookOut)
            });
        }
        Deed::FlashExploded | Deed::SmokeExploded => {
            each_improv(state, actors, eng, |it| {
                it.on_hostile_noise(source, 1000.0, improv::Chatter::LookOut)
            });
        }
        Deed::Silent { .. }
        | Deed::FiredOnEmpty
        | Deed::Reloaded
        | Deed::Zoomed
        | Deed::Stepped
        | Deed::LandedFromHeight
        | Deed::UsedDoor
        | Deed::UsedHostage => {}
    }
}

/// EVENT_BULLET_IMPACT, which carries a position rather than an entity in the original callback.
pub(crate) fn bullet_impact(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    impact: [f32; 3],
) {
    each_improv(state, actors, eng, |it| it.on_bullet_impact(impact));
}

/// The hostile audible explosion/break arms of CHostageImprov::OnGameEvent.
pub(crate) fn hostile_noise(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    origin: [f32; 3],
    range: f32,
) {
    each_improv(state, actors, eng, |it| {
        it.on_hostile_noise(origin, range, improv::Chatter::LookOut)
    });
}

/// EVENT_FLASHBANG_GRENADE_EXPLODED first gives a hostage within 400 units of the thrower the
/// hostile audible response, then tests the impact point for flash blindness.
pub(crate) fn flashbang_exploded(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    owner: Option<u16>,
    origin: [f32; 3],
) {
    let owner_origin = owner.and_then(|ent| eng.ent(ent).map(|v| v.origin));
    each_improv(state, actors, eng, |it| {
        it.on_flashbang(owner_origin, origin)
    });
}

/// EVENT_TERRORISTS_WIN and EVENT_CTS_WIN.
pub(crate) fn round_won(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    terrorists: bool,
) {
    each_improv(state, actors, eng, |it| it.on_round_win(terrorists));
}

/// EVENT_PLAYER_DIED and EVENT_HOSTAGE_KILLED.
pub(crate) fn death_event(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    is_player: bool,
) {
    each_improv(state, actors, eng, |it| {
        it.on_death_event(victim, is_player)
    });
}

/// EVENT_HOSTAGE_RESCUED, after the rescuer is known and before the body disappears.
fn hostage_rescued_event(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    rescuer: Option<u16>,
    hostage: u16,
) {
    each_improv(state, actors, eng, |it| {
        it.on_hostage_rescued(rescuer, hostage)
    });
}

/// VEC_HOSTAGE_VIEW.
const VEC_HOSTAGE_VIEW: [f32; 3] = [0.0, 0.0, 12.0];
/// VEC_HOSTAGE_HULL_MIN and _MAX: the box a hostage stands in.
pub(crate) const VEC_HOSTAGE_HULL_MIN: [f32; 3] = [-10.0, -10.0, 0.0];
pub(crate) const VEC_HOSTAGE_HULL_MAX: [f32; 3] = [10.0, 10.0, 62.0];
/// The model a hostage with no model of its own gets (cv_hostage_ai_enable 0).
const DEFAULT_MODEL: &str = "models/scientist.mdl";
/// The models of the improved hostages.
const IMPROVED_MODELS: [&str; 4] = [
    "models/hostageA.mdl",
    "models/hostageB.mdl",
    "models/hostageC.mdl",
    "models/hostageD.mdl",
];
/// The five follow sounds (PlayFollowRescueSound).
const FOLLOW_SOUNDS: [&str; 5] = [
    "hostage/hos1.wav",
    "hostage/hos2.wav",
    "hostage/hos3.wav",
    "hostage/hos4.wav",
    "hostage/hos5.wav",
];
/// SF_MONSTER_HITMONSTERCLIP: the hostage gets FL_MONSTERCLIP.
const SF_MONSTER_HITMONSTERCLIP: i32 = 1 << 2;
/// FL_MONSTERCLIP.
const FL_MONSTERCLIP: u32 = 1 << 23;
/// `giveUpTime`: the IdleThink runs thirty times a second.
const GIVE_UP_TIME: f32 = 1.0 / 30.0;
/// MAX_HOSTAGES_RESCUE_RADIUS: how close a hostage must be to a rescue spot.
pub(crate) const MAX_HOSTAGES_RESCUE_RADIUS: f32 = 256.0;
/// REWARD_TAKEN_HOSTAGE: the rescuer's money for a rescued hostage.
pub(crate) const REWARD_TAKEN_HOSTAGE: i32 = 1000;
/// RR_TOOK_HOSTAGE: the CT's money for taking a hostage, and the team's share of a hostage still in
/// the field at the round end.
pub(crate) const RR_TOOK_HOSTAGE: i32 = 150;
/// RR_TOOK_HOSTAGE_ACC: the CTs' team account for a take.
pub(crate) const RR_TOOK_HOSTAGE_ACC: i32 = 100;
/// RR_RESCUED_HOSTAGE: the CTs' team account for each rescued hostage.
pub(crate) const RR_RESCUED_HOSTAGE: i32 = 750;
/// RR_ALL_HOSTAGES_RESCUED: the CTs' team account when all are rescued.
pub(crate) const RR_ALL_HOSTAGES_RESCUED: i32 = 2500;
/// The hostage-money pool a round end pays out is capped here.
const HOSTAGE_MONEY_CAP: i32 = 2000;
/// The director event's frame, the `15` of the SVC_DIRECTOR body.
const DIRECTOR_EVENT_FRAME: i32 = 15;
/// The Use hint for a CT that tries to move a hostage while it is not one.
const NOT_CT_HINT: &str = "#Only_CT_Can_Move_Hostages";
/// The hint and the centre message for a hostage the CT hurts or kills.
const INJURED_HINT: &str = "#Hint_careful_around_hostages";
const INJURED_MSG: &str = "#Injured_Hostage";
const KILLED_HINT: &str = "#Hint_lost_money";
const KILLED_MSG: &str = "#Killed_Hostage";
/// The hint for a Terrorist that killed too many hostages.
const PENALTY_HINT: &str = "#Hint_removed_for_next_hostage_killed";
/// The StatusIcon of the hostage, and the message ids: HostagePos and HostageK.
const HOSTAGE_POS_BYTE: u8 = 0;

/// The thinks a hostage has (SetThink): IdleThink, or Remove after a death.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Think {
    #[default]
    Idle,
    Remove,
}

/// The fields a hostage keeps (CHostage).
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Hostage {
    /// `m_State`: FOLLOW (true) or STAND (false).
    pub(crate) follow: bool,
    /// `m_hTargetEnt`: the player the hostage follows.
    pub(crate) target: Option<u16>,
    /// `m_flNextChange`: the time a Use may change the follow state again.
    pub(crate) next_change: f32,
    /// `m_flNextFullThink`: the time of the next full think, which does the rescue and the follow.
    pub(crate) next_full_think: f32,
    /// `m_flFlinchTime`: the time until the hostage may change its idle, walk or run activity.
    pub(crate) flinch_time: f32,
    /// `m_bRescueMe`: the hostage is in a rescue zone, or a CT rescue spot, and is rescued.
    pub(crate) rescue_me: bool,
    /// `m_bTouched`: the CT who took this hostage has had its take bonus.
    pub(crate) touched: bool,
    /// `m_iHostageIndex`: the number the radar and the event messages name the hostage by.
    pub(crate) index: i32,
    /// `m_vStart` and `m_vStartAngles`: where RePosition puts the hostage back.
    pub(crate) start_origin: [f32; 3],
    pub(crate) start_angles: [f32; 3],
    /// `m_vOldPos`: the origin the radar last sent.
    pub(crate) old_pos: [f32; 3],
    /// `m_flNextRadarTime`: the time of the next position message.
    pub(crate) next_radar: f32,
    /// `m_LastHitGroup`: the body region of the last hit.
    pub(crate) last_hit_group: i32,
    /// `m_Activity`: the activity the sequence is playing.
    pub(crate) activity: i32,
    /// The animation state SetActivity and StudioFrameAdvance advance.
    pub(crate) anim: Anim,
    /// `SetThink`: what the entity's next think runs.
    pub(crate) think: Think,
    /// `m_LocalNav`: the hostage's path finder, made by Spawn.
    pub(crate) nav: Option<Box<LocalNav>>,
    /// `m_fHasPath`: `path_nodes` is a path to the leader.
    pub(crate) has_path: bool,
    /// `m_nTargetNode`: the node of the path the hostage walks to, or NODE_INVALID_EMPTY.
    pub(crate) target_node: NodeIndex,
    /// `vecNodes`: the path, first node first. Its length is `m_nPathNodes`.
    pub(crate) path_nodes: Vec<[f32; 3]>,
    /// `m_flLastPathCheck`, `m_flPathCheckInterval` and `m_flPathAcquired`.
    pub(crate) last_path_check: f32,
    pub(crate) path_check_interval: f32,
    pub(crate) path_acquired: f32,
    /// `m_bStuck` and `m_flStuckTime`: the hostage cannot reach a far leader.
    pub(crate) stuck: bool,
    pub(crate) stuck_time: f32,
    /// `m_improv`: what moves an improved hostage. `None` with hostage_ai_enable 0 and on a map
    /// without a mesh.
    pub(crate) improv: Option<Box<Improv>>,
}

impl Hostage {
    /// GetLeader: whom the hostage follows.
    pub(crate) fn leader(&self) -> Option<u16> {
        match &self.improv {
            Some(improv) => improv.behavior.leader(),
            None => self.target.filter(|_| self.follow),
        }
    }
}

/// DONT_IGNORE_MONSTERS: the trace flag of PreThink.
const DONT_IGNORE_MONSTERS: i32 = 0;
/// human_hull: the hull index of the human box in TraceHull.
const HUMAN_HULL: i32 = 1;
/// The eight offsets Wiggle tries.
const WIGGLE_DIRECTIONS: [[f32; 3]; 8] = [
    [50.0, 0.0, 0.0],
    [-50.0, 0.0, 0.0],
    [0.0, 50.0, 0.0],
    [0.0, -50.0, 0.0],
    [50.0, 50.0, 0.0],
    [50.0, -50.0, 0.0],
    [-50.0, 50.0, 0.0],
    [-50.0, -50.0, 0.0],
];

/// The improved hostages get the four models in turn. A server without those models has classic
/// hostages, with the model of the map or the scientist.
fn precache(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let ai = CvarRef::Name("hostage_ai_enable");
    if eng.cvar_get_float(ai) != 0.0 {
        let model = IMPROVED_MODELS[state.next_hostage_model];
        state.next_hostage_model = (state.next_hostage_model + 1) % IMPROVED_MODELS.len();
        if eng.load_file(model).is_none() {
            eng.cvar_set_float(ai, 0.0);
        } else if let Some(v) = eng.ent_mut(ent) {
            v.model = model.to_string();
        }
    }
    if let Some(v) = eng.ent_mut(ent) {
        if v.model.is_empty() {
            v.model = DEFAULT_MODEL.to_string();
        }
    }
    let model = eng.ent(ent).map(|v| v.model.clone()).unwrap_or_default();
    eng.precache_model(&model);
    for sound in FOLLOW_SOUNDS {
        eng.precache_sound(sound);
    }
    eng.precache_model("sprites/smoke.spr");
}

pub(crate) fn vec_to_yaw(v: [f32; 3]) -> f32 {
    if v[1] == 0.0 && v[0] == 0.0 {
        return 0.0;
    }
    let mut yaw = (f64::from(v[1]).atan2(f64::from(v[0])) * 180.0 / std::f64::consts::PI).floor()
        as i32 as f32;
    if f64::from(yaw) < 0.0 {
        yaw = (f64::from(yaw) + 360.0) as f32;
    }
    yaw
}

/// The partial port: the drop to the floor is the human hull's trace (drop_to_floor), and CLocalNav
/// is not ported. The think and the two random delays come in the original's order, then the
/// radar's delay.
pub(crate) fn hostage_spawn(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    precache(state, eng, ent);
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    v.classname = "hostage_entity".to_string();
    v.movetype = MOVETYPE_STEP;
    v.solid = SOLID_SLIDEBOX;
    v.takedamage = DAMAGE_YES;
    v.flags |= FL_MONSTER;
    v.deadflag = crate::consts::DEAD_NO;
    v.max_health = 100.0;
    v.health = v.max_health;
    v.gravity = 1.0;
    v.view_ofs = VEC_HOSTAGE_VIEW;
    v.velocity = [0.0; 3];
    if v.spawnflags & SF_MONSTER_HITMONSTERCLIP != 0 {
        v.flags |= FL_MONSTERCLIP;
    }
    if v.skin < 0 {
        v.skin = 0;
    }
    let model = v.model.clone();
    eng.set_model(ent, &model);

    let mut h = Hostage::default();
    set_activity(hooks, eng, &mut h, ent, ACT_IDLE);
    eng.set_size(ent, VEC_HOSTAGE_HULL_MIN, VEC_HOSTAGE_HULL_MAX);
    let v_angle = eng.ent(ent).map_or([0.0; 3], |v| v.v_angle);
    let yaw = vec_to_yaw(crate::make_vectors(v_angle)[0]);
    if let (Some(model), Some(v)) = (
        eng.ent(ent).and_then(|v| eng.studio_model(v.modelindex)),
        eng.ent_mut(ent),
    ) {
        // Index 4 writes blending[0], as the original's controller[4] runs past the array.
        for (i, value) in [yaw, 0.0, 0.0, 0.0, 0.0].into_iter().enumerate() {
            set_controller(&model, &mut v.controller, &mut v.blending, i, value);
        }
    }
    eng.drop_to_floor(ent);

    h.think = Think::Idle;
    let time = eng.time();
    let think = crate::plus(time, eng.random_float(0.1, 0.2));
    set_nextthink(eng, ent, think);
    h.next_full_think = crate::plus(time, eng.random_float(0.1, 0.2));
    h.start_origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
    h.start_angles = eng.ent(ent).map_or([0.0; 3], |v| v.angles);
    h.old_pos = [9999.0; 3];
    state.hostage_number += 1;
    h.index = state.hostage_number;
    h.next_radar = crate::plus(time, eng.random_float(0.0, 1.0));

    h.target_node = NODE_INVALID_EMPTY;
    h.has_path = false;
    h.last_path_check = -1.0;
    h.path_acquired = -1.0;
    h.path_check_interval = 0.1;
    let mut nav = LocalNav::new(ent);
    nav.step_size = state.nav_queue.step_size;
    h.nav = Some(Box::new(nav));
    state.nav_queue.register(ent);

    state.set_kind(ent, Kind::Hostage);
    state.hostages.insert(ent, h);
    true
}

fn set_nextthink(eng: &mut dyn EngineApi, ent: u16, time: f32) {
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = time;
    }
}

/// The sequence of the activity is looked up in the model. A model with no such sequence keeps
/// the current one (ACT_INVALID), and a walk or run that changes to the other keeps its frame.
fn set_activity(
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    h: &mut Hostage,
    ent: u16,
    act: i32,
) {
    if h.activity == act {
        return;
    }
    let Some(model) = eng.ent(ent).and_then(|v| eng.studio_model(v.modelindex)) else {
        return;
    };
    let sequence = lookup_activity(eng, Some(&*model), act);
    if sequence == ACT_INVALID {
        return;
    }
    let current = eng.ent(ent).map_or(0, |v| v.sequence);
    if current != sequence {
        let walking = |a: i32| a == ACT_WALK || a == ACT_RUN;
        if !walking(h.activity) || !walking(act) {
            if let Some(v) = eng.ent_mut(ent) {
                v.frame = 0.0;
            }
        }
        if let Some(v) = eng.ent_mut(ent) {
            v.sequence = sequence;
        }
    }
    h.activity = act;
    reset_sequence_info(hooks, eng, &mut h.anim, ent);
}

/// The think of a hostage: IdleThink, or Remove once it has died.
pub(crate) fn think(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    match state.hostages.get(&ent).map(|h| h.think) {
        Some(Think::Remove) => {
            if let Some(h) = state.hostages.get_mut(&ent) {
                remove(h, eng, ent);
            }
        }
        Some(Think::Idle) => idle_think(state, actors, eng, ent),
        None => {}
    }
}

/// The next think comes in 1/30 s, the animation advances, an improved hostage moves, and the
/// full think runs every 0.1 s. A full think rescues a hostage whose target is a CT in a rescue
/// zone (or near a CT spot when the map has none), and otherwise follows and sets the activity
/// and radar message. An improved hostage in the zone is rescued also when it follows nobody.
fn idle_think(state: &mut GameState, actors: &mut Actors<'_>, eng: &mut dyn EngineApi, ent: u16) {
    let time = eng.time();
    let ai = CvarRef::Handle(actors.rules.cvars.hostage_ai_enable);
    let is_improved = eng.cvar_get_float(ai) != 0.0 && state.bots.map.nav.areas().len() != 0;
    let Some(h) = state.hostages.get_mut(&ent) else {
        return;
    };
    if !is_improved {
        h.improv = None;
    } else if h.improv.is_none() {
        h.improv = Some(Box::default());
        improv::with(state, actors, eng, ent, |it| it.on_reset());
    }
    set_nextthink(eng, ent, time + GIVE_UP_TIME);
    let Some(h) = state.hostages.get_mut(&ent) else {
        return;
    };
    studio_frame_advance(eng, &mut h.anim, ent);
    // CHostage inherits CBaseAnimating::HandleAnimEvent, whose body is empty. The whole original
    // has no other DispatchAnimEvents caller, so no hostage event needs a Rust callback today; the
    // dispatch state transition above is nevertheless observable here.
    dispatch_anim_events(eng, &mut h.anim, ent, |_| {});
    if is_improved {
        const UPKEEP_RATE: f32 = 0.03;
        improv::with(state, actors, eng, ent, |it| it.on_upkeep(UPKEEP_RATE));
    }
    let Some(h) = state.hostages.get_mut(&ent) else {
        return;
    };
    if h.next_full_think > time {
        return;
    }
    h.next_full_think = time + 0.1;
    let deadflag = eng.ent(ent).map_or(0, |v| v.deadflag);
    if deadflag == DEAD_DEAD {
        eng.set_size(ent, [0.0; 3], [0.0; 3]);
        return;
    }
    if let Some(target) = h.target {
        let target_dead = eng.ent(target).map_or(0, |v| v.deadflag) != crate::consts::DEAD_NO;
        if (h.stuck && since(time, h.stuck_time) > 5.0) || target_dead {
            h.follow = false;
            h.target = None;
            h.stuck = false;
        }
    }

    let target = if is_improved { h.leader() } else { h.target };
    if target.is_some() || is_improved {
        let target_is_ct = target.is_none_or(|target| {
            (actors.players.get(&target)).is_some_and(|p| p.team == Some(Team::CounterTerrorist))
        });
        if target_is_ct {
            let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
            if !actors.rules.map_has_rescue_zone() {
                let res_point = eng
                    .find_entity_by_string(None, EntField::ClassName, "info_hostage_rescue")
                    .is_some();
                if near(eng, "info_hostage_rescue", origin) {
                    h.rescue_me = true;
                }
                if !res_point && near(eng, "info_player_start", origin) {
                    h.rescue_me = true;
                }
            }
            if h.rescue_me {
                rescue(state, actors, eng, ent, target);
            }
        }
    }

    // The rescue above removed the hostage, and the rest of the think still runs, as in the
    // original.
    if is_improved {
        improv::with(state, actors, eng, ent, |it| it.on_update());
    } else {
        do_follow(state, eng, ent, actors.hooks);
    }
    let Some(h) = state.hostages.get_mut(&ent) else {
        return;
    };
    if !is_improved && time >= h.flinch_time {
        let speed = eng.ent(ent).map_or(0.0, |v| length_f64(v.velocity));
        let act = if speed > 160.0 {
            ACT_RUN
        } else if speed > 15.0 {
            ACT_WALK
        } else {
            ACT_IDLE
        };
        set_activity(actors.hooks, eng, h, ent, act);
    }

    let (deadflag, effects) = eng.ent(ent).map_or((0, 0), |v| (v.deadflag, v.effects));
    if deadflag != DEAD_DEAD && effects & EF_NODRAW == 0 && h.next_radar <= time {
        let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
        if length_f64(unrounded(h.old_pos, origin)) > 1.0 {
            h.old_pos = origin;
            if actors.rules.restart_round_time == 0.0 {
                send_position_msg(actors, eng, h.index, origin);
            }
        }
        h.next_radar = time + 1.0;
    }
}

/// Whether a `classname` entity is within MAX_HOSTAGES_RESCUE_RADIUS of `origin`.
fn near(eng: &mut dyn EngineApi, classname: &str, origin: [f32; 3]) -> bool {
    let mut from = None;
    while let Some(spot) = eng.find_entity_by_string(from, EntField::ClassName, classname) {
        let p = eng.ent(spot).map_or([0.0; 3], |v| v.origin);
        if length_f64(unrounded(p, origin)) < f64::from(MAX_HOSTAGES_RESCUE_RADIUS) {
            return true;
        }
        from = Some(spot);
    }
    false
}

/// The rescue part of IdleThink. The rescuer gets its money, the director sees the rescue, the
/// hostage is removed, the CTs hear its index, and the win is checked. An improved hostage can come
/// without a rescuer.
fn rescue(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    target: Option<u16>,
) {
    if let Some(target) = target {
        state.bots.on_player_event(
            actors.hooks,
            eng,
            target,
            Deed::Silent {
                event: crate::bots::events::event::HOSTAGE_RESCUED,
                other: Some(ent),
            },
        );
    }
    hostage_rescued_event(state, actors, eng, target, ent);
    let Some(h) = state.hostages.get_mut(&ent) else {
        return;
    };
    if let Some(v) = eng.ent_mut(ent) {
        v.deadflag = DEAD_RESPAWNABLE as u8;
    }
    let rescuer = target.and_then(|ent| Some((ent, actors.players.get_mut(&ent)?)));
    if let Some((target, player)) = rescuer {
        add_account(
            player,
            eng,
            actors.ids,
            target,
            REWARD_TAKEN_HOSTAGE,
            crate::player::money::RewardType::HostageRescued,
            true,
            actors.hooks,
        );
        // The Rescued_A_Hostage log line, with the team always CT.
        let name = player.netname.clone();
        crate::log_triggered(eng, target, &name, "CT", "Rescued_A_Hostage");
    }
    director_event(eng, target.unwrap_or(0), ent);
    if let Some(v) = eng.ent_mut(ent) {
        v.effects |= EF_NODRAW;
    }
    remove(h, eng, ent);
    send_event_msg(actors, eng, h.index);
    actors.rules.hostages_rescued += 1;
    if actors.rules.is_multiplayer() {
        actors
            .rules
            .check_win_conditions(eng, actors.ids, actors.players, actors.hooks);
    } else {
        crate::multiplay::check_training_win_conditions(state, actors, eng);
    }
    let sentence = if target.is_some() {
        "rescued"
    } else {
        "escaped"
    };
    broadcast(eng, actors.ids, sentence);
}

/// The hostage stops being solid and taking damage, is dead, is flattened, and has no more
/// thinks.
fn remove(h: &mut Hostage, eng: &mut dyn EngineApi, ent: u16) {
    if let Some(v) = eng.ent_mut(ent) {
        v.movetype = MOVETYPE_NONE;
        v.solid = SOLID_NOT;
        v.takedamage = DAMAGE_NO;
        v.deadflag = DEAD_DEAD;
        v.nextthink = -1.0;
    }
    eng.set_size(ent, [0.0; 3], [0.0; 3]);
    h.next_full_think = -1.0;
}

/// The stop cvar, the path to the leader, the walk along it and the stuck and wiggle checks.
/// On a ladder is a hostage with MOVETYPE_FLY.
pub(crate) fn do_follow(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    let time = eng.time();
    let Some(target) = state.hostages.get(&ent).and_then(|h| h.target) else {
        return;
    };
    let stopped = state
        .cvars
        .as_ref()
        .and_then(|cvars| cvars.hostage_stop)
        .is_some_and(|cvar| eng.cvar_get_float(CvarRef::Handle(cvar)) > 0.0);
    if stopped {
        if let Some(h) = state.hostages.get_mut(&ent) {
            h.follow = false;
            h.target = None;
        }
        return;
    }
    let Some(lead) = eng
        .ent(target)
        .map(|v| (v.origin, v.mins, v.velocity, v.flags))
    else {
        return;
    };
    let (lead_origin, lead_mins, lead_velocity) = (lead.0, lead.1, lead.2);
    let mut vec_dest = lead_origin;
    vec_dest[2] += lead_mins[2];
    let Some(me) = eng.ent(ent).map(|v| (v.origin, v.flags, v.movetype)) else {
        return;
    };
    let (origin, flags, movetype) = me;
    // Even the leader's feet stay unrounded in the distance.
    let mut to_dest = unrounded(lead_origin, origin);
    to_dest[2] = f64::from(lead_origin[2]) + f64::from(lead_mins[2]) - f64::from(origin[2]);
    let dist_to_dest = length_f64(to_dest);
    let on_ground = flags & FL_ONGROUND != 0;

    // The first check and the request decide with the hostage's fields and its nav.
    let mut request = false;
    {
        let Some(h) = state.hostages.get_mut(&ent) else {
            return;
        };
        let Some(nav) = h.nav.as_deref_mut() else {
            return;
        };
        nav.set_target_ent(Some(target));
        if dist_to_dest < 80.0 {
            let traversable = h.has_path
                || nav.path_traversable(eng, origin, &mut vec_dest, true) != PathTraversAble::Empty;
            if traversable {
                return;
            }
        }
        if on_ground
            && f64::from(h.path_check_interval) + f64::from(h.last_path_check) < f64::from(time)
            && (!h.has_path || length_2d_f64(lead_velocity) > 1.0)
        {
            h.last_path_check = time;
            request = true;
        }
    }
    if request {
        state.nav_queue.request_nav(&mut state.hostages, eng, ent);
    }

    let Some(h) = state.hostages.get_mut(&ent) else {
        return;
    };
    if h.has_path {
        let Some(nav) = h.nav.as_deref_mut() else {
            return;
        };
        let mut node = nav.get_furthest_traversable_node(eng, origin, &mut h.path_nodes, true);
        // `if (!m_nTargetNode)`: index 0 takes the step-size test on vecNodes[0].
        if node == 0 {
            if let Some(first) = h.path_nodes.first() {
                if length_2d_f64(unrounded(*first, origin)) < f64::from(HOSTAGE_STEPSIZE) {
                    node = NODE_INVALID_EMPTY;
                }
            }
        }
        h.target_node = node;
        if node == NODE_INVALID_EMPTY {
            h.has_path = false;
            h.path_check_interval = 0.1;
        }
    }

    if time < h.flinch_time {
        return;
    }
    if h.target_node != NODE_INVALID_EMPTY {
        let node_pos = h.path_nodes.get(h.target_node as usize).copied();
        if let Some(node_pos) = node_pos {
            if on_ground {
                point_at(eng, ent, node_pos, origin);
            }
            if movetype == MOVETYPE_FLY {
                if let Some(v) = eng.ent_mut(ent) {
                    v.v_angle[0] = -60.0;
                }
            }
            move_toward(h, eng, ent, target, node_pos);
        }
        h.stuck = false;
    } else if {
        let alive = eng.ent(ent).is_some_and(|v| v.deadflag != DEAD_DEAD);
        crate::questions::is_alive(hooks, eng, ent, alive)
    } && h.target.is_some()
        && h.follow
    {
        // The distance is a float here: the calls above made the compiler store it.
        if !h.stuck && dist_to_dest as f32 > 200.0 {
            h.stuck = true;
            h.stuck_time = time;
        }
    }

    if on_ground && h.path_acquired != -1.0 && f64::from(h.path_acquired) + 2.0 > f64::from(time) {
        let speed_2d = eng.ent(ent).map_or(0.0, |v| length_2d_f64(v.velocity));
        if speed_2d < 1.0 || h.target_node == NODE_INVALID_EMPTY {
            wiggle(h, eng, ent);
        }
    }
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// The yaw toward `loc`, with the pitch and roll zeroed.
fn point_at(eng: &mut dyn EngineApi, ent: u16, loc: [f32; 3], origin: [f32; 3]) {
    let yaw = vector_angles(sub(loc, origin))[1];
    if let Some(v) = eng.ent_mut(ent) {
        v.angles = [0.0, yaw, 0.0];
    }
}

/// The walk toward `loc`: a step of m_flStepSize along the yaw when the step is traversable,
/// at 300 or 400 units a second for a leader 110 or more units away, and a jump of 270 up
/// when the path steps up.
fn move_toward(h: &mut Hostage, eng: &mut dyn EngineApi, ent: u16, target: u16, loc: [f32; 3]) {
    let Some(nav) = h.nav.as_deref_mut() else {
        return;
    };
    let Some(me) = eng.ent(ent).map(|v| (v.origin, v.flags)) else {
        return;
    };
    let (origin, flags) = me;
    let on_ground = flags & FL_ONGROUND != 0;
    let vec_ang = [0.0, vector_angles(sub(loc, origin))[1], 0.0];
    let [fwd, _right, _up] = gs_bsp::mathlib::angle_vectors(vec_ang);

    // The original keeps both lengths, the distance and the speed in registers: only the point it
    // walks to and the velocity are rounded.
    let step_size = f64::from(nav.step_size);
    let flat_step = length_2d_f64(fwd.map(|c| f64::from(c) * step_size));
    let to_loc = length_2d_f64(unrounded(loc, origin));
    let fl_dist = if flat_step <= to_loc {
        flat_step
    } else {
        to_loc
    };
    let mut big_dest =
        [0, 1, 2].map(|i| (f64::from(origin[i]) + f64::from(fwd[i]) * fl_dist) as f32);
    let fwd_move = nav.path_traversable(eng, origin, &mut big_dest, false);
    if fwd_move == PathTraversAble::Empty {
        return;
    }

    let mut speed = 250.0_f64;
    let Some(lead) = eng.ent(target).map(|v| (v.origin, v.mins)) else {
        return;
    };
    // Even the differences and the leader's feet stay unrounded in the registers.
    let lead_dest = [
        f64::from(lead.0[0]),
        f64::from(lead.0[1]),
        f64::from(lead.0[2]) + f64::from(lead.1[2]),
    ];
    if on_ground {
        let to = [0, 1, 2].map(|i| lead_dest[i] - f64::from(origin[i]));
        speed = length_f64(to);
        if speed >= 110.0 {
            speed = if speed >= 250.0 { 400.0 } else { 300.0 };
        }
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.velocity[0] = (f64::from(fwd[0]) * speed) as f32;
        v.velocity[1] = (f64::from(fwd[1]) * speed) as f32;
        if fwd_move == PathTraversAble::StepJumpable && on_ground {
            v.velocity[2] = 270.0;
        }
    }
}

/// The queue's go-ahead: the path to the leader, from the leader's ground point (or the
/// trace down from it when it is in the air). A found path replaces the hostage's path.
pub(crate) fn nav_ready(
    hostages: &mut BTreeMap<u16, Hostage>,
    node_value: &mut i32,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let time = eng.time();
    let Some(h) = hostages.get_mut(&ent) else {
        return;
    };
    let Some(leader) = h.target else {
        return;
    };
    let Some(lead) = eng.ent(leader).map(|v| (v.origin, v.flags, v.mins)) else {
        return;
    };
    let (lead_origin, lead_flags, lead_mins) = lead;
    let mut vec_dest = lead_origin;
    if lead_flags & FL_ONGROUND == 0 {
        let drop = [vec_dest[0], vec_dest[1], vec_dest[2] - 300.0];
        let tr = eng.trace_hull(vec_dest, drop, IGNORE_MONSTERS, HUMAN_HULL, Some(leader));
        if tr.start_solid || tr.fraction == 1.0 {
            return;
        }
        vec_dest = tr.end_pos;
    }
    vec_dest[2] += lead_mins[2];
    let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
    let Some(nav) = h.nav.as_deref_mut() else {
        return;
    };
    nav.set_target_ent(Some(leader));
    let node = nav.find_path(eng, origin, vec_dest, 40.0, true, node_value);
    if node == NODE_INVALID_EMPTY {
        if !h.has_path {
            h.path_check_interval += 0.1;
            if h.path_check_interval >= 0.5 {
                h.path_check_interval = 0.5;
            }
        }
    } else {
        h.has_path = true;
        h.target_node = NODE_INVALID_EMPTY;
        h.path_acquired = time;
        h.path_check_interval = 0.5;
        let mut buf = [[0.0_f32; 3]; MAX_NODES];
        let count = nav.setup_path_nodes(node, &mut buf);
        h.path_nodes.clear();
        h.path_nodes.extend_from_slice(&buf[..count]);
    }
}

/// Pushes the hostage away from the walls around it, with a random sideways nudge. Two
/// RANDOM_FLOATs, y first, then x: `Vector(RANDOM_FLOAT, RANDOM_FLOAT, 0)` takes its arguments
/// right to left in the i386 GCC build, which the PLAY_GAMEDLL side spells out (y, then x) to match
/// the original demos.
fn wiggle(h: &mut Hostage, eng: &mut dyn EngineApi, ent: u16) {
    let Some(origin) = eng.ent(ent).map(|v| v.origin) else {
        return;
    };
    let Some(nav) = h.nav.as_deref_mut() else {
        return;
    };
    let mut vec = [0.0_f32; 3];
    for dir in WIGGLE_DIRECTIONS {
        let mut dest = [origin[0] + dir[0], origin[1] + dir[1], origin[2] + dir[2]];
        if nav.path_traversable(eng, origin, &mut dest, true) == PathTraversAble::Empty {
            vec = sub(vec, dir);
        }
    }
    // The first draw is stored over the second call. The rest is rounded once, in the velocity.
    let y = eng.random_float(-3.0, 3.0) as f32;
    let x = eng.random_float(-3.0, 3.0);
    let [vx, vy, vz] = vec.map(f64::from);
    let push = direction([vx + x, vy + f64::from(y), vz]);
    if let Some(v) = eng.ent_mut(ent) {
        v.velocity = along(v.velocity, push, 100.0);
    }
}

/// A hostage that walks into a step lifts onto it, when the step is no higher than
/// m_flStepSize. An improved hostage does it when it touches the step.
pub(crate) fn pre_think(hostages: &mut BTreeMap<u16, Hostage>, eng: &mut dyn EngineApi, ent: u16) {
    let Some(h) = hostages.get_mut(&ent).filter(|h| h.improv.is_none()) else {
        return;
    };
    let Some(step) = h.nav.as_ref().map(|nav| nav.step_size) else {
        return;
    };
    let Some(v) = eng
        .ent(ent)
        .map(|v| (v.origin, v.flags, v.velocity, v.gravity))
    else {
        return;
    };
    let (origin, flags, velocity, gravity) = v;
    if flags & FL_ONGROUND == 0 || length_2d_f64(velocity) < 1.0 {
        return;
    }
    let frametime = eng.frametime();
    let heading = velocity.map(f64::from);
    let mut dest = along(origin, heading, frametime.into());
    dest[2] = origin[2];
    let tr = eng.trace_monster_hull(ent, origin, dest, DONT_IGNORE_MONSTERS, Some(ent));
    if tr.start_solid || tr.fraction == 1.0 || tr.plane_normal[2] > MAX_UNIT_Z_SLOPE {
        return;
    }
    let orig_dist = length_2d_f64(unrounded(tr.end_pos, origin)) as f32;

    let mut src = origin;
    src[2] += step;
    // The 0.1 is a float.
    let mut dest = along(src, direction(heading), 0.1_f32.into());
    dest[2] = src[2];
    let tr = eng.trace_monster_hull(ent, src, dest, DONT_IGNORE_MONSTERS, Some(ent));
    if tr.start_solid {
        return;
    }
    let src = tr.end_pos;
    let mut dest = tr.end_pos;
    dest[2] -= step;
    let tr = eng.trace_monster_hull(ent, src, dest, DONT_IGNORE_MONSTERS, Some(ent));
    if tr.plane_normal[2] < MAX_UNIT_Z_SLOPE {
        return;
    }
    // Only the first distance was stored to a float, over the traces.
    let raised_dist = length_2d_f64(unrounded(tr.end_pos, origin));
    if raised_dist > f64::from(orig_dist) {
        let mut new_origin = origin;
        new_origin[2] = tr.end_pos[2];
        eng.set_origin(ent, new_origin);
        let sv_gravity = eng.cvar_get_float(CvarRef::Name("sv_gravity"));
        if let Some(v) = eng.ent_mut(ent) {
            let [gravity, sv_gravity, time] = [gravity, sv_gravity, frametime].map(f64::from);
            v.velocity[2] = (gravity * sv_gravity * time + f64::from(v.velocity[2])) as f32;
        }
    }
}

/// The hostage goes back to where it spawned, alive and not following, for a new round. Its follow
/// state is kept, as the original keeps m_State.
pub(crate) fn reposition(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(h) = state.hostages.get_mut(&ent) else {
        return;
    };
    if let Some(v) = eng.ent_mut(ent) {
        v.health = v.max_health;
        v.movetype = MOVETYPE_STEP;
        v.solid = SOLID_SLIDEBOX;
        v.takedamage = DAMAGE_YES;
        v.deadflag = crate::consts::DEAD_NO;
        v.velocity = [0.0; 3];
        v.angles = h.start_angles;
        v.effects &= !EF_NODRAW;
    }
    h.target = None;
    h.touched = false;
    h.rescue_me = false;
    h.next_radar = 0.0;
    h.old_pos = [9999.0; 3];
    h.has_path = false;
    h.target_node = NODE_INVALID_EMPTY;
    h.last_path_check = -1.0;
    h.path_acquired = -1.0;
    h.path_check_interval = 0.1;
    let start = h.start_origin;
    eng.set_origin(ent, start);
    eng.set_size(ent, VEC_HOSTAGE_HULL_MIN, VEC_HOSTAGE_HULL_MAX);
    eng.drop_to_floor(ent);
    set_activity(hooks, eng, h, ent, ACT_IDLE);
    h.think = Think::Idle;
    let time = eng.time();
    let think = crate::plus(time, eng.random_float(0.1, 0.2));
    set_nextthink(eng, ent, think);
    h.next_full_think = crate::plus(time, eng.random_float(0.1, 0.2));
}

/// The money the round end pays out for the hostages still in the field. Each live hostage adds
/// RR_TOOK_HOSTAGE, up to HOSTAGE_MONEY_CAP, and every hostage is repositioned, except those after
/// the cap. A dead hostage is revived to DEAD_RESPAWNABLE.
pub(crate) fn round_end_money(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
) -> i32 {
    let mut acct = 0;
    let ents: Vec<u16> = state.hostages.keys().copied().collect();
    for ent in ents {
        if acct >= HOSTAGE_MONEY_CAP {
            break;
        }
        let solid = eng.ent(ent).map_or(SOLID_NOT, |v| v.solid);
        if solid != SOLID_NOT {
            acct += RR_TOOK_HOSTAGE;
            if let Some(v) = eng.ent_mut(ent) {
                if v.deadflag == DEAD_DEAD {
                    v.deadflag = DEAD_RESPAWNABLE as u8;
                }
            }
        }
        reposition(hooks, state, eng, ent);
    }
    acct
}

/// A CT uses a hostage to start or stop its following. The first use after the one-second gap
/// changes the state; the CT who takes a hostage gets its money once (GiveCTTouchBonus), and a
/// use by a Terrorist does nothing but the CT-only hint, which a CT never sees. An improved
/// hostage changes to the CT who uses it, and stops only for the one it follows.
pub(crate) fn hostage_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: u16,
) {
    let own = actors.players.contains_key(&activator);
    if !crate::questions::is_player(actors.hooks, eng, activator, own) || !own {
        return;
    }
    // CHostage::IsAlive by deadflag, as CBaseMonster's.
    let alive = !eng.ent(ent).is_some_and(|v| v.deadflag == DEAD_DEAD);
    if !crate::questions::is_alive(actors.hooks, eng, ent, alive) {
        return;
    }
    let Some(player) = actors.players.get_mut(&activator) else {
        return;
    };
    if player.team != Some(Team::CounterTerrorist) {
        if player.display_history & DHF_HOSTAGE_CTMOVE == 0 {
            player.display_history |= DHF_HOSTAGE_CTMOVE;
            hint_message_ex(
                actors.hooks,
                eng,
                activator,
                player,
                NOT_CT_HINT,
                HINT_DURATION,
                false,
                true,
            );
        }
        return;
    }
    let time = eng.time();
    let Some(h) = state.hostages.get_mut(&ent) else {
        return;
    };
    if time < h.next_change {
        return;
    }
    h.next_change = time + 1.0;
    let follows = improv::with(state, actors, eng, ent, |it| it.on_use(activator));
    let follows = follows.unwrap_or_else(|| {
        let Some(h) = state.hostages.get_mut(&ent) else {
            return false;
        };
        h.path_acquired = time;
        if h.target != Some(activator) {
            h.follow = true;
            h.target = Some(activator);
        } else if h.follow {
            h.follow = false;
            h.target = None;
        } else {
            h.follow = true;
        }
        if h.follow {
            play_follow_rescue_sound(eng, ent);
        }
        h.follow
    });
    if follows {
        let news = News::HostageUsed { player: activator };
        crate::bots::tell(state, actors, eng, news);
    }
    let Some(h) = state.hostages.get_mut(&ent) else {
        return;
    };
    give_ct_touch_bonus(h, actors, eng, activator);
    hostage_used(actors.hooks, player_mut(actors, activator), eng, activator);
}

/// The player of an activator that `hostage_use` has checked is a player.
fn player_mut<'a>(actors: &'a mut Actors<'_>, ent: u16) -> &'a mut Player {
    actors
        .players
        .get_mut(&ent)
        .expect("hostage_use checked the activator is a player")
}

fn play_follow_rescue_sound(eng: &mut dyn EngineApi, ent: u16) {
    let i = eng.random_long(0, 4) as usize;
    eng.emit_sound(
        ent,
        CHAN_VOICE,
        FOLLOW_SOUNDS[i],
        VOL_NORM,
        ATTN_NORM,
        0,
        PITCH_NORM,
    );
}

/// The CT who takes a hostage gets RR_TOOK_HOSTAGE once for it, and the CTs' team account
/// RR_TOOK_HOSTAGE_ACC, and the Touched_A_Hostage line is logged with the team always CT.
fn give_ct_touch_bonus(h: &mut Hostage, actors: &mut Actors<'_>, eng: &mut dyn EngineApi, ct: u16) {
    if h.touched {
        return;
    }
    h.touched = true;
    actors.rules.account_ct += RR_TOOK_HOSTAGE_ACC;
    if let Some(player) = actors.players.get_mut(&ct) {
        add_account(
            player,
            eng,
            actors.ids,
            ct,
            RR_TOOK_HOSTAGE,
            crate::player::money::RewardType::HostageTook,
            true,
            actors.hooks,
        );
        let name = player.netname.clone();
        crate::log_triggered(eng, ct, &name, "CT", "Touched_A_Hostage");
    }
}

/// The first use of a hostage shows the hint of the player's team, once.
fn hostage_used(
    hooks: &gs_hooks::CombatHooks,
    player: &mut Player,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    if player.display_history & DHF_HOSTAGE_USED != 0 {
        return;
    }
    match player.team {
        Some(Team::Terrorist) => {
            hint_message(hooks, eng, ent, player, "#Hint_use_hostage_to_stop_him");
        }
        Some(Team::CounterTerrorist) => {
            hint_message(
                hooks,
                eng,
                ent,
                player,
                "#Hint_lead_hostage_to_rescue_point",
            );
        }
        _ => {}
    }
    player.display_history |= DHF_HOSTAGE_USED;
}

/// A player in the zone gets the rescue signal, and a hostage in it is to be rescued.
pub(crate) fn rescue_zone_touch(
    state: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    hooks: &gs_hooks::CombatHooks,
    other: u16,
) {
    let own = players.contains_key(&other)
        && eng
            .ent(other)
            .is_some_and(|v| v.flags & crate::consts::FL_SPECTATOR == 0);
    let player = crate::questions::is_player(hooks, eng, other, own);
    if let Some(player) = players.get_mut(&other).filter(|_| player) {
        player.signals.signal(crate::player::signals::SIGNAL_RESCUE);
    }
    let is_hostage = eng
        .ent(other)
        .is_some_and(|v| v.classname == "hostage_entity");
    if is_hostage {
        if let Some(h) = state.hostages.get_mut(&other) {
            h.rescue_me = true;
        }
    }
}

/// A CT pushes a hostage aside, and a hostage pushes another, with 50 units of velocity in the
/// direction between them. Anything else does nothing. An improved hostage feels everything.
pub(crate) fn touch(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    other: u16,
) {
    let Some(h) = state.hostages.get(&ent) else {
        return;
    };
    if h.improv.is_some() {
        improv::with(state, actors, eng, ent, |it| it.on_touch(other));
        return;
    }
    let own = actors.players.contains_key(&other);
    if crate::questions::is_player(actors.hooks, eng, other, own) && own {
        if actors.players.get(&other).and_then(|p| p.team) != Some(Team::CounterTerrorist) {
            return;
        }
    } else if eng
        .ent(other)
        .is_none_or(|v| v.classname != "hostage_entity")
    {
        return;
    }
    let (Some(a), Some(b)) = (
        eng.ent(ent).map(|v| v.origin),
        eng.ent(other).map(|v| v.origin),
    ) else {
        return;
    };
    // The original keeps the push in registers and rounds only the new velocity.
    let way = [a[0], a[1], 0.0];
    let way = unrounded(way, [b[0], b[1], 0.0]);
    // Vector2D::Normalize leaves a zero vector, so there is no push in z either.
    if way != [0.0; 3] {
        if let Some(v) = eng.ent_mut(ent) {
            let [x, y, _] = pushed(v.velocity, way, 50.0);
            (v.velocity[0], v.velocity[1]) = (x, y);
        }
    }
}

/// `mp_hostage_hurtable`: 0 lets nobody hurt a hostage, 2 only the CTs, 3 only the Terrorists.
pub(crate) fn can_take_damage(actors: &Actors<'_>, eng: &mut dyn EngineApi, attacker: u16) -> bool {
    let by = |eng: &mut dyn EngineApi, team| {
        asked_player(eng, actors, attacker)
            && actors.players.get(&attacker).and_then(|p| p.team) == Some(team)
    };
    match eng.cvar_get_float(CvarRef::Handle(actors.rules.cvars.hostage_hurtable)) as i32 {
        0 => false,
        2 => by(eng, Team::CounterTerrorist),
        3 => by(eng, Team::Terrorist),
        _ => true,
    }
}

/// `m_LastHitGroup` of a hostage, which CBaseMonster::TraceAttack keeps for the damage to come.
pub(crate) fn set_last_hit_group(state: &mut GameState, ent: u16, hitgroup: i32) {
    if let Some(h) = state.hostages.get_mut(&ent) {
        h.last_hit_group = hitgroup;
    }
}

/// The body region scales the damage: a head takes 2.5 times, the legs 0.6 times.
pub(crate) fn get_modified_damage(damage: f32, hitgroup: i32) -> f32 {
    let d = f64::from(damage);
    let scaled = match hitgroup {
        0 | 3 => d * 1.75,
        HITGROUP_HEAD => d * 2.5,
        HITGROUP_CHEST => d * 1.5,
        HITGROUP_LEFTARM | HITGROUP_RIGHTARM => d * 0.75,
        HITGROUP_LEFTLEG | HITGROUP_RIGHTLEG => d * 0.6,
        _ => d * 1.5,
    };
    scaled as f32
}

/// The hostage loses the modified damage. A living hostage flinches, and a CT attacker pays
/// for the hit and is told so. A killed hostage dies in the body region's pose, the Terrorist
/// attacker is charged and punished, the round win is checked, and the body is removed three
/// seconds later. Returns true only for a hit a living hostage takes from a player.
pub(crate) fn take_damage(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    attacker: u16,
    damage: f32,
) -> bool {
    if !can_take_damage(actors, eng, attacker) {
        return false;
    }
    let Some(hit_group) = state.hostages.get(&ent).map(|h| h.last_hit_group) else {
        return false;
    };
    let time = eng.time();
    let health = eng.ent(ent).map_or(0.0, |v| v.health);
    let mut actual = get_modified_damage(damage, hit_group);
    if actual > health {
        actual = health;
    }
    let health = health - actual;
    if let Some(v) = eng.ent_mut(ent) {
        v.health = health;
    }
    // CHostage::TakeDamage notifies its own improv even without a player attacker.
    let _ = improv::with(state, actors, eng, ent, |it| it.on_injury());
    let Some(h) = state.hostages.get(&ent) else {
        return false;
    };
    play_pain_sound(eng, h, ent);

    let own = actors.players.contains_key(&attacker);
    let pattacker =
        (crate::questions::is_player(actors.hooks, eng, attacker, own) && own).then_some(attacker);
    let ids = actors.ids;
    if health > 0.0 {
        if let Some(h) = state.hostages.get_mut(&ent) {
            h.flinch_time = time + 0.75;
        }
        set_flinch_activity(state, actors, eng, ent);
        if let Some(ct) = pattacker {
            if let Some(player) = actors.players.get_mut(&ct) {
                add_account(
                    player,
                    eng,
                    ids,
                    ct,
                    -20 * (actual as i32),
                    crate::player::money::RewardType::HostageDamaged,
                    true,
                    actors.hooks,
                );
                client_print(eng, ids, ct, HUD_PRINTCENTER, INJURED_MSG);
                if player.display_history & DHF_HOSTAGE_INJURED == 0 {
                    hint_message(actors.hooks, eng, ct, player, INJURED_HINT);
                    player.display_history |= DHF_HOSTAGE_INJURED;
                }
            }
            crate::bots::tell(
                state,
                actors,
                eng,
                News::HostageDamaged {
                    hostage: ent,
                    attacker: ct,
                },
            );
            return true;
        }
        return false;
    }

    if let Some(v) = eng.ent_mut(ent) {
        v.health = 0.0;
        v.movetype = MOVETYPE_TOSS;
        v.flags &= !FL_ONGROUND;
    }
    set_death_activity(state, actors, eng, ent);
    if let Some(killer) = pattacker {
        if let Some(player) = actors.players.get_mut(&killer) {
            add_account(
                player,
                eng,
                ids,
                killer,
                20 * (-25 - actual as i32),
                crate::player::money::RewardType::HostageKilled,
                true,
                actors.hooks,
            );
        }
        announce_death(actors, eng, killer, ent);
        actors.rules.hostage_died(eng);
        apply_hostage_penalty(actors, eng, killer);
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.takedamage = DAMAGE_NO;
        v.deadflag = DEAD_DEAD;
        v.solid = SOLID_NOT;
    }
    // CBotManager tells every bot before it broadcasts EVENT_HOSTAGE_KILLED to improved hostages.
    crate::bots::tell(
        state,
        actors,
        eng,
        News::HostageKilled {
            hostage: ent,
            attacker: pattacker,
        },
    );
    death_event(state, actors, eng, ent, false);
    let _ = improv::with(state, actors, eng, ent, |it| {
        it.chatter(improv::Chatter::DeathCry, true)
    });
    if actors.rules.is_multiplayer() {
        actors
            .rules
            .check_win_conditions(eng, actors.ids, actors.players, actors.hooks);
    } else {
        crate::multiplay::check_training_win_conditions(state, actors, eng);
    }
    let Some(h) = state.hostages.get_mut(&ent) else {
        return false;
    };
    if actors.rules.restart_round_time == 0.0 {
        send_event_msg(actors, eng, h.index);
    }
    set_nextthink(eng, ent, time + 3.0);
    h.think = Think::Remove;
    false
}

/// A head shot plays one of the two headshot sounds, picked at random.
fn play_pain_sound(eng: &mut dyn EngineApi, h: &Hostage, ent: u16) {
    if h.last_hit_group != HITGROUP_HEAD {
        return;
    }
    let sample = match eng.random_long(0, 1) {
        0 => "player/headshot1.wav",
        _ => "player/headshot2.wav",
    };
    eng.emit_sound(ent, CHAN_VOICE, sample, VOL_NORM, ATTN_NORM, 0, PITCH_NORM);
}

fn set_flinch_activity(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let flinch = improv::with(state, actors, eng, ent, |it| it.flinch(ACT_SMALL_FLINCH));
    if let (None, Some(h)) = (flinch, state.hostages.get_mut(&ent)) {
        set_activity(actors.hooks, eng, h, ent, ACT_SMALL_FLINCH);
    }
}

pub(crate) fn restart_round(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
) {
    let mut last = 0;
    for _ in 0..improv::MAX_HOSTAGES {
        let Some((&ent, _)) = state.hostages.range(last + 1..).next() else {
            return;
        };
        improv::with(state, actors, eng, ent, |it| it.on_reset());
        last = ent;
    }
}

/// With `hostage_ai_enable` the body has a pose of its own for the head, the chest and the
/// stomach, and one for a death in a crouch. Without it, the head and the generic hit fall back, and
/// the chest and the right arm fall forward on the spot; the stomach and right leg fall forward
/// and the left arm and leg backwards. A region with no pose keeps the standing activity.
fn set_death_activity(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let has_died = improv::with(state, actors, eng, ent, |it| it.crouch_die());
    let Some(h) = state
        .hostages
        .get_mut(&ent)
        .filter(|_| has_died != Some(true))
    else {
        return;
    };
    let ai = CvarRef::Handle(actors.rules.cvars.hostage_ai_enable);
    let is_ai = eng.cvar_get_float(ai) != 0.0;
    let act = match h.last_hit_group {
        HITGROUP_HEAD => ACT_DIE_HEADSHOT,
        HITGROUP_CHEST if is_ai => animate::ACT_DIE_CHESTSHOT,
        HITGROUP_STOMACH if is_ai => animate::ACT_DIE_GUTSHOT,
        0 | HITGROUP_LEFTARM | HITGROUP_RIGHTARM | HITGROUP_LEFTLEG | HITGROUP_RIGHTLEG
            if is_ai =>
        {
            ACT_DIESIMPLE
        }
        0 => ACT_DIE_HEADSHOT,
        HITGROUP_CHEST | HITGROUP_RIGHTARM => ACT_DIESIMPLE,
        HITGROUP_STOMACH | HITGROUP_RIGHTLEG => ACT_DIEFORWARD,
        HITGROUP_LEFTARM | HITGROUP_LEFTLEG => ACT_DIEBACKWARD,
        _ => return,
    };
    set_activity(actors.hooks, eng, h, ent, act);
}

/// The killer sees the centre message and the lost-money hint once, the Killed_A_Hostage line
/// is logged with the killer's team, and the director sees the kill.
fn announce_death(actors: &mut Actors<'_>, eng: &mut dyn EngineApi, killer: u16, ent: u16) {
    let ids = actors.ids;
    if let Some(player) = actors.players.get_mut(&killer) {
        client_print(eng, ids, killer, HUD_PRINTCENTER, KILLED_MSG);
        if player.display_history & DHF_HOSTAGE_KILLED == 0 {
            hint_message(actors.hooks, eng, killer, player, KILLED_HINT);
            player.display_history |= DHF_HOSTAGE_KILLED;
        }
        let who = crate::log_player(eng, killer, player);
        crate::util_log_printf(eng, format!("\"{who}\" triggered \"Killed_A_Hostage\"\n"));
    }
    director_event(eng, killer, ent);
}

/// A Terrorist who kills hostages is counted: at mp_hostagepenalty kills it gets the hint, and
/// past it the server kicks it. Nothing when the cvar is 0.
fn apply_hostage_penalty(actors: &mut Actors<'_>, eng: &mut dyn EngineApi, killer: u16) {
    let Some(player) = actors.players.get_mut(&killer) else {
        return;
    };
    if player.team != Some(Team::Terrorist) {
        return;
    }
    let penalty = eng.cvar_get_float(CvarRef::Name("mp_hostagepenalty")) as i32;
    if penalty == 0 {
        return;
    }
    let before = player.hostages_killed;
    player.hostages_killed += 1;
    if before == penalty {
        hint_message_ex(
            actors.hooks,
            eng,
            killer,
            player,
            PENALTY_HINT,
            HINT_DURATION,
            true,
            false,
        );
    } else if player.hostages_killed >= penalty {
        let userid = eng.player_userid(killer);
        eng.server_command(&format!(
            "kick #{userid} \"For killing too many hostages\"\n"
        ));
    }
}

/// Every living CT that is not dormant gets the hostage's place: the zero byte, the index and
/// the origin in 1/8 units.
fn send_position_msg(actors: &Actors<'_>, eng: &mut dyn EngineApi, index: i32, origin: [f32; 3]) {
    let mut body = vec![HOSTAGE_POS_BYTE, index as u8];
    for c in origin {
        body.extend_from_slice(&coord(c));
    }
    for ct in living_cts(actors, eng) {
        eng.message(MsgDest::One(ct), actors.ids.get(Msg::HostagePos), &body);
    }
}

/// The client entering its HUD gets every currently existing hostage as a HostagePos message,
/// then the icon of their number.
pub(crate) fn send_all_positions(
    state: &GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &Rules,
    player: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    for (&ent, hostage) in &state.hostages {
        let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
        let mut body = vec![1, hostage.index as u8];
        for c in origin {
            body.extend_from_slice(&coord(c));
        }
        eng.message(MsgDest::One(player), ids.get(Msg::HostagePos), &body);
    }
    if let Some(body) = icon_body(hooks, eng, rules) {
        eng.message(MsgDest::One(player), ids.get(Msg::Scenario), &body);
    }
}

/// The Scenario message with the number of living hostages, up to the 4 that the HUD has icons
/// for, or nothing without mp_show_scenarioicon. The caller sends it to the player.
fn icon_body(
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    rules: &Rules,
) -> Option<Vec<u8>> {
    if eng.cvar_get_float(CvarRef::Handle(rules.cvars.show_scenarioicon)) == 0.0 {
        return None;
    }
    let (mut count, mut last) = (0, None);
    while let Some(ent) = eng.find_entity_by_string(last, EntField::ClassName, "hostage_entity") {
        last = Some(ent);
        // CBaseMonster::IsAlive.
        let alive = eng.ent(ent).is_some_and(|v| v.deadflag != DEAD_DEAD);
        count += u8::from(crate::questions::is_alive(hooks, eng, ent, alive));
    }
    let mut body = vec![u8::from(count != 0)];
    if count != 0 {
        body.extend_from_slice(b"hostage");
        body.extend_from_slice(&[b'0' + count.min(4), 0, 0]);
    }
    Some(body)
}

/// Every living CT that is not dormant hears that the hostage with `index` was rescued or killed,
/// and every living player gets the new number of hostages.
fn send_event_msg(actors: &Actors<'_>, eng: &mut dyn EngineApi, index: i32) {
    for (&ent, player) in actors.players.iter() {
        let own = eng
            .ent(ent)
            .is_some_and(|v| v.flags & crate::consts::FL_SPECTATOR == 0);
        if !crate::questions::is_player(actors.hooks, eng, ent, own) {
            continue;
        }
        let alive = eng.ent(ent).is_some_and(|v| {
            v.deadflag == crate::consts::DEAD_NO
                && v.flags & (crate::FL_DORMANT | crate::consts::FL_SPECTATOR) == 0
        });
        if !alive {
            continue;
        }
        let (to, ids) = (MsgDest::One(ent), actors.ids);
        if player.team == Some(Team::CounterTerrorist) {
            eng.message(to, ids.get(Msg::HostageK), &[index as u8]);
        }
        // Counted for each player, as SendHostageIcons does.
        if let Some(body) = icon_body(actors.hooks, eng, actors.rules) {
            eng.message(to, ids.get(Msg::Scenario), &body);
        }
    }
}

/// The players the hostage messages go to: the living CTs that are not dormant, in edict order.
fn living_cts(actors: &Actors<'_>, eng: &mut dyn EngineApi) -> Vec<u16> {
    let mut found = Vec::new();
    for (&ent, p) in actors.players.iter() {
        let own = eng
            .ent(ent)
            .is_some_and(|v| v.flags & crate::consts::FL_SPECTATOR == 0);
        if !crate::questions::is_player(actors.hooks, eng, ent, own) {
            continue;
        }
        let lives = eng.ent(ent).is_some_and(|v| {
            v.deadflag == crate::consts::DEAD_NO && v.flags & crate::FL_DORMANT == 0
        });
        if lives && p.team == Some(Team::CounterTerrorist) {
            found.push(ent);
        }
    }
    found
}

/// The director's event of a hostage's rescue or kill: the actor's and the hostage's edicts.
fn director_event(eng: &mut dyn EngineApi, actor: u16, hostage: u16) {
    let mut body = vec![9, death::DRC_CMD_EVENT];
    body.extend_from_slice(&(actor as i16).to_le_bytes());
    body.extend_from_slice(&(hostage as i16).to_le_bytes());
    body.extend_from_slice(&DIRECTOR_EVENT_FRAME.to_le_bytes());
    eng.message(MsgDest::Spec, death::SVC_DIRECTOR, &body);
}
