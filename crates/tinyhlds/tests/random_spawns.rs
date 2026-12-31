//! 32 bots on the spots of `mp_randomspawn`, who come back as soon as they are dead: none
//! appears in a wall, above a drop or somewhere that hurts it, and none is stuck.
//! Needs `--features scripts` and TINYHLDS_DE_DUST2.

#![cfg(feature = "scripts")]

#[allow(dead_code)]
mod common;
#[allow(dead_code)]
mod play;

use std::path::PathBuf;

use play::Server;
use tinyhlds::Options;

const WATCH: &str = r#"
local spots, fresh, spawns, checked, walked = {}, {}, 0, 0, 0
local latest = {}
local function bad(what, player)
  local x, y, z = hl.origin(player)
  hl.log(string.format("BAD %s: %.0f %.0f %.0f", what, x, y, z))
end
local function solid(player, at)
  return hl.trace(at, at, { hull = "human", ignore = player, monsters = false }).start_solid
end
hl.on_post_player_spawn(function(player)
  local info = hl.player_info(player)
  if not info or not info.alive then return end
  if #spots == 0 then
    for _, ent in ipairs(hl.find({ class = "info_spawn_point" })) do
      spots[#spots + 1] = { hl.origin(ent) }
    end
  end
  local x, y, z = hl.origin(player)
  local at_spot = false
  for _, s in ipairs(spots) do
    if math.abs(s[1] - x) < 1 and math.abs(s[2] - y) < 1 and math.abs(s[3] + 1 - z) < 1 then
      at_spot = true
    end
  end
  if not at_spot then bad("away from a spot", player) end
  if solid(player, { x, y, z }) then bad("in a wall", player) end
  -- It looks into the open: eyes 17 above the origin, 64 units ahead.
  for _, ent in ipairs(hl.find({ class = "info_spawn_point" })) do
    local a, b, c = hl.origin(ent)
    if math.abs(a - x) < 1 and math.abs(b - y) < 1 and math.abs(c + 1 - z) < 1 then
      local _, yaw = hl.get(ent, "angles")
      local ahead = { x + 64 * math.cos(math.rad(yaw)), y + 64 * math.sin(math.rad(yaw)), z + 17 }
      if hl.trace({ x, y, z + 17 }, ahead, { monsters = false }).fraction < 1 then
        bad("faces a wall", player)
      end
    end
  end
  local floor = hl.trace({ x, y, z }, { x, y, z - 4 }, { hull = "human", ignore = player })
  if floor.fraction >= 1 then bad("in the air", player) end
  spawns = spawns + 1
  local mine = spawns
  fresh[player], latest[player] = true, mine
  -- Half a second later it is not inside a wall, and it has not dropped off.
  hl.timer(0.5, function()
    local now = hl.player_info(player)
    if latest[player] ~= mine or not now or not now.alive then return end
    local a, b, c = hl.origin(player)
    if solid(player, { a, b, c }) and solid(player, { a, b, c + 18 }) then bad("stuck", player) end
    if z - c > 100 then bad("fell", player) end
  end)
  -- What hurts after this is from where it walked, not from where it appeared.
  hl.timer(1.5, function()
    if latest[player] == mine then fresh[player] = nil end
  end)
  -- A bot that can move has left the spot after some seconds.
  hl.timer(14, function()
    local now = hl.player_info(player)
    if latest[player] ~= mine or not now or not now.alive then return end
    local a, b = hl.origin(player)
    checked = checked + 1
    if math.abs(a - x) + math.abs(b - y) > 64 then walked = walked + 1 end
  end)
end)
hl.on_take_damage(function(victim, inflictor, attacker, damage, bits)
  -- DMG_FALL, and what a trigger_hurt of a map deals soon after a spawn.
  if bit.band(bits, 32) ~= 0 and fresh[victim] then bad("fall damage", victim) end
end)
hl.timer(1, function()
  hl.log(string.format("RUN spots %d spawns %d checked %d walked %d;", #spots, spawns, checked, walked))
end, true)
"#;

fn run(map: &str) {
    let test = "32_bots_on_random_spawns";
    let Some(game) = play::game_with_bots(test) else {
        return;
    };
    if !game.join(format!("maps/{map}.nav")).exists() {
        eprintln!("skipped {test}: {map} has no .nav file");
        return;
    }
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("random-spawns-{map}"));
    std::fs::create_dir_all(&dir).expect("create dir");
    std::fs::write(dir.join("watch.lua"), WATCH).expect("write the script");
    let mut opts = Options {
        scripts: Some(dir),
        ..common::dust2(game, 0)
    };
    opts.cvars[0].1 = map.to_string();
    let mut server = Server::with(opts);
    for line in [
        "mp_randomspawn 1",
        "mp_forcerespawn 1",
        "mp_round_infinite 1",
        "mp_respawn_immunitytime 0",
        "mp_freezetime 0",
    ] {
        server.console(line);
    }
    server.add_bots(16, 16);
    // Until enough bots have come back.
    let mut last = String::new();
    let mut bad = Vec::new();
    let done = server.run_until(90, |_, lines, ticks| {
        bad = lines
            .iter()
            .filter(|(_, l)| l.contains("BAD "))
            .map(|(_, l)| l.clone())
            .collect();
        if let Some((_, l)) = lines.iter().rev().find(|(_, l)| l.contains("RUN ")) {
            last.clone_from(l);
        }
        ticks >= 800
    });
    println!("{map}: {last}");
    server.stop();
    assert!(done, "{map}: the run ended early");
    assert!(bad.is_empty(), "{map}: {bad:?}");
    let number = |word: &str| -> u32 {
        let rest = last.split_once(word).expect(word).1.trim_start();
        let digits = rest.split(|c: char| !c.is_ascii_digit()).next();
        digits.and_then(|d| d.parse().ok()).expect(word)
    };
    assert_eq!(number("spots"), 128, "{map}: {last}");
    assert!(number("spawns") >= 32, "{map}: {last}");
    let (checked, walked) = (number("checked"), number("walked"));
    assert!(checked >= 16 && walked >= checked * 3 / 4, "{map}: {last}");
}

#[test]
fn bots_on_de_dust2() {
    run("de_dust2");
}

#[test]
fn bots_on_de_inferno() {
    run("de_inferno");
}

#[test]
fn bots_on_de_aztec() {
    run("de_aztec");
}

#[test]
fn bots_on_de_nuke() {
    run("de_nuke");
}

#[test]
fn bots_on_cs_italy() {
    run("cs_italy");
}

#[test]
fn bots_on_cs_assault() {
    run("cs_assault");
}

#[test]
fn bots_on_as_oilrig() {
    run("as_oilrig");
}
