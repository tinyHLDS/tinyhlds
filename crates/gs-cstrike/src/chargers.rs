//! The wall chargers: func_healthcharger (CWallHealth) and func_recharge (CRecharge). A player
//! holding the use key on one is used about every frame (FCAP_CONTINUOUS_USE, object_caps.rs); a
//! tenth of a second apart, each use gives one point of health or armor from the charger's juice. A
//! quarter of a second with no use turns the charger off, and an empty charger refills after its
//! reactivate delay.

use std::collections::BTreeMap;

use gs_hooks::surface::{EngineApi, EntVars};

use crate::consts::{
    ATTN_NORM, CHAN_ITEM, CHAN_STATIC, DAMAGE_NO, DMG_GENERIC, FL_SPECTATOR, MOVETYPE_PUSH,
    PITCH_NORM, SND_STOP, SOLID_BSP, VOL_NORM,
};
use crate::entity::GameState;
use crate::factory::Keys;
use crate::kind::Kind;
use crate::player::impulse::WEAPON_SUIT_BIT;
use crate::player::{ArmorType, Player};
use crate::trigger::last_value;

/// gSkillData.healthchargerCapacity; the multiplayer skill data keeps it.
const HEALTH_CHARGER_CAPACITY: i32 = 50;
/// gSkillData.suitchargerCapacity.
const SUIT_CHARGER_CAPACITY: i32 = 30;
const HEALTH_CHARGER_RECHARGE_TIME: f32 = 60.0;
const HEV_CHARGER_RECHARGE_TIME: f32 = 30.0;
/// AMOUNT_CHARGE_HEALTH.
const AMOUNT_CHARGE_HEALTH: f32 = 1.0;
/// AMOUNT_CHARGE_ARMOR.
const AMOUNT_CHARGE_ARMOR: f32 = 1.0;
/// MAX_CHARGE_ARMOR.
const MAX_CHARGE_ARMOR: f32 = 100.0;

/// The think a charger runs next. SUB_DoNothing is None.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChargerThink {
    None,
    Off,
    Recharge,
}

/// Which charger a row is, with its samples and its numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChargerClass {
    Health,
    Suit,
}

/// The fields of a CWallHealth or a CRecharge beyond its edict.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Charger {
    pub(crate) class: ChargerClass,
    pub(crate) next_charge: f32,
    pub(crate) reactivate: i32,
    pub(crate) juice: i32,
    pub(crate) on: i32,
    pub(crate) sound_time: f32,
    pub(crate) think: ChargerThink,
}

impl ChargerClass {
    /// The juice of a full charger: the map's `health` for a health charger, or its
    /// `armorvalue` for a suit charger, and the skill's number when that is 0.
    fn capacity(self, eng: &dyn EngineApi, ent: u16) -> i32 {
        let (key, skill) = match self {
            ChargerClass::Health => (
                eng.ent(ent).map_or(0.0, |v| v.health),
                HEALTH_CHARGER_CAPACITY,
            ),
            ChargerClass::Suit => (
                eng.ent(ent).map_or(0.0, |v| v.armorvalue),
                SUIT_CHARGER_CAPACITY,
            ),
        };
        if key != 0.0 {
            key as i32
        } else {
            skill
        }
    }

    /// The looping charge sound that Off stops.
    fn loop_sound(self) -> &'static str {
        match self {
            ChargerClass::Health => "items/medcharge4.wav",
            ChargerClass::Suit => "items/suitcharge1.wav",
        }
    }
}

fn precache_health(eng: &mut dyn EngineApi) {
    eng.precache_sound("items/medshot4.wav");
    eng.precache_sound("items/medshotno1.wav");
    eng.precache_sound("items/medcharge4.wav");
}

fn precache_suit(eng: &mut dyn EngineApi) {
    eng.precache_sound("items/suitcharge1.wav");
    eng.precache_sound("items/suitchargeno1.wav");
    eng.precache_sound("items/suitchargeok1.wav");
}

/// The two are the same but for the precache and the capacity. The
/// `dmdelay` key is the reactivate delay,
/// read with atoi; the keys CBaseToggle::KeyValue reads are not used by a charger.
fn spawn_charger(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
    class: ChargerClass,
) -> bool {
    match class {
        ChargerClass::Health => precache_health(eng),
        ChargerClass::Suit => precache_suit(eng),
    }
    let reactivate = last_value(keys, "dmdelay").map_or(0, crate::entvars::atoi);
    game.set_kind(
        ent,
        match class {
            ChargerClass::Health => Kind::FuncHealthCharger,
            ChargerClass::Suit => Kind::FuncRecharge,
        },
    );
    place(eng, ent);
    if let Some(v) = eng.ent_mut(ent) {
        v.frame = 0.0;
    }
    game.chargers.insert(
        ent,
        Charger {
            class,
            next_charge: 0.0,
            reactivate,
            juice: class.capacity(&*eng, ent),
            on: 0,
            sound_time: 0.0,
            think: ChargerThink::None,
        },
    );
    true
}

/// The body of a charger, which its Spawn and its Restart set alike.
fn place(eng: &mut dyn EngineApi, ent: u16) {
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.solid = SOLID_BSP;
    v.movetype = MOVETYPE_PUSH;
    let (origin, mins, maxs, model) = (v.origin, v.mins, v.maxs, v.model.clone());
    eng.set_origin(ent, origin);
    eng.set_size(ent, mins, maxs);
    eng.set_model(ent, &model);
}

/// The charger is full again a tenth of a second on. A loop that plays goes on until the next
/// Off: the Restart leaves m_iOn alone.
pub(crate) fn charger_restart(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    place(eng, ent);
    let at = ltime(eng, ent) + 0.1;
    set_think(game, eng, ent, ChargerThink::Recharge, at);
}

/// The factory's spawn of a map's `func_healthcharger`.
pub(crate) fn func_healthcharger_spawn(
    g: &mut GameState,
    e: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    spawn_charger(g, e, ent, keys, ChargerClass::Health)
}

/// The factory's spawn of a map's `func_recharge`.
pub(crate) fn func_recharge_spawn(
    g: &mut GameState,
    e: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    spawn_charger(g, e, ent, keys, ChargerClass::Suit)
}

fn emit(eng: &mut dyn EngineApi, ent: u16, chan: i32, sample: &str, vol: f32) {
    eng.emit_sound(ent, chan, sample, vol, ATTN_NORM, 0, PITCH_NORM);
}

fn set_think(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    think: ChargerThink,
    at: f32,
) {
    if let Some(c) = game.chargers.get_mut(&ent) {
        c.think = think;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = at;
    }
}

fn ltime(eng: &dyn EngineApi, ent: u16) -> f32 {
    eng.ent(ent).map_or(0.0, |v| v.ltime)
}

/// A player activator only. The first use of an empty charger turns it off, and the frame of 1
/// keeps later ones from pushing its refill back. With no suit, no juice or no room for one more
/// health the deny sound plays, at most every 0.62 seconds. The activator is resolved from its
/// entvars, so a FireTargets use charges as the use key does: IsPlayer is a CBasePlayer, classname
/// "player", without FL_SPECTATOR.
pub(crate) fn health_charger_use(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
    hooks: &gs_hooks::CombatHooks,
) {
    let Some(activator) = activator else {
        return;
    };
    if !asked_player(hooks, eng, activator) {
        return;
    }
    let Some(c) = game.chargers.get(&ent).copied() else {
        return;
    };
    off_when_empty(game, eng, ent, c.juice);
    let takes = eng
        .ent(activator)
        .is_some_and(|v| v.weapons & WEAPON_SUIT_BIT != 0 && can_take_health(v));
    let now = eng.time();
    if c.juice <= 0 || !takes {
        let Some(c) = game.chargers.get_mut(&ent) else {
            return;
        };
        if now >= c.sound_time {
            c.sound_time = now + 0.62;
            emit(eng, ent, CHAN_ITEM, "items/medshotno1.wav", VOL_NORM);
        }
        return;
    }
    let at = ltime(eng, ent) + 0.25;
    set_think(game, eng, ent, ChargerThink::Off, at);
    let Some(c) = game.chargers.get_mut(&ent) else {
        return;
    };
    if c.next_charge >= now {
        return;
    }
    if c.on == 0 {
        c.on += 1;
        emit(eng, ent, CHAN_ITEM, "items/medshot4.wav", VOL_NORM);
        c.sound_time = now + 0.56;
    }
    if c.on == 1 && now >= c.sound_time {
        c.on += 1;
        emit(eng, ent, CHAN_STATIC, "items/medcharge4.wav", VOL_NORM);
    }
    // CBasePlayer::TakeHealth, so the heal runs under take_health's chain.
    let healed = hooks.take_health.dispatch(
        &mut (),
        eng,
        activator,
        AMOUNT_CHARGE_HEALTH,
        DMG_GENERIC,
        |_, eng, ent, health, _| take_generic_health(eng, ent, health),
    );
    if healed {
        if let Some(c) = game.chargers.get_mut(&ent) {
            c.juice -= 1;
        }
    }
    if let Some(c) = game.chargers.get_mut(&ent) {
        c.next_charge = now + 0.1;
    }
}

/// IsPlayer of an edict: a player's, and not a spectator's.
fn asked_player(hooks: &gs_hooks::CombatHooks, eng: &mut dyn EngineApi, ent: u16) -> bool {
    let own = eng
        .ent(ent)
        .is_some_and(|v| v.classname == "player" && v.flags & FL_SPECTATOR == 0);
    crate::questions::is_player(hooks, eng, ent, own)
}

/// Of one charge, the only amount it is asked for: the whole point fits under the max health.
fn can_take_health(v: &EntVars) -> bool {
    f64::from(v.health) + f64::from(AMOUNT_CHARGE_HEALTH) <= f64::from(v.max_health)
}

/// The first use of an empty charger shows it off. At frame 1 it is filling up already.
fn off_when_empty(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, juice: i32) {
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    if juice <= 0 && v.frame != 1.0 {
        v.frame = 1.0;
        off(game, eng, ent);
    }
}

/// with DMG_GENERIC, over CBaseMonster::TakeHealth. DMG_GENERIC is 0, so m_bitsDamageType keeps
/// every bit and only the entvars change: nothing for DAMAGE_NO or at max health, else the health
/// rises, capped at max_health.
fn take_generic_health(eng: &mut dyn EngineApi, ent: u16, health: f32) -> bool {
    debug_assert_eq!(DMG_GENERIC, 0);
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    if v.takedamage == DAMAGE_NO || v.health >= v.max_health {
        return false;
    }
    v.health += health;
    if v.health > v.max_health {
        v.health = v.max_health;
    }
    true
}

/// As CWallHealth::Use. A player with 100 armor hears the deny sound. Each charge with the
/// activator under 100
/// armor takes one juice and gives one armor, and who wore none has a kevlar vest from then on.
/// The volume of the samples is the double literal 0.85.
pub(crate) fn recharge_use(
    game: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
    hooks: &gs_hooks::CombatHooks,
) {
    let Some(activator) = activator else {
        return;
    };
    if !asked_player(hooks, eng, activator) {
        return;
    }
    let Some(c) = game.chargers.get(&ent).copied() else {
        return;
    };
    off_when_empty(game, eng, ent, c.juice);
    let takes = eng
        .ent(activator)
        .is_some_and(|v| v.weapons & WEAPON_SUIT_BIT != 0 && v.armorvalue < MAX_CHARGE_ARMOR);
    let now = eng.time();
    let vol = 0.85_f64 as f32;
    if c.juice <= 0 || !takes {
        let Some(c) = game.chargers.get_mut(&ent) else {
            return;
        };
        if c.sound_time <= now {
            c.sound_time = now + 0.62;
            emit(eng, ent, CHAN_ITEM, "items/suitchargeno1.wav", vol);
        }
        return;
    }
    let at = ltime(eng, ent) + 0.25;
    set_think(game, eng, ent, ChargerThink::Off, at);
    let Some(c) = game.chargers.get_mut(&ent) else {
        return;
    };
    if c.next_charge >= now {
        return;
    }
    if c.on == 0 {
        c.on += 1;
        emit(eng, ent, CHAN_ITEM, "items/suitchargeok1.wav", vol);
        c.sound_time = now + 0.56;
    }
    if c.on == 1 && c.sound_time <= now {
        c.on += 1;
        emit(eng, ent, CHAN_STATIC, "items/suitcharge1.wav", vol);
    }
    if let Some(v) = eng.ent_mut(activator) {
        if v.armorvalue < MAX_CHARGE_ARMOR {
            if let Some(p) = players.get_mut(&activator) {
                if p.kevlar == ArmorType::None {
                    p.kevlar = ArmorType::Vest;
                }
            }
            c.juice -= 1;
            v.armorvalue += AMOUNT_CHARGE_ARMOR;
            if v.armorvalue > MAX_CHARGE_ARMOR {
                v.armorvalue = MAX_CHARGE_ARMOR;
            }
        }
    }
    c.next_charge = now + 0.1;
}

/// The two are the same with their own sample and delay. The loop
/// stops, and an empty charger refills after its reactivate delay (the rule's recharge time
/// when the map gives none) on its own clock.
fn off(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(c) = game.chargers.get_mut(&ent) else {
        return;
    };
    if c.on > 1 {
        eng.emit_sound(
            ent,
            CHAN_STATIC,
            c.class.loop_sound(),
            0.0,
            0.0,
            SND_STOP,
            PITCH_NORM,
        );
    }
    c.on = 0;
    if c.juice == 0 {
        // Both rules give a positive time, so the early return never runs.
        let rule = match c.class {
            ChargerClass::Health => HEALTH_CHARGER_RECHARGE_TIME,
            ChargerClass::Suit => HEV_CHARGER_RECHARGE_TIME,
        } as i32;
        if c.reactivate <= 0 {
            c.reactivate = rule;
        }
        let at = ltime(eng, ent) + c.reactivate as f32;
        set_think(game, eng, ent, ChargerThink::Recharge, at);
    } else {
        c.think = ChargerThink::None;
    }
}

/// The suit charger makes no sound.
fn recharge(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(c) = game.chargers.get_mut(&ent) else {
        return;
    };
    if c.class == ChargerClass::Health {
        emit(eng, ent, CHAN_ITEM, "items/medshot4.wav", VOL_NORM);
    }
    c.juice = c.class.capacity(&*eng, ent);
    c.think = ChargerThink::None;
    if let Some(v) = eng.ent_mut(ent) {
        v.frame = 0.0;
    }
}

/// The think of a charger: Off, Recharge or SUB_DoNothing.
pub(crate) fn think(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    match game.chargers.get(&ent).map(|c| c.think) {
        Some(ChargerThink::Off) => off(game, eng, ent),
        Some(ChargerThink::Recharge) => recharge(game, eng, ent),
        _ => {}
    }
}

#[cfg(test)]
mod tests;
