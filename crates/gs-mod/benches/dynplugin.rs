//! Cost of one `think` dispatch through the registrar's wrapper: a native Rust pre
//! handler against the same handler written in C and loaded with `DynPlugin`. Both
//! return `Ignored` and do nothing else, so the gap between the two variants is the
//! C path alone: the trampoline, the status mapping, and the guard. The goal is
//! within about 10 ns per call.
//!
//! Each sample runs `CALLS` dispatches in a loop, as the engine's think call site
//! does, so divide the reported time by 1024 for the per-call cost. The variants
//! run twice, interleaved, to show drift.
//!
//! `cargo bench -p gs-mod --features testing --bench dynplugin`

use std::path::{Path, PathBuf};
use std::process::Command;

use criterion::{criterion_group, criterion_main, Criterion};
use gs_engine::log::stderr_sink;
use gs_engine::spawn::GameHooks;
use gs_hooks::PRIORITY_DEFAULT;
use gs_mod::testutil::MockEngine;
use gs_mod::{DynPlugin, HostConfig, Plugin, PluginHost, PluginInfo, Registrar, Status};

const CALLS: u32 = 1024;

/// The C handler: the same no-op `Ignored` as the native one.
const THINK_SRC: &str = "#include \"tinyhlds_plugin.h\"\n\
    static const ThHost *H;\n\
    static ThStatus on_think(void *user, ThEng *eng, uint16_t ent, ThValue prev) {\n\
        (void)user; (void)eng; (void)ent; (void)prev;\n\
        return (ThStatus){TH_IGNORED, {false, 0}};\n\
    }\n\
    static int32_t load(void *user, ThRegistrar *reg) {\n\
        (void)user;\n\
        return H->hook(reg, TH_HOOK_THINK, false, (void *)on_think, NULL);\n\
    }\n\
    int32_t th_plugin_entry(uint32_t abi, const ThHost *host, ThPlugin *out) {\n\
        (void)abi;\n\
        H = host;\n\
        out->size = sizeof(ThPlugin);\n\
        out->abi = TH_ABI_VERSION;\n\
        out->name = (ThStr){(const uint8_t *)\"think-bench\", 11};\n\
        out->load = load;\n\
        return TH_OK;\n\
    }\n";

/// The native handler: a pre handler that returns `Ignored`.
struct Native;

impl Plugin<()> for Native {
    fn info(&self) -> PluginInfo {
        PluginInfo {
            name: "think-native",
            version: "0",
            author: "bench",
        }
    }

    fn load(&mut self, reg: &mut Registrar<'_, ()>) -> Result<(), String> {
        reg.pre_think(PRIORITY_DEFAULT, |_g, _eng, _a| Status::Ignored);
        Ok(())
    }
}

/// Compiles `THINK_SRC` into `target/dynplugin-bench` and returns the `.so` path.
fn build_think_so() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/dynplugin-bench");
    std::fs::create_dir_all(&root).expect("create the bench directory");
    let src = root.join("think.c");
    std::fs::write(&src, THINK_SRC).expect("write the C source");
    let so = root.join("think.so");
    let include = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../include");
    let status = Command::new("cc")
        .args(["-shared", "-fPIC", "-O2"])
        .arg("-I")
        .arg(&include)
        .arg("-o")
        .arg(&so)
        .arg(&src)
        .status()
        .expect("run cc");
    assert!(status.success(), "cc failed on the bench plugin");
    so
}

/// A host with `plugin` loaded into a fresh hook table.
fn loaded(plugin: Box<dyn Plugin<()>>) -> (PluginHost<()>, GameHooks<()>, MockEngine) {
    let mut host = PluginHost::<()>::new(HostConfig::default(), stderr_sink());
    let mut hooks = GameHooks::<()>::default();
    let mut eng = MockEngine::default();
    host.load(plugin, &mut hooks, &mut eng, None).expect("load");
    (host, hooks, eng)
}

#[inline(never)]
fn run(hooks: &GameHooks<()>, eng: &mut MockEngine) {
    for _ in 0..CALLS {
        hooks.think.dispatch(&mut (), eng, 1, |_g, _eng, _ent| {});
    }
}

fn bench(c: &mut Criterion) {
    let so = build_think_so();
    let c_plugin = DynPlugin::open(&so).expect("open the C plugin");
    // Each host stays alive for the whole run: dropping it would unload its handlers.
    let (_native_host, native_hooks, mut native_eng) = loaded(Box::new(Native));
    let (_c_host, c_hooks, mut c_eng) = loaded(Box::new(c_plugin));

    let mut group = c.benchmark_group("think_dispatch_x1024");
    for round in 0..2 {
        group.bench_function(format!("native/{round}"), |b| {
            b.iter(|| run(&native_hooks, &mut native_eng))
        });
        group.bench_function(format!("c/{round}"), |b| {
            b.iter(|| run(&c_hooks, &mut c_eng))
        });
    }
    group.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
