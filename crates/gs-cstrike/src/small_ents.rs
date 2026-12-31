//! Small map classes with one row each in `GameState::small_ents`: speaker (CSpeaker),
//! func_mortar_field and monster_mortar, player_loadsaved (CRevertSaved), and func_grencatch and
//! func_weaponcheck.
//!
//! The two training zones read no game rules, so they run under the multiplayer rules as they
//! do under CHalfLifeTraining, and the whole of each class is here. player_loadsaved's reload
//! runs only when gpGlobals->deathmatch is 0: `deathmatch 0` as the map starts.

use gs_hooks::surface::{AlertType, EngineApi, EntField, MsgDest};
use gs_proto::text::Text as _;

use crate::actors::Actors;
use crate::consts::{
    ATTN_NONE, CHAN_VOICE, DMG_BLAST, DMG_MORTAR, EF_NODRAW, FL_KILLME, FL_WORLDBRUSH,
    IGNORE_MONSTERS, MOVETYPE_NONE, SOLID_NOT, SOLID_TRIGGER, SVC_TEMPENTITY, VOL_NORM,
};
use crate::decal::coord;
use crate::effects::{each_key, screen_fade_all, screen_shake, show_message_all};
use crate::entity::GameState;
use crate::entvars::{atof, atoi};
use crate::factory::Keys;
use crate::fire::{fire_targets, sub_remove};
use crate::grenade::{self, Grenade, GrenadeThink};
use crate::kind::{Kind, UseType};
use crate::toggle::length_f64;
use crate::trigger_random::TriggerRandom;

/// SF_SPEAKER_START_SILENT.
const SF_SPEAKER_START_SILENT: i32 = 1 << 0;
/// MIN_ANNOUNCE_MINS and MAX_ANNOUNCE_MINS, times 60.0f.
const MIN_ANNOUNCE_SECS: f32 = 0.25 * 60.0;
const MAX_ANNOUNCE_SECS: f32 = 2.25 * 60.0;
/// The sentence groups of the speaker presets 1 to 12.
const SPEAKER_PRESETS: [&str; 12] = [
    "C1A0_", "C1A1_", "C1A2_", "C1A3_", "C1A4_", "C2A1_", "C2A2_", "C2A3_", "C2A4_", "C2A5_",
    "C3A1_", "C3A2_",
];
/// TE_BEAMPOINTS.
const TE_BEAMPOINTS: u8 = 0;
/// FFADE_OUT.
const FFADE_OUT: u16 = 0x0001;
/// MAX_ITEM_COUNTS.
const MAX_ITEM_COUNTS: usize = 32;
/// The sprite of a mortar's beam (CMortar::Precache).
const MORTAR_SPRITE: &str = "sprites/lgtning.spr";

/// The fields of each class here that are not in its entvars.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SmallEnt {
    /// CWeaponCycler: m_iszModel and m_iModel.
    WeaponCycler {
        model: String,
        modelindex: u16,
    },
    /// CSpeaker: m_preset, and whether the think is SUB_Remove (a speaker with nothing to say).
    Speaker {
        preset: i32,
        removing: bool,
    },
    MortarField(MortarField),
    /// CMortar: m_spriteTexture.
    Mortar {
        sprite: u16,
    },
    /// CRevertSaved: m_messageTime, m_loadTime and the think.
    LoadSaved {
        message_time: f32,
        load_time: f32,
        /// `gpGlobals->deathmatch`, which the engine sets as the map starts.
        deathmatch: bool,
        think: LoadSavedThink,
    },
    GrenCatch(GrenCatch),
    WeaponCheck(WeaponCheck),
    /// CWreckage (cycler.rs): m_flStartTime, an int.
    Wreckage {
        start_time: i32,
    },
    /// CTriggerRandom (trigger_random.rs).
    TriggerRandom(Box<TriggerRandom>),
}

/// CFuncMortarField's fields. m_flDelay has no key and no reader.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MortarField {
    x_controller: Option<String>,
    y_controller: Option<String>,
    spread: f32,
    count: i32,
    control: i32,
}

/// The think of a player_loadsaved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LoadSavedThink {
    None,
    Message,
    Load,
}

/// CBaseGrenCatch's fields.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct GrenCatch {
    /// m_NeedGrenadeType: GRENADETYPE_SMOKE 1, GRENADETYPE_FLASH 2.
    need: i32,
    trigger_on_grenade: String,
    disable_on_grenade: String,
    smoke_touching: bool,
    flash_touched: bool,
}

/// CFuncWeaponCheck's fields.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct WeaponCheck {
    trigger_with_items: String,
    trigger_no_items: String,
    master: Option<String>,
    items: Vec<String>,
    any_weapon: i32,
}

/// A speaker with no preset and no message is told and removes itself 0.1 s on. Otherwise the
/// first announcement is 5 to 15 s on unless it starts silent.
pub(crate) fn speaker_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let mut preset = 0;
    each_key(eng, ent, keys, |_, key, value| {
        if key == "preset" {
            preset = atoi(value);
        }
    });
    let now = eng.time();
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    state.set_kind(ent, Kind::Speaker);
    if preset == 0 && v.message.is_empty() {
        v.nextthink = now + 0.1;
        let [x, y, z] = v.origin;
        let text = format!("SPEAKER with no Level/Sentence! at: {x:.6}, {y:.6}, {z:.6}\n");
        eng.alert_message(AlertType::Error, &text.raw());
        state.small_ents.insert(
            ent,
            SmallEnt::Speaker {
                preset,
                removing: true,
            },
        );
        return true;
    }
    v.solid = SOLID_NOT;
    v.movetype = MOVETYPE_NONE;
    v.nextthink = 0.0;
    let silent = v.spawnflags & SF_SPEAKER_START_SILENT != 0;
    if !silent {
        let first = crate::plus(now, eng.random_float(5.0, 15.0));
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = first;
        }
    }
    state.small_ents.insert(
        ent,
        SmallEnt::Speaker {
            preset,
            removing: false,
        },
    );
    true
}

/// While a speaker has spoken in the last 5 s, it waits 5 to 10 s past that. A `!` sentence is
/// played once at the origin and the speaker stops; a group plays one of its sentences and the
/// next is 15 to 135 s on. A preset past 12 says nothing.
pub(crate) fn speaker_think(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(&SmallEnt::Speaker { preset, removing }) = state.small_ents.get(&ent) else {
        return;
    };
    if removing {
        sub_remove(state, eng, ent);
        return;
    }
    let now = eng.time();
    let Some((volume, origin, message)) = eng
        .ent(ent)
        .map(|v| (v.health * 0.1, v.origin, v.message.clone()))
    else {
        return;
    };
    if now <= state.talk_wait_time {
        let wait = crate::plus(state.talk_wait_time, eng.random_float(5.0, 10.0));
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = wait;
        }
        return;
    }
    let sound = match preset {
        0 => message,
        1..=12 => SPEAKER_PRESETS[(preset - 1) as usize].to_string(),
        _ => return,
    };
    if sound.starts_with('!') {
        crate::sentences::emit_ambient(
            &state.sentences,
            eng,
            ent,
            origin,
            &sound,
            volume,
            0.3,
            0,
            100,
        );
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = 0.0;
        }
    } else {
        let table = &mut state.sentences;
        if crate::sentences::play_rnd_sz(table, eng, ent, &sound, volume, 0.3, 0, 100) < 0 {
            let text =
                format!("Level Design Error!\nSPEAKER has bad sentence group name: {sound}\n");
            eng.alert_message(AlertType::Console, &text.raw());
        }
        let next = crate::plus(now, eng.random_float(MIN_ANNOUNCE_SECS, MAX_ANNOUNCE_SECS));
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = next;
        }
        state.talk_wait_time = now + 5.0;
    }
}

/// An announcement is pending while nextthink is past 0. On starts one 0.1 s on unless one is
/// pending, Off cancels it, and any other use flips it. A speaker that removes itself has no Use.
pub(crate) fn speaker_use(state: &GameState, eng: &mut dyn EngineApi, ent: u16, use_type: UseType) {
    if !matches!(
        state.small_ents.get(&ent),
        Some(SmallEnt::Speaker {
            removing: false,
            ..
        })
    ) {
        return;
    }
    let now = eng.time();
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    let active = v.nextthink > 0.0;
    v.nextthink = match use_type {
        UseType::On if active => return,
        UseType::Off if !active => return,
        UseType::On => now + 0.1,
        UseType::Off => 0.0,
        UseType::Toggle | UseType::Set(_) if active => 0.0,
        UseType::Toggle | UseType::Set(_) => now + 0.1,
    };
}

/// The brush is unseen and not solid.
/// It passes no other key to its base.
pub(crate) fn func_mortar_field_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let mut field = MortarField::default();
    each_key(eng, ent, keys, |_, key, value| match key {
        "m_iszXController" => field.x_controller = Some(value.to_string()),
        "m_iszYController" => field.y_controller = Some(value.to_string()),
        "m_flSpread" => field.spread = atof(value),
        "m_fControl" => field.control = atoi(value),
        "m_iCount" => field.count = atoi(value),
        _ => {}
    });
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    v.solid = SOLID_NOT;
    let model = v.model.clone();
    eng.set_model(ent, &model);
    if let Some(v) = eng.ent_mut(ent) {
        v.movetype = MOVETYPE_NONE;
        v.effects |= EF_NODRAW;
    }
    eng.precache_sound("weapons/mortar.wav");
    eng.precache_sound("weapons/mortarhit.wav");
    eng.precache_model(MORTAR_SPRITE);
    state.set_kind(ent, Kind::FuncMortarField);
    state.small_ents.insert(ent, SmallEnt::MortarField(field));
    true
}

/// The shells fall from the top of the brush: at random (m_fControl 0), over the activator (1),
/// or where the two controllers' ideal_yaw point on the brush (2). The mortar sound plays at a
/// random pitch, then each of m_iCount shells lands m_flSpread about that spot, on the ground
/// under it, 2.5 s on and 0.2 to 0.5 s after the one before. The shells are owned by the
/// activator.
pub(crate) fn func_mortar_field_use(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) {
    let Some(SmallEnt::MortarField(field)) = state.small_ents.get(&ent).cloned() else {
        return;
    };
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let (mins, maxs, size) = (v.mins, v.maxs, v.size);
    let x = eng.random_float(mins[0], maxs[0]) as f32;
    let y = eng.random_float(mins[1], maxs[1]) as f32;
    let mut start = [x, y, maxs[2]];
    match field.control {
        1 => {
            if let Some(a) = activator.and_then(|a| eng.ent(a)) {
                start[0] = a.origin[0];
                start[1] = a.origin[1];
            }
        }
        2 => {
            if let Some(name) = &field.x_controller {
                if let Some(c) = eng.find_entity_by_string(None, EntField::TargetName, name) {
                    let yaw = eng.ent(c).map_or(0.0, |c| c.ideal_yaw);
                    start[0] = crate::plus(mins[0], f64::from(yaw) * f64::from(size[0]));
                }
            }
            if let Some(name) = &field.y_controller {
                if let Some(c) = eng.find_entity_by_string(None, EntField::TargetName, name) {
                    let yaw = eng.ent(c).map_or(0.0, |c| c.ideal_yaw);
                    start[1] = crate::plus(mins[1], f64::from(yaw) * f64::from(size[1]));
                }
            }
        }
        _ => {}
    }
    let pitch = eng.random_long(95, 124);
    eng.emit_sound(
        ent,
        CHAN_VOICE,
        "weapons/mortar.wav",
        VOL_NORM,
        ATTN_NONE,
        0,
        pitch,
    );
    let mut t: f32 = 2.5;
    for _ in 0..field.count {
        let mut spot = start;
        for c in &mut spot[..2] {
            *c = crate::plus(*c, eng.random_float(-field.spread, field.spread));
        }
        let end = [spot[0], spot[1], spot[2] - 4096.0];
        let tr = eng.trace_line(spot, end, IGNORE_MONSTERS, Some(ent));
        let Some(mortar) = mortar_create(state, eng, tr.end_pos, activator) else {
            return;
        };
        let now = eng.time();
        if let Some(v) = eng.ent_mut(mortar) {
            v.nextthink = now + t;
        }
        t = crate::plus(t, eng.random_float(0.2, 0.5));
    }
}

/// CBaseEntity::Create("monster_mortar"), as FieldUse makes one: at `origin`, with no angles, owned
/// by `owner`, then CMortar::Spawn. None with no free edict, where the original reads through a
/// null pointer.
fn mortar_create(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    origin: [f32; 3],
    owner: Option<u16>,
) -> Option<u16> {
    let e = eng.create_entity()?;
    if let Some(v) = eng.ent_mut(e) {
        v.classname = "monster_mortar".to_string();
        v.owner = owner;
        v.origin = origin;
        v.angles = [0.0; 3];
    }
    monster_mortar_spawn(state, eng, e, &[]);
    Some(e)
}

/// A shell has no think time of its own: FieldUse sets it.
pub(crate) fn monster_mortar_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    if let Some(v) = eng.ent_mut(ent) {
        v.movetype = MOVETYPE_NONE;
        v.solid = SOLID_NOT;
        v.dmg = 200.0;
        v.nextthink = 0.0;
    }
    let sprite = eng.precache_model(MORTAR_SPRITE) as u16;
    state.set_kind(ent, Kind::MonsterMortar);
    state.small_ents.insert(ent, SmallEnt::Mortar { sprite });
    true
}

/// The think of a monster_mortar: MortarExplode, then the grenade's Smoke3_C that Explode3 sets.
pub(crate) fn monster_mortar_think(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    if state.grenades.contains_key(&ent) {
        grenade::grenade_think(state, actors, eng, ent);
        return;
    }
    mortar_explode(state, actors, eng, ent);
}

/// A beam 1024 units up from the shell to every client, a trace 1024 above to 1024 below it,
/// then the explosion of an HE grenade, and a shake of 750 units at the end of the trace.
fn mortar_explode(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(&SmallEnt::Mortar { sprite }) = state.small_ents.get(&ent) else {
        return;
    };
    let Some(origin) = eng.ent(ent).map(|v| v.origin) else {
        return;
    };
    let mut body = vec![TE_BEAMPOINTS];
    for c in origin {
        body.extend(coord(c));
    }
    for c in [origin[0], origin[1], origin[2] + 1024.0] {
        body.extend(coord(c));
    }
    body.extend(sprite.to_le_bytes());
    body.extend([0, 0, 1, 40, 0, 255, 160, 100, 128, 0]);
    eng.message(MsgDest::Broadcast, SVC_TEMPENTITY, &body);

    let top = [origin[0], origin[1], origin[2] + 1024.0];
    let bottom = [origin[0], origin[1], origin[2] - 1024.0];
    let tr = eng.trace_line(top, bottom, 0, Some(ent));
    // The CGrenade fields of the shell: none is read but the think.
    state.grenades.insert(
        ent,
        Grenade {
            bounce_count: 0,
            usevent: 0,
            think: GrenadeThink::Tumble,
            light_smoke: false,
            smoke_detonate: [0.0; 3],
            smoke_puffs: 0,
            smoke_angle: 0,
            team: 0,
            c4: None,
        },
    );
    grenade::explode3(state, actors, eng, ent, &tr, DMG_BLAST | DMG_MORTAR);
    screen_shake(state, eng, tr.end_pos, 25.0, 150.0, 1.0, 750.0);
}

/// CRevertSaved's spawn, which is CPointEntity's. The keys are the fade's duration in
/// pev->dmg_take and its hold in pev->dmg_save, and the message and load delays.
pub(crate) fn player_loadsaved_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let deathmatch = state.map_start_deathmatch;
    let (mut message_time, mut load_time) = (0.0, 0.0);
    each_key(eng, ent, keys, |v, key, value| match key {
        "duration" => v.dmg_take = atof(value),
        "holdtime" => v.dmg_save = atof(value),
        "messagetime" => message_time = atof(value),
        "loadtime" => load_time = atof(value),
        _ => {}
    });
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    v.solid = SOLID_NOT;
    state.set_kind(ent, Kind::PlayerLoadSaved);
    state.small_ents.insert(
        ent,
        SmallEnt::LoadSaved {
            message_time,
            load_time,
            deathmatch,
            think: LoadSavedThink::None,
        },
    );
    true
}

/// Every client fades out to the render color and amount, and the message is due
/// m_messageTime on.
pub(crate) fn player_loadsaved_use(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(SmallEnt::LoadSaved {
        message_time,
        think,
        ..
    }) = state.small_ents.get_mut(&ent)
    else {
        return;
    };
    *think = LoadSavedThink::Message;
    let message_time = *message_time;
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let color = v.rendercolor.map(|c| c as i32 as u8);
    let body = crate::combat::flash::screen_fade_body(
        color,
        v.dmg_take,
        v.dmg_save,
        v.renderamt as i32,
        FFADE_OUT,
    );
    screen_fade_all(hooks, state, eng, body);
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = now + message_time;
    }
}

/// The message goes to every client; the load is m_loadTime - m_messageTime on, or now when
/// that is not past 0. LoadThink reloads the map only outside deathmatch.
pub(crate) fn player_loadsaved_think(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(SmallEnt::LoadSaved {
        message_time,
        load_time,
        deathmatch,
        think,
    }) = state.small_ents.get_mut(&ent)
    else {
        return;
    };
    let deathmatch = *deathmatch;
    match *think {
        LoadSavedThink::None => return,
        LoadSavedThink::Load => {}
        LoadSavedThink::Message => {
            let next = *load_time - *message_time;
            if next > 0.0 {
                *think = LoadSavedThink::Load;
            }
            let text = eng.ent(ent).map(|v| v.message.clone()).unwrap_or_default();
            show_message_all(hooks, state, eng, &text);
            if next > 0.0 {
                let now = eng.time();
                if let Some(v) = eng.ent_mut(ent) {
                    v.nextthink = now + next;
                }
                return;
            }
        }
    }
    if !deathmatch {
        eng.server_command("reload\n");
    }
}

/// An unseen world brush
/// trigger that thinks every 0.1 s.
pub(crate) fn func_grencatch_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let mut row = GrenCatch::default();
    each_key(eng, ent, keys, |_, key, value| match (key, value) {
        ("triggerongrenade", _) => row.trigger_on_grenade = value.to_string(),
        ("disableongrenade", _) => row.disable_on_grenade = value.to_string(),
        ("grenadetype", "smoke") => row.need = 1,
        ("grenadetype", "flash") => row.need = 2,
        _ => {}
    });
    let now = eng.time();
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    v.solid = SOLID_TRIGGER;
    v.flags |= FL_WORLDBRUSH;
    v.effects |= EF_NODRAW;
    let model = v.model.clone();
    eng.set_model(ent, &model);
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = now + 0.1;
    }
    state.set_kind(ent, Kind::FuncGrenCatch);
    state.small_ents.insert(ent, SmallEnt::GrenCatch(row));
    true
}

/// It reads its own model, a brush, for "flash", so a flash is caught only by a zone whose model
/// name has it.
pub(crate) fn func_grencatch_touch(state: &mut GameState, eng: &dyn EngineApi, ent: u16) {
    let flash = eng.ent(ent).is_some_and(|v| v.model.contains("flash"));
    if let Some(SmallEnt::GrenCatch(row)) = state.small_ents.get_mut(&ent) {
        if flash {
            row.flash_touched = true;
        }
    }
}

/// A smoke grenade at rest in the zone, by a 16 by 16 flat box, fires the targets and takes the
/// solid of the triggers to disable until it is gone. A caught flash fires them and removes the
/// zone. The box is set with SET_SIZE, which links it, and only mins and maxs are put back, so
/// each grenade keeps the box's absmin, absmax and size until it is linked again.
pub(crate) fn func_grencatch_think(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(SmallEnt::GrenCatch(row)) = state.small_ents.get_mut(&ent) else {
        return;
    };
    let last_frame = row.smoke_touching;
    row.smoke_touching = false;
    let mut touching = false;
    let (zone_min, zone_max) = eng
        .ent(ent)
        .map_or(([0.0; 3], [0.0; 3]), |v| (v.absmin, v.absmax));
    let mut found = None;
    while let Some(g) = eng.find_entity_by_string(found, EntField::ClassName, "grenade") {
        found = Some(g);
        let Some((mins, maxs)) = eng.ent(g).map(|v| (v.mins, v.maxs)) else {
            continue;
        };
        eng.set_size(g, [-8.0, -8.0, 0.0], [8.0, 8.0, 0.0]);
        if let Some(v) = eng.ent_mut(g) {
            let intersects =
                !(0..3).any(|i| zone_min[i] > v.absmax[i] || zone_max[i] < v.absmin[i]);
            if intersects && v.model.contains("smoke") && length_f64(v.velocity) == 0.0 {
                touching = true;
            }
            v.mins = mins;
            v.maxs = maxs;
        }
    }
    let Some(SmallEnt::GrenCatch(row)) = state.small_ents.get_mut(&ent) else {
        return;
    };
    row.smoke_touching = touching;
    let (need, flash_touched) = (row.need, row.flash_touched);
    let trigger_on = row.trigger_on_grenade.clone();
    let disable = row.disable_on_grenade.clone();
    if (need == 1 && touching && !last_frame) || (need == 2 && flash_touched) {
        fire_targets(
            state,
            actors,
            eng,
            &trigger_on,
            Some(ent),
            Some(ent),
            UseType::Toggle,
        );
        if need == 1 {
            let mut found = None;
            while let Some(t) = eng.find_entity_by_string(found, EntField::TargetName, &disable) {
                found = Some(t);
                if let Some(v) = eng.ent_mut(t) {
                    v.team = i32::from(v.solid);
                    v.solid = SOLID_NOT;
                }
            }
        } else if let Some(v) = eng.ent_mut(ent) {
            v.flags |= FL_KILLME;
        }
    }
    if last_frame && !touching {
        let mut found = None;
        while let Some(t) = eng.find_entity_by_string(found, EntField::TargetName, &disable) {
            found = Some(t);
            let Some(v) = eng.ent_mut(t) else {
                continue;
            };
            v.solid = v.team as u8;
            v.team = 0;
            let origin = v.origin;
            eng.set_origin(t, origin);
        }
    }
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = now + 0.1;
    }
}

/// Any key with "item" in it, after the three trigger keys, names one more item, up to 32. The
/// original ORs EF_NODRAW into pev->solid, so the solid is SOLID_TRIGGER | 128.
pub(crate) fn func_weaponcheck_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let mut row = WeaponCheck::default();
    each_key(eng, ent, keys, |v, key, value| match key {
        "trigger_items" => row.trigger_with_items = value.to_string(),
        "trigger_noitems" => row.trigger_no_items = value.to_string(),
        "trigger_noitems_delay" => v.speed = atof(value),
        key if key.contains("item") => {
            if row.items.len() < MAX_ITEM_COUNTS {
                row.items.push(value.to_string());
            }
        }
        "master" => row.master = Some(value.to_string()),
        "any_weapon" => row.any_weapon = atoi(value),
        _ => {}
    });
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    v.dmgtime = 0.0;
    v.solid = SOLID_TRIGGER | EF_NODRAW as u8;
    v.flags |= FL_WORLDBRUSH;
    let model = v.model.clone();
    eng.set_model(ent, &model);
    state.set_kind(ent, Kind::FuncWeaponCheck);
    state.small_ents.insert(ent, SmallEnt::WeaponCheck(row));
    true
}

/// For a player let through by the master, the loop reads sItemName[1] to sItemName[iItemCount]:
/// the first item is skipped and the last read is the unset string, which no item's classname is.
/// With any_weapon one held item ends the loop; without it a missing item fires trigger_noitems, at
/// most once per trigger_noitems_delay (once at all with a delay of 0), and the touch ends.
/// Otherwise trigger_items fires and the zone goes.
pub(crate) fn func_weaponcheck_touch(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    other: u16,
) {
    let Some(SmallEnt::WeaponCheck(row)) = state.small_ents.get(&ent).cloned() else {
        return;
    };
    if let Some(master) = &row.master {
        if !crate::toggle::master_triggered(state, actors.players, eng, master, Some(other)) {
            return;
        }
    }
    if !crate::questions::asked_player(actors.hooks, eng, other) {
        return;
    }
    let Some(player) = actors.players.get(&other) else {
        return;
    };
    let missing = (1..=row.items.len())
        .map(|i| row.items.get(i).map_or("", String::as_str))
        .map(|name| has_named_player_item(state, eng, player, name))
        .find(|&has| row.any_weapon != 0 && has || row.any_weapon == 0 && !has)
        .is_some_and(|has| !has);
    if missing {
        let now = eng.time();
        let Some(v) = eng.ent(ent) else {
            return;
        };
        if v.dmgtime < now && v.speed > -1.0 {
            fire_targets(
                state,
                actors,
                eng,
                &row.trigger_no_items,
                Some(other),
                Some(other),
                UseType::Toggle,
            );
            if let Some(v) = eng.ent_mut(ent) {
                v.dmgtime = v.speed + now;
                if v.speed == 0.0 {
                    v.speed = -1.0;
                }
            }
        }
        return;
    }
    fire_targets(
        state,
        actors,
        eng,
        &row.trigger_with_items,
        Some(other),
        Some(other),
        UseType::Toggle,
    );
    sub_remove(state, eng, ent);
}

/// Whether a weapon in any of the player's slot lists has the classname `name`.
fn has_named_player_item(
    state: &GameState,
    eng: &dyn EngineApi,
    player: &crate::player::Player,
    name: &str,
) -> bool {
    for head in player.items {
        let mut cur = head;
        while let Some(item) = cur {
            if eng.ent(item).is_some_and(|v| v.classname == name) {
                return true;
            }
            cur = state.weapons.get(item).and_then(|w| w.next);
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actors::Tables;
    use crate::consts::{FL_CLIENT, SOLID_BSP};
    use crate::double::Double;
    use crate::fire::use_entity;
    use crate::Game;
    use gs_engine::random::EngineRandom;
    use gs_hooks::surface::{CvarRef, GameDll};

    fn spawn(game: &mut Game, eng: &mut Double, ent: u16, keys: &[(&str, &str)]) -> bool {
        for (k, v) in keys {
            game.key_value(eng, ent, k, v);
        }
        game.spawn(eng, ent)
    }

    fn fire(
        game: &mut Game,
        eng: &mut Double,
        ent: u16,
        activator: Option<u16>,
        use_type: UseType,
    ) {
        use_entity(
            &mut game.state,
            &mut Tables::with_players(&[]).actors(),
            eng,
            ent,
            activator,
            None,
            use_type,
        );
    }

    /// A func_wall_toggle named `name` at `ent`: it is solid until a Use reaches it.
    fn marker(game: &mut Game, eng: &mut Double, ent: u16, name: &str) {
        assert!(spawn(
            game,
            eng,
            ent,
            &[
                ("classname", "func_wall_toggle"),
                ("model", "*9"),
                ("targetname", name)
            ],
        ));
    }

    fn reached(eng: &Double, ent: u16) -> bool {
        eng.ent(ent).expect("a marker").solid != SOLID_BSP
    }

    /// The sentence table of a map with the group NA of two sentences, loaded as worldspawn does.
    /// It draws two RANDOM_LONG(0, 1) for each of 2 * 4 swaps.
    fn sentences(game: &mut Game, eng: &mut Double, want: &mut EngineRandom) {
        eng.files.insert(
            "sound/sentences.txt".to_string(),
            b"NA0 a\nNA1 b\n".to_vec(),
        );
        crate::sentences::init(&mut game.state.sentences, eng);
        for _ in 0..16 {
            want.random_long(0, 1);
        }
    }

    /// Pins CSpeaker::Spawn, Precache and SpeakerThink: the first announcement 5 to 15 s on, a
    /// sentence of the group on CHAN_VOICE at a tenth of the health, the next 15 to 135 s on, and a
    /// second speaker held 5 to 10 s past the 5 s talk wait the first set. The two picks are the
    /// two sentences of the group.
    #[test]
    fn speakers_announce_from_a_group_and_wait_for_each_other() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        let mut want = EngineRandom::from_idum(-1);
        sentences(&mut game, &mut eng, &mut want);
        let keys = [
            ("classname", "speaker"),
            ("message", "NA"),
            ("health", "10"),
        ];
        assert!(spawn(&mut game, &mut eng, 9, &keys));
        assert!(spawn(&mut game, &mut eng, 10, &keys));
        assert_eq!(
            eng.ent(9).expect("a speaker").nextthink,
            want.random_float(5.0, 15.0) as f32
        );
        assert_eq!(
            eng.ent(10).expect("a speaker").nextthink,
            want.random_float(5.0, 15.0) as f32
        );
        assert_eq!(eng.ent(9).expect("a speaker").solid, SOLID_NOT);

        eng.set_time(20.0);
        game.think(&mut eng, 9);
        let s = &eng.sounds[0];
        assert_eq!(
            (s.0, s.1, s.3, s.4, s.5, s.6),
            (9, CHAN_VOICE, 1.0, 0.3, 0, 100)
        );
        let first = s.2.clone();
        assert!(first == "!0" || first == "!1", "{first}");
        assert_eq!(
            eng.ent(9).expect("a speaker").nextthink,
            crate::plus(20.0, want.random_float(15.0, 135.0))
        );

        eng.set_time(22.0);
        game.think(&mut eng, 10);
        assert_eq!(
            eng.sounds.len(),
            1,
            "the talk wait holds the second speaker"
        );
        assert_eq!(
            eng.ent(10).expect("a speaker").nextthink,
            crate::plus(25.0, want.random_float(5.0, 10.0))
        );

        eng.set_time(30.0);
        game.think(&mut eng, 9);
        assert_ne!(
            eng.sounds[1].2, first,
            "the LRU list gives the other sentence"
        );
    }

    /// Pins the `!` path of SpeakerThink, ToggleUse and the speaker with nothing to say.
    #[test]
    fn a_speaker_sentence_plays_once_and_use_switches_it() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        let mut want = EngineRandom::from_idum(-1);
        sentences(&mut game, &mut eng, &mut want);
        eng.set_time(2.0);
        assert!(spawn(
            &mut game,
            &mut eng,
            9,
            &[
                ("classname", "speaker"),
                ("message", "!NA1"),
                ("health", "5"),
                ("origin", "1 2 3"),
                ("spawnflags", "1"),
            ],
        ));
        let next = |eng: &Double| eng.ent(9).expect("a speaker").nextthink;
        assert_eq!(next(&eng), 0.0, "a silent start waits for a use");
        fire(&mut game, &mut eng, 9, None, UseType::Off);
        assert_eq!(next(&eng), 0.0);
        fire(&mut game, &mut eng, 9, None, UseType::On);
        assert_eq!(next(&eng), 2.1);
        eng.set_time(2.05);
        fire(&mut game, &mut eng, 9, None, UseType::On);
        assert_eq!(next(&eng), 2.1, "on while pending does nothing");
        fire(&mut game, &mut eng, 9, None, UseType::Toggle);
        assert_eq!(next(&eng), 0.0);
        fire(&mut game, &mut eng, 9, None, UseType::Toggle);
        assert!((next(&eng) - 2.15).abs() < 1e-6);

        game.think(&mut eng, 9);
        let a = &eng.ambient_sounds[0];
        assert_eq!(
            (a.0, a.1, a.2.as_str(), a.3, a.4, a.5, a.6),
            (9, [1.0, 2.0, 3.0], "!1", 0.5, 0.3, 0, 100)
        );
        assert_eq!(next(&eng), 0.0, "a sentence plays once");

        assert!(spawn(&mut game, &mut eng, 10, &[("classname", "speaker")]));
        assert!((eng.ent(10).expect("a speaker").nextthink - 2.15).abs() < 1e-6);
        game.think(&mut eng, 10);
        assert!(eng.removed.contains(&10), "SUB_Remove frees it");
        assert!(!game.state.small_ents.contains_key(&10));
    }

    /// Pins CFuncMortarField::FieldUse and CMortar::MortarExplode: the start, pitch, spread and
    /// delay draws in order, a shell on the ground under each spot, owned by the activator, and the
    /// beam then the flashbang explosion.
    #[test]
    fn a_mortar_field_drops_its_shells_and_each_explodes() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        let mut want = EngineRandom::from_idum(-1);
        eng.brush_bounds.insert(
            "*1".to_string(),
            ([-100.0, -50.0, 0.0], [100.0, 50.0, 500.0]),
        );
        eng.ent_mut(1).expect("a player").origin = [7.0, 8.0, 9.0];
        assert!(spawn(
            &mut game,
            &mut eng,
            9,
            &[
                ("classname", "func_mortar_field"),
                ("model", "*1"),
                ("m_iCount", "2"),
                ("m_flSpread", "50"),
                ("m_fControl", "1"),
            ],
        ));
        assert_ne!(eng.ent(9).expect("a field").effects & EF_NODRAW, 0);
        eng.set_time(4.0);
        fire(&mut game, &mut eng, 9, Some(1), UseType::Toggle);

        want.random_float(-100.0, 100.0);
        want.random_float(-50.0, 50.0);
        let pitch = want.random_long(95, 124);
        assert_eq!(
            eng.sounds[0],
            (
                9,
                CHAN_VOICE,
                "weapons/mortar.wav".into(),
                1.0,
                ATTN_NONE,
                0,
                pitch
            )
        );
        let mut t = 2.5_f32;
        for shell in [10, 11] {
            let dx = want.random_float(-50.0, 50.0);
            let dy = want.random_float(-50.0, 50.0);
            let v = eng.ent(shell).expect("a shell");
            assert_eq!(v.classname, "monster_mortar");
            assert_eq!(
                v.origin,
                [crate::plus(7.0, dx), crate::plus(8.0, dy), 500.0 - 4096.0]
            );
            assert_eq!(v.owner, Some(1));
            assert_eq!(v.dmg, 200.0);
            assert_eq!(v.nextthink, 4.0 + t);
            t = crate::plus(t, want.random_float(0.2, 0.5));
        }
        assert!(eng.ent(12).is_none_or(|v| v.classname.is_empty()));

        eng.sent.clear();
        eng.set_time(6.5);
        game.think(&mut eng, 10);
        let (dest, kind, body) = &eng.sent[0];
        assert_eq!(
            (*dest, *kind, body[0]),
            (MsgDest::Broadcast, SVC_TEMPENTITY, TE_BEAMPOINTS)
        );
        let sprite = eng
            .models
            .iter()
            .position(|m| m == MORTAR_SPRITE)
            .expect("precached");
        assert_eq!(body[13..15], (sprite as u16).to_le_bytes());
        assert_eq!(body[15..], [0, 0, 1, 40, 0, 255, 160, 100, 128, 0]);
        let v = eng.ent(10).expect("a shell");
        assert_ne!(v.effects & EF_NODRAW, 0, "CGrenade::Explode3 hides it");
        assert_eq!(v.owner, None);
        assert!((v.nextthink - 7.05).abs() < 1e-5, "Smoke3_C 0.55 s on");
    }

    /// Pins CRevertSaved::Use, MessageThink and LoadThink: a fade out of the render color to every
    /// client, the message m_messageTime on, the load m_loadTime - m_messageTime after that, and no
    /// reload under deathmatch.
    #[test]
    fn player_loadsaved_fades_shows_its_message_and_does_not_reload_in_deathmatch() {
        let mut game = Game::default();
        game.state.map_start_deathmatch = true;
        let mut eng = Double::new(16);
        eng.ent_mut(1).expect("a client").flags |= FL_CLIENT;
        assert!(spawn(
            &mut game,
            &mut eng,
            9,
            &[
                ("classname", "player_loadsaved"),
                ("duration", "2"),
                ("holdtime", "3"),
                ("messagetime", "1"),
                ("loadtime", "4"),
                ("message", "Mission failed"),
                ("rendercolor", "10 20 30"),
                ("renderamt", "200"),
            ],
        ));
        eng.set_time(5.0);
        game.think(&mut eng, 9);
        assert!(eng.sent.is_empty(), "no think before a use");
        fire(&mut game, &mut eng, 9, None, UseType::Toggle);
        let fade = crate::combat::flash::screen_fade_body([10, 20, 30], 2.0, 3.0, 200, FFADE_OUT);
        assert_eq!(
            eng.sent,
            [(MsgDest::One(1), game.state.screen_fade, fade.to_vec())]
        );
        assert_eq!(eng.ent(9).expect("the entity").nextthink, 6.0);

        eng.sent.clear();
        eng.set_time(6.0);
        game.think(&mut eng, 9);
        assert_eq!(eng.sent.len(), 1, "the message to the client");
        assert_eq!(eng.sent[0].0, MsgDest::One(1));
        assert_eq!(eng.ent(9).expect("the entity").nextthink, 9.0);
        eng.set_time(9.0);
        game.think(&mut eng, 9);
        assert!(eng.server_cmds.is_empty(), "deathmatch does not reload");
    }

    /// Pins CBaseGrenCatch::Think: a smoke grenade at rest in the zone fires its target once and
    /// saves and clears the solid of the triggers to disable, which come back when it is gone. The
    /// grenade's mins and maxs are put back, but not the size SET_SIZE gave it.
    #[test]
    fn a_grenade_catch_waits_for_a_smoke_grenade_at_rest() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        marker(&mut game, &mut eng, 12, "caught");
        marker(&mut game, &mut eng, 13, "door");
        assert!(spawn(
            &mut game,
            &mut eng,
            9,
            &[
                ("classname", "func_grencatch"),
                ("model", "*2"),
                ("grenadetype", "smoke"),
                ("triggerongrenade", "caught"),
                ("disableongrenade", "door"),
            ],
        ));
        assert_eq!(eng.ent(9).expect("the zone").solid, SOLID_TRIGGER);
        {
            let v = eng.ent_mut(9).expect("the zone");
            v.absmin = [0.0, 0.0, 0.0];
            v.absmax = [100.0, 100.0, 100.0];
        }
        {
            let v = eng.ent_mut(10).expect("a grenade");
            v.classname = "grenade".into();
            v.model = "models/w_smokegrenade.mdl".into();
            v.mins = [-1.0; 3];
            v.maxs = [1.0; 3];
            v.absmin = [40.0; 3];
            v.absmax = [42.0; 3];
            v.velocity = [4.9e-24, 0.0, 0.0];
        }
        game.think(&mut eng, 9);
        assert!(!reached(&eng, 12), "the smallest speed is not rest");
        eng.ent_mut(10).expect("a grenade").velocity = [0.0; 3];
        game.think(&mut eng, 9);
        assert!(reached(&eng, 12), "the target fires");
        let door = eng.ent(13).expect("the door");
        assert_eq!((door.solid, door.team), (SOLID_NOT, i32::from(SOLID_BSP)));
        let g = eng.ent(10).expect("a grenade");
        assert_eq!(
            (g.mins, g.maxs, g.size),
            ([-1.0; 3], [1.0; 3], [16.0, 16.0, 0.0])
        );

        game.think(&mut eng, 9);
        assert!(reached(&eng, 12), "it fires on the first frame only");

        let g = eng.ent_mut(10).expect("a grenade");
        g.absmin = [400.0; 3];
        g.absmax = [402.0; 3];
        game.think(&mut eng, 9);
        let door = eng.ent(13).expect("the door");
        assert_eq!((door.solid, door.team), (SOLID_BSP, 0));
    }

    /// Pins CFuncWeaponCheck::Touch with its loop over sItemName[1..=iItemCount]: the last name
    /// read is unset, so a check of every item always fires trigger_noitems, once with a delay of
    /// 0; with any_weapon it fires trigger_items and the zone goes.
    #[test]
    fn a_weapon_check_reads_past_its_items() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        eng.ent_mut(1).expect("a player").flags |= FL_CLIENT;
        eng.ent_mut(14).expect("an item").classname = "weapon_knife".into();
        eng.ent_mut(15).expect("an item").classname = "weapon_usp".into();
        let player = game.players.entry(1).or_default();
        player.items[0] = Some(14);
        player.items[1] = Some(15);
        marker(&mut game, &mut eng, 11, "yes");
        marker(&mut game, &mut eng, 12, "no");
        let check = |any: &'static str| {
            vec![
                ("classname", "func_weaponcheck"),
                ("model", "*3"),
                ("item1", "weapon_knife"),
                ("item2", "weapon_usp"),
                ("trigger_items", "yes"),
                ("trigger_noitems", "no"),
                ("any_weapon", any),
            ]
        };
        assert!(spawn(&mut game, &mut eng, 9, &check("0")));
        assert_eq!(eng.ent(9).expect("the zone").solid, SOLID_TRIGGER | 128);
        eng.set_time(3.0);
        game.touch(&mut eng, 9, 1);
        assert!(reached(&eng, 12) && !reached(&eng, 11));
        let v = eng.ent(9).expect("the zone");
        assert_eq!((v.dmgtime, v.speed), (3.0, -1.0));
        eng.set_time(10.0);
        game.touch(&mut eng, 9, 1);
        assert!(reached(&eng, 12), "a delay of 0 fires once");
        assert!(!eng.removed.contains(&9));

        assert!(spawn(&mut game, &mut eng, 10, &check("1")));
        game.touch(&mut eng, 10, 1);
        assert!(reached(&eng, 11));
        assert!(eng.removed.contains(&10));
        assert!(!game.state.small_ents.contains_key(&10));
    }

    /// Pins CRevertSaved::LoadThink: with `deathmatch` 0 as the map starts, the server reloads,
    /// whatever its number of slots.
    #[test]
    fn player_loadsaved_reloads_with_deathmatch_off() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        let keys = [("classname", "player_loadsaved")];
        assert!(spawn(&mut game, &mut eng, 9, &keys));
        fire(&mut game, &mut eng, 9, None, UseType::Toggle);
        eng.set_time(1.0);
        game.think(&mut eng, 9);
        assert_eq!(eng.server_cmds, ["reload\n"]);
    }

    /// CRevertSaved::LoadThink reads gpGlobals->deathmatch, which keeps the value of the map start
    /// whatever the cvar says later.
    #[test]
    fn player_loadsaved_goes_by_the_deathmatch_of_the_map_start() {
        let mut game = Game::default();
        game.state.map_start_deathmatch = true;
        let mut eng = Double::new(16);
        eng.cvar_set_float(CvarRef::Name("deathmatch"), 0.0);
        let keys = [("classname", "player_loadsaved")];
        assert!(spawn(&mut game, &mut eng, 9, &keys));
        fire(&mut game, &mut eng, 9, None, UseType::Toggle);
        eng.set_time(1.0);
        game.think(&mut eng, 9);
        assert!(eng.server_cmds.is_empty(), "deathmatch does not reload");
    }

    /// Pins the ALERTs of CSpeaker::Spawn and SpeakerThink with the one of SENTENCEG_PlayRndSz.
    #[test]
    fn a_speaker_tells_the_map_maker_what_is_wrong() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        let mut want = EngineRandom::from_idum(-1);
        sentences(&mut game, &mut eng, &mut want);
        assert!(spawn(
            &mut game,
            &mut eng,
            9,
            &[("classname", "speaker"), ("origin", "1 -2.5 3")],
        ));
        assert!(spawn(
            &mut game,
            &mut eng,
            10,
            &[("classname", "speaker"), ("message", "NONE")],
        ));
        eng.set_time(20.0);
        game.think(&mut eng, 10);
        assert_eq!(
            eng.alerts,
            [
                (
                    AlertType::Error,
                    "SPEAKER with no Level/Sentence! at: 1.000000, -2.500000, 3.000000\n"
                        .to_string()
                ),
                (
                    AlertType::Console,
                    "No such sentence group NONE\n".to_string()
                ),
                (
                    AlertType::Console,
                    "Level Design Error!\nSPEAKER has bad sentence group name: NONE\n".to_string()
                ),
            ]
        );
    }
}
