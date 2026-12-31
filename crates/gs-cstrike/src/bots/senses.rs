//! The memory the minds read and write: what a bot knows of itself and of the round, what its
//! body does, and the path it follows.

use gs_hooks::surface::CvarHandle;
use gs_nav::{AreaId, NavLadder};

use super::events::Listener;
use super::gamestate::BombState;
use super::host::World;
use super::layout::shared;
use super::zones::Scenario;
use super::{body, util, Cvars};
use crate::consts::MOVETYPE_FLY;
use crate::player::signals::Signals;
use crate::player::{Player, Team};
use crate::rules::is_free_for_all;
use crate::weapons::alias::{weapon_class, WeaponClass};
use crate::weapons::base::{Weapon, WPNSTATE_USP_SILENCED};
use crate::weapons::m4a1::WPNSTATE_M4A1_SILENCED;
use crate::weapons::WeaponId;

/// A weapon with its silencer on.
const SILENCED: i32 = WPNSTATE_M4A1_SILENCED | WPNSTATE_USP_SILENCED;
/// MAX_POSTURE_STACK.
pub(super) const MAX_POSTURE_STACK: usize = 8;
/// MAX_PATH_LENGTH.
pub(super) const MAX_PATH_LENGTH: usize = 256;
/// The slots of the players, and slot 0 that nobody has.
pub(super) const SLOTS: usize = 33;

shared! {
    /// What a mind can read. Rust fills it before each call, and again when a function that
    /// the mind called changed something in it.
    struct Senses {
        time: f32,
        slot: i32,
        /// The number of the bot. A new bot in the slot has another one.
        id: i32,
        /// 1 for a Terrorist, 2 for a Counter-Terrorist, else 0.
        team: i32,
        /// `pev->flags`.
        flags: i32,
        x: f32,
        y: f32,
        z: f32,
        velocity_x: f32,
        velocity_y: f32,
        velocity_z: f32,
        /// GetEyePosition.
        eye_x: f32,
        eye_y: f32,
        eye_z: f32,
        max_speed: f32,
        water_level: i32,
        is_on_ladder: bool,
        is_blind: bool,
        health: f32,
        /// m_iFOV.
        fov: i32,
        account: i32,
        /// CUnifiedSignals: GetSignal and GetState.
        signal: i32,
        signal_state: i32,
        has_primary: bool,
        has_c4: bool,
        has_defuser: bool,
        is_vip: bool,
        has_shield: bool,
        has_grenade: bool,
        /// Any sniper rifle the bot carries.
        is_sniper: bool,
        primary_empty: bool,
        pistol_empty: bool,
        /// The weapon in the bot's hands, or 0.
        weapon: i32,
        /// Its WeaponClass.
        weapon_class: i32,
        weapon_clip: i32,
        /// GetActiveWeaponAmmoRatio.
        ammo_ratio: f32,
        is_out_of_ammo: bool,
        fires_under_water: bool,
        /// m_fInReload, and the same or m_fInSpecialReload.
        in_reload: bool,
        is_weapon_reloading: bool,
        is_silencer_on: bool,
        /// IsActiveWeaponRecoilHigh.
        is_recoil_high: bool,
        /// m_bResumeZoom.
        resumes_zoom: bool,
        is_shield_drawn: bool,
        next_secondary_attack: f32,
        skill: f32,
        teamwork: f32,
        aggression: f32,
        reaction_time: f32,
        attack_delay: f32,
        /// m_combatRange.
        combat_range: f32,
        prefers_silencer: bool,
        safe_time: f32,
        /// The last noise of an enemy that the bot noted: m_noisePosition, m_noiseArea,
        /// m_noisePriority, and m_noiseTimestamp, which is 0 for no noise.
        noise_x: f32,
        noise_y: f32,
        noise_z: f32,
        noise_area: i32,
        noise_priority: i32,
        noise_timestamp: f32,
        /// m_noiseCheckTimestamp and m_isNoiseTravelRangeChecked.
        noise_check_timestamp: f32,
        is_noise_checked: bool,
        /// What a human last said on the radio and the bot has not answered yet: a RADIO_ number
        /// of the scripts or 0 for nothing, when, who, and where that player was.
        order: i32,
        order_time: f32,
        order_subject: i32,
        order_x: f32,
        order_y: f32,
        order_z: f32,
        /// GetMorale, from -3 to 3.
        morale: i32,
        /// PrintIfWatched prints.
        is_watched: bool,
        bot_stop: f32,
        bot_traceview: f32,
        bot_zombie: f32,
        bot_freeze: f32,
        bot_mimic: f32,
        bot_walk: f32,
        has_mesh: bool,
        /// GameScenarioType.
        scenario: i32,
        /// GetElapsedRoundTime, unrounded.
        round_time: f64,
        /// m_roundStartTimestamp, for sums the original keeps unrounded on the x87 stack.
        round_start: f32,
        is_round_over: bool,
        is_freeze_period: bool,
        is_defense_rushing: bool,
        is_on_offense: bool,
        is_time_to_plant: bool,
        /// IsBombPlanted of the manager, which a CT that did not hear it knows too.
        is_bomb_planted: bool,
        bomb_plant_time: f32,
        /// GetBombTimeLeft, unrounded: every caller compares it on the x87 stack.
        bomb_time_left: f64,
        /// GetBombDefuser: the player that defuses the bomb now, or 0.
        bomb_defuser: i32,
        /// GetLooseBomb, or 0, and GetLooseBombArea.
        loose_bomb: i32,
        loose_bomb_area: i32,
        /// What the bot knows itself (CSGameState): IsRoundOver, IsBombPlanted,
        /// IsPlantedBombLocationKnown, IsLooseBombLocationKnown and GetPlantedBombsite, which
        /// is -1 for an unknown one.
        knows_round_over: bool,
        /// There are lines for `next_unsaid`.
        has_unsaid: bool,
        knows_bomb_planted: bool,
        knows_planted_bomb: bool,
        knows_loose_bomb: bool,
        planted_site: i32,
        enemies_remaining: i32,
        friends_remaining: i32,
    }
}

shared! {
    /// What the bot does, as the mind and the body both change it.
    struct Body {
        forward_speed: f32,
        strafe_speed: f32,
        vertical_speed: f32,
        buttons: i32,
        running: bool,
        crouching: bool,
        jump_timestamp: f32,
        /// The stances PushPostureContext keeps: 1 for running and 2 for crouching.
        postures: [i32; MAX_POSTURE_STACK],
        posture_count: i32,
        /// `pev->v_angle`.
        pitch: f32,
        yaw: f32,
        roll: f32,
        /// m_lastKnownArea, or 0.
        last_known_area: i32,
        /// m_spotEncounter: an area, or 0, and the number of the way through it.
        encounter_area: i32,
        encounter_index: i32,
        /// m_hostageEscortCount.
        escort_count: i32,
        /// m_isAttacking: the Attack state overrides the state machine.
        is_attacking: bool,
        /// The player that the bot follows, or 0.
        leader: i32,
        /// The state of the mind, a number of `lua/bots/mind.lua`, for the tests.
        state: i32,
        /// m_blindMoveDir: the NavRelativeDirType a blind bot moves to.
        blind_move_dir: i32,
        /// m_blindFire: a blind bot fires.
        blind_fire: bool,
        /// m_attackedTimestamp: when an enemy last hurt the bot.
        attacked_timestamp: f32,
        /// m_attacker: the enemy that did it, or 0. It may be dead since.
        attacker: i32,
        /// m_enemy: the player that the bot fights or keeps an eye on, or 0.
        enemy: i32,
        /// m_taskEntity: the player that the bot chases, or 0. Only the task
        /// MOVE_TO_LAST_KNOWN_ENEMY_POSITION has one.
        chased: i32,
        /// m_lastSawEnemyTimestamp.
        last_saw_enemy: f32,
        /// What the last look at the other players found: m_nearbyEnemyCount,
        /// m_nearbyFriendCount, m_closestVisibleHumanFriend and m_bomber (0 for none), and
        /// m_isEnemySniperVisible.
        nearby_enemies: i32,
        nearby_friends: i32,
        human_friend: i32,
        bomber: i32,
        sees_sniper: bool,
        /// m_enemyPlace: the place where most of the enemies are that the last look found, or 0.
        enemy_place: i32,
        is_threat_reloading: bool,
        is_threat_shielded: bool,
    }
}

shared! {
    /// The result of a function that has more than one.
    struct Answer {
        x: f32,
        y: f32,
        z: f32,
        /// The Z of the plane a trace hit.
        normal_z: f32,
        /// The length of a new path, or the next node of one.
        count: i32,
    }
}

shared! {
    /// CNavLadder, as `read_ladder` copies it.
    struct Ladder {
        top_x: f32,
        top_y: f32,
        top_z: f32,
        bottom_x: f32,
        bottom_y: f32,
        bottom_z: f32,
        /// NavDirType: where somebody on the ladder has the back to.
        direction: i32,
        entity: i32,
        top_forward: i32,
        top_left: i32,
        top_right: i32,
        top_behind: i32,
    }
}

/// The length of a column of `Paths`.
const PATH_ROOM: usize = SLOTS * MAX_PATH_LENGTH;

shared! {
    /// m_path of each slot: node `i` of slot `s` is at `s * 256 + i` of each column.
    struct Paths {
        x: [f32; PATH_ROOM],
        y: [f32; PATH_ROOM],
        z: [f32; PATH_ROOM],
        area: [i32; PATH_ROOM],
        /// The attributes of the area.
        attributes: [i32; PATH_ROOM],
        /// The ladder the path takes to the node, or 0.
        ladder: [i32; PATH_ROOM],
        /// NavTraverseType: how the path reaches the node.
        how: [i32; PATH_ROOM],
    }
}

impl Body {
    pub(super) fn reset_command(&mut self) {
        self.forward_speed = 0.0;
        self.strafe_speed = 0.0;
        self.vertical_speed = 0.0;
        self.buttons = 0;
    }

    /// Returns false when there was no stance to go back to.
    pub(super) fn pop_posture(&mut self) -> bool {
        // A script can write any number here.
        let last = usize::try_from(i64::from(self.posture_count) - 1);
        let Some(&posture) = last.ok().and_then(|last| self.postures.get(last)) else {
            self.running = true;
            self.crouching = false;
            return false;
        };
        self.posture_count -= 1;
        self.running = posture & 1 != 0;
        self.crouching = posture & 2 != 0;
        true
    }
}

impl Default for Body {
    fn default() -> Body {
        // SAFETY: zero is a value of each field.
        let zero: Body = unsafe { std::mem::zeroed() };
        Body {
            running: true,
            ..zero
        }
    }
}

impl Default for Ladder {
    fn default() -> Ladder {
        // SAFETY: as above.
        unsafe { std::mem::zeroed() }
    }
}

impl Ladder {
    pub(super) fn of(ladder: &NavLadder) -> Ladder {
        let [top_x, top_y, top_z] = ladder.top;
        let [bottom_x, bottom_y, bottom_z] = ladder.bottom;
        let number = |area: Option<AreaId>| area.map_or(0, |area| area.number() as i32);
        Ladder {
            top_x,
            top_y,
            top_z,
            bottom_x,
            bottom_y,
            bottom_z,
            direction: ladder.dir as i32,
            entity: ladder.entity.into(),
            top_forward: number(ladder.top_forward),
            top_left: number(ladder.top_left),
            top_right: number(ladder.top_right),
            top_behind: number(ladder.top_behind),
        }
    }
}

impl Senses {
    /// Reads all of it. `full` is for a think that decides, which also needs the numbers of
    /// players left.
    pub(super) fn fill(&mut self, world: &World<'_>, ent: u16, full: bool) -> Option<()> {
        let World { state, actors, eng } = world;
        let (eng, players) = (&**eng, &*actors.players);
        let (v, player) = (eng.ent(ent)?, players.get(&ent)?);
        let bot = player.bot.as_ref()?;
        let manager = &state.bots;
        let cvar = |pick: fn(&Cvars) -> CvarHandle| manager.cvar(eng, pick);
        self.time = eng.time();
        self.slot = ent.into();
        self.id = bot.id as i32;
        self.team = team_number(player);
        self.flags = v.flags as i32;
        [self.x, self.y, self.z] = v.origin;
        [self.velocity_x, self.velocity_y, self.velocity_z] = v.velocity;
        [self.eye_x, self.eye_y, self.eye_z] = [0, 1, 2].map(|i| v.origin[i] + v.view_ofs[i]);
        self.max_speed = v.maxspeed;
        self.water_level = v.waterlevel;
        self.is_on_ladder = v.movetype == MOVETYPE_FLY;
        self.is_blind = player.blind_until_time > self.time;
        self.health = v.health;
        self.fov = player.hud.fov;
        self.account = player.account;
        let signals: &Signals = &player.signals;
        (self.signal, self.signal_state) =
            (signals.get_signal() as i32, signals.get_state() as i32);
        self.has_primary = player.has_primary;
        self.has_c4 = player.has_c4;
        self.has_defuser = player.has_defuser;
        self.is_vip = player.is_vip;
        self.has_shield = player.owns_shield;
        self.is_shield_drawn = player.shield_drawn;

        self.has_grenade = player.items[body::GRENADE_SLOT].is_some();
        self.is_sniper = false;
        for first in player.items {
            let mut item = first;
            while let Some(weapon) = item.and_then(|item| state.weapons.get(item)) {
                self.is_sniper |= weapon_class(weapon.id as i32) == WeaponClass::SniperRifle;
                item = weapon.next;
            }
        }
        self.primary_empty = body::is_primary_weapon_empty(state, player);
        self.pistol_empty = body::is_pistol_empty(state, player);
        let weapon: Option<&Weapon> = player.active.and_then(|item| state.weapons.get(item));
        let id = weapon.map_or(WeaponId::None, |w| w.id) as i32;
        self.weapon = id;
        self.weapon_class = weapon_class(id) as i32;
        self.weapon_clip = weapon.map_or(-1, |w| w.clip);
        self.ammo_ratio = body::active_weapon_ammo_ratio(state, player);
        self.is_out_of_ammo = body::is_active_weapon_out_of_ammo(state, player);
        self.fires_under_water = weapon.is_none_or(|w| body::fires_under_water(&state.registry, w));
        self.in_reload = weapon.is_some_and(|w| w.in_reload);
        self.is_weapon_reloading = weapon.is_some_and(|w| w.in_reload || w.in_special_reload != 0);
        self.is_silencer_on = weapon.is_some_and(|w| w.weapon_state & SILENCED != 0);
        self.is_recoil_high = weapon.is_some_and(body::is_recoil_high);
        self.resumes_zoom = player.resume_zoom;
        self.next_secondary_attack = weapon.map_or(0.0, |w| w.next_secondary_attack);

        let profile = &bot.profile;
        self.skill = profile.skill;
        self.teamwork = profile.teamwork;
        self.aggression = profile.aggression;
        self.reaction_time = profile.reaction_time;
        self.attack_delay = profile.attack_delay;
        self.combat_range = bot.combat_range;
        self.prefers_silencer = profile.prefers_silencer;
        self.safe_time = bot.safe_time;
        if let Some(Listener { noise, order, .. }) = manager.listeners.get(&ent) {
            [self.noise_x, self.noise_y, self.noise_z] = noise.pos;
            self.noise_area = noise.area.map_or(0, |area| area.number() as i32);
            self.noise_priority = noise.priority as i32;
            self.noise_timestamp = noise.timestamp;
            self.noise_check_timestamp = noise.check_timestamp;
            self.is_noise_checked = noise.is_range_checked;
            self.order = order.map_or(0, |order| order.event);
            if let Some(order) = order {
                self.order_time = order.time;
                self.order_subject = order.subject.map_or(0, i32::from);
                [self.order_x, self.order_y, self.order_z] = order.pos;
            }
        }
        self.morale = manager.morale(eng, bot) as i32 - 3;
        self.is_watched = body::watches_bots(eng);
        self.bot_stop = cvar(|c| c.stop);
        self.bot_traceview = cvar(|c| c.traceview);
        self.bot_zombie = cvar(|c| c.zombie);
        self.bot_freeze = cvar(|c| c.freeze);
        self.bot_mimic = cvar(|c| c.mimic);
        self.bot_walk = cvar(|c| c.walk);

        self.has_mesh = manager.map.nav.is_valid();
        self.scenario = match manager.scenario(eng) {
            Scenario::Deathmatch => 0,
            Scenario::DefuseBomb => 1,
            Scenario::RescueHostages => 2,
            Scenario::EscortVip => 3,
            Scenario::Escape => 4,
        };
        self.round_time = manager.elapsed_round_time(eng.time());
        self.round_start = manager.round_start_timestamp;
        self.is_round_over = actors.rules.is_round_over();
        self.is_freeze_period = actors.rules.freeze_period;
        self.is_defense_rushing = manager.is_defense_rushing;
        self.is_on_offense = manager.is_on_offense(eng, player);
        self.is_time_to_plant = eng.time() >= manager.earliest_bomb_plant_timestamp;
        self.is_bomb_planted = manager.is_bomb_planted;
        self.bomb_plant_time = manager.bomb_plant_timestamp;
        self.bomb_time_left = manager.bomb_time_left(self.time, actors.rules.c4_timer);
        self.bomb_defuser = manager.bomb_defuser.map_or(0, i32::from);
        let (bomb, area) = manager.loose_bomb.unwrap_or_default();
        self.loose_bomb = bomb.into();
        self.loose_bomb_area = area.map_or(0, |area| area.number() as i32);
        if let Some(knows) = manager.knowledge(ent) {
            self.knows_round_over = knows.is_round_over;
            self.knows_bomb_planted = knows.bomb == BombState::Planted;
            self.knows_planted_bomb = knows.knows_planted_bomb();
            self.knows_loose_bomb = knows.knows_loose_bomb();
            self.planted_site = knows.planted_site().map_or(-1, i32::from);
        }
        self.has_unsaid = !manager.unsaid.is_empty();
        if full {
            (self.enemies_remaining, self.friends_remaining) = (0, 0);
            // In a free-for-all everybody is an enemy, also the bot itself.
            let free_for_all = is_free_for_all(eng);
            for (other, friend) in util::in_game(eng, players) {
                if other == ent && !free_for_all || !util::is_alive(eng, other) {
                    continue;
                }
                if !free_for_all && friend.team == player.team {
                    self.friends_remaining += 1;
                } else {
                    self.enemies_remaining += 1;
                }
            }
        }
        Some(())
    }
}

/// The number of a player's team.
pub(super) fn team_number(player: &Player) -> i32 {
    match player.team {
        Some(Team::Terrorist) => 1,
        Some(Team::CounterTerrorist) => 2,
        _ => 0,
    }
}
