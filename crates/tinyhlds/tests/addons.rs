//! `<game>/addons/th`: folders, TOML configs and the life of plugins. Each test is named
//! with its scenario. Needs `--features scripts` and TINYHLDS_DE_DUST2.

#![cfg(feature = "scripts")]

#[allow(dead_code)]
mod common;
#[allow(dead_code)]
mod play;

#[path = "common/link.rs"]
mod link;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use play::Server;
use tinyhlds::Options;

/// A game folder of a test's own: the real one's entries as links, and no addons.
struct Game {
    dir: PathBuf,
}

impl Game {
    fn new_or_skip(test: &str) -> Option<Game> {
        let game = Game::named_or_skip(test, "cstrike");
        if game.is_none() {
            eprintln!("skipped {test}: no game folder");
        }
        game
    }

    fn named_or_skip(test: &str, folder: &str) -> Option<Game> {
        let Some(real) = common::game_dir_or_skip(test) else {
            eprintln!("skipped {test}: no game folder for {folder}");
            return None;
        };
        let top = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("addons-{test}"));
        let _ = std::fs::remove_dir_all(&top);
        let dir = top.join(folder);
        std::fs::create_dir_all(&dir).expect("game dir");
        link(&real, &dir, &["addons", "logs", "qconsole.log"]);
        link(real.parent().expect("a parent"), &top, &["cstrike", folder]);
        Some(Game { dir })
    }

    fn th(&self, path: &str) -> PathBuf {
        self.dir.join("addons/th").join(path)
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.th(path);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("dirs");
        std::fs::write(path, text).expect("write");
    }

    fn plugin(&self, name: &str, source: &str) {
        self.write(&format!("scripting/{name}/{name}.lua"), source);
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.th(path)).unwrap_or_default()
    }

    fn start(&self) -> Running {
        self.start_seeded(None)
    }

    fn start_seeded(&self, seed: Option<i64>) -> Running {
        Running {
            server: Server::with(Options {
                make_addons: true,
                seed,
                ..common::dust2(self.dir.clone(), 0)
            }),
            seen: Vec::new(),
            clients: Vec::new(),
        }
    }
}

fn link(from: &Path, to: &Path, skip: &[&str]) {
    for entry in std::fs::read_dir(from).expect("read").flatten() {
        let name = entry.file_name();
        if !skip.iter().any(|s| name == *s) {
            let target = entry.path().canonicalize().expect("path");
            link::link(&target, &to.join(name));
        }
    }
}

struct Running {
    server: Server,
    seen: Vec<(bool, String)>,
    clients: Vec<play::Client>,
}

impl Running {
    fn console(&self, line: &str) {
        self.server.console(line);
    }

    /// Waits for a new line with `text`, and gives it. Lines before it are used up.
    fn wait(&mut self, text: &str) -> String {
        let from = self.seen.len();
        let mut all = Vec::new();
        let clients = &mut self.clients;
        let found = self.server.run_until(20, |_, lines, _| {
            clients.iter_mut().for_each(play::Client::pump);
            all = lines.to_vec();
            lines.iter().skip(from).any(|(_, l)| l.contains(text))
        });
        assert!(found, "no line with {text:?} in {:#?}", &all[from..]);
        let at = from
            + all[from..]
                .iter()
                .position(|(_, l)| l.contains(text))
                .unwrap();
        let line = all[at].1.clone();
        self.seen = all[..=at].to_vec();
        line
    }

    /// Lets the server run a while.
    fn run(&mut self) {
        let clients = &mut self.clients;
        self.server.run_until(1, |_, _, ticks| {
            clients.iter_mut().for_each(play::Client::pump);
            ticks > 8
        });
    }

    fn stop(self) -> Vec<(bool, String)> {
        self.server.stop()
    }
}

fn count(lines: &[(bool, String)], text: &str) -> usize {
    lines.iter().filter(|(_, l)| l.contains(text)).count()
}

fn errors(lines: &[(bool, String)]) -> Vec<&String> {
    lines
        .iter()
        .filter(|(e, l)| *e && l.contains("tinyhlds:"))
        .map(|(_, l)| l)
        .collect()
}

#[test]
fn a_server_without_addons_makes_the_folder_and_runs() {
    let Some(game) = Game::new_or_skip("a1") else {
        return;
    };
    let mut server = game.start();
    server.run();
    let lines = server.stop();
    assert!(errors(&lines).is_empty(), "{lines:?}");
    for file in ["th.toml", "plugins.toml", "cvars.toml"] {
        let text = game.read(&format!("configs/{file}"));
        assert!(text.starts_with('#'), "{file}: {text}");
        // Only comments and table heads: the defaults change nothing.
        assert!(
            text.lines()
                .all(|l| l.is_empty() || l.starts_with(['#', '['])),
            "{text}"
        );
    }
    for dir in [
        "scripting",
        "configs/plugins",
        "configs/maps",
        "data",
        "logs",
    ] {
        assert!(game.th(dir).is_dir(), "{dir}");
    }
}

#[test]
fn plugin_folder_loads_at_start() {
    let Some(game) = Game::new_or_skip("a2") else {
        return;
    };
    game.write(
        "scripting/zombie/zombie_plague.lua",
        "local words = require 'lib.words'
         hl.plugin{ name = 'Zombie Plague', version = '1.2', author = 'me' }
         hl.on_map_start(function() hl.log(words.hello .. ' on ' .. hl.map_name()) end)",
    );
    game.write(
        "scripting/zombie/lib/words.lua",
        "return { hello = 'brains' }",
    );
    let mut server = game.start();
    server.wait("script zombie: brains on de_dust2");
    server.console("th plugins");
    server.wait("zombie (Zombie Plague) 1.2 me running");
    server.stop();
}

#[test]
fn the_folder_named_file_or_main_starts() {
    let Some(game) = Game::new_or_skip("a3") else {
        return;
    };
    for (path, text) in [
        ("scripting/one/one.lua", "hl.log('one starts')"),
        ("scripting/one/other.lua", "hl.log('wrong')"),
        ("scripting/two/a.lua", "hl.log('wrong')"),
        ("scripting/two/b.lua", "hl.log('b starts')"),
        ("scripting/three/a.lua", "hl.log('wrong')"),
        ("scripting/three/b.lua", "hl.log('wrong')"),
        ("configs/plugins.toml", "[two]\nmain = \"b.lua\"\n"),
    ] {
        game.write(path, text);
    }
    let mut server = game.start();
    server.run();
    let lines = server.stop();
    assert_eq!(count(&lines, "one starts"), 1, "{lines:?}");
    assert_eq!(count(&lines, "b starts"), 1);
    assert_eq!(count(&lines, "wrong"), 0);
    assert_eq!(count(&lines, "three is not loaded: which file starts?"), 1);
}

#[test]
fn require_stays_inside_the_plugin() {
    let Some(game) = Game::new_or_skip("a3-require") else {
        return;
    };
    game.write("scripting/secret.lua", "return 'secret'");
    std::fs::create_dir_all(game.th("scripting/p/lib")).expect("dirs");
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        game.th("scripting/secret.lua"),
        game.th("scripting/p/lib/out.lua"),
    )
    .expect("link");
    game.write("scripting/p/lib/once.lua", "hl.log('ran') return {}");
    game.write("scripting/p/lib/loop.lua", "return require 'lib.loop'");
    game.plugin(
        "p",
        "assert(require 'lib.once' == require 'lib.once')
         for _, name in ipairs{ 'lib.out', '..secret', '../secret', '/etc/passwd', 'lib.loop' } do
           hl.log(name .. ' ' .. tostring((pcall(require, name))))
         end
         hl.log('dofile ' .. tostring(dofile) .. ' load ' .. tostring(loadstring))",
    );
    let mut server = game.start();
    server.wait("dofile nil load nil");
    let lines = server.stop();
    assert_eq!(count(&lines, "script p: ran"), 1, "{lines:?}");
    for name in [
        "lib.out",
        "..secret",
        "../secret",
        "/etc/passwd",
        "lib.loop",
    ] {
        assert_eq!(count(&lines, &format!("p: {name} false")), 1, "{name}");
    }
}

#[test]
fn another_game_folder_uses_its_own_addons() {
    let Some(game) = Game::named_or_skip("a4", "czero") else {
        return;
    };
    // The linked files are a Counter-Strike game under another folder name.
    game.plugin(
        "where",
        "hl.on_map_start(function() hl.log('in ' .. hl.game_name()) end)",
    );
    let mut server = game.start();
    server.wait("script where: in czero");
    server.stop();
}

#[test]
fn an_unlisted_plugin_runs_and_enabled_false_turns_one_off() {
    let Some(game) = Game::new_or_skip("a5") else {
        return;
    };
    game.plugin("unlisted", "hl.log('unlisted runs')");
    game.plugin("off", "hl.log('off runs')");
    game.plugin("elsewhere", "hl.log('elsewhere runs')");
    game.write(
        "configs/plugins.toml",
        "[off]\nenabled = false\n[elsewhere]\nmaps = [\"zm_*\", \"cs_?????\"]\n",
    );
    let mut server = game.start();
    server.run();
    server.console("th plugins");
    server.wait("off - - not loaded: off");
    let lines = server.stop();
    assert_eq!(count(&lines, "unlisted runs"), 1, "{lines:?}");
    assert_eq!(count(&lines, "off runs"), 0);
    assert_eq!(count(&lines, "elsewhere runs"), 0);
}

#[test]
fn the_owners_files_are_never_overwritten() {
    let Some(game) = Game::new_or_skip("a6") else {
        return;
    };
    let own = [
        ("configs/th.toml", "# mine\n"),
        ("configs/plugins.toml", "# mine too\n"),
        ("configs/cvars.toml", "mp_friendlyfire = 1\n"),
        ("configs/plugins/p.toml", "a = 5\n"),
    ];
    for (path, text) in own {
        game.write(path, text);
    }
    game.plugin(
        "p",
        "local c = hl.config{ a = { default = 1 }, b = { default = 2 } } hl.log('a ' .. c.a)",
    );
    let mut server = game.start();
    server.wait("script p: a 5");
    server.stop();
    for (path, text) in own {
        assert_eq!(game.read(path), text, "{path}");
    }
}

#[test]
fn reload_restarts_one_plugin_and_removes_what_it_had() {
    let Some(game) = Game::new_or_skip("b1") else {
        return;
    };
    let source = |v: u8| {
        format!(
            "hl.on_command('v', function() end)
             hl.on_map_start(function() hl.timer(0.1, function() hl.log('tick {v}') end, true) end)
             hl.on_plugin_end(function() hl.log('end {v}') end)"
        )
    };
    game.plugin("p", &source(1));
    game.plugin("q", "hl.on_map_start(function() hl.log('q starts') end)");
    let mut server = game.start();
    server.wait("tick 1");
    game.plugin("p", &source(2));
    server.console("th reload p");
    server.wait("end 1");
    server.wait("p is reloaded");
    server.wait("tick 2");
    server.run();
    let lines = server.stop();
    let after = lines
        .iter()
        .position(|(_, l)| l.contains("p is reloaded"))
        .unwrap();
    assert_eq!(count(&lines[after..], "tick 1"), 0, "{lines:?}");
    assert_eq!(count(&lines, "q starts"), 1);
    assert!(errors(&lines).is_empty(), "{lines:?}");
}

#[test]
fn a_failed_reload_keeps_the_old_plugin() {
    let Some(game) = Game::new_or_skip("b2") else {
        return;
    };
    game.plugin(
        "p",
        "hl.on_command('v', function() end)
         hl.on_map_start(function() hl.timer(0.1, function() hl.log('old ticks') end, true) end)",
    );
    let mut server = game.start();
    server.wait("old ticks");
    game.plugin("p", "hl.on_command('v', function() end)\nthis is not lua(");
    server.console("th reload p");
    let line = server.wait("reload of p failed, the old one stays");
    assert!(line.contains("scripting/p/p.lua:2:"), "{line}");
    server.wait("old ticks");
    server.stop();
    assert!(game.read("logs/errors.log").contains("reload of p failed"));
}

#[test]
fn th_plugins_shows_name_version_author_state_and_time() {
    let Some(game) = Game::new_or_skip("b3") else {
        return;
    };
    game.plugin(
        "p",
        "hl.plugin{ version = '3.1', author = 'ann' } hl.on_start_frame(function() end)",
    );
    game.plugin("bad", "error('no')");
    let mut server = game.start();
    server.run();
    server.console("th plugins");
    let line = server.wait("p 3.1 ann running");
    assert!(line.contains(" ms"), "{line}");
    server.wait("bad - - not loaded: ");
    server.console("th pause p");
    server.wait("p is paused");
    server.console("th plugins");
    server.wait("p 3.1 ann paused");
    server.console("th unload p");
    server.wait("p is unloaded");
    server.console("th load p");
    server.wait("p is loaded");
    server.console("th help");
    server.wait("th reload configs");
    server.console("th reload nothing");
    server.wait("there is no plugin of this name");
    server.stop();
}

#[test]
fn pause_stops_events_and_the_plugin_is_told() {
    let Some(game) = Game::new_or_skip("b4") else {
        return;
    };
    game.plugin(
        "p",
        "hl.on_map_start(function() hl.timer(0.1, function() hl.log('tick') end, true) end)
         hl.on_plugin_pause(function() hl.log('told: pause') end)
         hl.on_plugin_unpause(function() hl.log('told: unpause') end)",
    );
    game.plugin("q", "hl.on_map_start(function() hl.pause_plugin('p') end)");
    let mut server = game.start();
    server.wait("told: pause");
    server.wait("p is paused");
    server.run();
    server.console("th unpause p");
    server.wait("told: unpause");
    server.wait("tick");
    let lines = server.stop();
    let at = |text: &str| lines.iter().position(|(_, l)| l.contains(text)).unwrap();
    assert_eq!(
        count(
            &lines[at("p is paused")..at("told: unpause")],
            "script p: tick"
        ),
        0,
        "{lines:?}"
    );
}

#[test]
fn a_map_change_ends_loads_configs_and_starts() {
    let Some(game) = Game::new_or_skip("b5") else {
        return;
    };
    game.plugin(
        "p",
        "hl.on_map_end(function() hl.log('map ends') end)
         hl.on_configs_loaded(function() hl.log('configs are loaded') end)
         hl.on_map_start(function() hl.log('map starts') end)
         hl.on_post_player_spawn(function() end)",
    );
    let mut server = game.start();
    server.wait("map starts");
    server.console("changelevel de_dust2");
    server.wait("map ends");
    server.wait("configs are loaded");
    server.wait("map starts");
    let lines = server.stop();
    assert_eq!(
        count(&lines, "script p: map ends"),
        2,
        "also at quit: {lines:?}"
    );
}

#[test]
fn a_missing_needed_plugin_stops_the_load_and_is_named() {
    let Some(game) = Game::new_or_skip("b6") else {
        return;
    };
    game.plugin("a", "hl.plugin{ needs = { 'z' } } hl.log('a runs')");
    game.plugin("z", "hl.log('z runs')");
    game.plugin("b", "hl.plugin{ needs = { 'nobody' } } hl.log('b runs')");
    game.plugin("c", "hl.plugin{ needs = { 'd' } } hl.log('c runs')");
    game.plugin("d", "hl.plugin{ needs = { 'c' } } hl.log('d runs')");
    let mut server = game.start();
    server.run();
    let lines = server.stop();
    let at = |text: &str| lines.iter().position(|(_, l)| l.contains(text));
    assert!(
        at("z runs") < at("a runs") && at("z runs").is_some(),
        "{lines:?}"
    );
    assert_eq!(count(&lines, "b is not loaded: it needs nobody"), 1);
    assert_eq!(count(&lines, "c is not loaded: it needs d"), 1);
    assert_eq!(count(&lines, "d is not loaded: it needs c"), 1);
    assert_eq!(count(&lines, "b runs") + count(&lines, "c runs"), 0);
}

#[test]
fn errors_and_endless_loops_are_logged_and_the_rest_goes_on() {
    let Some(game) = Game::new_or_skip("b7") else {
        return;
    };
    game.plugin("bad", "hl.on_map_start(function()\n error('boom') end)");
    game.plugin("spin", "hl.on_map_start(function() while true do end end)");
    game.plugin(
        "stops",
        "hl.on_map_start(function() hl.set_fail_state('no data') end)",
    );
    game.plugin(
        "good",
        "hl.on_map_start(function() hl.timer(0.5, function() hl.log('still here') end) end)",
    );
    let mut server = game.start();
    server.wait("still here");
    server.console("th plugins");
    server.wait("stops - - failed");
    let lines = server.stop();
    assert_eq!(
        count(&lines, "scripting/bad/bad.lua:2: boom"),
        1,
        "{lines:?}"
    );
    assert_eq!(count(&lines, "script spin paused"), 1);
    assert_eq!(count(&lines, "script stops failed: no data"), 1);
}

#[test]
fn a_plugin_that_stops_itself_at_the_configs_hears_no_start() {
    let Some(game) = Game::new_or_skip("b7stop") else {
        return;
    };
    game.plugin(
        "quits",
        "hl.on_configs_loaded(function() hl.set_fail_state('no data') end)
         hl.on_map_start(function() hl.log('quits heard the start') end)",
    );
    game.plugin(
        "good",
        "hl.on_map_start(function() hl.timer(0.5, function() hl.log('still here') end) end)",
    );
    let mut server = game.start();
    server.wait("still here");
    let lines = server.stop();
    assert_eq!(
        count(&lines, "script quits failed: no data"),
        1,
        "{lines:?}"
    );
    assert_eq!(count(&lines, "quits heard the start"), 0, "{lines:?}");
}

#[test]
fn precaching_works_at_map_load_and_the_limit_is_an_error() {
    let Some(game) = Game::new_or_skip("b8") else {
        return;
    };
    // Events of the plugin's own, more than the engine takes.
    let events = game.dir.join("th_events");
    std::fs::create_dir_all(&events).expect("events");
    for i in 0..300 {
        std::fs::write(events.join(format!("{i}.sc")), "x").expect("event");
    }
    game.plugin(
        "p",
        "hl.on_precache(function()
           hl.log('model ' .. tostring(hl.precache_model('models/w_ak47.mdl') > 0))
           hl.log('sound ' .. tostring(hl.precache_sound('weapons/ak47-1.wav') > 0))
           hl.log('file ' .. tostring(hl.precache_generic('th_events/0.sc') > 0))
           hl.log(select(2, pcall(hl.precache_model, 'models/nothing.mdl')))
           hl.log(select(2, pcall(hl.precache_generic, '../cstrike/liblist.gam')))
           for i = 0, 299 do
             local ok, why = pcall(hl.precache_event, 'th_events/' .. i .. '.sc')
             if not ok then hl.log(why) break end
           end
         end)
         hl.on_map_start(function() hl.log(select(2, pcall(hl.precache_sound, 'x.wav'))) end)",
    );
    let mut server = game.start();
    server.wait("model true");
    server.wait("sound true");
    server.wait("file true");
    server.wait("models/nothing.mdl: ");
    server.wait("is not a file of the game folder");
    server.wait("hl.precache: th_events/");
    server.wait("only inside hl.on_precache");
    server.console("th plugins");
    server.wait("p - - running");
    server.stop();
}

/// Each game has its folder for the files of plugins; a new plugin model and a map in it work.
#[test]
fn a_plugin_loads_files_of_the_custom_folder() {
    for (test, folder) in [("custom-cs", "cstrike"), ("custom-other", "czero")] {
        let Some(game) = Game::named_or_skip(test, folder) else {
            return;
        };
        let custom = game.dir.with_file_name(format!("{folder}_custom"));
        for dir in ["models/mine", "sound/mine", "maps"] {
            std::fs::create_dir_all(custom.join(dir)).expect("dirs");
        }
        let copy = |from: &str, to: &str| {
            std::fs::copy(game.dir.join(from), custom.join(to)).expect("copy");
        };
        copy("models/w_ak47.mdl", "models/mine/gun.mdl");
        copy("sound/weapons/ak47-1.wav", "sound/mine/shot.wav");
        copy("maps/de_dust2.bsp", "maps/my_map.bsp");
        game.plugin(
            "p",
            "hl.on_precache(function()
               hl.log('model ' .. tostring(hl.precache_model('models/mine/gun.mdl') > 0))
               hl.log('sound ' .. tostring(hl.precache_sound('mine/shot.wav') > 0))
             end)
             hl.on_map_start(function() hl.log('on ' .. hl.map_name()) end)",
        );
        let mut server = game.start();
        server.wait("model true");
        server.wait("sound true");
        server.wait("on de_dust2");
        server.console("changelevel my_map");
        server.wait("model true");
        server.wait("on my_map");
        let lines = server.stop();
        assert!(errors(&lines).is_empty(), "{:?}", errors(&lines));
        let config = game.read("configs/resources.toml");
        assert!(config.contains("folders = [\"{game}_custom\"]"), "{config}");

        // Switched off, and with a wrong name that the console tells of.
        game.write("configs/resources.toml", "folders = [\"../x\"]");
        let mut server = game.start();
        server.wait("resources.toml: \"../x\" is not the name of a folder");
        server.wait("models/mine/gun.mdl");
        server.stop();
    }
}

#[test]
fn a_declared_setting_writes_its_file_with_the_description() {
    let Some(game) = Game::new_or_skip("c1") else {
        return;
    };
    game.plugin(
        "p",
        "local c = hl.config{
           rounds = { default = 3, min = 1, max = 10, help = 'How many rounds.' },
           speed = { default = 1.5 },
           who = { default = 'all', choices = { 'all', 'ct' } },
           guns = { default = { 'ak47' } },
           price = { default = { ak47 = 2500 } },
         }
         hl.log(c.rounds .. ' ' .. c.speed .. ' ' .. c.who .. ' ' .. c.guns[1] .. ' ' .. c.price.ak47)",
    );
    let mut server = game.start();
    server.wait("script p: 3 1.5 all ak47 2500");
    server.stop();
    let text = game.read("configs/plugins/p.toml");
    for part in [
        "# How many rounds.\n# a whole number, from 1, up to 10; default 3\nrounds = 3\n",
        "speed = 1.5\n",
        "who = \"all\"\n",
        "guns = [\"ak47\"]\n",
        "price = { \"ak47\" = 2500 }\n",
    ] {
        assert!(text.contains(part), "{part:?} not in {text}");
    }
}

#[test]
fn a_value_outside_the_limits_gives_the_default_and_a_log() {
    let Some(game) = Game::new_or_skip("c2") else {
        return;
    };
    game.write(
        "configs/plugins/p.toml",
        "# mine\nrounds = 99\nwho = \"nobody\"\non = 1\ntypo = 2\n",
    );
    game.plugin(
        "p",
        "local c = hl.config{
           rounds = { default = 3, min = 1, max = 10 },
           who = { default = 'all', choices = { 'all', 'ct' } },
           on = { default = true },
         }
         hl.log(c.rounds .. ' ' .. c.who .. ' ' .. tostring(c.on))",
    );
    let mut server = game.start();
    server.wait("script p: 3 all true");
    let lines = server.stop();
    for part in [
        "configs/plugins/p.toml:2: rounds must be a whole number, from 1, up to 10",
        "configs/plugins/p.toml:3: who must be a string, one of \"all\", \"ct\"",
        "configs/plugins/p.toml:4: on must be true or false",
        "configs/plugins/p.toml:5: there is no setting typo",
    ] {
        assert_eq!(count(&lines, part), 1, "{part}: {lines:?}");
    }
}

#[test]
fn the_map_file_beats_the_prefix_file_beats_the_plugin_file() {
    let Some(game) = Game::new_or_skip("c3") else {
        return;
    };
    game.write("configs/plugins/p.toml", "a = 2\nb = 2\nc = 2\n");
    game.write("configs/maps/prefix_de.toml", "[p]\nb = 3\nc = 3\n");
    game.write(
        "configs/maps/de_dust2.toml",
        "[p]\nc = 4\n[cvars]\nmp_friendlyfire = 1\n",
    );
    game.write(
        "configs/cvars.toml",
        "mp_friendlyfire = 0\nmp_timelimit = 17\n",
    );
    game.plugin(
        "p",
        "local c = hl.config{ a = {default=1}, b = {default=1}, c = {default=1}, d = {default=1} }
         hl.log(c.a .. c.b .. c.c .. c.d)",
    );
    let mut server = game.start();
    server.wait("script p: 2341");
    server.run();
    server.console("mp_friendlyfire");
    server.wait("\"mp_friendlyfire\" is \"1\"");
    server.console("mp_timelimit");
    server.wait("\"mp_timelimit\" is \"17\"");
    server.stop();
}

#[test]
fn reload_configs_applies_new_values_and_tells_the_plugin() {
    let Some(game) = Game::new_or_skip("c4") else {
        return;
    };
    game.write("configs/plugins/p.toml", "a = 2\n");
    game.plugin(
        "p",
        "local c = hl.config{ a = { default = 1 } }
         hl.on_config_changed(function(key, new, old)
           hl.log(key .. ' from ' .. old .. ' to ' .. new .. ', table has ' .. c.a)
         end)
         hl.on_map_start(function() hl.log('up') end)",
    );
    let mut server = game.start();
    server.wait("script p: up");
    game.write("configs/plugins/p.toml", "a = 7\n");
    server.console("th reload configs");
    server.wait("a from 2 to 7, table has 7");
    server.stop();
}

#[test]
fn a_broken_file_keeps_the_last_good_values() {
    let Some(game) = Game::new_or_skip("c5") else {
        return;
    };
    game.write("configs/plugins/p.toml", "a = 2\n");
    game.plugin(
        "p",
        "local c = hl.config{ a = { default = 1 } }
         hl.on_command('x', function() end)
         hl.on_config_changed(function() hl.log('changed') end)
         hl.on_map_start(function() hl.timer(0.2, function() hl.log('a is ' .. c.a) end, true) end)",
    );
    let mut server = game.start();
    server.wait("a is 2");
    game.write("configs/plugins/p.toml", "a = 3\nb = = 1\n");
    server.console("th reload configs");
    server.wait("configs/plugins/p.toml: line 2:");
    server.wait("a is 2");
    let lines = server.stop();
    assert_eq!(count(&lines, "changed"), 0, "{lines:?}");
}

#[test]
fn deathmatch_starts_from_the_addon_folder() {
    let Some(game) = Game::new_or_skip("deathmatch") else {
        return;
    };
    if play::game_with_bots("deathmatch_starts_from_the_addon_folder").is_none() {
        return;
    }
    game.plugin(
        "deathmatch",
        include_str!("../../../plugins/scripts/mods/deathmatch/deathmatch.lua"),
    );
    game.plugin(
        "probe",
        "hl.on_post_player_killed(function() hl.log('a death') end)
         hl.on_post_player_spawn(function(p)
           hl.timer(0.5, function()
             if hl.get(p, 'deadflag') == 0 then hl.log('spawned ' .. p) end
           end)
         end)",
    );
    game.write("configs/plugins/deathmatch.toml", "delay = 0.5\n");
    let mut server = game.start();
    server.run();
    server.server.add_bots(3, 3);
    server.server.run_until(60, |_, lines, _| {
        let death = lines.iter().position(|(_, l)| l.contains("a death"));
        death.is_some_and(|at| count(&lines[at..], "script probe: spawned") > 0)
    });
    let lines = server.stop();
    let death = lines.iter().position(|(_, l)| l.contains("a death"));
    let death = death.unwrap_or_else(|| panic!("no death: {lines:?}"));
    assert!(
        count(&lines[death..], "script probe: spawned") > 0,
        "{lines:?}"
    );
}

// Rights, commands and server settings.

/// The errors of a run, without the lines about a slow frame of a debug build.
fn failures(lines: &[(bool, String)]) -> Vec<&String> {
    let mut found = errors(lines);
    found.retain(|l| !common::slow_frame(l));
    found
}

impl Running {
    /// A client that entered the game, with this name and the rest of its userinfo. Every
    /// wait pumps it from now on.
    fn join(&mut self, name: &str, rest: &str) -> usize {
        let mut client = self.server.client_with(&format!("\\name\\{name}{rest}"));
        client.join();
        self.clients.push(client);
        self.run();
        let at = self.clients.len() - 1;
        self.clients[at].heard.clear();
        at
    }

    fn cmd(&mut self, client: usize, command: &str) {
        self.clients[client].send(command);
        self.run();
    }

    /// Waits until a message to this client holds `text`.
    fn expect(&mut self, client: usize, text: &str) {
        let clients = &mut self.clients;
        let found = self.server.run_until(20, |_, _, _| {
            clients.iter_mut().for_each(play::Client::pump);
            clients[client].has(text)
        });
        assert!(found, "client {client} never got {text:?}");
    }
}

/// Admins for the tests: every client is on loopback.
const ADMINS: &str = r#"
everyone = ["vote"]

[groups.moderator]
can = ["kick", "chat"]

[[admin]]
player_name = "Boss"
password = "secret"
group = "moderator"

[[admin]]
tag = "[x]"
password = "sha256:TAGHASH"
can = ["immunity"]

[[admin]]
player_name = "Root"
password = "secret"
can = ["kick", "ignore_immunity", "config", "cvar"]

[[admin]]
ip = "127.0.0.0/8"
can = ["map"]

[[admin]]
ip = "10.0.0.0/8"
can = ["ban"]
"#;

fn admins(game: &Game, text: &str) {
    let hash = "179fa433f669f9ad3350a2a7645e5bb124acd6e8bc28d5ad39be4b2e23be461b";
    game.write("configs/admins.toml", &text.replace("TAGHASH", hash));
}

const PROBE: &str = r#"
hl.command{ name = "myrights", run = function(p)
  hl.log("rights of " .. p .. ": " .. table.concat(hl.rights(p), ","))
end }
"#;

#[test]
fn an_admin_has_the_rights_of_its_entries_and_groups() {
    let Some(game) = Game::new_or_skip("d1") else {
        return;
    };
    admins(&game, ADMINS);
    game.plugin("probe", PROBE);
    let mut server = game.start();
    server.wait("probe is loaded");
    let boss = server.join("Boss", "\\_pw\\secret");
    server.cmd(boss, "myrights");
    server.wait("rights of 1: chat,kick,map,vote");
    let tagged = server.join("[x]dan", "\\_pw\\tagpw");
    server.cmd(tagged, "myrights");
    server.wait("rights of 2: immunity,map,vote");
    let other = server.join("guest", "\\_pw\\secret");
    server.cmd(other, "myrights");
    server.wait("rights of 3: map,vote");
    let lines = server.stop();
    assert!(failures(&lines).is_empty(), "{lines:?}");
    assert_eq!(count(&lines, "secret"), 0, "a password was logged");
}

#[test]
fn a_protected_name_takes_its_password() {
    let Some(game) = Game::new_or_skip("d2") else {
        return;
    };
    admins(
        &game,
        &format!("{ADMINS}\n[[admin]]\nplayer_name = \"nopass\"\ncan = [\"rcon\"]\n"),
    );
    let mut server = game.start();
    server.wait("a name or a tag needs a password");
    server.run();
    let mut wrong = server.server.client_with("\\name\\Boss\\_pw\\guess");
    wrong.send("new");
    wrong.expect("This name is protected");
    let guest = server.join("guest", "");
    server.cmd(guest, "setinfo name Boss");
    server.expect(guest, "This name is protected");
    server.wait("Dropped ");
    let boss = server.join("Boss", "\\_pw\\secret");
    server.cmd(boss, "th who");
    server.expect(boss, "Boss chat,kick,map,vote");
    let lines = server.stop();
    assert_eq!(count(&lines, "guess"), 0, "a password was logged");
}

#[test]
fn a_command_without_its_right_only_says_no_access() {
    let Some(game) = Game::new_or_skip("d3") else {
        return;
    };
    admins(&game, ADMINS);
    game.plugin(
        "punish",
        r#"hl.command{ name = "punish", right = "kick", run = function(p) hl.log("punished by " .. p) end }"#,
    );
    let mut server = game.start();
    server.wait("punish is loaded");
    let guest = server.join("guest", "");
    server.cmd(guest, "punish");
    server.expect(guest, "You have no access");
    server.cmd(guest, "say /punish");
    server.expect(guest, "You have no access");
    let boss = server.join("Boss", "\\_pw\\secret");
    server.cmd(boss, "punish");
    server.wait("punished by 2");
    server.console("punish");
    server.wait("punished by 0");
    let lines = server.stop();
    assert_eq!(count(&lines, "punished by"), 2, "{lines:?}");
}

const SLAP: &str = r#"
hl.command{ name = "pick", right = "kick", args_min = 1, usage = "<target>", run = function(p, args)
  local found, why = hl.find_target(p, args[1], { multiple = args[2] == "many" })
  if not found then hl.log("nobody: " .. why) return end
  local names = {}
  for i, player in ipairs(found) do names[i] = tostring(player) end
  hl.log("picked " .. table.concat(names, " "))
end }
"#;

#[test]
fn immunity_holds_unless_the_admin_may_ignore_it() {
    let Some(game) = Game::new_or_skip("d4") else {
        return;
    };
    admins(&game, ADMINS);
    game.plugin("slap", SLAP);
    let mut server = game.start();
    server.wait("slap is loaded");
    let _immune = server.join("[x]dan", "\\_pw\\tagpw");
    let boss = server.join("Boss", "\\_pw\\secret");
    server.cmd(boss, "pick dan");
    server.expect(boss, "[x]dan has immunity.");
    server.wait("nobody: [x]dan has immunity.");
    let root = server.join("Root", "\\_pw\\secret");
    server.cmd(root, "pick dan");
    server.wait("picked 1");
    server.console("pick dan");
    server.wait("picked 1");
    server.stop();
}

#[test]
fn commands_toml_and_admins_apply_at_reload_configs() {
    let Some(game) = Game::new_or_skip("d5") else {
        return;
    };
    admins(&game, ADMINS);
    game.plugin(
        "punish",
        r#"hl.command{ name = "punish", right = "ban", run = function(p) hl.log("punished by " .. p) end }"#,
    );
    let mut server = game.start();
    server.wait("punish is loaded");
    let boss = server.join("Boss", "\\_pw\\secret");
    server.cmd(boss, "punish");
    server.expect(boss, "You have no access");
    game.write("configs/commands.toml", "punish = \"chat\"\n");
    server.console("th reload configs");
    server.wait("the configs are read again");
    server.cmd(boss, "punish");
    server.wait("punished by 1");
    // A broken admins.toml gives nobody a right, whatever it held before.
    game.write("configs/admins.toml", "[[admin]\n");
    server.console("th reload configs");
    server.wait("nobody has rights");
    server.wait("the configs are read again");
    server.cmd(boss, "punish");
    server.expect(boss, "You have no access");
    server.stop();
}

#[test]
fn a_source_takes_the_place_of_the_file_and_gives_it_back() {
    let Some(game) = Game::new_or_skip("d6") else {
        return;
    };
    admins(&game, ADMINS);
    game.plugin("probe", PROBE);
    game.plugin(
        "source",
        r#"hl.command{ name = "db", run = function(p, args)
             if args[1] == "down" then hl.set_admin_source(nil) else
               hl.set_admin_source({ { ip = "127.0.0.1", can = { "slay" } },
                                     { player_name = "x", can = { "rcon" } } })
             end
             hl.log("source " .. args[1])
           end }"#,
    );
    let mut server = game.start();
    server.wait("source is loaded");
    let guest = server.join("guest", "");
    server.console("db up");
    server.wait("source up");
    server.cmd(guest, "myrights");
    server.wait("rights of 1: slay,vote");
    server.console("db down");
    server.wait("source down");
    server.cmd(guest, "myrights");
    server.wait("rights of 1: map,vote");
    server.console("db up");
    server.wait("source up");
    server.console("th unload source");
    server.wait("source is unloaded");
    server.cmd(guest, "myrights");
    server.wait("rights of 1: map,vote");
    server.stop();
}

#[test]
fn a_script_reads_adds_and_removes_rights_and_lists_admins() {
    let Some(game) = Game::new_or_skip("d7") else {
        return;
    };
    admins(&game, ADMINS);
    game.plugin("probe", PROBE);
    game.plugin(
        "editor",
        r#"hl.command{ name = "edit", places = { "console" }, run = function(p)
             hl.add_right(p, "slay")
             hl.remove_right(p, "map")
             hl.log("slay " .. tostring(hl.has_right(p, "slay")) .. " map " .. tostring(hl.has_right(p, "map")))
             local before = #hl.admins()
             hl.add_admin{ ip = "127.0.0.1", can = { "cvar" } }
             local list = hl.admins()
             for _, a in ipairs(list) do assert(type(a.password) == "boolean") end
             hl.log("admins " .. before .. " " .. #list .. " cvar " .. tostring(hl.has_right(p, "cvar")))
             hl.clear_admins()
             hl.log("after " .. #hl.admins())
           end }"#,
    );
    let mut server = game.start();
    server.wait("probe is loaded");
    let guest = server.join("guest", "");
    server.cmd(guest, "edit");
    server.wait("slay true map false");
    server.wait("admins 5 6 cvar true");
    server.wait("after 5");
    server.cmd(guest, "myrights");
    server.wait("rights of 1: slay,vote");
    server.console("th admins");
    server.wait("127.0.0.0/8 - map");
    server.run();
    let lines = server.stop();
    assert!(failures(&lines).is_empty(), "{lines:?}");
    assert_eq!(count(&lines, "secret"), 0, "a password was shown");
}

#[test]
fn a_command_gets_the_player_and_each_argument() {
    let Some(game) = Game::new_or_skip("e1") else {
        return;
    };
    game.plugin(
        "echoes",
        r#"local function run(p, args, text) hl.log("run " .. p .. " [" .. table.concat(args, "|") .. "]") return true end
           hl.command{ name = "shout", run = run }
           hl.command{ name = "timeleft", plain = true, places = { "chat" }, run = run }
           hl.command{ name = "srv", places = { "server" }, run = run }
           assert(not pcall(hl.command, { name = "shout", run = run }))
           assert(not pcall(hl.command, { name = "say", run = run }))"#,
    );
    game.plugin(
        "other",
        r#"local ok, why = pcall(hl.command, { name = "Shout", run = function() end })
           hl.log("second " .. tostring(ok) .. " " .. why)"#,
    );
    let mut server = game.start();
    server.wait("echoes is loaded");
    server.wait("the plugin echoes has shout");
    let guest = server.join("guest", "");
    server.cmd(guest, "SHOUT one \"two words\" three");
    server.wait("run 1 [one|two words|three]");
    server.cmd(guest, "say \"/shout a \"b c\"\"");
    server.wait("run 1 [a|b c]");
    server.cmd(guest, "say_team !shout team");
    server.wait("run 1 [team]");
    server.cmd(guest, "say timeleft");
    server.wait("run 1 []");
    // Not plain, and not a place of the command: chat and nothing else.
    server.cmd(guest, "say shout no");
    server.cmd(guest, "timeleft");
    server.cmd(guest, "srv x");
    server.console("shout STEAM_0:1:5 \"x y\"");
    server.wait("run 0 [STEAM_0:1:5|x y]");
    server.console("srv x");
    server.wait("run 0 [x]");
    // The list names the server commands of the plugins.
    server.console("cmdlist srv");
    server.wait("1 Commands for [srv]");
    let lines = server.stop();
    assert_eq!(count(&lines, "script echoes: run"), 6, "{lines:?}");
}

#[test]
fn a_target_is_one_player_or_nobody() {
    let Some(game) = Game::new_or_skip("e2") else {
        return;
    };
    admins(&game, ADMINS);
    game.plugin("slap", SLAP);
    let mut server = game.start();
    server.wait("slap is loaded");
    let boss = server.join("Boss", "\\_pw\\secret");
    let _anna = server.join("Anna", "");
    let _ann = server.join("Ann", "");
    let _hanna = server.join("Hanna", "");
    for (target, said) in [
        ("han", "picked 4"),
        ("ann", "picked 3"),
        ("#2", "picked 2"),
        (
            "nn",
            "nobody: More than one player matches: #2 Anna, #3 Ann, #4 Hanna",
        ),
        ("zed", "nobody: No player matches."),
        ("@all", "nobody: Name one player."),
        ("STEAM_0:1:7", "nobody: No player matches."),
    ] {
        server.cmd(boss, &format!("pick {target}"));
        server.wait(said);
    }
    server.expect(boss, "More than one player matches");
    server.cmd(boss, "pick");
    server.expect(boss, "Usage: pick <target>");
    server.stop();
}

#[test]
fn a_group_target_reaches_all_but_the_immune() {
    if play::game_with_bots("e3").is_none() {
        return;
    }
    let Some(game) = Game::new_or_skip("e3") else {
        return;
    };
    admins(&game, ADMINS);
    game.plugin("slap", SLAP);
    let mut server = game.start();
    server.wait("slap is loaded");
    server.run();
    server.server.add_bots(1, 1);
    // On a busy computer the bots join later: the players after them need slots 3 and 4.
    let both = server.server.run_until(20, |server, lines, ticks| {
        if ticks % 10 == 0 {
            server.console("pick @all many");
        }
        lines.iter().any(|(_, l)| l.contains("picked 1 2"))
    });
    assert!(both, "the bots did not join: {:#?}", server.stop());
    let boss = server.join("Boss", "\\_pw\\secret");
    let _immune = server.join("[x]dan", "\\_pw\\tagpw");
    for (target, said) in [
        ("@all many", "picked 1 2 3"),
        ("@ct many", "picked "),
        ("@t many", "picked "),
        ("@dead many", "picked "),
        ("@me many", "picked 3"),
    ] {
        server.cmd(boss, &format!("pick {target}"));
        server.wait(said);
    }
    server.console("pick @all many");
    server.wait("picked 1 2 3 4");
    server.stop();
}

#[test]
fn help_lists_the_commands_a_player_may_use_by_page() {
    let Some(game) = Game::new_or_skip("e4") else {
        return;
    };
    game.plugin(
        "many",
        r#"for i = 1, 10 do
             hl.command{ name = "open" .. i, help = "number " .. i, run = function() end }
           end
           hl.command{ name = "locked", right = "rcon", run = function() end }"#,
    );
    let mut server = game.start();
    server.wait("many is loaded");
    let guest = server.join("guest", "");
    server.cmd(guest, "th help");
    server.expect(guest, "commands, page 1 of 2");
    server.cmd(guest, "th help 2");
    server.expect(guest, "open9  - number 9");
    assert!(!server.clients[guest].has("locked"));
    server.cmd(guest, "th plugins");
    server.expect(guest, "You have no access");
    server.console("th help 2");
    server.wait("commands, page 2 of 2");
    server.stop();
}

#[test]
fn a_script_runs_commands_and_text_cannot_start_a_second() {
    let Some(game) = Game::new_or_skip("e5") else {
        return;
    };
    game.plugin(
        "runner",
        r#"hl.command{ name = "go", places = { "server" }, run = function()
             hl.server_command("echo", "from", "the script")
             for _, bad in ipairs({ "a;quit", "a\"b", "a\nquit" }) do
               assert(not pcall(hl.server_command, "echo", bad))
               assert(not pcall(hl.client_command, 1, "echo", bad))
               assert(not pcall(hl.fake_command, 1, "echo", bad))
             end
             assert(not pcall(hl.server_command, "echo;quit"))
             hl.client_command(1, "cl_forwardspeed", 400)
             hl.log("queued " .. tostring(hl.fake_command(1, "typed", "a b")))
           end }
           hl.command{ name = "typed", run = function(p, args) hl.log("typed by " .. p .. " " .. args[1]) end }"#,
    );
    let mut server = game.start();
    server.wait("runner is loaded");
    let guest = server.join("guest", "");
    server.console("go");
    server.wait("queued true");
    server.wait("typed by 1 a b");
    server.expect(guest, "cl_forwardspeed \"400\"");
    let lines = server.stop();
    assert!(failures(&lines).is_empty(), "{lines:?}");
    assert!(count(&lines, "the script") > 0, "{lines:?}");
}

const ZOMBIE: &str = r#"
local hp = hl.cvar{ name = "zm_hp", default = 100, min = 1, max = 500, help = "health" }
local word = hl.cvar{ name = "zm_word", default = "brains" }
hl.cvar{ name = "zm_key", default = "k", protected = true }
hl.add_cvar_listener("zm_hp", function(name, old, new) hl.log("changed " .. name .. " " .. old .. " " .. new) end)
hl.command{ name = "show", places = { "server" }, run = function()
  hl.log("hp " .. hp:number() .. " " .. hp:get() .. " " .. tostring(hp:bool()) .. " " .. word:get())
  hl.log("by name " .. hl.cvar_number("zm_hp") .. " " .. hl.get_cvar("zm_word") .. " " .. tostring(hl.get_cvar("zm_none")))
end }
hl.command{ name = "put", places = { "server" }, run = function(_, args)
  hp:set(tonumber(args[1])) hl.set_cvar("zm_word", args[2]) hl.set_cvar("zm_hp", tonumber(args[1]))
end }
"#;

#[test]
fn a_value_outside_the_limits_is_held_at_the_limit() {
    let Some(game) = Game::new_or_skip("g1") else {
        return;
    };
    game.plugin("zombie", ZOMBIE);
    let mut server = game.start();
    server.wait("zombie is loaded");
    server.console("zm_hp 9999");
    server.console("show");
    server.wait("hp 500 500 true brains");
    server.console("zm_hp -3");
    server.console("show");
    server.wait("hp 1 1 true brains");
    // The value stays over a reload of the plugin.
    server.console("zm_hp 42");
    server.console("th reload zombie");
    server.wait("zombie is reloaded");
    server.console("show");
    server.wait("hp 42 42 true brains");
    server.stop();
}

#[test]
fn scripts_read_and_write_cvars_and_listeners_hear_it() {
    let Some(game) = Game::new_or_skip("g2") else {
        return;
    };
    game.plugin("zombie", ZOMBIE);
    let mut server = game.start();
    server.wait("zombie is loaded");
    server.console("put 250 flesh");
    server.wait("changed zm_hp 100 250");
    server.console("show");
    server.wait("hp 250 250 true flesh");
    server.wait("by name 250 flesh nil");
    let lines = server.stop();
    assert!(failures(&lines).is_empty(), "{lines:?}");
}

/// The id of the last question about the cvar `name` in `data`.
fn question(data: &[u8], name: &str) -> Option<i32> {
    let mut tail = name.as_bytes().to_vec();
    tail.push(0);
    let at = data.windows(tail.len()).rposition(|w| w == tail)?;
    let head = data.get(at.checked_sub(5)?..at)?;
    (head[0] == 58).then(|| i32::from_le_bytes([head[1], head[2], head[3], head[4]]))
}

#[test]
fn a_client_answers_a_cvar_question_or_leaves() {
    let Some(game) = Game::new_or_skip("g3") else {
        return;
    };
    game.plugin(
        "asker",
        r#"hl.command{ name = "ask", places = { "server" }, run = function()
             hl.log("asked " .. tostring(hl.query_cvar(1, "cl_lw", function(p, name, value)
               hl.log("answer " .. p .. " " .. name .. " " .. tostring(value))
             end)))
           end }"#,
    );
    let mut server = game.start();
    server.wait("asker is loaded");
    let guest = server.join("guest", "");
    server.console("ask");
    server.wait("asked true");
    server.run();
    let id = question(&server.clients[guest].heard, "cl_lw").expect("a question");
    // An answer to nothing that was asked is dropped.
    server.clients[guest].answer_cvar(id + 7, "cl_lw", "9");
    server.clients[guest].answer_cvar(id, "cl_lw", "1");
    server.wait("answer 1 cl_lw 1");
    server.clients[guest].answer_cvar(id, "cl_lw", "2");
    server.console("ask");
    server.wait("asked true");
    server.cmd(guest, "dropclient");
    server.wait("answer 1 cl_lw nil");
    let lines = server.stop();
    assert_eq!(count(&lines, "answer 1"), 2, "{lines:?}");
}

#[test]
fn th_cvars_lists_a_plugins_settings_and_limits() {
    let Some(game) = Game::new_or_skip("g4") else {
        return;
    };
    admins(&game, ADMINS);
    game.plugin("zombie", ZOMBIE);
    let mut server = game.start();
    server.wait("zombie is loaded");
    server.console("th cvars zombie");
    server.wait("zm_hp = \"100\" (default \"100\", min 1, max 500)  - health");
    server.wait("zm_key = \"***\"");
    let root = server.join("Root", "\\_pw\\secret");
    server.cmd(root, "th cvars zombie");
    server.expect(root, "zm_word = \"brains\"");
    server.cmd(root, "th who");
    server.expect(root, "#1 Root config,cvar,ignore_immunity,kick,map,vote");
    let guest = server.join("guest", "");
    server.cmd(guest, "th cvars zombie");
    server.expect(guest, "You have no access");
    server.stop();
}

#[test]
fn the_example_of_the_guide_runs() {
    let Some(game) = Game::new_or_skip("e1-guide") else {
        return;
    };
    let guide = play::guide();
    let (_, rest) = guide
        .split_once("<!-- plugin example -->\n~~~lua\n")
        .expect("it");
    let (source, _) = rest.split_once("\n~~~").expect("its end");
    game.plugin("heal", source);
    let mut server = game.start();
    server.wait("heal is loaded");
    server.console("zm_heal nobody");
    server.wait("No player matches.");
    let lines = server.stop();
    assert!(failures(&lines).is_empty(), "{lines:?}");
}

// Players, time, menus, texts and languages.

#[test]
fn the_players_example_of_the_guide_runs() {
    let Some(game) = Game::new_or_skip("n1-guide") else {
        return;
    };
    let guide = play::guide();
    let block = |marker: &str| {
        let (_, rest) = guide.split_once(marker).expect("it");
        let (_, rest) = rest.split_once('\n').expect("the fence");
        let (source, _) = rest
            .split_once("\n~~~")
            .or_else(|| rest.split_once("\n```"))
            .expect("its end");
        source.to_string()
    };
    game.plugin("tools", &block("<!-- players example -->\n"));
    game.write(
        "scripting/tools/lang/en.toml",
        &block("<!-- players phrases -->\n"),
    );
    let mut t = game.start();
    t.wait("tools is loaded");
    let player = t.join("jan", "");
    t.console("who_is_here");
    t.wait("Players here: 1");
    t.cmd(player, "say /who_is_here");
    t.expect(player, "Players here: 1");
    done(t);
}

/// A game with one plugin, started, with the clients `names` and `bots`
/// Counter-Terrorist bots that are alive. A test client sends no movement, so the game
/// gives it no body: who has to be alive is a bot.
fn game_with_players(
    test: &str,
    source: &str,
    names: &[&str],
    bots: usize,
) -> Option<(Game, Running)> {
    if bots > 0 {
        play::game_with_bots(test)?;
    }
    let Some(game) = Game::new_or_skip(test) else {
        eprintln!("skipped {test}: no game folder");
        return None;
    };
    game.plugin("probe", source);
    let running = players_in(&game, names, bots);
    Some((game, running))
}

fn players_in(game: &Game, names: &[&str], bots: usize) -> Running {
    let mut t = game.start();
    t.wait("probe is loaded");
    for name in names {
        t.join(name, "");
    }
    if bots > 0 {
        t.server.add_bots(bots, 0);
        let want = format!("ready {bots}");
        for tries in 0.. {
            assert!(tries < 60, "the bots did not spawn");
            t.run();
            t.console("ready");
            if t.wait("ready ").contains(&want) {
                break;
            }
        }
    }
    t
}

fn done(t: Running) -> Vec<(bool, String)> {
    let lines = t.stop();
    assert!(failures(&lines).is_empty(), "{:#?}", failures(&lines));
    lines
}

/// `run(name, fn)` is a server console command of the probe.
const RUN: &str = r##"
local function run(name, fn)
  hl.command{ name = name, places = { "server" }, run = function(_, args) fn(args) end }
end
local function say(...)
  local out = {}
  for i = 1, select("#", ...) do out[#out + 1] = tostring((select(i, ...))) end
  hl.server_print(table.concat(out, " "))
end
run("ready", function() say("ready", #hl.players{ bot = true, alive = true }) end)
local function bot() return hl.players{ bot = true }[1] end
"##;

#[test]
fn a_list_holds_exactly_the_matching_players() {
    let source = RUN.to_string()
        + r#"
run("list", function()
  local function names(f)
    local out = {}
    for _, p in ipairs(hl.players(f)) do out[#out + 1] = hl.player_info(p).name end
    return table.concat(out, ",")
  end
  say("all=" .. names())
  say("ct=" .. names{ team = "ct" } .. " t=" .. names{ team = "t" })
  say("part=" .. names{ part = "LFA" } .. " alive=" .. #hl.players{ alive = true, bot = true })
  say("dead=" .. names{ alive = false })
end)
"#;
    let Some((_game, mut t)) = game_with_players("i1", &source, &["alfa", "bravo"], 1) else {
        return;
    };
    t.console("list");
    t.wait("all=alfa,bravo,");
    // The clients have chosen no team.
    t.wait(" t=");
    t.wait("part=alfa alive=1");
    t.wait("dead=alfa,bravo");
    done(t);
}

#[test]
fn a_players_facts_are_told() {
    let source = RUN.to_string()
        + r#"
run("facts", function()
  local i = hl.player_info(1)
  local b = hl.player_info(bot())
  say(i.name, i.steam_id:sub(1, 4), i.ip, i.ping >= 0, i.time >= 0, i.state, i.team, i.alive)
  say("bot", b.bot, b.team, b.alive, b.steam_id)
  local aim = hl.aim(bot())
  say("aim", aim.entity ~= nil, aim.distance > 0)
  hl.set_user_info(1, "_tag", "x1")
  say("tag=" .. hl.user_info(1, "_tag"))
  say("none", hl.player_info(9))
end)
"#;
    let Some((_game, mut t)) = game_with_players("i2", &source, &["alfa"], 1) else {
        return;
    };
    t.console("facts");
    let line = t.wait("alfa ");
    assert!(
        line.contains("127.0.0.1 true true playing nil false"),
        "{line}"
    );
    t.wait("bot true ct true BOT");
    t.wait("aim true true");
    t.wait("tag=x1");
    t.wait("none nil");
    done(t);
}

#[test]
fn player_values_are_set_and_seen_at_once() {
    let source = RUN.to_string()
        + r#"
run("set", function()
  local b = bot()
  hl.set_health(b, 55)
  hl.set_armor(b, 40, true)
  hl.set_money(b, 1234)
  hl.set(b, "frags", 7)
  hl.set(b, "gravity", 0.5)
  hl.set(b, "takedamage", 0)
  hl.set_silent_steps(b, true)
  hl.set_hit_zones(0, b, 4)
  hl.set_listen(1, b, false)
end)
run("get", function()
  local b = bot()
  say("v", hl.get(b, "health"), hl.get(b, "armorvalue"), hl.get(b, "money"), hl.get(b, "frags"),
    hl.get(b, "gravity"), hl.get(b, "takedamage"))
  say("s", hl.silent_steps(b), hl.silent_steps(1), hl.hit_zones(1, b), hl.hit_zones(b, 1) > 255,
    hl.listens(1, b), hl.listens(b, 1))
end)
"#;
    let Some((_game, mut t)) = game_with_players("i3", &source, &["alfa"], 1) else {
        return;
    };
    t.clients[0].heard.clear();
    t.console("set");
    t.run();
    t.console("get");
    t.wait("v 55 40 1234 7 0.5 0");
    t.wait("s true false 4 true false nil");
    // The score reaches the scoreboard: ScoreInfo of player 2 with 7 frags.
    assert!(t.clients[0].heard.windows(3).any(|w| w == [2, 7, 0]));
    done(t);
}

#[test]
fn knives_and_the_maps_things_are_read_and_set() {
    let source = RUN.to_string()
        + r#"
local function knife() return hl.find_by_owner("weapon_knife", bot()) ~= nil end
run("knife", function() say("knife", knife(), hl.no_knives()) end)
run("items", function()
  say("items", hl.weapon_info("vest").id, hl.weapon_info(33).name, hl.weapon_info("weapon_m3").alias)
end)
run("strip", function()
  hl.set_no_knives(true)
  hl.strip_weapons(bot(), false)
  hl.give_item(bot(), "weapon_knife")
end)
run("things", function()
  local h = hl.find_entity(0, "classname", "hostage_entity")
  say("hostage", h)
  local a = hl.create_entity("armoury_entity")
  hl.set_thing(a, "item", 3)
  hl.set_thing(a, "count", 5)
  hl.plant_bomb(bot(), 0, 0, 0, 0, 0, 0)
  hl.timer(0.3, function()
    local t = hl.thing(a)
    say("armoury", t.item, t.count)
    local c4 = hl.find_entity(0, "classname", "grenade")
    local b = hl.thing(c4)
    hl.set_thing(c4, "explode_time", b.explode_time + 100)
    hl.set_thing(c4, "defuser", bot())
    hl.timer(0.3, function()
      local n = hl.thing(c4)
      say("bomb", math.floor(n.explode_time - b.explode_time + 0.5), n.defuser)
    end)
  end)
end)
"#;
    let Some((_game, mut t)) = game_with_players("i4", &source, &[], 1) else {
        return;
    };
    t.console("knife");
    t.wait("knife true false");
    t.console("items");
    t.wait("items 31 item_thighpack 12gauge");
    t.console("strip");
    t.run();
    t.console("knife");
    t.wait("knife false true");
    t.console("things");
    t.wait("armoury 3 5");
    t.wait("bomb 100 1");
    done(t);
}

#[test]
fn a_stopped_purchase_keeps_the_money() {
    let source = RUN.to_string()
        + r#"
local tried = 0
local function no() tried = tried + 1 return hl.BLOCK end
hl.on_buy_weapon_by_weapon_id(function() tried = tried + 1 return hl.BLOCK, 0 end)
hl.on_buy_item(no)
hl.on_buy_gun_ammo(function() return hl.BLOCK, false end)
run("rich", function()
  hl.set_cvar("mp_startmoney", 16000)
end)
run("got", function()
  local b = bot()
  say("got", tried > 0, hl.get(b, "money"), hl.get(b, "armorvalue"))
end)
"#;
    if play::game_with_bots("i5").is_none() {
        return;
    }
    let Some(game) = Game::new_or_skip("i5") else {
        return;
    };
    game.plugin("probe", &source);
    let mut t = game.start();
    t.wait("probe is loaded");
    t.console("rich");
    let mut t = {
        t.server.add_bots(1, 0);
        t
    };
    for _ in 0..20 {
        t.run();
    }
    t.console("got");
    t.wait("got true 16000 0");
    done(t);
}

#[test]
fn punishments_act_and_are_logged() {
    let source = RUN.to_string()
        + r#"
run("slap", function() hl.slap(bot(), 5) end)
run("after", function() say("health", hl.get(bot(), "health")) end)
run("slay", function() hl.slay(bot()) end)
run("doban", function() hl.ban(2, { minutes = 5, reason = 'bad "one";quit', ip = true }) end)
run("dokick", function() hl.kick(1, "enough") end)
"#;
    let Some((_game, mut t)) = game_with_players("i6", &source, &["alfa", "bravo"], 1) else {
        return;
    };
    t.console("log on");
    t.console("slap");
    t.wait("slap with 5 damage \"");
    t.run();
    t.console("after");
    t.wait("health 95");
    t.console("slay");
    t.wait("slay \"");
    t.run();
    t.console("after");
    t.wait("health 0");
    // The kick comes first: a ban of an address drops everyone who has it.
    t.console("dokick");
    t.wait("Kick: \"Console<0><Console><>\" kick \"alfa<");
    t.expect(0, "Kicked: enough");
    t.console("doban");
    t.wait("ban and kick \"bravo<");
    t.expect(1, "Banned: bad  one  quit");
    t.console("listip");
    t.wait("127.0.0.1");
    done(t);
}

#[test]
fn named_timers_run_that_often_and_are_found_changed_and_stopped() {
    let source = RUN.to_string()
        + r#"
local n, m, e = 0, 0, 0
run("go", function()
  hl.every{ name = "three", delay = 0.1, count = 3, run = function() n = n + 1 end }
  hl.every{ name = "slow", delay = 60, run = function() m = m + 1 end }
  hl.every{ name = "end", delay = 3600, before_map_end = true, run = function() e = e + 1 end }
  say("found", hl.find_timer("slow") ~= nil, hl.find_timer("other"))
  say("changed", hl.change_timer("slow", 0.1))
end)
run("so", function()
  say("counts", n, m > 1, e)
  say("stopped", hl.stop_timer("slow"), hl.find_timer("slow"), hl.find_timer("three"))
end)
"#;
    let Some((_game, mut t)) = game_with_players("l1", &source, &[], 0) else {
        return;
    };
    t.console("mp_timelimit 30");
    t.console("go");
    t.wait("found true nil");
    t.wait("changed 1");
    for _ in 0..12 {
        t.run();
    }
    t.console("so");
    t.wait("counts 3 true 1");
    t.wait("stopped 1 nil nil");
    done(t);
}

#[test]
fn a_players_timer_stops_when_they_leave() {
    let source = RUN.to_string()
        + r#"
local n = 0
run("go", function() hl.every{ name = "mine", delay = 0.1, player = 1, run = function() n = n + 1 end } end)
local at
run("mark", function() at = n say("ran", n > 0) end)
run("so", function() say("after", n - at, hl.find_timer("mine")) end)
run("drop", function() hl.kick(1) end)
"#;
    let Some((_game, mut t)) = game_with_players("l2", &source, &["alfa"], 0) else {
        return;
    };
    t.console("go");
    t.run();
    t.run();
    t.console("drop");
    t.run();
    t.console("mark");
    t.wait("ran true");
    t.run();
    t.run();
    t.console("so");
    t.wait("after 0 nil");
    done(t);
}

#[test]
fn dates_and_the_time_left_are_the_servers() {
    let source = RUN.to_string()
        + r#"
run("when", function()
  local t = hl.mktime{ year = 2030, month = 3, day = 4, hour = 5, min = 6, sec = 7 }
  say(hl.date("%Y-%m-%d %H:%M:%S", t))
  say("back", hl.parse_time("04.03.2030 05:06:07", "%d.%m.%Y %H:%M:%S") - t)
  say("now", hl.clock() > 1.7e9, #hl.date())
  local left = hl.time_left()
  say("left", left > 1700 and left <= 1800)
  say(hl.time_length(3725))
end)
"#;
    let Some((_game, mut t)) = game_with_players("l3", &source, &[], 0) else {
        return;
    };
    t.console("mp_timelimit 30");
    t.console("when");
    t.wait("2030-03-04 05:06:07");
    t.wait("back 0");
    t.wait("now true 21");
    t.wait("left true");
    t.wait("1 hour 2 minutes 5 seconds");
    done(t);
}

const MENU: &str = r#"
local items = {}
for i = 1, 25 do items[i] = { text = "item" .. i, data = "d" .. i } end
local menu = hl.menu{ title = "Pick", items = items,
  on_select = function(p, item, index) say("chose", p, item.data, index) end,
  on_close = function(p, why) say("closed", p, why) end }
run("show", function(a) menu:show(1, tonumber(a[1])) end)
"#;

#[test]
fn a_long_menu_has_pages_and_gives_the_chosen_entry() {
    let source = RUN.to_string() + MENU;
    let Some((_game, mut t)) = game_with_players("f1", &source, &["alfa"], 0) else {
        return;
    };
    t.console("show");
    t.expect(0, "item7");
    assert!(!t.clients[0].has("item8"), "seven a page");
    assert!(t.clients[0].has("Next") && !t.clients[0].has("Back"));
    t.clients[0].heard.clear();
    t.cmd(0, "menuselect 9");
    t.expect(0, "item8");
    assert!(t.clients[0].has("Back"));
    t.cmd(0, "menuselect 2");
    t.wait("chose 1 d9 9");
    t.console("show");
    t.run();
    t.cmd(0, "menuselect 10");
    t.wait("closed 1 exit");
    let lines = done(t);
    assert_eq!(count(&lines, "closed 1"), 1);
}

#[test]
fn a_page_size_leaves_the_keys_that_turn_the_page() {
    let source = RUN.to_string()
        + r#"
run("show", function()
  local menu = hl.menu{ title = "Wide", page_size = 9, on_select = function(_, item) say("chose", item.text) end }
  for i = 1, 12 do menu:add{ text = "item" .. i } end
  menu:show(1)
end)
"#;
    let Some((_game, mut t)) = game_with_players("f1w", &source, &["alfa"], 0) else {
        return;
    };
    t.console("show");
    t.expect(0, "item7");
    assert!(!t.clients[0].has("item8"), "keys 8 and 9 turn the page");
    t.cmd(0, "menuselect 9");
    t.expect(0, "item8");
    t.cmd(0, "menuselect 1");
    t.wait("chose item8");
    done(t);
}

#[test]
fn entries_without_the_right_or_the_condition_are_grey_or_hidden() {
    let source = RUN.to_string()
        + r#"
run("show", function()
  hl.menu{ title = "Admin", items = {
      { text = "open" },
      { text = "secret", right = "ban" },
      { text = "gone", right = "ban", hide = true },
      { text = "never", enabled = function() return false end },
      { text = "last" },
    }, on_select = function(_, item) say("chose", item.text) end }:show(1)
end)
"#;
    let Some((_game, mut t)) = game_with_players("f2", &source, &["alfa"], 0) else {
        return;
    };
    t.console("show");
    t.expect(0, "\\d2. secret");
    assert!(t.clients[0].has("\\d3. never"));
    assert!(!t.clients[0].has("gone"));
    // A grey number does nothing; the next one still chooses.
    t.cmd(0, "menuselect 2");
    t.cmd(0, "menuselect 4");
    t.wait("chose last");
    let lines = done(t);
    assert_eq!(count(&lines, "chose"), 1);
}

#[test]
fn a_closed_menu_tells_the_script_once_why() {
    let source = RUN.to_string()
        + MENU
        + r#"
run("other", function() hl.show_menu(1, 1, -1, "other") end)
run("again", function() menu:show(1) menu:show(1) end)
run("theirs", function() menu:show(bot()) end)
run("die", function() hl.kill(bot()) end)
run("drop", function() hl.kick(bot()) end)
"#;
    let Some((_game, mut t)) = game_with_players("f3", &source, &["alfa"], 1) else {
        return;
    };
    t.console("again");
    t.wait("closed 1 replaced");
    t.console("other");
    t.wait("closed 1 replaced");
    t.console("show 1");
    t.wait("closed 1 timeout");
    t.console("theirs");
    t.run();
    t.console("die");
    t.wait("closed 2 dead");
    t.console("theirs");
    t.run();
    t.console("drop");
    t.wait("closed 2 left");
    let lines = done(t);
    assert_eq!(count(&lines, "closed 1"), 3);
    assert_eq!(count(&lines, "closed 2"), 2);
}

#[test]
fn a_choice_does_not_hit_who_took_the_listed_players_slot() {
    let source = RUN.to_string()
        + r#"
run("show", function()
  hl.player_menu{ title = "Kick", players = { name = "bravo" },
    on_select = function(_, target) say("hit", hl.player_info(target).name) end,
    on_close = function(_, why) say("closed", why) end }:show(1)
end)
run("drop", function() hl.kick(2) end)
"#;
    let Some((_game, mut t)) = game_with_players("f4", &source, &["alfa", "bravo"], 0) else {
        return;
    };
    t.console("show");
    t.expect(0, "bravo");
    t.console("drop");
    t.run();
    t.join("charlie", "");
    t.cmd(0, "menuselect 1");
    t.wait("closed gone");
    let lines = done(t);
    assert_eq!(count(&lines, "hit "), 0);
}

#[test]
fn every_kind_of_text_reaches_the_client() {
    let source = RUN.to_string()
        + r#"
run("texts", function()
  hl.chat_color(1, hl.TEAM .. "reddish " .. hl.GREEN .. "green", "red")
  hl.center_print(1, "middle")
  hl.reply(1, "in the console")
  hl.hud(1, "on the hud", { effect = 2, color = { 10, 20, 30 }, channel = 3 })
  hl.hud(1, "very big", { big = true })
  hl.motd(1, string.rep("window text ", 30) .. "the end", "Rules")
  hl.death_message(1, 1, true, "weapon_awp")
end)
"#;
    let Some((_game, mut t)) = game_with_players("m1", &source, &["alfa"], 0) else {
        return;
    };
    t.console("texts");
    for text in [
        "\x03reddish \x04green",
        "TERRORIST",
        "middle",
        "in the console",
        "on the hud",
        "very big",
        "the end",
        "Rules",
        "awp",
    ] {
        t.expect(0, text);
    }
    // TE_TEXTMESSAGE: channel 3, then x and y as fixed point, the effect and the color.
    let head = [23, 29, 3, 0, 224, 0, 0, 0, 0, 0, 0];
    let heard = &t.clients[0].heard;
    assert!(heard.windows(2).any(|w| w == &head[..2]), "no text message");
    assert!(heard.windows(4).any(|w| w == [2, 10, 20, 30]));
    done(t);
}

#[test]
fn named_hud_slots_of_two_plugins_do_not_erase_each_other() {
    let source = RUN.to_string()
        + r#"run("first", function() hl.hud(1, "from the first", { slot = "score" }) end)"#;
    let Some(game) = Game::new_or_skip("m2") else {
        return;
    };
    game.plugin("probe", &source);
    game.plugin(
        "other",
        &(r#"local function run(name, fn)
  hl.command{ name = name, places = { "server" }, run = function() fn() end }
end
"#
        .to_string()
            + r#"run("second", function() hl.hud(1, "from the second", { slot = "timer" }) end)"#),
    );
    let mut t = players_in(&game, &["alfa"], 0);
    let channel_of = |t: &Running, text: &str| {
        let heard = &t.clients[0].heard;
        let at = heard.windows(text.len()).position(|w| w == text.as_bytes());
        // svc_tempentity, TE_TEXTMESSAGE, channel
        let head = heard[..at.expect("the text")]
            .windows(2)
            .rposition(|w| w == [23, 29]);
        heard[head.expect("a text message") + 2]
    };
    t.console("first");
    t.expect(0, "from the first");
    t.console("second");
    t.expect(0, "from the second");
    assert_ne!(
        channel_of(&t, "from the first"),
        channel_of(&t, "from the second")
    );
    done(t);
}

#[test]
fn admin_activity_shows_the_name_as_the_owner_set() {
    let source =
        RUN.to_string() + r#"run("act", function() hl.show_activity(1, "kicked somebody") end)"#;
    for (mode, expect) in [
        ("name", Some("ADMIN alfa: kicked somebody")),
        ("anonymous", Some("ADMIN: kicked somebody")),
        ("off", None),
    ] {
        let Some(game) = Game::new_or_skip(&format!("m3-{mode}")) else {
            return;
        };
        game.plugin("probe", &source);
        game.write("configs/th.toml", &format!("show_activity = \"{mode}\"\n"));
        let mut t = players_in(&game, &["alfa"], 0);
        t.console("act");
        match expect {
            Some(text) => t.expect(0, text),
            None => {
                t.run();
                assert!(!t.clients[0].has("kicked somebody"));
            }
        }
        done(t);
    }
}

#[test]
fn a_polish_player_reads_polish_and_others_english() {
    let source = RUN.to_string()
        + r#"
run("hello", function()
  hl.say_t(0, "hello", "%s {1}")
  hl.say_t(0, "only_english")
end)
"#;
    let Some(game) = Game::new_or_skip("n1") else {
        return;
    };
    game.plugin("probe", &source);
    game.write(
        "scripting/probe/lang/en.toml",
        "hello = \"Hello {1}\"\nonly_english = \"Only in English\"\n",
    );
    game.write("scripting/probe/lang/pl.toml", "hello = \"Witaj {1}\"\n");
    let mut t = game.start();
    t.wait("probe is loaded");
    let pole = t.join("jan", "\\lang\\pl");
    let other = t.join("john", "");
    t.console("hello");
    // The argument is text, not a format.
    t.expect(pole, "Witaj %s {1}");
    t.expect(pole, "Only in English");
    t.expect(other, "Hello %s {1}");
    assert!(!t.clients[other].has("Witaj"));
    done(t);
}

#[test]
fn a_message_to_all_is_read_in_each_players_language() {
    let source = RUN.to_string()
        + r#"
hl.command{ name = "amx", right = "kick", run = function() end }
run("announce", function() hl.center_t(0, "round", { n = 3 }) end)
"#;
    let Some(game) = Game::new_or_skip("n2") else {
        return;
    };
    game.plugin("probe", &source);
    game.write("lang/en.toml", "round = \"Round {n}\"\n");
    game.write(
        "lang/de.toml",
        "round = \"Runde {n}\"\n\"th.no_access\" = \"Kein Zugriff.\"\n",
    );
    let mut t = game.start();
    t.wait("probe is loaded");
    let german = t.join("hans", "\\lang\\de");
    let other = t.join("john", "\\lang\\xx");
    t.console("announce");
    t.expect(german, "Runde 3");
    t.expect(other, "Round 3");
    // The server's own texts come from the shared folder too.
    t.cmd(german, "amx");
    t.expect(german, "Kein Zugriff.");
    done(t);
}

#[test]
fn a_listener_reads_changes_and_stops_a_message_by_name() {
    let source = RUN.to_string()
        + r#"
hl.on_message("SayText", function(m)
  -- The sender, the format, the name and the words.
  local text = m:get(4) or ""
  say("saytext", m.name, m.dest, m.player, m:type(1), m:type(2))
  if text:find("swap me") then m:set(4, (text:gsub("swap me", "swapped"))) end
  if text:find("hide me") then m:stop() end
end)
hl.on_message("SayText", { after = true }, function(m)
  say("after", (m:get(4) or ""), pcall(m.set, m, 2, "x"))
end)
local money = hl.on_message("Money", { player = 1 }, function(m) m:set(1, 1234) end)
run("cash", function() hl.send_message(1, "Money", { 800, 1 }) end)
run("off", function() say("off", money:stop(), money:stop()) end)
run("block", function(args) hl.block_message("Money", args[1])
  say("blocked", tostring(hl.message_blocked("Money"))) end)
run("ids", function()
  say("ids", hl.message_name(hl.message_id("Money")), hl.message_id("nope") == nil)
end)
"#;
    let Some((_game, mut t)) = game_with_players("h1", &source, &["alfa", "bravo"], 0) else {
        return;
    };
    t.cmd(0, "say swap me");
    t.expect(1, "swapped");
    t.pause();
    t.cmd(0, "say hide me");
    t.pause();
    t.cmd(0, "say plain words");
    t.expect(1, "plain words");
    assert!(!t.clients[1].has("hide me"));
    // The bytes of the Money message: 1234 or 800, then the flag.
    let changed: &[u8] = &[0xd2, 4, 0, 0, 1];
    let money: &[u8] = &[0x20, 3, 0, 0, 1];
    t.console("cash");
    t.expect_bytes(0, changed);
    t.clients[0].heard.clear();
    t.console("off");
    t.wait("off true false");
    t.console("cash");
    t.expect_bytes(0, money);
    t.clients[0].heard.clear();
    t.console("block once");
    t.wait("blocked once");
    t.console("cash");
    t.run();
    assert!(!heard(&t, money));
    t.console("cash");
    t.expect_bytes(0, money);
    t.clients[0].heard.clear();
    t.console("block always");
    t.console("cash");
    t.console("cash");
    t.run();
    assert!(!heard(&t, money));
    t.console("ids");
    t.wait("ids Money true");
    let lines = done(t);
    assert!(count(&lines, "saytext SayText one 1 byte string") >= 1);
    assert!(count(&lines, "after ") >= 1);
    assert!(count(&lines, "changes nothing") >= 1);
}

#[test]
fn a_listener_with_conditions_is_called_only_when_they_match() {
    let source = RUN.to_string()
        + r#"
local got = {}
local function count(name, opts)
  got[name] = 0
  hl.on_message("Money", opts, function() got[name] = got[name] + 1 end)
end
count("all", nil)
count("one", { player = 2 })
count("once", { once = true })
count("value", { where = { [1] = 5 } })
count("fn", { where = { [1] = function(v) return v > 5 end } })
count("alive", { alive = true })
count("dead", { dead = true })
count("nobots", { bots = false })
hl.on_message("ScoreInfo", { block = true, where = { [2] = 77 } })
run("go", function()
  hl.send_message(1, "Money", { 5, 0 })
  hl.send_message(2, "Money", { 6, 0 })
  say("got", got.all, got.one, got.once, got.value, got.fn, got.alive, got.dead, got.nobots)
end)
"#;
    let Some((_game, mut t)) = game_with_players("h2", &source, &["alfa", "bravo"], 0) else {
        return;
    };
    t.console("go");
    // The test clients never spawn: they are dead.
    t.wait("got 2 1 1 1 1 0 2 2");
    done(t);
}

#[test]
fn log_listeners_get_the_parts_and_may_stop_the_line() {
    let source = RUN.to_string()
        + r#"
hl.on_log(function(e)
  local who = e.players[1]
  if who and e.args[2] == "say" then
    say("said", who.name, who.player, e.args[3], #e.quoted)
    hl.log_message("made inside")
  end
end)
hl.on_log({ where = { [2] = "say", [3] = "secret" }, block = true })
hl.on_log({ match = "made inside" }, function() say("looped") end)
hl.on_log({ match = "Round_Start", once = true }, function(e) say("round", e.args[1]) end)
run("lines", function()
  hl.log_message('World triggered "Round_Start"')
  local p = hl.parse_log_player("a<b><3><STEAM_0:1:2><CT>")
  say("parsed", p.name, p.userid, p.auth, p.team)
end)
"#;
    let Some((_game, mut t)) = game_with_players("h3", &source, &["alfa"], 0) else {
        return;
    };
    t.console("mp_logecho 1");
    t.console("log on");
    t.run();
    t.console("lines");
    t.wait("round World triggered");
    t.wait("parsed a<b> 3 STEAM_0:1:2 CT");
    t.cmd(0, "say secret");
    t.wait("said alfa 1 secret 2");
    t.pause();
    t.cmd(0, "say open");
    t.wait("said alfa 1 open 2");
    t.run();
    let lines = done(t);
    assert_eq!(count(&lines, "say \"secret\""), 0, "{lines:#?}");
    assert!(count(&lines, "say \"open\"") >= 1);
    assert_eq!(count(&lines, "looped"), 0);
}

#[test]
fn a_wrong_message_of_a_script_is_an_error_and_is_not_sent() {
    let source = RUN.to_string()
        + r#"
local function try(name, ...)
  local ok, e = pcall(...)
  say(name, ok, (tostring(e):gsub("^.-:%d+: ", "")))
end
hl.on_message("RoundTime", function(m)
  say("dest", m.dest, m.player, m.origin and table.concat(m.origin, ","))
end)
hl.on_message("SayText", function(m)
  if (m:get(4) or ""):find("grow") then
    try("long", m.set, m, 4, string.rep("x", 250))
    try("type", m.set, m, 4, 5)
    try("range", m.set, m, 1, 300)
  end
end)
run("bad", function()
  try("short", hl.send_message, 1, "Money", "ab")
  try("big", hl.send_message, 1, "TextMsg", "\3" .. string.rep("y", 200) .. "\0")
  try("kind", hl.send_message, 1, "Money", { "rich", 1 })
  say("unknown", hl.send_message(1, "NoSuchMessage", ""))
  try("place", hl.send_message, 0, "TextMsg", { 4, "near" }, { reach = "pvs" })
  local o = { listen = true, origin = { 1, 2, 3 } }
  for _, reach in ipairs{ "unreliable", "broadcast", "pvs", "pas" } do
    o.reach = reach
    hl.send_message(1, "RoundTime", { 9 }, o)
  end
end)
"#;
    let Some((_game, mut t)) = game_with_players("h4", &source, &["alfa"], 0) else {
        return;
    };
    t.console("bad");
    t.wait("short false hl.send_message: Money holds 5 bytes, not 2");
    t.wait("big false hl.send_message: a message holds at most 192 bytes");
    t.wait("kind false hl.send_message: value 1: a number is expected");
    t.wait("unknown false");
    t.wait("place false hl.send_message: pvs needs origin");
    for dest in [
        "one_unreliable 1",
        "broadcast nil",
        "pvs nil 1,2,3",
        "pas nil 1,2,3",
    ] {
        t.wait(&format!("dest {dest}"));
    }
    assert!(!t.clients[0].has("yyyy"));
    t.cmd(0, "say grow");
    t.wait("long false hl.on_message: a message holds at most 192 bytes");
    t.wait("type false hl.on_message: a string is expected");
    t.wait("range false hl.on_message: not a byte: 300");
    t.expect(0, "grow");
    done(t);
}

#[test]
fn a_send_inside_a_listener_reaches_listeners_only_when_asked() {
    let source = RUN.to_string()
        + r#"
local seen, asked = 0, false
hl.on_message("Money", function(m)
  seen = seen + 1
  if m:get(1) == 1 then hl.send_message(1, "Money", { 2, 0 }, { listen = asked }) end
  if m:get(1) == 2 then hl.send_message(1, "Money", { 1, 0 }, { listen = true }) end
end)
run("go", function()
  hl.send_message(1, "Money", { 1, 0 })
  say("quiet", seen)
  seen, asked = 0, true
  hl.send_message(1, "Money", { 1, 0 })
  say("deep", seen)
end)
"#;
    let Some((_game, mut t)) = game_with_players("h1depth", &source, &["alfa"], 0) else {
        return;
    };
    t.console("go");
    t.wait("quiet 1");
    t.wait("deep 4");
    done(t);
}

#[test]
fn the_messages_of_a_bot_game_are_read_by_their_layout_and_a_silent_kill_is_silent() {
    let source = RUN.to_string()
        + r#"
local typed, raw = {}, {}
-- The game registers its messages with the map.
hl.on_map_start(function()
  for id = 64, 255 do
    if hl.message_name(id) then
      hl.on_message(id, { after = true }, function(m)
        local to = m:type(1) == "bytes" and raw or typed
        to[m.name] = (to[m.name] or 0) + 1
      end)
    end
  end
end)
local kills = 0
hl.on_message("DeathMsg", function() kills = kills + 1 end)
run("told", function()
  local n, bad = 0, {}
  for _ in pairs(typed) do n = n + 1 end
  for name in pairs(raw) do bad[#bad + 1] = name end
  say("typed", n >= 8, "raw", table.concat(bad, ","), "end")
end)
run("murder", function()
  local alive = hl.players{ bot = true, alive = true }
  hl.damage(alive[2], alive[1], alive[1], 500, 0)
end)
run("quiet", function() hl.kill(bot(), { silent = true }) end)
run("loud", function() hl.kill(hl.players{ bot = true, alive = true }[1]) end)
run("kills", function() say("kills", kills) end)
"#;
    let Some((_game, mut t)) = game_with_players("h1bots", &source, &["alfa"], 4) else {
        return;
    };
    t.run();
    t.clients[0].heard.clear();
    t.console("quiet");
    t.run();
    t.console("kills");
    t.wait("kills 0");
    t.console("loud");
    t.run();
    t.console("kills");
    t.wait("kills 1");
    t.console("murder");
    t.run();
    t.console("told");
    t.wait("typed true raw  end");
    done(t);
}

fn heard(t: &Running, bytes: &[u8]) -> bool {
    t.clients[0].heard.windows(bytes.len()).any(|w| w == bytes)
}

impl Running {
    fn expect_bytes(&mut self, client: usize, bytes: &[u8]) {
        let clients = &mut self.clients;
        let found = self.server.run_until(20, |_, _, _| {
            clients.iter_mut().for_each(play::Client::pump);
            clients[client]
                .heard
                .windows(bytes.len())
                .any(|w| w == bytes)
        });
        assert!(found, "client {client} never got {bytes:?}");
    }
}

impl Running {
    /// Past the game's wait between two chat lines of one player.
    fn pause(&mut self) {
        (0..10).for_each(|_| self.run());
    }
}

// World and objects.

#[test]
fn traces_say_what_the_game_would() {
    let source = RUN.to_string()
        + r#"
local function n(x) return string.format("%.0f", x) end
run("trace", function()
  local p = bot()
  local x, y, z = hl.get(p, "origin")
  local down = hl.trace({x, y, z}, {x, y, z - 500}, { ignore = p })
  say("down", down.hit, down.fraction < 1, n(down.normal[3]), n(z - down.pos[3]),
    hl.point_contents(down.pos), hl.point_contents({x, y, down.pos[3] - 2}))
  local g = hl.last_trace()
  say("last", g.fraction == down.fraction, g.pos[3] == down.pos[3])
  local top = {x, y, z + 60}
  local at = hl.trace(top, {x, y, z})
  say("body", at.hit == p, at.hitgroup > 0, hl.trace(top, {x, y, z}, { monsters = false }).hit == p,
    hl.trace(top, {x, y, z}, { ignore = hl.ref(p) }).hit == p)
  local line = hl.trace({x, y, z}, {x, y, z - 500}, { ignore = p })
  local hull = hl.trace({x, y, z}, {x, y, z - 500}, { ignore = p, hull = "human" })
  say("hull", hull.fraction < line.fraction, hl.trace({x, y, z - 200}, {x, y, z - 300}).start_solid)
  say("sees", hl.visible(p, {x, y, z + 40}), hl.visible(p, {x, y, z - 400}))
  local ok, e = pcall(hl.trace, {x, y, 0 / 0}, {x, y, z})
  say("bad", ok, e:find("finite") ~= nil)
  local ahead = hl.trace_forward({x, y, z}, {0, 0, 0}, nil, p)
  say("forward", ahead.distance > 0, ahead.low <= ahead.high)
end)
"#;
    let Some((_game, mut t)) = game_with_players("j1", &source, &[], 1) else {
        return;
    };
    t.console("trace");
    t.wait("down 0 true 1 36 -1 -2");
    t.wait("last true true");
    t.wait("body true true false false");
    t.wait("hull true true");
    t.wait("sees true false");
    t.wait("bad false true");
    t.wait("forward true true");
    done(t);
}

#[test]
fn objects_are_found_by_what_they_are_and_where() {
    let source = RUN.to_string()
        + r#"
local made, at = {}, nil
local function list(q)
  local out = {}
  for _, e in ipairs(hl.find(q)) do
    for i, m in ipairs(made) do if m == e then out[#out + 1] = i end end
  end
  return table.concat(out, ",")
end
run("make", function()
  for i = 1, 3 do
    made[i] = hl.create_entity("info_target")
  end
  hl.timer(0.1, function()
    at = {100, 200, 300}
    hl.set_origin(made[1], 100, 200, 300)
    hl.set_origin(made[2], 140, 200, 300)
    hl.set_origin(made[3], 900, 200, 300)
    hl.set(made[1], "targetname", "one")
    hl.set(made[2], "owner", made[1])
    hl.timer(0.1, function() say("made") end)
  end)
end)
run("find", function()
  say("class=" .. list{ class = "info_target" })
  say("near=" .. list{ near = at, radius = 50 } .. " other=" .. list{ near = made[3], radius = 50 })
  say("name=" .. list{ targetname = "one" } .. " owner=" .. list{ owner = made[1] })
  say("after=" .. list{ class = "info_target", after = made[1] })
  say("box=" .. list{ box = {{90, 190, 290}, {150, 210, 310}} })
  local seen = 0
  for e in hl.each{ class = "info_target" } do
    seen = seen + 1
  end
  say("seen", seen == #hl.find{ class = "info_target" }, hl.distance(made[1], made[3]), hl.length({3, 4, 0}))
  local ok, e = pcall(hl.find, { clas = "info_target" })
  say("typo", ok, e:find("hl.find") ~= nil)
end)
"#;
    let Some((_game, mut t)) = game_with_players("j2", &source, &[], 0) else {
        return;
    };
    t.console("make");
    t.wait("made");
    t.console("find");
    t.wait("class=1,2,3");
    t.wait("near=1,2 other=3");
    t.wait("name=1 owner=2");
    t.wait("after=2,3");
    t.wait("box=1,2");
    t.wait("seen true 800 5");
    t.wait("typo false true");
    done(t);
}

#[test]
fn a_handle_never_reaches_another_object() {
    let source = RUN.to_string()
        + r#"
local e, ref
run("make", function()
  e = hl.create_entity("info_target")
  hl.timer(0.1, function()
    ref = hl.ref(e)
    say("made", hl.valid(ref), hl.ent(ref) == e, hl.get(ref, "classname"))
    hl.remove_entity(ref)
  end)
end)
run("use", function()
  local ok, why = pcall(hl.get, ref, "classname")
  say("gone", hl.valid(ref), ok, why:find("is gone") ~= nil)
  local ok2 = pcall(hl.set_origin, ref, 0, 0, 0)
  local ok3 = pcall(hl.slay, ref)
  local ok4 = pcall(hl.ref, e)
  say("calls", ok2, ok3, ok4, hl.valid(e))
end)
run("again", function()
  local n = hl.create_entity("info_target")
  hl.timer(0.1, function()
    say("reused", n == e, hl.valid(n), hl.valid(ref), pcall(hl.ent, ref))
  end)
end)
"#;
    let Some((_game, mut t)) = game_with_players("j4", &source, &[], 0) else {
        return;
    };
    t.console("make");
    t.wait("made true true info_target");
    t.run();
    t.console("use");
    t.wait("gone false false true");
    t.wait("calls false false false false");
    // A freed slot rests for half a second before it is used again.
    for _ in 0..100 {
        t.run();
    }
    t.console("again");
    t.wait("reused true true false false");
    done(t);
}

#[test]
fn a_scripts_object_runs_its_callbacks_until_it_is_removed() {
    let source = RUN.to_string()
        + r#"
local e, other, thinks, later = nil, nil, 0, false
run("make", function()
  other = hl.create("info_target", { keys = { targetname = "other" } })
  e = hl.create("info_target", {
    keys = { targetname = "mine" }, fields = { health = 7, solid = 1 },
    model = "models/player.mdl", size = { {-4, -4, -4}, {4, 4, 4} }, origin = { 1, 2, 3 },
    touch = function(self, by) say("touch", self == e, by == other) end,
    think = function(self) thinks = thinks + 1 say("think", self == e, thinks) end,
    use = function(self, activator, _, kind) say("use", self == e, activator == other, kind) end,
  })
  hl.timer(0.1, function()
    local x, y, z = hl.get(e, "origin")
    local ax = hl.get(e, "absmin")
    say("made", hl.get(e, "targetname"), hl.get(e, "health"), x, y, z, ax <= -3,
      hl.get(e, "model"), hl.get(e, "solid"))
    hl.call_touch(e, other)
    hl.call_use(e, other)
    hl.call_think(e)
  end)
end)
run("due", function()
  hl.set(e, "nextthink", hl.global("time") + 0.2)
end)
run("end", function()
  local old = e
  hl.remove_entity(e)
  hl.timer(0.1, function()
    local n = hl.create_entity("info_target")
    hl.timer(0.1, function()
      hl.call_think(n)
      hl.call_touch(n, other)
      hl.timer(0.1, function() say("after", n == old, thinks) end)
    end)
  end)
end)
run("bad", function()
  local ok = pcall(hl.on_object, other, { thnk = function() end })
  local ok2 = pcall(hl.on_object, 2000, { think = function() end })
  local ok3 = pcall(hl.create, "info_target", { colour = 1 })
  local ok4 = pcall(hl.create, "info_target", { model = "models/no.mdl" })
  hl.timer(0.1, function()
    say("bad", ok, ok2, ok3, ok4, #hl.find{ class = "info_target", targetname = "mine" })
  end)
end)
"#;
    let Some((_game, mut t)) = game_with_players("j3", &source, &[], 0) else {
        return;
    };
    t.console("make");
    t.wait("made mine 7 1 2 3 true models/player.mdl 1");
    t.wait("touch true true");
    t.wait("use true true 3");
    t.wait("think true 1");
    t.console("due");
    t.wait("think true 2");
    t.console("end");
    t.wait("after true 2");
    t.console("bad");
    t.wait("bad false false false false 0");
    done(t);
}

#[test]
fn map_objects_can_be_changed_and_stopped_before_they_appear() {
    let source = RUN.to_string()
        + r#"
local stopped = 0
hl.on_key_value(function(ent, key, value)
  if ent == 0 and key == "skyname" then
    hl.set_key(ent, "skyname", "night")
    return hl.BLOCK
  end
end)
hl.on_spawn(function(ent)
  local class = hl.get(ent, "classname")
  if class == "info_player_deathmatch" then
    stopped = stopped + 1
    return hl.BLOCK, false
  end
  if class == "func_bomb_target" then hl.set_key(ent, "targetname", "renamed") end
end)
run("check", function()
  say("sky", hl.get_cvar("sv_skyname"))
  say("stopped", stopped > 0, #hl.find{ class = "info_player_deathmatch" })
  say("renamed", #hl.find{ targetname = "renamed" } == #hl.find{ class = "func_bomb_target" },
    #hl.find{ targetname = "renamed" } > 0)
end)
"#;
    let Some((_game, mut t)) = game_with_players("j5", &source, &[], 0) else {
        return;
    };
    t.console("check");
    t.wait("sky night");
    t.wait("stopped true 0");
    t.wait("renamed true true");
    done(t);
}

#[test]
fn lights_views_and_decals_reach_the_players_they_are_for() {
    let source = RUN.to_string()
        + r#"
local played = 0
hl.on_event_playback(function() played = played + 1 end)
local event
hl.on_precache(function() event = hl.precache_event("events/knife.sc") end)
local function ann() return hl.players()[1] end
run("one", function()
  hl.set_lights("c", ann())
  hl.crosshair(ann(), 2, -1)
  hl.decal(8, -8, 16, 1, ann())
  say("one")
end)
run("all", function()
  hl.set_lights("d")
  say("all")
end)
run("view", function()
  hl.set_view(ann(), "third_person")
  hl.timer(0.3, function()
    local cam = hl.find{ class = "info_target", near = ann(), radius = 200 }
    local x = hl.get(cam[#cam], "origin")
    say("camera", cam[#cam], x ~= nil)
  end)
end)
run("back", function()
  hl.set_view(ann(), "none")
  say("back", pcall(hl.set_view, ann(), "sideways"), pcall(hl.set_lights, "A1"))
end)
run("play", function()
  hl.playback_event(2, ann(), event, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, false, false)
  hl.set_speak(ann(), "muted")
  hl.timer(0.1, function() say("played", played > 0, hl.speak(ann())) end)
end)
"#;
    let Some((_game, mut t)) = game_with_players("j6", &source, &["ann", "bob"], 0) else {
        return;
    };
    t.console("one");
    t.wait("one");
    t.expect_bytes(0, &[12, 0, b'c', 0]);
    t.expect_bytes(0, &[47, 10, 0xfb]);
    t.expect_bytes(0, &[23, 116, 64, 0, 0xc0, 0xff, 128, 0, 1]);
    t.console("all");
    t.wait("all");
    t.expect_bytes(0, &[12, 0, b'd', 0]);
    t.expect_bytes(1, &[12, 0, b'd', 0]);
    let other = &t.clients[1].heard;
    assert!(!other.windows(4).any(|w| w == [12, 0, b'c', 0]));
    assert!(!other.windows(3).any(|w| w == [47, 10, 0xfb]));
    t.console("view");
    let line = t.wait("camera ");
    assert!(line.ends_with("true"), "{line}");
    let cam: u16 = line
        .split_whitespace()
        .rev()
        .nth(1)
        .and_then(|n| n.parse().ok())
        .expect("the camera");
    let [lo, hi] = cam.to_le_bytes();
    t.expect_bytes(0, &[5, lo, hi]);
    t.console("back");
    t.wait("back false false");
    t.expect_bytes(0, &[5, 1, 0]);
    t.console("play");
    t.wait("played true muted");
    done(t);
}

#[test]
fn a_camera_follows_its_player() {
    let source = RUN.to_string()
        + r#"
local function cam()
  for _, e in ipairs(hl.find{ class = "info_target", near = bot(), radius = 4000 }) do
    if hl.get(e, "model") == "models/player.mdl" then return e end
  end
end
local function off()
  local e = cam()
  local x, y, z = hl.get(e, "origin")
  local a, b, c = hl.get(bot(), "origin")
  return math.sqrt((x - a) ^ 2 + (y - b) ^ 2), z - c
end
-- The camera moves when the bot's next command has run, which takes a while on a
-- loaded machine.
local function when(ready, fn)
  if ready() then return fn() end
  hl.timer(0.1, function() when(ready, fn) end)
end
local function pitch() return (hl.get(cam(), "angles")) end
run("view", function()
  hl.set_view(bot(), "top")
  when(function() return pitch() == 90 end, function()
    local side = off()
    say("top", side < 40, pitch())
    hl.set_view(bot(), "upleft")
    when(function() return pitch() ~= 90 end, function()
      local side = off()
      say("upleft", side > 10, side < 80)
      hl.set_view(bot(), "none")
      hl.timer(0.2, function() say("gone", cam() == nil) end)
    end)
  end)
end)
"#;
    let Some((_game, mut t)) = game_with_players("j6_camera", &source, &[], 1) else {
        return;
    };
    t.console("view");
    t.wait("top true 90");
    t.wait("upleft true true");
    t.wait("gone true");
    done(t);
}

#[test]
fn a_script_reads_and_changes_a_players_command() {
    let source = RUN.to_string()
        + r#"
local seen, on = nil, false
hl.on_cmd_end(function(ent)
  if not on or not seen then return end
  on = false
  say("cmd", seen, hl.get(ent, "button"))
  say("outside", hl.cmd(ent), pcall(hl.set_cmd, ent, "buttons", 0))
end)
hl.on_cmd_start(function(ent)
  if not on then return end
  local c = hl.cmd(ent)
  seen = seen or (c.msec > 0 and #c.viewangles == 3)
  hl.set_cmd(ent, "buttons", 4)
  hl.set_cmd(ent, "viewangles", 10, 45, 0)
  seen = seen and hl.cmd(ent).viewangles[2] == 45
end)
run("usercmd", function()
  on = true
end)
"#;
    let Some((_game, mut t)) = game_with_players("j6_cmd", &source, &[], 1) else {
        return;
    };
    t.console("usercmd");
    t.wait("cmd true 4");
    t.wait("outside nil false");
    done(t);
}

#[test]
fn the_consoles_say_passes_the_message_listeners() {
    let source = RUN.to_string()
        + r#"
hl.on_message("SayText", function(m) say("listened") end)
"#;
    let Some((_game, mut t)) = game_with_players("j6_say", &source, &["ann"], 0) else {
        return;
    };
    t.console("say from the console");
    t.wait("listened");
    t.expect_bytes(0, b"from the console");
    done(t);
}

#[test]
fn key_values_and_info_buffers_are_set_and_read() {
    let source = RUN.to_string()
        + r#"
run("keys", function()
  local e = hl.create_entity("info_target")
  hl.set_key(e, "targetname", "first")
  hl.set_key(e, "health", "25")
  hl.timer(0.1, function()
    say("keys", hl.get(e, "targetname"), hl.get(e, "health"))
    say("guarded", pcall(hl.set_key, e, "classname", "player"), pcall(hl.set_key, 0, "origin", "0 0 0"),
      pcall(hl.set_key, bot(), "health", "1"), pcall(hl.set_key, e, "model", "models/no.mdl"))
  end)
end)
run("info", function()
  say("info", #hl.info_buffer("serverinfo", 0) > 1,
    hl.info_buffer("userinfo", hl.players()[1]):find("ann", 1, true) ~= nil,
    pcall(hl.info_buffer, "x", 0))
end)
"#;
    let Some((_game, mut t)) = game_with_players("j5_keys", &source, &["ann"], 0) else {
        return;
    };
    t.console("keys");
    t.wait("keys first 25");
    t.wait("guarded false false false false");
    t.console("info");
    t.wait("info true true false");
    done(t);
}

// Engine hooks.

/// The handler hears only of the player and the object it asked for, reads and writes
/// the fields by name, is refused a wild value, and cannot keep the table.
#[test]
fn a_script_changes_what_one_player_is_told() {
    let source = RUN.to_string()
        + r#"
local packed, mine, kept = {}, {}, nil
hl.on_add_to_full_pack({ player = 1 }, function(player, ent, state)
  packed[player .. ":" .. ent] = true
  if kept then return end
  kept = state
  say("refused",
    pcall(function() state.nothing = 1 end), pcall(function() state.number = 3 end),
    pcall(function() state.renderamt = 1000 end), pcall(function() state.origin = { 0 / 0, 0, 0 } end),
    pcall(function() state.modelindex = 512 end), pcall(function() state.aiment = 4000 end))
  state.rendermode, state.renderamt, state.rendercolor = 2, 50, { 1, 2, 3 }
  say("wrote", state.rendermode, state.renderamt, table.concat(state.rendercolor, ","),
    pcall(function() return state.shown end), state.number == ent, getmetatable(state))
end)
hl.on_client_data({ player = 2 }, function(player, data)
  if mine[player] then return end
  mine[player] = true
  data.maxspeed = 123
  say("client", player, data.maxspeed, pcall(function() data.shown = true end))
end)
run("heard", function()
  local keys = {}
  for k in pairs(packed) do keys[#keys + 1] = k end
  table.sort(keys)
  say("packed", table.concat(keys, " "), "after", pcall(function() return kept.origin end))
end)
"#;
    let Some((_game, mut t)) = game_with_players("k3_pack", &source, &["ann", "bea"], 0) else {
        return;
    };
    // What a player is told starts once it has asked for the entities.
    t.cmd(0, "sendents");
    t.cmd(1, "sendents");
    t.wait("refused false false false false false false");
    t.wait("wrote 2 50 1,2,3 true true false");
    t.run();
    t.console("heard");
    let line = t.wait("packed ");
    assert!(
        line.contains("packed 1:1") && line.contains("after false"),
        "{line}"
    );
    assert!(!line.contains("2:"), "{line}");
    let lines = done(t);
    assert!(count(&lines, "client 2 123 false") > 0, "{lines:?}");
}

/// A trace handler changes the answer a script and the game get, a trace it makes itself
/// does not come back to it, and only the kind it asked for reaches it.
#[test]
fn a_script_reads_and_changes_the_result_of_a_trace() {
    let source = RUN.to_string()
        + r#"
local calls, on = 0, false
hl.on_trace({ kind = "line" }, function(t)
  if not on then return end
  calls = calls + 1
  local inner = hl.trace(t.from, t.to)
  say("asked", t.kind, t.to[3], inner.fraction < 2, pcall(function() t.from = { 0, 0, 0 } end),
    pcall(function() t.fraction = 0 / 0 end))
  t.fraction, t.pos, t.hitgroup = 0.25, { 1, 2, 3 }, 1
end)
run("trace", function()
  on = true
  local t = hl.trace({ 0, 0, 0 }, { 0, 0, -50 })
  on = false
  say("got", t.fraction, table.concat(t.pos, ","), t.hitgroup, calls)
end)
"#;
    let Some((_game, mut t)) = game_with_players("k1_trace", &source, &[], 0) else {
        return;
    };
    t.console("trace");
    t.wait("asked line -50 true false false");
    t.wait("got 0.25 1,2,3 1 1");
    done(t);
}

/// A wrong filter is refused when the plugin loads.
#[test]
fn a_wrong_filter_key_or_kind_stops_the_load() {
    let Some(game) = Game::new_or_skip("k1_filter") else {
        return;
    };
    game.plugin("a", "hl.on_trace({ player = 1 }, function() end)");
    game.plugin("b", "hl.on_trace({ kind = 'sphere' }, function() end)");
    let mut server = game.start();
    server.run();
    let lines = server.stop();
    assert_eq!(
        count(&lines, "hl.on_trace: the filter keys are ent, class, kind"),
        1,
        "{lines:?}"
    );
    assert_eq!(
        count(&lines, "hl.on_trace: the kinds are line"),
        1,
        "{lines:?}"
    );
}

/// The hooks on the engine's calls reach a script, which sees, changes and stops them,
/// and the calls a script makes itself pass through the same hooks.
#[test]
fn the_engines_calls_reach_a_script() {
    let source = RUN.to_string()
        + r#"
local seen = {}
local function note(name) seen[name] = (seen[name] or 0) + 1 end
hl.on_create_baseline({ class = "worldspawn" }, function(ent, state)
  say("baseline", ent, state.number == ent, pcall(function() return state.shown end))
end)
hl.on_set_origin(function() note("origin") end)
hl.on_set_size(function() note("size") end)
hl.on_set_model(function() note("model") end)
hl.on_drop_to_floor(function(ent) note("drop") return hl.OVERRIDE, 1 end)
hl.on_decal_index(function(name) if name == "own" then return hl.OVERRIDE, 7 end end)
hl.on_model_index(function() note("index") end)
hl.on_find_entity_by_string(function() note("find") end)
hl.on_trace_texture(function() return hl.OVERRIDE, "own" end)
hl.on_find_client_in_pvs(function() return hl.OVERRIDE, hl.ref(1) end)
run("calls", function()
  local e = hl.create_entity("info_target")
  seen = {}
  hl.set_model(e, "models/w_awp.mdl")
  hl.set_size(e, -1, -1, -1, 1, 1, 1)
  hl.set_origin(e, 1, 2, 3)
  say("drop", hl.drop_to_floor(e))
  say("seen", seen.model, seen.size, seen.origin, seen.drop)
  say("answers", hl.trace_texture(e, { 0, 0, 0 }, { 0, 0, -9 }), hl.client_in_pvs(e))
end)
"#;
    let Some((_game, mut t)) = game_with_players("k1_calls", &source, &["ann"], 0) else {
        return;
    };
    t.console("calls");
    t.wait("drop 1");
    t.wait("seen 1 1 1 1");
    t.wait("answers own 1");
    let lines = done(t);
    assert!(count(&lines, "baseline ") > 0, "{lines:?}");
    assert!(count(&lines, "baseline 0 true false") > 0, "{lines:?}");
}

/// J: what a script asks the engine for, each with its own answer and its argument errors.
#[test]
fn a_script_calls_what_the_engine_offers() {
    let source = RUN.to_string()
        + r#"
run("help", function()
  local p = hl.players()[1]
  local x, y, z = hl.get(p, "origin")
  local bx = hl.bone_position(p, 0)
  say("bone", type(bx), hl.bone_position(p, 500), hl.attachment(p, 9))
  local e = hl.create_entity("info_target")
  hl.set_model(e, "models/w_awp.mdl")
  hl.set_origin(e, x, y, z + 20)
  hl.set_object_box(e, -4, -4, -4, 4, 4, 4)
  local ax, ay, az = hl.get(e, "absmin")
  local bx2, by2, bz2 = hl.get(e, "absmax")
  say("box", math.floor(bx2 - ax), math.floor(by2 - ay), math.floor(bz2 - az))
  hl.set_collide(e, p, false)
  hl.set_collide(e, p, true)
  local seen, found = hl.entities_in_pvs(p), false
  for _, s in ipairs(seen) do found = found or s == p end
  say("pvs", found, hl.client_in_pvs(p) ~= nil)
  hl.set(e, "ideal_yaw", 90)
  hl.set(e, "yaw_speed", 30)
  hl.set(e, "angles", 0, 0, 0)
  hl.change_yaw(e)
  hl.set(e, "idealpitch", -40)
  hl.set(e, "pitch_speed", 10)
  hl.change_pitch(e)
  local pitch, yaw = hl.get(e, "angles")
  say("turn", math.floor(yaw + 0.5), math.floor(pitch + 0.5))
  hl.set(e, "velocity", 0, 0, 100)
  local t = hl.trace_toss(e)
  say("toss", t.fraction < 1, t.velocity[3] < 0, t.pos[3] < z + 40)
  hl.set(e, "flags", 1)
  local moved = hl.move_to_origin(e, x + 64, y, z + 20, 8, true)
  say("move", moved, type(moved))
  say("ground", type(hl.trace_texture(0, { x, y, z }, { x, y, z - 200 })))
  hl.ambient_sound(e, x, y, z, "common/null.wav")
  hl.particle(x, y, z, 0, 0, 1, 70, 8, p)
  hl.fade_volume(p, 50, 1, 1, 1)
  local r = hl.ref(e)
  hl.make_static(e)
  hl.timer(0.2, function() say("static", hl.valid(r)) end)
  say("bad", pcall(hl.set_object_box, 0, 0, 0, 0, 1, 1, 1),
    pcall(hl.set_object_box, p, 1, 0, 0, 0, 1, 1),
    pcall(hl.change_yaw, 4000), pcall(hl.trace_toss, 4000),
    pcall(hl.move_to_origin, p, 0, 0, 0, 1),
    pcall(hl.ambient_sound, 0, 0 / 0, 0, 0, "x"))
end)
"#;
    let Some((_game, mut t)) = game_with_players("k1_help", &source, &["ann"], 0) else {
        return;
    };
    t.console("help");
    t.wait("bone number nil nil");
    t.wait("box 8 8 8");
    t.wait("pvs true true");
    t.wait("turn 30 350");
    t.wait("toss true true true");
    t.wait("move true boolean");
    t.wait("ground string");
    t.wait("bad false false false false false false");
    t.wait("static false");
    done(t);
}

/// K: an object that a script walks into a trigger touches it, as SV_LinkEdict does at the
/// end of the engine's step.
#[test]
fn a_walking_object_touches_the_triggers_on_its_way() {
    let source = RUN.to_string()
        + r#"
local mover, trigger
hl.on_touch(function(touched, other)
  if touched == trigger and other == mover then say("touched") end
end)
run("walk", function()
  local x, y, z = hl.get(hl.players()[1], "origin")
  trigger = hl.create_entity("info_target")
  mover = hl.create_entity("info_target")
  -- Both spawn at the queue's point; a solid object would not spawn.
  hl.timer(0.1, function()
    hl.set(trigger, "solid", 1)
    hl.set(trigger, "mins", -8, -8, -8)
    hl.set(trigger, "maxs", 8, 8, 8)
    hl.set_origin(trigger, x + 32, y, z + 60)
    hl.set(mover, "solid", 3)
    hl.set(mover, "flags", 1)
    hl.set(mover, "mins", -4, -4, -4)
    hl.set(mover, "maxs", 4, 4, 4)
    hl.set_origin(mover, x, y, z + 60)
    say("step", hl.walk_move(mover, 0, 32), hl.move_to_origin(mover, x, y, z + 60, 4, true))
  end)
end)
"#;
    let Some((_game, mut t)) = game_with_players("k2_walk_touch", &source, &["ann"], 0) else {
        return;
    };
    t.console("walk");
    t.wait("step true true");
    t.wait("touched");
    done(t);
}

/// K: a writer method takes a handle where it takes an object's number, and refuses the
/// handle of an object that is gone.
#[test]
fn a_writer_takes_an_objects_handle() {
    let source = RUN.to_string()
        + r#"
run("write", function()
  local e = hl.create_entity("info_target")
  local h = hl.ref(e)
  local a, b = hl.writer(), hl.writer()
  a:short(h)
  b:short(e)
  say("same", a:bytes() == b:bytes(), #a:bytes())
  hl.remove_entity(e)
  hl.timer(0.2, function()
    say("gone", pcall(a.short, a, h))
  end)
end)
"#;
    let Some((_game, mut t)) = game_with_players("k3_writer", &source, &[], 0) else {
        return;
    };
    t.console("write");
    t.wait("same true 2");
    t.wait("gone false");
    done(t);
}

// Hooks by class.

fn give(t: &mut Running, class: &str, want: &str) {
    t.console(&format!("give {class}"));
    t.run();
    t.console(&format!("got {class}"));
    t.wait(&format!("got {class} {want}"));
}

/// K1, K2: a hook for one class hears only of that class, acts before it, after it or in
/// its place, and its handle stops and starts it; the event of players hears of bots.
#[test]
fn a_class_hook_hears_only_of_its_class() {
    let source = RUN.to_string()
        + r#"
local heard = {}
local function note(tag) return function(item) heard[#heard + 1] = tag .. ":" .. hl.classname(item) end end
local before = hl.on_class("weapon_ak47", "add_to_player", note("ak"))
hl.on_class("weapon_ak47", "add_to_player", { post = true }, note("after"))
hl.on_class("weapon_deagle", "add_to_player", function(item)
  note("refused")(item)
  return hl.BLOCK, false
end)
local hurt = {}
hl.on_player_event("take_damage", function(victim, _, _, damage)
  hurt[#hurt + 1] = hl.classname(victim) .. " " .. damage
  return hl.BLOCK, false
end)
run("give", function(args)
  local class = args[1] or args
  local p = bot()
  hl.strip_weapons(p, false)
  heard = {}
  hl.give_item(p, class)
end)
run("got", function(args)
  local class = args[1] or args
  local held = bit.band(hl.get(bot(), "weapons"), bit.lshift(1, hl.weapon_info(class).id)) ~= 0
  say("got", class, table.concat(heard, " "), held)
end)
run("switch", function(args) if args[1] == "on" then before:start() else before:stop() end end)
local health
run("rest", function()
  health = hl.get(bot(), "health")
  hl.damage(bot(), 0, 0, 7, 0)
end)
run("hurt", function()
  say("hurt", table.concat(hurt, ","), health - hl.get(bot(), "health"))
  say("unknown", pcall(hl.on_class, "weapon_ak47", "nothing", note("x")))
end)
"#;
    let Some((_game, mut t)) = game_with_players("k2_class", &source, &[], 1) else {
        return;
    };
    give(
        &mut t,
        "weapon_ak47",
        "ak:weapon_ak47 after:weapon_ak47 true",
    );
    give(&mut t, "weapon_mp5navy", " true");
    give(&mut t, "weapon_deagle", "refused:weapon_deagle false");
    t.console("switch off");
    t.run();
    give(&mut t, "weapon_ak47", "after:weapon_ak47 true");
    t.console("switch on");
    t.run();
    give(
        &mut t,
        "weapon_ak47",
        "ak:weapon_ak47 after:weapon_ak47 true",
    );
    t.console("rest");
    t.run();
    t.console("hurt");
    t.wait("hurt player 7 0");
    t.wait("unknown false");
    done(t);
}

/// A script runs the step of a weapon itself, through the hooks or without them.
#[test]
fn call_class_runs_an_event_with_and_without_hooks() {
    let source = RUN.to_string()
        + r#"
local heard, asked = 0, 0
hl.on_class("weapon_knife", "play_empty_sound", function() heard = heard + 1 return hl.BLOCK end)
run("draw", function()
  local p = bot()
  hl.strip_weapons(p, false)
  hl.give_item(p, "weapon_knife")
end)
local function call(hooks)
  hl.call_class(hl.get(bot(), "active_item"), "play_empty_sound", 0, hooks)
end
run("hooked", function() call(true) end)
run("bare", function() call(false) end)
run("count", function()
  asked = asked + 1
  say("count", asked, heard, pcall(hl.call_class, bot(), "fly", 0, true))
end)
"#;
    let Some((_game, mut t)) = game_with_players("k1_call_class", &source, &[], 1) else {
        return;
    };
    for command in ["draw", "hooked", "count"] {
        t.console(command);
        t.run();
    }
    t.wait("count 1 1 false");
    for command in ["bare", "count"] {
        t.console(command);
        t.run();
    }
    t.wait("count 2 1 false");
    done(t);
}

/// A script reads and changes the numbers of a weapon class.
#[test]
fn a_script_reads_and_changes_item_info() {
    let source = RUN.to_string()
        + r#"
run("read", function()
  say("usp", hl.item_info("weapon_usp", "clip"), hl.item_info("weapon_knife", "clip"))
end)
run("change", function()
  hl.set_item_info("weapon_usp", "clip", 5)
  say("bad", pcall(hl.set_item_info, "weapon_usp", "clip", 0))
end)
"#;
    let Some((_game, mut t)) = game_with_players("k1_item_info", &source, &[], 1) else {
        return;
    };
    t.console("read");
    t.run();
    t.wait("usp 12 -1");
    t.console("change");
    t.run();
    t.wait("bad false");
    t.console("read");
    t.run();
    t.wait("usp 5 -1");
    done(t);
}

/// The blocks of a guide that run as plugins of addons/th: (kind, header, text).
fn guide_blocks(guide: &str) -> Vec<(bool, String, String)> {
    let mut lines = guide.lines();
    let mut out = Vec::new();
    while let Some(line) = lines.next() {
        let (plugin, rest) = match line.strip_prefix("<!-- addon-example: ") {
            Some(rest) => (true, rest),
            None => match line.strip_prefix("<!-- addon-file: ") {
                Some(rest) => (false, rest),
                None => continue,
            },
        };
        let head = rest.trim_end_matches("-->").trim().to_string();
        let text: String = lines
            .by_ref()
            .skip(1)
            .take_while(|l| *l != "```")
            .map(|l| format!("{l}\n"))
            .collect();
        out.push((plugin, head, text));
    }
    out
}

#[test]
fn every_addon_example_of_the_guide_runs() {
    let Some(game) = Game::new_or_skip("guide_addons") else {
        return;
    };
    let (mut console, mut expect, mut names) = (Vec::new(), Vec::new(), Vec::new());
    for (plugin, head, text) in guide_blocks(&play::guide()) {
        if !plugin {
            game.write(&head, &text);
            continue;
        }
        let mut parts = head.split('|').map(str::trim);
        let name = parts.next().expect("a name").to_string();
        game.plugin(&name, &text);
        names.push(name);
        for part in parts {
            let (key, value) = part.split_once(": ").expect("key: value");
            let list = match key {
                "console" => &mut console,
                "expect" => &mut expect,
                other => panic!("there is no marker {other}"),
            };
            list.extend(value.split(';').map(str::to_string));
        }
    }
    assert!(names.len() >= 4, "{names:?}");
    // Now and then a player kills another, for the examples about deaths.
    game.plugin(
        "zz_deaths",
        r#"hl.timer(2, function()
             local t, ct = hl.players{ alive = true, team = "t" }, hl.players{ alive = true, team = "ct" }
             if t[1] and ct[1] then hl.damage(t[1], ct[1], ct[1], 500, 0) end
           end, true)"#,
    );
    let mut server = game.start();
    server.wait("visits is loaded");
    server.server.add_bots(2, 2);
    for line in &console {
        server.console(line);
    }
    server.server.run_until(20, |_, lines, _| {
        expect
            .iter()
            .all(|text: &String| lines.iter().any(|(_, l)| l.contains(text.as_str())))
    });
    let lines = server.stop();
    for text in &expect {
        assert!(count(&lines, text) > 0, "no {text:?} in {lines:#?}");
    }
    let errors: Vec<_> = lines
        .iter()
        .filter(|(error, l)| *error && !common::slow_frame(l))
        .collect();
    assert!(errors.is_empty(), "{errors:#?}");
}

/// Runs `source` as the plugin `p` with a database named `main`, until it says `last`.
fn data_run(test: &str, source: &str, last: &str) -> Option<(Game, Vec<(bool, String)>)> {
    let game = Game::new_or_skip(test)?;
    game.write(
        "configs/databases.toml",
        "[main]\ntype = \"sqlite\"\nfile = \"main.db\"\n",
    );
    game.plugin("p", source);
    let mut server = game.start();
    server.wait(last);
    let lines = server.stop();
    Some((game, lines))
}

#[test]
fn a_stored_value_is_there_after_a_restart() {
    let Some(game) = Game::new_or_skip("o1") else {
        return;
    };
    game.plugin(
        "p",
        r#"local s = hl.store("kept")
           local v = s:get("name")
           hl.on_map_start(function()
             hl.log("found " .. tostring(v))
             s:set("name", "o'Hara")
             s:set("old", 1)
             s:set("fixed", 2, true)
             local value, time = s:get("name")
             hl.log("now " .. value .. " " .. tostring(time > 0))
             hl.timer(2.5, function()
               hl.log("pruned " .. s:prune(1) .. " left " .. table.concat(s:keys(), ","))
               s:set("name", "last")
             end)
           end)"#,
    );
    let mut server = game.start();
    server.wait("found nil");
    server.wait("now o'Hara true");
    server.wait("pruned 2 left fixed");
    server.stop();
    let mut server = game.start();
    server.wait("found last");
    server.stop();
}

#[test]
fn a_query_answers_later_and_a_transaction_is_all_or_nothing() {
    let Some((_, lines)) = data_run(
        "o2",
        r#"local db = hl.database("main")
           local after = false
           db:query("create table t (n integer primary key, s text)")
           db:query("insert into t (s) values (?), (?)", { "a", hl.json.null }, function(r, e)
             hl.log("wrote " .. tostring(e) .. " " .. r.affected .. " " .. r.insert_id .. " " .. tostring(after))
           end)
           after = true
           db:transaction({ "insert into t (s) values ('b')", { "insert into t values (?, 'c')", { 1 } } },
             function(r, e) hl.log("transaction " .. tostring(r) .. " " .. tostring(e ~= nil)) end)
           db:query("select n, s from t order by n; select count(*) c from t", function(r, e)
             hl.log("rows " .. #r.rows .. " " .. r.rows[1].s .. " " .. r.rows[1][1] .. " " .. tostring(r.rows[2].s)
               .. " " .. r.columns[2] .. " sets " .. #r.sets .. " " .. r.sets[2].rows[1].c)
           end)
           db:query("begin", function(r, e) hl.log("begin " .. tostring(e)) end)
           db:query("attach database ? as x", { "/tmp/th-out.db" }, function(r, e) hl.log("attach " .. tostring(r)) end)
           db:query("vacuum into 'out.db'", function(r, e) hl.log("vacuum " .. tostring(r)) end)
           db:query("with recursive c(i) as (select 1 union all select i + 1 from c) select count(*) from c",
             function(r, e) hl.log("endless " .. tostring(r)) end)
           db:query("select 'end'", function() hl.log("over") end)
           hl.log("unknown " .. tostring(pcall(hl.database, "nothing")))"#,
        "over",
    ) else {
        eprintln!(
            "skipped a_query_answers_later_and_a_transaction_is_all_or_nothing: no game folder"
        );
        return;
    };
    for text in [
        "unknown false",
        "wrote nil 2 2 true",
        "transaction nil true",
        "rows 2 a 1 nil s sets 2 2",
        "begin the query left a transaction open",
        "attach nil",
        "vacuum nil",
        "endless nil",
    ] {
        assert_eq!(count(&lines, text), 1, "{text}: {lines:#?}");
    }
}

#[test]
fn text_of_a_player_cannot_change_a_query() {
    let Some(game) = Game::new_or_skip("o3") else {
        return;
    };
    game.write(
        "configs/databases.toml",
        "[main]\ntype = \"sqlite\"\nfile = \"main.db\"\n",
    );
    game.plugin(
        "p",
        r#"local db = hl.database("main")
           db:query("create table t (s text)")
           hl.command{ name = "keep", run = function(p)
             local name = "x'); drop table t; --"
             db:query("insert into t values (?)", { name })
             db:query("insert into t values ('" .. db:escape(name) .. "')")
             db:query("select s from t", function(r, e)
               hl.log("kept " .. #r.rows .. " " .. tostring(r.rows[1].s == name and r.rows[2].s == name))
             end)
           end }"#,
    );
    let mut server = game.start();
    server.wait("p is loaded");
    let guest = server.join("guest", "");
    server.cmd(guest, "keep");
    server.wait("kept 2 true");
    server.stop();
}

#[test]
fn files_stay_inside_the_data_folder() {
    let Some((game, lines)) = data_run(
        "o4",
        r#"assert(hl.file.mkdir("sub"))
           assert(hl.file.write("sub/a.txt", "one\ntwo\n"))
           local h = assert(hl.file.open("sub/a.txt"))
           hl.log("line " .. h:line())
           h:close()
           local b = assert(hl.file.open("n.bin", "w+"))
           b:write_num("i16", -2, 7)
           b:seek("set", 0)
           hl.log("numbers " .. table.concat(b:read_num("i16", 2), ","))
           b:close()
           hl.log("list " .. table.concat(hl.file.list(), ","))
           for _, path in ipairs{ "../p2/a", "/etc/passwd", "sub/../../x", "a\\..\\b", "configs:databases.toml" } do
             local r = hl.file.read(path)
             hl.log("read " .. path .. " " .. tostring(r))
           end
           hl.log("write " .. tostring(hl.file.write("../../out.txt", "x")))
           hl.log("over")"#,
        "over",
    ) else {
        eprintln!("skipped files_stay_inside_the_data_folder: no game folder");
        return;
    };
    for text in [
        "line one",
        "numbers -2,7",
        "read ../p2/a nil",
        "read /etc/passwd nil",
        "read sub/../../x nil",
        "read configs:databases.toml nil",
        "write nil",
    ] {
        assert_eq!(count(&lines, text), 1, "{text}: {lines:#?}");
    }
    assert_eq!(game.read("data/p/sub/a.txt"), "one\ntwo\n");
    assert!(!game.th("out.txt").exists() && !game.dir.join("addons/out.txt").exists());
}

#[test]
fn an_answer_for_a_plugin_that_is_gone_is_dropped() {
    let Some(game) = Game::new_or_skip("o2_gone") else {
        return;
    };
    game.write(
        "configs/databases.toml",
        "[main]\ntype = \"sqlite\"\nfile = \"main.db\"\n",
    );
    game.plugin(
        "p",
        r#"local db = hl.database("main")
           hl.command{ name = "slow", places = { "server" }, run = function()
             db:query("with recursive c(i) as (select 1 union all select i + 1 from c where i < 3000000) select count(*) from c",
               function() hl.log("must not be called") end)
           end }"#,
    );
    let mut server = game.start();
    server.wait("p is loaded");
    server.console("slow");
    server.console("th unload p");
    server.wait("is dropped: the plugin that asked is gone");
    let lines = server.stop();
    assert_eq!(count(&lines, "must not be called"), 0);
}

#[test]
fn admins_of_a_database_count_with_the_file_and_stay_when_it_fails() {
    let Some(game) = Game::new_or_skip("d6_db") else {
        return;
    };
    admins(&game, ADMINS);
    let blocks = guide_blocks(&play::guide());
    let source = &blocks
        .iter()
        .find(|(_, head, _)| head.starts_with("db_admins"))
        .expect("the ready file")
        .2;
    game.write(
        "configs/databases.toml",
        "[admins]\ntype = \"sqlite\"\nfile = \"admins.db\"\n",
    );
    game.plugin("probe", PROBE);
    game.plugin("db_admins", source);
    game.plugin(
        "editor",
        r#"local db = hl.database("admins")
           local function run(sql) db:query(sql, function(r, e) hl.log("done " .. tostring(e)) end) end
           hl.command{ name = "add", places = { "server" }, run = function()
             run("insert into admins (ip, can) values ('127.0.0.1', 'slay, ban')")
           end }
           hl.command{ name = "break_table", places = { "server" }, run = function()
             run("alter table admins rename to gone")
           end }"#,
    );
    let mut server = game.start();
    server.wait("admins from the database: 0");
    let guest = server.join("guest", "");
    server.cmd(guest, "myrights");
    server.wait("rights of 1: map,vote");
    server.console("add");
    server.wait("done nil");
    server.console("reload_admins");
    server.wait("admins from the database: 1");
    server.cmd(guest, "myrights");
    server.wait("rights of 1: ban,map,slay,vote");
    server.console("break_table");
    server.wait("done nil");
    server.console("reload_admins");
    server.wait("admins: ");
    server.cmd(guest, "myrights");
    server.wait("rights of 1: ban,map,slay,vote");
    server.stop();
}

#[test]
fn queued_writes_are_finished_when_the_server_stops() {
    let Some(game) = Game::new_or_skip("o2_stop") else {
        eprintln!("skipped queued_writes_are_finished_when_the_server_stops: no game folder");
        return;
    };
    game.write(
        "configs/databases.toml",
        "[main]\ntype = \"sqlite\"\nfile = \"main.db\"\n",
    );
    game.plugin(
        "p",
        r#"local db = hl.database("main")
           db:query("create table if not exists t (n integer)")
           hl.on_map_start(function()
             db:query("select count(*) c from t", function(r) hl.log("rows " .. r.rows[1].c) end)
           end)
           hl.command{ name = "fill", places = { "server" }, run = function()
             for i = 1, 200 do db:query("insert into t values (?)", { i }) end
             hl.log("queued")
           end }"#,
    );
    let mut server = game.start();
    server.wait("rows 0");
    server.console("fill");
    server.wait("queued");
    server.stop();
    let mut server = game.start();
    server.wait("rows 200");
    server.stop();
}

/// Loads `plugins` with `config` as plugins.toml, waits for each line of `until` in
/// turn, and gives every line.
fn loaded_or_skip(
    test: &str,
    config: &str,
    plugins: &[(&str, &str)],
    until: &[&str],
) -> Option<(Game, Running)> {
    let Some(game) = Game::new_or_skip(test) else {
        eprintln!("skipped {test}: no game folder");
        return None;
    };
    game.write("configs/plugins.toml", config);
    for (name, source) in plugins {
        game.plugin(name, source);
    }
    let mut t = game.start();
    for text in until {
        t.wait(text);
    }
    Some((game, t))
}

#[test]
fn regular_expressions_match_replace_and_stay_within_limits() {
    let source = r##"
        local re = assert(hl.regex([[(?<name>\w+)=(\d+)]], 'i'))
        local m = assert(re:match('set HP=100, ap=50'))
        assert(m[0] == 'HP=100' and m[1] == 'HP' and m[2] == '100' and m.name == 'HP')
        assert(m.from == 5 and m.to == 10)
        assert(#re:all('a=1 b=2 c=3') == 3 and #re:all('a=1 b=2 c=3', 2) == 2)
        assert(re:test('x=1') and not re:test('x=y') and re:match('x') == nil)
        local text, n = re:replace('a=1 b=2', '$2:${name}')
        assert(text == '1:a 2:b' and n == 2, text)
        text = re:replace('a=1 b=2', function(f) return f[1]:upper() end)
        assert(text == 'A B', text)
        assert(hl.regex(hl.regex_escape('a.b*(c)')):test('xx a.b*(c)'))
        assert(hl.regex('^a$', 'm'):test('b\na'))
        for _, bad in ipairs{ '(', '(?=a)', [[(a)\1]], ('a'):rep(2000), [[\w{1000}{1000}]],
            ('('):rep(200) .. ('a'):rep(1) .. (')'):rep(200) } do
          local got, why = hl.regex(bad)
          assert(got == nil and why, bad)
        end
        local started = hl.time()
        assert(not hl.regex('(a+)+$'):test(('a'):rep(16000) .. '!'))
        assert(not pcall(hl.regex('a').test, hl.regex('a'), ('a'):rep(20000)))
        assert(not pcall(function() hl.regex('a'):replace(('a'):rep(1000), ('b'):rep(5000)) end))
        for i = 1, 200 do assert(hl.regex('x' .. i):test('x' .. i)) end
        hl.log('p1 regex done')
    "##;
    let Some((_game, t)) = loaded_or_skip("p1_regex", "", &[("p", source)], &["p1 regex done"])
    else {
        return;
    };
    done(t);
}

#[test]
fn texts_of_all_alphabets_are_cased_classed_and_cut_whole() {
    let source = r##"
        assert(hl.upper('straße ёж') == 'STRASSE ЁЖ')
        assert(hl.lower('ЁЖ ΔΕΛΤΑ') == 'ёж δελτα')
        assert(hl.title('ёж in ПЕЧИ') == 'Ёж In Печи', hl.title('ёж in ПЕЧИ'))
        assert(hl.utf8_len('ёж!') == 3 and #'ёж!' == 5)
        assert(hl.utf8_sub('привет', 2, 3) == 'ри' and hl.utf8_sub('привет', -2) == 'ет')
        assert(hl.utf8_cut('ёжик', 5) == 'ёж' and hl.utf8_cut('ab', 10) == 'ab')
        assert(hl.utf8_cut('😀', 3) == '')
        assert(hl.is_text('Ёжик', 'letter') and not hl.is_text('a1', 'letter'))
        assert(hl.is_text('Ё', 'upper') and hl.is_text('ё', 'lower') and hl.is_text('٣7', 'digit'))
        assert(hl.is_text('a1ж', 'alnum') and hl.is_text(' \t', 'space') and hl.is_text('!?', 'punct'))
        assert(not hl.is_text('', 'letter') and not pcall(hl.is_text, 'a', 'other'))
        assert(hl.utf8_len('\255\254') == 2)
        hl.log('p1 text done')
    "##;
    let Some((_game, t)) = loaded_or_skip("p1_text", "", &[("p", source)], &["p1 text done"])
    else {
        return;
    };
    done(t);
}

#[test]
fn hashes_of_texts_and_of_files_of_the_folder() {
    let source = r##"
        assert(hl.hash('md5', 'abc') == '900150983cd24fb0d6963f7d28e17f72')
        assert(hl.hash('sha1', 'abc') == 'a9993e364706816aba3e25717850c26c9cd0d89d')
        assert(hl.hash('sha256', 'abc') ==
          'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad')
        assert(hl.hash('crc32', 'abc') == '352441c2')
        assert(hl.hash('sha3_256', 'abc') ==
          '3a985da74fe225b2045c172d6bd390bd855f086e3e9d525b46bfe24511431532')
        assert(hl.hash('keccak_256', '') ==
          'c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470')
        assert(not pcall(hl.hash, 'md4', 'abc') and not pcall(hl.hash, 'sha3_100', 'abc'))
        assert(not pcall(hl.hash_file, 'md4', 'abc.txt'))
        assert(hl.hash_file('md5', 'abc.txt') == hl.hash('md5', 'abc'))
        assert(hl.hash_file('md5', 'none.txt') == nil)
        assert(hl.hash_file('md5', '../../../server.cfg') == nil)
        hl.timer(0.1, function()
          hl.hash_file('crc32', 'abc.txt', function(h) hl.log('p1 file ' .. tostring(h)) end)
        end)
    "##;
    let Some(game) = Game::new_or_skip("p1_hash") else {
        return;
    };
    game.plugin("p", source);
    game.write("data/p/abc.txt", "abc");
    let mut t = game.start();
    t.wait("p1 file 352441c2");
    done(t);
}

/// A database of one entry for all addresses below 128.0.0.0, in the form of the
/// GeoLite2 city file.
fn geo_file() -> Vec<u8> {
    fn head(out: &mut Vec<u8>, kind: u8, size: usize) {
        let (first, extended) = if kind > 7 {
            (0, Some(kind - 7))
        } else {
            (kind << 5, None)
        };
        let size_bits = size.min(29) as u8;
        out.push(first | size_bits);
        out.extend(extended);
        if size >= 29 {
            out.push((size - 29) as u8);
        }
    }
    fn text(out: &mut Vec<u8>, s: &str) {
        head(out, 2, s.len());
        out.extend(s.as_bytes());
    }
    fn map(out: &mut Vec<u8>, pairs: &[(&str, Vec<u8>)]) {
        head(out, 7, pairs.len());
        for (key, value) in pairs {
            text(out, key);
            out.extend(value);
        }
    }
    let t = |s: &str| {
        let mut out = Vec::new();
        text(&mut out, s);
        out
    };
    let m = |pairs: &[(&str, Vec<u8>)]| {
        let mut out = Vec::new();
        map(&mut out, pairs);
        out
    };
    let number = |kind: u8, bytes: &[u8]| {
        let mut out = Vec::new();
        head(&mut out, kind, bytes.len());
        out.extend(bytes);
        out
    };
    let names = |en: &str, de: &str| m(&[("de", t(de)), ("en", t(en))]);
    let mut regions = Vec::new();
    head(&mut regions, 11, 1);
    regions.extend(m(&[
        ("iso_code", t("BY")),
        ("names", names("Bavaria", "Bayern")),
    ]));
    let entry = m(&[
        ("city", m(&[("names", names("Munich", "München"))])),
        (
            "continent",
            m(&[("code", t("EU")), ("names", names("Europe", "Europa"))]),
        ),
        (
            "country",
            m(&[
                ("iso_code", t("DE")),
                ("names", names("Germany", "Deutschland")),
            ]),
        ),
        (
            "location",
            m(&[
                ("latitude", number(3, &48.0f64.to_be_bytes())),
                ("longitude", number(3, &11.0f64.to_be_bytes())),
                ("time_zone", t("Europe/Berlin")),
            ]),
        ),
        ("subdivisions", regions),
    ]);
    // One node: the left half leads to the entry, the right half nowhere.
    let mut out = vec![0, 0, 17, 0, 0, 1];
    out.extend([0; 16]);
    out.extend(entry);
    out.extend(b"\xab\xcd\xefMaxMind.com");
    let mut languages = Vec::new();
    head(&mut languages, 11, 1);
    text(&mut languages, "en");
    out.extend(m(&[
        ("binary_format_major_version", number(5, &[2])),
        ("binary_format_minor_version", number(5, &[])),
        ("build_epoch", number(9, &[1])),
        ("database_type", t("GeoLite2-City")),
        ("description", m(&[("en", t("test"))])),
        ("ip_version", number(5, &[4])),
        ("languages", languages),
        ("node_count", number(6, &[1])),
        ("record_size", number(5, &[24])),
    ]));
    out
}

#[test]
fn geo_gives_the_place_of_an_address_from_the_owners_file() {
    let source = r##"
        local at = assert(hl.geo('1.2.3.4:27005', 'en'))
        assert(at.code == 'DE' and at.code3 == 'DEU' and at.country == 'Germany')
        assert(at.continent_code == 'EU' and at.continent == 'Europe')
        assert(at.region_code == 'BY' and at.region == 'Bavaria' and at.city == 'Munich')
        assert(at.time_zone == 'Europe/Berlin' and at.latitude == 48 and at.longitude == 11)
        local de = hl.geo('::ffff:1.2.3.4', 'de')
        assert(de.city == 'München' and de.country == 'Deutschland')
        assert(hl.geo('1.2.3.4', 'xx').city == 'Munich')
        assert(hl.geo('200.1.1.1') == nil and hl.geo('not an address') == nil)
        assert(hl.geo(5) == nil)
        assert(hl.geo_distance(at, '1.0.0.1') == 0)
        local far = hl.geo_distance(at, { latitude = 52, longitude = 13 })
        assert(far > 450 and far < 480, far)
        assert(hl.geo_distance(at, '200.1.1.1') == nil)
        hl.log('q1 done')
    "##;
    let Some(game) = Game::new_or_skip("q1_geo") else {
        return;
    };
    game.plugin("p", source);
    std::fs::create_dir_all(game.th("data")).expect("dirs");
    std::fs::write(game.th("data/GeoLite2-City.mmdb"), geo_file()).expect("write");
    let mut t = game.start();
    t.wait("q1 done");
    done(t);
}

#[test]
fn geo_without_a_file_is_nil_and_says_so_once() {
    let source = r##"
        for i = 1, 5 do assert(hl.geo('1.2.3.4') == nil) end
        hl.log('q1 none done')
    "##;
    let Some((_game, t)) = loaded_or_skip("q1_none", "", &[("p", source)], &["q1 none done"])
    else {
        return;
    };
    let lines = done(t);
    assert_eq!(count(&lines, "there is no .mmdb file"), 1, "{lines:#?}");
}

/// A TCP server on 127.0.0.1: answers `hello` to each, then reports what it read until
/// the other side closed.
fn echo() -> (u16, std::sync::mpsc::Receiver<String>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    let (tell, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let tell = tell.clone();
            std::thread::spawn(move || {
                let _ = stream.write_all(b"hello");
                let mut all = Vec::new();
                let _ = stream.read_to_end(&mut all);
                let _ = tell.send(String::from_utf8_lossy(&all).into_owned());
            });
        }
    });
    (port, heard)
}

#[test]
fn a_socket_needs_the_owner_and_stays_in_the_list() {
    let (port, heard) = echo();
    let udp = std::net::UdpSocket::bind("127.0.0.1:0").expect("bind");
    let udp_port = udp.local_addr().expect("address").port();
    std::thread::spawn(move || {
        let mut buf = [0; 100];
        while let Ok((n, from)) = udp.recv_from(&mut buf) {
            let _ = udp.send_to(&buf[..n], from);
        }
    });
    let off = format!(
        r##"
        local s, why = hl.socket{{ host = '127.0.0.1', port = {port} }}
        assert(s == nil and why:find('the network is off'), why)
        hl.log('q2 off done')
    "##
    );
    let refused = format!(
        r##"
        local function try(name, host)
          assert(hl.socket{{ host = host, port = {port},
            on_connect = function() hl.log('q2 BAD ' .. name) end,
            on_close = function(_, e) hl.log('q2 ' .. name .. ': ' .. tostring(e)) end }})
        end
        hl.timer(0.1, function()
          try('unlisted', 'localhost')
          try('mapped', '::ffff:127.0.0.1')
          try('loopback', '127.0.0.1')
        end)
    "##
    );
    let on = format!(
        r##"
        hl.timer(0.1, function()
          assert(hl.socket{{ host = '127.0.0.1', port = {port},
            on_connect = function(s) assert(s:send('from the plugin')) end,
            on_data = function(s, bytes) hl.log('q2 data ' .. bytes); s:close()
              assert(not s:send('late')) end }})
          assert(hl.socket{{ type = 'udp', host = '127.0.0.1', port = {udp_port},
            on_connect = function(s) s:send('datagram') end,
            on_data = function(s, bytes) hl.log('q2 udp ' .. bytes) end }})
        end)
    "##
    );
    let config = "[any]\nnetwork = true\n[on]\nnetwork = [\"127.0.0.1\"]\n";
    let Some((_game, mut t)) = loaded_or_skip(
        "q2_socket",
        config,
        &[("off", &off), ("any", &refused), ("on", &on)],
        &[],
    ) else {
        return;
    };
    // The order of the answers is not fixed.
    let want = [
        "q2 off done",
        "q2 unlisted:",
        "q2 mapped:",
        "q2 loopback:",
        "q2 data hello",
        "q2 udp datagram",
    ];
    t.server.run_until(20, |_, lines, _| {
        want.iter()
            .all(|w| lines.iter().any(|(_, l)| l.contains(w)))
    });
    assert_eq!(
        heard
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the server saw the end"),
        "from the plugin"
    );
    let lines = done(t);
    for w in want {
        assert_eq!(count(&lines, w), 1, "{w}: {lines:#?}");
    }
    assert_eq!(count(&lines, "which is not allowed"), 3, "{lines:#?}");
    assert_eq!(count(&lines, "q2 BAD"), 0, "{lines:#?}");
}

#[test]
fn unloading_a_plugin_closes_its_sockets() {
    let (port, heard) = echo();
    let source = format!(
        r##"
        hl.timer(0.1, function()
          hl.socket{{ host = '127.0.0.1', port = {port},
            on_data = function() hl.log('q2 open') end }}
        end)
    "##
    );
    let config = "[p]\nnetwork = [\"127.0.0.1\"]\n";
    let Some((_game, mut t)) = loaded_or_skip("q2_unload", config, &[("p", &source)], &["q2 open"])
    else {
        return;
    };
    let wait = std::time::Duration::from_secs(10);
    assert!(heard.try_recv().is_err(), "it is still open");
    t.console("th unload p");
    t.run();
    assert_eq!(heard.recv_timeout(wait).expect("closed"), "");
    done(t);
}

/// A web server on 127.0.0.1 with a page and two redirects that leave the list.
fn web() -> u16 {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { break };
            std::thread::spawn(move || {
                let mut from = BufReader::new(stream.try_clone().expect("clone"));
                let (mut first, mut line, mut length) = (String::new(), String::new(), 0);
                let _ = from.read_line(&mut first);
                while from.read_line(&mut line).is_ok_and(|n| n > 2) {
                    if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap_or(0);
                    }
                    line.clear();
                }
                let mut body = vec![0; length];
                let _ = from.read_exact(&mut body);
                let body = String::from_utf8_lossy(&body);
                let path = first.split(' ').nth(1).unwrap_or("");
                let to = |url: String| format!("302 Found\r\nLocation: {url}");
                let (status, body) = match path {
                    "/name" => (to(format!("http://localhost:{port}/page")), String::new()),
                    "/address" => (to(format!("http://127.0.0.2:{port}/page")), String::new()),
                    "/here" => (to("/page".to_string()), String::new()),
                    "/big" => ("200 OK".to_string(), "x".repeat(2 << 20)),
                    _ => ("200 OK".to_string(), format!("page {body}")),
                };
                let mut stream = stream;
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    port
}

#[test]
fn http_checks_every_redirect_again() {
    let port = web();
    let source = format!(
        r##"
        local base = 'http://127.0.0.1:{port}'
        local function show(what)
          return function(r, e)
            hl.log('q2 ' .. what .. ': ' .. (r and (r.status .. ' ' .. r.body) or e) .. ';')
          end
        end
        hl.timer(0.1, function()
          hl.http.get(base .. '/here', show('here'))
          hl.http.post(base .. '/page', 'sent', {{ headers = {{ ['X-A'] = 'b' }} }}, show('post'))
          hl.http.get(base .. '/name', show('name'))
          hl.http.get(base .. '/address', show('address'))
          hl.http.get(base .. '/big', show('big'))
          assert(not pcall(hl.http.get, 'file:///etc/passwd', show('file')))
        end)
    "##
    );
    let config = "[p]\nnetwork = [\"127.0.0.1\"]\n";
    let Some((_game, mut t)) = loaded_or_skip("q2_http", config, &[("p", &source)], &[]) else {
        return;
    };
    let want = [
        "q2 here: 200 page ;",
        "q2 post: 200 page sent;",
        "q2 name: io: localhost is not in this plugin's network list;",
        "q2 address: io: 127.0.0.2 is not in this plugin's network list;",
        "q2 big:",
    ];
    t.server.run_until(20, |_, lines, _| {
        want.iter()
            .all(|w| lines.iter().any(|(_, l)| l.contains(w)))
    });
    let lines = done(t);
    for w in want {
        assert_eq!(count(&lines, w), 1, "{w}: {lines:#?}");
    }
    assert_eq!(count(&lines, "q2 big: 200"), 0);
}

/// An HTTPS server on 127.0.0.1 with a certificate for `localhost`, made now and signed
/// by an authority made now. Gives the port, the authority and the requests it read.
fn https() -> (u16, String, Arc<AtomicUsize>) {
    use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
    use std::io::{BufRead, BufReader, Write};
    let (authority, issuer) = authority();
    let key = rcgen::KeyPair::generate().expect("a key");
    let leaf = rcgen::CertificateParams::new(vec!["localhost".to_string()])
        .expect("a name")
        .signed_by(&key, &issuer)
        .expect("a certificate");
    // The provider of the server's own requests.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("versions")
        .with_no_client_auth()
        .with_single_cert(
            vec![leaf.der().clone()],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der())),
        )
        .expect("a server");
    let config = Arc::new(config);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    let requests = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&requests);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { break };
            let tls = rustls::ServerConnection::new(Arc::clone(&config)).expect("tls");
            let mut from = BufReader::new(rustls::StreamOwned::new(tls, stream));
            let mut line = String::new();
            // A client that refuses the certificate ends the connection here.
            while from.read_line(&mut line).is_ok_and(|n| n > 0) && !line.ends_with("\r\n\r\n") {}
            if !line.ends_with("\r\n\r\n") {
                continue;
            }
            count.fetch_add(1, SeqCst);
            let tls = from.get_mut();
            let _ = tls.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nsealed",
            );
            tls.conn.send_close_notify();
            let _ = tls.flush();
        }
    });
    (port, authority, requests)
}

/// A certificate authority of the test's own, as PEM text and as a signer.
fn authority() -> (String, rcgen::Issuer<'static, rcgen::KeyPair>) {
    let key = rcgen::KeyPair::generate().expect("a key");
    let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).expect("no names");
    params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let pem = params.self_signed(&key).expect("an authority").pem();
    (pem, rcgen::Issuer::new(params, key))
}

/// What the server of `q2_https_...` is to see, `port:sealed` or `port:refused`.
const HTTPS_CHILD: &str = "TINYHLDS_TEST_HTTPS";

/// The server's side of the HTTPS test, in a process of its own, so that the variable
/// that names the trusted certificates reaches no other test.
fn https_server(spec: &str) {
    let (port, want) = spec.split_once(':').expect("port and outcome");
    let source = format!(
        r##"
        local function show(what)
          return function(r, e)
            hl.log('q2 ' .. what .. ': ' .. (r and (r.status .. ' ' .. r.body) or e) .. ';')
          end
        end
        hl.timer(0.1, function()
          hl.http.get('https://localhost:{port}/', show('name'))
          hl.http.get('https://127.0.0.1:{port}/', show('address'))
        end)
    "##
    );
    let config = "[p]\nnetwork = [\"localhost\", \"127.0.0.1\"]\n";
    let Some((_game, mut t)) = loaded_or_skip("q2_https", config, &[("p", &source)], &[]) else {
        panic!("the parent found a game folder");
    };
    t.server.run_until(20, |_, lines, _| {
        ["q2 name:", "q2 address:"]
            .iter()
            .all(|w| lines.iter().any(|(_, l)| l.contains(w)))
    });
    let lines = done(t);
    let line = |what: &str| {
        lines
            .iter()
            .find(|(_, l)| l.contains(what))
            .unwrap_or_else(|| panic!("no {what} in {lines:#?}"))
            .1
            .clone()
    };
    if want == "sealed" {
        assert!(
            line("q2 name:").contains("q2 name: 200 sealed;"),
            "{lines:#?}"
        );
        // The certificate names `localhost` only.
        assert!(line("q2 address:").contains("certificate"), "{lines:#?}");
    } else {
        for what in ["q2 name:", "q2 address:"] {
            assert!(
                line(what).contains("invalid peer certificate"),
                "{lines:#?}"
            );
        }
    }
}

#[test]
fn https_takes_only_a_certificate_that_the_system_trusts() {
    let test = "https_takes_only_a_certificate_that_the_system_trusts";
    if let Ok(spec) = std::env::var(HTTPS_CHILD) {
        return https_server(&spec);
    }
    if common::game_dir_or_skip(test).is_none() {
        eprintln!("skipped {test}: no game folder");
        return;
    }
    let (port, trusted, requests) = https();
    let file = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("q2-https-authority.pem");
    // The authority of the test, another one, and what the machine itself trusts.
    let other = authority().0;
    for (roots, want, read) in [
        (Some(&trusted), "sealed", 1),
        (Some(&other), "refused", 1),
        (None, "refused", 1),
    ] {
        // Windows takes its roots from its own store, which a test cannot add to: only the
        // refusals are tried there, and no request is read.
        if cfg!(windows) && want == "sealed" {
            continue;
        }
        let read = if cfg!(windows) { 0 } else { read };
        let mut child = std::process::Command::new(std::env::current_exe().expect("this test"));
        child
            .args([test, "--exact", "--nocapture"])
            .env(HTTPS_CHILD, format!("{port}:{want}"))
            .env_remove("SSL_CERT_FILE")
            .env_remove("SSL_CERT_DIR");
        if let Some(pem) = roots {
            std::fs::write(&file, pem).expect("write");
            child.env("SSL_CERT_FILE", &file);
        }
        let out = child.output().expect("run");
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && said.contains("1 passed"),
            "{want}: {said}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(requests.load(SeqCst), read, "{want}");
    }
    let _ = std::fs::remove_file(file);
}

#[test]
fn a_plugin_has_16_connections_and_the_server_64() {
    let (port, _heard) = echo();
    let source = format!(
        r##"
        hl.timer(0.1, function()
          local n, why = 0, nil
          for _ = 1, 20 do
            local s
            s, why = hl.socket{{ host = '127.0.0.1', port = {port} }}
            if not s then break end
            n = n + 1
          end
          local ok, e = hl.http.get('http://127.0.0.1:{port}/', function() end)
          hl.log('q2 opened ' .. n .. ': ' .. tostring(why)
            .. ' / ' .. tostring(ok) .. ' ' .. tostring(e) .. ';')
        end)
    "##
    );
    let config = "[any]\nnetwork = [\"127.0.0.1\"]\n";
    let names = ["a", "b", "c", "d", "e"];
    let plugins: Vec<_> = names.iter().map(|n| (*n, source.as_str())).collect();
    let config = names
        .iter()
        .map(|n| config.replace("any", n))
        .collect::<String>();
    let Some((_game, mut t)) = loaded_or_skip("q2_many", &config, &plugins, &[]) else {
        return;
    };
    t.server
        .run_until(20, |_, lines, _| count(lines, "q2 opened ") == names.len());
    let lines = done(t);
    let refused = "too many connections are open / nil too many connections are open;";
    assert_eq!(count(&lines, refused), 5, "{lines:#?}");
    assert_eq!(
        count(&lines, &format!("q2 opened 16: {refused}")),
        4,
        "{lines:#?}"
    );
    assert_eq!(
        count(&lines, &format!("q2 opened 0: {refused}")),
        1,
        "{lines:#?}"
    );
}

#[test]
fn a_slow_server_times_out_and_a_long_answer_is_refused() {
    // Takes connections and never says a word.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let slow = silent.local_addr().expect("address").port();
    std::thread::spawn(move || {
        let held: Vec<_> = silent.incoming().take(8).collect();
        drop(held);
    });
    let port = web();
    let source = format!(
        r##"
        local ticks = 0
        hl.timer(0.1, function()
          hl.timer(0.1, function() ticks = ticks + 1 end, true)
          hl.http.get('http://127.0.0.1:{slow}/', {{ timeout = 1 }}, function(r, e)
            hl.log('q2 slow: ' .. tostring(r) .. ' ' .. tostring(e) .. ' ticked ' .. tostring(ticks >= 5))
          end)
          hl.http.get('http://127.0.0.1:{port}/big', function(r, e)
            hl.log('q2 big: ' .. tostring(r) .. ' ' .. tostring(e))
          end)
        end)
    "##
    );
    let config = "[p]\nnetwork = [\"127.0.0.1\"]\n";
    let Some((_game, mut t)) = loaded_or_skip("q2_slow", config, &[("p", &source)], &[]) else {
        return;
    };
    t.server.run_until(20, |_, lines, _| {
        count(lines, "q2 slow:") == 1 && count(lines, "q2 big:") == 1
    });
    let lines = done(t);
    assert_eq!(count(&lines, "q2 slow: nil timeout"), 1, "{lines:#?}");
    assert_eq!(count(&lines, " ticked true"), 1, "{lines:#?}");
    assert_eq!(count(&lines, "q2 big: nil "), 1, "{lines:#?}");
    assert_eq!(count(&lines, "limit"), 1, "{lines:#?}");
}

/// The MariaDB or MySQL server of TINYHLDS_MYSQL, `mysql://user:password@address:port/db`,
/// behind a relay of the test's own that can drop every connection. The user may make
/// and drop tables there. Without the variable the test is skipped.
struct Mysql {
    entry: String,
    open: Arc<Mutex<Vec<TcpStream>>>,
}

impl Mysql {
    fn new_or_skip(test: &str) -> Option<Mysql> {
        let Ok(url) = std::env::var("TINYHLDS_MYSQL") else {
            eprintln!("skipped {test}: TINYHLDS_MYSQL is not set");
            return None;
        };
        let parts = || {
            let (login, place) = url.strip_prefix("mysql://")?.rsplit_once('@')?;
            let (user, password) = login.split_once(':')?;
            let (address, database) = place.split_once('/')?;
            Some((user, password, address.to_string(), database))
        };
        // The variable holds a password, so no message shows it.
        let (user, password, address, database) = parts().expect("TINYHLDS_MYSQL is a URL");
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("address").port();
        let open = Arc::new(Mutex::new(Vec::new()));
        let held = Arc::clone(&open);
        std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                let server = TcpStream::connect(&address).expect("the database server");
                for (from, to) in [(&client, &server), (&server, &client)] {
                    let (mut from, mut to) = (
                        from.try_clone().expect("clone"),
                        to.try_clone().expect("clone"),
                    );
                    held.lock()
                        .expect("lock")
                        .push(from.try_clone().expect("clone"));
                    std::thread::spawn(move || {
                        let _ = std::io::copy(&mut from, &mut to);
                        let _ = to.shutdown(Shutdown::Both);
                    });
                }
            }
        });
        let entry = format!(
            "type = \"mysql\"\nhost = \"127.0.0.1\"\nport = {port}\nuser = {user:?}\n\
             password = {password:?}\ndatabase = {database:?}\n"
        );
        Some(Mysql { entry, open })
    }

    /// Drops every connection, as a server or a network that goes away does.
    fn cut(&self) {
        for stream in self.open.lock().expect("lock").drain(..) {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    /// A game with `plugins` and the database `t`. The file with the password goes
    /// with the test.
    fn game_or_skip(&self, test: &str, plugins: &[(&str, &str)]) -> Option<(Game, Running)> {
        let Some(game) = Game::new_or_skip(test) else {
            eprintln!("skipped {test}: no game folder");
            return None;
        };
        game.write("configs/databases.toml", &format!("[t]\n{}", self.entry));
        for (name, source) in plugins {
            game.plugin(name, source);
        }
        let t = game.start();
        Some((game, t))
    }
}

#[test]
fn mariadb_gives_values_back_as_they_went_in() {
    let Some(server) = Mysql::new_or_skip("o2_mariadb_values") else {
        return;
    };
    let source = r##"
        local db = hl.database('t')
        local function run(sql, values, done)
          db:query(sql, values, function(r, e)
            if not r then return hl.log_error('o2 ' .. sql:sub(1, 20) .. ': ' .. e) end
            if done then done(r) end
          end)
        end
        local names = { 'name', 'at', 'day', 'span', 'fine', 'whole', 'exact', 'lowest',
          'huge', 'money', 'real', 'small', 'gone' }
        local put = { 'Zażółć gęślą jaźń 日本語 🎮 o\'Hara \\ "q" %s', '2026-03-29 02:30:00',
          '1970-01-01', '-838:59:59', '2026-12-31 23:59:59.012345', 9007199254740992,
          '9007199254740993', '-9223372036854775808', '18446744073709551615',
          '12345678901234567890.0123456789', 0.1, 0.5, hl.json.null }
        -- A whole number that Lua cannot hold exactly comes as its text.
        local want = { put[1], put[2], put[3], put[4], put[5], 9007199254740992,
          '9007199254740993', '-9223372036854775808', '18446744073709551615',
          put[10], 0.1, 0.5 }
        local function check(how, r)
          local row = r.rows[1]
          assert(#r.rows == 1 and #r.columns == #names, how)
          for i, name in ipairs(names) do
            if row[name] ~= want[i] then
              hl.log_error('o2 ' .. how .. ' ' .. name .. ': ' .. type(row[name]) .. ' ' .. tostring(row[name]))
            end
            assert(row[i] == row[name])
          end
          hl.log('o2 checked ' .. how)
        end
        run('drop table if exists th_values')
        run([[create table th_values (id int primary key auto_increment, name varchar(100),
          at datetime, day date, span time, fine datetime(6), whole bigint, exact bigint,
          lowest bigint, huge bigint unsigned, money decimal(30,10), `real` double, small float,
          gone text) character set utf8mb4]])
        local marks = string.rep('?', #names, ',')
        run('insert into th_values values (null,' .. marks .. ')', put, function(r)
          assert(r.affected == 1 and r.insert_id == 1)
        end)
        local list = 'select `' .. table.concat(names, '`,`') .. '` from th_values'
        -- With a value it is a prepared statement, without one plain text.
        run(list .. ' where id = ?', { 1 }, function(r) check('prepared', r) end)
        run(list, nil, function(r) check('plain', r) end)
        -- Text put into a query by hand, and a value that no column takes.
        run("select name = '" .. db:escape(put[1]) .. "' as same from th_values", nil, function(r)
          assert(r.rows[1].same == 1)
          hl.log('o2 checked escape')
        end)
        db:transaction({ 'delete from th_values', 'insert into no_such_table values (1)' },
          function(r, e) assert(not r and e:find('no_such_table'), e) end)
        run('select count(*) as n from th_values', nil, function(r)
          assert(r.rows[1].n == 1)
          hl.log('o2 checked transaction')
        end)
        run('select 1 as a; select 2 as b', nil, function(r)
          assert(r.sets and #r.sets == 2 and r.sets[2].rows[1].b == 2, hl.json.encode(r))
          hl.log('o2 checked sets')
        end)
        run('drop table th_values', nil, function() hl.log('o2 done') end)
    "##;
    let Some((game, mut t)) = server.game_or_skip("o2_mariadb_values", &[("p", source)]) else {
        return;
    };
    t.server
        .run_until(30, |_, lines, _| count(lines, "o2 done") > 0);
    let lines = done(t);
    let _ = std::fs::remove_file(game.th("configs/databases.toml"));
    assert!(errors(&lines).is_empty(), "{:#?}", errors(&lines));
    for what in ["prepared", "plain", "escape", "transaction", "sets"] {
        assert_eq!(
            count(&lines, &format!("o2 checked {what}")),
            1,
            "{what}: {lines:#?}"
        );
    }
}

#[test]
fn mariadb_a_lost_connection_is_an_error_and_the_next_query_connects_again() {
    let Some(server) = Mysql::new_or_skip("o2_mariadb_lost") else {
        return;
    };
    let source = r##"
        local db = hl.database('t')
        local function say(what)
          return function(r, e)
            hl.log('o2 ' .. what .. ': ' .. (r and 'fine ' .. tostring(r.rows[1] and r.rows[1].n)
              or 'failed ' .. tostring(e)) .. ';')
          end
        end
        db:query('drop table if exists th_lost')
        db:query('create table th_lost (n int) engine = InnoDB', say('made'))
        local step = 0
        hl.command{ name = 'o2_next', places = { 'server' }, run = function()
          step = step + 1
          if step == 1 then
            db:query('select sleep(5) as n', say('slept'))
            db:query('select 7 as n', say('after'))
          elseif step == 2 then
            db:transaction({ 'insert into th_lost values (1)', 'select sleep(5)' }, say('both'))
            db:query('select count(*) as n from th_lost', say('left'))
          else
            db:query('drop table th_lost', say('dropped'))
          end
        end }
    "##;
    let Some((game, mut t)) = server.game_or_skip("o2_mariadb_lost", &[("p", source)]) else {
        return;
    };
    t.wait("o2 made: fine");
    for (then, first) in [("o2 after:", "o2 slept:"), ("o2 left:", "o2 both:")] {
        t.console("o2_next");
        // Long enough for the query to be at the server, far less than it sleeps.
        std::thread::sleep(Duration::from_secs(1));
        let began = Instant::now();
        server.cut();
        t.server.run_until(20, |_, lines, _| count(lines, then) > 0);
        assert!(began.elapsed() < Duration::from_secs(3), "{then}");
        let mut lines = Vec::new();
        t.server.run_until(20, |_, all, _| {
            lines = all.to_vec();
            true
        });
        assert_eq!(count(&lines, &format!("{first} failed ")), 1, "{lines:#?}");
    }
    t.console("o2_next");
    t.server
        .run_until(20, |_, lines, _| count(lines, "o2 dropped:") > 0);
    let lines = done(t);
    let _ = std::fs::remove_file(game.th("configs/databases.toml"));
    assert_eq!(count(&lines, "o2 after: fine 7;"), 1, "{lines:#?}");
    // The half of the transaction that ran is gone with the connection.
    assert_eq!(count(&lines, "o2 left: fine 0;"), 1, "{lines:#?}");
}

#[test]
fn a_library_passes_plain_values_and_turns_failures_into_errors() {
    let bank = r##"
        local kept = 0
        hl.provide('bank', {
          add = function(n) kept = kept + n; return kept end,
          echo = function(...) return ... end,
          fail = function() error({ deep = { } }) end,
          text = function() error('no money') end,
          loop = function() while true do end end,
          cycle = function() local t = {} t.t = t return t end,
          fun = function() return { print } end,
          back = function(n) local shop = hl.use('shop') return shop.down(n) end,
        })
    "##;
    // Loaded before its library by name.
    let shop = r##"
        local bank = hl.use('bank')
        hl.provide('shop', { down = function(n) return bank.back(n + 1) end })
        assert(hl.use('nothing', { optional = true }) == nil)
        hl.timer(0.1, function()
          assert(bank.add(2) == 2 and bank.add(3) == 5)
          local a, b, c, d = bank.echo({ 1, 'two', x = { y = true } }, nil, false, 1.5)
          assert(a[1] == 1 and a[2] == 'two' and a.x.y == true and b == nil and c == false and d == 1.5)
          local function fails(want, fn, ...)
            local ok, e = pcall(fn, ...)
            assert(not ok, want)
            assert(tostring(e):find(want, 1, true), tostring(e))
          end
          local ring = {} ring[1] = ring
          fails('hl.use', bank.echo, ring)
          fails('hl.use', bank.echo, print)
          local deep = {} for i = 1, 100 do deep = { deep } end
          fails('hl.use', bank.echo, deep)
          fails('the answer', bank.cycle)
          fails('the answer', bank.fun)
          fails('bank', bank.fail)
          fails('no money', bank.text)
          fails('too deep', bank.back, 0)
          fails('no such function', bank.none)
          assert(bank.add(1) == 6)
          hl.log('r1 calls done')
        end)
        hl.command{ name = 'r1_again', places = { 'server' }, run = function()
          local ok, e = pcall(bank.add, 1)
          hl.log('r1 again ' .. tostring(ok) .. ' ' .. tostring(e) .. ';')
        end }
        hl.command{ name = 'r1_loop', places = { 'server' }, run = function()
          local ok, e = pcall(bank.loop)
          hl.log('r1 loop ' .. tostring(ok) .. ' ' .. tostring(e) .. ';')
        end }
    "##;
    let Some((_game, mut t)) = loaded_or_skip(
        "r1_library",
        "",
        &[("shop", shop), ("zbank", bank)],
        &["r1 calls done"],
    ) else {
        return;
    };
    let say = |t: &mut Running, line: &str, want: &str| {
        for part in line.split("; ") {
            t.console(part);
            t.run();
        }
        let got = t.wait("r1 ");
        assert!(got.contains(want), "{line}: {got}");
    };
    say(&mut t, "th pause zbank; r1_again", "false");
    say(&mut t, "th unpause zbank; r1_again", "true");
    say(&mut t, "th reload zbank; r1_again", "true 1;");
    say(&mut t, "r1_loop", "deadline");
    say(&mut t, "r1_again", "zbank is paused");
    say(
        &mut t,
        "th unload zbank; r1_again",
        "no running plugin offers bank",
    );
    t.stop();
}

#[test]
fn handles_and_words_in_use_follow_a_reload() {
    // Called often enough that all of it runs as compiled code before the reload.
    let user = r##"
        local words, asked = hl.use('words'), hl.event('ask')
        local last
        hl.on_start_frame(function()
          local now
          for i = 1, 60 do
            local ok, said = pcall(words.say, 'x')
            local answers = asked:fire(i)
            local first = answers[1] and answers[1].value or 'none'
            now = (ok and said or 'gone') .. ' ' .. first .. ' ' .. hl.t(0, 'word')
          end
          if now ~= last then hl.log('heard ' .. now) last = now end
        end)
    "##;
    let words = |n: u32| {
        format!(
            "hl.provide('words', {{ say = function(s) return s .. {n} end }})
             hl.on_event('ask', function(i) return 'answer{n}' end)"
        )
    };
    let Some(game) = Game::new_or_skip("r1_reload") else {
        return;
    };
    game.plugin("user", user);
    game.plugin("words", &words(1));
    game.write("lang/en.toml", "word = \"yes\"\n");
    game.write("lang/de.toml", "word = \"ja\"\n");
    let mut t = game.start();
    t.wait("heard x1 answer1 yes");
    t.run();
    game.plugin("words", &words(2));
    t.console("th reload words");
    t.wait("heard x2 answer2 yes");
    t.run();
    game.write("configs/th.toml", "language = \"de\"\n");
    t.console("th reload configs");
    t.wait("heard x2 answer2 ja");
    t.run();
    t.console("th pause words");
    t.wait("none ja");
    t.stop();
}

#[test]
fn time_in_a_library_counts_for_its_provider() {
    let library = r##"
        hl.provide('slow', { work = function()
          local x = 0
          for i = 1, 2e5 do x = x + i % 7 end
          return x > 0
        end })
    "##;
    let caller = r##"
        local slow = hl.use('slow')
        hl.command{ name = 'r1_work', places = { 'server' }, run = function()
          assert(slow.work())
          hl.log('r1 worked')
        end }
    "##;
    let Some((_game, mut t)) = loaded_or_skip(
        "r1_time",
        "",
        &[("caller", caller), ("zslow", library)],
        &[],
    ) else {
        return;
    };
    t.run();
    t.console("r1_work");
    t.wait("r1 worked");
    t.run();
    let lines = t.stop();
    let over: Vec<_> = lines
        .iter()
        .filter(|(_, l)| l.contains("over budget"))
        .collect();
    assert!(over.iter().any(|(_, l)| l.contains("zslow")), "{lines:#?}");
    assert!(!over.iter().any(|(_, l)| l.contains("caller")), "{over:?}");
}

#[test]
fn an_object_takes_another_class() {
    let source = r##"
        hl.timer(0.1, function()
          local e = hl.create_entity('info_target')
          hl.set_class(e, 'my_flag')
          assert(hl.classname(e) == 'my_flag')
          assert(hl.find{ class = 'my_flag' }[1] == e)
          for _, bad in ipairs{ { 1, 'x' }, { e, '' }, { e, 'player' }, { e, 'worldspawn' } } do
            assert(not pcall(hl.set_class, bad[1], bad[2]), bad[2])
          end
          assert(hl.classname(e) == 'my_flag')
          -- Named twice before it spawns: it still spawns, under the last name.
          hl.set_class(e, 'my_banner')
          hl.timer(0.2, function()
            assert(hl.classname(e) == 'my_banner', hl.classname(e))
            assert(hl.find{ class = 'my_banner' }[1] == e)
            hl.log('i1 class done')
          end)
        end)
    "##;
    let Some((_game, t)) = loaded_or_skip("i1_class", "", &[("p", source)], &["i1 class done"])
    else {
        return;
    };
    t.stop();
}

#[test]
fn needs_decide_the_order_and_a_circle_is_named() {
    let Some(game) = Game::new_or_skip("r1_order") else {
        return;
    };
    game.plugin("a", "hl.log('r1 loaded a ' .. hl.use('words').hi())");
    game.write("scripting/a/plugin.toml", "needs = [\"words\"]\n");
    game.plugin(
        "b",
        "hl.provide('words', { hi = function() return 'hi' end })",
    );
    game.write("scripting/b/plugin.toml", "provides = [\"words\"]\n");
    game.plugin("c", "hl.log('c must not run')");
    game.write("scripting/c/plugin.toml", "needs = [\"d\"]\n");
    game.plugin("d", "hl.log('d must not run')");
    game.write("scripting/d/plugin.toml", "needs = [\"c\"]\n");
    game.plugin("e", "hl.use('nobody') hl.log('e must not run')");
    let mut t = game.start();
    t.wait("r1 loaded a hi");
    t.run();
    let lines = t.stop();
    assert!(count(&lines, "in a circle: c -> d -> c") > 0, "{lines:#?}");
    assert!(count(&lines, "needs the library nobody") > 0, "{lines:#?}");
    assert_eq!(count(&lines, "must not run"), 0, "{lines:#?}");
}

#[test]
fn events_shared_values_and_the_list_of_plugins() {
    let first = r##"
        hl.plugin{ name = 'First', version = '1.2' }
        hl.on_event('buy', function(item, n)
          if item == 'stop' then return hl.BLOCK, 'no' end
          return 'first ' .. item
        end, { priority = 10 })
        hl.shared.money = { total = 7 }
    "##;
    let second = r##"
        hl.on_event('buy', function(item) return 'second ' .. item end)
        hl.on_event('boom', function() error('r2 boom') end)
    "##;
    let firer = r##"
        local buy = hl.event('buy', { stop = true })
        local plain = hl.event('buy')
        hl.timer(0.1, function()
          local answers, stopped = buy:fire('gun', 1)
          assert(not stopped and #answers == 2)
          assert(answers[1].plugin == 'first' and answers[1].value == 'first gun')
          assert(answers[2].value == 'second gun')
          answers, stopped = buy:fire('stop')
          assert(stopped and #answers == 1 and answers[1].value == 'no')
          answers, stopped = plain:fire('stop')
          assert(not stopped and #answers == 2)
          assert(#hl.event('nobody'):fire() == 0)
          assert(#hl.event('boom'):fire() == 0)
          assert(hl.shared.money.total == 7 and hl.shared.none == nil)
          hl.shared.money.total = 8
          assert(hl.shared.money.total == 7)
          hl.shared.money = nil
          assert(hl.shared.money == nil)
          assert(not pcall(function() hl.shared.bad = print end))
          assert(not pcall(function() for i = 1, 2000 do hl.shared['v' .. i] = i end end))
          local info = hl.plugin_info('first')
          assert(info.title == 'First' and info.version == '1.2' and info.status == 'running')
          assert(hl.plugin_info('broken').status == 'failed' and hl.plugin_info('broken').error)
          assert(#hl.plugins() == 4 and hl.plugin_info('nothing') == nil)
          hl.log('r2 done')
        end)
    "##;
    let Some((_game, mut t)) = loaded_or_skip(
        "r2_events",
        "",
        &[
            ("first", first),
            ("second", second),
            ("firer", firer),
            ("broken", "error('broken on purpose')"),
        ],
        &[],
    ) else {
        return;
    };
    t.wait("r2 done");
    let lines = t.stop();
    assert!(count(&lines, "r2 boom") > 0, "{lines:#?}");
}

/// A second count of what `hl.stats` counts, from the messages to players and the log.
const WITNESS: &str = r#"
-- The bomb: the one grenade of these games that hurts, as the bots throw none here. The
-- log cannot say it, a round that is decided already logs no Target_Bombed.
local function bomb(p)
  local by = hl.get(p, "dmg_inflictor")
  return by ~= nil and by > hl.max_clients() and hl.classname(by) == "grenade"
end
local who, sum, weapons, events = {}, {}, {}, { planted = 0, defused = 0, began = 0 }
local function of(p)
  who[p] = who[p] or { kills = 0, deaths = 0, hs = 0, shots = 0, lost = 0, life = 0,
    health = 100, last = 0, blows = 0 }
  return who[p]
end
hl.on_message("Health", function(msg)
  local p = msg.player
  -- An observer's health line is not damage.
  if not p or hl.get(p, "deadflag") == 2 then return end
  local w, health = of(p), msg:get(1)
  if health < w.health then
    w.last = w.health - health
    hl.log(("L %.2f loss victim=%d %d>%d dead=%d bomb=%s inflictor=%s"):format(hl.time(), p,
      w.health, health, hl.get(p, "deadflag"), tostring(bomb(p)),
      tostring(hl.get(p, "dmg_inflictor"))))
    w.lost, w.life = w.lost + w.last, w.life + w.last
  end
  w.health = health
end)
hl.on_message("Damage", function(msg)
  local p = msg.player
  if not p then return end
  local w = of(p)
  if bomb(p) or (msg:get(4) == 0 and msg:get(5) == 0 and msg:get(6) == 0 and msg:get(2) > 0) then
    -- The bomb, or the world's own damage such as a fall: nobody's hit.
    hl.log(("L %.2f nobody victim=%d %d"):format(hl.time(), p, w.last))
    w.lost, w.life, w.last = w.lost - w.last, w.life - w.last, 0
  elseif msg:get(2) > 0 then
    w.blows = w.blows + 1
  end
end)
hl.on_message("DeathMsg", function(msg)
  local killer, victim, head, weapon = msg:get(1), msg:get(2), msg:get(3), msg:get(4)
  of(victim).deaths = of(victim).deaths + 1
  if killer > 0 and killer ~= victim then
    local k = of(killer)
    k.kills, k.hs = k.kills + 1, k.hs + head
    local name = killer .. " " .. weapon
    weapons[name] = (weapons[name] or 0) + 1
  end
  hl.log("a death")
end)
-- A gun's shot is one event the game plays back with the shooter as its invoker.
local guns = {}
local no_shot = { knife = true, createsmoke = true, createexplo = true, decal_reset = true,
  train = true, vehicle = true }
hl.on_post_precache_event(function(_, name, index)
  local event = name:match("^events/(.+)%.sc$")
  if event and not no_shot[event] then guns[index] = true end
end)
hl.on_event_playback(function(_, invoker, index)
  if guns[index] and invoker >= 1 and invoker <= 32 then
    of(invoker).shots = of(invoker).shots + 1
  end
end)
hl.on_message("ResetHUD", function(msg)
  local p = msg.player
  if p then of(p).life, of(p).last = 0, 0 end
end)
hl.on_log(function(line)
  if line.text:find("World triggered", 1, true) or line.text:find("Team ", 1, true) then
    hl.log(("L %.2f log %s"):format(hl.time(), line.text:gsub('"', "")))
  end
  if line.text:find("Planted_The_Bomb", 1, true) then events.planted = events.planted + 1 end
  if line.text:find("Defused_The_Bomb", 1, true) then events.defused = events.defused + 1 end
  if line.text:find("Begin_Bomb_Defuse", 1, true) then events.began = events.began + 1 end
end)
hl.command{ name = "witness", places = { "server" }, run = function()
  for _, p in ipairs(hl.players()) do
    local w = of(p)
    hl.log(("N %d kills=%d deaths=%d hs=%d shots=%d life=%d"):format(
      p, w.kills, w.deaths, w.hs, w.shots, w.life))
    sum.lost = (sum.lost or 0) + w.lost
    sum.blows = (sum.blows or 0) + w.blows
  end
  for name, n in pairs(weapons) do hl.log("K " .. name .. " " .. n) end
  hl.log(("E planted=%d defused=%d began=%d"):format(events.planted, events.defused, events.began))
  hl.log(("T lost=%d blows=%d"):format(sum.lost, sum.blows))
  hl.log("witness done")
end }
"#;

/// The numbers of `hl.stats`, printed as the witness prints its own.
const COUNTED: &str = r#"
local s = hl.stats{ key = "name", bots = true }
local function top()
  for _, r in ipairs(s.top(15)) do
    hl.log(("R %d %s kills=%d deaths=%d damage=%d score=%d"):format(
      r.place, r.name, r.stats.kills, r.stats.deaths, r.stats.damage, r.score))
  end
  hl.log("ranked " .. s.ranked())
end
hl.command{ name = "top", places = { "server" }, run = top }
s.on("damage", function(...)
  local t = { ... }
  for i, v in ipairs(t) do t[i] = tostring(v) end
  hl.log(("L %.2f damage %s"):format(hl.time(), table.concat(t, " ")))
end)
hl.command{ name = "counted", places = { "server" }, run = function()
  local damage, hits, planted, defused, began = 0, 0, 0, 0, 0
  for _, p in ipairs(hl.players()) do
    local m = s.get(p, "map")
    local knife = s.get(p, "map", 29).shots
    hl.log(("N %d kills=%d deaths=%d hs=%d shots=%d life=%d"):format(
      p, m.kills, m.deaths, m.headshots, m.shots - knife, (s.attacker(p) or {}).damage or 0))
    damage, hits = damage + m.damage, hits + m.hits
    planted, defused = planted + m.plants, defused + m.defuses
    began = began + m.defuse_attempts
    for id = 1, 30 do
      local n = s.get(p, "map", id).kills
      if n > 0 then hl.log(("K %d %s %d"):format(p, s.weapon(id).log_name, n)) end
    end
  end
  hl.log(("E planted=%d defused=%d began=%d"):format(planted, defused, began))
  hl.log(("T damage=%d hits=%d"):format(damage, hits))
  top()
  hl.log("counted done")
end }
"#;

/// The lines a plugin logged that start with `mark`, without the plugin's name, sorted.
fn marked(lines: &[(bool, String)], plugin: &str, mark: &str) -> Vec<String> {
    let head = format!("script {plugin}: {mark}");
    let mut found: Vec<String> = lines
        .iter()
        .filter_map(|(_, l)| l.split_once(&head).map(|(_, rest)| rest.trim().to_string()))
        .collect();
    found.sort();
    found
}

/// What `hl.stats` counted is what the second count saw.
fn same_numbers(lines: &[(bool, String)], marks: &[&str]) {
    for &mark in marks {
        let witness = marked(lines, "witness", mark);
        let counted = marked(lines, "counted", mark);
        assert!(!witness.is_empty() || mark == "K ", "{mark}{lines:#?}");
        assert_eq!(counted, witness, "{mark}: hl.stats, then the second count");
    }
    let number = |plugin: &str, name: &str| -> u32 {
        let line = marked(lines, plugin, "T ").remove(0);
        let (_, rest) = line.split_once(&format!("{name}=")).expect("a number");
        rest.split(' ').next().unwrap().parse().expect("a number")
    };
    // Every loss as each side saw it, in the order of the game.
    let losses = || -> String {
        lines
            .iter()
            .filter(|(_, l)| l.contains("script witness: L ") || l.contains("script counted: L "))
            .map(|(_, l)| format!("{l}\n"))
            .collect()
    };
    assert_eq!(
        number("counted", "damage"),
        number("witness", "lost"),
        "hl.stats, then the second count\n{}",
        losses()
    );
    assert!(number("counted", "hits") >= number("witness", "blows"));
    assert!(number("counted", "damage") > 0);
}

/// Two bots: the bomb is planted where the Terrorist stands, and the CT dies before it goes
/// off, so the round is decided and the game logs no Target_Bombed.
const LATE_BOMB: &str = r#"
local t, ct
local function teams()
  for _, p in ipairs(hl.players()) do
    local team = hl.get(p, "player_team")
    if team == 1 then t = p elseif team == 2 then ct = p end
  end
  return t and ct
end
hl.command{ name = "teams", places = { "server" }, run = function()
  if teams() then hl.log("teams ready") end
end }
hl.command{ name = "plant", places = { "server" }, run = function()
  teams()
  local x, y, z = hl.get(t, "origin")
  hl.plant_bomb(t, x, y, z, 0, 0, 0)
  hl.timer(7, function() hl.damage(ct, t, t, 1000, 0) end)
  hl.timer(11, function() hl.log("the bomb is over") end)
end }
"#;

#[test]
fn a_bomb_that_explodes_in_a_decided_round_is_nobodys_damage() {
    if play::game_with_bots("s1_late_bomb").is_none() {
        return;
    }
    let Some(game) = Game::new_or_skip("s1_late_bomb") else {
        return;
    };
    game.plugin("counted", COUNTED);
    game.plugin("witness", WITNESS);
    game.plugin("late", LATE_BOMB);
    let mut server = game.start();
    server.console("log on");
    server.console("bot_stop 1");
    server.console("mp_roundtime 3");
    server.console("mp_c4timer 10");
    server.server.add_bots(1, 1);
    let ready = server.server.run_until(60, |s, lines, tick| {
        if tick % 20 == 0 {
            s.console("teams");
        }
        count(lines, "teams ready") > 0
    });
    assert!(ready);
    // The round that starts when both teams are there is over its restart and freeze.
    server.server.run_until(8, |_, _, _| false);
    server.console("plant");
    server.wait("the bomb is over");
    server.console("witness");
    server.console("counted");
    server.wait("counted done");
    let lines = server.stop();
    assert_eq!(count(&lines, "Target_Bombed"), 0, "{lines:#?}");
    // The bomb did hit: stats tells its listeners of it, as weapon 6 (C4), and counts it for
    // nobody.
    let bombed = lines.iter().filter(|(_, l)| {
        l.split_once("script counted: L ")
            .is_some_and(|(_, l)| l.split(' ').nth(5) == Some("6"))
    });
    assert!(bombed.count() > 0, "{lines:#?}");
    // No "E ": a bomb a script plants is in no log line.
    same_numbers(&lines, &["N ", "K "]);
}

#[test]
fn the_numbers_of_a_bot_game_equal_a_second_count_and_s2_ranks_stay() {
    if play::game_with_bots("s1").is_none() {
        return;
    }
    let Some(game) = Game::new_or_skip("s1") else {
        return;
    };
    game.plugin("counted", COUNTED);
    game.plugin("witness", WITNESS);
    let mut server = game.start_seeded(Some(7));
    server.console("log on");
    server.console("bot_allow_grenades 0");
    server.console("mp_roundtime 1");
    server.server.add_bots(6, 6);
    server.server.run_until(100, |_, lines, _| {
        count(lines, "a death") >= 14 && count(lines, "Planted_The_Bomb") >= 1
    });
    server.console("bot_stop 1");
    for _ in 0..4 {
        server.run();
    }
    let ranks = game.th("data/.stats");
    let written = std::fs::read_dir(&ranks)
        .map(|d| {
            d.flatten()
                .filter_map(|e| e.metadata().ok())
                .map(|m| m.len())
                .sum::<u64>()
        })
        .unwrap_or(0);
    assert!(
        written > 0,
        "nothing is written in {ranks:?} while the server runs"
    );
    server.console("witness");
    server.console("counted");
    server.wait("counted done");
    let lines = server.stop();
    // A debug build may run over a plugin's frame budget; nothing else may go wrong, and a
    // plugin paused for it would miss what it has to count.
    let wrong: Vec<_> = errors(&lines)
        .into_iter()
        .filter(|l| !common::slow_frame(l))
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");

    same_numbers(&lines, &["N ", "K ", "E "]);

    // The same table after a restart.
    let before = marked(&lines, "counted", "R ");
    assert!(!before.is_empty(), "{lines:?}");
    let mut server = game.start();
    server.console("top");
    server.wait("ranked ");
    let lines = server.stop();
    assert_eq!(marked(&lines, "counted", "R "), before);
}

/// Nobody can be hurt, so that the bots get to the bomb.
const UNHURT: &str = r#"
hl.on_post_player_spawn(function(player) hl.set(player, "takedamage", 0) end)
local s = hl.stats()
for _, event in ipairs{ "planting", "planted", "defusing", "exploded", "defused" } do
  s.on(event, function(player) hl.log("event " .. event) end)
end
"#;

#[test]
fn plants_and_defusals_equal_a_second_count_from_the_log() {
    if play::game_with_bots("s1_plants").is_none() {
        return;
    }
    let Some(game) = Game::new_or_skip("s1_plants") else {
        return;
    };
    game.plugin("counted", COUNTED);
    game.plugin("witness", WITNESS);
    game.plugin("unhurt", UNHURT);
    let mut server = game.start_seeded(Some(7));
    server.console("log on");
    server.console("mp_roundtime 2");
    server.console("mp_c4timer 40");
    server.server.add_bots(2, 2);
    // A round takes 2 minutes, and in some the bots do not get to the bomb site in time.
    let planted = server.server.run_until(420, |_, lines, _| {
        count(lines, "Defused_The_Bomb") + count(lines, "Target_Bombed") >= 1
    });
    server.console("bot_stop 1");
    server.run();
    server.console("witness");
    server.console("counted");
    server.wait("counted done");
    let lines = server.stop();
    assert!(planted, "{lines:#?}");
    let counted = marked(&lines, "counted", "E ");
    assert_eq!(counted, marked(&lines, "witness", "E "));
    assert!(!counted[0].contains("planted=0"), "{counted:?}");
    for event in ["event planting", "event planted"] {
        assert!(count(&lines, event) >= 1, "{event}: {lines:#?}");
    }
    // A bot does not always get to the bomb in time; when one does, the event comes too.
    let began = !counted[0].contains("began=0");
    assert_eq!(count(&lines, "event defusing") >= 1, began, "{lines:#?}");
}

/// Every call of `hl.stats` once, with two bots that stand still.
const CALLS: &str = r#"
local s = hl.stats{ key = "name", bots = true, formula = function(t) return 100 + t.kills end }
local seen = {}
for _, event in ipairs{ "damage", "death" } do
  s.on(event, function(a, v, x, y, z, ta)
    seen[#seen + 1] = event
  end)
end
hl.command{ name = "calls", places = { "server" }, run = function()
  local p = hl.players()
  local a, v = p[1], p[2]
  local gun = s.custom_weapon("Laser", { log_name = "laser" })
  assert(gun == 33 and s.custom_weapon("Laser") == gun)
  assert(s.weapon(gun).log_name == "laser" and not s.weapon(gun).melee)
  assert(s.weapon(29).melee and s.weapon(4).log_name == "grenade" and s.weapon(60) == nil)
  s.reset(a)
  s.reset(v)
  s.clear_ranks()
  s.weapon_shot(gun, a)
  s.weapon_damage(gun, a, v, 30, 1)
  local mine = s.get(a, "round")
  assert(mine.shots == 1 and mine.hits == 1 and mine.damage == 30 and mine.body.head == 1)
  assert(s.get(a, "map", gun).damage == 30 and s.get(a, "life").hits == 1)
  local to, by = s.victim(a, v), s.attacker(v, a)
  assert(to.damage == 30 and to.weapon == 0 and by.damage == 30)
  assert(s.victim(a).hits == 1 and s.attacker(a, v) == nil)
  assert(#seen == 1 and seen[1] == "damage")
  local rank = s.rank(a)
  assert(rank.place == 1 and rank.score == 100 and rank.stats.damage == 30, rank.score)
  assert(s.get(a, "rank").hits == 1 and s.ranked() >= 1 and s.top(1)[1].name == rank.name)
  assert(#s.top(15, 2) == s.ranked() - 1)
  s.reset(a)
  assert(s.get(a, "map").damage == 0 and s.rank(a).stats.damage == 30)
  s.clear_ranks()
  assert(s.ranked() == 0 and s.rank(a) == nil)
  assert(s.map_objectives().bomb and not s.map_objectives().vip)
  assert(not pcall(s.on, "nothing", print))
  assert(not pcall(s.weapon_shot, 50, a))
  assert(not pcall(s.get, a, "week"))
  hl.log("all calls done")
end }
"#;

#[test]
fn every_call_of_the_statistics_answers() {
    if play::game_with_bots("s2_calls").is_none() {
        return;
    }
    let Some(game) = Game::new_or_skip("s2_calls") else {
        return;
    };
    game.plugin("calls", CALLS);
    let mut server = game.start();
    server.console("bot_stop 1");
    server.server.add_bots(1, 1);
    server.server.run_until(20, |_, lines, _| {
        count(lines, "entered the game") >= 2 || count(lines, "joined team") >= 2
    });
    server.run();
    server.run();
    server.run();
    server.console("calls");
    server.wait("all calls done");
    let lines = server.stop();
    assert!(
        errors(&lines).iter().all(|l| common::slow_frame(l)),
        "{lines:#?}"
    );
}

/// Grenades that the test throws itself: two counter-terrorists stand next to where one
/// falls, and the thrower is a terrorist far away.
const GRENADES: &str = r#"
local s = hl.stats{ key = "name", bots = true }
local a, v1, v2, booms, told = nil, nil, nil, 0, {}
s.on("damage", function(by, victim, damage, weapon)
  told[#told + 1] = by .. ">" .. victim .. " " .. weapon
end)
hl.on_post_explode_he_grenade(function()
  booms = booms + 1
  -- Whether the thrower's slot has a player as the grenade goes off.
  local taken = false
  for _, p in ipairs(hl.players()) do taken = taken or p == a end
  hl.log(("boom %d taken=%s"):format(booms, tostring(taken)))
end)
local function teams()
  local t, ct = {}, {}
  for _, p in ipairs(hl.players()) do
    local team = hl.get(p, "player_team")
    if team == 1 then t[#t + 1] = p elseif team == 2 then ct[#ct + 1] = p end
  end
  return t, ct
end
-- A grenade between the two, who have `h1` and `h2` health.
local function throw(h1, h2, fuse)
  local x, y, z = hl.get(v1, "origin")
  hl.set_origin(v2, x + 60, y, z)
  hl.set_health(v1, h1)
  hl.set_health(v2, h2)
  s.reset(a) s.reset(v1) s.reset(v2)
  told = {}
  hl.spawn_grenade("weapon_hegrenade", a, x + 30, y, z, 0, 0, 0, fuse)
end
hl.command{ name = "teams", places = { "server" }, run = function()
  local t, ct = teams()
  if #t == 2 and #ct == 2 then hl.log("teams ready") end
end }
hl.command{ name = "first", places = { "server" }, run = function()
  local t, ct = teams()
  a, v1, v2 = t[1], ct[1], ct[2]
  throw(200, 5, 1)
end }
local function line(what, c)
  hl.log(("%s hits=%d kills=%d damage=%d"):format(what, c.hits, c.kills, c.damage))
end
hl.command{ name = "report", places = { "server" }, run = function()
  line("he", s.get(a, "map", 4))
  line("all", s.get(a, "map"))
  hl.log(("lost %d %d"):format(200 - hl.get(v1, "health"), 5))
  table.sort(told)
  hl.log("told " .. table.concat(told, ", "))
  hl.log(("want %d>%d 4, %d>%d 4"):format(a, v1, a, v2))
  hl.log("report done")
end }
-- What a script deals is done after its command, so each step is a command of its own.
local function thing() return hl.find_entity(0, "classname", "info_player_start") end
local function by_weapon()
  local n = 0
  for id = 1, 30 do
    local c = s.get(a, "map", id)
    n = n + c.hits + c.kills
  end
  return n
end
hl.command{ name = "other", places = { "server" }, run = function()
  hl.set_health(v1, 200)
  s.reset(a) s.reset(v1)
  hl.damage(v1, thing(), a, 10, 0)
end }
hl.command{ name = "again", places = { "server" }, run = function()
  line("thing", s.get(a, "map"))
  hl.log(("thing lost %d weapons %d"):format(200 - hl.get(v1, "health"), by_weapon()))
  hl.damage(v1, thing(), a, 1000, 0)
end }
hl.command{ name = "killed", places = { "server" }, run = function()
  hl.log(("thing killed %d weapons %d"):format(s.get(a, "map").kills, by_weapon()))
end }
hl.command{ name = "leave", places = { "server" }, run = function()
  throw(5, 200, 4)
  hl.drop_client(a, "gone")
end }
-- Ranks go by name, and the newcomer can get the name of the one who left.
hl.command{ name = "forget", places = { "server" }, run = function() s.clear_ranks() end }
hl.command{ name = "newcomer", places = { "server" }, run = function()
  local c, four = s.get(a, "map"), s.get(a, "map", 4)
  hl.log(("newcomer in=%s booms=%d"):format(tostring(hl.get(a, "player_team") == 1), booms))
  line("newcomer all", c)
  line("newcomer he", four)
  hl.log(("newcomer rank=%s deaths=%d"):format(tostring((s.rank(a))), c.deaths))
  table.sort(told)
  hl.log("then " .. table.concat(told, ", "))
  hl.log(("meant %d>%d 4, %d>%d 4"):format(v1, v1, v2, v2))
  hl.log(("after died=%d hurt=%d"):format(s.get(v1, "map").deaths, 200 - hl.get(v2, "health")))
  hl.log("newcomer done")
end }
"#;

#[test]
fn a_grenade_counts_for_its_thrower_and_for_nobody_after_he_left() {
    if play::game_with_bots("s1_grenades").is_none() {
        return;
    }
    let Some(game) = Game::new_or_skip("s1_grenades") else {
        return;
    };
    game.plugin("grenades", GRENADES);
    let mut server = game.start();
    server.console("bot_stop 1");
    server.server.add_bots(2, 2);
    let ready = server.server.run_until(60, |s, lines, tick| {
        if tick % 20 == 0 {
            s.console("teams");
        }
        count(lines, "teams ready") > 0
    });
    assert!(ready);
    // The round that starts when both teams are there is over its restart.
    server.server.run_until(8, |_, _, _| false);
    server.console("first");
    server.wait("boom 1");
    server.console("report");
    server.wait("report done");
    server.console("other");
    server.run();
    server.console("again");
    server.run();
    server.console("killed");
    server.wait("thing killed");
    // Both counter-terrorists died, so a new round comes and brings them back.
    server.server.run_until(9, |_, _, _| false);
    server.console("leave");
    server.run();
    server.console("forget");
    server.console("bot_add_t");
    server.wait("boom 2");
    server.console("newcomer");
    server.wait("newcomer done");
    let lines = server.stop();
    let said = |mark: &str| marked(&lines, "grenades", mark).join("; ");

    let lost: u32 = said("lost ")
        .split(' ')
        .map(|n| n.parse::<u32>().expect("a number"))
        .sum();
    assert!(lost > 5, "{lines:#?}");
    let both = format!("hits=2 kills=1 damage={lost}");
    assert_eq!(said("he "), both, "{lines:#?}");
    assert_eq!(said("all "), both);
    assert_eq!(said("told "), said("want "));

    // What a plugin or the map made is no grenade: it counts in the totals alone.
    assert_eq!(said("thing hits"), "=1 kills=0 damage=10", "{lines:#?}");
    assert_eq!(said("thing lost "), "10 weapons 0");
    assert_eq!(said("thing killed "), "1 weapons 0");

    let nothing = "hits=0 kills=0 damage=0";
    assert!(said("newcomer in=").starts_with("true"), "{lines:#?}");
    assert_eq!(count(&lines, "boom 2 taken=true"), 1, "{lines:#?}");
    assert_eq!(said("newcomer all "), nothing, "{lines:#?}");
    assert_eq!(said("newcomer he "), nothing);
    assert_eq!(said("newcomer rank="), "nil deaths=0");
    // The grenade did go off: it killed one and hurt the other, who have themselves to
    // thank, as far as the numbers go.
    assert_eq!(said("then "), said("meant "), "{lines:#?}");
    assert!(said("after ").starts_with("died=1 "), "{lines:#?}");
    assert!(!said("after ").ends_with("hurt=0"), "{lines:#?}");
}

/// A bomb that the test plants itself at a counter-terrorist's feet, who holds its use
/// while a timer says so.
const DEFUSE: &str = r#"
local s = hl.stats{ key = "name", bots = true }
local t, ct, holding, told, began, defused = nil, nil, nil, {}, 0, 0
for _, event in ipairs{ "defusing", "defused" } do
  s.on(event, function(p) told[#told + 1] = event .. " " .. p end)
end
hl.on_log(function(line)
  if line.text:find("Begin_Bomb_Defuse", 1, true) then began = began + 1 end
  if line.text:find("Defused_The_Bomb", 1, true) then
    defused = defused + 1
    hl.log("the bomb is defused")
  end
end)
local function teams()
  for _, p in ipairs(hl.players()) do
    local team = hl.get(p, "player_team")
    if team == 1 then t = p elseif team == 2 then ct = p end
  end
  return t and ct
end
hl.command{ name = "teams", places = { "server" }, run = function()
  if teams() then hl.log("teams ready") end
end }
hl.command{ name = "plant", places = { "server" }, run = function()
  teams()
  local x, y, z = hl.get(ct, "origin")
  hl.plant_bomb(t, x, y, z, 0, 0, 0)
end }
hl.command{ name = "hold", places = { "server" }, run = function()
  local bomb = hl.find_entity(0, "classname", "grenade")
  assert(bomb ~= 0, "no bomb")
  holding = hl.timer(0.1, function() hl.call_use(bomb, ct) end, true)
end }
hl.command{ name = "release", places = { "server" }, run = function()
  hl.cancel_timer(holding)
end }
hl.command{ name = "report", places = { "server" }, run = function()
  local m = s.get(ct, "map")
  hl.log(("numbers attempts=%d defuses=%d"):format(m.defuse_attempts, m.defuses))
  hl.log(("log attempts=%d defuses=%d"):format(began, defused))
  hl.log("told " .. table.concat(told, ", "))
  hl.log(("who %d"):format(ct))
  hl.log("report done")
end }
"#;

#[test]
fn a_defusal_and_one_that_is_broken_off_equal_the_log() {
    if play::game_with_bots("s1_defuse").is_none() {
        return;
    }
    let Some(game) = Game::new_or_skip("s1_defuse") else {
        return;
    };
    game.plugin("defuse", DEFUSE);
    let mut server = game.start();
    server.console("log on");
    server.console("bot_stop 1");
    server.console("mp_roundtime 3");
    server.console("mp_c4timer 45");
    server.server.add_bots(1, 1);
    let ready = server.server.run_until(60, |s, lines, tick| {
        if tick % 20 == 0 {
            s.console("teams");
        }
        count(lines, "teams ready") > 0
    });
    assert!(ready);
    // The round that starts when both teams are there is over its restart and freeze.
    server.server.run_until(8, |_, _, _| false);
    server.console("plant");
    server.run();
    // Held for a second, then let go: the defusal is broken off.
    server.console("hold");
    server.run();
    server.console("release");
    server.run();
    server.console("report");
    server.wait("report done");
    let first = server.seen.clone();
    server.console("hold");
    server.wait("the bomb is defused");
    server.console("release");
    server.console("report");
    server.wait("report done");
    let lines = server.stop();

    for (lines, attempts, defuses) in [(&first, 1, 0), (&lines, 2, 1)] {
        let numbers = format!("attempts={attempts} defuses={defuses}");
        let last = |mark: &str| {
            let head = format!("script defuse: {mark} ");
            let found = lines.iter().rev().find_map(|(_, l)| l.split_once(&head));
            found.map_or(String::new(), |(_, rest)| rest.trim().to_string())
        };
        assert_eq!(last("numbers"), numbers, "{lines:#?}");
        assert_eq!(last("log"), numbers, "{lines:#?}");
        let ct = last("who");
        let mut want = vec![format!("defusing {ct}"); attempts];
        want.extend(vec![format!("defused {ct}"); defuses]);
        assert_eq!(last("told"), want.join(", "), "{lines:#?}");
    }
}

/// One kill when the test says so.
const ONE_KILL: &str = r#"
hl.command{ name = "teams", places = { "server" }, run = function()
  if #hl.players() == 2 then hl.log("both are there") end
end }
hl.command{ name = "shoot", places = { "server" }, run = function()
  local p = hl.players()
  local a, v = p[1], p[2]
  hl.log(("killer %s"):format(hl.get(a, "netname")))
  hl.damage(v, a, a, 1000, 0)
end }
hl.on_log(function(line)
  if line.text:find(" killed ", 1, true) then hl.log("a kill") end
end)
"#;

/// A server that is killed writes nothing more: what is in the file while it runs is all
/// that is left of it.
#[test]
fn a_kill_is_on_the_disk_a_second_later_while_the_server_runs() {
    if play::game_with_bots("s2_disk").is_none() {
        return;
    }
    let (Some(game), Some(after)) = (
        Game::new_or_skip("s2_disk"),
        Game::new_or_skip("s2_disk_after"),
    ) else {
        return;
    };
    game.plugin("counted", COUNTED);
    game.plugin("onekill", ONE_KILL);
    let mut server = game.start();
    server.console("log on");
    server.console("bot_stop 1");
    server.console("mp_friendlyfire 1");
    server.server.add_bots(1, 1);
    let ready = server.server.run_until(60, |s, lines, tick| {
        if tick % 20 == 0 {
            s.console("teams");
        }
        count(lines, "both are there") > 0
    });
    assert!(ready);
    server.server.run_until(8, |_, _, _| false);
    server.console("shoot");
    let killer = server.wait("script onekill: killer ");
    let killer = killer.split_once("killer ").expect("a name").1.trim();
    server.wait("script onekill: a kill");
    std::thread::sleep(std::time::Duration::from_secs(1));
    // The first server still runs and saves nothing on the way out of this read.
    let file = std::fs::read(game.th("data/.stats/ranks.store")).expect("the rank file");
    std::fs::create_dir_all(after.th("data/.stats")).expect("dirs");
    std::fs::write(after.th("data/.stats/ranks.store"), file).expect("write");
    after.plugin("counted", COUNTED);
    let mut second = after.start();
    second.console("top");
    second.wait("ranked ");
    let lines = second.stop();
    let top = marked(&lines, "counted", "R ");
    let first = format!("1 {killer} kills=1 deaths=0 ");
    assert!(
        top.iter().any(|l| l.starts_with(&first)),
        "{first}: {lines:#?}"
    );
    server.stop();
}

/// The two plugins of library-example.md, `zombie` and `antidote`, and a probe that drives
/// them, with `bots` Counter-Terrorist bots as the first players.
fn sharing(test: &str, bots: usize) -> Option<(Game, Running)> {
    play::game_with_bots(test)?;
    let Some(game) = Game::new_or_skip(test) else {
        eprintln!("skipped {test}: no game folder");
        return None;
    };
    for (_, path, text) in guide_blocks(&play::guide_page("library-example.md")) {
        game.write(&path, &text);
    }
    let source = RUN.to_string()
        + r#"
local function zp() return hl.use("zombie") end
local function packs() return ((hl.shared.zombie or {}).packs or {})[1] or "start" end
run("infect", function() say("infected", zp().infect(1)) end)
run("state", function() say("state", zp().is_zombie(1), packs()) end)
run("items", function() hl.fake_command(1, "th_items") end)
run("pick", function(a) hl.fake_command(1, "menuselect", a[1]) say("picked") end)
run("torch", function() say("torch", zp().register_extra_item("Torch", 1, "human")) end)
run("ids", function()
  local ids = (hl.shared.zombie or {}).ids or {}
  say("ids", ids.Antidote, ids.Torch, ids.Glue)
end)
hl.on_event("zombie:extra_item_selected", function(player, item)
  say("selected", player, item)
  if hl.shared.forbid then return hl.BLOCK end
end)
run("forbid", function() hl.shared.forbid = true end)
run("who", function() say("zombies", zp().is_zombie(1), zp().is_zombie(2)) end)
run("hit", function() hl.damage(2, 1, 1, 15, 0) end)
run("userid", function() say("userid", hl.userid(1)) end)
"#;
    game.plugin("probe", &source);
    let running = players_in(&game, &[], bots);
    Some((game, running))
}

/// The bot opens the menu and takes its first entry.
fn buy_first(t: &mut Running) {
    for command in ["items", "pick 1"] {
        t.console(command);
        t.run();
    }
}

#[test]
fn an_item_of_another_plugin_is_bought_and_paid_once() {
    let Some((_game, mut t)) = sharing("t12_buy", 1) else {
        eprintln!("skipped t12_buy: no bots or game folder");
        return;
    };
    t.console("infect");
    t.wait("infected true");
    t.run();
    t.console("state");
    t.wait("state true start");
    buy_first(&mut t);
    t.console("state");
    t.wait("state false 5");
    // The menu is gone, and a human has no cure to buy.
    t.console("pick 1");
    t.run();
    buy_first(&mut t);
    t.console("state");
    t.wait("state false 5");
    let lines = done(t);
    assert_eq!(count(&lines, "selected 1 1"), 1);
    assert_eq!(count(&lines, "warning:"), 0);
}

#[test]
fn a_listener_stops_an_item_and_nothing_is_paid() {
    let Some((_game, mut t)) = sharing("t12_stop", 1) else {
        eprintln!("skipped t12_stop: no bots or game folder");
        return;
    };
    for command in ["forbid", "infect"] {
        t.console(command);
        t.run();
    }
    buy_first(&mut t);
    t.wait("selected 1 1");
    t.console("state");
    t.wait("state true start");
    done(t);
}

#[test]
fn antidote_without_zombie_says_what_is_missing() {
    let Some(game) = Game::new_or_skip("t12_needs") else {
        return;
    };
    for (_, path, text) in guide_blocks(&play::guide_page("library-example.md")) {
        game.write(&path, &text);
    }
    game.write("configs/plugins.toml", "[zombie]\nenabled = false\n");
    let mut t = game.start();
    t.wait("antidote is not loaded: it needs zombie, which is not loaded");
    t.console("echo still here");
    t.wait("still here");
    t.stop();
}

/// Gives the client the menu, and returns how often it names the Antidote.
fn antidotes_listed(t: &mut Running) -> usize {
    t.clients[0].heard.clear();
    t.cmd(0, "th_items");
    t.run();
    let heard = String::from_utf8_lossy(&t.clients[0].heard).into_owned();
    assert!(
        heard.contains("Extra items") || heard.contains("no extra items"),
        "{heard:?}"
    );
    heard.matches("Antidote").count()
}

#[test]
fn a_reload_registers_once_and_an_unload_takes_the_item_away() {
    let Some((_game, mut t)) = sharing("t12_reload", 1) else {
        eprintln!("skipped t12_reload: no bots or game folder");
        return;
    };
    t.join("alfa", "");
    t.console("torch");
    t.wait("torch 2");
    assert_eq!(antidotes_listed(&mut t), 1);
    t.console("th reload zombie");
    t.wait("zombie is reloaded");
    t.run();
    t.console("torch");
    t.wait("torch 2");
    t.console("ids");
    t.wait("ids 1 2 nil");
    assert_eq!(antidotes_listed(&mut t), 1);
    // The item still works after the reload.
    t.console("infect");
    t.run();
    buy_first(&mut t);
    t.console("state");
    t.wait("state false 5");
    t.console("th reload antidote");
    t.wait("antidote is reloaded");
    assert_eq!(antidotes_listed(&mut t), 1);
    t.console("th unload antidote");
    t.wait("antidote is unloaded");
    assert_eq!(antidotes_listed(&mut t), 0);
    done(t);
}

#[test]
fn a_description_file_is_not_run_and_reloads_nothing() {
    let Some(game) = Game::new_or_skip("t12_described") else {
        return;
    };
    // The one script has another name than the folder: the description must not count.
    game.write(
        "scripting/bank/start.lua",
        "hl.provide(\"bank\", { add = function() end })\nhl.log(\"bank runs\")",
    );
    let text = "hl.log(\"described ran\")\nfunction bank.add() end\n";
    game.write("scripting/bank/bank.d.lua", text);
    let mut t = game.start();
    t.wait("bank is loaded");
    game.write("scripting/bank/bank.d.lua", &format!("{text}-- changed\n"));
    t.run();
    t.run();
    let lines = t.stop();
    assert_eq!(count(&lines, "bank runs"), 1);
    assert_eq!(count(&lines, "described ran"), 0);
    assert_eq!(count(&lines, "is reloaded"), 0);
}

#[test]
fn developer_mode_warns_once_when_the_description_differs() {
    let Some(game) = Game::new_or_skip("t12_differs") else {
        return;
    };
    game.plugin(
        "bank",
        "hl.provide(\"bank\", { add = function() end, take = function() end })",
    );
    game.write(
        "scripting/bank/bank.d.lua",
        "function bank.add(n) end\nfunction bank.gone() end\n",
    );
    let mut t = game.start();
    t.wait("bank is loaded");
    for command in ["developer 1", "th reload bank"] {
        t.console(command);
        t.run();
    }
    t.wait("not described: [take], not provided: [gone]");
    t.wait("bank is reloaded");
    let lines = t.stop();
    assert_eq!(count(&lines, "differs from the library"), 1);
}

#[test]
fn an_admin_infects_and_a_zombie_hit_turns_a_human() {
    let Some((_game, mut t)) = sharing("t12_hit", 2) else {
        eprintln!("skipped t12_hit: no bots or game folder");
        return;
    };
    t.console("userid");
    let line = t.wait("userid ");
    let userid = line.rsplit(" ").next().expect("a userid");
    t.console(&format!("th_infect #{}", userid.trim()));
    t.console("who");
    t.run();
    t.wait("zombies true false");
    t.console("hit");
    t.run();
    t.console("who");
    t.wait("zombies true true");
    done(t);
}

/// What a browser gets for `request` to the page at `link`.
fn browse(link: &str, method: &str, form: &str) -> String {
    use std::io::{Read, Write};
    let (host, name) = (link.trim_start_matches("http://").split_once('/')).expect("a link");
    let mut stream = std::net::TcpStream::connect(host).expect("the web server");
    write!(
        stream,
        "{method} /{name} HTTP/1.1\r\nHost: {host}\r\n\
         Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{form}",
        form.len()
    )
    .expect("sent");
    let mut got = String::new();
    stream.read_to_string(&mut got).expect("an answer");
    got
}

/// The link that came in the window of the message of the day.
fn link_of(heard: &[u8]) -> String {
    let text = String::from_utf8_lossy(heard);
    let from = text.rfind("http://127").expect("a link");
    let link = text[from..].split('\0').next().unwrap_or_default();
    assert!(link.len() > 40, "{link}");
    link.to_string()
}

#[test]
fn a_web_page_in_the_window_sends_its_buttons_back() {
    let Some(game) = Game::new_or_skip("web") else {
        return;
    };
    game.write("configs/web.toml", "listen = \"127.0.0.1:0\"\n");
    game.plugin(
        "shop",
        r#"
local bought = 0
local page = hl.web.page {
  title = "Shop",
  html = function(p)
    return "<p>" .. hl.web.escape(hl.player_info(p).name) .. " has " .. bought .. "</p>"
      .. "<form method=post><button name=buy value='a b'>Buy</button></form>"
  end,
  on_submit = function(p, form, page)
    if form.buy == "fail" then error("a mistake") end
    if form.buy == "close" then page:close(p) return end
    bought = bought + 1
    hl.log("bought " .. form.buy)
  end,
}
hl.on_client_command(function(p, line)
  if line == "shop" then hl.log("shown " .. tostring(page:show(p))) return true end
end)
"#,
    );
    game.plugin(
        "other",
        "local page = hl.web.page { html = 'other' }
         hl.on_client_command(function(p, line)
           if line == 'other' then page:show(p) hl.log('other shown') return true end
         end)",
    );
    let mut server = game.start();
    server.run();
    let client = server.join("<b>ann", "");
    server.clients[client].send("shop");
    server.wait("shown true");
    server.expect(client, "http://127");
    let link = link_of(&server.clients[client].heard);
    // Loading a page asks nothing of the game.
    let got = browse(&link, "GET", "");
    assert!(got.contains("<p>&lt;b&gt;ann has 0</p>"), "{got}");

    let sends = |form: &'static str| {
        let link = link.clone();
        std::thread::spawn(move || browse(&link, "POST", form))
    };
    let browser = sends("buy=a+b");
    server.wait("bought a b");
    server.run();
    let got = browser.join().expect("a browser");
    assert!(got.starts_with("HTTP/1.1 303 "), "{got}");
    assert!(browse(&link, "GET", "").contains(" has 1</p>"));

    // A mistake in the plugin is logged, and the player is told.
    let browser = sends("buy=fail");
    server.wait("a mistake");
    server.run();
    assert!(browser
        .join()
        .expect("a browser")
        .starts_with("HTTP/1.1 500 "));

    // Another plugin has pages of its own on the same address, and keeps them.
    server.clients[client].heard.clear();
    server.clients[client].send("other");
    server.wait("other shown");
    server.expect(client, "http://127");
    let other = link_of(&server.clients[client].heard);
    let browser = sends("buy=close");
    server.run();
    assert!(browser
        .join()
        .expect("a browser")
        .starts_with("HTTP/1.1 303 "));
    assert!(browse(&link, "GET", "").starts_with("HTTP/1.1 404 "));
    assert!(browse(&other, "GET", "").ends_with("other"));
    // The pages of a player who leaves close.
    server.clients[client].send("dropclient");
    server.run();
    server.run();
    assert!(browse(&other, "GET", "").starts_with("HTTP/1.1 404 "));
    let lines = server.stop();
    assert!(errors(&lines).is_empty(), "{lines:?}");
}

/// The first script of the guide, as a real client's chat asks for it.
#[test]
fn the_shop_of_the_guide_sells() {
    let Some(game) = Game::new_or_skip("web-guide") else {
        return;
    };
    let guide = include_str!("../../../docs/src/mods/web.md");
    let shop = guide
        .split("```lua\n")
        .nth(1)
        .and_then(|s| s.split("```").next());
    game.write("configs/web.toml", "listen = \"127.0.0.1:0\"\n");
    game.plugin("webshop", shop.expect("a script"));
    let mut server = game.start();
    server.run();
    let client = server.join("ann", "");
    server.clients[client].send("say \"/shop\"");
    server.expect(client, "http://127");
    let link = link_of(&server.clients[client].heard);
    assert!(browse(&link, "GET", "").contains("Hello ann</h1><p>Points: 5<"));
    // Nobody plays yet, so the shop sells nothing; the server stops with the link.
    game.write("configs/web.toml", "");
    server.console("th reload configs");
    server.wait("the configs are read again");
    let host = link.trim_start_matches("http://").split('/').next();
    assert!(std::net::TcpStream::connect(host.expect("a host")).is_err());
}

#[test]
fn web_pages_are_off_until_the_owner_names_an_address() {
    let Some(game) = Game::new_or_skip("web-off") else {
        return;
    };
    game.plugin(
        "page",
        "hl.log('on ' .. tostring(hl.web.is_on()) .. ' ' .. select(2, hl.web.is_on()))
         local page = hl.web.page { html = 'x' }
         hl.on_client_command(function(p, line)
           if line == 'page' then hl.log('shown ' .. select(2, page:show(p))) return true end
         end)",
    );
    let mut server = game.start();
    server.wait("on nil web pages are off: the owner sets listen in configs/web.toml");
    let client = server.join("ann", "");
    server.clients[client].send("page");
    server.wait("shown web pages are off");
    let lines = server.stop();
    assert!(errors(&lines).is_empty(), "{lines:?}");
}
