//! What each bot knows about the round (CSGameState), which is not always what is true: a Terrorist
//! believes in a hostage until it sees that it is gone.

use std::collections::BTreeMap;

use gs_hooks::surface::EngineApi;
use gs_hooks::CombatHooks;
use gs_nav::{shortest_path_cost, AreaId, Vec3};

use super::host::World;
use super::path::{is_visible, length_squared, sub};
use super::senses::Senses;
use super::util::echo;
use super::zones::{Level, MapKnowledge, MAX_ZONES};
use super::BotManager;
use crate::consts::DEAD_DEAD;
use crate::hostage::Hostage;

/// MAX_HOSTAGES.
pub(super) const MAX_HOSTAGES: usize = 12;
/// HumanHeight.
const HUMAN_HEIGHT: f32 = 72.0;
/// TEAM CT of `Senses::team`.
const CT: i32 = 2;

/// BombState.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum BombState {
    #[default]
    Moving,
    Loose,
    Planted,
    Defused,
    Exploded,
}

/// HostageInfo: a hostage as the bot remembers it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct KnownHostage {
    entity: u16,
    known_pos: Vec3,
    /// The bot believes that the hostage is at `known_pos`.
    is_valid: bool,
    is_alive: bool,
}

/// What ValidateHostagePositions found out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HostageNews {
    None,
    /// Some hostage is not where it was.
    Gone,
    AllGone,
}

/// CSGameState.
///
/// It is not in `Bot`: the events reach each bot, also while the players are borrowed.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Knowledge {
    pub(super) is_round_over: bool,
    pub(super) bomb: BombState,
    /// m_bomberPos, once m_lastSawBomber runs.
    bomber: Option<Vec3>,
    /// m_looseBombPos, once m_lastSawLooseBomb runs.
    loose_bomb: Option<Vec3>,
    /// m_plantedBombPos, when m_isPlantedBombPosKnown.
    planted_bomb: Option<Vec3>,
    /// m_plantedBombsite. None is UNKNOWN.
    planted_site: Option<u8>,
    /// m_isBombsiteClear.
    is_clear: [bool; MAX_ZONES],
    /// m_bombsiteSearchOrder.
    order: [u8; MAX_ZONES],
    /// m_bombsiteCount.
    site_count: u8,
    /// m_bombsiteSearchIndex.
    next_site: u8,
    hostages: Vec<KnownHostage>,
    /// m_allHostagesRescued.
    are_all_rescued: bool,
    /// m_haveSomeHostagesBeenTaken.
    pub(super) were_some_taken: bool,
    /// m_validateInterval. None is a timer that never ran.
    next_validation: Option<f32>,
}

/// What every bot knows, by slot.
pub(super) type AllKnowledge = BTreeMap<u16, Knowledge>;

/// CBaseMonster::IsAlive, of a hostage.
pub(super) fn is_alive(eng: &dyn EngineApi, ent: u16) -> bool {
    (eng.ent(ent)).is_some_and(|v| v.deadflag != DEAD_DEAD)
}

/// [`is_alive`] as a listener of the question has it.
pub(super) fn asked_alive(hooks: &CombatHooks, eng: &mut dyn EngineApi, ent: u16) -> bool {
    let own = is_alive(eng, ent);
    crate::questions::is_alive(hooks, eng, ent, own)
}

/// Whom the hostage follows.
pub(super) fn leader_of(hostages: &BTreeMap<u16, Hostage>, ent: u16) -> Option<u16> {
    hostages.get(&ent)?.leader()
}

impl Knowledge {
    pub(super) fn reset(
        &mut self,
        hooks: &CombatHooks,
        eng: &mut dyn EngineApi,
        map: &MapKnowledge,
        hostages: &BTreeMap<u16, Hostage>,
    ) {
        let mut known = std::mem::take(&mut self.hostages);
        // CSGameState::InitializeHostageInfo
        known.clear();
        for &entity in hostages.keys() {
            if eng
                .ent(entity)
                .is_none_or(|v| v.classname != "hostage_entity")
            {
                continue;
            }
            if known.len() >= MAX_HOSTAGES {
                break;
            }
            if !asked_alive(hooks, eng, entity) {
                continue;
            }
            if let Some(known_pos) = eng.ent(entity).map(|v| v.origin) {
                known.push(KnownHostage {
                    entity,
                    known_pos,
                    is_valid: true,
                    is_alive: true,
                });
            }
        }
        *self = Knowledge {
            hostages: known,
            site_count: map.zones.len() as u8,
            next_validation: self.next_validation,
            ..Knowledge::default()
        };
        for (i, site) in self.order.iter_mut().enumerate() {
            *site = i as u8;
        }
        // shuffle the bombsite search order
        let count = map.zones.len();
        for i in 0..count {
            let other = eng.random_long(i as i32, count as i32 - 1);
            self.order.swap(i, other as usize);
        }
    }

    pub(super) fn update_loose_bomb(&mut self, pos: Vec3) {
        self.loose_bomb = Some(pos);
        self.bomb = BombState::Loose;
    }

    pub(super) fn update_bomber(&mut self, pos: Vec3) {
        self.bomber = Some(pos);
        self.bomb = BombState::Moving;
    }

    /// The part of BotChatterInterface::SpottedBomber, that is not chatter. Returns false to a bot
    /// that knew where the bomber was.
    pub(super) fn spot_bomber(&mut self, pos: Vec3) -> bool {
        let is_old_news = self.bomb == BombState::Moving
            && (self.bomber).is_some_and(|it| length_squared_between(pos, it) < 1000.0 * 1000.0);
        if !is_old_news {
            self.update_bomber(pos);
        }
        !is_old_news
    }

    /// The part of BotChatterInterface::TheyPickedUpTheBomb, that is not chatter: the bomb is no
    /// longer where the bot saw it. `me` is where the bot stands. Returns whether that is news.
    pub(super) fn miss_the_bomb(&mut self, me: Vec3) -> bool {
        let is_news = !self.is_round_over && self.bomb == BombState::Loose;
        if is_news {
            self.update_bomber(me);
        }
        is_news
    }

    pub(super) fn knows_loose_bomb(&self) -> bool {
        self.bomb == BombState::Loose && self.loose_bomb.is_some()
    }

    pub(super) fn knows_planted_bomb(&self) -> bool {
        self.bomb == BombState::Planted && self.planted_bomb.is_some()
    }

    pub(super) fn planted_site(&self) -> Option<u8> {
        self.planted_site
            .filter(|_| self.bomb == BombState::Planted)
    }

    pub(super) fn bomb_position(&self) -> Option<Vec3> {
        match self.bomb {
            BombState::Moving => self.bomber,
            BombState::Loose => self.loose_bomb.filter(|_| self.knows_loose_bomb()),
            BombState::Planted => self.planted_bomb,
            BombState::Defused | BombState::Exploded => None,
        }
    }

    /// Once every zone is clear, the bot was wrong and they all are to search again.
    pub(super) fn next_site_to_search(&mut self) -> u8 {
        if self.site_count == 0 {
            return 0;
        }
        loop {
            for i in self.next_site..self.site_count {
                let zone = self.order[usize::from(i)];
                if !self.is_site_clear(i32::from(zone)) {
                    self.next_site = i;
                    return zone;
                }
            }
            self.is_clear = [false; MAX_ZONES];
            self.next_site = 0;
        }
    }

    pub(super) fn update_planted_bomb(
        &mut self,
        eng: &mut dyn EngineApi,
        map: &MapKnowledge,
        pos: Vec3,
    ) {
        self.planted_site = map.closest_zone(pos).map(|zone| zone.index);
        if self.planted_site.is_none() {
            echo(eng, "ERROR: Bomb planted outside of a zone!\n");
        }
        self.planted_bomb = Some(pos);
        self.bomb = BombState::Planted;
    }

    /// A teammate said where the bomb is.
    pub(super) fn mark_site_as_planted(&mut self, zone: i32) {
        self.planted_site = u8::try_from(zone).ok();
        self.bomb = BombState::Planted;
    }

    pub(super) fn clear_site(&mut self, zone: i32) {
        if (0..i32::from(self.site_count)).contains(&zone) {
            self.is_clear[zone as usize] = true;
        }
    }

    pub(super) fn is_site_clear(&self, zone: i32) -> bool {
        (0..i32::from(self.site_count)).contains(&zone) && self.is_clear[zone as usize]
    }

    pub(super) fn are_all_being_rescued(
        &self,
        hooks: &CombatHooks,
        eng: &mut dyn EngineApi,
        hostages: &BTreeMap<u16, Hostage>,
        team: i32,
    ) -> bool {
        // if the hostages have all been rescued, they are not being rescued any longer
        if self.are_all_rescued {
            return false;
        }
        let mut are_all_dead = true;
        for it in &self.hostages {
            if team == CT {
                // CT's have perfect knowledge via their radar
                if asked_alive(hooks, eng, it.entity) {
                    if leader_of(hostages, it.entity).is_none() {
                        return false;
                    }
                    are_all_dead = false;
                }
            } else {
                if it.is_valid && it.is_alive {
                    return false;
                }
                if it.is_alive {
                    are_all_dead = false;
                }
            }
        }
        // if all of the remaining hostages are dead, they arent being rescued
        !are_all_dead
    }

    /// They have all been rescued or are dead.
    pub(super) fn are_all_gone(
        &self,
        hooks: &CombatHooks,
        eng: &mut dyn EngineApi,
        team: i32,
    ) -> bool {
        self.are_all_rescued
            || !self.hostages.iter().any(|it| match team {
                // CT's have perfect knowledge via their radar
                CT => asked_alive(hooks, eng, it.entity),
                _ => it.is_valid && it.is_alive,
            })
    }

    /// All hostages have been rescued.
    pub(super) fn rescue_all(&mut self) {
        self.are_all_rescued = true;
    }
}

impl BotManager {
    /// What the bot `ent` knows.
    pub(super) fn knowledge(&self, ent: u16) -> Option<&Knowledge> {
        self.knowledge.get(&ent)
    }
}

/// A free and live hostage and where it is, or where a Terrorist believes it is.
fn free_hostage(world: &mut World<'_>, team: i32, it: &KnownHostage) -> Option<(u16, Vec3)> {
    if team != CT {
        return it.is_valid.then_some((it.entity, it.known_pos));
    }
    let is_free = asked_alive(world.actors.hooks, world.eng, it.entity)
        && leader_of(&world.state.hostages, it.entity).is_none();
    is_free.then_some((it.entity, world.eng.ent(it.entity)?.origin))
}

/// The hostages that `ent` knows of, without holding on to the world.
fn known_hostages(world: &World<'_>, ent: u16) -> ([Option<KnownHostage>; MAX_HOSTAGES], usize) {
    let mut known = [None; MAX_HOSTAGES];
    let list = world.state.bots.knowledge(ent).map(|it| &it.hostages[..]);
    let list = list.unwrap_or_default();
    for (to, from) in known.iter_mut().zip(list) {
        *to = Some(*from);
    }
    (known, list.len().min(MAX_HOSTAGES))
}

/// The closest one by the way there. For a Counter-Terrorist this is the truth, for a Terrorist
/// what it remembers.
pub(super) fn nearest_free_hostage(
    world: &mut World<'_>,
    (ent, senses): (u16, &Senses),
    start: AreaId,
) -> Option<u16> {
    let (mut close, mut close_distance) = (None, 9_999_999_999.9_f32);
    for it in known_hostages(world, ent).0.iter().flatten() {
        let Some((hostage, pos)) = free_hostage(world, senses.team, it) else {
            continue;
        };
        let bots = &mut world.state.bots;
        let level = &mut Level::of(world.eng, &bots.phrases);
        let MapKnowledge { nav, search, .. } = &mut bots.map;
        let Some(area) = nav.nearest_area(pos, false, level) else {
            continue;
        };
        let cost = &mut |area, from: Option<gs_nav::From>| shortest_path_cost(nav, area, from);
        // The original keeps the distance in a register and the closest one in memory, so a tie
        // goes to the later hostage when the stored distance was rounded up.
        let distance = search.travel_distance(nav, start, area, cost);
        if distance >= 0.0 && distance < f64::from(close_distance) {
            (close, close_distance) = (Some(hostage), distance as f32);
        }
    }
    close
}

pub(super) fn random_free_hostage(
    world: &mut World<'_>,
    (ent, senses): (u16, &Senses),
) -> Option<Vec3> {
    let (known, _) = known_hostages(world, ent);
    let mut free = [[0.0; 3]; MAX_HOSTAGES];
    let mut count = 0;
    for it in known.iter().flatten() {
        if let Some((_, pos)) = free_hostage(world, senses.team, it) {
            free[count] = pos;
            count += 1;
        }
    }
    let last = count.checked_sub(1)?;
    let pick = world.eng.random_long(0, last as i32);
    free.get(pick as usize).copied()
}

pub(super) fn nearest_visible_hostage(
    world: &mut World<'_>,
    (ent, senses): (u16, &Senses),
) -> Option<(u16, Vec3)> {
    let (mut close, mut close_range_sq) = (None, 999_999_999.9_f32);
    for it in known_hostages(world, ent).0.iter().flatten() {
        // if the hostage is dead or rescued, its not free
        let Some((hostage, origin)) = free_hostage(world, CT, it) else {
            continue;
        };
        let pos = [origin[0], origin[1], origin[2] + HUMAN_HEIGHT * 0.75];
        let range_sq = length_squared_between(pos, [senses.x, senses.y, senses.z]);
        if range_sq < f64::from(close_range_sq)
            && is_visible(
                world.eng,
                &world.state.bots.smokes,
                (ent, senses),
                pos,
                false,
            )
        {
            (close, close_range_sq) = (Some((hostage, origin)), range_sq as f32);
        }
    }
    close
}

/// `(a - b).LengthSquared()`: the difference is a Vector, the rest is not rounded.
pub(super) fn length_squared_between(a: Vec3, b: Vec3) -> f64 {
    length_squared(sub(a, b))
}

/// A Terrorist looks whether the hostages are where it believes them to be.
pub(super) fn validate_hostages(
    world: &mut World<'_>,
    (ent, senses): (u16, &Senses),
) -> HostageNews {
    const INTERVAL: f32 = 0.5;
    const TOLERANCE: f64 = 50.0;
    let Some(knows) = world.state.bots.knowledge.get_mut(&ent) else {
        return HostageNews::None;
    };
    if knows
        .next_validation
        .is_some_and(|ends| senses.time <= ends)
    {
        return HostageNews::None;
    }
    knows.next_validation = Some(senses.time + INTERVAL);
    let (mut known, count) = known_hostages(world, ent);
    let was_valid = known.iter().flatten().any(|it| it.is_valid);
    let mut is_gone = false;
    for it in known.iter_mut().flatten() {
        let Some(origin) = world.eng.ent(it.entity).map(|v| v.origin) else {
            continue;
        };
        let is_followed = leader_of(&world.state.hostages, it.entity).is_some();
        // if we can see a hostage, update our knowledge of it
        if is_visible(
            world.eng,
            &world.state.bots.smokes,
            (ent, senses),
            origin,
            true,
        ) {
            let alive = asked_alive(world.actors.hooks, world.eng, it.entity);
            it.is_alive &= alive;
            // if hostage is being escorted by a CT, we don't "see" it, we see the CT
            it.is_valid = alive && !is_followed;
            if it.is_valid {
                it.known_pos = origin;
            }
            continue;
        }
        // check line of sight to where we think this hostage is, to see if we noticed that is
        // has moved
        if !it.is_valid
            || !is_visible(
                world.eng,
                &world.state.bots.smokes,
                (ent, senses),
                it.known_pos,
                true,
            )
        {
            continue;
        }
        if !asked_alive(world.actors.hooks, world.eng, it.entity) {
            (it.is_alive, it.is_valid) = (false, false);
        } else if is_followed
            || length_squared_between(origin, it.known_pos) > TOLERANCE * TOLERANCE
        {
            // discovered that hostage has been taken or moved
            is_gone = true;
            it.is_valid = false;
        }
    }
    let is_valid = known.iter().flatten().any(|it| it.is_valid);
    if let Some(knows) = world.state.bots.knowledge.get_mut(&ent) {
        for (to, from) in knows.hostages[..count]
            .iter_mut()
            .zip(known.iter().flatten())
        {
            *to = *from;
        }
    }
    match (was_valid && !is_valid, is_gone) {
        (true, _) => HostageNews::AllGone,
        (false, true) => HostageNews::Gone,
        (false, false) => HostageNews::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::double::Double;

    #[test]
    fn a_dead_hostage_is_not_alive_to_the_bot_game_state() {
        let mut eng = Double::new(2);
        eng.ent_mut(1).expect("the hostage").deadflag = DEAD_DEAD;

        assert!(!is_alive(&eng, 1));
    }
}
