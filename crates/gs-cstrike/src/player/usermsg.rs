//! The user messages the game DLL registers at map load. Ids come from
//! registration order, so the order and the sizes are part of the wire.

use gs_hooks::surface::EngineApi;

/// A registered user message. The discriminant is the position in `USER_MSGS`,
/// so `Msg::ALL[i] as usize == i` and the id of `Msg::X` is `Ids` slot `X as usize`.
/// Every message of the original is named, including the ones nothing sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code, clippy::upper_case_acronyms, clippy::enum_variant_names)] // The names are the original's, and it never sends some of them.
#[repr(u8)]
pub(crate) enum Msg {
    VoiceMask,
    ReqState,
    CurWeapon,
    Geiger,
    Flashlight,
    FlashBat,
    Health,
    Damage,
    Battery,
    Train,
    HudTextPro,
    HudText,
    SayText,
    TextMsg,
    WeaponList,
    ResetHUD,
    InitHUD,
    ViewMode,
    GameTitle,
    DeathMsg,
    ScoreAttrib,
    ScoreInfo,
    TeamInfo,
    TeamScore,
    GameMode,
    MOTD,
    ServerName,
    AmmoPickup,
    WeapPickup,
    ItemPickup,
    HideWeapon,
    SetFOV,
    ShowMenu,
    ScreenShake,
    ScreenFade,
    AmmoX,
    SendAudio,
    RoundTime,
    Money,
    ArmorType,
    BlinkAcct,
    StatusValue,
    StatusText,
    StatusIcon,
    BarTime,
    ReloadSound,
    Crosshair,
    NVGToggle,
    Radar,
    Spectator,
    VGUIMenu,
    TutorText,
    TutorLine,
    TutorState,
    TutorClose,
    AllowSpec,
    BombDrop,
    BombPickup,
    ClCorpse,
    HostagePos,
    HostageK,
    HLTV,
    SpecHealth,
    ForceCam,
    ADStop,
    ReceiveW,
    CZCareer,
    CZCareerHUD,
    ShadowIdx,
    TaskTime,
    Scenario,
    BotVoice,
    BuyClose,
    SpecHealth2,
    BarTime2,
    ItemStatus,
    Location,
    BotProgress,
    Brass,
    Fog,
    ShowTimer,
    HudTextArgs,
    Account,
    HealthInfo,
}

impl Msg {
    /// Every message, in registration order.
    #[cfg(test)]
    pub(crate) const ALL: [Msg; COUNT] = [
        Msg::VoiceMask,
        Msg::ReqState,
        Msg::CurWeapon,
        Msg::Geiger,
        Msg::Flashlight,
        Msg::FlashBat,
        Msg::Health,
        Msg::Damage,
        Msg::Battery,
        Msg::Train,
        Msg::HudTextPro,
        Msg::HudText,
        Msg::SayText,
        Msg::TextMsg,
        Msg::WeaponList,
        Msg::ResetHUD,
        Msg::InitHUD,
        Msg::ViewMode,
        Msg::GameTitle,
        Msg::DeathMsg,
        Msg::ScoreAttrib,
        Msg::ScoreInfo,
        Msg::TeamInfo,
        Msg::TeamScore,
        Msg::GameMode,
        Msg::MOTD,
        Msg::ServerName,
        Msg::AmmoPickup,
        Msg::WeapPickup,
        Msg::ItemPickup,
        Msg::HideWeapon,
        Msg::SetFOV,
        Msg::ShowMenu,
        Msg::ScreenShake,
        Msg::ScreenFade,
        Msg::AmmoX,
        Msg::SendAudio,
        Msg::RoundTime,
        Msg::Money,
        Msg::ArmorType,
        Msg::BlinkAcct,
        Msg::StatusValue,
        Msg::StatusText,
        Msg::StatusIcon,
        Msg::BarTime,
        Msg::ReloadSound,
        Msg::Crosshair,
        Msg::NVGToggle,
        Msg::Radar,
        Msg::Spectator,
        Msg::VGUIMenu,
        Msg::TutorText,
        Msg::TutorLine,
        Msg::TutorState,
        Msg::TutorClose,
        Msg::AllowSpec,
        Msg::BombDrop,
        Msg::BombPickup,
        Msg::ClCorpse,
        Msg::HostagePos,
        Msg::HostageK,
        Msg::HLTV,
        Msg::SpecHealth,
        Msg::ForceCam,
        Msg::ADStop,
        Msg::ReceiveW,
        Msg::CZCareer,
        Msg::CZCareerHUD,
        Msg::ShadowIdx,
        Msg::TaskTime,
        Msg::Scenario,
        Msg::BotVoice,
        Msg::BuyClose,
        Msg::SpecHealth2,
        Msg::BarTime2,
        Msg::ItemStatus,
        Msg::Location,
        Msg::BotProgress,
        Msg::Brass,
        Msg::Fog,
        Msg::ShowTimer,
        Msg::HudTextArgs,
        Msg::Account,
        Msg::HealthInfo,
    ];
}

/// The ids the engine gave the registered user messages, indexed by `Msg`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Ids([u8; COUNT]);

impl Default for Ids {
    /// Before LinkUserMessages every id is 0. `server_activate` links them first.
    fn default() -> Self {
        Ids([0; COUNT])
    }
}

impl Ids {
    /// The id the engine gave `msg`.
    pub(crate) fn get(&self, msg: Msg) -> u8 {
        self.0[msg as usize]
    }
}

/// Registers the user messages in original order. The original CS 1.6 build defines BUILD_LATEST
/// (CMakeLists.txt:379), so Account and HealthInfo are registered. The two voice messages come
/// first: worldspawn installs the game rules, whose constructor runs CVoiceGameMgr::Init, before
/// ClientPrecache links the rest. The ids match the original server's.
pub(crate) fn link(eng: &mut dyn EngineApi) -> Ids {
    let mut ids = [0u8; COUNT];
    for (i, (name, size)) in USER_MSGS.iter().enumerate() {
        ids[i] = eng.reg_user_msg(name, *size);
    }
    Ids(ids)
}

/// How many user messages the game registers.
pub(crate) const COUNT: usize = 84;

/// Every REG_USER_MSG in registration order, with its size: VoiceMask and ReqState (VoiceMask is
/// VOICE_MAX_PLAYERS_DW * 4 * 2 = 8 bytes), then LinkUserMessages, where entry `i` is at `i` up to
/// HudTextArgs, then Account and HealthInfo.
const USER_MSGS: [(&str, i8); COUNT] = [
    ("VoiceMask", 8),
    ("ReqState", 0),
    ("CurWeapon", 3),
    ("Geiger", 1),
    ("Flashlight", 2),
    ("FlashBat", 1),
    ("Health", 1),
    ("Damage", 12),
    ("Battery", 2),
    ("Train", 1),
    ("HudTextPro", -1),
    ("HudText", -1),
    ("SayText", -1),
    ("TextMsg", -1),
    ("WeaponList", -1),
    ("ResetHUD", 0),
    ("InitHUD", 0),
    ("ViewMode", 0),
    ("GameTitle", 1),
    ("DeathMsg", -1),
    ("ScoreAttrib", 2),
    ("ScoreInfo", 9),
    ("TeamInfo", -1),
    ("TeamScore", -1),
    ("GameMode", 1),
    ("MOTD", -1),
    ("ServerName", -1),
    ("AmmoPickup", 2),
    ("WeapPickup", 1),
    ("ItemPickup", -1),
    ("HideWeapon", 1),
    ("SetFOV", 1),
    ("ShowMenu", -1),
    ("ScreenShake", 6),
    ("ScreenFade", 10),
    ("AmmoX", 2),
    ("SendAudio", -1),
    ("RoundTime", 2),
    ("Money", 5),
    ("ArmorType", 1),
    ("BlinkAcct", 1),
    ("StatusValue", -1),
    ("StatusText", -1),
    ("StatusIcon", -1),
    ("BarTime", 2),
    ("ReloadSound", 2),
    ("Crosshair", 1),
    ("NVGToggle", 1),
    ("Radar", 7),
    ("Spectator", 2),
    ("VGUIMenu", -1),
    ("TutorText", -1),
    ("TutorLine", -1),
    ("TutorState", -1),
    ("TutorClose", -1),
    ("AllowSpec", 1),
    ("BombDrop", 7),
    ("BombPickup", 0),
    ("ClCorpse", -1),
    ("HostagePos", 8),
    ("HostageK", 1),
    ("HLTV", 2),
    ("SpecHealth", 1),
    ("ForceCam", 3),
    ("ADStop", 0),
    ("ReceiveW", 1),
    ("CZCareer", -1),
    ("CZCareerHUD", -1),
    ("ShadowIdx", 4),
    ("TaskTime", 4),
    ("Scenario", -1),
    ("BotVoice", 2),
    ("BuyClose", 0),
    ("SpecHealth2", 2),
    ("BarTime2", 4),
    ("ItemStatus", 1),
    ("Location", -1),
    ("BotProgress", -1),
    ("Brass", -1),
    ("Fog", 7),
    ("ShowTimer", 0),
    ("HudTextArgs", -1),
    ("Account", 5),
    ("HealthInfo", 5),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;

    /// Ids the original server (the original with the stock CS 1.6 game DLL) sent on a de_dust2
    /// join, read from a `probe join` transcript of it.
    const ORIGINAL_IDS: [(Msg, u8); 38] = [
        (Msg::CurWeapon, 66),
        (Msg::FlashBat, 69),
        (Msg::Health, 70),
        (Msg::Damage, 71),
        (Msg::Battery, 72),
        (Msg::Train, 73),
        (Msg::TextMsg, 77),
        (Msg::WeaponList, 78),
        (Msg::ResetHUD, 79),
        (Msg::InitHUD, 80),
        (Msg::ViewMode, 81),
        (Msg::ScoreAttrib, 84),
        (Msg::ScoreInfo, 85),
        (Msg::TeamInfo, 86),
        (Msg::TeamScore, 87),
        (Msg::GameMode, 88),
        (Msg::MOTD, 89),
        (Msg::ServerName, 90),
        (Msg::AmmoPickup, 91),
        (Msg::WeapPickup, 92),
        (Msg::HideWeapon, 94),
        (Msg::SetFOV, 95),
        (Msg::ShowMenu, 96),
        (Msg::ScreenFade, 98),
        (Msg::AmmoX, 99),
        (Msg::RoundTime, 101),
        (Msg::Money, 102),
        (Msg::StatusIcon, 107),
        (Msg::BarTime, 108),
        (Msg::NVGToggle, 111),
        (Msg::VGUIMenu, 114),
        (Msg::AllowSpec, 119),
        (Msg::ForceCam, 127),
        (Msg::ADStop, 128),
        (Msg::ShadowIdx, 132),
        (Msg::ItemStatus, 139),
        (Msg::Account, 146),
        (Msg::HealthInfo, 147),
    ];

    #[test]
    fn ids_match_the_original() {
        let mut eng = Double::new(4);
        let ids = link(&mut eng);
        for (msg, id) in ORIGINAL_IDS {
            assert_eq!(ids.get(msg), id, "{msg:?}");
        }
    }

    /// Variant `i` of `Msg` names `USER_MSGS[i]`, so the typed index and the table agree.
    #[test]
    fn msg_variant_i_names_user_msgs_i() {
        for (i, msg) in Msg::ALL.iter().enumerate() {
            assert_eq!(*msg as usize, i);
            assert_eq!(format!("{msg:?}"), USER_MSGS[i].0);
        }
    }

    #[test]
    fn ids_follow_registration_order() {
        let mut eng = Double::new(4);
        let ids = link(&mut eng);
        for (i, msg) in Msg::ALL.iter().enumerate() {
            assert_eq!(ids.get(*msg), 64 + i as u8, "{msg:?}");
        }
    }
}
