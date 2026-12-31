//! The tinyhlds server binary: parses the command line and runs the server until it stops.

mod cmdline;

use gs_proto::text::Text as _;
use std::io::{IsTerminal as _, Write as _};
use std::path::Path;
use std::process::ExitCode;

use gs_engine::{shutdown, VERSION};
use tinyhlds::{start, terminal, Level, SYS_ERROR_EXIT};

#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

const USAGE: &str =
    "usage: tinyhlds [-game DIR] [-port N] [-maxplayers N] [--game DIR] [--pin-sim CORE] [--send-workers N] [--stats] [--hlds-timing] [--debug] [--scripts DIR] [--plugins DIR] [+maxfps N] [+command value]...
       tinyhlds --version | --help | -h
       The - options and + commands are the ones of hlds_linux. An unknown one is ignored.
       +maxfps N: N frames a second, in place of sys_ticrate
       --hlds-timing: the frame times of hlds_linux, which gives fewer frames than sys_ticrate asks for
       --send-workers N: threads that build the client datagrams in parallel (default: cores - 2, from 1 to 2; 1 builds on the sim thread)";

/// The exit code of a start that failed: -1.
const FAILED: u8 = 255;

fn main() -> ExitCode {
    // A panic of the server ends the process. The release build unwinds only for Lua errors.
    if !cfg!(debug_assertions) {
        let report = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            terminal::restore();
            report(info);
            std::process::abort();
        }));
    }
    let Err(msg) = real_main() else {
        return ExitCode::SUCCESS;
    };
    if msg == SYS_ERROR_EXIT {
        sys_error_exit();
    }
    if msg == cmdline::TOO_LONG {
        println!("{msg}");
    } else {
        eprintln!("tinyhlds: {msg}");
    }
    ExitCode::from(FAILED)
}

/// The original deliberately stores through NULL after Sys_Error has flushed its log and console
/// output. Restore the default disposition before delivering that signal in case the launcher
/// inherited a diagnostic handler.
fn sys_error_exit() -> ! {
    terminal::restore();
    #[cfg(unix)]
    // SAFETY: both calls use only this process and the constant SIGSEGV.  They retain no Rust
    // pointer; the default disposition terminates the dedicated server with signal 11.
    unsafe {
        libc::signal(libc::SIGSEGV, libc::SIG_DFL);
        libc::kill(libc::getpid(), libc::SIGSEGV);
    }
    std::process::exit(255);
}

fn real_main() -> Result<(), String> {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| gs_proto::text::of_os(&a).into_owned())
        .collect();
    if let Some(text) = information(&args) {
        println!("{text}");
        return Ok(());
    }
    let line = cmdline::parse(args).map_err(|e| match &*e {
        cmdline::TOO_LONG => e,
        _ => format!("{e}\n{USAGE}"),
    })?;
    if let Some(path) = &line.pidfile {
        write_pidfile(path);
    }
    let mut opts = line.options;
    opts.read_stdin = true;
    opts.make_addons = true;
    shutdown::hold_signals();
    // Gives the terminal back on each return from here.
    let _terminal = terminal::RawMode::enter();
    // CTextConsole::Init.
    println!("\nConsole initialized.");
    let typed = opts.typed_line.clone();
    let log_typed = typed.clone();
    let log = move |level, msg: &str| print_log(&log_typed, level, msg);
    let running = start(opts, Box::new(log))?;
    shutdown::on_signal(running.stopper());
    let (net, ticks, restart) = running.wait()?;
    let stopped = format!("tinyhlds: stopped {net:?} {ticks:?}");
    print_log(&typed, Level::Info, &stopped);
    if restart {
        // The next start takes the terminal again, and must find it as it was.
        terminal::restore();
        return Err(start_again());
    }
    Ok(())
}

/// `_restart`: the program starts again in this process, with its command line.
/// It returns only when that fails.
fn start_again() -> String {
    let error = match std::env::current_exe() {
        Ok(exe) => replace(std::process::Command::new(exe).args(std::env::args_os().skip(1))),
        Err(e) => e,
    };
    format!("cannot start again: {error}")
}

#[cfg(unix)]
fn replace(command: &mut std::process::Command) -> std::io::Error {
    std::os::unix::process::CommandExt::exec(command)
}

/// Windows cannot replace a process: this one waits for the new one, which has the same
/// console, and ends with its code.
#[cfg(not(unix))]
fn replace(command: &mut std::process::Command) -> std::io::Error {
    match command.status() {
        Ok(status) => std::process::exit(status.code().unwrap_or(i32::from(FAILED))),
        Err(e) => e,
    }
}

/// The answer to an option that only asks for a text. The server does not start then.
fn information(args: &[String]) -> Option<String> {
    let has = |name: &str| args.iter().any(|a| a == name);
    if has("--version") {
        return Some(format!("tinyhlds {VERSION}"));
    }
    (has("--help") || has("-h")).then(|| USAGE.to_owned())
}

fn write_pidfile(path: &Path) {
    if std::fs::write(path, format!("{}\n", std::process::id())).is_err() {
        println!("Warning: unable to open pidfile ({})", path.display());
    }
}

/// The binary's sink: normal output to stdout, errors to stderr.
fn print_log(typed: &terminal::TypedLine, level: Level, msg: &str) {
    match level {
        Level::Info | Level::Redirected | Level::InfoOpen | Level::RedirectedOpen => {
            let ended = matches!(level, Level::Info | Level::Redirected);
            let text = sys_printf_cut(msg, ended);
            // As println!, but a closed pipe does not end the server.
            let mut out = std::io::stdout().lock();
            let text = terminal::for_console(&text, out.is_terminal());
            let _ = terminal::print(&mut out, typed, &text);
        }
        // As eprintln!, with the bytes of the text.
        Level::Diag | Level::Error => {
            let mut out = std::io::stderr().lock();
            let text = [&*msg.raw(), b"\n"].concat();
            let _ = out.write_all(&terminal::for_console(&text, out.is_terminal()));
        }
    }
}

/// What Sys_Printf's 1024-byte buffer keeps of a text and its line end: 1023 bytes, so a
/// long line loses its line end, and the next text follows it.
fn sys_printf_cut(line: &str, ended: bool) -> Vec<u8> {
    let mut bytes = line.raw().into_owned();
    if ended {
        bytes.push(b'\n');
    }
    bytes.truncate(1023);
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stdout_takes_1023_bytes_of_a_line_and_its_end() {
        for (len, kept, end) in [(1022, 1022, "\n"), (1023, 1023, ""), (2000, 1023, "")] {
            let line = "x".repeat(len);
            let text = sys_printf_cut(&line, true);
            let got = if text.ends_with(b"\n") { "\n" } else { "" };
            assert_eq!((text.len() - got.len(), got), (kept, end), "{len}");
            assert_eq!(sys_printf_cut(&line, false).len(), len.min(1023));
        }
    }

    #[test]
    fn help_and_version_answer_with_a_text_and_start_nothing() {
        let ask = |line: &str| {
            let args: Vec<String> = line.split(' ').map(str::to_owned).collect();
            information(&args)
        };
        assert_eq!(ask("--help").as_deref(), Some(USAGE));
        assert_eq!(ask("+ip 127.0.0.1 -h").as_deref(), Some(USAGE));
        assert_eq!(ask("--version"), Some(format!("tinyhlds {VERSION}")));
        assert_eq!(ask("-game cstrike +map de_dust2"), None);
    }
}
