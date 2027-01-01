//! Cost of what goes from one plugin to another, and of the lists of players. Each case is
//! 1000 calls in one handler, so read microseconds as nanoseconds for one call.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use criterion::{criterion_group, criterion_main, Criterion};
use gs_engine::log::Level;
use gs_engine::spawn::GameHooks;
use gs_hooks::gamedata::{Snapshot, PLAYER};
use gs_hooks::surface::EntVars;
use gs_mod::testutil::MockEngine;
use gs_mod::{Ctx, HostConfig, Manager, PluginHost};
use gs_script::Addons;

const OTHER: &str = "
hl.plugin { name = 'Other', version = '1', author = 'x' }
hl.provide('other', { add = function(a, b) return a + b end })
hl.on_event('ping', function(a) end)
";

fn calls(c: &mut Criterion) {
    let mut group = c.benchmark_group("calls");
    group.sample_size(20);
    for (label, body) in [
        ("call", "sum = sum + other.add(i, 2)"),
        ("event", "ping:fire(i)"),
        ("event_nobody", "pong:fire(i)"),
        ("players", "sum = sum + #hl.players()"),
        (
            "players_alive",
            "sum = sum + #hl.players { alive = i % 2 == 0 }",
        ),
    ] {
        let dir = std::env::temp_dir().join(format!("tinyhlds-calls-{}", std::process::id()));
        let scripts = dir.join("addons/th/scripting");
        let source = format!(
            "hl.plugin {{ name = 'Asker', version = '1', author = 'x' }}
            local other, sum = hl.use('other'), 0
            local ping, pong = hl.event('ping'), hl.event('pong')
            hl.on_think(function() for i = 1, 1000 do {body} end end)"
        );
        for (name, text) in [("other", OTHER), ("asker", &source)] {
            std::fs::create_dir_all(scripts.join(name)).expect("folder");
            std::fs::write(scripts.join(name).join("init.lua"), text).expect("write");
        }

        let errors = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&errors);
        let sink: gs_engine::log::Sink = Arc::new(move |level, line: &str| {
            if matches!(level, Level::Error) {
                eprintln!("{line}");
                seen.fetch_add(1, Ordering::Relaxed);
            }
        });
        let config = HostConfig {
            budget: Duration::from_secs(60),
            ..HostConfig::default()
        };
        let mut host = PluginHost::<()>::new(config, Arc::clone(&sink));
        let mut hooks = GameHooks::<()>::default();
        let mut eng = MockEngine {
            ents: vec![Some(EntVars::default())],
            ..Default::default()
        };
        for id in 1..=10u16 {
            eng.ents.push(Some(EntVars {
                classname: "player".into(),
                health: 100.0,
                ..EntVars::default()
            }));
            Snapshot::subject(&mut eng.data.players, id, id.into(), PLAYER.len());
        }
        eng.max_clients = 32;
        eng.userids = (1..=10).collect();

        let mut addons = Addons::open(&dir, true, sink).expect("addons");
        let ctx = Ctx {
            hooks: &mut hooks,
            combat: None,
            eng: &mut eng,
        };
        Manager::<()>::before_map(&mut addons, &mut host, "de_dust2", ctx);
        // The cheap clock is used once some frames have shown that it is even.
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(1));
            host.end_frame();
        }
        let list = host.list().to_lowercase();
        let both = list.contains("asker") && list.contains("other");
        assert!(both, "{label}: {list}");
        group.bench_function(label, |b| {
            b.iter(|| {
                hooks.think.dispatch(&mut (), &mut eng, 1, |_, _, _| ());
                host.end_frame();
            })
        });
        assert_eq!(errors.load(Ordering::Relaxed), 0, "{label}: an error");
        drop(addons);
        std::fs::remove_dir_all(&dir).expect("clean up");
    }
    group.finish();
}

criterion_group!(benches, calls);
criterion_main!(benches);
