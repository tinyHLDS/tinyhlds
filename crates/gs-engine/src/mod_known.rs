//! `mod_known`: the engine's table of every model file it has read, which lasts from map to map.

use std::sync::{Arc, Mutex};

use gs_proto::crc;
use gs_proto::text::Text as _;
use gs_studio::{Blocks, Model};

use crate::resources::ModelFiles;

/// `needload` of a model: in memory, to be read, and not asked for by this map.
pub const NL_PRESENT: u8 = 0;
pub const NL_NEEDS_LOADED: u8 = 1;
pub const NL_UNREFERENCED: u8 = 2;

/// The bytes of model files that may stay when a map did not ask for them: the default heap of the
/// engine, whose cache lets go of what was not used for the longest time.
const CACHE_MAX: usize = 0x280_0000;

/// What stays of the file of a studio or alias model, which the engine has in its cache.
#[derive(Clone)]
pub(crate) enum Kept {
    /// The whole file, of a model that has no shape.
    File(Arc<Vec<u8>>),
    Studio(Arc<KeptStudio>),
}

/// A studio model with what the server needs of its file. The meshes and the textures do not
/// stay: they are most of the file, and only a client draws them.
pub(crate) struct KeptStudio {
    pub(crate) model: Arc<Model>,
    pub(crate) files: Option<ModelFiles>,
    pub(crate) frames: i32,
}

struct Cached {
    kept: Kept,
    /// The length of the file.
    len: usize,
}

struct Known {
    name: String,
    needload: u8,
    /// `shouldCRC` and `initialCRC` of `mod_known_info`.
    track: bool,
    crc: Option<u32>,
    cache: Option<Cached>,
    alias: bool,
}

/// The table. Clones share it, so that a new server of the next map sees it.
#[derive(Clone, Default)]
pub struct ModKnown {
    table: Arc<Mutex<Vec<Known>>>,
    /// The animations of the models. Most player models have the same ones.
    blocks: Arc<Mutex<Blocks>>,
}

impl ModKnown {
    fn with<R>(&self, name: &str, track: bool, f: impl FnOnce(&mut Known) -> R) -> R {
        let mut table = self.table.lock().unwrap_or_else(|p| p.into_inner());
        let name = gs_proto::text::cut(name, 63);
        let at = table
            .iter()
            .position(|k| k.name.raw().eq_ignore_ascii_case(&name.raw()));
        let at = at.unwrap_or_else(|| {
            table.push(Known {
                name: name.to_string(),
                needload: NL_NEEDS_LOADED,
                track,
                crc: None,
                cache: None,
                alias: false,
            });
            table.len() - 1
        });
        f(&mut table[at])
    }

    /// Marks every model as not asked for, at the start of a map.
    pub fn clear_all(&self) {
        self.clear_all_over(CACHE_MAX);
    }

    /// With more than `max` bytes of files, those that the map before did not ask for go. Such
    /// a file is read again when a map needs it.
    fn clear_all_over(&self, max: usize) {
        let mut table = self.table.lock().unwrap_or_else(|p| p.into_inner());
        let cached = table.iter().filter_map(|k| k.cache.as_ref());
        let full = cached.map(|cached| cached.len).sum::<usize>() > max;
        for known in table.iter_mut().filter(|k| !k.alias) {
            if full && known.needload == NL_UNREFERENCED {
                known.cache = None;
            }
            known.needload = NL_UNREFERENCED;
        }
        drop(table);
        let mut blocks = self.blocks.lock().unwrap_or_else(|p| p.into_inner());
        blocks.drop_unused();
    }

    /// The model that is still in the cache, so that it is not read again.
    pub(crate) fn cached(&self, name: &str, track: bool) -> Option<Kept> {
        self.with(name, track, |known| {
            let cache = known.cache.as_ref().map(|cached| cached.kept.clone());
            if cache.is_some() {
                known.needload = NL_PRESENT;
            }
            cache
        })
    }

    /// Notes that `file` was read for `name`. True if the engine loads it now, and an error
    /// for a tracked file that is not the one of the first load.
    pub fn load(&self, name: &str, track: bool, file: &[u8]) -> Result<bool, String> {
        self.with(name, track, |known| {
            if known.needload == NL_PRESENT {
                return Ok(false);
            }
            if known.track {
                let crc = crc::crc32_process_buffer(crc::crc32_init(), file);
                if *known.crc.get_or_insert(crc) != crc {
                    return Err(format!(
                        "Mod_LoadModel: {} has been modified since starting the engine.  \
                         Consider running system diagnostics to check for faulty hardware.",
                        known.name
                    ));
                }
            }
            known.needload = NL_PRESENT;
            Ok(true)
        })
    }

    /// Keeps the file of an alias model, or of a studio model that has no shape.
    pub(crate) fn keep_file(&self, name: &str, file: &[u8]) {
        self.with(name, true, |known| {
            // A model from the cache comes here again.
            if known.cache.is_none() {
                known.cache = Some(Cached {
                    kept: Kept::File(Arc::new(file.to_vec())),
                    len: file.len(),
                });
                known.alias = file.starts_with(b"IDPO");
            }
        });
    }

    /// Keeps a studio model that was parsed from `file`.
    pub(crate) fn keep_studio(
        &self,
        name: &str,
        file: &[u8],
        mut model: Model,
        files: Option<ModelFiles>,
        frames: i32,
    ) -> Arc<KeptStudio> {
        model.share(&mut self.blocks.lock().unwrap_or_else(|p| p.into_inner()));
        let model = Arc::new(model);
        let studio = Arc::new(KeptStudio {
            model,
            files,
            frames,
        });
        self.with(name, true, |known| {
            known.cache = Some(Cached {
                kept: Kept::Studio(Arc::clone(&studio)),
                len: file.len(),
            });
            known.alias = false;
        });
        studio
    }

    /// The `*N` entries that the load of a brush model with `count` models makes.
    pub fn submodels(&self, count: usize) {
        for i in 1..count {
            self.with(&format!("*{i}"), false, |known| known.needload = NL_PRESENT);
        }
    }

    /// Each name with its `needload`, in the order of the first use.
    pub fn listing(&self) -> Vec<(String, u8)> {
        let table = self.table.lock().unwrap_or_else(|p| p.into_inner());
        table.iter().map(|k| (k.name.clone(), k.needload)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The files of models that no map asks for any more do not pile up over many maps.
    #[test]
    fn a_full_table_lets_go_of_the_files_the_last_map_did_not_use() {
        let known = ModKnown::default();
        let load = |name: &str| {
            let file = b"IDST1234";
            assert_eq!(known.load(name, true, file), Ok(true));
            known.keep_file(name, file);
        };
        load("a");
        load("b");
        known.clear_all_over(8);
        assert!(known.cached("b", true).is_some());
        known.clear_all_over(16);
        assert!(known.cached("b", true).is_some());
        known.clear_all_over(8);
        assert!(known.cached("a", true).is_none());
        assert!(known.cached("b", true).is_some());
        assert!(known.load("a", true, b"IDST other").is_err());
    }
}
