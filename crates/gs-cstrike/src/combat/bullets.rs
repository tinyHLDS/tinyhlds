//! FireBullets3: one bullet's trip from the gun. The spread is drawn, then the trace is
//! followed through walls while the bullet has penetration left, each hit's damage falls
//! with the distance and the texture it struck.

use gs_hooks::surface::{EngineApi, TraceResult};

use crate::actors::Actors;
use crate::bots::events::Deed;
use crate::combat::buckshot::{circular_spread, Cone};
use crate::combat::multidamage;
use crate::combat::random;
use crate::combat::shield;
use crate::combat::texture::{
    type_of_name, CHAR_TEX_COMPUTER, CHAR_TEX_CONCRETE, CHAR_TEX_FLESH, CHAR_TEX_GRATE,
    CHAR_TEX_METAL, CHAR_TEX_TILE, CHAR_TEX_VENT, CHAR_TEX_WOOD,
};
use crate::combat::trace_attack::{self, Hit, HITGROUP_SHIELD};
use crate::consts::{DMG_BULLET, DMG_NEVERGIB, SOLID_BSP};
use crate::entity::GameState;
use crate::pathtrack::along;

/// The bullet types of the ammo and weapon tables (the Bullet enum of). Only the penetrating ones
/// have a row in `penetration_of`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bullet {
    None,
    Player9mm,
    PlayerMp5,
    Player357,
    PlayerBuckshot,
    PlayerCrowbar,
    Monster9mm,
    MonsterMp5,
    Monster12mm,
    Player45acp,
    Player338mag,
    Player762mm,
    Player556mm,
    Player50ae,
    Player57mm,
    Player357sig,
}

impl Bullet {
    /// The `Bullet` of an iBulletType number. An unknown number is BULLET_NONE, which every
    /// switch on the type treats the same way.
    pub(crate) fn from_number(number: i32) -> Self {
        const ALL: [Bullet; 16] = [
            Bullet::None,
            Bullet::Player9mm,
            Bullet::PlayerMp5,
            Bullet::Player357,
            Bullet::PlayerBuckshot,
            Bullet::PlayerCrowbar,
            Bullet::Monster9mm,
            Bullet::MonsterMp5,
            Bullet::Monster12mm,
            Bullet::Player45acp,
            Bullet::Player338mag,
            Bullet::Player762mm,
            Bullet::Player556mm,
            Bullet::Player50ae,
            Bullet::Player57mm,
            Bullet::Player357sig,
        ];
        usize::try_from(number)
            .ok()
            .and_then(|i| ALL.get(i))
            .copied()
            .unwrap_or(Bullet::None)
    }
}

/// One bullet as the weapon fires it: where, which way, how far, through how much, how hard.
pub(crate) struct Shot {
    /// `vecSrc`: where the bullet starts.
    pub(crate) src: [f32; 3],
    /// `vecDirShooting`: the aim, before the spread.
    pub(crate) dir: [f32; 3],
    /// `vecSpread`: the spread cone, a fraction of the aim.
    pub(crate) spread: f32,
    /// `flDistance`: how far the bullet flies.
    pub(crate) distance: f32,
    /// `iPenetration`: how many walls it goes through.
    pub(crate) penetration: i32,
    /// `iBulletType`.
    pub(crate) bullet: Bullet,
    /// `iDamage`.
    pub(crate) damage: i32,
    /// `flRangeModifier`: the damage kept per 500 units.
    pub(crate) range_modifier: f32,
    /// `bPistol`: a pistol's shot draws no decal choice.
    pub(crate) pistol: bool,
    /// `shared_rand`: the seed a player's spread is drawn from.
    pub(crate) seed: u32,
    /// `gpGlobals->v_right` and `gpGlobals->v_up`: the axes of the spread, from MakeVectors.
    pub(crate) right: [f32; 3],
    pub(crate) up: [f32; 3],
}

/// The penetration power and distance of each bullet. A bullet with no row has none.
fn penetration_of(bullet: Bullet) -> (i32, f32) {
    match bullet {
        Bullet::Player9mm => (21, 800.0),
        Bullet::Player45acp => (15, 500.0),
        Bullet::Player50ae => (30, 1000.0),
        Bullet::Player762mm => (39, 5000.0),
        Bullet::Player556mm => (35, 4000.0),
        Bullet::Player338mag => (45, 8000.0),
        Bullet::Player57mm => (30, 2000.0),
        Bullet::Player357sig => (25, 800.0),
        _ => (0, 0.0),
    }
}

/// `iPenetrationPower *= f` on an int: the product truncated.
fn scale_power(power: i32, f: f64) -> i32 {
    (f64::from(power) * f) as i32
}

/// the texture type byte of the surface `tr` hit,
/// or 0 when the surface has none. A player is flesh whatever it is made of. So is a hostage, but
/// its model has no texture, and FireBullets3 treats flesh and no texture alike.
fn texture_hit(
    state: &GameState,
    actors: &Actors<'_>,
    eng: &mut dyn EngineApi,
    tr: &TraceResult,
    src: [f32; 3],
    end: [f32; 3],
) -> u8 {
    if actors.players.contains_key(&tr.hit) {
        return CHAR_TEX_FLESH;
    }
    let Some(name) = eng.trace_texture(tr.hit, src, end) else {
        return 0;
    };
    type_of_name(state, &name)
}

/// an empty function in the original. Its arguments are drawn by the caller all the same.
fn decal_gunshot(_client_only: bool, _hit_metal: bool) {}

/// `a + b * s` for vectors.
/// `a + b * s`, rounded once.
fn add_scaled(a: [f32; 3], b: [f32; 3], s: f32) -> [f32; 3] {
    along(a, b.map(f64::from), s.into())
}

/// Whether `ent` is a brush model (the world is one): VARS(tr.pHit)->solid == SOLID_BSP. This is
/// FireBullets3's own test, not IsBSPModel: it ignores pushsteps.
fn is_bsp(eng: &dyn EngineApi, ent: u16) -> bool {
    ent == 0 || eng.ent(ent).is_some_and(|v| v.solid == SOLID_BSP)
}

/// Every entity lets a bullet through.
pub(crate) fn is_penetrable_entity(
    eng: &mut dyn EngineApi,
    hooks: &gs_hooks::CombatHooks,
    src: [f32; 3],
    end: [f32; 3],
    attacker: u16,
    hit: u16,
) -> bool {
    hooks.is_penetrable_entity.dispatch(
        &mut (),
        eng,
        src,
        end,
        attacker,
        hit,
        |_, _, _, _, _, _| true,
    )
}

/// `shooter` is the bullet's `pev`, and `attacker` the entity that gets the kill (the shooter when
/// none). Returns the spread the shot used, as the original does.
pub(crate) fn fire_bullets3(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    shooter: u16,
    attacker: u16,
    shot: &Shot,
) -> [f32; 3] {
    let hooks = actors.hooks;
    hooks.fire_bullets3.dispatch(
        &mut (),
        eng,
        shooter,
        shot.src,
        shot.dir,
        shot.spread,
        shot.distance,
        shot.penetration,
        shot.bullet as i32,
        shot.damage,
        shot.range_modifier,
        attacker,
        shot.pistol,
        shot.seed as i32,
        |_,
         eng,
         shooter,
         src,
         dir,
         spread,
         distance,
         penetration,
         bullet,
         damage,
         range_modifier,
         attacker,
         pistol,
         seed| {
            let edited = Shot {
                src,
                dir,
                spread,
                distance,
                // Each wall takes one, so more than this never matters, and a negative
                // count would not end before the distance does.
                penetration: penetration.clamp(0, 64),
                bullet: Bullet::from_number(bullet),
                damage,
                range_modifier,
                pistol,
                seed: seed as u32,
                right: shot.right,
                up: shot.up,
            };
            fire_bullets3_port(state, actors, eng, shooter, attacker, &edited)
        },
    )
}

fn fire_bullets3_port(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    shooter: u16,
    attacker: u16,
    shot: &Shot,
) -> [f32; 3] {
    let hooks = actors.hooks;
    let (mut power, penetration_distance) = penetration_of(shot.bullet);
    let mut penetration = shot.penetration;
    let mut hits = 0;
    let mut current_damage = shot.damage;
    let mut damage_modifier: f32 = 0.5;
    let mut hit_metal = false;
    let mut src = shot.src;

    // The spread: a player's comes from its shared seed, another shooter's from the engine's
    // stream. The engine draws are in source order.
    let spread = if actors.players.contains_key(&shooter) {
        let s = shot.seed;
        let x = random::shared_random_float(s, -0.5, 0.5)
            + random::shared_random_float(s.wrapping_add(1), -0.5, 0.5);
        let y = random::shared_random_float(s.wrapping_add(2), -0.5, 0.5)
            + random::shared_random_float(s.wrapping_add(3), -0.5, 0.5);
        (x, f64::from(y))
    } else {
        circular_spread(eng)
    };

    let dir = Cone {
        dir: shot.dir,
        right: shot.right,
        up: shot.up,
        spread: [shot.spread; 2],
    }
    .aim(spread)
    .map(|c| c as f32);
    let mut distance = shot.distance;
    let mut end = add_scaled(src, dir, distance);

    while penetration != 0 {
        multidamage::clear(state, eng, hooks);
        let tr = eng.trace_line(src, end, 0, Some(shooter));
        // EVENT_BULLET_IMPACT
        if tr.fraction != 1.0 {
            state.bots.on_player_event(
                actors.hooks,
                eng,
                shooter,
                Deed::Silent {
                    event: crate::bots::events::event::BULLET_IMPACT,
                    other: None,
                },
            );
            crate::hostage::bullet_impact(state, actors, eng, tr.end_pos);
        }
        let texture = texture_hit(state, actors, eng, &tr, src, end);
        // The texture factors. The power and the damage modifier are carried from one hit to the
        // next, as the original's locals are. The sparks that bSparks would send are not in the
        // original's output.
        match texture {
            CHAR_TEX_METAL => {
                hit_metal = true;
                power = scale_power(power, 0.15);
                damage_modifier = 0.2;
            }
            CHAR_TEX_CONCRETE => power = scale_power(power, 0.25),
            CHAR_TEX_GRATE => {
                hit_metal = true;
                power = scale_power(power, 0.5);
                damage_modifier = 0.4;
            }
            CHAR_TEX_VENT => {
                hit_metal = true;
                power = scale_power(power, 0.5);
                damage_modifier = 0.45;
            }
            CHAR_TEX_TILE => {
                power = scale_power(power, 0.65);
                damage_modifier = 0.3;
            }
            CHAR_TEX_COMPUTER => {
                hit_metal = true;
                power = scale_power(power, 0.4);
                damage_modifier = 0.45;
            }
            CHAR_TEX_WOOD => damage_modifier = 0.6,
            _ => {}
        }

        if tr.fraction != 1.0 {
            penetration -= 1;
            // flCurrentDistance is stored to a float, but the falloff takes it unrounded.
            let unrounded_distance = f64::from(tr.fraction) * f64::from(distance);
            let current_distance = unrounded_distance as f32;
            // The range falloff: int *= double.
            let range = (unrounded_distance / 500.0) as f32;
            let falloff = f64::from(shot.range_modifier).powf(f64::from(range));
            current_damage = (f64::from(current_damage) * falloff) as i32;
            if current_distance > penetration_distance {
                penetration = 0;
            }
            // IsPenetrableEntity
            if !is_penetrable_entity(eng, hooks, src, tr.end_pos, attacker, tr.hit) {
                penetration = 0;
            }
            // A shield hit stops the bullet after HitShield, before the damage is applied: the
            // break leaves the loop ahead of ApplyMultiDamage.
            if tr.hitgroup == HITGROUP_SHIELD {
                shield::hit_shield(eng, tr.hit, current_damage as f32, &tr);
                break;
            }
            let distance_modifier: f64;
            if !is_bsp(eng, tr.hit) || penetration == 0 {
                power = 42;
                damage_modifier = 0.75;
                distance_modifier = 0.75;
            } else {
                distance_modifier = 0.5;
            }
            // The draw of FireBullets3: only a non-pistol draws. DecalGunshot itself does nothing.
            let client_only = !shot.pistol && eng.random_long(0, 3) != 0;
            decal_gunshot(client_only, hit_metal);
            // vecSrc and flDistance are stored to floats, but vecEnd is made from both as they are
            // on the x87 stack.
            let way = dir.map(f64::from);
            let from: [f64; 3] =
                std::array::from_fn(|i| way[i] * f64::from(power) + f64::from(tr.end_pos[i]));
            let left = (f64::from(distance) - f64::from(current_distance)) * distance_modifier;
            src = from.map(|c| c as f32);
            distance = left as f32;
            end = std::array::from_fn(|i| (way[i] * left + from[i]) as f32);
            // SetDmgPenetrationLevel: the things hit before this one
            if let Some(player) = actors.players.get_mut(&tr.hit) {
                player.penetration_level = hits as u8;
            }
            hits += 1;
            trace_attack::trace_attack(
                state,
                actors,
                eng,
                tr.hit,
                &Hit {
                    attacker,
                    damage: current_damage as f32,
                    dir,
                    tr: &tr,
                    bits: DMG_BULLET | DMG_NEVERGIB,
                },
            );
            current_damage = (f64::from(current_damage) * f64::from(damage_modifier)) as i32;
        } else {
            penetration = 0;
        }
        multidamage::apply(state, actors, eng, shooter, attacker);
    }
    let cone = f64::from(shot.spread);
    [
        (f64::from(spread.0) * cone) as f32,
        (spread.1 * cone) as f32,
        0.0,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actors::{living, Tables};
    use crate::combat::random::shared_random_float;
    use crate::consts::DAMAGE_YES;
    use crate::double::{Double, TraceBlock};

    /// A shot from the origin along +x, through the wall at entity 5 (a brush model) and into
    /// the player at entity 7, with the trace blocks the engine answers with.
    fn deagle() -> Shot {
        Shot {
            src: [0.0; 3],
            dir: [1.0, 0.0, 0.0],
            spread: 0.0,
            distance: 1600.0,
            penetration: 2,
            bullet: Bullet::Player50ae,
            damage: 54,
            range_modifier: 0.81,
            pistol: true,
            seed: 0,
            right: [0.0, -1.0, 0.0],
            up: [0.0, 0.0, 1.0],
        }
    }

    fn wall_then_player(eng: &mut Double) {
        eng.trace_blocks = vec![
            TraceBlock {
                end: Some([1600.0, 0.0, 0.0]),
                hit: 5,
                fraction: 0.5,
                hitgroup: 0,
                normal: [-1.0, 0.0, 0.0],
                texture: Some("concrete".to_string()),
            },
            TraceBlock {
                end: Some([2007.0, 0.0, 0.0]),
                hit: 7,
                fraction: 0.5,
                hitgroup: 2,
                normal: [-1.0, 0.0, 0.0],
                texture: None,
            },
        ];
        eng.ent_mut(5).expect("the wall").solid = SOLID_BSP;
        eng.ent_mut(7).expect("the player").takedamage = DAMAGE_YES;
    }

    /// A player's spread is drawn from its shared seed, two draws per axis.
    #[test]
    fn a_player_shooter_spreads_from_its_seed() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let mut tables = Tables::with_players(&[1]);
        let shot = Shot {
            seed: 1234,
            spread: 0.1,
            distance: 8192.0,
            penetration: 0,
            ..deagle()
        };
        let got = fire_bullets3(&mut state, &mut tables.actors(), &mut eng, 1, 1, &shot);
        let x = shared_random_float(1234, -0.5, 0.5) + shared_random_float(1235, -0.5, 0.5);
        let y = shared_random_float(1236, -0.5, 0.5) + shared_random_float(1237, -0.5, 0.5);
        assert_eq!(got, [x * 0.1, y * 0.1, 0.0]);
    }

    /// A .50 AE goes through a wall 800 units in: the wall takes 54 x 0.81^1.6 = 38, and the
    /// shot goes on at half of that, 19; the player 200 units further takes 19 x 0.81^0.4 = 17.
    #[test]
    fn a_deagle_shot_through_a_wall_hits_the_player_behind_at_reduced_damage() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        wall_then_player(&mut eng);
        living(&mut eng, 7);
        let mut tables = Tables::with_players(&[7]);
        fire_bullets3(&mut state, &mut tables.actors(), &mut eng, 1, 1, &deagle());
        // The player has no armor, so the 17 that reach him are all taken.
        assert_eq!(eng.ent(7).expect("player").health, 83.0);
    }

    /// What a bullet keeps behind a vent is cut to an int before it is rounded: 20 times the float
    /// 0.45 is 8.9999998.
    #[test]
    fn the_damage_behind_a_vent_is_not_rounded_up() {
        let mut state = GameState::default();
        state.texture_types = Some(crate::combat::texture::parse(b"V vent\n"));
        let mut eng = Double::new(16);
        wall_then_player(&mut eng);
        eng.trace_blocks[0].texture = Some("vent".to_string());
        eng.trace_blocks[1].end = Some([2015.0, 0.0, 0.0]);
        living(&mut eng, 7);
        let mut tables = Tables::with_players(&[7]);
        let shot = Shot {
            damage: 20,
            range_modifier: 1.0,
            ..deagle()
        };
        fire_bullets3(&mut state, &mut tables.actors(), &mut eng, 1, 1, &shot);
        assert_eq!(eng.ent(7).expect("player").health, 92.0);
    }

    /// A .45 ACP has penetration 1; the wall is 800 units in, past its 500 units of
    /// penetration distance, so the bullet stops there and the player behind is not hit.
    #[test]
    fn a_usp_round_stops_at_a_wall_it_is_too_far_into() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        wall_then_player(&mut eng);
        living(&mut eng, 7);
        let mut tables = Tables::with_players(&[7]);
        let shot = Shot {
            bullet: Bullet::Player45acp,
            damage: 30,
            penetration: 1,
            ..deagle()
        };
        fire_bullets3(&mut state, &mut tables.actors(), &mut eng, 1, 1, &shot);
        assert_eq!(eng.ent(7).expect("player").health, 100.0);
    }

    /// The.50 AE that went through the wall lands on the player's shield (hit group 8): the bullet
    /// stops there after HitShield, the player keeps his health, rings a metal ricochet, and his
    /// view is kicked in x and z.
    #[test]
    fn a_bullet_on_the_shield_stops_without_damage() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        wall_then_player(&mut eng);
        eng.trace_blocks[1].hitgroup = HITGROUP_SHIELD;
        living(&mut eng, 7);
        let mut tables = Tables::with_players(&[7]);
        fire_bullets3(&mut state, &mut tables.actors(), &mut eng, 1, 1, &deagle());
        let player = eng.ent(7).expect("player");
        assert_eq!(player.health, 100.0);
        let [x, y, z] = player.punchangle;
        assert!(x != 0.0 && x.abs() <= 4.0 && y == 0.0, "{x} {y}");
        assert!(z != 0.0 && z.abs() <= 5.0, "{z}");
        assert!(eng
            .sounds
            .iter()
            .any(|s| s.0 == 7 && s.2.starts_with("weapons/ric_metal-")));
    }

    /// The line behind the first thing hit: the new source and the new distance go into vecEnd
    /// before they are rounded. From the rounded ones the second trace would end at (8453.768,
    /// 8861.915, 6713.749).
    #[test]
    fn the_line_behind_a_hit_is_rounded_once() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let block = |end, hit, fraction| TraceBlock {
            end: Some(end),
            hit,
            fraction,
            hitgroup: 2,
            normal: [-1.0, 0.0, 0.0],
            texture: None,
        };
        eng.trace_blocks = vec![
            block([4_928.33, 5_101.449_7, 3_893.4], 7, 0.0505),
            block([8_453.767, 8_861.916, 6_713.749_5], 8, 0.5),
        ];
        living(&mut eng, 7);
        living(&mut eng, 8);
        let mut tables = Tables::with_players(&[7, 8]);
        let shot = Shot {
            src: [13.13, -141.43, -38.76],
            dir: [0.6, 0.64, 0.48],
            distance: 8192.0,
            ..deagle()
        };
        fire_bullets3(&mut state, &mut tables.actors(), &mut eng, 1, 1, &shot);
        assert!(eng.ent(7).expect("player").health < 100.0);
        assert!(eng.ent(8).expect("player").health < 100.0);
    }
}
