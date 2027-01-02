//! What a script author sees: deadlines, the sandbox, load errors, Lua errors, and the
//! examples matching the same plugins in Rust on the MockEngine.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gs_engine::log::Sink;
use gs_engine::signon::FrameHost;
use gs_engine::spawn::{apply_edits, EngineHooks, GameHooks};
use gs_hooks::actions::{Begin, Reply};
use gs_hooks::surface::{EngineApi, EntVars, MsgDest};
use gs_hooks::CombatHooks;
use gs_mod::testutil::MockEngine;
use gs_mod::{HostConfig, PluginHost};

use crate::ScriptPlugin;
use hello::Hello;
use touchlog::TouchLog;

/// The fast calls against the C functions.
mod fast;
/// hello.lua written in Rust, to compare it with.
mod hello;
/// What `kit.lua` and `constants.rs` add.
mod kit;
mod peers;
/// touchlog.lua written in Rust, to compare it with.
mod touchlog;
/// `hl.ui` but for what needs the real game: marks and screens are in tinyhlds/tests/ui.rs.
mod ui;

type Lines = Arc<Mutex<Vec<String>>>;

fn capture() -> (Sink, Lines) {
    let lines: Lines = Arc::new(Mutex::new(Vec::new()));
    let out = Arc::clone(&lines);
    let sink: Sink = Arc::new(move |_level, msg: &str| {
        out.lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(msg.to_string());
    });
    (sink, lines)
}

fn logged(lines: &Lines) -> Vec<String> {
    lines.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn think(hooks: &GameHooks<()>, eng: &mut MockEngine, ent: u16) {
    hooks.think.dispatch(&mut (), eng, ent, |_g, _eng, _ent| ());
}

fn say(hooks: &GameHooks<()>, eng: &mut MockEngine, ent: u16, cmd: &str) -> bool {
    hooks
        .client_command
        .dispatch(&mut (), eng, ent, cmd, |_g, _eng, _ent, _cmd| false)
}

fn runaway_is_paused_within_50_ms(jit: bool) {
    let (sink, lines) = capture();
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    let mut hooks = GameHooks::<()>::default();
    let mut eng = MockEngine::default();
    let script = ScriptPlugin::from_source(
        "runaway",
        "hl.on_think(function(ent) while true do end end)",
    )
    .with_jit(jit);
    let id = host
        .load(Box::new(script), &mut hooks, &mut eng, None)
        .expect("load");

    let t = Instant::now();
    think(&hooks, &mut eng, 1);
    let took = t.elapsed();
    assert!(took < Duration::from_millis(50), "returned after {took:?}");
    assert_eq!(host.is_paused(id), Some(true));
    assert!(logged(&lines)
        .iter()
        .any(|m| m.contains("script runaway paused")));

    // A paused script's handler is skipped, and the next call returns at once.
    let t = Instant::now();
    think(&hooks, &mut eng, 1);
    assert!(t.elapsed() < Duration::from_millis(50));
    // `PluginHost::resume` clears the pause; the loop runs again and is paused again.
    // (There is no console command for it yet.)
    assert!(host.resume(id));
    think(&hooks, &mut eng, 1);
    assert_eq!(host.is_paused(id), Some(true));
}

#[test]
fn runaway_loop_is_paused_with_the_jit_on() {
    runaway_is_paused_within_50_ms(true);
}

#[test]
fn runaway_loop_is_paused_with_the_jit_off() {
    runaway_is_paused_within_50_ms(false);
}

#[test]
fn a_handler_cannot_catch_its_deadline() {
    for jit in [true, false] {
        let src = "hl.on_think(function()
            while true do pcall(function() while true do end end) end
        end)";
        let (sink, _lines) = capture();
        let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
        let mut hooks = GameHooks::<()>::default();
        let mut eng = MockEngine::default();
        let script = ScriptPlugin::from_source("stubborn", src).with_jit(jit);
        let id = host.load(Box::new(script), &mut hooks, &mut eng, None);
        let id = id.expect("load");
        think(&hooks, &mut eng, 1);
        assert_eq!(host.is_paused(id), Some(true));
    }
}

/// A hot numeric loop is compiled to a trace by the warm-up calls. The deadline must
/// still stop it, which needs `LUAJIT_ENABLE_CHECKHOOK` in the build. The deadline is
/// 20 ms here: the trace compile in the warm-up takes about 4 ms in a debug build, and
/// a deadline shorter than that would pause the script at that compile.
///
/// The limit is on the clock, so a busy machine can hold one try back. The script must be
/// stopped in every try, and one of five tries must return within 50 ms.
#[test]
fn hot_loop_compiled_to_a_trace_is_stopped_by_the_deadline() {
    let limit = Duration::from_millis(50);
    assert!(
        (0..5).any(|_| time_to_stop_a_hot_loop() < limit),
        "no try of five returned within {limit:?}"
    );
}

fn time_to_stop_a_hot_loop() -> Duration {
    let src = "local function spin(n) local s = 0 for i = 1, n do s = s + i end return s end\n\
               hl.on_think(function(ent) if ent == 0 then spin(20000) else spin(1e10) end end)";
    let (sink, _lines) = capture();
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    let mut hooks = GameHooks::<()>::default();
    let mut eng = MockEngine::default();
    let id = host
        .load(
            Box::new(
                ScriptPlugin::from_source("hot", src).with_deadline(Duration::from_millis(20)),
            ),
            &mut hooks,
            &mut eng,
            None,
        )
        .expect("load");
    for _ in 0..300 {
        think(&hooks, &mut eng, 0);
    }
    assert_eq!(host.is_paused(id), Some(false));
    let t = Instant::now();
    think(&hooks, &mut eng, 1);
    let took = t.elapsed();
    assert_eq!(host.is_paused(id), Some(true));
    took
}

#[test]
fn sandbox_hides_the_libraries_and_functions_a_script_must_not_reach() {
    let src = r#"
        local names = {"io", "os", "ffi", "debug", "jit", "package", "require",
                       "string.dump", "load", "loadstring", "dofile", "loadfile",
                       "module", "getfenv", "setfenv", "newproxy", "collectgarbage",
                       "xpcall"}
        local out = {}
        for _, n in ipairs(names) do
          local v = _G
          for part in string.gmatch(n, "[^.]+") do v = v and v[part] end
          out[#out + 1] = n .. "=" .. type(v)
        end
        hl.log(table.concat(out, " "))
        hl.log("libs " .. type(string) .. " " .. type(table) .. " " .. type(math) .. " " .. type(bit))
        local ok = pcall(function() return io.open("/etc/passwd") end)
        hl.log("io.open pcall " .. tostring(ok))
    "#;
    let (sink, lines) = capture();
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    let mut hooks = GameHooks::<()>::default();
    let mut eng = MockEngine::default();
    host.load(
        Box::new(ScriptPlugin::from_source("sandbox", src)),
        &mut hooks,
        &mut eng,
        None,
    )
    .expect("load");
    let all = logged(&lines).join("\n");
    for name in [
        "io",
        "os",
        "ffi",
        "debug",
        "jit",
        "package",
        "require",
        "string.dump",
        "load",
        "loadstring",
        "dofile",
        "loadfile",
        "module",
        "getfenv",
        "setfenv",
        "newproxy",
        "collectgarbage",
        "xpcall",
    ] {
        assert!(
            all.contains(&format!("{name}=nil")),
            "{name} is reachable: {all}"
        );
    }
    assert!(all.contains("io.open pcall false"), "{all}");
    // The libraries a script may use are there.
    assert!(all.contains("libs table table table table"), "{all}");
}

#[test]
fn bytecode_is_refused_at_load() {
    let (sink, _lines) = capture();
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    let mut hooks = GameHooks::<()>::default();
    let mut eng = MockEngine::default();
    let bytecode = b"\x1bLJ\x02\x00\x00\x00\x00";
    let err = host
        .load(
            Box::new(ScriptPlugin::from_source("bytecode", &bytecode[..])),
            &mut hooks,
            &mut eng,
            None,
        )
        .expect_err("bytecode is refused");
    assert!(err.contains("bytecode: "), "{err}");
    assert!(err.contains("wrong mode"), "{err}");
    assert!(hooks.think.is_empty());
}

#[test]
fn syntax_error_refuses_the_plugin_and_registers_nothing() {
    let (sink, _lines) = capture();
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    let mut hooks = GameHooks::<()>::default();
    let mut eng = MockEngine::default();
    let src = "hl.on_think(function(ent) hl.say(ent, 'hi')\nhl.on_command('x', function() end";
    let err = host
        .load(
            Box::new(ScriptPlugin::from_source("broken", src)),
            &mut hooks,
            &mut eng,
            None,
        )
        .expect_err("syntax error refuses");
    assert!(err.contains("broken"), "{err}");
    assert!(hooks.think.is_empty());
    assert!(hooks.client_command.is_empty());
    assert!(!host.list().contains("broken"));
}

/// The text is no format, and a long line is cut between characters to the 192 bytes of a
/// user message.
#[test]
fn a_said_line_is_a_parameter_of_the_format() {
    let src = "hl.on_think(function(ent)\n\
                 hl.say(ent, '#a 50%s')\n\
                 hl.say(ent, ('\u{e9}'):rep(200))\n\
                 hl.say(ent, 'a' .. ('\u{e9}'):rep(200))\n\
               end)";
    let (sink, _lines) = capture();
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    let mut hooks = GameHooks::<()>::default();
    let mut eng = MockEngine::default();
    let script = Box::new(ScriptPlugin::from_source("says", src));
    host.load(script, &mut hooks, &mut eng, None).expect("load");
    think(&hooks, &mut eng, 1);
    let bodies: Vec<_> = eng.messages.iter().map(|(_, _, body)| &body[..]).collect();
    assert_eq!(bodies[0], b"\0#Spec_PlayerItem\0#a 50%s\n\0");
    assert_eq!((bodies[1].len(), bodies[2].len()), (192, 191));
    for body in bodies {
        assert!(std::str::from_utf8(body).is_ok());
    }
}

#[test]
fn a_lua_error_in_a_handler_is_logged_and_the_next_call_works() {
    let src = "hl.on_think(function(ent)\n\
                 if ent == 1 then error('boom') end\n\
                 hl.say(ent, 'ok')\n\
               end)";
    let (sink, lines) = capture();
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    let mut hooks = GameHooks::<()>::default();
    let mut eng = MockEngine::default();
    let id = host
        .load(
            Box::new(ScriptPlugin::from_source("errs", src)),
            &mut hooks,
            &mut eng,
            None,
        )
        .expect("load");
    think(&hooks, &mut eng, 1);
    assert_eq!(
        host.is_paused(id),
        Some(false),
        "a Lua error does not pause"
    );
    assert!(logged(&lines)
        .iter()
        .any(|m| m.contains("script errs error") && m.contains("boom")));
    assert!(eng.messages.is_empty());
    think(&hooks, &mut eng, 2);
    assert_eq!(eng.messages.len(), 1);
    assert_eq!(eng.messages[0].0, MsgDest::One(2));
}

fn player_pre_think(hooks: &GameHooks<()>, eng: &mut MockEngine, ent: u16) {
    hooks
        .player_pre_think
        .dispatch(&mut (), eng, ent, |_g, _eng, _ent| ());
}

#[test]
fn player_pre_think_handler_sees_each_entity_and_its_own_count() {
    let src = "local counts = {}\n\
               hl.on_player_pre_think(function(ent)\n\
                 counts[ent] = (counts[ent] or 0) + 1\n\
                 hl.say(ent, 'n=' .. counts[ent])\n\
               end)";
    let (sink, _lines) = capture();
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    let mut hooks = GameHooks::<()>::default();
    let mut eng = MockEngine::default();
    host.load(
        Box::new(ScriptPlugin::from_source("prethink", src)),
        &mut hooks,
        &mut eng,
        None,
    )
    .expect("load");
    player_pre_think(&hooks, &mut eng, 3);
    player_pre_think(&hooks, &mut eng, 3);
    player_pre_think(&hooks, &mut eng, 4);

    let said: Vec<(MsgDest, String)> = eng
        .messages
        .iter()
        .map(|(dest, _, body)| {
            let text = String::from_utf8_lossy(&body[hello::SAY_HEAD..body.len() - 2]).into_owned();
            (*dest, text)
        })
        .collect();
    assert_eq!(
        said,
        vec![
            (MsgDest::One(3), "n=1".to_string()),
            (MsgDest::One(3), "n=2".to_string()),
            (MsgDest::One(4), "n=1".to_string()),
        ]
    );
}

#[test]
fn a_lua_error_in_a_player_pre_think_handler_is_logged_and_the_next_call_works() {
    let src = "hl.on_player_pre_think(function(ent)\n\
                 if ent == 1 then error('boom') end\n\
                 hl.say(ent, 'ok')\n\
               end)";
    let (sink, lines) = capture();
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    let mut hooks = GameHooks::<()>::default();
    let mut eng = MockEngine::default();
    let id = host
        .load(
            Box::new(ScriptPlugin::from_source("prethinkerr", src)),
            &mut hooks,
            &mut eng,
            None,
        )
        .expect("load");
    player_pre_think(&hooks, &mut eng, 1);
    assert_eq!(
        host.is_paused(id),
        Some(false),
        "a Lua error does not pause"
    );
    assert!(logged(&lines)
        .iter()
        .any(|m| m.contains("script prethinkerr error") && m.contains("boom")));
    assert!(eng.messages.is_empty());
    player_pre_think(&hooks, &mut eng, 2);
    assert_eq!(eng.messages.len(), 1);
    assert_eq!(eng.messages[0].0, MsgDest::One(2));
}

/// Stopping and starting a message listener is work of a handler, and reading the table
/// of some hundred messages again in it can put that frame over its budget.
#[test]
fn a_message_listener_stops_without_reading_the_message_table_again() {
    let (sink, lines) = capture();
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    let mut hooks = GameHooks::<()>::default();
    let mut eng = MockEngine::default();
    let id = eng.reg_user_msg("DeathMsg", -1);
    let source = r#"
        local by_name = hl.on_message("DeathMsg", function() end)
        local by_number = hl.on_message(%ID%, function() end)
        hl.on_think(function()
          assert(by_name:stop() and by_number:stop())
          assert(by_name:start() and by_number:start())
          hl.log("done")
        end)
    "#
    .replace("%ID%", &id.to_string());
    let script = ScriptPlugin::from_source("listens", &source);
    host.load(Box::new(script), &mut hooks, &mut eng, None)
        .expect("load");
    let read = eng.msg_list_reads.get();
    think(&hooks, &mut eng, 1);
    assert!(
        logged(&lines).iter().any(|l| l.contains("done")),
        "{:?}",
        logged(&lines)
    );
    assert_eq!(eng.msg_list_reads.get(), read);
}

/// The game registers about a hundred messages. A plugin that takes them all into a table
/// of its own pays for that at the start of a map, and its first frame is over its budget.
#[test]
fn a_plugin_takes_only_the_messages_it_names_from_the_game() {
    let (sink, lines) = capture();
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    let mut hooks = GameHooks::<()>::default();
    let mut eng = MockEngine::default();
    let death = eng.reg_user_msg("DeathMsg", -1);
    let money = eng.reg_user_msg("Money", 5);
    let source = r#"
        hl.on_message("DeathMsg", function() end)
        hl.on_think(function()
          assert(hl.message_id("Money") == %MONEY%)
          assert(hl.message_name(%DEATH%) == "DeathMsg")
          assert(hl.message_name(23) == "svc_temp_entity")
          assert(hl.message_id("NoSuchMessage") == nil and hl.message_name(200) == nil)
          hl.log("done")
        end)
    "#
    .replace("%MONEY%", &money.to_string())
    .replace("%DEATH%", &death.to_string());
    let script = ScriptPlugin::from_source("names", &source);
    host.load(Box::new(script), &mut hooks, &mut eng, None)
        .expect("load");
    think(&hooks, &mut eng, 1);
    assert!(
        logged(&lines).iter().any(|l| l.contains("done")),
        "{:?}",
        logged(&lines)
    );
    assert_eq!(eng.msg_list_reads.get(), 0);
}

/// A kill line names two players. Finding them must not read all that is known of every
/// player on the server.
#[test]
fn a_player_of_a_log_line_is_found_by_userid_alone() {
    let (sink, lines) = capture();
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    let mut hooks = GameHooks::<()>::default();
    let mut eng = MockEngine {
        max_clients: 32,
        userids: vec![11, 12, 13],
        ..MockEngine::default()
    };
    let source = r#"
        hl.on_think(function()
          assert(hl.parse_log_player("a<12><BOT><CT>").player == 2)
          assert(hl.parse_log_player("b<99><BOT><CT>").player == nil)
          hl.log("done")
        end)
    "#;
    let script = ScriptPlugin::from_source("lines", source);
    host.load(Box::new(script), &mut hooks, &mut eng, None)
        .expect("load");
    think(&hooks, &mut eng, 1);
    assert!(
        logged(&lines).iter().any(|l| l.contains("done")),
        "{:?}",
        logged(&lines)
    );
    assert_eq!(eng.client_stats_reads.get(), 0);
}

/// StartFrame makes gpGlobals->teamplay 1 in every frame, whatever mp_teamplay says.
#[test]
fn the_teamplay_global_is_one() {
    let (sink, lines) = capture();
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    let mut hooks = GameHooks::<()>::default();
    let mut eng = MockEngine::default();
    let source = r#"
        hl.on_think(function() hl.log("teamplay=" .. hl.global("teamplay")) end)
    "#;
    let script = ScriptPlugin::from_source("global", source);
    host.load(Box::new(script), &mut hooks, &mut eng, None)
        .expect("load");
    think(&hooks, &mut eng, 1);
    let lines = logged(&lines);
    assert!(lines.iter().any(|l| l.contains("teamplay=1")), "{lines:?}");
}

fn map_started(host: &mut PluginHost<()>, eng: &mut MockEngine) {
    host.map_start(eng);
}

/// hello.lua answers `/hellolua` as the Rust one answers `/hello`, with the same bytes.
/// The two names differ so that both can be loaded; the test maps it back.
#[test]
fn hello_script_matches_the_rust_one_byte_for_byte() {
    let sequence = [
        (3u16, "say /hello"),
        (3, "say /hello"),
        (4, "hello"),
        (4, "say hello there"),
    ];
    let run_native = || {
        let mut host = PluginHost::<()>::new(HostConfig::default(), gs_engine::log::stderr_sink());
        let mut hooks = GameHooks::<()>::default();
        let mut eng = MockEngine {
            serials: vec![None, None, None, Some(1), Some(1)],
            ..MockEngine::default()
        };
        host.load(Box::new(Hello::new()), &mut hooks, &mut eng, None)
            .expect("load");
        map_started(&mut host, &mut eng);
        let mut handled = Vec::new();
        for (ent, cmd) in sequence {
            handled.push(say(&hooks, &mut eng, ent, cmd));
        }
        map_started(&mut host, &mut eng);
        handled.push(say(&hooks, &mut eng, 3, "say /hello"));
        (eng.messages, handled)
    };
    let run_script = || {
        let (sink, _lines) = capture();
        let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
        let mut hooks = GameHooks::<()>::default();
        let mut eng = MockEngine {
            serials: vec![None, None, None, Some(1), Some(1)],
            ..MockEngine::default()
        };
        let source = include_str!("../../../plugins/scripts/examples/hello.lua")
            .replace("hellolua", "hello");
        let script = ScriptPlugin::from_source("hello", source.as_bytes())
            .with_deadline(Duration::from_millis(100));
        host.load(Box::new(script), &mut hooks, &mut eng, None)
            .expect("load");
        map_started(&mut host, &mut eng);
        let mut handled = Vec::new();
        for (ent, cmd) in sequence {
            handled.push(say(&hooks, &mut eng, ent, cmd));
        }
        map_started(&mut host, &mut eng);
        handled.push(say(&hooks, &mut eng, 3, "say /hello"));
        (eng.messages, handled)
    };
    let (native_msgs, native_handled) = run_native();
    let (script_msgs, script_handled) = run_script();
    assert_eq!(native_handled, script_handled);
    assert_eq!(native_msgs.len(), 4);
    assert_eq!(native_msgs, script_msgs);
}

/// touchlog.lua counts the same classes as the Rust one. Its `touchstats` command
/// reads the counts back as chat lines.
#[test]
fn touchlog_script_counts_the_same_classes_as_the_rust_one() {
    let ent = |classname: &str| {
        Some(EntVars {
            classname: classname.to_string(),
            ..EntVars::default()
        })
    };
    let touches = [(2u16, 1u16), (2, 1), (5, 1), (9, 1)];
    let vars = || {
        vec![
            None,
            None,
            ent("trigger_hurt"),
            None,
            None,
            ent("func_door"),
        ]
    };

    let native_log = TouchLog::new();
    let native_counts = native_log.counts();
    let mut host = PluginHost::<()>::new(HostConfig::default(), gs_engine::log::stderr_sink());
    let mut hooks = GameHooks::<()>::default();
    let mut eng = MockEngine {
        ents: vars(),
        ..MockEngine::default()
    };
    host.load(Box::new(native_log), &mut hooks, &mut eng, None)
        .expect("load");
    for (t, o) in touches {
        hooks
            .touch
            .dispatch(&mut (), &mut eng, t, o, |_g, _eng, _t, _o| ());
    }
    let native = native_counts.with(|c| c.clone());

    let (sink, _lines) = capture();
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    let mut hooks = GameHooks::<()>::default();
    let mut eng = MockEngine {
        ents: vars(),
        ..MockEngine::default()
    };
    let script = ScriptPlugin::from_source(
        "touchlog",
        include_bytes!("../../../plugins/scripts/examples/touchlog.lua"),
    )
    .with_deadline(Duration::from_millis(100));
    host.load(Box::new(script), &mut hooks, &mut eng, None)
        .expect("load");
    map_started(&mut host, &mut eng);
    for (t, o) in touches {
        hooks
            .touch
            .dispatch(&mut (), &mut eng, t, o, |_g, _eng, _t, _o| ());
    }
    assert!(say(&hooks, &mut eng, 1, "say /touchstats"));
    let readout: Vec<String> = eng
        .messages
        .iter()
        .map(|(_, _, body)| {
            String::from_utf8_lossy(&body[hello::SAY_HEAD..body.len() - 2]).into_owned()
        })
        .collect();
    let expected: Vec<String> = native.iter().map(|(k, v)| format!("{k} {v}")).collect();
    assert_eq!(readout, expected);
    assert_eq!(
        native,
        std::collections::BTreeMap::from([
            (String::new(), 1),
            ("func_door".to_string(), 1),
            ("trigger_hurt".to_string(), 2),
        ])
    );
}

/// Loads `src` with Combat chains over an engine of four players.
fn combat_script(src: &[u8]) -> (CombatHooks, MockEngine, Lines) {
    let (sink, lines) = capture();
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    let mut combat = CombatHooks::default();
    let mut eng = MockEngine::default();
    let player = EntVars {
        classname: "player".into(),
        ..EntVars::default()
    };
    eng.ents = vec![Some(player); 4];
    host.load(
        Box::new(ScriptPlugin::from_source("combat", src)),
        &mut GameHooks::<()>::default(),
        &mut eng,
        Some(&mut combat),
    )
    .expect("load");
    (combat, eng, lines)
}

/// Runs take_damage of 2 by 1 and returns the result and the (victim, damage) the original got.
fn hurt(combat: &CombatHooks, eng: &mut MockEngine, damage: f32) -> (bool, Option<(u16, f32)>) {
    let mut got = None;
    let result = combat.take_damage.dispatch(
        &mut (),
        eng,
        2,
        1,
        1,
        damage,
        0,
        |_, _, victim, _, _, damage, _| {
            got = Some((victim, damage));
            true
        },
    );
    (result, got)
}

#[test]
fn the_headshot_example_lets_only_headshots_hurt_players() {
    let src = include_bytes!("../../../plugins/scripts/examples/headshot.lua");
    let (combat, mut eng, lines) = combat_script(src);
    let mut hits = Vec::new();
    for hitgroup in [1, 2] {
        combat.trace_attack.dispatch(
            &mut (),
            &mut eng,
            2,
            1,
            10.0,
            [1.0, 0.0, 0.0],
            hitgroup,
            0,
            [0.0; 3],
            |_, _, _, _, _, _, hitgroup, _, _| hits.push(hitgroup),
        );
    }
    assert_eq!(hits, [1]);
    assert_eq!(logged(&lines), Vec::<String>::new());
}

#[test]
fn a_damage_handler_edits_blocks_and_overrides() {
    let src = b"hl.on_take_damage(function(victim, inflictor, attacker, damage, bits)
                  if damage == 1 then return hl.BLOCK, false end
                  if damage == 2 then return hl.BLOCK end
                  hl.set_arg('damage', damage * 2)
                  hl.set_arg(1, 3)
                end)
                hl.on_post_take_damage(function(victim, inflictor, attacker, damage, bits, result)
                  if damage == 10 and result then return hl.OVERRIDE, false end
                end)";
    let (combat, mut eng, lines) = combat_script(src);
    assert_eq!(hurt(&combat, &mut eng, 1.0), (false, None));
    assert_eq!(hurt(&combat, &mut eng, 4.0), (true, Some((3, 8.0))));
    assert_eq!(hurt(&combat, &mut eng, 5.0), (false, Some((3, 10.0))));
    assert_eq!(logged(&lines), Vec::<String>::new());
    // BLOCK without the result this hook has: an error, and the original runs.
    assert_eq!(hurt(&combat, &mut eng, 2.0), (true, Some((2, 2.0))));
    assert!(logged(&lines)[0].contains("on_take_damage: hl.BLOCK needs a value"));
}

#[test]
fn a_result_that_may_be_nothing_can_be_left_out() {
    let src = b"hl.on_buy_weapon_by_weapon_id(function(player, weapon)
                  if weapon == 18 then return hl.BLOCK end
                end)";
    let (combat, mut eng, lines) = combat_script(src);
    let mut buy = |weapon| {
        let hook = &combat.buy_weapon_by_weapon_id;
        hook.dispatch(&mut (), &mut eng, 1, weapon, |_, _, _, _| Some(2))
    };
    assert_eq!((buy(18), buy(3)), (None, Some(2)));
    assert_eq!(logged(&lines), Vec::<String>::new());
}

#[test]
fn a_bad_value_from_a_script_is_an_error_and_changes_nothing() {
    for bad in [
        "hl.set_arg('damage', 0/0)",
        "hl.set_arg('damage', '1')",
        "hl.set_arg('damage', 1e300)",
        "hl.set_arg('victim', 99)",
        "hl.set_arg('victim', 1.5)",
        "hl.set_arg('nothing', 1)",
        "hl.set_arg(9, 1)",
        "return hl.OVERRIDE, 1",
        "return hl.OVERRIDE",
    ] {
        let src = format!("hl.on_take_damage(function() hl.set_arg('damage', 7) {bad} end)");
        let (combat, mut eng, lines) = combat_script(src.as_bytes());
        assert_eq!(
            hurt(&combat, &mut eng, 4.0),
            (true, Some((2, 4.0))),
            "{bad}"
        );
        assert_eq!(logged(&lines).len(), 1, "{bad}");
    }
    let src = b"hl.on_post_take_damage(function() hl.set_arg('damage', 1) end)";
    let (combat, mut eng, lines) = combat_script(src);
    hurt(&combat, &mut eng, 4.0);
    assert!(logged(&lines)[0].contains("only inside a before handler"));
}

#[test]
fn a_killed_handler_gets_nil_for_no_inflictor() {
    let src = b"hl.on_killed(function(victim, inflictor, attacker, gib)
                  if inflictor == nil then hl.set_arg('gib', 2) hl.set_arg('inflictor', 1) end
                end)";
    let (combat, mut eng, lines) = combat_script(src);
    let mut got = None;
    combat.killed.dispatch(
        &mut (),
        &mut eng,
        2,
        None,
        1,
        0,
        |_, _, _, inflictor, _, gib| got = Some((inflictor, gib)),
    );
    assert_eq!(got, Some((Some(1), 2)));
    assert_eq!(logged(&lines), Vec::<String>::new());
}

#[test]
fn the_subject_player_of_a_hook_cannot_be_changed() {
    let src = b"hl.on_take_health(function() hl.set_arg('health', 3) hl.set_arg('player', 7) end)";
    let (mut combat, mut eng, lines) = combat_script(src);
    // A native handler's edit is undone, for the handlers after it too.
    combat
        .take_health
        .on_pre(gs_hooks::PRIORITY_DEFAULT, |_, _, a| {
            a.player = 9;
            gs_hooks::Status::Ignored
        });
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    combat
        .take_health
        .on_pre(gs_hooks::PRIORITY_LOW, move |_, _, a| {
            sink.lock().expect("seen").push(a.player);
            gs_hooks::Status::Ignored
        });
    let mut got = None;
    combat
        .take_health
        .dispatch(&mut (), &mut eng, 2, 10.0, 0, |_, _, player, health, _| {
            got = Some((player, health));
            true
        });
    // The script fails as a whole, so its health edit is dropped with it.
    assert_eq!(got, Some((2, 10.0)));
    assert_eq!(*seen.lock().expect("seen"), [2]);
    assert!(logged(&lines)[0].contains("player cannot be changed"));
}

/// fire_bullets3 has the most arguments of any hook. Its vectors are three values each, so the
/// last argument is the 16th.
#[test]
fn a_fire_bullets3_handler_reads_and_edits_the_last_argument_and_overrides() {
    let src = b"hl.on_fire_bullets3(function(...)
                  hl.log(select('#', ...) .. ' ' .. select(16, ...))
                  hl.set_arg('shared_rand', select(16, ...) + 1)
                  return hl.OVERRIDE, 1, 2, 3
                end)";
    let (combat, mut eng, lines) = combat_script(src);
    let mut got = None;
    let result = combat.fire_bullets3.dispatch(
        &mut (),
        &mut eng,
        1,
        [0.0; 3],
        [1.0, 0.0, 0.0],
        0.0,
        8192.0,
        2,
        11,
        36,
        0.98,
        1,
        false,
        41,
        |_, _, _, _, _, _, _, _, _, _, _, _, _, shared_rand| {
            got = Some(shared_rand);
            [9.0; 3]
        },
    );
    assert_eq!(got, Some(42));
    assert_eq!(result, [1.0, 2.0, 3.0]);
    assert_eq!(logged(&lines).len(), 1, "{:?}", logged(&lines));
    assert!(logged(&lines)[0].ends_with("16 41"), "{:?}", logged(&lines));
}

/// A server with only what a `net` hook needs.
struct NetServer {
    hooks: EngineHooks,
    eng: MockEngine,
}

impl gs_hooks::NetState for NetServer {
    fn net_hooks(&self) -> &gs_hooks::net::Hooks<()> {
        &self.hooks
    }

    fn net_engine(
        &mut self,
        f: &mut dyn FnMut(&gs_hooks::net::Hooks<()>, &mut dyn gs_hooks::surface::EngineApi),
    ) {
        f(&self.hooks, &mut self.eng);
    }
}

#[test]
fn a_net_handler_sees_the_args_and_refuses_the_call() {
    let src = "hl.on_drop_client(function(player, crash, reason)\n\
                 hl.say(player, reason)\n\
               end)\n\
               hl.on_check_protocol(function(from, protocol) return hl.BLOCK, false end)";
    let (sink, _lines) = capture();
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    let mut server = NetServer {
        hooks: EngineHooks::default(),
        eng: MockEngine::default(),
    };
    let mut hooks = GameHooks::default();
    host.load(
        Box::new(ScriptPlugin::from_source("net", src)),
        &mut hooks,
        &mut server.eng,
        None,
    )
    .expect("load");
    apply_edits(&mut hooks, &mut server.hooks);

    let mut reasons = Vec::new();
    gs_hooks::net::drop_client::dispatch_split(&mut server, 2, false, "gone", |_, _, _, r| {
        reasons.push(r.to_owned());
    });
    let ok = gs_hooks::net::check_protocol::dispatch_split(&mut server, "a", 48, |_, _, _| true);

    assert_eq!(reasons, ["gone"]);
    assert_eq!(server.eng.messages.len(), 1);
    assert_eq!(server.eng.messages[0].0, MsgDest::One(2));
    assert!(!ok);
}

#[test]
fn a_script_hooks_the_four_engine_precaches() {
    let src = "hl.on_precache_model(function(name) return hl.OVERRIDE, 5 end)\n\
               hl.on_precache_sound(function(name) return hl.BLOCK, 7 end)\n\
               hl.on_post_precache_generic(function(name) hl.log('generic ' .. name) end)\n\
               hl.on_precache_event(function(kind, name) return hl.OVERRIDE, 9 end)";
    let (sink, lines) = capture();
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    let mut server = NetServer {
        hooks: EngineHooks::default(),
        eng: MockEngine::default(),
    };
    let mut hooks = GameHooks::default();
    host.load(
        Box::new(ScriptPlugin::from_source("precache", src)),
        &mut hooks,
        &mut server.eng,
        None,
    )
    .expect("load");
    apply_edits(&mut hooks, &mut server.hooks);

    let model =
        gs_hooks::net::precache_model::dispatch_split(&mut server, "models/a.mdl", |_, _| 1);
    let sound = gs_hooks::net::precache_sound::dispatch_split(&mut server, "a.wav", |_, _| {
        panic!("blocked")
    });
    gs_hooks::net::precache_generic::dispatch_split(&mut server, "a.txt", |_, _| 2);
    let event = gs_hooks::net::precache_event::dispatch_split(&mut server, 1, "a.sc", |_, _, _| 3);

    assert_eq!((model, sound, event), (5, 7, 9));
    let logged = logged(&lines);
    assert!(
        logged.iter().any(|l| l.ends_with("generic a.txt")),
        "{logged:?}"
    );
}

#[test]
fn a_pick_on_a_menu_a_script_showed_reaches_it() {
    let (sink, lines) = capture();
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    // Stands in for the game: the action waits for the queue, and the menu stays open.
    host.set_actions(|_, action| Ok(Begin::Queue(action, Reply::None)));
    host.set_menus(|_, _, _| true);
    let mut hooks = GameHooks::<()>::default();
    let mut eng = MockEngine {
        serials: vec![None, Some(1)],
        ents: vec![
            None,
            Some(EntVars {
                classname: "player".to_string(),
                ..EntVars::default()
            }),
        ],
        max_clients: 1,
        ..MockEngine::default()
    };
    let script = ScriptPlugin::from_source(
        "menu",
        "hl.on_command('menu', function(ent) hl.show_menu(ent, 3, -1, '1. a') return true end)
         hl.on_menu_select(function(ent, key) hl.log('picked ' .. ent .. ' ' .. key) end)",
    );
    host.load(Box::new(script), &mut hooks, &mut eng, None)
        .expect("load");
    assert!(say(&hooks, &mut eng, 1, "menu"));
    while FrameHost::<()>::next_action(&mut host).is_some() {
        FrameHost::<()>::end_action(&mut host, Ok(()));
    }
    assert!(say(&hooks, &mut eng, 1, "menuselect 2"));
    assert!(!say(&hooks, &mut eng, 1, "menuselect 2"));
    let picked: Vec<String> = logged(&lines)
        .into_iter()
        .filter(|l| l.contains("picked"))
        .collect();
    assert_eq!(picked.len(), 1, "{:?}", logged(&lines));
    assert!(picked[0].ends_with("picked 1 2"), "{picked:?}");
}

#[test]
fn a_script_writes_and_reads_messages() {
    use gs_hooks::msg::Delta;
    let (sink, lines) = capture();
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    let mut hooks = GameHooks::<()>::default();
    let mut eng = MockEngine::default();
    let field = |name: &str, field_type, offset, significant_bits| gs_hooks::msg::Field {
        field_type,
        name: name.into(),
        offset,
        size: 1,
        significant_bits,
        premultiply: 1.0,
        postmultiply: 1.0,
    };
    // print joins the NUL that space(1) wrote, so its "p" is the byte after "z".
    // DT_BYTE is bit 0. MSG_ReadHiresAngle reads two shorts, so the test writes two.
    eng.usercmd = Some(Delta::new(
        "usercmd_t".into(),
        "none".into(),
        vec![field("msec", 1, 2, 8)],
    ));
    let script = r#"
        hl.on_think(function(ent)
            local w = hl.writer()
            w:byte(1) w:char(-1) w:short(-2) w:long(4294967295) w:float(1) w:string("a")
            w:angle(90) w:hires_angle(1) w:hires_angle(90) w:coord(-1.5) w:write("z") w:space(1) w:print("p")
            local r = hl.reader(w:bytes())
            hl.log(table.concat({ r:byte(), r:char(), r:short(), r:long(), r:float(),
                r:string(), r:angle(), r:hires_angle(), r:coord(), r:buf(1), r:byte(),
                r:string_line(), r:read_count(), tostring(r:bad_read()) }, " "))
            w:clear()
            w:start_bits() w:one_bit(1) w:bits(5, 3) w:sbits(-3, 8) w:bit_string("s")
            w:bit_data("d") w:bit_angle(90, 8) w:bit_coord(-5) w:bit_vec3_coord(1, 0, 2)
            assert(w:is_bit_writing()) w:end_bits() w:vec3_coord(3, 4, 5)
            r = hl.reader(w:bytes())
            r:start_bits()
            hl.log(table.concat({ tostring(r:is_bit_reading()), r:one_bit(), r:peek_bits(3),
                r:bits(3), r:sbits(8), r:bit_string(), r:bit_data(1), r:bit_angle(8),
                r:bit_coord() }, " "))
            hl.log(table.concat({ r:bit_vec3_coord() }, " "))
            hl.log(r:current_bit() > 0 and "bits" or "none")
            r:end_bits()
            hl.log(table.concat({ r:vec3_coord() }, " "))
            r:begin()
            hl.log(r:read_count())
            w = hl.writer(16, true)
            w:usercmd({ msec = 7 })
            hl.log(hl.reader(w:bytes()):usercmd().msec)
            w:write(string.rep("x", 16))
            hl.log(tostring(w:overflowed()))
            for _, bad in ipairs({
                function() w:write(string.rep("x", 17)) end,
                function() w:bits(1, 33) end,
                function() w.byte(r, 1) end,
                function() w.byte(1) end,
                function() hl.writer(8) end,
                function() w:byte(1.5) end,
                function() w:server_block("movevars") end,
                function() r:one_bit() end,
            }) do
                hl.log(tostring(pcall(bad)))
            end
            assert(getmetatable(w) == false)
            for i = 1, 20 do hl.writer(65536):byte(1) end
            hl.log("done")
        end)
    "#;
    host.load(
        Box::new(ScriptPlugin::from_source("msg", script)),
        &mut hooks,
        &mut eng,
        None,
    )
    .expect("load");
    think(&hooks, &mut eng, 1);
    let got: Vec<String> = logged(&lines)
        .iter()
        .filter_map(|l| l.split_once("script msg: ").map(|p| p.1.to_string()))
        .collect();
    let mut want = vec![
        "1 255 -2 -1 1 a 90 90 -1.5 z 112  24 false",
        "true 1 5 5 -3 s d 90 -5",
        "1 0 2",
        "bits",
        "3 4 5",
        "0",
        "7",
        "true",
    ];
    want.extend(["false"; 8]);
    want.push("done");
    assert_eq!(got, want);
}

#[test]
fn a_script_listens_to_a_cvar() {
    let (sink, lines) = capture();
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    host.set_actions(|_, action| Ok(Begin::Queue(action, Reply::None)));
    let mut hooks = GameHooks::<()>::default();
    let mut eng = MockEngine::default();
    let script = ScriptPlugin::from_source(
        "listen",
        "local id
         id = hl.add_cvar_listener('mp_timelimit', function(name, old, new)
           hl.log('changed ' .. name .. ' ' .. old .. ' ' .. new)
           assert(hl.remove_cvar_listener(id))
         end)",
    );
    host.load(Box::new(script), &mut hooks, &mut eng, None)
        .expect("load");
    let watch = FrameHost::<()>::cvar_watch(&host).expect("a watch");
    assert!(watch.watches("mp_timelimit"));
    let change = gs_hooks::actions::CvarChange {
        name: "mp_timelimit".to_string(),
        old: "0".to_string(),
        new: "30".to_string(),
    };
    for _ in 0..2 {
        assert!(FrameHost::<()>::cvars_changed(
            &mut host,
            &mut eng,
            std::slice::from_ref(&change),
            0
        ));
    }
    let changed: Vec<String> = logged(&lines)
        .into_iter()
        .filter(|l| l.contains("changed"))
        .collect();
    assert_eq!(changed.len(), 1, "{:?}", logged(&lines));
    assert!(
        changed[0].ends_with("changed mp_timelimit 0 30"),
        "{changed:?}"
    );
    assert!(!watch.watches("mp_timelimit"));
}

/// The model hooks pass no file bytes; `hl.model_data` reads them inside the handler only.
#[test]
fn a_model_load_handler_reads_the_file_only_when_it_asks() {
    let src = "hl.on_load_studio_model(function(...)\n\
                 hl.log('pre ' .. select('#', ...) .. ' ' .. (...) .. ' ' .. #hl.model_data())\n\
               end)\n\
               hl.on_post_load_studio_model(function(...)\n\
                 hl.log('post ' .. select('#', ...) .. ' ' .. hl.model_data())\n\
               end)\n\
               hl.on_drop_client(function() hl.log('outside ' .. tostring(pcall(hl.model_data))) end)";
    let (sink, lines) = capture();
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    let mut server = NetServer {
        hooks: EngineHooks::default(),
        eng: MockEngine::default(),
    };
    let mut hooks = GameHooks::default();
    host.load(
        Box::new(ScriptPlugin::from_source("models", src)),
        &mut hooks,
        &mut server.eng,
        None,
    )
    .expect("load");
    apply_edits(&mut hooks, &mut server.hooks);

    let mut parsed = Vec::new();
    gs_hooks::net::load_studio_model::dispatch_split(&mut server, "a.mdl", b"IDST", |_, _, d| {
        parsed.extend_from_slice(d);
    });
    gs_hooks::net::drop_client::dispatch_split(&mut server, 2, false, "gone", |_, _, _, _| {});

    assert_eq!(parsed, b"IDST");
    let logged = logged(&lines).concat();
    for want in ["pre 1 a.mdl 4", "post 1 IDST", "outside false"] {
        assert!(logged.contains(want), "{want}: {logged}");
    }
}

/// Runs `script` and `frames` thinks with their timers, and gives its log.
fn frames_of(script: &str, frames: u32) -> Vec<String> {
    use gs_hooks::msg::{Delta, Field};
    let (sink, lines) = capture();
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    let mut hooks = GameHooks::<()>::default();
    let mut eng = MockEngine::default();
    let msec = Field {
        field_type: 1,
        name: "msec".into(),
        offset: 2,
        size: 1,
        significant_bits: 8,
        premultiply: 1.0,
        postmultiply: 1.0,
    };
    eng.usercmd = Some(Delta::new("usercmd_t".into(), "none".into(), vec![msec]));
    let script = ScriptPlugin::from_source("rev", script);
    host.load(Box::new(script), &mut hooks, &mut eng, None)
        .expect("load");
    for _ in 0..frames {
        think(&hooks, &mut eng, 1);
        FrameHost::<()>::run_timers(&mut host, &mut eng);
    }
    logged(&lines)
        .into_iter()
        .map(|l| {
            l.strip_prefix("tinyhlds: script rev: ")
                .map_or(l.clone(), str::to_string)
        })
        .collect()
}

/// A metamethod of a usercmd table would run script code inside the host call, where its
/// error ends the server.
#[test]
fn a_usercmd_table_is_read_raw() {
    let lines = frames_of(
        r#"hl.on_think(function()
            local t = setmetatable({}, { __index = function() error("boom") end })
            hl.log("writer " .. tostring(pcall(function() hl.writer():usercmd(t) end)))
            local r = hl.reader("\0\0\0\0\0\0\0\0")
            hl.log("reader " .. tostring(pcall(function() r:usercmd(t) end)))
        end)"#,
        1,
    );
    assert_eq!(lines, ["writer true", "reader true"]);
}

#[test]
fn a_timer_that_restarts_itself_keeps_the_new_one() {
    let lines = frames_of(
        r#"local id
        hl.on_think(function()
            if id then return end
            id = hl.timer(0, function()
                hl.cancel_timer(id)
                id = hl.timer(0, function() hl.log("second") end)
            end)
        end)"#,
        3,
    );
    assert_eq!(lines, ["second"]);
}

#[test]
fn precache_is_an_event_of_a_player() {
    let (combat, mut eng, lines) = combat_script(
        b"hl.on_class('player', 'precache', function(p) hl.log('precache ' .. p) end)",
    );
    combat.precache.dispatch(&mut (), &mut eng, 2, |_, _, _| ());
    assert!(logged(&lines).iter().any(|l| l.contains("precache 2")));
}

#[test]
fn shots_and_damage_run_nothing_until_a_plugin_asks_for_statistics() {
    let (sink, _lines) = capture();
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    let mut hooks = GameHooks::<()>::default();
    let mut combat = CombatHooks::default();
    let mut eng = MockEngine::default();
    let mut load = |name: &str, source: &str, combat: &mut CombatHooks| {
        let script = ScriptPlugin::from_source(name, source);
        host.load(Box::new(script), &mut hooks, &mut eng, Some(combat))
            .expect("load");
    };
    let quiet = |c: &CombatHooks| {
        [
            c.take_damage.is_empty(),
            // trace_attack has a handler of `hl.players` in every script.
            c.weapon_primary_attack.is_empty(),
            c.fire_bullets3.is_empty(),
            c.fire_buckshots.is_empty(),
            c.killed.is_empty(),
        ]
    };
    load("plain", "hl.log('no numbers')", &mut combat);
    assert_eq!(quiet(&combat), [true; 5]);
    load("counting", "hl.stats()", &mut combat);
    assert_eq!(quiet(&combat), [false; 5]);
}
