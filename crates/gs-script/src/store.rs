//! `hl.store`: named values that are kept across restarts, one file per store under
//! `addons/th/data/.store`. A script reads and changes a copy in memory; a thread writes
//! the whole store to a new file and renames it over the old one, so a kill at any moment
//! leaves one of the two.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gs_engine::log::{Level, Sink};

use crate::hub::lock;

pub(crate) const MAX_STORES: usize = 64;
const MAX_KEYS: usize = 10_000;
pub(crate) const MAX_KEY: usize = 255;
const MAX_VALUE: usize = 64 << 10;
/// Keys and values of one store together.
const MAX_BYTES: usize = 8 << 20;
const HEAD: &[u8] = b"THSTORE1\n";
/// Changes wait this long, so many of them make one write.
const GATHER: Duration = Duration::from_millis(200);

#[derive(Clone)]
pub(crate) struct Entry {
    /// When it was last set or touched, in seconds since 1970; 0 is never pruned.
    pub(crate) time: i64,
    /// `s` text, `n` number, `b` yes or no, `j` a table as JSON.
    pub(crate) kind: u8,
    pub(crate) value: Arc<[u8]>,
}

#[derive(Default)]
struct Held {
    map: BTreeMap<Vec<u8>, Entry>,
    bytes: usize,
    changed: bool,
}

pub(crate) struct Store {
    path: PathBuf,
    held: Mutex<Held>,
}

pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

impl Store {
    pub(crate) fn get(&self, key: &[u8]) -> Option<Entry> {
        lock(&self.held).map.get(key).cloned()
    }

    pub(crate) fn set(&self, key: &[u8], entry: Entry) -> Result<(), String> {
        if key.is_empty() || key.len() > MAX_KEY {
            return Err(format!("a name has 1 to {MAX_KEY} bytes"));
        }
        if entry.value.len() > MAX_VALUE {
            return Err(format!("a value has at most {} KiB", MAX_VALUE >> 10));
        }
        let mut held = lock(&self.held);
        let old = held.map.get(key).map(|e| key.len() + e.value.len());
        let bytes = held.bytes - old.unwrap_or(0) + key.len() + entry.value.len();
        if (old.is_none() && held.map.len() >= MAX_KEYS) || bytes > MAX_BYTES {
            return Err("the store is full".to_string());
        }
        held.bytes = bytes;
        held.map.insert(key.to_vec(), entry);
        held.changed = true;
        Ok(())
    }

    pub(crate) fn remove(&self, key: &[u8]) -> bool {
        let mut held = lock(&self.held);
        let Some(old) = held.map.remove(key) else {
            return false;
        };
        held.bytes -= key.len() + old.value.len();
        held.changed = true;
        true
    }

    pub(crate) fn touch(&self, key: &[u8]) -> bool {
        let mut held = lock(&self.held);
        let Some(entry) = held.map.get_mut(key) else {
            return false;
        };
        if entry.time != 0 {
            entry.time = now();
        }
        held.changed = true;
        true
    }

    /// Removes what was last set more than `age` seconds ago. Says how many.
    pub(crate) fn prune(&self, age: i64) -> usize {
        let limit = now().saturating_sub(age.max(0));
        let mut held = lock(&self.held);
        let before = held.map.len();
        let mut freed = 0;
        held.map.retain(|key, e| {
            let keep = e.time == 0 || e.time >= limit;
            if !keep {
                freed += key.len() + e.value.len();
            }
            keep
        });
        let gone = before - held.map.len();
        held.bytes -= freed;
        held.changed |= gone > 0;
        gone
    }

    pub(crate) fn keys(&self, start: &[u8]) -> Vec<Vec<u8>> {
        let held = lock(&self.held);
        let keys = held.map.keys().filter(|k| k.starts_with(start));
        keys.cloned().collect()
    }

    /// Every name with its value.
    pub(crate) fn entries(&self) -> Vec<(Vec<u8>, Arc<[u8]>)> {
        let held = lock(&self.held);
        let all = held.map.iter();
        all.map(|(k, e)| (k.clone(), Arc::clone(&e.value)))
            .collect()
    }

    pub(crate) fn len(&self) -> usize {
        lock(&self.held).map.len()
    }

    /// The name that was set the longest ago.
    pub(crate) fn oldest(&self) -> Option<Vec<u8>> {
        let held = lock(&self.held);
        let oldest = held.map.iter().min_by_key(|(_, e)| e.time);
        oldest.map(|(k, _)| k.clone())
    }

    /// Writes the store, when it changed.
    fn save(&self) -> std::io::Result<()> {
        let map = {
            let mut held = lock(&self.held);
            if !std::mem::take(&mut held.changed) {
                return Ok(());
            }
            held.map.clone()
        };
        let written = write(&self.path, &map);
        if written.is_err() {
            lock(&self.held).changed = true;
        }
        written
    }
}

fn write(path: &Path, map: &BTreeMap<Vec<u8>, Entry>) -> std::io::Result<()> {
    let mut out = HEAD.to_vec();
    for (key, e) in map {
        out.extend_from_slice(&(key.len() as u16).to_le_bytes());
        out.extend_from_slice(key);
        out.extend_from_slice(&e.time.to_le_bytes());
        out.push(e.kind);
        out.extend_from_slice(&(e.value.len() as u32).to_le_bytes());
        out.extend_from_slice(&e.value);
    }
    let folder = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(folder)?;
    let temp = path.with_extension("new");
    let mut file = std::fs::File::create(&temp)?;
    file.write_all(&out)?;
    file.sync_all()?;
    std::fs::rename(&temp, path)?;
    // The new name is on the disk once its folder is.
    #[cfg(unix)]
    std::fs::File::open(folder)?.sync_all()?;
    Ok(())
}

fn parse(mut data: &[u8]) -> Option<Held> {
    fn take<'a>(data: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
        let (head, rest) = (data.get(..n)?, data.get(n..)?);
        *data = rest;
        Some(head)
    }
    if take(&mut data, HEAD.len())? != HEAD {
        return None;
    }
    let mut held = Held::default();
    while !data.is_empty() {
        let n = u16::from_le_bytes(take(&mut data, 2)?.try_into().ok()?);
        let key = take(&mut data, usize::from(n))?.to_vec();
        let time = i64::from_le_bytes(take(&mut data, 8)?.try_into().ok()?);
        let kind = take(&mut data, 1)?[0];
        let n = u32::from_le_bytes(take(&mut data, 4)?.try_into().ok()?);
        let value: Arc<[u8]> = take(&mut data, n as usize)?.into();
        held.bytes += key.len() + value.len();
        held.map.insert(key, Entry { time, kind, value });
    }
    Some(held)
}

/// Reads the store at `path`. A file that is not a store is moved aside, never written
/// over.
fn load(path: &Path, log: &Sink) -> Result<Held, String> {
    let mut data = Vec::new();
    match std::fs::File::open(path) {
        Ok(file) => {
            file.take(2 * MAX_BYTES as u64)
                .read_to_end(&mut data)
                .map_err(|e| e.to_string())?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Held::default()),
        Err(e) => return Err(e.to_string()),
    }
    if let Some(held) = parse(&data) {
        return Ok(held);
    }
    let aside = path.with_extension(format!("broken-{}", now()));
    std::fs::rename(path, &aside).map_err(|e| e.to_string())?;
    log(
        Level::Error,
        &format!(
            "tinyhlds: th: the store {} is broken; it is kept as {}",
            path.display(),
            aside.display()
        ),
    );
    Ok(Held::default())
}

type All = Arc<Mutex<BTreeMap<String, Arc<Store>>>>;

/// The open stores and the thread that writes them.
#[derive(Default)]
pub(crate) struct Stores {
    open: All,
    writer: Mutex<Option<Writer>>,
}

struct Writer {
    changed: SyncSender<()>,
    ended: Receiver<()>,
    thread: JoinHandle<()>,
}

fn save_all(all: &All, log: &Sink) {
    let stores: Vec<_> = lock(all).values().cloned().collect();
    for store in stores {
        if let Err(e) = store.save() {
            log(
                Level::Error,
                &format!(
                    "tinyhlds: th: cannot write {}: {}",
                    store.path.display(),
                    e.kind()
                ),
            );
        }
    }
}

impl Stores {
    /// A store that is open.
    pub(crate) fn get(&self, name: &str) -> Option<Arc<Store>> {
        lock(&self.open).get(name).cloned()
    }

    /// The store `name`, read from the disk at its first use.
    pub(crate) fn open(&self, folder: &Path, name: &str, log: &Sink) -> Result<Arc<Store>, String> {
        let ok = (1..=64).contains(&name.len())
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
        if !ok {
            return Err("a store name has 1 to 64 of a-z, 0-9, _ and -".to_string());
        }
        if let Some(store) = self.get(name) {
            return Ok(store);
        }
        if lock(&self.open).len() >= MAX_STORES {
            return Err("too many stores are open".to_string());
        }
        let path = folder.join(format!("{name}.store"));
        let held = load(&path, log).map_err(|e| format!("store {name}: {e}"))?;
        self.start(log)?;
        let store = Arc::new(Store {
            path,
            held: Mutex::new(held),
        });
        lock(&self.open).insert(name.to_string(), Arc::clone(&store));
        Ok(store)
    }

    fn start(&self, log: &Sink) -> Result<(), String> {
        let mut writer = lock(&self.writer);
        if writer.is_some() {
            return Ok(());
        }
        let (changed, signals) = sync_channel::<()>(1);
        let (end, ended) = sync_channel::<()>(1);
        let (all, log) = (Arc::clone(&self.open), Arc::clone(log));
        let thread = std::thread::Builder::new()
            .name("th-store".to_string())
            .spawn(move || {
                while signals.recv().is_ok() {
                    std::thread::sleep(GATHER);
                    save_all(&all, &log);
                }
                save_all(&all, &log);
                let _ = end.send(());
            })
            .map_err(|e| format!("cannot start a thread: {e}"))?;
        *writer = Some(Writer {
            changed,
            ended,
            thread,
        });
        Ok(())
    }

    /// A store changed. Never waits.
    pub(crate) fn changed(&self) {
        if let Some(w) = &*lock(&self.writer) {
            // One waiting signal is enough for every change before it is taken.
            let _ = w.changed.try_send(());
        }
    }

    /// Writes what changed, until `end`. False when it did not finish.
    pub(crate) fn stop(&self, end: Instant) -> bool {
        let Some(w) = lock(&self.writer).take() else {
            return true;
        };
        drop(w.changed);
        let wait = end.saturating_duration_since(Instant::now());
        let done = w.ended.recv_timeout(wait).is_ok();
        if done {
            let _ = w.thread.join();
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(time: i64, value: &str) -> Entry {
        Entry {
            time,
            kind: b's',
            value: value.as_bytes().into(),
        }
    }

    #[test]
    fn o1_a_write_that_was_cut_short_keeps_the_older_data() {
        let top = std::env::temp_dir().join(format!("th-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let log: Sink = Arc::new(|_, _| ());
        let stores = Stores::default();
        let store = stores.open(&top, "a", &log).ok().unwrap();
        store.set(b"k", entry(now(), "old")).unwrap();
        store.set(b"keep", entry(0, "for ever")).unwrap();
        store.set(b"stale", entry(1, "x")).unwrap();
        stores.changed();
        assert!(stores.stop(Instant::now() + Duration::from_secs(5)));
        // A kill in the middle of the next write leaves half a new file beside it.
        std::fs::write(top.join("a.new"), b"THSTORE1\n\x05").unwrap();
        let again = Stores::default();
        let store = again.open(&top, "a", &log).ok().unwrap();
        assert_eq!(&*store.get(b"k").unwrap().value, b"old");
        assert_eq!(store.prune(60), 1);
        assert_eq!(store.keys(b""), [b"k".to_vec(), b"keep".to_vec()]);
        // A broken file is moved aside, not written over.
        std::fs::write(top.join("b.store"), b"junk").unwrap();
        assert!(again.open(&top, "b", &log).is_ok());
        let kept = std::fs::read_dir(&top).unwrap().flatten().any(|e| {
            e.file_name().to_string_lossy().starts_with("b.broken-")
                && std::fs::read(e.path()).unwrap() == b"junk"
        });
        assert!(kept);
        assert!(again.stop(Instant::now() + Duration::from_secs(5)));
        std::fs::remove_dir_all(&top).unwrap();
    }
}
