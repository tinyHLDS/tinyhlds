//! What the bots learn from the deeds of other players.

use gs_hooks::CombatHooks;
use std::collections::BTreeMap;

use gs_hooks::surface::{CvarRef, EngineApi};
use gs_nav::{AreaId, Vec3, BENEATH_LIMIT};

use super::gamestate::{length_squared_between, BombState};
use super::mind::{self, Call};
use super::path::sub;
use super::radio::Order;
use super::voice::{Line, Unsaid};
use super::zones::Level;
use super::{body, util, Bot, BotManager};
use crate::actors::Actors;
use crate::entity::GameState;
use crate::multiplay::{is_dormant, RoundNews};
use crate::player::{Player, Team, FL_SPECTATOR};
use crate::rules::is_free_for_all;
use crate::toggle::length_f64;
use crate::weapons::alias::{weapon_class, WeaponClass};
use crate::weapons::{base::Weapon, WeaponId};

/// A deed while the bots are told of it.
struct Telling {
    ent: u16,
    deed: Deed,
    may_be_rogue: bool,
    noise: Option<(f32, Priority)>,
    free_for_all: bool,
    team: Option<Team>,
    /// The bot to go on from.
    next: u16,
}

/// A bot that hears the noise of a deed, and how far away.
struct Heard {
    bot: u16,
    distance: f32,
    priority: Priority,
}

/// What happened to the bomb or a hostage, or who died. The entities are those of the event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum News {
    BombPlanted {
        player: u16,
        bomb: u16,
    },
    BombDefusing {
        player: u16,
    },
    BombDefuseAborted,
    BombDefused {
        player: u16,
    },
    BombExploded,
    BombBeep {
        bomb: u16,
    },
    HostageUsed {
        player: u16,
    },
    /// These are presently no-ops to bot state and chatter, but CBotManager still dispatches them
    /// to every bot before it reaches the hostage manager.
    HostageDamaged {
        hostage: u16,
        attacker: u16,
    },
    HostageKilled {
        hostage: u16,
        attacker: Option<u16>,
    },
    PlayerDied {
        victim: u16,
        killer: Option<u16>,
    },
}

/// How far a bot hears the bomb beep or somebody pick it up.
const BOMB_HEAR_RANGE: f64 = 1000.0;

/// What a player did, as far as it makes a noise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Deed {
    /// It spawned, changed the team, jumped, got hurt, was blinded, or its bullet hit
    /// something: an event that makes no noise, with its number and its second entity.
    Silent {
        event: i32,
        other: Option<u16>,
    },
    Fired,
    FiredOnEmpty,
    Reloaded,
    Zoomed,
    Stepped,
    LandedFromHeight,
    UsedDoor,
    UsedHostage,
    HeExploded,
    FlashExploded,
    SmokeExploded,
}

/// The numbers of GameEventType, for the bot_manager_on_event chain.
pub(crate) mod event {
    pub(crate) const BREAK_GLASS: i32 = 18;
    pub(crate) const BREAK_WOOD: i32 = 19;
    pub(crate) const BREAK_METAL: i32 = 20;
    pub(crate) const BREAK_FLESH: i32 = 21;
    pub(crate) const BREAK_CONCRETE: i32 = 22;
    pub(crate) const BOMB_PLANTED: i32 = 23;
    pub(crate) const BOMB_PICKED_UP: i32 = 25;
    pub(crate) const BOMB_BEEP: i32 = 26;
    pub(crate) const BOMB_DEFUSING: i32 = 27;
    pub(crate) const BOMB_DEFUSE_ABORTED: i32 = 28;
    pub(crate) const BOMB_DEFUSED: i32 = 29;
    pub(crate) const BOMB_EXPLODED: i32 = 30;
    pub(crate) const HOSTAGE_USED: i32 = 31;
    pub(crate) const HOSTAGE_RESCUED: i32 = 32;
    pub(crate) const ALL_HOSTAGES_RESCUED: i32 = 33;
    pub(crate) const TERRORISTS_WIN: i32 = 36;
    pub(crate) const CTS_WIN: i32 = 37;
    pub(crate) const ROUND_DRAW: i32 = 38;
    pub(crate) const PLAYER_SPAWNED: i32 = 42;
    pub(crate) const DEATH_CAMERA_START: i32 = 46;
    pub(crate) const PLAYER_CHANGED_TEAM: i32 = 90;
    pub(crate) const BULLET_IMPACT: i32 = 91;
    pub(crate) const PLAYER_BLINDED: i32 = 9;
    pub(crate) const PLAYER_JUMPED: i32 = 11;
    pub(crate) const PLAYER_DIED: i32 = 12;
    pub(crate) const PLAYER_TOOK_DAMAGE: i32 = 14;
    pub(crate) const HOSTAGE_DAMAGED: i32 = 15;
    pub(crate) const HOSTAGE_KILLED: i32 = 16;
}

impl Deed {
    /// The event of GameEventType that this deed is, and its second entity.
    fn event(self) -> (i32, Option<u16>) {
        let number = match self {
            Deed::Silent { event, other } => return (event, other),
            Deed::Fired => 1,
            Deed::FiredOnEmpty => 2,
            Deed::Reloaded => 3,
            Deed::HeExploded => 4,
            Deed::FlashExploded => 5,
            Deed::SmokeExploded => 6,
            Deed::Stepped => 10,
            Deed::LandedFromHeight => 13,
            Deed::UsedDoor => 17,
            Deed::UsedHostage => event::HOSTAGE_USED,
            Deed::Zoomed => 93,
        };
        (number, None)
    }
}

impl News {
    /// The event of GameEventType that this news is, and its two entities.
    fn event(self) -> (i32, Option<u16>, Option<u16>) {
        match self {
            News::BombPlanted { player, bomb } => (event::BOMB_PLANTED, Some(player), Some(bomb)),
            News::BombDefusing { player } => (event::BOMB_DEFUSING, Some(player), None),
            News::BombDefuseAborted => (event::BOMB_DEFUSE_ABORTED, None, None),
            News::BombDefused { player } => (event::BOMB_DEFUSED, Some(player), None),
            News::BombExploded => (event::BOMB_EXPLODED, None, None),
            News::BombBeep { bomb } => (event::BOMB_BEEP, Some(bomb), None),
            News::HostageUsed { player } => (event::HOSTAGE_USED, Some(player), None),
            News::HostageDamaged { hostage, attacker } => {
                (event::HOSTAGE_DAMAGED, Some(hostage), Some(attacker))
            }
            News::HostageKilled { hostage, attacker } => {
                (event::HOSTAGE_KILLED, Some(hostage), attacker)
            }
            News::PlayerDied { victim, killer } => (event::PLAYER_DIED, Some(victim), killer),
        }
    }
}

/// How much a noise matters: PriorityType, which the scripts read as a number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Priority {
    #[default]
    Low,
    Medium,
    High,
}

impl Deed {
    /// How far the noise reaches, and how much it matters.
    fn noise(self, maker: &Maker) -> Option<(f32, Priority)> {
        match self {
            Deed::Silent { .. } => None,
            Deed::Fired => Some((maker.shot_range?, Priority::High)),
            Deed::HeExploded => Some((99999.0, Priority::High)),
            Deed::FlashExploded | Deed::SmokeExploded => Some((1000.0, Priority::Low)),
            Deed::UsedDoor => Some((1100.0, Priority::Medium)),
            Deed::UsedHostage => Some((1200.0, Priority::Medium)),
            Deed::FiredOnEmpty
            | Deed::Reloaded
            | Deed::Zoomed
            | Deed::Stepped
            | Deed::LandedFromHeight => Some((1100.0, Priority::Low)),
        }
    }
}

/// What the ears need to know of a player. It is here because the players are borrowed when
/// one of them makes a noise.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Maker {
    team: Option<Team>,
    /// How far a shot of the weapon in its hands reaches, None for a silent one.
    shot_range: Option<f32>,
    has_sniper_rifle: bool,
}

/// How far a shot is heard: the EVENT_WEAPON_FIRED part of IsGameEventAudible.
fn shot_range(weapon: &Weapon) -> Option<f32> {
    /// The bits of the silencers of the USP and the M4A1.
    const SILENCED: i32 = 1 << 0 | 1 << 2;
    match weapon.id {
        WeaponId::HeGrenade | WeaponId::SmokeGrenade | WeaponId::Flashbang | WeaponId::C4 => None,
        WeaponId::Knife | WeaponId::Tmp => Some(1000.0),
        WeaponId::M4a1 | WeaponId::Usp if weapon.weapon_state & SILENCED != 0 => Some(1000.0),
        WeaponId::Awp => Some(99999.0),
        _ => Some(2000.0),
    }
}

/// The last noise of an enemy that a bot paid attention to.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Noise {
    /// m_noisePosition, which is a bit off.
    pub(super) pos: Vec3,
    pub(super) area: Option<AreaId>,
    pub(super) priority: Priority,
    /// m_noiseTimestamp, 0 for no noise.
    pub(super) timestamp: f32,
    /// m_noiseCheckTimestamp and m_isNoiseTravelRangeChecked.
    pub(super) check_timestamp: f32,
    pub(super) is_range_checked: bool,
}

/// What a bot keeps of the events.
///
/// It is not in `Bot`: every event asks each bot, also while the players are borrowed.
#[derive(Clone, Copy, Debug)]
pub(super) struct Listener {
    rogue: Rogue,
    pub(super) noise: Noise,
    pub(super) order: Option<Order>,
}

/// Whether the bots ignore what `ent` does because it is a spectator, or has not spawned yet:
/// CBasePlayer::IsPlayer.
pub(super) fn is_spectator(eng: &dyn EngineApi, ent: u16) -> bool {
    eng.ent(ent).is_some_and(|v| v.flags & FL_SPECTATOR != 0)
}

/// The listeners by slot, of every bot in the game.
pub(super) type Listeners = BTreeMap<u16, Listener>;

/// Whether a bot leaves its team's plan and hunts on its own.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rogue {
    teamwork: f32,
    /// m_isRogue.
    is_rogue: bool,
    /// m_rogueTimer. None is a timer that never ran.
    until: Option<f32>,
}

impl Rogue {
    /// Each 10 to 30 seconds it decides again. Who works well in a team seldom is a rogue.
    fn ask(&mut self, eng: &mut dyn EngineApi) -> bool {
        let now = eng.time();
        if self.until.is_none_or(|until| now > until) {
            self.until = Some(crate::plus(now, eng.random_float(10.0, 30.0)));
            let chance = (100.0 * (1.0 - f64::from(self.teamwork))) as f32;
            self.is_rogue = eng.random_float(0.0, 100.0) < f64::from(chance);
        }
        self.is_rogue
    }
}

impl BotManager {
    /// The part for the end of a round, which reaches every bot.
    fn note_round_news(&mut self, eng: &dyn EngineApi, news: RoundNews) {
        for (&ent, knows) in &mut self.knowledge {
            if is_dormant(eng, ent) {
                continue;
            }
            match news {
                RoundNews::Won(_) | RoundNews::Draw => knows.is_round_over = true,
                RoundNews::HostagesRescued => knows.rescue_all(),
            }
        }
    }

    pub(super) fn add_listener(&mut self, ent: u16, teamwork: f32) {
        let rogue = Rogue {
            teamwork,
            is_rogue: false,
            until: None,
        };
        let noise = Noise::default();
        self.listeners.insert(
            ent,
            Listener {
                rogue,
                noise,
                order: None,
            },
        );
    }

    /// The client of the slot left.
    pub(crate) fn forget(&mut self, ent: u16) {
        self.listeners.remove(&ent);
        self.knowledge.remove(&ent);
        self.forget_speaker(ent);
    }

    pub(super) fn is_rogue(&mut self, eng: &mut dyn EngineApi, ent: u16) -> bool {
        self.cvar(eng, |c| c.allow_rogues) != 0.0
            && self
                .listeners
                .get_mut(&ent)
                .is_some_and(|l| l.rogue.ask(eng))
    }

    pub(super) fn stop_rogue(&mut self, ent: u16) {
        if let Some(listener) = self.listeners.get_mut(&ent) {
            listener.rogue.is_rogue = false;
        }
    }

    /// Notes what the ears need to know of the player `ent`, before it can make a noise.
    pub(crate) fn meet(&mut self, ent: u16, player: &Player, weapon: Option<&Weapon>) {
        let Some(maker) = self.makers.get_mut(usize::from(ent.wrapping_sub(1))) else {
            return;
        };
        let class = weapon.map(|w| weapon_class(w.id as i32));
        *maker = Maker {
            team: player.team,
            shot_range: weapon.and_then(shot_range),
            has_sniper_rifle: class == Some(WeaponClass::SniperRifle),
        };
    }

    /// Somebody took the loose bomb: the bots hear of it under the event chain.
    pub(crate) fn tell_bomb_pickup(
        &mut self,
        hooks: &CombatHooks,
        eng: &mut dyn EngineApi,
        players: &BTreeMap<u16, Player>,
        carrier: u16,
    ) {
        hooks.bot_manager_on_event.dispatch(
            &mut (),
            eng,
            event::BOMB_PICKED_UP,
            Some(carrier),
            None,
            |_, eng, _, _, _| self.hear_bomb_pickup(hooks, eng, players, carrier),
        );
    }

    /// Somebody took the loose bomb, which the bots of the other team may hear.
    fn hear_bomb_pickup(
        &mut self,
        hooks: &CombatHooks,
        eng: &mut dyn EngineApi,
        players: &BTreeMap<u16, Player>,
        carrier: u16,
    ) {
        self.set_loose_bomb(eng, None);
        let Some(bomb) = eng.ent(carrier).map(|v| v.origin) else {
            return;
        };
        let mut told = Vec::new();
        for (&ent, knows) in &mut self.knowledge {
            let team = players.get(&ent).and_then(|player| player.team);
            if ent == carrier
                || team != Some(Team::CounterTerrorist)
                || is_dormant(eng, ent)
                || !crate::questions::asked_alive(hooks, eng, ent)
            {
                continue;
            }
            // check if we're close enough to hear it
            let me = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
            if length_squared_between(me, bomb) < BOMB_HEAR_RANGE * BOMB_HEAR_RANGE
                && knows.miss_the_bomb(me)
            {
                told.push(ent);
            }
        }
        for ent in told {
            let line = Line::TheyPickedUpTheBomb;
            let line = Unsaid::new(eng, (ent, &players[&ent]), line);
            self.unsaid.extend(line);
        }
    }

    /// bot_manager_on_event for what the player `ent` did: the function below, under its chain.
    pub(crate) fn on_player_event(
        &mut self,
        hooks: &CombatHooks,
        eng: &mut dyn EngineApi,
        ent: u16,
        deed: Deed,
    ) {
        let (event, other) = deed.event();
        hooks.bot_manager_on_event.dispatch(
            &mut (),
            eng,
            event,
            Some(ent),
            other,
            |_, eng, _, _, _| self.hear_player_event(hooks, eng, ent, deed),
        );
    }

    /// The player `ent` did something that all other bots may react to. Each living bot asks itself
    /// whether it is a rogue, which draws random numbers, and then listens.
    fn hear_player_event(
        &mut self,
        hooks: &CombatHooks,
        eng: &mut dyn EngineApi,
        ent: u16,
        deed: Deed,
    ) {
        let Some(mut telling) = self.telling(eng, ent, deed) else {
            return;
        };
        while let Some(heard) = self.next_that_hears(hooks, eng, &mut telling) {
            self.remember_noise(eng, &telling, heard);
        }
    }

    /// The deed `deed` of `ent`, if any bot may react to it.
    fn telling(&mut self, eng: &dyn EngineApi, ent: u16, deed: Deed) -> Option<Telling> {
        if self.listeners.is_empty() || is_spectator(eng, ent) {
            return None;
        }
        if let Deed::Fired | Deed::FiredOnEmpty | Deed::Reloaded = deed {
            self.shooter = Some(ent);
        }
        let may_be_rogue = self.cvar(eng, |c| c.allow_rogues) != 0.0;
        let noise = self.noise_of(eng, ent, deed);
        if !may_be_rogue && noise.is_none() {
            return None;
        }
        Some(Telling {
            ent,
            deed,
            may_be_rogue,
            noise,
            free_for_all: is_free_for_all(eng),
            team: self.maker(ent).team,
            next: 0,
        })
    }

    /// Tells the next bots, until one hears the noise.
    fn next_that_hears(
        &mut self,
        hooks: &CombatHooks,
        eng: &mut dyn EngineApi,
        telling: &mut Telling,
    ) -> Option<Heard> {
        while let Some((&bot, listener)) = self.listeners.range_mut(telling.next..).next() {
            telling.next = bot + 1;
            if bot == telling.ent
                || !crate::questions::asked_alive(hooks, eng, bot)
                || is_dormant(eng, bot)
            {
                continue;
            }
            if telling.may_be_rogue {
                listener.rogue.ask(eng);
            }
            // don't pay attention to noise that friends make
            if telling.free_for_all || self.maker(bot).team != telling.team {
                let heard = hear(eng, bot, telling);
                if heard.is_some() {
                    return heard;
                }
            }
        }
        None
    }

    fn maker(&self, ent: u16) -> Maker {
        self.makers
            .get(usize::from(ent.wrapping_sub(1)))
            .copied()
            .unwrap_or_default()
    }

    /// The noise of a deed. The dead are nobody's enemy (IsEnemy), so nobody listens to them.
    fn noise_of(&self, eng: &dyn EngineApi, ent: u16, deed: Deed) -> Option<(f32, Priority)> {
        let noise = deed.noise(&self.maker(ent))?;
        util::is_alive(eng, ent).then_some(noise)
    }

    /// The bot keeps the noise in mind if it matters more than the last one.
    fn remember_noise(&mut self, eng: &mut dyn EngineApi, telling: &Telling, heard: Heard) {
        /// How long a noise stays in mind, and how well a bot hears where it was.
        const SHORT_TERM_MEMORY: f64 = 3.0;
        const MAX_ERROR_RADIUS: f64 = 400.0;
        const MAX_HEARING_RANGE: f64 = 2000.0;
        let Heard {
            bot,
            distance,
            priority,
        } = heard;
        let origin = |ent: u16| eng.ent(ent).map(|v| v.origin);
        let (Some(me), Some(pos)) = (origin(bot), origin(telling.ent)) else {
            return;
        };
        let now = eng.time();
        let BotManager {
            listeners,
            map,
            phrases,
            ..
        } = self;
        let Some(Listener { noise, .. }) = listeners.get_mut(&bot) else {
            return;
        };
        // only overwrite recent sound if we are louder (closer), or more important - if old
        // noise was long ago, its faded
        let is_recent = f64::from(now) - f64::from(noise.timestamp) < SHORT_TERM_MEMORY;
        if noise.timestamp > 0.0 && is_recent {
            // The reference rounds the square before it takes the root, and not the root.
            let [x, y, z] = sub(me, noise.pos);
            let old_distance = f64::from((x * x + y * y + z * z) as f32).sqrt();
            if priority < noise.priority || f64::from(distance) >= old_distance {
                return;
            }
        }
        // find the area in which the noise occured
        let area = map.nav.area_at(pos, BENEATH_LIMIT);
        let area = area.or_else(|| {
            map.nav
                .nearest_area(pos, false, &mut Level::of(eng, phrases))
        });
        let Some(area) = area else {
            print(
                eng,
                bot,
                "  *** Noise occurred off the nav mesh - ignoring!\n",
            );
            return;
        };
        // randomize noise position in the area a bit - hearing isn't very accurate
        // the closer the noise is, the more accurate our placement
        let radius = (MAX_ERROR_RADIUS * f64::from(distance) / MAX_HEARING_RANGE) as f32;
        let x = crate::plus(pos[0], eng.random_float(-radius, radius));
        let y = crate::plus(pos[1], eng.random_float(-radius, radius));
        *noise = Noise {
            // make sure noise position remains in the same area
            pos: map.nav[area].closest_point([x, y, noise.pos[2]]),
            area: Some(area),
            priority,
            timestamp: now,
            is_range_checked: false,
            ..*noise
        };
    }
}

/// Whether the bot `bot` is near enough to hear its enemy.
fn hear(eng: &mut dyn EngineApi, bot: u16, telling: &Telling) -> Option<Heard> {
    let (range, priority) = telling.noise?;
    let distance = length_f64(sub(eng.ent(bot)?.origin, eng.ent(telling.ent)?.origin));
    // NaN is no distance to hear over.
    if distance >= f64::from(range) || distance.is_nan() {
        return None;
    }
    // we heard the sound
    if eng.cvar_get_float(CvarRef::Name("bot_debug")) == 4.0 {
        print_noise(eng, (bot, telling.ent), telling.deed, priority);
    }
    Some(Heard {
        bot,
        distance: distance as f32,
        priority,
    })
}

/// PrintIfWatched, for a bot whose `Player` is borrowed.
fn print(eng: &mut dyn EngineApi, bot: u16, text: &str) {
    let name = eng.ent(bot).map_or(String::new(), |v| v.netname.clone());
    body::print_if_watched(eng, &name, text);
}

/// Says that the first of `who` heard the second.
fn print_noise(eng: &mut dyn EngineApi, who: (u16, u16), deed: Deed, priority: Priority) {
    let what = if deed == Deed::Fired {
        "Weapon fire "
    } else {
        ""
    };
    let from = eng.ent(who.1).map_or(String::new(), |v| v.netname.clone());
    let priority = match priority {
        Priority::High => "HIGH",
        Priority::Medium => "MEDIUM",
        Priority::Low => "LOW",
    };
    let now = eng.time();
    let text = format!("Heard noise ({what} from {from}, pri {priority}, time {now:3.1})\n");
    print(eng, who.0, &text);
}

/// bot_manager_on_event for a step: the function below, under its chain. A handler that blocks it
/// keeps the step from the bots and the hostages.
pub(crate) fn on_step(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    deed: Deed,
) {
    let hooks = actors.hooks;
    let (event, other) = deed.event();
    hooks.bot_manager_on_event.dispatch(
        &mut (),
        eng,
        event,
        Some(ent),
        other,
        |_, eng, _, _, _| step_heard(state, actors, eng, ent, deed),
    );
}

/// EVENT_PLAYER_FOOTSTEP: `on_player_event` for a step. A sniper that hears it near takes its
/// pistol before it notes the noise and before the next bot listens.
fn step_heard(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    deed: Deed,
) {
    let Some(mut telling) = state.bots.telling(eng, ent, deed) else {
        crate::hostage::on_deed(state, actors, eng, ent, deed);
        return;
    };
    while let Some(heard) = state.bots.next_that_hears(actors.hooks, eng, &mut telling) {
        let is_near = deed == Deed::Stepped && heard.distance < 300.0;
        if is_near && state.bots.maker(heard.bot).has_sniper_rifle {
            body::equip_pistol(
                state,
                actors.players,
                actors.rules,
                eng,
                heard.bot,
                actors.hooks,
            );
        }
        state.bots.remember_noise(eng, &telling, heard);
    }
    crate::hostage::on_deed(state, actors, eng, ent, deed);
}

/// The bots that hold a knife run at their enemy that fired or reloaded, once the players are
/// no longer borrowed.
pub(crate) fn rush(state: &mut GameState, actors: &mut Actors<'_>, eng: &mut dyn EngineApi) {
    let Some(shooter) = state.bots.shooter.take() else {
        return;
    };
    let mut next = 0;
    while let Some((&ent, player)) = actors.players.range(next..).next() {
        next = ent + 1;
        let is_enemy = |bot: &Bot| bot.body.enemy == i32::from(shooter);
        if !player.bot.as_deref().is_some_and(is_enemy) {
            continue;
        }
        // IsUsingKnife
        let weapon = player.active.and_then(|item| state.weapons.get(item));
        let has_knife = weapon.is_some_and(|w| w.id == WeaponId::Knife);
        if has_knife && ent != shooter && util::is_alive(eng, ent) && !is_dormant(eng, ent) {
            mind::call(state, actors, eng, ent, Call::Rush);
        }
    }
}

/// The team of a player.
fn team_of(actors: &Actors<'_>, ent: u16) -> Option<Team> {
    actors.players.get(&ent)?.team
}

/// bot_manager_on_event for the news of the bomb, the hostages and the dead: the function below,
/// under its chain.
pub(crate) fn tell(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    news: News,
) {
    let hooks = actors.hooks;
    let (event, entity, other) = news.event();
    hooks
        .bot_manager_on_event
        .dispatch(&mut (), eng, event, entity, other, |_, eng, _, _, _| {
            tell_bots(state, actors, eng, news)
        });
}

/// Tells the manager, and then every bot but the one that did it, in slot order. The callers
/// tell the hostages after this, as the manager does; there is no tutor on a dedicated server.
fn tell_bots(state: &mut GameState, actors: &mut Actors<'_>, eng: &mut dyn EngineApi, news: News) {
    // A shot may be what killed somebody, and the bots hear it first.
    rush(state, actors, eng);
    let bots = &mut state.bots;
    let who = match news {
        News::BombPlanted { player, .. } => {
            bots.is_bomb_planted = true;
            bots.bomb_plant_timestamp = eng.time();
            Some(player)
        }
        News::BombDefusing { player } => {
            bots.bomb_defuser = Some(player);
            Some(player)
        }
        News::BombDefuseAborted => {
            bots.bomb_defuser = None;
            None
        }
        News::BombDefused { player } => {
            bots.is_bomb_planted = false;
            bots.bomb_defuser = None;
            Some(player)
        }
        News::BombExploded => None,
        News::BombBeep { bomb } => Some(bomb),
        News::HostageUsed { player } => Some(player),
        News::HostageDamaged { .. } | News::HostageKilled { .. } => None,
        News::PlayerDied { victim, .. } => Some(victim),
    };
    let mut next = 0;
    while let Some((&ent, _)) = state.bots.knowledge.range(next..).next() {
        next = ent + 1;
        if Some(ent) != who && !is_dormant(eng, ent) {
            tell_one(state, actors, eng, ent, news);
        }
    }
}

/// What the bot `ent` makes of the news.
fn tell_one(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    news: News,
) {
    let team = team_of(actors, ent);
    let BotManager { knowledge, map, .. } = &mut state.bots;
    let Some(knows) = knowledge.get_mut(&ent) else {
        return;
    };
    // The game state, also of the dead.
    match news {
        News::BombPlanted { bomb, .. } => {
            knows.bomb = BombState::Planted;
            // Terrorists always know where the bomb is
            if let (Some(Team::Terrorist), Some(v)) = (team, eng.ent(bomb)) {
                let pos = v.origin;
                knows.update_planted_bomb(eng, map, pos);
            }
        }
        News::BombDefused { .. } => knows.bomb = BombState::Defused,
        News::BombExploded => knows.bomb = BombState::Exploded,
        _ => {}
    }
    if !crate::questions::asked_alive(actors.hooks, eng, ent) {
        return;
    }
    let distance_to = |eng: &dyn EngineApi, other: u16| {
        let (me, other) = (eng.ent(ent)?.origin, eng.ent(other)?.origin);
        Some((other, length_squared_between(me, other)))
    };
    match news {
        News::BombBeep { bomb } | News::BombPlanted { bomb, .. } => {
            if let News::BombPlanted { .. } = news {
                // if we're a CT, forget what we're doing and go after the bomb
                mind::call(state, actors, eng, ent, Call::BombPlanted);
            }
            let BotManager { knowledge, map, .. } = &mut state.bots;
            let Some(knows) = knowledge.get_mut(&ent) else {
                return;
            };
            // if we don't know where the bomb is, but heard it beep, we've discovered it
            if knows.knows_planted_bomb() {
                return;
            }
            if let Some((pos, distance_sq)) = distance_to(eng, bomb) {
                if distance_sq < BOMB_HEAR_RANGE * BOMB_HEAR_RANGE {
                    // radio the news to our team
                    let is_news =
                        team == Some(Team::CounterTerrorist) && knows.planted_site().is_none();
                    let zone = map.zone_at(pos).filter(|_| is_news).map(|zone| zone.index);
                    knows.update_planted_bomb(eng, map, pos);
                    if let (Some(zone), Some(player)) = (zone, actors.players.get(&ent)) {
                        let line = Unsaid::new(eng, (ent, player), Line::FoundPlantedBomb);
                        state.bots.unsaid.extend(line.map(|line| line.about(zone)));
                    }
                }
            }
        }
        News::BombDefuseAborted => {
            let name = actors.players.get(&ent).map_or("", |p| &p.netname);
            body::print_if_watched(eng, name, "BOMB DEFUSE ABORTED\n");
        }
        News::BombDefused { .. } => {
            let c4_timer = actors.rules.c4_timer;
            let time_left = state.bots.bomb_time_left(eng.time(), c4_timer);
            let player = actors.players.get(&ent);
            if let Some(player) = player.filter(|p| p.team == Some(Team::CounterTerrorist)) {
                if time_left < 2.0 {
                    let line = Unsaid::new(eng, (ent, player), Line::BarelyDefused);
                    state.bots.unsaid.extend(line);
                }
            }
        }
        News::BombExploded => {}
        News::BombDefusing { .. } => {
            state.bots.is_rogue(eng, ent);
        }
        News::HostageUsed { player } => {
            state.bots.is_rogue(eng, ent);
            // don't pay attention to noise that friends make (IsEnemy)
            let is_friend = !is_free_for_all(eng) && team == team_of(actors, player);
            if team == Some(Team::CounterTerrorist) || is_friend {
                return;
            }
            let deed = Deed::UsedHostage;
            let Some(telling) = state.bots.telling(eng, player, deed) else {
                return;
            };
            let Some((range, _)) = telling.noise else {
                return;
            };
            let is_near = distance_to(eng, player)
                .is_some_and(|(_, distance_sq)| distance_sq <= f64::from(range) * f64::from(range));
            if is_near {
                mind::call(state, actors, eng, ent, Call::HostageUsed);
                if let Some(heard) = hear(eng, ent, &telling) {
                    state.bots.remember_noise(eng, &telling, heard);
                }
            }
        }
        News::HostageDamaged { .. } | News::HostageKilled { .. } => {}
        News::PlayerDied { victim, killer } => {
            let news = death_news(actors, eng, team, victim, killer);
            mind::call(state, actors, eng, ent, Call::PlayerDied(news));
        }
    }
}

/// What `bots.player_died` gets: the victim in the low byte, the killer (a player, or 0) in the
/// next, and above them the `DIED_*` bits, of BotRelationship and IsBot.
pub(super) fn death_news(
    actors: &Actors<'_>,
    eng: &dyn EngineApi,
    team: Option<Team>,
    victim: u16,
    killer: Option<u16>,
) -> i32 {
    // nobody is a teammate in free for all
    let free_for_all = is_free_for_all(eng);
    let is_friend = |other: u16| !free_for_all && team_of(actors, other) == team;
    let mut news = i32::from(victim) | i32::from(killer.unwrap_or(0)) << 8;
    if is_friend(victim) {
        news |= DIED_FRIEND;
    }
    if let Some(killer) = killer {
        if is_friend(killer) {
            news |= DIED_BY_FRIEND;
        }
        if actors.players.get(&killer).is_some_and(|p| p.bot.is_some()) {
            news |= DIED_BY_BOT;
        }
    }
    news
}

/// The bits of `death_news`, as `lua/bots/think.lua` reads them.
pub(super) const DIED_FRIEND: i32 = 1 << 16;
pub(super) const DIED_BY_FRIEND: i32 = 1 << 17;
pub(super) const DIED_BY_BOT: i32 = 1 << 18;

impl crate::Game {
    /// A round won or lost changes the morale of the dead bots too. It runs before each move
    /// of a bot, so a round that ends while the bots move reaches those that come after. The
    /// draws of the winners' chatter come at the round end itself, in `celebrate_wins`.
    pub(crate) fn tell_round_news(&mut self, eng: &mut dyn EngineApi) {
        for i in 0..self.rules.news.len() {
            let news = self.rules.news[i];
            // A win is under its chain in `celebrate_wins`, which runs when the round ends.
            let number = match news {
                RoundNews::Won(_) => None,
                RoundNews::Draw => Some(event::ROUND_DRAW),
                RoundNews::HostagesRescued => Some(event::ALL_HOSTAGES_RESCUED),
            };
            let bots = &mut self.state.bots;
            match number {
                Some(number) => crate::combat_of(&mut self.combat_hooks)
                    .bot_manager_on_event
                    .dispatch(&mut (), eng, number, None, None, |_, eng, _, _, _| {
                        bots.note_round_news(eng, news)
                    }),
                None => bots.note_round_news(eng, news),
            }
            let RoundNews::Won(winner) = news else {
                continue;
            };
            for (&ent, player) in &mut self.players {
                // Who is no counter-terrorist is glad about every other win.
                let is_ct = player.team == Some(Team::CounterTerrorist);
                let won = is_ct == (winner == Team::CounterTerrorist);
                match &mut player.bot {
                    Some(_) if is_dormant(eng, ent) => {}
                    Some(bot) if won => bot.increase_morale(),
                    Some(bot) => bot.decrease_morale(),
                    None => {}
                }
            }
            {
                let (state, mut actors) = self.split();
                crate::hostage::round_won(state, &mut actors, eng, winner == Team::Terrorist);
            }
        }
        self.rules.news.clear();
        self.state.bots.unsaid.extend(self.rules.unsaid.drain(..));
    }
}

/// The EVENT_TERRORISTS_WIN and EVENT_CTS_WIN part of CCSBot::OnEvent, as CBotManager::OnEvent
/// sends it from EndRoundMessage: each living bot of the winners celebrates.
pub(crate) fn celebrate_wins(
    hooks: &CombatHooks,
    unsaid: &mut Vec<Unsaid>,
    eng: &mut dyn EngineApi,
    players: &BTreeMap<u16, Player>,
    winner: Team,
    round_start: f32,
) {
    let number = match winner {
        Team::Terrorist => event::TERRORISTS_WIN,
        Team::CounterTerrorist => event::CTS_WIN,
    };
    hooks
        .bot_manager_on_event
        .dispatch(&mut (), eng, number, None, None, |_, eng, _, _, _| {
            for (&ent, player) in players {
                if player.bot.is_some()
                    && player.team == Some(winner)
                    && !player.netname.is_empty()
                    && !is_dormant(eng, ent)
                    && util::is_alive(eng, ent)
                {
                    celebrate_win(unsaid, eng, players, ent, winner, round_start);
                }
            }
        });
}

/// It draws when and whether the bot speaks also with `bot_chatter off`.
fn celebrate_win(
    unsaid: &mut Vec<Unsaid>,
    eng: &mut dyn EngineApi,
    players: &BTreeMap<u16, Player>,
    ent: u16,
    team: Team,
    round_start: f32,
) {
    // wait a bit before speaking
    let start = crate::plus(eng.time(), eng.random_float(2.0, 5.0));
    let is_quick = f64::from(eng.time()) - f64::from(round_start) < 45.0;
    // nobody is a friend in free for all
    let is_alone = is_free_for_all(eng)
        || !util::in_game(eng, players).any(|(other, friend)| {
            other != ent && friend.team == Some(team) && util::is_alive(eng, other)
        });
    let (line, chance) = match (is_alone, is_quick) {
        (true, true) => (Line::WonRoundQuickly, None),
        (true, false) => (Line::LastManStanding, Some(f64::from(33.3_f32))),
        (false, true) => (Line::WonRoundQuickly, Some(f64::from(33.3_f32))),
        (false, false) => (Line::WonRound, Some(10.0)),
    };
    if chance.is_none_or(|chance| eng.random_float(0.0, 100.0) < chance) {
        let line = Unsaid::new(eng, (ent, &players[&ent]), line);
        unsaid.extend(line.map(|line| line.from(start)));
    }
}
