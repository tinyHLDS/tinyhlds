//! `exec` against files in a game folder: the name checks of Cmd_Exec_f, and a file
//! run through the command buffer with comments, quotes, `;`, aliases and `wait`.

use gs_engine::cmd::{Console, Env};
use gs_engine::cvars::Cvars;
use gs_engine::fs::GameFs;
use gs_engine::svcmd::{LevelChange, SvView};
use std::fs;
use std::path::PathBuf;

/// A fresh game folder under the test target directory, with `files` written into it.
fn game_dir(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("cfg")).unwrap();
    for (rel, text) in files {
        fs::write(dir.join(rel), text).unwrap();
    }
    dir
}

/// Runs `line` the way the sim thread does: queue it, then run the buffer.
fn run_with(
    console: &mut Console,
    cvars: &mut Cvars,
    files: Option<&GameFs>,
    line: &str,
) -> String {
    let mut out = String::new();
    let mut env = Env {
        cvars,
        files,
        out: &mut out,
        sv: None,
        meta: None,
        game: None,
        engine_hooks: None,
    };
    console.add_text(&mut env, line.as_bytes());
    console.execute(&mut env);
    out
}

#[test]
fn meta_hands_its_words_to_the_plugin_host_and_prints_the_reply() {
    let mut cv = Cvars::engine();
    let mut console = Console::new();
    let mut out = String::new();
    let mut seen: Vec<Vec<String>> = Vec::new();
    {
        let mut host = |words: &[String]| {
            seen.push(words.to_vec());
            "reply\n".to_string()
        };
        let mut env = Env {
            cvars: &mut cv,
            files: None,
            out: &mut out,
            sv: None,
            meta: Some(&mut host),
            game: None,
            engine_hooks: None,
        };
        console.execute_string(&mut env, b"meta pause 3");
    }
    assert_eq!(out, "reply\n");
    assert_eq!(seen, vec![vec!["pause".to_string(), "3".to_string()]]);
}

#[test]
fn meta_without_a_plugin_host_says_so() {
    let mut cv = Cvars::engine();
    let mut console = Console::new();
    let mut out = String::new();
    let mut env = Env {
        cvars: &mut cv,
        files: None,
        out: &mut out,
        sv: None,
        meta: None,
        game: None,
        engine_hooks: None,
    };
    console.execute_string(&mut env, b"meta list");
    assert_eq!(out, "no plugins loaded\n");
}

#[test]
fn meta_and_meta_info_start_with_the_release() {
    let mut cv = Cvars::engine();
    let mut console = Console::new();
    let mut out = String::new();
    let mut host = |words: &[String]| format!("{words:?}\n");
    let mut env = Env {
        cvars: &mut cv,
        files: None,
        out: &mut out,
        sv: None,
        meta: Some(&mut host),
        game: None,
        engine_hooks: None,
    };
    console.execute_string(&mut env, b"meta");
    console.execute_string(&mut env, b"meta info");
    let release = gs_engine::VERSION;
    assert_eq!(
        out,
        format!("tinyhlds {release}\n[]\ntinyhlds {release}\n[\"list\"]\n")
    );
}

#[test]
fn exec_runs_a_file_with_comments_quotes_semicolons_aliases_and_wait() {
    let dir = game_dir(
        "exec-run",
        &[(
            "cfg/run.cfg",
            "// a comment line\necho one; echo \"two;x\" // trailing\nalias hi echo hi\nhi\nwait\necho after\n",
        )],
    );
    let fs = GameFs::new(vec![dir]);
    let mut console = Console::new();
    let mut cv = Cvars::engine();
    let first = run_with(&mut console, &mut cv, Some(&fs), "exec cfg/run.cfg");
    assert_eq!(first, "one \ntwo;x \nhi \n");
    // `wait` left the rest of the file for the next frame.
    let next = run_with(&mut console, &mut cv, Some(&fs), "");
    assert_eq!(next, "after \n");
}

/// The engine reads a file that its buffer cannot hold line by line. A tab or a byte of a UTF-8
/// letter does not end such a line (COM_ParseLine).
#[test]
fn exec_of_a_large_file_keeps_lines_with_tabs_and_utf8_whole() {
    let file = format!(
        "echo\tone\r\necho zwölf\n{}\necho end",
        "// x\n".repeat(4000)
    );
    let dir = game_dir("exec-large", &[("cfg/large.cfg", &file)]);
    let fs = GameFs::new(vec![dir]);
    let mut console = Console::new();
    let mut cv = Cvars::engine();
    let out = run_with(&mut console, &mut cv, Some(&fs), "exec cfg/large.cfg");
    assert_eq!(out, "one \nzwölf \nend \n");
}

/// A `map` or a kick that is still to be done holds the buffer. The lines of a large file
/// wait behind it and run in the order of the file, as those of a small file do.
#[test]
fn a_large_file_keeps_its_order_while_a_map_is_to_come() {
    let file = format!("echo one\necho two\n{}echo end\n", "// x\n".repeat(4000));
    let dir = game_dir("exec-large-held", &[("cfg/large.cfg", &file)]);
    let fs = GameFs::new(vec![dir]);
    let mut console = Console::new();
    let mut cv = Cvars::engine();
    let mut sv = SvView {
        level_change: Some(LevelChange::Map("x".to_string())),
        ..SvView::default()
    };
    let mut out = String::new();
    let mut env = Env {
        cvars: &mut cv,
        files: Some(&fs),
        out: &mut out,
        sv: Some(&mut sv),
        meta: None,
        game: None,
        engine_hooks: None,
    };
    console.add_text(&mut env, b"exec cfg/large.cfg");
    console.execute(&mut env);
    env.sv.as_deref_mut().unwrap().level_change = None;
    console.execute(&mut env);
    assert!(!console.has_work());
    assert_eq!(out, "one \ntwo \nend \n");
}

/// Editors on Windows put the bytes EF BB BF before a UTF-8 text. They are not part of the first
/// command, and they do not count for the room in the buffer.
#[test]
fn exec_skips_a_utf8_byte_order_mark() {
    // With the two newlines around it this text just fits into the buffer.
    let full = format!("echo a;wait\n{}", "x".repeat(16384 - 3 - 12));
    let dir = game_dir(
        "exec-bom",
        &[
            ("cfg/bom.cfg", "\u{feff}echo one\necho two\n"),
            ("cfg/twice.cfg", "\u{feff}\u{feff}echo no\n"),
            ("cfg/full.cfg", &format!("\u{feff}{full}")),
        ],
    );
    let fs = GameFs::new(vec![dir]);
    let mut console = Console::new();
    let mut cv = Cvars::engine();
    let mut run = |line: &str| run_with(&mut console, &mut cv, Some(&fs), line);
    assert_eq!(run("exec cfg/bom.cfg"), "one \ntwo \n");
    assert_eq!(run("exec cfg/twice.cfg"), "");
    assert_eq!(run("exec cfg/full.cfg"), "a \n");
    assert_eq!(console.pending().len(), 16384 - 3 - 12 + 1);
}

/// Con_DPrintf: with `developer` on, the console names each file that runs.
#[test]
fn exec_names_the_file_to_a_developer() {
    let dir = game_dir("exec-dev", &[("cfg/a.cfg", "echo a\n")]);
    let fs = GameFs::new(vec![dir]);
    let mut console = Console::new();
    let mut cv = Cvars::engine();
    let mut run = |line: &str| {
        run_with(&mut console, &mut cv, Some(&fs), line);
        let shown = console.take_output();
        shown.into_iter().map(|o| o.text).collect::<String>()
    };
    assert_eq!(run("exec cfg/a.cfg"), "a \n");
    assert_eq!(
        run("developer 1;exec cfg/a.cfg;exec cfg/none.cfg"),
        "execing cfg/a.cfg\na \ncouldn't exec cfg/none.cfg\n"
    );
}

#[test]
fn exec_takes_rc_files_and_any_case_of_the_extension() {
    let dir = game_dir(
        "exec-ext",
        &[("cfg/a.rc", "echo rc\n"), ("cfg/b.CFG", "echo cfg\n")],
    );
    let fs = GameFs::new(vec![dir]);
    let mut console = Console::new();
    let mut cv = Cvars::engine();
    assert_eq!(
        run_with(
            &mut console,
            &mut cv,
            Some(&fs),
            "exec cfg/a.rc;exec cfg/b.CFG"
        ),
        "rc \ncfg \n"
    );
}

#[test]
fn exec_refuses_bad_names_as_the_original_does() {
    let dir = game_dir("exec-bad", &[("cfg/x.txt", "echo no\n")]);
    let fs = GameFs::new(vec![dir]);
    let mut console = Console::new();
    let mut cv = Cvars::engine();
    let mut run = |line: &str| run_with(&mut console, &mut cv, Some(&fs), line);
    assert_eq!(
        run("exec ../cfg/x.cfg"),
        "exec ../cfg/x.cfg: invalid path.\n"
    );
    assert_eq!(run("exec cfg\\x.cfg"), "exec cfg\\x.cfg: invalid path.\n");
    assert_eq!(run("exec /cfg/x.cfg"), "exec /cfg/x.cfg: invalid path.\n");
    // Unquoted, COM_Parse makes the colon a token of its own, so the name is quoted.
    assert_eq!(run("exec \"c:x.cfg\""), "exec c:x.cfg: invalid path.\n");
    assert_eq!(
        run("exec cfg/x.txt"),
        "exec cfg/x.txt: not a .cfg or .rc file\n"
    );
    assert_eq!(
        run("exec cfg/missing.cfg"),
        "couldn't exec cfg/missing.cfg\n"
    );
    // The few names the original never reports as missing.
    assert_eq!(run("exec cfg/autoexec.cfg"), "");
    assert_eq!(run("exec"), "exec <filename> : execute a script file\n");
    assert_eq!(run("exec a b"), "exec <filename> : execute a script file\n");
}

#[test]
fn exec_with_no_game_folder_finds_nothing() {
    let mut console = Console::new();
    let mut cv = Cvars::engine();
    assert_eq!(
        run_with(&mut console, &mut cv, None, "exec cfg/run.cfg"),
        "couldn't exec cfg/run.cfg\n"
    );
}
