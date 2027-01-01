//! Cost of one think hook that makes the three host calls hl.time, hl.classname and
//! hl.origin, through the gs-mod wrapper against MockEngine. The budget is 433 ns per call.
//! The other cases split that cost: the same hook with an empty body, the three engine reads
//! with no Lua at all, and the clock and the lock on their own.
//!
//! Every Lua case checks, after timing, that the plugin was not paused. A paused plugin's hook
//! is skipped, which would make a fast number that measured nothing.

use std::hint::black_box;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use criterion::{criterion_group, criterion_main, Criterion};
use gs_engine::spawn::GameHooks;
use gs_hooks::surface::{EngineApi, EntVars};
use gs_mod::testutil::MockEngine;
use gs_mod::{HostConfig, PluginHost};
use gs_script::ScriptPlugin;

fn engine() -> MockEngine {
    let ent = EntVars {
        classname: "info_player_start".to_string(),
        origin: [1.0, 2.0, 3.0],
        ..Default::default()
    };
    MockEngine {
        serials: vec![Some(1); 2],
        ents: vec![None, Some(ent)],
        ..Default::default()
    }
}

static LOG_LINES: AtomicUsize = AtomicUsize::new(0);

/// A host with one script whose think body is `body`, and what it registered.
struct Loaded {
    host: PluginHost<()>,
    hooks: GameHooks<()>,
    eng: MockEngine,
    id: gs_mod::PluginId,
}

fn loaded(body: &str) -> Loaded {
    let sink: gs_engine::log::Sink = Arc::new(|_, _: &str| {
        LOG_LINES.fetch_add(1, Ordering::Relaxed);
    });
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    let mut hooks = GameHooks::<()>::default();
    let mut eng = engine();
    let src = format!("hl.on_think(function(ent) {body} end)");
    let script = ScriptPlugin::from_source("bench", &src);
    let id = host
        .load(Box::new(script), &mut hooks, &mut eng, None)
        .expect("load");
    // The cheap clock is used once some frames have shown that it is even.
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(1));
        host.end_frame();
    }
    Loaded {
        host,
        hooks,
        eng,
        id,
    }
}

fn think(hooks: &GameHooks<()>, eng: &mut MockEngine) {
    hooks.think.dispatch(&mut (), eng, 1, |_g, _eng, _ent| ());
}

fn bench(c: &mut Criterion) {
    let mut group = c.benchmark_group("think");

    // Sanity: the handler must run. A think that never reaches Lua times nothing.
    let mut sanity = loaded("hl.log('ran'); hl.time(); hl.classname(ent); hl.origin(ent)");
    think(&sanity.hooks, &mut sanity.eng);
    assert_eq!(
        LOG_LINES.load(Ordering::Relaxed),
        1,
        "the think handler did not run"
    );

    // Game data: by name, by a number looked up once, and a write.
    let data = [
        ("lua_get_by_name", "hl.get(ent, 'health')"),
        ("lua_get_by_number", "hl.get(ent, H)"),
        (
            "lua_three_gets",
            "hl.get(ent, H); hl.get(ent, 'classname'); hl.get(ent, 'origin')",
        ),
        ("lua_set_by_number", "hl.set(ent, H, 5)"),
    ];
    for (label, body) in data {
        let mut lua = loaded(&format!("H = H or hl.field('health'); {body}"));
        group.bench_function(label, |b| {
            b.iter(|| think(&lua.hooks, black_box(&mut lua.eng)))
        });
        let logged = LOG_LINES.load(Ordering::Relaxed);
        assert_eq!(lua.host.is_paused(lua.id), Some(false), "{label}: paused");
        assert_eq!(logged, 1, "{label}: a script error");
    }

    let mut lua = loaded("hl.time(); hl.classname(ent); hl.origin(ent)");
    group.bench_function("lua_three_host_calls_via_registrar", |b| {
        b.iter(|| think(&lua.hooks, &mut lua.eng))
    });
    assert_eq!(
        lua.host.is_paused(lua.id),
        Some(false),
        "plugin was paused while timed"
    );

    let mut empty = loaded("");
    group.bench_function("lua_empty_body_via_registrar", |b| {
        b.iter(|| think(&empty.hooks, &mut empty.eng))
    });
    assert_eq!(
        empty.host.is_paused(empty.id),
        Some(false),
        "plugin was paused while timed"
    );

    let eng = engine();
    group.bench_function("raw_three_engine_reads_no_lua", |b| {
        b.iter(|| {
            let t = eng.time();
            let c = eng.ent(1).map(|e| e.classname.len());
            let o = eng.ent(1).map(|e| e.origin);
            black_box((t, c, o))
        })
    });

    group.bench_function("clock_instant_now_elapsed", |b| {
        b.iter(|| black_box(std::time::Instant::now().elapsed()))
    });

    let lock = Mutex::new(0u64);
    group.bench_function("lock_uncontended_mutex", |b| {
        b.iter(|| {
            let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
            *g += 1;
            black_box(*g)
        })
    });

    group.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
