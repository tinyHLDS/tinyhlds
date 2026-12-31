//! The decal list: the `sv_decalnames` table of the original, which `Decal_Init` fills from
//! decals.wad and `Draw_DecalName` and `Draw_DecalSize` read.

use std::fmt;

use crate::cvars::Cvars;
use crate::fs::GameFs;

/// `MAX_BASE_DECALS`: decal slots the list holds.
pub const MAX_BASE_DECALS: usize = 512;

/// One decal of the list: its lowercased lump name and the size of its WAD lump.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decal {
    pub name: String,
    /// The lump's size in bytes, which the resource list sends as the resource size.
    pub size: i32,
}

/// The decal list, indexed from 0 as `sv_decalnames` is. Index `i` is the decal
/// index that `PF_DecalIndex` returns and `svc_temp_entity` sends.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DecalList {
    entries: Vec<Decal>,
}

impl DecalList {
    /// A list of `entries`, in index order.
    pub fn new(entries: Vec<Decal>) -> Self {
        DecalList { entries }
    }

    /// Number of decals, `sv_decalnamecount` in the original.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The decal at `index`, or `None` past the end.
    pub fn get(&self, index: usize) -> Option<&Decal> {
        self.entries.get(index)
    }

    /// All decals, in index order.
    pub fn entries(&self) -> &[Decal] {
        &self.entries
    }

    /// Cuts each name to the 15 characters that `sv_decalnames` has room for.
    pub(crate) fn cut_names(&mut self) {
        for decal in &mut self.entries {
            decal.name = gs_proto::text::cut(&decal.name, 15).into_owned();
        }
    }

    /// Case-insensitive lookup behind PF_DecalIndex: the index of the first decal whose name
    /// matches `name` case-insensitively, or None.
    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.entries
            .iter()
            .position(|d| d.name.eq_ignore_ascii_case(name))
    }
}

/// Why a decals.wad cannot be read. The original stops with `Sys_Error` on either.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WadError {
    /// The file does not start with the WAD3 identification.
    NotWad3,
    /// The lump directory runs past the end of the file.
    Truncated,
}

impl fmt::Display for WadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WadError::NotWad3 => {
                f.write_str("Draw_CacheWadInitFromFile: Wad file decals.wad doesn't have WAD3 id")
            }
            WadError::Truncated => {
                write!(f, "decals.wad: lump directory past the end of the file")
            }
        }
    }
}

/// Bytes of a `wadinfo_t`: identification, numlumps, infotableofs.
const WAD_HEADER_LEN: usize = 12;
/// Bytes of a `lumpinfo_t`: filepos, disksize, size, type, compression, pad1, pad2, name[16].
const LUMP_LEN: usize = 32;

/// The lumps of a WAD3 file in directory order. Names are lowercased and cut at the first NUL.
/// Each size is `lumpinfo_t::size`.
pub fn read_wad3(bytes: &[u8]) -> Result<Vec<Decal>, WadError> {
    if bytes.len() < WAD_HEADER_LEN || &bytes[..4] != b"WAD3" {
        return Err(WadError::NotWad3);
    }
    let numlumps = le_i32(bytes, 4);
    if numlumps <= 0 {
        // The loop over the lumps does not run, wherever the directory is.
        return Ok(Vec::new());
    }
    let numlumps = numlumps as usize;
    // FS_Seek takes no place in front of the file, so the header is the last thing that was read.
    let table = usize::try_from(le_i32(bytes, 8)).unwrap_or(WAD_HEADER_LEN);
    let end = table
        .checked_add(numlumps.checked_mul(LUMP_LEN).ok_or(WadError::Truncated)?)
        .ok_or(WadError::Truncated)?;
    if end > bytes.len() {
        return Err(WadError::Truncated);
    }
    Ok((0..numlumps)
        .map(|i| {
            let at = table + i * LUMP_LEN;
            let name = &bytes[at + 16..at + LUMP_LEN];
            let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            Decal {
                name: gs_proto::text::decode(&name[..len].to_ascii_lowercase()).into_owned(),
                size: le_i32(bytes, at + 8),
            }
        })
        .collect())
}

/// Looks for the two wads that the engine loads at its start. Their pictures are for a client, but
/// a server without a gfx.wad ends here. The error is the text of Sys_Error.
pub fn load_start_wads(cvars: &mut Cvars, fs: &GameFs) -> Result<(), String> {
    for (slot, name) in ["gfx.wad", "fonts.wad"].into_iter().enumerate() {
        let Ok(file) = fs.read(name) else {
            if slot == 0 {
                return Err(format!("W_LoadWadFile: couldn't load {name}"));
            }
            cvars
                .log_mut()
                .print(&format!("WARNING:  W_LoadWadFile, couldn't load {name}\n"));
            continue;
        };
        if !file.starts_with(b"WAD3") {
            return Err(format!(
                "W_LoadWadFile: Wad file {name} doesn't have WAD3 id"
            ));
        }
    }
    Ok(())
}

/// `svc_temp_entity`.
pub const SVC_TEMP_ENTITY: u8 = 23;
/// `TE_BSPDECAL`, the temp entity inside `svc_temp_entity`.
pub const TE_BSPDECAL: u8 = 13;

/// The body of the `svc_temp_entity` that PF_StaticDecal writes to the sign-on buffer, after the
/// svc byte: TE_BSPDECAL, the origin as three coords, the decal index and the entity as shorts, and
/// the model index as a short only when `entity` is not the world.
pub fn static_decal_body(
    origin: [f32; 3],
    decal_index: i32,
    entity: u16,
    model_index: i32,
) -> Vec<u8> {
    let mut body = vec![TE_BSPDECAL];
    for f in origin {
        body.extend_from_slice(&crate::sound::coord(f));
    }
    body.extend_from_slice(&(decal_index as i16).to_le_bytes());
    body.extend_from_slice(&(entity as i16).to_le_bytes());
    if entity != 0 {
        body.extend_from_slice(&(model_index as i16).to_le_bytes());
    }
    body
}

fn le_i32(b: &[u8], at: usize) -> i32 {
    i32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// Over the wads Decal_Init loads in order (DEFAULTGAME, then GAME). The first wad is the list as
/// it is. Each later wad merges into it: the base lumps and then the wad's lumps go through
/// `replace_or_prepend`, so the merged list comes out in reverse of the base order, with a name the
/// later wad has replaced kept in its old place.
pub fn merge_wads(wads: Vec<Vec<Decal>>) -> DecalList {
    let mut wads = wads.into_iter();
    let Some(mut list) = wads.next() else {
        return DecalList::default();
    };
    for wad in wads {
        let mut merged = Vec::new();
        for lump in list.into_iter().chain(wad) {
            replace_or_prepend(&mut merged, lump);
        }
        list = merged;
    }
    DecalList::new(list)
}

/// A lump with a matching name
/// (case-insensitive) replaces the old one in place. Otherwise it goes to the head.
fn replace_or_prepend(list: &mut Vec<Decal>, lump: Decal) {
    match list
        .iter_mut()
        .find(|d| d.name.eq_ignore_ascii_case(&lump.name))
    {
        Some(slot) => *slot = lump,
        None => list.insert(0, lump),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decal(name: &str, size: i32) -> Decal {
        Decal {
            name: name.to_string(),
            size,
        }
    }

    #[test]
    fn wad_lumps_come_out_lowercased_in_directory_order() {
        let got = read_wad3(&wad3_named(&[("{BIGSHOT", 111), ("Scorch2", 222)])).unwrap();
        assert_eq!(got, vec![decal("{bigshot", 111), decal("scorch2", 222)]);
    }

    /// Draw_DecalSize gives the number of the file. MSG_WriteBits makes all ones of it in the list
    /// of resources, as of every number that is too long.
    #[test]
    fn a_lump_keeps_a_size_below_zero() {
        let got = read_wad3(&wad3_named(&[("scorch1", -2)])).unwrap();
        assert_eq!(got[0].size, -2);
    }

    /// The loop over the lumps does not run, so nothing looks at the directory.
    #[test]
    fn a_count_of_zero_or_below_gives_no_lumps_wherever_the_directory_is() {
        for count in [0, -1, i32::MIN] {
            for directory in [12, -1, i32::MAX] {
                let mut wad = wad3_named(&[("scorch1", 1)]);
                wad[4..8].copy_from_slice(&i32::to_le_bytes(count));
                wad[8..12].copy_from_slice(&i32::to_le_bytes(directory));
                assert_eq!(read_wad3(&wad), Ok(Vec::new()), "{count} at {directory}");
            }
        }
    }

    /// FS_Seek takes no place in front of the file, so the lumps are read where the header ends.
    #[test]
    fn a_directory_in_front_of_the_file_is_read_after_the_header() {
        let mut wad = wad3_named(&[("scorch1", 1)]);
        wad[8..12].copy_from_slice(&(-1i32).to_le_bytes());
        assert_eq!(read_wad3(&wad), Ok(vec![decal("scorch1", 1)]));
    }

    /// A WAD3 file built from (name, size) lumps, the directory right after the header.
    fn wad3_named(lumps: &[(&str, i32)]) -> Vec<u8> {
        let mut out = b"WAD3".to_vec();
        out.extend_from_slice(&(lumps.len() as i32).to_le_bytes());
        out.extend_from_slice(&12i32.to_le_bytes()); // infotableofs
        for (name, size) in lumps {
            out.extend_from_slice(&[0; 8]); // filepos, disksize
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&[0; 4]); // type, compression, pad1, pad2
            let mut field = [0u8; 16];
            field[..name.len()].copy_from_slice(name.as_bytes());
            out.extend_from_slice(&field);
        }
        out
    }

    #[test]
    fn a_file_without_wad3_or_with_a_short_directory_is_refused() {
        assert_eq!(read_wad3(b"WAD2\0\0\0\0\0\0\0\0"), Err(WadError::NotWad3));
        assert_eq!(read_wad3(b"WAD3"), Err(WadError::NotWad3));
        let mut short = wad3_named(&[("a", 1)]);
        short.truncate(short.len() - 1);
        assert_eq!(read_wad3(&short), Err(WadError::Truncated));
    }

    #[test]
    fn merge_reverses_the_base_and_replaces_in_place() {
        let base = vec![decal("a", 1), decal("b", 2)];
        let over = vec![decal("b", 9), decal("c", 3)];
        let list = merge_wads(vec![base, over]);
        assert_eq!(
            list.entries(),
            &[decal("c", 3), decal("b", 9), decal("a", 1)]
        );
    }

    #[test]
    fn one_wad_is_taken_as_it_is() {
        let list = merge_wads(vec![vec![decal("a", 1), decal("b", 2)]]);
        assert_eq!(list.entries(), &[decal("a", 1), decal("b", 2)]);
        assert!(merge_wads(Vec::new()).is_empty());
    }

    #[test]
    fn lookup_ignores_case_and_misses_give_none() {
        let list = DecalList::new(vec![decal("{bigshot", 1), decal("scorch2", 2)]);
        assert_eq!(list.index_of("SCORCH2"), Some(1));
        assert_eq!(list.index_of("{BigShot"), Some(0));
        assert_eq!(list.index_of("nope"), None);
    }

    #[test]
    fn static_decal_body_for_the_world_stops_after_the_entity() {
        let body = static_decal_body([1.0, 2.0, -3.0], 5, 0, 9);
        assert_eq!(body, [TE_BSPDECAL, 8, 0, 16, 0, 0xE8, 0xFF, 5, 0, 0, 0][..]);
    }

    #[test]
    fn static_decal_body_on_an_entity_adds_the_model_index() {
        let body = static_decal_body([0.0, 0.0, 0.0], 2, 3, 7);
        assert_eq!(body, [TE_BSPDECAL, 0, 0, 0, 0, 0, 0, 2, 0, 3, 0, 7, 0][..]);
    }
}
