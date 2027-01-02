use gs_hooks::actions::Action;

use super::*;

/// A game with two players, some loaded models and the messages of Counter-Strike.
pub(super) fn game() -> MockEngine {
    let player = EntVars {
        classname: "player".into(),
        health: 100.0,
        origin: [10.0, 20.0, 30.0],
        absmin: [0.0, 10.0, 0.0],
        absmax: [20.0, 30.0, 60.0],
        modelindex: 1,
        ..EntVars::default()
    };
    let mut eng = MockEngine {
        ents: vec![Some(EntVars::default()), Some(player.clone()), Some(player)],
        serials: vec![Some(1); 3],
        max_clients: 2,
        userids: vec![7, 8],
        map: "corridor".into(),
        ..MockEngine::default()
    };
    eng.models = [
        "models/player.mdl",
        "sprites/laserbeam.spr",
        "sprites/zerogxplode.spr",
        "sprites/steam1.spr",
        "sprites/ledglow.spr",
        "sprites/bloodspray.spr",
        "sprites/blood.spr",
        "sprites/fexplo1.spr",
        "models/glass.mdl",
    ]
    .map(String::from)
    .to_vec();
    for name in ["ScreenFade", "ScreenShake", "BarTime", "StatusIcon"] {
        eng.reg_user_msg(name, -1);
    }
    eng
}

pub(super) struct Ran {
    pub(super) lines: Vec<String>,
    actions: Vec<Action>,
    paused: bool,
}

/// Loads a script, runs `thinks` frames of it, a second apart, and gives what came of it.
pub(super) fn run(eng: &mut MockEngine, source: &str, frames: usize) -> Ran {
    let (sink, lines) = capture();
    let config = HostConfig {
        budget: Duration::from_secs(10),
        ..HostConfig::default()
    };
    let mut host = PluginHost::<()>::new(config, sink);
    host.set_actions(|_, action| Ok(Begin::Queue(action, Reply::None)));
    let mut hooks = GameHooks::<()>::default();
    let script = ScriptPlugin::from_source("kit", source).with_deadline(Duration::from_millis(500));
    let id = host
        .load(Box::new(script), &mut hooks, eng, None)
        .expect("load");
    let mut actions = Vec::new();
    for _ in 0..frames {
        eng.time += 1.0;
        FrameHost::<()>::run_timers(&mut host, eng);
        think(&hooks, eng, 1);
        host.end_frame();
        while let Some(action) = FrameHost::<()>::next_action(&mut host) {
            actions.push(action);
            FrameHost::<()>::end_action(&mut host, Ok(()));
        }
    }
    Ran {
        lines: logged(&lines),
        actions,
        paused: host.is_paused(id) == Some(true),
    }
}

/// The messages that `calls` sends, as destination, kind and the bytes in hex.
fn sent(calls: &str) -> Vec<String> {
    let mut eng = game();
    let source = format!(
        "local done hl.on_think(function() if done then return end done = true {calls} end)"
    );
    let ran = run(&mut eng, &source, 1);
    assert_eq!(ran.lines, [""; 0], "{calls}");
    let show = |(to, kind, bytes): &(MsgDest, u8, Vec<u8>)| {
        let hex: Vec<_> = bytes.iter().map(|b| format!("{b:02x}")).collect();
        format!("{to:?} {kind} {}", hex.join(" "))
    };
    eng.messages.iter().map(show).collect()
}

/// The error of a call, with the line of the script it names.
pub(super) fn refused(call: &str) -> String {
    let source = format!("hl.on_think(function()\nlocal _, why = pcall(function()\n{call}\nend) hl.log(tostring(why)) end)");
    run(&mut game(), &source, 1).lines.join("; ")
}

#[test]
fn an_effect_has_the_bytes_the_client_reads() {
    // A place of 1, 2, 3 is 8, 16 and 24 in eighths of a unit.
    const AT: &str = "08 00 10 00 18 00";
    const TO: &str = "50 00 a0 00 f0 00";
    let seen = "Pvs([1.0, 2.0, 3.0]) 23";
    let middle = "Pvs([10.0, 20.0, 30.0]) 23";
    let cases: &[(&str, String)] = &[
        ("beam({1,2,3}, {10,20,30})", format!("{seen} 00 {AT} {TO} 02 00 00 00 0a 14 00 ff ff ff ff 00")),
        ("beam({1,2,3}, {10,20,30}, {color={1,2,3}, life=2.5, width=1, noise=9, brightness=8, speed=2, fps=10, frame=4})",
            format!("{seen} 00 {AT} {TO} 02 00 04 64 19 0a 09 01 02 03 08 14")),
        ("beam(1, {1,2,3})", format!("{middle} 01 01 00 {AT} 02 00 00 00 0a 14 00 ff ff ff ff 00")),
        ("beam({1,2,3}, 1)", format!("{middle} 01 01 00 {AT} 02 00 00 00 0a 14 00 ff ff ff ff 00")),
        ("ring({1,2,3}, 100)", format!("{seen} 15 {AT} 08 00 10 00 38 03 02 00 00 00 0a 10 00 ff ff ff ff 00")),
        ("ring({1,2,3}, 100, {shape='disk'})", format!("{seen} 14 {AT} 08 00 10 00 38 03 02 00 00 00 0a 10 00 ff ff ff ff 00")),
        ("ring({1,2,3}, 100, {shape='torus'})", format!("{seen} 13 {AT} 08 00 10 00 38 03 02 00 00 00 0a 10 00 ff ff ff ff 00")),
        ("trail(2)", "Broadcast 23 16 02 00 02 00 0a 04 ff ff ff ff".into()),
        ("stop_beams(2)", "Broadcast 23 63 02 00".into()),
        ("explosion({1,2,3})", format!("{seen} 03 {AT} 03 00 19 0f 00")),
        ("explosion({1,2,3}, {scale=1, fps=20, light=false, sound=false, particles=false})", format!("{seen} 03 {AT} 03 00 0a 14 0e")),
        ("sprite({1,2,3})", format!("{seen} 11 {AT} 03 00 0a ff")),
        ("glow({1,2,3})", format!("{seen} 17 {AT} 05 00 0a 0a c8")),
        ("smoke({1,2,3})", format!("{seen} 05 {AT} 04 00 14 0a")),
        ("fire({1,2,3})", format!("{seen} 7b {AT} 3c 00 08 00 0a 26 14")),
        ("light({1,2,3}, {color={1,2,3}, decay=50})", format!("{seen} 1b {AT} 14 01 02 03 0a 05")),
        ("sparks({1,2,3})", format!("{seen} 09 {AT}")),
        ("gunshot({1,2,3})", format!("{seen} 02 {AT}")),
        ("teleport({1,2,3})", format!("{seen} 0b {AT}")),
        ("ricochet({1,2,3})", format!("{seen} 6f {AT} 0a")),
        ("blood({1,2,3})", format!("{seen} 73 {AT} 06 00 07 00 f7 0a")),
        ("tracer({1,2,3}, {10,20,30})", format!("{seen} 06 {AT} {TO}")),
        ("burst({1,2,3})", format!("{seen} 7a {AT} 32 00 fa 0a")),
        ("implosion({1,2,3})", format!("{seen} 0e {AT} 64 28 05")),
        ("fountain({1,2,3}, {10,20,30})", format!("{seen} 0f {AT} {TO} 05 00 0a 0a 05 0a 05")),
        ("line({1,2,3}, {10,20,30})", format!("{seen} 1e {AT} {TO} 0a 00 ff ff ff")),
        ("box({1,2,3}, {10,20,30}, {life=60, color={255,0,0}})", format!("{seen} 1f {AT} {TO} 58 02 ff 00 00")),
        ("break_model({1,2,3}, 'models/glass.mdl', {material='glass'})",
            format!("{seen} 6c {AT} 80 00 80 00 80 00 00 00 00 00 20 03 0a 09 00 0a 19 01")),
        ("throw_model({1,2,3}, 9, {yaw=90})", format!("{seen} 6a {AT} 00 00 00 00 40 06 40 09 00 00 19")),
        ("icon(1, 'sprites/ledglow.spr')", "Broadcast 23 7c 01 18 01 05 00 14 00".into()),
        ("stop_icons(1)", "Broadcast 23 7d 01".into()),
        ("raw('\\9abc')", "Broadcast 23 09 61 62 63".into()),
        ("raw('\\9abc', {at={1,2,3}})", format!("{seen} 09 61 62 63")),
        // A negative place, one player, and everybody.
        ("sparks({-1,-2,-0.5}, {to=2})", "OneUnreliable(2) 23 09 f8 ff f0 ff fc ff".into()),
        ("sparks({1,2,3}, {to=0})", format!("Broadcast 23 09 {AT}")),
        // The middle of an entity.
        ("sparks(1)", format!("Pvs([10.0, 20.0, 30.0]) 23 09 {TO}")),
    ];
    for (call, want) in cases {
        assert_eq!(sent(&format!("hl.fx.{call}")), [want.as_str()], "{call}");
    }
    // Every effect is in the list.
    let fx = include_str!("../kit.lua")
        .lines()
        .filter_map(|l| l.strip_prefix("function fx."));
    for name in fx.filter_map(|l| l.split('(').next()) {
        let tested = cases
            .iter()
            .any(|(call, _)| call.starts_with(&format!("{name}(")));
        assert!(tested, "fx.{name} has no case");
    }
}

#[test]
fn the_screen_effects_have_the_bytes_the_client_reads() {
    for (call, want) in [
        ("fade(1)", "One(1) 64 00 10 00 00 00 00 00 00 00 ff"),
        (
            "fade(1, {color={255,0,9}, alpha=100, seconds=0.5, hold=2, out=true, stay=true})",
            "One(1) 64 00 08 00 20 05 00 ff 00 09 64",
        ),
        (
            "fade(0, {seconds=100})",
            "All 64 ff 7f 00 00 00 00 00 00 00 ff",
        ),
        ("shake(1)", "One(1) 65 00 40 00 10 00 28"),
        ("progress(1, 5)", "One(1) 66 05 00"),
        ("progress(1)", "One(1) 66 00 00"),
        ("icon(1, 'c4')", "One(1) 67 01 63 34 00 00 a0 00"),
        (
            "icon(1, 'c4', {color={1,2,3}, flash=true})",
            "One(1) 67 02 63 34 00 01 02 03",
        ),
        ("icon(1, 'c4', false)", "One(1) 67 00 63 34 00"),
    ] {
        assert_eq!(sent(&format!("hl.screen.{call}")), [want], "{call}");
    }
}

#[test]
fn a_wrong_call_names_the_line_of_the_plugin_and_sends_nothing() {
    for (call, want) in [
        ("hl.fx.beam({1,2,3}, {4,5})", "three numbers"),
        ("hl.fx.beam({1,2,3})", "a place is"),
        ("hl.fx.sparks()", "a place is"),
        ("hl.fx.sparks({1,2,1/0})", "three numbers"),
        ("hl.fx.sparks({1,2,3}, 5)", "the options are a table"),
        ("hl.fx.sparks({1,2,3}, {to=9})", "no such player"),
        (
            "hl.fx.sprite({1,2,3}, {sprite='no.spr'})",
            "no.spr is not loaded",
        ),
        ("hl.fx.light({1,2,3}, {color='red'})", "a color is"),
        ("hl.fx.light({1,2,3}, {life='x'})", "a number is expected"),
        ("hl.fx.light({1,2,3}, {life=0/0})", "a number is expected"),
        (
            "hl.fx.line({1,2,3}, {1,2,3}, {life='x'})",
            "a number is expected",
        ),
        ("hl.fx.ring({1,2,3}, 5, {shape='square'})", "shape is"),
        (
            "hl.fx.break_model({1,2,3}, 1, {material='paper'})",
            "material is",
        ),
        ("hl.fx.raw('')", "the bytes"),
        ("hl.screen.fade()", "a player is expected"),
        ("hl.screen.fade(9)", "no such player"),
        ("hl.screen.icon(1, 'a\\0b')", "the name of an icon"),
        ("hl.sound(1)", "the name of a sound"),
        ("hl.sound({1}, 'a.wav')", "a place is"),
        ("hl.weapon(1, 5)", "the class of a weapon"),
        ("hl.wait(1)", "only inside hl.run"),
        ("hl.await(print)", "only inside hl.run"),
        ("hl.run(5)", "run needs a function"),
    ] {
        let why = refused(call);
        assert!(why.contains(want), "{call}: {why}");
        assert!(why.contains("\"kit\"]:3:"), "{call}: {why}");
    }
}

#[test]
fn a_sound_becomes_one_action() {
    let source = "local done hl.on_think(function() if done then return end done = true
        hl.sound(1, 'a.wav')
        hl.sound({1, 2, 3}, 'b.wav', { to = 2, volume = 0.5, pitch = 90, attenuation = 0 })
        hl.sound(1, 'a.wav', { stop = true, channel = hl.CHANNEL.VOICE })
    end)";
    let ran = run(&mut game(), source, 1);
    let got: Vec<_> = ran.actions.iter().map(|a| format!("{a:?}")).collect();
    assert_eq!(got.len(), 3, "{got:#?} {:?}", ran.lines);
    for (got, want) in got.iter().zip([
        [
            "a.wav",
            "volume: 1.0",
            "attenuation: 0.8",
            "flags: 0",
            "pitch: 100",
            "emit_flags: 0",
            "receiver: 0",
        ],
        [
            "b.wav",
            "volume: 0.5",
            "attenuation: 0.0",
            "channel: 6",
            "pitch: 90",
            "emit_flags: 4",
            "origin: [1.0, 2.0, 3.0]",
        ],
        [
            "a.wav",
            "volume: 1.0",
            "attenuation: 0.8",
            "flags: 32",
            "channel: 2",
            "emit_flags: 0",
            "receiver: 0",
        ],
    ]) {
        for part in want {
            assert!(got.contains(part), "{part}: {got}");
        }
    }
}

#[test]
fn a_task_waits_and_gets_answers() {
    let source = "
        local turn, later = 0, nil
        local a = hl.run(function(x, y)
          hl.log('start ' .. x .. y)
          hl.wait(2)
          hl.log('waited, turn ' .. turn)
          local one, two, three = hl.await(function(done) done(1, nil, 3) done(9) end)
          hl.log('at once ' .. tostring(one) .. tostring(two) .. tostring(three))
          hl.log('later ' .. hl.await(function(done) later = done end))
          hl.log('refused ' .. select(2, hl.await(function() return nil, 'off' end)))
          local ok, why = pcall(function() hl.wait(1) error('inside', 0) end)
          hl.log(tostring(ok) .. ' ' .. why)
        end, 'a', 'b')
        local b = hl.run(function() hl.wait(1) hl.log('never') end)
        b:stop()
        local c = hl.run(function() hl.await(function(done) later2 = done end) hl.log('never') end)
        c:stop()
        later2()
        hl.run(function() hl.wait(3) local x = nil; x.y = 1 end)
        hl.on_think(function()
          turn = turn + 1
          if turn == 5 then later('five') later('six') end
          if turn == 9 then hl.log('done ' .. tostring(a.done) .. tostring(b.done)) end
        end)";
    let ran = run(&mut game(), source, 9);
    let got: Vec<_> = ran
        .lines
        .iter()
        .map(|l| {
            l.rsplit("] ")
                .next()
                .unwrap_or(l)
                .lines()
                .next()
                .unwrap_or("")
        })
        .collect();
    assert!(got[0].ends_with("start ab"), "{got:#?}");
    assert!(got.iter().any(|l| l.ends_with("at once 1nil3")), "{got:#?}");
    assert!(got.iter().any(|l| l.ends_with("later five")), "{got:#?}");
    assert!(got.iter().any(|l| l.ends_with("refused off")), "{got:#?}");
    assert!(got.iter().any(|l| l.ends_with("false inside")), "{got:#?}");
    assert!(got.iter().any(|l| l.ends_with("done truetrue")), "{got:#?}");
    assert!(!got.iter().any(|l| l.contains("never")), "{got:#?}");
    let error = ran
        .lines
        .iter()
        .find(|l| l.contains("index"))
        .expect("error");
    assert!(error.contains("\"kit\"]:19:"), "{error}");
}

#[test]
fn a_task_that_hangs_is_stopped_and_cannot_catch_it() {
    let source = "hl.on_think(function() hl.run(function()
        while true do pcall(function() while true do end end) end
      end) end)";
    let started = Instant::now();
    let ran = run(&mut game(), source, 1);
    assert!(ran.paused, "{:?}", ran.lines);
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[test]
fn a_hook_that_runs_inside_a_task_is_not_the_task() {
    // A message sent by the task runs the plugin's own handler of messages.
    let source = "
        hl.on_message('BarTime', function()
          local ok, why = pcall(hl.wait, 1)
          hl.log('handler ' .. tostring(ok))
        end)
        local once
        hl.on_think(function()
          if once then return end
          once = true
          hl.run(function()
            hl.screen.progress(1, 1)
            hl.wait(1)
            hl.log('task goes on')
          end)
        end)";
    let ran = run(&mut game(), source, 3);
    assert!(
        ran.lines.iter().any(|l| l.ends_with("task goes on")),
        "{:?}",
        ran.lines
    );
    assert!(!ran.lines.iter().any(|l| l.ends_with("handler true")));
}

#[test]
fn a_model_tells_what_it_holds() {
    let mut eng = game();
    let file = gs_studio::testmodel::tiny_mdl(31, None);
    eng.studio = Some(Arc::new(gs_studio::Model::parse(&file).expect("a model")));
    let source = "hl.on_think(function()
        local m = hl.model_info(1)
        local s = m.sequences[0]
        hl.log(table.concat({ #m.sequences, s.frames, s.fps, s.seconds, m.bones[0], m.controllers,
          m.hitboxes, tostring(m.sequences[1]) }, ' '))
        hl.log(tostring(hl.model_index('sprites/blood.spr')) .. tostring(hl.model_index('x')))
      end)";
    let ran = run(&mut eng, source, 1);
    assert!(
        ran.lines[0].ends_with("0 31 30 1 root 0 1 nil"),
        "{:?}",
        ran.lines
    );
    assert!(ran.lines[1].ends_with("7nil"), "{:?}", ran.lines);
}

/// Three squares of 100 units in a row, and a fourth that nothing leads to. The second is
/// for crouching.
fn corridor() -> Vec<u8> {
    let mut out = Vec::new();
    for n in [gs_nav::NAV_MAGIC_NUMBER, 5, 0] {
        out.extend(n.to_le_bytes());
    }
    out.extend(0u16.to_le_bytes());
    out.extend(4u32.to_le_bytes());
    for id in 1..=4u32 {
        out.extend(id.to_le_bytes());
        out.push(if id == 2 { gs_nav::ATTR_CROUCH } else { 0 });
        let x = if id == 4 {
            900.0
        } else {
            (id - 1) as f32 * 100.0
        };
        for v in [x, 0.0, 0.0, x + 100.0, 100.0, 0.0, 0.0, 0.0] {
            out.extend(f32::to_le_bytes(v));
        }
        let east = (id < 3).then_some(id + 1);
        let west = (id == 2 || id == 3).then(|| id - 1);
        for way in [None, east, None, west] {
            out.extend(u32::from(way.is_some()).to_le_bytes());
            out.extend(way.into_iter().flat_map(u32::to_le_bytes));
        }
        out.extend([0, 0]);
        out.extend(0u32.to_le_bytes());
        out.extend(0u16.to_le_bytes());
    }
    out
}

#[test]
fn a_path_follows_the_navigation_file() {
    let source = "
        local function show(from, to)
          local way, whole = hl.path(from, to)
          if not way then hl.log(whole) return end
          for i, p in ipairs(way) do
            way[i] = p[1] .. (p.crouch and 'c' or '') .. (p.jump and 'j' or '') .. (p.ladder or '')
          end
          hl.log(table.concat(way, ' ') .. ' ' .. tostring(whole))
        end
        hl.on_think(function()
          show({10, 50, 10}, {290, 50, 10})
          show({10, 50, 10}, {950, 50, 10})
          show({950, 50, 10}, {10, 50, 10})
        end)";
    let mut eng = game();
    let none = run(&mut eng, source, 1).lines;
    assert!(
        none[0].ends_with("the map has no navigation file"),
        "{none:?}"
    );
    eng.files.insert("maps/corridor.nav".into(), corridor());
    let lines = run(&mut eng, source, 2).lines;
    assert_eq!(lines.len(), 6, "{lines:?}");
    assert_eq!(lines[..3], lines[3..]);
    for (line, want) in lines.iter().zip([
        "50 105c 205 290 true",
        "50 105c 205 false",
        "there is no way",
    ]) {
        assert!(line.ends_with(want), "{want}: {lines:?}");
    }
}

#[test]
fn the_named_numbers_are_there() {
    let source = "hl.log(hl.BUTTON.JUMP + hl.BUTTON.DUCK .. ' ' .. hl.DMG.BULLET)";
    let lines = run(&mut game(), source, 0).lines;
    assert!(lines[0].ends_with("6 2"), "{lines:?}");
}
