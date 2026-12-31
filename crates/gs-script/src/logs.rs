//! The writer of `logs/` and of the default files. Its own thread does the disk work.

use gs_proto::text::Text as _;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

/// Lines that may wait for the disk. More are dropped and counted.
const QUEUE: usize = 1024;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    pub(crate) max_bytes: u64,
    pub(crate) max_days: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_bytes: 10 << 20,
            max_days: 14,
        }
    }
}

enum Job {
    /// A line for `logs/<file>.log`; an empty name is the file of the day.
    Line(String, String),
    /// A file that is written only when there is none.
    Create(PathBuf, String),
    Limits(Limits),
    /// Answers when all before it is written.
    #[allow(dead_code)]
    Sync(SyncSender<()>),
}

pub(crate) struct Writer {
    tx: Option<SyncSender<Job>>,
    thread: Option<JoinHandle<()>>,
    pub(crate) dropped: AtomicU64,
}

impl Writer {
    pub(crate) fn start(logs: PathBuf) -> Writer {
        let (tx, rx) = sync_channel(QUEUE);
        let thread = std::thread::Builder::new()
            .name("th-files".into())
            .spawn(move || run(&logs, rx))
            .ok();
        Writer {
            tx: Some(tx),
            thread,
            dropped: AtomicU64::new(0),
        }
    }

    fn send(&self, job: Job) {
        if self.tx.as_ref().is_some_and(|tx| tx.try_send(job).is_err()) {
            self.dropped.fetch_add(1, Relaxed);
        }
    }

    pub(crate) fn line(&self, file: &str, text: &str) {
        self.send(Job::Line(file.to_string(), text.to_string()));
    }

    pub(crate) fn create(&self, path: PathBuf, text: String) {
        self.send(Job::Create(path, text));
    }

    pub(crate) fn limits(&self, limits: Limits) {
        self.send(Job::Limits(limits));
    }

    /// Waits until the lines sent so far are on the disk.
    #[cfg(test)]
    pub(crate) fn sync(&self) {
        let (tx, rx) = sync_channel(1);
        self.send(Job::Sync(tx));
        let _ = rx.recv();
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The local date and time.
fn now() -> (String, String) {
    let secs = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    #[cfg(unix)]
    {
        let t = secs as libc::time_t;
        // SAFETY: `tm` is plain data that `localtime_r` fills.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: both pointers are to live locals.
        unsafe { libc::localtime_r(&t, &mut tm) };
        (
            format!(
                "{:04}-{:02}-{:02}",
                tm.tm_year + 1900,
                tm.tm_mon + 1,
                tm.tm_mday
            ),
            format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec),
        )
    }
    #[cfg(windows)]
    {
        let text = |format| crate::win::local_format(format, secs);
        (text("%Y-%m-%d"), text("%H:%M:%S"))
    }
}

/// Removes the `.log` files not written for more than `days` days.
pub(crate) fn expire(logs: &Path, days: u64) {
    let age = Duration::from_secs(days.saturating_mul(86400));
    let Some(oldest) = SystemTime::now().checked_sub(age) else {
        return;
    };
    for entry in std::fs::read_dir(logs).into_iter().flatten().flatten() {
        let path = entry.path();
        let ours = path.extension().is_some_and(|x| x == "log" || x == "old");
        let old = entry
            .metadata()
            .is_ok_and(|m| m.is_file() && m.modified().is_ok_and(|t| t < oldest));
        if ours && old {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Appends `text` to `path`. A full file becomes `<name>.old`, in place of the last one.
pub(crate) fn append(path: &Path, text: &str, max_bytes: u64) -> std::io::Result<()> {
    let size = std::fs::metadata(path).map_or(0, |m| m.len());
    if size > 0 && size + text.len() as u64 > max_bytes {
        std::fs::rename(path, path.with_extension("old"))?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(&text.raw())
}

fn run(logs: &Path, rx: Receiver<Job>) {
    let mut limits = Limits::default();
    let mut day = String::new();
    for job in rx {
        match job {
            Job::Limits(l) => {
                limits = l;
                day.clear();
            }
            Job::Line(file, text) => {
                if !logs.is_dir() {
                    continue;
                }
                let (today, time) = now();
                if today != day {
                    expire(logs, limits.max_days);
                    day = today;
                }
                let name = if file.is_empty() { &day } else { &file };
                let line = format!("{day} {time} {}\n", text.replace(['\n', '\r'], " "));
                let _ = append(&logs.join(format!("{name}.log")), &line, limits.max_bytes);
            }
            Job::Create(path, text) => {
                if let Ok(mut f) = OpenOptions::new().write(true).create_new(true).open(path) {
                    let _ = f.write_all(&text.raw());
                }
            }
            Job::Sync(done) => {
                let _ = done.send(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_log_turns_over_and_old_days_go() {
        let dir = std::env::temp_dir().join(format!("th-logs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let writer = Writer::start(dir.clone());
        writer.limits(Limits {
            max_bytes: 100,
            max_days: 1,
        });
        for i in 0..10 {
            writer.line("own", &format!("line {i}\nsecond"));
        }
        writer.create(dir.join("x.toml"), "one".into());
        writer.create(dir.join("x.toml"), "two".into());
        writer.sync();
        let size = |name: &str| std::fs::metadata(dir.join(name)).map_or(0, |m| m.len());
        assert!((1..=100).contains(&size("own.log")));
        assert!((1..=100).contains(&size("own.old")));
        assert_eq!(
            std::fs::read_to_string(dir.join("x.toml")).expect("x"),
            "one"
        );
        std::thread::sleep(Duration::from_millis(20));
        expire(&dir, 0);
        assert_eq!(size("own.log") + size("own.old"), 0);
        assert_eq!(size("x.toml"), 3);
        let _ = std::fs::remove_dir_all(dir);
    }
}
