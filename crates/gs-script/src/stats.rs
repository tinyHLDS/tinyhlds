//! The numbers behind `hl.stats`: what each player did in this life, round and map, against
//! whom, and the all-time record that ranks are made of. Nothing here reads the game;
//! `stats_hooks` gives it the facts.

use gs_proto::text::Text as _;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Mutex, Weak};

use gs_mod::PauseHandle;

use crate::hub::lock;
use crate::store::{self, Entry, Store, Stores};

pub(crate) const PLAYERS: usize = 33;
/// Weapon numbers: 0 is every weapon together, 1 to 30 are the game's, from 33 a script's.
pub(crate) const WEAPONS: usize = 64;
pub(crate) const FIRST_CUSTOM: usize = 33;
pub(crate) const GRENADE: u8 = 4;
pub(crate) const C4: u8 = 6;
pub(crate) const KNIFE: u8 = 29;
pub(crate) const HEAD: u8 = 1;
const MAX_EVENTS: usize = 128;
const MAX_GRENADES: usize = 64;
pub(crate) const MAX_ENTRIES: usize = 10_000;

pub(crate) const KILLS: usize = 0;
pub(crate) const DEATHS: usize = 1;
pub(crate) const HEADSHOTS: usize = 2;
pub(crate) const TEAM_KILLS: usize = 3;
pub(crate) const SHOTS: usize = 4;
pub(crate) const HITS: usize = 5;
pub(crate) const DAMAGE: usize = 6;
pub(crate) const PLANTS: usize = 7;
pub(crate) const EXPLOSIONS: usize = 8;
pub(crate) const DEFUSE_ATTEMPTS: usize = 9;
pub(crate) const DEFUSES: usize = 10;
/// The hits by body part start here: generic, head, chest, stomach, arms, legs.
pub(crate) const BODY: usize = 11;
pub(crate) const PARTS: usize = 8;
pub(crate) const FIELDS: usize = BODY + PARTS;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct Counts(pub(crate) [u32; FIELDS]);

impl Counts {
    pub(crate) fn bump(&mut self, field: usize, by: u32) {
        self.0[field] = self.0[field].saturating_add(by);
    }

    fn add(&mut self, other: &Counts) {
        for (a, b) in self.0.iter_mut().zip(other.0) {
            *a = a.saturating_add(b);
        }
    }

    pub(crate) fn empty(&self) -> bool {
        self.0 == [0; FIELDS]
    }

    /// Kills minus deaths minus team kills.
    pub(crate) fn score(&self) -> f64 {
        f64::from(self.0[KILLS]) - f64::from(self.0[DEATHS]) - f64::from(self.0[TEAM_KILLS])
    }
}

/// A saved record: the counts, then the name the player had last.
pub(crate) fn encode(counts: &Counts, name: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 * FIELDS + name.len());
    for n in counts.0 {
        out.extend_from_slice(&n.to_le_bytes());
    }
    out.extend_from_slice(&name.raw());
    out
}

pub(crate) fn decode(value: &[u8]) -> Option<(Counts, &[u8])> {
    let (numbers, name) = value.split_at_checked(4 * FIELDS)?;
    let mut counts = Counts::default();
    for (n, four) in counts.0.iter_mut().zip(numbers.as_chunks::<4>().0) {
        *n = u32::from_le_bytes(*four);
    }
    Some((counts, name))
}

/// A player as a hook saw it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Who {
    pub(crate) slot: u16,
    /// Tells the players who had the same slot apart.
    pub(crate) userid: i32,
    pub(crate) bot: bool,
    /// 1 terrorists, 2 counter-terrorists, anything else no team.
    pub(crate) team: u8,
}

/// What one player did to another since the round started, and the weapon of the last kill.
#[derive(Clone, Copy, Default)]
pub(crate) struct Pair {
    pub(crate) counts: Counts,
    pub(crate) weapon: u8,
}

#[derive(Default)]
pub(crate) struct Player {
    userid: i32,
    pub(crate) life: Counts,
    /// By weapon.
    round: Vec<Counts>,
    map: Vec<Counts>,
    /// By the other player's slot; 0 is all of them.
    pub(crate) victims: Vec<Pair>,
    pub(crate) attackers: Vec<Pair>,
    /// Not yet in the saved record.
    pub(crate) pending: Counts,
    /// The name of the saved record, set at its first write.
    pub(crate) key: Option<Vec<u8>>,
    /// This death is counted.
    pub(crate) dead: bool,
}

impl Player {
    fn new(userid: i32) -> Player {
        Player {
            userid,
            round: vec![Counts::default(); WEAPONS],
            map: vec![Counts::default(); WEAPONS],
            victims: vec![Pair::default(); PLAYERS],
            attackers: vec![Pair::default(); PLAYERS],
            ..Player::default()
        }
    }

    pub(crate) fn round(&self, weapon: usize) -> Counts {
        self.round.get(weapon).copied().unwrap_or_default()
    }

    pub(crate) fn map(&self, weapon: usize) -> Counts {
        self.map.get(weapon).copied().unwrap_or_default()
    }

    /// Adds to every scope.
    fn add(&mut self, weapon: u8, what: &Counts) {
        self.life.add(what);
        self.pending.add(what);
        let weapon = usize::from(weapon);
        for scope in [&mut self.round, &mut self.map] {
            scope[0].add(what);
            if weapon > 0 && weapon < WEAPONS {
                scope[weapon].add(what);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Damage,
    Death,
    Grenade,
    Planted,
    Exploded,
    Defusing,
    Defused,
}

impl Kind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Kind::Damage => "damage",
            Kind::Death => "death",
            Kind::Grenade => "grenade",
            Kind::Planted => "planted",
            Kind::Exploded => "exploded",
            Kind::Defusing => "defusing",
            Kind::Defused => "defused",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Event {
    pub(crate) kind: Kind,
    pub(crate) args: [i32; 6],
    pub(crate) len: usize,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Key {
    #[default]
    SteamId,
    Name,
    Ip,
}

pub(crate) struct Options {
    pub(crate) key: Key,
    /// Whether what involves a bot is counted.
    pub(crate) bots: bool,
    pub(crate) max_entries: usize,
    pub(crate) keep_days: u32,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            key: Key::SteamId,
            bots: false,
            max_entries: 3500,
            keep_days: 0,
        }
    }
}

pub(crate) struct Custom {
    pub(crate) name: String,
    pub(crate) log_name: String,
    pub(crate) melee: bool,
}

/// A damage call between its before and after handlers.
pub(crate) struct Frame {
    pub(crate) victim: u16,
    pub(crate) health: f32,
    pub(crate) died: bool,
    /// The weapon the victim held when it died.
    pub(crate) victim_weapon: u8,
}

pub(crate) struct Grenade {
    pub(crate) ent: u16,
    pub(crate) slot: u16,
    pub(crate) userid: i32,
}

/// The last trace hit of every slot: attacker and body part.
pub(crate) struct Traced([(u16, u8); PLAYERS]);

impl Default for Traced {
    fn default() -> Self {
        Traced([(0, 0); PLAYERS])
    }
}

impl std::ops::Deref for Traced {
    type Target = [(u16, u8); PLAYERS];
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for Traced {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

#[derive(Default)]
pub(crate) struct Tracker {
    pub(crate) options: Options,
    players: Vec<Player>,
    events: VecDeque<(u64, Event)>,
    last_event: u64,
    /// The plugins that asked, in the order their hooks run: the first that lives and is
    /// not paused counts for all.
    subscribers: Vec<(Weak<()>, PauseHandle)>,
    pub(crate) frames: Vec<Frame>,
    /// By victim slot: who traced it last, and the body part.
    pub(crate) traced: Traced,
    pub(crate) grenades: Vec<Grenade>,
    /// The C4 is going off.
    pub(crate) bomb: bool,
    /// Slot and userid.
    pub(crate) planter: Option<(u16, i32)>,
    pub(crate) defuser: Option<(u16, i32)>,
    pub(crate) custom: Vec<Custom>,
    pub(crate) ranks: Option<(Arc<Store>, Arc<Stores>)>,
    /// The rankings of the plugins that asked: told of every record that changes.
    boards: Vec<Weak<Mutex<Board>>>,
    /// When the oldest count that is not saved came, in seconds.
    pub(crate) dirty_since: Option<f64>,
    /// The slots, one bit each, whose name and id a save asks the engine for now.
    pub(crate) asking: u64,
}

pub(crate) type Shared = Arc<Mutex<Tracker>>;

/// Above this many changed records the ranking is sorted once instead of one by one.
const SORT_AT_ONCE: usize = 64;

/// One record as the ranking keeps it, decoded.
pub(crate) struct Row {
    pub(crate) key: Vec<u8>,
    pub(crate) score: f64,
    pub(crate) counts: Counts,
    pub(crate) name: Vec<u8>,
}

/// The best first: score, then kills, then the record's name.
fn order(a: &Row, b: &Row) -> std::cmp::Ordering {
    let score = b.score.total_cmp(&a.score);
    score
        .then_with(|| b.counts.0[KILLS].cmp(&a.counts.0[KILLS]))
        .then_with(|| a.key.cmp(&b.key))
}

/// The ranking of one plugin in memory, in order. Only a record that changed is taken
/// out and put back.
#[derive(Default)]
pub(crate) struct Board {
    rows: Vec<Arc<Row>>,
    at: HashMap<Vec<u8>, Arc<Row>>,
    /// Records that changed and are not put back yet.
    changed: BTreeSet<Vec<u8>>,
}

impl Board {
    pub(crate) fn rows(&self) -> &[Arc<Row>] {
        &self.rows
    }

    /// Where the record `key` is, the best being 0.
    pub(crate) fn place(&self, key: &[u8]) -> Option<usize> {
        let row = self.at.get(key)?;
        self.rows.binary_search_by(|r| order(r, row)).ok()
    }

    pub(crate) fn mark(&mut self, key: Vec<u8>) {
        self.changed.insert(key);
    }

    /// Up to `limit` of the changed records, which the caller gives back to `put`.
    pub(crate) fn take(&mut self, limit: usize) -> Vec<Vec<u8>> {
        std::iter::from_fn(|| self.changed.pop_first())
            .take(limit)
            .collect()
    }

    /// The new rows of changed records: None for one that is gone.
    pub(crate) fn put(&mut self, changed: Vec<(Vec<u8>, Option<Row>)>) {
        let bulk = changed.len() > SORT_AT_ONCE;
        for (key, _) in &changed {
            let Some(old) = self.at.remove(key) else {
                continue;
            };
            if !bulk {
                if let Ok(i) = self.rows.binary_search_by(|r| order(r, &old)) {
                    self.rows.remove(i);
                }
            }
        }
        if bulk {
            self.rows.retain(|r| self.at.contains_key(&r.key));
        }
        for row in changed.into_iter().filter_map(|c| c.1) {
            let row = Arc::new(row);
            self.at.insert(row.key.clone(), Arc::clone(&row));
            if bulk {
                self.rows.push(row);
            } else {
                let i = self.rows.binary_search_by(|r| order(r, &row));
                self.rows.insert(i.unwrap_or_else(|i| i), row);
            }
        }
        if bulk {
            self.rows.sort_unstable_by(|a, b| order(a, b));
        }
    }

    fn retain(&mut self, mut keep: impl FnMut(&[u8]) -> bool) {
        self.at.retain(|key, _| keep(key));
        self.rows.retain(|r| self.at.contains_key(&r.key));
    }

    fn clear(&mut self) {
        (self.rows, self.at, self.changed) = Default::default();
    }
}

impl Tracker {
    pub(crate) fn subscribe(&mut self, alive: &Arc<()>, pause: PauseHandle) -> u64 {
        self.subscribers.retain(|s| s.0.strong_count() > 0);
        self.subscribers.push((Arc::downgrade(alive), pause));
        self.last_event
    }

    /// Whether the hooks of `alive` are the ones that count.
    pub(crate) fn leads(&self, alive: &Arc<()>) -> bool {
        self.subscribers
            .iter()
            .find(|s| s.0.strong_count() > 0 && !s.1.paused())
            .is_some_and(|s| s.0.as_ptr() == Arc::as_ptr(alive))
    }

    pub(crate) fn emit(&mut self, kind: Kind, args: &[i32]) {
        let mut event = Event {
            kind,
            args: [0; 6],
            len: args.len().min(6),
        };
        event.args[..event.len].copy_from_slice(&args[..event.len]);
        if self.events.len() >= MAX_EVENTS {
            self.events.pop_front();
        }
        self.last_event += 1;
        self.events.push_back((self.last_event, event));
    }

    /// The first event after `seen`.
    pub(crate) fn next_event(&self, seen: u64) -> Option<(u64, Event)> {
        if seen >= self.last_event {
            return None;
        }
        self.events.iter().find(|e| e.0 > seen).copied()
    }

    /// What `slot` holds now, when its player is still `userid`.
    pub(crate) fn player(&self, slot: u16, userid: i32) -> Option<&Player> {
        let p = self.players.get(usize::from(slot))?;
        (p.userid == userid && userid > 0).then_some(p)
    }

    /// The numbers of `who`, empty for a player who took the slot over.
    pub(crate) fn player_mut(&mut self, slot: u16, userid: i32) -> Option<&mut Player> {
        let at = usize::from(slot);
        if at == 0 || at >= PLAYERS || userid <= 0 {
            return None;
        }
        if self.players.len() <= at {
            self.players.resize_with(at + 1, Player::default);
        }
        if self.players[at].userid != userid {
            // Only another player's leftovers: a first record must not take what was just
            // counted against this slot.
            if self.players[at].userid != 0 {
                self.forget(slot);
            }
            self.players[at] = Player::new(userid);
        }
        Some(&mut self.players[at])
    }

    /// The player of `slot` is gone: what others have against the slot starts over.
    pub(crate) fn forget(&mut self, slot: u16) {
        let at = usize::from(slot);
        for p in &mut self.players {
            for table in [&mut p.victims, &mut p.attackers] {
                if let Some(pair) = table.get_mut(at) {
                    *pair = Pair::default();
                }
            }
        }
        if let Some(p) = self.players.get_mut(at) {
            *p = Player::default();
        }
    }

    pub(crate) fn slots(&self) -> impl Iterator<Item = (u16, i32)> + '_ {
        let used = self.players.iter().enumerate().filter(|p| p.1.userid > 0);
        used.map(|(slot, p)| (slot as u16, p.userid))
    }

    fn counted(&self, a: Who, b: Who) -> bool {
        self.options.bots || (!a.bot && !b.bot)
    }

    pub(crate) fn team_attack(a: Who, v: Who, free_for_all: bool) -> bool {
        !free_for_all && a.slot != v.slot && a.team == v.team && matches!(a.team, 1 | 2)
    }

    pub(crate) fn shot(&mut self, who: Who, weapon: u8) {
        if !self.counted(who, who) {
            return;
        }
        if let Some(p) = self.player_mut(who.slot, who.userid) {
            let mut one = Counts::default();
            one.bump(SHOTS, 1);
            p.add(weapon, &one);
            p.victims[0].counts.add(&one);
        }
    }

    /// `attacker` took `damage` health off `victim` with one hit.
    pub(crate) fn hit(&mut self, attacker: Who, victim: Who, weapon: u8, damage: u32, part: u8) {
        if attacker.slot == victim.slot || !self.counted(attacker, victim) {
            return;
        }
        let mut one = Counts::default();
        one.bump(HITS, 1);
        one.bump(DAMAGE, damage);
        one.bump(BODY + usize::from(part).min(PARTS - 1), 1);
        if let Some(p) = self.player_mut(attacker.slot, attacker.userid) {
            p.add(weapon, &one);
            for i in [0, usize::from(victim.slot)] {
                if let Some(pair) = p.victims.get_mut(i) {
                    pair.counts.add(&one);
                }
            }
        }
        if let Some(p) = self.player_mut(victim.slot, victim.userid) {
            for i in [0, usize::from(attacker.slot)] {
                if let Some(pair) = p.attackers.get_mut(i) {
                    pair.counts.add(&one);
                }
            }
        }
    }

    /// `victim` died, once per life. A suicide has `attacker == victim`.
    pub(crate) fn death(
        &mut self,
        attacker: Who,
        victim: Who,
        (weapon, held): (u8, u8),
        headshot: bool,
        team: bool,
    ) {
        if !self.counted(attacker, victim) {
            return;
        }
        let Some(v) = self.player_mut(victim.slot, victim.userid) else {
            return;
        };
        if std::mem::replace(&mut v.dead, true) {
            return;
        }
        let suicide = attacker.slot == victim.slot;
        let mut died = Counts::default();
        died.bump(DEATHS, 1);
        v.add(if suicide { 0 } else { held }, &died);
        if suicide {
            return;
        }
        let mut kill = Counts::default();
        kill.bump(KILLS, 1);
        kill.bump(HEADSHOTS, headshot.into());
        kill.bump(TEAM_KILLS, team.into());
        let mut against = Counts::default();
        against.bump(HEADSHOTS, headshot.into());
        against.bump(TEAM_KILLS, team.into());
        for i in [0, usize::from(attacker.slot)] {
            if let Some(pair) = v.attackers.get_mut(i) {
                pair.counts.add(&kill);
                pair.weapon = weapon;
            }
        }
        if let Some(a) = self.player_mut(attacker.slot, attacker.userid) {
            a.add(weapon, &kill);
            for i in [0, usize::from(victim.slot)] {
                if let Some(pair) = a.victims.get_mut(i) {
                    pair.counts.add(&died);
                    pair.counts.add(&against);
                    pair.weapon = weapon;
                }
            }
        }
    }

    /// A plant, a defusal or an explosion of `who`.
    pub(crate) fn objective(&mut self, who: Who, field: usize) {
        if !self.counted(who, who) {
            return;
        }
        if let Some(p) = self.player_mut(who.slot, who.userid) {
            let mut one = Counts::default();
            one.bump(field, 1);
            p.add(0, &one);
        }
    }

    pub(crate) fn thrown(&mut self, grenade: Grenade) {
        self.grenades.retain(|g| g.ent != grenade.ent);
        if self.grenades.len() >= MAX_GRENADES {
            self.grenades.remove(0);
        }
        self.grenades.push(grenade);
    }

    pub(crate) fn new_round(&mut self) {
        for p in &mut self.players {
            p.round.fill(Counts::default());
            p.victims.fill(Pair::default());
            p.attackers.fill(Pair::default());
        }
        self.grenades.clear();
        self.frames.clear();
        (self.planter, self.defuser, self.bomb) = (None, None, false);
    }

    pub(crate) fn new_life(&mut self, slot: u16) {
        if let Some(p) = self.players.get_mut(usize::from(slot)) {
            p.life = Counts::default();
            p.dead = false;
        }
    }

    /// Everything but the saved records and the script's weapons starts over.
    pub(crate) fn new_map(&mut self) {
        self.new_round();
        self.players.clear();
        self.traced = Default::default();
    }

    /// Clears what a script reads of one player, not the saved record.
    pub(crate) fn reset(&mut self, slot: u16, userid: i32) {
        if let Some(p) = self.player_mut(slot, userid) {
            let (pending, key, dead) = (p.pending, p.key.take(), p.dead);
            *p = Player::new(userid);
            (p.pending, p.key, p.dead) = (pending, key, dead);
        }
    }

    /// Adds what is pending of `slot` to the record `key`. False when the store is full.
    pub(crate) fn save(&mut self, slot: u16, key: Vec<u8>, name: &str) -> bool {
        let max = self.options.max_entries;
        let Some((store, stores)) = &self.ranks else {
            return true;
        };
        let Some(p) = self.players.get_mut(usize::from(slot)) else {
            return true;
        };
        if p.pending.empty() {
            return true;
        }
        let old = store.get(&key);
        let mut counts = old
            .as_ref()
            .and_then(|e| decode(&e.value))
            .map_or_else(Counts::default, |(c, _)| c);
        counts.add(&p.pending);
        let mut changed = if old.is_none() {
            make_room(store, max)
        } else {
            Vec::new()
        };
        let entry = Entry {
            time: store::now(),
            kind: b's',
            value: encode(&counts, name).into(),
        };
        p.pending = Counts::default();
        p.key = Some(key.clone());
        let saved = store.set(&key, entry).is_ok();
        stores.changed();
        changed.push(key);
        self.each_board(|board| changed.iter().for_each(|k| board.mark(k.clone())));
        saved
    }

    fn each_board(&mut self, mut tell: impl FnMut(&mut Board)) {
        self.boards.retain(|b| {
            let Some(board) = b.upgrade() else {
                return false;
            };
            tell(&mut lock(&board));
            true
        });
    }

    /// Keeps `board` up to date from now on. Every saved record is new to it.
    pub(crate) fn watch(&mut self, board: &Arc<Mutex<Board>>) {
        let mut b = lock(board);
        b.clear();
        if let Some((store, _)) = &self.ranks {
            store.entries().into_iter().for_each(|(key, _)| b.mark(key));
        }
        drop(b);
        let new = Arc::downgrade(board);
        self.boards
            .retain(|old| old.strong_count() > 0 && !old.ptr_eq(&new));
        self.boards.push(new);
    }

    /// Removes records that were not played for `keep_days`.
    pub(crate) fn prune(&mut self) {
        let (Some((store, stores)), days @ 1..) = (&self.ranks, self.options.keep_days) else {
            return;
        };
        if store.prune(i64::from(days) * 86_400) == 0 {
            return;
        }
        stores.changed();
        let store = Arc::clone(store);
        self.each_board(|board| board.retain(|key| store.get(key).is_some()));
    }

    /// How many records are saved.
    pub(crate) fn count(&self) -> usize {
        self.ranks.as_ref().map_or(0, |(store, _)| store.len())
    }

    pub(crate) fn record(&self, key: &[u8]) -> Option<Arc<[u8]>> {
        self.ranks.as_ref()?.0.get(key).map(|e| e.value)
    }

    pub(crate) fn clear_records(&mut self) {
        if let Some((store, stores)) = &self.ranks {
            for (key, _) in store.entries() {
                store.remove(&key);
            }
            stores.changed();
        }
        self.each_board(Board::clear);
        for p in &mut self.players {
            p.pending = Counts::default();
        }
    }
}

/// Drops the records that were not played for the longest, so one more fits in `max`.
fn make_room(store: &Store, max: usize) -> Vec<Vec<u8>> {
    let mut gone = Vec::new();
    while store.len() >= max.max(1) {
        let Some(oldest) = store.oldest() else {
            break;
        };
        store.remove(&oldest);
        gone.push(oldest);
    }
    gone
}

pub(crate) fn shared_lock(tracker: &Shared) -> crate::hub::Held<'_, Tracker> {
    lock(tracker)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn who(slot: u16, team: u8) -> Who {
        Who {
            slot,
            userid: i32::from(slot) + 100,
            bot: false,
            team,
        }
    }

    fn of(t: &Tracker, w: Who) -> &Player {
        t.player(w.slot, w.userid).expect("counted")
    }

    #[test]
    fn s1_a_hit_and_a_kill_are_counted_once_in_every_scope() {
        let mut t = Tracker::default();
        let (a, v) = (who(1, 1), who(2, 2));
        t.shot(a, 28);
        t.hit(a, v, 28, 100, HEAD);
        t.death(a, v, (28, 16), true, false);
        t.death(a, v, (28, 16), true, false);
        let p = of(&t, a);
        for c in [p.life, p.round(0), p.round(28), p.map(28), p.pending] {
            assert_eq!((c.0[SHOTS], c.0[HITS], c.0[DAMAGE]), (1, 1, 100));
            assert_eq!((c.0[KILLS], c.0[HEADSHOTS], c.0[BODY + 1]), (1, 1, 1));
        }
        assert_eq!(p.victims[2].counts.0[DEATHS], 1);
        // Counted against a player who had not been seen before.
        assert_eq!(p.victims[2].counts.0[DAMAGE], 100);
        assert_eq!(p.victims[0].counts.0[SHOTS], 1);
        let p = of(&t, v);
        assert_eq!((p.round(16).0[DEATHS], p.life.0[DEATHS]), (1, 1));
        assert_eq!(p.attackers[1].counts.0[KILLS], 1);
        assert_eq!(
            (p.attackers[0].counts.0[DAMAGE], p.attackers[1].weapon),
            (100, 28)
        );
        t.new_round();
        assert!(of(&t, a).round(0).empty());
        assert_eq!(of(&t, a).map(0).0[KILLS], 1);
    }

    #[test]
    fn s1_team_kills_suicides_and_a_reused_slot() {
        let mut t = Tracker::default();
        let (a, v) = (who(1, 1), who(2, 1));
        assert!(Tracker::team_attack(a, v, false));
        assert!(!Tracker::team_attack(a, v, true));
        t.death(a, v, (29, 29), false, true);
        assert_eq!(of(&t, a).life.0[TEAM_KILLS], 1);
        assert_eq!(of(&t, a).life.score(), 0.0);
        // Suicide: a death, no kill and no hit.
        t.hit(a, a, 4, 40, 0);
        t.death(a, a, (4, 4), false, false);
        assert_eq!((of(&t, a).life.0[DEATHS], of(&t, a).life.0[HITS]), (1, 0));
        // Another player in slot 1 starts from nothing.
        let next = Who { userid: 900, ..a };
        t.shot(next, 17);
        assert_eq!(t.player(1, a.userid).map(|p| p.life.0[SHOTS]), None);
        assert_eq!(of(&t, next).map(0).0[KILLS], 0);
        assert!(of(&t, v).attackers[1].counts.empty());
    }

    #[test]
    fn s1_bots_are_left_out_until_the_owner_counts_them() {
        let mut t = Tracker::default();
        let (a, mut v) = (who(1, 1), who(2, 2));
        v.bot = true;
        t.hit(a, v, 17, 20, 2);
        t.death(a, v, (17, 17), false, false);
        assert!(t.player(1, a.userid).is_none());
        t.options.bots = true;
        t.hit(a, v, 17, 20, 2);
        assert_eq!(of(&t, a).life.0[HITS], 1);
    }

    #[test]
    fn s2_a_record_reads_back() {
        let mut c = Counts::default();
        c.bump(KILLS, 3);
        c.bump(BODY + 7, 9);
        let value = encode(&c, "Zoë");
        assert_eq!(decode(&value), Some((c, "Zoë".as_bytes())));
        assert_eq!(decode(b"short"), None);
    }

    #[test]
    fn s2_the_ranking_keeps_its_order_as_records_change() {
        let row = |i: u32, score: u32| {
            let key = format!("n:{i:03}").into_bytes();
            let row = Row {
                key: key.clone(),
                score: score.into(),
                counts: Counts::default(),
                name: Vec::new(),
            };
            (key, Some(row))
        };
        let names = |board: &Board| -> Vec<Vec<u8>> {
            board.rows().iter().map(|r| r.key.clone()).collect()
        };
        let mut board = Board::default();
        // All at once, then one by one, then many again: always the order of a full sort.
        let mut scores: Vec<u32> = (0..200).map(|i| (i * 37) % 101).collect();
        board.put((0..200).map(|i| row(i, scores[i as usize])).collect());
        let check = |board: &Board, scores: &[u32]| {
            let mut want: Vec<u32> = (0..200).filter(|&i| scores[i as usize] != 999).collect();
            want.sort_by_key(|&i| (u32::MAX - scores[i as usize], i));
            let want: Vec<Vec<u8>> = want.iter().map(|&i| row(i, 0).0).collect();
            assert_eq!(names(board), want);
            for (at, key) in want.iter().enumerate() {
                assert_eq!(board.place(key), Some(at));
            }
        };
        check(&board, &scores);
        scores[7] = 500;
        scores[150] = 0;
        board.put(vec![row(7, 500), row(150, 0)]);
        check(&board, &scores);
        // A record that is gone.
        scores[7] = 999;
        board.put(vec![(row(7, 0).0, None)]);
        check(&board, &scores);
        for i in 10..100 {
            scores[i as usize] = 300 + i;
        }
        board.put((10..100).map(|i| row(i, 300 + i)).collect());
        check(&board, &scores);
    }
}
