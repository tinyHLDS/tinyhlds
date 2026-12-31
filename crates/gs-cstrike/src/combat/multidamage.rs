//! The damage queue of one shot (gMultiDamage). A shot that passes through several entities queues
//! each one's damage and hurts it once, when the next entity is added or the shot ends.

use gs_hooks::surface::EngineApi;

use crate::actors::Actors;
use crate::combat::damage;
use crate::consts::{DAMAGE_NO, DEAD_DEAD, MOVETYPE_STEP, MOVETYPE_WALK, SOLID_TRIGGER};
use crate::entity::GameState;
use crate::fire::util_remove;
use crate::kind::Kind;
use crate::pathtrack::{pushed, unit, unrounded};
use crate::{airtank, breakable, buttons, cycler, hostage, pushable, sprite};

/// The queue: the entity the damage is for, its summed damage and the damage bits.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct MultiDamage {
    /// `hEntity`: None when the queue is clear.
    pub(crate) entity: Option<u16>,
    /// `amount`: the damage the entity takes.
    pub(crate) amount: f32,
    /// `type`: the damage bits of every hit queued.
    pub(crate) bits: i32,
}

pub(crate) fn clear(state: &mut GameState, eng: &mut dyn EngineApi, hooks: &gs_hooks::CombatHooks) {
    hooks.clear_multi_damage.dispatch(&mut (), eng, |_, _| {
        state.multi_damage = MultiDamage::default()
    });
}

/// A hit on another entity first applies the
/// queued damage, then the queue takes the new entity with an amount of zero.
pub(crate) fn add(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    inflictor: u16,
    victim: u16,
    damage: f32,
    bits: i32,
) {
    let hooks = actors.hooks;
    hooks.add_multi_damage.dispatch(
        &mut (),
        eng,
        inflictor,
        victim,
        damage,
        bits,
        |_, eng, inflictor, victim, damage, bits| {
            add_port(state, actors, eng, inflictor, victim, damage, bits)
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn add_port(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    inflictor: u16,
    victim: u16,
    damage: f32,
    bits: i32,
) {
    state.multi_damage.bits |= bits;
    if state.multi_damage.entity != Some(victim) {
        // UNDONE: wrong attacker, as the original has it. An empty queue hurts nobody.
        if state.multi_damage.entity.is_some() {
            apply(state, actors, eng, inflictor, inflictor);
        }
        state.multi_damage.entity = Some(victim);
        state.multi_damage.amount = 0.0;
    }
    state.multi_damage.amount += damage;
}

/// hurts the queued entity. The queue is not cleared, as in the original; ClearMultiDamage does
/// that.
pub(crate) fn apply(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    inflictor: u16,
    attacker: u16,
) {
    let hooks = actors.hooks;
    hooks.apply_multi_damage.dispatch(
        &mut (),
        eng,
        inflictor,
        attacker,
        |_, eng, inflictor, attacker| apply_port(state, actors, eng, inflictor, attacker),
    );
}

#[allow(clippy::too_many_arguments)]
fn apply_port(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    inflictor: u16,
    attacker: u16,
) {
    let Some(victim) = state.multi_damage.entity else {
        return;
    };
    let (damage, bits) = (state.multi_damage.amount, state.multi_damage.bits);
    take_damage(
        state, actors, eng, victim, inflictor, attacker, damage, bits,
    );
    // ResetDmgPenetrationLevel
    if let Some(player) = actors.players.get_mut(&victim) {
        player.penetration_level = 0;
    }
}

/// The TakeDamage the queue calls on `victim`, the one dispatch of every damage. A player takes it
/// in damage.rs; a breakable and a pushable in their modules; a cycler in cycler.rs. A dead HEV
/// suit takes CBaseMonster's corpse-damage path in player_ents.rs. Buttons use their own TakeDamage
/// body, as does the cycler sprite; any other kind is CBaseEntity::TakeDamage (entity_take_damage).
#[allow(clippy::too_many_arguments)] // The engine's TakeDamage takes the same eight values.
pub(crate) fn take_damage(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    inflictor: u16,
    attacker: u16,
    damage: f32,
    bits: i32,
) -> bool {
    // A player's chain runs inside CBasePlayer::TakeDamage, which falls, water and poison
    // call without coming through here.
    if actors.players.contains_key(&victim) {
        return damage::player_take_damage(
            state, actors, eng, victim, inflictor, attacker, damage, bits,
        );
    }
    take_damage_chain(
        state, actors, eng, victim, inflictor, attacker, damage, bits,
    )
}

/// The Combat `take_damage` chain around the function of the victim's kind.
#[allow(clippy::too_many_arguments)]
pub(crate) fn take_damage_chain(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    inflictor: u16,
    attacker: u16,
    damage: f32,
    bits: i32,
) -> bool {
    let hooks = actors.hooks;
    hooks.take_damage.dispatch(
        &mut (),
        eng,
        victim,
        inflictor,
        attacker,
        damage,
        bits,
        |_, eng, victim, inflictor, attacker, damage, bits| {
            by_kind(
                state, actors, eng, victim, inflictor, attacker, damage, bits,
            )
        },
    )
}

/// The TakeDamage of `victim` by its kind, under the Combat `take_damage` chain that
/// `take_damage` runs it in.
#[allow(clippy::too_many_arguments)] // The engine's TakeDamage takes the same eight values.
fn by_kind(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    inflictor: u16,
    attacker: u16,
    damage: f32,
    bits: i32,
) -> bool {
    if actors.players.contains_key(&victim) {
        // The chain is already running: no second chain, no second bot hook.
        return damage::player_damage(
            state, actors, eng, victim, inflictor, attacker, damage, bits,
        );
    }
    match state.kind(victim) {
        Some(Kind::Breakable) => breakable::take_damage(
            state,
            &mut *actors,
            eng,
            victim,
            inflictor,
            attacker,
            damage,
            bits,
        ),
        Some(Kind::FuncPushable) => pushable::take_damage(
            state,
            &mut *actors,
            eng,
            victim,
            inflictor,
            attacker,
            damage,
            bits,
        ),
        Some(Kind::GenericCycler) => cycler::cycler_take_damage(actors.hooks, state, eng, victim),
        Some(Kind::ItemAirtank) => {
            airtank::take_damage(state, actors, eng, victim, inflictor, attacker, damage)
        }
        Some(Kind::Hostage) => hostage::take_damage(state, actors, eng, victim, attacker, damage),
        Some(Kind::FuncButton | Kind::FuncRotButton) => {
            buttons::button_take_damage(state, actors, eng, victim, attacker)
        }
        Some(Kind::ButtonTarget) => {
            buttons::button_target_take_damage(state, actors, eng, victim, attacker);
            true
        }
        Some(Kind::CyclerSprite) => sprite::cycler_sprite_take_damage(state, eng, victim),
        Some(Kind::FuncGunTarget) => {
            crate::functrain::gun_target_take_damage(state, actors, eng, victim, damage)
        }
        Some(Kind::MonsterHevSuitDead) => crate::player_ents::dead_hev_suit_take_damage(
            actors.hooks,
            state,
            eng,
            victim,
            inflictor,
            attacker,
            damage,
            bits,
        ),
        _ => entity_take_damage(state, eng, victim, inflictor, attacker, damage),
    }
}

/// Nothing for an entity with takedamage DAMAGE_NO. The attack direction is from the bmodel center
/// to the inflictor (both branches of are the same). A walking or stepping victim is pushed away
/// from the inflictor's center, unless the attacker is a trigger or there is no inflictor: the
/// force is computed in double (the 72.0 literal), stored as float and capped at 1000. The health
/// drops by the damage, and at zero or less the entity is Killed: no damage, dead, removed. FALSE
/// then, TRUE otherwise.
fn entity_take_damage(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    victim: u16,
    inflictor: u16,
    attacker: u16,
    damage: f32,
) -> bool {
    let Some(v) = eng.ent(victim) else {
        return false;
    };
    if v.takedamage == DAMAGE_NO {
        return false;
    }
    let (absmin, size, origin, movetype) = (v.absmin, v.size, v.origin, v.movetype);
    let (inflictor_origin, inflictor_mid) = eng.ent(inflictor).map_or(([0.0; 3], [0.0; 3]), |i| {
        (
            i.origin,
            [0, 1, 2].map(|k| (f64::from(i.absmin[k]) + f64::from(i.absmax[k])) * 0.5),
        )
    });
    let bmodel_origin = [0, 1, 2].map(|k| absmin[k] + size[k] * 0.5);
    state.attack_dir = unit(unrounded(inflictor_origin, bmodel_origin));

    let attacker_is_trigger = eng.ent(attacker).is_some_and(|a| a.solid == SOLID_TRIGGER);
    if inflictor != 0
        && (movetype == MOVETYPE_WALK || movetype == MOVETYPE_STEP)
        && !attacker_is_trigger
    {
        let way = [0, 1, 2].map(|k| f64::from(origin[k]) - inflictor_mid[k]);
        let volume = f64::from(size[0]) * f64::from(size[1]) * f64::from(size[2]);
        let mut force = (f64::from(damage) * (32.0 * 32.0 * 72.0 / volume) * 5.0) as f32;
        if force > 1000.0 {
            force = 1000.0;
        }
        if let Some(v) = eng.ent_mut(victim) {
            v.velocity = pushed(v.velocity, way, force);
        }
    }

    let health = eng.ent_mut(victim).map_or(0.0, |v| {
        v.health -= damage;
        v.health
    });
    if health <= 0.0 {
        if let Some(v) = eng.ent_mut(victim) {
            v.takedamage = DAMAGE_NO;
            v.deadflag = DEAD_DEAD;
        }
        util_remove(state, eng, victim);
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::consts::{
        DAMAGE_NO, DAMAGE_YES, DEAD_DEAD, DMG_BLAST, DMG_BULLET, DMG_CLUB, DMG_CRUSH, DMG_FALL,
        DMG_NEVERGIB, DMG_SONIC, EF_NODRAW, EF_NOINTERP, MOVETYPE_NONE, MOVETYPE_PUSH,
        RENDER_TRANS_TEXTURE, SOLID_BBOX, SOLID_NOT,
    };
    use crate::double::Double;
    use crate::multiplay::Rules;
    use crate::player::{Ids, Player};

    /// Two players, 7 and 8, that the queue can hurt.
    fn two_players(eng: &mut Double) -> (BTreeMap<u16, Player>, Rules, Ids) {
        let mut players = BTreeMap::new();
        for ent in [7, 8] {
            players.insert(ent, Player::default());
            let v = eng.ent_mut(ent).expect("an edict");
            v.takedamage = DAMAGE_YES;
            v.health = 100.0;
        }
        (players, Rules::default(), Ids::default())
    }

    fn health(eng: &mut Double, ent: u16) -> f32 {
        eng.ent(ent).expect("an edict").health
    }

    /// Adding a second entity applies the first one's sum: 10 and 5 on player 7 make 15, which the
    /// switch to player 8 hands to TakeDamage, and player 8's 3 is applied by the last
    /// ApplyMultiDamage.
    #[test]
    fn a_second_entity_applies_the_first_entitys_sum_first() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let (mut players, mut rules, ids) = two_players(&mut eng);
        let mut actors = Actors {
            players: &mut players,
            rules: &mut rules,
            ids: &ids,
            hooks: &gs_hooks::CombatHooks::default(),
        };
        add(&mut state, &mut actors, &mut eng, 1, 7, 10.0, DMG_BULLET);
        add(&mut state, &mut actors, &mut eng, 1, 7, 5.0, DMG_NEVERGIB);
        assert_eq!(state.multi_damage.entity, Some(7));
        assert_eq!(state.multi_damage.amount, 15.0);
        assert_eq!(
            health(&mut eng, 7),
            100.0,
            "the queue holds player 7's damage"
        );

        add(&mut state, &mut actors, &mut eng, 1, 8, 3.0, DMG_BULLET);
        assert_eq!(
            health(&mut eng, 7),
            85.0,
            "player 7 took its 15 when the switch came"
        );
        assert_eq!(health(&mut eng, 8), 100.0);
        assert_eq!(state.multi_damage.entity, Some(8));
        assert_eq!(state.multi_damage.amount, 3.0);

        apply(&mut state, &mut actors, &mut eng, 1, 1);
        assert_eq!(health(&mut eng, 8), 97.0, "player 8 took its 3");
        assert_eq!(state.multi_damage.bits, DMG_BULLET | DMG_NEVERGIB);
    }

    /// Clear leaves no entity, so an apply after it does nothing.
    #[test]
    fn a_cleared_queue_applies_nothing() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let (mut players, mut rules, ids) = two_players(&mut eng);
        let mut actors = Actors {
            players: &mut players,
            rules: &mut rules,
            ids: &ids,
            hooks: &gs_hooks::CombatHooks::default(),
        };
        add(&mut state, &mut actors, &mut eng, 1, 7, 10.0, DMG_BULLET);
        clear(&mut state, &mut eng, actors.hooks);
        apply(&mut state, &mut actors, &mut eng, 1, 1);
        assert_eq!(health(&mut eng, 7), 100.0, "a cleared queue hurts nobody");
        assert_eq!(state.multi_damage, MultiDamage::default());
    }

    /// Pins CBaseEntity::TakeDamage and CBaseEntity::Killed, for an entity of no kind that the map
    /// made shootable. A stepping victim of the player's size (32 x 32 x 72) is pushed by damage *
    /// 5 away from the inflictor's center; the health drops; and at zero it is removed.
    #[test]
    fn a_shootable_entity_of_no_kind_takes_the_base_damage_and_dies() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let (mut players, mut rules, ids) = two_players(&mut eng);
        {
            let v = eng.ent_mut(9).expect("an edict");
            v.takedamage = DAMAGE_YES;
            v.health = 30.0;
            v.movetype = MOVETYPE_STEP;
            v.origin = [100.0, 0.0, 0.0];
            v.size = [32.0, 32.0, 72.0];
            v.absmin = [84.0, -16.0, -36.0];
        }
        let mut actors = Actors {
            players: &mut players,
            rules: &mut rules,
            ids: &ids,
            hooks: &gs_hooks::CombatHooks::default(),
        };
        assert!(take_damage(
            &mut state,
            &mut actors,
            &mut eng,
            9,
            7,
            7,
            10.0,
            DMG_BULLET
        ));
        let v = eng.ent(9).expect("an edict");
        assert_eq!(v.health, 20.0);
        assert_eq!(v.velocity, [50.0, 0.0, 0.0]);
        assert_eq!(state.attack_dir, [-1.0, 0.0, 0.0]);

        assert!(!take_damage(
            &mut state,
            &mut actors,
            &mut eng,
            9,
            7,
            7,
            25.0,
            DMG_BULLET
        ));
        assert!(
            eng.marked_for_removal(9),
            "Killed marks it for the engine pass"
        );
    }

    /// The middle of the inflictor, the direction and the volume stay unrounded, and the pushed
    /// velocity is rounded once.
    #[test]
    fn a_stepping_entity_is_pushed_with_one_rounding() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let v = eng.ent_mut(9).expect("an edict");
        v.takedamage = DAMAGE_YES;
        v.health = 30.0;
        v.movetype = MOVETYPE_STEP;
        v.origin = [190.1, -195.8, 283.3];
        v.velocity = [36.4, -31.0, -10.3];
        v.size = [34.29, 35.51, 48.81];
        let v = eng.ent_mut(7).expect("an edict");
        v.absmin = [-44.6, 73.4, 80.6];
        v.absmax = [-11.899_998, 106.100_006, 113.3];
        assert!(entity_take_damage(&mut state, &mut eng, 9, 7, 7, 11.9));
        assert_eq!(
            eng.ent(9).expect("an edict").velocity.map(f32::to_bits),
            [0x4298_68a3, 0xc2a6_1bfd, 0x41bd_5df9]
        );
    }

    /// Only what walks or steps is pushed, not by the world and not by a trigger.
    #[test]
    fn a_thing_that_does_not_walk_is_hurt_but_not_pushed() {
        for (inflictor, movetype, solid, pushed) in [
            (7, MOVETYPE_STEP, SOLID_BBOX, true),
            (7, MOVETYPE_WALK, SOLID_BBOX, true),
            (7, MOVETYPE_PUSH, SOLID_BBOX, false),
            (0, MOVETYPE_STEP, SOLID_BBOX, false),
            (7, MOVETYPE_STEP, SOLID_TRIGGER, false),
        ] {
            let mut eng = Double::new(16);
            let v = eng.ent_mut(9).expect("an edict");
            (v.takedamage, v.health, v.movetype) = (DAMAGE_YES, 30.0, movetype);
            (v.origin, v.size) = ([100.0, 0.0, 0.0], [32.0, 32.0, 72.0]);
            eng.ent_mut(8).expect("an edict").solid = solid;
            let mut state = GameState::default();
            assert!(entity_take_damage(
                &mut state, &mut eng, 9, inflictor, 8, 10.0
            ));
            let v = eng.ent(9).expect("an edict");
            let speed = if pushed { 50.0 } else { 0.0 };
            assert_eq!((v.health, v.velocity), (20.0, [speed, 0.0, 0.0]));
        }
    }

    const SUIT: u16 = 9;
    const BLAST: u16 = 7;

    /// A dead HEV suit with 4 health at 12 s, and what hurts it 10 units to its left.
    fn dead_suit(hgibs: &str) -> (GameState, Double) {
        let mut state = GameState::default();
        let mut eng = Double::new(32);
        eng.set_time(12.0);
        eng.cvar_register("violence_hgibs", hgibs, 0);
        state.set_kind(SUIT, Kind::MonsterHevSuitDead);
        let v = eng.ent_mut(SUIT).expect("a corpse edict");
        v.classname = "monster_hevsuit_dead".to_string();
        v.takedamage = DAMAGE_YES;
        v.deadflag = DEAD_DEAD;
        v.health = 4.0;
        v.absmin = [8.0, -2.0, -2.0];
        v.absmax = [12.0, 2.0, 2.0];
        let v = eng.ent_mut(BLAST).expect("an inflictor");
        v.absmin = [-2.0, -2.0, 8.0];
        v.absmax = [2.0, 2.0, 12.0];
        (state, eng)
    }

    fn hurt_suit(state: &mut GameState, eng: &mut Double, damage: f32, bits: i32) -> bool {
        let mut tables = crate::actors::Tables::with_players(&[]);
        let actors = &mut tables.actors();
        take_damage(state, actors, eng, SUIT, BLAST, BLAST, damage, bits)
    }

    fn sounds(eng: &Double) -> Vec<&str> {
        eng.sounds.iter().map(|sound| sound.2.as_str()).collect()
    }

    /// DeadTakeDamage: each hit turns the attack direction, only DMG_GIB_CORPSE takes health, and a
    /// tenth of the damage at a time. `0.1` is a double.
    #[test]
    fn a_dead_hev_suit_loses_a_tenth_of_corpse_damage() {
        for bits in [DMG_CRUSH, DMG_FALL, DMG_BLAST, DMG_SONIC, DMG_CLUB] {
            let (mut state, mut eng) = dead_suit("1");
            assert!(hurt_suit(&mut state, &mut eng, 3.0, bits));
            assert_eq!(eng.ent(SUIT).expect("the suit").health, 3.7, "{bits}");
            assert!(!hurt_suit(&mut state, &mut eng, 3.7, bits));
            assert_eq!(eng.ent(SUIT).expect("the suit").health, -50.0, "{bits}");
        }
        let (mut state, mut eng) = dead_suit("1");
        assert!(hurt_suit(&mut state, &mut eng, 10.0, DMG_BULLET));
        assert_eq!(state.attack_dir, [-1.0, 0.0, 0.0]);
        assert_eq!(eng.ent(SUIT).expect("the suit").health, 4.0);
        assert!(eng.sounds.is_empty(), "a bullet leaves a corpse alone");
    }

    /// Killed with GIB_ALWAYS: it clears the weapon sound before the gib sound, throws a skull and
    /// four gibs, and removes the body at the next think.
    #[test]
    fn a_dead_hev_suit_gibs() {
        let (mut state, mut eng) = dead_suit("1");
        eng.ent_mut(SUIT).expect("the suit").deadflag = 1;
        assert!(!hurt_suit(&mut state, &mut eng, 4.0, DMG_BLAST));
        let v = eng.ent(SUIT).expect("the gibbed corpse");
        assert_eq!((v.takedamage, v.solid), (DAMAGE_NO, SOLID_NOT));
        assert_eq!((v.effects, v.deadflag), (EF_NODRAW, DEAD_DEAD));
        assert_eq!(v.nextthink, 12.0, "the body goes this frame");
        assert_eq!(sounds(&eng), ["common/null.wav", "common/bodysplat.wav"]);
        assert_eq!(state.gibs.len(), 5, "one skull and four human gibs");
        assert!(!hurt_suit(&mut state, &mut eng, 4.0, DMG_BLAST));
        assert_eq!(state.gibs.len(), 5, "a gibbed body takes no more damage");
    }

    /// FadeMonster and SUB_FadeOut: seven alpha each tick, then SUB_Remove. A think that was set
    /// before gives way to the fade.
    #[test]
    fn a_dead_hev_suit_fades_when_human_gibs_are_disabled() {
        let (mut state, mut eng) = dead_suit("0");
        state.removing.insert(SUIT);
        assert!(!hurt_suit(&mut state, &mut eng, 4.0, DMG_BLAST));
        assert!(!state.removing.contains(&SUIT));
        let v = eng.ent(SUIT).expect("the fading corpse");
        assert_eq!(
            (v.takedamage, v.solid, v.movetype),
            (DAMAGE_NO, SOLID_NOT, MOVETYPE_NONE)
        );
        assert_ne!(v.effects & EF_NOINTERP, 0);
        assert_eq!(
            (v.rendermode, v.renderamt, v.nextthink),
            (RENDER_TRANS_TEXTURE, 255.0, 12.1)
        );
        assert_eq!(sounds(&eng), ["common/null.wav"]);
        assert!(state.gibs.is_empty());

        for tick in 1..=36 {
            crate::player_ents::dead_hev_suit_think(&mut state, &mut eng, SUIT);
            let alpha = eng.ent(SUIT).expect("the fading corpse").renderamt;
            assert_eq!(alpha, 255.0 - 7.0 * tick as f32);
        }
        assert!(!state.removing.contains(&SUIT));
        crate::player_ents::dead_hev_suit_think(&mut state, &mut eng, SUIT);
        let v = eng.ent(SUIT).expect("the faded corpse");
        assert_eq!((v.renderamt, v.nextthink), (0.0, 12.2));
        assert!(state.removing.contains(&SUIT) && state.dead_hev_fades.is_empty());
    }

    /// A body that already has a render mode keeps it and its alpha.
    #[test]
    fn a_see_through_dead_hev_suit_fades_from_its_own_alpha() {
        let (mut state, mut eng) = dead_suit("0");
        let v = eng.ent_mut(SUIT).expect("the suit");
        (v.rendermode, v.renderamt) = (5, 100.0);
        assert!(!hurt_suit(&mut state, &mut eng, 4.0, DMG_BLAST));
        let v = eng.ent(SUIT).expect("the fading corpse");
        assert_eq!((v.rendermode, v.renderamt), (5, 100.0));
        state.forget(SUIT);
        assert!(
            state.dead_hev_fades.is_empty(),
            "the next owner of the slot"
        );
    }
}
