//! The C twin of this example must send the same chat lines as this example, for the same commands
//! and map starts.

#![cfg(any(target_os = "linux", target_os = "android"))]

use std::path::{Path, PathBuf};
use std::process::Command;

use example_hello::Hello;
use gs_engine::signon::FrameHost;
use gs_engine::spawn::GameHooks;
use gs_hooks::actions::{Action, Begin, Reply};
use gs_hooks::surface::{EngineApi, MsgDest};
use gs_mod::testutil::MockEngine;
use gs_mod::{DynPlugin, HostConfig, Plugin, PluginHost};

/// Builds plugins/example-c/hello.c with the system `cc` into target/, and returns the .so.
fn build_hello(test: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = root.join("target/dynlib-tests").join(test);
    std::fs::create_dir_all(&out).expect("create test dir");
    let so = out.join("hello.so");
    let src = root.join("plugins/example-c/hello.c");
    let include = root.join("include");
    let status = Command::new("cc")
        .args(["-shared", "-fPIC", "-O2", "-I"])
        .arg(&include)
        .arg("-o")
        .arg(&so)
        .arg(&src)
        .status()
        .expect("run cc");
    assert!(status.success(), "cc failed for hello.c");
    so
}

type Said = Vec<(MsgDest, u8, Vec<u8>)>;

/// Loads `plugin` and runs one fixed sequence of chat commands and map starts. Returns
/// what each command returned and every chat line the plugin sent.
fn run(plugin: Box<dyn Plugin<()>>) -> (Vec<bool>, Said) {
    let mut host = PluginHost::<()>::new(HostConfig::default(), gs_engine::log::stderr_sink());
    let mut hooks = GameHooks::<()>::default();
    // Players 3, 4 and 5 are in the game.
    let mut eng = MockEngine {
        serials: vec![None, None, None, Some(1), Some(1), Some(1)],
        ..MockEngine::default()
    };
    host.load(plugin, &mut hooks, &mut eng, None).expect("load");
    let mut handled = Vec::new();
    let command = |eng: &mut MockEngine, ent: u16, cmd: &str| {
        hooks
            .client_command
            .dispatch(&mut (), eng, ent, cmd, |_g, _eng, _ent, _cmd| false)
    };
    host.map_start(&mut eng);
    handled.push(command(&mut eng, 3, "say /hello"));
    handled.push(command(&mut eng, 3, "say /hello"));
    handled.push(command(&mut eng, 4, "hello"));
    handled.push(command(&mut eng, 4, "say hello there"));
    handled.push(command(&mut eng, 5, "say /hello"));
    host.map_start(&mut eng);
    handled.push(command(&mut eng, 3, "say /hello"));
    (handled, eng.messages)
}

#[test]
fn the_c_plugin_sends_the_same_chat_lines_as_the_rust_example() {
    let so = build_hello("c_twin");
    let rust = run(Box::new(Hello::new()));
    let c = run(Box::new(DynPlugin::open(&so).expect("open hello.so")));

    assert_eq!(c.0, rust.0, "the command results differ");
    assert_eq!(c.1, rust.1, "the chat lines differ");
    // The same lines, and the counts restart at the second map.
    let texts: Vec<String> = rust
        .1
        .iter()
        .map(|(_, _, body)| String::from_utf8_lossy(&body[3..body.len() - 2]).into_owned())
        .collect();
    assert_eq!(
        texts,
        vec![
            "hello, that is your 1 use of /hello this map",
            "hello, that is your 2 use of /hello this map",
            "hello, that is your 1 use of /hello this map",
            "hello, that is your 1 use of /hello this map",
            "hello, that is your 1 use of /hello this map",
        ]
    );
    assert!(rust.1.iter().all(|(_, kind, _)| *kind == 64));
}

/// Stands in for the game: an action is shown as a message with its text.
fn begin(eng: &mut dyn EngineApi, action: Action) -> Result<Begin, String> {
    if let Action::ChatAll { text } = action {
        eng.message(MsgDest::All, 1, text.as_bytes());
    }
    Ok(Begin::Done(Reply::None))
}

#[test]
fn the_c_plugin_runs_an_action_from_a_timer_until_it_cancels_it() {
    let so = build_hello("c_actions");
    let mut host = PluginHost::<()>::new(HostConfig::default(), gs_engine::log::stderr_sink());
    host.set_actions(begin);
    let mut hooks = GameHooks::<()>::default();
    let mut eng = MockEngine {
        serials: vec![None, Some(1)],
        ..MockEngine::default()
    };
    let plugin = DynPlugin::open(&so).expect("open hello.so");
    host.load(Box::new(plugin), &mut hooks, &mut eng, None)
        .expect("load");
    host.map_start(&mut eng);
    let command = |eng: &mut MockEngine, cmd: &str| {
        hooks
            .client_command
            .dispatch(&mut (), eng, 1, cmd, |_g, _eng, _ent, _cmd| false)
    };
    let at = |host: &mut PluginHost<()>, eng: &mut MockEngine, time: f32| {
        eng.time = time;
        FrameHost::<()>::run_timers(host, eng);
        std::mem::take(&mut eng.messages)
    };
    at(&mut host, &mut eng, 1.0);
    assert!(command(&mut eng, "hellolater"));
    assert!(at(&mut host, &mut eng, 5.0).is_empty());
    let said = [(MsgDest::All, 1, b"hello again".to_vec())];
    assert_eq!(at(&mut host, &mut eng, 6.5), said);
    assert_eq!(at(&mut host, &mut eng, 12.0), said);
    assert!(command(&mut eng, "hellostop"));
    assert!(at(&mut host, &mut eng, 30.0).is_empty());
}
