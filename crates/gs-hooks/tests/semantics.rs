//! Table test for the chain rules in the gs-hooks crate docs ("Semantics").
//!
//! Sources:
//! - Metamod's documented META_RES rules: MRES_IGNORED, MRES_HANDLED,
//!   MRES_OVERRIDE (original runs, return replaced), MRES_SUPERCEDE (original
//!   skipped, return replaced, post hooks still run). The Metamod source is not
//!   in the reference cache, so these are checked against its documentation.
//! - the original engine `public/engapi/hookchains.h` (HookChainPriority: higher first) and
//!   `addHook`: equal priority keeps registration order.

use gs_hooks::engine::precache_model::{Args, Chain};
use gs_hooks::surface::{CvarHandle, CvarRef, EngineApi, EntVars, EventArgs, MsgDest, TraceResult};
use gs_hooks::{Status, PRIORITY_DEFAULT, PRIORITY_HIGH, PRIORITY_LOW, PRIORITY_MEDIUM};

type Log = Vec<String>;

/// The original call: logs itself and returns 7.
fn orig(log: &mut Log, name: &str) -> u32 {
    log.push(format!("orig {name}"));
    7
}

fn run(chain: &Chain<Log>) -> (u32, Log) {
    let mut log = Log::new();
    let ret = chain.dispatch(&mut log, "de_dust2", orig);
    (ret, log)
}

fn s(v: &str) -> String {
    v.to_string()
}

#[test]
fn pf_time_moves_while_game_time_stands_still() {
    let engine = NoEngine;
    let game_time = engine.time();
    let before = engine.float_time();
    std::thread::sleep(std::time::Duration::from_millis(10));
    let after = engine.float_time();
    assert_eq!(engine.time(), game_time);
    assert!(after > before, "{before} did not advance to {after}");
}

/// The engine the think tests pass through. No handler in them calls it.
struct NoEngine;

impl EngineApi for NoEngine {
    fn load_file(&self, _rel: &str) -> Option<Vec<u8>> {
        None
    }
    fn time(&self) -> f32 {
        0.0
    }
    fn v_forward(&self) -> [f32; 3] {
        gs_hooks::surface::v_forward()
    }
    fn change_level(&mut self, _s1: &str, _s2: Option<&str>) {}
    fn random_long(&mut self, lo: i32, _hi: i32) -> i32 {
        lo
    }
    fn random_float(&mut self, lo: f32, _hi: f32) -> f64 {
        lo.into()
    }
    fn global_trace(&self) -> TraceResult {
        TraceResult::default()
    }
    fn set_global_trace(&mut self, _trace: TraceResult) {}
    fn light_style(&mut self, _style: u8, _pattern: &str) {}
    fn decal_index(&mut self, _name: &str) -> i32 {
        -1
    }
    fn static_decal(
        &mut self,
        _origin: [f32; 3],
        _decal_index: i32,
        _entity: u16,
        _model_index: i32,
    ) {
    }
    fn model_frames(&mut self, _model_index: i32) -> i32 {
        1
    }
    fn max_clients(&self) -> u16 {
        0
    }
    fn ent(&self, _e: u16) -> Option<&EntVars> {
        None
    }
    fn ent_mut(&mut self, _e: u16) -> Option<&mut EntVars> {
        None
    }
    fn serial(&self, _e: u16) -> Option<u32> {
        None
    }
    fn create_entity(&mut self) -> Option<u16> {
        None
    }
    fn remove_entity(&mut self, _e: u16) {}
    fn find_entity_by_string(
        &mut self,
        _start: Option<u16>,
        _field: gs_hooks::surface::EntField,
        _value: &str,
    ) -> Option<u16> {
        None
    }
    fn find_entity_in_sphere(
        &mut self,
        _start: Option<u16>,
        _org: [f32; 3],
        _radius: f32,
    ) -> Option<u16> {
        None
    }
    fn precache_model(&mut self, _name: &str) -> u32 {
        0
    }
    fn precache_sound(&mut self, _name: &str) -> u32 {
        0
    }
    fn precache_generic(&mut self, _name: &str) -> u32 {
        0
    }
    fn precache_event(&mut self, _kind: i32, _name: &str) -> u16 {
        0
    }
    fn playback_event(
        &mut self,
        _flags: i32,
        _invoker: Option<u16>,
        _index: u16,
        _delay: f32,
        _args: EventArgs,
    ) {
    }
    fn set_model(&mut self, _e: u16, _name: &str) {}
    fn model_index(&mut self, _name: &str) -> i32 {
        0
    }
    fn set_size(&mut self, _e: u16, _min: [f32; 3], _max: [f32; 3]) {}
    fn set_object_box(&mut self, _e: u16, _min: [f32; 3], _max: [f32; 3]) {}
    fn set_origin(&mut self, _e: u16, _org: [f32; 3]) {}
    fn trace_line(
        &mut self,
        _start: [f32; 3],
        end: [f32; 3],
        _flags: i32,
        _ignore: Option<u16>,
    ) -> TraceResult {
        TraceResult {
            fraction: 1.0,
            end_pos: end,
            ..TraceResult::default()
        }
    }

    fn trace_hull(
        &mut self,
        _start: [f32; 3],
        end: [f32; 3],
        _flags: i32,
        _hull: i32,
        _ignore: Option<u16>,
    ) -> TraceResult {
        TraceResult {
            fraction: 1.0,
            end_pos: end,
            ..TraceResult::default()
        }
    }

    fn trace_model(
        &mut self,
        _start: [f32; 3],
        _end: [f32; 3],
        _hull: i32,
        _ent: u16,
    ) -> TraceResult {
        TraceResult::default()
    }

    fn trace_monster_hull(
        &mut self,
        _ent: u16,
        _start: [f32; 3],
        end: [f32; 3],
        _flags: i32,
        _ignore: Option<u16>,
    ) -> TraceResult {
        TraceResult {
            fraction: 1.0,
            end_pos: end,
            ..TraceResult::default()
        }
    }

    fn point_contents(&mut self, _p: [f32; 3]) -> i32 {
        -1
    }
    fn cvar_register(&mut self, _name: &str, _default: &str, _flags: u32) -> CvarHandle {
        CvarHandle(0)
    }
    fn cvar_get_float(&self, _var: CvarRef<'_>) -> f32 {
        0.0
    }
    fn cvar_get_string(&self, _var: CvarRef<'_>) -> &str {
        ""
    }
    fn cvar_set_float(&mut self, _var: CvarRef<'_>, _value: f32) {}
    fn cvar_set_string(&mut self, _var: CvarRef<'_>, _value: &str) {}
    fn reg_user_msg(&mut self, _name: &str, _size: i8) -> u8 {
        0
    }
    fn message(&mut self, _dest: MsgDest, _kind: u8, _body: &[u8]) {}
    #[allow(clippy::too_many_arguments)]
    fn emit_sound(
        &mut self,
        _e: u16,
        _channel: i32,
        _sample: &str,
        _volume: f32,
        _attenuation: f32,
        _flags: i32,
        _pitch: i32,
    ) {
    }
    #[allow(clippy::too_many_arguments)]
    fn emit_ambient_sound(
        &mut self,
        _e: u16,
        _pos: [f32; 3],
        _sample: &str,
        _volume: f32,
        _attenuation: f32,
        _flags: i32,
        _pitch: i32,
    ) {
    }
}

#[test]
fn empty_chain_runs_only_the_original() {
    let chain = Chain::<Log>::default();
    assert!(chain.is_empty());
    assert_eq!(run(&chain), (7, vec![s("orig de_dust2")]));
}

/// MRES_IGNORED and MRES_HANDLED change nothing: the original runs and returns
/// its own value.
#[test]
fn ignored_and_handled_keep_the_original_result() {
    let mut chain = Chain::<Log>::default();
    chain.on_pre(PRIORITY_DEFAULT, |l, _| {
        l.push(s("a"));
        Status::Ignored
    });
    chain.on_pre(PRIORITY_DEFAULT, |l, _| {
        l.push(s("b"));
        Status::Handled
    });
    assert_eq!(run(&chain), (7, vec![s("a"), s("b"), s("orig de_dust2")]));
}

/// MRES_OVERRIDE: the original still runs (its side effect is visible), its
/// value is dropped and the handler's value is returned.
#[test]
fn override_runs_the_original_and_returns_the_handler_value() {
    let mut chain = Chain::<Log>::default();
    chain.on_pre(PRIORITY_DEFAULT, |_, _| Status::Override(99));
    assert_eq!(run(&chain), (99, vec![s("orig de_dust2")]));
}

/// MRES_SUPERCEDE: the original does not run, and the handler's value is
/// returned.
#[test]
fn supercede_skips_the_original() {
    let mut chain = Chain::<Log>::default();
    chain.on_pre(PRIORITY_DEFAULT, |l, _| {
        l.push(s("pre"));
        Status::Supercede(3)
    });
    assert_eq!(run(&chain), (3, vec![s("pre")]));
}

/// Every pre handler runs even after a Supercede. The strongest status wins,
/// so a later Override does not undo the Supercede.
#[test]
fn supercede_beats_a_later_override() {
    let mut chain = Chain::<Log>::default();
    chain.on_pre(PRIORITY_HIGH, |l, _| {
        l.push(s("A"));
        Status::Supercede(3)
    });
    chain.on_pre(PRIORITY_LOW, |l, _| {
        l.push(s("B"));
        Status::Override(9)
    });
    assert_eq!(run(&chain), (3, vec![s("A"), s("B")]));
}

/// The same result when the Override runs first: strength, not order, decides.
#[test]
fn supercede_beats_an_earlier_override() {
    let mut chain = Chain::<Log>::default();
    chain.on_pre(PRIORITY_HIGH, |l, _| {
        l.push(s("A"));
        Status::Override(9)
    });
    chain.on_pre(PRIORITY_LOW, |l, _| {
        l.push(s("B"));
        Status::Supercede(3)
    });
    assert_eq!(run(&chain), (3, vec![s("A"), s("B")]));
}

/// Two Overrides at the same strength: the later handler's value wins, and the
/// original still runs once.
#[test]
fn later_override_wins_at_equal_strength() {
    let mut chain = Chain::<Log>::default();
    chain.on_pre(PRIORITY_HIGH, |_, _| Status::Override(1));
    chain.on_pre(PRIORITY_LOW, |_, _| Status::Override(2));
    assert_eq!(run(&chain), (2, vec![s("orig de_dust2")]));
}

/// The original engine: higher priority first; equal priority in registration order.
#[test]
fn priority_then_registration_order() {
    let mut chain = Chain::<Log>::default();
    let tag = |t: &'static str| {
        move |l: &mut Log, _: &mut Args<'_>| {
            l.push(s(t));
            Status::Ignored
        }
    };
    chain.on_pre(PRIORITY_DEFAULT, tag("A"));
    chain.on_pre(PRIORITY_LOW, tag("B"));
    chain.on_pre(PRIORITY_HIGH, tag("C"));
    chain.on_pre(PRIORITY_DEFAULT, tag("D"));
    chain.on_pre(PRIORITY_MEDIUM, tag("E"));
    let (_, log) = run(&chain);
    assert_eq!(&log[..5], ["C", "A", "D", "E", "B"].map(s));
}

/// Post handlers run after the call, in order, and each sees the value so far.
#[test]
fn post_sees_the_result_and_override_replaces_it() {
    let mut chain = Chain::<Log>::default();
    chain.on_post(PRIORITY_HIGH, |l, _, ret| {
        l.push(format!("p1 saw {ret}"));
        Status::Ignored
    });
    chain.on_post(PRIORITY_DEFAULT, |l, _, ret| {
        l.push(format!("p2 saw {ret}"));
        Status::Override(8)
    });
    chain.on_post(PRIORITY_LOW, |l, _, ret| {
        l.push(format!("p3 saw {ret}"));
        Status::Ignored
    });
    assert_eq!(
        run(&chain),
        (
            8,
            vec![
                s("orig de_dust2"),
                s("p1 saw 7"),
                s("p2 saw 7"),
                s("p3 saw 8"),
            ]
        )
    );
}

/// Post hooks run even when the original was superseded, and a post Supercede
/// replaces the value like an Override does.
#[test]
fn post_runs_after_supercede_and_can_replace() {
    let mut chain = Chain::<Log>::default();
    chain.on_pre(PRIORITY_DEFAULT, |_, _| Status::Supercede(3));
    chain.on_post(PRIORITY_DEFAULT, |l, _, ret| {
        l.push(format!("post saw {ret}"));
        Status::Supercede(5)
    });
    assert_eq!(run(&chain), (5, vec![s("post saw 3")]));
}

#[test]
fn remove_stops_a_handler() {
    let mut chain = Chain::<Log>::default();
    let id = chain.on_pre(PRIORITY_DEFAULT, |_, _| Status::Supercede(3));
    assert!(chain.remove(id));
    assert!(!chain.remove(id), "a second remove finds nothing");
    assert!(chain.is_empty());
    assert_eq!(run(&chain), (7, vec![s("orig de_dust2")]));
}

/// A void owner method: Supercede skips the original, and the chain still
/// returns unit.
#[test]
fn void_chain_supercede_skips_the_original() {
    use gs_hooks::game_dll::think::Chain as Think;
    let mut chain = Think::<Log>::default();
    chain.on_pre(PRIORITY_DEFAULT, |l, _, _| {
        l.push(s("pre"));
        Status::Supercede(())
    });
    let mut log = Log::new();
    chain.dispatch(&mut log, &mut NoEngine, 1, |l, _, ent| {
        l.push(format!("orig {ent}"))
    });
    assert_eq!(log, vec![s("pre")]);
}

/// A pre handler's edit to the args reaches the next pre handler, the original
/// and the post handlers. Post handlers see the args the original got.
#[test]
fn pre_edit_reaches_later_pre_the_original_and_post() {
    let mut chain = Chain::<Log>::default();
    chain.on_pre(PRIORITY_HIGH, |l, a| {
        l.push(format!("pre1 saw {}", a.name));
        a.name = "de_inferno";
        Status::Ignored
    });
    chain.on_pre(PRIORITY_LOW, |l, a| {
        l.push(format!("pre2 saw {}", a.name));
        Status::Ignored
    });
    chain.on_post(PRIORITY_DEFAULT, |l, a, _| {
        l.push(format!("post saw {}", a.name));
        Status::Ignored
    });
    assert_eq!(
        run(&chain),
        (
            7,
            vec![
                s("pre1 saw de_dust2"),
                s("pre2 saw de_inferno"),
                s("orig de_inferno"),
                s("post saw de_inferno"),
            ]
        )
    );
}

/// An edit by a superseding handler still reaches the post handlers, and the
/// original does not run.
#[test]
fn edit_before_supercede_reaches_post_without_the_original() {
    let mut chain = Chain::<Log>::default();
    chain.on_pre(PRIORITY_DEFAULT, |_, a| {
        a.name = "de_inferno";
        Status::Supercede(3)
    });
    chain.on_post(PRIORITY_DEFAULT, |l, a, ret| {
        l.push(format!("post saw {} {ret}", a.name));
        Status::Ignored
    });
    assert_eq!(run(&chain), (3, vec![s("post saw de_inferno 3")]));
}

/// The same for a void hook: the original gets the edited `ent`.
#[test]
fn void_pre_edit_changes_what_the_original_gets() {
    use gs_hooks::game_dll::think::Chain as Think;
    let mut chain = Think::<Log>::default();
    chain.on_pre(PRIORITY_DEFAULT, |_, _, a| {
        a.ent = 2;
        Status::Ignored
    });
    let mut log = Log::new();
    chain.dispatch(&mut log, &mut NoEngine, 1, |l, _, ent| {
        l.push(format!("orig {ent}"))
    });
    assert_eq!(log, vec![s("orig 2")]);
}
