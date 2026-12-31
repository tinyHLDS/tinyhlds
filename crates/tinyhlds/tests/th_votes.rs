//! The votes of `plugins/th`. See th_admin.rs.

#![cfg(feature = "scripts")]

#[allow(dead_code)]
mod common;
#[allow(dead_code)]
mod play;
#[allow(dead_code)]
mod th;

use th::{Th, BOSS, MOD, USER};

const QUICK: (&str, &str) = (
    "configs/plugins/adminvote.toml",
    "vote_time = 3\nvote_delay = 0\n",
);

#[test]
fn t2_votes_check_right_immunity_and_argument() {
    let Some(mut t) = Th::start_with("vote-check", &[BOSS, MOD, USER], &[QUICK], 32) else {
        return;
    };
    for command in [
        "th_vote q a b",
        "th_votemap de_dust2",
        "th_votekick boss",
        "th_voteban boss",
        "th_cancelvote",
    ] {
        t.run(USER, command, "You have no access to that command.");
        t.run(MOD, command, "You have no access to that command.");
    }
    t.run(BOSS, "th_vote question one", "Usage: ");
    t.run(BOSS, "th_votemap de_nowhere", "There is no map de_nowhere.");
    t.run(BOSS, "th_votemap \"de_dust2;quit\"", "There is no map");
    t.run(BOSS, "th_votekick nobody", "No player matches.");
    t.run(BOSS, "th_voteban", "Usage: ");
    t.run(BOSS, "th_cancelvote", "No vote is running.");
    t.run(BOSS, "th_vote q a b", "started a vote: q");
    t.run(BOSS, "th_vote q a b", "A vote is running already.");
    t.run(BOSS, "th_cancelvote", "stopped the vote");
    // The menu of a stopped vote counts nothing.
    t.client(USER).send("menuselect 1");
    t.wait(80);
    assert!(!t.client(BOSS).has("The vote passed") && !t.client(BOSS).has("voted: a"));
    t.run(BOSS, "th_cvar th_vote_delay 30", "th_vote_delay is \"30\"");
    t.run(BOSS, "th_vote q a b", "started a vote: q");
    t.run(BOSS, "th_cancelvote", "stopped the vote");
    t.run(BOSS, "th_vote q a b", "The next vote may start in");
    t.stop();
}

#[test]
fn t2_a_vote_counts_one_voice_for_each_who_is_still_there() {
    let Some(mut t) = Th::start_with("vote-count", &[BOSS, MOD, USER], &[QUICK], 32) else {
        return;
    };
    t.run(
        BOSS,
        "th_vote \"tea or coffee\" tea coffee",
        "started a vote",
    );
    // The player votes twice, and only the first counts.
    t.run(USER, "menuselect 2", "user voted: coffee");
    t.client(USER).send("menuselect 1");
    t.run(MOD, "menuselect 1", "mod voted: tea");
    t.run(BOSS, "menuselect 1", "boss voted: tea");
    t.hear(BOSS, "The vote passed: tea (2 of 3).", "tally");
    // Who left is not counted, and who comes back has no voice in this vote.
    t.run(BOSS, "th_vote \"again\" tea coffee", "started a vote");
    t.run(USER, "menuselect 2", "user voted: coffee");
    t.client(USER).send("dropclient");
    t.wait(10);
    t.join(USER);
    t.client(BOSS).heard.clear();
    t.hear(BOSS, "The vote failed: 0 of the 1 votes needed.", "tally");
    t.stop();
}

#[test]
fn t2_votekick_asks_the_admin_and_hits_only_that_connection() {
    let Some(mut t) = Th::start_with("vote-kick", &[BOSS, MOD, USER], &[QUICK], 32) else {
        return;
    };
    t.run(BOSS, "th_votekick mod", "mod has immunity.");
    t.run(BOSS, "th_votekick user", "started a vote: Kick user?");
    t.run(BOSS, "th_cancelvote", "stopped the vote");
    t.run(BOSS, "th_votekick user", "started a vote: Kick user?");
    t.run(BOSS, "menuselect 1", "boss voted: Yes");
    t.hear(BOSS, "The vote passed. Do it? Kick user?", "confirm");
    t.client(BOSS).send("menuselect 1");
    t.line("Kick: \"boss<");
    t.join(USER);
    // The one voted about leaves, and somebody else takes the slot.
    t.run(BOSS, "th_votekick user", "started a vote");
    t.run(BOSS, "menuselect 1", "boss voted: Yes");
    t.client_last(USER).send("dropclient");
    t.wait(10);
    t.join("late");
    t.hear(BOSS, "Do it?", "confirm");
    t.client(BOSS).send("menuselect 1");
    t.wait(20);
    t.run(BOSS, "th_who", "late");
    // An admin who says no.
    t.run(BOSS, "th_votekick late", "started a vote");
    t.run(BOSS, "menuselect 1", "boss voted: Yes");
    t.hear(BOSS, "Do it?", "confirm");
    t.run(BOSS, "menuselect 2", "did not accept");
    t.run(BOSS, "th_who", "late");
    // A ban by vote holds after the player has left.
    t.run(BOSS, "th_voteban late", "started a vote: Ban late?");
    t.run(BOSS, "menuselect 1", "boss voted: Yes");
    t.client("late").send("dropclient");
    t.hear(BOSS, "Do it?", "confirm");
    t.client(BOSS).send("menuselect 1");
    t.line("minutes \"30\"");
    t.server_command("listip", "127.  0.  0.  1");
    t.server_command("removeip 127.0.0.1", "removed");
    t.stop();
}

#[test]
fn t2_votemap_changes_the_map() {
    let Some(mut t) = Th::start_with("vote-map", &[BOSS], &[QUICK], 32) else {
        return;
    };
    t.run(
        BOSS,
        "th_votemap de_dust2",
        "started a vote: Change the map to de_dust2?",
    );
    t.run(BOSS, "menuselect 1", "boss voted: Yes");
    t.hear(BOSS, "Do it?", "confirm");
    t.client(BOSS).send("menuselect 1");
    t.line("changelevel \"de_dust2\"");
    t.stop();
}
