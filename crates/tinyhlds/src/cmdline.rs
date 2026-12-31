//! The command line of hlds_linux, with the `--` options of tinyhlds beside it.

use gs_proto::text::{self, Text as _};
use std::fs::File;
use std::io::Read;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use gs_engine::signon::SteamStart;
use gs_hooks::strtools::{atof, atoi};
use tinyhlds::{Hlds, Options};

/// The space BuildCmdLine has for the joined command line.
const LINE_MAX: usize = 2048;
/// The error of `parse` for a line that does not fit there.
pub const TOO_LONG: &str = "command line too long, 2048 max";
/// The space CCommandLine::CreateCmdLine has for the line with its parameter files. It writes
/// past the end of a longer one.
const FULL_LINE_MAX: usize = 4096;
/// The space the engine has for the line of the launcher, with a NUL at the end (`m_OrigCmd`). The
/// rest is lost.
const ENGINE_LINE_MAX: usize = 1024;
/// The first one is the program.
const WORDS_MAX: usize = 50;

/// What the command line asks for.
#[derive(Debug)]
pub struct CommandLine {
    pub options: Options,
    /// `-pidfile`.
    pub pidfile: Option<PathBuf>,
}

/// Reads the arguments after the program name. The `--` options of tinyhlds are taken out
/// first, and the rest is read as hlds_linux reads it, where an unknown option does nothing.
pub fn parse(args: Vec<String>) -> Result<CommandLine, String> {
    let mut options = Options::default();
    let rest = take_own_options(args, &mut options)?;
    let line = rest.join(" ");
    if line.raw().len() >= LINE_MAX {
        return Err(TOO_LONG.to_string());
    }
    let line = with_parameter_files(&line.raw());
    if line.len() >= FULL_LINE_MAX {
        return Err(format!(
            "command line with its parameter files too long, {FULL_LINE_MAX} max"
        ));
    }
    let mut line = gs_proto::text::decode(&line).into_owned();
    append_parm(&mut line, "-steam");
    let engine_line = gs_proto::text::cut(&line, ENGINE_LINE_MAX - 1);
    let mut words = split(&engine_line);
    let max_fps = take_max_fps(&mut words)?;
    let has = |name: &str| words.contains(&name);
    let number = |name: &str| value(&words, name).map(atof);

    // COM_SetupDirectories. `*gamedir` is `Cvars::set_game_folder`.
    let default_game = directory(&words, "-basedir", "valve");
    if options.game.is_none() {
        let game = directory(&words, "-game", default_game);
        options.game = Some(gs_proto::text::path(game).into_owned());
    }
    options.hlds = Some(Hlds {
        commands: plus_commands(&words),
        max_players: max_players(value(&words, "-maxplayers")),
        num_edicts: value(&words, "-num_edicts").map(atoi),
        hostport: number("-port"),
        sys_ticrate: number("-sys_ticrate"),
        max_fps,
        // The other types sleep the same millisecond as the launcher without the option.
        net_sleep: value(&words, "-pingboost").map(atoi) == Some(3),
        ad_file: value(&words, "-ad").map(str::to_owned),
        clockwindow: number("-clockwindow"),
        dev: has("-dev"),
        condebug: has("-condebug"),
        heapsize: value(&words, "-heapsize").map(atoi),
        minmemory: has("-minmemory"),
        noip: has("-noip"),
        reuse: has("-reuse"),
        tos: has("-tos"),
        loopback: has("-loopback"),
        nohdmodels: has("-nohdmodels"),
        steam: SteamStart {
            insecure: has("-insecure"),
            port: has("-sport").then(|| value(&words, "-sport").map_or(0, atoi) as u16),
            nomaster: has("-nomaster"),
        },
        default_game: default_game.to_string(),
    });
    Ok(CommandLine {
        options,
        pidfile: check_parm(&line, "-pidfile"),
    })
}

/// Takes the options of tinyhlds out of `args` and returns the others.
fn take_own_options(args: Vec<String>, opts: &mut Options) -> Result<Vec<String>, String> {
    let mut rest = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--game" => opts.game = Some(gs_proto::text::path(&value()?).into_owned()),
            "--pin-sim" => opts.pin_sim = Some(parse_number(&arg, &value()?)?),
            "--send-workers" => {
                let n: usize = parse_number(&arg, &value()?)?;
                if n == 0 {
                    return Err("--send-workers must be at least 1".to_string());
                }
                opts.send_workers = Some(n);
            }
            "--scripts" => opts.scripts = Some(gs_proto::text::path(&value()?).into_owned()),
            "--plugins" => opts.plugins = Some(gs_proto::text::path(&value()?).into_owned()),
            "--stats" => opts.stats = true,
            "--hlds-timing" => opts.hlds_timing = true,
            "--debug" => opts.debug = true,
            "--run-for" => opts.run_for = Some(parse_number(&arg, &value()?)?),
            _ => rest.push(arg),
        }
    }
    Ok(rest)
}

/// Takes the first `+maxfps` and its value out of the words, since the console has no such command.
fn take_max_fps(words: &mut Vec<&str>) -> Result<Option<NonZeroU32>, String> {
    const NAME: &str = "+maxfps";
    let Some(at) = words.iter().position(|word| *word == NAME) else {
        return Ok(None);
    };
    let value = words.get(at + 1).filter(|v| !v.starts_with(['-', '+']));
    let value = value.ok_or_else(|| format!("{NAME} needs a value"))?;
    let max_fps = parse_number(NAME, value)?;
    words.drain(at..at + 2);
    Ok(Some(max_fps))
}

fn parse_number<T: std::str::FromStr>(name: &str, value: &str) -> Result<T, String> {
    value.parse().map_err(|_| format!("bad {name} {value}"))
}

/// The line with the text of a file in the place of each `@name`, where the `@` is the first
/// character or follows white space. An `@` in such a text is no name.
fn with_parameter_files(line: &[u8]) -> Vec<u8> {
    let mut full = Vec::new();
    let mut at = 0;
    let mut name_can_start = true;
    while let Some(&c) = line.get(at) {
        if c == b'@' && name_can_start {
            let rest = &line[at + 1..];
            let name = rest.split(|&c| c == b' ').next().unwrap_or_default();
            load_parameters(&text::path(&text::decode(name)), &mut full);
            // The space after the name goes too.
            at += name.len() + 2;
        } else {
            name_can_start = matches!(c, b'\t'..=b'\r' | b' ');
            full.push(c);
            at += 1;
        }
    }
    // A NUL byte of a file ends the line.
    let end = full.iter().position(|&c| c == 0).unwrap_or(full.len());
    full.truncate(end);
    full
}

/// Adds the text of a file and a space to the line. The text ends at a byte 0xff, which looks
/// like the end of the file there. A folder reads as an empty file.
fn load_parameters(path: &Path, line: &mut Vec<u8>) {
    let Ok(file) = File::open(path) else {
        // Without a line end, as there.
        print!("Parameter file '{}' not found, skipping...", path.display());
        return;
    };
    let mut text = Vec::new();
    // What was read before an error counts.
    let _ = file.take(FULL_LINE_MAX as u64).read_to_end(&mut text);
    let text = text.split(|&c| c == 0xff).next().unwrap_or_default();
    line.extend(text.iter().map(|&c| if c == b'\n' { b' ' } else { c }));
    line.push(b' ');
}

/// Puts `name` at the end of the line, and takes out where it stood before. The values that the
/// original can add have no caller.
fn append_parm(line: &mut String, name: &str) {
    remove_parm(line, name);
    line.push(' ');
    line.push_str(name);
}

/// Takes out `name` wherever it stands, inside a word too, with all up to the next `-` or `+`.
fn remove_parm(line: &mut String, name: &str) {
    while let Some(start) = line.find(name) {
        let next = line[start + 1..].find(['-', '+']);
        let end = next.map_or(line.len(), |i| start + 1 + i);
        line.replace_range(start..end, "");
    }
    line.truncate(line.trim_end_matches(' ').len());
}

/// What stands between the two spaces after the first `name`, which can be a part of a word. It
/// holds 128 bytes.
fn check_parm(line: &str, name: &str) -> Option<PathBuf> {
    let found = &line[line.find(name)?..];
    let value = found.split(' ').nth(1)?.raw();
    let value = &value[..value.len().min(128)];
    Some(text::path(&text::decode(value)).to_path_buf())
}

/// The words of the line. A double quote keeps the white space up to the next one in its
/// word, and stays in the word.
fn split(line: &str) -> Vec<&str> {
    let mut quoted = false;
    line.split(|c: char| {
        quoted ^= c == '"';
        c <= ' ' && !quoted
    })
    .filter(|word| !word.is_empty())
    .take(WORDS_MAX - 1)
    .collect()
}

/// The folder after the first `name`, or `default`, without the slash at its end.
fn directory<'a>(words: &[&'a str], name: &str, default: &'a str) -> &'a str {
    let named = value(words, name).filter(|v| !v.starts_with(['-', '+']));
    let folder = named.unwrap_or(default);
    folder.strip_suffix(['/', '\\']).unwrap_or(folder)
}

/// The word after the first `name`.
fn value<'a>(words: &[&'a str], name: &str) -> Option<&'a str> {
    let at = words.iter().position(|word| *word == name)?;
    words.get(at + 1).copied()
}

/// The slots for `-maxplayers`.
/// `deathmatch` is set with the other start cvars (`set_start_cvars`). The frames of a client
/// belong to the map (SV_SpawnServer).
fn max_players(value: Option<&str>) -> u8 {
    match value.map_or(0, atoi) {
        ..=0 => 6,
        n => n.min(32) as u8,
    }
}

/// Each `+` word starts a console command, which goes on up to the next `+` or `-` word.
fn plus_commands(words: &[&str]) -> String {
    let mut lines = String::new();
    let mut open = false;
    for word in words {
        if let Some(name) = word.strip_prefix('+') {
            if open {
                lines.push('\n');
            }
            lines.push_str(name);
            open = true;
        } else if word.starts_with('-') {
            if open {
                lines.push('\n');
            }
            open = false;
        } else if open {
            lines.push(' ');
            lines.push_str(word);
        }
    }
    if open {
        lines.push('\n');
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &str) -> (Options, Hlds) {
        let args = line.split(' ').map(str::to_string).collect();
        let mut options = parse(args).expect("parses").options;
        let hlds = options.hlds.take().expect("read as hlds_linux");
        (options, hlds)
    }

    #[test]
    fn the_steam_options_are_read() {
        let (_, hlds) = read("-insecure -sport 27777 -nomaster");
        assert_eq!(
            hlds.steam,
            SteamStart {
                insecure: true,
                port: Some(27777),
                nomaster: true
            }
        );
        assert_eq!(read("-game cstrike").1.steam, SteamStart::default());
        assert_eq!(read("-sport").1.steam.port, Some(0));
    }

    /// LinuxGSM's line, then the options of hlds_run and one that nobody knows.
    #[test]
    fn the_lines_of_linuxgsm_and_hlds_run_start_the_server() {
        let (options, hlds) = read(
            "-game cstrike -strictportbind +ip 127.0.0.1 -port 27115 +clientport 27005 \
             +map de_dust2 +servercfgfile csserver.cfg -maxplayers 16 -timeout 3 -foo bar baz",
        );
        assert_eq!(options.game, Some(PathBuf::from("cstrike")));
        assert_eq!(hlds.max_players, 16);
        assert_eq!(hlds.hostport, Some(27115.0));
        assert_eq!(
            hlds.commands,
            "ip 127.0.0.1\nclientport 27005\nmap de_dust2\nservercfgfile csserver.cfg\n"
        );
    }

    /// COM_CheckParm in BEnabledHDAddon.
    #[test]
    fn nohdmodels_is_read() {
        assert!(read("-nohdmodels -game cstrike").1.nohdmodels);
        assert!(!read("-game cstrike").1.nohdmodels);
    }

    #[test]
    fn loopback_is_read_for_the_udp_multicast_option() {
        assert!(read("-loopback -game cstrike").1.loopback);
        assert!(!read("-game cstrike").1.loopback);
    }

    #[test]
    fn maxplayers_has_the_limits_of_the_engine() {
        let slots = |line| read(line).1.max_players;
        assert_eq!(slots("-game cstrike"), 6);
        assert_eq!(slots("-maxplayers 0"), 6);
        assert_eq!(slots("-maxplayers -3"), 6);
        assert_eq!(slots("-maxplayers +map"), 6);
        assert_eq!(slots("-maxplayers"), 6);
        assert_eq!(slots("-maxplayers 1"), 1);
        assert_eq!(slots("-maxplayers 99"), 32);
        // Q_atoi, which is atoi: it reads no exponent and no hex number.
        assert_eq!(slots("-maxplayers 1e1"), 1);
        assert_eq!(slots("-maxplayers 0x10"), 6);
        // The first one counts.
        assert_eq!(slots("-maxplayers 8 -maxplayers 12"), 8);
    }

    #[test]
    fn a_plus_command_ends_at_the_next_plus_or_minus_word() {
        let commands = |line| read(line).1.commands;
        assert_eq!(
            commands("+log on +logaddress_add 192.0.2.1 27500 -port 27016 +sv_gravity -1"),
            "log on\nlogaddress_add 192.0.2.1 27500\nsv_gravity\n"
        );
        assert_eq!(
            commands("+hostname \"My Server\" +map x"),
            "hostname \"My Server\"\nmap x\n"
        );
        assert_eq!(commands("-nomaster bare"), "");
    }

    #[test]
    fn the_game_folder_is_valve_unless_one_is_named() {
        let game = |line| read(line).0.game.unwrap();
        assert_eq!(game("+map crossfire"), PathBuf::from("valve"));
        assert_eq!(game("-game +map x"), PathBuf::from("valve"));
        assert_eq!(game("-game cstrike/"), PathBuf::from("cstrike"));
        assert_eq!(game("-game cstrike\\"), PathBuf::from("cstrike"));
        // COM_SetupDirectories.
        assert_eq!(game("-basedir hl/ -game +map x"), PathBuf::from("hl"));
        assert_eq!(game("-basedir hl -game cstrike"), PathBuf::from("cstrike"));
        let default_game = |line| read(line).1.default_game;
        assert_eq!(default_game("-basedir hl/ -game cstrike"), "hl");
        assert_eq!(default_game("-basedir -game cstrike"), "valve");
        assert_eq!(
            game("--game /srv/cstrike -game valve"),
            PathBuf::from("/srv/cstrike")
        );
    }

    #[test]
    fn the_options_of_tinyhlds_take_their_values_out_of_the_line() {
        let (options, hlds) =
            read("--scripts s --plugins p +sv_gravity --stats --hlds-timing 400 --run-for 5");
        assert_eq!(options.scripts, Some(PathBuf::from("s")));
        assert_eq!(options.plugins, Some(PathBuf::from("p")));
        assert!(options.stats && options.hlds_timing);
        assert!(!read("+map x").0.hlds_timing);
        assert_eq!(options.run_for, Some(5));
        assert_eq!(hlds.commands, "sv_gravity 400\n");
        let missing = parse(vec!["--scripts".to_string()]).expect_err("missing value");
        assert_eq!(missing, "--scripts needs a value");
    }

    #[test]
    fn maxfps_is_an_option_and_no_console_command() {
        let (_, hlds) = read("+log on +maxfps 1000 +map x");
        assert_eq!(hlds.max_fps, NonZeroU32::new(1000));
        assert_eq!(hlds.commands, "log on\nmap x\n");
        assert_eq!(read("-sys_ticrate 1000 +map x").1.max_fps, None);
        let error = |line: &str| parse(vec![line.to_string()]).expect_err("refused");
        assert_eq!(error("+maxfps"), "+maxfps needs a value");
        assert_eq!(error("+maxfps +map x"), "+maxfps needs a value");
        assert_eq!(error("+maxfps 0"), "bad +maxfps 0");
        assert_eq!(error("+maxfps fast"), "bad +maxfps fast");
    }

    #[test]
    fn a_line_that_is_too_long_is_refused() {
        let err = parse(vec!["x".repeat(3000)]).expect_err("too long");
        assert_eq!(err, "command line too long, 2048 max");
    }

    /// A file of its own in the temporary folder, with `text` in it.
    fn file_with(name: &str, text: &[u8]) -> PathBuf {
        let path = std::env::temp_dir().join(format!("tinyhlds-{}-{name}", std::process::id()));
        std::fs::write(&path, text).expect("writes");
        path
    }

    #[test]
    fn an_at_sign_puts_the_text_of_a_file_in_the_line() {
        let a = file_with("a", b"-maxplayers 12\n+log on");
        let b = file_with("b", b"+sv_gravity 400\xff+lost 1");
        let (a_name, b_name) = (a.display(), b.display());
        let (_, hlds) = read(&format!(
            "+map x @{a_name} @{b_name} +contact me@{a_name} +last @/no/such/file 1"
        ));
        let both = read(&format!("+exec\t@{a_name}")).1;
        std::fs::remove_file(&a).expect("removes");
        std::fs::remove_file(&b).expect("removes");
        assert_eq!(hlds.max_players, 12);
        assert_eq!(
            hlds.commands,
            format!("map x\nlog on\nsv_gravity 400\ncontact me@{a_name}\nlast 1\n")
        );
        assert_eq!(both.commands, "exec\nlog on\n");
    }

    #[test]
    fn a_file_that_makes_the_line_too_long_is_refused() {
        let file = file_with("long", &[b'x'; 5000]);
        let err = parse(vec![format!("@{}", file.display())]);
        std::fs::remove_file(&file).expect("removes");
        let err = err.expect_err("too long");
        assert_eq!(
            err,
            "command line with its parameter files too long, 4096 max"
        );
    }

    /// CDedicatedServerAPI::Init.
    #[test]
    fn the_engine_reads_the_first_1023_characters() {
        let dev = |filler: usize| {
            let line = format!("-pidfile {} -dev", "x".repeat(filler));
            let line = parse(vec![line]).expect("parses");
            let pidfile = line.pidfile.expect("the launcher reads the whole line");
            assert_eq!(pidfile.as_os_str().len(), 128);
            line.options.hlds.expect("read as hlds_linux").dev
        };
        // `-dev` ends at character 1023, then at 1024.
        assert!(dev(1009));
        assert!(!dev(1010));
        // The launcher finds its option behind that, too.
        let late = format!("{} -pidfile a -dev", "x".repeat(1100));
        let late = parse(vec![late]).expect("parses");
        assert_eq!(late.pidfile, Some(PathBuf::from("a")));
        assert!(!late.options.hlds.expect("read as hlds_linux").dev);
        // The cut can fall inside a character.
        let word = read(&format!("+{} -dev", "\u{e9}".repeat(600))).1;
        assert!(!word.dev);
        assert!(word.commands.starts_with(&"\u{e9}".repeat(511)));
    }

    /// hlds_linux puts `-steam` at the end of every line.
    #[test]
    fn the_last_option_without_a_value_gets_steam() {
        let (_, hlds) = read("-port");
        assert_eq!(hlds.hostport, Some(0.0));
        assert_eq!(read("-sys_ticrate").1.sys_ticrate, Some(0.0));
        assert_eq!(read("-game").0.game, Some(PathBuf::from("valve")));
        // A `-steam` that stands in the line already goes, with all up to the next option and
        // the space before that one.
        let commands = |line| read(line).1.commands;
        assert_eq!(commands("+exec my-steam.cfg 1 +map x"), "exec my+map x\n");
    }

    #[test]
    fn the_pidfile_is_the_text_after_the_first_pidfile() {
        let pidfile = |line: &str| {
            let line = parse(vec![line.to_string()]).expect("parses");
            line.pidfile.map(|path| path.display().to_string())
        };
        assert_eq!(pidfile("-game x"), None);
        assert_eq!(pidfile("-pidfile a -pidfile b").as_deref(), Some("a"));
        assert_eq!(pidfile("-pidfile").as_deref(), Some("-steam"));
        assert_eq!(pidfile("-pidfile  a").as_deref(), Some(""));
        assert_eq!(pidfile("-pidfile \"a b\"").as_deref(), Some("\"a"));
        assert_eq!(pidfile("+x my-pidfile2 a").as_deref(), Some("a"));
        let long = format!("-pidfile {}", "y".repeat(200));
        assert_eq!(pidfile(&long), Some("y".repeat(128)));
    }
}
