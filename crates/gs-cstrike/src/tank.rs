//! The func_tank family: the gun, laser, rocket and mortar turrets, and func_tankcontrols, the
//! brush a player uses to steer one with their view.

use crate::questions;
use gs_bsp::mathlib::vector_angles;
use gs_bsp::x87::F80;
use gs_proto::text::Text as _;
use std::collections::BTreeMap;

use gs_hooks::surface::{AlertType, EngineApi, EntField, MsgDest, TraceResult};

use crate::actors::Actors;
use crate::combat::buckshot::{
    buckshot_damage, bullet_line, circular_spread, tracer_due, Cone, MAX_SHOTS, TE_TRACER,
};
use crate::combat::bullets::Bullet;
use crate::combat::multidamage;
use crate::combat::trace_attack::{self, Hit};
use crate::consts::{
    ATTN_NORM, CHAN_STATIC, CONTENTS_WATER, DMG_ALWAYSGIB, DMG_BULLET, DMG_CLUB, DMG_NEVERGIB,
    EF_NODRAW, IN_ATTACK, MOVETYPE_NONE, MOVETYPE_PUSH, PITCH_NORM, RENDER_TRANS_ADD, SND_STOP,
    SOLID_BSP, SOLID_TRIGGER, SVC_TEMPENTITY,
};
use crate::decal::coord;
use crate::entity::{EntRef, GameState};
use crate::entvars::{atof, atoi};
use crate::factory::Keys;
use crate::kind::{should_toggle, Kind, UseType};
use crate::multiplay::Rules;
use crate::pathtrack::{along, unrounded};
use crate::player::{body_target, Player, HIDEHUD_WEAPONS};
use crate::toggle::{length, length_f64};
use crate::tracktrain::angle_distance;
use crate::trigger::last_value;
use crate::weapons::base::{self, since};
use crate::{laser, sprite};

/// SF_TANK_ACTIVE.
const SF_TANK_ACTIVE: i32 = 1 << 0;
/// SF_TANK_LINEOFSIGHT.
const SF_TANK_LINEOFSIGHT: i32 = 1 << 4;
/// SF_TANK_CANCONTROL.
const SF_TANK_CANCONTROL: i32 = 1 << 5;
/// SF_TANK_SOUNDON.
const SF_TANK_SOUNDON: i32 = 1 << 15;
/// m_TankSpread: the cone of each `firespread`.
const TANK_SPREAD: [f32; 5] = [0.0, 0.025, 0.05, 0.1, 0.25];
/// MAX_FIRING_SPREADS.
const MAX_FIRING_SPREADS: i32 = 5;
/// LOUD_GUN_VOLUME.
const LOUD_GUN_VOLUME: i32 = 1000;
/// TE_BUBBLETRAIL.
const TE_BUBBLETRAIL: u8 = 114;
/// kRenderTransAlpha.
const K_RENDER_TRANS_ALPHA: i32 = 4;
/// kRenderFxNoDissipation.
const K_RENDER_FX_NO_DISSIPATION: i32 = 14;
/// gSkillData.monDmg9MM, monDmgMP5 and monDmg12MM.
const MON_DMG_9MM: f32 = 5.0;
const MON_DMG_MP5: f32 = 3.0;
const MON_DMG_12MM: f32 = 8.0;
/// gSkillData.plrDmgMP5, plrDmg357 and plrDmgBuckshot as multiplayer loads them. The buckshot's 20
/// is also written into its formula.
const PLR_DMG_MP5: f32 = 12.0;
const PLR_DMG_357: f32 = 40.0;
const PLR_DMG_BUCKSHOT: i32 = 20;

/// The class of a tank: its Fire.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TankKind {
    /// func_tank, CFuncTankGun.
    #[default]
    Gun,
    /// func_tanklaser, CFuncTankLaser.
    Laser,
    /// func_tankrocket, CFuncTankRocket.
    Rocket,
    /// func_tankmortar, CFuncTankMortar.
    Mortar,
}

/// The CFuncTank fields, and the CFuncTankLaser ones.
#[derive(Clone, Debug, Default)]
pub(crate) struct Tank {
    kind: TankKind,
    yaw_center: f32,
    yaw_rate: f32,
    yaw_range: f32,
    yaw_tolerance: f32,
    pitch_center: f32,
    pitch_rate: f32,
    pitch_range: f32,
    pitch_tolerance: f32,
    fire_last: f32,
    fire_rate: f32,
    last_sight_time: f32,
    persist: f32,
    min_range: f32,
    max_range: f32,
    barrel: [f32; 3],
    sprite_scale: f32,
    smoke: Option<String>,
    flash: Option<String>,
    bullet_type: i32,
    bullet_damage: i32,
    spread: i32,
    master: Option<String>,
    sight_origin: [f32; 3],
    controller: Option<u16>,
    next_attack: f32,
    controller_use_pos: [f32; 3],
    laser: Option<u16>,
    laser_time: f32,
}

/// The CFuncTankControls field m_pTank.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct TankControls {
    tank: Option<u16>,
}

/// The value of class key `class` when it is the last of `class` and the entvar `entvar` that the
/// same field takes. DispatchKeyValue hands a key to EntvarsKeyvalue first, which matches the
/// entvar name without case, so a later entvar key overwrites the class key.
pub(crate) fn class_key<'a>(keys: &'a Keys, class: &str, entvar: &str) -> Option<&'a str> {
    let (k, v) = keys
        .iter()
        .rev()
        .find(|(k, _)| k == class || k.eq_ignore_ascii_case(entvar))?;
    (k == class).then_some(v.as_str())
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// The vectors of the angles with the pitch negated.
fn aim_vectors(a: [f32; 3]) -> [[f32; 3]; 3] {
    crate::make_vectors([-a[0], a[1], a[2]])
}

/// The m_TankSpread row of `spread`. This no-spread fallback is a deliberate divergence: the
/// original reads past the array for 5 and for a negative spread.
fn spread_of(spread: i32) -> f32 {
    usize::try_from(spread)
        .ok()
        .and_then(|i| TANK_SPREAD.get(i))
        .copied()
        .unwrap_or(0.0)
}

fn spawnflags(eng: &dyn EngineApi, ent: u16) -> i32 {
    eng.ent(ent).map_or(0, |v| v.spawnflags)
}

fn is_active(eng: &dyn EngineApi, ent: u16) -> bool {
    spawnflags(eng, ent) & SF_TANK_ACTIVE != 0
}

fn alert(eng: &mut dyn EngineApi, atype: AlertType, text: &str) {
    eng.alert_message(atype, &text.raw());
}

fn tank_keys(tank: &mut Tank, keys: &Keys) {
    let f = |name: &str| last_value(keys, name).map(atof);
    let s = |name: &str| last_value(keys, name).map(str::to_string);
    let i = |name: &str| last_value(keys, name).map(atoi);
    tank.yaw_rate = f("yawrate").unwrap_or(0.0);
    tank.yaw_range = f("yawrange").unwrap_or(0.0);
    tank.yaw_tolerance = f("yawtolerance").unwrap_or(0.0);
    tank.pitch_range = f("pitchrange").unwrap_or(0.0);
    tank.pitch_rate = f("pitchrate").unwrap_or(0.0);
    tank.pitch_tolerance = f("pitchtolerance").unwrap_or(0.0);
    tank.fire_rate = f("firerate").unwrap_or(0.0);
    tank.barrel = [
        f("barrel").unwrap_or(0.0),
        f("barrely").unwrap_or(0.0),
        f("barrelz").unwrap_or(0.0),
    ];
    tank.sprite_scale = f("spritescale").unwrap_or(0.0);
    tank.smoke = s("spritesmoke");
    tank.flash = s("spriteflash");
    tank.persist = f("persistence").unwrap_or(0.0);
    tank.bullet_type = i("bullet").unwrap_or(0);
    tank.bullet_damage = i("bullet_damage").unwrap_or(0);
    tank.spread = i("firespread").unwrap_or(0);
    tank.min_range = f("minRange").unwrap_or(0.0);
    tank.max_range = f("maxRange").unwrap_or(0.0);
    tank.master = s("master");
}

/// With the class keys, `rotatesound` is the entvar noise, and the laser's `laserentity` and
/// the mortar's `iMagnitude` are message and impulse.
fn tank_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
    kind: TankKind,
) -> bool {
    let mut tank = Tank {
        kind,
        ..Tank::default()
    };
    tank_keys(&mut tank, keys);
    if let Some(v) = eng.ent_mut(ent) {
        if let Some(s) = class_key(keys, "rotatesound", "noise") {
            v.noise = s.to_string();
        }
        if kind == TankKind::Laser {
            if let Some(s) = class_key(keys, "laserentity", "message") {
                v.message = s.to_string();
            }
        }
        if kind == TankKind::Mortar {
            if let Some(s) = class_key(keys, "iMagnitude", "impulse") {
                v.impulse = atoi(s);
            }
        }
    }
    if kind == TankKind::Rocket {
        // CFuncTankRocket::Precache: UTIL_PrecacheOther("rpg_rocket"). CS has no rpg_rocket, so
        // this makes no entity.
        crate::factory::create_named(eng, "rpg_rocket");
        alert(
            eng,
            AlertType::Console,
            "NULL Ent in UTIL_PrecacheOther classname `rpg_rocket`\n",
        );
    }
    if let Some(m) = &tank.smoke {
        eng.precache_model(m);
    }
    if let Some(m) = &tank.flash {
        eng.precache_model(m);
    }
    let Some(noise) = eng.ent(ent).map(|v| v.noise.clone()) else {
        return false;
    };
    if !noise.is_empty() {
        eng.precache_sound(&noise);
    }
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    v.movetype = MOVETYPE_PUSH;
    v.solid = SOLID_BSP;
    let model = v.model.clone();
    eng.set_model(ent, &model);
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    tank.yaw_center = v.angles[1];
    tank.pitch_center = v.angles[0];
    if v.spawnflags & SF_TANK_ACTIVE != 0 {
        v.nextthink = v.ltime + 1.0;
    }
    v.oldorigin = v.origin;
    tank.sight_origin = barrel_position(&tank, eng, ent).map(|c| c as f32);
    if tank.fire_rate <= 0.0 {
        tank.fire_rate = 1.0;
    }
    if tank.spread > MAX_FIRING_SPREADS {
        tank.spread = 0;
    }
    state.set_kind(ent, Kind::FuncTank);
    state.tanks.insert(ent, tank);
    true
}

/// func_tank.
pub(crate) fn func_tank_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    tank_spawn(state, eng, ent, keys, TankKind::Gun)
}

/// func_tanklaser.
pub(crate) fn func_tanklaser_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    tank_spawn(state, eng, ent, keys, TankKind::Laser)
}

/// func_tankrocket.
pub(crate) fn func_tankrocket_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    tank_spawn(state, eng, ent, keys, TankKind::Rocket)
}

/// func_tankmortar.
pub(crate) fn func_tankmortar_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    tank_spawn(state, eng, ent, keys, TankKind::Mortar)
}

/// It is unrounded: the range of the target is measured from here, and a shot starts at the floats.
fn barrel_position(tank: &Tank, eng: &dyn EngineApi, ent: u16) -> [f64; 3] {
    let Some(v) = eng.ent(ent) else {
        return [0.0; 3];
    };
    let axes = gs_bsp::mathlib::angle_vectors(v.angles);
    [0, 1, 2].map(|i| {
        let along = |k: usize| f64::from(axes[k][i]) * f64::from(tank.barrel[k]);
        along(0) + f64::from(v.origin[i]) + along(1) + along(2)
    })
}

/// The Activate of every laser tank, which ServerActivate runs. The other tanks have none.
pub(crate) fn server_activate(state: &mut GameState, eng: &mut dyn EngineApi) {
    let lasers: Vec<u16> = state
        .tanks
        .iter()
        .filter(|(_, t)| t.kind == TankKind::Laser)
        .map(|(&e, _)| e)
        .collect();
    for ent in lasers {
        match get_laser(state, eng, ent) {
            Some(l) => laser::turn_off(state, eng, l),
            None => {
                crate::fire::util_remove(state, eng, ent);
                alert(eng, AlertType::Error, "Laser tank with no env_laser!\n");
            }
        }
    }
}

/// The first env_laser named by the tank's message, kept once found.
fn get_laser(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) -> Option<u16> {
    let tank = state.tanks.get(&ent)?;
    if let Some(l) = tank.laser {
        if state.kind(l) == Some(Kind::EnvLaser) {
            return Some(l);
        }
    }
    let name = eng.ent(ent)?.message.clone();
    let mut found = eng.find_entity_by_string(None, EntField::TargetName, &name);
    while let Some(e) = found {
        if eng.ent(e).is_some_and(|v| v.classname == "env_laser") {
            break;
        }
        found = eng.find_entity_by_string(Some(e), EntField::TargetName, &name);
    }
    let found = found.filter(|&e| state.kind(e) == Some(Kind::EnvLaser));
    if let Some(t) = state.tanks.get_mut(&ent) {
        t.laser = found;
    }
    found
}

fn on_controls(state: &GameState, eng: &dyn EngineApi, ent: u16, test: u16) -> bool {
    if spawnflags(eng, ent) & SF_TANK_CANCONTROL == 0 {
        return false;
    }
    let (Some(tank), Some(v)) = (state.tanks.get(&ent), eng.ent(test)) else {
        return false;
    };
    length_f64(unrounded(tank.controller_use_pos, v.origin)) < 30.0
}

fn start_control(
    state: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    ent: u16,
    player: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let Some(tank) = state.tanks.get(&ent) else {
        return false;
    };
    if tank.controller.is_some() {
        return false;
    }
    if let Some(master) = tank.master.clone() {
        if !crate::toggle::master_triggered(state, players, eng, &master, Some(player)) {
            return false;
        }
    }
    alert(eng, AlertType::Console, "using TANK!\n");
    if let Some(t) = state.tanks.get_mut(&ent) {
        t.controller = Some(player);
    }
    let Some(p) = players.get_mut(&player) else {
        return true;
    };
    if p.active.is_some() {
        base::holster_active(state, eng, rules, player, p, hooks);
        if let Some(v) = eng.ent_mut(player) {
            v.weaponmodel = 0;
        }
        crate::weapons::inventory::reset_view(eng, player, p);
    }
    p.hud.hide_hud |= HIDEHUD_WEAPONS;
    let origin = eng.ent(player).map_or([0.0; 3], |v| v.origin);
    if let Some(t) = state.tanks.get_mut(&ent) {
        t.controller_use_pos = origin;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = v.ltime + 0.1;
    }
    true
}

/// With the game fixes, the HUD's weapons come back only when the controller holds an item.
fn stop_control(
    state: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    rules: &Rules,
    eng: &mut dyn EngineApi,
    ent: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    let Some(controller) = state.tanks.get(&ent).and_then(|t| t.controller) else {
        return;
    };
    if let Some(p) = players.get_mut(&controller) {
        if let Some(item) = p.active {
            base::deploy(state, eng, controller, p, item, hooks);
            p.active_max_speed = Some(base::hooked_max_speed(
                state,
                eng,
                hooks,
                item,
                crate::player::DEFAULT_FOV,
            ));
            crate::player::spawn::reset_max_speed(eng, controller, p, rules, hooks);
        }
    }
    alert(eng, AlertType::Console, "stopped using TANK\n");
    if let Some(p) = players.get_mut(&controller) {
        if p.active.is_some() && asked_player(hooks, eng, controller) {
            p.hud.hide_hud &= !HIDEHUD_WEAPONS;
        }
    }
    if let Some(t) = state.tanks.get_mut(&ent) {
        t.controller = None;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = 0.0;
        if v.spawnflags & SF_TANK_ACTIVE != 0 {
            v.nextthink = v.ltime + 1.0;
        }
    }
}

/// IsPlayer of a controller, which is a player already: only a spectator is none.
fn asked_player(hooks: &gs_hooks::CombatHooks, eng: &mut dyn EngineApi, ent: u16) -> bool {
    let own = eng
        .ent(ent)
        .is_some_and(|v| v.flags & crate::consts::FL_SPECTATOR == 0);
    crate::questions::is_player(hooks, eng, ent, own)
}

/// The 0.01 behind one fire interval makes the bullet count at least 1.
fn controller_post_frame(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let now = eng.time();
    let Some(tank) = state.tanks.get(&ent) else {
        return;
    };
    if now < tank.next_attack {
        return;
    }
    let Some(controller) = tank.controller else {
        return;
    };
    let rate = tank.fire_rate;
    if eng.ent(controller).map_or(0, |v| v.button) & IN_ATTACK == 0 {
        return;
    }
    let angles = eng.ent(ent).map_or([0.0; 3], |v| v.angles);
    let [forward, _, _] = gs_bsp::mathlib::angle_vectors(angles);
    if let Some(t) = state.tanks.get_mut(&ent) {
        t.fire_last = (f64::from(now) - 1.0 / f64::from(rate) - f64::from(0.01_f32)) as f32;
    }
    let barrel = state
        .tanks
        .get(&ent)
        .map_or([0.0; 3], |t| barrel_position(t, eng, ent));
    fire(
        state,
        actors,
        eng,
        ent,
        barrel.map(|c| c as f32),
        forward,
        controller,
    );
    let player = asked_player(actors.hooks, eng, controller);
    if let Some(p) = actors.players.get_mut(&controller).filter(|_| player) {
        p.weapon_volume = LOUD_GUN_VOLUME;
    }
    if let Some(t) = state.tanks.get_mut(&ent) {
        t.next_attack = crate::plus(now, 1.0 / f64::from(rate));
    }
}

/// A controllable tank takes only a player's Use. USE_SET with 2 fires it, from the controller's
/// PostThink; anything else but USE_OFF from a player with no controller set takes control,
/// and the rest gives it back. The player's m_pTank is set before StartControl, which can
/// fail, and another player's USE_OFF stops the controller.
pub(crate) fn tank_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
    use_type: UseType,
) {
    if spawnflags(eng, ent) & SF_TANK_CANCONTROL != 0 {
        let Some(activator) = activator else {
            return;
        };
        let own = if actors.players.contains_key(&activator) {
            questions::CLASS_PLAYER
        } else {
            0
        };
        // A claimed class does not make a controller of an entity with no player behind it.
        if questions::classify(actors.hooks, eng, activator, own) != questions::CLASS_PLAYER
            || !actors.players.contains_key(&activator)
        {
            return;
        }
        let controlled = state
            .tanks
            .get(&ent)
            .is_some_and(|t| t.controller.is_some());
        if use_type == UseType::Set(2.0) {
            controller_post_frame(state, actors, eng, ent);
        } else if !controlled && use_type != UseType::Off {
            let r = EntRef::new(eng, ent);
            if let Some(p) = actors.players.get_mut(&activator) {
                p.tank = r;
            }
            start_control(
                state,
                actors.players,
                eng,
                actors.rules,
                ent,
                activator,
                actors.hooks,
            );
        } else {
            stop_control(state, actors.players, actors.rules, eng, ent, actors.hooks);
        }
        return;
    }
    let active = is_active(eng, ent);
    if !should_toggle(use_type, active) {
        return;
    }
    if active {
        // TankDeactivate.
        if let Some(v) = eng.ent_mut(ent) {
            v.spawnflags &= !SF_TANK_ACTIVE;
        }
        if let Some(t) = state.tanks.get_mut(&ent) {
            t.fire_last = 0.0;
        }
        stop_rot_sound(eng, ent);
    } else {
        // TankActivate.
        if let Some(v) = eng.ent_mut(ent) {
            v.spawnflags |= SF_TANK_ACTIVE;
            v.nextthink = v.ltime + 0.1;
        }
        if let Some(t) = state.tanks.get_mut(&ent) {
            t.fire_last = 0.0;
        }
    }
}

/// The tank of a player's m_pTank, while it is still that tank.
fn player_tank(state: &GameState, eng: &dyn EngineApi, player: &Player) -> Option<u16> {
    player
        .tank
        .and_then(|r| r.get(eng))
        .filter(|&t| state.kind(t) == Some(Kind::FuncTank))
}

/// The tank's Use with USE_OFF from the player, which is StopControl: m_pTank is only set by
/// a controllable tank.
pub(crate) fn detach_tank(
    state: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    rules: &Rules,
    eng: &mut dyn EngineApi,
    player: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let Some(p) = players.get_mut(&player) else {
        return false;
    };
    let Some(tank) = player_tank(state, eng, p) else {
        p.tank = None;
        return false;
    };
    stop_control(state, players, rules, eng, tank, hooks);
    if let Some(p) = players.get_mut(&player) {
        p.tank = None;
    }
    true
}

/// Whether the player controls a tank: ItemPostFrame returns at once then.
pub(crate) fn has_tank(state: &GameState, eng: &dyn EngineApi, player: &Player) -> bool {
    player_tank(state, eng, player).is_some()
}

/// The tank block of CBasePlayer::PostThink. A player still on the controls with no weapon model
/// fires the tank (USE_SET 2), and one who moved off them or took a weapon out lets it go (USE_OFF)
/// and forgets it.
pub(crate) fn post_think(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    player: u16,
) {
    let Some(p) = actors.players.get_mut(&player) else {
        return;
    };
    let Some(tank) = player_tank(state, eng, p) else {
        p.tank = None;
        return;
    };
    let armed = eng.ent(player).map_or(0, |v| v.weaponmodel) != 0;
    let on =
        actors
            .hooks
            .on_controls
            .dispatch(&mut (), eng, tank, player, |_, eng, tank, player| {
                on_controls(state, eng, tank, player)
            });
    if on && !armed {
        tank_use(state, actors, eng, tank, Some(player), UseType::Set(2.0));
    } else {
        tank_use(state, actors, eng, tank, Some(player), UseType::Off);
        if let Some(p) = actors.players.get_mut(&player) {
            p.tank = None;
        }
    }
}

/// The laser tank's Think turns its laser off first once the last shot is over.
pub(crate) fn tank_think(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(tank) = state.tanks.get(&ent) else {
        return;
    };
    if tank.kind == TankKind::Laser {
        if let Some(l) = tank
            .laser
            .filter(|&l| state.kind(l) == Some(Kind::EnvLaser))
        {
            if eng.time() > tank.laser_time {
                laser::turn_off(state, eng, l);
            }
        }
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.avelocity = [0.0; 3];
    }
    track_target(state, actors, eng, ent);
    let avel = eng.ent(ent).map_or([0.0; 3], |v| v.avelocity);
    if avel[0].abs() > 1.0 || avel[1].abs() > 1.0 {
        start_rot_sound(eng, ent);
    } else {
        stop_rot_sound(eng, ent);
    }
}

/// `180.0f / M_PI` is a double, so each sum is rounded once to the float angle.
fn adjust_angles_for_barrel(tank: &Tank, angles: &mut [f32; 3], distance: f32) {
    let [_, by, bz] = tank.barrel;
    if by == 0.0 && bz == 0.0 {
        return;
    }
    let past = F80::from(distance) - bz;
    let d2 = past * past;
    // atan2 takes floats here and gives one.
    let turned = |angle: f32, offset: f32, d2: F80| {
        let side = (d2 - F80::from(offset) * offset).sqrt().to_f32();
        let turn = f64::from(offset).atan2(f64::from(side)) as f32;
        (F80::from(180.0 / std::f64::consts::PI) * turn + angle).to_f32()
    };
    if by != 0.0 {
        angles[1] = turned(angles[1], by, d2);
    }
    if bz != 0.0 {
        // The second sum reads d2 back from a float.
        angles[0] = turned(angles[0], -bz, F80::from(d2.to_f32()));
    }
}

/// FIND_CLIENT_IN_PVS gives the target. The tank turns at ten times the angle left, up to its
/// rates, and fires along its current angles once the target has been in sight within the
/// persistence and the angle left is within the tolerances (or, with LINEOFSIGHT, the barrel's
/// trace hits the target). A controller's view is the aim instead, and the controller fires.
fn track_target(state: &mut GameState, actors: &mut Actors<'_>, eng: &mut dyn EngineApi, ent: u16) {
    let target_client = eng.find_client_in_pvs(ent);
    let Some(tank) = state.tanks.get(&ent).cloned() else {
        return;
    };
    let mut update_time = false;
    let mut direction = [0.0f32; 3];
    let mut barrel_end = [0.0f32; 3];
    let mut target = None;
    let mut angles;
    if let Some(controller) = tank.controller {
        angles = eng.ent(controller).map_or([0.0; 3], |v| v.v_angle);
        angles[0] = 0.0 - angles[0];
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = v.ltime + 0.05;
        }
    } else {
        if !is_active(eng, ent) {
            return;
        }
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = v.ltime + 0.1;
        }
        let Some(player) = target_client.filter(|&p| p != 0) else {
            if let Some(v) = eng.ent_mut(ent) {
                v.nextthink = v.ltime + 2.0;
            }
            return;
        };
        target = find_target(player);
        let end = barrel_position(&tank, eng, ent);
        barrel_end = end.map(|c| c as f32);
        let Some(pv) = eng.ent(player) else {
            return;
        };
        let target_pos = [0, 1, 2].map(|i| f64::from(pv.origin[i]) + f64::from(pv.view_ofs[i]));
        // The first check has the distance unrounded, the one after the trace reads a float.
        let [x, y, z] = [0, 1, 2].map(|i| target_pos[i] - end[i]);
        let range = (x * x + y * y + z * z).sqrt();
        if !in_range(&tank, range) {
            return;
        }
        let tr = eng.trace_line(barrel_end, target_pos.map(|c| c as f32), 0, Some(ent));
        let mut sight_origin = tank.sight_origin;
        if (tr.fraction == 1.0 || tr.hit == player)
            && in_range(&tank, f64::from(range as f32))
            && crate::questions::asked_alive(actors.hooks, eng, player)
        {
            update_time = true;
            let (absmin, absmax, view_ofs) =
                eng.ent(player).map_or(([0.0; 3], [0.0; 3], [0.0; 3]), |v| {
                    (v.absmin, v.absmax, v.view_ofs)
                });
            let r = eng.random_float(0.5, 1.1);
            let own = body_target(absmin, absmax, view_ofs, r);
            sight_origin =
                actors
                    .hooks
                    .body_target
                    .dispatch(&mut (), eng, player, own, |_, _, _, own| own);
            if let Some(t) = state.tanks.get_mut(&ent) {
                t.sight_origin = sight_origin;
            }
        }
        let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
        direction = sub(sight_origin, origin);
        angles = vector_angles(direction);
        adjust_angles_for_barrel(&tank, &mut angles, length(direction));
    }

    angles[0] = -angles[0];
    let from_center = |center: f32, a: f32| (f64::from(center) + angle_distance(a, center)) as f32;
    angles[1] = from_center(tank.yaw_center, angles[1]);
    angles[0] = from_center(tank.pitch_center, angles[0]);
    let [yaw, center, range] = [angles[1], tank.yaw_center, tank.yaw_range].map(f64::from);
    if yaw > center + range {
        angles[1] = (center + range) as f32;
        update_time = false;
    } else if yaw < center - range {
        angles[1] = (center - range) as f32;
        update_time = false;
    }
    let now = eng.time();
    if update_time {
        if let Some(t) = state.tanks.get_mut(&ent) {
            t.last_sight_time = now;
        }
    }
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    let dist_y = angle_distance(angles[1], v.angles[1]);
    let mut avel_y = (dist_y * 10.0) as f32;
    if avel_y > tank.yaw_rate {
        avel_y = tank.yaw_rate;
    } else if avel_y < -tank.yaw_rate {
        avel_y = -tank.yaw_rate;
    }
    v.avelocity[1] = avel_y;
    if angles[0] > tank.pitch_center + tank.pitch_range {
        angles[0] = tank.pitch_center + tank.pitch_range;
    } else if angles[0] < tank.pitch_center - tank.pitch_range {
        angles[0] = tank.pitch_center - tank.pitch_range;
    }
    let dist_x = angle_distance(angles[0], v.angles[0]);
    let mut avel_x = (dist_x * 10.0) as f32;
    if avel_x > tank.pitch_rate {
        avel_x = tank.pitch_rate;
    } else if avel_x < -tank.pitch_rate {
        avel_x = -tank.pitch_rate;
    }
    v.avelocity[0] = avel_x;
    let tank_angles = v.angles;
    let flags = v.spawnflags;

    if tank.controller.is_some() {
        return;
    }
    let last_sight = state.tanks.get(&ent).map_or(0.0, |t| t.last_sight_time);
    let can_fire = since(now, last_sight) < f64::from(tank.persist);
    let aimed = dist_x.abs() < f64::from(tank.pitch_tolerance)
        && dist_y.abs() < f64::from(tank.yaw_tolerance);
    if can_fire && (aimed || flags & SF_TANK_LINEOFSIGHT != 0) {
        let [forward, _, _] = gs_bsp::mathlib::angle_vectors(tank_angles);
        let shoot = if flags & SF_TANK_LINEOFSIGHT != 0 {
            let end = along(barrel_end, forward.map(f64::from), length_f64(direction));
            let tr = eng.trace_line(barrel_end, end, 0, Some(ent));
            Some(tr.hit) == target
        } else {
            true
        };
        if shoot {
            let barrel = barrel_position(&tank, eng, ent);
            fire(
                state,
                actors,
                eng,
                ent,
                barrel.map(|c| c as f32),
                forward,
                ent,
            );
        } else if let Some(t) = state.tanks.get_mut(&ent) {
            t.fire_last = 0.0;
        }
    } else if let Some(t) = state.tanks.get_mut(&ent) {
        t.fire_last = 0.0;
    }
}

/// This subclass does no search beyond the client the PVS lookup supplied.
fn find_target(player: u16) -> Option<u16> {
    Some(player)
}

fn in_range(tank: &Tank, range: f64) -> bool {
    if range < f64::from(tank.min_range) {
        return false;
    }
    !(tank.max_range > 0.0 && range > f64::from(tank.max_range))
}

fn start_rot_sound(eng: &mut dyn EngineApi, ent: u16) {
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    if v.noise.is_empty() || v.spawnflags & SF_TANK_SOUNDON != 0 {
        return;
    }
    v.spawnflags |= SF_TANK_SOUNDON;
    let noise = v.noise.clone();
    eng.emit_sound(ent, CHAN_STATIC, &noise, 0.85, ATTN_NORM, 0, PITCH_NORM);
}

fn stop_rot_sound(eng: &mut dyn EngineApi, ent: u16) {
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    let on = v.spawnflags & SF_TANK_SOUNDON != 0;
    v.spawnflags &= !SF_TANK_SOUNDON;
    if on {
        let noise = v.noise.clone();
        eng.emit_sound(ent, CHAN_STATIC, &noise, 0.0, 0.0, SND_STOP, PITCH_NORM);
    }
}

/// The bullets since the last shot: int((time - m_fireLast) * m_fireRate).
fn bullet_count(state: &GameState, eng: &dyn EngineApi, ent: u16) -> i32 {
    state.tanks.get(&ent).map_or(0, |t| {
        crate::maprules::c_int(since(eng.time(), t.fire_last) * f64::from(t.fire_rate))
    })
}

/// The first call after a pause only arms the tank: m_fireLast is 0, so only the base Fire runs,
/// which sets it.
fn fire(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    barrel_end: [f32; 3],
    forward: [f32; 3],
    attacker: u16,
) {
    let Some(tank) = state.tanks.get(&ent).cloned() else {
        return;
    };
    let angles = eng.ent(ent).map_or([0.0; 3], |v| v.angles);
    let armed = tank.fire_last != 0.0;
    match tank.kind {
        TankKind::Gun if armed => {
            let _ = aim_vectors(angles);
            let count = bullet_count(state, eng, ent);
            if count <= 0 {
                return;
            }
            for _ in 0..count {
                let bullet = match tank.bullet_type {
                    1 => Bullet::Monster9mm,
                    2 => Bullet::MonsterMp5,
                    3 => Bullet::Monster12mm,
                    _ => continue,
                };
                // FireBullets rereads gpGlobals->v_right and v_up at its start.  The previous
                // bullet can have run TraceAttack and changed them before this bullet.
                let [_, right, up] = crate::global_vectors();
                let aim = Aim {
                    src: barrel_end,
                    cone: cone(forward, right, up, tank.spread),
                };
                fire_bullets(
                    state,
                    actors,
                    eng,
                    ent,
                    &aim,
                    bullet,
                    tank.bullet_damage,
                    attacker,
                );
            }
        }
        TankKind::Laser if armed => {
            if let Some(l) = get_laser(state, eng, ent) {
                let _ = aim_vectors(angles);
                let count = bullet_count(state, eng, ent);
                if count == 0 {
                    return;
                }
                for _ in 0..count {
                    // TankTrace reads these gpGlobals axes for each laser shot too.
                    let [_, right, up] = crate::global_vectors();
                    let aim = Aim {
                        src: barrel_end,
                        cone: cone(forward, right, up, tank.spread),
                    };
                    if let Some(v) = eng.ent_mut(l) {
                        v.origin = barrel_end;
                    }
                    let tr = tank_trace(eng, ent, &aim);
                    let now = eng.time();
                    if let Some(t) = state.tanks.get_mut(&ent) {
                        t.laser_time = now;
                    }
                    laser::turn_on(state, eng, l);
                    if let Some(v) = eng.ent_mut(l) {
                        v.dmgtime = now - 1.0;
                    }
                    laser::fire_at_point(state, actors, eng, l, &tr);
                    if let Some(v) = eng.ent_mut(l) {
                        v.nextthink = 0.0;
                    }
                }
            }
        }
        TankKind::Rocket if armed => {
            let count = bullet_count(state, eng, ent);
            if count <= 0 {
                return;
            }
            for _ in 0..count {
                // CBaseEntity::Create("rpg_rocket"): CS has no rpg_rocket, so no rocket is made.
                crate::factory::create_named(eng, "rpg_rocket");
                alert(eng, AlertType::Console, "NULL Ent in Create!\n");
            }
        }
        TankKind::Mortar if armed => {
            let count = bullet_count(state, eng, ent);
            if count <= 0 {
                return;
            }
            let [_, right, up] = aim_vectors(angles);
            let aim = Aim {
                src: barrel_end,
                cone: cone(forward, right, up, tank.spread),
            };
            let tr = tank_trace(eng, ent, &aim);
            let magnitude = eng.ent(ent).map_or(0, |v| v.impulse);
            crate::explode::explosion_create(
                state, actors, eng, tr.end_pos, angles, ent, magnitude, true,
            );
        }
        _ => {}
    }
    base_fire(state, actors, eng, ent, barrel_end);
}

/// After a shot, the smoke and flash sprites at the barrel and the tank's targets with
/// USE_TOGGLE; then m_fireLast is now.
fn base_fire(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    barrel_end: [f32; 3],
) {
    let Some(tank) = state.tanks.get(&ent).cloned() else {
        return;
    };
    if tank.fire_last != 0.0 {
        let rc = eng.ent(ent).map_or([0.0; 3], |v| v.rendercolor);
        if let Some(smoke) = &tank.smoke {
            if let Some(s) = sprite::sprite_create(state, eng, smoke, barrel_end, true) {
                let fr = eng.random_float(15.0, 20.0);
                sprite::animate_and_die(state, eng, s, fr);
                sprite::set_transparency(
                    eng,
                    s,
                    K_RENDER_TRANS_ALPHA,
                    rc.map(|c| c as i32),
                    255,
                    0,
                );
                let z = eng.random_float(40.0, 80.0) as f32;
                if let Some(v) = eng.ent_mut(s) {
                    v.velocity[2] = z;
                    v.scale = tank.sprite_scale;
                }
            }
        }
        if let Some(flash) = &tank.flash {
            if let Some(s) = sprite::sprite_create(state, eng, flash, barrel_end, true) {
                sprite::animate_and_die(state, eng, s, 60.0);
                sprite::set_transparency(
                    eng,
                    s,
                    RENDER_TRANS_ADD,
                    [255; 3],
                    255,
                    K_RENDER_FX_NO_DISSIPATION,
                );
                if let Some(v) = eng.ent_mut(s) {
                    v.scale = tank.sprite_scale;
                    v.nextthink += 0.1;
                }
            }
        }
        let target = eng.ent(ent).map(|v| v.target.clone()).unwrap_or_default();
        if !target.is_empty() {
            crate::fire::fire_targets(
                state,
                actors,
                eng,
                &target,
                Some(ent),
                Some(ent),
                UseType::Toggle,
            );
        }
    }
    let now = eng.time();
    if let Some(t) = state.tanks.get_mut(&ent) {
        t.fire_last = now;
    }
}

/// The barrel and the cone of a shot.
pub(crate) struct Aim {
    pub(crate) src: [f32; 3],
    pub(crate) cone: Cone,
}

/// The cone of a shot: the forward of the caller and the aim vectors of the tank's angles.
fn cone(dir: [f32; 3], right: [f32; 3], up: [f32; 3], firespread: i32) -> Cone {
    Cone {
        dir,
        right,
        up,
        spread: [spread_of(firespread); 2],
    }
}

fn tank_trace(eng: &mut dyn EngineApi, ent: u16, aim: &Aim) -> TraceResult {
    let dir = aim.cone.aim(circular_spread(eng));
    let end = along(aim.src, dir, 4096.0);
    eng.trace_line(aim.src, end, 0, Some(ent))
}

/// The damage and bits of a bullet with an iDamage of 0, by its type. A type with no case of its
/// own takes monDmg9MM.
fn typed_hit(bullet: Bullet, fraction: f32) -> (f32, i32) {
    match bullet {
        Bullet::PlayerMp5 => (PLR_DMG_MP5, DMG_BULLET),
        Bullet::PlayerBuckshot => (buckshot_damage(fraction, PLR_DMG_BUCKSHOT), DMG_BULLET),
        Bullet::Player357 => (PLR_DMG_357, DMG_BULLET),
        Bullet::MonsterMp5 => (MON_DMG_MP5, DMG_BULLET),
        Bullet::Monster12mm => (MON_DMG_12MM, DMG_BULLET),
        Bullet::None => (50.0, DMG_CLUB),
        _ => (MON_DMG_9MM, DMG_BULLET),
    }
}

/// Only a tank calls it, for one shot with a monster's bullet and its own attacker: a tracer each
/// shot (iTracerFreq 1), then the TraceAttack of `bullet_damage`, or of the monster damage of the
/// bullet type when it is 0, and the bubble trail. TEXTURETYPE_PlaySound returns at once in
/// multiplayer and DecalGunshot is empty.
#[allow(clippy::too_many_arguments)]
pub(crate) fn fire_bullets(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    aim: &Aim,
    bullet: Bullet,
    bullet_damage: i32,
    attacker: u16,
) {
    let hooks = actors.hooks;
    let [s0, s1] = aim.cone.spread;
    hooks.fire_bullets.dispatch(
        &mut (),
        eng,
        ent,
        1,
        aim.src,
        aim.cone.dir,
        [s0, s1, 0.0],
        4096.0,
        bullet as i32,
        1,
        bullet_damage,
        attacker,
        |_, eng, ent, shots, src, dir, spread, distance, bullet, tracer_freq, damage, attacker| {
            let aim = Aim {
                src,
                cone: Cone {
                    dir,
                    spread: [spread[0], spread[1]],
                    ..aim.cone
                },
            };
            let shots = shots.min(MAX_SHOTS);
            let bullet = Bullet::from_number(bullet);
            let how = (shots, distance, bullet, tracer_freq, damage);
            fire_bullets_port(state, actors, eng, ent, &aim, how, attacker);
        },
    );
}

fn fire_bullets_port(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    aim: &Aim,
    (shots, distance, bullet, tracer_freq, bullet_damage): (u32, f32, Bullet, i32, i32),
    attacker: u16,
) {
    let hooks = actors.hooks;
    multidamage::clear(state, eng, hooks);
    state.multi_damage.bits = DMG_BULLET | DMG_NEVERGIB;
    let mut tracers = 0_i32;
    for _ in 0..shots {
        let dir = aim.cone.aim(circular_spread(eng));
        let (dir, end) = bullet_line(aim.src, dir, distance);
        let tr = eng.trace_line(aim.src, end, 0, Some(ent));
        if tracer_due(tracer_freq, &mut tracers) {
            let mut body = vec![TE_TRACER];
            for c in aim.src.iter().chain(tr.end_pos.iter()) {
                body.extend_from_slice(&coord(*c));
            }
            eng.message(MsgDest::Pas(aim.src), SVC_TEMPENTITY, &body);
        }
        if tr.fraction != 1.0 {
            let (damage, bits) = if bullet_damage != 0 {
                let gib = if bullet_damage > 16 {
                    DMG_ALWAYSGIB
                } else {
                    DMG_NEVERGIB
                };
                (bullet_damage as f32, DMG_BULLET | gib)
            } else {
                typed_hit(bullet, tr.fraction)
            };
            let hit = Hit {
                attacker,
                damage,
                dir,
                tr: &tr,
                bits,
            };
            trace_attack::trace_attack(state, actors, eng, tr.hit, &hit);
        }
        bubble_trail(
            state,
            eng,
            aim.src,
            tr.end_pos,
            (distance * tr.fraction / 64.0) as i32,
        );
    }
    multidamage::apply(state, actors, eng, ent, attacker);
}

pub(crate) fn water_level(
    eng: &mut dyn EngineApi,
    position: [f32; 3],
    mut minz: f32,
    mut maxz: f32,
) -> f32 {
    let mut mid = position;
    mid[2] = minz;
    if eng.point_contents(mid) != CONTENTS_WATER {
        return minz;
    }
    mid[2] = maxz;
    if eng.point_contents(mid) == CONTENTS_WATER {
        return maxz;
    }
    let mut diff = since(maxz, minz);
    while diff > 1.0 {
        mid[2] = crate::plus(minz, diff / 2.0);
        if eng.point_contents(mid) == CONTENTS_WATER {
            minz = mid[2];
        } else {
            maxz = mid[2];
        }
        diff = since(maxz, minz);
    }
    mid[2]
}

pub(crate) fn bubble_trail(
    state: &GameState,
    eng: &mut dyn EngineApi,
    from: [f32; 3],
    to: [f32; 3],
    count: i32,
) {
    let mut height = since(water_level(eng, from, from[2], from[2] + 256.0), from[2]);
    if height < 8.0 {
        height = since(water_level(eng, to, to[2], to[2] + 256.0), to[2]);
        if height < 8.0 {
            return;
        }
        height = height + f64::from(to[2]) - f64::from(from[2]);
    }
    let count = count.min(255);
    let mut body = vec![TE_BUBBLETRAIL];
    for c in from.iter().chain(to.iter()).chain(&[height as f32]) {
        body.extend_from_slice(&coord(*c));
    }
    body.extend_from_slice(&state.bubbles_model.to_le_bytes());
    body.push(count as u8);
    body.extend_from_slice(&coord(8.0));
    eng.message(MsgDest::Broadcast, SVC_TEMPENTITY, &body);
}

/// The think finds the tank once every tank has spawned.
pub(crate) fn func_tankcontrols_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    let now = eng.time();
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    v.solid = SOLID_TRIGGER;
    v.movetype = MOVETYPE_NONE;
    v.effects |= EF_NODRAW;
    let model = v.model.clone();
    eng.set_model(ent, &model);
    let Some((mins, maxs, origin)) = eng.ent(ent).map(|v| (v.mins, v.maxs, v.origin)) else {
        return false;
    };
    eng.set_size(ent, mins, maxs);
    eng.set_origin(ent, origin);
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = now + 0.3;
    }
    state.set_kind(ent, Kind::FuncTankControls);
    state.tank_controls.insert(ent, TankControls::default());
    true
}

/// The first entity named by the target whose classname starts with "func_tank", which a
/// func_tankcontrols matches too.
pub(crate) fn controls_think(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let target = eng.ent(ent).map(|v| v.target.clone()).unwrap_or_default();
    let mut found = None;
    loop {
        found = eng.find_entity_by_string(found, EntField::TargetName, &target);
        match found {
            Some(e)
                if !eng
                    .ent(e)
                    .is_some_and(|v| v.classname.starts_with("func_tank")) => {}
            _ => break,
        }
    }
    let Some(tank) = found else {
        alert(eng, AlertType::Console, &format!("No tank {target}\n"));
        return;
    };
    if let Some(c) = state.tank_controls.get_mut(&ent) {
        c.tank = Some(tank);
    }
}

/// The Use goes on to the tank.
pub(crate) fn controls_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
    use_type: UseType,
) {
    let Some(tank) = state.tank_controls.get(&ent).and_then(|c| c.tank) else {
        return;
    };
    crate::fire::use_entity(state, actors, eng, tank, activator, Some(ent), use_type);
}

#[cfg(test)]
mod tests {
    use gs_hooks::surface::{AlertType, EngineApi, MsgDest};

    use super::*;
    use crate::actors::{living, Tables};
    use crate::combat::trace_attack::{HITGROUP_CHEST, HITGROUP_HEAD};
    use crate::double::{Double, TraceBlock};
    use crate::fire::use_entity;
    use crate::pathtrack::add;

    const PLAYER: u16 = 1;
    const TANK: u16 = 20;
    const LASER: u16 = 21;
    const CONTROLS: u16 = 22;

    /// Spawns edict `e` from `list`, with the entvars applied first as DispatchKeyValue does.
    fn spawn(state: &mut GameState, eng: &mut Double, e: u16, list: &[(&str, &str)]) {
        for (k, v) in list {
            crate::entvars::apply(eng, e, k, v);
        }
        let keys: Vec<(String, String)> = list
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        assert!(crate::factory::spawn(
            &Default::default(),
            state,
            eng,
            e,
            &keys
        ));
    }

    /// A living player at `origin`, its eyes at the origin.
    fn player_at(eng: &mut Double, origin: [f32; 3]) {
        living(eng, PLAYER);
        let v = eng.ent_mut(PLAYER).unwrap();
        v.classname = "player".to_string();
        v.origin = origin;
        v.absmin = [origin[0] - 16.0, origin[1] - 16.0, origin[2] - 36.0];
        v.absmax = [origin[0] + 16.0, origin[1] + 16.0, origin[2] + 36.0];
    }

    /// The tracers sent, as (dest, body).
    fn tracers(eng: &Double) -> Vec<(MsgDest, Vec<u8>)> {
        eng.sent
            .iter()
            .filter(|(_, kind, body)| *kind == SVC_TEMPENTITY && body[0] == TE_TRACER)
            .map(|(dest, _, body)| (*dest, body.clone()))
            .collect()
    }

    fn tracer_body(src: [f32; 3], end: [f32; 3]) -> Vec<u8> {
        let mut body = vec![TE_TRACER];
        for c in src.iter().chain(end.iter()) {
            body.extend_from_slice(&coord(*c));
        }
        body
    }

    fn alerts(eng: &Double) -> Vec<String> {
        eng.alerts.iter().map(|(_, s)| s.clone()).collect()
    }

    /// Use with USE_TOGGLE turns an uncontrolled tank on and off: TankActivate thinks in 0.1 s of
    /// ltime, and TankDeactivate stops the turning sound.
    #[test]
    fn use_toggles_an_uncontrolled_tank() {
        let mut eng = Double::new(32);
        let mut state = GameState::default();
        let mut tables = Tables::with_players(&[]);
        spawn(
            &mut state,
            &mut eng,
            TANK,
            &[
                ("classname", "func_tank"),
                ("targetname", "gun"),
                ("rotatesound", "plats/platmove1.wav"),
            ],
        );
        assert!(eng
            .precached_sounds
            .contains(&"plats/platmove1.wav".to_string()));
        eng.ent_mut(TANK).unwrap().ltime = 3.0;
        use_entity(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            TANK,
            None,
            None,
            UseType::Toggle,
        );
        let v = eng.ent(TANK).unwrap();
        assert_eq!(v.spawnflags & SF_TANK_ACTIVE, SF_TANK_ACTIVE);
        assert_eq!(v.nextthink, 3.0 + 0.1);

        eng.ent_mut(TANK).unwrap().spawnflags |= SF_TANK_SOUNDON;
        use_entity(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            TANK,
            None,
            None,
            UseType::Toggle,
        );
        assert_eq!(
            eng.ent(TANK).unwrap().spawnflags & (SF_TANK_ACTIVE | SF_TANK_SOUNDON),
            0
        );
        assert_eq!(
            eng.sounds.last().unwrap(),
            &(
                TANK,
                CHAN_STATIC,
                "plats/platmove1.wav".to_string(),
                0.0,
                0.0,
                SND_STOP,
                PITCH_NORM
            )
        );
        // USE_OFF on an inactive tank leaves it off.
        use_entity(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            TANK,
            None,
            None,
            UseType::Off,
        );
        assert_eq!(eng.ent(TANK).unwrap().spawnflags & SF_TANK_ACTIVE, 0);
    }

    /// The tank turns toward the client in its PVS at ten times the angle left, capped by its rate,
    /// and an aim past the yaw range is held at the range's edge. The turning sound starts once it
    /// turns faster than 1 degree a second.
    #[test]
    fn a_tank_tracks_its_target_at_its_rate_within_its_ranges() {
        let mut eng = Double::new(32);
        let mut state = GameState::default();
        spawn(
            &mut state,
            &mut eng,
            TANK,
            &[
                ("classname", "func_tank"),
                ("spawnflags", "1"),
                ("yawrate", "30"),
                ("yawrange", "180"),
                ("pitchrate", "30"),
                ("pitchrange", "60"),
                ("rotatesound", "plats/platmove1.wav"),
            ],
        );
        assert_eq!(eng.ent(TANK).unwrap().nextthink, 1.0);
        player_at(&mut eng, [100.0, 100.0, 0.0]);
        eng.pvs_client = Some(PLAYER);
        let mut tables = Tables::with_players(&[PLAYER]);
        eng.set_time(1.0);
        tank_think(&mut state, &mut tables.actors(), &mut eng, TANK);
        let v = eng.ent(TANK).unwrap();
        // 45 degrees of yaw left: 450 a second, capped at 30.
        assert_eq!(v.avelocity, [0.0, 30.0, 0.0]);
        assert_eq!(v.nextthink, v.ltime + 0.1);
        assert_eq!(state.tanks[&TANK].last_sight_time, 1.0);
        assert_eq!(
            eng.sounds.last().unwrap(),
            &(
                TANK,
                CHAN_STATIC,
                "plats/platmove1.wav".to_string(),
                0.85,
                ATTN_NORM,
                0,
                PITCH_NORM
            )
        );

        // Within a 20 degree yaw range the aim stops at 20: 200 a second under a rate of 300,
        // and the target does not count as seen.
        let t = state.tanks.get_mut(&TANK).unwrap();
        t.yaw_range = 20.0;
        t.yaw_rate = 300.0;
        t.last_sight_time = 0.0;
        eng.set_time(2.0);
        tank_think(&mut state, &mut tables.actors(), &mut eng, TANK);
        assert_eq!(eng.ent(TANK).unwrap().avelocity, [0.0, 200.0, 0.0]);
        assert_eq!(state.tanks[&TANK].last_sight_time, 0.0);

        // With no client in its PVS the tank waits 2 s and stops turning.
        eng.pvs_client = None;
        tank_think(&mut state, &mut tables.actors(), &mut eng, TANK);
        let v = eng.ent(TANK).unwrap();
        assert_eq!(v.avelocity, [0.0; 3]);
        assert_eq!(v.nextthink, v.ltime + 2.0);
        assert_eq!(eng.sounds.last().unwrap().5, SND_STOP);
    }

    /// A gun tank aimed at a target it saw within its persistence fires. The first Fire only arms
    /// it; the next fires int(elapsed * firerate) bullets, each a circular spread in the firespread
    /// cone, with a tracer from the barrel and the 9mm monster damage, 5.
    #[test]
    fn a_gun_tank_fires_bullets_at_its_rate_spread_and_damage() {
        let mut eng = Double::new(32);
        let mut state = GameState::default();
        spawn(
            &mut state,
            &mut eng,
            TANK,
            &[
                ("classname", "func_tank"),
                ("spawnflags", "1"),
                ("yawrate", "30"),
                ("yawrange", "180"),
                ("yawtolerance", "5"),
                ("pitchrate", "30"),
                ("pitchrange", "60"),
                ("pitchtolerance", "5"),
                ("persistence", "1"),
                ("firerate", "10"),
                ("bullet", "1"),
                ("firespread", "2"),
                ("origin", "0 0 36"),
            ],
        );
        player_at(&mut eng, [200.0, 0.0, 36.0]);
        eng.pvs_client = Some(PLAYER);
        // The sight trace sees the player.
        eng.trace_blocks.push(TraceBlock {
            end: Some([200.0, 0.0, 36.0]),
            hit: PLAYER,
            fraction: 0.5,
            ..TraceBlock::default()
        });
        let mut tables = Tables::with_players(&[PLAYER]);
        eng.set_time(1.0);
        tank_think(&mut state, &mut tables.actors(), &mut eng, TANK);
        assert_eq!(state.tanks[&TANK].fire_last, 1.0);
        assert!(tracers(&eng).is_empty());

        // Both bullets hit the world, which draws nothing between the spreads.
        eng.set_time(1.25);
        tank_think(&mut state, &mut tables.actors(), &mut eng, TANK);
        assert_eq!(state.tanks[&TANK].fire_last, 1.25);

        // The draws: BodyTarget's at each think, then each bullet's spread.
        let mut original = Double::new(1);
        original.random_float(0.5, 1.1);
        original.random_float(0.5, 1.1);
        let src = [0.0, 0.0, 36.0];
        let want: Vec<_> = (0..2)
            .map(|_| {
                let (x, y) = circular_spread(&mut original);
                // Forward (1, 0, 0), right (0, -1, 0), up (0, 0, 1), and VECTOR_CONE_5DEGREES.
                let cone = f64::from(TANK_SPREAD[2]);
                let dir = [1.0, -(f64::from(x) * cone), f64::from((y * cone) as f32)];
                let end = along(src, dir, 4096.0);
                (MsgDest::Pas(src), tracer_body(src, end))
            })
            .collect();
        assert_eq!(tracers(&eng), want);
        assert_eq!(eng.random_long(0, 0x7fff), original.random_long(0, 0x7fff));

        // Two more bullets that hit the player take 5 each.
        eng.trace_blocks.push(TraceBlock {
            hit: PLAYER,
            fraction: 0.5,
            ..TraceBlock::default()
        });
        eng.set_time(1.5);
        tank_think(&mut state, &mut tables.actors(), &mut eng, TANK);
        assert_eq!(tracers(&eng).len(), 4);
        assert_eq!(eng.ent(PLAYER).unwrap().health, 100.0 - 2.0 * MON_DMG_9MM);
    }

    /// FireBullets takes its copy of gpGlobals' axes on every call. A hit beside a raised shield
    /// changes them before the tank's second bullet, so its line follows the player's axes rather
    /// than the tank's old ones.
    #[test]
    fn a_gun_tank_rereads_the_axes_after_each_bullet() {
        let mut eng = Double::new(32);
        let mut state = GameState::default();
        spawn(
            &mut state,
            &mut eng,
            TANK,
            &[
                ("classname", "func_tank"),
                ("firerate", "2"),
                ("bullet", "1"),
                ("firespread", "1"),
            ],
        );
        player_at(&mut eng, [200.0, 0.0, 0.0]);
        eng.ent_mut(PLAYER).unwrap().angles = [0.0, 90.0, 0.0];
        eng.trace_blocks.push(TraceBlock {
            hit: PLAYER,
            fraction: 0.5,
            hitgroup: HITGROUP_CHEST,
            ..TraceBlock::default()
        });
        let mut tables = Tables::with_players(&[PLAYER]);
        let player = tables.players.get_mut(&PLAYER).unwrap();
        player.owns_shield = true;
        player.shield_drawn = true;

        eng.set_time(1.0);
        fire(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            TANK,
            [0.0; 3],
            [1.0, 0.0, 0.0],
            TANK,
        );
        eng.set_time(2.0);
        fire(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            TANK,
            [0.0; 3],
            [1.0, 0.0, 0.0],
            TANK,
        );

        assert_eq!(eng.trace_lines.len(), 2);
        assert_eq!(eng.trace_lines[0].1[0], 4096.0);
        assert_ne!(eng.trace_lines[1].1[0], 4096.0);
    }

    /// TankTrace has the same per-shot gpGlobals read as FireBullets. A shield TraceAttack after
    /// the first laser shot changes its second beam's axes.
    #[test]
    fn a_laser_tank_rereads_the_axes_after_each_shot() {
        let mut eng = Double::new(32);
        let mut state = GameState::default();
        spawn(
            &mut state,
            &mut eng,
            LASER,
            &[
                ("classname", "env_laser"),
                ("targetname", "beam"),
                ("texture", "sprites/laserbeam.spr"),
            ],
        );
        spawn(
            &mut state,
            &mut eng,
            TANK,
            &[
                ("classname", "func_tanklaser"),
                ("laserentity", "beam"),
                ("firerate", "2"),
                ("firespread", "1"),
            ],
        );
        server_activate(&mut state, &mut eng);
        player_at(&mut eng, [200.0, 0.0, 0.0]);
        eng.ent_mut(PLAYER).unwrap().angles = [0.0, 90.0, 0.0];
        eng.trace_blocks.push(TraceBlock {
            hit: PLAYER,
            fraction: 0.5,
            hitgroup: HITGROUP_CHEST,
            ..TraceBlock::default()
        });
        let mut tables = Tables::with_players(&[PLAYER]);
        let player = tables.players.get_mut(&PLAYER).unwrap();
        player.owns_shield = true;
        player.shield_drawn = true;

        eng.set_time(1.0);
        fire(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            TANK,
            [0.0; 3],
            [1.0, 0.0, 0.0],
            TANK,
        );
        eng.set_time(2.0);
        fire(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            TANK,
            [0.0; 3],
            [1.0, 0.0, 0.0],
            TANK,
        );

        assert_eq!(eng.trace_lines.len(), 2);
        assert_eq!(eng.trace_lines[0].1[0], 4096.0);
        assert_ne!(eng.trace_lines[1].1[0], 4096.0);
    }

    /// A laser tank's Activate turns its env_laser off. Each shot moves the laser to the barrel and
    /// fires it at the end of the tank's trace for one second's damage, and the tank's next think
    /// turns it off.
    #[test]
    fn a_laser_tank_fires_its_env_laser() {
        let mut eng = Double::new(32);
        let mut state = GameState::default();
        spawn(
            &mut state,
            &mut eng,
            LASER,
            &[
                ("classname", "env_laser"),
                ("targetname", "beam"),
                ("texture", "sprites/laserbeam.spr"),
                ("damage", "10"),
            ],
        );
        spawn(
            &mut state,
            &mut eng,
            TANK,
            &[
                ("classname", "func_tanklaser"),
                ("laserentity", "beam"),
                ("firerate", "10"),
                ("origin", "0 0 36"),
            ],
        );
        server_activate(&mut state, &mut eng);
        assert_eq!(state.tanks[&TANK].laser, Some(LASER));
        assert_ne!(eng.ent(LASER).unwrap().effects & EF_NODRAW, 0);

        player_at(&mut eng, [200.0, 0.0, 36.0]);
        eng.trace_blocks.push(TraceBlock {
            hit: PLAYER,
            fraction: 0.5,
            ..TraceBlock::default()
        });
        let mut tables = Tables::with_players(&[PLAYER]);
        let src = [0.0, 0.0, 36.0];
        eng.set_time(2.0);
        fire(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            TANK,
            src,
            [1.0, 0.0, 0.0],
            TANK,
        );
        eng.set_time(2.125);
        fire(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            TANK,
            src,
            [1.0, 0.0, 0.0],
            TANK,
        );
        let v = eng.ent(LASER).unwrap();
        assert_eq!(v.effects & EF_NODRAW, 0);
        assert_eq!(v.origin, src);
        // A point beam's end is its angles.
        assert_eq!(v.angles, add(src, [4096.0, 0.0, 0.0]));
        assert_eq!(v.dmgtime, 2.125);
        assert_eq!(v.nextthink, 0.0);
        assert_eq!(eng.ent(PLAYER).unwrap().health, 90.0);

        eng.set_time(2.25);
        tank_think(&mut state, &mut tables.actors(), &mut eng, TANK);
        assert_ne!(eng.ent(LASER).unwrap().effects & EF_NODRAW, 0);
    }

    /// A laser tank's beam goes through the player's TraceAttack: a head hit takes four times its
    /// one-second damage and advances the stream for the head-punch roll.
    #[test]
    fn a_laser_tank_head_hit_uses_trace_attack_and_its_random_draw() {
        let mut eng = Double::new(32);
        let mut state = GameState::default();
        spawn(
            &mut state,
            &mut eng,
            LASER,
            &[
                ("classname", "env_laser"),
                ("targetname", "beam"),
                ("texture", "sprites/laserbeam.spr"),
                ("damage", "10"),
            ],
        );
        spawn(
            &mut state,
            &mut eng,
            TANK,
            &[
                ("classname", "func_tanklaser"),
                ("laserentity", "beam"),
                ("firerate", "10"),
                ("origin", "0 0 36"),
            ],
        );
        server_activate(&mut state, &mut eng);
        player_at(&mut eng, [200.0, 0.0, 36.0]);
        eng.trace_blocks.push(TraceBlock {
            hit: PLAYER,
            fraction: 0.5,
            hitgroup: HITGROUP_HEAD,
            ..TraceBlock::default()
        });
        let mut tables = Tables::with_players(&[PLAYER]);
        let src = [0.0, 0.0, 36.0];
        eng.set_time(2.0);
        fire(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            TANK,
            src,
            [1.0, 0.0, 0.0],
            TANK,
        );

        let mut original = Double::new(1);
        original.random = eng.random.clone();
        eng.set_time(2.125);
        fire(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            TANK,
            src,
            [1.0, 0.0, 0.0],
            TANK,
        );
        // TankTrace's circular spread is first; TraceAttack then rolls the head punch.
        let _ = circular_spread(&mut original);
        let punch_roll = original.random_float(-1.0, 1.0);
        // BloodSplat then Player::Pain use the same stream before BeamDamage returns.
        let _ = original.random_long(0, 100);
        let _ = original.random_long(0, 2);
        assert_eq!(eng.ent(PLAYER).unwrap().health, 60.0);
        assert_eq!(eng.ent(PLAYER).unwrap().punchangle[0], -12.0);
        assert_eq!(
            eng.ent(PLAYER).unwrap().punchangle[2],
            (40.0 * punch_roll).clamp(-9.0, 9.0) as f32
        );
        assert_eq!(
            eng.random.random_float(0.0, 1.0),
            original.random.random_float(0.0, 1.0),
            "the head hit consumes its original random draws"
        );
    }

    /// A laser tank with no env_laser of its name is removed at activation, with an error.
    #[test]
    fn a_laser_tank_without_its_laser_is_removed() {
        let mut eng = Double::new(32);
        let mut state = GameState::default();
        spawn(
            &mut state,
            &mut eng,
            TANK,
            &[("classname", "func_tanklaser"), ("laserentity", "none")],
        );
        server_activate(&mut state, &mut eng);
        assert!(eng.marked_for_removal(TANK));
        assert_eq!(
            eng.alerts.last().unwrap(),
            &(
                AlertType::Error,
                "Laser tank with no env_laser!\n".to_string()
            )
        );
    }

    /// CS has no rpg_rocket: the rocket tank's precache and each rocket only take and free an
    /// edict, with their console lines, and the shot still sets m_fireLast.
    #[test]
    fn a_rocket_tank_makes_no_rocket() {
        let mut eng = Double::new(32);
        let mut state = GameState::default();
        spawn(
            &mut state,
            &mut eng,
            TANK,
            &[("classname", "func_tankrocket"), ("firerate", "2")],
        );
        assert_eq!(
            alerts(&eng),
            [
                "Can't create entity: rpg_rocket\n",
                "NULL Ent in UTIL_PrecacheOther classname `rpg_rocket`\n"
            ]
        );
        let mut tables = Tables::with_players(&[]);
        eng.set_time(1.0);
        fire(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            TANK,
            [0.0; 3],
            [1.0, 0.0, 0.0],
            TANK,
        );
        eng.set_time(2.0);
        fire(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            TANK,
            [0.0; 3],
            [1.0, 0.0, 0.0],
            TANK,
        );
        assert_eq!(
            alerts(&eng)[2..],
            [
                "Can't create entity: rpg_rocket\n",
                "NULL Ent in Create!\n",
                "Can't create entity: rpg_rocket\n",
                "NULL Ent in Create!\n"
            ]
        );
        assert_eq!(eng.removed.len(), 3);
        assert_eq!(state.tanks[&TANK].fire_last, 2.0);
    }

    /// The mortar makes one env_explosion of its iMagnitude at the end of its trace, owned by the
    /// tank, however many shots are due.
    #[test]
    fn a_mortar_tank_explodes_at_the_end_of_its_trace() {
        let mut eng = Double::new(32);
        let mut state = GameState::default();
        spawn(
            &mut state,
            &mut eng,
            TANK,
            &[
                ("classname", "func_tankmortar"),
                ("iMagnitude", "50"),
                ("firerate", "4"),
            ],
        );
        assert_eq!(eng.ent(TANK).unwrap().impulse, 50);
        let mut tables = Tables::with_players(&[]);
        eng.set_time(1.0);
        fire(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            TANK,
            [0.0; 3],
            [1.0, 0.0, 0.0],
            TANK,
        );
        eng.set_time(2.0);
        fire(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            TANK,
            [0.0; 3],
            [1.0, 0.0, 0.0],
            TANK,
        );
        let explosions: Vec<u16> = (0..32)
            .filter(|&e| state.kind(e) == Some(Kind::EnvExplosion))
            .collect();
        assert_eq!(explosions.len(), 1);
        assert_eq!(eng.ent(explosions[0]).unwrap().owner, Some(TANK));
        assert_eq!(state.explosions[&explosions[0]].magnitude, 50);
        assert_eq!(state.tanks[&TANK].fire_last, 2.0);
    }

    /// A player who uses the controls takes the tank: their weapons are hidden, and the tank
    /// follows their view and fires while they hold attack. Stepping 30 units off the spot gives
    /// control back.
    #[test]
    fn a_player_on_the_controls_steers_and_fires_the_tank() {
        let mut eng = Double::new(32);
        let mut state = GameState::default();
        spawn(
            &mut state,
            &mut eng,
            TANK,
            &[
                ("classname", "func_tank"),
                ("targetname", "gun"),
                ("spawnflags", "32"),
                ("yawrate", "1000"),
                ("yawrange", "180"),
                ("pitchrate", "1000"),
                ("pitchrange", "60"),
                ("firerate", "5"),
                ("bullet", "2"),
                ("origin", "0 0 36"),
            ],
        );
        spawn(
            &mut state,
            &mut eng,
            CONTROLS,
            &[("classname", "func_tankcontrols"), ("target", "gun")],
        );
        assert_eq!(eng.ent(CONTROLS).unwrap().nextthink, 0.3);
        controls_think(&mut state, &mut eng, CONTROLS);
        assert_eq!(state.tank_controls[&CONTROLS].tank, Some(TANK));
        assert_eq!(
            crate::object_caps::object_caps(&state, &eng, CONTROLS),
            crate::object_caps::FCAP_IMPULSE_USE
        );

        player_at(&mut eng, [64.0, 0.0, 36.0]);
        eng.ent_mut(PLAYER).unwrap().v_angle = [10.0, 30.0, 0.0];
        let mut tables = Tables::with_players(&[PLAYER]);
        let player = tables.players.get_mut(&PLAYER).unwrap();
        player.hud.hide_hud = 0;
        player.active = Some(30);
        let mut actors = tables.actors();
        use_entity(
            &mut state,
            &mut actors,
            &mut eng,
            CONTROLS,
            Some(PLAYER),
            Some(PLAYER),
            UseType::Set(1.0),
        );
        assert_eq!(alerts(&eng), ["using TANK!\n"]);
        assert_eq!(state.tanks[&TANK].controller, Some(PLAYER));
        assert!(has_tank(&state, &eng, &actors.players[&PLAYER]));
        assert_eq!(actors.players[&PLAYER].hud.hide_hud, HIDEHUD_WEAPONS);
        let v = eng.ent(TANK).unwrap();
        assert_eq!(v.nextthink, v.ltime + 0.1);

        eng.set_time(1.0);
        tank_think(&mut state, &mut actors, &mut eng, TANK);
        let v = eng.ent(TANK).unwrap();
        // The view's pitch is negated twice, so the tank pitches toward the view's 10.
        assert_eq!(v.avelocity, [100.0, 300.0, 0.0]);
        assert_eq!(v.nextthink, v.ltime + 0.05);

        eng.ent_mut(PLAYER).unwrap().button = IN_ATTACK;
        post_think(&mut state, &mut actors, &mut eng, PLAYER);
        assert_eq!(tracers(&eng).len(), 1);
        assert_eq!(actors.players[&PLAYER].weapon_volume, LOUD_GUN_VOLUME);
        assert_eq!(state.tanks[&TANK].next_attack, 1.0 + 1.0 / 5.0);
        // The next shot waits for the fire interval.
        post_think(&mut state, &mut actors, &mut eng, PLAYER);
        assert_eq!(tracers(&eng).len(), 1);

        eng.ent_mut(PLAYER).unwrap().origin = [64.0, 30.0, 36.0];
        post_think(&mut state, &mut actors, &mut eng, PLAYER);
        assert_eq!(alerts(&eng)[1..], ["stopped using TANK\n"]);
        assert_eq!(state.tanks[&TANK].controller, None);
        assert_eq!(actors.players[&PLAYER].tank, None);
        assert_eq!(actors.players[&PLAYER].hud.hide_hud, 0);
        assert_eq!(eng.ent(TANK).unwrap().nextthink, 0.0);
    }

    /// The original game keeps HIDEHUD_WEAPONS set when a controller leaves after its active item
    /// went away.
    #[test]
    fn leaving_a_tank_without_an_active_item_keeps_the_weapon_hud_hidden() {
        let mut eng = Double::new(32);
        let mut state = GameState::default();
        state.set_kind(TANK, Kind::FuncTank);
        state.tanks.insert(
            TANK,
            Tank {
                controller: Some(PLAYER),
                ..Tank::default()
            },
        );
        let mut tables = Tables::with_players(&[PLAYER]);
        tables.players.get_mut(&PLAYER).unwrap().hud.hide_hud = HIDEHUD_WEAPONS;

        stop_control(
            &mut state,
            &mut tables.players,
            &Rules::default(),
            &mut eng,
            TANK,
            &Default::default(),
        );

        assert_eq!(
            tables.players[&PLAYER].hud.hide_hud & HIDEHUD_WEAPONS,
            HIDEHUD_WEAPONS
        );
    }

    /// The original game restores the weapon HUD when the departing controller still has its active
    /// item.
    #[test]
    fn leaving_a_tank_with_an_active_item_restores_the_weapon_hud() {
        let mut eng = Double::new(32);
        let mut state = GameState::default();
        state.set_kind(TANK, Kind::FuncTank);
        state.tanks.insert(
            TANK,
            Tank {
                controller: Some(PLAYER),
                ..Tank::default()
            },
        );
        let mut tables = Tables::with_players(&[PLAYER]);
        let player = tables.players.get_mut(&PLAYER).unwrap();
        player.active = Some(30);
        player.hud.hide_hud = HIDEHUD_WEAPONS;

        stop_control(
            &mut state,
            &mut tables.players,
            &Rules::default(),
            &mut eng,
            TANK,
            &Default::default(),
        );

        assert_eq!(tables.players[&PLAYER].hud.hide_hud & HIDEHUD_WEAPONS, 0);
    }

    /// StartControl clears the active gun's zoom before hiding it.
    #[test]
    fn taking_a_tank_while_zoomed_resets_the_players_view() {
        let mut eng = Double::new(32);
        let mut state = GameState::default();
        state.tanks.insert(TANK, Tank::default());
        let mut tables = Tables::with_players(&[PLAYER]);
        let player = tables.players.get_mut(&PLAYER).unwrap();
        player.active = Some(30);
        player.hud.fov = 40;
        player.last_zoom = 40;
        player.resume_zoom = true;
        eng.ent_mut(PLAYER).unwrap().fov = 40.0;

        assert!(start_control(
            &mut state,
            &mut tables.players,
            &mut eng,
            &Rules::default(),
            TANK,
            PLAYER,
            &Default::default()
        ));

        let player = &tables.players[&PLAYER];
        assert_eq!(
            (player.hud.fov, player.last_zoom, player.resume_zoom),
            (90, 90, false)
        );
        assert_eq!(eng.ent(PLAYER).unwrap().fov, 90.0);
    }

    /// The barrel's correction is the angle that atan2 gives as a float, in degrees, and one sum
    /// (AdjustAnglesForBarrel). A double angle gives 0x412dc062.
    #[test]
    fn the_barrel_correction_is_an_angle_of_a_float() {
        let tank = Tank {
            barrel: [0.0, 3.0, 0.0],
            ..Tank::default()
        };
        let mut angles = [0.0, 10.0, 0.0];
        adjust_angles_for_barrel(&tank, &mut angles, 200.0);
        assert_eq!(angles[1].to_bits(), 0x412d_c063);
    }

    /// The bullets since the last shot are cut before they are rounded: 10 s at the float 0.7 are
    /// 6.9999999 bullets.
    #[test]
    fn the_shots_of_a_tank_are_counted_unrounded() {
        let mut eng = Double::new(32);
        eng.set_time(27.564_928);
        let tank = Tank {
            fire_rate: 0.7,
            fire_last: 17.564_928,
            ..Tank::default()
        };
        let mut state = GameState::default();
        state.tanks.insert(TANK, tank);
        assert_eq!(bullet_count(&state, &eng, TANK), 6);
    }

    /// The x87 float-to-int conversion writes INT_MIN for an out-of-range fire count, so every
    /// positive-count tank loop skips it rather than trying Rust's saturated INT_MAX shots.
    #[test]
    fn an_absurd_tank_fire_rate_has_no_positive_shots() {
        let mut eng = Double::new(32);
        eng.set_time(2.0);
        let mut state = GameState::default();
        state.tanks.insert(
            TANK,
            Tank {
                fire_last: 1.0,
                fire_rate: f32::MAX,
                ..Tank::default()
            },
        );
        assert_eq!(bullet_count(&state, &eng, TANK), i32::MIN);
    }

    /// Each coordinate of the barrel's end is one sum, rounded when it is stored.
    #[test]
    fn the_end_of_the_barrel_is_rounded_once() {
        let mut eng = Double::new(32);
        let v = eng.ent_mut(TANK).unwrap();
        v.origin = [172.6, 0.0, 0.0];
        v.angles = [0.0, 45.0, 0.0];
        let tank = Tank {
            barrel: [69.0, 47.0, 0.0],
            ..Tank::default()
        };
        assert_eq!(
            (barrel_position(&tank, &eng, TANK)[0] as f32).to_bits(),
            0x437e_9fd8
        );
    }

    /// An iDamage of 0, which only a handler gives, takes the damage of the bullet type.
    #[test]
    fn a_bullet_with_no_damage_takes_the_one_of_its_type() {
        for (bullet, want) in [
            (Bullet::Player9mm, MON_DMG_9MM),
            (Bullet::PlayerMp5, 12.0),
            (Bullet::Player357, 40.0),
            (Bullet::PlayerBuckshot, 15.0),
            (Bullet::Monster9mm, MON_DMG_9MM),
            (Bullet::MonsterMp5, MON_DMG_MP5),
            (Bullet::Monster12mm, MON_DMG_12MM),
        ] {
            assert_eq!(typed_hit(bullet, 0.25), (want, DMG_BULLET), "{bullet:?}");
        }
        assert_eq!(typed_hit(Bullet::None, 0.25), (50.0, DMG_CLUB));
    }
}
