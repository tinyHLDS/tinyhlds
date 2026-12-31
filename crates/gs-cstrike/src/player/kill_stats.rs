//! What the kill notice knows of the fights between two players: the damage each other player did
//! in this life, the kills not answered yet, and who dominates whom (the fields that CCSPlayer,
//! adds to the player).

/// MAX_CLIENTS: a player's index is its slot less one.
const SLOTS: usize = 32;

/// CCSPlayer::CDamageRecord_t
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct DamageRecord {
    /// `flDamage`: the damage this attacker did, a flash counted as damage too.
    pub(crate) damage: f32,
    /// `flFlashDurationTime`: when the last flash of this attacker ends, 0 for none.
    pub(crate) flash_ends: f32,
    /// `userId`: the client that had the slot when it did the damage.
    pub(crate) user_id: i32,
}

/// The kill statistics of one player. Every table is by the other player's slot, and stays when
/// another client takes that slot, as in the original.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct KillStats {
    /// `m_iUserID`: the userid at the connect (OnConnect), -1 before.
    pub(crate) user_id: i32,
    /// `m_DamageList`.
    damage: [DamageRecord; SLOTS],
    /// `m_iNumKilledByUnanswered`: the kills each player did on this one since this one last
    /// killed it.
    unanswered: [i32; SLOTS],
    /// `m_bPlayerDominated`, a bit per slot: whom this player dominates.
    dominated: u32,
}

impl Default for KillStats {
    fn default() -> Self {
        KillStats {
            user_id: -1,
            damage: [DamageRecord::default(); SLOTS],
            unanswered: [0; SLOTS],
            dominated: 0,
        }
    }
}

/// The index of player `ent` in the tables. None for an entity that has no client slot.
fn slot(ent: u16) -> Option<usize> {
    let index = usize::from(ent).checked_sub(1)?;
    (index < SLOTS).then_some(index)
}

impl KillStats {
    pub(crate) fn reset_all(&mut self) {
        *self = KillStats {
            user_id: self.user_id,
            ..KillStats::default()
        };
    }

    /// `m_DamageList.Clear` of CCSPlayer::OnSpawn.
    pub(crate) fn clear_damage(&mut self) {
        self.damage = [DamageRecord::default(); SLOTS];
    }

    /// `attacker` is a player's entity and its `m_iUserID`. `flash` is the time now and how long
    /// the flash blinds, when the damage is a flash's.
    pub(crate) fn record_damage(
        &mut self,
        (attacker, user_id): (u16, i32),
        damage: f32,
        flash: Option<(f32, f32)>,
    ) {
        let Some(index) = slot(attacker) else {
            return;
        };
        let record = &mut self.damage[index];
        if record.damage > 0.0 && record.user_id != user_id {
            record.damage = 0.0;
        }
        record.damage += damage;
        record.user_id = user_id;
        if let Some((now, duration)) = flash.filter(|f| f.1 > 0.0) {
            record.flash_ends = now + duration;
        }
    }

    /// The players with a damage record, in slot order.
    pub(crate) fn damage_taken(&self) -> impl Iterator<Item = (u16, &DamageRecord)> {
        (1..).zip(&self.damage).filter(|(_, r)| r.damage != 0.0)
    }

    pub(crate) fn unanswered(&self, killer: u16) -> i32 {
        slot(killer).map_or(0, |i| self.unanswered[i])
    }

    /// One more kill of `killer` on this player.
    pub(crate) fn add_unanswered(&mut self, killer: u16) {
        if let Some(i) = slot(killer) {
            self.unanswered[i] += 1;
        }
    }

    /// This player killed `victim`, which answers its kills.
    pub(crate) fn answer(&mut self, victim: u16) {
        if let Some(i) = slot(victim) {
            self.unanswered[i] = 0;
        }
    }

    pub(crate) fn user_id(&self) -> i32 {
        self.user_id
    }

    /// Bit n - 1 is set when the player of entity n is dominated.
    pub(crate) fn dominated_mask(&self) -> i32 {
        (1..=32u16)
            .filter(|&e| self.dominates(e))
            .fold(0, |m, e| m | 1 << (e - 1))
    }

    pub(crate) fn dominates(&self, other: u16) -> bool {
        slot(other).is_some_and(|i| self.dominated & (1 << i) != 0)
    }

    pub(crate) fn set_dominates(&mut self, other: u16, dominates: bool) {
        if let Some(i) = slot(other) {
            self.dominated = self.dominated & !(1 << i) | u32::from(dominates) << i;
        }
    }
}
