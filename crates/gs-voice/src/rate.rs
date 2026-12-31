//! The size and rate limits of a speaker, by the kind he speaks.

use crate::Kind;

impl Kind {
    /// The most bytes of one packet, and the most bytes a second.
    pub const fn limits(self) -> (usize, i64) {
        match self {
            Kind::Speex => (228, 2014),
            Kind::Opus => (960, 3100),
        }
    }
}

/// A bucket that fills with the bytes a speaker sends and drains with time.
#[derive(Debug, Clone, Copy, Default)]
pub struct Rate {
    level: i64,
    last: f64,
}

impl Rate {
    /// Counts a packet of `len` bytes at `now` seconds. False when it is too big, or comes
    /// with too much before it.
    pub fn allow(&mut self, now: f64, len: usize, kind: Kind) -> bool {
        let (most, a_second) = kind.limits();
        if self.level > 0 {
            let drained = ((now - self.last) * a_second as f64) as i64;
            let drained = drained.saturating_add(most as i64);
            self.level = self.level.saturating_sub(drained).max(0);
        }
        self.last = now;
        self.level = self.level.saturating_add(len as i64);
        len <= most && self.level <= a_second
    }
}
