//! Sprite entities: env_sprite, env_glow and cycler_sprite. Each one animates its frame from its
//! think; env_sprite and cycler_sprite toggle through Use.

use gs_hooks::surface::{AlertType, EngineApi};
use gs_proto::text::Text as _;

use crate::consts::{
    DAMAGE_YES, EF_NODRAW, MOVETYPE_NOCLIP, MOVETYPE_NONE, SOLID_NOT, SOLID_SLIDEBOX,
};
use crate::entity::GameState;
use crate::factory::{key, Keys};
use crate::kind::{should_toggle, Kind, UseType};
use crate::trigger::Look;

/// SF_SPRITE_STARTON.
pub(crate) const SF_SPRITE_STARTON: i32 = 1 << 0;
/// SF_SPRITE_ONCE.
const SF_SPRITE_ONCE: i32 = 1 << 1;
/// The think interval of the animating sprites.
const THINK_DELAY: f32 = 0.1;

/// The per-entity state of an animating sprite: the m_maxFrame, m_lastTime
/// and the spawnflag that ends an env_sprite's animation.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sprite {
    /// m_maxFrame: MODEL_FRAMES - 1.
    pub(crate) max_frame: f32,
    /// m_lastTime: the time of the last think.
    pub(crate) last_time: f32,
    /// SF_SPRITE_ONCE, read from spawnflags.
    pub(crate) once: bool,
    /// m_animate, the cycler's toggle.
    pub(crate) animate: bool,
    /// The think is AnimateUntilDead, which AnimateAndDie sets (laser.rs), not AnimateThink.
    pub(crate) dying: bool,
    /// An env_sprite with a targetname and no SF_SPRITE_STARTON, which starts each round off.
    pub(crate) starts_off: bool,
    /// The render fields that a cycler_sprite had at its spawn.
    look: Look,
}

/// The model's frame count less one, as CGlow, CSprite and CCyclerSprite
/// store it at spawn.
pub(crate) fn max_frame_of(eng: &mut dyn EngineApi, ent: u16) -> f32 {
    let index = eng.ent(ent).map_or(0, |v| v.modelindex);
    (eng.model_frames(i32::from(index)) - 1) as f32
}

/// The solid, movetype, effects and frame every sprite class clears at spawn.
pub(crate) fn clear_for_spawn(eng: &mut dyn EngineApi, ent: u16, solid: u8) {
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = solid;
        v.movetype = MOVETYPE_NONE;
        v.effects = 0;
        v.frame = 0.0;
    }
}

/// PRECACHE_MODEL and SET_MODEL on the entity's model key.
fn precache_and_set(eng: &mut dyn EngineApi, ent: u16, model: &str) {
    eng.precache_model(model);
    eng.set_model(ent, model);
}

/// The sprite is hidden with EF_NODRAW and its think is cancelled. It is never removed.
pub(crate) fn turn_off(eng: &mut dyn EngineApi, ent: u16) {
    if let Some(v) = eng.ent_mut(ent) {
        v.effects = EF_NODRAW;
        v.nextthink = 0.0;
    }
}

/// The sprite animates when it has a framerate and more than one frame, or when it plays once.
pub(crate) fn turn_on(sprite: &mut Sprite, eng: &mut dyn EngineApi, ent: u16) {
    let now = eng.time();
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.effects = 0;
    if (v.framerate != 0.0 && sprite.max_frame > 1.0) || sprite.once {
        // SetThink(&CSprite::AnimateThink).
        sprite.dying = false;
        v.nextthink = now;
        sprite.last_time = now;
    }
    v.frame = 0.0;
}

/// `turn_on` of the sprite `ent`, for the classes that own one (env_laser).
pub(crate) fn sprite_turn_on(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    if let Some(sprite) = game.sprites.get_mut(&ent) {
        turn_on(sprite, eng, ent);
    }
}

/// A new env_sprite of the model `name` at `origin`: SpriteInit sets the model and the origin and
/// runs Spawn, which turns it on, as it has no targetname. It is then solid not and noclip, and
/// turned on again when `animate`.
pub(crate) fn sprite_create(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    name: &str,
    origin: [f32; 3],
    animate: bool,
) -> Option<u16> {
    let e = eng.create_entity()?;
    if let Some(v) = eng.ent_mut(e) {
        v.model = name.to_string();
        v.origin = origin;
    }
    clear_for_spawn(eng, e, SOLID_NOT);
    precache_and_set(eng, e, name);
    if let Some(v) = eng.ent_mut(e) {
        v.skin = 0;
        v.body = 0;
    }
    let mut sprite = Sprite {
        max_frame: max_frame_of(eng, e),
        last_time: 0.0,
        once: false,
        animate: true,
        dying: false,
        starts_off: false,
        look: Look::default(),
    };
    turn_on(&mut sprite, eng, e);
    if let Some(v) = eng.ent_mut(e) {
        v.classname = "env_sprite".to_string();
        v.solid = SOLID_NOT;
        v.movetype = MOVETYPE_NOCLIP;
    }
    if animate {
        turn_on(&mut sprite, eng, e);
    }
    game.set_kind(e, Kind::EnvSprite);
    game.sprites.insert(e, sprite);
    Some(e)
}

/// The think becomes AnimateUntilDead, which removes the sprite after its last frame.
pub(crate) fn animate_and_die(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    framerate: f64,
) {
    let now = eng.time();
    let Some(row) = state.sprites.get_mut(&ent) else {
        return;
    };
    row.dying = true;
    let max_frame = row.max_frame;
    if let Some(v) = eng.ent_mut(ent) {
        v.framerate = framerate as f32;
        v.dmgtime = crate::plus(now, f64::from(max_frame) / framerate);
        v.nextthink = now;
    }
}

/// The colour and amount are ints, so a float colour is truncated on the way.
pub(crate) fn set_transparency(
    eng: &mut dyn EngineApi,
    ent: u16,
    mode: i32,
    rgb: [i32; 3],
    amount: i32,
    fx: i32,
) {
    if let Some(v) = eng.ent_mut(ent) {
        v.rendermode = mode;
        v.rendercolor = rgb.map(|c| c as f32);
        v.renderamt = amount as f32;
        v.renderfx = fx;
    }
}

/// Adds `frames` to the frame, which wraps at the last one. A play-once sprite that runs past
/// it is hidden with TurnOff, not removed. The frame is compared as it is on the x87 stack,
/// before it is rounded to its float.
fn env_sprite_animate(sprite: &Sprite, eng: &mut dyn EngineApi, ent: u16, frames: f64) {
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    let frame = f64::from(v.frame) + frames;
    v.frame = frame as f32;
    if frame <= f64::from(sprite.max_frame) {
        return;
    }
    if sprite.once {
        turn_off(eng, ent);
    } else if sprite.max_frame > 0.0 {
        v.frame %= sprite.max_frame;
    }
}

/// `framerate * (now - last_time)`, unrounded.
fn frames_since(framerate: f32, now: f32, last_time: f32) -> f64 {
    f64::from(framerate) * (f64::from(now) - f64::from(last_time))
}

/// The model, spawnflags and targetname are the entvars applied before Spawn. A targetname key
/// with an empty value still allocates a non-null string_t, so a present key counts as set.
/// Nothing gives a sprite an aiment before its Spawn, so Precache zeroes the skin and body.
pub(crate) fn env_sprite_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let (model, spawnflags, targetname) = eng.ent(ent).map_or_else(
        || (String::new(), 0, false),
        |v| (v.model.clone(), v.spawnflags, !v.targetname.is_empty()),
    );
    let targetname = targetname || key(keys, "targetname").is_some();
    clear_for_spawn(eng, ent, SOLID_NOT);
    precache_and_set(eng, ent, &model);
    if let Some(v) = eng.ent_mut(ent) {
        v.skin = 0;
        v.body = 0;
    }
    let max_frame = max_frame_of(eng, ent);
    let now = eng.time();
    let mut sprite = Sprite {
        max_frame,
        last_time: now,
        once: spawnflags & SF_SPRITE_ONCE != 0,
        animate: true,
        dying: false,
        starts_off: targetname && spawnflags & SF_SPRITE_STARTON == 0,
        look: Look::default(),
    };
    if sprite.starts_off {
        turn_off(eng, ent);
    } else {
        turn_on(&mut sprite, eng, ent);
    }
    // Worldcraft only sets the yaw, so it is copied to roll.
    if let Some(v) = eng.ent_mut(ent) {
        if v.angles[1] != 0.0 && v.angles[2] == 0.0 {
            v.angles[2] = v.angles[1];
            v.angles[1] = 0.0;
        }
    }
    game.set_kind(ent, Kind::EnvSprite);
    game.sprites.insert(ent, sprite);
    true
}

/// The frame moves on by the framerate, every 0.1 s. A dying sprite (AnimateUntilDead) is
/// removed once the time passes its dmgtime, and otherwise thinks again this frame.
pub(crate) fn env_sprite_think(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let now = eng.time();
    let dying = game.sprites.get(&ent).is_some_and(|s| s.dying);
    if dying && now > eng.ent(ent).map_or(0.0, |v| v.dmgtime) {
        crate::fire::util_remove(game, eng, ent);
        return;
    }
    let Some(sprite) = game.sprites.get_mut(&ent) else {
        return;
    };
    let framerate = eng.ent(ent).map_or(0.0, |v| v.framerate);
    let frames = frames_since(framerate, now, sprite.last_time);
    env_sprite_animate(sprite, eng, ent, frames);
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = if dying { now } else { now + THINK_DELAY };
    }
    sprite.last_time = now;
}

/// The sprite is on when its effects are not EF_NODRAW.
pub(crate) fn env_sprite_use(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    use_type: UseType,
) {
    let on = eng.ent(ent).is_some_and(|v| v.effects != EF_NODRAW);
    if !should_toggle(use_type, on) {
        return;
    }
    let Some(sprite) = game.sprites.get_mut(&ent) else {
        return;
    };
    if on {
        turn_off(eng, ent);
    } else {
        turn_on(sprite, eng, ent);
    }
}

/// The glow thinks only when it has a framerate and more than one frame.
pub(crate) fn env_glow_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    let model = eng.ent(ent).map_or_else(String::new, |v| v.model.clone());
    clear_for_spawn(eng, ent, SOLID_NOT);
    precache_and_set(eng, ent, &model);
    let max_frame = max_frame_of(eng, ent);
    let now = eng.time();
    let framerate = eng.ent(ent).map_or(0.0, |v| v.framerate);
    if max_frame > 1.0 && framerate != 0.0 {
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = now + THINK_DELAY;
        }
    }
    game.set_kind(ent, Kind::EnvGlow);
    game.sprites.insert(
        ent,
        Sprite {
            max_frame,
            last_time: now,
            once: false,
            animate: true,
            dying: false,
            starts_off: false,
            look: Look::default(),
        },
    );
    true
}

/// The frame moves on by the framerate every 0.1 s and wraps at the last frame.
pub(crate) fn env_glow_think(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(sprite) = game.sprites.get_mut(&ent) else {
        return;
    };
    let now = eng.time();
    let framerate = eng.ent(ent).map_or(0.0, |v| v.framerate);
    let frames = frames_since(framerate, now, sprite.last_time);
    if let Some(v) = eng.ent_mut(ent) {
        if sprite.max_frame > 0.0 {
            v.frame = (f64::from(v.frame) + frames) as f32 % sprite.max_frame;
        }
        v.nextthink = now + THINK_DELAY;
    }
    sprite.last_time = now;
}

pub(crate) fn cycler_sprite_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    let model = eng.ent(ent).map_or_else(String::new, |v| v.model.clone());
    clear_for_spawn(eng, ent, SOLID_SLIDEBOX);
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = now + THINK_DELAY;
    }
    precache_and_set(eng, ent, &model);
    if let Some(v) = eng.ent_mut(ent) {
        v.takedamage = DAMAGE_YES;
    }
    let max_frame = max_frame_of(eng, ent);
    let look = eng.ent(ent).map_or_else(Look::default, Look::of);
    game.set_kind(ent, Kind::CyclerSprite);
    game.sprites.insert(
        ent,
        Sprite {
            max_frame,
            last_time: now,
            once: false,
            animate: true,
            dying: false,
            starts_off: false,
            look,
        },
    );
    true
}

/// The frame advances only while the cycler is animating and has more than one frame
/// (ShouldAnimate).
pub(crate) fn cycler_sprite_think(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(sprite) = game.sprites.get_mut(&ent) else {
        return;
    };
    let now = eng.time();
    let framerate = eng.ent(ent).map_or(0.0, |v| v.framerate);
    if sprite.animate && sprite.max_frame > 1.0 {
        let frames = frames_since(framerate, now, sprite.last_time);
        cycler_sprite_animate(sprite, eng, ent, frames);
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = now + THINK_DELAY;
    }
    sprite.last_time = now;
}

/// The env_sprite of CleanUpMap.
pub(crate) fn env_sprite_restart(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.solid = SOLID_NOT;
    v.movetype = MOVETYPE_NONE;
    v.effects = 0;
    v.frame = 0.0;
    let Some(sprite) = game.sprites.get_mut(&ent) else {
        return;
    };
    if sprite.starts_off {
        turn_off(eng, ent);
    } else {
        turn_on(sprite, eng, ent);
    }
}

pub(crate) fn cycler_sprite_restart(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_SLIDEBOX;
        v.movetype = MOVETYPE_NONE;
        v.takedamage = DAMAGE_YES;
        v.effects = 0;
        v.frame = 0.0;
        v.nextthink = now + THINK_DELAY;
    }
    if let Some(sprite) = game.sprites.get_mut(&ent) {
        sprite.animate = true;
        sprite.last_time = now;
        if let Some(v) = eng.ent_mut(ent) {
            sprite.look.put_on(v, 0);
        }
    }
}

pub(crate) fn cycler_sprite_use(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    if let Some(sprite) = game.sprites.get_mut(&ent) {
        sprite.animate = !sprite.animate;
    }
    let line = eng.ent(ent).map(|v| format!("Sprite: {}\n", v.model));
    if let Some(line) = line {
        eng.alert_message(AlertType::Console, &line.raw());
    }
}

/// The compiler puts it into Think, where `frames` is not rounded before the sum.
fn cycler_sprite_animate(sprite: &Sprite, eng: &mut dyn EngineApi, ent: u16, frames: f64) {
    if let Some(v) = eng.ent_mut(ent) {
        v.frame = (f64::from(v.frame) + frames) as f32;
        if sprite.max_frame > 0.0 {
            v.frame %= sprite.max_frame;
        }
    }
}

pub(crate) fn cycler_sprite_take_damage(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) -> bool {
    let Some(sprite) = game.sprites.get(&ent) else {
        return false;
    };
    if sprite.max_frame > 1.0 {
        cycler_sprite_animate(sprite, eng, ent, 1.0);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::Game;
    use gs_hooks::surface::GameDll;

    fn spawn(game: &mut Game, eng: &mut Double, ent: u16, keys: &[(&str, &str)]) -> bool {
        for (k, v) in keys {
            game.key_value(eng, ent, k, v);
        }
        game.spawn(eng, ent)
    }

    /// A model with `frames` frames, precached so its index is known.
    fn model(eng: &mut Double, name: &str, frames: i32) {
        let index = eng.precache_model(name) as usize;
        eng.set_model_frames(index, frames);
    }

    const ENV_SPRITE: &[(&str, &str)] = &[
        ("classname", "env_sprite"),
        ("model", "sprites/flare1.spr"),
        ("framerate", "10"),
    ];

    /// A sprite with a framerate animates on think: 10 frames a second over 0.1 seconds moves the
    /// frame by one.
    #[test]
    fn env_sprite_with_a_framerate_animates_on_think() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        model(&mut eng, "sprites/flare1.spr", 9);
        assert!(spawn(&mut game, &mut eng, 1, ENV_SPRITE));
        eng.set_time(0.1);
        game.think(&mut eng, 1);
        eng.set_time(0.2);
        game.think(&mut eng, 1);
        let v = eng.ent(1).unwrap();
        assert!((v.frame - 2.0).abs() < 1e-4, "frame {}", v.frame);
        assert!((v.nextthink - 0.3).abs() < 1e-4);
        assert_eq!(v.effects, 0);
    }

    /// SF_SPRITE_ONCE (spawnflag 2): the sprite runs past its last frame and is hidden with
    /// EF_NODRAW, not removed.
    #[test]
    fn play_once_sprite_is_hidden_past_its_last_frame() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        model(&mut eng, "sprites/flare1.spr", 3);
        let keys = [
            ("classname", "env_sprite"),
            ("model", "sprites/flare1.spr"),
            ("framerate", "10"),
            ("spawnflags", "2"),
        ];
        assert!(spawn(&mut game, &mut eng, 1, &keys));
        for step in 1..=30 {
            eng.set_time(step as f32 * 0.1);
            game.think(&mut eng, 1);
        }
        let v = eng.ent(1).unwrap();
        assert_eq!(v.effects, EF_NODRAW, "hidden at the last frame");
        assert!(!eng.removed.contains(&1), "hidden, not removed");
    }

    /// A targeted sprite with no STARTON flag starts hidden, and Use shows it.
    #[test]
    fn a_targeted_env_sprite_starts_hidden_and_use_shows_it() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        model(&mut eng, "sprites/flare1.spr", 9);
        let keys = [
            ("classname", "env_sprite"),
            ("model", "sprites/flare1.spr"),
            ("targetname", "s"),
        ];
        assert!(spawn(&mut game, &mut eng, 1, &keys));
        assert_eq!(eng.ent(1).unwrap().effects, EF_NODRAW);
        env_sprite_use(&mut game.state, &mut eng, 1, UseType::Toggle);
        assert_eq!(eng.ent(1).unwrap().effects, 0);
    }

    /// A yaw-only angle is copied to roll.
    #[test]
    fn a_yaw_only_sprite_angle_moves_to_roll() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        model(&mut eng, "sprites/flare1.spr", 1);
        let keys = [
            ("classname", "env_sprite"),
            ("model", "sprites/flare1.spr"),
            ("angles", "0 90 0"),
        ];
        assert!(spawn(&mut game, &mut eng, 1, &keys));
        assert_eq!(eng.ent(1).unwrap().angles, [0.0, 0.0, 90.0]);
    }

    /// An env_glow with a framerate and several frames thinks; without a
    /// framerate it never does.
    #[test]
    fn env_glow_thinks_only_when_it_animates() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        model(&mut eng, "sprites/flare1.spr", 5);
        let moving = [
            ("classname", "env_glow"),
            ("model", "sprites/flare1.spr"),
            ("framerate", "10"),
        ];
        assert!(spawn(&mut game, &mut eng, 1, &moving));
        assert!((eng.ent(1).unwrap().nextthink - 0.1).abs() < 1e-4);
        let still = [("classname", "env_glow"), ("model", "sprites/flare1.spr")];
        assert!(spawn(&mut game, &mut eng, 2, &still));
        assert_eq!(eng.ent(2).unwrap().nextthink, 0.0);
    }

    /// A cycler advances its frame on think, and Use stops it.
    #[test]
    fn a_cycler_sprite_animates_until_used() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        model(&mut eng, "models/orange.mdl", 5);
        let keys = [
            ("classname", "cycler_sprite"),
            ("model", "models/orange.mdl"),
            ("framerate", "10"),
        ];
        assert!(spawn(&mut game, &mut eng, 1, &keys));
        eng.set_time(0.1);
        game.think(&mut eng, 1);
        assert!((eng.ent(1).unwrap().frame - 1.0).abs() < 1e-4);
        cycler_sprite_use(&mut game.state, &mut eng, 1);
        eng.set_time(0.2);
        game.think(&mut eng, 1);
        assert!((eng.ent(1).unwrap().frame - 1.0).abs() < 1e-4, "stopped");
    }

    /// Sprite Spawn reads entvars after key application, so duplicate map keys use their last
    /// value.
    #[test]
    fn sprite_spawns_use_the_applied_entvars() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        for name in ["sprites/first.spr", "sprites/last.spr"] {
            model(&mut eng, name, 5);
        }
        let keys = [
            ("classname", "env_sprite"),
            ("model", "sprites/first.spr"),
            ("model", "sprites/last.spr"),
            ("targetname", "sprite"),
            ("spawnflags", "0"),
            ("spawnflags", "1"),
        ];
        assert!(spawn(&mut game, &mut eng, 1, &keys));
        let sprite = eng.ent(1).unwrap();
        assert_eq!(sprite.model, "sprites/last.spr");
        assert_eq!(sprite.effects, 0, "the applied STARTON leaves it visible");

        assert!(spawn(
            &mut game,
            &mut eng,
            2,
            &[
                ("classname", "env_glow"),
                ("model", "sprites/first.spr"),
                ("model", "sprites/last.spr"),
            ]
        ));
        assert_eq!(eng.ent(2).unwrap().model, "sprites/last.spr");
        assert!(spawn(
            &mut game,
            &mut eng,
            3,
            &[
                ("classname", "cycler_sprite"),
                ("model", "sprites/first.spr"),
                ("model", "sprites/last.spr"),
            ]
        ));
        assert_eq!(eng.ent(3).unwrap().model, "sprites/last.spr");
    }

    /// An empty targetname key still allocates a non-null string_t, so the sprite starts off.
    #[test]
    fn an_empty_targetname_key_still_turns_an_env_sprite_off() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        model(&mut eng, "sprites/glow.spr", 5);
        let keys = [
            ("classname", "env_sprite"),
            ("model", "sprites/glow.spr"),
            ("targetname", ""),
        ];
        assert!(spawn(&mut game, &mut eng, 1, &keys));
        assert_eq!(eng.ent(1).unwrap().effects, EF_NODRAW);
    }

    /// An empty model reaches PRECACHE_MODEL, whose production engine path raises Host_Error,
    /// instead of silently freeing it.
    #[test]
    fn a_sprite_without_a_model_precaches_the_empty_name() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        assert!(spawn(&mut game, &mut eng, 1, &[("classname", "env_glow")]));
        assert!(spawn(
            &mut game,
            &mut eng,
            2,
            &[("classname", "cycler_sprite")]
        ));
        assert!(spawn(
            &mut game,
            &mut eng,
            3,
            &[("classname", "env_sprite")]
        ));
        assert_eq!(eng.models, vec![String::new()]);
    }

    /// A shot advances a damageable cycler sprite by one frame and wraps at m_maxFrame.
    #[test]
    fn a_hit_advances_a_damageable_cycler_sprite() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        model(&mut eng, "models/orange.mdl", 5);
        assert!(spawn(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "cycler_sprite"),
                ("model", "models/orange.mdl")
            ]
        ));
        assert_eq!(eng.ent(1).unwrap().takedamage, DAMAGE_YES);
        eng.ent_mut(1).unwrap().frame = 3.5;
        assert!(cycler_sprite_take_damage(&mut game.state, &mut eng, 1));
        assert!((eng.ent(1).unwrap().frame - 0.5).abs() < 1e-4);
    }

    /// The frame is rounded once a think: the framerate times the time since the last one is added
    /// to it on the x87 stack. Three thinks at 0.8 frames a second, and a play-once sprite.
    #[test]
    fn a_sprite_and_a_glow_round_their_frame_once_a_think() {
        for class in ["env_sprite", "env_glow"] {
            let mut game = Game::default();
            let mut eng = Double::new(4);
            model(&mut eng, "sprites/flare1.spr", 9);
            let keys = [
                ("classname", class),
                ("model", "sprites/flare1.spr"),
                ("framerate", "0.8"),
            ];
            assert!(spawn(&mut game, &mut eng, 1, &keys));
            let mut now = 0.0;
            for _ in 0..3 {
                now += 0.1;
                eng.set_time(now);
                game.think(&mut eng, 1);
            }
            assert_eq!(eng.ent(1).unwrap().frame, 0.240_000_02, "{class}");
        }
    }

    /// A named env_sprite without SF_SPRITE_STARTON is off again at each round start, also when
    /// its targetname key is empty, which is not a null string.
    #[test]
    fn a_sprite_with_an_empty_targetname_starts_each_round_off() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        model(&mut eng, "sprites/flare1.spr", 9);
        let keys = [
            ("classname", "env_sprite"),
            ("model", "sprites/flare1.spr"),
            ("targetname", ""),
        ];
        assert!(spawn(&mut game, &mut eng, 1, &keys));
        env_sprite_use(&mut game.state, &mut eng, 1, UseType::Toggle);
        assert_eq!(eng.ent(1).unwrap().effects, 0);
        env_sprite_restart(&mut game.state, &mut eng, 1);
        assert_eq!(eng.ent(1).unwrap().effects, EF_NODRAW);
    }

    /// Pins CCyclerSprite::Use and Restart: a use stops the animation and names the model in the
    /// console. The round restart starts it again and puts back the render fields of the spawn,
    /// which an env_render may have changed.
    #[test]
    fn a_cycler_sprite_names_its_model_and_gets_its_look_back() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        model(&mut eng, "sprites/flare1.spr", 9);
        let keys = [
            ("classname", "cycler_sprite"),
            ("model", "sprites/flare1.spr"),
            ("framerate", "10"),
            ("rendermode", "5"),
            ("renderamt", "200"),
            ("renderfx", "3"),
            ("rendercolor", "10 20 30"),
        ];
        assert!(spawn(&mut game, &mut eng, 1, &keys));
        for on in [false, true, false] {
            crate::fire::use_entity(
                &mut game.state,
                &mut crate::actors::Tables::with_players(&[]).actors(),
                &mut eng,
                1,
                None,
                None,
                UseType::Off,
            );
            assert_eq!(game.state.sprites[&1].animate, on);
        }
        let line = (
            AlertType::Console,
            "Sprite: sprites/flare1.spr\n".to_string(),
        );
        assert_eq!(eng.alerts, vec![line; 3]);

        let v = eng.ent_mut(1).unwrap();
        (v.rendermode, v.renderamt, v.renderfx) = (0, 0.0, 0);
        v.rendercolor = [0.0; 3];
        cycler_sprite_restart(&mut game.state, &mut eng, 1);
        assert!(game.state.sprites[&1].animate);
        let v = eng.ent(1).unwrap();
        assert_eq!((v.rendermode, v.renderamt, v.renderfx), (5, 200.0, 3));
        assert_eq!(v.rendercolor, [10.0, 20.0, 30.0]);
    }
}
