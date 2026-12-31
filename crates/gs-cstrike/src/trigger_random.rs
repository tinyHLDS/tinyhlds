//! trigger_random, trigger_random_time and trigger_random_unique: a point entity that fires one of
//! up to sixteen targets, drawn at random.

use gs_hooks::strtools::strtoul;
use gs_hooks::surface::{AlertType, EngineApi};
use gs_proto::text::Text as _;

use crate::actors::Actors;
use crate::effects::each_key;
use crate::entity::GameState;
use crate::entvars::{atof, atoi};
use crate::factory::Keys;
use crate::fire::{fire_targets, pop_name};
use crate::kind::{Kind, UseType};
use crate::small_ents::SmallEnt;

/// MAX_TR_TARGETS.
const MAX_TARGETS: usize = 16;
// The spawnflags.
const SF_RANDOM_STARTON: i32 = 1 << 0;
const SF_RANDOM_ONCE: i32 = 1 << 1;
const SF_RANDOM_REUSABLE: i32 = 1 << 2;
const SF_RANDOM_TIMED: i32 = 1 << 3;
const SF_RANDOM_UNIQUE: i32 = 1 << 4;

/// CTriggerRandom's fields.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct TriggerRandom {
    /// m_bActive: a timed trigger fires when it thinks.
    active: bool,
    /// m_iszTargets. None is the null string_t of a key that the map does not have.
    targets: [Option<String>; MAX_TARGETS],
    /// m_uiTargetsUse, the key `target_count`.
    count: usize,
    min_delay: f32,
    max_delay: f32,
    /// m_bActiveTargets: the targets that a unique trigger fired, and m_uiTargetsFired.
    fired: [bool; MAX_TARGETS],
    fired_count: usize,
}

/// The keys of CBaseDelay, `delay` and `killtarget`, do nothing here: the trigger never calls
/// SUB_UseTargets. A `target-N`, which the original writes before its array, names no target.
fn read_key(row: &mut TriggerRandom, key: &str, value: &str) {
    match key {
        "target_count" => row.count = (atoi(value) as u32 as usize).min(MAX_TARGETS),
        "min_delay" => {
            row.min_delay = atof(value);
            if row.max_delay > 0.0 && row.min_delay > row.max_delay {
                std::mem::swap(&mut row.min_delay, &mut row.max_delay);
            }
        }
        "max_delay" => {
            row.max_delay = atof(value);
            if row.min_delay > 0.0 && row.max_delay < row.min_delay {
                std::mem::swap(&mut row.min_delay, &mut row.max_delay);
            }
        }
        _ => {
            let number = key.strip_prefix("target").and_then(strtoul);
            let index = number.and_then(|n| usize::try_from(n).ok());
            if let Some(target) = index.and_then(|n| row.targets.get_mut(n)) {
                *target = Some(value.to_string());
            }
        }
    }
}

/// The two obsolete classes are a trigger_random with a flag set. On a trigger_random_unique
/// the flag 1 means reusable.
/// At the spawn its fields are 0 already.
pub(crate) fn trigger_random_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let mut row = Box::<TriggerRandom>::default();
    each_key(eng, ent, keys, |_, key, value| {
        read_key(&mut row, key, value)
    });
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    row.active = v.spawnflags & SF_RANDOM_STARTON != 0;
    if v.classname == "trigger_random_time" {
        v.spawnflags |= SF_RANDOM_TIMED;
    } else if v.classname == "trigger_random_unique" {
        v.spawnflags |= SF_RANDOM_UNIQUE;
        if row.active {
            v.spawnflags &= !SF_RANDOM_STARTON;
            v.spawnflags |= SF_RANDOM_REUSABLE;
        }
    }
    if v.spawnflags & SF_RANDOM_TIMED != 0 {
        think_later(eng, ent, &row);
    }
    state.set_kind(ent, Kind::TriggerRandom);
    state.small_ents.insert(ent, SmallEnt::TriggerRandom(row));
    true
}

/// The row of a trigger.
fn row_of(state: &mut GameState, ent: u16) -> Option<&mut TriggerRandom> {
    match state.small_ents.get_mut(&ent) {
        Some(SmallEnt::TriggerRandom(row)) => Some(row),
        _ => None,
    }
}

/// The next think is the drawn delay from now.
fn think_later(eng: &mut dyn EngineApi, ent: u16, row: &TriggerRandom) {
    let next = crate::plus(eng.time(), eng.random_float(row.min_delay, row.max_delay));
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = next;
    }
}

/// Any use turns a timed trigger on or off, and fires any other one.
pub(crate) fn trigger_random_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) {
    if eng
        .ent(ent)
        .is_some_and(|v| v.spawnflags & SF_RANDOM_TIMED != 0)
    {
        if let Some(row) = row_of(state, ent) {
            row.active = !row.active;
            think_later(eng, ent, row);
        }
        return;
    }
    fire(state, actors, eng, ent, activator);
}

/// Without both delays the trigger turns off and thinks no more, until a use.
pub(crate) fn trigger_random_think(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    if row_of(state, ent).is_some_and(|row| row.active) {
        fire(state, actors, eng, ent, Some(ent));
        let once = eng
            .ent(ent)
            .is_some_and(|v| v.spawnflags & SF_RANDOM_ONCE != 0);
        if let Some(row) = row_of(state, ent).filter(|_| once) {
            row.active = false;
        }
    }
    let Some(row) = row_of(state, ent) else {
        return;
    };
    if row.min_delay <= 0.0 || row.max_delay <= 0.0 {
        row.active = false;
        return;
    }
    think_later(eng, ent, row);
}

/// A unique trigger draws until it hits a target that it has not fired, at most 256 times, then
/// takes the first one left. Any other trigger draws at most ten times for a target that the map
/// names.
fn fire(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) {
    let mut name = pop_name(&mut state.names);
    if let Some(row) = row_of(state, ent) {
        if let Some(target) = select(row, eng, ent) {
            name.push_str(target);
        }
    }
    fire_targets(
        state,
        actors,
        eng,
        &name,
        activator,
        Some(ent),
        UseType::Toggle,
    );
    state.give_name(name);
}

/// The part of Fire that picks the target.
fn select<'a>(row: &'a mut TriggerRandom, eng: &mut dyn EngineApi, ent: u16) -> Option<&'a String> {
    let flags = eng.ent(ent).map_or(0, |v| v.spawnflags);
    // An empty range, of a trigger without a target_count, gives 0.
    let last = row.count as i32 - 1;
    let mut n = 0;
    if flags & SF_RANDOM_UNIQUE == 0 {
        for _ in 0..10 {
            n = eng.random_long(0, last) as usize;
            if row.targets[n].is_some() {
                break;
            }
        }
        return row.targets[n].as_ref();
    }
    if row.fired_count >= row.count {
        if flags & SF_RANDOM_REUSABLE == 0 {
            return None;
        }
        (row.fired, row.fired_count) = Default::default();
        alert(
            eng,
            ent,
            "all targets fired; reusable mode on; resetting state",
        );
    }
    for _ in 0..256 {
        n = eng.random_long(0, last) as usize;
        if !row.fired[n] {
            break;
        }
    }
    if row.fired[n] {
        alert(
            eng,
            ent,
            "random selection failed, selecting first free target",
        );
        n = row.fired.iter().position(|fired| !fired)?;
    }
    row.fired[n] = true;
    row.fired_count += 1;
    row.targets[n].as_ref()
}

/// A line of Fire for a developer: the trigger's classname and name, then `text`.
fn alert(eng: &mut dyn EngineApi, ent: u16, text: &str) {
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let line = format!("{}({}): {text}\n", v.classname, v.targetname);
    eng.alert_message(AlertType::AiConsole, &line.raw());
}

#[cfg(test)]
mod tests {
    use crate::actors::Tables;
    use crate::consts::SOLID_BSP;
    use crate::double::Double;
    use crate::fire::use_entity;
    use crate::kind::UseType;
    use crate::Game;
    use gs_engine::random::EngineRandom;
    use gs_hooks::surface::{AlertType, EngineApi, GameDll};

    /// The edict of the trigger. The marker that `targetN` names is at edict N + 10.
    const TRIGGER: u16 = 1;

    struct Map {
        game: Game,
        eng: Double,
        /// The engine's random stream as the original reads it.
        want: EngineRandom,
    }

    impl Map {
        /// A map with one trigger of `class` and `keys`, and one func_wall_toggle for each of
        /// `targets`, which the key `targetN` names.
        fn new(class: &str, targets: &[u16], keys: &[(&str, &str)]) -> Self {
            let mut map = Map {
                game: Game::default(),
                eng: Double::new(40),
                want: EngineRandom::from_idum(-1),
            };
            for &n in targets {
                let name = format!("t{n}");
                map.spawn(
                    n + 10,
                    &[
                        ("classname", "func_wall_toggle"),
                        ("model", "*9"),
                        ("targetname", &name),
                    ],
                );
                let (key, game) = (format!("target{n}"), &mut map.game);
                game.key_value(&mut map.eng, TRIGGER, &key, &name);
            }
            let mut all = vec![("classname", class), ("targetname", "rnd")];
            all.extend_from_slice(keys);
            map.spawn(TRIGGER, &all);
            map
        }

        fn spawn(&mut self, ent: u16, keys: &[(&str, &str)]) {
            for (k, v) in keys {
                self.game.key_value(&mut self.eng, ent, k, v);
            }
            assert!(self.game.spawn(&mut self.eng, ent));
        }

        /// The targets that `act` reaches: their walls change from solid to not or back.
        fn reached(&mut self, act: impl FnOnce(&mut Self)) -> Vec<u16> {
            let solid = |map: &Self, n: u16| {
                let wall = map.eng.ent(n + 10);
                wall.map(|v| v.solid == SOLID_BSP)
            };
            let before: Vec<_> = (0..16).map(|n| solid(self, n)).collect();
            act(self);
            (0..16)
                .filter(|&n| solid(self, n) != before[usize::from(n)])
                .collect()
        }

        fn fire(&mut self) -> Vec<u16> {
            self.reached(|map| {
                use_entity(
                    &mut map.game.state,
                    &mut Tables::with_players(&[]).actors(),
                    &mut map.eng,
                    TRIGGER,
                    None,
                    None,
                    UseType::Off,
                );
            })
        }

        /// The think at its nextthink, as the engine runs it.
        fn think(&mut self) -> Vec<u16> {
            self.reached(|map| {
                let now = map.next();
                assert!(now > 0.0, "a think is due");
                map.eng.set_time(now);
                map.eng.ent_mut(TRIGGER).expect("the trigger").nextthink = 0.0;
                map.game.think(&mut map.eng, TRIGGER);
            })
        }

        fn next(&self) -> f32 {
            self.eng.ent(TRIGGER).expect("the trigger").nextthink
        }

        fn flags(&self) -> i32 {
            self.eng.ent(TRIGGER).expect("the trigger").spawnflags
        }
    }

    /// Pins the plain Fire: a target of the first `target_count` is drawn, again up to ten times
    /// while its key is not on the map.
    #[test]
    fn a_trigger_random_fires_one_drawn_target() {
        let mut map = Map::new("trigger_random", &[0, 2, 3], &[("target_count", "3")]);
        let mut draws = 0;
        for _ in 0..40 {
            let want = loop {
                draws += 1;
                let n = map.want.random_long(0, 2) as u16;
                if n != 1 {
                    break n;
                }
            };
            assert_eq!(map.fire(), [want]);
        }
        assert_eq!(map.eng.draws, draws);

        let mut map = Map::new("trigger_random", &[5], &[("target_count", "3")]);
        assert!(map.fire().is_empty());
        assert_eq!(map.eng.draws, 10, "it gives up after ten");
        assert!(map.eng.alerts.is_empty());
    }

    /// Pins KeyValue: the count stops at 16, also for a negative one, and the number of a `targetN`
    /// key is what strtoul reads. A key of another form, and a number past 15, names no target.
    #[test]
    fn the_keys_name_up_to_sixteen_targets() {
        for count in ["16", "400", "-1"] {
            let all: Vec<u16> = (0..16).collect();
            let mut map = Map::new("trigger_random", &all, &[("target_count", count)]);
            for _ in 0..20 {
                let want = map.want.random_long(0, 15) as u16;
                assert_eq!(map.fire(), [want], "{count}");
            }
        }
        for (key, named) in [
            ("target 00", true),
            ("target+0", true),
            ("target-4294967296", false),
            ("target-0", true),
            ("target0x", false),
            ("target16", false),
            ("target-1", false),
            ("target99999999999", false),
            ("targets", false),
            ("Target0", false),
        ] {
            let keys = [("target_count", "1"), (key, "t3")];
            let mut map = Map::new("trigger_random", &[3], &keys);
            assert_eq!(map.fire() == [3], named, "{key}");
        }
    }

    /// Pins the unique Fire: each target once, in the order of the draws that hit a free one, then
    /// nothing.
    #[test]
    fn a_unique_trigger_fires_each_target_once() {
        let keys = [("target_count", "4"), ("spawnflags", "16")];
        let mut map = Map::new("trigger_random", &[0, 1, 2, 3], &keys);
        let mut fired = Vec::new();
        for _ in 0..4 {
            let want = loop {
                let n = map.want.random_long(0, 3) as u16;
                if !fired.contains(&n) {
                    break n;
                }
            };
            fired.push(want);
            assert_eq!(map.fire(), [want]);
        }
        let draws = map.eng.draws;
        assert!(map.fire().is_empty());
        assert_eq!(map.eng.draws, draws);
        assert!(map.eng.alerts.is_empty());
    }

    /// Pins the two obsolete classes and the reusable mode: on a trigger_random_unique the flag 1
    /// means reusable, not started on.
    #[test]
    fn a_trigger_random_unique_with_flag_one_starts_over() {
        let keys = [("target_count", "2"), ("spawnflags", "1")];
        let mut map = Map::new("trigger_random_unique", &[0, 1], &keys);
        assert_eq!((map.flags(), map.next()), (4 | 16, 0.0));
        for round in 0..3 {
            let mut fired = [map.fire(), map.fire()].concat();
            fired.sort();
            assert_eq!(fired, [0, 1]);
            let line = "trigger_random_unique(rnd): all targets fired; reusable mode on; \
                        resetting state\n";
            let line = (AlertType::AiConsole, line.to_string());
            assert_eq!(map.eng.alerts, vec![line; round]);
        }
        let keys = [("target_count", "2")];
        let map = Map::new("trigger_random_unique", &[0, 1], &keys);
        assert_eq!(map.flags(), 16);
        let map = Map::new("trigger_random_time", &[0, 1], &keys);
        assert_eq!(map.flags(), 8);
    }

    /// Pins the search after 256 draws that hit no free target. The random stream of the last fire
    /// is one whose first 256 numbers below 16 have no 14.
    #[test]
    fn a_unique_trigger_takes_the_first_free_target_when_the_draws_fail() {
        let keys = [("target_count", "16"), ("spawnflags", "16")];
        let all: Vec<u16> = (0..16).collect();
        let mut map = Map::new("trigger_random", &all, &keys);
        let mut fired: Vec<u16> = (0..15).flat_map(|_| map.fire()).collect();
        fired.sort();
        assert_eq!(fired, [&all[..14], &[15]].concat(), "14 is left");
        map.eng.random = EngineRandom::from_idum(-5_870_427);
        map.eng.draws = 0;
        assert_eq!(map.fire(), [14]);
        assert_eq!(map.eng.draws, 256);
        let line = "trigger_random(rnd): random selection failed, selecting first free target\n";
        let line = (AlertType::AiConsole, line.to_string());
        assert_eq!(map.eng.alerts, [line]);
    }

    /// Pins the timed mode: the first think is a drawn delay after the spawn, and each think that
    /// is on fires, then draws the next delay. A use turns it on or off and draws a new delay. Off,
    /// it thinks on without a fire.
    #[test]
    fn a_timed_trigger_fires_while_it_is_on() {
        let keys = [
            ("target_count", "2"),
            ("min_delay", "2"),
            ("max_delay", "5"),
            ("spawnflags", "1"),
        ];
        let mut map = Map::new("trigger_random_time", &[0, 1], &keys);
        let delay = |map: &mut Map| {
            let now = map.eng.now;
            crate::plus(now, map.want.random_float(2.0, 5.0))
        };
        for _ in 0..3 {
            let want = delay(&mut map);
            assert_eq!(map.next(), want);
            let want = map.want.random_long(0, 1) as u16;
            assert_eq!(map.think(), [want]);
        }
        delay(&mut map);
        assert!(map.fire().is_empty(), "a use only turns it off");
        for _ in 0..2 {
            let want = delay(&mut map);
            assert_eq!(map.next(), want);
            assert!(map.think().is_empty());
        }
        delay(&mut map);
        assert!(map.fire().is_empty(), "a use only turns it on");
        delay(&mut map);
        assert_eq!(map.think().len(), 1);
    }

    /// Pins SF_RANDOM_ONCE and the end without both delays: such a trigger fires once and thinks no
    /// more.
    #[test]
    fn a_timed_trigger_stops_after_one_fire() {
        let delays = [("min_delay", "1"), ("max_delay", "2")];
        let once = [("target_count", "1"), ("spawnflags", "11")];
        let mut map = Map::new("trigger_random", &[0], &[delays, once].concat());
        assert_eq!(map.think(), [0]);
        assert!(map.think().is_empty(), "it thinks on, but is off");
        map.fire();
        assert_eq!(map.think(), [0], "a use turns it on for one more");

        for delay in ["min_delay", "max_delay"] {
            let keys = [("target_count", "1"), ("spawnflags", "9"), (delay, "3")];
            let mut map = Map::new("trigger_random", &[0], &keys);
            map.eng.set_time(1.0);
            map.fire();
            map.fire();
            assert_eq!(map.think(), [0]);
            assert_eq!(map.next(), 0.0, "{delay} alone gives no next think");
        }
    }

    /// Pins the swap of the delays, which goes by the order of the keys: the later key finds the
    /// other one set and puts the smaller one first.
    #[test]
    fn the_delays_are_put_in_order() {
        for keys in [
            [("min_delay", "8"), ("max_delay", "3")],
            [("max_delay", "3"), ("min_delay", "8")],
            [("min_delay", "3"), ("max_delay", "8")],
        ] {
            let mut map = Map::new("trigger_random_time", &[0], &keys);
            assert_eq!(map.next(), map.want.random_float(3.0, 8.0) as f32);
        }
        // max_delay 2 makes it 2 and 8, then min_delay 4 stays below 8.
        let keys = [("min_delay", "8"), ("max_delay", "2"), ("min_delay", "4")];
        let mut map = Map::new("trigger_random_time", &[0], &keys);
        assert_eq!(map.next(), map.want.random_float(4.0, 8.0) as f32);
    }
}
