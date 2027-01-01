//! Every Lua example of the guide (docs/src/mods) runs in the server with bots and a
//! client, and logs what the guide says it does. Needs `--features scripts` and
//! TINYHLDS_DE_DUST2 in a game folder that has the bot files.

#![cfg(feature = "scripts")]

#[allow(dead_code)]
mod common;
#[allow(dead_code)]
mod play;

/// One Lua block of the guide and the marker above it:
/// `<!-- example: NAME | send: command;command | console: line | expect: text -->`.
/// `error:` is a text that an error line must have.
struct Example {
    name: String,
    send: Vec<String>,
    console: Vec<String>,
    expect: Vec<String>,
    error: Vec<String>,
    source: String,
}

fn examples(guide: &str) -> Vec<Example> {
    let mut out = Vec::new();
    let mut lines = guide.lines();
    let mut marker: Option<Example> = None;
    while let Some(line) = lines.next() {
        if let Some(text) = line.strip_prefix("<!-- example: ") {
            let mut parts = text.trim_end_matches("-->").split('|').map(str::trim);
            let mut example = Example {
                name: parts.next().expect("a name").to_string(),
                send: Vec::new(),
                console: Vec::new(),
                expect: Vec::new(),
                error: Vec::new(),
                source: String::new(),
            };
            for part in parts {
                let (key, value) = part.split_once(": ").expect("key: value");
                let list = match key {
                    "send" => &mut example.send,
                    "console" => &mut example.console,
                    "expect" => &mut example.expect,
                    "error" => &mut example.error,
                    other => panic!("there is no marker {other}"),
                };
                list.extend(value.split(';').map(str::to_string));
            }
            marker = Some(example);
        } else if line.starts_with("<!-- addon-example: ") {
            // These run as plugins of addons/th, in tests/addons.rs.
            for _ in lines.by_ref().skip(1).take_while(|l| *l != "```") {}
        } else if line == "```lua" {
            let mut example = marker.take().expect("every Lua block has a marker");
            assert!(
                !example.expect.is_empty() || !example.error.is_empty(),
                "{}: the example has nothing to check",
                example.name
            );
            for line in lines.by_ref().take_while(|l| *l != "```") {
                example.source.push_str(line);
                example.source.push('\n');
            }
            out.push(example);
        }
    }
    out
}

/// What makes the examples happen: damage, of a fall and of another kind, and a bot that
/// shoots, jumps and is given a gun.
const HELPER: &str = r#"
local bot, frames = nil, 0
hl.timer(1, function() bot = hl.create_bot("Jumper", "ct") end)
hl.on_start_frame(function()
  if not bot or hl.classname(bot) ~= "player" or hl.get(bot, "deadflag") ~= 0 then return end
  frames = frames + 1
  if frames % 300 == 299 then hl.give_item(bot, "weapon_awp") end
  local on = math.floor(frames / 10) % 2 == 0
  hl.move_bot(bot, 0, 0, 0, 0, 0, on and hl.BUTTON.JUMP + hl.BUTTON.ATTACK or 0)
end)
local turns = 0
hl.timer(1, function()
  turns = turns + 1
  for p = 1, hl.max_clients() do
    if hl.classname(p) == "player" and hl.get(p, "deadflag") == 0 and hl.get(p, "health") > 20 then
      hl.damage(p, 0, 0, 2, 0)
      hl.damage(p, 0, 0, 2, 32)
    end
  end
  -- Now and then one player kills another.
  if turns % 3 == 0 then
    for p = 2, hl.max_clients() do
      if hl.classname(1) == "player" and hl.classname(p) == "player"
          and hl.get(p, "deadflag") == 0 and hl.get(p, "player_team") ~= hl.get(1, "player_team") then
        hl.damage(p, 1, 1, 500, 0)
        break
      end
    end
  end
end, true)
"#;

#[test]
fn every_example_of_the_guide_runs() {
    let test = "every_example_of_the_guide_runs";
    let Some(game) = play::game_with_bots(test) else {
        return;
    };
    let examples = examples(&play::guide());
    assert!(examples.len() >= 12, "{} examples", examples.len());
    let mut scripts: Vec<(String, String)> = examples
        .iter()
        .map(|e| (e.name.clone(), e.source.clone()))
        .collect();
    scripts.push(("zz_helper".to_string(), HELPER.to_string()));
    let mut server = play::Server::start(game, "guide-scripts", &scripts);
    server.add_bots(3, 3);
    let mut client = server.client();
    client.join();

    let needles: Vec<&String> = examples.iter().flat_map(|e| &e.expect).collect();
    let errors: Vec<&String> = examples.iter().flat_map(|e| &e.error).collect();
    for e in &examples {
        for line in &e.console {
            server.console(line);
        }
    }
    let sends: Vec<&String> = examples.iter().flat_map(|e| &e.send).collect();
    let mut next_send = 0;
    let done = server.run_until(90, |server, seen, ticks| {
        client.pump();
        // A command every half second, and again for what was not seen.
        if ticks % 10 == 9 && !sends.is_empty() {
            client.send(sends[next_send % sends.len()]);
            next_send += 1;
        }
        if ticks % 200 == 199 {
            server.console("bot_kill");
        }
        needles
            .iter()
            .chain(&errors)
            .all(|n| seen.iter().any(|(_, l)| l.contains(n.as_str())))
    });
    let lines = server.stop();
    assert!(done, "not all was seen: {needles:?} {errors:?}: {lines:#?}");
    let unexpected: Vec<_> = lines
        .iter()
        .filter(|(error, l)| {
            *error && !common::slow_frame(l) && !errors.iter().any(|n| l.contains(n.as_str()))
        })
        .collect();
    assert!(unexpected.is_empty(), "unexpected errors: {unexpected:?}");
}
