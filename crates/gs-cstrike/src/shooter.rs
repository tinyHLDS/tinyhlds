//! The gib shooters: gibshooter throws human gibs, and env_shooter, its subclass, throws gibs of
//! the model the map names. Each gib flies along the movedir with a random spread.

use gs_hooks::surface::{AlertType, CvarRef, EngineApi};

use crate::breakable::{material_sounds, Material};
use crate::combat::blood::{BLOOD_COLOR_RED, DONT_BLEED};
use crate::consts::{EF_NODRAW, SOLID_NOT};
use crate::entity::GameState;
use crate::entvars::{atof, atoi};
use crate::factory::Keys;
use crate::fire::util_remove;
use crate::gib;
use crate::kind::Kind;
use crate::pathtrack::direction;
use crate::trigger::last_value;
use crate::world::LANGUAGE_GERMAN;

/// SF_GIBSHOOTER_REPEATABLE: the shooter can be fired again.
const SF_GIBSHOOTER_REPEATABLE: i32 = 1;
/// The model of the gibs of a gibshooter, English.
const HUMAN_GIBS: &str = "models/hgibs.mdl";
/// The model a gibshooter counts its gibs in, German.
const GERMAN_GIBS: &str = "models/germanygibs.mdl";

/// The think a shooter runs next (SetThink): ShootThink, SUB_Remove, or none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShooterThink {
    Shoot,
    Remove,
    Idle,
}

/// The fields of a gib shooter that its functions read after the spawn.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Shooter {
    /// m_iGibs: the gibs still to throw.
    gibs: i32,
    /// m_iGibCapacity: the gibs a repeatable shooter throws again on each refire.
    capacity: i32,
    /// m_flGibVelocity: the speed of a gib.
    velocity: f32,
    /// m_flVariance: how far a gib's direction spreads from the movedir.
    variance: f32,
    /// m_flGibLife: the life time of a gib.
    life: f32,
    /// m_flDelay: the time between two gibs.
    delay: f32,
    /// m_iGibMaterial: the sounds the gibs make (env_shooter only).
    material: Material,
    /// The class is CEnvShooter, whose gibs have the model of pev->model.
    env: bool,
    /// pev->body: the number of frames of the gib model.
    frames: i32,
    think: ShooterThink,
}

/// With the keys of CBaseDelay's `delay`. The last value of a key wins, as in the original.
fn read_gib_keys(keys: &Keys) -> Shooter {
    let gibs = last_value(keys, "m_iGibs").map_or(0, atoi);
    Shooter {
        gibs,
        capacity: gibs,
        velocity: last_value(keys, "m_flVelocity").map_or(0.0, atof),
        variance: last_value(keys, "m_flVariance").map_or(0.0, atof),
        life: last_value(keys, "m_flGibLife").map_or(0.0, atof),
        delay: last_value(keys, "delay").map_or(0.0, atof),
        material: Material::Glass,
        env: false,
        frames: 0,
        think: ShooterThink::Idle,
    }
}

/// `shootsounds` picks the
/// material of the gibs. A value outside 0 to 4 is no material.
fn read_env_keys(keys: &Keys) -> Shooter {
    let mut shooter = read_gib_keys(keys);
    shooter.env = true;
    shooter.material = match last_value(keys, "shootsounds").map_or(0, atoi) {
        0 => Material::Glass,
        1 => Material::Wood,
        2 => Material::Metal,
        3 => Material::Flesh,
        4 => Material::Rocks,
        _ => Material::None,
    };
    shooter
}

/// The gib model of the language is precached, and the shooter is solid to nothing and not drawn.
/// g_Language is sv_language. The gibs have the English model in any language.
pub(crate) fn gib_shooter_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let german = eng.cvar_get_float(CvarRef::Name("sv_language")) as i32 == LANGUAGE_GERMAN;
    let index = eng.precache_model(if german { GERMAN_GIBS } else { HUMAN_GIBS });
    let frames = eng.model_frames(index as i32);
    let shooter = read_gib_keys(keys);
    finish_spawn(state, eng, ent, shooter, frames);
    true
}

/// With the sounds of CBreakable::MaterialSoundPrecache. The spawn is CGibShooter::Spawn. The
/// `shootmodel` key is pev->model (CEnvShooter::KeyValue). A shooter with no model is freed: the
/// engine stops the server there.
pub(crate) fn env_shooter_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let shooter = read_env_keys(keys);
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    if let Some(model) = last_value(keys, "shootmodel") {
        v.model = model.to_string();
    }
    let model = v.model.clone();
    if model.is_empty() {
        return false;
    }
    let index = eng.precache_model(&model);
    let frames = eng.model_frames(index as i32);
    for sound in material_sounds(shooter.material) {
        eng.precache_sound(sound);
    }
    finish_spawn(state, eng, ent, shooter, frames);
    true
}

/// The rest of CGibShooter::Spawn: the solidity and the draw, the defaults of the
/// delay and the life, the movedir and the body.
fn finish_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    mut shooter: Shooter,
    frames: i32,
) {
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_NOT;
        v.effects = EF_NODRAW;
        if shooter.delay == 0.0 {
            shooter.delay = 0.1;
        }
        if shooter.life == 0.0 {
            shooter.life = 25.0;
        }
    }
    crate::toggle::set_movedir(eng, ent);
    shooter.frames = frames;
    if let Some(v) = eng.ent_mut(ent) {
        v.body = frames;
    }
    state.set_kind(
        ent,
        if shooter.env {
            Kind::EnvShooter
        } else {
            Kind::GibShooter
        },
    );
    state.shooters.insert(ent, shooter);
}

/// The shooter starts its ShootThink now.
pub(crate) fn shooter_use(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let now = eng.time();
    if let Some(shooter) = state.shooters.get_mut(&ent) {
        shooter.think = ShooterThink::Shoot;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = now;
    }
}

/// The think of a shooter: ShootThink, or SUB_Remove for a shooter that has thrown its last gib.
pub(crate) fn shooter_think(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(shooter) = state.shooters.get(&ent) else {
        return;
    };
    match shooter.think {
        ShooterThink::Shoot => shoot(hooks, state, eng, ent),
        ShooterThink::Remove => util_remove(state, eng, ent),
        ShooterThink::Idle => {}
    }
}

/// The spread is along v_right, v_forward and v_up of gpGlobals. The shooter does not set them:
/// they hold what the last MAKE_VECTORS left, for example of the view of a player.
fn shoot(hooks: &gs_hooks::CombatHooks, state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let now = eng.time();
    let Some(shooter) = state.shooters.get(&ent) else {
        return;
    };
    let (delay, variance, speed, life) = (
        shooter.delay,
        shooter.variance,
        shooter.velocity,
        shooter.life,
    );
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let (movedir, origin, spawnflags) = (v.movedir, v.origin, v.spawnflags);
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = delay + now;
    }

    // The first two draws are stored over the next call. The rest stays on the x87 stack.
    let rnd_right = f64::from(eng.random_float(-1.0, 1.0) as f32);
    let rnd_forward = f64::from(eng.random_float(-1.0, 1.0) as f32);
    let rnd_up = eng.random_float(-1.0, 1.0);
    let [forward, right, up] = crate::global_vectors();
    // The right, then the forward, then the up spread, added in the original's order.
    let mut dir = movedir.map(f64::from);
    for (r, axis) in [(rnd_right, right), (rnd_forward, forward), (rnd_up, up)] {
        for i in 0..3 {
            dir[i] += r * f64::from(axis[i]) * f64::from(variance);
        }
    }
    let dir = direction(dir).map(|c| c as f32);

    if let Some(g) = create_gib(hooks, state, eng, ent) {
        let avelocity = [
            eng.random_float(100.0, 200.0) as f32,
            eng.random_float(100.0, 300.0) as f32,
        ];
        if let Some(v) = eng.ent_mut(g) {
            v.origin = origin;
            v.velocity = dir.map(|d| d * speed);
            v.avelocity[0] = avelocity[0];
            v.avelocity[1] = avelocity[1];
        }
        let think_in = eng.ent(g).map_or(0.0, |v| v.nextthink - now);
        // m_lifeTime gets the rounded product, and the test and the next think the unrounded one.
        let product = f64::from(life) * eng.random_float(0.95, 1.05);
        let mut life_time = product as f32;
        if product < f64::from(think_in) {
            if let Some(v) = eng.ent_mut(g) {
                v.nextthink = crate::plus(now, product);
            }
            life_time = 0.0;
        }
        if let Some(row) = state.gibs.get_mut(&g) {
            row.life_time = life_time;
        }
    }

    let Some(shooter) = state.shooters.get_mut(&ent) else {
        return;
    };
    shooter.gibs -= 1;
    if shooter.gibs <= 0 {
        if spawnflags & SF_GIBSHOOTER_REPEATABLE != 0 {
            shooter.gibs = shooter.capacity;
            shooter.think = ShooterThink::Idle;
        } else {
            shooter.think = ShooterThink::Remove;
        }
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = now;
        }
    }
}

/// CVAR_GET_FLOAT("violence_hgibs") != 0. The engine registers the cvar at 1, so an unregistered
/// cvar reads as 1.
pub(crate) fn violence_hgibs(eng: &dyn EngineApi) -> bool {
    if eng
        .cvar_get_string(CvarRef::Name("violence_hgibs"))
        .is_empty()
    {
        return true;
    }
    eng.cvar_get_float(CvarRef::Name("violence_hgibs")) != 0.0
}

/// A gibshooter throws a human gib, unless violence_hgibs is 0, and an env_shooter one of its
/// own model and render values.
fn create_gib(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) -> Option<u16> {
    let shooter = state.shooters.get(&ent)?;
    let frames = shooter.frames;
    let model = shooter
        .env
        .then(|| eng.ent(ent).map(|v| v.model.clone()))
        .flatten();
    match model {
        None => {
            if !violence_hgibs(eng) {
                return None;
            }
            let g = gib::gib_spawn(hooks, state, eng, HUMAN_GIBS)?;
            if let Some(row) = state.gibs.get_mut(&g) {
                row.blood_color = BLOOD_COLOR_RED;
            }
            if frames <= 1 {
                eng.alert_message(AlertType::AiConsole, b"GibShooter Body is <= 1!\n");
            }
            // Not the 0th gib, the skull, so the count of skulls is not random.
            let body = eng.random_long(1, frames - 1);
            if let Some(v) = eng.ent_mut(g) {
                v.body = body;
            }
            Some(g)
        }
        Some(model) => {
            let material = shooter.material;
            let g = gib::gib_spawn(hooks, state, eng, &model)?;
            let body = if frames > 1 {
                eng.random_long(0, frames - 1)
            } else {
                0
            };
            if let Some(row) = state.gibs.get_mut(&g) {
                row.blood_color = DONT_BLEED;
                row.material = material;
            }
            let copied = eng.ent(ent).map(|v| {
                (
                    v.rendermode,
                    v.renderamt,
                    v.rendercolor,
                    v.renderfx,
                    v.scale,
                    v.skin,
                )
            });
            if let (Some((rendermode, renderamt, rendercolor, renderfx, scale, skin)), Some(v)) =
                (copied, eng.ent_mut(g))
            {
                v.body = body;
                v.rendermode = rendermode;
                v.renderamt = renderamt;
                v.rendercolor = rendercolor;
                v.renderfx = renderfx;
                v.scale = scale;
                v.skin = skin;
            }
            Some(g)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::fire::use_entity;
    use crate::kind::UseType;
    use crate::Game;
    use gs_hooks::surface::GameDll;

    fn spawn(game: &mut Game, eng: &mut Double, ent: u16, keys: &[(&str, &str)]) -> bool {
        for (k, v) in keys {
            game.key_value(eng, ent, k, v);
        }
        game.spawn(eng, ent)
    }

    fn use_by_player(game: &mut Game, eng: &mut Double, ent: u16) {
        use_entity(
            &mut game.state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            eng,
            ent,
            None,
            Some(ent),
            UseType::Toggle,
        );
    }

    /// The gibs made so far, in edict order.
    fn gibs(eng: &Double) -> Vec<u16> {
        (0..16u16)
            .filter(|&e| eng.ent(e).is_some_and(|v| v.classname == "gib"))
            .collect()
    }

    const GIBSHOOTER: &[(&str, &str)] = &[
        ("classname", "gibshooter"),
        ("m_iGibs", "2"),
        ("m_flVelocity", "300"),
        ("m_flVariance", "0"),
    ];

    /// A shooter with no variance throws each gib along its movedir at the speed it
    /// was given, and the gib is a gib of the human model.
    #[test]
    fn a_gib_flies_along_the_movedir_at_the_given_speed() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        eng.set_time(1.0);
        assert!(spawn(&mut game, &mut eng, 1, GIBSHOOTER));
        use_by_player(&mut game, &mut eng, 1);
        game.think(&mut eng, 1);
        let made = gibs(&eng);
        assert_eq!(made.len(), 1);
        let g = eng.ent(made[0]).expect("an edict");
        assert_eq!(g.velocity, [300.0, 0.0, 0.0]);
        assert_eq!(g.model, HUMAN_GIBS);
    }

    /// CGibShooter::Precache: the German game counts the gibs of its own model.
    #[test]
    fn a_german_gibshooter_precaches_the_german_gibs() {
        for (language, model) in [("1", GERMAN_GIBS), ("0", HUMAN_GIBS)] {
            let mut eng = Double::new(16);
            eng.cvar_register("sv_language", language, 0);
            assert!(spawn(&mut Game::default(), &mut eng, 1, GIBSHOOTER));
            assert!(eng.models.iter().any(|m| m == model), "{model}");
        }
    }

    /// A shooter throws one gib each delay after it is used, and it is removed once
    /// its gibs are gone.
    #[test]
    fn a_shooter_throws_a_gib_each_delay_and_is_removed_when_empty() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        eng.set_time(1.0);
        spawn(&mut game, &mut eng, 1, GIBSHOOTER);
        use_by_player(&mut game, &mut eng, 1);
        game.think(&mut eng, 1);
        assert!((eng.ent(1).expect("an edict").nextthink - 1.1).abs() < 1e-4);
        eng.set_time(1.1);
        game.think(&mut eng, 1);
        assert_eq!(gibs(&eng).len(), 2);
        assert!(eng.removed.is_empty(), "the shooter is not removed yet");
        eng.set_time(1.2);
        game.think(&mut eng, 1);
        assert!(
            eng.marked_for_removal(1),
            "the last gib was thrown, so it is marked for removal"
        );
    }

    /// A repeatable shooter is not removed when its gibs run out, and fires again on use.
    #[test]
    fn a_repeatable_shooter_is_not_removed_and_fires_again() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        eng.set_time(1.0);
        let keys = [
            ("classname", "gibshooter"),
            ("m_iGibs", "1"),
            ("m_flVelocity", "100"),
            ("m_flVariance", "0"),
            ("spawnflags", "1"),
        ];
        spawn(&mut game, &mut eng, 1, &keys);
        use_by_player(&mut game, &mut eng, 1);
        game.think(&mut eng, 1);
        assert_eq!(gibs(&eng).len(), 1);
        eng.set_time(2.0);
        game.think(&mut eng, 1);
        assert!(eng.removed.is_empty(), "repeatable: not removed");
        use_by_player(&mut game, &mut eng, 1);
        game.think(&mut eng, 1);
        assert_eq!(gibs(&eng).len(), 2, "fired again on use");
    }

    /// An env_shooter throws gibs of its own model, with its render, and its gibs
    /// are of the same material set.
    #[test]
    fn an_env_shooter_throws_gibs_of_its_model_with_its_render() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        eng.set_time(1.0);
        let keys = [
            ("classname", "env_shooter"),
            ("shootmodel", "models/crate.mdl"),
            ("m_iGibs", "1"),
            ("m_flVelocity", "50"),
            ("m_flVariance", "0"),
        ];
        eng.ent_mut(1).expect("an edict").renderamt = 100.0;
        assert!(spawn(&mut game, &mut eng, 1, &keys));
        assert_eq!(game.state.kind(1), Some(Kind::EnvShooter));
        use_by_player(&mut game, &mut eng, 1);
        game.think(&mut eng, 1);
        let made = gibs(&eng);
        assert_eq!(made.len(), 1);
        let g = eng.ent(made[0]).expect("an edict");
        assert_eq!(g.model, "models/crate.mdl");
        assert_eq!(g.renderamt, 100.0, "the shooter's render is copied");
    }

    /// An env_shooter with no model is freed, and nothing is thrown.
    #[test]
    fn an_env_shooter_without_a_model_is_freed() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        assert!(!spawn(
            &mut game,
            &mut eng,
            1,
            &[("classname", "env_shooter")]
        ));
    }

    /// With the violence cvar at 0, a gibshooter throws nothing, and it still counts
    /// its gibs down.
    #[test]
    fn a_gibshooter_with_no_violence_throws_nothing() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        eng.set_time(1.0);
        eng.cvar_register("violence_hgibs", "1", 0);
        eng.cvar_set_float(CvarRef::Name("violence_hgibs"), 0.0);
        spawn(&mut game, &mut eng, 1, GIBSHOOTER);
        use_by_player(&mut game, &mut eng, 1);
        game.think(&mut eng, 1);
        assert!(gibs(&eng).is_empty());
    }

    /// The spread of a gib is along the directions the last MAKE_VECTORS left, not along the
    /// shooter's own: here a view up, whose right is -y and whose up is -x.
    #[test]
    fn the_spread_is_along_the_last_made_vectors() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        eng.set_time(1.0);
        let keys = [
            ("classname", "gibshooter"),
            ("angles", "0 90 0"),
            ("m_iGibs", "1"),
            ("m_flVelocity", "1"),
            ("m_flVariance", "0.5"),
        ];
        assert!(spawn(&mut game, &mut eng, 1, &keys));
        let mut draws = eng.random.clone();
        let [right, forward, up] = [0, 1, 2].map(|_| draws.random_float(-1.0, 1.0) as f32 * 0.5);
        crate::make_vectors([-90.0, 0.0, 0.0]);
        use_by_player(&mut game, &mut eng, 1);
        game.think(&mut eng, 1);
        let dir = [-up, 1.0 - right, forward];
        let len = dir.iter().map(|c| c * c).sum::<f32>().sqrt();
        let velocity = eng.ent(gibs(&eng)[0]).expect("a gib").velocity;
        for i in 0..3 {
            assert!(
                (velocity[i] - dir[i] / len).abs() < 1e-5,
                "{velocity:?} is not {dir:?} / {len}"
            );
        }
    }
}
