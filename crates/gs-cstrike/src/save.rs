//! The game's side of saving a level: which maps it connects to, which entities cross to
//! them, and each entity's fields.

use gs_hooks::save::{
    Connection, SaveData, SaveGame, Value, FENTTABLE_GLOBAL, FENTTABLE_MOVEABLE,
    MAX_LEVEL_CONNECTIONS,
};
use gs_hooks::surface::{EngineApi, EntVars};

use crate::consts::MOVETYPE_PUSH;
use crate::{Game, FL_DORMANT};

/// SF_BEAM_TEMPORARY and SF_SPRITE_TEMPORARY.
const SF_TEMPORARY: i32 = 0x8000;

/// The classes whose ObjectCaps drop FCAP_ACROSS_TRANSITION.
const STAYS: &str = "ambient_generic beam env_beam env_laser env_lightning bodyque player \
    button_target cycler_sprite env_blood env_fade env_global env_glow env_message env_shake \
    env_sound info_bomb_target info_hostage_rescue info_intermission info_landmark \
    info_map_parameters info_player_deathmatch info_player_start info_spawn_point info_target \
    info_teleport_destination info_vip_start light light_environment light_spot path_corner \
    path_track player_loadsaved player_weaponstrip point_clientcommand point_servercommand \
    target_cdaudio trigger_transition env_bombglow env_sprite env_bubbles env_rain env_snow \
    func_bomb_target func_buyzone func_escapezone func_hostage_rescue func_ladder func_rain \
    func_snow func_vip_safetyzone trigger trigger_autosave trigger_cdaudio trigger_changelevel \
    trigger_counter trigger_endsection trigger_gravity trigger_hurt trigger_monsterjump \
    trigger_multiple trigger_once trigger_push trigger_teleport func_breakable func_button \
    func_rot_button func_conveyor func_monsterclip func_wall func_door func_door_rotating \
    func_water func_friction func_grencatch func_guntarget func_healthcharger func_illusionary \
    func_mortar_field func_pendulum func_plat func_platrot func_trackautochange \
    func_trackchange func_train func_pushable func_recharge func_rotating func_tank \
    func_tanklaser func_tankmortar func_tankrocket func_tankcontrols func_tracktrain \
    func_traincontrols func_vehicle func_vehiclecontrols func_wall_toggle gib grenade \
    item_airtank monster_mortar momentary_door momentary_rot_button multi_manager multisource \
    soundent spark_shower speaker trigger_auto trigger_camera trigger_changetarget \
    trigger_random trigger_random_time trigger_random_unique trigger_relay trigger_setorigin";

/// What the ObjectCaps of a class say about a level change.
struct Travel {
    /// FCAP_DONT_SAVE.
    unsaved: bool,
    /// FCAP_ACROSS_TRANSITION.
    across: bool,
    /// FCAP_FORCE_TRANSITION, which only CFireAndDie has.
    forced: bool,
}

fn travel(v: &EntVars) -> Travel {
    let temporary = v.spawnflags & SF_TEMPORARY != 0;
    let unsaved = match v.classname.as_str() {
        "bodyque" | "cycler_sprite" | "gib" | "soundent" | "spark_shower" => true,
        "beam" | "env_beam" | "env_laser" | "env_lightning" | "env_sprite" | "env_bombglow" => {
            temporary
        }
        _ => false,
    };
    Travel {
        unsaved,
        across: !STAYS.split_ascii_whitespace().any(|c| c == v.classname),
        forced: v.classname == "fireanddie",
    }
}

/// g_EntvarsDescription as fields: the name, and the value with the type the table gives it.
/// `weaponmodel`, `chain` and `enemy` are not kept by tinyhlds and are left out, as empty fields
/// are.
fn entvars_fields(v: &EntVars) -> Vec<(&'static str, Value<'_>)> {
    use Value::{Float as F, Int as I, Position as P, Str as S, Time as T, Vector as V};
    let edict = Value::Entity;
    vec![
        ("classname", S(&v.classname)),
        ("globalname", S(&v.globalname)),
        ("origin", P(v.origin)),
        ("oldorigin", P(v.oldorigin)),
        ("velocity", V(v.velocity)),
        ("basevelocity", V(v.basevelocity)),
        ("movedir", V(v.movedir)),
        ("angles", V(v.angles)),
        ("avelocity", V(v.avelocity)),
        ("punchangle", V(v.punchangle)),
        ("v_angle", V(v.v_angle)),
        // An int the table calls a float: the same four bytes, as `flags` below.
        ("fixangle", I(v.fixangle)),
        ("idealpitch", F(v.idealpitch)),
        ("pitch_speed", F(v.pitch_speed)),
        ("ideal_yaw", F(v.ideal_yaw)),
        ("yaw_speed", F(v.yaw_speed)),
        ("modelindex", I(i32::from(v.modelindex))),
        ("model", S(&v.model)),
        ("viewmodel", S(&v.viewmodel)),
        ("absmin", P(v.absmin)),
        ("absmax", P(v.absmax)),
        ("mins", V(v.mins)),
        ("maxs", V(v.maxs)),
        ("size", V(v.size)),
        ("ltime", T(v.ltime)),
        ("nextthink", T(v.nextthink)),
        ("solid", I(i32::from(v.solid))),
        ("movetype", I(i32::from(v.movetype))),
        ("skin", I(v.skin)),
        ("body", I(v.body)),
        ("effects", I(v.effects)),
        ("gravity", F(v.gravity)),
        ("friction", F(v.friction)),
        ("light_level", F(v.light_level)),
        ("frame", F(v.frame)),
        ("scale", F(v.scale)),
        ("sequence", I(v.sequence)),
        ("animtime", T(v.animtime)),
        ("framerate", F(v.framerate)),
        ("controller", I(i32::from_le_bytes(v.controller))),
        ("blending", I(i32::from(u16::from_le_bytes(v.blending)))),
        ("rendermode", I(v.rendermode)),
        ("renderamt", F(v.renderamt)),
        ("rendercolor", V(v.rendercolor)),
        ("renderfx", I(v.renderfx)),
        ("health", F(v.health)),
        ("frags", F(v.frags)),
        ("weapons", I(v.weapons)),
        ("takedamage", F(f32::from(v.takedamage))),
        ("deadflag", I(i32::from(v.deadflag))),
        ("view_ofs", V(v.view_ofs)),
        ("button", I(v.button)),
        ("impulse", I(v.impulse)),
        ("dmg_inflictor", edict(v.dmg_inflictor)),
        ("aiment", edict(v.aiment)),
        ("owner", edict(v.owner)),
        ("groundentity", edict(v.groundentity)),
        ("spawnflags", I(v.spawnflags)),
        ("flags", I(v.flags as i32)),
        ("colormap", I(v.colormap)),
        ("team", I(v.team)),
        ("max_health", F(v.max_health)),
        ("teleport_time", T(v.teleport_time)),
        ("armortype", F(v.armortype)),
        ("armorvalue", F(v.armorvalue)),
        ("waterlevel", I(v.waterlevel)),
        ("watertype", I(v.watertype)),
        ("target", S(&v.target)),
        ("targetname", S(&v.targetname)),
        ("netname", S(&v.netname)),
        ("message", S(&v.message)),
        ("dmg_take", F(v.dmg_take)),
        ("dmg_save", F(v.dmg_save)),
        ("dmg", F(v.dmg)),
        ("dmgtime", T(v.dmgtime)),
        ("noise", S(&v.noise)),
        ("noise1", S(&v.noise1)),
        ("noise2", S(&v.noise2)),
        ("noise3", S(&v.noise3)),
        ("speed", F(v.speed)),
        ("air_finished", T(v.air_finished)),
        ("pain_finished", T(v.pain_finished)),
        ("radsuit_finished", T(v.radsuit_finished)),
    ]
}

impl SaveGame for Game {
    fn parms_change_level(&mut self, eng: &mut dyn EngineApi, save: &mut SaveData) {
        for change in self.state.changelevels.values() {
            if save.connections.len() >= MAX_LEVEL_CONNECTIONS {
                break;
            }
            let Some(landmark_ent) = crate::changelevel::find_landmark(eng, &change.landmark)
            else {
                continue;
            };
            let listed = |c: &Connection| c.landmark_ent == landmark_ent && c.map == change.map;
            if save.connections.iter().any(listed) {
                continue;
            }
            save.connections.push(Connection {
                map: change.map.clone(),
                landmark: change.landmark.clone(),
                landmark_ent,
                origin: eng.ent(landmark_ent).map_or([0.0; 3], |v| v.origin),
            });
        }
        let connections = save.connections.clone();
        for (i, connection) in connections.iter().enumerate() {
            for ent in eng.entities_in_pvs(connection.landmark_ent) {
                // Only an edict with a class has an object behind it.
                let Some(v) = eng.ent(ent).filter(|v| !v.classname.is_empty()) else {
                    continue;
                };
                let travel = travel(v);
                if travel.unsaved {
                    continue;
                }
                let mut flags = 0;
                if travel.across {
                    flags |= FENTTABLE_MOVEABLE;
                }
                if !v.globalname.is_empty() && v.flags & FL_DORMANT == 0 {
                    flags |= FENTTABLE_GLOBAL;
                }
                if flags == 0
                    || !(travel.forced
                        || crate::changelevel::in_transition_volume(eng, ent, &connection.landmark))
                {
                    continue;
                }
                if let Some(row) = save.table.get_mut(usize::from(ent)) {
                    row.flags |= flags | (1 << i);
                }
            }
        }
    }

    /// The fields of `pev`. The "BASE" block of CBaseEntity's own members counts none and the
    /// classes' blocks are left out: nothing reads them.
    fn save_entity(&mut self, eng: &mut dyn EngineApi, ent: u16, save: &mut SaveData) {
        let now = eng.time();
        let Some(v) = eng.ent_mut(ent).filter(|v| !v.classname.is_empty()) else {
            return;
        };
        if travel(v).unsaved {
            return;
        }
        // A pusher's times run on its own clock, so they are moved to the server's.
        if v.movetype == MOVETYPE_PUSH {
            let delta = f64::from(v.nextthink) - f64::from(v.ltime);
            v.ltime = now;
            v.nextthink = (f64::from(now) + delta) as f32;
        }
        let location = save.data.len();
        save.write_fields("ENTVARS", &entvars_fields(v));
        save.write_fields("BASE", &[]);
        let size = save.data.len() - location;
        if let Some(row) = save.table.get_mut(usize::from(ent)) {
            row.location = location as i32;
            row.size = size as i32;
            row.classname.clone_from(&v.classname);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use gs_hooks::save::SaveData;

    fn entity(eng: &mut Double, e: u16, classname: &str) {
        eng.ent_mut(e).expect("an edict").classname = classname.into();
    }

    fn level(map: &str, landmark: &str) -> crate::changelevel::ChangeLevel {
        crate::changelevel::ChangeLevel {
            map: map.into(),
            landmark: landmark.into(),
            change_target: None,
            change_delay: 0.0,
            percent_of_players: 0.0,
        }
    }

    /// One connection for each map and landmark, and the flags by each class's ObjectCaps:
    /// what may cross, what is global, and nothing for what is not saved.
    #[test]
    fn the_change_list_marks_what_crosses_to_each_map() {
        let mut eng = Double::new(20);
        let mut game = Game::default();
        entity(&mut eng, 2, "info_landmark");
        let landmark = eng.ent_mut(2).expect("an edict");
        landmark.targetname = "lm".into();
        landmark.origin = [1.0, 2.0, 3.0];
        for (e, map) in [(3, "c1a1"), (4, "c1a1"), (5, "c1a2")] {
            entity(&mut eng, e, "trigger_changelevel");
            game.state.changelevels.insert(e, level(map, "lm"));
        }
        game.state.changelevels.insert(6, level("c1a3", "gone"));
        for (e, class) in [
            (7, "weapon_ak47"),
            (8, "func_door"),
            (9, "gib"),
            (10, "func_wall"),
        ] {
            entity(&mut eng, e, class);
        }
        eng.ent_mut(10).expect("an edict").globalname = "wall".into();
        eng.in_pvs = vec![2, 7, 8, 9, 10, 11];
        let mut save = SaveData::new(20, 1.0);
        game.parms_change_level(&mut eng, &mut save);
        let maps: Vec<&str> = save.connections.iter().map(|c| c.map.as_str()).collect();
        assert_eq!(maps, ["c1a1", "c1a2"]);
        assert_eq!(save.connections[0].origin, [1.0, 2.0, 3.0]);
        let flags: Vec<u32> = save.table.iter().map(|row| row.flags).collect();
        assert_eq!(flags[7], FENTTABLE_MOVEABLE | 0b11);
        assert_eq!(flags[10], FENTTABLE_GLOBAL | 0b11);
        assert_eq!(flags.iter().filter(|&&f| f != 0).count(), 2);
    }

    /// DispatchSave moves a pusher's times to the server's clock, writes nothing for a class
    /// that is not saved, and gives the row the block's place and size.
    #[test]
    fn a_saved_entity_gets_a_row_and_a_pusher_new_times() {
        let mut eng = Double::new(20);
        let mut game = Game::default();
        eng.set_time(10.0);
        entity(&mut eng, 3, "func_door");
        let door = eng.ent_mut(3).expect("an edict");
        (door.movetype, door.ltime, door.nextthink) = (MOVETYPE_PUSH, 2.0, 2.5);
        entity(&mut eng, 4, "gib");
        let mut save = SaveData::new(20, 10.0);
        game.save_entity(&mut eng, 4, &mut save);
        assert!(save.data.is_empty());
        game.save_entity(&mut eng, 3, &mut save);
        let door = eng.ent(3).expect("an edict");
        assert_eq!((door.ltime, door.nextthink), (10.0, 10.5));
        let row = &save.table[3];
        assert_eq!((row.location, row.size as usize), (0, save.data.len()));
        assert_eq!(row.classname, "func_door");
    }
}
