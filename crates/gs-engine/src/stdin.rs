//! The stdin reader: the bytes of standard input, sent to the sim thread's text console.
//!
//! The channel is unbounded, so a send never waits on the sim thread, and the sim thread only
//! takes what is already waiting.

use std::io::{self, BufRead};
use std::sync::mpsc::Sender;
use std::thread::{self, JoinHandle};
#[cfg(unix)]
use std::time::Duration;

#[cfg(unix)]
use crate::terminal;

/// Reads `input` on its own thread and sends what each read brings. The thread ends at end of
/// input, when the read fails, or when the receiver is gone. None of these is an error for the
/// server.
pub fn spawn<R: BufRead + Send + 'static>(
    mut input: R,
    keys: Sender<Vec<u8>>,
) -> io::Result<JoinHandle<()>> {
    thread::Builder::new().name("stdin".into()).spawn(move || {
        #[cfg(unix)]
        terminal::block_background_reads();
        loop {
            let read = match input.fill_buf() {
                Ok(read) => read.to_vec(),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                // In the background: the keys come once the process is in front again.
                #[cfg(unix)]
                Err(e) if e.raw_os_error() == Some(libc::EIO) && terminal::in_background() => {
                    thread::sleep(Duration::from_millis(100));
                    continue;
                }
                Err(_) => return,
            };
            input.consume(read.len());
            if read.is_empty() || keys.send(read).is_err() {
                return;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::textconsole::ConsoleInput;
    use std::io::Cursor;
    use std::sync::mpsc;

    /// The lines that the console gets from `input`.
    fn lines(input: &[u8]) -> Vec<Vec<u8>> {
        let (tx, keys) = mpsc::channel();
        let input = Cursor::new(input.to_vec());
        spawn(input, tx).unwrap().join().unwrap();
        let mut console = ConsoleInput::with_keys(mpsc::channel().1, keys, Default::default());
        std::iter::from_fn(|| console.next(&|_| Vec::new())).collect()
    }

    /// GetLine, gives a line at its newline only, so `last` waits.
    #[test]
    fn whole_lines_come_through_without_their_endings() {
        let got = lines(b"status\r\necho hi\nlast");
        assert_eq!(got, vec![b"status".to_vec(), b"echo hi".to_vec()]);
    }

    #[test]
    fn keys_edit_and_recall() {
        let got = lines(b"stx\x7fatus\n\x1b[A\nlast");
        assert_eq!(got, vec![b"status".to_vec(), b"status".to_vec()]);
    }

    #[test]
    fn end_of_input_is_not_an_error_and_the_channel_closes() {
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        spawn(Cursor::new(Vec::new()), tx).unwrap().join().unwrap();
        assert!(rx.recv().is_err());
    }
}
