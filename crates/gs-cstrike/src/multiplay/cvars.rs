//! The game's cvars: the registration GameDLLInit does and the reads of ReadMultiplayCvars.

use gs_hooks::surface::{fcvar, CvarHandle, CvarRef, EngineApi};

use crate::bots;

/// `APP_VERSION`, the version of the original game this port follows, and whose port it is.
pub(crate) const APP_VERSION: &str = "5.30.0.0-tinyhlds";

const SERVER: u32 = fcvar::SERVER;
const UNLOGGED: u32 = fcvar::SERVER | fcvar::UNLOGGED;

/// One line per cvar: the field that holds its handle, its name, default and flags.
macro_rules! cvars {
    ($($field:ident: $name:literal, $default:expr, $flags:expr;)+ $(@optional { $($optional:ident;)+ })?) => {
        /// The handles of the cvars. A field is the cvar's name without its first part
        /// (`mp_`, `bot_`).
        // Many are read by name, where the original looks them up again.
        #[allow(dead_code)]
        #[derive(Clone, Copy, Debug, Default)]
        pub(crate) struct Cvars {
            $(pub(crate) $field: gs_hooks::surface::CvarHandle,)+
            $( $(pub(crate) $optional: Option<gs_hooks::surface::CvarHandle>,)+ )?
        }

        impl Cvars {
            pub(crate) fn register(eng: &mut dyn gs_hooks::surface::EngineApi) -> Self {
                Cvars {
                    $($field: eng.cvar_register($name, $default, $flags),)+
                    $( $($optional: None,)+ )?
                }
            }
        }
    };
}

pub(crate) use cvars;

// The order of GameDLLInit, defaults and flags.
cvars! {
    displaysoundlist: "displaysoundlist", "0", 0;
    timelimit: "mp_timelimit", "0", SERVER;
    friendlyfire: "mp_friendlyfire", "0", SERVER;
    infinite_ammo: "mp_infinite_ammo", "0", SERVER;
    infinite_grenades: "mp_infinite_grenades", "0", SERVER;
    flashlight: "mp_flashlight", "0", SERVER;
    decalfrequency: "decalfrequency", "30", SERVER;
    round_time: "mp_roundtime", "5", SERVER;
    buytime: "mp_buytime", "1.5", SERVER;
    freezetime: "mp_freezetime", "6", SERVER;
    c4timer: "mp_c4timer", "45", SERVER;
    autokick: "mp_autokick", "1", SERVER;
    autokick_timeout: "mp_autokick_timeout", "-1", SERVER;
    sv_restartround: "sv_restartround", "0", SERVER;
    sv_restart: "sv_restart", "0", SERVER;
    limit_teams: "mp_limitteams", "2", SERVER;
    autoteambalance: "mp_autoteambalance", "1", SERVER;
    tkpunish: "mp_tkpunish", "0", SERVER;
    hostagepenalty: "mp_hostagepenalty", "13", SERVER;
    logmessages: "mp_logmessages", "1", SERVER;
    forcecamera: "mp_forcecamera", "0", SERVER;
    forcechasecam: "mp_forcechasecam", "0", SERVER;
    mapvoteratio: "mp_mapvoteratio", "0.66", SERVER;
    maxrounds: "mp_maxrounds", "0", SERVER;
    winlimit: "mp_winlimit", "0", SERVER;
    win_difference: "mp_windifference", "1", SERVER;
    fadetoblack: "mp_fadetoblack", "0", SERVER;
    logdetail: "mp_logdetail", "0", SERVER;
    startmoney: "mp_startmoney", "800", SERVER;
    playerid: "mp_playerid", "0", SERVER;
    allow_spectators: "allow_spectators", "1.0", SERVER;
    chattime: "mp_chattime", "10", SERVER;
    kickpercent: "mp_kickpercent", "0.66", SERVER;
    fragsleft: "mp_fragsleft", "0", UNLOGGED;
    timeleft: "mp_timeleft", "0", UNLOGGED;
    humans_join_team: "humans_join_team", "any", SERVER;
    scoreboard_showhealth: "mp_scoreboard_showhealth", "3", SERVER;
    scoreboard_showmoney: "mp_scoreboard_showmoney", "3", SERVER;
    scoreboard_showdefkit: "mp_scoreboard_showdefkit", "1", SERVER;
    game_version: "game_version", APP_VERSION, SERVER;
    maxmoney: "mp_maxmoney", "16000", SERVER;
    round_infinite: "mp_round_infinite", "0", SERVER;
    hegrenade_penetration: "mp_hegrenade_penetration", "0", 0;
    nadedrops: "mp_nadedrops", "0", 0;
    weapondrop: "mp_weapondrop", "1", 0;
    ammodrop: "mp_ammodrop", "1", 0;
    roundrespawn_time: "mp_roundrespawn_time", "20", 0;
    auto_reload_weapons: "mp_auto_reload_weapons", "0", 0;
    refill_bpammo_weapons: "mp_refill_bpammo_weapons", "0", 0;
    freeforall: "mp_freeforall", "0", SERVER;
    auto_join_team: "mp_auto_join_team", "0", 0;
    max_teamkills: "mp_max_teamkills", "3", 0;
    fraglimit: "mp_fraglimit", "0", SERVER;
    round_restart_delay: "mp_round_restart_delay", "5", SERVER;
    showtriggers: "showtriggers", "0", 0;
    hostage_hurtable: "mp_hostage_hurtable", "1", SERVER;
    hostage_fear: "mp_hostage_fear", "1", SERVER;
    roundover: "mp_roundover", "0", SERVER;
    forcerespawn: "mp_forcerespawn", "0", SERVER;
    show_radioicon: "mp_show_radioicon", "1", 0;
    show_scenarioicon: "mp_show_scenarioicon", "0", SERVER;
    old_bomb_defused_sound: "mp_old_bomb_defused_sound", "1", 0;
    item_staytime: "mp_item_staytime", "300", SERVER;
    legacy_bombtarget_touch: "mp_legacy_bombtarget_touch", "1", 0;
    respawn_immunitytime: "mp_respawn_immunitytime", "0", SERVER;
    respawn_immunity_effects: "mp_respawn_immunity_effects", "1", SERVER;
    respawn_immunity_force_unset: "mp_respawn_immunity_force_unset", "1", SERVER;
    kill_filled_spawn: "mp_kill_filled_spawn", "1", 0;
    afk_bomb_drop_time: "mp_afk_bomb_drop_time", "0", SERVER;
    buy_anywhere: "mp_buy_anywhere", "0", SERVER;
    give_player_c4: "mp_give_player_c4", "1", SERVER;
    allow_point_servercommand: "mp_allow_point_servercommand", "0", 0;
    hullbounds_sets: "mp_hullbounds_sets", "1", 0;
    unduck_method: "mp_unduck_method", "0", 0;
    weapons_allow_map_placed: "mp_weapons_allow_map_placed", "1", SERVER;
    ff_damage_reduction_bullets: "ff_damage_reduction_bullets", "0.35", SERVER;
    ff_damage_reduction_grenade: "ff_damage_reduction_grenade", "0.25", SERVER;
    ff_damage_reduction_grenade_self: "ff_damage_reduction_grenade_self", "1", SERVER;
    ff_damage_reduction_other: "ff_damage_reduction_other", "0.25", SERVER;
    radio_timeout: "mp_radio_timeout", "1.5", SERVER;
    radio_maxinround: "mp_radio_maxinround", "60", SERVER;
    falldamage: "mp_falldamage", "1", SERVER;
    ct_default_grenades: "mp_ct_default_grenades", "", 0;
    ct_give_player_knife: "mp_ct_give_player_knife", "1", 0;
    ct_default_weapons_secondary: "mp_ct_default_weapons_secondary", "usp", 0;
    ct_default_weapons_primary: "mp_ct_default_weapons_primary", "", 0;
    t_default_grenades: "mp_t_default_grenades", "", 0;
    t_give_player_knife: "mp_t_give_player_knife", "1", 0;
    t_default_weapons_secondary: "mp_t_default_weapons_secondary", "glock18", 0;
    t_default_weapons_primary: "mp_t_default_weapons_primary", "", 0;
    default_weapons_random: "mp_default_weapons_random", "", 0;
    free_armor: "mp_free_armor", "0", 0;
    team_flash: "mp_team_flash", "1", 0;
    sv_allchat: "sv_allchat", "0", 0;
    sv_safe_chat: "sv_safe_chat", "1", 0;
    sv_autobunnyhopping: "sv_autobunnyhopping", "0", 0;
    sv_enablebunnyhopping: "sv_enablebunnyhopping", "0", 0;
    plant_c4_anywhere: "mp_plant_c4_anywhere", "0", 0;
    give_c4_frags: "mp_give_c4_frags", "3", 0;
    hostages_rescued_ratio: "mp_hostages_rescued_ratio", "1.0", 0;
    legacy_vehicle_block: "mp_legacy_vehicle_block", "1", 0;
    dying_time: "mp_dying_time", "3.0", 0;
    deathmsg_flags: "mp_deathmsg_flags", "abc", 0;
    assist_damage_threshold: "mp_assist_damage_threshold", "40", 0;
    freezetime_duck: "mp_freezetime_duck", "1", 0;
    freezetime_jump: "mp_freezetime_jump", "1", 0;
    jump_height: "mp_jump_height", "45", SERVER;
    longjump_cooldown: "mp_longjump_cooldown", "0.0", 0;
    defuser_allocation: "mp_defuser_allocation", "0", 0;
    location_area_info: "mp_location_area_info", "0", 0;
    chat_loc_fallback: "mp_chat_loc_fallback", "1", 0;
    item_respawn_time: "mp_item_respawn_time", "30", SERVER;
    weapon_respawn_time: "mp_weapon_respawn_time", "20", SERVER;
    ammo_respawn_time: "mp_ammo_respawn_time", "20", SERVER;
    vote_flags: "mp_vote_flags", "km", 0;
    votemap_min_time: "mp_votemap_min_time", "180", 0;
    randomspawn: "mp_randomspawn", "0", SERVER;
    bot_enable: "bot_enable", "0", 0;
    hostage_ai_enable: "hostage_ai_enable", "0", 0;
    logkills: "mp_logkills", "1", SERVER;
    playerid_showhealth: "mp_playerid_showhealth", "1", 0;
    playerid_field: "mp_playerid_field", "3", 0;
    stamina_restore_rate: "mp_stamina_restore_rate", "0", 0;
    flymove_method: "mp_flymove_method", "0", 0;
    knockback: "mp_knockback", "170", 0;
    knife_wall_sparks: "mp_knife_wall_sparks", "0", 0;
    show_bomb_timer: "mp_show_bomb_timer", "0", 0;
    @optional {
        hostage_debug;
        hostage_stop;
    }
}

/// Runs once, when the game loads. `game_init.cfg` runs at once, so that the settings it
/// makes decide what is registered after it. Bots are allowed when `bot_enable` is above 0
/// then.
///
/// Of its flags only the one for the bots is read: `g_bIsBeta` has no reader and this server
/// runs no Condition Zero.
pub(crate) fn game_init(eng: &mut dyn EngineApi) -> (Cvars, Option<bots::Cvars>) {
    for name in super::commands::NAMES {
        eng.add_server_command(name);
    }
    let mut cvars = Cvars::register(eng);
    eng.server_print(&format!("tinyhlds game version: {APP_VERSION}\n"));
    eng.server_command("exec game_init.cfg\n");
    eng.server_execute();
    hostage_register_cvars(eng, &mut cvars);
    // UTIL_AreBotsAllowed on a dedicated server, called.
    let bots_allowed = eng.cvar_get_float(CvarRef::Handle(cvars.bot_enable)) > 0.0;
    let bot_cvars = bots::register_cvars(eng, bots_allowed);
    voice_register_cvars(eng);
    (cvars, bot_cvars)
}

/// Without `hostage_ai_enable` there is no `hostage_stop`, and reading it gives 0.
fn hostage_register_cvars(eng: &mut dyn EngineApi, cvars: &mut Cvars) {
    if eng.cvar_get_float(CvarRef::Handle(cvars.hostage_ai_enable)) == 0.0 {
        return;
    }
    cvars.hostage_debug = Some(eng.cvar_register("hostage_debug", "0", SERVER));
    cvars.hostage_stop = Some(eng.cvar_register("hostage_stop", "0", SERVER));
}

/// Registering a name that exists keeps the cvar that is there.
fn voice_register_cvars(eng: &mut dyn EngineApi) {
    eng.cvar_register("voice_serverdebug", "0", 0);
    eng.cvar_register("sv_alltalk", "0", SERVER);
}

/// What ReadMultiplayCvars reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RoundTimes {
    /// `m_iRoundTime`: mp_roundtime minutes, in seconds. At 0 the round has no time limit.
    pub(crate) round_time: i32,
    /// `m_iIntroRoundTime`: mp_freezetime, before the constructor adds 2.
    pub(crate) intro_round_time: i32,
    /// `m_iLimitTeams`: mp_limitteams.
    pub(crate) limit_teams: i32,
    /// `m_iC4Timer`: mp_c4timer.
    pub(crate) c4_timer: i32,
}

/// The longest round, in seconds, and the mp_roundtime it stands for.
const MAX_ROUND_TIME: i32 = 30000;

impl RoundTimes {
    /// The four cvars as they are.
    pub(super) fn read(eng: &dyn EngineApi, cv: &Cvars) -> Self {
        let get = |cvar| eng.cvar_get_float(CvarRef::Handle(cvar));
        RoundTimes {
            round_time: (f64::from(get(cv.round_time)) * 60.0) as i32,
            intro_round_time: get(cv.freezetime) as i32,
            limit_teams: get(cv.limit_teams) as i32,
            c4_timer: get(cv.c4timer) as i32,
        }
    }
}

/// A value that is out of range is set in the cvar too. Free for all turns friendly fire off.
pub(crate) fn read_multiplay_cvars(eng: &mut dyn EngineApi, cv: &Cvars) -> RoundTimes {
    let mut times = RoundTimes::read(eng, cv);
    if times.round_time > MAX_ROUND_TIME {
        eng.cvar_set_float(CvarRef::Handle(cv.round_time), 500.0);
        times.round_time = MAX_ROUND_TIME;
    }
    for (value, cvar) in [
        (&mut times.round_time, cv.round_time),
        (&mut times.intro_round_time, cv.freezetime),
        (&mut times.c4_timer, cv.c4timer),
        (&mut times.limit_teams, cv.limit_teams),
    ] {
        if *value < 0 {
            eng.cvar_set_float(CvarRef::Handle(cvar), 0.0);
            *value = 0;
        }
    }
    if eng.cvar_get_float(CvarRef::Handle(cv.freeforall)) != 0.0 {
        eng.cvar_set_float(CvarRef::Handle(cv.friendlyfire), 0.0);
    }
    times
}

/// A count cvar as an int. A negative one is set to 0.
pub(crate) fn read_counter(eng: &mut dyn EngineApi, cvar: CvarHandle) -> i32 {
    let value = eng.cvar_get_float(CvarRef::Handle(cvar)) as i32;
    if value < 0 {
        eng.cvar_set_float(CvarRef::Handle(cvar), 0.0);
    }
    value.max(0)
}

/// mp_windifference as an int. One under 1 is set to 1.
pub(crate) fn read_win_difference(eng: &mut dyn EngineApi, cvar: CvarHandle) -> i32 {
    let value = eng.cvar_get_float(CvarRef::Handle(cvar)) as i32;
    if value < 1 {
        eng.cvar_set_float(CvarRef::Handle(cvar), 1.0);
    }
    value.max(1)
}
