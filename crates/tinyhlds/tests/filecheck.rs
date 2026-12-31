//! `filecheck.toml` on a running server: what a client is asked about its files, which
//! commands run for its answers, and what stays as it is. Needs TINYHLDS_DE_DUST2.

#[allow(dead_code)]
mod common;

#[allow(dead_code)]
mod play;

#[allow(dead_code)]
mod th;

use std::path::{Path, PathBuf};

use play::files::{sent, Answer, List};
use th::Th;

const CHECKS: &str = r#"
enabled = true

[[check]]
file = "sound/th/good.wav"
hash = "11111111111111111111111111111111"
ignore = true

[[check]]
file = "sound/th/good.wav"
hash = "unknown"
command = "echo FC unknown [file_name] [file_md5hash] [file_hash] [id] [userid] [steamid] [ip]"

[[check]]
file = "../th_bad.dll"
hash = "a1b2c3d4"
command = "echo FC bad \"[name]\""

[[check]]
file = "../th_bad.dll"
hash = "missing"
command = "echo FC gone \"[name]\" [file_name]"

[[check]]
file = "th_blocked.txt"
hash = "99999999"
command = "echo FC BLOCKME"

[[check]]
file = "th_stop.txt"
hash = "22222222"
command = "echo FC stopping"
stop = true

[[check]]
file = "th_after.txt"
hash = "unknown"
command = "echo FC after [id]"
"#;

const EVENTS: &str = r#"
hl.on_file_response(function(player, file, hash)
  hl.log(("EVANSWER %d %s %08x"):format(player, file, hash))
end)
hl.on_file_check_command(function(player, file, hash, command)
  hl.log(("EVCOMMAND %d %s %08x %s"):format(player, file, hash, command))
  if command:find("BLOCKME") then return hl.BLOCK end
end)
hl.on_file_checks_done(function(player) hl.log("EVDONE " .. player) end)
"#;

const SCRIPT: (&str, &str) = ("scripting/zz_fc/zz_fc.lua", EVENTS);
const CONFIG: &str = "configs/filecheck.toml";
const REFUSED: &str = "You didn't send consistency response";

fn start(test: &str, checks: &str) -> Option<(Th, PathBuf)> {
    let game = common::game_dir_or_skip(test)?;
    let th = Th::start_with(test, &[], &[(CONFIG, checks), SCRIPT], 8)?;
    Some((th, game))
}

/// What a player with good files has, apart from what `other` says.
fn files(other: &'static [(&'static str, Option<&'static str>)]) -> impl Fn(&str) -> Option<u32> {
    move |name| match other.iter().find(|(n, _)| *n == name) {
        Some((_, md5)) => md5.map(sent),
        None if name == "th_after.txt" => Some(sent("33333333")),
        None if name == "sound/th/good.wav" => Some(sent("11111111")),
        // Each file has its own hash: the hash of the file before means "missing".
        None => Some(u32::from_le_bytes(
            gs_proto::md5::md5(name.as_bytes())[..4]
                .try_into()
                .expect("four"),
        )),
    }
}

/// Connects, asks for the resources, answers for them and spawns.
fn enter(
    th: &mut Th,
    game: &Path,
    name: &str,
    mine: &dyn Fn(&str) -> Option<u32>,
) -> (play::Client, List) {
    let mut client = th.server.client_with(&format!("\\name\\{name}"));
    client.new_map();
    let list = client.resources();
    if !list.asked.is_empty() {
        client.answer(&list.answers(game, mine));
    }
    client.spawn();
    th.wait(5);
    (client, list)
}

/// The lines that a command of a check printed.
fn ran(th: &Th) -> Vec<String> {
    let printed = th.lines().iter().filter(|(_, l)| l.starts_with("FC "));
    printed.map(|(_, l)| l.trim_end().to_owned()).collect()
}

#[test]
fn the_commands_of_the_checks_that_a_players_files_match_run_at_its_spawn() {
    let Some((mut th, game)) = start("filecheck", CHECKS) else {
        return;
    };
    // Good files: nothing but the check that knows no good copy of its file.
    let (good, list) = enter(&mut th, &game, "good", &files(&[]));
    assert!(!good.has(REFUSED));
    let added: Vec<&str> = (list.asked.iter())
        .filter(|&&p| list.entries[p].index == 4095)
        .map(|&p| list.name(p))
        .collect();
    let wanted = [
        "delta.lst",
        "sound/th/good.wav",
        "../th_bad.dll",
        "th_blocked.txt",
        "th_stop.txt",
        "th_after.txt",
    ];
    assert_eq!(added, wanted);
    assert_eq!(list.asked[0], 0, "the first file is asked first");
    assert!(list.asked.len() > wanted.len(), "the game's own files too");
    assert_eq!(ran(&th), ["FC after 1"]);
    assert_eq!(th.all("EVANSWER 1 ").len(), 5, "{:#?}", th.lines());
    assert!(!th.all("EVANSWER 1 sound/th/good.wav 11111111").is_empty());
    assert_eq!(th.all("EVDONE ").len(), 1);

    // A name that would end the command, close its quotes or be read again.
    let bad = files(&[
        ("sound/th/good.wav", Some("0a0b0c0d")),
        ("../th_bad.dll", Some("a1b2c3d4")),
        ("th_blocked.txt", Some("99999999")),
    ]);
    let name = "e;quit [userid] %s //x";
    let (_evil, _) = enter(&mut th, &game, name, &bad);
    let lines = ran(&th);
    let new = &lines[1..];
    assert_eq!(
        new[0],
        "FC unknown sound/th/good.wav a0b0c0d d0c0b0a 2 #2 STEAM_ID_PENDING 127.0.0.1",
        "{:#?}",
        th.lines()
    );
    assert!(
        new[1].starts_with("FC bad ") && new[1].contains("e,quit [userid]"),
        "{new:?}"
    );
    assert_eq!(new[2..], ["FC after 2"]);
    assert!(th.all("Unknown command").is_empty(), "{:#?}", th.lines());
    // The blocked command was announced and did not run.
    assert_eq!(
        th.all("EVCOMMAND 2 th_blocked.txt 99999999 echo FC BLOCKME")
            .len(),
        1
    );

    // A missing file is one answered as the file before it; `stop` ends the checks.
    let gone = files(&[("../th_bad.dll", None), ("th_stop.txt", Some("22222222"))]);
    let before = ran(&th).len();
    let (_third, _) = enter(&mut th, &game, "third", &gone);
    let lines = ran(&th);
    assert_eq!(
        lines[before..],
        ["FC gone third ../th_bad.dll", "FC stopping"]
    );
    th.stop();
}

#[test]
fn a_client_that_does_not_answer_as_asked_gets_no_further() {
    let Some((mut th, game)) = start("filecheck-cheats", CHECKS) else {
        return;
    };
    let server_has = |client: &play::Client, text: &str| {
        assert!(client.has(text), "{text}");
    };
    // No `sendres` at all.
    let mut client = th.server.client_with("\\name\\hasty");
    client.new_map();
    client.spawn();
    server_has(&client, REFUSED);
    // Asked and silent.
    let mut client = th.server.client_with("\\name\\silent");
    client.new_map();
    client.resources();
    client.spawn();
    server_has(&client, REFUSED);

    // The added files left out, one answered twice, and one that was not asked.
    let honest = |list: &List| list.answers(&game, &files(&[]));
    for case in ["short", "twice", "other"] {
        let mut client = th.server.client_with(&format!("\\name\\{case}"));
        client.new_map();
        let list = client.resources();
        let mut answers = honest(&list);
        match case {
            "short" => answers.retain(|(p, _)| list.entries[*p].index != 4095),
            "twice" => {
                answers.pop();
                answers.insert(1, (0, Answer::Hash(1)));
            }
            _ => {
                let not_asked = (0..).find(|p| !list.asked.contains(p)).expect("one");
                answers.pop();
                answers.push((not_asked, Answer::Hash(1)));
            }
        }
        client.answer(&answers);
        th.wait(5);
        client.pump();
        server_has(&client, "Bad file data");
    }
    // Cut off and random replies.
    let mut noise = 0x2545_f491_4f6c_dd1du64;
    for round in 0..6 {
        let mut client = th.server.client_with(&format!("\\name\\noise{round}"));
        client.new_map();
        client.resources();
        let mut message = vec![7];
        let len = 1 + round * 37usize;
        message.extend_from_slice(&(len as u16).to_le_bytes());
        for _ in 0..len.saturating_sub(round % 3) {
            noise = noise
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            message.push((noise >> 56) as u8);
        }
        client.send_bytes(&message);
        client.spawn();
    }
    assert!(ran(&th).is_empty(), "{:#?}", ran(&th));
    assert!(th.all("EVDONE ").is_empty());

    // An answer that was not asked for counts for nothing; neither does a second one.
    let bad = files(&[("../th_bad.dll", Some("a1b2c3d4"))]);
    let mut client = th.server.client_with("\\name\\again");
    client.new_map();
    let list = client.resources();
    client.answer(&list.answers(&game, &files(&[])));
    th.wait(3);
    let heard = th.all("EVANSWER ").len();
    client.answer(&list.answers(&game, &bad));
    client.spawn();
    th.wait(5);
    assert_eq!(ran(&th).len(), 1, "{:?}", ran(&th));
    assert_eq!(th.all("EVANSWER ").len(), heard);
    // Two good questions and their answers: each command runs once.
    let mut client = th.server.client_with("\\name\\double");
    client.new_map();
    for _ in 0..2 {
        let list = client.resources();
        client.answer(&list.answers(&game, &bad));
        th.wait(3);
    }
    client.spawn();
    th.wait(5);
    let bad_ran = ran(&th)
        .iter()
        .filter(|l| l.starts_with("FC bad double"))
        .count();
    assert_eq!(bad_ran, 1, "{:?}", ran(&th));
    th.stop();
}

/// The list without the files that the server added, and whether each entry is asked.
fn game_list(list: &List) -> Vec<(play::files::Entry, bool)> {
    let entries = list.entries.iter().enumerate();
    entries
        .filter(|(_, e)| e.index != 4095)
        .map(|(p, e)| (e.clone(), list.asked.contains(&p)))
        .collect()
}

/// The `rescount` and `reslist` of the server console.
fn console_lists(th: &mut Th) -> String {
    let from = th.lines().len();
    for command in ["rescount", "reslist decal", "reslist sound"] {
        th.server.console(command);
    }
    th.wait(10);
    let new = &th.lines()[from..];
    let text: String = new.iter().map(|(_, l)| l.as_str()).collect();
    text.lines()
        .filter(|l| !l.contains("Index"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn without_checks_nothing_changes_and_with_them_the_games_files_stay() {
    let Some((mut on, game)) = start("filecheck-on", CHECKS) else {
        return;
    };
    let off = CHECKS.replace("enabled = true", "enabled = false");
    let (mut off, _) = start("filecheck-off", &off).expect("a game");
    let (_c, with) = enter(&mut on, &game, "a", &files(&[]));
    let (_d, without) = enter(&mut off, &game, "a", &files(&[]));
    assert_eq!(game_list(&with), game_list(&without));
    assert!(without.entries.iter().all(|e| e.index != 4095));
    assert_eq!(with.entries.len(), without.entries.len() + 6);
    assert_eq!(console_lists(&mut on), console_lists(&mut off));
    // Without checks a client may spawn without `sendres`, as ever.
    let mut hasty = off.server.client_with("\\name\\hasty");
    hasty.new_map();
    hasty.spawn();
    assert!(!hasty.has(REFUSED));
    assert!(off.all("filecheck").is_empty(), "{:#?}", off.lines());
    assert!(off.all("EV").is_empty() && ran(&off).is_empty());

    // With `mp_consistency` 0 nothing is asked without checks. With them the client is
    // asked, its commands run, and a wrong file of the game does not drop it.
    for th in [&mut on, &mut off] {
        th.server_command("mp_consistency 0", "mp_consistency");
    }
    let (_e, without) = enter(&mut off, &game, "b", &files(&[]));
    assert!(without.asked.is_empty(), "{:?}", without.asked);
    let mut client = on.server.client_with("\\name\\b");
    client.new_map();
    let list = client.resources();
    assert_eq!(list.asked, with.asked);
    let mut answers = list.answers(&game, &files(&[]));
    let (_, answer) = answers
        .iter_mut()
        .find(|(p, a)| list.entries[*p].index != 4095 && matches!(a, Answer::Hash(_)))
        .expect("a file of the game with a hash");
    *answer = Answer::Hash(7);
    client.answer(&answers);
    client.spawn();
    on.wait(5);
    assert!(!client.has(REFUSED) && !client.has("Bad file"));
    assert_eq!(ran(&on).last().map(String::as_str), Some("FC after 2"));
    off.stop();
    on.stop();
}

#[test]
fn a_wrong_file_of_the_game_drops_a_client_as_without_checks() {
    let off = "enabled = false\n";
    for (test, checks) in [("filecheck-wrong-on", CHECKS), ("filecheck-wrong-off", off)] {
        let Some((mut th, game)) = start(test, checks) else {
            return;
        };
        let mut client = th.server.client_with("\\name\\changed");
        client.new_map();
        let list = client.resources();
        let mut answers = list.answers(&game, &files(&[]));
        let (position, answer) = answers
            .iter_mut()
            .rfind(|(p, a)| list.entries[*p].index != 4095 && matches!(a, Answer::Hash(_)))
            .expect("a file of the game with a hash");
        let name = list.name(*position).to_owned();
        *answer = Answer::Hash(7);
        client.answer(&answers);
        th.wait(5);
        client.pump();
        assert!(client.has(&format!("Bad file {name}")), "{test}");
        assert!(ran(&th).is_empty());
        th.stop();
    }
}

#[test]
fn a_new_map_checks_again_and_a_proxy_is_not_asked() {
    let Some((mut th, game)) = start("filecheck-map", CHECKS) else {
        return;
    };
    let mut proxy = th.server.client_with("\\name\\tv\\*hltv\\1");
    proxy.new_map();
    proxy.spawn();
    assert!(!proxy.has(REFUSED));
    let list = proxy.resources();
    assert!(list.asked.is_empty(), "{:?}", list.asked);

    let (mut client, _) = enter(&mut th, &game, "p", &files(&[]));
    assert_eq!(ran(&th).len(), 1);
    th.server_command("changelevel de_dust2", "Started map");
    th.wait(20);
    client.new_map();
    client.spawn();
    assert!(client.has(REFUSED));
    assert_eq!(ran(&th).len(), 1);
    let (_again, _) = enter(&mut th, &game, "q", &files(&[]));
    assert_eq!(ran(&th).len(), 2, "{:?}", ran(&th));

    // Without the file nothing is asked or said; a new one counts from the next map.
    let file = th.path(CONFIG);
    std::fs::remove_file(&file).expect("remove");
    th.server_command("changelevel de_dust2", "Started map");
    th.wait(20);
    let said = th.all("filecheck").len();
    let (_third, list) = enter(&mut th, &game, "r", &files(&[]));
    assert!(list.entries.iter().all(|e| e.index != 4095));
    assert_eq!((ran(&th).len(), th.all("filecheck").len()), (2, said));
    std::fs::write(&file, CHECKS).expect("write");
    th.server_command("changelevel de_dust2", "Started map");
    th.wait(20);
    let (_fourth, _) = enter(&mut th, &game, "s", &files(&[]));
    assert_eq!(ran(&th).len(), 3, "{:?}", ran(&th));
    th.stop();
}

/// A script that hears of the consistency list, so that the server counts its files itself.
#[test]
fn the_added_files_count_when_a_script_hears_of_the_list_and_protocol_47_is_asked_too() {
    let test = "filecheck-hook";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let identity = "enabled = true\nsalt = \"tinyhlds-test-salt-0123\"\n[ids]\n\
                    no-steam-47 = \"by-address\"\n";
    let lua = "hl.on_post_transfer_consistency_info(function() hl.log('EVLIST') end)";
    let files_of = [
        (CONFIG, CHECKS),
        ("configs/identity.toml", identity),
        SCRIPT,
        ("scripting/zz_list/zz_list.lua", lua),
    ];
    let mut th = Th::start_with(test, &[], &files_of, 8).expect("a game");
    th.server_command("changelevel de_dust2", "Started map");
    th.wait(20);
    assert!(!th.all("EVLIST").is_empty(), "{:#?}", th.lines());
    let mut client = th
        .server
        .client_as("\\name\\old", 47, &[0; 16])
        .expect("let in");
    client.new_map();
    let list = client.resources();
    assert!(list.asked.len() > 6);
    client.answer(&list.answers(&game, &files(&[])));
    client.spawn();
    th.wait(5);
    assert!(!client.has(REFUSED) && !client.has("Bad file"));
    assert_eq!(ran(&th), ["FC after 1"]);
    th.stop();
}

#[test]
fn a_wrong_value_gives_one_line_and_the_other_checks_stay() {
    let checks = "enabled = true\n\n[[check]]\nfile = \"th_after.txt\"\nhash = \"zz\"\n\
                  command = \"echo FC never\"\n\n[[check]]\nfile = \"th_after.txt\"\n\
                  hash = \"unknown\"\ncommand = \"echo FC after [id]\"\n";
    let Some((mut th, game)) = start("filecheck-typo", checks) else {
        return;
    };
    th.wait(3);
    assert_eq!(th.all("filecheck.toml").len(), 1, "{:#?}", th.lines());
    assert!(!th.all("filecheck.toml: check 1: hash must be").is_empty());
    let (_c, _) = enter(&mut th, &game, "p", &files(&[]));
    assert_eq!(ran(&th), ["FC after 1"]);
    th.stop();
}

#[test]
#[cfg_attr(
    windows,
    ignore = "runs python3, which Windows does not have under that name"
)]
fn an_old_list_turned_into_the_settings_does_the_same() {
    let test = "filecheck-import";
    let old = "; an old list\n\n\"th_after.txt\" 33333333 \"\" IGNORE\n\
               \"th_after.txt\" UNKNOWN \"echo 'FC other [name]'\"\n\
               \"th_gone.txt\" MISSING \"echo FC gone\" BREAK\n\
               \"th_last.txt\" UNKNOWN \"echo FC never\"\n";
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let list = dir.join("filecheck-old.ini");
    std::fs::write(&list, old).expect("write");
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scripts/filecheck_import.py"
    );
    let out = std::process::Command::new("python3")
        .args([script.as_ref(), list.as_os_str()])
        .output()
        .expect("python3");
    assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
    let settings = String::from_utf8(out.stdout).expect("text");
    let Some((mut th, game)) = start(test, &settings) else {
        return;
    };
    let gone = files(&[("th_after.txt", Some("44444444")), ("th_gone.txt", None)]);
    let (_c, _) = enter(&mut th, &game, "p", &gone);
    assert!(th.all("filecheck.toml").is_empty(), "{:#?}", th.lines());
    assert_eq!(ran(&th), ["FC other p", "FC gone"]);
    let good = files(&[("th_after.txt", Some("33333333"))]);
    let (_d, _) = enter(&mut th, &game, "q", &good);
    assert_eq!(ran(&th)[2..], ["FC never"]);
    th.stop();
}
