//! Listeners to the messages of the server to its players and to the game log lines. The
//! engine holds one [`Taps`] and asks it at its one message path. With no listener for a
//! number, a send costs one bit test.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use crate::surface::{EngineApi, MsgDest};

/// How many messages deep a send of a listener reaches other listeners.
pub const MAX_DEPTH: u32 = 4;

/// One owner of listeners.
pub trait Tap: Send + Sync {
    /// Whether a listener wants the message `kind`.
    fn wants(&self, kind: u8) -> bool;
    /// Whether a listener wants the log lines.
    fn wants_log(&self) -> bool;
    /// A message before it is written (`after` false), or once it was. None stops it; before
    /// the write, a `Some` holds the new body.
    fn message(
        &self,
        eng: &mut dyn EngineApi,
        dest: MsgDest,
        kind: u8,
        body: &[u8],
        after: bool,
    ) -> Option<Option<Vec<u8>>>;
    /// A log line. True stops it.
    fn log(&self, eng: &mut dyn EngineApi, line: &[u8]) -> bool;
}

#[derive(Default)]
pub struct Taps {
    mask: [AtomicU64; 4],
    log: AtomicBool,
    /// How many listener calls are running.
    depth: AtomicU32,
    /// Set around a send of a listener that asks to reach the listeners.
    listen: AtomicBool,
    list: Mutex<Vec<Weak<dyn Tap>>>,
    /// Map settings that scripts gave to objects, for their spawn: entity, serial, key
    /// and value. At most [`MAX_KEYS`], the oldest out first.
    keys: Mutex<Vec<(u16, u32, String, String)>>,
    /// The player slots that see their own body through, bit 0 for player 1.
    see_through: AtomicU64,
}

const MAX_KEYS: usize = 4096;

impl std::fmt::Debug for Taps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Taps")
    }
}

impl Taps {
    /// Marks whether player `player` (1 to 32) sees its own body through, which the packet
    /// builder reads.
    pub fn set_see_through(&self, player: u16, on: bool) {
        let Some(bit) = u32::from(player).checked_sub(1).filter(|&b| b < 64) else {
            return;
        };
        if on {
            self.see_through.fetch_or(1 << bit, Relaxed);
        } else {
            self.see_through.fetch_and(!(1 << bit), Relaxed);
        }
    }

    /// The players marked by [`Self::set_see_through`].
    #[must_use]
    pub fn see_through(&self) -> u64 {
        self.see_through.load(Relaxed)
    }

    /// Keeps `key` for the spawn of the object `ent` of `serial`.
    pub fn add_key(&self, ent: u16, serial: u32, key: &str, value: &str) {
        let mut keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
        keys.retain(|k| (k.0, k.1) != (ent, serial) || k.2 != key);
        if keys.len() >= MAX_KEYS {
            keys.remove(0);
        }
        keys.push((ent, serial, key.to_string(), value.to_string()));
    }

    /// Takes the keys kept for `ent`; those of an object that had the slot before are
    /// dropped.
    pub fn take_keys(&self, ent: u16, serial: Option<u32>) -> Vec<(String, String)> {
        let mut keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
        let mut out = Vec::new();
        keys.retain(|k| {
            if k.0 != ent {
                return true;
            }
            if Some(k.1) == serial {
                out.push((k.2.clone(), k.3.clone()));
            }
            false
        });
        out
    }

    fn live(&self) -> Vec<Arc<dyn Tap>> {
        let list = self.list.lock().unwrap_or_else(PoisonError::into_inner);
        list.iter().filter_map(Weak::upgrade).collect()
    }

    /// Adds an owner once, and reads again what all of them want.
    pub fn add(&self, tap: Weak<dyn Tap>) {
        {
            let mut list = self.list.lock().unwrap_or_else(PoisonError::into_inner);
            list.retain(|t| t.strong_count() > 0);
            if !list.iter().any(|t| Weak::ptr_eq(t, &tap)) {
                list.push(tap);
            }
        }
        self.refresh();
    }

    /// Reads again what the owners want, after one added or dropped a listener.
    pub fn refresh(&self) {
        let live = self.live();
        for (word, bits) in self.mask.iter().enumerate() {
            let kinds = (0..64).map(|bit| (word * 64 + bit) as u8);
            let set = kinds
                .enumerate()
                .filter(|&(_, kind)| live.iter().any(|t| t.wants(kind)))
                .fold(0u64, |set, (bit, _)| set | 1 << bit);
            bits.store(set, Relaxed);
        }
        self.log.store(live.iter().any(|t| t.wants_log()), Relaxed);
    }

    /// Whether listeners get the message `kind` now.
    #[inline]
    pub fn wants(&self, kind: u8) -> bool {
        self.mask[usize::from(kind >> 6)].load(Relaxed) >> (kind & 63) & 1 != 0 && {
            let depth = self.depth.load(Relaxed);
            depth == 0 || (self.listen.load(Relaxed) && depth < MAX_DEPTH)
        }
    }

    /// Whether listeners get log lines now. A line written inside a listener does not reach
    /// them, so it cannot loop.
    #[inline]
    pub fn wants_log(&self) -> bool {
        self.log.load(Relaxed) && self.depth.load(Relaxed) == 0
    }

    /// Lets the sends from here on reach the listeners, or not. Returns what was set.
    pub fn set_listen(&self, on: bool) -> bool {
        self.listen.swap(on, Relaxed)
    }

    /// Runs `call` with its sends kept from the listeners and blocks.
    pub fn inside<R>(&self, call: impl FnOnce() -> R) -> R {
        let listen = self.set_listen(false);
        self.depth.fetch_add(1, Relaxed);
        let out = call();
        self.depth.fetch_sub(1, Relaxed);
        self.set_listen(listen);
        out
    }

    /// Asks every owner about a message, each with the changes of the ones before it. None
    /// stops it; `Some` holds the new body, if one changed it.
    pub fn message(
        &self,
        eng: &mut dyn EngineApi,
        dest: MsgDest,
        kind: u8,
        body: &[u8],
        after: bool,
    ) -> Option<Option<Vec<u8>>> {
        let live = self.live();
        self.inside(|| {
            let mut changed: Option<Vec<u8>> = None;
            for tap in live.iter().filter(|t| t.wants(kind)) {
                let now = changed.as_deref().unwrap_or(body);
                if let Some(new) = tap.message(eng, dest, kind, now, after)? {
                    changed = Some(new);
                }
            }
            Some(changed)
        })
    }

    /// Gives every owner a log line. True when one stopped it.
    pub fn log(&self, eng: &mut dyn EngineApi, line: &[u8]) -> bool {
        let live = self.live();
        self.inside(|| {
            let mut stop = false;
            for tap in live.iter().filter(|t| t.wants_log()) {
                stop |= tap.log(eng, line);
            }
            stop
        })
    }
}
