//! The sample mods of plugins/scripts/mods in the server with bots. Each test runs once
//! with the mod and once without it, to show that what it sees is the mod's doing. Needs
//! `--features scripts` and TINYHLDS_DE_DUST2 in a game folder that has the bot files.

#![cfg(feature = "scripts")]

#[allow(dead_code)]
mod common;
#[allow(dead_code)]
mod play;

use std::path::{Path, PathBuf};

/// Kills by design, not by chance: every second a player of one team hurts one of the
/// other, hard. Which team starts changes each time.
const FIGHT: &str = r#"
local turns = 0
hl.timer(1, function()
  turns = turns + 1
  local side = { {}, {} }
  for p = 1, hl.max_clients() do
    if hl.classname(p) == "player" and hl.get(p, "deadflag") == 0 then
      local team = hl.get(p, "player_team")
      if side[team] then table.insert(side[team], p) end
    end
  end
  local a = turns % 2 + 1
  local from, to = side[a][1], side[3 - a][1]
  if from and to then hl.damage(to, from, from, DAMAGE, 0) end
end, true)
"#;

/// Says when a player who died is alive again with no new round in between.
const RESPAWN_PROBE: &str = r#"
local dead = {}
hl.on_restart_round(function() dead = {} end)
hl.on_post_player_killed(function(victim)
  dead[victim] = true
  hl.log("probe died " .. victim)
end)
hl.timer(0.5, function()
  for p in pairs(dead) do
    if hl.classname(p) == "player" and hl.get(p, "deadflag") == 0 then
      dead[p] = nil
      hl.log("probe back " .. p)
    end
  end
end, true)
"#;

/// Says when a player who has killed holds the weapon of the gun game's second level.
const LEVEL_PROBE: &str = r#"
local killers = {}
hl.on_post_player_killed(function(victim, killer)
  if killer ~= victim and hl.classname(killer) == "player" then
    killers[killer] = true
    hl.log("probe kill " .. killer)
  end
end)
hl.timer(0.5, function()
  for p in pairs(killers) do
    if hl.classname(p) == "player" and hl.get(p, "deadflag") == 0 then
      local pistol = hl.get(p, "item_slot2")
      if pistol and hl.classname(pistol) == "weapon_p228" then
        killers[p] = nil
        hl.log("probe level " .. p)
      end
    end
  end
end, true)
"#;

/// Says when a living player goes from the CT to the terrorist side within a round, and
/// how many have in this round.
const TURN_PROBE: &str = r#"
local before, live, count = {}, false, 0
hl.on_restart_round(function() live = false end)
hl.on_post_round_end(function() live = false end)
hl.on_post_on_round_freeze_end(function()
  live, before, count = true, {}, 0
  hl.log("probe live")
end)
hl.timer(0.25, function()
  if not live then return end
  for p = 1, hl.max_clients() do
    if hl.classname(p) == "player" and hl.get(p, "deadflag") == 0 then
      local team = hl.get(p, "player_team")
      if before[p] == 2 and team == 1 then
        count = count + 1
        hl.log("probe turned " .. count .. " health " .. hl.get(p, "health"))
      end
      before[p] = team
    end
  end
end, true)
"#;

fn script(mod_name: &str) -> (String, String) {
    let path: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../plugins/scripts/mods/{mod_name}/{mod_name}.lua"
    ));
    let source = std::fs::read_to_string(path).expect("the mod");
    (mod_name.to_string(), source)
}

/// Runs `scripts` with `ct` and `t` bots until `done` or `seconds`, and fails on any
/// error line.
fn run(
    test: &str,
    scripts: &[(String, String)],
    (ct, t): (usize, usize),
    seconds: u64,
    done: impl Fn(&[String]) -> bool,
) -> Option<Vec<String>> {
    let game = play::game_with_bots(test)?;
    let mut server = play::Server::start(game, test, scripts);
    // No shopping, so that a weapon a bot holds was given to it.
    server.console("mp_buytime 0");
    server.add_bots(ct, t);
    server.run_until(seconds, |_, lines, _| {
        let lines: Vec<String> = lines.iter().map(|l| l.1.clone()).collect();
        done(&lines)
    });
    let lines = server.stop();
    let errors: Vec<_> = lines.iter().filter(|l| l.0).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    Some(lines.into_iter().map(|l| l.1).collect())
}

fn count(lines: &[String], needle: &str) -> usize {
    lines.iter().filter(|l| l.contains(needle)).count()
}

fn probe(name: &str, source: &str) -> (String, String) {
    (name.to_string(), source.to_string())
}

fn fight(damage: u32) -> (String, String) {
    probe("zz_fight", &FIGHT.replace("DAMAGE", &damage.to_string()))
}

#[test]
fn deathmatch_brings_the_dead_back() {
    let probes = [fight(500), probe("zz_probe", RESPAWN_PROBE)];
    let mut with = vec![script("deathmatch")];
    with.extend(probes.clone());
    let Some(lines) = run("mod-deathmatch", &with, (3, 3), 60, |l| {
        count(l, "probe back") >= 8
    }) else {
        eprintln!("deathmatch_brings_the_dead_back did not run");
        return;
    };
    assert!(count(&lines, "probe back") >= 8, "{lines:#?}");

    let lines =
        run("mod-deathmatch-without", &probes, (3, 3), 15, |_| false).expect("the game folder");
    assert!(count(&lines, "probe died") >= 2, "{lines:#?}");
    assert_eq!(count(&lines, "probe back"), 0, "{lines:#?}");
}

#[test]
fn gungame_gives_the_next_weapon_for_a_kill() {
    let probes = [fight(500), probe("zz_probe", LEVEL_PROBE)];
    let mut with = vec![script("gungame")];
    with.extend(probes.clone());
    let Some(lines) = run("mod-gungame", &with, (3, 3), 60, |l| {
        count(l, "probe level") >= 2
    }) else {
        eprintln!("gungame_gives_the_next_weapon_for_a_kill did not run");
        return;
    };
    assert!(count(&lines, "probe level") >= 2, "{lines:#?}");

    let lines =
        run("mod-gungame-without", &probes, (3, 3), 15, |_| false).expect("the game folder");
    assert!(count(&lines, "probe kill") >= 2, "{lines:#?}");
    assert_eq!(count(&lines, "probe level"), 0, "{lines:#?}");
}

#[test]
fn zombie_turns_one_player_and_those_it_hits() {
    // Damage that does not kill, so that the humans stay to be turned.
    let probes = [fight(1), probe("zz_probe", TURN_PROBE)];
    let mut with = vec![script("zombie")];
    with.extend(probes.clone());
    // The second to turn in a round was hit by a zombie: the mod picks only one.
    let Some(lines) = run("mod-zombie", &with, (3, 3), 60, |l| {
        count(l, "probe turned 2 ") >= 1
    }) else {
        eprintln!("zombie_turns_one_player_and_those_it_hits did not run");
        return;
    };
    assert!(count(&lines, "probe turned 1 ") >= 1, "{lines:#?}");
    assert!(count(&lines, "probe turned 2 ") >= 1, "{lines:#?}");

    let lines = run("mod-zombie-without", &probes, (3, 3), 15, |_| false).expect("the game folder");
    assert!(count(&lines, "probe live") >= 1, "{lines:#?}");
    assert_eq!(count(&lines, "probe turned"), 0, "{lines:#?}");
}
