//! The box around every vertex and bone position of a model.

use crate::mdl::{array, entry, f32x3_at, i32_at};
use crate::mdl::{BODYPART_LEN, BONE_LEN, IDST, SEQ_LEN, VALUE_LEN};
use crate::{Model, StudioError};

/// `sizeof(mstudiomodel_t)`.
const SUBMODEL_LEN: usize = 112;

/// A box that grows around points. Empty until the first one.
///
/// The points are wider than the box, as in the original: it compares a point as it is worked out
/// and rounds it only when it stores it. So a point just below zero turns 0 into -0.
#[derive(Default)]
struct Extent(Option<([f32; 3], [f32; 3])>);

impl Extent {
    fn add(&mut self, point: [f64; 3]) {
        let stored = point.map(|v| v as f32);
        let (mins, maxs) = self.0.get_or_insert((stored, stored));
        for i in 0..3 {
            if f64::from(mins[i]) > point[i] {
                mins[i] = stored[i];
            }
            if f64::from(maxs[i]) < point[i] {
                maxs[i] = stored[i];
            }
        }
    }
}

/// A table of the file: its offset and the number of its entries.
struct Table {
    at: i32,
    len: usize,
}

impl Table {
    /// The count is at `count` in the file, and the offset of the table at `index`.
    fn new(d: &[u8], count: usize, index: usize) -> Result<Table, StudioError> {
        let len = usize::try_from(i32_at(d, count)?).unwrap_or(0);
        let at = i32_at(d, index)?;
        Ok(Table { at, len })
    }

    /// Where each entry of `size` bytes starts.
    fn entries(self, size: usize) -> impl Iterator<Item = usize> {
        (0..self.len).map(move |i| entry(self.at, i, size))
    }
}

impl Model {
    const ROTATIONS: i32 = 0x0008 | 0x0010 | 0x0020;

    /// A model with no controller of the index leaves the byte as it is. The return value is not
    /// ported: no caller reads it.
    pub fn set_controller(
        &self,
        controller: &mut [u8; 4],
        blending: &mut [u8; 2],
        index: usize,
        value: f32,
    ) {
        let Some(bc) = self.bone_controllers().iter().find(|bc| bc.index == index) else {
            return;
        };
        let [start, end, mut value] = [bc.start, bc.end, value].map(f64::from);
        if bc.ty & Self::ROTATIONS != 0 {
            if bc.end < bc.start {
                value = -value;
            }
            // This branch stores the value back to its float parameter.
            let stored = |value: f64| f64::from(value as f32);
            if end > start + 359.0 {
                if value > 360.0 {
                    value = stored(value - (value / 360.0) as i64 as f64 * 360.0);
                } else if value < 0.0 {
                    value = stored(value + (value / -360.0 + 1.0) as i64 as f64 * 360.0);
                }
            } else {
                let middle = (start + end) / 2.0;
                if value > middle + 180.0 {
                    value -= 360.0;
                }
                if value < middle - 180.0 {
                    value += 360.0;
                }
            }
        }
        let setting = (255.0 * (value - start) / (end - start)) as i64 as i32;
        let setting = setting.clamp(0, 255) as u8;
        if index < controller.len() {
            controller[index] = setting;
        } else if index == controller.len() {
            // `pev->controller[4]` is the first byte of `blending` in the original's entvars_t.
            blending[0] = setting;
        }
    }

    /// The box the model file names: of the whole model (`sequence` None, the header's
    /// `min` and `max`) or of one sequence (its `bbmin` and `bbmax`).
    pub fn named_bounds(&self, sequence: Option<usize>) -> Option<([f32; 3], [f32; 3])> {
        let at = match sequence {
            None => 88,
            Some(s) if s < self.seqs.len() => entry(self.data.i32_at(168).ok()?, s, SEQ_LEN) + 96,
            Some(_) => return None,
        };
        let mins = self.data.f32x3_at(at).ok()?;
        Some((mins, self.data.f32x3_at(at + 12).ok()?))
    }

    /// The bounds of a model file: its vertices as they are stored, without their bones, and for
    /// each sequence two points half the size of the box its bone positions fill, on either side
    /// of the origin.
    ///
    /// Only the parts that the bounds need are checked: the engine has this answer for a model
    /// whose other parts are damaged. The animations are read from this file, also those of a
    /// sequence that has them in another one.
    pub fn file_bounds(file: &[u8]) -> Result<([f32; 3], [f32; 3]), StudioError> {
        // R_GetStudioBounds looks at this number only.
        if i32_at(file, 0)? != IDST {
            return Err(StudioError::BadMagic);
        }
        let mut all = Extent::default();

        let Table { at, len } = Table::new(file, 204, 208)?;
        let mut submodels = 0i32;
        for part in 0..len {
            let part = entry(at, part, BODYPART_LEN);
            submodels = submodels.wrapping_add(i32_at(file, part + 64)?);
        }
        // The submodels of all bodyparts follow the bodypart table.
        let submodels = Table {
            at: entry(at, len, BODYPART_LEN) as i32,
            len: usize::try_from(submodels).unwrap_or(0),
        };
        for submodel in submodels.entries(SUBMODEL_LEN) {
            for vertex in Table::new(file, submodel + 80, submodel + 88)?.entries(12) {
                all.add(f32x3_at(file, vertex)?.map(f64::from));
            }
        }

        for seq in Table::new(file, 164, 168)?.entries(SEQ_LEN) {
            let anims = Table::new(file, seq + 56, seq + 124)?;
            if anims.len == 0 {
                continue;
            }
            let mut bones = Extent::default();
            for bone in Table::new(file, 140, 144)?.entries(BONE_LEN) {
                // The original moves every bone by the animation of the first one.
                let panim = entry(anims.at, 0, 0);
                // Without an animation the bone stays where it is.
                let moves = array::<6>(file, panim)? != [0; 6];
                for frame in 0..if moves { anims.len } else { 1 } {
                    bones.add(position_at(file, frame, bone, panim)?.map(f64::from));
                }
            }
            if let Some((mins, maxs)) = bones.0 {
                let half: [f64; 3] =
                    std::array::from_fn(|i| (f64::from(maxs[i]) - f64::from(mins[i])) * 0.5);
                all.add(half);
                all.add(half.map(|v| -v));
            }
        }
        Ok(all.0.unwrap_or_default())
    }
}

/// Where a bone is at the start of a frame. Unlike the game, the engine takes the spans as they
/// are, also one with more values than frames.
///
/// Its only live caller, R_StudioComputeBounds, passes no fraction into the next frame and no
/// bone controllers, so they are not here. Posing for traces uses the game's own function.
fn position_at(
    file: &[u8],
    frame: usize,
    bone: usize,
    panim: usize,
) -> Result<[f32; 3], StudioError> {
    let mut at = f32x3_at(file, bone + 64)?;
    let scale = f32x3_at(file, bone + 88)?;
    for (j, pos) in at.iter_mut().enumerate() {
        let off = usize::from(u16::from_le_bytes(array(file, panim + 2 * j)?));
        if off == 0 {
            continue;
        }
        let (mut span, mut k) = (panim + off, frame);
        let valid = loop {
            let [valid, total] = array::<2>(file, span)?.map(usize::from);
            if total > k {
                break valid;
            }
            k -= total;
            span += (valid + 1) * VALUE_LEN;
        };
        let value = i16::from_le_bytes(array(file, span + (k + 1).min(valid) * VALUE_LEN)?);
        *pos = (f64::from(*pos) + f64::from(value) * f64::from(scale[j])) as f32;
    }
    Ok(at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testmodel::{tiny_mdl, ModelBuilder};
    use crate::SeqDesc;

    /// Adds one bodypart with one submodel of these vertices to the end of a model file.
    fn with_vertices(mut file: Vec<u8>, verts: &[[f32; 3]]) -> Vec<u8> {
        let part = file.len();
        let submodel = part + BODYPART_LEN;
        let first = submodel + SUBMODEL_LEN;
        file.resize(first, 0);
        for (at, v) in [
            (204, 1),
            (208, part),
            (part + 64, 1),
            (submodel + 80, verts.len()),
            (submodel + 88, first),
        ] {
            file[at..at + 4].copy_from_slice(&(v as u32).to_le_bytes());
        }
        file.extend(verts.iter().flatten().flat_map(|v| v.to_le_bytes()));
        file
    }

    #[test]
    fn the_bounds_hold_the_vertices_and_half_the_way_of_the_bones() {
        let still = tiny_mdl(3, None);
        assert_eq!(Model::file_bounds(&still), Ok(([0.0; 3], [0.0; 3])));

        // The root moves from 4 to 24 on the X axis: 20 units, half of it on either side.
        let moving = tiny_mdl(3, Some(&[4, 24, 10]));
        assert_eq!(
            Model::file_bounds(&moving),
            Ok(([-10.0, 0.0, 0.0], [10.0, 0.0, 0.0]))
        );

        let verts = with_vertices(moving, &[[-3.0, 2.0, 70.0], [12.5, -1.0, 5.0]]);
        assert_eq!(
            Model::file_bounds(&verts),
            Ok(([-10.0, -1.0, 0.0], [12.5, 2.0, 70.0]))
        );
    }

    /// R_StudioComputeBounds gives `panim` of the first bone for every bone, so a still bone moves
    /// with the first one.
    #[test]
    fn every_bone_moves_as_the_first_one() {
        let track = [4, 24, 10];
        let mut file = ModelBuilder::new()
            .bone("root", None)
            .bone("child", Some(0))
            .sequence(SeqDesc {
                numframes: 3,
                numblends: 1,
                ..SeqDesc::default()
            })
            .x_track(&track)
            .build();
        let child = i32_at(&file, 144).unwrap() as usize + BONE_LEN;
        file[child + 64..child + 68].copy_from_slice(&100f32.to_le_bytes());
        // From 4 of the root to 100 + 24 of the child.
        assert_eq!(
            Model::file_bounds(&file),
            Ok(([-60.0, 0.0, 0.0], [60.0, 0.0, 0.0]))
        );
    }

    /// R_StudioAccumulateBoneVerts works in registers wider than a float: half of the smallest
    /// number is below the 0 of the box, though it is stored as -0, and the way between two numbers
    /// may be longer than any float.
    #[test]
    fn half_the_way_is_rounded_only_when_it_is_stored() {
        let bounds = |scale: f32, from: f32, track: &[i16]| {
            let mut file = with_vertices(tiny_mdl(track.len() as i32, Some(track)), &[[0.0; 3]]);
            let root = i32_at(&file, 144).unwrap() as usize;
            file[root + 64..root + 68].copy_from_slice(&from.to_le_bytes());
            file[root + 88..root + 92].copy_from_slice(&scale.to_le_bytes());
            let (mins, maxs) = Model::file_bounds(&file).unwrap();
            [mins[0].to_bits(), maxs[0].to_bits()]
        };
        let tiny = f32::from_bits(1);
        assert_eq!(bounds(tiny, 0.0, &[0, 1]), [(-0.0f32).to_bits(), 0]);
        let far = 3e38f32;
        let half = bounds(far, 0.0, &[-1, 1]);
        assert_eq!(half, [(-far).to_bits(), far.to_bits()]);
    }

    /// The game starts such a span again at its first value. Its last value needs none after it.
    #[test]
    fn a_span_with_more_values_than_frames_is_read_as_it_is() {
        let mut file = tiny_mdl(2, Some(&[4, 24, 10]));
        let values = [[3u8, 3], [4, 0], [24, 0], [10, 0]].concat();
        let span = file.windows(8).position(|w| w == values).unwrap();
        // One frame with three values, then the last frame: one value for three frames.
        file[span..span + 8].copy_from_slice(&[2, 1, 6, 0, 99, 0, 1, 3]);
        file.splice(span + 8.., [30, 0]);
        assert_eq!(
            Model::file_bounds(&file),
            Ok(([-12.0, 0.0, 0.0], [12.0, 0.0, 0.0]))
        );
    }

    /// The loops of R_StudioComputeBounds do not run for a count below zero.
    #[test]
    fn a_count_past_the_file_is_an_error_and_one_below_zero_is_none() {
        let file = with_vertices(tiny_mdl(1, None), &[[1.0; 3]]);
        let part = file.len() - 12 - SUBMODEL_LEN - BODYPART_LEN;
        for at in [204, part + 64, part + BODYPART_LEN + 80] {
            let with = |count: i32| {
                let mut file = file.clone();
                file[at..at + 4].copy_from_slice(&count.to_le_bytes());
                Model::file_bounds(&file)
            };
            assert!(with(i32::MAX).is_err(), "offset {at}");
            assert_eq!(with(-1), Ok(([0.0; 3], [0.0; 3])), "offset {at}");
        }
    }

    /// The consistency check takes the bounds of a model that the game could not use.
    #[test]
    fn damage_outside_the_vertices_and_the_bones_does_not_matter() {
        let whole = with_vertices(tiny_mdl(1, None), &[[1.0; 3]]);
        let mut file = whole.clone();
        // The version, and the number and the place of the hitboxes.
        for at in [4, 156, 160] {
            file[at..at + 4].copy_from_slice(&i32::MAX.to_le_bytes());
        }
        assert_eq!(Model::file_bounds(&file), Ok(([0.0; 3], [1.0; 3])));
        assert_eq!(Model::file_bounds(&file), Model::file_bounds(&whole));
        // No sequence has a frame, so nothing reads the bones.
        let mut file = with_vertices(tiny_mdl(0, None), &[[1.0; 3]]);
        file[144..148].copy_from_slice(&i32::MIN.to_le_bytes());
        assert_eq!(Model::file_bounds(&file), Ok(([1.0; 3], [1.0; 3])));
        // Nor does the place of the animations matter without a bone.
        let mut file = with_vertices(tiny_mdl(1, None), &[[1.0; 3]]);
        file[140..144].copy_from_slice(&0i32.to_le_bytes());
        let seq = i32_at(&file, 168).unwrap() as usize;
        file[seq + 124..seq + 128].copy_from_slice(&(-1i32).to_le_bytes());
        assert_eq!(Model::file_bounds(&file), Ok(([1.0; 3], [1.0; 3])));
    }

    /// The original adds the offset to the start of the file without a look at it: a table that
    /// starts in front of the file does not stop it when the fields that it reads are inside.
    #[test]
    fn a_table_may_start_in_front_of_the_file() {
        // One bodypart at -60: its number of submodels is the "version" at 4. The submodel is at
        // 16 then: its numbers are at 96 and 104.
        let mut file = with_vertices(tiny_mdl(0, None), &[[1.0; 3], [2.0; 3]]);
        let verts = file.len() - 24;
        file[208..212].copy_from_slice(&(-60i32).to_le_bytes());
        for (at, v) in [(4, 1), (96, 2), (104, verts as u32)] {
            file[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        assert_eq!(Model::file_bounds(&file), Ok(([1.0; 3], [2.0; 3])));
        // Further in front, the number itself is outside.
        file[208..212].copy_from_slice(&(-68i32).to_le_bytes());
        assert!(Model::file_bounds(&file).is_err());
    }
}
