//! The map, time and message plugins of `plugins/th`. See th_admin.rs.

#![cfg(feature = "scripts")]

#[allow(dead_code)]
mod common;
#[allow(dead_code)]
mod play;
#[allow(dead_code)]
mod th;

use th::{Th, BOSS, MOD, USER};

const CYCLE: &str = "de_dust2\ncs_assault\nde_aztec\n";

/// A bot in each team, both alive.
fn teams(t: &mut Th, test: &str) -> bool {
    if play::game_with_bots(test).is_none() {
        return false;
    }
    t.server.add_bots(1, 1);
    t.wait(100);
    true
}

fn cycle(t: &mut Th) {
    std::fs::write(t.path("../../th_cycle.txt"), CYCLE).expect("cycle");
    t.server_command("mapcyclefile th_cycle.txt; echo cycled", "cycled");
}

#[test]
fn t3_maps_vote_at_the_end_next_map_and_change() {
    let files = [(
        "configs/plugins/mapchooser.toml",
        "vote_time = 5\nchoices = 2\n",
    )];
    let Some(mut t) = Th::start_with("maps-vote", &[BOSS, USER], &files, 32) else {
        return;
    };
    cycle(&mut t);
    t.run(USER, "say nextmap", "Next map: ");
    t.run(USER, "say currentmap", "Current map: de_dust2");
    t.run(USER, "say ff", "Friendly fire is off.");
    t.run(USER, "say timeleft", "The map has no time limit.");
    t.run(USER, "say thetime", "The time is ");
    // Two minutes are left, so the vote starts.
    t.client(BOSS).heard.clear();
    t.server_command("mp_timelimit 2; echo limited", "limited");
    t.run(USER, "say timeleft", "Time left: ");
    t.hear(BOSS, "Choose the next map", "the end");
    t.hear(USER, "Choose the next map", "the end");
    // The same player twice is one voice.
    t.client(BOSS).send("menuselect 1");
    t.wait(2);
    t.client(BOSS).send("menuselect 1");
    t.client(USER).send("menuselect 1");
    t.hear(BOSS, "(2 votes)", "the vote");
    let said = t.line("Map vote: ");
    assert!(said.contains("(2 of 2)"), "{said}");
    let map = said.split('"').nth(1).expect("a map").to_string();
    t.run(USER, "say nextmap", &format!("Next map: {map}"));
    t.server_command("mp_timelimit 0.01; echo short", "short");
    t.line(&format!("Next map is \"{map}\""));
    t.line(&format!("Started map \"{map}\""));
    t.stop();
}

#[test]
fn t3_nextmap_follows_the_cycle_after_a_limit() {
    // The vote before the last round has one map to choose.
    let files = [("configs/plugins/mapchooser.toml", "maps = [\"de_aztec\"]\n")];
    let Some(mut t) = Th::start_with("maps-limit", &[BOSS, USER], &files, 32) else {
        return;
    };
    cycle(&mut t);
    if !teams(&mut t, "maps-limit-bots") {
        eprintln!("skipped: no bot files (TINYHLDS_DE_DUST2)");
        return;
    }
    // The cycle was read when the map started: the console sets the next one.
    t.server_command("th_nextmap de_aztec; echo chosen", "chosen");
    t.server_command("mp_maxrounds 1; echo one", "one");
    // The round ends with the only terrorist.
    t.server.console("bot_kill");
    // The round restarts, then the intermission runs.
    t.wait(240);
    t.line("Next map is \"de_aztec\"");
    t.line("Started map \"de_aztec\"");
    t.stop();
}

#[test]
fn t3_time_and_messages() {
    let files = [("configs/plugins/imessage.toml", "frequency = 1\n")];
    let Some(mut t) = Th::start_with("maps-time", &[BOSS], &files, 32) else {
        return;
    };
    t.hear(BOSS, "Welcome to ", "the info message");
    t.server_command(
        "th_imessage \"seen %map% %s\" 255000000; echo added",
        "added",
    );
    t.hear(BOSS, "seen de_dust2 %s", "a second message");
    t.client(BOSS).heard.clear();
    t.server_command("th_scrollmsg \"Scrolled\" 1; echo set", "set");
    t.hear(BOSS, "Scrolled", "the scrolling text");
    t.server_command("th_time_display abe 300; echo shown", "shown");
    t.client(BOSS).heard.clear();
    t.server_command("mp_timelimit 1; echo limited", "limited");
    t.hear(BOSS, "Time left: ", "the call");
    t.hear(BOSS, "spk \"vox/", "the call");
    t.stop();
}

#[test]
fn t3_menus_for_maps_and_teleport() {
    let Some(mut t) = Th::start("maps-menus", &[BOSS, MOD, USER]) else {
        return;
    };
    cycle(&mut t);
    if !teams(&mut t, "maps-menus-bots") {
        eprintln!("skipped: no bot files (TINYHLDS_DE_DUST2)");
        return;
    }
    for command in ["th_mapmenu", "th_votemapmenu", "th_teleportmenu"] {
        t.run(USER, command, "You have no access to that command.");
    }
    t.run(MOD, "th_mapmenu", "You have no access to that command.");
    t.run(BOSS, "th_teleportmenu", "Teleport whom?");
    t.client(BOSS).heard.clear();
    t.run(BOSS, "menuselect 1", "Teleport ");
    t.run(BOSS, "menuselect 1", "Send ");
    // The admin stands there, or next to it.
    t.client(BOSS).send("menuselect 2");
    t.line("teleport \"");
    t.run(BOSS, "th_votemapmenu", "Start the vote (0 maps)");
    t.run(BOSS, "menuselect 2", "Start the vote (1 maps)");
    t.run(BOSS, "menuselect 1", "started a vote");
    t.run(BOSS, "th_cancelvote", "stopped the vote");
    t.run(BOSS, "th_mapmenu", "Change the map to");
    t.client(BOSS).send("menuselect 1");
    t.line("changelevel \"");
    t.stop();
}

/// Waits for the vote and has both players take its third choice, the extension.
fn extend(t: &mut Th) {
    t.hear(BOSS, "Choose the next map", "the end");
    t.hear(USER, "Choose the next map", "the end");
    t.client(BOSS).send("menuselect 3");
    t.client(USER).send("menuselect 3");
    let said = t.line("Map vote: ");
    assert!(said.contains("\"extend\" (2 of 2)"), "{said}");
    t.client(BOSS).heard.clear();
    t.client(USER).heard.clear();
    t.server_command("mp_timelimit", "\"mp_timelimit\" is \"17\"");
}

#[test]
fn t3_an_extension_lasts_for_its_map() {
    let files = [(
        "configs/plugins/mapchooser.toml",
        "vote_time = 5\nchoices = 2\n",
    )];
    let Some(mut t) = Th::start_with("maps-extend", &[BOSS, USER], &files, 32) else {
        return;
    };
    cycle(&mut t);
    t.client(BOSS).heard.clear();
    t.server_command("mp_timelimit 2; echo limited", "limited");
    extend(&mut t);
    t.server_command("th unload mapchooser", "unloading mapchooser");
    t.wait(10);
    t.server_command("mp_timelimit", "\"mp_timelimit\" is \"2\"");
    t.server_command("th load mapchooser", "loading mapchooser");
    extend(&mut t);
    t.server_command("changelevel de_dust2; echo changing", "changing");
    t.line("Started map \"de_dust2\"");
    t.wait(20);
    t.server_command("mp_timelimit", "\"mp_timelimit\" is \"2\"");
    t.stop();
}

/// The end of a fade to black: two seconds of black, out, black, opaque.
const FADE_OUT: [u8; 8] = [0, 32, 1, 0, 0, 0, 0, 255];
/// One second from black, after 0.2 seconds of black.
const FADE_IN: [u8; 10] = [0, 16, 51, 3, 0, 0, 0, 0, 0, 255];

fn fades(t: &mut Th, fade: &[u8]) -> usize {
    let heard = &t.client(BOSS).heard;
    heard.windows(fade.len()).filter(|w| w == &fade).count()
}

/// Waits until the server leaves the map; the fades to black the player got before.
fn fades_before_the_change(t: &mut Th) -> usize {
    let started = t.all("Started map").len();
    let mut seen = 0;
    for _ in 0..200 {
        t.wait(1);
        if t.all("Started map").len() > started {
            return seen;
        }
        seen = fades(t, &FADE_OUT);
    }
    panic!("the map did not change: {:#?}", t.all(""));
}

/// A player enters, spawns twice and sees the map end by `leave`.
fn fades_around_a_change(how: &str, leave: fn(&mut Th)) {
    let files = [(
        "configs/plugins/adminvote.toml",
        "vote_time = 1\nvote_delay = 0\n",
    )];
    let Some(mut t) = Th::start_with(&format!("maps-fade-{how}"), &[BOSS], &files, 32) else {
        return;
    };
    t.wait(10);
    assert_eq!(fades(&mut t, &FADE_IN), 1, "on entry");
    t.play(BOSS, 1);
    t.wait(20);
    assert_eq!(fades(&mut t, &FADE_IN), 2, "at the first spawn");
    t.server_command("sv_restart 1; echo again", "again");
    t.wait(60);
    assert_eq!(fades(&mut t, &FADE_IN), 2, "at a later spawn");
    assert_eq!(fades(&mut t, &FADE_OUT), 0, "in the game");
    leave(&mut t);
    assert_eq!(fades_before_the_change(&mut t), 1);
    t.stop();
}

#[test]
fn t3_the_screen_fades_at_the_end_of_a_map() {
    fades_around_a_change("limit", |t| {
        t.server_command("mp_chattime 3; mp_timelimit 0.01; echo short", "short");
    });
}

#[test]
fn t3_the_screen_fades_when_an_admin_changes_the_map() {
    fades_around_a_change("admin", |t| {
        t.run(BOSS, "th_map de_dust2", "changes the map to de_dust2");
    });
}

#[test]
fn t3_the_screen_fades_after_a_vote_for_a_map() {
    fades_around_a_change("vote", |t| {
        t.run(BOSS, "th_votemap de_dust2", "started a vote");
        t.run(BOSS, "menuselect 1", "Do it?");
        t.client(BOSS).send("menuselect 1");
    });
}

#[test]
fn t3_no_fade_when_it_is_set_to_nothing() {
    let files = [(
        "configs/plugins/mapfade.toml",
        "fade_out = 0\nfade_in = 0\n",
    )];
    let Some(mut t) = Th::start_with("maps-fade-off", &[BOSS], &files, 32) else {
        return;
    };
    t.play(BOSS, 1);
    t.wait(20);
    t.run(BOSS, "th_map de_dust2", "changes the map to de_dust2");
    assert_eq!(fades_before_the_change(&mut t), 0);
    assert_eq!(fades(&mut t, &FADE_IN), 0);
    t.stop();
}
