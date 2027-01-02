//! `hl.ui` in the full server: marks that only some players are sent, and a screen that a
//! client works with the mouse. Needs `--features scripts` and TINYHLDS_DE_DUST2 in a game
//! folder that has the bot files.

#![cfg(feature = "scripts")]

#[allow(dead_code)]
mod common;
#[allow(dead_code)]
mod play;

use play::{Client, Server};

const LIVES: &str = r#"
hl.timer(0.5, function()
  if hl.userid(1) and hl.get(1, "health") > 0 then hl.log("lives") end
end, true)
"#;

/// Starts a server with one script, and a client who plays for the terrorists.
fn playing(test: &str, source: &str) -> Option<(Server, Client)> {
    let game = play::game_with_bots(test)?;
    let scripts = [("ui_test".to_string(), format!("{LIVES}{source}"))];
    let mut server = Server::start(game, test, &scripts);
    let mut client = server.client();
    client.moves = true;
    client.join();
    client.send("jointeam 1");
    client.send("joinclass 1");
    until(&mut server, &mut client, "lives");
    Some((server, client))
}

/// Pumps the client until the script logs `text`.
fn until(server: &mut Server, client: &mut Client, text: &str) {
    let mut all = Vec::new();
    let found = server.run_until(15, |_, seen, _| {
        client.pump();
        all = seen.to_vec();
        seen.iter().any(|(_, line)| line.contains(text))
    });
    assert!(found, "never logged {text:?}: {all:#?}");
}

fn no_errors(server: Server) {
    let lines = server.stop();
    let errors: Vec<_> = (lines.iter())
        .filter(|(error, line)| *error && !common::slow_frame(line))
        .collect();
    assert!(errors.is_empty(), "{errors:#?}");
}

const SCREEN: &str = r#"
local picks, before
picks = hl.ui.screen {
  title = "Choose a class",
  items = {
    { model = "models/player/leet/leet.mdl", sequence = 1, text = "Scout" },
    { model = "models/player/arctic/arctic.mdl", sequence = 1, text = "Medic", stay = true },
  },
  on_select = function(p, item, index) hl.log("picked " .. item.text .. " " .. index) end,
  on_close = function(p, why)
    hl.log("closed " .. why .. " " .. hl.get(p, "hide_hud") .. " " .. hl.get(p, "movetype"))
  end,
}
hl.on_client_command(function(p, line)
  if line == "open" then
    before = hl.get(p, "hide_hud")
    local shown = picks:show(p)
    hl.log("open " .. tostring(shown) .. " " .. tostring(picks:is_open(p)) .. " "
      .. hl.get(p, "hide_hud") .. " " .. #hl.find { class = "info_target" })
    return true
  elseif line == "state" then
    hl.log("state " .. tostring(picks:is_open(p)) .. " " .. before .. " " .. hl.get(p, "hide_hud") .. " "
      .. hl.get(p, "movetype") .. " " .. #hl.find { class = "info_target" })
    return true
  end
end)
"#;

#[test]
fn a_client_picks_from_a_screen_with_the_mouse() {
    let Some((mut server, mut client)) = playing("ui-screen", SCREEN) else {
        return;
    };
    client.send("open");
    // A lens, two items and the cursor beside three objects of the map. Every part of the HUD but the chat is hidden.
    until(&mut server, &mut client, "open true true 123 7");
    client.expect("Choose a class");
    // To the right is the second item, which leaves the screen open.
    for _ in 0..30 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        client.pump();
    }
    client.aim = ([0.0, -18.0], 0);
    client.expect("Medic");
    client.aim.1 = 1;
    until(&mut server, &mut client, "picked Medic 2");
    client.aim = ([0.0, 18.0], 0);
    client.expect("Scout");
    // A server that is late skips commands, and may miss that the button went up: click again.
    let mut ticks = 0;
    let picked = server.run_until(15, |_, seen, _| {
        ticks += 1;
        client.aim.1 = u16::from(ticks % 20 < 10);
        client.pump();
        seen.iter().any(|(_, line)| line.contains("picked Scout 1"))
    });
    assert!(picked, "the click on the first item is lost");
    client.aim.1 = 0;
    client.send("state");
    // The HUD and the movement are as before, and its four objects are gone.
    until(&mut server, &mut client, "state false 2 2 3 3");
    no_errors(server);
}

const CLOCK: &str = r#"
hl.block_message("RoundTime", "always")
hl.on_client_command(function(p, line)
  if line == "plain" then
    hl.send_message(p, "RoundTime", { 0x5A11 })
    hl.send_message(p, "RoundTime", { 0x5A22 }, { listen = false })
    hl.ui.timer(p, 0x5A33)
    hl.ui.status(p, "all sent")
    hl.log("sent")
    return true
  end
end)
"#;

#[test]
fn a_block_lets_the_ui_through() {
    let Some((mut server, mut client)) = playing("ui-block", CLOCK) else {
        return;
    };
    client.send("plain");
    while !client.has("all sent") {
        until(&mut server, &mut client, "sent");
    }
    let sent: Vec<u8> = (client.heard.windows(2))
        .filter(|w| w[1] == 0x5A && [0x11, 0x22, 0x33].contains(&w[0]))
        .map(|w| w[0])
        .collect();
    assert_eq!(sent, [0x22, 0x33]);
    no_errors(server);
}

const MARKS: &str = r#"
local SPRITE = "sprites/ledglow.spr"
local shown = {}
hl.on_add_to_full_pack({ class = "info_target" }, function(p, ent, state)
  if state.shown then shown[ent] = shown[ent] or {} shown[ent][p] = true end
end)
-- Who was sent how many objects made since the start, and how many there are.
local first
local function count()
  local seen, all = { 0, 0 }, 0
  for _, ent in ipairs(hl.find { class = "info_target" }) do
    if not first[ent] then
      all = all + 1
      for p in pairs(shown[ent] or {}) do seen[p] = seen[p] + 1 end
    end
  end
  return seen[1] .. " " .. seen[2] .. " of " .. all
end
local mark, wall
local step = {
  one = function()
    first = {}
    for _, ent in ipairs(hl.find { class = "info_target" }) do first[ent] = true end
    mark = hl.ui.marker { at = 1, sprite = SPRITE, to = function(p) return p == 2 end }
  end,
  all = function() mark:show_to(nil) end,
  none = function() mark:show_to({}) end,
  wall = function()
    mark:remove()
    -- Above the sky of the map: there is a wall before it for everybody.
    wall = hl.ui.marker { at = { 0, 0, 4000 }, sprite = SPRITE, through_walls = true }
  end,
  near = function()
    for _, ent in ipairs(hl.find { class = "info_target" }) do
      if not first[ent] then
        local _, _, z = hl.get(ent, "origin")
        hl.log("near " .. tostring(z < 3000 and hl.get(ent, "scale") < 1))
      end
    end
  end,
  follow = function()
    wall:remove()
    mark = hl.ui.marker { at = 1, sprite = SPRITE }
  end,
  left = function() hl.timer(0.4, function() hl.log("valid " .. tostring(mark:is_valid())) end) end,
}
hl.on_client_command(function(p, line)
  if step[line] then
    step[line]()
    shown = {}
    hl.timer(0.5, function() hl.log(line .. " " .. count()) end)
    return true
  end
end)
"#;

#[test]
fn a_mark_is_sent_only_to_those_it_is_for() {
    let Some((mut server, mut one)) = playing("ui-marks", MARKS) else {
        return;
    };
    let mut two = server.client_with("\\name\\other");
    two.join();
    // What a player is told starts once it has asked for the entities.
    one.send("sendents");
    two.send("sendents");
    for (step, want) in [
        ("one", "one 0 1 of 1"),
        ("all", "all 1 1 of 1"),
        ("none", "none 0 0 of 1"),
        ("wall", "wall 1 1 of 2"),
        ("near", "near true"),
        ("follow", "follow 1 1 of 1"),
    ] {
        one.send(step);
        let found = server.run_until(10, |_, seen, _| {
            one.pump();
            two.pump();
            seen.iter().any(|(_, line)| line.contains(want))
        });
        if !found {
            panic!("{step}: {:#?}", server.stop());
        }
    }
    // What it follows is gone, and so is the mark.
    one.send("dropclient");
    until(&mut server, &mut two, "Dropped script-test");
    two.send("left");
    until(&mut server, &mut two, "valid false");
    until(&mut server, &mut two, "left 0 0 of 0");
    no_errors(server);
}
