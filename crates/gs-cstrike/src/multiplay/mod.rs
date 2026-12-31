//! The round clock and the round money of CHalfLifeMultiplay: freeze time, round time, the time-out
//! round ends, TerminateRound, CheckRestartRound and RestartRound.

mod balance;
pub(crate) mod carrier;
pub(crate) mod cleanup;
mod commands;
mod cvars;
pub(crate) mod data;
pub(crate) mod death;
pub(crate) mod end;
mod gameover;
mod mapvote;
pub(crate) use end::{broadcast, event};
mod money;
#[cfg(test)]
mod round_hook_tests;
pub(crate) mod team;
#[cfg(test)]
mod tests;
mod vip;
mod win;
pub(crate) use win::{check_training_win_conditions, is_dormant};

use std::collections::BTreeMap;

use gs_hooks::surface::{CvarRef, EngineApi, EntField, MsgDest};

use crate::bots::body::Morale;
use crate::bots::BotManager;
use crate::entity::GameState;
use crate::kind::UseType;
use crate::player::hud::{self, HUD_PRINTCENTER, HUD_PRINTCONSOLE};
use crate::player::money as player_money;
use crate::player::radio::{radio, Voice};
use crate::player::spawn::{reset_max_speed, round_respawn};
use crate::player::{HudState, Ids, Joining, Msg, Player, Team, HIDEHUD_TIMER, HIDEHUD_WEAPONS};
use crate::util_log_printf;
pub(crate) use commands::console_command;
use cvars::RoundTimes;
pub(crate) use cvars::{cvars, game_init, Cvars};
use money::LOSER_BONUS_DEFAULT;
use team::scenario;

/// The seconds the round time is pushed past the time-out round end.
const ROUND_END_HOLD: f32 = 60.0;
/// The sentence of the freeze end, one of four picked with RANDOM_LONG(0, 3) and told to both
/// teams.
fn freeze_end_sentence(eng: &mut dyn EngineApi) -> &'static str {
    match eng.random_long(0, 3) {
        0 => "%!MRAD_MOVEOUT",
        1 => "%!MRAD_LETSGO",
        2 => "%!MRAD_LOCKNLOAD",
        _ => "%!MRAD_GO",
    }
}

/// `WINSTATUS_*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WinStatus {
    None,
    Cts,
    Terrorists,
    Draw,
}

/// The map entities CheckMapConditions finds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MapFlags {
    /// `m_bMapHasBombTarget`: a func_bomb_target, or an info_bomb_target.
    bomb_target: bool,
    /// `m_bMapHasBombZone`: a func_bomb_target only.
    bomb_zone: bool,
    /// `m_bMapHasEscapeZone`.
    escape_zone: bool,
    /// `m_bMapHasVIPSafetyZone`.
    vip_zone: bool,
    /// `m_bMapHasBuyZone`: a func_buyzone (CheckMapConditions).
    buy_zone: bool,
    /// `m_bMapHasRescueZone`: a func_hostage_rescue.
    rescue_zone: bool,
}

/// The round state of CHalfLifeMultiplay. The flags are not exclusive, as in the original: a round
/// can end during the freeze and OnRoundFreezeEnd still fires during the restart delay.
pub struct Rules {
    /// CHalfLifeTraining replaces only the virtuals; the rest of this CHalfLifeMultiplay state and
    /// its methods stay in force.
    training: bool,
    /// CHalfLifeTraining's FillAccountTime, fInBuyArea, fVisitedBuyArea and fVGUIMenus.
    training_fill_account_time: f32,
    training_in_buy_area: bool,
    training_visited_buy_area: bool,
    training_vgui_menus: bool,
    /// sv_clienttrace, g_psv_clienttrace. GameDLLInit looks up the engine cvar; it does not attempt
    /// a second registration.
    clienttrace: CvarRef<'static>,
    pub(crate) cvars: Cvars,
    /// `m_bFreezePeriod`.
    pub(crate) freeze_period: bool,
    /// `m_iC4Timer`: the fuse of a planted bomb, in seconds (cvars.rs).
    pub(crate) c4_timer: i32,
    /// `m_bBombDropped`: the bomb is on the ground, not planted.
    pub(crate) bomb_dropped: bool,
    /// A C4 grenade is in the world: the scan IsBombPlanted makes. It is set at the plant and made
    /// again in each frame, for the bomb that has gone.
    pub(crate) bomb_planted: bool,
    /// A C4 grenade that has not blown is in the world, whatever the map is: the scan of
    /// TeamExterminationCheck. Kept as `bomb_planted` is.
    pub(crate) bomb_live: bool,
    /// `m_bTargetBombed`: the planted bomb has exploded at a bomb target.
    pub(crate) target_bombed: bool,
    /// `m_bBombDefused`: the planted bomb was defused.
    pub(crate) bomb_defused: bool,
    /// `m_iC4Guy`: the place in the Terrorists' rotation that gets the C4.
    pub(crate) c4_guy: i32,
    /// `m_iRoundTime`: mp_roundtime in seconds, clamped.
    round_time: i32,
    /// `m_iIntroRoundTime`: the freeze time of a restart, mp_freezetime clamped.
    intro_round_time: i32,
    /// `m_iRoundTimeSecs`: the length of the current phase.
    round_time_secs: i32,
    /// `m_fRoundStartTime`: the server time the phase started.
    round_start_time: f32,
    /// `m_fRoundStartTimeReal`: the same, but a round that went past its time keeps it.
    round_start_time_real: f32,
    /// `m_fRestartRoundTime`: 0 when no restart is due.
    pub(crate) restart_round_time: f32,
    /// `m_iHostagesRescued`: the hostages rescued this round.
    pub(crate) hostages_rescued: i32,
    /// `m_iRoundWinStatus`.
    win_status: WinStatus,
    /// `m_iNumCTWins`.
    pub(crate) ct_wins: i32,
    /// `m_iNumTerroristWins`.
    pub(crate) t_wins: i32,
    /// `m_iStoredSpectValue`: the allow_spectators value last sent.
    stored_spect_value: i32,
    /// `m_iForceCameraCache`, `m_iForceChaseCamCache`, `m_fFadeToBlackCache`.
    force_cam: [f32; 3],
    /// `m_fNextPeriodicThink`.
    next_periodic_think: f32,
    /// `m_bMapHasCameras`: how many trigger_cameras CheckLevelInitialized found. None, which is the
    /// -1 of the original, until the first Think of a map.
    pub(crate) map_cameras: Option<usize>,
    /// The map entities CheckMapConditions found.
    map: MapFlags,
    /// `m_iLoserBonus`: the loser bonus of the next round.
    loser_bonus: i32,
    /// `m_iAccountCT` and `m_iAccountT`: the team money the next round pays.
    pub(crate) account_ct: i32,
    account_t: i32,
    /// `m_iNumConsecutiveCTLoses` and `m_iNumConsecutiveTerroristLoses`.
    consec_ct_loses: i32,
    consec_t_loses: i32,
    /// `m_bCompleteReset`: the next restart resets the match (sv_restart).
    complete_reset: bool,
    /// `m_iNumCT` and `m_iNumTerrorist`: the CT and T players, from the last count.
    pub(crate) num_ct: i32,
    pub(crate) num_t: i32,
    /// `m_iNumEscapers`, `m_iHaveEscaped` and `m_iNumEscapeRounds`.
    pub(super) num_escapers: i32,
    have_escaped: i32,
    num_escape_rounds: i32,
    /// `m_iTotalGunCount`, `m_iTotalGrenadeCount` and `m_iTotalArmourCount`: the armoury
    /// items the map placed, counted at each armoury's first restart (armoury.rs).
    pub(crate) armoury_totals: crate::armoury::Totals,
    /// `m_iLimitTeams`: the team size limit of ReadMultiplayCvars, as of the last read.
    limit_teams: i32,
    /// `m_iNumSpawnableCT` and `m_iNumSpawnableTerrorist`: the players who are not in the
    /// appearance menu.
    num_spawnable_ct: i32,
    num_spawnable_t: i32,
    /// `m_bGameStarted`: the first round has begun (NeededPlayersCheck).
    game_started: bool,
    /// `m_bNeededPlayers`: the round is not scored, as no team had a player to spawn.
    needed_players: bool,
    /// `m_iUnBalancedRounds`: the rounds in a row the teams were two or more players apart.
    unbalanced_rounds: i32,
    /// `m_fMaxIdlePeriod`: the seconds without a button change after which PreThink kicks a player.
    pub(crate) max_idle_period: f32,
    /// `m_bGameOver`: the intermission has begun (GoToIntermission).
    game_over: bool,
    /// `m_flIntermissionStartTime` and `m_flIntermissionEndTime`.
    intermission_start: f32,
    intermission_end: f32,
    /// `m_iEndIntermissionButtonHit`: a player pressed a button in the intermission.
    end_intermission_button_hit: bool,
    /// `m_flGameStartTime`: the server time the match, or the last complete reset, began.
    game_start_time: f32,
    /// `m_iTotalRoundsPlayed`.
    total_rounds_played: i32,
    /// `m_iMaxRounds` and `m_iMaxRoundsWon`: mp_maxrounds and mp_winlimit, as the constructor
    /// and the complete reset read them.
    max_rounds: i32,
    max_rounds_won: i32,
    /// `m_iRoundWinDifference`: mp_windifference, read by the constructor only.
    round_win_difference: i32,
    /// `m_pVIP`, `m_iConsecutiveVIP`, `m_iLastPick` and `m_pVIPQueue`.
    vip: Option<u16>,
    consecutive_vip: i32,
    last_vip_pick: i32,
    vip_queue: [Option<u16>; vip::MAX_VIP_QUEUES],
    /// What the bots have not heard of yet.
    pub(crate) news: Vec<RoundNews>,
    /// What the bots want to say about the end of the round.
    pub(crate) unsaid: Vec<crate::bots::voice::Unsaid>,
    /// CCSBotManager::m_roundStartTimestamp, which the winners' chatter at the round end reads.
    pub(crate) bot_round_start: f32,
    /// EndRoundMessage asked for the "game_round_end" targets (the game additions), which the game
    /// fires once the call is done.
    pub(crate) fire_round_end: bool,
    /// `m_iMapVotes`: the votes for each map of the map cycle.
    map_votes: [i32; mapvote::MAX_VOTE_MAPS],
    /// `m_flTimeLimit`: when the map ends, as the last check of the time limit saw it.
    pub(crate) time_limit: f32,
}

/// What the end of a round tells the bots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RoundNews {
    Won(Team),
    Draw,
    HostagesRescued,
}

/// The idle kick period the constructor and RestartRound set: mp_autokick_timeout when it is
/// above 0, else twice the round time, which counts as a minute at least.
fn idle_period(eng: &dyn EngineApi, cvars: &Cvars, round_time: i32) -> f32 {
    let timeout = eng.cvar_get_float(CvarRef::Handle(cvars.autokick_timeout));
    if timeout > 0.0 {
        timeout
    } else {
        (round_time.max(60) * 2) as f32
    }
}

/// sv_accelerate, sv_friction and sv_stopspeed, which RestartRound and Think hold at these values.
const MOVE_CVARS: [(&str, f32); 3] = [
    ("sv_accelerate", 5.0),
    ("sv_friction", 4.0),
    ("sv_stopspeed", 75.0),
];

impl Rules {
    /// The CHalfLifeMultiplay constructor, up to InstallBotControl. The worldspawn of factory.rs
    /// calls it, as the first entity of a map, so server.cfg comes too late for what only the
    /// constructor reads. `read_win_difference` is the rest.
    pub(crate) fn new(eng: &mut dyn EngineApi, cvars: Cvars) -> Self {
        let max_rounds = cvars::read_counter(eng, cvars.maxrounds);
        let max_rounds_won = cvars::read_counter(eng, cvars.winlimit);
        let spectators = eng.cvar_get_float(CvarRef::Handle(cvars.allow_spectators)) as i32;
        let times = cvars::read_multiplay_cvars(eng, &cvars);
        let mut rules = Self::built(cvars, times, spectators);
        // The engine has this cvar (CVAR_GET_POINTER).
        rules.clienttrace = CvarRef::Name("sv_clienttrace");
        rules.max_idle_period = idle_period(eng, &cvars, rules.round_time);
        rules.max_rounds = max_rounds;
        rules.max_rounds_won = max_rounds_won;
        rules
    }

    /// The CHalfLifeTraining object first constructs CHalfLifeMultiplay, then runs its own
    /// constructor.
    pub(crate) fn training(eng: &mut dyn EngineApi, cvars: Cvars) -> Self {
        let mut rules = Self::new(eng, cvars);
        rules.training = true;
        rules
    }

    /// `CHalfLifeTraining::IsMultiplayer` is FALSE; CHalfLifeMultiplay's is TRUE.
    pub(crate) fn is_multiplayer(&self) -> bool {
        !self.training
    }

    /// `CHalfLifeTraining::IsDeathmatch` is FALSE; CHalfLifeMultiplay's is TRUE.
    pub(crate) fn is_deathmatch(&self) -> bool {
        !self.training
    }

    pub(crate) fn hostage_died(&self, eng: &mut dyn EngineApi) {
        if !self.is_multiplayer() {
            let finished = eng.time() + 3.0;
            if let Some(player) = eng.ent_mut(1) {
                player.radsuit_finished = finished;
            }
        }
    }

    pub(crate) fn training_player_think(
        &mut self,
        state: &mut GameState,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        ent: u16,
        hooks: &gs_hooks::CombatHooks,
    ) {
        if self.is_multiplayer() {
            return;
        }
        let now = eng.time();
        let (radsuit_finished, scale, ideal_yaw) = eng.ent(ent).map_or((0.0, 0.0, 0.0), |v| {
            (v.radsuit_finished, v.scale, v.ideal_yaw)
        });
        if radsuit_finished != 0.0 && now > radsuit_finished {
            // SERVER_COMMAND, not a client command.
            eng.server_command("reload\n");
        }
        let Some(player) = players.get_mut(&ent) else {
            return;
        };
        if player.account == 0 && scale != 0.0 {
            player.account = scale as i32;
        }
        if player.team.is_none() && !player.spectator {
            crate::weapons::c4::set_progress_bar_time(eng, players, ids, ent, 0);
            if let Some(player) = players.get_mut(&ent) {
                player.has_defuser = ideal_yaw != 0.0;
            }
        }
        self.hostages_rescued = 0;
        self.round_time_secs = (now + 1.0) as i32;
        self.freeze_period = false;
        self.game_over = false;

        let Some(player) = players.get_mut(&ent) else {
            return;
        };
        player.team = Some(Team::CounterTerrorist);
        player.spectator = false;
        player.can_shoot = true;
        player.last_movement = now;
        if player.active.is_some() {
            player.hud.hide_hud &= !HIDEHUD_WEAPONS;
        } else {
            player.hud.hide_hud |= HIDEHUD_WEAPONS;
        }
        if !player.vgui_menus && self.training_vgui_menus {
            player.vgui_menus = true;
        }
        // HasNamedPlayerItem and the C4 ammo test. The original branch dereferences m_pActiveItem
        // without checking it; maps and plugins can leave an absent active item here, so only
        // remove it when it is a live C4 row.
        let c4_ammo = state.registry.ammo_index(Some("C4"));
        let (has_c4, ammo, active) = (
            crate::weapons::inventory::has_player_item(state, player, crate::weapons::WeaponId::C4),
            usize::try_from(c4_ammo)
                .ok()
                .and_then(|index| player.ammo.get(index))
                .copied()
                .unwrap_or(0),
            player.active,
        );
        if has_c4 {
            if ammo <= 0 {
                player.has_c4 = false;
                let active_c4 = active.filter(|&item| {
                    state
                        .weapons
                        .get(item)
                        .is_some_and(|weapon| weapon.id == crate::weapons::WeaponId::C4)
                });
                if let Some(item) = active_c4 {
                    if let Some(v) = eng.ent_mut(ent) {
                        v.weapons &= !(1_i32 << crate::weapons::WeaponId::C4 as u8);
                    }
                    crate::weapons::inventory::remove_player_item(
                        state, eng, self, ent, player, item, hooks,
                    );
                    crate::weapons::base::drop_item(state, eng, hooks, item);
                }
            } else {
                player.has_c4 = true;
            }
        }
        // Every planted bomb with a current target is considered to be defusing in training.
        for grenade in state.grenades.values_mut() {
            if let Some(c4) = grenade.c4.as_mut().filter(|c4| c4.target.is_some()) {
                c4.start_defuse = true;
            }
        }
        let in_buy = player.signals.get_state() & crate::buy::SIGNAL_BUY != 0;
        if in_buy {
            if !self.training_in_buy_area {
                self.training_fill_account_time = 1.0;
                if !self.training_visited_buy_area {
                    hud::status_icon_lit(
                        eng,
                        MsgDest::One(ent),
                        ids,
                        crate::player::hud::STATUSICON_FLASH,
                        "buyzone",
                        [0, 160, 0],
                    );
                }
            }
            self.training_in_buy_area = true;
            if player.account < 16_000 && self.training_fill_account_time == 0.0 {
                self.training_fill_account_time = now + 5.0;
            }
            if self.training_fill_account_time != 0.0 && now > self.training_fill_account_time {
                if !self.training_visited_buy_area {
                    eng.message(MsgDest::One(ent), ids.get(Msg::BlinkAcct), &[3]);
                    hud::status_icon_lit(
                        eng,
                        MsgDest::One(ent),
                        ids,
                        crate::player::hud::STATUSICON_SHOW,
                        "buyzone",
                        [0, 160, 0],
                    );
                    self.training_visited_buy_area = true;
                }
                let amount = 16_000 - player.account;
                player_money::add_account(
                    player,
                    eng,
                    ids,
                    ent,
                    amount,
                    crate::player::money::RewardType::None,
                    true,
                    hooks,
                );
                self.training_fill_account_time = 0.0;
            }
        } else if self.training_in_buy_area && self.training_visited_buy_area {
            self.training_in_buy_area = false;
        }
        if let Some(v) = eng.ent_mut(ent) {
            v.scale = player.account as f32;
            v.ideal_yaw = f32::from(player.has_defuser);
        }
        // CHalfLifeTraining tells the bot manager about this each think, even though it has
        // already made the player a CT above.
        state.bots.on_player_event(
            hooks,
            eng,
            ent,
            crate::bots::events::Deed::Silent {
                event: crate::bots::events::event::PLAYER_CHANGED_TEAM,
                other: None,
            },
        );
    }

    /// This runs at CBasePlayer::Spawn's PlayerSpawn call site. It returns true after the
    /// training preparation that must recursively enter the complete CBasePlayer::Spawn.
    pub(crate) fn training_player_spawn(
        &mut self,
        player: &mut Player,
        eng: &mut dyn EngineApi,
        ent: u16,
    ) -> bool {
        if self.is_multiplayer() {
            return false;
        }
        if player.not_killed {
            return false;
        }
        self.training_in_buy_area = true;
        self.training_visited_buy_area = false;
        self.training_fill_account_time = 0.0;
        player.joining = Joining::Joined;
        player.team = Some(Team::CounterTerrorist);
        player.spectator = false;
        player.not_killed = true;
        player.model = crate::player::ModelName::Urban;
        self.training_vgui_menus = player.vgui_menus;
        if let Some(v) = eng.ent_mut(ent) {
            v.body = 0;
        }
        // CHalfLifeTraining sets the generic player model before it gives map equipment and
        // recursively enters CBasePlayer::Spawn.
        eng.set_model(ent, "models/player.mdl");
        true
    }

    /// The last cvar the constructor reads. Nothing reads it again for the map.
    pub(crate) fn read_win_difference(&mut self, eng: &mut dyn EngineApi) {
        self.round_win_difference = cvars::read_win_difference(eng, self.cvars.win_difference);
    }

    /// The fields the constructor leaves, given the cvars it read.
    fn built(cvars: Cvars, times: RoundTimes, spectators: i32) -> Self {
        Rules {
            training: false,
            training_fill_account_time: 0.0,
            training_in_buy_area: false,
            training_visited_buy_area: false,
            training_vgui_menus: false,
            cvars,
            clienttrace: CvarRef::Name("sv_clienttrace"),
            freeze_period: true,
            c4_timer: times.c4_timer,
            bomb_dropped: false,
            bomb_planted: false,
            bomb_live: false,
            target_bombed: false,
            bomb_defused: false,
            c4_guy: 0,
            round_time: times.round_time,
            intro_round_time: times.intro_round_time,
            // The constructor adds 2 to the freeze time of the first round.
            round_time_secs: times.intro_round_time + 2,
            round_start_time: 0.0,
            round_start_time_real: 0.0,
            restart_round_time: 0.0,
            win_status: WinStatus::None,
            ct_wins: 0,
            t_wins: 0,
            stored_spect_value: spectators,
            // The constructor leaves these unset. original has no defined value on the first map;
            // NaN makes its first frame send ForceCam. See `keep_camera_values_of` for a later map.
            force_cam: [f32::NAN; 3],
            next_periodic_think: 0.0,
            map_cameras: None,
            map: MapFlags::default(),
            // m_iLoserBonus = REWARD_LOSER_BONUS_DEFAULT.
            loser_bonus: LOSER_BONUS_DEFAULT,
            account_ct: 0,
            account_t: 0,
            hostages_rescued: 0,
            consec_ct_loses: 0,
            consec_t_loses: 0,
            complete_reset: false,
            num_ct: 0,
            num_t: 0,
            num_escapers: 0,
            have_escaped: 0,
            num_escape_rounds: 0,
            armoury_totals: crate::armoury::Totals::default(),
            limit_teams: times.limit_teams,
            num_spawnable_ct: 0,
            num_spawnable_t: 0,
            game_started: false,
            needed_players: false,
            unbalanced_rounds: 0,
            max_idle_period: 0.0,
            game_over: false,
            intermission_start: 0.0,
            intermission_end: 0.0,
            end_intermission_button_hit: false,
            game_start_time: 0.0,
            total_rounds_played: 0,
            max_rounds: 0,
            max_rounds_won: 0,
            round_win_difference: 1,
            vip: None,
            consecutive_vip: 0,
            last_vip_pick: 1,
            vip_queue: [None; vip::MAX_VIP_QUEUES],
            news: Vec::new(),
            unsaid: Vec::new(),
            bot_round_start: 0.0,
            fire_round_end: false,
            map_votes: [0; mapvote::MAX_VOTE_MAPS],
            time_limit: 0.0,
        }
    }

    /// The cvars are read again, then the map entities are found. The second read does not add 2
    /// to the freeze time, so only the first round of a map is 2 s longer. CheckMapInfo has
    /// nothing to do: the buy check reads the info_map_parameters itself.
    pub(crate) fn activate(&mut self, eng: &mut dyn EngineApi, hooks: &gs_hooks::CombatHooks) {
        let times = cvars::read_multiplay_cvars(eng, &self.cvars);
        self.round_time = times.round_time;
        self.intro_round_time = times.intro_round_time;
        self.limit_teams = times.limit_teams;
        self.c4_timer = times.c4_timer;
        self.check_map_conditions(eng, hooks);
    }

    /// A func_bomb_target, else an info_bomb_target, makes a bomb target; the zones are found by
    /// class.
    pub(crate) fn check_map_conditions(
        &mut self,
        eng: &mut dyn EngineApi,
        hooks: &gs_hooks::CombatHooks,
    ) {
        // CHalfLifeTraining::CheckMapConditions is empty.
        if !self.is_multiplayer() {
            return;
        }
        hooks
            .check_map_conditions
            .dispatch(&mut (), eng, |_, eng| self.check_map_conditions_port(eng));
    }

    fn check_map_conditions_port(&mut self, eng: &mut dyn EngineApi) {
        let found = |eng: &mut dyn EngineApi, class: &str| {
            eng.find_entity_by_string(None, EntField::ClassName, class)
                .is_some()
        };
        self.map = MapFlags {
            bomb_target: found(eng, "func_bomb_target") || found(eng, "info_bomb_target"),
            bomb_zone: found(eng, "func_bomb_target"),
            escape_zone: found(eng, "func_escapezone"),
            vip_zone: found(eng, "func_vip_safetyzone"),
            buy_zone: found(eng, "func_buyzone"),
            rescue_zone: found(eng, "func_hostage_rescue"),
        };
    }

    /// `m_bMapHasBuyZone`, read by HandleSignals.
    pub(crate) fn map_has_buy_zone(&self) -> bool {
        self.map.buy_zone
    }

    /// `m_bMapHasBombZone`, read by HandleSignals.
    pub(crate) fn map_has_bomb_zone(&self) -> bool {
        self.map.bomb_zone
    }

    /// `m_bMapHasRescueZone`, read by HandleSignals and IdleThink.
    pub(crate) fn map_has_rescue_zone(&self) -> bool {
        self.map.rescue_zone
    }

    /// `m_bMapHasBombTarget`, read by the defuser buy.
    pub(crate) fn map_has_bomb_target(&self) -> bool {
        self.map.bomb_target
    }

    /// `m_bMapHasEscapeZone`, read by GetIntoGame.
    pub(crate) fn map_has_escape_zone(&self) -> bool {
        self.map.escape_zone
    }

    /// `m_bMapHasVIPSafetyZone`, read by the buy lists. Whether a restart is due, the
    /// `!m_flRestartRoundTime` test of the C4 drop.
    pub(crate) fn round_restart_pending(&self) -> bool {
        self.restart_round_time != 0.0
    }

    pub(crate) fn map_has_vip_zone(&self) -> bool {
        self.map.vip_zone
    }

    /// `m_fRoundStartTime`, read by CanPlayerBuy.
    pub(crate) fn round_start_time(&self) -> f32 {
        self.round_start_time
    }

    /// `m_iRoundTime`: the round time of mp_roundtime, in seconds.
    pub(crate) fn round_time(&self) -> i32 {
        self.round_time
    }

    /// GetRoundRemainingTimeReal.
    fn remaining_real(&self, now: f32) -> f32 {
        (f64::from(self.round_time_secs) - f64::from(now) + f64::from(self.round_start_time_real))
            as f32
    }

    /// GetRoundRemainingTime. The callers compare it on the x87 stack, so it is not rounded to a
    /// float.
    pub(crate) fn remaining(&self, now: f32) -> f64 {
        f64::from(self.round_time_secs) - f64::from(now) + f64::from(self.round_start_time)
    }

    /// The RoundTime of the time left, as a short, to one player. The timer is hidden in a
    /// round without one. With `mp_show_bomb_timer` a planted bomb shows its own time. A
    /// dedicated server has no tutor and no career tasks.
    pub(crate) fn sync_round_timer(
        &self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        hud: &mut HudState,
        ent: u16,
        state: &GameState,
    ) {
        // CHalfLifeTraining does not override SyncRoundTimer. Its IsMultiplayer is false, so the
        // original sends only a zero RoundTime and returns before the multiplayer HUD.
        if !self.is_multiplayer() {
            eng.message(
                MsgDest::One(ent),
                ids.get(Msg::RoundTime),
                &0i16.to_le_bytes(),
            );
            return;
        }
        let now = eng.time();
        let show = eng.cvar_get_float(CvarRef::Handle(self.cvars.show_bomb_timer)) != 0.0;
        let bomb = (show && !self.freeze_period)
            .then(|| crate::bomb::planted_blow(state, eng))
            .flatten()
            .filter(|&blow| blow > now);
        let left = bomb.map_or_else(|| self.remaining_real(now), |blow| blow - now);
        if left <= 0.0 && self.round_time <= 0 {
            hud.hide_hud |= HIDEHUD_TIMER;
            return;
        }
        if hud.hide_hud & HIDEHUD_TIMER != 0 {
            hud.hide_hud &= !HIDEHUD_TIMER;
            eng.message(MsgDest::One(ent), ids.get(Msg::ShowTimer), &[]);
        }
        let left = if left < 0.0 { 0.0 } else { left };
        // The client hides the timer once the bomb is planted.
        if bomb.is_some() {
            eng.message(MsgDest::One(ent), ids.get(Msg::ShowTimer), &[]);
        }
        eng.message(
            MsgDest::One(ent),
            ids.get(Msg::RoundTime),
            &(left as i32 as i16).to_le_bytes(),
        );
    }

    /// For the moments when the timer goes from the round's time to the bomb's, or back.
    pub(crate) fn sync_round_timer_for_all(
        &self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        state: &GameState,
    ) {
        for (&ent, player) in players {
            if eng
                .ent(ent)
                .is_some_and(|v| v.flags & crate::FL_DORMANT == 0)
            {
                self.sync_round_timer(eng, ids, &mut player.hud, ent, state);
            }
        }
    }

    /// Runs every frame. The rest of the original is for career games.
    pub(crate) fn think(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        state: &mut GameState,
        left: &BTreeMap<u16, crate::Left>,
        hooks: &gs_hooks::CombatHooks,
    ) {
        // CHalfLifeTraining::Think is empty.
        if !self.is_multiplayer() {
            return;
        }
        hooks.rules_think.dispatch(&mut (), eng, |_, eng| {
            self.think_port(eng, ids, players, state, left, hooks)
        });
    }

    fn think_port(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        state: &mut GameState,
        left: &BTreeMap<u16, crate::Left>,
        hooks: &gs_hooks::CombatHooks,
    ) {
        // m_VoiceGameMgr.Update starts the frame, during the intermission too.
        state.voice.update(eng, ids, players, left, hooks);
        let now = eng.time();
        // The game keeps sv_clienttrace at 1 every frame.
        let clienttrace = self.clienttrace;
        if eng.cvar_get_float(clienttrace) != 1.0 {
            eng.cvar_set_float(clienttrace, 1.0);
        }
        if self.round_start_time == 0.0 {
            self.round_start_time = now;
            self.round_start_time_real = now;
        }
        self.look_for_bomb(state);
        self.force_cam_changes(eng, ids);
        // CheckGameOver, CheckTimeLimit, CheckFragLimit, CheckMaxRounds and CheckWinLimit
        //: the first that ends the frame returns from Think.
        if self.check_game_over_chain(eng, players, state, hooks, now) {
            return;
        }
        self.allow_spectators_changes(eng, ids);
        if self.freeze_period {
            if self.remaining(now) <= 0.0 {
                self.round_freeze_end(eng, ids, players, state, hooks);
            }
        } else if self.remaining(now) <= 0.0 {
            self.check_round_time_expired(eng, ids, players, hooks, now);
        }
        if self.restart_round_time > 0.0 && self.restart_round_time <= now {
            self.restart_round(eng, ids, players, state, hooks);
        }
        if self.map_cameras.is_none() {
            self.check_level_initialized(eng);
        }
        if now > self.next_periodic_think {
            self.check_restart_round(eng, ids, players, hooks);
            self.next_periodic_think = now + 1.0;
            for (name, value) in MOVE_CVARS {
                if eng.cvar_get_float(CvarRef::Name(name)) != value {
                    eng.cvar_set_float(CvarRef::Name(name), value);
                }
            }
            self.max_rounds = cvars::read_counter(eng, self.cvars.maxrounds);
            self.max_rounds_won = cvars::read_counter(eng, self.cvars.winlimit);
        }
    }

    /// The C4 grenades of the world, for the checks that have no entities at hand.
    pub(crate) fn look_for_bomb(&mut self, state: &GameState) {
        let (planted, live) = crate::bomb::planted_and_live(state);
        self.bomb_planted = self.map.bomb_target && planted;
        self.bomb_live = live;
    }

    /// The rules of a new map keep the camera values of the old one. The constructor never sets
    /// them, and the new rules object takes the memory that FreeGameRules just gave back, so in
    /// practice they hold the last map's values: a new map sends ForceCam only when a camera cvar
    /// changed. Training's process-lifetime area/account values likewise retain the allocation's
    /// old contents across a level change.
    pub(crate) fn keep_camera_values_of(&mut self, previous: &Rules) {
        self.force_cam = previous.force_cam;
        if !self.is_multiplayer() && !previous.is_multiplayer() {
            self.training_fill_account_time = previous.training_fill_account_time;
            self.training_in_buy_area = previous.training_in_buy_area;
            self.training_visited_buy_area = previous.training_visited_buy_area;
            self.training_vgui_menus = previous.training_vgui_menus;
        }
    }

    /// The ForceCam message when one of the three camera cvars changed. The
    /// bytes are the two camera flags, then whether fade-to-black is the STAY value.
    fn force_cam_changes(&mut self, eng: &mut dyn EngineApi, ids: &Ids) {
        let cur = [
            eng.cvar_get_float(CvarRef::Handle(self.cvars.forcecamera)),
            eng.cvar_get_float(CvarRef::Handle(self.cvars.forcechasecam)),
            eng.cvar_get_float(CvarRef::Handle(self.cvars.fadetoblack)),
        ];
        if cur == self.force_cam {
            return;
        }
        self.force_cam = cur;
        let body = [
            (cur[0] != 0.0) as u8,
            (cur[1] != 0.0) as u8,
            // FADETOBLACK_STAY.
            (cur[2] == 1.0) as u8,
        ];
        eng.message(MsgDest::All, ids.get(Msg::ForceCam), &body);
    }

    /// AllowSpec to every client when allow_spectators changed. The float is
    /// compared with the int that was stored, so a fraction is sent in each frame.
    fn allow_spectators_changes(&mut self, eng: &mut dyn EngineApi, ids: &Ids) {
        let value = eng.cvar_get_float(CvarRef::Handle(self.cvars.allow_spectators));
        if f64::from(value) != f64::from(self.stored_spect_value) {
            self.stored_spect_value = value as i32;
            eng.message(
                MsgDest::All,
                ids.get(Msg::AllowSpec),
                &[self.stored_spect_value as u8],
            );
        }
    }

    /// The first joined player of each team says the team's sentence, the team members get their
    /// speed and their shot, and every player gets the round time.
    fn round_freeze_end(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        state: &mut GameState,
        hooks: &gs_hooks::CombatHooks,
    ) {
        hooks.on_round_freeze_end.dispatch(&mut (), eng, |_, eng| {
            self.round_freeze_end_port(eng, ids, players, state, hooks)
        });
    }

    fn round_freeze_end_port(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        state: &mut GameState,
        hooks: &gs_hooks::CombatHooks,
    ) {
        util_log_printf(eng, "World triggered \"Round_Start\"\n");
        self.freeze_period = false;
        self.round_start_time = eng.time();
        self.round_start_time_real = self.round_start_time;
        self.round_time_secs = self.round_time;
        let sentence = freeze_end_sentence(eng);
        // The sentences of the prison and assassination maps replace the drawn one, which is
        // drawn all the same.
        let (ct_sentence, t_sentence) = if self.map.escape_zone {
            ("%!MRAD_ELIM", "%!MRAD_GETOUT")
        } else if self.map.vip_zone {
            ("%!MRAD_VIP", "%!MRAD_LOCKNLOAD")
        } else {
            (sentence, sentence)
        };
        let (mut ct_radioed, mut t_radioed) = (false, false);
        for ent in 1..=eng.max_clients() {
            let Some(player) = players.get(&ent) else {
                continue;
            };
            if is_dormant(eng, ent) {
                continue;
            }
            let team = player.team;
            if player.joining == Joining::Joined {
                let line = match team {
                    Some(Team::CounterTerrorist) => Some((&mut ct_radioed, ct_sentence)),
                    Some(Team::Terrorist) => Some((&mut t_radioed, t_sentence)),
                    None => None,
                };
                if let Some((radioed, sentence)) = line.filter(|(radioed, _)| !**radioed) {
                    *radioed = true;
                    let line = (sentence, None);
                    radio(hooks, state, players, ids, eng, ent, line, Voice::default());
                }
                if let Some(player) = players.get_mut(&ent).filter(|p| !p.spectator) {
                    reset_max_speed(eng, ent, player, self, hooks);
                    player.can_shoot = true;
                }
            }
            if let Some(player) = players.get_mut(&ent) {
                self.sync_round_timer(eng, ids, &mut player.hud, ent, state);
            }
        }
        self.fire_game_event(state, players, ids, hooks, eng, "game_round_freeze_end");
    }

    /// The targets a map hangs on a moment of the round.
    fn fire_game_event(
        &mut self,
        state: &mut GameState,
        players: &mut BTreeMap<u16, Player>,
        ids: &Ids,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        name: &str,
    ) {
        let mut actors = crate::actors::Actors {
            players,
            rules: self,
            ids,
            hooks,
        };
        crate::fire::fire_targets(state, &mut actors, eng, name, None, None, UseType::Toggle);
    }

    /// Counts the trigger_cameras. The original counts the spawn points for the team menu too; here
    /// `team_full` does it when somebody picks a team.
    #[cold]
    fn check_level_initialized(&mut self, eng: &mut dyn EngineApi) {
        let mut last = None;
        let cameras = std::iter::from_fn(|| {
            last = eng.find_entity_by_string(last, EntField::ClassName, "trigger_camera");
            last
        });
        self.map_cameras = Some(cameras.count());
    }

    /// Runs when the clock is at 0. A round without a time limit, a round that is won, one with
    /// a planted bomb and one that mp_round_infinite keeps alive all go on. Else the first goal
    /// of the map that the flags do not block ends the round, and a map without one ends as
    /// mp_roundover says. A dedicated server always takes the expiry, whatever bot_nav_edit is.
    fn check_round_time_expired(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        hooks: &gs_hooks::CombatHooks,
        now: f32,
    ) {
        if self.round_time == 0
            || self.win_status != WinStatus::None
            || self.bomb_planted
            || self.has_round_infinite(eng, scenario::TIME_EXPIRED)
        {
            return;
        }
        let blocked = self.blocked_scenarios(eng);
        let end = if blocked & scenario::BOMB_TIME == 0 && self.map.bomb_target {
            Some((WinStatus::Cts, event::TARGET_SAVED))
        } else if blocked & scenario::HOSTAGE_RESCUE_TIME == 0
            && eng
                .find_entity_by_string(None, EntField::ClassName, "hostage_entity")
                .is_some()
        {
            Some((WinStatus::Terrorists, event::HOSTAGE_NOT_RESCUED))
        } else if blocked & scenario::PRISON_ESCAPE_TIME == 0 && self.map.escape_zone {
            Some((WinStatus::Cts, event::TERRORISTS_NOT_ESCAPED))
        } else if blocked & scenario::VIP_ESCAPE_TIME == 0 && self.map.vip_zone {
            Some((WinStatus::Terrorists, event::VIP_NOT_ESCAPED))
        } else {
            let over = eng.cvar_get_float(CvarRef::Handle(self.cvars.roundover));
            (over != 0.0).then_some(match over as i32 {
                2 => (WinStatus::Terrorists, event::TERRORISTS_WIN),
                3 => (WinStatus::Cts, event::CTS_WIN),
                _ => (WinStatus::Draw, event::GAME_OVER),
            })
        };
        // A blocked end leaves the clock as it is.
        if let Some((status, event)) = end {
            if !self.round_end(eng, ids, players, hooks, status, event) {
                return;
            }
        }
        // Whichever end it was, the clock shows more time while it is announced.
        self.round_start_time = now + ROUND_END_HOLD;
    }

    /// Sets the round timer of a plugin: `seconds` are left from `now`.
    pub(crate) fn set_time_left(&mut self, now: f32, seconds: i32) {
        self.round_time_secs = seconds + (now - self.round_start_time) as i32;
    }

    #[cfg(test)]
    pub(crate) fn winner(&self) -> WinStatus {
        self.win_status
    }

    #[cfg(test)]
    pub(crate) fn time_left(&self, now: f32) -> f32 {
        self.round_start_time + self.round_time_secs as f32 - now
    }

    /// TerminateRound: the status, then the restart `delay` seconds on.
    fn terminate_round(&mut self, now: f32, delay: f32, status: WinStatus) {
        self.win_status = status;
        self.restart_round_time = now + delay;
    }

    /// sv_restartround, else sv_restart, is a delay in seconds for a restart, however long.
    fn check_restart_round(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        hooks: &gs_hooks::CombatHooks,
    ) {
        let mut delay = eng.cvar_get_float(CvarRef::Handle(self.cvars.sv_restartround)) as i32;
        if delay == 0 {
            delay = eng.cvar_get_float(CvarRef::Handle(self.cvars.sv_restart)) as i32;
        }
        if delay > 0 {
            let (status, event) = (WinStatus::None, event::GAME_RESTART);
            self.round_end_after(eng, ids, players, hooks, status, event, delay as f32);
        }
    }

    /// RestartRoundCheck: the restart is announced in the centre of the screen and the console,
    /// then due in `delay` seconds as a complete reset. The log lines come first: the restart, then
    /// each team's score and player count.
    fn restart_round_check(&mut self, eng: &mut dyn EngineApi, ids: &Ids, delay: f32, now: f32) {
        let unit = if delay == 1.0 { "second" } else { "seconds" };
        let whole = delay as i32;
        util_log_printf(
            eng,
            format!("World triggered \"Restart_Round_({whole}_{unit})\"\n"),
        );
        let (ct, num_ct) = (self.ct_wins, self.num_ct);
        util_log_printf(
            eng,
            format!("Team \"CT\" scored \"{ct}\" with \"{num_ct}\" players\n"),
        );
        let (t, num_t) = (self.t_wins, self.num_t);
        util_log_printf(
            eng,
            format!("Team \"TERRORIST\" scored \"{t}\" with \"{num_t}\" players\n"),
        );
        let secs = whole.to_string();
        let unit = if delay == 1.0 { "SECOND" } else { "SECONDS" };
        hud::text_msg_all(
            eng,
            ids,
            HUD_PRINTCENTER,
            "#Game_will_restart_in",
            &[&secs, unit],
        );
        hud::text_msg_all(
            eng,
            ids,
            HUD_PRINTCONSOLE,
            "#Game_will_restart_in_console",
            &[&secs, unit],
        );
        self.restart_round_time = now + delay;
        self.complete_reset = true;
        eng.cvar_set_float(CvarRef::Handle(self.cvars.sv_restartround), 0.0);
        eng.cvar_set_float(CvarRef::Handle(self.cvars.sv_restart), 0.0);
    }

    /// The complete reset of RestartRound (sv_restart): the time limit, the wins, the team scores,
    /// then the money and the score of every player.
    fn reset_match(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        state: &mut GameState,
        hooks: &gs_hooks::CombatHooks,
    ) {
        let timelimit = CvarRef::Handle(self.cvars.timelimit);
        if eng.cvar_get_float(timelimit) < 0.0 {
            eng.cvar_set_float(timelimit, 0.0);
        }
        self.game_start_time = eng.time();
        let limit = f64::from(eng.cvar_get_float(timelimit));
        if limit != 0.0 {
            self.time_limit = (f64::from(self.game_start_time) + limit * 60.0) as f32;
        }
        self.total_rounds_played = 0;
        self.max_rounds = cvars::read_counter(eng, self.cvars.maxrounds);
        self.max_rounds_won = cvars::read_counter(eng, self.cvars.winlimit);
        self.ct_wins = 0;
        self.t_wins = 0;
        self.consec_t_loses = 0;
        self.consec_ct_loses = 0;
        self.news.clear();
        self.update_team_scores(eng, ids);
        let ents: Vec<u16> = players.keys().copied().collect();
        for ent in ents {
            if is_dormant(eng, ent) {
                continue;
            }
            if players
                .get(&ent)
                .is_some_and(|p| !crate::questions::asked_bot(hooks, eng, ent, p))
            {
                let mut actors = crate::actors::Actors {
                    players,
                    rules: self,
                    ids,
                    hooks,
                };
                crate::player::client_update::force_client_dll_update(state, &mut actors, eng, ent);
            }
            let mut actors = crate::actors::Actors {
                players,
                rules: self,
                ids,
                hooks,
            };
            reset_player(state, &mut actors, eng, ent);
            // EVENT_NEW_MATCH.
            if let Some(bot) = players.get_mut(&ent).and_then(|p| p.bot.as_mut()) {
                bot.morale = Morale::Positive;
            }
        }
    }

    /// The autobalance of RestartRound. Teams are uneven when they are two or more players apart.
    /// With mp_autoteambalance 1 the first uneven round gets a warning and the next one balances
    /// the teams. From 2 on an uneven round does it at once.
    fn autobalance(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        bots: &mut BotManager,
        players: &mut BTreeMap<u16, Player>,
        hooks: &gs_hooks::CombatHooks,
    ) {
        let balance = eng.cvar_get_float(CvarRef::Handle(self.cvars.autoteambalance));
        let should_balance = balance == 1.0;
        if should_balance && self.unbalanced_rounds >= 1 {
            self.balance_teams(eng, ids, bots, players, hooks);
        }
        if (self.num_ct - self.num_t).abs() >= 2 {
            self.unbalanced_rounds += 1;
        } else {
            self.unbalanced_rounds = 0;
        }
        if should_balance && self.unbalanced_rounds == 1 {
            hud::text_msg_all(
                eng,
                ids,
                HUD_PRINTCENTER,
                "#Auto_Team_Balance_Next_Round",
                &[],
            );
        } else if balance >= 2.0 && self.unbalanced_rounds >= 1 {
            self.balance_teams(eng, ids, bots, players, hooks);
        }
    }

    /// The balance, the complete reset, the round money, the map, then every player with the round
    /// respawn, and the C4 and the defuse kits.
    fn restart_round(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        state: &mut GameState,
        hooks: &gs_hooks::CombatHooks,
    ) {
        hooks.restart_round.dispatch(&mut (), eng, |_, eng| {
            self.restart_round_port(eng, ids, players, state, hooks)
        });
    }

    fn restart_round_port(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        state: &mut GameState,
        hooks: &gs_hooks::CombatHooks,
    ) {
        let freeze_time = eng.cvar_get_float(CvarRef::Handle(self.cvars.freezetime));
        state.bots.restart_round(eng, freeze_time);
        self.bot_round_start = state.bots.round_start_timestamp;
        let mut actors = crate::actors::Actors {
            players,
            rules: self,
            ids,
            hooks,
        };
        crate::hostage::restart_round(state, &mut actors, eng);
        if !self.complete_reset {
            self.total_rounds_played += 1;
        }
        for (name, value) in MOVE_CVARS {
            eng.cvar_set_float(CvarRef::Name(name), value);
        }
        if self.map.bomb_target {
            // The timer comes back only if the round that ended had one.
            eng.message(MsgDest::All, ids.get(Msg::BombPickup), &[]);
            if self.round_time > 0 {
                eng.message(MsgDest::All, ids.get(Msg::ShowTimer), &[]);
            }
        }
        self.bomb_dropped = false;
        // For the HLTV proxies: everybody's health to 100 and the view to the default.
        let hltv = ids.get(Msg::HLTV);
        eng.message(MsgDest::Spec, hltv, &[0, 100 | 0x80]);
        eng.message(MsgDest::Spec, hltv, &[0, 0]);
        self.num_ct = win::count_team_players(eng, players, Team::CounterTerrorist);
        self.num_t = win::count_team_players(eng, players, Team::Terrorist);
        self.autobalance(eng, ids, &mut state.bots, players, hooks);
        if self.complete_reset {
            self.reset_match(eng, ids, players, state, hooks);
        }
        self.freeze_period = true;
        let times = cvars::read_multiplay_cvars(eng, &self.cvars);
        self.round_time = times.round_time;
        self.intro_round_time = times.intro_round_time;
        self.limit_teams = times.limit_teams;
        self.c4_timer = times.c4_timer;
        self.max_idle_period = idle_period(eng, &self.cvars, self.round_time);
        self.round_time_secs = self.intro_round_time;
        self.check_map_conditions(eng, hooks);
        if self.map.escape_zone {
            self.num_escapers = 0;
            self.have_escaped = 0;
            if self.num_escape_rounds >= 3 {
                self.swap_all_players(eng, ids, &mut state.bots, players, hooks);
                self.num_escape_rounds = 0;
            }
            self.num_escape_rounds += 1;
        }
        if self.map.vip_zone {
            self.pick_next_vip(eng, players, hooks);
            self.consecutive_vip += 1;
        }
        let hostage_money = crate::hostage::round_end_money(hooks, state, eng);
        self.round_bonus(hostage_money);
        self.round_start_time = eng.time();
        self.round_start_time_real = self.round_start_time;
        if self.complete_reset {
            // The complete reset pays no team money and starts the bonus over.
            self.ct_wins = 0;
            self.t_wins = 0;
            self.consec_t_loses = 0;
            self.consec_ct_loses = 0;
            self.account_ct = 0;
            self.account_t = 0;
            self.loser_bonus = LOSER_BONUS_DEFAULT;
        }
        // The map goes back before the players do. What it removes includes a planted C4, so the
        // flag goes with it.
        self.bomb_planted = false;
        self.bomb_live = false;
        let decal_reset = state.decal_reset;
        let mut actors = crate::actors::Actors {
            players,
            rules: self,
            ids,
            hooks,
        };
        cleanup::clean_up_map(state, &mut actors, eng, decal_reset);
        // The player loop: each player gets its team's money, then the round
        // respawn. The timer that the code without the fixes syncs here is for a "player" that is
        // not one, so no player ever gets it.
        let (acct_ct, acct_t) = (self.account_ct, self.account_t);
        let ents: Vec<u16> = players.keys().copied().collect();
        for ent in ents {
            if is_dormant(eng, ent) {
                continue;
            }
            let Some(player) = players.get_mut(&ent) else {
                continue;
            };
            player.num_spawns = 0;
            player.team_changed = false;
            let team = player.team;
            let gets_money = !player.receives_no_money_next_round;
            match team {
                Some(Team::CounterTerrorist) if gets_money => {
                    player_money::add_account(
                        player,
                        eng,
                        ids,
                        ent,
                        acct_ct,
                        crate::player::money::RewardType::RoundBonus,
                        true,
                        hooks,
                    );
                }
                Some(Team::Terrorist) if gets_money => {
                    player_money::add_account(
                        player,
                        eng,
                        ids,
                        ent,
                        acct_t,
                        crate::player::money::RewardType::RoundBonus,
                        true,
                        hooks,
                    );
                }
                _ => {}
            }
            if team == Some(Team::Terrorist) {
                self.num_escapers += 1;
                if self.map.escape_zone {
                    player.not_killed = false;
                }
            }
            if team.is_some() {
                if players.get(&ent).is_some_and(|p| p.has_c4) {
                    carrier::remove_bomb(state, eng, ids, self, players, ent, hooks);
                }
                round_respawn(eng, ids, ent, players, state, self, hooks);
                let mut actors = crate::actors::Actors {
                    players,
                    rules: self,
                    ids,
                    hooks,
                };
                cleanup::fire_entity_restart(state, &mut actors, eng, ent);
            }
        }
        if self.map.bomb_target
            && eng.cvar_get_float(CvarRef::Handle(self.cvars.give_player_c4)) != 0.0
        {
            carrier::give_c4(state, eng, ids, self, players, hooks);
        }
        if self.has_random_defusers(eng) {
            let humans_first = state.bots.cvar(eng, |c| c.defer_to_human) != 0.0;
            carrier::give_defuser_to_random_player(eng, ids, players, humans_first, hooks);
        }
        self.intermission_end = 0.0;
        self.intermission_start = 0.0;
        self.account_ct = 0;
        self.account_t = 0;
        self.hostages_rescued = 0;
        self.win_status = WinStatus::None;
        self.restart_round_time = 0.0;
        self.complete_reset = false;
        // m_bLevelInitialized = false: the next Think counts again.
        self.map_cameras = None;
        // M_bTargetBombed = m_bBombDefused = false.
        self.target_bombed = false;
        self.bomb_defused = false;
        self.fire_game_event(state, players, ids, hooks, eng, "game_round_start");
    }
}

/// The complete reset of a match: no frags, no deaths and no items, then the start money. The
/// next Spawn is that of a dead player.
fn reset_player(
    state: &mut GameState,
    actors: &mut crate::actors::Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    if let Some(v) = eng.ent_mut(ent) {
        v.frags = 0.0;
    }
    if let Some(player) = actors.players.get_mut(&ent) {
        player.deaths = 0;
        player.not_killed = false;
    }
    crate::weapons::inventory::remove_all_items(state, actors, eng, ent, true);
    let ids = actors.ids;
    let Some(player) = actors.players.get_mut(&ent) else {
        return;
    };
    player_money::check_start_money(eng);
    let start = player_money::start_money(eng);
    player_money::add_account(
        player,
        eng,
        ids,
        ent,
        start,
        player_money::RewardType::PlayerReset,
        true,
        actors.hooks,
    );
    let team = u16::from(player.team_index());
    hud::score_info(eng, ids, MsgDest::All, ent, 0, 0, team);
    crate::player::protection::end(eng, ids, ent, player, actors.hooks);
    player.kill_stats.reset_all();
}

impl Default for Rules {
    /// The constructor with the cvar defaults: 5 minutes, 6 s freeze, allow_spectators 1.
    fn default() -> Self {
        Rules::built(
            Cvars::default(),
            RoundTimes {
                round_time: 300,
                intro_round_time: 6,
                limit_teams: 2,
                c4_timer: 45,
            },
            1,
        )
    }
}
