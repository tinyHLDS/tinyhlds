//! env_beam and env_lightning, a CLightning: a beam the client draws between two named entities or
//! points. A beam with a life is a strike: it is drawn at random between the entities of its names
//! each life (StrikeThink). A beam with no life is a server beam: it hurts what its trace hits
//! every tenth of a second while it is on (DamageThink), and Use switches it (ToggleUse).

use crate::questions;
use gs_proto::text::Text as _;
use std::sync::Arc;

use gs_hooks::surface::{AlertType, EngineApi, EntField, MsgDest, TraceResult};

use crate::actors::Actors;
use crate::combat::multidamage;
use crate::combat::trace_attack::{self, Hit};
use crate::consts::{EF_NODRAW, SOLID_NOT, SVC_TEMPENTITY};
use crate::decal::{self, coord, Decal};
use crate::entity::GameState;
use crate::entvars::{atof, atoi};
use crate::factory::Keys;
use crate::kind::{should_toggle, Kind, UseType};
use crate::pathtrack::{along, direction, unit, unrounded};
use crate::toggle::length_f64;
use crate::trigger::last_value;

/// SF_BEAM_* spawnflags.
pub(crate) const SF_BEAM_STARTON: i32 = 1 << 0;
const SF_BEAM_TOGGLE: i32 = 1 << 1;
const SF_BEAM_RANDOM: i32 = 1 << 2;
const SF_BEAM_RING: i32 = 1 << 3;
const SF_BEAM_SPARKSTART: i32 = 1 << 4;
const SF_BEAM_SPARKEND: i32 = 1 << 5;
pub(crate) const SF_BEAM_DECALS: i32 = 1 << 6;
const SF_BEAM_SHADEIN: i32 = 1 << 7;
const SF_BEAM_SHADEOUT: i32 = 1 << 8;
/// The beam types in the low bits of rendermode.
pub(crate) const BEAM_POINTS: i32 = 0;
const BEAM_ENTPOINT: i32 = 1;
const BEAM_ENTS: i32 = 2;
const BEAM_HOSE: i32 = 3;
/// The fade flags in the high bits of rendermode.
const BEAM_FSHADEIN: i32 = 0x40;
const BEAM_FSHADEOUT: i32 = 0x80;
/// TE_BEAMPOINTS, TE_BEAMENTPOINT, TE_BEAMENTS and TE_BEAMRING.
const TE_BEAMPOINTS: u8 = 0;
const TE_BEAMENTPOINT: u8 = 1;
const TE_BEAMENTS: u8 = 8;
const TE_BEAMRING: u8 = 24;
/// DECAL_BIGSHOT1 to DECAL_BIGSHOT5.
const BIG_SHOTS: [Decal; 5] = [
    Decal::BigShot1,
    Decal::BigShot2,
    Decal::BigShot3,
    Decal::BigShot4,
    Decal::BigShot5,
];
/// DMG_ENERGYBEAM.
pub(crate) const DMG_ENERGYBEAM: i32 = 1 << 10;
/// FL_CUSTOMENTITY.
pub(crate) const FL_CUSTOMENTITY: u32 = 1 << 29;
/// The trace flag dont_ignore_monsters, which is 0.
pub(crate) const DONT_IGNORE_MONSTERS: i32 = 0;
/// The trace flag ignore_monsters, which is 1.
const IGNORE_MONSTERS: i32 = 1;

/// What the beam's think does: nothing (its think is null), StrikeThink, or DamageThink.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BeamThink {
    Nothing,
    Strike,
    Damage,
}

/// What Use does to the beam: nothing (its use is null), ToggleUse, or StrikeUse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BeamUse {
    Nothing,
    Toggle,
    Strike,
}

/// The fields of a CLightning. An empty name is a null string.
#[derive(Clone, Debug)]
pub(crate) struct Lightning {
    /// pev->spawnflags, which never change.
    spawnflags: i32,
    /// m_active: whether the beam is on.
    active: bool,
    /// m_iszStartEntity and m_iszEndEntity: the targetnames of the ends.
    start_name: Arc<str>,
    end_name: Arc<str>,
    /// m_iszSpriteName, the beam's texture, and m_spriteTexture, its index.
    sprite_name: Arc<str>,
    sprite: u32,
    /// m_life: how long a strike lasts. A beam with no life is a server beam.
    life: f32,
    /// m_boltWidth, m_noiseAmplitude, m_speed and m_frameStart.
    bolt_width: i32,
    noise: i32,
    speed: i32,
    frame_start: i32,
    /// m_restrike: the wait after a strike's life (random with SF_BEAM_RANDOM).
    restrike: f32,
    /// m_radius: how far the random strikes reach.
    radius: f32,
    think: BeamThink,
    use_fn: BeamUse,
    /// Whether pev->targetname is not a null string. An empty key is not null.
    named: bool,
}

impl Lightning {
    /// CLightning::ServerSide: a beam with no life and no ring is a server beam.
    fn server_side(&self) -> bool {
        self.life == 0.0 && self.spawnflags & SF_BEAM_RING == 0
    }
}

/// The name a key gives, or the null string.
fn name_of(keys: &Keys, key: &str) -> Arc<str> {
    Arc::from(last_value(keys, key).unwrap_or(""))
}

/// The keys are read as the last value of each. The texture is the one model to precache: a map
/// beam has no owner and no aiment for CBeam::Precache. A beam with no texture is kept, and it
/// never runs: the original only sets its think to SUB_Remove with no nextthink. A server beam
/// (no life) with a damage hurts from its first tenth of a second, and with a targetname it is
/// on only with SF_BEAM_STARTON, and Use toggles it. A strike beam starts its strikes at once,
/// or when used.
pub(crate) fn env_beam_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let spawnflags = eng.ent(ent).map_or(0, |v| v.spawnflags);
    let texture = last_value(keys, "texture").unwrap_or("");
    let mut beam = Lightning {
        spawnflags,
        active: false,
        start_name: name_of(keys, "LightningStart"),
        end_name: name_of(keys, "LightningEnd"),
        sprite_name: Arc::from(texture),
        sprite: 0,
        life: keys_float(keys, "life"),
        bolt_width: keys_int(keys, "BoltWidth"),
        noise: keys_int(keys, "NoiseAmplitude"),
        speed: keys_int(keys, "TextureScroll"),
        frame_start: keys_int(keys, "framestart"),
        restrike: keys_float(keys, "StrikeTime"),
        radius: keys_float(keys, "Radius"),
        think: BeamThink::Nothing,
        use_fn: BeamUse::Nothing,
        named: last_value(keys, "targetname").is_some(),
    };
    state.set_kind(ent, Kind::EnvBeam);
    let dmg = keys_float(keys, "damage");
    if let Some(v) = eng.ent_mut(ent) {
        v.dmg = dmg;
    }
    if texture.is_empty() {
        state.lightnings.insert(ent, beam);
        return true;
    }

    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_NOT;
    }
    beam.sprite = eng.precache_model(texture);
    start(eng, ent, &mut beam, EF_NODRAW);
    state.lightnings.insert(ent, beam);
    true
}

/// The beam starts as it spawned, with no precache. A use that a strike beam without
/// SF_BEAM_TOGGLE lost comes back.
pub(crate) fn env_beam_restart(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(beam) = state.lightnings.get_mut(&ent) else {
        return;
    };
    if beam.sprite_name.is_empty() {
        return;
    }
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.solid = SOLID_NOT;
    let hidden = v.effects | EF_NODRAW;
    start(eng, ent, beam, hidden);
}

/// The second half of CLightning::Spawn and Restart: the think, the use and whether it is on.
/// `hidden` is the effects of a beam that starts off: Spawn sets EF_NODRAW alone, and Restart
/// adds it.
fn start(eng: &mut dyn EngineApi, ent: u16, beam: &mut Lightning, hidden: i32) {
    let now = eng.time();
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.dmgtime = now;
    let (dmg, targetname, spawnflags) = (v.dmg, beam.named, beam.spawnflags);

    if beam.server_side() {
        beam.think = BeamThink::Nothing;
        if dmg > 0.0 {
            beam.think = BeamThink::Damage;
            set_nextthink(eng, ent, now + 0.1);
        }
        if targetname {
            if spawnflags & SF_BEAM_STARTON == 0 {
                beam.active = false;
                if let Some(v) = eng.ent_mut(ent) {
                    v.effects = hidden;
                    v.nextthink = 0.0;
                }
            } else {
                beam.active = true;
            }
            beam.use_fn = BeamUse::Toggle;
        }
    } else {
        beam.active = false;
        if targetname {
            beam.use_fn = BeamUse::Strike;
        }
        if !targetname || spawnflags & SF_BEAM_STARTON != 0 {
            beam.think = BeamThink::Strike;
            set_nextthink(eng, ent, now + 1.0);
        }
    }
}

fn keys_float(keys: &Keys, key: &str) -> f32 {
    last_value(keys, key).map_or(0.0, atof)
}

fn keys_int(keys: &Keys, key: &str) -> i32 {
    last_value(keys, key).map_or(0, atoi)
}

fn set_nextthink(eng: &mut dyn EngineApi, ent: u16, when: f32) {
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = when;
    }
}

/// Only server beams are fixed up here, as original calls BeamUpdateVars only when ServerSide. This
/// runs once the map's entities exist, in edict order.
pub(crate) fn server_activate(state: &mut GameState, eng: &mut dyn EngineApi) {
    let beams: Vec<u16> = state
        .lightnings
        .iter()
        .filter(|(_, beam)| beam.server_side())
        .map(|(&ent, _)| ent)
        .collect();
    for ent in beams {
        beam_update_vars(state, eng, ent);
    }
}

/// The beam's start and end are the first entities with the names, and they
/// set the beam's type and its ends (the point of a point entity). A missing
/// name resolves to world index 0, which is not a point entity.
fn beam_update_vars(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(beam) = state.lightnings.get(&ent) else {
        return;
    };
    let start_name = beam.start_name.clone();
    let end_name = beam.end_name.clone();
    let sprite_name = beam.sprite_name.clone();
    let sprite = beam.sprite;
    let bolt_width = beam.bolt_width;
    let noise = beam.noise;
    let frame_start = beam.frame_start;
    let speed = beam.speed;
    let spawnflags = beam.spawnflags;

    let mut start = eng
        .find_entity_by_string(None, EntField::TargetName, &start_name)
        .unwrap_or(0);
    let mut end = eng
        .find_entity_by_string(None, EntField::TargetName, &end_name)
        .unwrap_or(0);
    let mut point_start = is_point_entity(eng, start);
    let mut point_end = is_point_entity(eng, end);

    if let Some(v) = eng.ent_mut(ent) {
        v.skin = 0;
        v.sequence = 0;
        v.rendermode = 0;
        v.flags |= FL_CUSTOMENTITY;
        v.model = sprite_name.to_string();
        v.modelindex = sprite as u16;
    }

    let mut beam_type = BEAM_ENTS;
    if point_start || point_end {
        // One point entity must be in the start.
        if !point_start {
            std::mem::swap(&mut start, &mut end);
            std::mem::swap(&mut point_start, &mut point_end);
        }
        beam_type = if point_end {
            BEAM_POINTS
        } else {
            BEAM_ENTPOINT
        };
    }

    set_type(eng, ent, beam_type);
    if beam_type == BEAM_POINTS || beam_type == BEAM_ENTPOINT || beam_type == BEAM_HOSE {
        let start_origin = origin_of(eng, start);
        set_start_pos(eng, ent, start_origin);
        if beam_type == BEAM_POINTS || beam_type == BEAM_HOSE {
            let end_origin = origin_of(eng, end);
            set_end_pos(eng, ent, end_origin);
        } else {
            set_end_entity(eng, ent, end);
        }
    } else {
        set_start_entity(eng, ent, start);
        set_end_entity(eng, ent, end);
    }
    relink_beam(eng, ent);

    if let Some(v) = eng.ent_mut(ent) {
        v.scale = bolt_width as f32;
        v.body = noise;
        v.frame = frame_start as f32;
        v.animtime = speed as f32;
    }
    if spawnflags & SF_BEAM_SHADEIN != 0 {
        set_flags(eng, ent, BEAM_FSHADEIN);
    } else if spawnflags & SF_BEAM_SHADEOUT != 0 {
        set_flags(eng, ent, BEAM_FSHADEOUT);
    }
}

/// A point entity has no model, or it is an info_target, an info_landmark or a
/// path_corner.
fn is_point_entity(eng: &dyn EngineApi, ent: u16) -> bool {
    let Some(v) = eng.ent(ent) else {
        return true;
    };
    if v.modelindex == 0 {
        return true;
    }
    matches!(
        v.classname.as_str(),
        "info_target" | "info_landmark" | "path_corner"
    )
}

fn origin_of(eng: &dyn EngineApi, ent: u16) -> [f32; 3] {
    eng.ent(ent).map_or([0.0; 3], |v| v.origin)
}

/// CBeam::SetType.
pub(crate) fn set_type(eng: &mut dyn EngineApi, ent: u16, beam_type: i32) {
    if let Some(v) = eng.ent_mut(ent) {
        v.rendermode = (v.rendermode & 0xF0) | (beam_type & 0x0F);
    }
}

/// CBeam::SetFlags.
fn set_flags(eng: &mut dyn EngineApi, ent: u16, flags: i32) {
    if let Some(v) = eng.ent_mut(ent) {
        v.rendermode = (v.rendermode & 0x0F) | (flags & 0xF0);
    }
}

/// CBeam::SetStartPos and SetEndPos: the origin is the start and the angles are the end of a beam
/// to a point.
pub(crate) fn set_start_pos(eng: &mut dyn EngineApi, ent: u16, pos: [f32; 3]) {
    if let Some(v) = eng.ent_mut(ent) {
        v.origin = pos;
    }
}

pub(crate) fn set_end_pos(eng: &mut dyn EngineApi, ent: u16, pos: [f32; 3]) {
    if let Some(v) = eng.ent_mut(ent) {
        v.angles = pos;
    }
}

/// The index is kept in the sequence and the owner.
fn set_start_entity(eng: &mut dyn EngineApi, ent: u16, index: u16) {
    if let Some(v) = eng.ent_mut(ent) {
        v.sequence = (i32::from(index) & 0x0FFF) | ((v.sequence & 0xF000) << 12);
        v.owner = Some(index);
    }
}

/// The index is kept in the skin and the aiment.
fn set_end_entity(eng: &mut dyn EngineApi, ent: u16, index: u16) {
    if let Some(v) = eng.ent_mut(ent) {
        v.skin = (i32::from(index) & 0x0FFF) | ((v.skin & 0xF000) << 12);
        v.aiment = Some(index);
    }
}

/// The origin of the start entity for an entity beam, else the origin of the beam.
pub(crate) fn start_pos(eng: &dyn EngineApi, ent: u16) -> [f32; 3] {
    let Some(v) = eng.ent(ent) else {
        return [0.0; 3];
    };
    if v.rendermode & 0x0F == BEAM_ENTS {
        let index = (v.sequence & 0x0FFF) as u16;
        return origin_of(eng, index);
    }
    v.origin
}

/// The angles of a beam to a point, or the origin of the end entity, which
/// is the angles when there is none.
pub(crate) fn end_pos(eng: &dyn EngineApi, ent: u16) -> [f32; 3] {
    let Some(v) = eng.ent(ent) else {
        return [0.0; 3];
    };
    let kind = v.rendermode & 0x0F;
    if kind == BEAM_POINTS || kind == BEAM_HOSE {
        return v.angles;
    }
    match eng.ent((v.skin & 0x0FFF) as u16) {
        Some(end) => end.origin,
        None => v.angles,
    }
}

/// The box of the beam spans its two ends, relative to its origin.
pub(crate) fn relink_beam(eng: &mut dyn EngineApi, ent: u16) {
    let start = start_pos(eng, ent);
    let end = end_pos(eng, ent);
    let Some(origin) = eng.ent(ent).map(|v| v.origin) else {
        return;
    };
    let mut min = [0.0_f32; 3];
    let mut max = [0.0_f32; 3];
    for i in 0..3 {
        min[i] = start[i].min(end[i]) - origin[i];
        max[i] = start[i].max(end[i]) - origin[i];
    }
    eng.set_size(ent, min, max);
    eng.set_origin(ent, origin);
}

/// A beam between two points: the type, the two ends, no attachments (SetStartAttachment and
/// SetEndAttachment of 0), then RelinkBeam.
pub(crate) fn points_init(eng: &mut dyn EngineApi, ent: u16, start: [f32; 3], end: [f32; 3]) {
    set_type(eng, ent, BEAM_POINTS);
    set_start_pos(eng, ent, start);
    set_end_pos(eng, ent, end);
    if let Some(v) = eng.ent_mut(ent) {
        v.sequence &= 0x0FFF;
        v.skin &= 0x0FFF;
    }
    relink_beam(eng, ent);
}

/// A new `beam` entity: a custom entity of the sprite, white,
/// at full brightness, with no noise, frame or scroll, `width` wide, and skin, sequence and
/// rendermode 0.
pub(crate) fn beam_create(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    sprite: &str,
    width: i32,
) -> Option<u16> {
    let e = eng.create_entity()?;
    let index = eng.precache_model(sprite);
    let v = eng.ent_mut(e)?;
    v.classname = "beam".to_string();
    v.flags |= FL_CUSTOMENTITY;
    v.rendercolor = [255.0; 3];
    v.renderamt = 255.0;
    v.body = 0;
    v.frame = 0.0;
    v.animtime = 0.0;
    v.model = sprite.to_string();
    v.modelindex = index as u16;
    v.scale = width as f32;
    v.skin = 0;
    v.sequence = 0;
    v.rendermode = 0;
    state.set_kind(e, Kind::Beam);
    Some(e)
}

/// A map `beam` is not solid. Precache sets its ends from its owner and aiment, which a map
/// entity has not.
pub(crate) fn beam_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_NOT;
    }
    state.set_kind(ent, Kind::Beam);
    true
}

/// A uniform pick among the entities with the name, drawn by reservoir sampling, as original draws
/// one RANDOM_LONG for each match.
pub(crate) fn random_targetname(eng: &mut dyn EngineApi, name: &str) -> Option<u16> {
    let mut total = 0;
    let mut chosen = None;
    let mut last = None;
    while let Some(found) = eng.find_entity_by_string(last, EntField::TargetName, name) {
        last = Some(found);
        total += 1;
        if eng.random_long(0, total - 1) < 1 {
            chosen = Some(found);
        }
    }
    chosen
}

/// A UTIL_Sparks at each end the spawnflags name.
pub(crate) fn do_sparks(spawnflags: i32, eng: &mut dyn EngineApi, start: [f32; 3], end: [f32; 3]) {
    if spawnflags & (SF_BEAM_SPARKSTART | SF_BEAM_SPARKEND) == 0 {
        return;
    }
    if spawnflags & SF_BEAM_SPARKSTART != 0 {
        crate::combat::blood::sparks(eng, start);
    }
    if spawnflags & SF_BEAM_SPARKEND != 0 {
        crate::combat::blood::sparks(eng, end);
    }
}

/// The fields of a beam message after its ends (TE_BEAM*): the sprite, the frame,
/// the frame rate, the life in tenths of a second, the width, the noise, the
/// colour, the brightness and the speed.
fn push_beam_tail(body: &mut Vec<u8>, eng: &dyn EngineApi, ent: u16, beam: &Lightning) {
    let (framerate, color, amount) = eng.ent(ent).map_or((0, [0.0; 3], 0.0), |v| {
        (v.framerate as i32, v.rendercolor, v.renderamt)
    });
    body.extend((beam.sprite as i16).to_le_bytes());
    body.push(beam.frame_start as u8);
    body.push(framerate as u8);
    body.push((beam.life * 10.0) as i32 as u8);
    body.push(beam.bolt_width as u8);
    body.push(beam.noise as u8);
    body.push(color[0] as i32 as u8);
    body.push(color[1] as i32 as u8);
    body.push(color[2] as i32 as u8);
    body.push(amount as i32 as u8);
    body.push(beam.speed as u8);
}

/// On: sparks at its ends, and it hurts from now if it hurts. Off: no draw and no think.
fn toggle_use(eng: &mut dyn EngineApi, ent: u16, beam: &mut Lightning, use_type: UseType) {
    if !should_toggle(use_type, beam.active) {
        return;
    }
    if beam.active {
        beam.active = false;
        if let Some(v) = eng.ent_mut(ent) {
            v.effects |= EF_NODRAW;
            v.nextthink = 0.0;
        }
    } else {
        beam.active = true;
        if let Some(v) = eng.ent_mut(ent) {
            v.effects &= !EF_NODRAW;
        }
        let (start, end) = (start_pos(eng, ent), end_pos(eng, ent));
        do_sparks(beam.spawnflags, eng, start, end);
        let now = eng.time();
        if let Some(v) = eng.ent_mut(ent).filter(|v| v.dmg > 0.0) {
            v.nextthink = now;
            v.dmgtime = now;
        }
    }
}

/// On: the strikes start in 0.1 s. Off: the strikes stop. A beam that is not a
/// toggle loses its use.
fn strike_use(eng: &mut dyn EngineApi, ent: u16, beam: &mut Lightning, use_type: UseType) {
    if !should_toggle(use_type, beam.active) {
        return;
    }
    if beam.active {
        beam.active = false;
        beam.think = BeamThink::Nothing;
    } else {
        beam.think = BeamThink::Strike;
        let now = eng.time();
        set_nextthink(eng, ent, now + 0.1);
    }
    if beam.spawnflags & SF_BEAM_TOGGLE == 0 {
        beam.use_fn = BeamUse::Nothing;
    }
}

/// The use of a beam, from its use function (fire.rs dispatches here).
pub(crate) fn beam_use(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    use_type: UseType,
) {
    let Some(mut beam) = state.lightnings.remove(&ent) else {
        return;
    };
    match beam.use_fn {
        BeamUse::Nothing => {}
        BeamUse::Toggle => toggle_use(eng, ent, &mut beam, use_type),
        BeamUse::Strike => strike_use(eng, ent, &mut beam, use_type),
    }
    state.lightnings.insert(ent, beam);
}

/// The think of a beam, from its think function (lib.rs dispatches here).
pub(crate) fn beam_think(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(mut beam) = state.lightnings.remove(&ent) else {
        return;
    };
    match beam.think {
        BeamThink::Nothing => {}
        BeamThink::Strike => strike_think(state, actors, eng, ent, &mut beam),
        BeamThink::Damage => damage_think(state, actors, eng, ent),
    }
    state.lightnings.insert(ent, beam);
}

/// The next strike is due after the life and the restrike wait. A strike is
/// between the two named entities, or a random strike from a single one, or from
/// nothing at all when neither is named. It is drawn to the client, and it hurts
/// what is in its line at once when the beam hurts.
fn strike_think(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    beam: &mut Lightning,
) {
    if beam.life != 0.0 {
        let now = eng.time();
        let next = if beam.spawnflags & SF_BEAM_RANDOM != 0 {
            // The sum is stored over the call, so it is rounded twice.
            crate::plus(now + beam.life, eng.random_float(0.0, beam.restrike))
        } else {
            (f64::from(now) + f64::from(beam.life) + f64::from(beam.restrike)) as f32
        };
        set_nextthink(eng, ent, next);
    }
    beam.active = true;

    if beam.end_name.is_empty() {
        if beam.start_name.is_empty() {
            random_area(eng, ent, beam);
        } else if let Some(start) = random_targetname(eng, &beam.start_name) {
            let origin = origin_of(eng, start);
            random_point(eng, ent, beam, origin);
        } else {
            let line = format!("env_beam: unknown entity \"{}\"\n", beam.start_name);
            eng.alert_message(AlertType::Console, &line.raw());
        }
        return;
    }

    let start = random_targetname(eng, &beam.start_name);
    let end = random_targetname(eng, &beam.end_name);
    let (Some(mut start), Some(mut end)) = (start, end) else {
        return;
    };
    let mut point_start = is_point_entity(eng, start);
    let mut point_end = is_point_entity(eng, end);
    let ring = beam.spawnflags & SF_BEAM_RING != 0;

    let mut body = if point_start || point_end {
        // A ring to a point does not work, so nothing is drawn.
        if ring {
            return;
        }
        // One point entity must be the end.
        if !point_end {
            std::mem::swap(&mut start, &mut end);
            std::mem::swap(&mut point_start, &mut point_end);
        }
        let mut body = Vec::new();
        if !point_start {
            body.push(TE_BEAMENTPOINT);
            body.extend(start.to_le_bytes());
            push_coords(&mut body, origin_of(eng, end));
        } else {
            body.push(TE_BEAMPOINTS);
            push_coords(&mut body, origin_of(eng, start));
            push_coords(&mut body, origin_of(eng, end));
        }
        body
    } else {
        let mut body = vec![if ring { TE_BEAMRING } else { TE_BEAMENTS }];
        body.extend(start.to_le_bytes());
        body.extend(end.to_le_bytes());
        body
    };
    push_beam_tail(&mut body, eng, ent, beam);
    eng.message(MsgDest::Broadcast, SVC_TEMPENTITY, &body);

    let (start_origin, end_origin) = (origin_of(eng, start), origin_of(eng, end));
    do_sparks(beam.spawnflags, eng, start_origin, end_origin);
    if eng.ent(ent).is_some_and(|v| v.dmg > 0.0) {
        let tr = eng.trace_line(start_origin, end_origin, DONT_IGNORE_MONSTERS, None);
        // BeamDamageInstant: the beam last hurt a second ago.
        let now = eng.time();
        if let Some(v) = eng.ent_mut(ent) {
            v.dmgtime = now - 1.0;
        }
        beam_damage(state, actors, eng, ent, &tr);
    }
}

fn push_coords(body: &mut Vec<u8>, pos: [f32; 3]) {
    for c in pos {
        body.extend(coord(c));
    }
}

/// The beam passes its time-scaled damage to the hit entity's TraceAttack, then
/// applies the resulting multi-damage. The world takes no damage. With SF_BEAM_DECALS the
/// world or a brush that was hit gets one of the five big bullet holes.
pub(crate) fn beam_damage(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    tr: &TraceResult,
) {
    relink_beam(eng, ent);
    let Some((spawnflags, dmg, dmgtime)) = eng
        .ent(ent)
        .map(|v| (v.spawnflags, f64::from(v.dmg), f64::from(v.dmgtime)))
    else {
        return;
    };
    if tr.fraction != 1.0 {
        let victim = tr.hit;
        if victim != 0 {
            let damage = (dmg * (f64::from(eng.time()) - dmgtime)) as f32;
            let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
            multidamage::clear(state, eng, actors.hooks);
            trace_attack::trace_attack(
                state,
                actors,
                eng,
                victim,
                &Hit {
                    attacker: ent,
                    damage,
                    dir: unit(unrounded(tr.end_pos, origin)),
                    tr,
                    bits: DMG_ENERGYBEAM,
                },
            );
            multidamage::apply(state, actors, eng, ent, ent);
        }
        if spawnflags & SF_BEAM_DECALS != 0 && questions::bsp_model(actors.hooks, eng, victim) {
            let hole = BIG_SHOTS[eng.random_long(0, 4) as usize];
            decal::decal_trace(actors.hooks, state, eng, tr, hole);
        }
    }
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.dmgtime = now;
    }
}

/// The beam is traced every tenth of a second and it hurts what it hits.
fn damage_think(state: &mut GameState, actors: &mut Actors<'_>, eng: &mut dyn EngineApi, ent: u16) {
    let now = eng.time();
    set_nextthink(eng, ent, now + 0.1);
    let (start, end) = (start_pos(eng, ent), end_pos(eng, ent));
    let tr = eng.trace_line(start, end, DONT_IGNORE_MONSTERS, None);
    beam_damage(state, actors, eng, ent, &tr);
}

/// A TE_BEAMPOINTS from `src` to `dest` to every client, and sparks at its ends.
fn zap(eng: &mut dyn EngineApi, ent: u16, beam: &Lightning, src: [f32; 3], dest: [f32; 3]) {
    let mut body = vec![TE_BEAMPOINTS];
    push_coords(&mut body, src);
    push_coords(&mut body, dest);
    push_beam_tail(&mut body, eng, ent, beam);
    eng.message(MsgDest::Broadcast, SVC_TEMPENTITY, &body);
    do_sparks(beam.spawnflags, eng, src, dest);
}

/// A random direction in the cube of -1 to 1 on each axis, drawn z, then y, then x. The first
/// two are stored in floats over the next call; x stays on the x87 stack.
pub(crate) fn random_dir(eng: &mut dyn EngineApi) -> [f64; 3] {
    // `Vector(RANDOM_FLOAT, RANDOM_FLOAT, RANDOM_FLOAT)`: the i386 GCC build evaluates the
    // arguments right to left, so z is drawn first. The original game spells the same order out to
    // match the original demos.
    let z = eng.random_float(-1.0, 1.0) as f32;
    let y = eng.random_float(-1.0, 1.0) as f32;
    let x = eng.random_float(-1.0, 1.0);
    [x, f64::from(y), f64::from(z)]
}

/// Whether the ends are closer than a tenth of the radius. Nothing here is rounded.
fn too_short(a: [f32; 3], b: [f32; 3], radius: f32) -> bool {
    length_f64(unrounded(a, b)) < f64::from(radius) * f64::from(0.1_f32)
}

/// Ten tries from the beam's origin: a ray that hits, and a second ray that
/// hits, away from the first, with the ends at least a tenth of the radius apart
/// and clear of each other, then a zap between them.
fn random_area(eng: &mut dyn EngineApi, ent: u16, beam: &Lightning) {
    let origin = origin_of(eng, ent);
    for _ in 0..10 {
        // This direction is stored, and the second one is not.
        let dir1 = direction(random_dir(eng)).map(|c| f64::from(c as f32));
        let tr1 = eng.trace_line(
            origin,
            along(origin, dir1, beam.radius.into()),
            IGNORE_MONSTERS,
            Some(ent),
        );
        if tr1.fraction == 1.0 {
            continue;
        }

        let dir2 = loop {
            let candidate = random_dir(eng);
            let [x, y, z] = [0, 1, 2].map(|i| dir1[i] * candidate[i]);
            if x + y + z <= 0.0 {
                break direction(candidate);
            }
        };
        let tr2 = eng.trace_line(
            origin,
            along(origin, dir2, beam.radius.into()),
            IGNORE_MONSTERS,
            Some(ent),
        );
        if tr2.fraction == 1.0 {
            continue;
        }
        if too_short(tr1.end_pos, tr2.end_pos, beam.radius) {
            continue;
        }
        let across = eng.trace_line(tr1.end_pos, tr2.end_pos, IGNORE_MONSTERS, Some(ent));
        if across.fraction != 1.0 {
            continue;
        }

        zap(eng, ent, beam, tr1.end_pos, tr2.end_pos);
        break;
    }
}

/// Ten tries of a ray from `src` that hits and is at least a tenth of the radius
/// long, then a zap from `src` to where it hit.
fn random_point(eng: &mut dyn EngineApi, ent: u16, beam: &Lightning, src: [f32; 3]) {
    for _ in 0..10 {
        let dir = direction(random_dir(eng));
        let tr = eng.trace_line(
            src,
            along(src, dir, beam.radius.into()),
            IGNORE_MONSTERS,
            Some(ent),
        );
        if too_short(tr.end_pos, src, beam.radius) {
            continue;
        }
        if tr.fraction == 1.0 {
            continue;
        }
        zap(eng, ent, beam, src, tr.end_pos);
        break;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::{Double, TraceBlock};
    use crate::Game;
    use gs_hooks::surface::GameDll;

    const SPRITE: &str = "sprites/lgtning.spr";

    fn spawn(game: &mut Game, eng: &mut Double, ent: u16, keys: &[(&str, &str)]) -> bool {
        for (k, v) in keys {
            game.key_value(eng, ent, k, v);
        }
        game.spawn(eng, ent)
    }

    /// Gives `ent` the name `name` and the origin `origin`, as a point entity.
    fn point(eng: &mut Double, ent: u16, name: &str, origin: [f32; 3]) {
        let v = eng.ent_mut(ent).expect("an edict");
        v.classname = "info_target".into();
        v.targetname = name.into();
        v.origin = origin;
    }

    /// Gives `ent` the name `name` and the origin `origin`, as a brush entity.
    fn brush(eng: &mut Double, ent: u16, name: &str, origin: [f32; 3]) {
        let v = eng.ent_mut(ent).expect("an edict");
        v.classname = "func_wall".into();
        v.modelindex = 7;
        v.targetname = name.into();
        v.origin = origin;
    }

    fn temp_ents(eng: &Double) -> Vec<Vec<u8>> {
        eng.sent
            .iter()
            .filter(|(_, t, _)| *t == SVC_TEMPENTITY)
            .map(|(_, _, body)| body.clone())
            .collect()
    }

    /// A beam with no texture is kept and does nothing: its think never runs.
    #[test]
    fn a_beam_with_no_texture_is_kept_and_never_draws() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        assert!(spawn(
            &mut game,
            &mut eng,
            1,
            &[("classname", "env_beam"), ("life", "1")]
        ));
        eng.set_time(5.0);
        game.think(&mut eng, 1);
        assert!(eng.sent.is_empty());
    }

    /// A strike with a life is drawn between its two named points as a
    /// TE_BEAMPOINTS, and it is due again after its life.
    #[test]
    fn a_strike_between_two_points_is_drawn_and_rearms_after_its_life() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        point(&mut eng, 2, "a", [0.0, 0.0, 0.0]);
        point(&mut eng, 3, "b", [100.0, 0.0, 0.0]);
        let keys = [
            ("classname", "env_beam"),
            ("texture", SPRITE),
            ("LightningStart", "a"),
            ("LightningEnd", "b"),
            ("life", "1"),
        ];
        assert!(spawn(&mut game, &mut eng, 1, &keys));
        eng.set_time(1.0);
        game.think(&mut eng, 1);

        let beams = temp_ents(&eng);
        let body = beams.last().expect("a beam is drawn");
        assert_eq!(body[0], TE_BEAMPOINTS);
        assert_eq!(&body[1..3], &coord(0.0));
        assert_eq!(&body[7..9], &coord(100.0));
        assert_eq!(eng.ent(1).expect("an edict").nextthink, 2.0);
    }

    /// A strike from a brush to a point is a TE_BEAMENTPOINT from the brush's index.
    #[test]
    fn a_strike_from_a_brush_to_a_point_is_a_beamentpoint_from_the_brush() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        point(&mut eng, 2, "a", [0.0, 0.0, 0.0]);
        brush(&mut eng, 3, "b", [50.0, 0.0, 0.0]);
        let keys = [
            ("classname", "env_beam"),
            ("texture", SPRITE),
            ("LightningStart", "b"),
            ("LightningEnd", "a"),
            ("life", "1"),
        ];
        spawn(&mut game, &mut eng, 1, &keys);
        eng.set_time(1.0);
        game.think(&mut eng, 1);

        let beams = temp_ents(&eng);
        let body = beams.last().expect("a beam is drawn");
        assert_eq!(body[0], TE_BEAMENTPOINT);
        assert_eq!(&body[1..3], &3u16.to_le_bytes());
        assert_eq!(&body[3..5], &coord(0.0));
    }

    /// A server beam (no life) takes its ends from the named entities when the
    /// map is activated: its origin is the point, and its skin holds the brush.
    #[test]
    fn an_activated_server_beam_takes_its_ends_from_the_named_entities() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        point(&mut eng, 2, "a", [10.0, 20.0, 30.0]);
        brush(&mut eng, 3, "b", [50.0, 0.0, 0.0]);
        let keys = [
            ("classname", "env_beam"),
            ("texture", SPRITE),
            ("targetname", "beam"),
            ("LightningStart", "a"),
            ("LightningEnd", "b"),
        ];
        spawn(&mut game, &mut eng, 1, &keys);
        game.game_init(&mut eng);
        game.server_activate(&mut eng, 8);

        let beam = eng.ent(1).expect("an edict");
        assert_eq!(beam.origin, [10.0, 20.0, 30.0]);
        assert_eq!(
            beam.rendermode & 0x0F,
            BEAM_ENTPOINT,
            "a beam from a point to a brush"
        );
        assert_eq!(beam.skin & 0x0FFF, 3);
        assert_eq!(beam.flags & FL_CUSTOMENTITY, FL_CUSTOMENTITY);
    }

    /// Missing server-beam ends resolve to world (edict 0), which has a model and is therefore sent
    /// as BEAM_ENTS.
    #[test]
    fn an_activated_server_beam_uses_world_for_missing_ends() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        eng.ent_mut(0).expect("world").modelindex = 1;
        let keys = [
            ("classname", "env_beam"),
            ("texture", SPRITE),
            ("LightningStart", "missing-start"),
            ("LightningEnd", "missing-end"),
        ];
        spawn(&mut game, &mut eng, 1, &keys);
        game.game_init(&mut eng);
        game.server_activate(&mut eng, 8);

        let beam = eng.ent(1).expect("an edict");
        assert_eq!(beam.rendermode & 0x0F, BEAM_ENTS);
        assert_eq!(beam.sequence & 0x0FFF, 0);
        assert_eq!(beam.skin & 0x0FFF, 0);
        assert_eq!(beam.flags & FL_CUSTOMENTITY, FL_CUSTOMENTITY);
    }

    /// A server beam with a targetname is off until used: each Use toggles it,
    /// and its draw follows (EF_NODRAW).
    #[test]
    fn a_server_beam_is_toggled_by_use() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        let keys = [
            ("classname", "env_beam"),
            ("texture", SPRITE),
            ("targetname", "beam"),
        ];
        spawn(&mut game, &mut eng, 1, &keys);
        assert_eq!(eng.ent(1).expect("an edict").effects & EF_NODRAW, EF_NODRAW);

        crate::fire::use_entity(
            &mut game.state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            1,
            None,
            Some(1),
            UseType::Toggle,
        );
        assert_eq!(eng.ent(1).expect("an edict").effects & EF_NODRAW, 0);

        crate::fire::use_entity(
            &mut game.state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            1,
            None,
            Some(1),
            UseType::Toggle,
        );
        assert_eq!(eng.ent(1).expect("an edict").effects & EF_NODRAW, EF_NODRAW);
    }

    /// A damaging server beam hurts what its trace hits for the time since it
    /// last hurt: at 0.1 s with a damage of 10, that is 1.
    #[test]
    fn a_damaging_server_beam_hurts_what_it_hits_each_tenth_of_a_second() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        point(&mut eng, 2, "a", [0.0, 0.0, 0.0]);
        point(&mut eng, 3, "b", [100.0, 0.0, 0.0]);
        eng.trace_blocks.push(TraceBlock {
            end: Some([100.0, 0.0, 0.0]),
            hit: 4,
            fraction: 0.5,
            ..TraceBlock::default()
        });
        crate::actors::living(&mut eng, 4);
        game.players.insert(4, crate::player::Player::default());
        let keys = [
            ("classname", "env_beam"),
            ("texture", SPRITE),
            ("targetname", "beam"),
            ("LightningStart", "a"),
            ("LightningEnd", "b"),
            ("damage", "10"),
        ];
        spawn(&mut game, &mut eng, 1, &keys);
        game.game_init(&mut eng);
        game.server_activate(&mut eng, 8);
        eng.set_time(0.1);
        game.think(&mut eng, 1);

        let health = eng.ent(4).expect("the hit").health;
        assert!((health - 99.0).abs() < 1e-4, "health {health}");
        assert!((eng.ent(1).expect("an edict").nextthink - 0.2).abs() < 1e-4);
    }

    /// A strike from a LightningStart no entity has is not drawn, and the console names it.
    #[test]
    fn a_strike_from_an_unknown_entity_is_named_on_the_console() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        let keys = [
            ("classname", "env_lightning"),
            ("texture", SPRITE),
            ("LightningStart", "nobody"),
            ("life", "1"),
            ("Radius", "100"),
        ];
        spawn(&mut game, &mut eng, 1, &keys);
        eng.alerts.clear();
        game.think(&mut eng, 1);
        assert!(temp_ents(&eng).is_empty());
        assert_eq!(
            eng.alerts,
            [(
                AlertType::Console,
                "env_beam: unknown entity \"nobody\"\n".to_string()
            )]
        );
    }

    /// An empty targetname key is not a null string, so a beam that hurts starts off with it.
    #[test]
    fn a_server_beam_with_an_empty_targetname_starts_off() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        let keys = [
            ("classname", "env_beam"),
            ("targetname", ""),
            ("texture", SPRITE),
            ("LightningStart", "a"),
            ("LightningEnd", "b"),
        ];
        spawn(&mut game, &mut eng, 1, &keys);
        assert_eq!(eng.ent(1).expect("an edict").effects & EF_NODRAW, EF_NODRAW);
    }
}
