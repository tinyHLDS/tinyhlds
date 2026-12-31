//! The body of a bot: what it keeps between frames, how it spawns, how it changes weapons,
//! and the command it sends each thirtieth of a second.
//!
//! The decisions come from the mind (`mind.rs`). A bot without one stands still.

use crate::weapons::info::Registry;
use std::collections::BTreeMap;
use std::sync::Arc;

use gs_hooks::surface::{CvarRef, EngineApi, PlayerCmd};
use gs_nav::NavPath;

use super::learn;
use super::mind::{self, Call};
use super::path::{ApproachPoints, CheckedSpots};
use super::profile::{BotProfile, FULL_THINK_INTERVAL};
use super::senses::Body;
use super::sight::{Vision, MAX_CLIENTS};
use super::voice::{self, Line, Unsaid};
use super::{util, BotManager};
use crate::actors::Actors;
use crate::consts::IN_DUCK;
use crate::entity::GameState;
use crate::hostage::Hostage;
use crate::multiplay::{is_dormant, Rules};
use crate::player::{Player, FL_CLIENT, FL_FAKECLIENT, FL_FROZEN};
use crate::weapons::alias::{weapon_class, WeaponClass, WEAPON_SHIELDGUN};
use crate::weapons::base::{Weapon, ITEM_FLAG_NOFIREUNDERWATER};
use crate::weapons::{select, WeaponId};

/// g_flBotCommandInterval: a bot sends 30 commands a second.
const COMMAND_INTERVAL: f32 = 1.0 / 30.0;
/// minEquipInterval.
const MIN_EQUIP_INTERVAL: f64 = 5.0;

/// PRIMARY_WEAPON_SLOT, PISTOL_SLOT and KNIFE_SLOT.
const PRIMARY_SLOT: usize = 1;
const PISTOL_SLOT: usize = 2;
const KNIFE_SLOT: usize = 3;
/// GRENADE_SLOT.
pub(super) const GRENADE_SLOT: usize = 4;

/// MoraleType.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Morale {
    Terrible,
    Bad,
    Negative,
    Neutral,
    Positive,
    Good,
    Excellent,
}

impl Morale {
    const ALL: [Morale; 7] = [
        Morale::Terrible,
        Morale::Bad,
        Morale::Negative,
        Morale::Neutral,
        Morale::Positive,
        Morale::Good,
        Morale::Excellent,
    ];
}

/// The part of CCSBot that a player has on top of a human's.
#[derive(Clone, Debug, PartialEq)]
pub struct Bot {
    pub profile: Arc<BotProfile>,
    /// m_id: 1 for the first bot of the process, then counting up.
    pub id: u32,
    /// m_combatRange.
    pub combat_range: f32,
    /// m_safeTime: how long after the start of a round the bot feels safe.
    pub safe_time: f32,
    /// m_morale. `BotManager::morale` is what the bot acts on.
    pub morale: Morale,
    died_last_round: bool,
    /// m_equipTimer. None is a timer that never ran.
    equip_timer: Option<f32>,
    next_think: f32,
    next_full_think: f32,
    previous_command_time: f32,
    /// What the mind moves.
    pub(super) body: Body,
    /// m_voiceFeedbackStartTimestamp and m_voiceFeedbackEndTimestamp: when the bot speaks. The
    /// end is 0 while it is silent.
    pub(super) voice_start: f32,
    pub(super) voice_end: f32,
    /// m_path.
    pub(super) path: NavPath,
    /// m_checkedHidingSpot.
    pub(super) checked: CheckedSpots,
    /// m_approachPoint: from where somebody can come to the area the bot is in.
    pub(super) approach: ApproachPoints,
    pub(super) vision: Vision,
}

impl Bot {
    /// The bot of a client that just connected. The draws are those of the original: the pitch of
    /// the voice (BotChatterInterface), the combat range, and the order of the bomb sites.
    pub(super) fn new(
        hooks: &gs_hooks::CombatHooks,
        manager: &mut BotManager,
        hostages: &BTreeMap<u16, Hostage>,
        eng: &mut dyn EngineApi,
        ent: u16,
        profile: Arc<BotProfile>,
        name: &str,
    ) -> Bot {
        let id = manager.take_id();
        manager.draw_chatter_pitch(eng);
        let mut bot = Bot {
            id,
            combat_range: eng.random_float(325.0, 425.0) as f32,
            safe_time: (15.0 + 5.0 * f64::from(profile.aggression)) as f32,
            profile,
            // starting a new round makes everyone a little happy
            morale: Morale::Positive,
            died_last_round: false,
            equip_timer: None,
            next_think: 0.0,
            next_full_think: 0.0,
            previous_command_time: 0.0,
            body: Body::default(),
            voice_start: 0.0,
            voice_end: 0.0,
            path: NavPath::default(),
            checked: CheckedSpots::default(),
            approach: ApproachPoints::default(),
            vision: Vision::default(),
        };
        bot.reset_values(hooks, manager, hostages, eng, (ent, name));
        // Idle() at the end of ResetValues: the first state leaves none behind.
        print_if_watched(eng, name, "SetState: NULL -> Idle\n");
        bot
    }

    /// What the decisions keep is `Mind:reset` in `lua/bots/mind.lua`.
    fn reset_values(
        &mut self,
        hooks: &gs_hooks::CombatHooks,
        manager: &mut BotManager,
        hostages: &BTreeMap<u16, Hostage>,
        eng: &mut dyn EngineApi,
        (ent, name): (u16, &str),
    ) {
        let BotManager { knowledge, map, .. } = manager;
        knowledge
            .entry(ent)
            .or_default()
            .reset(hooks, eng, map, hostages);
        self.equip_timer = None;
        self.checked.clear();
        self.approach.clear();
        self.vision.clear();
        self.body.crouching = false;
        self.body.running = true;
        // A bot that died is less sure of itself. One that lived is not (a round won or lost
        // changes the morale elsewhere).
        if self.died_last_round {
            self.decrease_morale();
        }
        self.died_last_round = false;
        self.stop_attacking(eng, name);
    }

    /// CCSBot::StopAttacking with AttackState::OnExit, for ResetValues, which calls it whether the
    /// bot attacks or not. `Mind:reset` undoes the rest of a fight, and `Mind:stop_attacking` in
    /// `lua/bots/attack.lua` is the one in a round.
    fn stop_attacking(&mut self, eng: &mut dyn EngineApi, name: &str) {
        print_if_watched(eng, name, "ATTACK END\n");
        print_if_watched(eng, name, "AttackState:OnExit()\n");
        // resume our original posture
        if !self.body.pop_posture() {
            print_if_watched(eng, name, "PopPostureContext() underflow error!\n");
        }
    }

    pub fn increase_morale(&mut self) {
        let next = Morale::ALL.get(self.morale as usize + 1);
        self.morale = next.copied().unwrap_or(self.morale);
    }

    pub fn decrease_morale(&mut self) {
        let below = (self.morale as usize).checked_sub(1);
        self.morale = below.map_or(self.morale, |i| Morale::ALL[i]);
    }

    /// An enemy came sooner than the bot thought possible, so it is not safe since a while.
    pub(super) fn adjust_safe_time(&mut self, round_time: f64) {
        if f64::from(self.safe_time) > round_time {
            self.safe_time = (round_time - 2.0) as f32;
        }
    }

    /// The player `ent` left the server: an EHANDLE of it is null from now on. The attacker and
    /// the bomber are never anything but players.
    pub(crate) fn forget(&mut self, ent: u16) {
        self.vision.forget(ent);
        for player in [
            &mut self.body.enemy,
            &mut self.body.bomber,
            &mut self.body.attacker,
            &mut self.body.chased,
        ] {
            if *player == i32::from(ent) {
                *player = 0;
            }
        }
    }

    /// How long the command lasts: the time since the last one, at most 255 ms.
    fn throttled_msec(&self, now: f32) -> u8 {
        let passed = f64::from(now) - f64::from(self.previous_command_time);
        ((passed * 1000.0) as i32).min(255) as u8
    }
}

/// A dedicated server has no local player, so only `bot_debug` 2 and 4 print.
pub(super) fn print_if_watched(eng: &mut dyn EngineApi, name: &str, text: &str) {
    if watches_bots(eng) {
        eng.server_print(&format!("{name}: "));
        eng.server_print(text);
    }
}

pub(super) fn watches_bots(eng: &dyn EngineApi) -> bool {
    matches!(eng.cvar_get_float(CvarRef::Name("bot_debug")), 2.0 | 4.0)
}

impl BotManager {
    /// The id of a new bot (CBot::CBot), which is never 0.
    fn take_id(&mut self) -> u32 {
        self.last_id = self.last_id.checked_add(1).unwrap_or(1);
        self.last_id
    }

    pub fn morale(&self, eng: &dyn EngineApi, bot: &Bot) -> Morale {
        if self.cvar(eng, |c| c.excellent_morale) != 0.0 {
            return Morale::Excellent;
        }
        bot.morale
    }

    /// Nothing reads m_pitch: the voice has the pitch of the profile.
    fn draw_chatter_pitch(&mut self, eng: &mut dyn EngineApi) {
        let (low, high) = match self.next_pitch {
            0 => (105, 110),
            1 => (95, 105),
            _ => (85, 95),
        };
        self.next_pitch = (self.next_pitch + 1) % 3;
        eng.random_long(low, high);
    }
}

/// What a bot does after the spawn of every player. A new Body runs, stands, has no posture, no
/// jump and no command (ResetCommand). CCSBot::SpawnBot follows, and the mind goes to Idle and then
/// to buying.
pub(crate) fn spawn(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let GameState { bots, hostages, .. } = state;
    let Some(player) = actors.players.get_mut(&ent) else {
        return;
    };
    let Some(bot) = &mut player.bot else {
        return;
    };
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.flags |= FL_CLIENT | FL_FAKECLIENT;
        v.nextthink = -1.0;
    }
    // A round spawns all bots in one frame, and they would go on to think in the same frames. At
    // a high rate that is too much for one, so each slot starts a little later than the last.
    let delay = if eng.is_high_rate() {
        f32::from(ent - 1) / MAX_CLIENTS as f32
    } else {
        0.0
    };
    bot.next_think = now + COMMAND_INTERVAL * (1.0 + delay);
    bot.next_full_think = now + FULL_THINK_INTERVAL;
    bot.previous_command_time = now;
    bot.body = Body::default();

    // SpawnBot
    bots.load_map(eng);
    bot.reset_values(actors.hooks, bots, hostages, eng, (ent, &player.netname));
    bots.stop_rogue(ent);
    bots.learn_if_unmapped(eng, actors.ids, ent);
    mind::call(state, actors, eng, ent, Call::Spawn);
}

/// CCSBot::BotTouch, which the mind does: the bot ran into `other`.
pub(crate) fn touch(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    other: u16,
) {
    if actors.players.get(&ent).is_some_and(|p| p.bot.is_some()) {
        mind::call(state, actors, eng, ent, Call::Touch(other));
    }
}

/// What a bot does before the death of every player.
pub(crate) fn killed(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    attacker: u16,
) {
    let Some(player) = actors.players.get(&ent).filter(|p| p.bot.is_some()) else {
        return;
    };
    if watches_bots(eng) {
        let attacker = eng.ent(attacker).map_or("", |v| v.netname.as_str());
        let text = format!("Killed( attacker = {attacker} )\n");
        print_if_watched(eng, &player.netname, &text);
    }
    mind::call(state, actors, eng, ent, Call::Killed);
    let bots = &mut state.bots;
    let Some(player) = actors.players.get(&ent) else {
        return;
    };
    let Some(bot) = &player.bot else {
        return;
    };
    // The danger where it died: IncreaseDangerNearby(m_iTeam - 1, 1.0f, m_lastKnownArea,
    // &pev->origin, 500.0f). The original does nothing without a last known area.
    let team = match player.team {
        Some(crate::player::Team::Terrorist) => Some(0),
        Some(crate::player::Team::CounterTerrorist) => Some(1),
        _ => None,
    };
    let start = gs_nav::AreaId::from_number(bot.body.last_known_area as u32)
        .filter(|&id| bots.map.nav.get(id).is_some());
    if let (Some(team), Some(start), Some(origin)) = (team, start, eng.ent(ent).map(|v| v.origin)) {
        let now = eng.time();
        let map = &mut bots.map;
        map.danger.increase_nearby(
            &mut map.search,
            &map.nav,
            team,
            1.0,
            start,
            origin,
            500.0,
            now,
        );
    }
    voice::end_voice_feedback(eng, actors.ids, actors.players, ent);
}

/// What a bot does on top of CBasePlayer::Blind, which the caller has done. It draws whether it
/// says so, the way it moves while blind (RIGHT to DOWN, as RANDOM_LONG(1, NUM_RELATIVE_DIRECTIONS -
/// 1)) and whether it fires, and it feels no longer safe (AdjustSafeTime). `round_time` is
/// GetElapsedRoundTime.
pub(crate) fn blinded(
    bots: &mut BotManager,
    eng: &mut dyn EngineApi,
    (ent, player): (u16, &mut Player),
    round_time: f64,
) {
    if player.bot.is_none() {
        return;
    }
    print_if_watched(eng, &player.netname, "I'm blind!\n");
    if eng.random_float(0.0, 100.0) < f64::from(33.3_f32) {
        bots.unsaid
            .extend(Unsaid::new(eng, (ent, player), Line::Blinded));
    }
    let Some(bot) = &mut player.bot else {
        return;
    };
    bot.body.blind_move_dir = eng.random_long(1, 5);
    bot.body.blind_fire = (eng.random_float(0.0, 100.0) as f32) < 10.0;
    bot.adjust_safe_time(round_time);
}

/// What a bot does before CBasePlayer::TakeDamage, when the `inflictor` is a player.
pub(crate) fn take_damage(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    (victim, inflictor): (u16, u16),
) {
    // GetElapsedRoundTime
    let round_time = state.bots.elapsed_round_time(eng.time());
    if hurt(
        actors.hooks,
        &mut state.bots,
        eng,
        actors.players,
        (victim, inflictor),
        round_time,
    ) {
        mind::call(state, actors, eng, victim, Call::Hurt(inflictor));
    }
}

/// The bot complains about a hit of a human teammate, and notes the time and the safe time
/// (AdjustSafeTime) of one of a living enemy. Returns whether it is the first hit of this enemy
/// now: a shotgun blast is many.
pub(super) fn hurt(
    hooks: &gs_hooks::CombatHooks,
    bots: &mut BotManager,
    eng: &mut dyn EngineApi,
    players: &mut BTreeMap<u16, Player>,
    (victim, inflictor): (u16, u16),
    round_time: f64,
) -> bool {
    let Some(bot_team) = players
        .get(&victim)
        .filter(|p| p.bot.is_some())
        .map(|p| p.team)
    else {
        return false;
    };
    if !crate::questions::asked_player(hooks, eng, inflictor) {
        return false;
    }
    let Some(attacker) = players.get(&inflictor) else {
        return false;
    };
    // BotRelationship: nobody is a teammate in free for all
    let free_for_all = eng.cvar_get_float(CvarRef::Name("mp_freeforall")) != 0.0;
    let teammate = !free_for_all && attacker.team == bot_team;
    if teammate && !crate::questions::asked_bot(hooks, eng, inflictor, attacker) {
        // The delay of FriendlyFire: give time for the pain to sink in
        let start = crate::plus(eng.time(), eng.random_float(0.3, 0.5));
        if let Some(player) = players.get(&victim) {
            let line = Unsaid::new(eng, (victim, player), Line::FriendlyFire);
            bots.unsaid.extend(line.map(|line| line.from(start)));
        }
    }
    // IsEnemy
    if teammate || !util::is_alive(eng, inflictor) {
        return false;
    }
    let now = eng.time();
    let Some(bot) = players.get_mut(&victim).and_then(|p| p.bot.as_mut()) else {
        return false;
    };
    // keep track of our last attacker
    let before = (bot.body.attacker, bot.body.attacked_timestamp);
    bot.body.attacker = inflictor.into();
    bot.body.attacked_timestamp = now;
    bot.adjust_safe_time(round_time);
    before != (bot.body.attacker, now)
}

/// The primary weapon, else the pistol, else the knife: the first that is allowed and has
/// ammo. Unless the bot `must`, it changes at most every five seconds.
pub(crate) fn equip_best_weapon(
    state: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    rules: &Rules,
    eng: &mut dyn EngineApi,
    ent: u16,
    must: bool,
    hooks: &gs_hooks::CombatHooks,
) {
    if !must && !may_equip(players, eng, ent) {
        return;
    }
    let primary = held(state, players, ent, PRIMARY_SLOT);
    let allowed = primary.is_some_and(|w| {
        // Pistols, grenades and knives are no primary weapons, whatever slot they are in.
        let (id, class) = (w.id as i32, weapon_class(w.id as i32));
        let shield = id == WEAPON_SHIELDGUN && state.bots.cvar(eng, |c| c.allow_shield) != 0.0;
        shield || (class.is_primary() && state.bots.allows_class(eng, class))
    });
    if allowed && equip_slot(state, players, rules, eng, ent, PRIMARY_SLOT, hooks) {
        return;
    }
    if state.bots.cvar(eng, |c| c.allow_pistols) != 0.0
        && equip_slot(state, players, rules, eng, ent, PISTOL_SLOT, hooks)
    {
        return;
    }
    // always have a knife
    equip_knife(state, players, rules, eng, ent, hooks);
}

/// Whether the bot drops its primary weapon for the one that it stands on.
pub(crate) fn wants_weapon(
    state: &GameState,
    players: &BTreeMap<u16, Player>,
    eng: &dyn EngineApi,
    ent: u16,
    on_ground: Option<u16>,
) -> bool {
    // right now we only care about primary weapons on the ground
    let (Some(player), Some(new)) = (players.get(&ent), on_ground) else {
        return false;
    };
    let (Some(bot), Some(old)) = (&player.bot, player.items[PRIMARY_SLOT]) else {
        return false;
    };
    let (Some(old), Some(new)) = (state.weapons.get(old), state.weapons.get(new)) else {
        return false;
    };
    // don't change weapons if we've seen enemies recently
    if old.id == new.id || eng.time() - bot.body.last_saw_enemy < 2.5 {
        return false;
    }
    // the one of the two that the bot likes more
    let wanted =
        bot.profile.weapon_preference.iter().find(|&&id| {
            weapon_class(id).is_primary() && (id == old.id as i32 || id == new.id as i32)
        });
    wanted.is_some_and(|&id| id == new.id as i32)
}

pub fn equip_pistol(
    state: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    rules: &Rules,
    eng: &mut dyn EngineApi,
    ent: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    let allowed = state.bots.cvar(eng, |c| c.allow_pistols) != 0.0;
    let active = active_weapon(state, players, ent);
    let has_pistol_out = active.is_some_and(|w| weapon_class(w.id as i32) == WeaponClass::Pistol);
    if may_equip(players, eng, ent) && allowed && !has_pistol_out {
        equip_slot(state, players, rules, eng, ent, PISTOL_SLOT, hooks);
    }
}

pub fn equip_knife(
    state: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    rules: &Rules,
    eng: &mut dyn EngineApi,
    ent: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    let active = active_weapon(state, players, ent);
    if active.is_some_and(|w| w.id == WeaponId::Knife) {
        return;
    }
    let knife = players.get(&ent).and_then(|p| p.items[KNIFE_SLOT]);
    if let Some(knife) = knife {
        select_weapon(state, players, rules, eng, ent, knife, hooks);
    }
}

/// Takes out the grenade, for CCSBot::EquipGrenade. Returns false without one, or with one of smoke
/// that the bot does not want.
pub(super) fn equip_grenade(
    state: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    rules: &Rules,
    eng: &mut dyn EngineApi,
    ent: u16,
    no_smoke: bool,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let item = players.get(&ent).and_then(|p| p.items[GRENADE_SLOT]);
    let grenade = item.and_then(|item| Some((item, state.weapons.get(item)?.id)));
    match grenade {
        None => false,
        Some((_, WeaponId::SmokeGrenade)) if no_smoke => false,
        Some((item, _)) => {
            select_weapon(state, players, rules, eng, ent, item, hooks);
            true
        }
    }
}

/// Returns whether the bot took the weapon out. An empty one stays away, and a bot with some
/// skill does not take one that cannot fire under water.
fn equip_slot(
    state: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    rules: &Rules,
    eng: &mut dyn EngineApi,
    ent: u16,
    slot: usize,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let Some(player) = players.get(&ent) else {
        return false;
    };
    let (Some(bot), Some(item)) = (&player.bot, player.items[slot]) else {
        return false;
    };
    let Some(weapon) = state.weapons.get(item) else {
        return false;
    };
    let under_water = eng.ent(ent).is_some_and(|v| v.waterlevel == 3);
    if bot.profile.skill > 0.4 && under_water && !fires_under_water(&state.registry, weapon) {
        return false;
    }
    if !has_any_ammo(player, weapon) {
        return false;
    }
    select_weapon(state, players, rules, eng, ent, item, hooks);
    if let Some(bot) = players.get_mut(&ent).and_then(|p| p.bot.as_mut()) {
        bot.equip_timer = Some(eng.time());
    }
    true
}

/// `SelectItem(STRING(weapon->pev->classname))`.
fn select_weapon(
    state: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    rules: &Rules,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    let name = eng.ent(item).map(|v| v.classname.clone());
    if let Some(name) = name {
        select::select_item(state, players, rules, eng, ent, &name, hooks);
    }
}

/// Whether the last change of weapon is at least five seconds ago.
fn may_equip(players: &BTreeMap<u16, Player>, eng: &dyn EngineApi, ent: u16) -> bool {
    let bot = players.get(&ent).and_then(|p| p.bot.as_ref());
    let last = bot.and_then(|bot| bot.equip_timer);
    last.is_none_or(|last| f64::from(eng.time()) - f64::from(last) >= MIN_EQUIP_INTERVAL)
}

fn held<'a>(
    state: &'a GameState,
    players: &BTreeMap<u16, Player>,
    ent: u16,
    slot: usize,
) -> Option<&'a Weapon> {
    let item = players.get(&ent)?.items[slot]?;
    state.weapons.get(item)
}

fn active_weapon<'a>(
    state: &'a GameState,
    players: &BTreeMap<u16, Player>,
    ent: u16,
) -> Option<&'a Weapon> {
    let item = players.get(&ent)?.active?;
    state.weapons.get(item)
}

fn has_any_ammo(player: &Player, weapon: &Weapon) -> bool {
    weapon.clip != 0 || spare_ammo(player, weapon) > 0
}

fn spare_ammo(player: &Player, weapon: &Weapon) -> i32 {
    let index = usize::try_from(weapon.primary_ammo).ok();
    let count = index.and_then(|index| player.ammo.get(index));
    count.map_or(0, |&count| count)
}

pub(super) fn fires_under_water(registry: &Registry, weapon: &Weapon) -> bool {
    registry
        .info(weapon.id)
        .is_none_or(|info| info.flags & ITEM_FLAG_NOFIREUNDERWATER == 0)
}

pub(super) fn is_recoil_high(weapon: &Weapon) -> bool {
    weapon.accuracy > 0.4
}

pub fn is_primary_weapon_empty(state: &GameState, player: &Player) -> bool {
    is_slot_empty(state, player, PRIMARY_SLOT)
}

pub fn is_pistol_empty(state: &GameState, player: &Player) -> bool {
    is_slot_empty(state, player, PISTOL_SLOT)
}

fn is_slot_empty(state: &GameState, player: &Player, slot: usize) -> bool {
    let weapon = player.items[slot].and_then(|item| state.weapons.get(item));
    weapon.is_none_or(|weapon| !has_any_ammo(player, weapon))
}

/// 1 is a full clip, and a weapon without ammo is always full.
pub fn active_weapon_ammo_ratio(state: &GameState, player: &Player) -> f32 {
    let weapon = player.active.and_then(|item| state.weapons.get(item));
    match weapon {
        None => 0.0,
        Some(weapon) if weapon.clip < 0 => 1.0,
        Some(weapon) => {
            let max = state.registry.max_clip(weapon.id);
            weapon.clip as f32 / max as f32
        }
    }
}

pub fn is_active_weapon_clip_empty(state: &GameState, player: &Player) -> bool {
    let weapon = player.active.and_then(|item| state.weapons.get(item));
    weapon.is_some_and(|weapon| weapon.clip == 0)
}

pub fn is_active_weapon_out_of_ammo(state: &GameState, player: &Player) -> bool {
    let weapon = player.active.and_then(|item| state.weapons.get(item));
    weapon.is_none_or(|weapon| weapon.clip == 0 && spare_ammo(player, weapon) <= 0)
}

/// The command of the bot `ent`, thirty times a second.
pub(crate) fn think(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) -> Option<PlayerCmd> {
    let now = eng.time();
    let bot = actors.players.get_mut(&ent)?.bot.as_mut()?;
    if now < bot.next_think {
        return None;
    }
    bot.next_think = now + COMMAND_INTERVAL;
    let full = now >= bot.next_full_think;
    if full {
        bot.next_full_think = now + FULL_THINK_INTERVAL;
    }
    let learning_map = state.bots.is_learning_map();
    if full && (state.bots.is_processing(ent) || state.bots.analysis_requested) {
        // A bot with a process does nothing else, dead or alive.
        if !learning_map && crate::questions::asked_alive(actors.hooks, eng, ent) {
            mind::call(state, actors, eng, ent, Call::Think { full: false });
        }
        actors
            .players
            .get_mut(&ent)?
            .bot
            .as_mut()?
            .body
            .reset_command();
        learn::think(state, actors, eng, ent);
    } else {
        // Upkeep asks at each command, Update at each full think. While the map is learned,
        // no bot does its upkeep.
        let upkeeps = !learning_map && crate::questions::asked_alive(actors.hooks, eng, ent);
        let updates = full && crate::questions::asked_alive(actors.hooks, eng, ent);
        let call = match upkeeps {
            true if !state.bots.is_processing(ent) => Some(Call::Think { full: updates }),
            true => Some(Call::Think { full: false }),
            false => updates.then_some(Call::Update),
        };
        if let Some(call) = call {
            // The mind itself starts a new command before it decides.
            let ran = mind::call(state, actors, eng, ent, call);
            if updates && !ran {
                actors
                    .players
                    .get_mut(&ent)?
                    .bot
                    .as_mut()?
                    .body
                    .reset_command();
            }
        }
        if full && !updates {
            let bot = actors.players.get_mut(&ent)?.bot.as_mut()?;
            bot.body.reset_command();
            // BotChatterInterface::Update does nothing for a dead bot: OnDeath ended what it said.
            bot.died_last_round = true;
        }
    }
    Some(execute_command(&state.bots, actors.players, eng, ent))
}

/// The engine runs the command it gets back (PLAYER_RUN_MOVE).
fn execute_command(
    manager: &BotManager,
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ent: u16,
) -> PlayerCmd {
    let now = eng.time();
    let mimic = mimic_command(manager, players, eng);
    let (flags, view) = eng.ent(ent).map_or((0, [0.0; 3]), |v| (v.flags, v.v_angle));
    let mut cmd = PlayerCmd {
        ent,
        viewangles: view,
        ..PlayerCmd::default()
    };
    if let Some(bot) = players.get_mut(&ent).and_then(|p| p.bot.as_mut()) {
        cmd.msec = bot.throttled_msec(now);
        let body = &mut bot.body;
        if body.crouching {
            body.buttons |= IN_DUCK;
        }
        // don't move if frozen state present
        if flags & FL_FROZEN != 0 {
            cmd.msec = 0;
            body.reset_command();
        }
        cmd.forwardmove = body.forward_speed;
        cmd.sidemove = body.strafe_speed;
        cmd.upmove = body.vertical_speed;
        cmd.buttons = body.buttons as u16;
        bot.previous_command_time = now;
    }
    if let Some(v) = eng.ent_mut(ent) {
        if let Some(mimic) = mimic {
            cmd.viewangles = mimic.viewangles;
            cmd.forwardmove = mimic.forwardmove;
            cmd.sidemove = mimic.sidemove;
            cmd.upmove = mimic.upmove;
            cmd.buttons = mimic.buttons;
            v.fixangle = 0;
        }
        // player model is "munged"
        v.angles = [view[0] / -3.0, view[1], view[2]];
    }
    cmd
}

/// What the human that `bot_mimic` names did last, for every bot to do too.
fn mimic_command(
    manager: &BotManager,
    players: &BTreeMap<u16, Player>,
    eng: &dyn EngineApi,
) -> Option<PlayerCmd> {
    let value = manager.cvar(eng, |c| c.mimic);
    if value <= 0.0 || value > f32::from(eng.max_clients()) {
        return None;
    }
    let target = value as u16;
    let player = players.get(&target)?;
    if is_dormant(eng, target) || !util::is_alive(eng, target) || player.bot.is_some() {
        return None;
    }
    let mut cmd = eng.last_user_cmd(target)?;
    cmd.viewangles[1] += manager.cvar(eng, |c| c.mimic_yaw_offset);
    cmd.forwardmove *= 8.0;
    cmd.sidemove *= 8.0;
    cmd.upmove *= 8.0;
    Some(cmd)
}
