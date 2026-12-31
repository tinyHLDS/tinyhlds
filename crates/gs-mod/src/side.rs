//! Per-entity plugin data. An entry belongs to one edict and one serial: when
//! the edict is freed and reused, its serial changes and the old entry is gone.

use gs_hooks::surface::EngineApi;

/// Plugin data keyed by edict number. A `Vec` indexed by the number, so a lookup
/// is an index and a compare, with no hashing.
pub struct SideTable<T> {
    entries: Vec<Option<(u32, T)>>,
}

impl<T> Default for SideTable<T> {
    fn default() -> Self {
        SideTable {
            entries: Vec::new(),
        }
    }
}

impl<T> SideTable<T> {
    pub fn new() -> Self {
        Self::default()
    }

    /// The value of edict `ent`, when the entry was made for the edict as it is now.
    pub fn get(&self, eng: &dyn EngineApi, ent: u16) -> Option<&T> {
        let serial = eng.serial(ent)?;
        match self.entries.get(usize::from(ent))? {
            Some((s, v)) if *s == serial => Some(v),
            _ => None,
        }
    }

    pub fn get_mut(&mut self, eng: &dyn EngineApi, ent: u16) -> Option<&mut T> {
        let serial = eng.serial(ent)?;
        match self.entries.get_mut(usize::from(ent))? {
            Some((s, v)) if *s == serial => Some(v),
            _ => None,
        }
    }

    /// Sets the value of edict `ent`. False, and nothing is stored, when the edict is free.
    pub fn insert(&mut self, eng: &dyn EngineApi, ent: u16, value: T) -> bool {
        let Some(serial) = eng.serial(ent) else {
            return false;
        };
        let at = usize::from(ent);
        if self.entries.len() <= at {
            self.entries.resize_with(at + 1, || None);
        }
        self.entries[at] = Some((serial, value));
        true
    }

    /// Removes and returns the entry of edict `ent`, when it is for the edict as it is now.
    pub fn remove(&mut self, eng: &dyn EngineApi, ent: u16) -> Option<T> {
        let serial = eng.serial(ent)?;
        let slot = self.entries.get_mut(usize::from(ent))?;
        match slot {
            Some((s, _)) if *s == serial => slot.take().map(|(_, v)| v),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::MockEngine;

    #[test]
    fn entry_is_gone_once_the_edict_is_freed_and_reused() {
        let mut eng = MockEngine {
            serials: vec![None, None, None, Some(1)],
            ..MockEngine::default()
        };
        let mut table = SideTable::new();
        assert!(table.insert(&eng, 3, "first player"));
        assert_eq!(table.get(&eng, 3), Some(&"first player"));

        // Freed: the edict has no serial, so the entry cannot be read or written.
        eng.serials[3] = None;
        assert_eq!(table.get(&eng, 3), None);
        assert!(!table.insert(&eng, 3, "while free"));

        // Reused under a new serial: the old entry does not come back.
        eng.serials[3] = Some(2);
        assert_eq!(table.get(&eng, 3), None);
        assert_eq!(table.remove(&eng, 3), None);
        assert!(table.insert(&eng, 3, "second player"));
        assert_eq!(table.get(&eng, 3), Some(&"second player"));
        assert_eq!(table.remove(&eng, 3), Some("second player"));
        assert_eq!(table.get(&eng, 3), None);
    }
}
