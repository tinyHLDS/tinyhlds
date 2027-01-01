//! The MDL file: the studio header and the tables the pose and hitbox code reads. Field offsets are
//! those of the original engine `public/engapi/studio.h` on i386.
//! Every read goes through a bounds-checked helper, so a short or corrupt file is an error.

use crate::data::{Block, Blocks, FileData};
use crate::StudioError;

/// `sizeof(mstudiobone_t)`.
pub(crate) const BONE_LEN: usize = 112;
/// `sizeof(mstudiobonecontroller_t)`.
const CONTROLLER_LEN: usize = 24;
/// `sizeof(mstudiobbox_t)`.
/// `mstudioattachment_t` and the number of them a model may have.
const ATTACHMENT_LEN: usize = 88;
const MAX_ATTACHMENTS: usize = 4;

const BBOX_LEN: usize = 32;
/// `sizeof(mstudioseqdesc_t)`.
pub(crate) const SEQ_LEN: usize = 176;
/// `sizeof(mstudioseqgroup_t)`: label[32], name[64], cache, data.
const SEQGROUP_LEN: usize = 104;
/// `mstudiobodyparts_t`: name[64], nummodels, base, modelindex.
pub(crate) const BODYPART_LEN: usize = 76;
/// `sizeof(mstudioanim_t)`: six offsets, one per bone channel.
pub(crate) const ANIM_LEN: usize = 12;
/// `sizeof(mstudioevent_t)`.
const EVENT_LEN: usize = 76;
/// `sizeof(mstudioanimvalue_t)`.
pub(crate) const VALUE_LEN: usize = 2;
/// `MAXSTUDIOBONES`.
pub(crate) const MAX_BONES: usize = 128;
/// `MAXSTUDIOCONTROLLERS`.
pub(crate) const MAX_CONTROLLERS: usize = 8;
/// `MAXSTUDIOSEQUENCES`.
const MAX_SEQUENCES: usize = 2048;
/// `MAXSTUDIOGROUPS`.
const MAX_SEQ_GROUPS: usize = 16;
/// `STUDIO_NUM_HULLS`: the hitbox hulls the engine keeps.
pub(crate) const MAX_HULLS: usize = 128;

/// "IDST" read as a little-endian i32.
pub(crate) const IDST: i32 = 0x5453_4449;
const VERSION: i32 = 10;

/// A set of bones, one bit each.
pub(crate) type BoneSet = u128;
const _: () = assert!(MAX_BONES == BoneSet::BITS as usize);

/// The set of bone `j` alone.
pub(crate) fn bone_bit(j: usize) -> BoneSet {
    1 << j
}

/// One bone: its parent, the controllers that move its channels, and the
/// default values and scales.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Bone {
    pub name: [u8; 32],
    pub parent: Option<usize>,
    pub controllers: [Option<usize>; 6],
    pub value: [f32; 6],
    pub scale: [f32; 6],
}

/// A bone controller (`mstudiobonecontroller_t`, the original engine): a driven channel. `index` is
/// 0..3 for the user controllers and 4 for the mouth; `ty` is the channel bits (STUDIO_X..
/// STUDIO_ZR, STUDIO_RLOOP).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoneController {
    pub ty: i32,
    pub start: f32,
    pub end: f32,
    pub rest: i32,
    pub index: usize,
}

/// A hitbox: a box on one bone, with the intersection group it belongs to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct HitBox {
    pub bone: usize,
    pub group: i32,
    pub bbmin: [f32; 3],
    pub bbmax: [f32; 3],
}

/// A sequence (`mstudioseqdesc_t`, the original engine): its name, frame and blend counts, blend
/// ranges, transitions and bounds, read at the header's offsets. `animindex` is where the
/// sequence's animation block starts in `Model::data` (`animindex` of a builder's input is
/// ignored).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SeqDesc {
    pub label: [u8; 32],
    pub fps: f32,
    pub flags: i32,
    pub activity: i32,
    pub actweight: i32,
    pub numevents: i32,
    /// `eventindex`: the byte offset of this sequence's `mstudioevent_t` table.
    pub eventindex: usize,
    pub numframes: i32,
    pub motiontype: i32,
    pub motionbone: i32,
    pub linearmovement: [f32; 3],
    pub numblends: i32,
    pub animindex: usize,
    pub blendtype: [i32; 2],
    pub blendstart: [f32; 2],
    pub blendend: [f32; 2],
    pub entrynode: i32,
    pub exitnode: i32,
    pub nodeflags: i32,
    pub nextseq: i32,
    pub bbmin: [f32; 3],
    pub bbmax: [f32; 3],
}

/// One animation event (`mstudioevent_t`). `options` is deliberately bytes: the original callback
/// receives the fixed 64-byte field, including any non-text bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StudioEvent {
    pub frame: i32,
    pub event: i32,
    pub kind: i32,
    pub options: [u8; 64],
}

impl SeqDesc {
    /// The label up to its NUL. Empty when the label is not UTF-8.
    pub fn label(&self) -> &str {
        let end = self
            .label
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(self.label.len());
        std::str::from_utf8(&self.label[..end]).unwrap_or("")
    }

    /// Whether [`label`](Self::label) is `label`, in any letter case. It does not check the
    /// text of a label that is another one, so a search through a model is fast.
    pub fn is_labelled(&self, label: &str) -> bool {
        let asked = label.as_bytes(); // lossy: the label is ASCII
        let head = self.label.get(..asked.len());
        head.is_some_and(|head| head.eq_ignore_ascii_case(asked))
            && self.label().len() == label.len()
            || label.is_empty() && self.label().is_empty()
    }
}

/// A parsed MDL file. The animation data stays in the file bytes, with the files of the
/// model's sequence groups after them; the pose code reads it through bounds-checked offsets.
/// The meshes and textures at the end of the file are for the renderer and are not kept.
#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub(crate) data: FileData,
    pub(crate) bones: Vec<Bone>,
    pub(crate) controllers: Vec<BoneController>,
    pub(crate) hitboxes: Vec<HitBox>,
    pub(crate) seqs: Vec<SeqDesc>,
    pub(crate) flags: i32,
    /// The bones that take the gait sequence when a player has one: those before the spine,
    /// and from each later child of the pelvis up to the spine.
    pub(crate) lower_body: BoneSet,
    /// The bones with a hitbox, and their parents up to the root.
    pub(crate) hit_bones: BoneSet,
}

impl Model {
    /// Parses a version 10 IDST model that has its animations in its own file.
    /// See `parse_with_groups`.
    pub fn parse(file: &[u8]) -> Result<Model, StudioError> {
        Self::parse_with_groups(file, |_| None)
    }

    /// Parses a version 10 IDST model. Checks every table the pose and hitbox
    /// code later indexes; the animation data is checked when it is read.
    ///
    /// A large model (the hostage, most monsters) keeps some sequences' animations in other
    /// files, its sequence groups. `group` reads one of them by its name in the model. A
    /// sequence of a group that it does not find cannot be posed.
    pub fn parse_with_groups(
        file: &[u8],
        group: impl Fn(&str) -> Option<Vec<u8>>,
    ) -> Result<Model, StudioError> {
        let mut groups = Vec::new();
        // The length of the file and of the group files after it.
        let mut len = file.len();
        let d = file;
        if i32_at(d, 0)? != IDST {
            return Err(StudioError::BadMagic);
        }
        let version = i32_at(d, 4)?;
        if version != VERSION {
            return Err(StudioError::BadVersion { found: version });
        }

        // Where the animation offsets of each group's sequences count from. Group 0 is the
        // model's own file.
        let numgroups = count(i32_at(d, 172)?, MAX_SEQ_GROUPS, "numseqgroups")?;
        let groupindex = i32_at(d, 176)?;
        let mut group_base = vec![Some(0)];
        for i in 1..numgroups {
            let name: [u8; 64] = array(d, entry(groupindex, i, SEQGROUP_LEN) + 32)?;
            let name = name.split(|&b| b == 0).next().unwrap_or_default();
            let found = std::str::from_utf8(name).ok().and_then(&group);
            group_base.push(found.map(|found| {
                let base = len;
                len += found.len();
                groups.push((base, found));
                base
            }));
        }

        let flags = i32_at(d, 136)?;
        let numcontrollers = count(i32_at(d, 148)?, MAX_CONTROLLERS, "numbonecontrollers")?;
        let controllerindex = i32_at(d, 152)?;
        let mut controllers = Vec::with_capacity(numcontrollers);
        for i in 0..numcontrollers {
            let c = entry(controllerindex, i, CONTROLLER_LEN);
            let index = i32_at(d, c + 20)?;
            let index = usize::try_from(index)
                .map_err(|_| StudioError::Malformed("negative bone controller index"))?;
            controllers.push(BoneController {
                ty: i32_at(d, c + 4)?,
                start: f32_at(d, c + 8)?,
                end: f32_at(d, c + 12)?,
                rest: i32_at(d, c + 16)?,
                index,
            });
        }

        let numbones = count(i32_at(d, 140)?, MAX_BONES, "numbones")?;
        let boneindex = i32_at(d, 144)?;
        let mut bones: Vec<Bone> = Vec::with_capacity(numbones);
        for i in 0..numbones {
            let b = entry(boneindex, i, BONE_LEN);
            let mut bone = Bone {
                name: array(d, b)?,
                parent: parent_index(i32_at(d, b + 32)?, i)?,
                controllers: [None; 6],
                value: [0.0; 6],
                scale: [0.0; 6],
            };
            for k in 0..6 {
                bone.controllers[k] = controller_ref(i32_at(d, b + 40 + 4 * k)?, numcontrollers)?;
                bone.value[k] = f32_at(d, b + 64 + 4 * k)?;
                bone.scale[k] = f32_at(d, b + 88 + 4 * k)?;
            }
            bones.push(bone);
        }

        let numhitboxes = count(i32_at(d, 156)?, MAX_HULLS, "numhitboxes")?;
        let hitboxindex = i32_at(d, 160)?;
        let mut hitboxes = Vec::with_capacity(numhitboxes);
        for i in 0..numhitboxes {
            let h = entry(hitboxindex, i, BBOX_LEN);
            let bone = usize::try_from(i32_at(d, h)?)
                .ok()
                .filter(|&b| b < numbones)
                .ok_or(StudioError::Malformed("hitbox bone out of range"))?;
            hitboxes.push(HitBox {
                bone,
                group: i32_at(d, h + 4)?,
                bbmin: f32x3_at(d, h + 8)?,
                bbmax: f32x3_at(d, h + 20)?,
            });
        }

        let numseq = count(i32_at(d, 164)?, MAX_SEQUENCES, "numseq")?;
        let seqindex = i32_at(d, 168)?;
        let mut seqs = Vec::with_capacity(numseq);
        for i in 0..numseq {
            let s = entry(seqindex, i, SEQ_LEN);
            let base = usize::try_from(i32_at(d, s + 156)?)
                .ok()
                .and_then(|g| group_base.get(g))
                .ok_or(StudioError::Malformed("sequence group out of range"))?
                .unwrap_or(len);
            seqs.push(SeqDesc {
                label: array(d, s)?,
                fps: f32_at(d, s + 32)?,
                flags: i32_at(d, s + 36)?,
                activity: i32_at(d, s + 40)?,
                actweight: i32_at(d, s + 44)?,
                numevents: i32_at(d, s + 48)?,
                eventindex: usize::try_from(i32_at(d, s + 52)?).unwrap_or(usize::MAX),
                numframes: i32_at(d, s + 56)?,
                motiontype: i32_at(d, s + 68)?,
                motionbone: i32_at(d, s + 72)?,
                linearmovement: f32x3_at(d, s + 76)?,
                numblends: i32_at(d, s + 120)?,
                // Without animations in the file the sequence cannot be posed.
                animindex: usize::try_from(i32_at(d, s + 124)?).map_or(len, |at| base + at),
                blendtype: [i32_at(d, s + 128)?, i32_at(d, s + 132)?],
                blendstart: [f32_at(d, s + 136)?, f32_at(d, s + 140)?],
                blendend: [f32_at(d, s + 144)?, f32_at(d, s + 148)?],
                entrynode: i32_at(d, s + 160)?,
                exitnode: i32_at(d, s + 164)?,
                nodeflags: i32_at(d, s + 168)?,
                nextseq: i32_at(d, s + 172)?,
                bbmin: f32x3_at(d, s + 96)?,
                bbmax: f32x3_at(d, s + 108)?,
            });
        }

        let kept = kept_len(d, &seqs, numbones).unwrap_or(d.len());
        let mut parts = vec![(0, &d[..kept.min(d.len())])];
        parts.extend(groups.iter().map(|(base, bytes)| (*base, bytes.as_slice())));
        Ok(Model {
            data: FileData::new(&parts, seqs.iter().map(|seq| seq.animindex)),
            lower_body: lower_body(&bones),
            hit_bones: hit_bones(&bones, &hitboxes),
            bones,
            controllers,
            hitboxes,
            seqs,
            flags,
        })
    }

    /// The number of bones (`numbones`).
    pub fn num_bones(&self) -> usize {
        self.bones.len()
    }

    /// The names of the bones, in the order of their numbers.
    pub fn bone_names(&self) -> impl Iterator<Item = &[u8]> {
        let text = |name: &'_ [u8; 32]| name.iter().position(|&b| b == 0).unwrap_or(32);
        self.bones.iter().map(move |b| &b.name[..text(&b.name)])
    }

    /// The bone of attachment `index` and its place in that bone (`mstudioattachment_t`).
    pub fn attachment(&self, index: usize) -> Option<(usize, [f32; 3])> {
        let d = &self.data;
        let total = usize::try_from(d.i32_at(212).ok()?).ok()?;
        if index >= total.min(MAX_ATTACHMENTS) {
            return None;
        }
        let at = entry(d.i32_at(216).ok()?, index, ATTACHMENT_LEN);
        let bone = usize::try_from(d.i32_at(at.checked_add(36)?).ok()?).ok()?;
        Some((bone, d.f32x3_at(at.checked_add(40)?).ok()?))
    }

    /// The number of hitboxes (`numhitboxes`).
    pub fn num_hitboxes(&self) -> usize {
        self.hitboxes.len()
    }

    /// The header flags (`studiohdr_t.flags`, header offset 136). The engine's
    /// `mod->flags` is this value, and the trace tests `FL_ONGROUND` (512) in it.
    pub fn flags(&self) -> i32 {
        self.flags
    }

    /// The number of sequences (`numseq`).
    pub fn num_sequences(&self) -> usize {
        self.seqs.len()
    }

    /// The sequence table (`mstudioseqdesc_t` at `seqindex`), in file order.
    pub fn sequences(&self) -> &[SeqDesc] {
        &self.seqs
    }

    /// One event in `sequence`, or None when either index or its on-disk table is invalid.
    /// This is the bounds-checked counterpart of `mstudioseqdesc_t::eventindex`.
    pub fn animation_event(&self, sequence: usize, index: usize) -> Option<StudioEvent> {
        let seq = self.seqs.get(sequence)?;
        let count = usize::try_from(seq.numevents).ok()?;
        if index >= count {
            return None;
        }
        let offset = seq.eventindex.checked_add(index.checked_mul(EVENT_LEN)?)?;
        Some(StudioEvent {
            frame: self.data.i32_at(offset).ok()?,
            event: self.data.i32_at(offset + 4).ok()?,
            kind: self.data.i32_at(offset + 8).ok()?,
            options: self.data.array(offset + 12).ok()?,
        })
    }

    /// The bone controllers (`mstudiobonecontroller_t` at `bonecontrollerindex`).
    pub fn bone_controllers(&self) -> &[BoneController] {
        &self.controllers
    }

    /// Lets the model hold its animations together with the models that have the same ones, as
    /// most player models do.
    pub fn share(&mut self, blocks: &mut Blocks) {
        self.data.share(blocks);
    }

    /// The bytes of the file that the model keeps.
    pub fn kept_bytes(&self) -> usize {
        self.data.len()
    }

    /// Reads a 2-byte animation value (`mstudioanimvalue_t.value`).
    pub(crate) fn value_at(&self, near: &Block, off: usize) -> Result<i16, StudioError> {
        Ok(i16::from_le_bytes(self.data.array_near(near, off)?))
    }

    /// Reads the `valid` and `total` bytes of an animation value header.
    pub(crate) fn value_header(
        &self,
        near: &Block,
        off: usize,
    ) -> Result<(usize, usize), StudioError> {
        let [valid, total] = self.data.array_near::<2>(near, off)?;
        Ok((usize::from(valid), usize::from(total)))
    }

    /// Reads one animation offset (`mstudioanim_t.offset[k]`) at `off`.
    pub(crate) fn anim_offset(&self, near: &Block, off: usize) -> Result<usize, StudioError> {
        let offset = u16::from_le_bytes(self.data.array_near(near, off)?);
        Ok(usize::from(offset))
    }
}

/// How much of the front of the file the server reads: the tables, and the animations of the
/// file itself up to their last frame. The bodypart table counts too, since the meshes and the
/// textures come after it. None for a file where this cannot be told, which is kept whole.
fn kept_len(d: &[u8], seqs: &[SeqDesc], numbones: usize) -> Option<usize> {
    const HEADER_LEN: usize = 244;
    let mut end = HEADER_LEN;
    // The counts and the offsets of the tables in the header, with the size of an entry.
    for (count, table, size) in [
        (140, 144, BONE_LEN),
        (164, 168, SEQ_LEN),
        (204, 208, BODYPART_LEN),
        (212, 216, ATTACHMENT_LEN),
    ] {
        let count = usize::try_from(i32_at(d, count).ok()?.max(0)).ok()?;
        let table = usize::try_from(i32_at(d, table).ok()?).ok()?;
        if count > 0 {
            end = end.max(table.checked_add(count.checked_mul(size)?)?);
        }
    }
    // Tracks can overlap in a damaged file. The work stays in proportion to its size.
    let mut steps = d.len();
    for seq in seqs {
        if let Ok(events @ 1..) = usize::try_from(seq.numevents) {
            end = end.max(seq.eventindex.checked_add(events.checked_mul(EVENT_LEN)?)?);
        }
        if seq.animindex >= d.len() {
            continue;
        }
        let frames = usize::try_from(seq.numframes).unwrap_or(0).max(1);
        let anims = usize::try_from(seq.numblends).unwrap_or(0).max(1);
        for anim in 0..anims.checked_mul(numbones)? {
            let panim = seq.animindex + anim * ANIM_LEN;
            for offset in array::<ANIM_LEN>(d, panim).ok()?.as_chunks::<2>().0 {
                let offset = usize::from(u16::from_le_bytes(*offset));
                if offset == 0 {
                    continue;
                }
                let (mut span, mut left) = (panim + offset, frames);
                while left > 0 {
                    steps = steps.checked_sub(1)?;
                    let [valid, total] = array::<2>(d, span).ok()?.map(usize::from);
                    // The pose reads up to the second value after the valid ones.
                    end = end.max(span + (valid + 3) * VALUE_LEN);
                    left = left.saturating_sub(total);
                    span += (valid + 1) * VALUE_LEN;
                }
            }
            end = end.max(panim + ANIM_LEN);
        }
    }
    Some(end)
}

/// The bones that SV_StudioSetupBones copies from the gait sequence.
fn lower_body(bones: &[Bone]) -> BoneSet {
    let mut lower = 0;
    let mut copy = true;
    for (i, bone) in bones.iter().enumerate() {
        if name_is(&bone.name, "Bip01 Spine") {
            copy = false;
        } else if bone
            .parent
            .is_some_and(|p| name_is(&bones[p].name, "Bip01 Pelvis"))
        {
            copy = true;
        }
        if copy {
            lower |= bone_bit(i);
        }
    }
    lower
}

/// The bones of the hitboxes with all their parents, which come before them.
fn hit_bones(bones: &[Bone], hitboxes: &[HitBox]) -> BoneSet {
    let mut wanted = hitboxes.iter().fold(0, |set, hb| set | bone_bit(hb.bone));
    for (i, bone) in bones.iter().enumerate().rev() {
        if let Some(p) = bone.parent.filter(|_| wanted & bone_bit(i) != 0) {
            wanted |= bone_bit(p);
        }
    }
    wanted
}

/// True when the bone's name (up to its NUL) is `want`.
fn name_is(name: &[u8; 32], want: &str) -> bool {
    let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
    // lossy: `want` is a bone name of the program
    &name[..end] == want.as_bytes()
}

/// The bytes `off..off+len`, or `Truncated` when they run past the end.
pub(crate) fn bytes(data: &[u8], off: usize, len: usize) -> Result<&[u8], StudioError> {
    off.checked_add(len)
        .and_then(|end| data.get(off..end))
        .ok_or(StudioError::Truncated { offset: off, len })
}

/// `N` bytes at `off`, which wraps as the pointers of the original do, see `entry`.
pub(crate) fn array<const N: usize>(data: &[u8], off: usize) -> Result<[u8; N], StudioError> {
    let mut out = [0u8; N];
    out.copy_from_slice(bytes(data, off as u32 as usize, N)?);
    Ok(out)
}

pub(crate) fn i32_at(data: &[u8], off: usize) -> Result<i32, StudioError> {
    Ok(i32::from_le_bytes(array(data, off)?))
}

/// The number of body variations of a version 10 studio header: the product of every bodypart's
/// `nummodels` (R_StudioBodyVariations). Reads only the header and the bodypart table, and returns
/// `None` when that table is out of bounds or the file is not an IDST version 10 header. The
/// product wraps, as an `int` does.
pub fn body_variations(file: &[u8]) -> Option<i32> {
    let le = |at| i32_at(file, at).ok();
    if le(0)? != IDST || le(4)? != VERSION {
        return None;
    }
    let (count, table) = (le(204)?.max(0) as usize, le(208)?);
    let mut total = 1i32;
    for i in 0..count {
        total = total.wrapping_mul(le(entry(table, i, BODYPART_LEN) + 64)?);
    }
    Some(total)
}

fn f32_at(data: &[u8], off: usize) -> Result<f32, StudioError> {
    Ok(f32::from_le_bytes(array(data, off)?))
}

pub(crate) fn f32x3_at(data: &[u8], off: usize) -> Result<[f32; 3], StudioError> {
    Ok([
        f32_at(data, off)?,
        f32_at(data, off + 4)?,
        f32_at(data, off + 8)?,
    ])
}

/// A table count from the header, up to `max`. The loops of the original do not run for a count
/// below zero.
fn count(v: i32, max: usize, what: &'static str) -> Result<usize, StudioError> {
    usize::try_from(v.max(0))
        .ok()
        .filter(|&n| n <= max)
        .ok_or(StudioError::Malformed(what))
}

/// Where entry `i` of a table starts. The pointers of the original have 32 bits, so a number in
/// the entry can be in the file where the entry starts in front of it. Nothing is checked here:
/// what is read must be in the file.
pub(crate) fn entry(table: i32, i: usize, size: usize) -> usize {
    (table as u32).wrapping_add((i as u32).wrapping_mul(size as u32)) as usize
}

/// A bone's parent: `-1` for a root, otherwise an earlier bone. Earlier parents
/// keep the bone transforms computable in one pass.
fn parent_index(v: i32, bone: usize) -> Result<Option<usize>, StudioError> {
    if v == -1 {
        return Ok(None);
    }
    usize::try_from(v)
        .ok()
        .filter(|&p| p < bone)
        .map(Some)
        .ok_or(StudioError::Malformed("bone parent is not an earlier bone"))
}

/// A bone controller reference: `-1` for none, otherwise a controller of this
/// model.
fn controller_ref(v: i32, numcontrollers: usize) -> Result<Option<usize>, StudioError> {
    if v == -1 {
        return Ok(None);
    }
    usize::try_from(v)
        .ok()
        .filter(|&c| c < numcontrollers)
        .map(Some)
        .ok_or(StudioError::Malformed("bone controller out of range"))
}
