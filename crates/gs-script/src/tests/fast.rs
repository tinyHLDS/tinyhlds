//! The fast calls of compiled code answer as the C functions behind them: one script runs
//! with the JIT on and off, and what it logs and sends must be the same.

use gs_hooks::gamedata::{Snapshot, PLAYER};

use super::*;

/// Every line is a call and what it gave or raised. The loop makes LuaJIT compile it.
const SCRIPT: &str = r#"
local re = hl.regex([[(\w+) has (\d+)(x)?]])
local named = hl.regex([[(?P<who>\w+) has]])
local empty = hl.regex("")
hl.add_phrases("en", { plain = "Yes", place = "{1} and {2}, {no} {1}", who = "{name}!{name}" })

local function show(v)
  if type(v) ~= "table" then return type(v) .. ":" .. tostring(v) end
  local keys = {}
  for k in pairs(v) do keys[#keys + 1] = tostring(k) end
  table.sort(keys)
  for i, k in ipairs(keys) do keys[i] = k .. "=" .. show(v[tonumber(k) or k]) end
  return "{" .. table.concat(keys, " ") .. "}"
end

local cases = {
  function() return ("hello %name% to %map%"):gsub("%%name%%", "bob") end,
  function() return ("a.b.c"):gsub("%.", "") end,
  function() return ("a.b.c"):gsub(".", "x") end,
  function() return ("aaaaaaaaaaaaaaaaaaaaaaa"):gsub("a", "bc") end,
  function() return ("abcabc"):gsub("abc", "%0%0") end,
  function() return ("abcabc"):gsub("bc", "", 1) end,
  function() return ("abc"):gsub("", "-") end,
  function() return ("abc"):gsub("x", "-") end,
  function() return ("a\0b\0c"):gsub("\0", "-") end,
  function() return ("a%c"):gsub("%", "-") end,
  function() return ("a(c"):gsub("(", "-") end,
  function() return ("a)c"):gsub(")", "-") end,
  function() return ("a]c"):gsub("]", "-") end,
  function() return ("a-c"):gsub("a-c", "-") end,
  function() return ("a\nc"):gsub("\n", " ") end,
  function() return ("abc"):gsub("b", nil) end,
  function() return ("abc"):gsub("b", 5) end,
  function() return ("abc"):gsub("b", "%") end,
  function() return string.gsub(505, "0", "1") end,
  function() return string.gsub(nil, "0", "1") end,
  function() return ("abc"):gsub("b", { b = "x" }) end,
  function() return re:match("player_1 has 57 health") end,
  function() return re:match("player_1 has 57x") end,
  function() return re:match("nobody") end,
  function() return re:match("a has 1 b has 2", 5) end,
  function() return re:match("a has 1", 500) end,
  function() return re:match("a has 1", -3) end,
  function() return re:match("a has 1", "2") end,
  function() return re:match(5) end,
  function() return re:match(nil) end,
  function() return re:match("f\195\188r has 9") end,
  function() return named:match("bob has 1") end,
  function() return empty:match("") end,
  function() return hl.regex("a|(b)"):match("a") end,
  function() return hl.t(0, "plain") end,
  function() return hl.t(0, "plain", 1, 2) end,
  function() return hl.t(0, "place", "A\1", "B") end,
  function() return hl.t(0, "place", "A") end,
  function() return hl.t(0, "who", { name = "bob" }) end,
  function() return hl.t(0, "no such key {1}", 5) end,
  function() return hl.t(0, 12) end,
  function() return hl.t(0, nil) end,
  function() return hl.send_message(0, "Money", { 800, 0 }) end,
  function() return hl.send_message(0, "Money", { 4294967295, 255 }) end,
  function() return hl.send_message(0, "Money", { -5, 1 }) end,
  function() return hl.send_message(0, "Money", { 1.5, 1 }) end,
  function() return hl.send_message(0, "Money", { 1, 256 }) end,
  function() return hl.send_message(0, "Money", { 1 }) end,
  function() return hl.send_message(0, "Money", { 1, 2, 3 }) end,
  function() return hl.send_message(0, "Money", { "1", 2 }) end,
  function() return hl.send_message(0, "Money", { 0 / 0, 2 }) end,
  function() return hl.send_message(1, "Money", { 7, 2 }) end,
  function() return hl.send_message(9, "Money", { 7, 2 }) end,
  function() return hl.send_message(-1, "Money", { 7, 2 }) end,
  function() return hl.send_message(0, "Radar", { 3, -1.03, 4095.875, 0.1 }) end,
  function() return hl.send_message(0, "Radar", { 3, 4096, 9000, 0 }) end,
  function() return hl.send_message(0, "AmmoX", "\1\2") end,
  function() return hl.set(1, "iuser1", 7), hl.get(1, "iuser1") end,
  function() return hl.set(1, "iuser1", 7.5), hl.get(1, "iuser1") end,
  function() return hl.set(1, "iuser1", 2 ^ 40) end,
  function() return hl.set(1, "iuser1", "7") end,
  function() return hl.set(1, "iuser1", 1, 2, 3) end,
  function() return hl.set(1, "fuser1", 0.1), hl.get(1, "fuser1") end,
  function() return hl.set(1, "fuser1", 1 / 0) end,
  function() return hl.set(1, "fuser1", 0 / 0) end,
  function() return hl.set(1, "fuser1", 2e9) end,
  function() return hl.set(1, "vuser1", 1, 2.5, -3), hl.get(1, "vuser1") end,
  function() return hl.set(1, "vuser1", 1, 2.5, 0 / 0) end,
  function() return hl.set(1, "vuser1", { 4, 5, 6 }), hl.get(1, "vuser1") end,
  function() return hl.set(1, "vuser1", 1) end,
  function() return hl.set(1, "health", 0) end,
  function() return hl.set(0, "iuser1", 1) end,
  function() return hl.set(500, "iuser1", 1) end,
  function() return hl.set(-1, "iuser1", 1) end,
  function() return hl.set(1.5, "iuser1", 1) end,
  function() return hl.set(1, "nothing", 1) end,
  function() return hl.set(1, "money", 5) end,
  function() return hl.set(1, "classname", 5) end,
  function() return hl.get(1, "classname"), hl.classname(1) end,
  function() return hl.get(500, "health") end,
  function() return hl.get(1, "owner"), hl.get(1, "origin") end,
  function() return hl.valid(1), hl.valid(500), hl.valid(1.5) end,
  function() return hl.valid(nil) end,
  function() return hl.players(), hl.players { alive = true } end,
  function() return hl.trace({ 0, 0, 0 }, { 1, 2, 3 }) end,
  function() return hl.trace({ 0, 0 }, { 1, 2, 3 }) end,
  function() return hl.trace({ 0, 0, 0 }, { 1, 2, 3 }, { ignore = 500 }) end,
  function() return hl.point_contents { 1, 2, 3 } end,
  function() return hl.point_contents { 1, 2 } end,
  function() return hl.find { near = { 0, 0, 0 }, radius = 100 } end,
  function() return hl.players { alive = false }, hl.players { alive = false, connecting = true } end,
  function() return hl.players { connecting = true }, hl.players {} end,
  function() return hl.players { team = "ct" }, hl.players { team = "t", alive = true } end,
  function() return hl.players { team = "ct", connecting = true } end,
  function() return hl.players { team = "spectator" }, hl.players { userid = 9 } end,
  function() return hl.players { bot = false, alive = true } end,
  function() return hl.players { alive = 1 } end,
  function() return hl.players { team = "none" } end,
  function() local list = hl.players() list[1] = 50 return hl.players() end,
  function()
    local list = { 9, 9, 9, 9, 9, 9, 9, 9, 9 }
    return hl.players(nil, list) == list, list, hl.players({ alive = true }, {}), #list
  end,
  function()
    local list = { 9, 9, 9, 9, 9, 9, 9, 9, 9 }
    return hl.players({ bot = false }, list) == list, list, hl.players({ userid = 9 }, list), #list
  end,
  function() return hl.players({ team = "spectator" }, { 9, 9 }) end,
  function() return hl.players(nil, 5) end,
  function() return hl.find { radius = 100, near = 1 } end,
  function() return hl.find { near = 500, radius = 100 } end,
  function() return hl.find { near = { 0, 0, 0 }, radius = -1 } end,
  function() return hl.find { near = { 0, 0, 0 }, radius = 0 / 0 } end,
  function() return hl.find { near = { 0, 0, 0 }, radius = "9" } end,
  function() return hl.find { near = { 0, 0 }, radius = 100 } end,
  function() return hl.find { near = { 0, 0, 0 } } end,
  function() return hl.find { radius = 100 } end,
  function() return hl.find { near = { 0, 0, 0 }, radius = 100, class = "player" } end,
  function() return hl.find { near = { 0, 0, 0 }, radius = 100, nothing = 1 } end,
  function() return re:test("player_1 has 57 health"), re:test("nobody"), re:test("") end,
  function() return re:test("a has 1 b has 2", 5), re:test("a has 1", 500) end,
  function() return re:test(nil) end,
  function() return re:test(5) end,
  function() return hl.regex("b$"):test("ab"), hl.regex("^b"):test("ab") end,
  function() return hl.regex("a??b|ab"):match("aab") end,
  function() return hl.regex("^b|b"):match("ab") end,
  function() return hl.regex("\\bcd"):match("abcd cd") end,
  function() return hl.user_info(1, "name"), hl.user_info(1, "") end,
}

-- Makes the garbage collector go round, so that what nothing holds is gone.
for i = 1, 1e6 do cases[0] = { i } end

local turn = 0
hl.on_think(function()
  turn = turn + 1
  local case = cases[turn]
  if not case then return end
  local out
  for i = 1, 80 do
    local got = { pcall(case) }
    for k = 1, #got do got[k] = show(got[k]) end
    local now = turn .. " " .. table.concat(got, ", ")
    if out and out ~= now then error("changed from " .. out .. " to " .. now) end
    out = now
  end
  hl.log(out)
end)
"#;

/// What the script logged, and the messages it sent. With `hooked`, a plugin sits in every
/// call of the engine.
fn answers(jit: bool, hooked: bool) -> (Vec<String>, String) {
    let (sink, lines) = capture();
    let config = HostConfig {
        budget: Duration::from_secs(2),
        ..HostConfig::default()
    };
    let mut host = PluginHost::<()>::new(config, sink);
    let mut hooks = GameHooks::<()>::default();
    let mut eng = MockEngine {
        hooked,
        ..MockEngine::default()
    };
    eng.reg_user_msg("AmmoX", 2);
    eng.reg_user_msg("Money", 5);
    eng.reg_user_msg("Radar", 7);
    let player = EntVars {
        classname: "player".into(),
        health: 100.0,
        ..EntVars::default()
    };
    let dead = EntVars {
        deadflag: 2,
        ..player.clone()
    };
    // Player 4 left and another client has the place; 5 has no data of the game yet.
    let players = [&player, &dead, &player, &player, &player, &player];
    eng.ents = vec![Some(EntVars::default())];
    eng.ents.extend(players.map(|p| Some(p.clone())));
    eng.ents.push(None);
    eng.serials = vec![Some(1); 7];
    eng.serials.push(None);
    eng.max_clients = 6;
    eng.userids = vec![7, 8, 9, 10, 11, 12];
    let row = PLAYER.iter().position(|row| row.name == "player_team");
    for (p, userid, team) in [(1, 7, 2), (2, 8, 2), (3, 9, 1), (4, 4, 1), (6, 12, 2)] {
        let values = &mut Snapshot::subject(&mut eng.data.players, p, userid, PLAYER.len()).values;
        values[row.expect("the team")] = team;
    }
    let script = ScriptPlugin::from_source("fast", SCRIPT)
        .with_jit(jit)
        .with_deadline(Duration::from_secs(2));
    host.load(Box::new(script), &mut hooks, &mut eng, None)
        .expect("load");
    let cases = SCRIPT.matches("\n  function()").count();
    for _ in 0..cases {
        think(&hooks, &mut eng, 1);
        host.end_frame();
    }
    let got = logged(&lines);
    assert_eq!(got.len(), cases, "one line per case: {got:#?}");
    (got, format!("{:?}", eng.messages))
}

#[test]
fn compiled_calls_answer_as_the_c_functions_do() {
    let slow = answers(false, false);
    // The dead one, the one who left and the one without data are told apart.
    let lists =
        ":true, {1=number:1 2=number:2 3=number:3 4=number:6}, {1=number:1 2=number:3 3=number:6}";
    assert!(slow.0.iter().any(|l| l.contains(lists)), "{:#?}", slow.0);
    for hooked in [false, true] {
        let fast = answers(true, hooked);
        for (f, s) in fast.0.iter().zip(&slow.0) {
            assert_eq!(f, s, "hooked: {hooked}");
        }
        assert_eq!(fast.1, slow.1, "the messages, hooked: {hooked}");
    }
}

/// `fast.lua` uses the FFI library. Nothing of it may be in reach of a script: not the
/// library, not a value of it, and not what loads it.
#[test]
fn no_value_of_the_ffi_library_is_in_reach() {
    let src = r#"
        local seen, count = {}, 0
        local function walk(v, path)
          assert(type(v) ~= "cdata", path)
          if (type(v) ~= "table" and type(v) ~= "string") or seen[v] then return end
          if type(v) == "string" then
            assert(v ~= "ffi", path)
          else
            seen[v], count = true, count + 1
            for k, x in pairs(v) do
              walk(k, path .. " key")
              walk(x, path .. "." .. tostring(k))
            end
          end
          local meta = getmetatable(v)
          if meta then walk(meta, path .. " meta") end
        end
        walk(_G, "_G")
        hl.log("walked " .. tostring(count > 5))
    "#;
    let (sink, lines) = capture();
    let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
    let mut hooks = GameHooks::<()>::default();
    let mut eng = MockEngine::default();
    let script = ScriptPlugin::from_source("walk", src).with_deadline(Duration::from_secs(2));
    host.load(Box::new(script), &mut hooks, &mut eng, None)
        .expect("load");
    assert!(
        logged(&lines).join("\n").contains("walked true"),
        "{:?}",
        logged(&lines)
    );
}
