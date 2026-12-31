//! The two sound entities: ambient_generic, a sound that starts and stops on Use and ramps its
//! volume and pitch, and env_sound, which sets the room type of the players near it.

use gs_hooks::surface::{EngineApi, MsgDest};

use crate::consts::{
    ATTN_IDLE, ATTN_NONE, ATTN_NORM, ATTN_STATIC, IGNORE_MONSTERS, MOVETYPE_NONE, PITCH_NORM,
    SND_CHANGE_PITCH, SND_CHANGE_VOL, SND_STOP, SOLID_NOT, SVC_ROOMTYPE,
};
use crate::entity::GameState;
use crate::entvars::{atof, atoi};
use crate::factory::Keys;
use crate::fire::util_remove;
use crate::kind::{Kind, UseType};
use crate::pathtrack::unrounded;
use crate::toggle::length_f64;
use crate::trigger::last_value;

/// SF_AMBIENT_SOUND_*.
const SF_AMBIENT_SOUND_EVERYWHERE: i32 = 1 << 0;
const SF_AMBIENT_SOUND_SMALLRADIUS: i32 = 1 << 1;
const SF_AMBIENT_SOUND_MEDIUMRADIUS: i32 = 1 << 2;
const SF_AMBIENT_SOUND_LARGERADIUS: i32 = 1 << 3;
const SF_AMBIENT_SOUND_START_SILENT: i32 = 1 << 4;
const SF_AMBIENT_SOUND_NOT_LOOPING: i32 = 1 << 5;
/// LFO_OFF, LFO_SQUARE, LFO_TRIANGLE, LFO_RANDOM.
const LFO_OFF: i32 = 0;
const LFO_SQUARE: i32 = 1;
const LFO_TRIANGLE: i32 = 2;
const LFO_RANDOM: i32 = 3;
/// MAX_SENTENCE_DPV_RESET.
const MAX_SENTENCE_DPV_RESET: i32 = 27;
/// SND_SPAWNING: the ambient is starting with the level.
const SND_SPAWNING: i32 = 1 << 8;
/// The delays of the env_sound think: FAST and SLOW.
const ENV_SOUND_FAST: f32 = 0.25;
const ENV_SOUND_SLOW: f32 = 0.75;

/// rgdpvpreset: the 27 presets of the pitch and volume ramps. Each row is a dynpitchvol_t in its
/// field order; the first column is the preset number. The copy is made by script from the source,
/// so it is not retyped here.
#[rustfmt::skip]
const RGDPV_PRESET: [[i32; 25]; 27] = [
    [1, 255, 75, 95, 95, 10, 1, 50, 95, LFO_OFF, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [2, 255, 85, 70, 88, 10, 1, 20, 88, LFO_OFF, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [3, 255, 100, 50, 75, 10, 1, 10, 75, LFO_OFF, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [4, 100, 100, 0, 0, 10, 1, 90, 90, LFO_OFF, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [5, 100, 100, 0, 0, 10, 1, 80, 80, LFO_OFF, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [6, 100, 100, 0, 0, 10, 1, 50, 70, LFO_OFF, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [7, 100, 100, 0, 0, 5, 1, 40, 50, LFO_SQUARE, 50, 0, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [8, 100, 100, 0, 0, 5, 1, 40, 50, LFO_SQUARE, 150, 0, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [9, 100, 100, 0, 0, 5, 1, 40, 50, LFO_SQUARE, 750, 0, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [10, 128, 100, 50, 75, 10, 1, 30, 40, LFO_TRIANGLE, 8, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [11, 128, 100, 50, 75, 10, 1, 30, 40, LFO_TRIANGLE, 25, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [12, 128, 100, 50, 75, 10, 1, 30, 40, LFO_TRIANGLE, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [13, 50, 50, 0, 0, 10, 1, 20, 50, LFO_OFF, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [14, 70, 70, 0, 0, 10, 1, 20, 50, LFO_OFF, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [15, 90, 90, 0, 0, 10, 1, 20, 50, LFO_OFF, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [16, 120, 120, 0, 0, 10, 1, 20, 50, LFO_OFF, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [17, 180, 180, 0, 0, 10, 1, 20, 50, LFO_OFF, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [18, 255, 255, 0, 0, 10, 1, 20, 50, LFO_OFF, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [19, 200, 75, 90, 90, 10, 1, 50, 90, LFO_TRIANGLE, 100, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [20, 255, 75, 97, 90, 10, 1, 50, 90, LFO_SQUARE, 40, 50, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [21, 100, 100, 0, 0, 10, 1, 30, 50, LFO_RANDOM, 15, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [22, 160, 160, 0, 0, 10, 1, 50, 50, LFO_RANDOM, 500, 25, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [23, 255, 75, 88, 0, 10, 1, 40, 0, LFO_OFF, 0, 0, 0, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [24, 200, 20, 95, 70, 10, 1, 70, 70, LFO_RANDOM, 20, 50, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [25, 180, 100, 50, 60, 10, 1, 40, 60, LFO_TRIANGLE, 90, 100, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [26, 60, 60, 0, 0, 10, 1, 40, 70, LFO_RANDOM, 80, 20, 50, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [27, 128, 90, 10, 10, 10, 1, 20, 40, LFO_SQUARE, 5, 10, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
];

/// dynpitchvol_t: the ramp parameters of one ambient sound. The field order is the order of the
/// presets, and the ramp fields are the runtime state.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct DynPitchVol {
    preset: i32,
    pitchrun: i32,
    pitchstart: i32,
    spinup: i32,
    spindown: i32,
    volrun: i32,
    volstart: i32,
    fadein: i32,
    fadeout: i32,
    lfotype: i32,
    lforate: i32,
    lfomodpitch: i32,
    lfomodvol: i32,
    cspinup: i32,
    cspincount: i32,
    pitch: i32,
    spinupsav: i32,
    spindownsav: i32,
    pitchfrac: i32,
    vol: i32,
    fadeinsav: i32,
    fadeoutsav: i32,
    volfrac: i32,
    lfofrac: i32,
    lfomult: i32,
}

impl DynPitchVol {
    /// A preset row, in the field order of `RGDPV_PRESET`.
    fn from_row(r: [i32; 25]) -> Self {
        let [preset, pitchrun, pitchstart, spinup, spindown, volrun, volstart, fadein, fadeout, lfotype, lforate, lfomodpitch, lfomodvol, cspinup, cspincount, pitch, spinupsav, spindownsav, pitchfrac, vol, fadeinsav, fadeoutsav, volfrac, lfofrac, lfomult] =
            r;
        DynPitchVol {
            preset,
            pitchrun,
            pitchstart,
            spinup,
            spindown,
            volrun,
            volstart,
            fadein,
            fadeout,
            lfotype,
            lforate,
            lfomodpitch,
            lfomodvol,
            cspinup,
            cspincount,
            pitch,
            spinupsav,
            spindownsav,
            pitchfrac,
            vol,
            fadeinsav,
            fadeoutsav,
            volfrac,
            lfofrac,
            lfomult,
        }
    }
}

/// What the think of an ambient_generic does: RampThink, or SUB_Remove for a map entity that gave
/// no sound.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AmbientThink {
    #[default]
    Ramp,
    Remove,
}

/// An ambient_generic's fields.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Ambient {
    /// pev->message: the sound's file, or a `!` sentence name.
    pub(crate) sample: String,
    /// m_flAttenuation, from the radius spawnflags.
    pub(crate) attenuation: f32,
    /// m_fLooping: no SF_AMBIENT_SOUND_NOT_LOOPING.
    pub(crate) looping: bool,
    /// m_fActive: a looping sound is on.
    pub(crate) active: bool,
    /// m_dpv: the ramp parameters.
    pub(crate) dpv: DynPitchVol,
    /// Whether SetUse(ToggleUse) was set. It is not for a map entity with no sound.
    pub(crate) usable: bool,
    pub(crate) think: AmbientThink,
}

/// An env_sound's fields.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct EnvSound {
    /// m_flRadius, from the `radius` key.
    pub(crate) radius: f32,
    /// m_flRoomtype, from the `roomtype` key.
    pub(crate) roomtype: f32,
}

/// The room state a client keeps for the env_sound that sets it: CBasePlayer's m_pentSndLast,
/// m_flSndRoomtype and m_flSndRange. Each client slot has one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ClientRoom {
    /// m_pentSndLast: the env_sound that last set the room type, if any.
    pub(crate) snd_last: Option<u16>,
    /// m_flSndRoomtype: the room type it set, 0 when it is cleared.
    pub(crate) roomtype: f32,
    /// m_flSndRange: the distance to that sound, 0 when it is cleared.
    pub(crate) range: f32,
}

/// The attenuation of a sound from its radius spawnflags.
fn attenuation_for(spawnflags: i32) -> f32 {
    if spawnflags & SF_AMBIENT_SOUND_EVERYWHERE != 0 {
        ATTN_NONE
    } else if spawnflags & SF_AMBIENT_SOUND_SMALLRADIUS != 0 {
        ATTN_IDLE
    } else if spawnflags & SF_AMBIENT_SOUND_MEDIUMRADIUS != 0 {
        ATTN_STATIC
    } else if spawnflags & SF_AMBIENT_SOUND_LARGERADIUS != 0 {
        ATTN_NORM
    } else {
        ATTN_STATIC
    }
}

/// The spawnflags of edict `ent`, 0 for none.
fn spawnflags(eng: &dyn EngineApi, ent: u16) -> i32 {
    eng.ent(ent).map_or(0, |v| v.spawnflags)
}

/// The origin of edict `ent`, the point a sound plays from.
fn origin(eng: &dyn EngineApi, ent: u16) -> [f32; 3] {
    eng.ent(ent).map_or([0.0; 3], |v| v.origin)
}

/// The `health` of edict `ent`: the volume of an ambient_generic, in tenths.
fn health(eng: &dyn EngineApi, ent: u16) -> f32 {
    eng.ent(ent).map_or(0.0, |v| v.health)
}

/// UTIL_EmitAmbientSound: a sound from `ent` at its origin.
#[allow(clippy::too_many_arguments)]
fn emit(
    sentences: &crate::sentences::SentenceTable,
    eng: &mut dyn EngineApi,
    ent: u16,
    sample: &str,
    volume: f32,
    attenuation: f32,
    flags: i32,
    pitch: i32,
) {
    let at = origin(eng, ent);
    crate::sentences::emit_ambient(
        sentences,
        eng,
        ent,
        at,
        sample,
        volume,
        attenuation,
        flags,
        pitch,
    );
}

/// UTIL_EmitAmbientSound with SND_STOP: the sound of `ent` stops.
fn stop(
    sentences: &crate::sentences::SentenceTable,
    eng: &mut dyn EngineApi,
    ent: u16,
    sample: &str,
) {
    emit(sentences, eng, ent, sample, 0.0, 0.0, SND_STOP, 0);
}

/// Sets the next think of `ent` to `delay` seconds from now.
fn think_in(eng: &mut dyn EngineApi, ent: u16, delay: f32) {
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = now + delay;
    }
}

/// Each key is applied in map order, so a later one wins. The spinup, spindown and fade
/// keys are stored as ticks, (101 - n) * 64, and their `...sav` copies keep them for the
/// next start. The keys this class does not know go to CBaseEntity, which the caller does.
fn key_value(dpv: &mut DynPitchVol, key: &str, value: &str) {
    let n = atoi(value);
    match key {
        "preset" => dpv.preset = n,
        "pitch" => dpv.pitchrun = n.clamp(0, 255),
        "pitchstart" => dpv.pitchstart = n.clamp(0, 255),
        "spinup" => {
            let n = n.clamp(0, 100);
            dpv.spinup = if n > 0 { (101 - n) * 64 } else { n };
            dpv.spinupsav = dpv.spinup;
        }
        "spindown" => {
            let n = n.clamp(0, 100);
            dpv.spindown = if n > 0 { (101 - n) * 64 } else { n };
            dpv.spindownsav = dpv.spindown;
        }
        "volstart" => dpv.volstart = n.clamp(0, 10) * 10,
        "fadein" => {
            let n = n.clamp(0, 100);
            dpv.fadein = if n > 0 { (101 - n) * 64 } else { n };
            dpv.fadeinsav = dpv.fadein;
        }
        "fadeout" => {
            let n = n.clamp(0, 100);
            dpv.fadeout = if n > 0 { (101 - n) * 64 } else { n };
            dpv.fadeoutsav = dpv.fadeout;
        }
        "lfotype" => dpv.lfotype = if n > 4 { LFO_TRIANGLE } else { n },
        "lforate" => dpv.lforate = n.clamp(0, 1000) * 256,
        "lfomodpitch" => dpv.lfomodpitch = n.clamp(0, 100),
        "lfomodvol" => dpv.lfomodvol = n.clamp(0, 100),
        "cspinup" => dpv.cspinup = n.clamp(0, 100),
        _ => {}
    }
}

/// Sets the ramp state for a new start: the volume and pitch it starts at, and the spinup pitch of
/// a counted spinup. A preset replaces the parameters with its row of rgdpvpreset, with the same
/// fixups KeyValue makes. A negative preset is not looked up: the original indexes the table past
/// its start there, which is undefined.
fn init_modulation_parms(dpv: &mut DynPitchVol, health: f32) {
    // The product is not rounded to a float: a health of 1.3 gives 12, not 13.
    dpv.volrun = ((f64::from(health) * 10.0) as i32).clamp(0, 100);
    if dpv.preset >= 1 && dpv.preset <= MAX_SENTENCE_DPV_RESET {
        *dpv = DynPitchVol::from_row(RGDPV_PRESET[(dpv.preset - 1) as usize]);
        if dpv.spindown > 0 {
            dpv.spindown = (101 - dpv.spindown) * 64;
        }
        if dpv.spinup > 0 {
            dpv.spinup = (101 - dpv.spinup) * 64;
        }
        dpv.volstart *= 10;
        dpv.volrun *= 10;
        if dpv.fadein > 0 {
            dpv.fadein = (101 - dpv.fadein) * 64;
        }
        if dpv.fadeout > 0 {
            dpv.fadeout = (101 - dpv.fadeout) * 64;
        }
        dpv.lforate *= 256;
        dpv.fadeinsav = dpv.fadein;
        dpv.fadeoutsav = dpv.fadeout;
        dpv.spinupsav = dpv.spinup;
        dpv.spindownsav = dpv.spindown;
    }

    dpv.fadein = dpv.fadeinsav;
    dpv.fadeout = 0;
    dpv.vol = if dpv.fadein != 0 {
        dpv.volstart
    } else {
        dpv.volrun
    };
    dpv.spinup = dpv.spinupsav;
    dpv.spindown = 0;
    dpv.pitch = if dpv.spinup != 0 {
        dpv.pitchstart
    } else {
        dpv.pitchrun
    };
    if dpv.pitch == 0 {
        dpv.pitch = PITCH_NORM;
    }
    dpv.pitchfrac = dpv.pitch << 8;
    dpv.volfrac = dpv.vol << 8;
    dpv.lfofrac = 0;
    dpv.lforate = dpv.lforate.wrapping_abs();
    dpv.cspincount = 1;
    if dpv.cspinup != 0 {
        let pitchinc = (255 - dpv.pitchstart) / dpv.cspinup;
        dpv.pitchrun = (dpv.pitchstart + pitchinc).min(255);
    }
    // Never send "no pitch" as the first pitch of a sound that will shift it later.
    if (dpv.spinupsav != 0 || dpv.spindownsav != 0 || (dpv.lfotype != 0 && dpv.lfomodpitch != 0))
        && dpv.pitch == PITCH_NORM
    {
        dpv.pitch = PITCH_NORM + 1;
    }
}

/// Precaches the sound (a `!` sentence is not a file, and a one-character name is not
/// precached), initialises the ramps, and starts a looping sound that is not silent,
/// sending its spawn emit with SND_SPAWNING. The think is then 0.1 s on.
fn precache(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let flags = spawnflags(eng, ent);
    let health = health(eng, ent);
    let GameState {
        sentences,
        ambients,
        ..
    } = state;
    let Some(row) = ambients.get_mut(&ent) else {
        return;
    };
    if row.sample.len() > 1 && !row.sample.starts_with('!') {
        eng.precache_sound(&row.sample);
    }
    init_modulation_parms(&mut row.dpv, health);
    if flags & SF_AMBIENT_SOUND_START_SILENT == 0 && row.looping {
        row.active = true;
    }
    if row.active {
        let volume = (row.dpv.vol as f64 * 0.01) as f32;
        let (attenuation, pitch) = (row.attenuation, row.dpv.pitch);
        emit(
            sentences,
            eng,
            ent,
            &row.sample,
            volume,
            attenuation,
            SND_SPAWNING,
            pitch,
        );
        think_in(eng, ent, 0.1);
    }
}

/// The attenuation comes from the radius flags, and the sound from `message`. A map entity with no
/// sound is removed 0.1 s on, and its Use is not set. Otherwise it is not solid, does not move, and
/// is not active, then Precache runs. The think is the ramp (RampThink), and KeyValue has already
/// set the ramp parameters from the keys.
pub(crate) fn ambient_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::AmbientGeneric);
    let mut dpv = DynPitchVol::default();
    for (key, value) in keys {
        key_value(&mut dpv, key, value);
    }
    let flags = spawnflags(eng, ent);
    // pev->message: the sample, as the map's key set it.
    let sample = eng.ent(ent).map(|v| v.message.clone()).unwrap_or_default();
    let mut row = Ambient {
        attenuation: attenuation_for(flags),
        looping: flags & SF_AMBIENT_SOUND_NOT_LOOPING == 0,
        dpv,
        ..Ambient::default()
    };
    if sample.is_empty() {
        row.think = AmbientThink::Remove;
        game.ambients.insert(ent, row);
        think_in(eng, ent, 0.1);
        return true;
    }
    row.sample = sample;
    row.usable = true;
    game.ambients.insert(ent, row);
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_NOT;
        v.movetype = MOVETYPE_NONE;
        v.nextthink = 0.0;
    }
    precache(game, eng, ent);
    true
}

/// What one RampThink tick does.
enum Ramp {
    /// No envelope and no LFO: the think stops.
    Idle,
    /// The envelope has run out below its start: the sound stops and the think stops.
    Stop,
    /// The think runs again in 0.2 s, and sends the change if pitch or volume moved.
    Step(Option<(f32, i32, i32)>),
}

/// The body of CAmbientGeneric::RampThink: the pitch envelope, the volume envelope and the LFO, in
/// that order, each changing `dpv` and reporting a change.
fn ramp(dpv: &mut DynPitchVol, eng: &mut dyn EngineApi) -> Ramp {
    if dpv.spinup == 0
        && dpv.spindown == 0
        && dpv.fadein == 0
        && dpv.fadeout == 0
        && dpv.lfotype == 0
    {
        return Ramp::Idle;
    }
    let mut pitch = dpv.pitch;
    let mut vol = dpv.vol;
    let mut flags = 0;
    let mut changed = false;

    if dpv.spinup != 0 || dpv.spindown != 0 {
        let prev = dpv.pitchfrac >> 8;
        if dpv.spinup > 0 {
            dpv.pitchfrac = dpv.pitchfrac.wrapping_add(dpv.spinup);
        } else if dpv.spindown > 0 {
            dpv.pitchfrac = dpv.pitchfrac.wrapping_sub(dpv.spindown);
        }
        pitch = dpv.pitchfrac >> 8;
        if pitch > dpv.pitchrun {
            pitch = dpv.pitchrun;
            dpv.spinup = 0;
        }
        if pitch < dpv.pitchstart {
            dpv.spindown = 0;
            return Ramp::Stop;
        }
        pitch = pitch.clamp(1, 255);
        dpv.pitch = pitch;
        changed |= prev != pitch;
        flags |= SND_CHANGE_PITCH;
    }

    if dpv.fadein != 0 || dpv.fadeout != 0 {
        let prev = dpv.volfrac >> 8;
        if dpv.fadein > 0 {
            dpv.volfrac = dpv.volfrac.wrapping_add(dpv.fadein);
        } else if dpv.fadeout > 0 {
            dpv.volfrac = dpv.volfrac.wrapping_sub(dpv.fadeout);
        }
        vol = dpv.volfrac >> 8;
        if vol > dpv.volrun {
            vol = dpv.volrun;
            dpv.fadein = 0;
        }
        if vol < dpv.volstart {
            dpv.fadeout = 0;
            return Ramp::Stop;
        }
        vol = vol.clamp(1, 100);
        dpv.vol = vol;
        changed |= prev != vol;
        flags |= SND_CHANGE_VOL;
    }

    if dpv.lfotype != 0 {
        if dpv.lfofrac > 0x6fff_ffff {
            dpv.lfofrac = 0;
        }
        // lfofrac / 256 is a triangle wave from 0 to 255.
        dpv.lfofrac = dpv.lfofrac.wrapping_add(dpv.lforate);
        let mut pos = dpv.lfofrac >> 8;
        if dpv.lfofrac < 0 {
            dpv.lfofrac = 0;
            dpv.lforate = dpv.lforate.wrapping_abs();
            pos = 0;
        } else if pos > 255 {
            pos = 255;
            dpv.lfofrac = 255 << 8;
            dpv.lforate = -dpv.lforate.wrapping_abs();
        }
        match dpv.lfotype {
            LFO_SQUARE => dpv.lfomult = if pos < 128 { 255 } else { 0 },
            LFO_RANDOM => {
                if pos == 255 {
                    dpv.lfomult = eng.random_long(0, 255);
                }
            }
            // LFO_TRIANGLE, and the default of the switch.
            _ => dpv.lfomult = pos,
        }
        if dpv.lfomodpitch != 0 {
            let prev = pitch;
            pitch += ((dpv.lfomult - 128) * dpv.lfomodpitch) / 100;
            pitch = pitch.clamp(1, 255);
            changed |= prev != pitch;
            flags |= SND_CHANGE_PITCH;
        }
        if dpv.lfomodvol != 0 {
            let prev = vol;
            vol += ((dpv.lfomult - 128) * dpv.lfomodvol) / 100;
            vol = vol.clamp(0, 100);
            changed |= prev != vol;
            flags |= SND_CHANGE_VOL;
        }
    }

    if flags != 0 && changed {
        if pitch == PITCH_NORM {
            // Never send "no pitch".
            pitch = PITCH_NORM + 1;
        }
        return Ramp::Step(Some(((vol as f64 * 0.01) as f32, flags, pitch)));
    }
    Ramp::Step(None)
}

/// Runs at 5 Hz while the sound has a ramp or an LFO, and stops when it has none.
pub(crate) fn ambient_ramp_think(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let GameState {
        ambients,
        sentences,
        ..
    } = state;
    let Some(row) = ambients.get_mut(&ent) else {
        return;
    };
    let outcome = ramp(&mut row.dpv, eng);
    let attenuation = row.attenuation;
    match outcome {
        Ramp::Idle => {
            if let Some(v) = eng.ent_mut(ent) {
                v.nextthink = 0.0;
            }
        }
        Ramp::Stop => {
            let at = origin(eng, ent);
            crate::sentences::emit_ambient(
                sentences,
                eng,
                ent,
                at,
                &row.sample,
                0.0,
                0.0,
                SND_STOP,
                0,
            );
            if let Some(v) = eng.ent_mut(ent) {
                v.nextthink = 0.0;
            }
        }
        Ramp::Step(change) => {
            if let Some((volume, flags, pitch)) = change {
                let at = origin(eng, ent);
                crate::sentences::emit_ambient(
                    sentences,
                    eng,
                    ent,
                    at,
                    &row.sample,
                    volume,
                    attenuation,
                    flags,
                    pitch,
                );
            }
            think_in(eng, ent, 0.2);
        }
    }
}

/// The think of an ambient_generic: RampThink, or SUB_Remove for a map entity with no sound.
pub(crate) fn ambient_think(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let remove = state
        .ambients
        .get(&ent)
        .is_some_and(|row| row.think == AmbientThink::Remove);
    if remove {
        util_remove(state, eng, ent);
    } else {
        ambient_ramp_think(state, eng, ent);
    }
}

/// A looping sound turns on and off: an On does nothing while it plays, an Off does
/// nothing while it is silent. A counted spinup (cspinup) raises the pitch of each Use
/// and never stops; otherwise an Off with a spindown or a fade ramps the sound out, and
/// without either it stops at once. A Use that starts the sound re-inits the ramps.
/// A non-looping sound plays once per Use. A USE_SET, which a momentary_rot_button sends as
/// it turns, gives a playing sound the pitch of its value.
pub(crate) fn ambient_use(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    use_type: UseType,
) {
    let health = health(eng, ent);
    let GameState {
        sentences,
        ambients,
        ..
    } = state;
    let Some(row) = ambients.get_mut(&ent) else {
        return;
    };
    if !row.usable {
        return;
    }
    match use_type {
        UseType::On if row.active => return,
        UseType::Off if !row.active => return,
        UseType::Set(value) if row.active => {
            let fraction = if value > 1.0 {
                1.0
            } else if value < 0.0 {
                0.01
            } else {
                value
            };
            row.dpv.pitch = (fraction * 255.0) as i32;
            let pitch = row.dpv.pitch;
            emit(
                sentences,
                eng,
                ent,
                &row.sample,
                0.0,
                0.0,
                SND_CHANGE_PITCH,
                pitch,
            );
            return;
        }
        _ => {}
    }

    if row.active {
        if row.dpv.cspinup != 0 {
            let dpv = &mut row.dpv;
            if dpv.cspincount <= dpv.cspinup {
                dpv.cspincount += 1;
                let pitchinc = (255 - dpv.pitchstart) / dpv.cspinup;
                dpv.spinup = dpv.spinupsav;
                dpv.spindown = 0;
                dpv.pitchrun = (dpv.pitchstart + pitchinc * dpv.cspincount).min(255);
                think_in(eng, ent, 0.1);
            }
        } else {
            row.active = false;
            if let Some(v) = eng.ent_mut(ent) {
                v.spawnflags |= SF_AMBIENT_SOUND_START_SILENT;
            }
            let dpv = &mut row.dpv;
            if dpv.spindownsav != 0 || dpv.fadeoutsav != 0 {
                dpv.spindown = dpv.spindownsav;
                dpv.spinup = 0;
                dpv.fadeout = dpv.fadeoutsav;
                dpv.fadein = 0;
                think_in(eng, ent, 0.1);
            } else {
                stop(sentences, eng, ent, &row.sample);
            }
        }
    } else {
        if row.looping {
            row.active = true;
        } else {
            // A one-shot may interrupt its own long playback.
            stop(sentences, eng, ent, &row.sample);
        }
        init_modulation_parms(&mut row.dpv, health);
        let volume = (row.dpv.vol as f64 * 0.01) as f32;
        let (attenuation, pitch) = (row.attenuation, row.dpv.pitch);
        emit(
            sentences,
            eng,
            ent,
            &row.sample,
            volume,
            attenuation,
            0,
            pitch,
        );
        think_in(eng, ent, 0.1);
    }
}

/// The attenuation is set from the radius flags again. A sound with no name is removed 0.1 s
/// on. Otherwise the sound is stopped, its ramp is re-inited, and a looping sound starts
/// again at once. The ALERT for the empty sound is not ported.
pub(crate) fn ambient_restart(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let flags = spawnflags(eng, ent);
    let health = health(eng, ent);
    let GameState {
        sentences,
        ambients,
        ..
    } = state;
    let Some(row) = ambients.get_mut(&ent) else {
        return;
    };
    row.attenuation = attenuation_for(flags);
    if row.sample.is_empty() {
        row.think = AmbientThink::Remove;
        think_in(eng, ent, 0.1);
        return;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_NOT;
        v.movetype = MOVETYPE_NONE;
    }
    row.think = AmbientThink::Ramp;
    row.usable = true;
    row.active = false;
    stop(sentences, eng, ent, &row.sample);
    init_modulation_parms(&mut row.dpv, health);
    think_in(eng, ent, 0.1);
    row.looping = flags & SF_AMBIENT_SOUND_NOT_LOOPING == 0;
    row.active = row.looping;
    if row.active {
        let volume = row.dpv.vol as f32 * 0.01;
        emit(
            sentences,
            eng,
            ent,
            &row.sample,
            volume,
            row.attenuation,
            0,
            row.dpv.pitch,
        );
    }
}

/// The `radius` and `roomtype` keys. The first think is at a random time in the first half
/// second, so the env_sounds of a map do not all think together.
pub(crate) fn env_sound_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::EnvSound);
    game.env_sounds.insert(
        ent,
        EnvSound {
            radius: last_value(keys, "radius").map_or(0.0, atof),
            roomtype: last_value(keys, "roomtype").map_or(0.0, atof),
        },
    );
    let first_think = crate::plus(eng.time(), eng.random_float(0.0, 0.5));
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = first_think;
    }
    true
}

/// FIND_CLIENT_IN_PVS rotates one visible client through the engine's client slots; this
/// think then applies the room decision to that one client.
pub(crate) fn env_sound_think(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let delay = eng
        .find_client_in_pvs(ent)
        .map_or(ENV_SOUND_SLOW, |player| {
            hear_player(state, eng, ent, player)
        });
    think_in(eng, ent, delay);
}

/// The distance from the env_sound `sound` to the player `player`, if the player is in its
/// radius and the line between their eyes reaches the player, with no water in the open
/// on the way.
fn env_sound_in_range(
    eng: &mut dyn EngineApi,
    sound: u16,
    player: u16,
    radius: f32,
) -> Option<f32> {
    let (s, p) = (eng.ent(sound)?, eng.ent(player)?);
    let spot1 = add(s.origin, s.view_ofs);
    let spot2 = add(p.origin, p.view_ofs);
    let tr = eng.trace_line(spot1, spot2, IGNORE_MONSTERS, Some(sound));
    if (tr.in_open && tr.in_water) || tr.fraction != 1.0 {
        return None;
    }
    let range = length_f64(unrounded(tr.end_pos, spot1));
    (range <= f64::from(radius)).then_some(range as f32)
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// SVC_ROOMTYPE to one client: the room type as a short.
pub(crate) fn send_room_type(eng: &mut dyn EngineApi, player: u16, roomtype: f32) {
    let body = (roomtype as i16).to_le_bytes();
    eng.message(MsgDest::One(player), SVC_ROOMTYPE, &body);
}

/// The per-player body of Think, for one player.
/// The sound that is already the player's room keeps it while the player is in its
/// radius, and clears it when they leave. A sound in range that is nearer than the
/// current one (or that finds the room clear) takes the room, and the client is sent
/// the room type once. Returns the think delay: FAST (0.25 s) or SLOW (0.75 s).
pub(crate) fn hear_player(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    sound: u16,
    player: u16,
) -> f32 {
    let Some(env) = state.env_sounds.get(&sound).copied() else {
        return ENV_SOUND_SLOW;
    };
    let Some(slot) = usize::from(player)
        .checked_sub(1)
        .filter(|&i| i < state.client_rooms.len())
    else {
        return ENV_SOUND_SLOW;
    };
    let room = state.client_rooms[slot];
    // FEnvSoundInRange traces, so it runs only where original calls it.
    let mut in_range = || env_sound_in_range(eng, sound, player, env.radius);
    let mut next = room;
    let delay = if room.snd_last == Some(sound) {
        if room.roomtype != 0.0 && room.range != 0.0 {
            match in_range() {
                Some(range) => {
                    next.range = range;
                    ENV_SOUND_FAST
                }
                None => {
                    // Out of range: clear the room, but keep naming this sound.
                    next.range = 0.0;
                    next.roomtype = 0.0;
                    ENV_SOUND_SLOW
                }
            }
        } else {
            // Its room is cleared, so it waits for another sound to take over.
            ENV_SOUND_SLOW
        }
    } else {
        if let Some(range) = in_range() {
            if range < room.range || room.range == 0.0 {
                next = ClientRoom {
                    snd_last: Some(sound),
                    roomtype: env.roomtype,
                    range,
                };
                send_room_type(eng, player, env.roomtype);
            }
        }
        ENV_SOUND_FAST
    };
    state.client_rooms[slot] = next;
    delay
}

/// Sizes the client room slots for `max_clients` players, and clears them.
pub(crate) fn reset_client_rooms(state: &mut GameState, max_clients: u8) {
    state.client_rooms = vec![ClientRoom::default(); usize::from(max_clients)];
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consts::{ATTN_IDLE, ATTN_NORM, ATTN_STATIC, FL_CLIENT, PITCH_NORM, SND_STOP};
    use crate::double::{Double, TraceBlock};

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// An ambient_generic (entity 4) with `keys` and `health`, spawned.
    fn ambient(eng: &mut Double, state: &mut GameState, health: f32, keys: &[(&str, &str)]) {
        eng.ent_mut(4).expect("an edict").health = health;
        eng.ent_mut(4).expect("an edict").origin = [1.0, 2.0, 3.0];
        // KeyValue writes the entvars keys before Spawn reads them.
        for (key, value) in keys {
            crate::entvars::apply(eng, 4, key, value);
        }
        ambient_spawn(state, eng, 4, &pairs(keys));
    }

    /// The emits of `eng` as (volume, attenuation, flags, pitch), in call order.
    fn emits(eng: &Double) -> Vec<(f32, f32, i32, i32)> {
        eng.ambient_sounds
            .iter()
            .map(|(_, _, _, v, a, f, p)| ((v * 1000.0).round() / 1000.0, *a, *f, *p))
            .collect()
    }

    #[test]
    fn the_preset_table_is_the_twenty_seven_rows_of_rgdpvpreset() {
        assert_eq!(RGDPV_PRESET.len(), 27);
        assert_eq!(RGDPV_PRESET[0][..3], [1, 255, 75]);
        assert_eq!(RGDPV_PRESET[1][..3], [2, 255, 85]);
        assert_eq!(RGDPV_PRESET[24][..4], [25, 180, 100, 50]);
        assert_eq!(RGDPV_PRESET[26][..4], [27, 128, 90, 10]);
        for (i, row) in RGDPV_PRESET.iter().enumerate() {
            assert_eq!(row[0], i as i32 + 1, "row {i} names its preset");
        }
    }

    /// The precache list and the sounds sent on spawn of a looping ambient, with the radius flags
    /// setting the attenuation.
    #[test]
    fn a_looping_ambient_precaches_its_sample_and_sends_its_spawn_emit() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        ambient(
            &mut eng,
            &mut state,
            5.0,
            &[("message", "ambience/wind.wav")],
        );
        assert_eq!(eng.precached_sounds, ["ambience/wind.wav"]);
        // volrun is health * 10 = 50, no fade, so the volume is 0.5 at pitch PITCH_NORM,
        // which the spawn sends as PITCH_NORM + 1 only when a spinup or lfo shifts it.
        assert_eq!(emits(&eng), [(0.5, ATTN_STATIC, SND_SPAWNING, PITCH_NORM)]);
        assert_eq!(eng.ent(4).expect("an edict").nextthink, 0.1);
    }

    /// A momentary_rot_button gives a playing sound the pitch of its value, and starts a silent
    /// one.
    #[test]
    fn a_set_changes_the_pitch_of_a_playing_sound_only() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        ambient(&mut eng, &mut state, 5.0, &[("message", "a.wav")]);
        for (value, pitch) in [(0.5, 127), (3.0, 255), (-1.0, 2), (0.0, 0)] {
            ambient_use(&mut state, &mut eng, 4, UseType::Set(value));
            let last = *emits(&eng).last().expect("an emit");
            assert_eq!(last, (0.0, 0.0, SND_CHANGE_PITCH, pitch), "{value}");
        }
        assert_eq!(emits(&eng).len(), 5);

        ambient_use(&mut state, &mut eng, 4, UseType::Off);
        ambient_use(&mut state, &mut eng, 4, UseType::Set(0.5));
        let last = *emits(&eng).last().expect("an emit");
        assert_eq!(last, (0.5, ATTN_STATIC, 0, PITCH_NORM));
    }

    /// The three double-literal volume paths round once on conversion to float.
    #[test]
    fn ambient_double_literal_volume_paths_round_once() {
        let expected = (5.0_f64 * 0.01) as f32;

        let mut eng = Double::new(16);
        let mut state = GameState::default();
        ambient(&mut eng, &mut state, 0.5, &[("message", "a.wav")]);
        assert_eq!(eng.ambient_sounds[0].3.to_bits(), expected.to_bits());

        let mut eng = Double::new(16);
        let mut state = GameState::default();
        ambient(
            &mut eng,
            &mut state,
            0.5,
            &[("message", "a.wav"), ("spawnflags", "1")],
        );
        ambient_use(&mut state, &mut eng, 4, UseType::Toggle);
        assert_eq!(eng.ambient_sounds[0].3.to_bits(), expected.to_bits());

        let mut eng = Double::new(16);
        let mut state = GameState::default();
        ambient(
            &mut eng,
            &mut state,
            0.5,
            &[("message", "a.wav"), ("fadein", "100")],
        );
        for _ in 0..20 {
            ambient_ramp_think(&mut state, &mut eng, 4);
        }
        assert_eq!(
            eng.ambient_sounds.last().expect("ramp emit").3.to_bits(),
            expected.to_bits()
        );
    }

    #[test]
    fn the_radius_flags_pick_the_attenuation_and_a_bang_sample_is_not_precached() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        ambient(
            &mut eng,
            &mut state,
            10.0,
            &[("message", "!sentence"), ("spawnflags", "2")],
        );
        assert!(eng.precached_sounds.is_empty(), "a sentence is not a file");
        assert!(
            eng.ambient_sounds.is_empty(),
            "an unknown sentence emits nothing"
        );

        let mut eng = Double::new(16);
        let mut state = GameState::default();
        ambient(
            &mut eng,
            &mut state,
            10.0,
            &[("message", "a.wav"), ("spawnflags", "8")],
        );
        assert_eq!(emits(&eng)[0].1, ATTN_NORM, "large radius is ATTN_NORM");

        let mut eng = Double::new(16);
        let mut state = GameState::default();
        ambient(
            &mut eng,
            &mut state,
            10.0,
            &[("message", "a.wav"), ("spawnflags", "2")],
        );
        assert_eq!(emits(&eng)[0].1, ATTN_IDLE, "small radius is ATTN_IDLE");
    }

    /// A named sentence is converted to its sentences.txt ordinal before the ambient message
    /// reaches the engine (UTIL_EmitAmbientSound).
    #[test]
    fn a_named_ambient_sentence_emits_its_ordinal() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        eng.files
            .insert("sound/sentences.txt".to_string(), b"HEV_A1 text\n".to_vec());
        crate::sentences::init(&mut state.sentences, &mut eng);
        emit(
            &state.sentences,
            &mut eng,
            4,
            "!HEV_A1",
            1.0,
            ATTN_NORM,
            0,
            PITCH_NORM,
        );
        assert_eq!(eng.ambient_sounds[0].2, "!0");
    }

    /// The order of the precache calls is the order the entities spawn in: the wire
    /// sound index list is built from it.
    #[test]
    fn the_precache_order_is_the_spawn_order() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        eng.ent_mut(4).expect("an edict").origin = [0.0; 3];
        for (ent, sample) in [(4, "b.wav"), (5, "a.wav")] {
            crate::entvars::apply(&mut eng, ent, "message", sample);
            ambient_spawn(&mut state, &mut eng, ent, &pairs(&[("message", sample)]));
        }
        assert_eq!(eng.precached_sounds, ["b.wav", "a.wav"]);
    }

    /// A start-silent ambient sends nothing on spawn. Its Use starts it at the volume and
    /// pitch of the ramp init, and an Off with no spindown or fade stops it at once.
    #[test]
    fn a_start_silent_ambient_starts_and_stops_on_use() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        ambient(
            &mut eng,
            &mut state,
            10.0,
            &[("message", "a.wav"), ("spawnflags", "16")],
        );
        assert!(eng.ambient_sounds.is_empty(), "silent at spawn");

        ambient_use(&mut state, &mut eng, 4, UseType::Toggle);
        assert_eq!(emits(&eng), [(1.0, ATTN_STATIC, 0, PITCH_NORM)]);

        ambient_use(&mut state, &mut eng, 4, UseType::Off);
        let last = eng.ambient_sounds.last().expect("a stop");
        assert_eq!((last.3, last.4, last.5), (0.0, 0.0, SND_STOP));
        assert!(!state.ambients[&4].active);
        assert_ne!(
            eng.ent(4).expect("an edict").spawnflags & SF_AMBIENT_SOUND_START_SILENT,
            0
        );
    }

    /// A Use while the sound plays does nothing for On, and for Off while silent.
    #[test]
    fn an_on_or_off_that_asks_for_the_state_it_has_does_nothing() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        ambient(&mut eng, &mut state, 10.0, &[("message", "a.wav")]);
        let before = eng.ambient_sounds.len();
        ambient_use(&mut state, &mut eng, 4, UseType::On);
        assert_eq!(eng.ambient_sounds.len(), before, "On while it plays");
        ambient_use(&mut state, &mut eng, 4, UseType::Off);
        ambient_use(&mut state, &mut eng, 4, UseType::Off);
        assert_eq!(
            eng.ambient_sounds.len(),
            before + 1,
            "one stop, then Off is silent"
        );
    }

    /// The fade in ramps the volume up five times a second and stops changing at volrun. fadein 50
    /// is (101 - 50) * 64 = 3264 a tick, from volstart 0.
    #[test]
    fn a_fade_in_steps_the_volume_up_to_volrun_then_stops_changing() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        ambient(
            &mut eng,
            &mut state,
            10.0,
            &[("message", "a.wav"), ("fadein", "50")],
        );
        assert_eq!(emits(&eng), [(0.0, ATTN_STATIC, SND_SPAWNING, PITCH_NORM)]);
        for _ in 0..8 {
            ambient_ramp_think(&mut state, &mut eng, 4);
        }
        let changes: Vec<(f32, i32)> = emits(&eng)[1..].iter().map(|e| (e.0, e.2)).collect();
        assert_eq!(
            changes,
            [
                (0.12, SND_CHANGE_VOL),
                (0.25, SND_CHANGE_VOL),
                (0.38, SND_CHANGE_VOL),
                (0.51, SND_CHANGE_VOL),
                (0.63, SND_CHANGE_VOL),
                (0.76, SND_CHANGE_VOL),
                (0.89, SND_CHANGE_VOL),
                (1.0, SND_CHANGE_VOL),
            ],
            "eight volume steps; the ninth tick has no change to send"
        );
        assert!(emits(&eng)[1..].iter().all(|e| e.3 == PITCH_NORM + 1));
        assert_eq!(
            eng.ent(4).expect("an edict").nextthink,
            0.0 + eng.time() + 0.2
        );
    }

    /// A fade out from the Off of a looping sound ramps it down and then stops the sound, with the
    /// SND_STOP emit at the end.
    #[test]
    fn a_fade_out_ramps_the_sound_down_and_then_stops_it() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        ambient(
            &mut eng,
            &mut state,
            10.0,
            &[("message", "a.wav"), ("fadeout", "50")],
        );
        ambient_use(&mut state, &mut eng, 4, UseType::Off);
        for _ in 0..8 {
            ambient_ramp_think(&mut state, &mut eng, 4);
        }
        // The spawn, then seven volume steps, then the stop: the eighth tick takes the volume below
        // volstart 0. The Off itself sends nothing.
        let all = emits(&eng);
        assert_eq!(all.len(), 1 + 7 + 1, "spawn, seven steps, the stop");
        let vols: Vec<f32> = all[1..8].iter().map(|e| e.0).collect();
        assert_eq!(vols, [0.87, 0.74, 0.61, 0.49, 0.36, 0.23, 0.10]);
        let stop = eng.ambient_sounds.last().expect("the stop");
        assert_eq!((stop.3, stop.4, stop.5), (0.0, 0.0, SND_STOP));
    }

    /// The LFO of an un-ramped sound moves the volume each tick.
    #[test]
    fn a_non_looping_ambient_plays_once_per_use() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        ambient(
            &mut eng,
            &mut state,
            10.0,
            &[("message", "a.wav"), ("spawnflags", "32")],
        );
        assert!(
            eng.ambient_sounds.is_empty(),
            "a one-shot is silent at spawn"
        );
        // A one-shot cuts its own previous play with a stop, then plays.
        ambient_use(&mut state, &mut eng, 4, UseType::Toggle);
        assert_eq!(
            emits(&eng),
            [(0.0, 0.0, SND_STOP, 0), (1.0, ATTN_STATIC, 0, PITCH_NORM)]
        );
        assert!(!state.ambients[&4].active, "a one-shot is never active");
        ambient_use(&mut state, &mut eng, 4, UseType::Toggle);
        assert_eq!(eng.ambient_sounds.len(), 4, "a stop, then the play, again");
    }

    /// The `preset` key loads its row of rgdpvpreset: preset 2 starts at its pitchstart, with
    /// volstart 1 * 10 as its volume.
    #[test]
    fn a_preset_loads_its_row_of_rgdpvpreset_with_its_fixups() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        ambient(
            &mut eng,
            &mut state,
            0.0,
            &[("message", "a.wav"), ("preset", "2")],
        );
        let dpv = state.ambients[&4].dpv;
        assert_eq!(dpv.spinup, (101 - 70) * 64, "row 2 spinup 70 is ticked");
        assert_eq!(
            dpv.spindownsav,
            (101 - 88) * 64,
            "row 2 spindown 88 is ticked"
        );
        assert_eq!(dpv.volrun, 100, "row 2 volrun 10 is scaled by 10");
        assert_eq!(emits(&eng), [(0.1, ATTN_STATIC, SND_SPAWNING, 85)]);
    }

    /// A map entity with no sound is removed 0.1 s on, and its Use does nothing.
    #[test]
    fn an_ambient_with_no_sound_is_removed_and_never_used() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        ambient(&mut eng, &mut state, 10.0, &[]);
        assert!(eng.precached_sounds.is_empty());
        assert_eq!(eng.ent(4).expect("an edict").nextthink, 0.1);
        ambient_use(&mut state, &mut eng, 4, UseType::Toggle);
        assert!(eng.ambient_sounds.is_empty());
        ambient_think(&mut state, &mut eng, 4);
        assert!(eng.marked_for_removal(4));
    }

    fn client(eng: &mut Double, e: u16) {
        eng.ent_mut(e).expect("an edict").flags = FL_CLIENT;
    }

    /// An env_sound (entity 5) at the origin with a radius and room type, and player 1 at
    /// `x` on the x axis.
    fn env_sound(eng: &mut Double, state: &mut GameState, radius: &str, roomtype: &str) {
        reset_client_rooms(state, 8);
        eng.ent_mut(5).expect("an edict").origin = [0.0; 3];
        env_sound_spawn(
            state,
            eng,
            5,
            &pairs(&[("radius", radius), ("roomtype", roomtype)]),
        );
    }

    fn stand(eng: &mut Double, player: u16, x: f32) {
        client(eng, player);
        eng.ent_mut(player).expect("an edict").origin = [x, 0.0, 0.0];
    }

    /// The room type messages sent to a client, as the values of SVC_ROOMTYPE.
    fn room_types(eng: &Double) -> Vec<i16> {
        eng.sent
            .iter()
            .filter(|(_, kind, _)| *kind == SVC_ROOMTYPE)
            .map(|(_, _, body)| i16::from_le_bytes([body[0], body[1]]))
            .collect()
    }

    /// A player in the radius gets the room type once, then the think runs fast.
    #[test]
    fn a_player_inside_the_radius_gets_the_room_type_once() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        env_sound(&mut eng, &mut state, "100", "3");
        stand(&mut eng, 1, 50.0);

        assert_eq!(hear_player(&mut state, &mut eng, 5, 1), ENV_SOUND_FAST);
        assert_eq!(room_types(&eng), [3]);
        assert_eq!(hear_player(&mut state, &mut eng, 5, 1), ENV_SOUND_FAST);
        assert_eq!(
            room_types(&eng),
            [3],
            "still the same room: nothing new is sent"
        );
        assert_eq!(state.client_rooms[0].snd_last, Some(5));
    }

    /// Leaving the radius clears the room but keeps naming the sound, so coming back does not send
    /// the room type again: the original think waits for another sound instead.
    #[test]
    fn leaving_then_reentering_the_same_sound_sends_nothing_as_the_original_does() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        env_sound(&mut eng, &mut state, "100", "3");
        stand(&mut eng, 1, 50.0);
        hear_player(&mut state, &mut eng, 5, 1);

        eng.ent_mut(1).expect("an edict").origin = [200.0, 0.0, 0.0];
        assert_eq!(hear_player(&mut state, &mut eng, 5, 1), ENV_SOUND_SLOW);
        assert_eq!(state.client_rooms[0].roomtype, 0.0, "the room is cleared");
        assert_eq!(state.client_rooms[0].range, 0.0);

        eng.ent_mut(1).expect("an edict").origin = [50.0, 0.0, 0.0];
        assert_eq!(hear_player(&mut state, &mut eng, 5, 1), ENV_SOUND_SLOW);
        assert_eq!(room_types(&eng), [3], "no second message on re-entry");
    }

    /// Of two sounds in range, the nearer one sets the room.
    #[test]
    fn the_nearest_sound_sets_the_room_type() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        env_sound(&mut eng, &mut state, "100", "1");
        stand(&mut eng, 1, 50.0);
        // A second env_sound (entity 6) at x = 30, room type 2.
        reset_client_rooms(&mut state, 8);
        eng.ent_mut(6).expect("an edict").origin = [30.0, 0.0, 0.0];
        env_sound_spawn(
            &mut state,
            &mut eng,
            6,
            &pairs(&[("radius", "100"), ("roomtype", "2")]),
        );

        hear_player(&mut state, &mut eng, 5, 1);
        hear_player(&mut state, &mut eng, 6, 1);
        assert_eq!(
            room_types(&eng),
            [1, 2],
            "the nearer sound (distance 20) takes over"
        );
        hear_player(&mut state, &mut eng, 5, 1);
        assert_eq!(
            room_types(&eng),
            [1, 2],
            "the farther one does not take it back"
        );
        assert_eq!(state.client_rooms[0].snd_last, Some(6));
    }

    /// A wall on the line between the sound and the player keeps the room type unset
    /// (FEnvSoundInRange).
    #[test]
    fn a_sound_behind_a_wall_sets_nothing() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        env_sound(&mut eng, &mut state, "100", "3");
        stand(&mut eng, 1, 50.0);
        eng.trace_blocks.push(TraceBlock {
            end: Some([50.0, 0.0, 0.0]),
            hit: 2,
            fraction: 0.5,
            ..TraceBlock::default()
        });
        assert_eq!(hear_player(&mut state, &mut eng, 5, 1), ENV_SOUND_FAST);
        assert!(room_types(&eng).is_empty());
    }

    /// The think of an env_sound with no client in its PVS takes the slow rate.
    #[test]
    fn the_env_sound_think_reschedules_slow_without_a_visible_client() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        env_sound(&mut eng, &mut state, "100", "3");
        eng.set_time(1.0);
        env_sound_think(&mut state, &mut eng, 5);
        assert_eq!(eng.ent(5).expect("an edict").nextthink, 1.75);
    }

    /// The spawn of an env_sound sets its first think in the first half second.
    #[test]
    fn an_env_sound_first_thinks_within_half_a_second() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        env_sound(&mut eng, &mut state, "100", "3");
        let next = eng.ent(5).expect("an edict").nextthink;
        assert!((0.0..=0.5).contains(&next), "nextthink {next}");
        assert_eq!(
            state.env_sounds[&5],
            EnvSound {
                radius: 100.0,
                roomtype: 3.0
            }
        );
    }

    /// CleanUpMap's restart of an ambient: a looping sound that was switched off is stopped, then
    /// started again at its ramp volume.
    #[test]
    fn a_switched_off_ambient_plays_again_after_the_round_restart() {
        let mut eng = Double::new(16);
        eng.set_time(10.0);
        let mut state = GameState::default();
        ambient(&mut eng, &mut state, 10.0, &[("message", "a.wav")]);
        eng.ent_mut(4).expect("an edict").classname = "ambient_generic".into();
        ambient_use(&mut state, &mut eng, 4, UseType::Off);
        assert!(!state.ambients[&4].active);
        let before = eng.ambient_sounds.len();

        crate::multiplay::cleanup::clean_up_map(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            0,
        );

        let sent = &eng.ambient_sounds[before..];
        assert_eq!(sent.len(), 2, "a stop, then a start: {sent:?}");
        assert_eq!(sent[0].5, SND_STOP);
        assert_eq!(sent[1].5, 0);
        assert!(
            (sent[1].3 - 1.0).abs() < 1e-3,
            "the ramp volume: {}",
            sent[1].3
        );
        assert_eq!(sent[1].4, ATTN_STATIC);
        assert_eq!(sent[1].6, PITCH_NORM);
        assert!(state.ambients[&4].active);
    }

    /// An ambient with no sound name is set to remove itself 0.1 s on.
    #[test]
    fn an_ambient_with_no_sound_is_set_to_remove_itself_after_the_round_restart() {
        let mut eng = Double::new(16);
        eng.set_time(10.0);
        let mut state = GameState::default();
        ambient(&mut eng, &mut state, 10.0, &[]);
        eng.ent_mut(4).expect("an edict").classname = "ambient_generic".into();

        crate::multiplay::cleanup::clean_up_map(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            0,
        );

        assert!((eng.ent(4).expect("an edict").nextthink - 10.1).abs() < 1e-4);
        assert_eq!(state.ambients[&4].think, AmbientThink::Remove);
    }
}
