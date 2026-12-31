//! The classname factory: the spawn function of each map class the game
//! handles. An entity whose classname is not in the table is counted and
//! freed; the engine does the same for every entity the factory frees.

use gs_hooks::surface::{AlertType, CvarRef, EngineApi};
use gs_proto::text::Text as _;

use crate::airbox;
use crate::airtank;
use crate::ambient;
use crate::ammo_entity;
use crate::armoury;
use crate::beam;
use crate::breakable;
use crate::brush;
use crate::buttons;
use crate::chargers;
use crate::consts::FL_KILLME;
use crate::cycler;
use crate::decal::{self, DecalIndices, DECALS};
use crate::doors;
use crate::effects;
use crate::entity::{GameState, GlobalState, RulesMode};
use crate::entvars::{alloc_string, string_to_vector};
use crate::env_global;
use crate::explode;
use crate::functrain;
use crate::hostage;
use crate::items;
use crate::kind::Kind;
use crate::laser;
use crate::light;
use crate::maprules;
use crate::movers;
use crate::pathtrack;
use crate::plats;
use crate::player_ents;
use crate::point;
use crate::pushable;
use crate::shield;
use crate::shooter;
use crate::small_ents;
use crate::spark;
use crate::spawnpoints::SpawnPoint;
use crate::sprite;
use crate::tracktrain;
use crate::trigger;
use crate::trigger::last_value;
use crate::trigger_misc;
use crate::trigger_random;
use crate::trigger_setorigin;
use crate::vehicle;
use crate::weapons;
use crate::world::{self, WorldInfo};

/// The keys of one entity, in map order.
pub(crate) type Keys = [(String, String)];

/// Spawns one entity of a handled class. `false` frees it.
type SpawnFn = fn(&mut GameState, &mut dyn EngineApi, u16, &Keys) -> bool;

/// The handled classes, sorted by classname for the binary search in `spawn`.
/// The table entry of a class whose spawn runs a chain: [`spawn`] calls it by name.
fn spawned_with_hooks(_: &mut GameState, _: &mut dyn EngineApi, _: u16, _: &Keys) -> bool {
    true
}

static FACTORY: &[(&str, SpawnFn)] = &[
    ("ambient_generic", ambient::ambient_spawn),
    ("ammo_338magnum", ammo_entity::ammo_338magnum_spawn),
    ("ammo_357sig", ammo_entity::ammo_357sig_spawn),
    ("ammo_45acp", ammo_entity::ammo_45acp_spawn),
    ("ammo_50ae", ammo_entity::ammo_50ae_spawn),
    ("ammo_556nato", ammo_entity::ammo_556nato_spawn),
    ("ammo_556natobox", ammo_entity::ammo_556natobox_spawn),
    ("ammo_57mm", ammo_entity::ammo_57mm_spawn),
    ("ammo_762nato", ammo_entity::ammo_762nato_spawn),
    ("ammo_9mm", ammo_entity::ammo_9mm_spawn),
    ("ammo_buckshot", ammo_entity::ammo_buckshot_spawn),
    ("armoury_entity", armoury::armoury_spawn),
    ("beam", beam::beam_spawn),
    ("bodyque", effects::bodyque_spawn),
    ("button_target", buttons::button_target_spawn),
    ("cycler", spawned_with_hooks),
    ("cycler_prdroid", spawned_with_hooks),
    ("cycler_sprite", sprite::cycler_sprite_spawn),
    ("cycler_weapon", cycler::cycler_weapon_spawn),
    ("cycler_wreckage", cycler::cycler_wreckage_spawn),
    ("env_beam", beam::env_beam_spawn),
    ("env_beverage", effects::env_beverage_spawn),
    ("env_blood", effects::env_blood_spawn),
    ("env_bombglow", effects::env_bombglow_spawn),
    ("env_bubbles", effects::env_bubbles_spawn),
    ("env_debris", spark::env_debris_spawn),
    ("env_explosion", explode::env_explosion_spawn),
    ("env_fade", effects::env_fade_spawn),
    ("env_fog", trigger_misc::env_fog_spawn),
    ("env_funnel", effects::env_funnel_spawn),
    ("env_global", env_global::env_global_spawn),
    ("env_glow", sprite::env_glow_spawn),
    ("env_laser", laser::env_laser_spawn),
    // env_lightning is the same CLightning class as env_beam.
    ("env_lightning", beam::env_beam_spawn),
    ("env_message", effects::env_message_spawn),
    ("env_rain", trigger::weather_spawn),
    ("env_render", trigger::env_render_spawn),
    ("env_shake", effects::env_shake_spawn),
    ("env_shooter", shooter::env_shooter_spawn),
    ("env_snow", trigger::weather_spawn),
    ("env_sound", ambient::env_sound_spawn),
    ("env_spark", spark::env_spark_spawn),
    ("env_sprite", sprite::env_sprite_spawn),
    ("fireanddie", trigger_misc::fireanddie_spawn),
    ("func_bomb_target", brush::func_bomb_target_spawn),
    ("func_breakable", breakable::func_breakable_spawn),
    ("func_button", buttons::func_button_spawn),
    ("func_buyzone", brush::func_buyzone_spawn),
    ("func_conveyor", movers::func_conveyor_spawn),
    ("func_door", doors::func_door_spawn),
    ("func_door_rotating", doors::func_door_rotating_spawn),
    ("func_escapezone", brush::func_escapezone_spawn),
    ("func_friction", trigger_misc::func_friction_spawn),
    ("func_grencatch", small_ents::func_grencatch_spawn),
    ("func_guntarget", functrain::func_guntarget_spawn),
    ("func_healthcharger", chargers::func_healthcharger_spawn),
    ("func_hostage_rescue", brush::func_hostage_rescue_spawn),
    ("func_illusionary", brush::func_illusionary_spawn),
    ("func_ladder", brush::func_ladder_spawn),
    ("func_monsterclip", brush::func_monsterclip_spawn),
    ("func_mortar_field", small_ents::func_mortar_field_spawn),
    ("func_pendulum", movers::func_pendulum_spawn),
    ("func_plat", plats::func_plat_spawn),
    ("func_platrot", plats::func_platrot_spawn),
    ("func_pushable", pushable::func_pushable_spawn),
    ("func_rain", trigger::weather_spawn),
    ("func_recharge", chargers::func_recharge_spawn),
    ("func_rot_button", buttons::func_rot_button_spawn),
    ("func_rotating", movers::func_rotating_spawn),
    ("func_snow", trigger::weather_spawn),
    ("func_tank", crate::tank::func_tank_spawn),
    ("func_tankcontrols", crate::tank::func_tankcontrols_spawn),
    ("func_tanklaser", crate::tank::func_tanklaser_spawn),
    ("func_tankmortar", crate::tank::func_tankmortar_spawn),
    ("func_tankrocket", crate::tank::func_tankrocket_spawn),
    ("func_trackautochange", plats::func_trackautochange_spawn),
    ("func_trackchange", plats::func_trackchange_spawn),
    ("func_tracktrain", tracktrain::func_tracktrain_spawn),
    ("func_train", functrain::func_train_spawn),
    ("func_traincontrols", tracktrain::func_traincontrols_spawn),
    ("func_vehicle", vehicle::func_vehicle_spawn),
    ("func_vehiclecontrols", vehicle::func_vehiclecontrols_spawn),
    ("func_vip_safetyzone", brush::func_vip_safetyzone_spawn),
    ("func_wall", brush::func_wall_spawn),
    ("func_wall_toggle", brush::func_wall_toggle_spawn),
    ("func_water", doors::func_water_spawn),
    ("func_weaponcheck", small_ents::func_weaponcheck_spawn),
    ("game_counter", maprules::game_counter_spawn),
    ("game_counter_set", maprules::game_counter_set_spawn),
    ("game_end", maprules::game_end_spawn),
    ("game_player_equip", maprules::game_player_equip_spawn),
    ("game_player_hurt", maprules::game_player_hurt_spawn),
    ("game_player_team", maprules::game_player_team_spawn),
    ("game_score", maprules::game_score_spawn),
    ("game_team_master", maprules::game_team_master_spawn),
    ("game_team_set", maprules::game_team_set_spawn),
    ("game_text", maprules::game_text_spawn),
    ("game_zone_player", maprules::game_zone_player_spawn),
    ("gib", effects::gib_spawn),
    ("gibshooter", shooter::gib_shooter_spawn),
    ("hostage_entity", spawned_with_hooks),
    ("info_bomb_target", point::info_bomb_target_spawn),
    ("info_hostage_rescue", point::info_hostage_rescue_spawn),
    ("info_intermission", effects::info_intermission_spawn),
    ("info_landmark", trigger_misc::info_landmark_spawn),
    ("info_map_parameters", point::info_map_parameters_spawn),
    ("info_null", trigger_misc::info_null_spawn),
    ("info_player_deathmatch", info_player_deathmatch),
    ("info_player_start", info_player_start),
    ("info_spawn_point", info_spawn_point),
    ("info_target", point::info_target_spawn),
    (
        "info_teleport_destination",
        trigger_misc::info_teleport_destination_spawn,
    ),
    ("info_vip_start", point::info_vip_start_spawn),
    ("infodecal", decal::info_decal_spawn),
    ("item_airbox", airbox::airbox_spawn),
    ("item_airtank", airtank::item_airtank_spawn),
    ("item_antidote", items::item_antidote_spawn),
    ("item_assaultsuit", items::item_assaultsuit_spawn),
    ("item_battery", items::item_battery_spawn),
    ("item_healthkit", items::item_healthkit_spawn),
    ("item_kevlar", items::item_kevlar_spawn),
    ("item_longjump", items::item_longjump_spawn),
    ("item_security", items::item_security_spawn),
    ("item_sodacan", effects::item_sodacan_spawn),
    ("item_suit", items::item_suit_spawn),
    ("item_thighpack", items::item_thighpack_spawn),
    ("light", light::light_spawn_point),
    ("light_environment", light::light_environment_spawn),
    ("light_spot", light::light_spawn_point),
    ("momentary_door", doors::momentary_door_spawn),
    ("momentary_rot_button", buttons::momentary_rot_button_spawn),
    ("monster_hevsuit_dead", spawned_with_hooks),
    ("monster_mortar", small_ents::monster_mortar_spawn),
    ("monster_scientist", spawned_with_hooks),
    ("multi_manager", trigger::multi_manager_spawn),
    ("multisource", trigger::multisource_spawn),
    ("path_corner", functrain::path_corner_spawn),
    ("path_track", pathtrack::path_track_spawn),
    ("player_loadsaved", small_ents::player_loadsaved_spawn),
    ("player_weaponstrip", player_ents::player_weaponstrip_spawn),
    (
        "point_clientcommand",
        crate::point_command::point_clientcommand_spawn,
    ),
    (
        "point_servercommand",
        crate::point_command::point_servercommand_spawn,
    ),
    ("spark_shower", effects::spark_shower_spawn),
    ("speaker", small_ents::speaker_spawn),
    ("target_cdaudio", trigger_misc::target_cdaudio_spawn),
    ("test_effect", effects::test_effect_spawn),
    ("trigger", trigger_misc::trigger_spawn),
    ("trigger_auto", trigger::trigger_auto_spawn),
    ("trigger_autosave", trigger_misc::trigger_autosave_spawn),
    ("trigger_camera", crate::trigger_misc::trigger_camera_spawn),
    ("trigger_cdaudio", trigger_misc::trigger_cdaudio_spawn),
    (
        "trigger_changelevel",
        trigger_misc::trigger_changelevel_spawn,
    ),
    (
        "trigger_changetarget",
        trigger_misc::trigger_changetarget_spawn,
    ),
    ("trigger_counter", trigger::trigger_counter_spawn),
    ("trigger_endsection", trigger_misc::trigger_endsection_spawn),
    ("trigger_gravity", trigger_misc::trigger_gravity_spawn),
    ("trigger_hurt", trigger::trigger_hurt_spawn),
    (
        "trigger_monsterjump",
        trigger_misc::trigger_monsterjump_spawn,
    ),
    ("trigger_multiple", trigger::trigger_multiple_spawn),
    ("trigger_once", trigger::trigger_once_spawn),
    ("trigger_push", trigger_misc::trigger_push_spawn),
    ("trigger_random", trigger_random::trigger_random_spawn),
    ("trigger_random_time", trigger_random::trigger_random_spawn),
    (
        "trigger_random_unique",
        trigger_random::trigger_random_spawn,
    ),
    ("trigger_relay", trigger::trigger_relay_spawn),
    (
        "trigger_setorigin",
        trigger_setorigin::trigger_setorigin_spawn,
    ),
    ("trigger_teleport", trigger_misc::trigger_teleport_spawn),
    ("trigger_transition", trigger_misc::trigger_transition_spawn),
    ("weapon_ak47", weapons::spawn_ak47),
    ("weapon_aug", weapons::spawn_aug),
    ("weapon_awp", weapons::spawn_awp),
    ("weapon_c4", weapons::c4::spawn),
    ("weapon_deagle", weapons::deagle::spawn),
    ("weapon_elite", weapons::elite::spawn),
    ("weapon_famas", weapons::spawn_famas),
    ("weapon_fiveseven", weapons::fiveseven::spawn),
    ("weapon_flashbang", weapons::spawn_flashbang),
    ("weapon_g3sg1", weapons::spawn_g3sg1),
    ("weapon_galil", weapons::spawn_galil),
    ("weapon_glock18", weapons::glock18::spawn),
    ("weapon_hegrenade", weapons::spawn_hegrenade),
    ("weapon_knife", weapons::knife::spawn),
    ("weapon_m249", weapons::spawn_m249),
    ("weapon_m3", weapons::m3::spawn),
    ("weapon_m4a1", weapons::spawn_m4a1),
    ("weapon_mac10", weapons::spawn_mac10),
    ("weapon_mp5navy", weapons::spawn_mp5navy),
    ("weapon_p228", weapons::p228::spawn),
    ("weapon_p90", weapons::spawn_p90),
    ("weapon_scout", weapons::spawn_scout),
    ("weapon_sg550", weapons::spawn_sg550),
    ("weapon_sg552", weapons::spawn_sg552),
    ("weapon_shield", shield::weapon_shield_spawn),
    ("weapon_smokegrenade", weapons::spawn_smokegrenade),
    ("weapon_tmp", weapons::spawn_tmp),
    ("weapon_ump45", weapons::spawn_ump45),
    ("weapon_usp", weapons::usp::spawn),
    ("weapon_xm1014", weapons::xm1014::spawn),
    ("weaponbox", crate::weaponbox::weaponbox_spawn),
    ("world_items", items::world_items_spawn),
    ("worldspawn", worldspawn),
];

/// Whether `classname` has an entity constructor in the game DLL factory.
pub(crate) fn handles_class(classname: &str) -> bool {
    FACTORY
        .binary_search_by(|(name, _)| name.cmp(&classname))
        .is_ok()
}

/// Whether `keys` name a class that the game DLL does not have.
pub(crate) fn is_unknown(keys: &Keys) -> bool {
    key(keys, "classname").is_some_and(|class| !handles_class(class))
}

/// A new edict with the classname set. An unknown class frees the edict again and prints a
/// developer line; the caller prints its own `NULL Ent` line for the None.
pub(crate) fn create_named(eng: &mut dyn EngineApi, classname: &str) -> Option<u16> {
    let e = eng.create_entity()?;
    if let Some(v) = eng.ent_mut(e) {
        v.classname = classname.to_string();
    }
    if eng
        .entity_init(classname, handles_class(classname))
        .is_some()
    {
        return Some(e);
    }
    eng.remove_entity(e);
    let text = format!("Can't create entity: {classname}\n");
    eng.alert_message(AlertType::Console, &text.raw());
    None
}

/// The first value of `name` in `keys`, which is how ED_ParseEdict finds the `classname`. A
/// KeyValue keeps the last one: [`last_value`].
pub(crate) fn key<'a>(keys: &'a Keys, name: &str) -> Option<&'a str> {
    keys.iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

/// Dispatches a class KeyValue only after EntvarsKeyvalue left the key unhandled. The handlers
/// that share an entvars destination run here while the map's key order is still observable.
pub(crate) fn key_value(eng: &mut dyn EngineApi, ent: u16, key: &str, value: &str) -> bool {
    let class = eng.ent(ent).map(|v| v.classname.clone());
    match class.as_deref() {
        Some("worldspawn") => world::key_value(eng, ent, key, value),
        Some("func_door" | "func_water" | "func_door_rotating") => {
            doors::key_value(eng, ent, key, value)
        }
        Some("light" | "light_spot" | "light_environment") => {
            light::key_value(eng, ent, key, value)
        }
        Some("func_pushable") => pushable::key_value(eng, ent, key, value),
        Some("func_rotating") => movers::key_value(eng, ent, key, value),
        Some("infodecal") => decal::key_value(eng, ent, key, value),
        Some("weapon_c4") => weapons::c4::key_value(eng, ent, key, value),
        Some("target_cdaudio") => trigger_misc::target_cdaudio_key_value(eng, ent, key, value),
        Some("trigger_setorigin") => trigger_setorigin::key_value(eng, ent, key, value),
        Some("trigger_endsection") => {
            trigger_misc::trigger_endsection_key_value(eng, ent, key, value)
                || trigger::key_value(eng, ent, key, value)
        }
        Some("info_player_deathmatch" | "info_vip_start") => {
            info_player_deathmatch_key_value(eng, ent, key, value)
        }
        Some(class) if is_base_trigger(class) => trigger::key_value(eng, ent, key, value),
        _ => false,
    }
}

/// The handled CBaseTrigger subclasses. They inherit its `damage` KeyValue.
fn is_base_trigger(class: &str) -> bool {
    matches!(
        class,
        "env_rain"
            | "env_snow"
            | "func_bomb_target"
            | "func_buyzone"
            | "func_escapezone"
            | "func_hostage_rescue"
            | "func_ladder"
            | "func_rain"
            | "func_snow"
            | "func_vip_safetyzone"
            | "trigger"
            | "trigger_autosave"
            | "trigger_cdaudio"
            | "trigger_changelevel"
            | "trigger_counter"
            | "trigger_gravity"
            | "trigger_hurt"
            | "trigger_monsterjump"
            | "trigger_multiple"
            | "trigger_once"
            | "trigger_push"
            | "trigger_teleport"
            | "trigger_transition"
    )
}

/// `master` shares `pev->netname` with the entvars key of that name.
fn info_player_deathmatch_key_value(
    eng: &mut dyn EngineApi,
    ent: u16,
    key: &str,
    value: &str,
) -> bool {
    if key != "master" {
        return false;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.netname = alloc_string(value);
    }
    true
}

/// Spawns entity `ent` from its keys. `false` frees it. IsAllowedToSpawn is true for every entity.
/// An unhandled classname is counted in `unknown`.
pub(crate) fn spawn(
    hooks: &gs_hooks::CombatHooks,
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let Some(class) = key(keys, "classname") else {
        return false;
    };
    // ED_ParseEdict: a class without a constructor goes to `custom`.
    let init = eng.entity_init(class, handles_class(class)).or_else(|| {
        let custom = eng.entity_init("custom", handles_class("custom"));
        custom.map(|name| name.into_owned().into())
    });
    spawn_as(hooks, game, eng, ent, keys, init.as_deref())
}

/// DispatchSpawn of an entity whose constructor `init` names.
pub(crate) fn spawn_as(
    hooks: &gs_hooks::CombatHooks,
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
    init: Option<&str>,
) -> bool {
    let Some(class) = key(keys, "classname") else {
        return false;
    };
    let slot = init.and_then(|init| FACTORY.binary_search_by(|(name, _)| name.cmp(&init)).ok());
    let Some(i) = slot else {
        game.count_unknown(class);
        // ED_ParseEdict
        eng.alert_message(AlertType::Console, &format!("Can't init {class}\n").raw());
        return false;
    };
    if let Some(serial) = eng.serial(ent) {
        let at = usize::from(ent);
        if game.spawned.len() <= at {
            game.spawned.resize(at + 1, 0);
        }
        game.spawned[at] = serial.wrapping_add(1);
    }
    // An entity that does not link to the world keeps this box.
    if let Some(v) = eng.ent_mut(ent) {
        v.absmin = v.origin.map(|c| c - 1.0);
        v.absmax = v.origin.map(|c| c + 1.0);
    }
    let keep = match FACTORY[i].0 {
        "cycler" => cycler::cycler_spawn(hooks, game, eng, ent, keys),
        "cycler_prdroid" => cycler::cycler_prdroid_spawn(hooks, game, eng, ent, keys),
        "hostage_entity" | "monster_scientist" => {
            hostage::hostage_spawn(hooks, game, eng, ent, keys)
        }
        "monster_hevsuit_dead" => {
            player_ents::monster_hevsuit_dead_spawn(hooks, game, eng, ent, keys)
        }
        _ => (FACTORY[i].1)(game, eng, ent, keys),
    };
    if !keep {
        game.clear_kind(ent);
        return false;
    }
    // A weapon is a CBaseDelay too; the C4 has a KeyValue of its own.
    if class.starts_with("weapon_") && class != "weapon_c4" {
        trigger::read_delay(game, ent, keys);
    }
    if eng.ent(ent).is_some_and(|v| v.flags & FL_KILLME != 0) {
        game.forget(ent);
        return false;
    }
    // CBaseEntity::Spawn runs first. A named entity that did not put its name in the table then
    // becomes GLOBAL_ON. An empty globalname is a non-null string_t in the original, so its
    // presence in the map keys matters too.
    let globalname = eng.ent(ent).map(|v| v.globalname.clone());
    if globalname.as_ref().is_some_and(|name| !name.is_empty()) || key(keys, "globalname").is_some()
    {
        let globalname = globalname.unwrap_or_default();
        if let Some((level_name, state)) = game.global_state.entity_from_table(&globalname) {
            if state == GlobalState::Dead {
                game.forget(ent);
                return false;
            }
            if level_name != eng.map_name() {
                crate::make_dormant(eng, ent);
            }
        } else {
            game.global_state
                .entity_add(&globalname, eng.map_name(), GlobalState::On);
        }
    }
    true
}

/// InstallGameRules under its chain.
pub(crate) fn install_game_rules(game: &mut GameState, eng: &mut dyn EngineApi) {
    let chain = std::mem::take(&mut game.install_rules_chain);
    let taken = chain.into_inner().unwrap_or_else(|e| e.into_inner());
    taken.dispatch(&mut (), eng, |_, eng| install_game_rules_port(game, eng));
    game.install_rules_chain = std::sync::Mutex::new(taken);
}

/// The calls of the CHalfLifeMultiplay constructor
///
/// game.cfg runs at once, so its settings are in place while the map's entities spawn. The new
/// rules wait in the state for server_activate. A test that never called GameDLLInit has no
/// cvars, and makes its rules there.
/// Only a listen server sets `cl_himodels`, so a dedicated one leaves it alone.
fn install_game_rules_port(game: &mut GameState, eng: &mut dyn EngineApi) {
    // SV_SpawnServer copies deathmatch into gpGlobals only while coop is zero. game.cfg runs below,
    // but cannot change either map-start global.
    let coop = eng.cvar_get_float(CvarRef::Name("coop"));
    if coop == 0.0 {
        game.map_start_deathmatch = eng.cvar_get_float(CvarRef::Name("deathmatch")) != 0.0;
    } else {
        game.coop = coop as i32;
    }
    let map_start_deathmatch = game.map_start_deathmatch;
    game.rules_mode = if map_start_deathmatch {
        RulesMode::Multiplayer
    } else {
        RulesMode::Training
    };
    eng.server_command("exec game.cfg\n");
    eng.server_execute();
    // CVoiceGameMgr::Init. Its two messages are in usermsg.rs.
    eng.precache_model("sprites/voiceicon.spr");
    refresh_skill_data(eng);
    let mut rules = game.cvars.map(|cvars| {
        Box::new(if map_start_deathmatch {
            crate::multiplay::Rules::new(eng, cvars)
        } else {
            crate::multiplay::Rules::training(eng, cvars)
        })
    });
    // CHalfLifeTraining's constructor follows CHalfLifeMultiplay's constructor.
    if !map_start_deathmatch {
        eng.precache_model("models/w_weaponbox.mdl");
    }
    // A dedicated server.
    eng.cvar_set_float(CvarRef::Name("pausable"), 0.0);
    // InstallBotControl.
    game.bots.construct(eng);
    if let Some(rules) = &mut rules {
        rules.read_win_difference(eng);
    }
    game.new_rules = rules;
}

/// Says the skill level, which nothing else in the game reads. The amounts it sets are the
/// constants of chargers.rs, items.rs and tank.rs.
fn refresh_skill_data(eng: &mut dyn EngineApi) {
    let skill = (eng.cvar_get_float(CvarRef::Name("skill")) as i32).clamp(1, 3);
    let text = format!("\nGAME SKILL LEVEL:{skill}\n");
    eng.alert_message(AlertType::Console, &text.raw());
}

/// The light animation tables of CWorld::Precache: 'a' is total darkness and 'z' is the brightest.
/// The map compiler gives styles 32-62 to the switchable lights.
const LIGHT_STYLES: [(u8, &str); 14] = [
    (0, "m"),
    (1, "mmnmmommommnonmmonqnmmo"),
    (2, "abcdefghijklmnopqrstuvwxyzyxwvutsrqponmlkjihgfedcba"),
    (3, "mmmmmaaaaammmmmaaaaaabcdefgabcdefg"),
    (4, "mamamamamama"),
    (5, "jklmnopqrstuvwxyzyxwvutsrqponmlkj"),
    (6, "nmonqnmomnmomomno"),
    (7, "mmmaaaabcdefgmmmmaaaammmaamm"),
    (8, "mmmaaammmaaammmabcdefaaaammmmabcdefmmmaaaa"),
    (9, "aaaaaaaazzzzzzzz"),
    (10, "mmamammmmammamamaaamammma"),
    (11, "abcdefghijklmnopqrrqponmlkjihgfedcba"),
    (12, "mmnnmmnnnmmnn"),
    (63, "a"),
];

/// The sound entity is not made under the game fixes.
fn worldspawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, keys: &Keys) -> bool {
    game.set_kind(ent, Kind::Worldspawn);
    game.world = WorldInfo::from_keys(keys);
    world::precache_cvars(eng);
    install_game_rules(game, eng);
    crate::sentences::init(&mut game.sentences, eng);
    // TEXTURETYPE_Init: the table is read once per process.
    if game.texture_types.is_none() {
        let file = eng.load_file("sound/materials.txt").unwrap_or_default();
        game.texture_types = Some(crate::combat::texture::parse(&file));
    }
    crate::weapons::precache::weapons_precache(game, eng);
    let client = world::client_precache(eng);
    game.shadow_model = client.shadow_model;
    game.decal_reset = client.decal_reset;
    if game.bots.allowed() {
        world::bot_precache(game, eng);
    }
    world::world_sounds_and_gibs(eng);
    for (style, pattern) in LIGHT_STYLES {
        eng.light_style(style, pattern);
    }
    // gDecals[i].index = DECAL_INDEX(gDecals[i].name).
    game.decals = DecalIndices(DECALS.map(|name| eng.decal_index(name)));
    let (chapter_title, display_title) =
        world::finish_precache(eng, ent, game.world.chapter_title_was_set);
    game.world.display_title = display_title;
    if let Some(title) = chapter_title {
        let text = format!("Chapter title: {title}\n");
        eng.alert_message(AlertType::AiConsole, &text.raw());
        if let Some(message) = eng.create_entity() {
            let nextthink = eng.time() + 0.3;
            // CBaseEntity::Create dispatches CMessage::Spawn before CWorld fills these fields. The
            // port calls that Spawn directly for the generated entity.
            if let Some(v) = eng.ent_mut(message) {
                v.classname = "env_message".to_string();
            }
            let _ = effects::env_message_spawn(game, eng, message, &[]);
            if let Some(v) = eng.ent_mut(message) {
                v.message = title;
                v.nextthink = nextthink;
                v.spawnflags = 1; // SF_MESSAGE_ONCE.
            }
            game.mark_chapter_message(message);
            world::clear_chapter_title(eng, ent);
        }
    }
    // CWorld::Spawn reads the briefing after CWorld::Precache, so its generic follows
    // ClientPrecache's scope arcs.
    game.world.briefing = world::load_briefing(eng);
    true
}

fn info_player_start(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, keys: &Keys) -> bool {
    spawn_point(game, eng, ent, keys, Kind::InfoPlayerStart)
}

fn info_player_deathmatch(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    spawn_point(game, eng, ent, keys, Kind::InfoPlayerDeathmatch)
}

/// info_spawn_point, LINK, is a CPointEntity: a spot of mp_randomspawn. It is kept apart from the
/// team spots, which the team sizes count.
fn info_spawn_point(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, keys: &Keys) -> bool {
    game.set_kind(ent, Kind::InfoSpawnPoint);
    let vector = |name| {
        last_value(keys, name)
            .map(string_to_vector)
            .unwrap_or_default()
    };
    game.random_spawns.push(SpawnPoint {
        ent,
        deathmatch: false,
        master: None,
        origin: vector("origin"),
        angles: vector("angles"),
        removed: false,
    });
    point::point_spawn(eng, ent);
    true
}

/// A spawn point without an `origin` key is the zero vector, as its entvars field is zeroed.
fn spawn_point(
    game: &mut GameState,
    eng: &dyn EngineApi,
    ent: u16,
    keys: &Keys,
    kind: Kind,
) -> bool {
    game.set_kind(ent, kind);
    game.spawn_points.push(SpawnPoint {
        ent,
        deathmatch: kind == Kind::InfoPlayerDeathmatch,
        master: (kind == Kind::InfoPlayerDeathmatch)
            .then(|| {
                eng.ent(ent)
                    .filter(|v| !v.netname.is_empty())
                    .map(|v| v.netname.clone())
            })
            .flatten(),
        origin: last_value(keys, "origin")
            .map(string_to_vector)
            .unwrap_or_default(),
        angles: last_value(keys, "angles")
            .map(string_to_vector)
            .unwrap_or_default(),
        removed: false,
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actors::Tables;
    use crate::double::Double;
    use crate::fire::{remove_entity, use_entity};
    use crate::kind::UseType;
    use crate::Game;
    use gs_hooks::surface::{CvarRef, EngineApi, GameDll};

    /// Enters one entity through the GameDll methods the engine calls and
    /// returns what its spawn said.
    fn spawn_with(game: &mut Game, eng: &mut Double, ent: u16, keys: &[(&str, &str)]) -> bool {
        for (k, v) in keys {
            game.key_value(eng, ent, k, v);
        }
        game.spawn(eng, ent)
    }

    fn end_frame(game: &mut Game, eng: &mut Double) {
        game.start_frame(eng);
        while game.next_player_move(eng).is_some() {}
    }

    fn spawn_of(
        game: &mut Game,
        eng: &mut Double,
        team: crate::player::Team,
        vip: bool,
    ) -> Option<u16> {
        let mut tables = crate::actors::Tables::with_players(&[1]);
        crate::player::join::entselect_spawn_point(
            &mut game.state,
            &mut tables.actors(),
            eng,
            1,
            Some(team),
            vip,
        )
        .map(|spot| spot.0)
    }

    /// A key that an entity has twice is read twice, and the later value stays (ED_ParseEdict).
    #[test]
    fn the_later_value_of_a_doubled_key_wins() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        let spot = [
            ("classname", "info_player_start"),
            ("origin", "100 0 0"),
            ("origin", "200 0 0"),
        ];
        assert!(spawn_with(&mut game, &mut eng, 1, &spot));
        assert_eq!(game.state.spawn_points[0].origin, [200.0, 0.0, 0.0]);
        let map = [
            ("classname", "info_map_parameters"),
            ("bombradius", "400"),
            ("bombradius", "900"),
        ];
        assert!(spawn_with(&mut game, &mut eng, 2, &map));
        assert_eq!(game.state.map_info.map(|m| m.bomb_radius), Some(900.0));
    }

    /// With mp_randomspawn a player takes an info_spawn_point, walking on from the last one. The
    /// team's cursor stays.
    #[test]
    fn a_random_spawn_takes_the_info_spawn_points_in_turn() {
        use crate::player::Team;
        let mut game = Game::default();
        let mut eng = Double::new(32);
        for (ent, class, origin) in [
            (7, "info_player_start", "100 0 0"),
            (8, "info_spawn_point", "2000 0 0"),
            (9, "info_spawn_point", "0 0 0"),
            (10, "info_spawn_point", "4000 0 0"),
        ] {
            let keys = [("classname", class), ("origin", origin)];
            assert!(spawn_with(&mut game, &mut eng, ent, &keys), "{class}");
        }
        let team = Team::CounterTerrorist;
        assert_eq!(spawn_of(&mut game, &mut eng, team, false), Some(7));
        eng.cvar_register("mp_randomspawn", "1", 0);
        for want in [8, 10, 8] {
            assert_eq!(spawn_of(&mut game, &mut eng, team, false), Some(want));
        }
        assert_eq!(game.state.last_ct_spawn, Some(7));
    }

    /// With mp_randomspawn and no info_spawn_point the VIP goes where the other CTs go, not to
    /// info_vip_start.
    #[test]
    fn a_vip_with_random_spawn_takes_a_start_spot() {
        use crate::player::Team;
        let mut game = Game::default();
        let mut eng = Double::new(32);
        for (ent, class, origin) in [
            (7, "info_player_start", "100 0 0"),
            (8, "info_vip_start", "2000 0 0"),
        ] {
            let keys = [("classname", class), ("origin", origin)];
            assert!(spawn_with(&mut game, &mut eng, ent, &keys), "{class}");
        }
        eng.cvar_register("mp_randomspawn", "1", 0);
        let team = Team::CounterTerrorist;
        assert_eq!(spawn_of(&mut game, &mut eng, team, true), Some(7));
    }

    #[test]
    fn the_table_is_sorted_for_the_binary_search() {
        assert!(FACTORY.windows(2).all(|w| w[0].0 < w[1].0));
    }

    /// CGameRules::RefreshSkillData says the skill as each map's rules are made: a whole number
    /// from 1 to 3.
    #[test]
    fn the_rules_of_a_map_print_the_skill_level() {
        for (skill, level) in [("0", 1), ("1", 1), ("2.9", 2), ("3", 3), ("9", 3)] {
            let mut eng = Double::new(4);
            eng.cvar_register("skill", skill, 0);
            install_game_rules(&mut GameState::default(), &mut eng);
            let line = format!("\nGAME SKILL LEVEL:{level}\n");
            assert_eq!(eng.alerts, [(AlertType::Console, line)], "{skill}");
        }
    }

    /// `InstallGameRules` selects CHalfLifeTraining from the map-start deathmatch global. Its
    /// constructor follows CHalfLifeMultiplay's and precaches the weaponbox model.
    #[test]
    fn a_zero_map_start_deathmatch_selects_training_rules() {
        let mut eng = Double::new(4);
        eng.cvar_set_float(CvarRef::Name("deathmatch"), 0.0);
        install_game_rules(&mut GameState::default(), &mut eng);

        assert!(
            eng.models
                .iter()
                .any(|model| model == "models/w_weaponbox.mdl"),
            "the training constructor precaches its weaponbox after the multiplayer constructor"
        );
    }

    /// SV_SpawnServer updates gpGlobals->deathmatch only while coop is zero. Thus a first coop map
    /// starts from the process-global zero, while a later coop map keeps the previous deathmatch
    /// snapshot even if its cvar changed.
    #[test]
    fn coop_keeps_the_previous_map_start_deathmatch_global() {
        let mut game = GameState::default();
        let mut eng = Double::new(4);

        eng.cvar_register("coop", "1", 0);
        eng.cvar_register("deathmatch", "1", 0);
        install_game_rules(&mut game, &mut eng);
        assert!(!game.is_multiplayer(), "the initial engine global is zero");

        eng.cvar_set_float(CvarRef::Name("coop"), 0.0);
        install_game_rules(&mut game, &mut eng);
        assert!(
            game.is_multiplayer(),
            "coop zero copies deathmatch into the global"
        );

        eng.cvar_set_float(CvarRef::Name("coop"), 1.0);
        eng.cvar_set_float(CvarRef::Name("deathmatch"), 0.0);
        install_game_rules(&mut game, &mut eng);
        assert!(
            game.is_multiplayer(),
            "coop retains the old global instead of the cvar"
        );
        assert_eq!(game.coop, 1);
    }

    /// An entity that is not for deathmatch is freed without a Spawn, and the next one of the map
    /// gets its edict and none of its keys.
    #[test]
    fn a_freed_entity_leaves_no_keys_for_the_next_one_in_its_slot() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        for (key, value) in [("classname", "func_door"), ("spawnflags", "2048")] {
            game.key_value(&mut eng, 10, key, value);
        }
        game.release_entity_private_data(&mut eng, 10);
        eng.remove_entity(10);
        let keys = [("classname", "not_a_class")];
        assert!(!spawn_with(&mut game, &mut eng, 10, &keys));
        assert_eq!(game.state.unknown.get("not_a_class"), Some(&1));
    }

    /// ED_ParseEdict frees an entity of an unknown class itself, so ED_LoadFromFile reads no
    /// spawnflags of it and does not count it as inhibited.
    #[test]
    fn an_unknown_class_has_no_spawnflags_and_a_console_line() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        let keys = [("classname", "not_a_class"), ("spawnflags", "2048")];
        assert!(!spawn_with(&mut game, &mut eng, 10, &keys));
        assert_eq!(eng.ent(10).expect("a slot").spawnflags, 0);
        let line = "Can't init not_a_class\n".to_string();
        assert_eq!(eng.alerts, [(AlertType::Console, line)]);
    }

    /// Class keys that write entvars retain the map order around the direct entvars keys.
    #[test]
    fn class_and_entvars_keys_keep_their_map_order() {
        let mut game = Game::default();
        let mut eng = Double::new(16);

        assert!(spawn_with(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "func_rotating"),
                ("spawnorigin", "1 2 3"),
                ("origin", "4 5 6"),
            ],
        ));
        assert_eq!(eng.ent(1).expect("rotating brush").origin, [4.0, 5.0, 6.0]);

        assert!(spawn_with(
            &mut game,
            &mut eng,
            2,
            &[
                ("classname", "func_rotating"),
                ("origin", "4 5 6"),
                ("spawnorigin", "1 2 3"),
            ],
        ));
        assert_eq!(eng.ent(2).expect("rotating brush").origin, [1.0, 2.0, 3.0]);

        assert!(spawn_with(
            &mut game,
            &mut eng,
            3,
            &[
                ("classname", "trigger_hurt"),
                ("damage", "11"),
                ("dmg", "22"),
            ],
        ));
        assert_eq!(game.state.hurt_triggers[&3].damage, 22.0);

        assert!(spawn_with(
            &mut game,
            &mut eng,
            4,
            &[
                ("classname", "trigger_hurt"),
                ("dmg", "22"),
                ("damage", "11"),
            ],
        ));
        assert_eq!(game.state.hurt_triggers[&4].damage, 11.0);
    }

    /// A constant trigger_setorigin first places its targets, then follows its copy pointer from
    /// EndFrame. It keeps serial-checked handles, so a freed pointer's reused edict is not
    /// followed.
    #[test]
    fn trigger_setorigin_moves_targets_each_frame_without_following_a_reused_edict() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        assert!(spawn_with(
            &mut game,
            &mut eng,
            9,
            &[
                ("classname", "info_target"),
                ("targetname", "source"),
                ("origin", "10 20 30"),
                ("angles", "15 25 35"),
            ],
        ));
        assert!(spawn_with(
            &mut game,
            &mut eng,
            10,
            &[
                ("classname", "info_target"),
                ("targetname", "moved"),
                ("origin", "1 2 3"),
                ("angles", "4 5 6"),
            ],
        ));
        {
            let moved = eng.ent_mut(10).unwrap();
            moved.flags |= crate::consts::FL_ONGROUND;
            moved.groundentity = Some(8);
        }
        assert!(spawn_with(
            &mut game,
            &mut eng,
            11,
            &[
                ("classname", "trigger_setorigin"),
                ("target", "moved"),
                ("copypointer", "source"),
                // Constant, copy angle X and axis X.
                ("spawnflags", "145"),
                ("offset", "1 2 3"),
                ("angleoffset", "5 6 7"),
                ("invert_x", "1"),
            ],
        ));

        let mut tables = Tables::with_players(&[]);
        use_entity(
            &mut game.state,
            &mut tables.actors(),
            &mut eng,
            11,
            None,
            None,
            UseType::On,
        );
        game.start_frame(&mut eng);
        while game.next_player_move(&mut eng).is_some() {}
        let moved = eng.ent(10).unwrap();
        // UpdateTick does SetupEntities and then UpdateKnownEntities in this same EndFrame.
        assert_eq!(moved.origin, [11.0, 6.0, 9.0]);
        assert_eq!(moved.angles, [350.0, 17.0, 20.0]);
        assert_eq!(moved.groundentity, None);
        assert_eq!(moved.flags & crate::consts::FL_ONGROUND, 0);

        let source = eng.ent_mut(9).unwrap();
        source.origin = [20.0, 200.0, 300.0];
        source.angles = [30.0, 40.0, 50.0];
        game.start_frame(&mut eng);
        while game.next_player_move(&mut eng).is_some() {}
        assert_eq!(eng.ent(10).unwrap().origin, [21.0, 8.0, 12.0]);
        assert_eq!(eng.ent(10).unwrap().angles, [335.0, 23.0, 27.0]);

        remove_entity(&mut game.state, &mut eng, 9);
        let reused = eng.create_entity().unwrap();
        assert_eq!(reused, 9);
        assert!(spawn_with(
            &mut game,
            &mut eng,
            reused,
            &[
                ("classname", "info_target"),
                ("targetname", "source"),
                ("origin", "99 99 99"),
            ],
        ));
        game.start_frame(&mut eng);
        while game.next_player_move(&mut eng).is_some() {}
        assert_eq!(
            eng.ent(10).unwrap().origin,
            [21.0, 8.0, 12.0],
            "the old EntityHandle is invalid, not the new source"
        );
    }

    /// SetupEntities reads the copy pointer after moving each target, and UpdateKnownEntities reads
    /// it again for the next target.
    #[test]
    fn trigger_setorigin_does_not_drift_when_the_pointer_is_its_target_or_shares_its_targetname() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        assert!(spawn_with(
            &mut game,
            &mut eng,
            9,
            &[
                ("classname", "info_target"),
                ("targetname", "self"),
                ("origin", "10 20 30"),
            ],
        ));
        assert!(spawn_with(
            &mut game,
            &mut eng,
            10,
            &[
                ("classname", "trigger_setorigin"),
                ("target", "self"),
                ("copypointer", "self"),
                // Constant update with locked offsets.
                ("spawnflags", "9"),
                ("offset", "1 0 0"),
            ],
        ));
        let mut tables = Tables::with_players(&[]);
        use_entity(
            &mut game.state,
            &mut tables.actors(),
            &mut eng,
            10,
            None,
            None,
            UseType::On,
        );
        end_frame(&mut game, &mut eng);
        assert_eq!(eng.ent(9).unwrap().origin, [11.0, 20.0, 30.0]);

        let mut group_game = Game::default();
        let mut group_eng = Double::new(32);
        for (ent, origin) in [(9, "10 20 33"), (10, "40 50 33")] {
            assert!(spawn_with(
                &mut group_game,
                &mut group_eng,
                ent,
                &[
                    ("classname", "info_target"),
                    ("targetname", "group"),
                    ("origin", origin),
                ],
            ));
        }
        assert!(spawn_with(
            &mut group_game,
            &mut group_eng,
            11,
            &[
                ("classname", "trigger_setorigin"),
                ("target", "group"),
                ("copypointer", "group"),
                ("spawnflags", "9"),
                ("offset", "5 0 0"),
            ],
        ));
        let mut group_tables = Tables::with_players(&[]);
        use_entity(
            &mut group_game.state,
            &mut group_tables.actors(),
            &mut group_eng,
            11,
            None,
            None,
            UseType::On,
        );
        end_frame(&mut group_game, &mut group_eng);
        assert_eq!(group_eng.ent(9).unwrap().origin, [15.0, 20.0, 33.0]);
        assert_eq!(group_eng.ent(10).unwrap().origin, [20.0, 20.0, 33.0]);
    }

    /// The i386 build keeps the basis-vector sum and the final origin sum in registers, while it
    /// stores each scaled basis vector first.
    #[test]
    fn trigger_setorigin_rounds_locked_offsets_only_when_the_cxx_vectors_store() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        assert!(spawn_with(
            &mut game,
            &mut eng,
            9,
            &[
                ("classname", "info_target"),
                ("targetname", "source"),
                ("origin", "10.3 20.7 33.1"),
                ("angles", "11 23 37"),
            ],
        ));
        assert!(spawn_with(
            &mut game,
            &mut eng,
            10,
            &[
                ("classname", "info_target"),
                ("targetname", "target"),
                ("origin", "71.3 -33.7 57.9"),
            ],
        ));
        assert!(spawn_with(
            &mut game,
            &mut eng,
            11,
            &[
                ("classname", "trigger_setorigin"),
                ("target", "target"),
                ("copypointer", "source"),
                // Constant update, locked offsets, no initial placement.
                ("spawnflags", "1033"),
            ],
        ));
        let source_origin = eng.ent(9).unwrap().origin;
        let source_angles = eng.ent(9).unwrap().angles;
        let target_origin = eng.ent(10).unwrap().origin;
        let axes = gs_bsp::mathlib::angle_vectors(source_angles);
        // The relative offset is first stored in m_vecEntities, then its multiplication by the
        // unrounded three-vector sum is stored in that same Vector component.
        let offset = [0, 1, 2].map(|i| target_origin[i] - source_origin[i]);
        let relative = [0, 1, 2].map(|i| {
            (f64::from(offset[i])
                * (f64::from(axes[0][i]) + f64::from(axes[1][i]) + f64::from(axes[2][i])))
                as f32
        });
        // `vecAxisX/Y/Z` are Vector values, so their products have already rounded before
        // `vecCopy` adds them to the pointer origin.
        let scaled = [0, 1, 2].map(|axis| axes[axis].map(|value| relative[axis] * value));
        let expected = [0, 1, 2].map(|i| {
            (f64::from(source_origin[i])
                + f64::from(scaled[0][i])
                + f64::from(scaled[1][i])
                + f64::from(scaled[2][i])) as f32
        });

        let mut tables = Tables::with_players(&[]);
        use_entity(
            &mut game.state,
            &mut tables.actors(),
            &mut eng,
            11,
            None,
            None,
            UseType::On,
        );
        end_frame(&mut game, &mut eng);
        assert_eq!(
            eng.ent(10).unwrap().origin.map(f32::to_bits),
            expected.map(f32::to_bits)
        );
    }

    /// The original `> MAX_SETORIGIN_ENTITIES` test still places target 65 before its next search
    /// breaks. Rust keeps that visible move without writing beyond its 64 retained handles.
    #[test]
    fn trigger_setorigin_places_but_does_not_retain_the_sixty_fifth_target() {
        let mut game = Game::default();
        let mut eng = Double::new(100);
        assert!(spawn_with(
            &mut game,
            &mut eng,
            9,
            &[
                ("classname", "info_target"),
                ("targetname", "source"),
                ("origin", "10 20 33"),
            ],
        ));
        for ent in 10..=75 {
            let origin = format!("{ent} -40 60");
            assert!(spawn_with(
                &mut game,
                &mut eng,
                ent,
                &[
                    ("classname", "info_target"),
                    ("targetname", "moved"),
                    ("origin", &origin),
                ],
            ));
        }
        assert!(spawn_with(
            &mut game,
            &mut eng,
            80,
            &[
                ("classname", "trigger_setorigin"),
                ("target", "moved"),
                ("copypointer", "source"),
                ("offset", "0 0 40"),
            ],
        ));
        let mut tables = Tables::with_players(&[]);
        use_entity(
            &mut game.state,
            &mut tables.actors(),
            &mut eng,
            80,
            None,
            None,
            UseType::On,
        );
        end_frame(&mut game, &mut eng);

        assert_eq!(eng.ent(74).unwrap().origin, [10.0, 20.0, 73.0]);
        assert_eq!(eng.ent(75).unwrap().origin, [75.0, -40.0, 60.0]);
    }

    /// REMOVEFIRE marks the trigger after setup, but constant updates still run in that same tick.
    #[test]
    fn trigger_setorigin_removefire_still_updates_constant_targets_that_tick() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        assert!(spawn_with(
            &mut game,
            &mut eng,
            9,
            &[
                ("classname", "info_target"),
                ("targetname", "source"),
                ("origin", "0 0 0"),
            ],
        ));
        assert!(spawn_with(
            &mut game,
            &mut eng,
            10,
            &[
                ("classname", "info_target"),
                ("targetname", "target"),
                ("origin", "10 0 0"),
                ("angles", "1 2 3"),
            ],
        ));
        assert!(spawn_with(
            &mut game,
            &mut eng,
            11,
            &[
                ("classname", "trigger_setorigin"),
                ("target", "target"),
                ("copypointer", "source"),
                // Constant, remove on fire, locked offsets, skip initial placement.
                ("spawnflags", "1037"),
                ("angleoffset", "1 2 3"),
            ],
        ));
        let mut tables = Tables::with_players(&[]);
        use_entity(
            &mut game.state,
            &mut tables.actors(),
            &mut eng,
            11,
            None,
            None,
            UseType::On,
        );
        end_frame(&mut game, &mut eng);

        assert!(eng.marked_for_removal(11));
        assert_eq!(eng.ent(10).unwrap().angles, [2.0, 4.0, 6.0]);
    }

    /// Records EndFrame's fixed work for the 64 retained rows and its empty-map fast path.
    /// Run this focused test in release with `--nocapture` when changing trigger_setorigin.
    #[test]
    fn trigger_setorigin_end_frame_work_for_sixty_four_targets_is_measured() {
        use std::time::Instant;

        let mut empty_state = GameState::default();
        let mut empty_eng = Double::new(8);
        let started = Instant::now();
        for _ in 0..10_000 {
            crate::trigger_setorigin::end_frame(&mut empty_state, &mut empty_eng);
        }
        let empty = started.elapsed();

        let mut game = Game::default();
        let mut eng = Double::new(96);
        assert!(spawn_with(
            &mut game,
            &mut eng,
            9,
            &[
                ("classname", "info_target"),
                ("targetname", "source"),
                ("origin", "10 20 30"),
            ],
        ));
        for ent in 10..74 {
            let origin = format!("{ent} -40 60");
            assert!(spawn_with(
                &mut game,
                &mut eng,
                ent,
                &[
                    ("classname", "info_target"),
                    ("targetname", "target"),
                    ("origin", &origin),
                ],
            ));
        }
        assert!(spawn_with(
            &mut game,
            &mut eng,
            80,
            &[
                ("classname", "trigger_setorigin"),
                ("target", "target"),
                ("copypointer", "source"),
                ("spawnflags", "1033"),
            ],
        ));
        let mut tables = Tables::with_players(&[]);
        use_entity(
            &mut game.state,
            &mut tables.actors(),
            &mut eng,
            80,
            None,
            None,
            UseType::On,
        );
        crate::trigger_setorigin::end_frame(&mut game.state, &mut eng);
        let started = Instant::now();
        for _ in 0..10_000 {
            crate::trigger_setorigin::end_frame(&mut game.state, &mut eng);
        }
        let followed = started.elapsed();

        assert_eq!(eng.ent(10).unwrap().origin, [10.0, -40.0, 60.0]);
        println!(
            "trigger_setorigin EndFrame 10,000 calls: 64 follows {followed:?}; no trigger {empty:?}"
        );
    }

    /// With no copy pointer the original assigns the target's origin, but links the trigger itself
    /// at that position.
    #[test]
    fn trigger_setorigin_without_a_pointer_links_the_trigger_at_the_moved_target() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        assert!(spawn_with(
            &mut game,
            &mut eng,
            9,
            &[
                ("classname", "info_target"),
                ("targetname", "moved"),
                ("origin", "3 4 5"),
            ],
        ));
        assert!(spawn_with(
            &mut game,
            &mut eng,
            10,
            &[
                ("classname", "trigger_setorigin"),
                ("target", "moved"),
                ("offset", "1 2 3"),
            ],
        ));
        let mut tables = Tables::with_players(&[]);
        use_entity(
            &mut game.state,
            &mut tables.actors(),
            &mut eng,
            10,
            None,
            None,
            UseType::Off,
        );
        game.start_frame(&mut eng);
        while game.next_player_move(&mut eng).is_some() {}

        assert_eq!(eng.ent(9).unwrap().origin, [4.0, 6.0, 8.0]);
        assert_eq!(eng.ent(10).unwrap().origin, [4.0, 6.0, 8.0]);
    }

    /// `m_fRotate` sets LOCK_OFFSETS in KeyValue, after an earlier spawnflags key. With the initial
    /// placement skipped, the target rotates around the pointer. A separate REMOVEFIRE trigger
    /// waits for use before it removes itself.
    #[test]
    fn trigger_setorigin_locks_offsets_after_m_frotate_and_removefire_waits_for_use() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        assert!(spawn_with(
            &mut game,
            &mut eng,
            9,
            &[
                ("classname", "info_target"),
                ("targetname", "source"),
                ("origin", "0 0 0"),
                ("angles", "0 0 0"),
            ],
        ));
        assert!(spawn_with(
            &mut game,
            &mut eng,
            10,
            &[
                ("classname", "info_target"),
                ("targetname", "moved"),
                ("origin", "10 0 0"),
            ],
        ));
        assert!(spawn_with(
            &mut game,
            &mut eng,
            11,
            &[
                ("classname", "trigger_setorigin"),
                ("target", "moved"),
                ("copypointer", "source"),
                // Constant and skip initial placement.
                ("spawnflags", "1025"),
                ("m_fRotate", "0"),
            ],
        ));
        assert!(spawn_with(
            &mut game,
            &mut eng,
            12,
            &[
                ("classname", "trigger_setorigin"),
                ("target", "no_such_target"),
                // REMOVEFIRE alone must not remove the trigger before it has been used.
                ("spawnflags", "4"),
            ],
        ));

        let mut tables = Tables::with_players(&[]);
        use_entity(
            &mut game.state,
            &mut tables.actors(),
            &mut eng,
            11,
            None,
            None,
            UseType::On,
        );
        game.start_frame(&mut eng);
        while game.next_player_move(&mut eng).is_some() {}
        assert!(
            !eng.marked_for_removal(12),
            "REMOVE_FIRE is in SetupEntities, not every manager update"
        );

        use_entity(
            &mut game.state,
            &mut tables.actors(),
            &mut eng,
            12,
            None,
            None,
            UseType::On,
        );
        game.start_frame(&mut eng);
        while game.next_player_move(&mut eng).is_some() {}
        assert!(eng.marked_for_removal(12));
        assert_eq!(eng.ent(10).unwrap().origin, [10.0, 0.0, 0.0]);

        eng.ent_mut(9).unwrap().angles = [0.0, 90.0, 0.0];
        game.start_frame(&mut eng);
        while game.next_player_move(&mut eng).is_some() {}
        assert_eq!(
            eng.ent(10).unwrap().origin.map(f32::round),
            [0.0, 10.0, 0.0]
        );
    }

    #[test]
    fn a_spawn_point_without_an_origin_is_at_zero() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        assert!(spawn_with(
            &mut game,
            &mut eng,
            1,
            &[("classname", "info_player_start")],
        ));
        assert_eq!(game.state.spawn_points[0].origin, [0.0; 3]);
    }

    #[test]
    fn only_the_world_generated_message_thinks_as_call_use_toggle() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        assert!(spawn_with(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "env_message"),
                ("message", "map message"),
                ("spawnflags", "1"),
                ("nextthink", "1"),
            ],
        ));

        game.think(&mut eng, 1);
        assert!(eng.removed.is_empty(), "a map env_message has no think");

        game.state.mark_chapter_message(1);
        game.think(&mut eng, 1);
        assert!(eng.marked_for_removal(1));
    }

    #[test]
    fn each_handled_class_goes_to_its_table_with_its_kind() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        assert!(spawn_with(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "worldspawn"),
                ("message", "Dust"),
                ("wad", "a.wad;b.wad")
            ],
        ));
        assert_eq!(game.state.kind(1), Some(Kind::Worldspawn));
        assert_eq!(eng.ent(1).expect("worldspawn").message, "Dust");
        assert_eq!(game.state.world.wads.len(), 2);

        assert!(spawn_with(
            &mut game,
            &mut eng,
            2,
            &[
                ("classname", "info_player_start"),
                ("origin", "1 2 3"),
                ("master", "ignored"),
            ],
        ));
        assert_eq!(game.state.kind(2), Some(Kind::InfoPlayerStart));
        assert!(spawn_with(
            &mut game,
            &mut eng,
            3,
            &[
                ("classname", "info_player_deathmatch"),
                ("origin", "4 5 6"),
                ("angles", "0 90 0"),
                ("master", "gate"),
            ],
        ));
        assert_eq!(game.state.kind(3), Some(Kind::InfoPlayerDeathmatch));
        assert_eq!(
            game.state.spawn_points,
            [
                SpawnPoint {
                    ent: 2,
                    deathmatch: false,
                    master: None,
                    origin: [1.0, 2.0, 3.0],
                    angles: [0.0; 3],
                    removed: false,
                },
                SpawnPoint {
                    ent: 3,
                    deathmatch: true,
                    master: Some("gate".into()),
                    origin: [4.0, 5.0, 6.0],
                    angles: [0.0, 90.0, 0.0],
                    removed: false,
                },
            ]
        );

        // info_target needs no dedicated state row.
        assert!(spawn_with(
            &mut game,
            &mut eng,
            4,
            &[
                ("classname", "trigger_camera"),
                ("origin", "-1 2 3"),
                ("target", "cam")
            ],
        ));
        assert_eq!(
            game.state.kind(4),
            Some(Kind::TriggerCamera),
            "the camera has its Use and think"
        );
        assert!(spawn_with(
            &mut game,
            &mut eng,
            6,
            &[
                ("classname", "info_target"),
                ("targetname", "cam"),
                ("origin", "7 8 9")
            ],
        ));
        assert_eq!(game.state.kind(6), Some(Kind::InfoTarget));
    }

    #[test]
    fn an_unknown_classname_is_counted_freed_and_the_next_entity_spawns() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        assert!(!spawn_with(
            &mut game,
            &mut eng,
            5,
            &[("classname", "monster_zombie")]
        ));
        assert!(!spawn_with(
            &mut game,
            &mut eng,
            6,
            &[("classname", "monster_zombie")]
        ));
        assert_eq!(game.state.unknown.get("monster_zombie"), Some(&2));
        assert_eq!(game.state.kind(5), None);
        assert!(spawn_with(
            &mut game,
            &mut eng,
            7,
            &[("classname", "info_player_start"), ("origin", "1 2 3")],
        ));
        assert_eq!(game.state.kind(7), Some(Kind::InfoPlayerStart));
        assert_eq!(game.state.spawn_points.len(), 1);
    }

    /// env_global changes the globalstate before trigger_auto's one scheduled think, and a
    /// globalname entity adds its initially-on global state during DispatchSpawn.
    #[test]
    fn env_global_and_globalname_gate_a_trigger_auto() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        eng.map = "de_test".into();
        assert!(spawn_with(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "env_global"),
                ("globalstate", "gate"),
                ("triggermode", "1"),
                ("initialstate", "0"),
                ("spawnflags", "1"),
            ],
        ));
        assert!(spawn_with(
            &mut game,
            &mut eng,
            2,
            &[
                ("classname", "trigger_auto"),
                ("globalstate", "gate"),
                ("spawnflags", "2"),
            ],
        ));
        use_entity(
            &mut game.state,
            &mut Tables::with_players(&[]).actors(),
            &mut eng,
            1,
            None,
            None,
            UseType::Toggle,
        );
        game.think(&mut eng, 2);
        assert!(
            eng.marked_for_removal(2),
            "env_global's GLOBAL_ON lets trigger_auto fire once"
        );

        assert!(spawn_with(
            &mut game,
            &mut eng,
            3,
            &[("classname", "info_target"), ("globalname", "map_spawned")],
        ));
        assert!(spawn_with(
            &mut game,
            &mut eng,
            4,
            &[
                ("classname", "trigger_auto"),
                ("globalstate", "map_spawned"),
                ("spawnflags", "2"),
            ],
        ));
        game.think(&mut eng, 4);
        assert!(
            eng.marked_for_removal(4),
            "a spawned globalname is GLOBAL_ON by default"
        );
    }

    /// DispatchSpawn rejects a global entity that its Spawn marked for removal, and one whose
    /// existing global state is GLOBAL_DEAD.
    #[test]
    fn dispatch_spawn_rejects_killed_and_dead_global_entities() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        eng.map = "de_test".into();
        eng.ent_mut(1).expect("an edict").flags |= FL_KILLME;
        assert!(!spawn_with(
            &mut game,
            &mut eng,
            1,
            &[("classname", "info_target"), ("globalname", "killed")],
        ));
        assert!(
            !game.state.global_state.entity_in_table("killed"),
            "a killed entity does not add GLOBAL_ON"
        );

        game.state
            .global_state
            .entity_add("dead", "de_test", GlobalState::Dead);
        assert!(!spawn_with(
            &mut game,
            &mut eng,
            2,
            &[("classname", "trigger_auto"), ("globalname", "dead")],
        ));
        assert!(
            !game.state.auto_triggers.contains_key(&2),
            "the freed edict keeps no row for the entity that reuses it"
        );
        assert_eq!(
            game.state.global_state.entity_get_state("dead"),
            GlobalState::Dead,
            "a later entity with a dead global name is freed"
        );
    }

    /// The global state outlives a `changelevel` (gGlobalState is cleared by ResetGlobalState
    /// alone, which `map` runs). An entity whose global name belongs to another level spawns
    /// dormant, and one whose namesake was removed, or was still there when its level ended, does
    /// not spawn (UpdateOnRemove).
    #[test]
    fn global_entities_of_the_last_level_decide_about_their_namesakes() {
        let breakable = |game: &mut Game, eng: &mut Double, ent, name| {
            let keys = [("classname", "func_breakable"), ("globalname", name)];
            spawn_with(game, eng, ent, &keys)
        };
        let dormant = |eng: &Double, ent| {
            let v = eng.ent(ent).expect("an edict");
            v.flags & crate::FL_DORMANT != 0 && v.solid == crate::consts::SOLID_NOT
        };
        let mut game = Game::default();
        let mut eng = Double::new(16);
        eng.map = "c1".into();
        let switch = [
            ("classname", "env_global"),
            ("globalstate", "moved"),
            ("initialstate", "1"),
            ("spawnflags", "1"),
        ];
        assert!(spawn_with(&mut game, &mut eng, 1, &switch));
        assert!(breakable(&mut game, &mut eng, 2, "broken"));
        assert!(breakable(&mut game, &mut eng, 3, "whole"));
        assert!(breakable(&mut game, &mut eng, 4, "freed"));
        assert!(!dormant(&eng, 4), "its own level");
        crate::fire::util_remove(&mut game.state, &mut eng, 2);
        game.release_entity_private_data(&mut eng, 4);
        for name in ["broken", "freed"] {
            assert!(!breakable(&mut game, &mut eng, 5, name), "{name}");
        }
        game.server_deactivate(&mut eng);

        for (keep, spawns) in [(true, false), (false, true)] {
            let mut next = game.for_next_map(keep);
            let mut eng = Double::new(16);
            eng.map = "c2".into();
            assert_eq!(breakable(&mut next, &mut eng, 2, "broken"), spawns);
            assert_eq!(breakable(&mut next, &mut eng, 3, "whole"), spawns);
            assert!(breakable(&mut next, &mut eng, 4, "moved"));
            assert_eq!(dormant(&eng, 4), keep);
        }
    }

    /// An explicit empty globalstate is a valid string_t for both env_global and DispatchSpawn.
    #[test]
    fn empty_global_names_gate_trigger_auto() {
        let mut env_game = Game::default();
        let mut env_eng = Double::new(16);
        assert!(spawn_with(
            &mut env_game,
            &mut env_eng,
            1,
            &[
                ("classname", "env_global"),
                ("globalstate", ""),
                ("initialstate", "1"),
                ("spawnflags", "1"),
            ],
        ));
        assert!(spawn_with(
            &mut env_game,
            &mut env_eng,
            2,
            &[
                ("classname", "trigger_auto"),
                ("globalstate", ""),
                ("spawnflags", "2"),
            ],
        ));
        env_game.think(&mut env_eng, 2);
        assert!(
            env_eng.marked_for_removal(2),
            "env_global keeps an explicitly empty globalstate"
        );

        let mut dispatch_game = Game::default();
        let mut dispatch_eng = Double::new(16);
        assert!(spawn_with(
            &mut dispatch_game,
            &mut dispatch_eng,
            1,
            &[("classname", "info_target"), ("globalname", "")],
        ));
        assert!(spawn_with(
            &mut dispatch_game,
            &mut dispatch_eng,
            2,
            &[
                ("classname", "trigger_auto"),
                ("globalstate", ""),
                ("spawnflags", "2"),
            ],
        ));
        dispatch_game.think(&mut dispatch_eng, 2);
        assert!(
            dispatch_eng.marked_for_removal(2),
            "DispatchSpawn adds GLOBAL_ON for an explicitly empty globalname"
        );
    }

    /// CFireAndDie keeps CBaseDelay's fields: its manually reached think
    /// schedules the target after delay, then marks itself for removal.
    #[test]
    fn fireanddie_think_uses_its_delay_then_removes_itself() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        eng.set_time(10.0);
        assert!(spawn_with(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "trigger_hurt"),
                ("targetname", "out"),
                ("spawnflags", "2"),
            ],
        ));
        assert_eq!(
            eng.ent(1).expect("a target").solid,
            crate::consts::SOLID_NOT
        );
        assert!(spawn_with(
            &mut game,
            &mut eng,
            2,
            &[
                ("classname", "fireanddie"),
                ("target", "out"),
                ("delay", "1"),
            ],
        ));
        assert_eq!(eng.ent(2).expect("a fireanddie").nextthink, 0.0);

        game.think(&mut eng, 2);
        assert!(eng.marked_for_removal(2));
        assert_eq!(
            eng.ent(1).expect("a target").solid,
            crate::consts::SOLID_NOT,
            "the delayed use has not reached the target"
        );
        let delayed = game
            .state
            .kept()
            .into_iter()
            .find(|&ent| game.state.kind(ent) == Some(Kind::DelayedUse))
            .expect("a delayed use");
        assert_eq!(eng.ent(delayed).expect("a delayed use").nextthink, 11.0);

        eng.set_time(11.0);
        game.think(&mut eng, delayed);
        assert_eq!(
            eng.ent(1).expect("a target").solid,
            crate::consts::SOLID_TRIGGER,
            "the delayed Toggle reaches trigger_hurt"
        );
    }

    /// The classnames of the stock maps (scripts/classnames.py), and the
    /// ones no game code handles, with the reason.
    const STOCK: &str = include_str!("../data/classnames.txt");
    const PENDING: &str = include_str!("../data/pending.txt");

    #[test]
    fn every_stock_classname_is_handled_or_pending() {
        let handled: Vec<&str> = FACTORY.iter().map(|(name, _)| *name).collect();
        let pending: Vec<&str> = PENDING
            .lines()
            .map(|l| l.split_whitespace().next().expect("a classname"))
            .collect();
        let missing: Vec<&str> = STOCK
            .lines()
            .filter_map(|l| l.split_whitespace().next())
            .filter(|name| !handled.contains(name) && !pending.contains(name))
            .collect();
        assert!(
            missing.is_empty(),
            "in neither the factory nor pending.txt: {missing:?}"
        );
        let now_handled: Vec<&str> = pending
            .iter()
            .copied()
            .filter(|name| handled.contains(name))
            .collect();
        assert!(
            now_handled.is_empty(),
            "pending.txt lists classes the factory handles: {now_handled:?}"
        );
    }

    #[test]
    fn brush_entities_that_used_to_be_unported_are_kept() {
        use crate::double::Double;
        use crate::Game;
        use gs_hooks::surface::GameDll;

        for class in [
            "func_wall_toggle",
            "func_monsterclip",
            "momentary_door",
            "momentary_rot_button",
            "env_debris",
            "button_target",
        ] {
            let mut game = Game::default();
            let mut eng = Double::new(4);
            game.key_value(&mut eng, 1, "classname", class);
            game.key_value(&mut eng, 1, "model", "*1");
            assert!(game.spawn(&mut eng, 1), "{class}");
        }
    }
}
