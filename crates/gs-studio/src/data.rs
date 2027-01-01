//! The bytes of a model file that a [`crate::Model`] keeps, in blocks that models can share.

use std::collections::HashSet;
use std::sync::Arc;

use crate::StudioError;

/// A block ends at the start of an animation, but not before it has this many bytes.
const MIN_BLOCK: usize = 4096;

/// A run of bytes and where it starts in the file.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Block {
    at: usize,
    bytes: Arc<[u8]>,
}

impl Block {
    fn array<const N: usize>(&self, off: usize) -> Option<[u8; N]> {
        let from = off.checked_sub(self.at)?;
        let bytes = self.bytes.get(from..from.checked_add(N)?)?;
        bytes.try_into().ok()
    }
}

/// The blocks of all models, so that equal ones are in memory once.
#[derive(Debug, Default)]
pub struct Blocks(HashSet<Arc<[u8]>>);

impl Blocks {
    /// Lets go of the blocks that no model holds any more.
    pub fn drop_unused(&mut self) {
        self.0.retain(|block| Arc::strong_count(block) > 1);
    }
}

/// The parts of a file, in order. Reading what is in none of them is an error.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FileData(Vec<Block>);

impl FileData {
    /// Copies `parts`, each with its place, in order. They are cut at some of the places `cuts`.
    pub(crate) fn new(parts: &[(usize, &[u8])], cuts: impl Iterator<Item = usize>) -> FileData {
        let mut cuts: Vec<usize> = cuts.collect();
        cuts.sort_unstable();
        let mut blocks = Vec::new();
        for &(start, bytes) in parts {
            let end = start + bytes.len();
            let mut at = start;
            for &cut in cuts.iter().chain([&end]) {
                if cut == end && cut > at || (at + MIN_BLOCK..end).contains(&cut) {
                    let bytes = Arc::from(&bytes[at - start..cut - start]);
                    blocks.push(Block { at, bytes });
                    at = cut;
                }
            }
        }
        FileData(blocks)
    }

    pub(crate) fn len(&self) -> usize {
        self.0.iter().map(|block| block.bytes.len()).sum()
    }

    /// Takes each block from `blocks` when it is there, and adds it when it is not.
    pub(crate) fn share(&mut self, blocks: &mut Blocks) {
        for block in &mut self.0 {
            match blocks.0.get(&block.bytes) {
                Some(same) => block.bytes = Arc::clone(same),
                None => {
                    blocks.0.insert(Arc::clone(&block.bytes));
                }
            }
        }
    }

    /// The last block that starts at or before `off`: the one with the byte there, if any has it.
    pub(crate) fn block(&self, off: usize) -> &Block {
        static NONE: std::sync::LazyLock<Block> = std::sync::LazyLock::new(|| Block {
            at: 0,
            bytes: Arc::new([]),
        });
        let after = self.0.partition_point(|block| block.at <= off);
        after.checked_sub(1).map_or(&*NONE, |i| &self.0[i])
    }

    /// `N` bytes at `off`, which wraps as the pointers of the original do, see `mdl::entry`.
    pub(crate) fn array<const N: usize>(&self, off: usize) -> Result<[u8; N], StudioError> {
        self.array_near(self.block(off as u32 as usize), off)
    }

    /// [`FileData::array`], faster for bytes that are in `near`.
    #[inline]
    pub(crate) fn array_near<const N: usize>(
        &self,
        near: &Block,
        off: usize,
    ) -> Result<[u8; N], StudioError> {
        let off = off as u32 as usize;
        match near.array(off) {
            Some(bytes) => Ok(bytes),
            None => self.array_apart(off),
        }
    }

    /// The bytes at `off` when they are in any block, or in more than one.
    #[cold]
    fn array_apart<const N: usize>(&self, off: usize) -> Result<[u8; N], StudioError> {
        let mut out = [0; N];
        for (i, byte) in out.iter_mut().enumerate() {
            let one = off.checked_add(i).and_then(|at| self.block(at).array(at));
            [*byte] = one.ok_or(StudioError::Truncated {
                offset: off,
                len: N,
            })?;
        }
        Ok(out)
    }

    pub(crate) fn i32_at(&self, off: usize) -> Result<i32, StudioError> {
        Ok(i32::from_le_bytes(self.array(off)?))
    }

    pub(crate) fn f32x3_at(&self, off: usize) -> Result<[f32; 3], StudioError> {
        let mut out = [0.0; 3];
        for (i, v) in out.iter_mut().enumerate() {
            *v = f32::from_le_bytes(self.array(off + 4 * i)?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testmodel::tiny_mdl;
    use crate::{BoneMatrix, Model, Pose};

    /// Two parts with a hole between them, as of a model whose meshes are left out.
    #[test]
    fn bytes_are_found_across_blocks_and_not_in_a_hole() {
        let bytes: Vec<u8> = (0..10_000u32).map(|i| i as u8).collect();
        let data = FileData::new(
            &[(0, &bytes[..9000]), (9500, &bytes[9500..])],
            [100, 5000, 5000, 9200, 20_000].into_iter(),
        );
        assert_eq!(data.0.len(), 3);
        assert_eq!(data.len(), 9500);
        for at in (0..8997).chain(9500..9997) {
            assert_eq!(data.array(at), Ok([0, 1, 2, 3].map(|i| bytes[at + i])));
        }
        for at in (8997..9500).chain(9997..10_010) {
            let gone = StudioError::Truncated { offset: at, len: 4 };
            assert_eq!(data.array::<4>(at), Err(gone));
        }
    }

    #[test]
    fn equal_models_hold_the_same_blocks() {
        let file = tiny_mdl(4, Some(&[1, 2, 3, 4]));
        let mut blocks = Blocks::default();
        let mut models = [0, 1].map(|_| Model::parse(&file).expect("a model"));
        for model in &mut models {
            model.share(&mut blocks);
        }
        let [a, b] = &models;
        assert!(Arc::ptr_eq(&a.data.0[0].bytes, &b.data.0[0].bytes));
        blocks.drop_unused();
        assert_eq!(blocks.0.len(), 1);
        drop(models);
        blocks.drop_unused();
        assert_eq!(blocks.0.len(), 0);
    }

    /// The parts that are left out are not missed: every model of the game stands the same at
    /// each frame of each sequence as with its whole file. Skipped without the game's files.
    #[test]
    fn the_game_models_pose_as_with_their_whole_file() {
        fn find(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for path in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = path.path();
                if path.is_dir() {
                    find(&path, out);
                } else if path.extension().is_some_and(|e| e == "mdl") {
                    out.push(path);
                }
            }
        }
        let Some(game) = std::env::var_os("TINYHLDS_GAME_DIR") else {
            eprintln!("skipped: TINYHLDS_GAME_DIR is not set");
            return;
        };
        let game = std::path::PathBuf::from(game);
        let mut paths = Vec::new();
        find(&game.join("models"), &mut paths);
        find(&game.join("../valve/models"), &mut paths);
        let (mut all, mut kept) = (0, 0);
        for path in paths {
            let file = std::fs::read(&path).expect("a model file");
            let Ok(model) = Model::parse(&file) else {
                continue;
            };
            let whole = Model {
                data: FileData::new(&[(0, &file)], std::iter::empty()),
                ..model.clone()
            };
            all += file.len();
            kept += model.kept_bytes();
            for i in 0..=4 {
                assert_eq!(model.attachment(i), whole.attachment(i));
            }
            assert_eq!(model.named_bounds(None), whole.named_bounds(None));
            for (sequence, seq) in model.sequences().iter().enumerate() {
                assert_eq!(
                    model.named_bounds(Some(sequence)),
                    whole.named_bounds(Some(sequence))
                );
                for event in 0..usize::try_from(seq.numevents).unwrap_or(0) {
                    let of = |m: &Model| m.animation_event(sequence, event);
                    assert_eq!(of(&model), of(&whole));
                }
                for step in 0..=8u8 {
                    let pose = Pose {
                        sequence: sequence as i32,
                        gaitsequence: sequence as i32,
                        frame: f32::from(step) * 32.0,
                        yaw: f32::from(step) * 20.0 - 80.0,
                        blending: [step * 31, 0],
                        angles: [0.0; 3],
                        origin: [0.0; 3],
                        controller: [step * 31; 4],
                        pitch: 128.0,
                        gaityaw: None,
                        drawn: None,
                    };
                    let bones = |m: &Model| {
                        let mut out = Vec::new();
                        let result = m.bone_transforms_into(&pose, &mut out);
                        let bits = |bone: &BoneMatrix| bone.map(|row| row.map(f32::to_bits));
                        (result, out.iter().map(bits).collect::<Vec<_>>())
                    };
                    assert_eq!(bones(&model), bones(&whole), "{} {pose:?}", path.display());
                }
            }
        }
        println!("{kept} of {all} bytes kept");
    }
}
