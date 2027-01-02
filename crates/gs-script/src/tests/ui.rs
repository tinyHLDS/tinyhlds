//! Panels and the game's own HUD. Marks and screens need real objects: their tests are in
//! tinyhlds/tests/ui.rs.

use gs_hooks::gamedata::{Snapshot, PLAYER};

use super::kit::{game, refused, run};
use super::*;

/// The messages a script sends in `frames` frames of a second each: to whom, the name and
/// the bytes, or the color and text of a panel.
fn seen(source: &str, frames: usize) -> Vec<String> {
    let mut eng = game();
    for name in [
        "RoundTime",
        "Money",
        "ScoreInfo",
        "ScoreAttrib",
        "TeamScore",
        "Scenario",
        "StatusText",
    ] {
        eng.reg_user_msg(name, -1);
    }
    for (p, userid) in [(1, 7), (2, 8)] {
        Snapshot::subject(&mut eng.data.players, p, userid, PLAYER.len());
        eng.data.seat(p.into());
    }
    let ran = run(&mut eng, source, frames);
    assert_eq!(ran.lines, [""; 0], "{source}");
    let show = |(to, kind, bytes): &(MsgDest, u8, Vec<u8>)| {
        let to = match to {
            MsgDest::One(p) => p.to_string(),
            _ => "all".to_string(),
        };
        match eng.user_msgs.iter().find(|m| m.1 == *kind) {
            Some((name, _)) => format!("{to} {name} {bytes:?}"),
            None => {
                assert_eq!((*kind, bytes[0]), (23, 29), "a HUD text");
                let text = String::from_utf8_lossy(&bytes[21..bytes.len() - 1]);
                format!("{to} {:?} {text}", &bytes[7..10])
            }
        }
    };
    eng.messages.iter().map(show).collect()
}

const WHITE: &str = "[255, 255, 255]";
/// An empty text, in the color `hl.hud` has without another.
const CLEARED: &str = "[200, 100, 0] ";

#[test]
fn a_panel_is_sent_when_it_changes_and_before_it_fades() {
    let panel = "local p = hl.ui.panel { color = { 1, 2, 3 }, lines = { 'Medic',
        { 'charge', kind = 'bar', width = 4, label = 'Uber', show = true },
        { 'team', kind = 'list', limit = 2 } } }\n";
    let once = seen(panel, 4);
    assert_eq!(once, ["1 [1, 2, 3] Medic", "2 [1, 2, 3] Medic"]);
    // Six seconds on the screen, sent again after five.
    assert_eq!(seen(panel, 7).len(), 4);
    let set = format!(
        "{panel} hl.timer(1.5, function()
            p:set(0, 'charge', 50) p:set(2, 'charge', 100) p:set(1, 'team', {{ 'ann', 'bea', 'cid' }})
            p:set(1, 'charge', 50)
        end)"
    );
    assert_eq!(
        seen(&set, 4)[2..],
        [
            "1 [1, 2, 3] Medic\nUber [||..] 50\nann\nbea",
            "2 [1, 2, 3] Medic\nUber [||||] 100",
        ]
    );
    // For everybody again: what was set for one goes.
    let all = format!("{panel} p:set(2, 'charge', 100) p:set(0, 'charge', 0)");
    assert_eq!(
        seen(&all, 2),
        [
            "1 [1, 2, 3] Medic\nUber [....] 0",
            "2 [1, 2, 3] Medic\nUber [....] 0"
        ]
    );
}

#[test]
fn a_panel_counts_hides_and_ends() {
    let clock = "local p = hl.ui.panel { lines = { { 'left', kind = 'time', label = 'Left' } } }
        hl.timer(1, function() p:set(1, 'left', 62) end)";
    let got = seen(clock, 4);
    let texts: Vec<_> = got.iter().map(|l| l.trim_start_matches("1 ")).collect();
    let want = ["1:01", "1:00", "0:59"].map(|t| format!("{WHITE} Left {t}"));
    assert_eq!(texts, want);

    let hide = "local p = hl.ui.panel { hidden = true, lines = { { 'a', value = 'x' } } }
        hl.timer(1.5, function() p:show(2) end)
        hl.timer(2.5, function() p:color(2, { 9, 8, 7 }) end)
        hl.timer(3.5, function() p:hide(2) end)
        hl.timer(4.5, function() p:show() end)
        hl.timer(5.5, function() p:remove() end)";
    assert_eq!(
        seen(hide, 8),
        [
            format!("2 {WHITE} x"),
            "2 [9, 8, 7] x".to_string(),
            format!("2 {CLEARED}"),
            format!("1 {WHITE} x"),
            "2 [9, 8, 7] x".to_string(),
            format!("1 {CLEARED}"),
            format!("2 {CLEARED}"),
        ]
    );
}

#[test]
fn the_hud_of_the_game_gets_its_own_messages() {
    let calls = "hl.timer(1, function()
        hl.ui.timer(0, 90)
        hl.ui.money(1, 800, true)
        hl.ui.score(2, { frags = 3, deaths = 4, team = 'ct', dead = true, to = 1 })
        hl.ui.team_score('t', 5)
        hl.ui.objective(1, 'bomb', { flash = 2 })
        hl.ui.objective(1)
        hl.ui.status(1, 'hi')
    end)";
    assert_eq!(
        seen(calls, 2),
        [
            "all RoundTime [90, 0]",
            "1 Money [32, 3, 0, 0, 1]",
            "1 ScoreInfo [2, 3, 0, 4, 0, 0, 0, 2, 0]",
            "1 ScoreAttrib [2, 1]",
            "all TeamScore [84, 69, 82, 82, 79, 82, 73, 83, 84, 0, 5, 0]",
            "1 Scenario [1, 98, 111, 109, 98, 0, 255, 20, 0]",
            "1 Scenario [0]",
            "1 StatusText [0, 104, 105, 0]",
        ]
    );
}

#[test]
fn a_wrong_call_names_the_line_of_the_script() {
    for (call, why) in [
        ("hl.ui.timer(5, 3)", "no such player"),
        ("hl.ui.hide(1, 'nose')", "there is no part nose"),
        ("hl.ui.panel {}", "takes a table with lines"),
        (
            "hl.ui.panel { lines = { { 'a' }, { 'a' } } }",
            "line 2 needs a name of its own",
        ),
        (
            "hl.ui.panel { lines = { { 'a', kind = 'pie' } } }",
            "text, number, bar, time or list",
        ),
        (
            "hl.ui.panel { lines = { 'a' } }:set(1, 'b', 1)",
            "there is no line b",
        ),
        (
            "hl.ui.marker { at = { 1, 2 }, sprite = 'x' }",
            "a place is {x, y, z} or an object",
        ),
        (
            "hl.ui.marker { at = { 1, 2, 3 } }",
            "needs a sprite or a model",
        ),
        (
            "hl.ui.screen { items = { {} } }",
            "item 1 needs a model or a sprite",
        ),
        ("hl.show_only(1, 'red')", "a team is t, ct or spectator"),
        ("hl.show_only(0, 1)", "there is no such object"),
    ] {
        let got = refused(call);
        assert!(
            got.contains(":3: hl.") && got.contains(why),
            "{call}: {got}"
        );
    }
}
