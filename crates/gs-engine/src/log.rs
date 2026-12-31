//! The sink the server reports through. `tinyhlds::start` takes one; the binary prints
//! `Info` to stdout and the rest to stderr.

use std::sync::Arc;

/// How a message is classed. `Info` is normal output, `Diag` is what `--stats` and
/// `--debug` print, and `Error` is a failure or a warning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    /// Stdout-only output: packet-redirected Con_Printf and Linux Con_DPrintf. It is shown as
    /// `Info`, but kept out of `qconsole.log`.
    Redirected,
    Diag,
    Error,
    /// `Info` text without a line end: the next text follows on the same line.
    InfoOpen,
    /// `Redirected` text without a line end.
    RedirectedOpen,
}

impl Level {
    /// The level of a text of this level that has no line end. `Diag` and `Error` texts are
    /// whole lines of this server's own.
    pub fn open(self) -> Level {
        match self {
            Level::Info => Level::InfoOpen,
            Level::Redirected => Level::RedirectedOpen,
            other => other,
        }
    }
}

/// Gives `text` to `sink` line by line, without the line ends. A last part that has none
/// goes as [`Level::open`].
pub fn send_lines(sink: &Sink, level: Level, text: &str) {
    for line in text.split_inclusive('\n') {
        match line.strip_suffix('\n') {
            Some(line) => sink(level, line),
            None => sink(level.open(), line),
        }
    }
}

/// The sink the threads of one server share.
pub type Sink = Arc<dyn Fn(Level, &str) + Send + Sync>;

/// Prints every message to stderr. The default where no sink was set.
pub fn stderr_sink() -> Sink {
    Arc::new(|_, msg| eprintln!("{msg}"))
}
