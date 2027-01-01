//! Bone setup: the transform of every bone for one pose, ported, bit for bit. Only the all-bones
//! path (`iBone == -1` in `SV_StudioSetupBones`) is ported; the hitbox code and the recording
//! driver use nothing else. Every bone is recomputed on each call, so the C statics carry nothing
//! between calls.
//!
//! The player's yaw, pitch, gait sequence and gait yaw come in through `Pose`
//! (the C reads them from the edict through accessors).
//!
//! The published game library runs this on the x87 unit, which rounds a value only when it stores
//! it. `f64` below is a value that is not stored, and each `as f32` a store. `F80` stands where a
//! double constant is in the product, where `f64` is too short. The tests compare the
//! bones with recorded bones of the game.

use std::f64::consts::PI;

use gs_bsp::libm::{acosf, sincosf, sincosf3, sinf};
use gs_bsp::x87::F80;

use crate::data::Block;
use crate::mdl::{
    bone_bit, Bone, BoneSet, Model, SeqDesc, ANIM_LEN, MAX_BONES, MAX_CONTROLLERS, VALUE_LEN,
};
use crate::StudioError;

/// A 3x4 bone transform, row-major: `[row][0..3]` is the rotation and
/// `[row][3]` the translation.
pub type BoneMatrix = [[f32; 4]; 3];

/// The inputs of one bone setup and of the hitbox hulls that follow from it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    /// The animation frame, from 0 up.
    pub frame: f32,
    /// The sequence index; an out-of-range index poses sequence 0.
    pub sequence: i32,
    /// Pitch, yaw and roll in degrees.
    pub angles: [f32; 3],
    /// The model origin.
    pub origin: [f32; 3],
    /// The four bone controller values (0..=255).
    pub controller: [u8; 4],
    /// The two blend values (0..=255).
    pub blending: [u8; 2],
    /// The player's yaw blend (0..=255), used by nine-way blended sequences.
    pub yaw: f32,
    /// The player's pitch blend (0..=255), used by nine-way blended sequences.
    pub pitch: f32,
    /// The gait sequence, used for the lower body of nine-way sequences. An entity that
    /// is not a player has 1 (GetPlayerGaitsequence).
    pub gaitsequence: i32,
    /// A player's gait yaw, which replaces `angles[1]` for the root transform.
    pub gaityaw: Option<f32>,
    /// Set to pose a player as the game client draws it. None poses it as the original
    /// server does: the gait sequence stays at its first frame and moves only the legs of
    /// nine-way sequences.
    pub drawn: Option<Drawn>,
}

/// What the game client draws of a player beyond the original server's pose. The legs take the
/// gait sequence in every sequence that has a gait, also in one that is not nine-way (a reload).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drawn {
    /// The frame of the gait sequence, from 0 up to its number of frames.
    pub gaitframe: f32,
    /// The sequence before this one, while the two blend.
    pub last: Option<LastSequence>,
}

/// The sequence that a player comes from. The pose moves from it to the new one in 0.2 s.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LastSequence {
    pub sequence: i32,
    /// The frame it stopped at, in the unit of `Pose::frame`.
    pub frame: f32,
    /// How much of it is left, 0..=1.
    pub weight: f32,
}

const STUDIO_X: i32 = 0x0001;
const STUDIO_Y: i32 = 0x0002;
const STUDIO_Z: i32 = 0x0004;
const STUDIO_XR: i32 = 0x0008;
const STUDIO_YR: i32 = 0x0010;
const STUDIO_ZR: i32 = 0x0020;
const STUDIO_TYPES: i32 = 0x7FFF;
const STUDIO_RLOOP: i32 = 0x8000;
/// `NUM_BLENDING`: the sequences with nine blends are the player's.
const NUM_BLENDING: i32 = 9;
const ANIM_FIRST_DEATH_SEQUENCE: i32 = 101;
const ANIM_SWIM_1: i32 = 8;
const ANIM_SWIM_2: i32 = 9;
const YAW: usize = 1;

/// The position and the rotation of one bone, from its parent.
#[derive(Debug, Clone, Copy)]
struct Motion {
    pos: [f32; 3],
    q: [f32; 4],
}

/// A moment of one animation: where it is and the bytes there, the whole frame and the fraction
/// into the next one.
#[derive(Debug, Clone, Copy)]
struct Clip<'a> {
    anim: usize,
    near: &'a Block,
    frame: usize,
    s: f32,
}

/// The animations that make up the pose of a bone, and how far each pair blends.
#[derive(Debug, Clone, Copy)]
enum Mix<'a> {
    One(Clip<'a>),
    Two([Clip<'a>; 2], f32),
    /// Four of a player's nine blends: two pairs across the yaw, then those across the pitch.
    Four([Clip<'a>; 4], f32, f32),
}

/// What the bones of a model turn and move by, each from its parent, for one set of inputs.
/// Blending the animations is most of the work of a pose, and it does not depend on where the
/// model stands or faces. Keep one for each entity: another pose of the same model that
/// differs only there reuses it (a shot at a player who has not moved on, or whom lag
/// compensation moved back).
#[derive(Debug, Clone, Default)]
pub struct Stance {
    inputs: Option<Inputs>,
    locals: Vec<BoneMatrix>,
}

/// Every input of `Model::stance`, the floats by their bits.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Inputs {
    floats: [u32; 3],
    sequence: i32,
    gaitsequence: i32,
    controller: [u8; 4],
    blending: [u8; 2],
    drawn: Option<Drawn>,
    bones: BoneSet,
}

/// The values of the model's bone controllers.
type Adjust = [f32; MAX_CONTROLLERS];

/// Where a frame falls in an animation value track: `pv` is the byte offset
/// of the span header, `k` the frame inside the span.
#[derive(Debug, Clone, Copy)]
struct Span {
    pv: usize,
    k: usize,
    valid: usize,
    total: usize,
}

impl Model {
    /// Writes the transform of every bone into `out`, which is cleared first and
    /// keeps its capacity: the root transform from the gait yaw and origin, then
    /// each bone's rotation and position.
    pub fn bone_transforms_into(
        &self,
        pose: &Pose,
        out: &mut Vec<BoneMatrix>,
    ) -> Result<(), StudioError> {
        out.clear();
        let mut stance = Stance::default();
        self.stance(pose, BoneSet::MAX, &mut stance)?;
        let mut bones = [[[0.0; 4]; 3]; MAX_BONES];
        self.place(pose, BoneSet::MAX, &stance, &mut bones);
        out.extend_from_slice(&bones[..self.bones.len()]);
        Ok(())
    }

    /// Brings `stance`, which is of this model, to `pose`: the bones in `wanted`, in their
    /// order. The C poses every bone and blends whole skeletons, then copies the gait over the
    /// lower body. No bone takes anything from another here, so each is blended by itself, from
    /// the animations that it keeps.
    pub(crate) fn stance(
        &self,
        pose: &Pose,
        wanted: BoneSet,
        stance: &mut Stance,
    ) -> Result<(), StudioError> {
        let inputs = Inputs {
            floats: [pose.frame, pose.yaw, pose.pitch].map(f32::to_bits),
            sequence: pose.sequence,
            gaitsequence: pose.gaitsequence,
            controller: pose.controller,
            blending: pose.blending,
            drawn: pose.drawn,
            bones: wanted,
        };
        if stance.inputs == Some(inputs) {
            return Ok(());
        }
        stance.inputs = None;
        stance.locals.clear();
        if self.seqs.is_empty() {
            return Err(StudioError::BadPose("model has no sequences"));
        }
        let nseq = self.seqs.len();
        let sequence = clamp_index(pose.sequence, nseq);
        let seq = &self.seqs[sequence];
        let adj = self.bone_adj(pose.controller);
        let mix = self.sequence_mix(seq, pose.frame, pose)?;
        let last = match pose.drawn.and_then(|d| d.last) {
            Some(last) => {
                let seq = &self.seqs[clamp_index(last.sequence, nseq)];
                Some((self.sequence_mix(seq, last.frame, pose)?, last.weight))
            }
            None => None,
        };

        // The lower body of a player takes the gait sequence.
        let sequence_no = sequence as i32;
        let has_gait = (seq.numblends == NUM_BLENDING || pose.drawn.is_some())
            && sequence_no < ANIM_FIRST_DEATH_SEQUENCE
            && sequence_no != ANIM_SWIM_1
            && sequence_no != ANIM_SWIM_2;
        let gait = &self.seqs[clamp_index(pose.gaitsequence, nseq)];
        let gaitframe = pose.drawn.map_or(0.0, |d| d.gaitframe);
        // The client takes the first frame for one past the last.
        let gaitframe = if gaitframe > (gait.numframes - 1) as f32 {
            0.0
        } else {
            gaitframe.max(0.0)
        };
        let gait = Mix::One(Clip {
            anim: get_anim(gait),
            near: self.data.block(get_anim(gait)),
            frame: gaitframe as usize,
            s: gaitframe.fract(),
        });
        let gait_bones = if has_gait { self.lower_body } else { 0 };

        for (j, bone) in self.wanted_bones(wanted) {
            let motion = if gait_bones & bone_bit(j) != 0 {
                self.mixed(j, bone, &gait, &adj)?
            } else {
                let motion = self.mixed(j, bone, &mix, &adj)?;
                match &last {
                    Some((last, weight)) => {
                        motion.slerp(&self.mixed(j, bone, last, &adj)?, *weight)
                    }
                    None => motion,
                }
            };
            let mut bm = quaternion_matrix(motion.q);
            for (r, row) in bm.iter_mut().enumerate() {
                row[3] = motion.pos[r];
            }
            stance.locals.push(bm);
        }
        stance.inputs = Some(inputs);
        Ok(())
    }

    /// The animations of `seq` at `frame`, with the blends of `pose`.
    fn sequence_mix(&self, seq: &SeqDesc, frame: f32, pose: &Pose) -> Result<Mix<'_>, StudioError> {
        let (frame, s) = estimate_frame(seq.numframes, frame)?;
        let near = self.data.block(get_anim(seq));
        let clip = |anim: usize| Clip {
            anim,
            near,
            frame,
            s,
        };

        Ok(if seq.numblends == NUM_BLENDING {
            let (blends, s_yaw, t_pitch) = nine_way(pose.yaw, pose.pitch);
            let clips = blends.map(|index| clip(self.lookup_animation(seq, index)));
            Mix::Four(clips, s_yaw, t_pitch)
        } else if seq.numblends > 1 {
            let b = (f64::from(pose.blending[0]) / 255.0) as f32;
            Mix::Two([get_anim(seq), self.blend_anim(seq, 1)].map(clip), b)
        } else {
            Mix::One(clip(get_anim(seq)))
        })
    }

    fn wanted_bones(&self, wanted: BoneSet) -> impl Iterator<Item = (usize, &Bone)> {
        let bones = self.bones.iter().enumerate();
        bones.filter(move |(j, _)| wanted & bone_bit(*j) != 0)
    }

    /// The transforms of the bones in `wanted` where `pose` stands, from its `stance`. The set
    /// holds the parents of each of its bones.
    pub(crate) fn place(
        &self,
        pose: &Pose,
        wanted: BoneSet,
        stance: &Stance,
        out: &mut [BoneMatrix; MAX_BONES],
    ) {
        // The root transform: AngleMatrix of the angles, a player's with the gait yaw,
        // then the origin.
        let mut temp = pose.angles;
        if let Some(gaityaw) = pose.gaityaw {
            temp[YAW] = gaityaw;
            if temp[YAW] < 0.0 {
                temp[YAW] += 360.0;
            }
        }
        let mut root = angle_matrix(temp);
        for (r, row) in root.iter_mut().enumerate() {
            row[3] = pose.origin[r];
        }

        for ((j, bone), local) in self.wanted_bones(wanted).zip(&stance.locals) {
            let parent = match bone.parent {
                Some(p) => &out[p],
                None => &root,
            };
            out[j] = concat_transforms(parent, local);
        }
    }

    /// Bone `j` from the animations of `mix`.
    fn mixed(&self, j: usize, bone: &Bone, mix: &Mix, adj: &Adjust) -> Result<Motion, StudioError> {
        let at = |clip: &Clip| self.bone_motion(j, bone, clip, adj);
        Ok(match mix {
            Mix::One(clip) => at(clip)?,
            Mix::Two([a, b], s) => at(a)?.slerp(&at(b)?, *s),
            Mix::Four([a, b, c, d], s, t) => {
                let low = at(a)?.slerp(&at(b)?, *s);
                let high = at(c)?.slerp(&at(d)?, *s);
                low.slerp(&high, *t)
            }
        })
    }

    /// The `index`th blend of the sequence. The blends follow one another,
    /// each holding one animation per bone.
    fn blend_anim(&self, seq: &SeqDesc, index: usize) -> usize {
        get_anim(seq) + index * self.bones.len() * ANIM_LEN
    }

    /// The blend `index` when it is one of the sequence's blends, otherwise the first.
    fn lookup_animation(&self, seq: &SeqDesc, index: i32) -> usize {
        if index >= 0 && index < seq.numblends {
            self.blend_anim(seq, index as usize)
        } else {
            get_anim(seq)
        }
    }

    /// Called with `dadt` 0 and mouth 0.
    ///
    /// The wrap branch of a loop controller needs two different controller
    /// samples more than 128 apart; the setup passes the same sample twice,
    /// so that branch is not reached and the plain value is used.
    fn bone_adj(&self, controller: [u8; 4]) -> Adjust {
        let mut adj = [0.0; MAX_CONTROLLERS];
        for (adj, bc) in adj.iter_mut().zip(&self.controllers) {
            let value = if bc.index <= 3 {
                let pc = f64::from(controller[bc.index]);
                if bc.ty & STUDIO_RLOOP != 0 {
                    (pc * (360.0 / 256.0) + f64::from(bc.start)) as f32
                } else {
                    mix(bc.start, bc.end, (pc / 255.0) as f32)
                }
            } else {
                // The mouth, closed.
                mix(bc.start, bc.end, 0.0)
            };
            *adj = match bc.ty & STUDIO_TYPES {
                STUDIO_XR | STUDIO_YR | STUDIO_ZR => (F80::from(value) * (PI / 180.0)).to_f32(),
                STUDIO_X | STUDIO_Y | STUDIO_Z => value,
                _ => 0.0,
            };
        }
        adj
    }

    /// The rotation and the position of bone `j` at `clip`.
    fn bone_motion(
        &self,
        j: usize,
        bone: &Bone,
        clip: &Clip,
        adj: &Adjust,
    ) -> Result<Motion, StudioError> {
        let panim = clip.anim + j * ANIM_LEN;
        Ok(Motion {
            q: self.bone_quaternion(clip, bone, panim, adj)?,
            pos: self.bone_position(clip, bone, panim, adj)?,
        })
    }

    fn bone_quaternion(
        &self,
        &Clip { near, frame, s, .. }: &Clip,
        bone: &Bone,
        panim: usize,
        adj: &Adjust,
    ) -> Result<[f32; 4], StudioError> {
        let mut angle1 = [0.0f32; 3];
        let mut angle2 = [0.0f32; 3];
        for j in 0..3 {
            let off = self.anim_offset(near, panim + 2 * (j + 3))?;
            let (v1, v2) = if off == 0 {
                (0.0, 0.0)
            } else {
                let Span {
                    pv,
                    k,
                    valid,
                    total,
                } = self.find_span(near, panim + off, frame)?;
                if valid > k {
                    let v1 = self.value(near, pv, k + 1)?;
                    let v2 = if valid > k + 1 {
                        self.value(near, pv, k + 2)?
                    } else if total > k + 1 {
                        v1
                    } else {
                        self.value(near, pv, valid + 2)?
                    };
                    (v1, v2)
                } else {
                    let v1 = self.value(near, pv, valid)?;
                    let v2 = if total > k + 1 {
                        v1
                    } else {
                        self.value(near, pv, valid + 2)?
                    };
                    (v1, v2)
                }
            };
            let angle = |v: f64| {
                let at = f64::from(bone.value[j + 3]) + v * f64::from(bone.scale[j + 3]);
                (at + bone.controllers[j + 3].map_or(0.0, |c| f64::from(adj[c]))) as f32
            };
            angle1[j] = angle(v1);
            angle2[j] = angle(v2);
        }
        if angle1 != angle2 {
            Ok(quaternion_slerp(
                angle_quaternion(angle1),
                angle_quaternion(angle2),
                s,
            ))
        } else {
            Ok(angle_quaternion(angle1))
        }
    }

    fn bone_position(
        &self,
        &Clip { near, frame, s, .. }: &Clip,
        bone: &Bone,
        panim: usize,
        adj: &Adjust,
    ) -> Result<[f32; 3], StudioError> {
        let mut pos = [0.0f32; 3];
        let t = f64::from(s);
        for (j, p) in pos.iter_mut().enumerate() {
            let (value, scale) = (f64::from(bone.value[j]), f64::from(bone.scale[j]));
            // The C stores the position between two values before it adds the controller.
            let between =
                |v1: f64, v2: f64| f64::from((value + (v2 * t + v1 * (1.0 - t)) * scale) as f32);
            let mut at = value;
            let off = self.anim_offset(near, panim + 2 * j)?;
            if off != 0 {
                let Span {
                    pv,
                    k,
                    valid,
                    total,
                } = self.find_span(near, panim + off, frame)?;
                if valid > k {
                    if valid > k + 1 {
                        at = between(self.value(near, pv, k + 1)?, self.value(near, pv, k + 2)?);
                    } else {
                        at += self.value(near, pv, k + 1)? * scale;
                    }
                } else if total <= k + 1 {
                    at = between(
                        self.value(near, pv, valid)?,
                        self.value(near, pv, valid + 2)?,
                    );
                } else {
                    at += self.value(near, pv, valid)? * scale;
                }
            }
            *p = (at + bone.controllers[j].map_or(0.0, |c| f64::from(adj[c]))) as f32;
        }
        Ok(pos)
    }

    /// Finds the span of an animation value track that holds `frame`
    /// (the loop in StudioCalcBonePosition and StudioCalcBoneQuaterion).
    /// Every step advances through the file, so this ends or fails.
    fn find_span(&self, near: &Block, track: usize, frame: usize) -> Result<Span, StudioError> {
        let mut pv = track;
        let mut k = frame;
        loop {
            let (valid, total) = self.value_header(near, pv)?;
            if total < valid {
                k = 0;
            }
            if total > k {
                return Ok(Span {
                    pv,
                    k,
                    valid,
                    total,
                });
            }
            k -= total;
            pv += (valid + 1) * VALUE_LEN;
        }
    }

    /// The `n`th value of the span starting at `pv` (element 0 is the header).
    fn value(&self, near: &Block, pv: usize, n: usize) -> Result<f64, StudioError> {
        Ok(f64::from(self.value_at(near, pv + n * VALUE_LEN)?))
    }
}

/// The parser has read the files of the sequence groups, so this is always the block at
/// `animindex`.
fn get_anim(seq: &SeqDesc) -> usize {
    seq.animindex
}

/// Returns the whole frame and the fraction into the next one. A frame before the first,
/// for which the C reads what is before the animation, is an error.
fn estimate_frame(numframes: i32, frame: f32) -> Result<(usize, f32), StudioError> {
    let f = if numframes <= 1 {
        0.0
    } else {
        f64::from(numframes - 1) * f64::from(frame) / 256.0
    };
    if !(f.is_finite() && f > -1.0) {
        return Err(StudioError::BadPose(
            "frame must be finite and not negative",
        ));
    }
    // The frame is stored after its whole part is taken from it.
    Ok((f as usize, f as f32 - f.trunc() as f32))
}

/// Which four of the nine blends the yaw and the pitch pick, and how far between them they are.
fn nine_way(mut s_yaw: f32, mut t_pitch: f32) -> ([i32; 4], f32, f32) {
    let blends = if s_yaw <= 127.0 {
        s_yaw *= 2.0;
        if t_pitch <= 127.0 {
            t_pitch *= 2.0;
            [0, 1, 3, 4]
        } else {
            t_pitch = past_middle(t_pitch);
            [3, 4, 6, 7]
        }
    } else {
        s_yaw = past_middle(s_yaw);
        if t_pitch <= 127.0 {
            t_pitch *= 2.0;
            [1, 2, 4, 5]
        } else {
            t_pitch = past_middle(t_pitch);
            [4, 5, 7, 8]
        }
    };
    let part = |v: f32| (f64::from(v) / 255.0) as f32;
    (blends, part(s_yaw), part(t_pitch))
}

/// A yaw or pitch blend past the middle of the nine, from 0 up.
fn past_middle(v: f32) -> f32 {
    (2.0 * (f64::from(v) - 127.0)) as f32
}

/// The value `v` of the way from `start` to `end`, with `v` in 0..=1.
fn mix(start: f32, end: f32, v: f32) -> f32 {
    let v = f64::from(v);
    ((1.0 - v) * f64::from(start) + v * f64::from(end)) as f32
}

impl Motion {
    /// This motion blended towards `other` by `s`.
    fn slerp(&self, other: &Motion, s: f32) -> Motion {
        let s = s.clamp(0.0, 1.0);
        let s1 = 1.0 - s;
        Motion {
            q: quaternion_slerp(self.q, other.q, s),
            pos: std::array::from_fn(|k| wide_dot([self.pos[k], other.pos[k]], [s1, s]) as f32),
        }
    }
}

/// The sum of the products, in their order, before it is stored.
fn wide_dot<const N: usize>(a: [f32; N], b: [f32; N]) -> f64 {
    let product = |i: usize| f64::from(a[i]) * f64::from(b[i]);
    (1..N).fold(product(0), |sum, i| sum + product(i))
}

fn angle_quaternion(angles: [f32; 3]) -> [f32; 4] {
    let (sines, cosines) = sincosf3(angles.map(|a| a * 0.5));
    let ([sr, sp, sy], [cr, cp, cy]) = (sines.map(f64::from), cosines.map(f64::from));
    let (srcp, crsp, crcp, spsr) = (sr * cp, cr * sp, cr * cp, sp * sr);
    [
        srcp * cy - crsp * sy,
        crsp * cy + srcp * sy,
        crcp * sy - spsr * cy,
        spsr * sy + crcp * cy,
    ]
    .map(|v| v as f32)
}

/// The compiler keeps some steps in the vector unit, which rounds each of them.
fn quaternion_slerp(p: [f32; 4], mut q: [f32; 4], t: f32) -> [f32; 4] {
    let (mut a, mut b) = (0.0f64, 0.0f64);
    for i in 0..4 {
        let (less, more) = (p[i] - q[i], p[i] + q[i]);
        a += f64::from(less * less);
        b += f64::from(more * more);
    }
    if a > b {
        q = q.map(|x| -x);
    }
    let cosom = wide_dot(p, q);
    let rest = 1.0 - f64::from(t);
    if 1.0 + cosom > 0.000001 {
        let (sclp, sclq) = if t == 0.0 {
            // Both ways below come to this: a sine over itself, and 0.
            (1.0, t)
        } else if 1.0 - cosom > 0.000001 {
            let omega = acosf(cosom as f32);
            let sinom = f64::from(sinf(omega));
            let share = |part: f64| {
                let sine = sinf((part * f64::from(omega)) as f32);
                (f64::from(sine) / sinom) as f32
            };
            (share(rest), share(f64::from(t)))
        } else {
            (rest as f32, t)
        };
        std::array::from_fn(|i| q[i] * sclq + p[i] * sclp)
    } else {
        let sclp = (rest * (0.5 * PI)).sin() as f32;
        let sclq = (f64::from(t) * (0.5 * PI)).sin() as f32;
        let qt = [-q[1], q[0], -q[3], q[2]];
        std::array::from_fn(|i| match i {
            3 => qt[3],
            _ => wide_dot([sclp, sclq], [p[i], qt[i]]) as f32,
        })
    }
}

/// The translation column is zero.
fn quaternion_matrix(q: [f32; 4]) -> BoneMatrix {
    let [q0, q1, q2, q3] = q.map(f64::from);
    [
        [
            1.0 - 2.0 * q1 * q1 - 2.0 * q2 * q2,
            2.0 * q0 * q1 - 2.0 * q3 * q2,
            2.0 * q0 * q2 + 2.0 * q3 * q1,
            0.0,
        ],
        [
            2.0 * q0 * q1 + 2.0 * q3 * q2,
            1.0 - 2.0 * q0 * q0 - 2.0 * q2 * q2,
            2.0 * q1 * q2 - 2.0 * q3 * q0,
            0.0,
        ],
        [
            2.0 * q0 * q2 - 2.0 * q3 * q1,
            2.0 * q1 * q2 + 2.0 * q3 * q0,
            1.0 - 2.0 * q0 * q0 - 2.0 * q1 * q1,
            0.0,
        ],
    ]
    .map(|row| row.map(|v| v as f32))
}

fn concat_transforms(a: &BoneMatrix, b: &BoneMatrix) -> BoneMatrix {
    a.map(|[r0, r1, r2, offset]| {
        let along = |c: usize| wide_dot([r0, r1, r2], [b[0][c], b[1][c], b[2][c]]);
        [
            along(0) as f32,
            along(1) as f32,
            along(2) as f32,
            (along(3) + f64::from(offset)) as f32,
        ]
    })
}

fn angle_matrix(angles: [f32; 3]) -> BoneMatrix {
    let [(sr, cr), (sp, cp), (sy, cy)] = angles.map(|degrees| {
        let (s, c) = sincosf((F80::from(degrees) * (PI * 2.0 / 360.0)).to_f32());
        (f64::from(s), f64::from(c))
    });
    [
        [cr * cp, sy * sr * cp - cy * sp, cy * sr * cp + sy * sp, 0.0],
        [cr * sp, sy * sr * sp + cy * cp, cy * sr * sp - sy * cp, 0.0],
        [-sr, sy * cr, cy * cr, 0.0],
    ]
    .map(|row| row.map(|v| v as f32))
}

/// The index `v` when it names one of `n` entries, otherwise 0 (the C's
/// `if (sequence < 0 || sequence >= numseq) sequence = 0`).
fn clamp_index(v: i32, n: usize) -> usize {
    usize::try_from(v).ok().filter(|&i| i < n).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The original looks at q[2] twice and never at q[3], which its table has all the same.
    // Test: AnimationFuncs.AngleQuaternion
    #[test]
    fn angles_become_a_quaternion() {
        for (angles, expected) in [
            (
                [21.0f32, 65.0, 162.0],
                [-0.88286f32, 0.13638, -0.33691, 0.29740],
            ),
            ([106.0, 142.0, 62.0], [0.65693, -0.21134, -0.61609, 0.37976]),
        ] {
            let q = angle_quaternion(angles.map(|a| a * 2.0 / std::f32::consts::PI));
            for (q, e) in q.into_iter().zip(expected) {
                assert!((f64::from(q) - f64::from(e)).abs() <= 0.00001, "{q} {e}");
            }
        }
    }
}
