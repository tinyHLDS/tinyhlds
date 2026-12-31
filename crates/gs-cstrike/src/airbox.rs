//! The item_airbox, CItemAirBox: an armoury_entity that can fly up and down and that can carry a
//! sprite, which goes out when the last item is taken.

use gs_hooks::surface::EngineApi;

use crate::armoury;
use crate::consts::{EF_NODRAW, MOVETYPE_FOLLOW, MOVETYPE_NOCLIP};
use crate::effects::each_key;
use crate::entity::{EntRef, GameState};
use crate::entvars::{alloc_string, atof, atoi, string_to_vector};
use crate::factory::Keys;
use crate::fire::util_remove;
use crate::maprules::c_int;
use crate::multiplay::Rules;
use crate::sprite::{self, SF_SPRITE_STARTON};

/// The fields of one CItemAirBox that its functions use after Spawn.
#[derive(Debug, PartialEq)]
pub(crate) struct Airbox {
    /// `m_hSprite`, the sprite that follows the box.
    sprite: Option<EntRef>,
    /// `m_flyup`: the vertical speed of the next move, whose sign changes at each one.
    flyup: f32,
    /// `m_delay`: the seconds of one move.
    delay: f32,
}

impl Airbox {
    fn flies(&self) -> bool {
        self.flyup > 0.0 && f64::from(self.delay) > 0.01
    }
}

/// The `sprite_` keys of CItemAirBox::KeyValue.
#[derive(Default)]
struct SpriteKeys {
    model: Option<String>,
    color: [f32; 3],
    render_fx: i32,
    render_mode: i32,
    render_amt: f32,
    scale: f32,
    framerate: f32,
}

/// The keys past these ones are the armoury_entity's. The first move is 1 s on.
pub(crate) fn airbox_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    armoury::armoury_spawn(state, eng, ent, keys);
    let mut look = SpriteKeys::default();
    let (mut flyup, mut delay) = (0.0, 0.0);
    each_key(eng, ent, keys, |_, key, value| match key {
        "flyup" => flyup = atof(value),
        "delay" => delay = atof(value),
        "sprite_model" => look.model = Some(alloc_string(value)),
        "sprite_renderfx" => look.render_fx = atoi(value),
        "sprite_rendermode" => look.render_mode = atoi(value),
        "sprite_renderamt" => look.render_amt = atof(value),
        "sprite_rendercolor" => look.color = string_to_vector(value),
        "sprite_scale" => look.scale = atof(value),
        "sprite_framerate" => look.framerate = atof(value),
        _ => {}
    });
    if let Some(v) = eng.ent_mut(ent) {
        v.movetype = MOVETYPE_NOCLIP;
    }
    let sprite = attach_sprite(state, eng, ent, &look);
    let airbox = Airbox {
        sprite,
        flyup,
        delay,
    };
    let first = eng.time() + 1.0;
    if let Some(v) = eng.ent_mut(ent).filter(|_| airbox.flies()) {
        v.nextthink = first;
    }
    state.airboxes.insert(ent, airbox);
    true
}

/// The sprite of the `sprite_model` key, which follows the box (SetAttachment).
fn attach_sprite(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    look: &SpriteKeys,
) -> Option<EntRef> {
    let model = look.model.as_deref()?;
    let (origin, body) = eng.ent(ent).map(|v| (v.origin, v.body))?;
    let e = sprite::sprite_create(state, eng, model, origin, false)?;
    let (mode, amount) = (look.render_mode, c_int(look.render_amt));
    sprite::set_transparency(eng, e, mode, look.color.map(c_int), amount, look.render_fx);
    if let Some(v) = eng.ent_mut(e) {
        v.scale = look.scale;
        v.skin = i32::from(ent);
        v.body = body;
        v.aiment = Some(ent);
        v.movetype = MOVETYPE_FOLLOW;
        v.spawnflags |= SF_SPRITE_STARTON;
        v.framerate = look.framerate;
    }
    sprite::sprite_turn_on(state, eng, e);
    EntRef::new(eng, e)
}

/// The box flies at `flyup` for `delay` seconds, then as fast the other way.
pub(crate) fn airbox_think(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let now = eng.time();
    if let (Some(airbox), Some(v)) = (state.airboxes.get_mut(&ent), eng.ent_mut(ent)) {
        v.velocity[2] = airbox.flyup;
        airbox.flyup = -airbox.flyup;
        v.nextthink = now + airbox.delay;
    }
}

/// Runs after the armoury's touch. An empty box stops and its sprite goes out. The original crashes
/// here for a box without a sprite.
pub(crate) fn airbox_touched(state: &GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(airbox) = state.airboxes.get(&ent) else {
        return;
    };
    let Some(v) = eng.ent_mut(ent).filter(|v| v.effects & EF_NODRAW != 0) else {
        return;
    };
    v.nextthink = 0.0;
    v.velocity = [0.0; 3];
    if let Some(sprite) = airbox.sprite.and_then(|sprite| sprite.get(eng)) {
        sprite::turn_off(eng, sprite);
    }
}

/// The box is back where the map put it and flies up again a tenth of a second on. Its sprite is an
/// env_sprite, which the same clean-up puts on again without the follow.
pub(crate) fn airbox_restart(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &mut Rules,
    ent: u16,
) {
    armoury::armoury_restart(state, eng, rules, ent);
    let placed = eng.ent(ent).map_or([0.0; 3], |v| v.oldorigin);
    eng.set_origin(ent, placed);
    let next = eng.time() + 0.1;
    if let (Some(airbox), Some(v)) = (state.airboxes.get_mut(&ent), eng.ent_mut(ent)) {
        v.velocity = [0.0; 3];
        if airbox.flyup < 0.0 {
            airbox.flyup = -airbox.flyup;
        }
        if airbox.flies() {
            v.nextthink = next;
        }
    }
}

/// The sprite goes with its box.
pub(crate) fn on_destroy(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let sprite = state.airboxes.get_mut(&ent).and_then(|a| a.sprite.take());
    if let Some(sprite) = sprite.and_then(|sprite| sprite.get(eng)) {
        util_remove(state, eng, sprite);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::armoury::tests::{entity, two_players};
    use crate::consts::{FL_KILLME, MOVETYPE_NONE};
    use crate::double::Double;
    use crate::multiplay::cleanup::clean_up_map;
    use crate::object_caps::{object_caps, FCAP_MUST_RESET};
    use crate::Game;
    use gs_hooks::surface::GameDll;

    /// A server with two players and an airbox of one MP5 at edict 20.
    fn airbox(extra: &[(&str, &str)]) -> (Game, Double) {
        let mut game = Game::default();
        let mut eng = Double::new(64);
        two_players(&mut game, &mut eng);
        eng.set_time(10.0);
        let mut keys = vec![
            ("classname", "item_airbox"),
            ("item", "0"),
            ("count", "1"),
            ("origin", "100 200 300"),
        ];
        keys.extend(extra);
        entity(&mut game, &mut eng, 20, &keys);
        (game, eng)
    }

    const SPRITE: [(&str, &str); 9] = [
        ("flyup", "30"),
        ("delay", "2"),
        ("sprite_model", "sprites/old.spr"),
        ("sprite_model", "sprites/flare1.spr"),
        ("sprite_rendermode", "5"),
        ("sprite_renderamt", "200.9"),
        ("sprite_rendercolor", "10 20 30"),
        ("sprite_renderfx", "14"),
        ("sprite_scale", "0.5"),
    ];

    /// The sprite that follows the airbox of `airbox`.
    fn sprite_of(eng: &Double) -> u16 {
        let follows = |e: &u16| eng.ent(*e).is_some_and(|v| v.aiment == Some(20));
        (1..64).find(follows).expect("a sprite follows the box")
    }

    /// Pins CItemAirBox::Spawn and KeyValue: the box does not fall, and the last `sprite_model`
    /// follows it with the look of the sprite keys.
    #[test]
    fn an_airbox_hangs_in_the_air_with_its_sprite() {
        let (_, eng) = airbox(&SPRITE);
        let v = eng.ent(20).expect("the box");
        assert_eq!((v.movetype, v.nextthink), (MOVETYPE_NOCLIP, 11.0));
        let v = eng.ent(sprite_of(&eng)).expect("the sprite");
        assert_eq!(v.model, "sprites/flare1.spr");
        assert_eq!((v.movetype, v.skin), (MOVETYPE_FOLLOW, 20));
        assert_eq!((v.rendermode, v.renderamt, v.renderfx), (5, 200.0, 14));
        assert_eq!((v.rendercolor, v.scale), ([10.0, 20.0, 30.0], 0.5));
    }

    /// Pins CItemAirBox::MoveUp: up for `delay` seconds, then down. A `delay` of 0.01 is no flight.
    #[test]
    fn an_airbox_flies_up_and_down() {
        let (mut game, mut eng) = airbox(&SPRITE);
        for (now, speed) in [(11.0, 30.0), (13.0, -30.0), (15.0, 30.0)] {
            eng.set_time(now);
            game.think(&mut eng, 20);
            let v = eng.ent(20).expect("the box");
            assert_eq!((v.velocity[2], v.nextthink), (speed, now + 2.0));
        }
        let (_, eng) = airbox(&[("flyup", "30"), ("delay", "0.01")]);
        assert_eq!(eng.ent(20).expect("the box").nextthink, 0.0);
    }

    /// Pins CItemAirBox::Touch and Restart: the touch that takes the last item stops the box and
    /// puts the sprite out. The round restart puts the box back and it flies up again.
    /// CSprite::Restart puts the sprite on, and it follows no more.
    #[test]
    fn an_empty_airbox_stops_and_the_restart_puts_it_back() {
        let (mut game, mut eng) = airbox(&SPRITE);
        let sprite = sprite_of(&eng);
        eng.set_time(11.0);
        game.think(&mut eng, 20);
        eng.ent_mut(20).expect("the box").origin[2] = 350.0;
        game.touch(&mut eng, 20, 1);
        let v = eng.ent(20).expect("the box");
        assert_eq!(v.effects & EF_NODRAW, EF_NODRAW);
        assert_eq!((v.nextthink, v.velocity), (0.0, [0.0; 3]));
        assert_eq!(eng.ent(sprite).expect("the sprite").effects, EF_NODRAW);

        assert_eq!(object_caps(&game.state, &eng, 20), FCAP_MUST_RESET);
        eng.cvar_set_string(
            gs_hooks::surface::CvarRef::Name("mp_weapons_allow_map_placed"),
            "1",
        );
        let mut tables = crate::actors::Tables::with_players(&[]);
        let mut actors = tables.actors();
        clean_up_map(&mut game.state, &mut actors, &mut eng, 0);
        let v = eng.ent(20).expect("the box");
        assert_eq!((v.effects & EF_NODRAW, v.origin[2]), (0, 300.0));
        assert_eq!(v.nextthink, eng.time() + 0.1);
        assert_eq!(game.state.airboxes[&20].flyup, 30.0);
        let v = eng.ent(sprite).expect("the sprite");
        assert_eq!((v.effects, v.movetype), (0, MOVETYPE_NONE));
    }

    /// Tinyhlds does not crash on a box with no sprite, where CItemAirBox::Touch does.
    #[test]
    fn an_airbox_without_a_sprite_can_be_taken() {
        let (mut game, mut eng) = airbox(&[]);
        game.touch(&mut eng, 20, 1);
        let v = eng.ent(20).expect("the box");
        assert_eq!(v.effects & EF_NODRAW, EF_NODRAW);
    }

    /// Pins CItemAirBox::OnDestroy: both ways to remove the box take the sprite with it.
    #[test]
    fn the_sprite_goes_with_its_airbox() {
        for remove in [util_remove, crate::fire::remove_entity] {
            let (mut game, mut eng) = airbox(&SPRITE);
            let sprite = sprite_of(&eng);
            remove(&mut game.state, &mut eng, 20);
            let v = eng.ent(sprite).expect("the sprite");
            assert_ne!(v.flags & FL_KILLME, 0);
        }
    }
}
