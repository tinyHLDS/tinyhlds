//! The player: the CBasePlayer and CCSPlayer fields this port reads or writes,
//! one row per client slot. The join flow lives in `join`, and the HUD messages
//! in `hud`.

pub(crate) mod anim;
pub(crate) mod client_update;
pub(crate) mod death;
pub(crate) mod hint;
pub(crate) mod hud;
pub(crate) mod impulse;
pub(crate) mod join;
pub(crate) mod kill_stats;
pub(crate) mod location;
pub(crate) mod money;
pub(crate) mod observer;
pub(crate) mod protection;
pub(crate) mod radio;
pub(crate) mod shield;
pub(crate) mod signals;
pub(crate) mod spawn;
pub(crate) mod statusbar;
pub(crate) mod think;
pub(crate) mod time_damage;
pub(crate) mod train;
pub(crate) mod use_key;
pub(crate) mod usermsg;
pub(crate) mod vote;
pub(crate) mod water;

use gs_proto::text::Text as _;
use std::collections::BTreeMap;

use gs_hooks::surface::{ClientData, EngineApi, EntField, MovementVersion, MsgDest};

use crate::bots::events::Deed;
use crate::chat::{Chat, IgnoreChat};
use crate::client_commands::CommandTimes;
use crate::consts::{
    AIRTIME, CONTENTS_EMPTY, DAMAGE_AIM, EF_NODRAW, EF_NOINTERP, HITGROUP_SHIELD_DISABLED,
    MOVETYPE_NOCLIP, MOVETYPE_WALK, SOLID_NOT, SOLID_SLIDEBOX,
};
use crate::entity::GameState;
use crate::multiplay::Rules;
use crate::weapons::base::{client_weapon, Weapons};

use signals::SIGNAL_BOMB;
pub(crate) use usermsg::{Ids, Msg};

/// `FL_CLIENT`, `FL_ONGROUND`, `FL_SPECTATOR`.
pub(crate) const FL_CLIENT: u32 = 1 << 3;
pub(crate) const FL_ONGROUND: u32 = 1 << 9;
pub(crate) const FL_SPECTATOR: u32 = 1 << 26;
/// `FL_FROZEN`: the player cannot move.
pub(crate) const FL_FROZEN: u32 = 1 << 12;
/// `FL_FAKECLIENT` and `FL_PROXY`: the flags GetIntoGame keeps for an observer.
pub(crate) const FL_FAKECLIENT: u32 = 1 << 13;
pub(crate) const FL_PROXY: u32 = 1 << 20;

/// The standing hull the game sizes a player to: VEC_HULL_MIN and VEC_HULL_MAX.
pub(crate) const HULL_MINS: [f32; 3] = [-16.0, -16.0, -36.0];
pub(crate) const HULL_MAXS: [f32; 3] = [16.0, 16.0, 36.0];
/// The model every player is put in: SET_MODEL in ClientPutInServer and in CBasePlayer::Spawn.
const PLAYER_MODEL: &str = "models/player.mdl";
/// `DEAD_NO` and `DEAD_DEAD`.
pub(crate) const DEAD_NO: i32 = 0;
pub(crate) const DEAD_DEAD: i32 = 2;
/// `DEAD_RESPAWNABLE`: a dead player GetIntoGame lets respawn.
pub(crate) const DEAD_RESPAWNABLE: i32 = 3;
/// `VEC_VIEW`: the eye height above the origin.
const VEC_VIEW: [f32; 3] = [0.0, 0.0, 17.0];
/// `pev->health` of a player who has just spawned (CBasePlayer::Spawn).
const SPAWN_HEALTH: f32 = 100.0;
/// The unit a player is lifted above its spawn spot.
const SPAWN_LIFT: f32 = 1.0;
/// `HIDEHUD_WEAPONS`, `HIDEHUD_HEALTH`, `HIDEHUD_TIMER`, `HIDEHUD_MONEY` and `HIDEHUD_CROSSHAIR`.
pub(crate) const HIDEHUD_WEAPONS: i32 = 1 << 0;
/// `HIDEHUD_FLASHLIGHT`, set by PreThink while mp_flashlight is 0.
pub(crate) const HIDEHUD_FLASHLIGHT: i32 = 1 << 1;
pub(crate) const HIDEHUD_HEALTH: i32 = 1 << 3;
pub(crate) const HIDEHUD_TIMER: i32 = 1 << 4;
pub(crate) const HIDEHUD_MONEY: i32 = 1 << 5;
const HIDEHUD_CROSSHAIR: i32 = 1 << 6;
/// `HIDEHUD_OBSERVER_CROSSHAIR`.
const HIDEHUD_OBSERVER_CROSSHAIR: i32 = 1 << 7;
/// `MAX_ITEMS`: the hard-coded item types of `m_rgItems`.
pub(crate) const MAX_ITEMS: usize = 4;
/// `ITEM_ID_ANTIDOTE` and `ITEM_ID_SECURITY`: their slots in `m_rgItems`.
pub(crate) const ITEM_ID_ANTIDOTE: usize = 2;
pub(crate) const ITEM_ID_SECURITY: usize = 3;
/// `DEFAULT_FOV`.
pub(crate) const DEFAULT_FOV: i32 = 90;
/// `PLAYER_CAN_SHOOT`: the bit of iuser3 for a player who can shoot.
pub(crate) const PLAYER_CAN_SHOOT: i32 = 1 << 0;
/// `PLAYER_FREEZE_TIME_OVER`: set while the freeze period is on (which tests IsFreezePeriod).
pub(crate) const PLAYER_FREEZE_TIME_OVER: i32 = 1 << 1;
/// `PLAYER_IN_BOMB_ZONE`: set for a player who stands in a bomb zone.
pub(crate) const PLAYER_IN_BOMB_ZONE: i32 = 1 << 2;
/// `PLAYER_HOLDING_SHIELD`: set for a player who has the shield.
pub(crate) const PLAYER_HOLDING_SHIELD: i32 = 1 << 3;
/// `TRAIN_NEW`.
pub(crate) const TRAIN_NEW: i32 = 0xc0;
/// `FLASH_CHARGE_TIME`.
pub(crate) const FLASH_CHARGE_TIME: f32 = 0.2;
/// `OBS_CHASE_FREE`.
pub(crate) const OBS_CHASE_FREE: i32 = 2;
/// `OBS_NONE`: the observer mode of a player who is not observing.
pub(crate) const OBS_NONE: i32 = 0;
/// `OBS_ROAMING`: the observer mode a joining player is left in.
pub(crate) const OBS_ROAMING: i32 = 3;
/// `OBS_CHASE_LOCKED`.
pub(crate) const OBS_CHASE_LOCKED: i32 = 1;
/// `OBS_IN_EYE`: the first-person view of the target.
pub(crate) const OBS_IN_EYE: i32 = 4;
/// `OBS_MAP_FREE`.
pub(crate) const OBS_MAP_FREE: i32 = 5;
/// `OBS_MAP_CHASE`.
pub(crate) const OBS_MAP_CHASE: i32 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Team {
    Terrorist,
    CounterTerrorist,
}

/// `ModelName`: the appearance a player picked. Only the models the join menu offers are listed;
/// VIP, MILITIA, SPETSNAZ and AUTO come with their PRs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ModelName {
    #[default]
    Unassigned,
    Urban,
    Terror,
    Leet,
    Arctic,
    Gsg9,
    Gign,
    Sas,
    Guerilla,
    Vip,
}

/// `m_iJoiningState`, the JoinState enum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Joining {
    Joined,
    ShowLText,
    ShowTeamSelect,
    PickingTeam,
    GetIntoGame,
}

/// `m_iMenu`, the _Menu enum. The appearance menu is the one a team join sets; the rest come with
/// the menus that set them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Menu {
    Off,
    ChooseTeam,
    /// Menu_IGChooseTeam. Nothing in the original dlls sets it, so nothing here does.
    #[allow(dead_code)]
    IgChooseTeam,
    ChooseAppearance,
    Buy,
    BuyPistol,
    BuyRifle,
    BuyMachineGun,
    BuyShotgun,
    BuySubMachineGun,
    BuyItem,
    Radio1,
    Radio2,
    Radio3,
    ClientBuy,
    /// A plugin's menu (show_menu): the game ignores its menuselect, the plugin gets it.
    Plugin,
}

/// Where a player spawn puts the player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Spot {
    pub(crate) origin: [f32; 3],
    pub(crate) angles: [f32; 3],
    pub(crate) v_angle: [f32; 3],
    pub(crate) fixangle: bool,
    /// False only when CHalfLifeTraining found no info_player_start and returned indexent(0)
    /// before it wrote the placement fields.
    pub(crate) place: bool,
    /// The edict of the spawn point. None on a map that has none.
    pub(crate) ent: Option<u16>,
}

/// The HUD state UpdateClientData compares with what the client last got: the
/// values the game holds (`m_i*`) and the copies it sent (`client_*`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HudState {
    /// `m_iHideHUD`: the HUD elements the player hides.
    pub(crate) hide_hud: i32,
    /// `m_iClientHideHUD`: the hide bits the client has.
    pub(crate) client_hide_hud: i32,
    /// `m_iFOV`: the field of view the game sets; the client data update copies it to `pev->fov`.
    pub(crate) fov: i32,
    /// `m_iClientFOV`: the field of view the client has.
    pub(crate) client_fov: i32,
    /// `m_iClientHealth`: the health the client has.
    pub(crate) client_health: i32,
    /// `m_iClientBattery`: the armor the client has.
    pub(crate) client_battery: i32,
    /// `m_bitsHUDDamage`: the damage bits the client has.
    pub(crate) hud_damage: i32,
    /// `m_bitsDamageType`: the damage bits waiting to be shown.
    pub(crate) damage_type: i32,
    /// `m_iFlashBattery`: the flashlight's charge, 0 to 100.
    pub(crate) flash_battery: i32,
    /// `m_flFlashLightTime`: the server time the flashlight charge next steps.
    pub(crate) flash_light_time: f32,
    /// `m_iTrain`: the train state, with the TRAIN_NEW bits.
    pub(crate) train: i32,
    /// `m_flgeigerRange`: the range to the radiation source, which the geiger counter sends.
    pub(crate) geiger_range: f32,
    /// `m_igeigerRangePrev`: the geiger range the client was last sent.
    pub(crate) geiger_range_prev: i32,
    /// `m_flgeigerDelay`: the server time the geiger counter next sends.
    pub(crate) geiger_delay: f32,
    /// `m_tmNextRadarUpdate`: the server time of the next radar check.
    pub(crate) next_radar_update: f32,
    /// `m_vLastOrigin`: where the player was at its last radar check.
    pub(crate) last_origin: [f32; 3],
    /// `m_iLastAccount`: the money the scoreboard was last sent.
    pub(crate) last_account: i32,
    /// `m_iLastClientHealth`: the health the scoreboard was last sent.
    pub(crate) last_client_health: i32,
    /// `m_tmNextAccountHealthUpdate`: the server time of the next scoreboard resend.
    pub(crate) next_account_health_update: f32,
}

impl Default for HudState {
    /// The values a joining player has: the first spawn (Spawn's reset) with the observer state a
    /// joining player is put in.
    fn default() -> Self {
        HudState {
            // StartObserver sets WEAPONS and HEALTH; Spawn's clear runs only once the player
            // spawns.
            hide_hud: HIDEHUD_WEAPONS | HIDEHUD_HEALTH,
            // The !m_bNotKilled branch of the first spawn.
            client_hide_hud: -1,
            // DEFAULT_FOV.
            fov: DEFAULT_FOV,
            // Spawn.
            client_fov: 0,
            // No constructor or Spawn write: the entity starts at zero. Killed and Disappear write
            // 0 too.
            client_health: 0,
            // Spawn.
            client_battery: -1,
            // Spawn and Precache.
            hud_damage: -1,
            // Spawn.
            damage_type: 0,
            // Spawn.
            flash_battery: 99,
            flash_light_time: 1.0,
            // Precache, which each Spawn calls.
            train: TRAIN_NEW,
            // The entity starts at zero. Spawn and Precache write these, and UpdateClientData
            // writes the last two.
            geiger_range: 0.0,
            geiger_range_prev: 0,
            geiger_delay: 0.0,
            next_radar_update: 0.0,
            last_origin: [0.0; 3],
            last_account: 0,
            last_client_health: 0,
            next_account_health_update: 0.0,
        }
    }
}

impl HudState {
    /// The geiger counter, the drawn damage, the battery and the train icon.
    fn reset_on_precache(&mut self) {
        self.geiger_range = 1000.0;
        self.geiger_range_prev = 1000;
        self.hud_damage = -1;
        self.client_battery = -1;
        self.train = TRAIN_NEW;
    }

    /// The Precache of a spawning player, under its hook.
    pub(crate) fn precache(
        &mut self,
        eng: &mut dyn EngineApi,
        ent: u16,
        hooks: &gs_hooks::CombatHooks,
    ) {
        hooks
            .precache
            .dispatch(&mut (), eng, ent, |_, _, _| self.reset_on_precache());
    }

    /// The HUD resets of CBasePlayer::Spawn for a player that spawns at server time `now`.
    /// `client_hide_hud` is reset by `spawn.rs` when the player was not alive. `last_account` and
    /// `last_client_health` are not reset, as in the original.
    fn spawn(&mut self, now: f32) {
        // The weapon, health, timer, money and crosshair hide bits clear.
        self.hide_hud &=
            !(HIDEHUD_WEAPONS | HIDEHUD_HEALTH | HIDEHUD_TIMER | HIDEHUD_MONEY | HIDEHUD_CROSSHAIR);
        self.client_battery = -1;
        self.flash_battery = 99;
        self.flash_light_time = 1.0;
        // The damage type goes before the spawn point fires its target.
        self.hud_damage = -1;
        // The geiger delay of two seconds, and the radar and scoreboard timers and origin.
        self.geiger_delay = (f64::from(now) + 2.0) as f32;
        self.next_radar_update = now;
        self.last_origin = [0.0; 3];
        self.next_account_health_update = now;
    }
}

/// `m_iKevlar`: the armor a player wears. A vest stops the chest, stomach and arms; a vest with
/// helmet also stops the head.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ArmorType {
    #[default]
    None,
    Vest,
    VestHelm,
}

/// One client's player row.
#[derive(Clone, Debug, PartialEq)]
pub struct Player {
    /// What a bot has on top of a human (CCSBot).
    pub(crate) bot: Option<Box<crate::bots::Bot>>,
    /// `m_iTeam` as a playing team. `None` is UNASSIGNED or SPECTATOR (see `spectator`).
    pub(crate) team: Option<Team>,
    /// `m_iTeam == SPECTATOR`.
    pub(crate) spectator: bool,
    pub(crate) joining: Joining,
    /// `m_bMissionBriefing`, cleared by joining, Spawn, or the next attack button.
    pub(crate) mission_briefing: bool,
    /// `m_pIntroCamera`: the trigger_camera the joining player looks through.
    pub(crate) intro_camera: Option<u16>,
    /// `m_fIntroCamTime`, when JoiningThink advances to the next camera.
    pub(crate) intro_cam_time: f32,
    /// `m_iMenu`: the menu the game last showed the client.
    pub(crate) menu: Menu,
    /// The server time a plugin's menu ([`Menu::Plugin`]) closes on the client.
    pub(crate) plugin_menu_until: f32,
    /// `m_bVGUIMenus`: the client takes VGUI menus, from its `_vgui_menus` setting.
    pub(crate) vgui_menus: bool,
    /// `m_bShowHints`: the client takes hints, from its `_ah` setting.
    pub(crate) show_hints: bool,
    /// m_iAutoWepSwitch: the client's `_cl_autowepswitch`, whether a new weapon comes into the
    /// hand: 0 never, 1 when it is heavier, 2 as 1 but not during an attack.
    pub(crate) auto_wep_switch: i32,
    /// `m_flDisplayHistory`: the hint bits this player has had (see hint.rs).
    pub(crate) display_history: i32,
    /// `m_iHostagesKilled`: the hostages this Terrorist has killed (ApplyHostagePenalty).
    pub(crate) hostages_killed: i32,
    /// `m_bHasC4`: the player carries the C4.
    pub(crate) has_c4: bool,
    /// `m_pentCurBombTarget`: the bomb target zone the player last touched.
    pub(crate) cur_bomb_target: Option<u16>,
    /// `m_hintMessageQueue`: the hints waiting to be sent (hint.rs).
    pub(crate) hint_queue: hint::HintQueue,
    /// `m_izSBarState`: the status bar values last sent (statusbar.rs).
    pub(crate) sbar_state: [i32; statusbar::SBAR_END],
    /// `m_SbarString0`: the status bar string last sent.
    pub(crate) sbar_string0: &'static str,
    /// `m_flStatusBarDisappearDelay`: when the held aim-target values run out.
    pub(crate) sbar_disappear_delay: f32,
    /// `m_flNextSBarUpdateTime`: the next status bar refresh.
    pub(crate) next_sbar_update_time: f32,
    /// `m_blindUntilTime`: the time the flash blindness ends.
    pub(crate) blind_until_time: f32,
    /// `m_blindStartTime`: the time the last flash blinded the player.
    pub(crate) blind_start_time: f32,
    /// `m_blindHoldTime`: how long the blindness holds at full.
    pub(crate) blind_hold_time: f32,
    /// `m_blindFadeTime`: how long the blindness takes to fade out.
    pub(crate) blind_fade_time: f32,
    /// `m_blindAlpha`: the opacity of the last flash's fade.
    pub(crate) blind_alpha: i32,
    pub(crate) chat: Chat,
    /// The HUD state UpdateClientData sends from.
    pub(crate) hud: HudState,
    /// `m_iObserverLastMode`: the observer mode `specmode` set. Zero (OBS_NONE) for a new player.
    pub(crate) observer_last_mode: i32,
    /// `m_hObserverTarget`: the entity index of the player this observer watches, or None. The
    /// EHandle is cleared when the target is not a valid one.
    pub(crate) observer_target: Option<u16>,
    /// `m_flNextFollowTime`: the time before which Observer_FindNextPlayer does nothing.
    pub(crate) next_follow_time: f32,
    /// `m_flNextObserverInput`: the time before which the observer's buttons are ignored.
    /// StartObserver zeroes it.
    pub(crate) next_observer_input: f32,
    /// `m_iObserverC4State`: the C4 StatusIcon the observer shows (STATUSICON_*).
    pub(crate) observer_c4_state: i32,
    /// `m_bObserverHasDefuser`: the observer shows the defuser StatusIcon.
    pub(crate) observer_has_defuser: bool,
    /// `m_bObserverAutoDirector`: the observer's attack-2 cycle locks on chase. Set by
    /// `spec_set_ad`, cleared at the first InitHUD.
    pub(crate) observer_auto_director: bool,
    /// `m_iObserverWeapon`: the weapon id the observer's CurWeapon shows.
    pub(crate) observer_weapon: i32,
    /// `m_bWasFollowing`: the observer's target died and it is roaming until one lives.
    pub(crate) was_following: bool,
    /// `m_progressStart`: the start of the progress bar (SetProgressBarTime2).
    pub(crate) progress_start: f32,
    /// `m_progressEnd`: the end of the progress bar.
    pub(crate) progress_end: f32,
    /// `m_bNightVisionOn`: the night vision is on.
    pub(crate) night_vision_on: bool,
    /// `m_fDeadTime`: the time the player finished dying (DEAD_DYING to DEAD_DEAD), which the
    /// corpse waits on.
    pub(crate) dead_time: f32,
    /// `m_afPhysicsFlags & PFLAG_ONTRAIN`: the player holds a train's controls (PlayerUse). Spawn
    /// clears it.
    pub(crate) on_train: bool,
    /// `m_pTank`: the func_tank the player last used to take control.
    pub(crate) tank: Option<crate::entity::EntRef>,
    /// `m_afPhysicsFlags & PFLAG_OBSERVER`: the player is locked in the death camera
    /// (StartObserver). Spawn clears it (`m_afPhysicsFlags = 0`), so each life gets one corpse and
    /// one death cam.
    pub(crate) observer_locked: bool,
    /// `m_canSwitchObserverModes`: set by Spawn and RoundRespawn, cleared by Killed.
    pub(crate) can_switch_observer_modes: bool,
    /// `m_bJustKilledTeammate`: this player killed a teammate, until its next Spawn or the tk
    /// punish.
    pub(crate) just_killed_teammate: bool,
    /// `m_bPunishedForTK`: the team-kill punishment is pending, until Killed clears it.
    pub(crate) punished_for_tk: bool,
    /// `m_flRespawnPending` when it is set. Only mp_forcerespawn sets it here, so it stands for
    /// `m_bGameForcingRespawn` too.
    pub(crate) respawn_at: Option<f32>,
    /// Whether the player's think is PlayerDeathThink (`m_pfnThink`), which Killed sets.
    pub(crate) death_think: bool,
    /// `m_fInitHUD`: the next UpdateClientData resets the client's HUD (Spawn sets it).
    pub(crate) init_hud: bool,
    /// `m_fGameHUDInitialized`: the game's InitHUD has run for this player.
    pub(crate) game_hud_initialized: bool,
    /// `m_iAccount`: the player's money.
    pub(crate) account: i32,
    /// `m_iDeaths`: the deaths this round, shown in ScoreInfo (PlayerKilled).
    pub(crate) deaths: i32,
    /// `m_iTeamKills`: the team kills since the player got into the game (GetIntoGame).
    pub(crate) team_kills: i32,
    /// `m_iNumSpawns`: the spawns this round, reset by the round restart.
    pub(crate) num_spawns: i32,
    /// `m_bTeamChanged`: the player changed team this round.
    pub(crate) team_changed: bool,
    /// `m_iModelName`: the appearance picked in the appearance menu.
    pub(crate) model: ModelName,
    /// `m_bReceivesNoMoneyNextRound`: set when the player's team lost a round it was alive in.
    pub(crate) receives_no_money_next_round: bool,
    /// `m_bNotKilled`: false makes the next Spawn resend the HUD hide bits. The complete reset
    /// (Reset), GetIntoGame and an escape-map restart clear it.
    pub(crate) not_killed: bool,
    /// `m_bCanShoot`: false while the round is frozen.
    pub(crate) can_shoot: bool,
    /// `m_random_seed`: the seed of the usercmd being run, which CmdStart stores.
    pub(crate) random_seed: u32,
    /// `m_LastHitGroup`: the hit group of the last hit taken.
    pub(crate) last_hit_group: i32,
    /// `m_fNextSuicideTime`: the game time before which `kill` does nothing (ClientKill). Zero from
    /// creation, and set only by ClientKill.
    pub(crate) next_suicide_time: f32,
    /// `m_flLastAttackedTeammate`: the time this player last hurt a teammate, for the warning that
    /// is sent at most once every 0.6 seconds.
    pub(crate) last_attacked_teammate: f32,
    /// `m_lastLocation` and `m_flLastUpdateTime`.
    pub(crate) location: location::LastLocation,
    /// `pev->netname`: the engine's name of the client, as ClientUserInfoChanged leaves it.
    pub(crate) netname: String,
    /// `m_bHasChangedName` and `m_szNewName`: the name a dead player asked for, set at the next
    /// Spawn.
    pub(crate) new_name: Option<String>,
    /// `m_iKevlar`: the armor the player wears.
    pub(crate) kevlar: ArmorType,
    /// `m_signals`: the zone signals and their state (signals.rs).
    pub(crate) signals: signals::Signals,
    /// `m_rebuyString`, `m_rebuyStruct` and `m_bIsInRebuy`, with the autobuy string.
    pub(crate) buy_memory: crate::buy::commands::autobuy::BuyMemory,
    /// `m_flHandleSignals`: the next time HandleSignals runs.
    pub(crate) next_handle_signals: f32,
    /// `m_bIsVIP`: the player is the VIP.
    pub(crate) is_vip: bool,
    /// `m_bEscaped`: set by func_vip_safetyzone until the round is ended.
    pub(crate) escaped: bool,
    /// `m_bHasNightVision`: the player bought the night vision (BuyItem).
    pub(crate) has_nightvision: bool,
    /// `m_bHasDefuser`: the player has the defuser kit (GiveDefuser).
    pub(crate) has_defuser: bool,
    /// `m_fLongJump`: the player took the long jump module (CItemLongJump::MyTouch). Spawn clears
    /// it.
    pub(crate) long_jump: bool,
    /// `CCSPlayer::m_MovementVersion`, which the client asks for with `cl_pmove_version`.
    pub(crate) movement_version: MovementVersion,
    /// `m_rgItems`: the count of each hard-coded item, by ITEM_ID. Zero from creation; no original
    /// code resets it.
    pub(crate) rg_items: [i32; MAX_ITEMS],
    /// `m_bIsDefusing`: the player is defusing the planted bomb (DefuseBombStart).
    pub(crate) is_defusing: bool,
    /// `m_iWeaponVolume` and `m_iWeaponFlash`: the sound a shot makes (UpdatePlayerSound).
    pub(crate) weapon_volume: i32,
    pub(crate) weapon_flash: i32,
    /// `m_flEjectBrass`: the time the active weapon throws its shell, 0 for none (the scout, the
    /// AWP and the M3 set it; ItemPostFrame, throws it). Nothing resets it.
    pub(crate) eject_brass: f32,
    /// `m_bloodColor`: the blood a player bleeds, from the model.
    pub(crate) blood_color: i32,
    /// `m_rgpPlayerItems`: the head of each slot's list of held weapons (weapons/inventory.rs).
    pub(crate) items: [Option<u16>; 6],
    /// `m_pActiveItem`, the weapon in hand, and `m_pLastItem`, the one before it.
    pub(crate) active: Option<u16>,
    pub(crate) last: Option<u16>,
    /// `m_rgAmmo`: the count of each ammo slot, and `m_rgAmmoLast`: the count the client has.
    pub(crate) ammo: [i32; 32],
    /// The player's own `m_iWeaponInfiniteAmmo` is WPNMODE_INFINITE_BPAMMO for all weapons, which
    /// impulse 255 sets until the player leaves.
    pub(crate) infinite_reserve: bool,
    pub(crate) ammo_last: [i32; 32],
    /// The tabulated ammo kinds the client data reads (TabulateAmmo).
    pub(crate) ammo_buckshot: i32,
    pub(crate) ammo_9mm: i32,
    pub(crate) ammo_556nato: i32,
    pub(crate) ammo_556natobox: i32,
    pub(crate) ammo_762nato: i32,
    pub(crate) ammo_45acp: i32,
    pub(crate) ammo_50ae: i32,
    pub(crate) ammo_338mag: i32,
    pub(crate) ammo_57mm: i32,
    pub(crate) ammo_357sig: i32,
    /// `m_flNextAttack`: the time before which the player cannot attack.
    pub(crate) next_attack: f32,
    /// `m_bHasPrimary`: set by AddPlayerItem for a primary weapon. Read by the shield and the
    /// bots.
    pub(crate) has_primary: bool,
    /// `m_bOwnsShield`: the player carries the tactical shield (GiveShield).
    pub(crate) owns_shield: bool,
    /// `m_bShieldDrawn`: the shield is raised (ShieldSecondaryFire).
    pub(crate) shield_drawn: bool,
    /// `m_fWeapon`: false until the client has been sent its weapon data this spawn
    /// (UpdateClientData sets it).
    pub(crate) fweapon: bool,
    /// `m_pClientActiveItem`: the active item the client was last sent.
    pub(crate) client_active: Option<u16>,
    /// The GetMaxSpeed of the active item, which ResetMaxSpeed reads. None when no item is held,
    /// which gives the 240 default.
    pub(crate) active_max_speed: Option<f32>,
    /// `m_iLastZoom` and `m_bResumeZoom`: the zoom the AWP and scout return to after a shot. Each
    /// Deploy sets them.
    pub(crate) last_zoom: i32,
    pub(crate) resume_zoom: bool,
    /// `m_afButtonLast`: the buttons PostThink last saw. Not reset by Spawn or Reset in the
    /// original.
    pub(crate) button_last: i32,
    /// `m_afButtonPressed`: the buttons that went down this frame.
    pub(crate) button_pressed: i32,
    /// `m_afButtonReleased`: the buttons that came up this frame.
    pub(crate) button_released: i32,
    /// `m_fLastMovement`: the server time of the last button change, of the join or of the last
    /// idle kick.
    pub(crate) last_movement: f32,
    /// `m_flIdleCheckTime`: the server time of the next idle check, 0 for the next PreThink (Spawn
    /// 5856).
    pub(crate) idle_check_time: f32,
    /// `m_vecOldvAngle`: the view angles at the last idle check.
    pub(crate) old_view: [f32; 3],
    /// `m_bJustConnected`: the player is in the server but has not got into the game yet.
    pub(crate) just_connected: bool,
    /// `m_iCurrentKickVote`: the userid this player votes to kick, or 0.
    pub(crate) current_kick_vote: i32,
    /// `m_flNextVoteTime`.
    pub(crate) next_vote_time: f32,
    /// `m_flLastCommandTime[CMD_VOTE]`: the time of the next `vote` that is read.
    pub(crate) vote_command_time: f32,
    /// `m_flLastCommandTime[CMD_LISTPLAYERS]`.
    pub(crate) list_command_time: f32,
    /// When the commands of client_commands.rs and multiplay/mapvote.rs are read again.
    pub(crate) command_times: CommandTimes,
    /// `m_iMapVote`: the number in the map cycle of the map this player votes for, or 0.
    pub(crate) map_vote: i32,
    /// `m_iTimeCheckAllowed`: after which second `timeleft` answers again.
    pub(crate) time_check_allowed: i32,
    /// `m_iIgnoreGlobalChat`, which `ignoremsg` changes.
    pub(crate) ignores_chat: IgnoreChat,
    /// `m_flRadioTime`: until when the player cannot use the radio again.
    pub(crate) radio_time: f32,
    /// `m_iRadioMessages`: how many radio messages it has left in this round.
    pub(crate) radio_messages: i32,
    /// `m_bIgnoreRadio`, which `ignorerad` changes.
    pub(crate) ignores_radio: bool,
    /// `m_allowAutoFollowTime`: until when no bot follows this player on its own.
    pub(crate) allow_auto_follow_time: f32,
    /// `m_flVelocityModifier`: the slow a hit puts on the player, 1.0 for none (Spawn).
    pub(crate) velocity_modifier: f32,
    /// `m_flFallVelocity`: the speed of the last fall, kept while the player is off the ground
    /// (PreThink; Spawn).
    pub(crate) fall_velocity: f32,
    /// `m_flNextDecalTime`: the time the next player decal may be placed (Spawn).
    pub(crate) next_decal_time: f32,
    /// `m_nCustomSprayFrames`: the number of pictures of the player's logo, -1 for none
    /// (`player_customization`).
    pub(crate) custom_spray_frames: i32,
    /// The animation fields (`m_iGaitsequence`, player/anim.rs).
    pub(crate) anim: anim::Anim,
    /// `m_rgbTimeBasedDamage[ITBD_END]`: the countdown of each time-based damage type, indexed by
    /// the ITBD_* constants.
    pub(crate) time_based_damage: [u8; 8],
    /// `m_idrowndmg`: the drowning damage taken and not yet given back.
    pub(crate) drown_damage: i32,
    /// `m_idrownrestored`: the drowning damage given back by CheckTimeBasedDamage.
    pub(crate) drown_restored: i32,
    /// `m_tbdPrev`: the server time CheckTimeBasedDamage last ran.
    pub(crate) tbd_prev: f32,
    /// The damage records, the unanswered kills and the dominations (CCSPlayer).
    pub(crate) kill_stats: kill_stats::KillStats,
    /// `m_ucDmgPenetrationLevel`: how many things the bullet of the current damage went through
    /// before it hit this player. The original keeps it on every entity, and reads a player's.
    pub(crate) penetration_level: u8,
    pub(crate) protection: protection::SpawnProtection,
}

impl Default for Player {
    fn default() -> Self {
        Player {
            bot: None,
            team: None,
            spectator: false,
            show_hints: true,
            auto_wep_switch: 1,
            display_history: 0,
            hostages_killed: 0,
            has_c4: false,
            cur_bomb_target: None,
            signals: signals::Signals::default(),
            buy_memory: Default::default(),
            next_handle_signals: 0.0,
            is_vip: false,
            escaped: false,
            has_nightvision: false,
            has_defuser: false,
            long_jump: false,
            movement_version: MovementVersion::default(),
            rg_items: [0; MAX_ITEMS],
            is_defusing: false,
            hint_queue: hint::HintQueue::default(),
            sbar_state: [0; statusbar::SBAR_END],
            sbar_string0: "",
            sbar_disappear_delay: 0.0,
            next_sbar_update_time: 0.0,
            blind_until_time: 0.0,
            blind_start_time: 0.0,
            blind_hold_time: 0.0,
            blind_fade_time: 0.0,
            blind_alpha: 0,
            joining: Joining::Joined,
            mission_briefing: false,
            intro_camera: None,
            intro_cam_time: 0.0,
            // A new player's m_iMenu is zero, Menu_OFF.
            menu: Menu::Off,
            plugin_menu_until: 0.0,
            // SetPrefsFromUserinfo without a `_vgui_menus` key.
            vgui_menus: true,
            chat: Chat::default(),
            hud: HudState::default(),
            observer_last_mode: 0,
            observer_target: None,
            next_follow_time: 0.0,
            next_observer_input: 0.0,
            observer_c4_state: 0,
            observer_has_defuser: false,
            observer_auto_director: false,
            observer_weapon: 0,
            was_following: false,
            progress_start: 0.0,
            progress_end: 0.0,
            night_vision_on: false,
            dead_time: 0.0,
            on_train: false,
            tank: None,
            observer_locked: false,
            can_switch_observer_modes: true,
            just_killed_teammate: false,
            punished_for_tk: false,
            respawn_at: None,
            death_think: false,
            init_hud: false,
            game_hud_initialized: false,
            account: 0,
            deaths: 0,
            team_kills: 0,
            num_spawns: 0,
            team_changed: false,
            model: ModelName::Unassigned,
            receives_no_money_next_round: false,
            not_killed: false,
            can_shoot: false,
            random_seed: 0,
            last_hit_group: 0,
            next_suicide_time: 0.0,
            last_attacked_teammate: 0.0,
            location: location::LastLocation::default(),
            netname: String::new(),
            new_name: None,
            kevlar: ArmorType::None,
            weapon_volume: 0,
            weapon_flash: 0,
            eject_brass: 0.0,
            blood_color: crate::combat::blood::BLOOD_COLOR_RED,
            items: [None; 6],
            active: None,
            last: None,
            ammo: [0; 32],
            ammo_last: [-1; 32],
            ammo_buckshot: 0,
            ammo_9mm: 0,
            ammo_556nato: 0,
            ammo_556natobox: 0,
            ammo_762nato: 0,
            ammo_45acp: 0,
            ammo_50ae: 0,
            ammo_338mag: 0,
            ammo_57mm: 0,
            ammo_357sig: 0,
            next_attack: 0.0,
            has_primary: false,
            owns_shield: false,
            shield_drawn: false,
            fweapon: false,
            client_active: None,
            active_max_speed: None,
            last_zoom: DEFAULT_FOV,
            resume_zoom: false,
            button_last: 0,
            button_pressed: 0,
            button_released: 0,
            last_movement: 0.0,
            idle_check_time: 0.0,
            old_view: [0.0; 3],
            just_connected: false,
            current_kick_vote: 0,
            next_vote_time: 0.0,
            vote_command_time: 0.0,
            list_command_time: 0.0,
            command_times: CommandTimes::default(),
            map_vote: 0,
            time_check_allowed: 0,
            ignores_chat: IgnoreChat::None,
            radio_time: 0.0,
            radio_messages: 0,
            ignores_radio: false,
            allow_auto_follow_time: 0.0,
            velocity_modifier: 1.0,
            fall_velocity: 0.0,
            next_decal_time: 0.0,
            infinite_reserve: false,
            custom_spray_frames: -1,
            anim: anim::Anim::default(),
            time_based_damage: [0; 8],
            drown_damage: 0,
            drown_restored: 0,
            tbd_prev: 0.0,
            kill_stats: kill_stats::KillStats::default(),
            penetration_level: 0,
            protection: protection::SpawnProtection::default(),
        }
    }
}

/// Sets the entvars of a player spawn through `eng`: the hull, and the plain model when the player
/// has none yet (the model of its team stays), then the origin (which links the edict), then the
/// view angles, flags and eye offset.
pub(crate) fn put_spot(
    eng: &mut dyn EngineApi,
    ent: u16,
    spot: Spot,
    flags: u32,
    view_ofs: [f32; 3],
) {
    if eng.ent(ent).is_some_and(|v| v.modelindex == 0) {
        eng.set_model(ent, PLAYER_MODEL);
    }
    eng.set_size(ent, HULL_MINS, HULL_MAXS);
    if spot.place {
        eng.set_origin(ent, spot.origin);
    }
    if let Some(v) = eng.ent_mut(ent) {
        if spot.place {
            v.angles = spot.angles;
            v.v_angle = spot.v_angle;
            // A player that lived through the round still moves.
            v.velocity = [0.0; 3];
            v.punchangle = [0.0; 3];
            v.fixangle = i32::from(spot.fixangle);
        }
        v.flags = flags;
        v.view_ofs = view_ofs;
    }
}

/// `pev->deadflag` is not DEAD_NO: the player is dead. Reads the edict, where the
/// deadflag lives (ClientDisconnected and ClientPutInServer write it there).
pub(crate) fn is_dead(eng: &dyn EngineApi, ent: u16) -> bool {
    eng.ent(ent)
        .is_some_and(|v| i32::from(v.deadflag) != DEAD_NO)
}

/// for the player of the edict `ent`. Every field is copied from the edict (`pev`), so the
/// game keeps no copy of them. `send_weapons` is the client's `lw` flag. An edict without a
/// player gives the zeroed clientdata an unspawned client gets (UpdateClientData returns
/// before it fills anything).
pub(crate) fn client_data(
    eng: &mut dyn EngineApi,
    ent: u16,
    players: &BTreeMap<u16, Player>,
    rules: &Rules,
    weapons: &Weapons,
    send_weapons: bool,
) -> ClientData {
    let (Some(player), Some(own)) = (players.get(&ent), eng.ent(ent)) else {
        return ClientData::default();
    };
    // Who watches another player in first person is sent that player's data. Only the observer
    // state and the physinfo stay its own.
    let watched = player
        .observer_target
        .filter(|_| own.iuser1 == OBS_IN_EYE)
        .and_then(|target| Some((players.get(&target)?, eng.ent(target)?)));
    let (player, v) = watched.unwrap_or((player, own));
    let viewmodel = v.viewmodel.clone();
    // deadflag is never set here: UpdateClientData does not write cd->deadflag, so it stays 0.
    let mut cd = ClientData {
        origin: v.origin,
        velocity: v.velocity,
        punchangle: v.punchangle,
        flags: v.flags as i32,
        waterlevel: v.waterlevel,
        watertype: v.watertype,
        view_ofs: v.view_ofs,
        health: v.health.max(0.0),
        b_in_duck: v.b_in_duck,
        weapons: v.weapons,
        fl_time_step_sound: v.fl_time_step_sound,
        fl_duck_time: v.fl_duck_time,
        fl_swim_time: v.fl_swim_time,
        // int(pev->teleport_time).
        waterjumptime: v.teleport_time as i32,
        maxspeed: v.maxspeed,
        fov: v.fov,
        weaponanim: v.weaponanim,
        pushmsec: v.pushmsec,
        iuser1: own.iuser1,
        iuser2: own.iuser2,
        iuser3: own.iuser3,
        fuser1: v.fuser1,
        fuser2: v.fuser2,
        fuser3: v.fuser3,
        // vuser1..4 and iuser4 are not copied from pev.
        ..ClientData::default()
    };
    // The ammo block of UpdateClientData, taken when the client asks for weapons (`lw`).
    if send_weapons {
        // The bits reach the client only for a player who is not observing.
        let mut user3 = 0;
        if player.can_shoot && !player.is_defusing {
            user3 |= PLAYER_CAN_SHOOT;
        }
        if rules.freeze_period {
            user3 |= PLAYER_FREEZE_TIME_OVER;
        }
        if player.signals.get_state() & SIGNAL_BOMB != 0 {
            user3 |= PLAYER_IN_BOMB_ZONE;
        }
        if player.has_shield() {
            user3 |= PLAYER_HOLDING_SHIELD;
        }
        if own.iuser1 == OBS_NONE {
            cd.iuser3 = user3 | own.iuser3;
        }
        // The active item's id and primary ammo, for an item that uses the decrement (ClientWeapon
        // is None for the others).
        if let Some(weapon) = client_weapon(weapons, player.active) {
            cd.m_i_id = weapon.id as i32;
            cd.vuser4 = match usize::try_from(weapon.primary_ammo) {
                Ok(slot) if slot < 32 => [slot as f32, player.ammo[slot] as f32, 0.0],
                _ => [-1.0, 0.0, 0.0],
            };
        }
        cd.ammo_shells = player.ammo_buckshot;
        cd.ammo_nails = player.ammo_9mm;
        cd.ammo_cells = player.ammo_556nato;
        cd.ammo_rockets = player.ammo_556natobox;
        cd.vuser2 = [
            player.ammo_762nato as f32,
            player.ammo_45acp as f32,
            player.ammo_50ae as f32,
        ];
        cd.vuser3 = [
            player.ammo_338mag as f32,
            player.ammo_57mm as f32,
            player.ammo_357sig as f32,
        ];
        cd.m_fl_next_attack = player.next_attack;
    }
    // MODEL_INDEX(STRING(pev->viewmodel)).
    cd.viewmodel = eng.model_index(&viewmodel);
    // Q_strlcpy(cd->physinfo, ENGINE_GETPHYSINFO(ent)).
    cd.physinfo = eng.physics_info_string(ent);
    cd
}

impl Player {
    /// ClientPutInServer: the joining client is placed at a spawn spot, then at the intro camera if
    /// there is one, and left as a dead spectator with FL_SPECTATOR. The join state is SHOWLTEXT at
    /// the end of the function. The caller sends the `#Game_connected` text after a bot's own
    /// Spawn.
    #[allow(clippy::too_many_arguments)]
    pub fn put_in_server(
        eng: &mut dyn EngineApi,
        ent: u16,
        state: &mut GameState,
        actors: &mut crate::actors::Actors<'_>,
        name: &str,
        is_bot: bool,
    ) -> Player {
        let flags = eng.ent(ent).map_or(0, |v| v.flags);
        // A whole Spawn comes first, in no team and alive, under its chain.
        let hooks = actors.hooks;
        let mut spawned = None;
        hooks
            .player_spawn
            .dispatch(&mut (), eng, ent, |_, eng, ent| {
                spawned = Some(Self::first_spawn(eng, ent, state, actors, name, is_bot));
            });
        // A blocked Spawn leaves what the constructor makes.
        let (newcomer, hud, location) =
            spawned.unwrap_or_else(|| (Player::default(), HudState::default(), Default::default()));
        // EVENT_PLAYER_CHANGED_TEAM.
        state.bots.on_player_event(
            actors.hooks,
            eng,
            ent,
            Deed::Silent {
                event: crate::bots::events::event::PLAYER_CHANGED_TEAM,
                other: None,
            },
        );

        // The rest of ClientPutInServer makes it a dead spectator.
        if let Some(v) = eng.ent_mut(ent) {
            v.solid = SOLID_NOT;
            v.movetype = MOVETYPE_NOCLIP;
            v.effects = EF_NODRAW | EF_NOINTERP;
            // DAMAGE_NO.
            v.takedamage = 0;
            v.deadflag = DEAD_DEAD as u8;
        }
        spawn::set_client_maxspeed(eng, ent, 1.0);
        // This puts the box of the model in place of Spawn's hull.
        eng.set_model(ent, PLAYER_MODEL);
        // Without a camera the player stays at its spawn spot.
        let intro_camera = eng.find_entity_by_string(None, EntField::ClassName, "trigger_camera");
        let has_view = intro_camera.is_some_and(|c| join::look_through(eng, ent, c));
        if let Some(v) = eng.ent_mut(ent) {
            v.flags = (flags & FL_PROXY) | FL_CLIENT | FL_SPECTATOR;
            v.velocity = [0.0; 3];
            v.punchangle = [0.0; 3];
            v.fixangle = 1;
        }
        // A map with one camera has no next one to go to.
        let has_next_camera = has_view && actors.rules.map_cameras.is_some_and(|n| n > 1);
        Player {
            joining: Joining::ShowLText,
            intro_camera,
            intro_cam_time: if has_next_camera {
                eng.time() + 6.0
            } else {
                0.0
            },
            netname: name.to_string(),
            not_killed: true,
            just_connected: true,
            has_nightvision: false,
            // Spawn sets m_fInitHUD, so the first UpdateClientData resets the HUD.
            init_hud: true,
            // The original clears these after its Spawn. The Spawn's own state (m_bCanShoot) is not
            // set here: the spawn that reaches the client is not run in this port.
            num_spawns: 0,
            team_changed: false,
            model: ModelName::Urban,
            location,
            hud,
            ..newcomer
        }
    }

    /// The Spawn that ClientPutInServer runs first, for a player with no team.
    fn first_spawn(
        eng: &mut dyn EngineApi,
        ent: u16,
        state: &mut GameState,
        actors: &mut crate::actors::Actors<'_>,
        name: &str,
        is_bot: bool,
    ) -> (Player, HudState, location::LastLocation) {
        let ids = actors.ids;
        let flags = eng.ent(ent).map_or(0, |v| v.flags);
        // A whole Spawn comes first, in no team and alive.
        let mut hud = HudState::default();
        hud.spawn(eng.time());
        let time = eng.time();
        // The messages below go to a human, so it has to be one by now.
        if let Some(v) = eng.ent_mut(ent) {
            v.flags = (flags & FL_PROXY) | FL_CLIENT;
            // The target of the spawn point finds a whole player.
            v.classname = "player".to_string();
            v.health = SPAWN_HEALTH;
            v.takedamage = DAMAGE_AIM;
            v.solid = SOLID_SLIDEBOX;
            v.movetype = MOVETYPE_WALK;
            v.max_health = v.health;
            v.air_finished = time + AIRTIME as f32;
            v.dmg = 2.0;
            v.deadflag = DEAD_NO as u8;
            v.watertype = CONTENTS_EMPTY;
            v.gamestate = HITGROUP_SHIELD_DISABLED;
            v.friction = 1.0;
            v.gravity = 1.0;
        }
        spawn::announce_start(eng, ids, ent, actors.players);
        eng.set_model(ent, PLAYER_MODEL);
        // What the spawn point's target gives to the newcomer stays with it.
        let newcomer = Player {
            not_killed: true,
            just_connected: true,
            // In the Spawn above.
            can_shoot: !actors.rules.freeze_period,
            netname: name.to_string(),
            has_defuser: false,
            hud,
            ..Player::default()
        };
        let mut newcomer = newcomer;
        // PlayerSpawn of a player who has just connected gives nothing.
        actors
            .hooks
            .rules_player_spawn
            .dispatch(&mut (), eng, ent, |_, _, _| {});
        let (spot, _) = join::spawn_spot(
            state,
            actors,
            eng,
            ent,
            None,
            false,
            |state, actors, eng, spot| {
                join::place_at_spawn_spot(eng, ent, spot);
                actors.players.insert(ent, std::mem::take(&mut newcomer));
                join::fire_spawn_target(state, actors, eng, ent, spot);
                newcomer = actors.players.remove(&ent).unwrap_or_default();
            },
        );
        let mut hud = newcomer.hud;
        let index = eng.ent(ent).map_or(0, |v| v.modelindex);
        let model = eng.studio_model(index);
        let sequence = anim::lookup_activity(eng, model.as_deref(), anim::ACT_IDLE);
        eng.set_size(ent, HULL_MINS, HULL_MAXS);
        eng.set_origin(ent, spot.origin);
        if let Some(v) = eng.ent_mut(ent) {
            v.sequence = sequence;
            v.view_ofs = VEC_VIEW;
        }
        hud.precache(eng, ent, actors.hooks);
        spawn::night_vision_off(eng, ids, ent, actors.players);
        crate::weapons::c4::set_progress_bar_time(eng, actors.players, ids, ent, 0);
        // The newcomer is in the loops over all players too.
        let others = actors.players.iter().filter(|(&other, _)| other != ent);
        let mut everyone: Vec<(u16, u8)> = others.map(|(&e, p)| (e, p.team_index())).collect();
        everyone.push((ent, 0));
        everyone.sort_unstable();
        for &(dest, _) in &everyone {
            hud::score_attrib(eng, ids, MsgDest::One(dest), ent, 0);
        }
        hud::team_info(eng, ids, MsgDest::All, ent, 0);
        let mut location = location::LastLocation::default();
        let receivers = everyone.iter().copied();
        location.update(eng, ids, &state.bots, (ent, 0), true, receivers);
        hud::score_info(eng, ids, MsgDest::All, ent, 0, 0, 0);
        if !is_bot {
            observer::send_screen_fade(eng, ids, ent, spawn::SPAWN_FADE);
        }
        actors
            .rules
            .sync_round_timer(eng, ids, &mut hud, ent, state);
        // EVENT_PLAYER_SPAWNED (the caller sends EVENT_PLAYER_CHANGED_TEAM).
        state.bots.on_player_event(
            actors.hooks,
            eng,
            ent,
            Deed::Silent {
                event: crate::bots::events::event::PLAYER_SPAWNED,
                other: None,
            },
        );
        (newcomer, hud, location)
    }

    /// `m_iTeam` as the index the engine messages carry: UNASSIGNED 0, TERRORIST 1, CT 2, SPECTATOR
    /// 3.
    pub(crate) fn team_index(&self) -> u8 {
        if self.spectator {
            return 3;
        }
        match self.team {
            None => 0,
            Some(Team::Terrorist) => 1,
            Some(Team::CounterTerrorist) => 2,
        }
    }
}

/// set_user_info_name: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn set_client_user_info_name(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &mut Player,
    new_name: &str,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    hooks
        .set_user_info_name
        .dispatch(&mut (), eng, ent, new_name, |_, eng, a_player, a_name| {
            set_client_user_info_name_port(eng, ids, a_player, player, a_name)
        })
}

/// An HLTV proxy gets its name without a word. A dead player keeps its name until it spawns and is told so; a living one gets `new_name`
/// in its userinfo, announced to everyone by SayText and logged. Returns whether the name was set.
fn set_client_user_info_name_port(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &mut Player,
    new_name: &str,
) -> bool {
    if eng.ent(ent).is_some_and(|v| v.flags & FL_PROXY != 0) {
        eng.set_client_key_value(ent, "name", new_name);
        return true;
    }
    if is_dead(eng, ent) {
        player.new_name = Some(new_name.to_string());
        hud::client_print(eng, ids, ent, hud::HUD_PRINTTALK, "#Name_change_at_respawn");
        return false;
    }
    eng.set_client_key_value(ent, "name", new_name);
    let mut body = vec![ent as u8];
    for s in ["#Cstrike_Name_Change", player.netname.as_str(), new_name] {
        body.extend_from_slice(&s.raw());
        body.push(0);
    }
    eng.message(MsgDest::Broadcast, ids.get(Msg::SayText), &body);
    let who = crate::log_player(eng, ent, player);
    crate::util_log_printf(eng, format!("\"{who}\" changed name to \"{new_name}\"\n"));
    true
}

/// CBasePlayer::BodyTarget: the middle of the box of the player plus a share `r` of the eye height.
/// That share is stored in floats first, then the sum is rounded once.
pub(crate) fn body_target(
    absmin: [f32; 3],
    absmax: [f32; 3],
    view_ofs: [f32; 3],
    r: f64,
) -> [f32; 3] {
    [0, 1, 2].map(|i| {
        let eyes = (f64::from(view_ofs[i]) * r) as f32;
        let center = ((f64::from(absmax[i]) + f64::from(absmin[i])) * 0.5) as f32;
        center + eyes
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::spawnpoints::SpawnPoint;

    #[test]
    fn put_in_server_leaves_a_dead_spectator() {
        let mut eng = Double::new(4);
        {
            let v = eng.ent_mut(1).expect("client 1 exists");
            v.flags = FL_PROXY | FL_FAKECLIENT | FL_ONGROUND;
            v.solid = 99;
            v.movetype = 99;
            v.effects = 99;
            v.takedamage = 99;
            v.velocity = [1.0, 2.0, 3.0];
            v.punchangle = [4.0, 5.0, 6.0];
            v.fixangle = 0;
            v.maxspeed = 250.0;
        }
        // A studio model without bounds in its header: the engine gives it an empty box.
        eng.brush_bounds
            .insert(PLAYER_MODEL.to_string(), ([0.0; 3], [0.0; 3]));
        let mut tables = crate::actors::Tables::with_players(&[]);
        tables.ids = usermsg::link(&mut eng);
        let p = Player::put_in_server(
            &mut eng,
            1,
            &mut crate::entity::GameState::default(),
            &mut tables.actors(),
            "bob",
            false,
        );
        let ids = tables.ids;
        assert_eq!(p.joining, Joining::ShowLText);
        assert_eq!(p.team, None);
        assert!(!p.spectator);
        assert_eq!(p.model, ModelName::Urban);
        assert!(is_dead(&eng, 1));
        let v = eng.ent(1).expect("client 1 exists");
        assert_eq!(v.flags, FL_PROXY | FL_CLIENT | FL_SPECTATOR);
        assert_eq!(v.solid, SOLID_NOT);
        assert_eq!(v.movetype, MOVETYPE_NOCLIP);
        assert_eq!(v.effects, EF_NODRAW | EF_NOINTERP);
        assert_eq!(v.takedamage, 0);
        assert_eq!(v.velocity, [0.0; 3]);
        assert_eq!(v.punchangle, [0.0; 3]);
        assert_eq!(v.fixangle, 1);
        assert_eq!(v.maxspeed, 1.0);
        assert_eq!(v.model, "models/player.mdl");
        // SET_MODEL comes after Spawn's hull.
        assert_eq!((v.mins, v.maxs), ([0.0; 3], [0.0; 3]));
        assert_eq!((v.friction, v.gravity), (1.0, 1.0));
        // To every player, so to the newcomer too: ScoreAttrib. Then to everyone, in order:
        // TeamInfo and ScoreInfo.
        eng.sent.retain(|(_, kind, _)| {
            [
                Msg::ScoreAttrib,
                Msg::TeamInfo,
                Msg::ScoreInfo,
                Msg::TextMsg,
            ]
            .iter()
            .any(|m| ids.get(*m) == *kind)
        });
        let state = (MsgDest::One(1), ids.get(Msg::ScoreAttrib), vec![1, 0]);
        assert_eq!(eng.sent.remove(0), state);
        assert_eq!(eng.sent.len(), 2);
        let (dest, kind, body) = &eng.sent[0];
        assert_eq!(*dest, gs_hooks::surface::MsgDest::All);
        assert_eq!(*kind, ids.get(Msg::TeamInfo));
        assert_eq!(body, b"\x01UNASSIGNED\0");
        let (dest, kind, body) = &eng.sent[1];
        assert_eq!(*dest, gs_hooks::surface::MsgDest::All);
        assert_eq!(*kind, ids.get(Msg::ScoreInfo));
        assert_eq!(body, &[1, 0, 0, 0, 0, 0, 0, 0, 0]);
    }

    /// EntSelectSpawnPoint: with `coop` at the map start all players come in at the first
    /// info_player_start, and at the first Terrorist spot on a map without one. The value stays for
    /// the next map.
    #[test]
    fn with_coop_every_player_takes_the_first_start() {
        use gs_hooks::surface::CvarRef;
        for (coop, start, x) in [
            (None, true, 200.0),
            (Some("0"), true, 200.0),
            (Some("0.5"), true, 200.0),
            (Some("1"), true, 100.0),
            (Some("1"), false, 200.0),
        ] {
            let mut eng = Double::new(40);
            let mut game = crate::Game::default();
            game.state.spawn_points.clear();
            if let Some(coop) = coop {
                eng.cvar_register("coop", "0", 0);
                eng.cvar_set_string(CvarRef::Name("coop"), coop);
            }
            crate::factory::install_game_rules(&mut game.state, &mut eng);
            eng.cvar_set_string(CvarRef::Name("coop"), "0");
            game = game.for_next_map(true);
            crate::factory::install_game_rules(&mut game.state, &mut eng);
            let mut tables = crate::actors::Tables::with_players(&[]);
            tables.ids = usermsg::link(&mut eng);
            let mut spots = vec![("info_player_deathmatch", 200.0)];
            if start {
                spots.insert(0, ("info_player_start", 100.0));
            }
            for (class, x) in spots {
                let ent = eng.create_entity().expect("a free edict");
                let v = eng.ent_mut(ent).unwrap();
                v.classname = class.into();
                v.origin = [x, 200.0, 300.0];
                game.state.spawn_points.push(SpawnPoint {
                    ent,
                    deathmatch: class == "info_player_deathmatch",
                    master: None,
                    origin: [x, 200.0, 300.0],
                    angles: [0.0; 3],
                    removed: false,
                });
            }
            let state = &mut game.state;
            Player::put_in_server(&mut eng, 1, state, &mut tables.actors(), "bob", false);
            assert_eq!(
                eng.ent(1).unwrap().origin[0],
                x,
                "coop {coop:?}, start {start}"
            );
        }
    }

    /// ClientPutInServer: its Spawn has no team, so it takes the first Terrorist spot, and the CT
    /// walk goes on from there.
    #[test]
    fn without_a_camera_the_newcomer_stays_at_the_spot_of_its_spawn() {
        let mut eng = Double::new(4);
        let mut tables = crate::actors::Tables::with_players(&[]);
        tables.ids = usermsg::link(&mut eng);
        let mut state = GameState::default();
        for (ent, deathmatch, x) in [(2, false, 100.0), (3, true, 200.0)] {
            state.spawn_points.push(SpawnPoint {
                ent,
                deathmatch,
                master: None,
                origin: [x, 200.0, 300.0],
                angles: [5.0, 90.0, 10.0],
                removed: false,
            });
        }

        Player::put_in_server(&mut eng, 1, &mut state, &mut tables.actors(), "bob", false);

        let v = eng.ent(1).expect("client 1 exists");
        assert_eq!(v.origin, [200.0, 200.0, 301.0]);
        assert_eq!(v.v_angle, [0.0; 3]);
        assert_eq!(v.angles, [5.0, 90.0, 10.0]);
        assert_eq!(v.view_ofs, VEC_VIEW);
        assert_eq!(state.last_ct_spawn, Some(3));
    }

    #[test]
    fn client_data_hides_the_can_shoot_bit_while_defusing() {
        let mut eng = Double::new(2);
        let player = Player {
            can_shoot: true,
            is_defusing: true,
            ..Player::default()
        };
        let players = BTreeMap::from([(1, player)]);

        let cd = client_data(
            &mut eng,
            1,
            &players,
            &Rules::default(),
            &Weapons::default(),
            true,
        );

        assert_eq!(cd.iuser3 & PLAYER_CAN_SHOOT, 0);
    }
}
