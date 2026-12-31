//! The `worldspawn` keys the engine and the game read, and the precache the world makes after
//! the weapons: ClientPrecache, BotPrecache and the sounds and gibs of CWorld::Precache.

use gs_hooks::surface::{CvarRef, EngineApi, ForceType};

use crate::entity::GameState;
use crate::entvars::{alloc_string, atof, atof_f64, atoi};

/// SF_WORLD_DARK, SF_WORLD_TITLE and SF_WORLD_FORCETEAM.
pub(crate) const SF_WORLD_DARK: i32 = 1 << 0;
pub(crate) const SF_WORLD_TITLE: i32 = 1 << 1;
pub(crate) const SF_WORLD_FORCETEAM: i32 = 1 << 2;

/// LANGUAGE_GERMAN: the `sv_language` value that picks the German gibs.
pub(crate) const LANGUAGE_GERMAN: i32 = 1;

/// What ClientPrecache keeps for the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ClientPrecache {
    /// g_iShadowSprite, the shadow sprite InitHUD names.
    pub(crate) shadow_model: u16,
    /// m_usResetDecals, the decal reset event.
    pub(crate) decal_reset: u16,
}

/// The first ten of sPlayerModelFiles. CS precaches these and not the two CZ models
/// (numPlayerModels).
const PLAYER_MODELS: [&str; 10] = [
    "models/player.mdl",
    "models/player/leet/leet.mdl",
    "models/player/gign/gign.mdl",
    "models/player/vip/vip.mdl",
    "models/player/gsg9/gsg9.mdl",
    "models/player/guerilla/guerilla.mdl",
    "models/player/arctic/arctic.mdl",
    "models/player/sas/sas.mdl",
    "models/player/terror/terror.mdl",
    "models/player/urban/urban.mdl",
];

/// A bounding box with no size, the `temp` vector of ClientPrecache.
const ZERO: [f32; 3] = [0.0; 3];

/// What the map's `worldspawn` entity says beyond its entvars. The map's title, the
/// `message` key, is pev->message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorldInfo {
    /// The `wad` key, split on `;`. Names as written in the map.
    pub wads: Vec<String>,
    /// Whether `chaptertitle` or the entvars `netname` key allocated the world title, including an
    /// empty string. The original checks the non-null string_t, not its contents.
    pub chapter_title_was_set: bool,
    /// gDisplayTitle, set at the end of CWorld::Precache from SF_WORLD_TITLE.
    pub display_title: bool,
    /// `g_szMapBriefingText`, loaded once by CWorld::Spawn from maps/<map>.txt or default.txt.
    /// Raw bytes, as the client gets them in ShowMenu.
    pub(crate) briefing: Vec<u8>,
}

/// The map briefing it reads and precaches after CWorld::Precache. The name is cut to the 63 bytes
/// of its `char szMapBriefingFile[64]`. `Q_strncpy` is strncpy with 510: the text stops at the
/// file's first NUL and at 510 bytes, and bytes 510-511 of the buffer stay zero.
pub(crate) fn load_briefing(eng: &mut dyn EngineApi) -> Vec<u8> {
    let map = format!("maps/{}.txt", eng.map_name());
    let map = gs_proto::text::cut(&map, 63).into_owned();
    let (path, file) = match eng.load_file(&map).filter(|file| !file.is_empty()) {
        Some(file) => (map, file),
        None => match eng
            .load_file("maps/default.txt")
            .filter(|file| !file.is_empty())
        {
            Some(file) => ("maps/default.txt".to_string(), file),
            None => return Vec::new(),
        },
    };
    eng.precache_generic(&path);
    let text = file.split(|&b| b == 0).next().unwrap_or_default();
    text[..text.len().min(510)].to_vec()
}

impl WorldInfo {
    pub(crate) fn from_keys(keys: &[(String, String)]) -> Self {
        let mut world = WorldInfo::default();
        for (k, v) in keys {
            if k == "wad" {
                world.wads = v
                    .split(';')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
            } else if k == "chaptertitle" || k.eq_ignore_ascii_case("netname") {
                world.chapter_title_was_set = true;
            }
        }
        world
    }
}

/// The class sees this key only after EntvarsKeyvalue declined it. The cvar writes are therefore
/// made as the map's keys arrive, and class keys that share an entvars destination retain their
/// map order.
pub(crate) fn key_value(eng: &mut dyn EngineApi, ent: u16, key: &str, value: &str) -> bool {
    match key {
        "skyname" => eng.cvar_set_string(CvarRef::Name("sv_skyname"), value),
        "sounds" => eng.set_cd_audio_track(atoi(value)),
        "WaveHeight" => {
            let wave_height = (atof_f64(value) * 0.125) as f32;
            if let Some(v) = eng.ent_mut(ent) {
                v.scale = wave_height;
            }
            eng.cvar_set_float(CvarRef::Name("sv_wateramp"), wave_height);
        }
        "MaxRange" => {
            if let Some(v) = eng.ent_mut(ent) {
                v.speed = atof(value);
            }
        }
        "chaptertitle" => {
            if let Some(v) = eng.ent_mut(ent) {
                v.netname = alloc_string(value);
            }
        }
        "startdark" => {
            if atoi(value) != 0 {
                if let Some(v) = eng.ent_mut(ent) {
                    v.spawnflags |= SF_WORLD_DARK;
                }
            }
        }
        "newunit" => {
            if atoi(value) != 0 {
                eng.cvar_set_float(CvarRef::Name("sv_newunit"), 1.0);
            }
        }
        "gametitle" => {
            if atoi(value) != 0 {
                if let Some(v) = eng.ent_mut(ent) {
                    v.spawnflags |= SF_WORLD_TITLE;
                }
            }
        }
        // The original stores the string offset in the integer `pev->team`. This port has no string
        // table, and nothing in CS reads it, so the handled key is dropped.
        "mapteams" => {}
        "defaultteam" => {
            if atoi(value) != 0 {
                if let Some(v) = eng.ent_mut(ent) {
                    v.spawnflags |= SF_WORLD_FORCETEAM;
                }
            }
        }
        _ => return false,
    }
    true
}

/// The cvar writes at the head of CWorld::Precache.
pub(crate) fn precache_cvars(eng: &mut dyn EngineApi) {
    for (name, value) in [
        ("sv_gravity", "800"),
        ("sv_maxspeed", "900"),
        ("sv_stepsize", "18"),
        ("room_type", "0"),
    ] {
        eng.cvar_set_string(CvarRef::Name(name), value);
    }
}

/// The sv_zmax and title part of CWorld::Precache. Returns the chapter title CWorld turns into a
/// one-shot env_message when an edict is available.
pub(crate) fn finish_precache(
    eng: &mut dyn EngineApi,
    ent: u16,
    chapter_title_was_set: bool,
) -> (Option<String>, bool) {
    let Some(v) = eng.ent(ent) else {
        return (None, false);
    };
    let (speed, title, spawnflags) = (v.speed, v.netname.clone(), v.spawnflags);
    eng.cvar_set_float(
        CvarRef::Name("sv_zmax"),
        if speed > 0.0 { speed } else { 4096.0 },
    );
    // v_dark is a client cvar, and a dedicated server does not set it.
    (
        chapter_title_was_set.then_some(title),
        spawnflags & SF_WORLD_TITLE != 0,
    )
}

/// Clears `pev->netname` after CWorld has handed it to its generated env_message.
pub(crate) fn clear_chapter_title(eng: &mut dyn EngineApi, ent: u16) {
    if let Some(v) = eng.ent_mut(ent) {
        v.netname.clear();
    }
}

const CLIENT_SOUNDS: &[&str] = &[
    "weapons/dryfire_pistol.wav",
    "weapons/dryfire_rifle.wav",
    "player/pl_shot1.wav",
    "player/pl_die1.wav",
    "player/headshot1.wav",
    "player/headshot2.wav",
    "player/headshot3.wav",
    "player/bhit_flesh-1.wav",
    "player/bhit_flesh-2.wav",
    "player/bhit_flesh-3.wav",
    "player/bhit_kevlar-1.wav",
    "player/bhit_helmet-1.wav",
    "player/die1.wav",
    "player/die2.wav",
    "player/die3.wav",
    "player/death6.wav",
    "radio/locknload.wav",
    "radio/letsgo.wav",
    "radio/moveout.wav",
    "radio/com_go.wav",
    "radio/rescued.wav",
    "radio/rounddraw.wav",
    "items/kevlar.wav",
    "items/ammopickup2.wav",
    "items/nvg_on.wav",
    "items/nvg_off.wav",
    "items/equip_nvg.wav",
    "weapons/c4_beep1.wav",
    "weapons/c4_beep2.wav",
    "weapons/c4_beep3.wav",
    "weapons/c4_beep4.wav",
    "weapons/c4_beep5.wav",
    "weapons/c4_explode1.wav",
    "weapons/c4_plant.wav",
    "weapons/c4_disarm.wav",
    "weapons/c4_disarmed.wav",
    "weapons/explode3.wav",
    "weapons/explode4.wav",
    "weapons/explode5.wav",
    "player/sprayer.wav",
    "player/pl_fallpain2.wav",
    "player/pl_fallpain3.wav",
    "player/pl_snow1.wav",
    "player/pl_snow2.wav",
    "player/pl_snow3.wav",
    "player/pl_snow4.wav",
    "player/pl_snow5.wav",
    "player/pl_snow6.wav",
    "player/pl_step1.wav",
    "player/pl_step2.wav",
    "player/pl_step3.wav",
    "player/pl_step4.wav",
    "common/npc_step1.wav",
    "common/npc_step2.wav",
    "common/npc_step3.wav",
    "common/npc_step4.wav",
    "player/pl_metal1.wav",
    "player/pl_metal2.wav",
    "player/pl_metal3.wav",
    "player/pl_metal4.wav",
    "player/pl_dirt1.wav",
    "player/pl_dirt2.wav",
    "player/pl_dirt3.wav",
    "player/pl_dirt4.wav",
    "player/pl_duct1.wav",
    "player/pl_duct2.wav",
    "player/pl_duct3.wav",
    "player/pl_duct4.wav",
    "player/pl_grate1.wav",
    "player/pl_grate2.wav",
    "player/pl_grate3.wav",
    "player/pl_grate4.wav",
    "player/pl_slosh1.wav",
    "player/pl_slosh2.wav",
    "player/pl_slosh3.wav",
    "player/pl_slosh4.wav",
    "player/pl_tile1.wav",
    "player/pl_tile2.wav",
    "player/pl_tile3.wav",
    "player/pl_tile4.wav",
    "player/pl_tile5.wav",
    "player/pl_swim1.wav",
    "player/pl_swim2.wav",
    "player/pl_swim3.wav",
    "player/pl_swim4.wav",
    "player/pl_ladder1.wav",
    "player/pl_ladder2.wav",
    "player/pl_ladder3.wav",
    "player/pl_ladder4.wav",
    "player/pl_wade1.wav",
    "player/pl_wade2.wav",
    "player/pl_wade3.wav",
    "player/pl_wade4.wav",
    "debris/wood1.wav",
    "debris/wood2.wav",
    "debris/wood3.wav",
    "plats/train_use1.wav",
    "plats/vehicle_ignition.wav",
    "buttons/spark5.wav",
    "buttons/spark6.wav",
    "debris/glass1.wav",
    "debris/glass2.wav",
    "debris/glass3.wav",
    "items/flashlight1.wav",
    "items/flashlight1.wav",
    "common/bodysplat.wav",
    "player/pl_pain2.wav",
    "player/pl_pain4.wav",
    "player/pl_pain5.wav",
    "player/pl_pain6.wav",
    "player/pl_pain7.wav",
];

const WEAPON_MODELS: &[&str] = &[
    "models/p_ak47.mdl",
    "models/p_aug.mdl",
    "models/p_awp.mdl",
    "models/p_c4.mdl",
    "models/w_c4.mdl",
    "models/p_deagle.mdl",
    "models/shield/p_shield_deagle.mdl",
    "models/p_flashbang.mdl",
    "models/shield/p_shield_flashbang.mdl",
    "models/p_hegrenade.mdl",
    "models/shield/p_shield_hegrenade.mdl",
    "models/p_glock18.mdl",
    "models/shield/p_shield_glock18.mdl",
    "models/p_p228.mdl",
    "models/shield/p_shield_p228.mdl",
    "models/p_smokegrenade.mdl",
    "models/shield/p_shield_smokegrenade.mdl",
    "models/p_usp.mdl",
    "models/shield/p_shield_usp.mdl",
    "models/p_fiveseven.mdl",
    "models/shield/p_shield_fiveseven.mdl",
    "models/p_knife.mdl",
    "models/shield/p_shield_knife.mdl",
    "models/w_flashbang.mdl",
    "models/w_hegrenade.mdl",
    "models/p_sg550.mdl",
    "models/p_g3sg1.mdl",
    "models/p_m249.mdl",
    "models/p_m3.mdl",
    "models/p_m4a1.mdl",
    "models/p_mac10.mdl",
    "models/p_mp5.mdl",
    "models/p_ump45.mdl",
    "models/p_p90.mdl",
    "models/p_scout.mdl",
    "models/p_sg552.mdl",
    "models/w_smokegrenade.mdl",
    "models/p_tmp.mdl",
    "models/p_elite.mdl",
    "models/p_xm1014.mdl",
    "models/p_galil.mdl",
    "models/p_famas.mdl",
    "models/p_shield.mdl",
    "models/w_shield.mdl",
];

const HUD_SOUNDS: &[&str] = &[
    "common/wpn_hudoff.wav",
    "common/wpn_hudon.wav",
    "common/wpn_moveselect.wav",
    "common/wpn_select.wav",
    "common/wpn_denyselect.wav",
    "player/geiger6.wav",
    "player/geiger5.wav",
    "player/geiger4.wav",
    "player/geiger3.wav",
    "player/geiger2.wav",
    "player/geiger1.wav",
];

const PUFF_MODELS: &[&str] = &[
    "sprites/wall_puff1.spr",
    "sprites/wall_puff2.spr",
    "sprites/wall_puff3.spr",
    "sprites/wall_puff4.spr",
    "sprites/black_smoke1.spr",
    "sprites/black_smoke2.spr",
    "sprites/black_smoke3.spr",
    "sprites/black_smoke4.spr",
];

const SMOKE_MODELS: &[&str] = &[
    "sprites/gas_puff_01.spr",
    "sprites/fast_wallpuff1.spr",
    "sprites/pistol_smoke1.spr",
    "sprites/pistol_smoke2.spr",
    "sprites/rifle_smoke1.spr",
    "sprites/rifle_smoke2.spr",
    "sprites/rifle_smoke3.spr",
];

fn sounds(eng: &mut dyn EngineApi, names: &[&str]) {
    for name in names {
        eng.precache_sound(name);
    }
}

fn models(eng: &mut dyn EngineApi, names: &[&str]) {
    for name in names {
        eng.precache_model(name);
    }
}

fn generics(eng: &mut dyn EngineApi, names: &[&str]) {
    for name in names {
        eng.precache_generic(name);
    }
}

/// ENGINE_FORCE_UNMODIFIED with force_model_specifybounds: the model's geometry must fit the box.
fn specify(eng: &mut dyn EngineApi, mins: [f32; 3], maxs: [f32; 3], names: &[&str]) {
    for name in names {
        eng.force_unmodified(ForceType::ModelSpecifyBounds, mins, maxs, name);
    }
}

/// ENGINE_FORCE_UNMODIFIED with force_exactfile: the client's file must be the server's.
fn exact_file(eng: &mut dyn EngineApi, names: &[&str]) {
    for name in names {
        eng.force_unmodified(ForceType::ExactFile, ZERO, ZERO, name);
    }
}

/// The calls are in the original's order, which the fixture pins: the sounds, the player models,
/// the weapon models, the consistency entries (ENGINE_FORCE_UNMODIFIED), the HUD sounds, the shadow
/// sprite, the smoke sprites, the scope images, and the decal reset event. The CZ branches of the
/// original are left out, as CS does not run them.
pub(crate) fn client_precache(eng: &mut dyn EngineApi) -> ClientPrecache {
    sounds(eng, CLIENT_SOUNDS);
    models(eng, &PLAYER_MODELS);
    models(eng, WEAPON_MODELS);

    specify(
        eng,
        [-38.0, -24.0, -41.0],
        [38.0, 24.0, 41.0],
        &PLAYER_MODELS,
    );
    exact_file(
        eng,
        &[
            "sprites/black_smoke1.spr",
            "sprites/black_smoke2.spr",
            "sprites/black_smoke3.spr",
            "sprites/black_smoke4.spr",
            "sprites/fast_wallpuff1.spr",
            "sprites/smokepuff.spr",
            "sprites/gas_puff_01.spr",
            "sprites/scope_arc.tga",
            "sprites/scope_arc_nw.tga",
            "sprites/scope_arc_ne.tga",
            "sprites/scope_arc_sw.tga",
        ],
    );
    specify(
        eng,
        [-12.0, -6.0, -22.0],
        [12.0, 6.0, 22.0],
        &[
            "models/p_deagle.mdl",
            "models/p_p228.mdl",
            "models/p_elite.mdl",
            "models/p_usp.mdl",
            "models/p_fiveseven.mdl",
            "models/p_glock18.mdl",
        ],
    );
    specify(
        eng,
        [-25.0, -19.0, -21.0],
        [25.0, 23.0, 21.0],
        &["models/p_xm1014.mdl", "models/p_m3.mdl"],
    );
    specify(
        eng,
        [-23.0, -8.0, -20.0],
        [23.0, 8.0, 20.0],
        &[
            "models/p_mac10.mdl",
            "models/p_mp5.mdl",
            "models/p_ump45.mdl",
            "models/p_tmp.mdl",
            "models/p_p90.mdl",
        ],
    );
    specify(
        eng,
        [-31.0, -8.0, -21.0],
        [31.0, 12.0, 31.0],
        &[
            "models/p_ak47.mdl",
            "models/p_aug.mdl",
            "models/p_awp.mdl",
            "models/p_g3sg1.mdl",
            "models/p_sg550.mdl",
            "models/p_m4a1.mdl",
            "models/p_scout.mdl",
            "models/p_sg552.mdl",
            "models/p_famas.mdl",
            "models/p_galil.mdl",
        ],
    );
    specify(
        eng,
        [-24.0, -10.0, -20.0],
        [25.0, 10.0, 20.0],
        &["models/p_m249.mdl"],
    );
    specify(
        eng,
        [-7.0, -7.0, -15.0],
        [7.0, 7.0, 15.0],
        &["models/p_c4.mdl"],
    );
    specify(
        eng,
        [-4.0, -8.0, -3.0],
        [3.0, 7.0, 3.0],
        &["models/w_c4.mdl"],
    );
    specify(
        eng,
        [-7.0, -2.0, -18.0],
        [7.0, 2.0, 18.0],
        &[
            "models/p_flashbang.mdl",
            "models/p_hegrenade.mdl",
            "models/p_smokegrenade.mdl",
        ],
    );
    specify(
        eng,
        [-5.0, -5.0, -5.0],
        [5.0, 5.0, 14.0],
        &[
            "models/w_flashbang.mdl",
            "models/w_hegrenade.mdl",
            "models/w_smokegrenade.mdl",
        ],
    );
    specify(
        eng,
        [-7.0, -11.0, -18.0],
        [7.0, 6.0, 18.0],
        &["models/p_knife.mdl"],
    );
    specify(
        eng,
        [-16.0, -8.0, -54.0],
        [16.0, 6.0, 24.0],
        &[
            "models/shield/p_shield_deagle.mdl",
            "models/shield/p_shield_fiveseven.mdl",
            "models/shield/p_shield_flashbang.mdl",
            "models/shield/p_shield_glock18.mdl",
            "models/shield/p_shield_hegrenade.mdl",
            "models/shield/p_shield_knife.mdl",
            "models/shield/p_shield_p228.mdl",
            "models/shield/p_shield_smokegrenade.mdl",
            "models/shield/p_shield_usp.mdl",
        ],
    );

    sounds(eng, HUD_SOUNDS);
    let shadow_model = eng.precache_model("sprites/shadow_circle.spr") as u16;
    models(eng, PUFF_MODELS);
    models(eng, SMOKE_MODELS);
    generics(
        eng,
        &[
            "sprites/scope_arc.tga",
            "sprites/scope_arc_nw.tga",
            "sprites/scope_arc_ne.tga",
            "sprites/scope_arc_sw.tga",
        ],
    );
    let decal_reset = eng.precache_event(1, "events/decal_reset.sc");
    ClientPrecache {
        shadow_model,
        decal_reset,
    }
}

/// The caller checks AreBotsAllowed.
pub(crate) fn bot_precache(state: &mut GameState, eng: &mut dyn EngineApi) {
    state.hostage_beam_sprite = eng.precache_model("sprites/smoke.spr") as u16;
    sounds(
        eng,
        &[
            "buttons/bell1.wav",
            "buttons/blip1.wav",
            "buttons/blip2.wav",
            "buttons/button11.wav",
            "buttons/latchunlocked2.wav",
            "buttons/lightswitch2.wav",
        ],
    );
    generics(eng, &["sound/ambience/quail1.wav"]);
    sounds(
        eng,
        &[
            "events/tutor_msg.wav",
            "events/enemy_died.wav",
            "events/friend_died.wav",
            "events/task_complete.wav",
        ],
    );
}

/// The sounds and gibs of CWorld::Precache, after ClientPrecache and BotPrecache.
pub(crate) fn world_sounds_and_gibs(eng: &mut dyn EngineApi) {
    sounds(
        eng,
        &[
            "common/null.wav",
            "items/suitchargeok1.wav",
            "items/gunpickup2.wav",
            "common/bodydrop3.wav",
            "common/bodydrop4.wav",
        ],
    );
    // g_Language is sv_language, and the German gibs are the only other set.
    if eng.cvar_get_float(CvarRef::Name("sv_language")) as i32 == LANGUAGE_GERMAN {
        models(eng, &["models/germangibs.mdl"]);
    } else {
        models(eng, &["models/hgibs.mdl", "models/agibs.mdl"]);
    }
    sounds(
        eng,
        &[
            "weapons/ric1.wav",
            "weapons/ric2.wav",
            "weapons/ric3.wav",
            "weapons/ric4.wav",
            "weapons/ric5.wav",
            "weapons/ric_metal-1.wav",
            "weapons/ric_metal-2.wav",
            "weapons/ric_conc-1.wav",
            "weapons/ric_conc-2.wav",
        ],
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::Game;
    use gs_hooks::surface::GameDll;

    /// The briefing is strncpy'd with 510: it stops at the file's first NUL and keeps at most 510
    /// bytes, raw. An empty map file falls back to maps/default.txt.
    #[test]
    fn the_briefing_stops_at_nul_and_510_bytes() {
        let mut eng = Double::new(2);
        eng.map = "de_x".into();
        eng.files.insert("maps/de_x.txt".into(), Vec::new());
        eng.files
            .insert("maps/default.txt".into(), [vec![0xe9; 600]].concat());
        assert_eq!(load_briefing(&mut eng), vec![0xe9; 510]);
        assert_eq!(eng.generics, ["maps/default.txt"]);
        eng.files.insert("maps/de_x.txt".into(), b"ab\0cd".to_vec());
        assert_eq!(load_briefing(&mut eng), b"ab");
    }

    fn register_world_cvars(eng: &mut Double) {
        for name in [
            "sv_skyname",
            "sv_wateramp",
            "sv_zmax",
            "sv_newunit",
            "sv_gravity",
            "sv_maxspeed",
            "sv_stepsize",
            "room_type",
        ] {
            eng.cvar_register(name, "0", 0);
        }
    }

    fn spawn(game: &mut Game, eng: &mut Double, keys: &[(&str, &str)]) -> u16 {
        let ent = eng.create_entity().expect("a world slot");
        for (key, value) in keys {
            game.key_value(eng, ent, key, value);
        }
        assert!(game.spawn(eng, ent));
        ent
    }

    #[test]
    fn wad_list_is_split_and_trimmed() {
        let keys = vec![
            ("classname".to_string(), "worldspawn".to_string()),
            ("wad".to_string(), "a.wad; b.wad;".to_string()),
            ("message".to_string(), "Test Room".to_string()),
        ];
        let w = WorldInfo::from_keys(&keys);
        assert_eq!(w.wads, vec!["a.wad", "b.wad"]);
    }

    /// CWorld::KeyValue writes its cvars while the map is read, and Precache publishes the
    /// MaxRange result as sv_zmax. The odd values cover Q_atof/Q_atoi rather than Rust parsing.
    #[test]
    fn worldspawn_keys_set_the_cvars_track_and_world_flags() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        register_world_cvars(&mut eng);
        let world = spawn(
            &mut game,
            &mut eng,
            &[
                ("classname", "worldspawn"),
                ("skyname", "night_odd"),
                ("WaveHeight", "1e39"),
                ("MaxRange", "1337.25x"),
                ("sounds", "-7tail"),
                ("chaptertitle", "Chapter\\nOne"),
                ("startdark", "2"),
                ("newunit", "-3"),
                ("gametitle", "1"),
                ("mapteams", "CT\\nTERRORIST"),
                ("defaultteam", "9"),
            ],
        );

        let v = eng.ent(world).expect("world");
        assert_eq!(
            eng.cvar_get_string(CvarRef::Name("sv_skyname")),
            "night_odd"
        );
        assert_eq!(v.scale, (atof_f64("1e39") * 0.125) as f32);
        assert!(
            v.scale.is_finite(),
            "the double product is within f32 range"
        );
        assert!(
            (eng.cvar_get_float(CvarRef::Name("sv_wateramp")) - v.scale).abs() < 0.000_001,
            "the cvar's string round-trip retains only the engine's displayed precision"
        );
        assert_eq!(v.speed, atof("1337.25x"));
        assert_eq!(eng.cvar_get_float(CvarRef::Name("sv_zmax")), v.speed);
        assert_eq!(eng.cd_audio_track, -7);
        assert_eq!(
            v.spawnflags,
            SF_WORLD_DARK | SF_WORLD_TITLE | SF_WORLD_FORCETEAM
        );
        assert_eq!(eng.cvar_get_float(CvarRef::Name("sv_newunit")), 1.0);
        assert!(
            v.netname.is_empty(),
            "the generated env_message consumed it"
        );
        let chapter = (1..64)
            .find(|&e| game.state.is_chapter_message(e))
            .expect("chapter message");
        assert_eq!(eng.ent(chapter).expect("edict").message, "Chapter\nOne");
        assert!(game.state.world.display_title);
    }

    /// `ALLOC_STRING("")` is non-null, so CWorld creates the chapter message even for an empty
    /// title.
    #[test]
    fn an_empty_chapter_title_creates_a_message() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        register_world_cvars(&mut eng);
        let world = spawn(
            &mut game,
            &mut eng,
            &[("classname", "worldspawn"), ("chaptertitle", "")],
        );

        assert!(eng.ent(world).expect("world").netname.is_empty());
        let chapter = game
            .state
            .kept()
            .into_iter()
            .find(|&ent| game.state.is_chapter_message(ent))
            .expect("generated chapter message");
        assert_eq!(eng.ent(chapter).expect("message").message, "");
    }

    #[test]
    fn missing_worldspawn_keys_keep_their_keyvalue_defaults() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        register_world_cvars(&mut eng);
        eng.cvar_set_string(CvarRef::Name("sv_skyname"), "keep");
        eng.cvar_set_float(CvarRef::Name("sv_wateramp"), 6.25);
        eng.cvar_set_float(CvarRef::Name("sv_newunit"), 3.0);
        let world = spawn(&mut game, &mut eng, &[("classname", "worldspawn")]);

        assert_eq!(eng.cvar_get_string(CvarRef::Name("sv_skyname")), "keep");
        assert_eq!(eng.cvar_get_float(CvarRef::Name("sv_wateramp")), 6.25);
        assert_eq!(eng.cvar_get_float(CvarRef::Name("sv_newunit")), 3.0);
        assert_eq!(eng.cd_audio_track, 0);
        assert_eq!(eng.ent(world).expect("world").scale, 0.0);
        assert_eq!(eng.cvar_get_float(CvarRef::Name("sv_zmax")), 4096.0);
    }

    /// Pins the `char szMapBriefingFile[64]` of CWorld::Spawn: the name is cut to 63 bytes, so a
    /// map name past 54 characters has the briefing of the cut name.
    #[test]
    fn the_briefing_name_is_cut_to_63_bytes() {
        let mut eng = Double::new(2);
        eng.map = "m".repeat(58);
        let cut = format!("maps/{}", "m".repeat(58));
        eng.files.insert(format!("{cut}.txt"), b"whole".to_vec());
        eng.files.insert(cut.clone(), b"cut".to_vec());
        assert_eq!(load_briefing(&mut eng), b"cut");
        assert_eq!(eng.generics, [cut]);
    }

    /// Pins the ALERT of CWorld::Precache.
    #[test]
    fn the_chapter_title_is_told() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        register_world_cvars(&mut eng);
        let keys = [("classname", "worldspawn"), ("chaptertitle", "Dust")];
        spawn(&mut game, &mut eng, &keys);
        let title = "Chapter title: Dust\n".to_string();
        assert!(eng
            .alerts
            .contains(&(gs_hooks::surface::AlertType::AiConsole, title)));
    }
}
