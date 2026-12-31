//! The player, weapon and rules data plugins read and write by name.

use std::time::Instant;

use gs_hooks::actions::{Action, Value};
use gs_hooks::gamedata::{self, Data, Kind, Snapshot, PLAYER, PLAYER_BASE, RULES, WEAPON};
use gs_hooks::surface::{GameDll, GameView};

use crate::double::Double;
use crate::hostage::tests::{started, CT, T};
use crate::player::usermsg::Msg;
use crate::Game;

struct World {
    game: Game,
    eng: Double,
    /// A weapon of the CT that has a clip.
    gun: u16,
}

fn world() -> World {
    let (mut game, mut eng) = (Game::default(), Double::new(64));
    started(&mut game, &mut eng);
    let gun = (game.state.weapons.iter())
        .find(|(_, w)| w.owner == Some(CT) && w.clip >= 0)
        .map(|(e, _)| e)
        .expect("the CT has a pistol");
    let mut w = World { game, eng, gun };
    w.copy();
    w.eng.sent.clear();
    w
}

impl World {
    fn copy(&mut self) {
        let mut data = std::mem::take(&mut self.eng.data);
        self.game.copy_plugin_data(&self.eng, &mut data);
        self.eng.data = data;
    }

    fn run(&mut self, action: Option<Action>) {
        if let Some(action) = action {
            self.game.run_action(&mut self.eng, &action).expect("runs");
        }
    }

    fn get(&self, ent: u16, name: &str) -> Value {
        let id = gamedata::find(name).expect(name);
        gamedata::get(&self.eng, ent, id).expect(name)
    }

    fn set(&mut self, ent: u16, name: &str, value: Value) -> Result<(), String> {
        let id = gamedata::find(name).expect(name);
        let action = gamedata::set(&mut self.eng, ent, id, value)?;
        self.run(action);
        Ok(())
    }

    fn sent(&self, msg: Msg) -> usize {
        let kind = self.game.ids.get(msg);
        self.eng.sent.iter().filter(|(_, k, _)| *k == kind).count()
    }
}

/// A value in the row's range that is not `now`.
fn other(row: &Data, now: &Value) -> Value {
    let picks = [1.0, 2.0, 0.0, row.max, row.min];
    let picks = picks
        .into_iter()
        .filter(|x| (row.min..=row.max).contains(x));
    let mut values = picks.map(|x| match row.kind {
        Kind::Num => Value::Num(x as f32),
        _ => Value::Int(x as i32),
    });
    values.find(|v| v != now).expect("a second value")
}

#[test]
fn each_player_and_weapon_row_is_written_to_the_game_or_says_why_not() {
    for (rows, weapon) in [(&PLAYER[..], false), (&WEAPON[..], true)] {
        for row in rows {
            let name = row.name;
            let mut w = world();
            let ent = if weapon { w.gun } else { CT };
            let before = w.get(ent, name);
            if let Some(why) = row.read_only {
                let wrote = w.set(ent, name, Value::Int(1));
                assert_eq!(wrote, Err(format!("{name} is read only: {why}")));
                continue;
            }
            let value = match name {
                "money" => Value::Int(1234),
                _ => other(row, &before),
            };
            w.set(ent, name, value.clone()).expect(name);
            assert_eq!(w.get(ent, name), value, "{name}: at once");
            w.copy();
            assert_eq!(w.get(ent, name), value, "{name}: in the game");
        }
    }
}

#[test]
fn each_rules_row_is_written_to_the_game_or_says_why_not() {
    for (id, row) in RULES.iter().enumerate() {
        let name = row.name;
        let mut w = world();
        assert_eq!(gamedata::find_rule(name), Some(id));
        let before = gamedata::rules_get(&w.eng, id).expect(name);
        if let Some(why) = row.read_only {
            let wrote = gamedata::rules_set(&mut w.eng, id, Value::Int(1));
            assert_eq!(wrote, Err(format!("{name} is read only: {why}")));
            continue;
        }
        let value = other(row, &before);
        let action = gamedata::rules_set(&mut w.eng, id, value.clone()).expect(name);
        w.run(Some(action));
        w.copy();
        assert_eq!(gamedata::rules_get(&w.eng, id), Ok(value), "{name}");
    }
}

#[test]
fn a_text_row_reads_the_text_of_its_subject() {
    let mut w = world();
    w.game.players.get_mut(&CT).unwrap().sbar_string0 = "1 %p2";
    w.game.players.get_mut(&T).unwrap().sbar_string0 = "3";
    w.copy();
    let text = |s: &str| Value::Text(s.into());
    assert_eq!(w.get(CT, "status_bar_string"), text("1 %p2"));
    assert_eq!(w.get(T, "status_bar_string"), text("3"));
    assert_eq!(w.get(CT, "autobuy_string"), text(""));
    let wrote = w.set(CT, "status_bar_string", Value::Int(1));
    assert!(wrote.unwrap_err().contains("read only"));
    // The texts do not pile up from frame to frame.
    w.copy();
    assert_eq!(w.get(T, "status_bar_string"), text("3"));
}

#[test]
fn a_write_tells_the_clients() {
    let mut w = world();
    w.set(CT, "money", Value::Int(4321)).unwrap();
    assert_eq!(w.game.players[&CT].account, 4321);
    assert!(w.sent(Msg::Money) > 0);
    w.set(CT, "deaths", Value::Int(3)).unwrap();
    assert_eq!(w.sent(Msg::ScoreInfo), 1);
    w.set(CT, "frags", Value::Num(7.0)).unwrap();
    assert_eq!(w.sent(Msg::ScoreInfo), 2);
    w.set(CT, "armor_type", Value::Int(2)).unwrap();
    assert_eq!(w.sent(Msg::ArmorType), 1);
    w.set(CT, "has_defuser", Value::Int(1)).unwrap();
    assert!(w.sent(Msg::ItemStatus) > 0);
    w.set(CT, "player_team", Value::Int(1)).unwrap();
    w.copy();
    assert_eq!(w.get(CT, "player_team"), Value::Int(1));
    assert!(w.sent(Msg::TeamInfo) > 0);
    let ct_wins = gamedata::find_rule("ct_wins").unwrap();
    let action = gamedata::rules_set(&mut w.eng, ct_wins, Value::Int(5)).unwrap();
    w.run(Some(action));
    assert!(w.sent(Msg::TeamScore) > 0);
}

#[test]
fn a_write_wants_the_same_subject_and_a_value_in_range() {
    let mut w = world();
    let money = gamedata::find("money").unwrap();
    assert!(w.set(CT, "money", Value::Int(-1)).is_err());
    assert!(w.set(CT, "money", Value::Num(1.0)).is_err());
    assert!(w.set(9, "money", Value::Int(1)).is_err());
    let account = w.game.players[&CT].account;
    let action = gamedata::set(&mut w.eng, CT, money, Value::Int(5)).unwrap();
    // Another client has the slot by the time the write runs.
    w.eng.user_ids.insert(CT, 99);
    let gone = gamedata::get(&w.eng, CT, money);
    assert_eq!(gone, Err(format!("there is no player {CT}")));
    w.run(action);
    assert_eq!(w.game.players[&CT].account, account);
    // `hl.set_data` takes any numbers; the row's range holds there too.
    let bad = Action::SetData {
        ent: CT,
        identity: 99,
        field: money as i32,
        bits: -5,
    };
    assert!(w.game.run_action(&mut w.eng, &bad).is_err());
    assert_eq!(money, PLAYER_BASE);
}

/// The game changes between a copy and a read, and a plugin still reads the copy, with
/// its own writes on top. A copy made at the read instead would not do this.
#[test]
fn a_read_gives_the_value_of_the_last_copy_and_of_the_plugins_own_write() {
    let mut w = world();
    let before = w.get(CT, "money");
    w.game.players.get_mut(&CT).expect("the CT").account = 4321;
    assert_eq!(w.get(CT, "money"), before);
    w.copy();
    assert_eq!(w.get(CT, "money"), Value::Int(4321));

    let id = gamedata::find("money").expect("money");
    let action = gamedata::set(&mut w.eng, CT, id, Value::Int(99)).expect("money");
    w.game.players.get_mut(&CT).expect("the CT").account = 5000;
    assert_eq!(
        w.get(CT, "money"),
        Value::Int(99),
        "the write, before it runs"
    );
    w.run(action);
    w.copy();
    assert_eq!(w.get(CT, "money"), Value::Int(99), "the write wins");
}

/// The copy of 32 players and their weapons. `cargo test --release -p gs-cstrike
/// copy_of_32_players -- --ignored --nocapture`.
#[test]
#[ignore = "a timing"]
fn copy_of_32_players() {
    let mut w = world();
    let (player, gun) = (w.game.players[&T].clone(), w.gun);
    let weapon = *w.game.state.weapons.get(gun).expect("the gun");
    for ent in 1..=32 {
        w.game.players.insert(ent, player.clone());
    }
    w.eng = {
        let mut eng = Double::new(512);
        std::mem::swap(&mut eng.data, &mut w.eng.data);
        eng
    };
    // Each player with a knife, two guns and two grenades.
    for ent in 40..200 {
        w.game.state.weapons.set(ent, weapon);
    }
    let mut data = Snapshot::default();
    w.game.copy_plugin_data(&w.eng, &mut data);
    let copied = data.weapons.iter().filter(|s| s.live).count();
    assert!(copied >= 160, "{copied}");
    let n = 20_000;
    let start = Instant::now();
    for _ in 0..n {
        w.game
            .copy_plugin_data(std::hint::black_box(&w.eng), &mut data);
        std::hint::black_box(&data);
    }
    println!("copy: {:?} a frame", start.elapsed() / n);
}

/// A write is in the plugin's copy at once. When the queued write is then refused, the
/// copy gets the game's value back.
#[test]
fn a_refused_write_does_not_stay_in_the_copy() {
    let mut w = world();
    let knife = w.game.players[&CT].items[3].expect("the knife");
    w.copy();
    let clip = w.get(knife, "clip");
    w.set(knife, "clip", Value::Int(5)).expect("queued");
    assert_eq!(w.get(knife, "clip"), clip);

    // The player of this number is another one by the time the write runs.
    let money = w.get(CT, "money");
    let id = gamedata::find("money").expect("money");
    let write = gamedata::set(&mut w.eng, CT, id, Value::Int(9)).expect("set");
    let Some(Action::SetData {
        ent,
        identity,
        field,
        bits,
    }) = write
    else {
        panic!("a queued write");
    };
    let stale = Action::SetData {
        ent,
        identity: identity + 1,
        field,
        bits,
    };
    w.run(Some(stale));
    assert_eq!(w.get(CT, "money"), money);
}
