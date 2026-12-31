//! The resource list a client must have before it spawns.

use gs_proto::text::Text as _;
use std::collections::HashMap;
use std::io::{BufReader, Read, Seek, SeekFrom};

use gs_bsp::Bsp;
use gs_proto::strtools::{com_lines, com_parse};

use crate::decals::DecalList;
use crate::fs::GameFs;
use crate::precache::{PrecacheList, MAX_QPATH, RES_FATALIFMISSING};

/// `RESOURCE_MAX_COUNT`: the entries of the resource list.
pub const RESOURCE_MAX_COUNT: usize = 1 << 12;

/// The resources of a `.res` file: one in each line.
pub(crate) fn resource_lines(file: &[u8]) -> impl Iterator<Item = &[u8]> {
    com_lines(file.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(file)).filter_map(trim_resource_line)
}

/// The bytes up to the first NUL, where C code stops reading.
fn text_of(file: &[u8]) -> &[u8] {
    file.split(|&b| b == 0).next().unwrap_or_default()
}

fn trim_resource_line(line: &[u8]) -> Option<&[u8]> {
    let space = |&b: &u8| b <= b' ';
    let line = &line[line.iter().take_while(|b| space(b)).count()..];
    // A comment starts after a space, so models//foo.mdl is a name.
    let comment = line
        .windows(2)
        .enumerate()
        .position(|(i, two)| two == b"//" && (i == 0 || space(&line[i - 1])));
    let line = &line[..comment.unwrap_or(line.len())];
    let line = &line[..line.len() - line.iter().rev().take_while(|b| space(b)).count()];
    let name = match line {
        [b'"', name @ .., b'"'] => name,
        name => name,
    };
    (!name.is_empty()).then_some(name)
}

/// The line SV_CreateGenericResources prints for a name in a `.res` file that it refuses. Only
/// the last extension counts.
pub(crate) fn refusal(name: &str) -> Option<String> {
    let relative = "Can't precache resource with invalid relative path";
    if name.contains("..") {
        return Some(format!("{relative} {name}\n"));
    }
    if name.contains(':') {
        return Some(format!(
            "Can't precache resource with absolute path {name}\n"
        ));
    }
    if name.contains('\\') {
        return Some(format!("{relative} {name}\n"));
    }
    let (_, ext) = name.rsplit_once('.')?;
    matches!(ext, "cfg" | "lst" | "exe" | "vbs" | "com" | "bat" | "dll")
        .then(|| format!("Can't precache .{ext} files:  {name}\n"))
}

/// The files that a map's `maps/<map>_detail.txt` names, without their folder and extension:
/// the second of the four words of each texture.
pub(crate) fn detail_textures(file: &[u8]) -> Vec<String> {
    let data = text_of(file);
    let (mut pos, mut quotes) = (0, false);
    let mut next = || {
        let mut token = Vec::new();
        pos = com_parse(data, pos, &mut quotes, &mut token).unwrap_or(data.len());
        token
    };
    let mut names = Vec::new();
    loop {
        let texture = next();
        if texture.is_empty() {
            return names;
        }
        if texture[0] == b'{' {
            next(); // The rest of the name: `{` is a word of its own.
        }
        names.push(gs_proto::text::decode(&next()).into_owned());
        next();
        next();
    }
}

/// The `wad` key of the map's first entity.
pub(crate) fn wad_path(bsp: &Bsp) -> Option<&str> {
    let keys = &bsp.entities.first()?.keys;
    let mut words = keys.iter().flat_map(|(k, v)| [k.as_str(), v.as_str()]);
    words
        .by_ref()
        .take_while(|word| !word.starts_with('}'))
        .find(|word| *word == "wad")?;
    words.next()
}

/// A wad that a brush model reads its textures from.
pub(crate) struct Wad {
    pub(crate) name: String,
    /// Whether a client may have to download it. Every player has the others.
    pub(crate) listed: bool,
}

/// The wads of a `wad` key, in order.
pub(crate) fn wad_names(path: &str) -> Vec<Wad> {
    let path = &*gs_proto::text::cut(path, 1022);
    let mut wads = Vec::new();
    for wad in path.split(';').filter(|wad| !wad.is_empty()) {
        // COM_FileBase, then COM_DefaultExtension: `a/cs.v2.wad` becomes `cs.v2`.
        let file = wad.rsplit(['/', '\\']).next().unwrap_or_default();
        let base = file.rsplit_once('.').map_or(file, |(base, _)| base);
        let has_ext = base.rfind('.').is_some_and(|dot| dot > 0);
        let name = format!("{base}{}", if has_ext { "" } else { ".wad" });
        if base.contains("pldecal") || base.contains("tempdecal") {
            continue;
        }
        let known = ["halflife.wad", "xeno.wad", "decals.wad"]
            .iter()
            .any(|known| name.eq_ignore_ascii_case(known));
        wads.push(Wad {
            name,
            listed: !known,
        });
    }
    wads
}

/// The textures of the open wads (`lumpinfo`): the name, and whether its bytes are in the file.
#[derive(Default)]
pub(crate) struct WadLumps(HashMap<[u8; 16], bool>);

impl WadLumps {
    /// Opens `name` and adds its textures. The line for the console of a developer goes to
    /// `print`. The error is the text of Sys_Error.
    ///
    /// `wad_names` splits the key, and a hash table takes the place of the sorted list. The last
    /// 16 bytes of a directory entry are the name of the texture.
    pub(crate) fn open(
        &mut self,
        fs: &GameFs,
        name: &str,
        print: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        let Some(found) = fs.find_open(name) else {
            return Err(format!("TEX_InitFromWad: couldn't open {name}"));
        };
        let size = found.size();
        let Ok(mut file) = found.open() else {
            return Err(format!("TEX_InitFromWad: couldn't open {name}"));
        };
        print(format!("Using WAD File: {name}\n"));
        let short = |_| "SafeRead: File read failure".to_string();
        let mut header = [0; 12];
        file.read_exact(&mut header).map_err(short)?;
        if !header.starts_with(b"WAD2") && !header.starts_with(b"WAD3") {
            return Err(format!("TEX_InitFromWad: {name} isn't a wadfile"));
        }
        let int = |bytes: &[u8], at: usize| {
            i32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
        };
        // FS_Seek takes no place in front of the file, so the header is the last thing that was
        // read.
        let table = u64::try_from(int(&header, 8)).unwrap_or(header.len() as u64);
        file.seek(SeekFrom::Start(table)).map_err(short)?;
        let mut file = BufReader::new(file);
        for _ in 0..int(&header, 4) {
            let mut lump = [0; 32];
            file.read_exact(&mut lump).map_err(short)?;
            let start = u64::try_from(int(&lump, 0)).unwrap_or(0);
            let length = u64::try_from(int(&lump, 4)).unwrap_or(0);
            self.0
                .entry(cleanup_name(&lump[16..]))
                .or_insert(length == 0 || start + length <= size);
        }
        Ok(())
    }

    /// Looks for the textures that `bsp` keeps in wads. A server needs no pixels, so only the
    /// place of them is checked. The error is the text of Sys_Error.
    pub(crate) fn find_textures(
        &self,
        bsp: &Bsp,
        print: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        for texture in bsp.textures.iter().flatten().filter(|t| t.in_wad) {
            match self.0.get(&cleanup_name(&texture.name.raw())) {
                Some(true) => {}
                Some(false) => return Err("SafeRead: File read failure".to_string()),
                None => print(format!(
                    "WARNING: texture lump \"{}\" not found\n",
                    texture.name
                )),
            }
        }
        Ok(())
    }
}

/// The name of a texture as the wads are searched for it.
fn cleanup_name(name: &[u8]) -> [u8; 16] {
    let mut out = [0; 16];
    for (to, from) in out.iter_mut().zip(name.iter().take_while(|c| **c != 0)) {
        *to = from.to_ascii_uppercase();
    }
    out
}

/// The other files that a studio model uses, found when it is precached.
#[derive(Clone, Debug)]
pub(crate) struct ModelFiles {
    /// The textures are in a file of their own (`textureindex` is 0).
    pub(crate) textures_apart: bool,
    /// The files of the sequence groups, less the first, which is the model's own.
    pub(crate) seq_groups: Vec<String>,
    /// The sounds that its animations play (event 5004).
    pub(crate) sounds: Vec<String>,
}

/// The files of the studio model `file`, or None for another kind of model. The file can hold
/// any count and offset: reading ends with the bytes.
pub(crate) fn model_files(file: &[u8]) -> Option<ModelFiles> {
    const STUDIO_VERSION: i32 = 10;
    const SEQ_GROUP: usize = 104;
    const SEQ_DESC: usize = 176;
    const EVENT: usize = 76;
    const EVENT_SOUND: i32 = 5004;
    let int = |at: usize| {
        let bytes = file.get(at..at.checked_add(4)?)?;
        Some(i32::from_le_bytes(bytes.try_into().ok()?))
    };
    let text = |at: usize, len: usize| {
        let name = text_of(file.get(at..at.checked_add(len)?)?);
        Some(gs_proto::text::decode(name).into_owned())
    };
    // The records of a table: `count` and `index` are the header's fields.
    let table = |count: i32, index: i32, size: usize| {
        let start = usize::try_from(index).unwrap_or(file.len());
        let room = file.len().saturating_sub(start) / size;
        let count = usize::try_from(count).unwrap_or(0).min(room);
        (0..count).map(move |i| start + i * size)
    };
    if file.get(..4) != Some(b"IDST") {
        return None;
    }
    let mut files = ModelFiles {
        textures_apart: true,
        seq_groups: Vec::new(),
        sounds: Vec::new(),
    };
    // Mod_LoadStudioModel_internal, clears the header of another version.
    if int(4)? != STUDIO_VERSION {
        return Some(files);
    }
    files.textures_apart = int(184)? == 0;
    for at in table(int(172)?, int(176)?, SEQ_GROUP).skip(1) {
        files.seq_groups.extend(text(at + 32, 64));
    }
    files.seq_groups.retain(|name| !name.is_empty());
    // Sequences can share their events, so the whole file bounds the work of all of them.
    let mut left = file.len() / EVENT;
    for seq in table(int(164)?, int(168)?, SEQ_DESC) {
        for at in table(int(seq + 48)?, int(seq + 52)?, EVENT).take(left) {
            left -= 1;
            if int(at + 4) == Some(EVENT_SOUND) {
                files.sounds.extend(text(at + 12, 64));
            }
        }
    }
    files.sounds.retain(|name| !name.is_empty());
    Some(files)
}

pub(crate) fn move_checked_first(resources: &mut [Resource]) {
    let mut first = 0;
    for i in 0..resources.len() {
        if resources[i].flags & RES_CHECKFILE != 0 {
            resources.swap(i, first);
            first += 1;
        }
    }
}

/// `resourcetype_t`. The skin type is listed for the numbering only: this port never adds skins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResType {
    Sound = 0,
    Skin = 1,
    Model = 2,
    Decal = 3,
    Generic = 4,
    EventScript = 5,
}

impl ResType {
    /// The kind of a `resourcetype_t` number.
    pub(crate) fn from_wire(kind: i32) -> Option<Self> {
        [
            Self::Sound,
            Self::Skin,
            Self::Model,
            Self::Decal,
            Self::Generic,
            Self::EventScript,
        ]
        .get(usize::try_from(kind).ok()?)
        .copied()
    }
}

/// `RES_CHECKFILE`: the client must check this file's hash.
pub const RES_CHECKFILE: u8 = 1 << 7;
/// `RES_WASMISSING`.
pub const RES_WASMISSING: u8 = 1 << 1;

/// One entry of `resourcelist`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resource {
    pub kind: ResType,
    pub name: String,
    /// Size in bytes, or -1 when the file is not on the server.
    pub size: i32,
    pub flags: u8,
    pub index: usize,
    /// `rgucMD5_hash`: the file's MD5, set by the consistency transfer for a checked file.
    /// Stays zero when the file is missing (see `consistency::file_digest`).
    pub md5: [u8; 16],
    /// `rguc_reserved`, unmunged: the force type at byte 0 and the bounds after it, set by
    /// the consistency transfer. Sent munged with the spawn count (`signon::sendres_burst`).
    pub reserved: [u8; 32],
}

/// The precache lists a resource list is built from.
pub struct Lists<'a> {
    pub sounds: &'a PrecacheList,
    pub models: &'a PrecacheList,
    pub generic: &'a PrecacheList,
    pub decals: &'a DecalList,
    pub events: &'a PrecacheList,
}

/// Decal names come after the models, with the decal lump sizes. Sizes are read only when
/// `max_clients > 1`, as in the original. The generic files are indexed from 0.
pub fn create_resource_list(lists: &Lists<'_>, fs: &GameFs, max_clients: usize) -> Vec<Resource> {
    let mut out = resource_entries(lists, fs, max_clients);
    cut_names(&mut out);
    out
}

/// SV_AddResource_internal, cuts a name to fit `szFileName[MAX_QPATH]`, after the size was read
/// under the whole name.
pub(crate) fn cut_names(resources: &mut [Resource]) {
    for resource in resources {
        resource.name = gs_proto::text::cut(&resource.name, MAX_QPATH - 1).into_owned();
    }
}

/// The entries of `create_resource_list` as SV_AddResource is called with them.
pub(crate) fn resource_entries(
    lists: &Lists<'_>,
    fs: &GameFs,
    max_clients: usize,
) -> Vec<Resource> {
    let size_of = |path: &str| {
        if max_clients > 1 {
            fs.file_size(path)
        } else {
            0
        }
    };
    let mut out = Vec::new();

    for i in 0..lists.generic.len() {
        let name = lists.generic.name(i).unwrap_or_default();
        out.push(Resource {
            kind: ResType::Generic,
            name: name.to_string(),
            size: size_of(name),
            flags: RES_FATALIFMISSING,
            index: i,
            md5: [0; 16],
            reserved: [0; 32],
        });
    }

    // Sentence names share one "!" entry, added at the first sentence.
    let mut sentences_listed = false;
    for i in 1..lists.sounds.len() {
        let name = lists.sounds.name(i).unwrap_or_default();
        if name.starts_with('!') {
            if !sentences_listed {
                sentences_listed = true;
                out.push(Resource {
                    kind: ResType::Sound,
                    name: "!".to_string(),
                    size: 0,
                    flags: RES_FATALIFMISSING,
                    index: i,
                    md5: [0; 16],
                    reserved: [0; 32],
                });
            }
            continue;
        }
        out.push(Resource {
            kind: ResType::Sound,
            name: name.to_string(),
            size: if max_clients > 1 {
                fs.file_size(&format!("sound/{name}"))
            } else {
                0
            },
            flags: 0,
            index: i,
            md5: [0; 16],
            reserved: [0; 32],
        });
    }

    for i in 1..lists.models.len() {
        let name = lists.models.name(i).unwrap_or_default();
        let size = if max_clients > 1 && !name.starts_with('*') {
            fs.file_size(name)
        } else {
            0
        };
        out.push(Resource {
            kind: ResType::Model,
            name: name.to_string(),
            size,
            flags: lists.models.flags(i),
            index: i,
            md5: [0; 16],
            reserved: [0; 32],
        });
    }

    // SV_AddResource(t_decal,...): the decal names, after the models.
    for (i, decal) in lists.decals.entries().iter().enumerate() {
        out.push(Resource {
            kind: ResType::Decal,
            name: decal.name.clone(),
            size: decal.size,
            flags: 0,
            index: i,
            md5: [0; 16],
            reserved: [0; 32],
        });
    }

    for i in 1..lists.events.len() {
        let name = lists.events.name(i).unwrap_or_default();
        out.push(Resource {
            kind: ResType::EventScript,
            name: name.to_string(),
            size: size_of(name),
            flags: lists.events.flags(i),
            index: i,
            md5: [0; 16],
            reserved: [0; 32],
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::precache::{PrecacheList, MAX_EVENTS, MAX_GENERIC, MAX_MODELS, MAX_SOUNDS};

    fn empty_lists() -> (PrecacheList, PrecacheList, PrecacheList, PrecacheList) {
        (
            PrecacheList::new("sound", MAX_SOUNDS),
            PrecacheList::new("model", MAX_MODELS),
            PrecacheList::new("generic", MAX_GENERIC),
            PrecacheList::new("event", MAX_EVENTS),
        )
    }

    /// A line of a .res file is one path, with its spaces and its punctuation.
    // Test: Download.ResourceLineTrim
    #[test]
    fn a_line_of_a_res_file_is_one_path() {
        for (line, expected) in [
            ("models/model.mdl", Some("models/model.mdl")),
            // what COM_Parse used to shatter
            (
                "models/momoko/fangzi (3).mdl",
                Some("models/momoko/fangzi (3).mdl"),
            ),
            ("sound/cool song.wav", Some("sound/cool song.wav")),
            // whitespace, and CR from CRLF endings
            ("  models/model.mdl", Some("models/model.mdl")),
            ("models/model.mdl   ", Some("models/model.mdl")),
            ("\tmodels/a b.mdl\t\r", Some("models/a b.mdl")),
            // quoted paths
            ("\"models/a b.mdl\"", Some("models/a b.mdl")),
            // COM_Parse skipped comments for free
            ("// generated by ResGen", None),
            ("   // indented comment", None),
            ("", None),
            ("   \t  ", None),
            // trailing comments too
            ("models/model.mdl // keep this", Some("models/model.mdl")),
            (
                "models/a b.mdl\t// tab before comment",
                Some("models/a b.mdl"),
            ),
            (
                "\"models/a b.mdl\" // quoted, then a comment",
                Some("models/a b.mdl"),
            ),
            // ...but only at a token boundary
            ("models//foo.mdl", Some("models//foo.mdl")),
            (
                "models//foo.mdl // and a real comment",
                Some("models//foo.mdl"),
            ),
        ] {
            let name = trim_resource_line(line.as_bytes());
            assert_eq!(name, expected.map(str::as_bytes), "{line:?}");
        }
    }

    #[test]
    fn lists_come_out_in_original_order_with_one_sentence_entry() {
        let (mut sounds, mut models, generic, events) = empty_lists();
        models
            .push_raw("maps/t.bsp".into(), RES_FATALIFMISSING)
            .unwrap();
        models.push_raw("*1".into(), RES_FATALIFMISSING).unwrap();
        sounds.push_raw("!HEV_1".into(), 0).unwrap();
        sounds.push_raw("!HEV_2".into(), 0).unwrap();
        sounds.push_raw("a.wav".into(), 0).unwrap();
        let fs = GameFs::default();
        let out = create_resource_list(
            &Lists {
                sounds: &sounds,
                models: &models,
                generic: &generic,
                events: &events,
                decals: &DecalList::default(),
            },
            &fs,
            1,
        );
        let names: Vec<(&str, usize)> = out.iter().map(|r| (r.name.as_str(), r.index)).collect();
        assert_eq!(
            names,
            vec![("!", 1), ("a.wav", 3), ("maps/t.bsp", 1), ("*1", 2)]
        );
        assert_eq!(out[2].flags, RES_FATALIFMISSING);
        assert!(out.iter().all(|r| r.size == 0), "one player: no sizes");
    }

    #[test]
    fn decals_are_listed_after_models_and_before_events() {
        let (sounds, mut models, generic, mut events) = empty_lists();
        models
            .push_raw("maps/t.bsp".into(), RES_FATALIFMISSING)
            .unwrap();
        events
            .push_raw("events/fire.sc".into(), RES_FATALIFMISSING)
            .unwrap();
        let decals = DecalList::new(vec![
            crate::decals::Decal {
                name: "{bigshot".into(),
                size: 200,
            },
            crate::decals::Decal {
                name: "scorch2".into(),
                size: 300,
            },
        ]);
        let fs = GameFs::default();
        let out = create_resource_list(
            &Lists {
                sounds: &sounds,
                models: &models,
                generic: &generic,
                decals: &decals,
                events: &events,
            },
            &fs,
            1,
        );
        let kinds: Vec<(ResType, &str, i32, u8, usize)> = out
            .iter()
            .map(|r| (r.kind, r.name.as_str(), r.size, r.flags, r.index))
            .collect();
        assert_eq!(
            kinds,
            vec![
                (ResType::Model, "maps/t.bsp", 0, RES_FATALIFMISSING, 1),
                (ResType::Decal, "{bigshot", 200, 0, 0),
                (ResType::Decal, "scorch2", 300, 0, 1),
                (
                    ResType::EventScript,
                    "events/fire.sc",
                    0,
                    RES_FATALIFMISSING,
                    1
                ),
            ]
        );
    }

    #[test]
    fn with_several_players_missing_files_have_size_minus_one() {
        let (sounds, mut models, generic, events) = empty_lists();
        models
            .push_raw("maps/t.bsp".into(), RES_FATALIFMISSING)
            .unwrap();
        models.push_raw("*1".into(), RES_FATALIFMISSING).unwrap();
        let fs = GameFs::new(vec![std::path::PathBuf::from("/nonexistent-tinyhlds")]);
        let out = create_resource_list(
            &Lists {
                sounds: &sounds,
                models: &models,
                generic: &generic,
                events: &events,
                decals: &DecalList::default(),
            },
            &fs,
            8,
        );
        assert_eq!(out[0].size, -1);
        assert_eq!(out[1].size, 0, "submodels have no file");
    }

    #[test]
    fn a_long_sound_name_is_cut_to_63_bytes() {
        let (mut sounds, models, generic, events) = empty_lists();
        sounds.push_raw("s".repeat(80), 0).unwrap();
        let out = create_resource_list(
            &Lists {
                sounds: &sounds,
                models: &models,
                generic: &generic,
                events: &events,
                decals: &DecalList::default(),
            },
            &GameFs::default(),
            8,
        );
        assert_eq!(out[0].name, "s".repeat(63));
    }

    #[test]
    fn event_scripts_are_listed_last_as_event_resources() {
        let (sounds, models, generic, mut events) = empty_lists();
        events
            .push_raw("events/fire.sc".into(), RES_FATALIFMISSING)
            .unwrap();
        let fs = GameFs::new(vec![std::path::PathBuf::from("/nonexistent-tinyhlds")]);
        let out = create_resource_list(
            &Lists {
                sounds: &sounds,
                models: &models,
                generic: &generic,
                events: &events,
                decals: &DecalList::default(),
            },
            &fs,
            8,
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].kind, ResType::EventScript);
        assert_eq!(out[0].index, 1);
        assert_eq!(out[0].size, -1);
        assert_eq!(out[0].flags, RES_FATALIFMISSING);
    }

    /// TEX_InitFromWad opens each candidate through FS_Open, which keeps looking after a permission
    /// failure.
    #[cfg(unix)]
    #[test]
    fn a_wad_open_falls_through_an_unreadable_loose_copy_to_a_pak() {
        use std::os::unix::fs::PermissionsExt;

        let base = std::env::temp_dir().join(format!("tinyhlds-wad-open-{}", std::process::id()));
        let (first, later) = (base.join("first"), base.join("later"));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&later).unwrap();
        let loose = first.join("decals.wad");
        std::fs::write(&loose, b"not a wad").unwrap();
        std::fs::set_permissions(&loose, std::fs::Permissions::from_mode(0o000)).unwrap();

        let wad = [
            b"WAD3".as_slice(),
            &0i32.to_le_bytes(),
            &12i32.to_le_bytes(),
        ]
        .concat();
        let directory = 12 + wad.len();
        let mut pak = b"PACK".to_vec();
        pak.extend((directory as i32).to_le_bytes());
        pak.extend(64i32.to_le_bytes());
        pak.extend(&wad);
        let mut entry = [0; 64];
        entry[..10].copy_from_slice(b"decals.wad");
        entry[56..60].copy_from_slice(&12i32.to_le_bytes());
        entry[60..64].copy_from_slice(&(wad.len() as i32).to_le_bytes());
        pak.extend(entry);
        std::fs::write(later.join("pak0.pak"), pak).unwrap();

        assert!(
            std::fs::File::open(&loose).is_err(),
            "the test needs fopen to fail"
        );
        let mut lumps = WadLumps::default();
        assert!(lumps
            .open(&GameFs::new(vec![first, later]), "decals.wad", &mut |_| ())
            .is_ok());
        std::fs::set_permissions(&loose, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::remove_dir_all(base).unwrap();
    }
}
