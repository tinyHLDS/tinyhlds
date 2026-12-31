//! TraceAttack: the hit a bullet or a beam makes on the entity its trace struck. The dispatch picks
//! the function by the kind of the victim: a player (CBasePlayer::TraceAttack); generic cycler,
//! airtank, gun target, or dead HEV suit (their inherited CBaseMonster::TraceAttack); hostage
//! (CHostage::TraceAttack); breakable or pushable (CBreakable::TraceAttack); or any other entity
//! (CBaseEntity::TraceAttack).

use gs_hooks::surface::{EngineApi, MsgDest, TraceResult};

use crate::actors::Actors;
use crate::breakable;
use crate::combat::blood::{
    blood_color, blood_splat, spawn_blood, trace_bleed, BLOOD_COLOR_RED, DONT_BLEED,
};
use crate::combat::damage::{can_take_damage, is_player};
use crate::combat::multidamage;
use crate::combat::shield;
use crate::consts::{DAMAGE_NO, SVC_TEMPENTITY, TE_STREAK_SPLASH};
use crate::decal::coord;
use crate::entity::GameState;
use crate::hostage;
use crate::kind::Kind;
use crate::player::ArmorType;

/// HITGROUP_GENERIC to HITGROUP_SHIELD.
pub(crate) const HITGROUP_HEAD: i32 = 1;
pub(crate) const HITGROUP_CHEST: i32 = 2;
pub(crate) const HITGROUP_STOMACH: i32 = 3;
pub(crate) const HITGROUP_LEFTARM: i32 = 4;
pub(crate) const HITGROUP_RIGHTARM: i32 = 5;
pub(crate) const HITGROUP_LEFTLEG: i32 = 6;
pub(crate) const HITGROUP_RIGHTLEG: i32 = 7;
pub(crate) const HITGROUP_SHIELD: i32 = 8;

/// The BloodColor of a cycler: CBaseMonster's m_bloodColor, which no original code assigns, so it
/// is the zeroed field, 0, not DONT_BLEED.
const CYCLER_BLOOD_COLOR: i32 = 0;

/// One hit: who made it, the damage it does, the direction of the shot, the trace that
/// ended on the victim, and the damage bits.
pub(crate) struct Hit<'a> {
    pub(crate) attacker: u16,
    pub(crate) damage: f32,
    pub(crate) dir: [f32; 3],
    pub(crate) tr: &'a TraceResult,
    pub(crate) bits: i32,
}

/// The point the blood of a hit starts from: the end of the trace, a little back (vecOrigin).
fn back_from_end(tr: &TraceResult, dir: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|i| tr.end_pos[i] - dir[i] * 4.0)
}

/// TraceAttack of `victim`: the Combat `trace_attack` chain runs around the function of the
/// victim's kind (`by_kind`). A handler sees the damage, direction, hit group and bits, and
/// its edits reach tinyhlds. The trace's other fields come from `hit.tr`. Shots, explosions and
/// beams all enter through this function.
pub(crate) fn trace_attack(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    hit: &Hit<'_>,
) {
    let hooks = actors.hooks;
    hooks.trace_attack.dispatch(
        &mut (),
        eng,
        victim,
        hit.attacker,
        hit.damage,
        hit.dir,
        hit.tr.hitgroup,
        hit.bits,
        hit.tr.end_pos,
        |_, eng, victim, attacker, damage, dir, hitgroup, bits, end_pos| {
            // A blood effect at a point that is no number would reach the client.
            let end_pos = match end_pos.iter().all(|v| v.is_finite()) {
                true => end_pos,
                false => hit.tr.end_pos,
            };
            let tr = TraceResult {
                hitgroup,
                end_pos,
                ..*hit.tr
            };
            let hit = Hit {
                attacker,
                damage,
                dir,
                tr: &tr,
                bits,
            };
            by_kind(state, actors, eng, victim, &hit);
        },
    );
}

/// The dispatch of TraceAttack by the kind of `victim`. The victim is the entity the trace hit. The
/// hostage keeps its hit group before CBaseMonster's own check of `takedamage`, but a hostage with
/// DAMAGE_NO is also SOLID_NOT, so no trace hits it.
fn by_kind(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    hit: &Hit<'_>,
) {
    if actors.players.contains_key(&victim) {
        player_trace_attack(state, actors, eng, victim, hit);
        return;
    }
    match state.kind(victim) {
        Some(Kind::GenericCycler) => {
            monster_trace_attack(state, actors, eng, victim, hit, CYCLER_BLOOD_COLOR);
        }
        Some(Kind::ItemAirtank) => {
            // CAirtank is a CGrenade, whose BloodColor is DONT_BLEED.
            monster_trace_attack(state, actors, eng, victim, hit, DONT_BLEED);
        }
        Some(Kind::FuncGunTarget) => {
            // CGunTarget inherits CBaseMonster's TraceAttack, and its BloodColor is the base
            // DONT_BLEED value.
            monster_trace_attack(state, actors, eng, victim, hit, DONT_BLEED);
        }
        Some(Kind::MonsterHevSuitDead) => {
            // CDeadHEV inherits CBaseMonster's TraceAttack and keeps the red m_bloodColor that its
            // Spawn sets.
            monster_trace_attack(state, actors, eng, victim, hit, BLOOD_COLOR_RED);
        }
        Some(Kind::Hostage) => {
            // Past the check it is CBaseMonster's, with the red blood.
            if !hostage::can_take_damage(actors, eng, hit.attacker) {
                return;
            }
            hostage::set_last_hit_group(state, victim, hit.tr.hitgroup);
            monster_trace_attack(state, actors, eng, victim, hit, BLOOD_COLOR_RED);
        }
        Some(Kind::Breakable | Kind::FuncPushable) => {
            // The sparks and the ricochet are the breakable's own; its base is below.
            breakable::trace_attack(state, eng, victim, hit.tr);
            base_trace_attack(state, actors, eng, victim, hit);
        }
        _ => base_trace_attack(state, actors, eng, victim, hit),
    }
}

/// The base entity has no blood (BloodColor is DONT_BLEED), so it only queues the damage.
fn base_trace_attack(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    hit: &Hit<'_>,
) {
    if takedamage(eng, victim) != DAMAGE_NO {
        multidamage::add(
            state,
            actors,
            eng,
            hit.attacker,
            victim,
            hit.damage,
            hit.bits,
        );
        let color = blood_color(actors.hooks, eng, victim, DONT_BLEED);
        if color != DONT_BLEED {
            spawn_blood(
                state,
                eng,
                actors.rules.is_multiplayer(),
                back_from_end(hit.tr, hit.dir),
                color,
                hit.damage,
            );
            trace_bleed(
                actors.hooks,
                state,
                eng,
                hit.damage,
                hit.dir,
                hit.tr,
                hit.bits,
                color,
            );
        }
    }
}

/// The hit group scales the damage, then the blood shows at the wound. Unlike a player, a
/// monster leaves none on the wall behind it.
/// m_LastHitGroup is not kept for cyclers: nothing reads it.
pub(crate) fn monster_trace_attack(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    hit: &Hit<'_>,
    own_color: i32,
) {
    if takedamage(eng, victim) == DAMAGE_NO {
        return;
    }
    let tr = hit.tr;
    let damage = match tr.hitgroup {
        HITGROUP_HEAD => hit.damage * 3.0,
        HITGROUP_CHEST | HITGROUP_STOMACH => hit.damage * 1.5,
        HITGROUP_LEFTARM | HITGROUP_RIGHTARM => hit.damage * 1.0,
        HITGROUP_LEFTLEG | HITGROUP_RIGHTLEG => hit.damage * 0.75,
        HITGROUP_SHIELD => 0.0,
        _ => hit.damage,
    };
    multidamage::add(state, actors, eng, hit.attacker, victim, damage, hit.bits);
    let blood_color = blood_color(actors.hooks, eng, victim, own_color);
    if blood_color != DONT_BLEED {
        spawn_blood(
            state,
            eng,
            actors.rules.is_multiplayer(),
            back_from_end(tr, hit.dir),
            blood_color,
            damage,
        );
    }
}

/// A shield hit (IsHittingShield) goes to HitShield with its damage, and only then does it have
/// none.
fn player_trace_attack(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    hit: &Hit<'_>,
) {
    let tr = hit.tr;
    let mut bleed = true;
    let mut spark = false;
    let hit_shield = actors
        .players
        .get(&victim)
        .is_some_and(|p| shield::is_hitting_shield(state, eng, victim, p, tr));
    if is_player(eng, actors, hit.attacker) {
        let time = eng.time();
        if actors
            .players
            .get(&victim)
            .is_some_and(|p| p.protection.is_active(time))
        {
            return;
        }
        if !can_take_damage(actors, eng, victim, hit.attacker) {
            bleed = false;
        }
    }
    if takedamage(eng, victim) == DAMAGE_NO {
        return;
    }
    let Some(player) = actors.players.get_mut(&victim) else {
        return;
    };
    player.last_hit_group = tr.hitgroup;
    let kevlar = player.kevlar;
    let own_color = player.blood_color;

    let blood_color = blood_color(actors.hooks, eng, victim, own_color);
    let mut damage = hit.damage;
    if hit_shield {
        shield::hit_shield(eng, victim, damage, tr);
        damage = 0.0;
        bleed = false;
    } else {
        match tr.hitgroup {
            HITGROUP_HEAD => {
                if kevlar == ArmorType::VestHelm {
                    bleed = false;
                    spark = true;
                }
                damage *= 4.0;
                if bleed {
                    let roll = eng.random_float(-1.0, 1.0);
                    if let Some(v) = eng.ent_mut(victim) {
                        v.punchangle[0] = (damage * -0.5).max(-12.0);
                        v.punchangle[2] = (f64::from(damage) * roll).clamp(-9.0, 9.0) as f32;
                    }
                }
            }
            // `flDamage * -0.1` is a double product in the original, cut to the float punch angle.
            HITGROUP_CHEST => {
                damage *= 1.0;
                if kevlar != ArmorType::None {
                    bleed = false;
                } else if bleed {
                    if let Some(v) = eng.ent_mut(victim) {
                        v.punchangle[0] = ((f64::from(damage) * -0.1) as f32).max(-4.0);
                    }
                }
            }
            HITGROUP_STOMACH => {
                damage *= 1.25;
                if kevlar != ArmorType::None {
                    bleed = false;
                } else if bleed {
                    if let Some(v) = eng.ent_mut(victim) {
                        v.punchangle[0] = ((f64::from(damage) * -0.1) as f32).max(-4.0);
                    }
                }
            }
            HITGROUP_LEFTARM | HITGROUP_RIGHTARM => {
                if kevlar != ArmorType::None {
                    bleed = false;
                }
            }
            HITGROUP_LEFTLEG | HITGROUP_RIGHTLEG => {
                damage *= 0.75;
            }
            _ => {}
        }
    }

    if bleed {
        blood_splat(
            eng,
            tr.end_pos,
            hit.dir,
            tr.hitgroup,
            (f64::from(damage) * 5.0) as i32,
        );
        spawn_blood(
            state,
            eng,
            actors.rules.is_multiplayer(),
            tr.end_pos,
            blood_color,
            damage,
        );
        trace_bleed(
            actors.hooks,
            state,
            eng,
            damage,
            hit.dir,
            tr,
            hit.bits,
            blood_color,
        );
    } else if tr.hitgroup == HITGROUP_HEAD && spark {
        // They hit a helmet: a streak of sparks off the plane.
        let mut body = vec![TE_STREAK_SPLASH];
        for c in tr.end_pos.into_iter().chain(tr.plane_normal) {
            body.extend_from_slice(&coord(c));
        }
        body.push(5);
        body.extend_from_slice(&22_i16.to_le_bytes());
        body.extend_from_slice(&25_i16.to_le_bytes());
        body.extend_from_slice(&65_i16.to_le_bytes());
        eng.message(MsgDest::Pvs(tr.end_pos), SVC_TEMPENTITY, &body);
    }
    multidamage::add(state, actors, eng, hit.attacker, victim, damage, hit.bits);
}

/// The `takedamage` field of `victim`, or DAMAGE_NO when the victim has no edict.
fn takedamage(eng: &dyn EngineApi, victim: u16) -> u8 {
    eng.ent(victim).map_or(DAMAGE_NO, |v| v.takedamage)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::consts::{DAMAGE_YES, DMG_BULLET, TE_ARMOR_RICOCHET, TE_BLOODSTREAM};
    use crate::double::Double;
    use crate::multiplay::Rules;
    use crate::player::{Ids, Player};

    /// A player at `ent` that takes damage, in the players of `actors`.
    fn player(eng: &mut Double, players: &mut BTreeMap<u16, Player>, ent: u16) {
        players.insert(ent, Player::default());
        eng.ent_mut(ent).expect("an edict").takedamage = DAMAGE_YES;
    }

    /// A trace that ends on `hit` at `hitgroup`, with no blood: the Double's trace blocks
    /// are empty, so the blood trace reaches nothing.
    fn hit_at(hitgroup: i32) -> TraceResult {
        TraceResult {
            fraction: 0.5,
            end_pos: [10.0, 0.0, 0.0],
            plane_normal: [-1.0, 0.0, 0.0],
            hit: 7,
            hitgroup,
            ..TraceResult::default()
        }
    }

    /// Runs one 25-damage .45 shot from entity 1 on player 7 at `hitgroup`, and returns the
    /// engine, the damage queue and the player.
    fn shoot(hitgroup: i32) -> (Double, GameState, Player) {
        shoot_with(hitgroup, false)
    }

    /// `shoot`, with player 7 owning a shield when `shield` is set.
    fn shoot_with(hitgroup: i32, shield: bool) -> (Double, GameState, Player) {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        eng.cvar_register("violence_ablood", "1", 0);
        let mut players = BTreeMap::new();
        player(&mut eng, &mut players, 7);
        if let Some(p) = players.get_mut(&7) {
            p.owns_shield = shield;
            p.shield_drawn = shield;
        }
        let mut rules = Rules::default();
        let ids = Ids::default();
        let tr = hit_at(hitgroup);
        let mut actors = Actors {
            players: &mut players,
            rules: &mut rules,
            ids: &ids,
            hooks: &gs_hooks::CombatHooks::default(),
        };
        let hit = Hit {
            attacker: 1,
            damage: 25.0,
            dir: [1.0, 0.0, 0.0],
            tr: &tr,
            bits: DMG_BULLET,
        };
        trace_attack(&mut state, &mut actors, &mut eng, 7, &hit);
        let player = players.remove(&7).expect("player 7");
        (eng, state, player)
    }

    /// A head shot is x4: 25 becomes 100 in the queue. The punch goes to -12 at the clamp of -0.5
    /// times the damage, the roll on z is clamped to 9, and a dark red blood stream goes out.
    #[test]
    fn a_head_shot_quadruples_the_damage_and_punches_the_head() {
        let (eng, state, player) = shoot(HITGROUP_HEAD);
        assert_eq!(state.multi_damage.entity, Some(7));
        assert_eq!(state.multi_damage.amount, 100.0);
        assert_eq!(player.last_hit_group, HITGROUP_HEAD);
        let punch = eng.ent(7).expect("an edict").punchangle;
        assert_eq!(punch[0], -12.0);
        assert!(punch[2].abs() <= 9.0);
        // Five times the damage is 500 and more: the speed byte stops at 255.
        assert!(eng
            .sent
            .iter()
            .any(|(_, kind, body)| *kind == SVC_TEMPENTITY
                && body.first() == Some(&TE_BLOODSTREAM)
                && body.last() == Some(&255)));
    }

    /// A stomach shot is x1.25: 25 becomes 31.25, and the punch is -0.1 of it, about -3.125.
    #[test]
    fn a_stomach_shot_is_one_and_a_quarter_times_the_damage() {
        let (eng, state, _) = shoot(HITGROUP_STOMACH);
        assert_eq!(state.multi_damage.amount, 31.25);
        assert!((eng.ent(7).expect("an edict").punchangle[0] + 3.125).abs() < 1e-5);
    }

    /// A leg shot is x0.75 and does not punch.
    #[test]
    fn a_leg_shot_is_three_quarters_of_the_damage_and_does_not_punch() {
        let (eng, state, _) = shoot(HITGROUP_LEFTLEG);
        assert_eq!(state.multi_damage.amount, 18.75);
        assert_eq!(eng.ent(7).expect("an edict").punchangle, [0.0; 3]);
    }

    /// A hit on the shield of a shield owner queues no damage and does not bleed: HitShield rings a
    /// metal ricochet, sparks, and kicks x and z by up to 0.15 of the 25 damage, which it gets
    /// before the hit is set to none.
    #[test]
    fn a_shield_hit_does_no_damage_and_ricochets() {
        let (eng, state, player) = shoot_with(HITGROUP_SHIELD, true);
        assert_eq!(state.multi_damage.amount, 0.0);
        assert_eq!(player.last_hit_group, HITGROUP_SHIELD);
        let [x, y, z] = eng.ent(7).expect("an edict").punchangle;
        assert_eq!(y, 0.0);
        for kick in [x, z] {
            assert!(kick != 0.0 && kick.abs() <= 3.75, "{kick}");
        }
        assert_eq!(eng.sounds.len(), 1);
        assert!(eng.sounds[0].2.starts_with("weapons/ric_metal-"));
        assert!(eng
            .sent
            .iter()
            .all(|(_, _, body)| body.first() != Some(&TE_BLOODSTREAM)));
        assert!(eng
            .sent
            .iter()
            .any(|(_, _, body)| body.first() == Some(&crate::spark::TE_SPARKS)));
    }

    /// A shield owner hit off the shield takes the hit as before: a chest shot is x1.
    #[test]
    fn a_shield_owner_hit_off_the_shield_is_damaged() {
        let (eng, state, _) = shoot_with(HITGROUP_CHEST, true);
        assert_eq!(state.multi_damage.amount, 25.0);
        assert!(eng.sounds.is_empty());
    }

    /// CPushable inherits CBreakable::TraceAttack, including its material effects before
    /// CBaseEntity looks at `takedamage`. A plain box has no breakable row, but its zeroed
    /// inherited m_Material is still glass and consumes the gate draw. Computer and
    /// unbreakable-glass boxes keep their inherited KeyValue material.
    fn pushable_hits(material: &str) -> Double {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let box_ent = 9;
        let v = eng.ent_mut(box_ent).expect("a pushable edict");
        v.classname = "func_pushable".into();
        v.model = "*2".into();
        assert!(crate::pushable::func_pushable_spawn(
            &mut state,
            &mut eng,
            box_ent,
            &[("material".into(), material.into())],
        ));
        let tr = TraceResult {
            hit: box_ent,
            end_pos: [20.0, 30.0, 40.0],
            ..TraceResult::default()
        };
        let hit = Hit {
            attacker: 1,
            damage: 5.0,
            dir: [1.0, 0.0, 0.0],
            tr: &tr,
            bits: DMG_BULLET,
        };
        let mut actors = Actors {
            players: &mut BTreeMap::new(),
            rules: &mut Rules::default(),
            ids: &Ids::default(),
            hooks: &gs_hooks::CombatHooks::default(),
        };
        // The deterministic stream passes the CBreakable gate several times.  Repeating the
        // trace also proves that every call, including the ones with no visible effect, draws.
        for _ in 0..16 {
            trace_attack(&mut state, &mut actors, &mut eng, box_ent, &hit);
        }
        eng
    }

    #[test]
    fn a_plain_pushable_keeps_the_inherited_glass_gate_draw() {
        let eng = pushable_hits("0");
        assert_eq!(eng.draws, 16, "one CBreakable gate draw per TraceAttack");
        assert!(eng.sent.is_empty(), "glass has no spark or ricochet");
    }

    #[test]
    fn computer_and_unbreakable_glass_pushables_keep_their_inherited_hit_effects() {
        let computer = pushable_hits("6");
        assert!(computer
            .sent
            .iter()
            .any(|(_, _, body)| body.first() == Some(&crate::spark::TE_SPARKS)));

        let glass = pushable_hits("7");
        assert!(glass
            .sent
            .iter()
            .any(|(_, _, body)| body.first() == Some(&TE_ARMOR_RICOCHET)));
    }

    /// A hit bleeds and kicks the view when it may do damage: a teammate's does with
    /// mp_friendlyfire or in a free for all, and the player's own always.
    #[test]
    fn a_teammate_hit_bleeds_only_when_it_may_hurt() {
        for (cvar, attacker, bleeds) in [
            ("", 1, false),
            ("mp_friendlyfire", 1, true),
            ("mp_freeforall", 1, true),
            ("", 7, true),
        ] {
            let mut state = GameState::default();
            let mut eng = Double::new(16);
            if !cvar.is_empty() {
                eng.cvar_register(cvar, "1", 0);
            }
            let mut players = BTreeMap::new();
            player(&mut eng, &mut players, 1);
            player(&mut eng, &mut players, 7);
            let hit = Hit {
                attacker,
                damage: 25.0,
                dir: [1.0, 0.0, 0.0],
                tr: &hit_at(HITGROUP_STOMACH),
                bits: DMG_BULLET,
            };
            let mut actors = Actors {
                players: &mut players,
                rules: &mut Rules::default(),
                ids: &Ids::default(),
                hooks: &gs_hooks::CombatHooks::default(),
            };
            trace_attack(&mut state, &mut actors, &mut eng, 7, &hit);
            let punched = eng.ent(7).expect("an edict").punchangle[0] != 0.0;
            assert_eq!(punched, bleeds, "{cvar} {attacker}");
        }
    }

    /// A monster, so a hostage too, only has the blood at the wound: no decal on the wall behind
    /// it, and no random draw for one.
    #[test]
    fn a_hit_monster_leaves_no_blood_on_the_wall_behind_it() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        eng.cvar_register("violence_hblood", "1", 0);
        eng.walls
            .push(([20.0, -500.0, -500.0], [30.0, 500.0, 500.0]));
        eng.ent_mut(7).expect("an edict").takedamage = DAMAGE_YES;
        let mut actors = Actors {
            players: &mut BTreeMap::new(),
            rules: &mut Rules::default(),
            ids: &Ids::default(),
            hooks: &gs_hooks::CombatHooks::default(),
        };
        let hit = Hit {
            attacker: 1,
            damage: 25.0,
            dir: [1.0, 0.0, 0.0],
            tr: &hit_at(HITGROUP_HEAD),
            bits: DMG_BULLET,
        };
        monster_trace_attack(&mut state, &mut actors, &mut eng, 7, &hit, BLOOD_COLOR_RED);
        assert_eq!(state.multi_damage.amount, 75.0);
        assert_eq!(eng.sent.len(), 1, "the blood at the wound: {:?}", eng.sent);
        assert_eq!(eng.draws, 0);
    }

    /// CDeadHEV inherits CBaseMonster::TraceAttack. Its dead-monster setup still takes damage and
    /// leaves the inherited red blood, so a head hit has the monster's threefold damage rather than
    /// CBaseEntity's unscaled, bloodless hit.
    #[test]
    fn a_dead_hev_suit_uses_the_inherited_monster_trace_attack() {
        let mut state = GameState::default();
        state.set_kind(7, Kind::MonsterHevSuitDead);
        let mut eng = Double::new(16);
        eng.cvar_register("violence_hblood", "1", 0);
        eng.ent_mut(7).expect("a dead HEV suit").takedamage = DAMAGE_YES;
        let tr = hit_at(HITGROUP_HEAD);
        let hit = Hit {
            attacker: 1,
            damage: 25.0,
            dir: [1.0, 0.0, 0.0],
            tr: &tr,
            bits: DMG_BULLET,
        };
        let mut actors = Actors {
            players: &mut BTreeMap::new(),
            rules: &mut Rules::default(),
            ids: &Ids::default(),
            hooks: &gs_hooks::CombatHooks::default(),
        };

        trace_attack(&mut state, &mut actors, &mut eng, 7, &hit);

        assert_eq!(state.multi_damage.amount, 75.0);
        assert_eq!(eng.sent.len(), 1, "the inherited red blood at the wound");
    }
}
