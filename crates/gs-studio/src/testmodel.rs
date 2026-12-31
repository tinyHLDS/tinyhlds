//! A builder for minimal version 10 models, written in memory, so tests (here
//! and in the crates that pose player-like models) need no Valve files.
//!
//! Layout (i386 offsets, as `mdl.rs` reads them): header 0..244, bones at 244
//! (112 bytes each), hitboxes after them (32 each), sequences after those (176
//! each), then one animation block per sequence (`numblends * numbones * 12`
//! bytes, all offsets 0: each bone keeps its default values), then the value
//! track of `x_track`, if any. A model built with one bone, one hitbox and one
//! sequence of one blend is 576 bytes plus the track.

use crate::SeqDesc;

const HEADER_LEN: usize = 244;
const BONE_LEN: usize = 112;
const BBOX_LEN: usize = 32;
const SEQ_LEN: usize = 176;
/// `sizeof(mstudioanim_t)`: six offsets, one per bone channel.
const ANIM_LEN: usize = 12;

/// One bone: its name (at most 31 bytes) and its parent, an earlier bone, or
/// `None` for a root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoneSpec {
    pub name: &'static str,
    pub parent: Option<usize>,
}

/// One hitbox: a box on bone `bone`, in intersection group `group`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HitboxSpec {
    pub bone: usize,
    pub group: i32,
    pub bbmin: [f32; 3],
    pub bbmax: [f32; 3],
}

/// The model's parts, in the order the file lists them. `animindex` of a
/// sequence is ignored: the builder places each animation block itself.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModelBuilder {
    bones: Vec<BoneSpec>,
    hitboxes: Vec<HitboxSpec>,
    seqs: Vec<SeqDesc>,
    x_track: Option<Vec<i16>>,
    flags: i32,
}

impl ModelBuilder {
    /// An empty model: no bones, hitboxes or sequences.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a bone. Bones are listed parents first.
    pub fn bone(mut self, name: &'static str, parent: Option<usize>) -> Self {
        self.bones.push(BoneSpec { name, parent });
        self
    }

    /// Adds a hitbox.
    pub fn hitbox(mut self, hitbox: HitboxSpec) -> Self {
        self.hitboxes.push(hitbox);
        self
    }

    /// Sets the header flags (`studiohdr_t.flags`), such as 512 for `FL_ONGROUND`.
    pub fn flags(mut self, flags: i32) -> Self {
        self.flags = flags;
        self
    }

    /// Adds a sequence, with its frame count, blend count and blend ranges as given.
    pub fn sequence(mut self, seq: SeqDesc) -> Self {
        self.seqs.push(seq);
        self
    }

    /// Gives bone 0's X channel in sequence 0, blend 0 the value track `values`:
    /// frame `f` reads the track at `f` and interpolates between neighbours.
    /// Panics when the model has no bone or no sequence with a blend.
    pub fn x_track(mut self, values: &[i16]) -> Self {
        self.x_track = Some(values.to_vec());
        self
    }

    /// The model's file bytes. Panics if a name, track or count does not fit the
    /// file format's fields.
    pub fn build(&self) -> Vec<u8> {
        let numbones = self.bones.len();
        let numhitboxes = self.hitboxes.len();
        let numseq = self.seqs.len();
        let bone_at = HEADER_LEN;
        let hitbox_at = bone_at + numbones * BONE_LEN;
        let seq_at = hitbox_at + numhitboxes * BBOX_LEN;
        let anim_at = seq_at + numseq * SEQ_LEN;

        let mut animindex = Vec::with_capacity(numseq);
        let mut cursor = anim_at;
        for seq in &self.seqs {
            animindex.push(cursor);
            cursor += seq.numblends.max(0) as usize * numbones * ANIM_LEN;
        }
        let track_len = self.x_track.as_ref().map_or(0, |values| {
            let n = u8::try_from(values.len()).expect("track length fits a byte");
            2 + 2 * usize::from(n)
        });
        let mut d = vec![0u8; cursor + track_len];

        put_i32(&mut d, 0, 0x5453_4449); // "IDST"
        put_i32(&mut d, 4, 10);
        put_i32(&mut d, 140, to_i32(numbones));
        put_i32(&mut d, 144, to_i32(bone_at));
        put_i32(&mut d, 148, 0); // numbonecontrollers
        put_i32(&mut d, 152, to_i32(bone_at)); // bonecontrollerindex (unused)
        put_i32(&mut d, 156, to_i32(numhitboxes));
        put_i32(&mut d, 160, to_i32(hitbox_at));
        put_i32(&mut d, 164, to_i32(numseq));
        put_i32(&mut d, 168, to_i32(seq_at));
        put_i32(&mut d, 172, 1); // numseqgroups
        put_i32(&mut d, 136, self.flags);

        for (i, bone) in self.bones.iter().enumerate() {
            let b = bone_at + i * BONE_LEN;
            // lossy: a name of a test model
            let name = bone.name.as_bytes();
            assert!(name.len() < 32, "bone name too long: {}", bone.name);
            d[b..b + name.len()].copy_from_slice(name);
            put_i32(&mut d, b + 32, bone.parent.map_or(-1, to_i32));
            for k in 0..6 {
                put_i32(&mut d, b + 40 + 4 * k, -1); // no controller
                put_f32(&mut d, b + 88 + 4 * k, 1.0); // scale
            }
        }

        for (i, hb) in self.hitboxes.iter().enumerate() {
            let h = hitbox_at + i * BBOX_LEN;
            put_i32(&mut d, h, to_i32(hb.bone));
            put_i32(&mut d, h + 4, hb.group);
            for k in 0..3 {
                put_f32(&mut d, h + 8 + 4 * k, hb.bbmin[k]);
                put_f32(&mut d, h + 20 + 4 * k, hb.bbmax[k]);
            }
        }

        for (i, seq) in self.seqs.iter().enumerate() {
            let s = seq_at + i * SEQ_LEN;
            let label = &seq.label;
            d[s..s + 32].copy_from_slice(label);
            put_f32(&mut d, s + 32, seq.fps);
            put_i32(&mut d, s + 36, seq.flags);
            put_i32(&mut d, s + 40, seq.activity);
            put_i32(&mut d, s + 44, seq.actweight);
            put_i32(&mut d, s + 48, seq.numevents);
            put_i32(&mut d, s + 56, seq.numframes);
            put_i32(&mut d, s + 68, seq.motiontype);
            put_i32(&mut d, s + 72, seq.motionbone);
            put_f32s(&mut d, s + 76, &seq.linearmovement);
            put_f32s(&mut d, s + 96, &seq.bbmin);
            put_f32s(&mut d, s + 108, &seq.bbmax);
            put_i32(&mut d, s + 120, seq.numblends);
            put_i32(&mut d, s + 124, to_i32(animindex[i]));
            put_i32(&mut d, s + 128, seq.blendtype[0]);
            put_i32(&mut d, s + 132, seq.blendtype[1]);
            put_f32(&mut d, s + 136, seq.blendstart[0]);
            put_f32(&mut d, s + 140, seq.blendstart[1]);
            put_f32(&mut d, s + 144, seq.blendend[0]);
            put_f32(&mut d, s + 148, seq.blendend[1]);
            put_i32(&mut d, s + 156, 0); // seqgroup
            put_i32(&mut d, s + 160, seq.entrynode);
            put_i32(&mut d, s + 164, seq.exitnode);
            put_i32(&mut d, s + 168, seq.nodeflags);
            put_i32(&mut d, s + 172, seq.nextseq);
        }

        if let Some(values) = &self.x_track {
            assert!(
                !self.bones.is_empty() && self.seqs.first().is_some_and(|s| s.numblends > 0),
                "x_track needs bone 0 and a blend in sequence 0"
            );
            // Bone 0's block starts at the first animation block; its X offset
            // (offset[0]) is relative to that block and points at the track.
            let track = cursor;
            let at = animindex[0];
            let rel = u16::try_from(track - at).expect("track offset fits a u16");
            d[at..at + 2].copy_from_slice(&rel.to_le_bytes());
            let n = u8::try_from(values.len()).expect("track length fits a byte");
            d[track] = n; // valid
            d[track + 1] = n; // total
            for (k, v) in values.iter().enumerate() {
                let at = track + 2 + 2 * k;
                d[at..at + 2].copy_from_slice(&v.to_le_bytes());
            }
        }
        d
    }
}

/// A one-bone, one-hitbox, one-sequence model: the bone "root" with no parent,
/// a hitbox on it in group 2 spanning -1..1 on every axis, and one sequence of
/// `numframes` frames at 30 fps with one blend. With `x_track`, the root's X
/// channel is that track (see [`ModelBuilder::x_track`]).
pub fn tiny_mdl(numframes: i32, x_track: Option<&[i16]>) -> Vec<u8> {
    let mut b = ModelBuilder::new()
        .bone("root", None)
        .hitbox(HitboxSpec {
            bone: 0,
            group: 2,
            bbmin: [-1.0; 3],
            bbmax: [1.0; 3],
        })
        .sequence(SeqDesc {
            fps: 30.0,
            numframes,
            numblends: 1,
            ..SeqDesc::default()
        });
    if let Some(values) = x_track {
        b = b.x_track(values);
    }
    b.build()
}

fn to_i32(v: usize) -> i32 {
    i32::try_from(v).expect("table index fits an i32")
}

fn put_i32(d: &mut [u8], at: usize, v: i32) {
    d[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn put_f32(d: &mut [u8], at: usize, v: f32) {
    d[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn put_f32s(d: &mut [u8], at: usize, v: &[f32]) {
    for (k, x) in v.iter().enumerate() {
        put_f32(d, at + 4 * k, *x);
    }
}
