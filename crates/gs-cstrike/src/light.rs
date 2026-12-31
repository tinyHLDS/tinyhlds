//! Lights: light and light_spot, and light_environment, which sets the sky and is otherwise a
//! light.

use gs_hooks::surface::{CvarRef, EngineApi};

use crate::entity::GameState;
use crate::entvars::{alloc_string, atof, atoi};
use crate::factory::{key, Keys};
use crate::kind::{should_toggle, Kind, UseType};
use crate::maprules::c_int;
use crate::trigger::last_value;

/// SF_LIGHT_START_OFF.
const SF_LIGHT_START_OFF: i32 = 1;
/// Only a style from 32 up is switched by its Use.
const FIRST_SWITCHABLE_STYLE: i32 = 32;

/// `style` and `pattern` are read in `light_spawn`.
///
/// `pitch` is deliberately not in EntvarsKeyvalue. A light sees it after an earlier `angles`
/// key, while any class that does not inherit CLight leaves it unhandled.
pub(crate) fn key_value(eng: &mut dyn EngineApi, ent: u16, key: &str, value: &str) -> bool {
    if key != "pitch" {
        return false;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.angles[0] = atof(value);
    }
    true
}

/// A light's style and pattern. Whether it is off now is the bit SF_LIGHT_START_OFF of
/// pev->spawnflags.
pub(crate) struct Light {
    style: i32,
    pattern: Option<String>,
    /// `m_iStartedOff`: the spawn flag SF_LIGHT_START_OFF, which Restart goes back to.
    started_off: bool,
}

/// LIGHT_STYLE for a style the engine has. A style above 255 has no byte in
/// the engine's list, so no call is made for it.
fn light_style(eng: &mut dyn EngineApi, style: i32, pattern: &str) {
    if let Ok(style) = u8::try_from(style) {
        eng.light_style(style, pattern);
    }
}

/// Switches the light: its pattern (or "m") when on and "a" when off.
fn switch(eng: &mut dyn EngineApi, ent: u16, light: &Light, off: bool) {
    let pattern = if off {
        "a"
    } else {
        light.pattern.as_deref().unwrap_or("m")
    };
    light_style(eng, light.style, pattern);
    if let Some(v) = eng.ent_mut(ent) {
        if off {
            v.spawnflags |= SF_LIGHT_START_OFF;
        } else {
            v.spawnflags &= !SF_LIGHT_START_OFF;
        }
    }
}

/// An unnamed light is inert and freed, so it returns false.
fn light_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
    kind: Kind,
) -> bool {
    if key(keys, "targetname").is_none() {
        return false;
    }
    let style = last_value(keys, "style").map_or(0, atoi);
    let light = Light {
        style,
        pattern: last_value(keys, "pattern").map(alloc_string),
        started_off: (eng.ent(ent)).is_some_and(|v| v.spawnflags & SF_LIGHT_START_OFF != 0),
    };
    if style >= FIRST_SWITCHABLE_STYLE {
        switch(eng, ent, &light, light.started_off);
    }
    game.set_kind(ent, kind);
    game.lights.insert(ent, light);
    true
}

/// The style goes back to "a" when the light started off, else to its pattern (or "m"). A
/// style below 32 is not switchable.
pub(crate) fn light_restart(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    if let Some(light) = game.lights.get(&ent) {
        if light.style >= FIRST_SWITCHABLE_STYLE {
            switch(eng, ent, light, light.started_off);
        }
    }
}

pub(crate) fn light_use(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    use_type: UseType,
) {
    let (Some(light), Some(v)) = (game.lights.get(&ent), eng.ent(ent)) else {
        return;
    };
    let off = v.spawnflags & SF_LIGHT_START_OFF != 0;
    if light.style >= FIRST_SWITCHABLE_STYLE && should_toggle(use_type, !off) {
        switch(eng, ent, light, !off);
    }
}

/// The spawn of a light and a light_spot, which are CLight.
pub(crate) fn light_spawn_point(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    light_spawn(game, eng, ent, keys, Kind::Light)
}

/// The sky is set even when the light is then freed as inert (CLight::Spawn).
pub(crate) fn light_environment_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    if let Some(value) = last_value(keys, "_light") {
        let [r, g, b] = sky_color(value);
        eng.cvar_set_string(CvarRef::Name("sv_skycolor_r"), &r.to_string());
        eng.cvar_set_string(CvarRef::Name("sv_skycolor_g"), &g.to_string());
        eng.cvar_set_string(CvarRef::Name("sv_skycolor_b"), &b.to_string());
    }
    let angles = eng.ent(ent).map_or([0.0; 3], |v| v.angles);
    let forward = sky_vector(angles);
    for (name, c) in [
        ("sv_skyvec_x", forward[0]),
        ("sv_skyvec_y", forward[1]),
        ("sv_skyvec_z", forward[2]),
    ] {
        eng.cvar_set_string(CvarRef::Name(name), &format!("{c:.6}"));
    }
    light_spawn(game, eng, ent, keys, Kind::LightEnvironment)
}

/// What `sscanf(text, "%d %d %d %d")` reads. A number ends at its first character that is no
/// digit, and the scan ends where no number follows.
fn scan_ints(mut text: &str) -> Vec<i32> {
    let mut n = Vec::new();
    while n.len() < 4 {
        text = text.trim_start_matches([' ', '\t', '\n', '\x0b', '\x0c', '\r']);
        let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
        let rest = digits.trim_start_matches(|c: char| c.is_ascii_digit());
        if rest.len() == digits.len() {
            break;
        }
        n.push(atoi(&text[..text.len() - rest.len()]));
        text = rest;
    }
    n
}

/// The sky color the `_light` value gives, as the cvars take it: the value is `r g b` or `r g b
/// brightness`, then the qrad gamma curve and the engine scale. The original leaves unparsed
/// components uninitialised for no, two or three values; here they are 0.
fn sky_color(value: &str) -> [i32; 3] {
    let n = scan_ints(value);
    let mut c = match n[..] {
        [r] => [r, r, r],
        [r, g, b, v] => {
            let scale = |c: i32| c_int(f64::from(c) * (f64::from(v) / 255.0));
            [scale(r), scale(g), scale(b)]
        }
        _ => {
            let at = |i: usize| n.get(i).copied().unwrap_or(0);
            [at(0), at(1), at(2)]
        }
    };
    for x in &mut c {
        *x = c_int((f64::from(*x) / 114.0).powf(0.6) * 264.0);
    }
    c
}

/// The sky light direction: the forward vector of the angles with the pitch negated, as
/// UTIL_MakeAimVectors takes it.
fn sky_vector(angles: [f32; 3]) -> [f32; 3] {
    crate::make_vectors([-angles[0], angles[1], angles[2]])[0]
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

    /// The sky cvars the engine registers at startup.
    fn register_sky(eng: &mut Double) {
        for name in [
            "sv_skycolor_r",
            "sv_skycolor_g",
            "sv_skycolor_b",
            "sv_skyvec_x",
            "sv_skyvec_y",
            "sv_skyvec_z",
        ] {
            eng.cvar_register(name, "0", 0);
        }
    }

    /// A light, a light_spot and a light with spawnflag 1 start off at the pattern "a". Use
    /// toggles: the next Use turns it on with its pattern, then off again.
    #[test]
    fn a_named_light_starts_off_and_use_toggles_its_style() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        assert!(spawn(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "light"),
                ("origin", "-448 3456 64"),
                ("_light", "255 255 255 2000"),
                ("targetname", "lt1"),
                ("style", "32"),
                ("spawnflags", "1"),
            ],
        ));
        assert_eq!(game.state.kind(1), Some(Kind::Light));
        assert_eq!(eng.light_styles, [(32, "a".to_string())]);

        light_use(&mut game.state, &mut eng, 1, UseType::Toggle);
        assert_eq!(eng.light_styles.last(), Some(&(32, "m".to_string())));
        let flags = |eng: &Double| eng.ent(1).expect("the light").spawnflags;
        assert_eq!(flags(&eng), 0, "on clears SF_LIGHT_START_OFF");
        light_use(&mut game.state, &mut eng, 1, UseType::On);
        assert_eq!(eng.light_styles.len(), 2, "On while on is ignored");
        light_use(&mut game.state, &mut eng, 1, UseType::Toggle);
        assert_eq!(eng.light_styles.last(), Some(&(32, "a".to_string())));
        assert_eq!(flags(&eng), SF_LIGHT_START_OFF, "off sets it");
    }

    #[test]
    fn pitch_is_a_light_key_and_stays_in_map_order_with_angles() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        let light = eng.create_entity().expect("light");
        assert!(spawn(
            &mut game,
            &mut eng,
            light,
            &[
                ("classname", "light"),
                ("targetname", "switch"),
                ("angles", "1 20 3"),
                ("pitch", "-60"),
            ],
        ));
        assert_eq!(eng.ent(light).expect("light").angles, [-60.0, 20.0, 3.0]);

        let point = eng.create_entity().expect("point");
        assert!(spawn(
            &mut game,
            &mut eng,
            point,
            &[
                ("classname", "info_target"),
                ("angles", "1 20 3"),
                ("pitch", "-60"),
            ],
        ));
        assert_eq!(eng.ent(point).expect("point").angles, [1.0, 20.0, 3.0]);
    }

    /// The light with a `pattern` key plays it when on.
    #[test]
    fn a_light_with_a_pattern_plays_it_when_it_starts_on() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        assert!(spawn(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "light_spot"),
                ("targetname", "lt2"),
                ("style", "33"),
                ("pattern", "mmnmm"),
            ],
        ));
        assert_eq!(eng.light_styles, [(33, "mmnmm".to_string())]);
    }

    /// An unnamed light is inert and freed, and no style is set.
    #[test]
    fn an_unnamed_light_is_freed_and_sets_no_style() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        assert!(!spawn(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "light"),
                ("origin", "-448 3456 64"),
                ("style", "32"),
            ],
        ));
        assert!(eng.light_styles.is_empty());
        assert_eq!(game.state.kind(1), None);
    }

    /// de_dust2's light_environment: `_light` "255 255 128 70", angle 43 and pitch -60. The engine
    /// rewrites `angle` into `angles` as "0 43 0" (the edict's angles are 0 0 0 at that point, the
    /// original engine), then `pitch` sets angles.x to -60.
    ///
    /// Each component scales by 70/255 with truncation: 70, 70, 35. The qrad curve then gives 197,
    /// 197, 129. The sky vector is AngleVectors of (60, 43, 0), since the pitch is negated:
    /// (0.365677, 0.340999, -0.866025).
    #[test]
    fn light_environment_sets_the_sky_color_and_vector() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        register_sky(&mut eng);
        assert!(!spawn(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "light_environment"),
                ("origin", "-1648 -432 320"),
                ("angles", "0 43 0"),
                ("pitch", "-60"),
                ("_light", "255 255 128 70"),
            ],
        ));
        let sky = |name: &str| eng.cvar_get_string(CvarRef::Name(name)).to_string();
        assert_eq!(sky("sv_skycolor_r"), "197");
        assert_eq!(sky("sv_skycolor_g"), "197");
        assert_eq!(sky("sv_skycolor_b"), "129");
        assert_eq!(sky("sv_skyvec_x"), "0.365677");
        assert_eq!(sky("sv_skyvec_y"), "0.340999");
        assert_eq!(sky("sv_skyvec_z"), "-0.866025");
        // No targetname: the light is freed after the sky is set.
        assert_eq!(game.state.kind(1), None);
    }

    /// A named light_environment is kept and its style is read as a light's is.
    #[test]
    fn a_named_light_environment_is_kept_as_a_light() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        register_sky(&mut eng);
        assert!(spawn(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "light_environment"),
                ("targetname", "sun"),
                ("style", "34"),
                ("_light", "255 255 255"),
            ],
        ));
        assert_eq!(game.state.kind(1), Some(Kind::LightEnvironment));
        assert_eq!(eng.light_styles, [(34, "m".to_string())]);
    }

    /// A light that started off and was toggled on goes back to "a" at its restart, and a light
    /// that started on with a pattern goes back to that pattern.
    #[test]
    fn a_light_restart_puts_its_style_back() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        assert!(spawn(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "light"),
                ("targetname", "lt1"),
                ("_light", "255 255 255 2000"),
                ("style", "32"),
                ("spawnflags", "1"),
            ],
        ));
        assert!(spawn(
            &mut game,
            &mut eng,
            2,
            &[
                ("classname", "light"),
                ("targetname", "lt2"),
                ("_light", "255 255 255 2000"),
                ("style", "33"),
                ("pattern", "mmnmm"),
            ],
        ));
        light_use(&mut game.state, &mut eng, 1, UseType::Toggle);
        light_use(&mut game.state, &mut eng, 2, UseType::Toggle);
        assert_eq!(eng.light_styles.last(), Some(&(33, "a".to_string())));
        light_restart(&mut game.state, &mut eng, 1);
        light_restart(&mut game.state, &mut eng, 2);
        assert_eq!(
            eng.light_styles[eng.light_styles.len() - 2..],
            [(32, "a".to_string()), (33, "mmnmm".to_string())],
        );
        light_use(&mut game.state, &mut eng, 1, UseType::Toggle);
        assert_eq!(
            eng.light_styles.last(),
            Some(&(32, "m".to_string())),
            "toggled on again"
        );
    }

    /// Pins the sscanf of CEnvLight::KeyValue: `%d` stops at the first character that is no digit,
    /// so "255.9..." gives one number, which is every component, and "200 100 50x 70" gives three.
    /// The gamma of 255 is 427, of 200, 100 and 50 is 369, 244 and 161.
    #[test]
    fn the_light_key_is_read_as_sscanf_reads_it() {
        assert_eq!(sky_color("255.9 128 0 70"), [427, 427, 427]);
        assert_eq!(sky_color("200 100 50x 70"), [369, 244, 161]);
        assert_eq!(sky_color("+200 100 50"), [369, 244, 161]);
    }

    /// Pins that KeyValue runs for each key in map order: the last `style`, `pattern` and `_light`
    /// are the ones the light has.
    #[test]
    fn the_last_of_two_light_keys_counts() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        register_sky(&mut eng);
        assert!(spawn(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "light_environment"),
                ("targetname", "sun"),
                ("style", "32"),
                ("style", "34"),
                ("pattern", "az"),
                ("pattern", "za"),
                ("_light", "10"),
                ("_light", "255"),
            ],
        ));
        assert_eq!(eng.light_styles, [(34, "za".to_string())]);
        assert_eq!(eng.cvar_get_string(CvarRef::Name("sv_skycolor_r")), "427");
    }
}
