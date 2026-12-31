//! The server console commands GameDLLInit adds, with the ones of InstallCommands.

use std::collections::BTreeMap;
use std::time::Instant;

use gs_hooks::surface::{CvarRef, EngineApi, EntField};
use gs_hooks::CombatHooks;

use super::cvars::APP_VERSION;
use super::{event, Rules, WinStatus};
use crate::bots::BotManager;
use crate::entity::GameState;
use crate::entvars::atof;
use crate::player::{Ids, Player};

/// Where the source of this server is.
const SOURCE_URL: &str = "https://github.com/tinyHLDS/tinyhlds";

/// The commands that `console_command` runs: the two of InstallCommands and the three of
/// GameDLLInit.
pub(super) const NAMES: [&str; 5] = ["perf_test", "print_ent", "game", "endround", "swapteams"];

/// Runs the game's console command `args[0]`, in any letter case. False when the game has no
/// such command.
pub(crate) fn console_command(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &mut Rules,
    state: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    args: &[&str],
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let Some((name, args)) = args.split_first() else {
        return false;
    };
    match name.to_ascii_lowercase().as_str() {
        "game" => version(eng, args),
        "endround" => end_round(eng, ids, rules, players, args, hooks),
        "swapteams" => swap_teams(eng, ids, rules, &mut state.bots, players, args, hooks),
        "perf_test" => perf_test(eng),
        "print_ent" => print_entities(eng, state, players),
        _ => return false,
    }
    true
}

fn version(eng: &mut dyn EngineApi, args: &[&str]) {
    if !args
        .first()
        .is_some_and(|a| a.eq_ignore_ascii_case("version"))
    {
        return;
    }
    eng.server_print(&format!("tinyhlds game version: {APP_VERSION}\n"));
    // No build date goes into the binary, so that two builds of one source compare equal.
    eng.server_print("Build date: not recorded\n");
    eng.server_print(&format!("Build from: {SOURCE_URL}\n"));
}

/// `endround 1` or `T` is a Terrorist win, `2` or `CT` a CT win, and anything else a draw.
fn end_round(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &mut Rules,
    players: &mut BTreeMap<u16, Player>,
    args: &[&str],
    hooks: &CombatHooks,
) {
    let (status, event) = match args {
        [w] if w.starts_with('1') || w.eq_ignore_ascii_case("T") => {
            (WinStatus::Terrorists, event::TERRORISTS_WIN)
        }
        [w] if w.starts_with('2') || w.eq_ignore_ascii_case("CT") => {
            (WinStatus::Cts, event::CTS_WIN)
        }
        _ => (WinStatus::Draw, event::END_DRAW),
    };
    rules.round_end(eng, ids, players, hooks, status, event);
}

/// `swapteams SECONDS` restarts the round after that time, 1 second when it is not given, and
/// `swapteams 0` does not restart it.
fn swap_teams(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &mut Rules,
    bots: &mut BotManager,
    players: &mut BTreeMap<u16, Player>,
    args: &[&str],
    hooks: &gs_hooks::CombatHooks,
) {
    rules.swap_all_players(eng, ids, bots, players, hooks);
    let delay = args.first().map_or(1.0, atof);
    if delay > 0.0 {
        eng.cvar_set_float(CvarRef::Name("sv_restartround"), delay);
    }
}

/// `perf_test` tells how long 100 searches for four classes take, in milliseconds. The original
/// times its old search and its hash table. This server has one search, which both lines time.
fn perf_test(eng: &mut dyn EngineApi) {
    for search in ["old", "new"] {
        let start = Instant::now();
        for _ in 0..100 {
            for class in [
                "info_player_start",
                "info_player_deathmatch",
                "player",
                "bodyque",
            ] {
                let mut last = None;
                while let Some(ent) = eng.find_entity_by_string(last, EntField::ClassName, class) {
                    last = Some(ent);
                }
            }
        }
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        eng.server_print(&format!(" Time in {search} search loop {ms:.4}\n"));
    }
}

/// `stringsHashTable.Count`.
const HASH_BUCKETS: u32 = 2048;

fn case_insensitive_hash(text: &str) -> u32 {
    let hash = gs_proto::text::Text::raw(text)
        .iter()
        .fold(0u32, |hash, c| {
            // A char is signed, and only A to Z are made small.
            let c = i32::from(c.to_ascii_lowercase() as i8) as u32;
            c.wrapping_add(hash.wrapping_mul(2))
        });
    hash % HASH_BUCKETS
}

/// `print_ent` logs every entity but the world by class, in the order of the original hash table: a
/// class has the bucket of its hash, or the next free one. The last word is an address.
fn print_entities(eng: &mut dyn EngineApi, state: &GameState, players: &BTreeMap<u16, Player>) {
    let mut buckets: BTreeMap<u32, (String, Vec<String>)> = BTreeMap::new();
    for ent in state.with_game_data(players) {
        let Some(v) = eng.ent(ent).filter(|v| !v.classname.is_empty()) else {
            continue;
        };
        let mut hash = case_insensitive_hash(&v.classname);
        while buckets
            .get(&hash)
            .is_some_and(|(class, _)| *class != v.classname)
        {
            hash = (hash + 1) % HASH_BUCKETS;
        }
        let (_, lines) = (buckets.entry(hash)).or_insert_with(|| (v.classname.clone(), Vec::new()));
        lines.push(format!("Print: {} {ent} {v:p}\n", v.classname));
    }
    for line in buckets.values().flat_map(|(_, lines)| lines) {
        crate::util_log_printf(eng, line);
    }
}
