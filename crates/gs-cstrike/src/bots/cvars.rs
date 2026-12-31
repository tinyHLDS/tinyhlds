//! The cvars of the bots (Bot_RegisterCVars).

use gs_hooks::surface::{fcvar, CvarRef, EngineApi};

use super::profile::Difficulty;

const SERVER: u32 = fcvar::SERVER;

// `bot_show_nav` and `bot_nav_edit` belong to the mesh editor, which is not ported. The order of
// Bot_RegisterCVars, defaults and flags.
crate::multiplay::cvars! {
    traceview: "bot_traceview", "0", SERVER;
    stop: "bot_stop", "0", SERVER;
    show_nav: "bot_show_nav", "0", SERVER;
    show_danger: "bot_show_danger", "0", SERVER;
    nav_edit: "bot_nav_edit", "0", SERVER;
    nav_zdraw: "bot_nav_zdraw", "4", SERVER;
    walk: "bot_walk", "0", SERVER;
    difficulty: "bot_difficulty", "0", SERVER;
    debug: "bot_debug", "0", SERVER;
    quicksave: "bot_quicksave", "0", SERVER;
    quota: "bot_quota", "0", SERVER;
    prefix: "bot_prefix", "", SERVER;
    allow_rogues: "bot_allow_rogues", "1", SERVER;
    allow_pistols: "bot_allow_pistols", "1", SERVER;
    allow_shotguns: "bot_allow_shotguns", "1", SERVER;
    allow_sub_machine_guns: "bot_allow_sub_machine_guns", "1", SERVER;
    allow_rifles: "bot_allow_rifles", "1", SERVER;
    allow_machine_guns: "bot_allow_machine_guns", "1", SERVER;
    allow_grenades: "bot_allow_grenades", "1", SERVER;
    allow_snipers: "bot_allow_snipers", "1", SERVER;
    allow_shield: "bot_allow_shield", "1", SERVER;
    join_team: "bot_join_team", "any", SERVER;
    join_after_player: "bot_join_after_player", "1", SERVER;
    auto_vacate: "bot_auto_vacate", "1", SERVER;
    zombie: "bot_zombie", "0", SERVER;
    defer_to_human: "bot_defer_to_human", "0", SERVER;
    chatter: "bot_chatter", "normal", SERVER;
    profile_db: "bot_profile_db", "BotProfile.db", SERVER;
    deathmatch: "bot_deathmatch", "0", SERVER;
    quota_mode: "bot_quota_mode", "normal", SERVER;
    join_delay: "bot_join_delay", "0", SERVER;
    freeze: "bot_freeze", "0", 0;
    mimic: "bot_mimic", "0", 0;
    mimic_yaw_offset: "bot_mimic_yaw_offset", "0", 0;
    excellent_morale: "bot_excellent_morale", "0", 0;
}

/// A server that starts without bots has none of these cvars, and `None` stands for that.
pub(crate) fn register(eng: &mut dyn EngineApi, bots_allowed: bool) -> Option<Cvars> {
    bots_allowed.then(|| Cvars::register(eng))
}

impl Cvars {
    pub(crate) fn difficulty_level(&self, eng: &dyn EngineApi) -> Difficulty {
        match eng.cvar_get_float(CvarRef::Handle(self.difficulty)) {
            value if value < 0.9 => Difficulty::Easy,
            value if value < 1.9 => Difficulty::Normal,
            value if value < 2.9 => Difficulty::Hard,
            _ => Difficulty::Expert,
        }
    }
}
