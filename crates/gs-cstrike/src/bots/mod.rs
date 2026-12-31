//! The bots: who they are, how they join and leave, and the body each of them moves.
//!
//! The manager (CCSBotManager) runs on every map, with or without bots, and its draws move the
//! engine's random numbers. A bot is a `Player` with a `Bot` in it.

pub mod body;
mod commands;
mod cvars;
pub(crate) mod events;
mod gamestate;
mod host;
mod layout;
mod learn;
mod mind;
mod path;
mod phrases;
pub mod profile;
mod quota;
mod radio;
pub(crate) mod random_spawns;
mod senses;
mod shuffle;
mod sight;
mod tasks;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) mod util;
pub(crate) mod voice;
pub mod zones;

use std::collections::VecDeque;

use gs_hooks::shared_util::shared_parse;
use gs_hooks::surface::{CvarHandle, CvarRef, EngineApi};

pub use body::Bot;
pub(crate) use cvars::{register as register_cvars, Cvars};
pub(crate) use events::{celebrate_wins, tell, News};
use gs_nav::{default_place_name, AreaId, Place, Vec3};
use learn::Learning;
pub(crate) use learn::Walker;
pub(crate) use path::before_brush_change;
pub(crate) use phrases::wave_play_length;
use phrases::Phrases;
use profile::ProfileManager;
pub(crate) use sight::Smokes;
pub(crate) use util::echo;
pub(crate) use zones::Level;
use zones::{MapKnowledge, Scenario};

use crate::armoury::ARMOURY_SHIELD;
use crate::player::{Player, Team};
use crate::weapons::alias::{armoury_class, weapon_class, WeaponClass, WEAPON_SHIELDGUN};

/// WEAPON_C4.
const WEAPON_C4: i32 = 6;
/// `EVENT_END_RADIO - EVENT_START_RADIO_1`.
const RADIO_EVENTS: usize = 24;

/// What all bots of a level share, and what the bots of the next level go on from.
#[derive(Default)]
pub struct BotManager {
    /// The cvars, when the server started with bots.
    pub(crate) cvars: Option<Cvars>,
    /// TheBotProfiles, read once per level.
    pub profiles: ProfileManager,
    /// TheBotPhrases, read once per level.
    pub(crate) phrases: Phrases,
    /// The state of `rand()`, which goes on from map to map.
    rand: shuffle::LibcRand,
    /// The mesh, the scenario and the zones.
    pub map: MapKnowledge,
    /// The bot that learns or analyses the map now.
    learning: Option<Learning>,
    /// m_isAnalysisRequested: `bot_nav_analyze` waits for a bot.
    analysis_requested: bool,
    /// m_earliestBombPlantTimestamp: no bot plants before this time.
    pub earliest_bomb_plant_timestamp: f32,
    /// m_isDefenseRushing: the defending team goes to the enemy this round.
    pub is_defense_rushing: bool,
    /// m_roundStartTimestamp: when the freeze time ends.
    pub round_start_timestamp: f32,
    /// m_isBombPlanted. A bomb that exploded still counts as planted until the next round.
    is_bomb_planted: bool,
    /// m_bombPlantTimestamp.
    bomb_plant_timestamp: f32,
    /// m_bombDefuser: the player that defuses the bomb now.
    bomb_defuser: Option<u16>,
    /// m_looseBomb and m_looseBombArea: the bomb that nobody carries.
    loose_bomb: Option<(u16, Option<AreaId>)>,
    /// m_radioMsgTimestamp: when each team last sent each radio event, Terrorists first.
    radio_timestamps: [[f32; 2]; RADIO_EVENTS],
    /// m_bServerActive.
    server_active: bool,
    /// m_flNextCVarCheck: when the number of bots is compared with bot_quota again.
    next_cvar_check: f32,
    /// The slot that StartFrame goes on from.
    cursor: u16,
    /// `nextID` of CBot::CBot: one less than the next number. A static of the game.
    last_id: u32,
    /// `nextPitch` of BotChatterInterface. A static of the game.
    next_pitch: u8,
    /// What each bot keeps of the events.
    listeners: events::Listeners,
    /// What the bots hear by, for each client slot from 1.
    makers: [events::Maker; 32],
    /// The player that fired or reloaded just now.
    shooter: Option<u16>,
    /// What the bots want to say, and no mind has heard yet.
    unsaid: VecDeque<voice::Unsaid>,
    /// m_activeGrenadeList.
    pub(crate) smokes: sight::Smokes,
    /// m_lastSeenEnemyTimestamp: when any bot last saw an enemy.
    pub(crate) last_seen_enemy_timestamp: f32,
    /// What each bot knows about the round.
    knowledge: gamestate::AllKnowledge,
    /// What decides for the bots.
    minds: mind::Minds,
}

impl BotManager {
    /// The manager that the next level starts from: what the game keeps in statics.
    pub(crate) fn for_next_map(&self) -> BotManager {
        BotManager {
            cvars: self.cvars,
            last_id: self.last_id,
            next_pitch: self.next_pitch,
            rand: self.rand.clone(),
            ..BotManager::default()
        }
    }

    /// AreBotsAllowed: the answer as it was when the server started, after game_init.cfg, which
    /// `game_init` computed. A later `bot_enable` does nothing.
    pub(crate) fn allowed(&self) -> bool {
        self.cvars.is_some()
    }

    /// The value of a bot cvar, 0 on a server that started without bots.
    pub(crate) fn cvar(&self, eng: &dyn EngineApi, pick: impl Fn(&Cvars) -> CvarHandle) -> f32 {
        let handle = self.cvars.as_ref().map(pick);
        handle.map_or(0.0, |handle| eng.cvar_get_float(CvarRef::Handle(handle)))
    }

    /// The text of a bot cvar.
    pub(crate) fn cvar_string<'a>(
        &self,
        eng: &'a dyn EngineApi,
        pick: impl Fn(&Cvars) -> CvarHandle,
    ) -> &'a str {
        let handle = self.cvars.as_ref().map(pick);
        handle.map_or("", |handle| eng.cvar_get_string(CvarRef::Handle(handle)))
    }

    /// Reads the phrases and the profiles. `worldspawn` calls it, as the game rules make the
    /// manager.
    pub(crate) fn construct(&mut self, eng: &mut dyn EngineApi) {
        const CHATTER_DB: &str = "BotChatter.db";
        let allowed = self.allowed();
        self.profiles = ProfileManager::default();
        self.phrases = Phrases::default();
        self.phrases.read(eng, CHATTER_DB, 0, allowed);
        self.profiles.find_voice_bank(CHATTER_DB);
        match eng.load_file("BotPackList.db") {
            None => {
                // A cvar that nobody registered still has its default text.
                let name = match &self.cvars {
                    Some(_) => self.cvar_string(eng, |c| c.profile_db).to_string(),
                    None => "BotProfile.db".to_string(),
                };
                self.profiles.init(eng, &name, allowed);
            }
            Some(list) => {
                let (mut rest, mut name) = (list.as_slice(), Vec::new());
                while let Some(after) = shared_parse(rest, &mut name) {
                    let name = gs_proto::text::decode(&name);
                    self.profiles.init(eng, &name, allowed);
                    rest = after;
                }
            }
        }
        for (bank, file) in self.profiles.voice_banks().iter().enumerate().skip(1) {
            self.phrases.read(eng, file, bank, allowed);
        }
        if allowed {
            commands::add_server_commands(eng);
        }
    }

    pub(crate) fn server_activate(&mut self, eng: &mut dyn EngineApi, freeze_time: f32) {
        self.map = MapKnowledge::default();
        self.learning = None;
        self.analysis_requested = false;
        self.load_map(eng);
        self.restart_round(eng, freeze_time);
        self.server_active = true;
        self.phrases.change_map();
    }

    pub(crate) fn server_deactivate(&mut self) {
        self.server_active = false;
    }

    /// The first call of a level reads the mesh, when bots are allowed.
    fn load_map(&mut self, eng: &mut dyn EngineApi) {
        if self.allowed() {
            self.map.load(eng, &self.phrases, true);
        }
    }

    /// The improved hostages need the mesh also where no bot is allowed.
    pub(crate) fn load_map_for_hostages(&mut self, eng: &mut dyn EngineApi) {
        self.map.load(eng, &self.phrases, false);
    }

    /// The place that a player at `pos` is in.
    pub(crate) fn place_at(&self, eng: &mut dyn EngineApi, pos: Vec3) -> Place {
        self.map.place_at(eng, &self.phrases, pos)
    }

    /// The name of a place, which is a title of the client with a `#` before it.
    pub(crate) fn place_name(&self, place: Place) -> Option<&[u8]> {
        let named = self.phrases.place_name(place);
        named.or_else(|| default_place_name(place))
    }

    /// m_isRoundOver has no copy here: it is the rules' `win_status`. Nothing in the original
    /// reads m_isRespawnStarted and m_canRespawn.
    pub(crate) fn restart_round(&mut self, eng: &mut dyn EngineApi, freeze_time: f32) {
        self.loose_bomb = None;
        self.is_bomb_planted = false;
        self.smokes.clear();
        self.last_seen_enemy_timestamp = -9999.9;
        self.earliest_bomb_plant_timestamp = crate::plus(eng.time(), eng.random_float(10.0, 30.0));
        self.bomb_defuser = None;
        self.radio_timestamps = Default::default();
        self.round_start_timestamp = eng.time() + freeze_time;
        self.is_defense_rushing = eng.random_float(0.0, 100.0) <= f64::from(33.3_f32);
        self.phrases.restart_round(&mut self.rand);
    }

    /// Unrounded: every caller compares or subtracts it on the x87 stack.
    pub(crate) fn elapsed_round_time(&self, now: f32) -> f64 {
        f64::from(now) - f64::from(self.round_start_timestamp)
    }

    /// Unrounded: every caller compares it on the x87 stack.
    pub(crate) fn bomb_time_left(&self, now: f32, c4_timer: i32) -> f64 {
        f64::from(c4_timer) - (f64::from(now) - f64::from(self.bomb_plant_timestamp))
    }

    /// The bomb lies on the ground as `bomb`, or somebody took it.
    pub(crate) fn set_loose_bomb(&mut self, eng: &mut dyn EngineApi, bomb: Option<u16>) {
        self.loose_bomb = None;
        if let Some((bomb, pos)) = bomb.and_then(|bomb| Some((bomb, eng.ent(bomb)?.origin))) {
            let level = &mut Level::of(eng, &self.phrases);
            self.loose_bomb = Some((bomb, self.map.nav.nearest_area(pos, false, level)));
        }
    }

    pub fn scenario(&self, eng: &dyn EngineApi) -> Scenario {
        if self.cvar(eng, |c| c.deathmatch) > 0.0 {
            Scenario::Deathmatch
        } else {
            self.map.scenario
        }
    }

    pub(crate) fn is_weapon_useable(&self, eng: &dyn EngineApi, id: i32) -> bool {
        id == WEAPON_C4 || self.is_class_useable(eng, weapon_class(id), id == WEAPON_SHIELDGUN)
    }

    pub(crate) fn is_armoury_useable(&self, eng: &dyn EngineApi, item: i32) -> bool {
        self.is_class_useable(eng, armoury_class(item), item == ARMOURY_SHIELD)
    }

    fn is_class_useable(&self, eng: &dyn EngineApi, class: WeaponClass, is_shield: bool) -> bool {
        let shield_fits = !is_shield || self.cvar(eng, |c| c.allow_shield) != 0.0;
        shield_fits && self.allows_class(eng, class)
    }

    /// The `bot_allow_` cvar of a class. Knives and unknown weapons are always allowed.
    fn allows_class(&self, eng: &dyn EngineApi, class: WeaponClass) -> bool {
        let pick: fn(&Cvars) -> CvarHandle = match class {
            WeaponClass::Shotgun => |c| c.allow_shotguns,
            WeaponClass::MachineGun => |c| c.allow_machine_guns,
            WeaponClass::Rifle => |c| c.allow_rifles,
            WeaponClass::SniperRifle => |c| c.allow_snipers,
            WeaponClass::SubMachineGun => |c| c.allow_sub_machine_guns,
            WeaponClass::Pistol => |c| c.allow_pistols,
            WeaponClass::Grenade => |c| c.allow_grenades,
            WeaponClass::None | WeaponClass::Knife => return true,
        };
        self.cvar(eng, pick) != 0.0
    }

    /// Whether a bot may buy no gun but a pistol.
    fn allows_only_pistols(&self, eng: &dyn EngineApi) -> bool {
        let off = |pick: fn(&Cvars) -> CvarHandle| self.cvar(eng, pick) == 0.0;
        off(|c| c.allow_shotguns)
            && off(|c| c.allow_sub_machine_guns)
            && off(|c| c.allow_rifles)
            && off(|c| c.allow_machine_guns)
            && off(|c| c.allow_shield)
            && off(|c| c.allow_snipers)
    }

    pub fn is_on_defense(&self, eng: &dyn EngineApi, player: &Player) -> bool {
        match self.scenario(eng) {
            Scenario::DefuseBomb => player.team == Some(Team::CounterTerrorist),
            Scenario::RescueHostages | Scenario::EscortVip => player.team == Some(Team::Terrorist),
            Scenario::Deathmatch | Scenario::Escape => false,
        }
    }

    pub fn is_on_offense(&self, eng: &dyn EngineApi, player: &Player) -> bool {
        !self.is_on_defense(eng, player)
    }

    pub fn is_important_player(&self, eng: &dyn EngineApi, player: &Player) -> bool {
        match self.scenario(eng) {
            Scenario::DefuseBomb => player.team == Some(Team::Terrorist) && player.has_c4,
            Scenario::EscortVip => player.team == Some(Team::CounterTerrorist) && player.is_vip,
            Scenario::RescueHostages | Scenario::Deathmatch | Scenario::Escape => false,
        }
    }

    /// 0 comes first, so a human goes before every bot.
    pub fn player_priority(&self, eng: &dyn EngineApi, player: &Player) -> u32 {
        match &player.bot {
            None => 0,
            Some(_) if self.is_important_player(eng, player) => 1,
            // CTs rescuing hostages have high priority
            Some(bot)
                if self.scenario(eng) == Scenario::RescueHostages
                    && player.team == Some(Team::CounterTerrorist)
                    && bot.body.escort_count > 0 =>
            {
                1
            }
            Some(bot) => 1 + bot.id,
        }
    }

    /// `event` counts from EVENT_START_RADIO_1, which is no message itself.
    pub fn radio_message_timestamp(&self, event: usize, team: Team) -> f32 {
        let last = self.radio_timestamps.get(event).filter(|_| event > 0);
        last.map_or(0.0, |times| times[radio_team(team)])
    }

    pub fn radio_message_interval(&self, now: f32, event: usize, team: Team) -> f32 {
        let last = self.radio_timestamps.get(event).filter(|_| event > 0);
        last.map_or(99_999_999.9, |times| now - times[radio_team(team)])
    }

    pub fn set_radio_message_timestamp(&mut self, now: f32, event: usize, team: Team) {
        let last = self.radio_timestamps.get_mut(event).filter(|_| event > 0);
        if let Some(times) = last {
            times[radio_team(team)] = now;
        }
    }
}

fn radio_team(team: Team) -> usize {
    usize::from(team != Team::Terrorist)
}
