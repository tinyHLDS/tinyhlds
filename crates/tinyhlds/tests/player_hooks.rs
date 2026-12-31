//! The example scripts in the full server with bots: the player hooks fire over a round.
//! Needs `--features scripts` and TINYHLDS_DE_DUST2 in a game folder that has the bot files
//! (BotProfile.db and maps/de_dust2.nav).

#![cfg(feature = "scripts")]

#[allow(dead_code)]
mod common;

use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use tinyhlds::{start, Level, Log, Options};

/// The hooks that a bot's join, spawn, movement, round and death go through.
const HOOKS: [&str; 122] = [
    "weapon_primary_attack",
    "weapon_reload",
    "weapon_idle",
    "item_deploy",
    "item_add_to_player",
    "item_attach_to_player",
    "weapon_reset_empty_sound",
    "weapon_extract_ammo",
    "item_holster",
    "event_playback",
    "get_into_game",
    "add_account",
    "round_respawn",
    "player_spawn",
    "give_default_items",
    "select_spawn_point",
    "set_animation",
    "death_sound",
    "player_death_think",
    "precache",
    "reset_max_speed",
    "update_client_data",
    "update_status_bar",
    "impulse_commands",
    "start_death_cam",
    "start_observer",
    "observer_set_mode",
    "observer_think",
    "get_force_camera",
    "add_player_item",
    "remove_player_item",
    "give_ammo",
    "give_named_item",
    "has_restrict_item",
    "remove_all_items",
    "can_have_player_item",
    "dead_player_weapons",
    "player_got_weapon",
    "should_switch_weapon",
    "get_next_best_weapon",
    "remove_guns",
    "give_c4",
    "buy_gun_ammo",
    "buy_weapon_by_weapon_id",
    "buy_item",
    "create_weapon_box",
    "weaponbox_set_model",
    "drop_player_item",
    "give_shield",
    "drop_shield",
    "round_end",
    "check_win_conditions",
    "restart_round",
    "clean_up_map",
    "on_round_freeze_end",
    "rules_think",
    "check_map_conditions",
    "rules_player_spawn",
    "fplayer_can_respawn",
    "get_player_spawn_spot",
    "rules_client_user_info_changed",
    "player_killed",
    "death_notice",
    "send_death_message",
    "team_full",
    "team_stacked",
    "install_game_rules",
    "can_deploy",
    "default_deploy",
    "default_reload",
    "item_post_frame",
    "kick_back",
    "send_weapon_anim",
    "fire_bullets3",
    "is_penetrable_entity",
    "clear_multi_damage",
    "add_multi_damage",
    "apply_multi_damage",
    "pm_move",
    "pm_air_move",
    "pm_update_step_sound",
    "pm_duck",
    "pm_play_step_sound",
    "pm_air_accelerate",
    "reset_sequence_info",
    "bot_manager_on_event",
    "show_vgui_menu",
    "show_menu",
    "hint_message_ex",
    "create_fake_client",
    "cvar_direct_set",
    "execute_server_string_cmd",
    "validate_command",
    "sv_start_sound",
    "pf_remove",
    "ed_alloc",
    "ed_free",
    "allow_physent",
    "get_entity_init",
    "activate_server",
    "transfer_consistency_info",
    "set_model",
    "set_size",
    "set_origin",
    "set_view",
    "light_style",
    "decal_index",
    "model_index",
    "drop_to_floor",
    "trace_texture",
    "pm_find_texture_type",
    "find_entity_by_string",
    "find_entity_in_sphere",
    "info_key_value",
    "player_auth_id",
    "set_client_maxspeed",
    "set_client_key_value",
    "set_physics_key_value",
    "reg_user_msg",
    "alert_message",
    "game_description",
    "can_skip_player",
];

/// Makes the bots meet and shop by design, not by chance. Both teams spawn on the CT
/// spots, each player on one of its own, so they see each other at once. A purchase
/// becomes a shield (slot 8) while no counter-terrorist has one, and stays one for
/// the player who has it. Every weapon bought becomes an MP5 (19), which kicks back and is soon
/// reloaded.
const MEET: &str = r#"
local spots = {}
hl.on_select_spawn_point(function(player)
  if #spots == 0 then
    for e = hl.max_clients() + 1, 900 do
      if hl.classname(e) == "info_player_start" then
        spots[#spots + 1] = e
        if #spots == hl.max_clients() or #spots == 8 then break end
      end
    end
  end
  if #spots > 0 then
    return hl.OVERRIDE, spots[(player - 1) % #spots + 1]
  end
end)

hl.on_buy_weapon_by_weapon_id(function() hl.set_arg("weapon", 19) end)

local owner
hl.on_give_shield(function(player) owner = owner or player end)
hl.on_post_remove_all_items(function(player)
  if owner == player then owner = nil end
end)
hl.on_buy_item(function(player, slot)
  if owner == nil or owner == player then hl.set_arg("slot", 8) end
end)
"#;

/// The plugin actions on a live terrorist, from a timer, once a shield was dropped: they end
/// the round, which would keep its owner from dropping it. They wait for a round that is
/// not over, which end_round needs. A queued action that fails is an error line, which
/// fails the test.
const ACT: &str = r#"
local seen, timer, dropped = 0, nil, false
hl.add_cvar_listener("mp_startmoney", function(_, old, new)
  hl.log("cvar heard " .. old .. " " .. new)
end)
hl.on_drop_shield(function() dropped = true end)
local live = false
hl.on_post_on_round_freeze_end(function() live = true end)
hl.on_post_round_end(function() live = false end)
timer = hl.timer(1, function()
  local n = 0
  for p = 1, hl.max_clients() do
    if hl.classname(p) == "player" then n = n + 1 end
  end
  if n == 6 and dropped then seen = seen + 1 end
  if seen < 5 or not live then return end
  assert(hl.cancel_timer(timer))
  hl.end_round("draw")
  hl.kill(6)
  hl.respawn(6)
  hl.strip_weapons(6, false)
  hl.give_item(6, "weapon_ak47")
  hl.set_clip(6, "weapon_ak47", 7)
  hl.set_ammo(6, "762Nato", 40)
  hl.remove_other("weapon_ak47")
  hl.set_team(6, "ct")
  hl.set_team(6, "t")
  hl.set_health(6, 90)
  assert(hl.get(6, "health") == 90 and hl.get(6, "classname") == "player")
  hl.set(6, "health", 91)
  hl.set(6, "velocity", 0, 0, 100)
  hl.set(6, "movetype", hl.get(6, "movetype"))
  hl.set(6, "money", 900)
  assert(hl.get(6, "money") == 900)
  hl.set(6, "frags", 3)
  hl.set(hl.get(6, "active_item"), "accuracy", 0.5)
  hl.rules_set("ct_wins", 2)
  assert(hl.rules_get("ct_wins") == 2 and hl.get(6, "player_team") > 0)
  hl.set_armor(6, 50, true)
  hl.set_money(6, 800)
  hl.give_money(6, 100)
  hl.set_player_model(6, "leet")
  hl.set_origin(6, hl.origin(6))
  hl.set_velocity(6, 0, 0, 100)
  hl.set_angles(6, 0, 90, 0)
  hl.freeze(6, true)
  hl.freeze(6, false)
  hl.chat(6, "one")
  hl.chat_team("t", "team")
  hl.chat_all("all")
  hl.center_print(6, "centre")
  hl.hud_text(6, 1, -1, -1, 255, 255, 255, 2, "hud")
  hl.show_menu(6, 3, 2, "menu")
  hl.play_sound(6, "common/null.wav")
  local made = hl.create_entity("info_target")
  hl.set_model(made, "models/w_ak47.mdl")
  hl.remove_entity(made)
  assert(hl.find_entity(0, "classname", "info_player_start") > 0)
  hl.damage(6, 0, 0, 5, 0)
  hl.set_round_time(90)
  hl.kill(6)
  hl.restart_round(2)
  hl.log("actions done")
end, true)
"#;

#[test]
fn the_player_hooks_fire_over_a_round() {
    let Some(game) = common::game_dir_or_skip("the_player_hooks_fire_over_a_round") else {
        return;
    };
    if !game.join("BotProfile.db").exists() || !game.join("maps/de_dust2.nav").exists() {
        eprintln!("skipped the_player_hooks_fire_over_a_round: no bot files");
        return;
    }
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("player-hook-scripts");
    // Every script in the folder is loaded, also one that an older run left there.
    if dir.exists() {
        std::fs::remove_dir_all(&dir).expect("empty dir");
    }
    std::fs::create_dir_all(&dir).expect("create dir");
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/scripts/examples");
    for entry in std::fs::read_dir(examples).expect("examples") {
        let entry = entry.expect("an example");
        std::fs::copy(entry.path(), dir.join(entry.file_name())).expect("copy");
    }
    // Each hook says once that it ran. One plugin for each, as the frame budget is a
    // plugin's and several of these run for every player in every frame.
    for h in HOOKS {
        let probe = format!(
            "local seen\nhl.on_post_{h}(function()\n  \
             if not seen then seen = true hl.log(\"probe {h}\") end\nend)\n"
        );
        std::fs::write(dir.join(format!("zz_probe_{h}.lua")), probe).expect("write the probe");
    }

    std::fs::write(dir.join("meet.lua"), MEET).expect("write the helper");
    std::fs::write(dir.join("act.lua"), ACT).expect("write the actions");

    // A channel, as a lock held while the lines are searched would stall the scripts' hl.log
    // and count as their time.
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
    let send = |line: &str| running.send_console(line).expect("the server runs");
    // Three bots a side with no human, whatever the game folder's configs say.
    for line in [
        // Time to buy: a bot that sees an enemy fights instead.
        "mp_freezetime 3",
        "mp_autoteambalance 0",
        "mp_limitteams 0",
        // A weapon that kicks back and is reloaded: given to the terrorists, who are not in
        // their buy zone, and bought by the others, who have the money for it.
        "mp_t_default_weapons_primary mp5navy",
        "mp_startmoney 16000",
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
        send(line);
    }

    let mut lines: Vec<(bool, String)> = Vec::new();
    let mut missing = || -> Vec<&str> {
        lines.extend(logged.try_iter());
        HOOKS
            .into_iter()
            .filter(|h| !lines.iter().any(|(_, l)| l.contains(&format!("probe {h}"))))
            .chain((!lines.iter().any(|(_, l)| l.contains("actions done"))).then_some("actions"))
            .collect()
    };
    let start = Instant::now();
    let mut killed = Instant::now();
    while !missing().is_empty() && start.elapsed() < Duration::from_secs(90) {
        std::thread::sleep(Duration::from_millis(100));
        // New rounds, deaths and drops, with time between for the bots to fight.
        if killed.elapsed() > Duration::from_secs(15) {
            send("bot_kill");
            killed = Instant::now();
        }
    }
    let missing = missing();
    running.stop().expect("server stops");
    lines.extend(logged.try_iter());
    let errors: Vec<_> = lines.iter().filter(|(e, _)| *e).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    assert!(missing.is_empty(), "never fired: {missing:?}; {lines:?}");
    assert!(lines.iter().any(|(_, l)| l.contains("spawn_money: player")));
    // The console's `mp_startmoney 16000` reached the script's listener.
    assert!(lines
        .iter()
        .any(|(_, l)| l.contains("cvar heard 800 16000")));
}
