//! env_spark: a spark at random times, or on and off with Use when it is a toggle. DoSpark makes
//! each spark: a TE_SPARKS at the entity, and a spark sound at a random volume.

use gs_hooks::surface::{EngineApi, MsgDest};

use crate::consts::{ATTN_NORM, CHAN_VOICE, PITCH_NORM, SVC_TEMPENTITY};
use crate::decal::coord;
use crate::entity::GameState;
use crate::entvars::atof;
use crate::factory::Keys;
use crate::kind::Kind;
use crate::trigger::last_value;

/// SF_SPARK_TOOGLE and SF_SPARK_IF_OFF.
const SF_SPARK_TOGGLE: i32 = 1 << 5;
const SF_SPARK_IF_OFF: i32 = 1 << 6;
/// TE_SPARKS.
pub(crate) const TE_SPARKS: u8 = 9;
/// The spark samples, in the order of DoSpark's switch.
const SPARK_SOUNDS: [&str; 6] = [
    "buttons/spark1.wav",
    "buttons/spark2.wav",
    "buttons/spark3.wav",
    "buttons/spark4.wav",
    "buttons/spark5.wav",
    "buttons/spark6.wav",
];

/// What Use does to an env_spark: nothing (no SetUse), or the function that
/// starts the sparks or stops them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SparkUse {
    Nothing,
    Start,
    Stop,
}

/// The fields of an env_spark: m_flDelay, the think (SparkThink is set, so it
/// sparks), and the Use.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct EnvSpark {
    /// m_flDelay: the longest wait of a spark beyond its 0.1 s.
    max_delay: f32,
    /// Whether SparkThink is the think.
    sparking: bool,
    use_fn: SparkUse,
}

/// The time of the next spark: the sum is rounded once, when it is stored.
fn due(now: f32, random: f64) -> f32 {
    (f64::from(now) + f64::from(0.1_f32) + random) as f32
}

/// The MaxDelay key is m_flDelay, and a delay of 0 or less becomes 1.5 s. The first spark is due
/// 0.1 s to 1.6 s on, even when the spark does not start yet, as the original sets nextthink
/// regardless.
pub(crate) fn env_spark_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let (sparking, use_fn) = env_spark_start(eng, ent);
    let delay = last_value(keys, "MaxDelay").map_or(0.0, atof);
    let max_delay = if delay <= 0.0 { 1.5 } else { delay };
    for name in SPARK_SOUNDS {
        eng.precache_sound(name);
    }
    state.set_kind(ent, Kind::EnvSpark);
    state.sparks.insert(
        ent,
        EnvSpark {
            max_delay,
            sparking,
            use_fn,
        },
    );
    true
}

/// It sparks or waits for its Use as at the start of the map, and m_flDelay is never 0 here.
pub(crate) fn env_spark_restart(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(row) = state.sparks.get_mut(&ent) else {
        return;
    };
    (row.sparking, row.use_fn) = env_spark_start(eng, ent);
}

/// The think and the Use that the spawnflags give an env_spark, with its first spark due.
fn env_spark_start(eng: &mut dyn EngineApi, ent: u16) -> (bool, SparkUse) {
    let spawnflags = eng.ent(ent).map_or(0, |v| v.spawnflags);
    let started = if spawnflags & SF_SPARK_TOGGLE == 0 {
        (true, SparkUse::Nothing)
    } else if spawnflags & SF_SPARK_IF_OFF != 0 {
        (true, SparkUse::Stop)
    } else {
        (false, SparkUse::Start)
    };
    let now = eng.time();
    let first = due(now, eng.random_float(0.0, 1.5));
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = first;
    }
    started
}

pub(crate) fn env_debris_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let kept = env_spark_spawn(state, eng, ent, keys);
    state.set_kind(ent, Kind::EnvDebris);
    kept
}

/// The next spark is due 0.1 s plus a random time up to m_flDelay, and this spark
/// is made. With no SparkThink as the think, nothing happens.
pub(crate) fn env_spark_think(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(&spark) = state.sparks.get(&ent) else {
        return;
    };
    if !spark.sparking {
        return;
    }
    // Unlike the two others, this sum is rounded twice: time + 0.1 is kept over the call.
    let wait = eng.time() + 0.1;
    let next = crate::plus(wait, eng.random_float(0.0, spark.max_delay));
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = next;
    }
    let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
    do_spark(eng, ent, origin);
}

/// The Use of an env_spark: whatever its SetUse holds. The original functions take no notice of the
/// use type, so none is read here.
pub(crate) fn env_spark_use(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(&spark) = state.sparks.get(&ent) else {
        return;
    };
    match spark.use_fn {
        SparkUse::Nothing => {}
        SparkUse::Start => spark_start(state, eng, ent),
        SparkUse::Stop => spark_stop(state, ent),
    }
}

/// SetUse(SparkStop), SetThink(SparkThink), and the next spark in 0.1 s to
/// 0.1 s plus m_flDelay.
fn spark_start(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(&spark) = state.sparks.get(&ent) else {
        return;
    };
    let now = eng.time();
    let next = due(now, eng.random_float(0.0, spark.max_delay));
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = next;
    }
    if let Some(row) = state.sparks.get_mut(&ent) {
        row.sparking = true;
        row.use_fn = SparkUse::Stop;
    }
}

/// SetUse(SparkStart) and no think: the sparks stop.
fn spark_stop(state: &mut GameState, ent: u16) {
    if let Some(row) = state.sparks.get_mut(&ent) {
        row.sparking = false;
        row.use_fn = SparkUse::Start;
    }
}

/// UTIL_Sparks at `location` plus half the size, then a spark sound on the voice channel: a random
/// volume of 0.1 to 0.3, and one of six samples.
pub(crate) fn do_spark(eng: &mut dyn EngineApi, ent: u16, location: [f32; 3]) {
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let size = v.size;
    let at = [
        location[0] + size[0] * 0.5,
        location[1] + size[1] * 0.5,
        location[2] + size[2] * 0.5,
    ];
    let mut body = vec![TE_SPARKS];
    for c in at {
        body.extend(coord(c));
    }
    eng.message(MsgDest::Pvs(at), SVC_TEMPENTITY, &body);

    // The draw and its product stay in an x87 register: one rounding at the store (de_nuke CT
    // frame 4907, 3e22c6b8).
    let volume = (eng.random_float(0.25, 0.75) * f64::from(0.4_f32)) as f32;
    let pick = ((eng.random_float(0.0, 1.0) * 6.0) as usize).min(SPARK_SOUNDS.len() - 1);
    eng.emit_sound(
        ent,
        CHAN_VOICE,
        SPARK_SOUNDS[pick],
        volume,
        ATTN_NORM,
        0,
        PITCH_NORM,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::Game;
    use gs_engine::random::EngineRandom;
    use gs_hooks::surface::GameDll;

    const SPARK: &[(&str, &str)] = &[("classname", "env_spark"), ("origin", "10 20 30")];

    fn spawn(game: &mut Game, eng: &mut Double, ent: u16, keys: &[(&str, &str)]) -> bool {
        for (k, v) in keys {
            game.key_value(eng, ent, k, v);
        }
        game.spawn(eng, ent)
    }

    fn sparks_sent(eng: &Double) -> usize {
        eng.sent
            .iter()
            .filter(|(_, kind, body)| *kind == SVC_TEMPENTITY && body[0] == TE_SPARKS)
            .count()
    }

    /// A plain env_spark sparks on its own: each think sends a TE_SPARKS to the
    /// PVS of its origin and a spark sound at a volume of 0.1 to 0.3.
    #[test]
    fn a_plain_env_spark_sparks_on_each_think() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        assert!(spawn(&mut game, &mut eng, 1, SPARK));
        eng.set_time(1.0);
        game.think(&mut eng, 1);
        assert_eq!(sparks_sent(&eng), 1);
        let (dest, _, body) = eng.sent.last().expect("a message");
        assert_eq!(*dest, MsgDest::Pvs([10.0, 20.0, 30.0]));
        assert_eq!(body[0], TE_SPARKS);
        let (e, _, sample, volume, attenuation, _, pitch) = eng.sounds.last().expect("a sound");
        assert_eq!(*e, 1);
        assert!(SPARK_SOUNDS.contains(&sample.as_str()));
        assert!((0.1..=0.3).contains(volume), "volume {volume}");
        assert_eq!(*attenuation, ATTN_NORM);
        assert_eq!(*pitch, PITCH_NORM);
    }

    /// The next spark is due 0.1 s to 1.6 s after a think, at the default MaxDelay.
    #[test]
    fn the_next_spark_is_due_within_the_max_delay() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        spawn(&mut game, &mut eng, 1, SPARK);
        eng.set_time(5.0);
        game.think(&mut eng, 1);
        let next = eng.ent(1).expect("an edict").nextthink;
        assert!((5.1..=6.6).contains(&next), "nextthink {next}");
    }

    /// A toggle that starts off sparks only after its Use, and each Use flips it.
    #[test]
    fn a_toggle_that_starts_off_sparks_only_while_it_is_on() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        let keys = [
            ("classname", "env_spark"),
            ("origin", "1 2 3"),
            ("spawnflags", "32"),
        ];
        spawn(&mut game, &mut eng, 1, &keys);
        eng.set_time(1.0);
        game.think(&mut eng, 1);
        assert_eq!(sparks_sent(&eng), 0, "off: no think sparks");
        env_spark_use(&mut game.state, &mut eng, 1);
        game.think(&mut eng, 1);
        assert_eq!(sparks_sent(&eng), 1, "on after the first use");
        env_spark_use(&mut game.state, &mut eng, 1);
        game.think(&mut eng, 1);
        assert_eq!(sparks_sent(&eng), 1, "off again after the second use");
    }

    /// SF_SPARK_IF_OFF starts a toggle sparking, and its Use stops it.
    #[test]
    fn a_toggle_with_if_off_sparks_until_it_is_used() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        let keys = [
            ("classname", "env_spark"),
            ("origin", "1 2 3"),
            ("spawnflags", "96"),
        ];
        spawn(&mut game, &mut eng, 1, &keys);
        eng.set_time(1.0);
        game.think(&mut eng, 1);
        assert_eq!(sparks_sent(&eng), 1);
        env_spark_use(&mut game.state, &mut eng, 1);
        eng.set_time(2.0);
        game.think(&mut eng, 1);
        assert_eq!(sparks_sent(&eng), 1, "stopped by the use");
    }

    /// The first think of an env_spark is now + 0.1 + RANDOM_FLOAT(0, 1.5), drawn at Spawn.
    /// Double's engine stream is seeded with -1, so the first draw of the game is the first draw of
    /// a fresh EngineRandom::from_idum(-1).
    #[test]
    fn the_first_think_is_drawn_from_the_engine_stream_at_spawn() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        eng.set_time(3.0);
        spawn(&mut game, &mut eng, 1, SPARK);
        let mut original = EngineRandom::from_idum(-1);
        let first = due(3.0, original.random_float(0.0, 1.5));
        assert_eq!(eng.ent(1).expect("an edict").nextthink, first);
    }

    /// Each think draws on from the same stream: SparkThink's RANDOM_FLOAT(0, m_flDelay), then
    /// DoSpark's volume and its sample.
    #[test]
    fn each_think_draws_on_from_the_engine_stream() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        eng.set_time(3.0);
        spawn(&mut game, &mut eng, 1, SPARK);
        let mut original = EngineRandom::from_idum(-1);
        original.random_float(0.0, 1.5);
        eng.set_time(4.0);
        game.think(&mut eng, 1);
        let next = crate::plus(4.0 + 0.1, original.random_float(0.0, 1.5));
        assert_eq!(eng.ent(1).expect("an edict").nextthink, next);
        let volume = (original.random_float(0.25, 0.75) * f64::from(0.4_f32)) as f32;
        let pick = ((original.random_float(0.0, 1.0) * 6.0) as usize).min(SPARK_SOUNDS.len() - 1);
        let (_, _, sample, got, ..) = eng.sounds.last().expect("a sound");
        assert_eq!(*got, volume);
        assert_eq!(sample.as_str(), SPARK_SOUNDS[pick]);
    }

    /// DoSpark's volume is the draw times 0.4 rounded once: the draw stays unrounded in an x87
    /// register. The first seed where rounding the draw first differs.
    #[test]
    fn the_spark_volume_is_rounded_once() {
        let seed = (1..10_000)
            .map(|n| -n)
            .find(|&idum| {
                let draw = EngineRandom::from_idum(idum).random_float(0.25, 0.75);
                (draw * f64::from(0.4_f32)) as f32 != draw as f32 * 0.4
            })
            .expect("a seed that tells the roundings apart");
        let mut eng = Double::new(4);
        eng.random = EngineRandom::from_idum(seed);
        do_spark(&mut eng, 1, [0.0; 3]);
        let draw = EngineRandom::from_idum(seed).random_float(0.25, 0.75);
        let (_, _, _, got, ..) = eng.sounds.last().expect("a sound");
        assert_eq!(*got, (draw * f64::from(0.4_f32)) as f32);
    }
}
