//! The text console of the dedicated server: what is typed at standard input, edited into
//! lines, with the lines before and the completion of names.
//!
//! The stdin reader sends the bytes it reads. The sim thread makes them into lines here,
//! because a tab needs the names of the commands and cvars.

use gs_proto::text::Text as _;
use std::collections::VecDeque;
use std::io::{self, Write};
use std::sync::mpsc::Receiver;

#[cfg(unix)]
use crate::terminal;
use crate::terminal::TypedLine;

/// With the end of the string.
const TEXT_MAX: usize = 256;
const HISTORY_MAX: usize = 30;
/// The width that GetWidth falls back to.
const DEFAULT_WIDTH: usize = 80;

/// The names that start with a text, for a tab.
type Matches<'a> = &'a dyn Fn(&[u8]) -> Vec<String>;

/// The lines for the server's console: the whole ones an embedder sends, and the typed ones.
pub struct ConsoleInput {
    lines: Receiver<Vec<u8>>,
    typed: Option<(TextConsole, Keys)>,
}

impl ConsoleInput {
    pub fn new(lines: Receiver<Vec<u8>>) -> Self {
        ConsoleInput { lines, typed: None }
    }

    /// Reads `keys` too, the bytes from the stdin reader.
    /// The typed line goes to `typed` too. The keys are echoed only where
    /// [`terminal::RawMode`] has taken the terminal; else the terminal shows them itself.
    pub fn with_keys(lines: Receiver<Vec<u8>>, keys: Receiver<Vec<u8>>, typed: TypedLine) -> Self {
        let mut console = TextConsole::new(echo_target(), DEFAULT_WIDTH);
        console.window = cfg!(unix);
        console.shared = typed;
        let keys = Keys {
            waiting: VecDeque::new(),
            more: keys,
        };
        ConsoleInput {
            lines,
            typed: Some((console, keys)),
        }
    }

    /// The next waiting line. It never blocks.
    pub fn next(&mut self, matches: Matches) -> Option<Vec<u8>> {
        if let Ok(line) = self.lines.try_recv() {
            return Some(line);
        }
        let (console, keys) = self.typed.as_mut()?;
        console.get_line(keys, matches)
    }
}

/// Where the keys are echoed: the terminal itself, which need not be standard output. A console
/// whose input is no terminal echoes to nothing.
fn echo_target() -> Box<dyn Write + Send> {
    #[cfg(unix)]
    if terminal::is_raw() {
        // ctermid gives this name on Linux.
        return match std::fs::File::options().write(true).open("/dev/tty") {
            Ok(tty) => Box::new(tty),
            Err(_) => {
                println!("Unable to open tty(/dev/tty) for output");
                Box::new(io::stdout())
            }
        };
    }
    Box::new(io::sink())
}

/// The bytes that the stdin reader has read.
struct Keys {
    waiting: VecDeque<u8>,
    more: Receiver<Vec<u8>>,
}

impl Iterator for Keys {
    type Item = u8;

    fn next(&mut self) -> Option<u8> {
        while self.waiting.is_empty() {
            self.waiting = self.more.try_recv().ok()?.into();
        }
        self.waiting.pop_front()
    }
}

/// How much of an escape sequence has come (escape_sequence_t).
#[derive(Clone, Copy, PartialEq)]
enum Escape {
    Clear,
    Received,
    Bracket,
}

struct TextConsole {
    echo: Box<dyn Write + Send>,
    width: usize,
    /// Each tab asks the terminal for its width, in place of `width`.
    window: bool,
    /// A copy of `text` for who writes to the terminal.
    shared: TypedLine,
    text: Vec<u8>,
    cursor: usize,
    /// The text that was being typed when the up arrow was pressed.
    saved: Vec<u8>,
    /// The lines before. When it is full, the oldest one is replaced.
    history: Vec<Vec<u8>>,
    /// Where the next line goes in `history`.
    input: usize,
    /// The line of `history` that the arrows show, or `input` for the typed text.
    browse: usize,
}

impl TextConsole {
    /// The program prints the text of Init, "Console initialized.".
    fn new(echo: Box<dyn Write + Send>, width: usize) -> Self {
        TextConsole {
            echo,
            width,
            window: false,
            shared: TypedLine::default(),
            text: Vec::new(),
            cursor: 0,
            saved: Vec::new(),
            history: Vec::new(),
            input: 0,
            browse: 0,
        }
    }

    fn echo(&mut self, text: &[u8]) {
        // As fputs, whose result nobody reads.
        let _ = self.echo.write_all(text);
    }

    /// Takes `keys` up to the end of a line that is not empty.
    fn get_line(
        &mut self,
        keys: &mut impl Iterator<Item = u8>,
        matches: Matches,
    ) -> Option<Vec<u8>> {
        let mut escape = Escape::Clear;
        for key in keys {
            let before = std::mem::replace(&mut escape, Escape::Clear);
            match key {
                b'\n' => {
                    if let Some(line) = self.newline() {
                        self.share();
                        return Some(line);
                    }
                }
                127 | 8 => self.backspace(),
                b'\t' => self.tab(matches),
                27 => escape = Escape::Received,
                b'[' | b'O' | b'o' if before == Escape::Received => escape = Escape::Bracket,
                b'A' if before == Escape::Bracket => self.up_arrow(),
                b'B' if before == Escape::Bracket => self.down_arrow(),
                b'C' if before == Escape::Bracket => self.right_arrow(),
                b'D' if before == Escape::Bracket => self.left_arrow(),
                b'[' | b'O' | b'o' => self.standard_char(key),
                b' '..=b'~' if before != Escape::Bracket => self.standard_char(key),
                // A key that does nothing leaves the state as it is, so every key after an
                // unknown sequence is lost up to one that clears it.
                _ => escape = before,
            }
            self.share();
        }
        None
    }

    fn share(&self) {
        let mut shared = self
            .shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        shared.clone_from(&self.text);
    }

    /// The columns for a list of names.
    fn columns(&self) -> usize {
        #[cfg(unix)]
        if self.window {
            return terminal::width();
        }
        self.width
    }

    fn newline(&mut self) -> Option<Vec<u8>> {
        self.echo(b"\n");
        if self.text.is_empty() {
            return None;
        }
        let line = std::mem::take(&mut self.text);
        self.cursor = 0;
        if self.input == 0 || self.history[self.input - 1] != line {
            match self.history.get_mut(self.input) {
                Some(oldest) => oldest.clone_from(&line),
                None => self.history.push(line.clone()),
            }
            self.input = (self.input + 1) % HISTORY_MAX;
        }
        self.browse = self.input;
        Some(line)
    }

    fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        self.cursor -= 1;
        self.text.remove(self.cursor);
        let mut echo = vec![8];
        echo.extend_from_slice(&self.text[self.cursor..]);
        echo.push(b' ');
        echo.resize(echo.len() + self.text.len() - self.cursor + 1, 8);
        self.echo(&echo);
        self.browse = self.input;
    }

    fn tab(&mut self, matches: Matches) {
        let names = matches(&self.text);
        match names.as_slice() {
            [] => return,
            [name] => {
                let name = name.raw();
                let rest = [name.get(self.text.len()..).unwrap_or_default(), b" "].concat();
                self.echo(&rest);
                self.text.extend_from_slice(&rest);
            }
            names => {
                let longest = names.iter().map(|n| n.raw().len()).max().unwrap_or(0);
                let columns = ((self.columns() - 1) / (longest + 1)).max(1);
                // The first of the shortest names, cut where another one differs.
                let mut common = names
                    .iter()
                    .min_by_key(|n| n.raw().len())
                    .map_or_else(Vec::new, |n| n.raw().into_owned());
                let mut list = String::from("\n");
                for (i, name) in names.iter().enumerate() {
                    if i > 0 && i % columns == 0 {
                        list.push('\n');
                    }
                    // Padded by bytes, as printf does.
                    let pad = longest - name.raw().len();
                    list.push_str(name);
                    list.push_str(&" ".repeat(pad + 1));
                    let same = name
                        .raw()
                        .iter()
                        .zip(&common)
                        .take_while(|(a, b)| a == b)
                        .count();
                    common.truncate(same);
                }
                list.push('\n');
                self.text = common.clone();
                self.echo(&list.raw());
                self.echo(&common);
            }
        }
        self.text.truncate(TEXT_MAX - 1);
        self.cursor = self.text.len();
        self.browse = self.input;
    }

    fn standard_char(&mut self, key: u8) {
        if self.text.len() >= TEXT_MAX - 2 {
            return;
        }
        self.text.insert(self.cursor, key);
        let mut echo = self.text[self.cursor..].to_vec();
        self.cursor += 1;
        echo.resize(echo.len() + self.text.len() - self.cursor, 8);
        self.echo(&echo);
        self.browse = self.input;
    }

    fn up_arrow(&mut self) {
        let mut last = self.input + 1;
        if last > self.history.len() {
            last = 0;
        }
        if self.browse == last {
            return;
        }
        if self.browse == self.input {
            self.saved.clone_from(&self.text);
        }
        self.browse = match self.browse {
            0 => self.history.len() - 1,
            n => n - 1,
        };
        self.show(self.history[self.browse].clone());
    }

    fn down_arrow(&mut self) {
        if self.browse == self.input {
            return;
        }
        self.browse += 1;
        if self.browse > self.history.len() {
            self.browse = 0;
        }
        self.show(if self.browse == self.input {
            self.saved.clone()
        } else {
            // With a full history the original goes one line past its end here, to the memory after
            // it. That line is empty here.
            self.history.get(self.browse).cloned().unwrap_or_default()
        });
    }

    /// Puts `line` in the place of the text.
    fn show(&mut self, line: Vec<u8>) {
        let mut echo = b"\x08 \x08".repeat(self.text.len());
        echo.extend_from_slice(&line);
        self.echo(&echo);
        self.cursor = line.len();
        self.text = line;
    }

    fn left_arrow(&mut self) {
        if self.cursor > 0 {
            self.echo(b"\x08");
            self.cursor -= 1;
        }
    }

    fn right_arrow(&mut self) {
        if let Some(&key) = self.text.get(self.cursor) {
            self.echo(&[key]);
            self.cursor += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// What the console echoes.
    #[derive(Clone, Default)]
    struct Screen(Arc<Mutex<Vec<u8>>>);

    impl Write for Screen {
        fn write(&mut self, text: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().write(text)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// The lines that `keys` make, and what stays typed after the last one.
    fn typed(console: &mut TextConsole, keys: &str) -> (Vec<String>, String) {
        let names = |text: &[u8]| -> Vec<String> {
            ["echo", "sv_a", "sv_airaccelerate", "SV_x", "sv_aim"]
                .into_iter()
                .filter(|n| !text.is_empty() && n.as_bytes().starts_with(text))
                .map(String::from)
                .collect()
        };
        let mut keys = keys.bytes();
        let mut lines = Vec::new();
        while let Some(line) = console.get_line(&mut keys, &names) {
            lines.push(String::from_utf8(line).unwrap());
        }
        (lines, String::from_utf8(console.text.clone()).unwrap())
    }

    fn console(width: usize) -> (TextConsole, Screen) {
        let screen = Screen::default();
        (TextConsole::new(Box::new(screen.clone()), width), screen)
    }

    /// The lines that `keys` make in a new console.
    fn lines(keys: &str) -> Vec<String> {
        typed(&mut console(80).0, keys).0
    }

    #[test]
    fn the_arrows_move_the_cursor_and_keys_go_in_where_it_is() {
        assert_eq!(lines("ac\x1b[Db\n"), ["abc"]);
        assert_eq!(lines("abxc\x1bOD\x7f\n"), ["abc"]);
        assert_eq!(
            lines("ab\x1b[D\x1b[D\x1b[D\x08x\x1b[C\x1b[C\x1b[Cy\n"),
            ["xaby"]
        );
    }

    /// An empty line does not run, nor does one without its end. Only printable ASCII counts.
    #[test]
    fn what_is_no_text_is_left_out() {
        assert_eq!(
            lines("\n\r\nstatus\r\nsay h\u{e9}llo\nlast"),
            ["status", "say hllo"]
        );
        assert_eq!(lines("\x1bquit\n[o]\n"), ["quit", "[o]"]);
        // Insert, ESC [ 2 ~. The state holds up to a key that clears it.
        assert_eq!(lines("\x1b[2~xyOk\n"), ["Ok"]);
    }

    #[test]
    fn a_line_holds_254_characters() {
        assert_eq!(lines(&format!("{}\n", "x".repeat(300))), ["x".repeat(254)]);
    }

    #[test]
    fn the_arrows_walk_the_lines_before_and_come_back_to_the_typed_text() {
        let (up, down) = ("\x1b[A", "\x1b[B");
        let (mut console, _) = console(80);
        let mut shown = |keys: &str| typed(&mut console, keys).1;
        assert_eq!(shown(&format!("x{up}")), "x", "no line before");
        assert_eq!(shown("\x7fone\ntwo\ntwo\nthree\nne"), "ne");
        assert_eq!(shown(up), "three");
        assert_eq!(shown(up), "two");
        assert_eq!(shown(up), "one", "a line typed twice is kept once");
        assert_eq!(shown(up), "one", "the first one");
        assert_eq!(shown(&down.repeat(3)), "ne");
        assert_eq!(shown(down), "ne");
    }

    /// The 31st line takes the place of the first one.
    #[test]
    fn thirty_lines_are_kept() {
        let (mut console, _) = console(80);
        let all: String = (1..=31).map(|n| format!("{n}\n")).collect();
        typed(&mut console, &all);
        let mut shown = |key: &str| typed(&mut console, key).1;
        assert_eq!(shown("\x1b[A"), "31");
        assert_eq!(shown("\x1b[A"), "30");
        assert_eq!(shown(&"\x1b[A".repeat(27)), "3");
        assert_eq!(shown("\x1b[A"), "3");
        assert_eq!(shown(&"\x1b[B".repeat(27)), "30");
        assert_eq!(shown("\x1b[B"), "", "past the end of the list");
        assert_eq!(shown("\x1b[B"), "31");
        assert_eq!(shown("\x1b[B"), "");
    }

    #[test]
    fn a_tab_completes_a_name_by_its_bytes() {
        let mut console = TextConsole::new(Box::new(std::io::sink()), 80);
        console.text = b"\xcf\xf0".to_vec();
        console.tab(&|_| vec![gs_proto::text::decode(b"\xcf\xf0\xe8x").into_owned()]);
        assert_eq!(console.text, b"\xcf\xf0\xe8x ");
    }

    #[test]
    fn a_tab_completes_a_name_or_lists_the_ones_that_fit() {
        let (mut one, _) = console(80);
        assert_eq!(typed(&mut one, "ec\t").1, "echo ");
        assert_eq!(typed(&mut one, "\t").1, "echo ", "no name fits");

        let (mut many, screen) = console(40);
        assert_eq!(typed(&mut many, "sv_\t").1, "sv_a");
        let wide = format!(
            "{:16} {:16} \n{:16} \n",
            "sv_a", "sv_airaccelerate", "sv_aim"
        );
        let screen = String::from_utf8(screen.0.lock().unwrap().clone()).unwrap();
        assert_eq!(screen, format!("sv_\n{wide}sv_a"));
    }

    #[test]
    fn the_echo_redraws_the_text_behind_the_cursor() {
        let (mut console, screen) = console(80);
        typed(&mut console, "ac\x1b[Db\x7f\n");
        let screen = screen.0.lock().unwrap().clone();
        assert_eq!(screen, b"ac\x08bc\x08\x08c \x08\x08\n");
    }
}
