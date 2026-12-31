//! item_airtank (CAirtank): a tank a player touches for 12 more seconds of air. It is empty for 30
//! seconds after a touch, and fires its targets when it empties and when it fills. Its row of
//! `GameState::airtanks` is m_state, 1 for full.
//!
//! CAirtank is a CGrenade: a hit is CBaseMonster's TraceAttack and TakeDamage with no blood, and at
//! 0 health CAirtank::Killed explodes it as CGrenade::Explode does, the flashbang's explosion. From
//! then its think is the grenade's Smoke, kept in a `GameState::grenades` row.

use gs_hooks::surface::EngineApi;

use crate::actors::Actors;
use crate::combat::damage::attack_dir;
use crate::consts::{
    ATTN_NORM, CHAN_BODY, CHAN_VOICE, DAMAGE_YES, FL_MONSTER, MOVETYPE_FLY, PITCH_NORM, SOLID_BBOX,
    VOL_NORM,
};
use crate::consts::{DAMAGE_NO, IGNORE_MONSTERS};
use crate::entity::GameState;
use crate::factory::Keys;
use crate::fire::use_targets;
use crate::grenade::{self, Grenade, GrenadeThink};
use crate::kind::{Kind, UseType};

fn precache(eng: &mut dyn EngineApi) {
    eng.precache_model("models/w_oxygen.mdl");
    eng.precache_sound("doors/aliendoor3.wav");
}

/// The `delay` and `killtarget` keys are CBaseDelay's, which CBaseMonster::KeyValue reaches through
/// CBaseToggle.
pub(crate) fn item_airtank_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    precache(eng);
    game.set_kind(ent, Kind::ItemAirtank);
    game.delays.insert(ent, crate::trigger::delay_fields(keys));
    game.airtanks.insert(ent, 1);
    if let Some(v) = eng.ent_mut(ent) {
        v.movetype = MOVETYPE_FLY;
        v.solid = SOLID_BBOX;
    }
    eng.set_model(ent, "models/w_oxygen.mdl");
    eng.set_size(ent, [-16.0, -16.0, 0.0], [16.0, 16.0, 36.0]);
    let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
    eng.set_origin(ent, origin);
    if let Some(v) = eng.ent_mut(ent) {
        v.flags |= FL_MONSTER;
        v.takedamage = DAMAGE_YES;
        v.health = 20.0;
        v.dmg = 50.0;
    }
    true
}

/// for the tank. A tank never has DEAD_DEAD, so IsAlive holds and DeadTakeDamage is never reached,
/// and its PainSound is CBaseMonster's empty one. The attack direction, normalized twice as the
/// original does, is from the tank's center to 10 units under the inflictor's. The health drops by
/// the damage, and at 0 or less the tank is Killed and FALSE is returned. m_bitsDamageType,
/// m_vecEnemyLKP and the damage conditions have no reader for a tank, and MakeIdealYaw is empty, so
/// they are not kept.
pub(crate) fn take_damage(
    game: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    inflictor: u16,
    attacker: u16,
    damage: f32,
) -> bool {
    let Some(v) = eng.ent(ent) else {
        return false;
    };
    if v.takedamage == DAMAGE_NO {
        return false;
    }
    if let Some(dir) = attack_dir(actors.hooks, eng, ent, inflictor) {
        game.attack_dir = dir;
    }
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    v.health -= damage;
    if v.health <= 0.0 {
        killed(game, actors, eng, ent, attacker);
        return false;
    }
    true
}

/// The attacker becomes the owner, and the tank explodes through CGrenade::Explode: a trace 32
/// units down from its origin, then the flashbang's explosion with DMG_BLAST. Its think is then the
/// grenade's Smoke.
pub(crate) fn killed(
    game: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    attacker: u16,
) {
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.owner = Some(attacker);
    let origin = v.origin;
    let end = [origin[0], origin[1], origin[2] - 32.0];
    let tr = eng.trace_line(origin, end, IGNORE_MONSTERS, Some(ent));
    // The grenade fields of the CGrenade the tank is: none is read but the think.
    game.grenades.insert(
        ent,
        Grenade {
            bounce_count: 0,
            usevent: 0,
            think: GrenadeThink::Tumble,
            light_smoke: false,
            smoke_detonate: [0.0; 3],
            smoke_puffs: 0,
            smoke_angle: 0,
            team: 0,
            c4: None,
        },
    );
    grenade::explode_flash(game, actors, eng, ent, &tr);
}

/// The tank is full again and fires its targets, with itself as the activator. A tank that has
/// exploded runs the grenade's think instead (SetThink(&CGrenade::Smoke)).
pub(crate) fn think(
    game: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    if game.grenades.contains_key(&ent) {
        grenade::grenade_think(game, actors, eng, ent);
        return;
    }
    game.airtanks.insert(ent, 1);
    use_targets(game, actors, eng, ent, Some(ent), UseType::Toggle);
}

/// A player touching an empty tank hears the no-air sound. A full tank gives 12 seconds of
/// air, empties for 30 seconds and fires its targets.
pub(crate) fn touch(
    game: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    other: u16,
) {
    let own = actors.players.contains_key(&other);
    if !crate::questions::is_player(actors.hooks, eng, other, own)
        || !actors.players.contains_key(&other)
    {
        return;
    }
    let Some(&state) = game.airtanks.get(&ent) else {
        return;
    };
    if state == 0 {
        eng.emit_sound(
            ent,
            CHAN_BODY,
            "player/pl_swim2.wav",
            VOL_NORM,
            ATTN_NORM,
            0,
            PITCH_NORM,
        );
        return;
    }
    let now = eng.time();
    if let Some(v) = eng.ent_mut(other) {
        v.air_finished = now + 12.0;
    }
    eng.emit_sound(
        ent,
        CHAN_VOICE,
        "doors/aliendoor3.wav",
        VOL_NORM,
        ATTN_NORM,
        0,
        PITCH_NORM,
    );
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = now + 30.0;
    }
    game.airtanks.insert(ent, 0);
    use_targets(game, actors, eng, ent, Some(ent), UseType::Toggle);
}

#[cfg(test)]
mod tests {
    use gs_hooks::surface::TraceResult;

    use super::*;
    use crate::actors::{living, Tables};
    use crate::combat::multidamage;
    use crate::combat::trace_attack::{trace_attack, Hit, HITGROUP_CHEST, HITGROUP_HEAD};
    use crate::consts::{DMG_BULLET, EF_NODRAW, SOLID_NOT};
    use crate::double::Double;

    /// One bullet of `damage` from player 1 into `tank` on `hitgroup`, through ClearMultiDamage,
    /// TraceAttack and ApplyMultiDamage as FireBullets3 makes it.
    fn shoot(
        game: &mut GameState,
        tables: &mut Tables,
        eng: &mut Double,
        tank: u16,
        damage: f32,
        hitgroup: i32,
    ) {
        let tr = TraceResult {
            hit: tank,
            hitgroup,
            ..TraceResult::default()
        };
        let hit = Hit {
            attacker: 1,
            damage,
            dir: [1.0, 0.0, 0.0],
            tr: &tr,
            bits: DMG_BULLET,
        };
        let mut actors = tables.actors();
        multidamage::clear(game, eng, actors.hooks);
        trace_attack(game, &mut actors, eng, tank, &hit);
        multidamage::apply(game, &mut actors, eng, 1, 1);
    }

    /// Pins CBaseMonster::TraceAttack and TakeDamage on the tank, and CAirtank::Killed into
    /// CGrenade::Explode: a head shot of 5 is 15 off its 20 health, and a chest shot of 4 (6) takes
    /// it under 0, so it explodes as a flashbang: hidden, intangible, unhurtable, one of the
    /// flashbang sounds at 0.55, and the Smoke think in 0.3 seconds, which removes it.
    #[test]
    fn bullets_wear_the_tank_down_and_it_explodes_at_zero() {
        let mut eng = Double::new(16);
        living(&mut eng, 1);
        let mut tables = Tables::with_players(&[1]);
        let mut game = GameState::default();
        let tank = eng.create_entity().expect("a free edict");
        assert!(item_airtank_spawn(&mut game, &mut eng, tank, &[]));
        eng.set_time(5.0);

        shoot(&mut game, &mut tables, &mut eng, tank, 5.0, HITGROUP_HEAD);
        let v = eng.ent(tank).expect("the tank");
        assert_eq!(v.health, 5.0);
        assert_eq!(v.takedamage, DAMAGE_YES);
        assert_eq!(v.model, "models/w_oxygen.mdl");

        eng.sounds.clear();
        shoot(&mut game, &mut tables, &mut eng, tank, 4.0, HITGROUP_CHEST);
        let v = eng.ent(tank).expect("the tank");
        assert_eq!(v.health, -1.0);
        assert_eq!(v.model, "");
        assert_eq!(v.solid, SOLID_NOT);
        assert_eq!(v.takedamage, DAMAGE_NO);
        assert_ne!(v.effects & EF_NODRAW, 0);
        assert_eq!(v.owner, None, "Explode clears the owner Killed set");
        assert_eq!(v.nextthink, 5.3);
        let s = &eng.sounds[0];
        assert_eq!((s.0, s.1, s.3), (tank, CHAN_VOICE, 0.55));
        assert!(s.2.starts_with("weapons/flashbang-"));

        // A shot at the exploded tank does nothing: it no longer takes damage.
        shoot(&mut game, &mut tables, &mut eng, tank, 50.0, HITGROUP_CHEST);
        assert_eq!(eng.ent(tank).expect("the tank").health, -1.0);

        think(&mut game, &mut tables.actors(), &mut eng, tank);
        assert!(
            eng.marked_for_removal(tank),
            "Smoke marks it for the engine pass"
        );
    }
}
