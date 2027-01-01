//! What goes from one plugin to another: plain values in memory and all others on the stack
//! must give the same. Each case runs many times, so that LuaJIT compiles it.

use super::*;
use crate::Addons;
use gs_mod::{Ctx, Manager};

const OTHER: &str = r##"
hl.plugin { name = "Other", version = "1", author = "x" }
local asker
local function back(name)
  asker = asker or hl.use("asker", { optional = true })
  return asker and asker[name]
end
hl.provide("other", {
  echo = function(...) return ... end,
  count = function(...) return select("#", ...) end,
  two = function(a, b) return a, b end,
  boom = function(text) error(text, 0) end,
  caller = function() return hl.caller() end,
  back = function(name, ...) return back(name)(...) end,
  garbage = function(n) local t for i = 1, n do t = { i, tostring(i) } end return "n" .. #t end,
})
heard = 0
hl.provide("heard", { count = function() return heard end })
hl.on_event("quiet", function(...) heard = heard + select("#", ...) end)
hl.on_event("loud", function(a) return a end)
hl.on_event("text", function(a, b) return a .. b end)
hl.on_event("list", function(a) return { a[1] + 1 } end)
hl.on_event("stop", function(a) if a then return hl.BLOCK end end)
hl.on_event("bad", function() error("ouch", 0) end)
hl.on_event("loop", function(n) return n end)
"##;

const ASKER: &str = r##"
hl.plugin { name = "Asker", version = "1", author = "x" }
local other, heard = hl.use("other"), hl.use("heard")
local quiet, loud, text, list = hl.event("quiet"), hl.event("loud"), hl.event("text"), hl.event("list")
local stop, kept, bad = hl.event("stop", { stop = true }), hl.event("stop"), hl.event("bad")
local loop, nobody = hl.event("loop"), hl.event("nobody")
hl.provide("asker", {
  plain = function(a) return a + 1 end,
  again = function(a) return other.echo(a, "again") end,
  hang = function() while true do end end,
})
hl.on_event("loop", function(n) if n > 0 then loop:fire(n - 1) end return "own" .. n end)

local function same(got, want)
  if type(want) ~= "table" then
    if got ~= want then error("got " .. tostring(got) .. ", not " .. tostring(want), 0) end
    return
  end
  for k, v in pairs(want) do same(got[k], v) end
  for k in pairs(got) do if want[k] == nil then error("also has " .. tostring(k), 0) end end
end
local function pack(...) return { n = select("#", ...), ... } end

local long = ("x"):rep(5000)
local cases = {
  function() same(pack(other.echo()), { n = 0 }) end,
  function() same(pack(other.echo(nil)), { n = 1 }) end,
  function() same(pack(other.echo(1.5, "a\0b", true, false)), { n = 4, 1.5, "a\0b", true, false }) end,
  function() same(pack(other.echo(nil, 2, nil)), { n = 3, nil, 2 }) end,
  function() same(pack(other.echo(1, 2, 3, 4, 5, 6)), { n = 6, 1, 2, 3, 4, 5, 6 }) end,
  function() same(pack(other.echo({ 1, { 2 } }, "t")), { n = 2, { 1, { 2 } }, "t" }) end,
  function() same(#other.echo(long), 5000) end,
  function() same(other.count(nil, nil), 2) end,
  function() same(pack(other.two(1)), { n = 2, 1 }) end,
  function() same(pack(other.two(1, 2, 3)), { n = 2, 1, 2 }) end,
  function() same(pack(pcall(other.boom, "bang")).n, 2) end,
  function()
    local ok, why = pcall(other.boom, "bang")
    same(ok, false)
    assert(why:find("bang", 1, true), why)
    same(other.echo(7), 7)
  end,
  function() same(other.caller(), "asker") end,
  function() same(other.back("plain", 4), 5) end,
  function() same(pack(other.back("again", 4)), { n = 2, 4, "again" }) end,
  function() same(other.garbage(50), "n2") end,
  function() local s = 0 for i = 1, 100 do s = s + other.echo(i) end same(s, 5050) end,
  -- A statement, and each way to take what comes back.
  function()
    local before = heard.count()
    for i = 1, 100 do quiet:fire(i, 2) end
    quiet:fire()
    quiet:fire({}, 2, 3)
    same(heard.count() - before, 203)
  end,
  function() same(pack(quiet:fire(1)), { n = 2, {}, false }) end,
  function() for i = 1, 100 do same(#quiet:fire(i), 0) end end,
  function() for i = 1, 100 do local a, b = nobody:fire(i) same(a, {}) same(b, false) end end,
  function() local a = quiet:fire(1) local b = quiet:fire(1) assert(a ~= b) end,
  function() same(pack((quiet:fire(1))), { n = 1, {} }) end,
  function() local t = { quiet:fire(1) } same(t, { {}, false }) end,
  function() same(pack(pcall(quiet.fire, quiet, 1)), { n = 3, true, {}, false }) end,
  function()
    local go = coroutine.wrap(function() return quiet:fire(1) end)
    same(pack(go()), { n = 2, {}, false })
  end,
  function()
    local function last() return quiet:fire(1) end
    last()
    same(pack(last()), { n = 2, {}, false })
  end,
  function() for i = 1, 100 do same(loud:fire(i), { { plugin = "other", value = i } }) end end,
  function() same(loud:fire("word"), { { plugin = "other", value = "word" } }) end,
  function() same(loud:fire(false), { { plugin = "other", value = false } }) end,
  function() same(loud:fire({ 3 }), { { plugin = "other", value = { 3 } } }) end,
  function() same(loud:fire(nil), {}) end,
  function() loud:fire(1) end,
  function() same(text:fire("a", "b"), { { plugin = "other", value = "ab" } }) end,
  function() same(list:fire({ 1 }), { { plugin = "other", value = { 2 } } }) end,
  function() same(pack(stop:fire(true)), { n = 2, {}, true }) end,
  function() same(pack(stop:fire(false)), { n = 2, {}, false }) end,
  function() stop:fire(true) same(pack(kept:fire(false)), { n = 2, {}, false }) end,
  function() same(#loop:fire(2), 2) end,
}

local turn = 0
hl.on_think(function()
  turn = turn + 1
  -- In ten frames each: one call may run for 5 ms.
  local case, part = math.ceil(turn / 10), turn % 10
  if case <= #cases then
    for i = 1, 8 do
      local ok, why = pcall(cases[case])
      if not ok then error("case " .. case .. ", round " .. i .. ": " .. tostring(why), 0) end
    end
    if part == 0 then hl.log("case " .. case .. " of " .. #cases) end
  elseif part == 1 then
    same(pack(bad:fire(1)), { n = 2, {}, false })
    same(other.echo(7), 7)
    hl.log("before the hang")
    pcall(other.back, "hang")
    while true do end
  end
end)
"##;

#[test]
fn values_events_and_errors_between_plugins() {
    let dir = std::env::temp_dir().join(format!("tinyhlds-peers-{}", std::process::id()));
    for (name, text) in [("other", OTHER), ("asker", ASKER)] {
        let folder = dir.join("addons/th/scripting").join(name);
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(folder.join("init.lua"), text).expect("write");
    }
    let (sink, lines) = capture();
    let config = HostConfig {
        budget: Duration::from_secs(60),
        ..HostConfig::default()
    };
    let mut host = PluginHost::<()>::new(config, std::sync::Arc::clone(&sink));
    let mut hooks = GameHooks::<()>::default();
    let mut eng = MockEngine::default();
    let mut addons = Addons::open(&dir, true, sink).expect("addons");
    let ctx = Ctx {
        hooks: &mut hooks,
        combat: None,
        eng: &mut eng,
    };
    Manager::<()>::before_map(&mut addons, &mut host, "de_dust2", ctx);
    let cases = ASKER[ASKER.find("local cases").expect("the cases")..]
        .lines()
        .filter(|l| *l == "  function()" || l.starts_with("  function() "))
        .count();
    for _ in 0..cases * 10 + 2 {
        think(&hooks, &mut eng, 1);
        host.end_frame();
    }
    let got = logged(&lines);
    drop(addons);
    // The log is written on a thread of its own, which may still add to the folder.
    let _ = std::fs::remove_dir_all(&dir);
    let all = &got;
    for n in 1..=cases {
        let line = format!("case {n} of {cases}");
        assert!(got.iter().any(|l| l.ends_with(&line)), "{line}: {all:#?}");
    }
    assert!(all.iter().any(|l| l.contains("ouch")), "{all:#?}");
    assert!(
        got.iter().any(|l| l.contains("before the hang")),
        "{all:#?}"
    );
    // The callback ran on the time of the plugin that waits, so that one is stopped, and the
    // one between them is not.
    let paused = |name: &str| {
        let line = format!("script {name} paused: on_think ran past");
        got.iter().any(|l| l.contains(&line))
    };
    assert!(paused("asker") && !paused("other"), "{all:#?}");
}
