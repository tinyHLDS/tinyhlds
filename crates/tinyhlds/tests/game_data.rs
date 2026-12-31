//! Player, weapon and rules data at the ends of its ranges, written to real bots in the
//! full server, which plays on. Needs `--features scripts` and TINYHLDS_DE_DUST2 in a
//! game folder that has the bot files (BotProfile.db and maps/de_dust2.nav).

#![cfg(feature = "scripts")]

#[allow(dead_code)]
mod common;

use std::fmt::Write;
use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use gs_hooks::gamedata::{Data, PLAYER, RULES, WEAPON};
use tinyhlds::{start, Level, Log, Options};

fn rows(rows: &[Data]) -> String {
    let mut out = String::new();
    for r in rows.iter().filter(|r| r.read_only.is_none()) {
        let _ = write!(out, "{{\"{}\", {:?}, {:?}}},", r.name, r.min, r.max);
    }
    out
}

/// Each tick writes one row, to every bot and its weapons or to the rules: first one end
/// of the range on every second bot and the other on the rest, then the other way round.
const WRITE: &str = r#"
local live, at, wrote = false, 0, 0
hl.on_post_on_round_freeze_end(function() live = true end)
local function put(f, ...) if pcall(f, ...) then wrote = wrote + 1 end end
hl.timer(0.05, function()
  if not live then return end
  at = at + 1
  local pass = 0
  local i = at
  for _, group in ipairs({PLAYER, WEAPON, RULES, PLAYER, WEAPON, RULES}) do
    pass = pass + 1
    if i <= #group then
      local name, min, max = group[i][1], group[i][2], group[i][3]
      local second = pass > 3
      if group == RULES then
        put(hl.rules_set, name, second and max or min)
      else
        for p = 1, 6 do
          local v = ((p % 2 == 0) == second) and min or max
          if group == PLAYER then
            put(hl.set, p, name, v)
          else
            for slot = 1, 5 do
              local ok, w = pcall(hl.get, p, "item_slot" .. slot)
              if ok and w then put(hl.set, w, name, v) end
            end
          end
        end
      end
      return
    end
    i = i - #group
  end
  if i == 1 then hl.log("written " .. wrote) hl.restart_round(1) end
  if i == 100 then hl.log("played on") end
end, true)
"#;

#[test]
fn range_ends_of_game_data_do_not_stop_the_server() {
    let name = "range_ends_of_game_data_do_not_stop_the_server";
    let Some(game) = common::game_dir_or_skip(name) else {
        return;
    };
    if !game.join("BotProfile.db").exists() || !game.join("maps/de_dust2.nav").exists() {
        eprintln!("skipped {name}: no bot files");
        return;
    }
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("game-data-scripts");
    if dir.exists() {
        std::fs::remove_dir_all(&dir).expect("empty dir");
    }
    std::fs::create_dir_all(&dir).expect("create dir");
    let script = format!(
        "local PLAYER = {{{}}}\nlocal WEAPON = {{{}}}\nlocal RULES = {{{}}}\n{WRITE}",
        rows(&PLAYER),
        rows(&WEAPON),
        rows(&RULES),
    );
    std::fs::write(dir.join("write.lua"), script).expect("write the script");

    let (sink, logged) = channel();
    let log: Log = Box::new(move |level: Level, msg: &str| {
        let error = matches!(level, Level::Error);
        let _ = sink.send((error, msg.to_string()));
    });
    let opts = Options {
        scripts: Some(dir),
        ..common::dust2(game, 0)
    };
    let running = start(opts, log).expect("server starts");
    for line in [
        "mp_freezetime 1",
        "mp_autoteambalance 0",
        "mp_limitteams 0",
        "bot_join_after_player 0",
        "bot_quota_mode normal",
        "bot_quota 0",
        "bot_add_ct",
        "bot_add_ct",
        "bot_add_ct",
        "bot_add_t",
        "bot_add_t",
        "bot_add_t",
    ] {
        running.send_console(line).expect("the server runs");
    }
    let mut lines: Vec<(bool, String)> = Vec::new();
    let start = Instant::now();
    while !lines.iter().any(|(_, l)| l.contains("played on"))
        && start.elapsed() < Duration::from_secs(90)
    {
        std::thread::sleep(Duration::from_millis(100));
        lines.extend(logged.try_iter());
    }
    running.stop().expect("server stops");
    lines.extend(logged.try_iter());
    // The game may refuse the change to the spectators, which the write reports as any
    // queued action does.
    let errors: Vec<_> = (lines.iter())
        .filter(|(e, l)| *e && !l.ends_with("the game refused the spectator"))
        .collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    for said in ["written ", "played on"] {
        assert!(lines.iter().any(|(_, l)| l.contains(said)), "{lines:?}");
    }
    for (_, l) in lines.iter().filter(|(_, l)| l.contains("written ")) {
        println!("{l}");
    }
}
