//! The per-map consistency list: the files a client must match, added by the game's
//! precache (`ForceUnmodified`), and the transfer that marks the resources it names.

use gs_hooks::surface::ForceType;
use gs_proto::munge::com_munge;

use crate::fs::GameFs;
use crate::resources::{ResType, Resource, RES_CHECKFILE};

/// `MAX_CONSISTENCY_LIST`.
pub const MAX_CONSISTENCY_LIST: usize = 512;

/// Byte offsets of the bounds in a resource's reserved block.
const CONSISTENCY_MINS_OFFSET: usize = 1;
const CONSISTENCY_MAXS_OFFSET: usize = 13;

/// One `consistency_t` entry.
#[derive(Clone, Debug, PartialEq)]
pub struct Consistency {
    pub name: String,
    pub kind: ForceType,
    pub mins: [f32; 3],
    pub maxs: [f32; 3],
}

/// Why a `force_unmodified` call adds nothing. Both are the C's Host_Error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForceError {
    /// The name is empty.
    EmptyName,
    /// The list already holds `MAX_CONSISTENCY_LIST` entries.
    Full,
}

/// The consistency list of one map, in the order the game added the files.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConsistencyList {
    entries: Vec<Consistency>,
}

impl ConsistencyList {
    pub fn entries(&self) -> &[Consistency] {
        &self.entries
    }

    /// The entry for `name`, compared without case as `Q_stricmp` does.
    pub fn find(&self, name: &str) -> Option<&Consistency> {
        self.entries
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(name))
    }

    /// A name already in
    /// the list keeps its first entry.
    pub fn force(
        &mut self,
        kind: ForceType,
        mins: [f32; 3],
        maxs: [f32; 3],
        name: &str,
    ) -> Result<(), ForceError> {
        if name.is_empty() {
            return Err(ForceError::EmptyName);
        }
        if self.find(name).is_some() {
            return Ok(());
        }
        if self.entries.len() >= MAX_CONSISTENCY_LIST {
            return Err(ForceError::Full);
        }
        self.entries.push(Consistency {
            name: name.to_string(),
            kind,
            mins,
            maxs,
        });
        Ok(())
    }
}

/// The wire value of a force type: `FORCE_TYPE`.
fn force_value(kind: ForceType) -> u8 {
    match kind {
        ForceType::ExactFile => 0,
        ForceType::ModelSameBounds => 1,
        ForceType::ModelSpecifyBounds => 2,
        ForceType::ModelSpecifyBoundsIfAvail => 3,
    }
}

/// The mins and maxs that a resource's reserved block asks for.
pub(crate) fn consistency_bounds(reserved: &[u8; 32]) -> ([f32; 3], [f32; 3]) {
    let bounds = |offset: usize| {
        std::array::from_fn(|i| {
            let at = offset + 4 * i;
            f32::from_bits(u32::from_le_bytes(std::array::from_fn(|b| {
                reserved[at + b]
            })))
        })
    };
    (
        bounds(CONSISTENCY_MINS_OFFSET),
        bounds(CONSISTENCY_MAXS_OFFSET),
    )
}

fn set_bounds(reserved: &mut [u8; 32], mins: [f32; 3], maxs: [f32; 3]) {
    for (i, v) in mins.iter().enumerate() {
        let at = CONSISTENCY_MINS_OFFSET + 4 * i;
        reserved[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    for (i, v) in maxs.iter().enumerate() {
        let at = CONSISTENCY_MAXS_OFFSET + 4 * i;
        reserved[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
}

/// The block stays unmunged here: the munge is applied
/// when the block is sent (`wire_reserved`).
/// False when the model at `path` gives no bounds. The C ends the game there with Host_Error;
/// here the block stays empty, and the file is checked by its hash.
fn setup_model(reserved: &mut [u8; 32], entry: &Consistency, path: &str, fs: &GameFs) -> bool {
    let (mins, maxs) = match entry.kind {
        ForceType::ExactFile => return true,
        ForceType::ModelSameBounds => match studio_bounds(path, fs) {
            Some(bounds) => bounds,
            None => return false,
        },
        ForceType::ModelSpecifyBounds | ForceType::ModelSpecifyBoundsIfAvail => {
            (entry.mins, entry.maxs)
        }
    };
    set_bounds(reserved, mins, maxs);
    reserved[0] = force_value(entry.kind);
    true
}

fn studio_bounds(path: &str, fs: &GameFs) -> Option<([f32; 3], [f32; 3])> {
    if !path.contains("models") || !path.contains(".mdl") {
        return None;
    }
    gs_studio::Model::file_bounds(&fs.read(path).ok()?).ok()
}

/// It has no `seed`, which no caller gives. The file of the game folder (the path id GAMECONFIG)
/// goes first. A missing file, or an empty one, gives no digest, and the caller keeps the hash
/// it had (zero for a new resource), as the C leaves `digest` unwritten when it returns 0.
fn file_digest(fs: &GameFs, path: &str) -> Option<[u8; 16]> {
    let bytes = match fs.read_game_config(path).ok()? {
        Some(bytes) => bytes,
        None => fs.read(path).ok()?,
    };
    if bytes.is_empty() {
        return None;
    }
    Some(gs_proto::md5::md5(&bytes))
}

/// The reserved block as the resource list sends it. None when the block is all zero, which sends
/// the absent bit. Otherwise the block is munged with the spawn count the client was sent, as
/// COM_Munge does in the original.
pub fn wire_reserved(reserved: &[u8; 32], spawncount: u32) -> Option<[u8; 32]> {
    if reserved.iter().all(|&b| b == 0) {
        return None;
    }
    let mut out = *reserved;
    com_munge(&mut out, spawncount as i32);
    Some(out)
}

/// Each resource whose name
/// is in the list gets RES_CHECKFILE, its MD5, and for a model its reserved block. A sound
/// is hashed under `sound/`.
/// Not ported: the C skips a resource already flagged RES_CUSTOM|RES_REQUESTED|RES_UNK_6.
/// This port never sets those flags.
///
/// Gives the models whose bounds could not be read.
pub fn transfer(list: &ConsistencyList, resources: &mut [Resource], fs: &GameFs) -> Vec<String> {
    let mut no_bounds = Vec::new();
    for r in resources.iter_mut() {
        if r.flags & RES_CHECKFILE != 0 {
            continue;
        }
        let Some(entry) = list.find(&r.name) else {
            continue;
        };
        r.flags |= RES_CHECKFILE;
        let path = match r.kind {
            ResType::Sound => format!("sound/{}", r.name),
            _ => r.name.clone(),
        };
        if let Some(digest) = file_digest(fs, &path) {
            r.md5 = digest;
        }
        if r.kind == ResType::Model && !setup_model(&mut r.reserved, entry, &path, fs) {
            no_bounds.push(path);
        }
    }
    no_bounds
}

#[cfg(test)]
mod tests {
    use super::*;
    use gs_proto::munge::com_unmunge;
    use std::path::PathBuf;

    fn model(name: &str) -> Resource {
        Resource {
            kind: ResType::Model,
            name: name.into(),
            size: 0,
            flags: 0,
            index: 1,
            md5: [0; 16],
            reserved: [0; 32],
        }
    }

    fn missing_fs() -> GameFs {
        GameFs::new(vec![PathBuf::from("/nonexistent-tinyhlds-consistency")])
    }

    /// PF_ForceUnmodified: a name is matched with Q_stricmp.
    #[test]
    fn force_keeps_one_entry_for_a_name_in_any_case() {
        let mut list = ConsistencyList::default();
        let zero = [0.0; 3];
        list.force(ForceType::ExactFile, zero, zero, "models/Player.mdl")
            .unwrap();
        list.force(ForceType::ExactFile, zero, zero, "MODELS/player.MDL")
            .unwrap();
        assert_eq!(list.entries().len(), 1);
        assert_eq!(list.entries()[0].name, "models/Player.mdl");
    }

    /// PF_ForceUnmodified: the 513th entry is the C's overflow.
    #[test]
    fn list_is_full_at_512_entries() {
        let mut list = ConsistencyList::default();
        let zero = [0.0; 3];
        for i in 0..MAX_CONSISTENCY_LIST {
            list.force(ForceType::ExactFile, zero, zero, &format!("f{i}.wav"))
                .unwrap();
        }
        assert_eq!(
            list.force(ForceType::ExactFile, zero, zero, "extra.wav"),
            Err(ForceError::Full)
        );
        assert!(list
            .force(ForceType::ExactFile, zero, zero, "F7.WAV")
            .is_ok());
    }

    /// PF_ForceUnmodified: an empty name is the C's Host_Error.
    #[test]
    fn empty_name_is_rejected() {
        let mut list = ConsistencyList::default();
        let zero = [0.0; 3];
        assert_eq!(
            list.force(ForceType::ExactFile, zero, zero, ""),
            Err(ForceError::EmptyName)
        );
        assert!(list.entries().is_empty());
    }

    /// SV_TransferConsistencyInfo_internal: only the listed resources get RES_CHECKFILE. A file
    /// that is not on the server keeps a zero hash.
    #[test]
    fn transfer_flags_exactly_the_listed_resources() {
        let mut list = ConsistencyList::default();
        let zero = [0.0; 3];
        list.force(ForceType::ExactFile, zero, zero, "a.wav")
            .unwrap();
        list.force(ForceType::ExactFile, zero, zero, "models/p.mdl")
            .unwrap();
        let mut sound = model("a.wav");
        sound.kind = ResType::Sound;
        let mut resources = vec![sound, model("models/p.mdl"), model("models/other.mdl")];
        transfer(&list, &mut resources, &missing_fs());
        let flags: Vec<bool> = resources
            .iter()
            .map(|r| r.flags & RES_CHECKFILE != 0)
            .collect();
        assert_eq!(flags, vec![true, true, false]);
        assert_eq!(resources[0].md5, [0; 16], "missing file keeps a zero hash");
    }

    /// SV_SetupModelConsistency: the specified bounds, then the type at byte 0, munged with the
    /// spawn count. Un-munging gives back the type and the bounds. The un-munge is gs_proto's
    /// COM_UnMunge port, already checked against original bytes.
    #[test]
    fn specified_bounds_un_munge_to_type_and_bounds() {
        let mut list = ConsistencyList::default();
        let mins = [-16.0, -16.0, -36.0];
        let maxs = [16.0, 16.0, 36.0];
        list.force(ForceType::ModelSpecifyBounds, mins, maxs, "models/p.mdl")
            .unwrap();
        let mut resources = vec![model("models/p.mdl")];
        transfer(&list, &mut resources, &missing_fs());

        let mut wire = wire_reserved(&resources[0].reserved, 7).expect("a set block");
        com_unmunge(&mut wire, 7);
        assert_eq!(wire[0], 2, "force_model_specifybounds");
        let read = |at: usize| f32::from_le_bytes(wire[at..at + 4].try_into().unwrap());
        for i in 0..3 {
            assert_eq!(read(1 + 4 * i), mins[i]);
            assert_eq!(read(13 + 4 * i), maxs[i]);
        }
        assert!(wire[25..].iter().all(|&b| b == 0));
    }

    /// The bounds come from the model file. Without them the block stays empty, and the model is
    /// named for the console.
    #[test]
    fn same_bounds_come_from_the_model_file() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/consistency-models");
        std::fs::create_dir_all(root.join("models")).unwrap();
        let file = gs_studio::testmodel::tiny_mdl(3, Some(&[4, 24, 10]));
        std::fs::write(root.join("models/p.mdl"), file).unwrap();
        std::fs::write(root.join("models/cut.mdl"), b"IDST").unwrap();
        let mut list = ConsistencyList::default();
        let names = ["models/p.mdl", "models/cut.mdl", "models/gone.mdl"];
        for name in names {
            let zero = [0.0; 3];
            list.force(ForceType::ModelSameBounds, zero, zero, name)
                .unwrap();
        }
        let mut resources = names.map(model);
        let no_bounds = transfer(&list, &mut resources, &GameFs::new(vec![root]));
        assert_eq!(no_bounds, names[1..]);
        assert_eq!(resources[0].reserved[0], 1, "force_model_samebounds");
        assert_eq!(
            consistency_bounds(&resources[0].reserved),
            ([-10.0, 0.0, 0.0], [10.0, 0.0, 0.0])
        );
        assert!(resources[1..].iter().all(|r| r.reserved == [0; 32]));
    }

    /// MD5_Hash_File: the file of the game folder (GAMECONFIG) goes before the one of `cstrike_hd`,
    /// which a plain read takes first. An empty one gives no hash at all.
    #[test]
    fn the_hash_is_of_the_file_in_the_game_folder() {
        let base =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/consistency-hd");
        for (dir, name, text) in [
            ("cstrike_hd", "a.txt", "hd"),
            ("cstrike", "a.txt", "game"),
            ("cstrike_hd", "b.txt", "hd"),
            ("cstrike_hd", "c.txt", "hd"),
            ("cstrike", "c.txt", ""),
        ] {
            std::fs::create_dir_all(base.join(dir)).unwrap();
            std::fs::write(base.join(dir).join(name), text).unwrap();
        }
        let fs = GameFs::of_game(&base.join("cstrike"));
        let md5 = |text: &str| Some(gs_proto::md5::md5(text.as_bytes()));
        assert_eq!(file_digest(&fs, "a.txt"), md5("game"));
        assert_eq!(file_digest(&fs, "b.txt"), md5("hd"));
        assert_eq!(file_digest(&fs, "c.txt"), None);
    }

    #[test]
    fn an_all_zero_block_sends_the_absent_bit() {
        assert_eq!(wire_reserved(&[0; 32], 7), None);
    }
}
