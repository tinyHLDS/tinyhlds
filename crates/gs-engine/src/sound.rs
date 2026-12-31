//! SV_BuildSoundMsg: the svc_sound message for one sound. The recording's `sound` module runs the
//! original function, and tests/sound_recorded.rs compares the bytes.
//!
//! The original prints a warning for each clamped argument and for a refused sound. Engine callers
//! pass their server console to the logged builder; the byte-only helper stays silent for the
//! recording and packet tests.

use gs_hooks::surface::MsgDest;
use gs_proto::bits::{BitWriter, SizeBuf, PAD};
use gs_proto::strtools::atoi;

use crate::messages::{Dropped, MsgQueues};
use crate::multicast::{self, Audience, Call, Reach};
use crate::precache::PrecacheList;

/// `svc_sound`, the 7th entry of the svc enum.
pub const SVC_SOUND: u8 = 6;

/// `SND_FL_*` flag bits.
pub const SND_FL_VOLUME: u32 = 1 << 0;
pub const SND_FL_ATTENUATION: u32 = 1 << 1;
pub const SND_FL_LARGE_INDEX: u32 = 1 << 2;
pub const SND_FL_PITCH: u32 = 1 << 3;
pub const SND_FL_SENTENCE: u32 = 1 << 4;
pub const SND_FL_STOP: u32 = 1 << 5;
pub const SND_FL_SPAWNING: u32 = 1 << 8;

pub const DEFAULT_SOUND_PACKET_VOLUME: i32 = 255;
pub const DEFAULT_SOUND_PACKET_ATTENUATION: f32 = 1.0;
pub const DEFAULT_SOUND_PACKET_PITCH: i32 = 100;

/// `CHAN_AUTO` and `CHAN_NETWORKVOICE_BASE`.
pub const CHAN_AUTO: i32 = 0;
pub const CHAN_NETWORKVOICE_BASE: i32 = 7;

/// `CVOXFILESENTENCEMAX`.
pub const CVOXFILESENTENCEMAX: i32 = 1536;
/// `MAX_EDICT_BITS`.
pub const MAX_EDICT_BITS: i32 = 11;

/// Room for one svc_sound message: at most a few dozen bytes.
const MSG_CAP: usize = 256;

/// The arguments of SV_BuildSoundMsg.
#[derive(Clone, Debug, PartialEq)]
pub struct Sound<'a> {
    /// Edict index of the entity making the sound (`NUM_FOR_EDICT`).
    pub ent: usize,
    pub channel: i32,
    /// A precached name, or `!N` / `#N` for a sentence.
    pub sample: &'a str,
    pub volume: i32,
    pub attenuation: f32,
    pub flags: u32,
    pub pitch: i32,
    pub origin: [f32; 3],
}

/// SV_BuildSoundMsg. `lookup` maps a precached name to its index, 0 when the name is not precached
/// (SV_LookupSoundIndex). Returns the message bytes, or `None` where the original writes nothing: a
/// sentence number out of range, or a name that is not precached.
pub fn build_sound_msg(s: &Sound<'_>, lookup: impl Fn(&str) -> u16) -> Option<Vec<u8>> {
    build_sound_msg_logged(s, lookup, |_| {})
}

/// [`build_sound_msg`] with its `Con_Printf` callback. The public byte-builder has no
/// server console, while the engine calls below pass theirs here.
fn build_sound_msg_logged(
    s: &Sound<'_>,
    lookup: impl Fn(&str) -> u16,
    mut print: impl FnMut(&str),
) -> Option<Vec<u8>> {
    let volume = if !(0..=255).contains(&s.volume) {
        print(&format!("SV_BuildSoundMsg: volume = {}\n", s.volume));
        s.volume.clamp(0, 255)
    } else {
        s.volume
    };
    // NaN fails both comparisons in the original and passes through, as it does here.
    let attenuation = if s.attenuation < 0.0 || s.attenuation > 4.0 {
        print(&format!(
            "SV_BuildSoundMsg: attenuation = {:.6}\n",
            s.attenuation
        ));
        s.attenuation.clamp(0.0, 4.0)
    } else {
        s.attenuation
    };
    let channel = if !(0..=7).contains(&s.channel) {
        print(&format!("SV_BuildSoundMsg: channel = {}\n", s.channel));
        if s.channel < 0 {
            CHAN_AUTO
        } else {
            CHAN_NETWORKVOICE_BASE
        }
    } else {
        s.channel
    };
    let pitch = if !(0..=255).contains(&s.pitch) {
        print(&format!("SV_BuildSoundMsg: pitch = {}\n", s.pitch));
        s.pitch.clamp(0, 255)
    } else {
        s.pitch
    };

    let mut field = s.flags;
    let sound_num = if let Some(rest) = s.sample.strip_prefix('!') {
        field |= SND_FL_SENTENCE;
        let n = atoi(rest);
        if n >= CVOXFILESENTENCEMAX {
            print(&format!(
                "SV_BuildSoundMsg: invalid sentence number: {rest}\n"
            ));
            return None;
        }
        n
    } else if let Some(rest) = s.sample.strip_prefix('#') {
        field |= SND_FL_SENTENCE;
        atoi(rest) + CVOXFILESENTENCEMAX
    } else {
        match lookup(s.sample) {
            0 => {
                print(&format!(
                    "SV_BuildSoundMsg: {} not precached (0)\n",
                    s.sample
                ));
                return None;
            }
            n => i32::from(n),
        }
    };

    if volume != DEFAULT_SOUND_PACKET_VOLUME {
        field |= SND_FL_VOLUME;
    }
    if attenuation != DEFAULT_SOUND_PACKET_ATTENUATION {
        field |= SND_FL_ATTENUATION;
    }
    if pitch != DEFAULT_SOUND_PACKET_PITCH {
        field |= SND_FL_PITCH;
    }
    if sound_num > 255 {
        field |= SND_FL_LARGE_INDEX;
    }

    let mut sb = SizeBuf::new(vec![0; MSG_CAP + PAD], MSG_CAP, 0, 0);
    sb.write_byte(SVC_SOUND);
    let mut w = BitWriter::start(&mut sb);
    w.write_bits(field, 9);
    if field & SND_FL_VOLUME != 0 {
        w.write_bits(volume as u32, 8);
    }
    if field & SND_FL_ATTENUATION != 0 {
        w.write_bits((attenuation * 64.0) as u32, 8);
    }
    w.write_bits(channel as u32, 3);
    w.write_bits(s.ent as u32, MAX_EDICT_BITS);
    let index_bits = if field & SND_FL_LARGE_INDEX != 0 {
        16
    } else {
        8
    };
    w.write_bits(sound_num as u32, index_bits);
    w.write_bit_vec3(s.origin);
    if field & SND_FL_PITCH != 0 {
        w.write_bits(pitch as u32, 8);
    }
    w.end();
    Some(sb.bytes().to_vec())
}

/// The index of `name` in a precache list, or 0 when it is not precached.
pub fn precached(list: &PrecacheList) -> impl Fn(&str) -> u16 + '_ {
    move |name| {
        list.find(name)
            .and_then(|i| u16::try_from(i).ok())
            .unwrap_or(0)
    }
}

/// `CHAN_STATIC`.
pub const CHAN_STATIC: i32 = 6;

/// `svc_spawnstaticsound`, enumerator 29.
pub const SVC_SPAWNSTATICSOUND: u8 = 29;

/// The arguments of PF_sound_I, before the engine's range checks.
#[derive(Clone, Debug, PartialEq)]
pub struct PfSound<'a> {
    pub entity: usize,
    pub channel: i32,
    pub sample: &'a str,
    pub volume: f32,
    pub attenuation: f32,
    pub flags: i32,
    pub pitch: i32,
}

/// The arguments of PF_ambientsound_I.
#[derive(Clone, Debug, PartialEq)]
pub struct PfAmbient<'a> {
    pub entity: usize,
    pub pos: [f32; 3],
    pub sample: &'a str,
    pub volume: f32,
    pub attenuation: f32,
    pub flags: i32,
    pub pitch: i32,
}

/// The original stops the server on an argument out of range (`Sys_Error`); here the sound is
/// dropped and its text is printed the first time. Then SV_StartSound with no recipient limit.
pub fn pf_sound(
    q: &mut MsgQueues,
    aud: &Audience<'_>,
    lookup: impl Fn(&str) -> u16,
    p: &PfSound<'_>,
    mut print: impl FnMut(&str),
) {
    if let Some(s) = pf_sound_args(q, p, &mut print) {
        start_sound_logged(q, aud, lookup, &s, false, print);
    }
}

/// The checks of PF_sound_I, and the SV_StartSound arguments of a sound that passes them.
pub(crate) fn pf_sound_args<'a>(
    q: &mut MsgQueues,
    p: &PfSound<'a>,
    print: &mut impl FnMut(&str),
) -> Option<Sound<'a>> {
    let bad = if p.volume < 0.0 || p.volume > 1.0 {
        Some(("volume", format!("{:.6}", p.volume)))
    } else if p.attenuation < 0.0 || p.attenuation > 4.0 {
        Some(("attenuation", format!("{:.6}", p.attenuation)))
    } else if p.channel < 0 || p.channel > 7 {
        Some(("channel", p.channel.to_string()))
    } else if p.pitch < 0 || p.pitch > 255 {
        Some(("pitch", p.pitch.to_string()))
    } else {
        None
    };
    if let Some((what, value)) = bad {
        let text = format!("PF_sound_I: {what} = {value}\n");
        if q.first_time(&text) {
            print(&text);
        }
        q.note_drop(Dropped::SoundArg(what));
        return None;
    }
    // SV_StartSound takes the volume as an int, `(int)(volume * 255)`.
    Some(Sound {
        ent: p.entity,
        channel: p.channel,
        sample: p.sample,
        volume: (f64::from(p.volume) * 255.0) as i32,
        attenuation: p.attenuation,
        flags: p.flags as u32,
        pitch: p.pitch,
        origin: [0.0; 3],
    })
}

/// SV_StartSound_internal. `s.ent` is the source edict. The sound comes from the centre of its box.
/// `one` is MSG_FL_ONE, which leaves the source's own client out. A sound on CHAN_STATIC, or a
/// stop, goes to every client reliably; any other sound goes unreliably to the clients who can hear
/// it. With one slot no sound is reliable.
pub fn start_sound(
    q: &mut MsgQueues,
    aud: &Audience<'_>,
    lookup: impl Fn(&str) -> u16,
    s: &Sound<'_>,
    one: bool,
) {
    start_sound_logged(q, aud, lookup, s, one, |_| {});
}

/// The console `log` gets the warnings of SV_BuildSoundMsg.
pub(crate) fn start_sound_logged(
    q: &mut MsgQueues,
    aud: &Audience<'_>,
    lookup: impl Fn(&str) -> u16,
    s: &Sound<'_>,
    one: bool,
    print: impl FnMut(&str),
) {
    let Some(ent) = aud.edicts.edicts.get(s.ent) else {
        return;
    };
    let v = &ent.v;
    let origin = [0, 1, 2].map(|i| {
        ((f64::from(v.maxs[i]) + f64::from(v.mins[i])) * 0.5 + f64::from(v.origin[i])) as f32
    });
    let msg = Sound {
        origin,
        ..s.clone()
    };
    let Some(bytes) = build_sound_msg_logged(&msg, lookup, print) else {
        return;
    };
    let (reach, reliable) = if s.channel != CHAN_STATIC && s.flags & SND_FL_STOP == 0 {
        (Reach::Pas, false)
    } else {
        (Reach::All, !aud.single_player())
    };
    let call = Call {
        source: Some(s.ent),
        origin,
        reach,
        one,
        reliable,
    };
    multicast::multicast(q, aud, call, &[bytes.as_slice()]);
}

/// The sentence form is `!N`; any other name is looked up. The message goes to the signon when
/// `SND_FL_SPAWNING` is set, else to every client as a broadcast. Coordinates are shorts of
/// `(int)(f * 8)`, as in MSG_WriteCoord. Precache slot 0 holds the empty name, so that name is
/// sound 0.
pub fn pf_ambient_sound(
    q: &mut MsgQueues,
    aud: &Audience<'_>,
    lookup: impl Fn(&str) -> u16,
    p: &PfAmbient<'_>,
    mut print: impl FnMut(&str),
) {
    let mut flags = p.flags as u32;
    let soundnum = if let Some(rest) = p.sample.strip_prefix('!') {
        flags |= SND_FL_SENTENCE;
        let n = atoi(rest);
        if n >= CVOXFILESENTENCEMAX {
            print(&format!("invalid sentence number: {rest}"));
            return q.note_drop(Dropped::SoundArg("sentence"));
        }
        n
    } else {
        match lookup(p.sample) {
            0 if !p.sample.is_empty() => {
                print(&format!("no precache: {}\n", p.sample));
                return q.note_drop(Dropped::SoundArg("precache"));
            }
            n => i32::from(n),
        }
    };

    let mut body = Vec::with_capacity(16);
    for f in p.pos {
        body.extend_from_slice(&coord(f));
    }
    body.extend_from_slice(&(soundnum as i16).to_le_bytes());
    body.push(((f64::from(p.volume) * 255.0) as i32) as u8);
    body.push(((f64::from(p.attenuation) * 64.0) as i32) as u8);
    body.extend_from_slice(&(p.entity as i16).to_le_bytes());
    body.push(p.pitch as u8);
    body.push(flags as u8);

    let dest = if flags & SND_FL_SPAWNING != 0 {
        MsgDest::Init
    } else {
        MsgDest::Broadcast
    };
    q.write(&[], aud, dest, SVC_SPAWNSTATICSOUND, &body);
}

pub(crate) use gs_proto::msg::coord;

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup(name: &str) -> u16 {
        if name.eq_ignore_ascii_case("weapons/a.wav") {
            1
        } else {
            0
        }
    }

    fn base() -> Sound<'static> {
        Sound {
            ent: 3,
            channel: 2,
            sample: "weapons/a.wav",
            volume: DEFAULT_SOUND_PACKET_VOLUME,
            attenuation: DEFAULT_SOUND_PACKET_ATTENUATION,
            flags: 0,
            pitch: DEFAULT_SOUND_PACKET_PITCH,
            origin: [0.0, 0.0, 0.0],
        }
    }

    #[test]
    fn a_precached_sound_writes_svc_sound_first() {
        // Byte-for-byte equality with the original is checked by tests/sound_recorded.rs.
        let got = build_sound_msg(&base(), lookup).expect("precached");
        assert_eq!(got[0], SVC_SOUND);
        assert!(got.len() > 1);
    }

    /// The centre of the box in SV_StartSound_internal: exactly 62.999996, of which the message has
    /// the whole units.
    #[test]
    fn a_sound_comes_from_the_centre_rounded_once() {
        let mut edicts = crate::edict::EdictTable::new(2, 8);
        let v = &mut edicts.edicts[3].v;
        (v.mins[0], v.maxs[0], v.origin[0]) = (-5.3, 32.6, 49.35);
        let aud = Audience {
            edicts: &edicts,
            active: &[true, false],
            world: None,
        };
        let sound = Sound {
            channel: CHAN_STATIC,
            ..base()
        };
        let mut q = MsgQueues::new(2);
        start_sound(&mut q, &aud, lookup, &sound, false);
        let centre = Sound {
            origin: [62.999_996, 0.0, 0.0],
            ..sound
        };
        assert_eq!(Some(q.one(0).to_vec()), build_sound_msg(&centre, lookup));
    }

    #[test]
    fn a_name_that_is_not_precached_is_refused() {
        let s = Sound {
            sample: "missing.wav",
            ..base()
        };
        assert_eq!(build_sound_msg(&s, lookup), None);
    }

    #[test]
    fn build_sound_msg_prints_every_clamp_and_refusal() {
        let mut console = String::new();
        let s = Sound {
            volume: -1,
            attenuation: 4.5,
            channel: 8,
            pitch: 256,
            sample: "missing.wav",
            ..base()
        };
        assert_eq!(
            build_sound_msg_logged(&s, lookup, |line| console.push_str(line)),
            None
        );
        let sentence = Sound {
            sample: "!1536",
            ..base()
        };
        assert_eq!(
            build_sound_msg_logged(&sentence, lookup, |line| console.push_str(line)),
            None
        );
        assert_eq!(
            console,
            "SV_BuildSoundMsg: volume = -1\n\
             SV_BuildSoundMsg: attenuation = 4.500000\n\
             SV_BuildSoundMsg: channel = 8\n\
             SV_BuildSoundMsg: pitch = 256\n\
             SV_BuildSoundMsg: missing.wav not precached (0)\n\
             SV_BuildSoundMsg: invalid sentence number: 1536\n"
        );
    }

    /// The original engine refuses a game-DLL sound whose normalized volume exceeds one. The old
    /// port accepted it and sent an encoded sound at the clamped packet volume.
    #[test]
    fn pf_sound_refuses_a_volume_above_one() {
        let edicts = crate::edict::EdictTable::new(1, 2);
        let active = [true];
        let aud = Audience {
            edicts: &edicts,
            active: &active,
            world: None,
        };
        let p = PfSound {
            entity: 0,
            channel: 1,
            sample: "weapons/a.wav",
            volume: 1.001,
            attenuation: 1.0,
            flags: 0,
            pitch: 100,
        };
        let mut q = MsgQueues::new(1);
        pf_sound(&mut q, &aud, lookup, &p, |_| {});
        assert_eq!(q.last_drop, Some(Dropped::SoundArg("volume")));
        assert!(q.one(0).is_empty());
    }

    /// The search of PF_ambientsound_I starts at slot 0, which holds an empty name.
    #[test]
    fn an_ambient_sound_without_a_name_is_sent_as_sound_0() {
        let mut q = MsgQueues::new(1);
        let edicts = crate::edict::EdictTable::new(1, 2);
        let aud = Audience {
            edicts: &edicts,
            active: &[],
            world: None,
        };
        let p = PfAmbient {
            entity: 1,
            pos: [0.0; 3],
            sample: "",
            volume: 1.0,
            attenuation: 1.0,
            flags: SND_FL_SPAWNING as i32,
            pitch: 100,
        };
        let mut console = String::new();
        pf_ambient_sound(&mut q, &aud, lookup, &p, |line| console.push_str(line));
        assert_eq!(console, "");
        assert_eq!(q.signon()[0], SVC_SPAWNSTATICSOUND);
        assert_eq!(q.signon()[7..9], [0, 0]);
    }

    #[test]
    fn a_sentence_past_the_table_is_refused_and_a_hash_sentence_is_offset() {
        let bad = Sound {
            sample: "!1536",
            ..base()
        };
        assert_eq!(build_sound_msg(&bad, lookup), None);
        let hash = Sound {
            sample: "#0",
            ..base()
        };
        assert!(build_sound_msg(&hash, lookup).is_some());
    }
}
