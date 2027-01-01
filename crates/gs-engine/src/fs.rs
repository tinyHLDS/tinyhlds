//! Game-relative file access: a search path of game folders, first hit wins.

use gs_proto::text::{self, Text as _};
use std::borrow::Cow;
use std::cell::LazyCell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use gs_proto::netchan::{FileSource, Files};
use gs_proto::strtools::com_parse;
use gs_proto::winname;

use crate::fs_os::{self, read_at};

static NAV_TEMP_FILE: AtomicU64 = AtomicU64::new(0);
const NAV_TEMP_FILE_ATTEMPTS: u64 = 16;
const MAX_DIR_PACK_FILES: usize = 0x8000;

/// A newly created navigation file which is not visible at its destination until `finish`.
pub(crate) struct NavFile {
    file: Option<File>,
    temporary: PathBuf,
    target: PathBuf,
}

impl NavFile {
    pub(crate) fn finish(mut self, data: &[u8]) -> io::Result<()> {
        let file = self
            .file
            .as_mut()
            .expect("navigation temporary file was opened");
        file.write_all(data)?;
        file.sync_all()?;
        drop(self.file.take());
        std::fs::rename(&self.temporary, &self.target)?;
        let _ = File::open(
            self.target
                .parent()
                .expect("navigation file has a maps folder"),
        )
        .and_then(|folder| folder.sync_all());
        Ok(())
    }
}

impl Drop for NavFile {
    fn drop(&mut self) {
        drop(self.file.take());
        let _ = std::fs::remove_file(&self.temporary);
    }
}

#[derive(Clone, Debug)]
struct PakEntry {
    name: Vec<u8>,
    /// The process-wide CUtlSymbol number. It has 16 bits in the original, whose table breaks
    /// after 65535 names. Two big paks have more, so it is wider here.
    name_id: u32,
    offset: u64,
    length: u64,
    readable: bool,
}

/// CUtlSymbol's table is shared by every mounted archive. Its default constructor uses the
/// case-insensitive comparison, after the pak parser lowercases names.
#[derive(Clone, Debug, Default)]
struct PakSymbols {
    ids: HashMap<Vec<u8>, u32>,
}

impl PakSymbols {
    fn intern(&mut self, name: &[u8]) -> u32 {
        let mut name = name.to_vec();
        name.make_ascii_lowercase();
        if let Some(&id) = self.ids.get(&name) {
            return id;
        }
        let id = self.ids.len() as u32;
        self.ids.insert(name, id);
        id
    }

    fn find(&self, name: &[u8]) -> Option<u32> {
        let mut name = name.to_vec();
        name.make_ascii_lowercase();
        self.ids.get(&name).copied()
    }
}

#[derive(Debug)]
struct Pak {
    path: PathBuf,
    /// AddPackFileFromPath leaves this descriptor open for every CFileHandle made from the pak.
    file: File,
    time: i64,
    entries: Vec<PakEntry>,
    by_name: HashMap<Vec<u8>, usize>,
}

#[derive(Clone, Copy, Debug)]
enum PathId {
    Game,
    GameConfig,
    GameDownload,
    GameFallback,
    DefaultGame,
    Base,
    Platform,
}

impl PathId {
    const fn bytes(self) -> &'static [u8] {
        match self {
            Self::Game => b"GAME",
            Self::GameConfig => b"GAMECONFIG",
            Self::GameDownload => b"GAMEDOWNLOAD",
            Self::GameFallback => b"GAME_FALLBACK",
            Self::DefaultGame => b"DEFAULTGAME",
            Self::Base => b"BASE",
            Self::Platform => b"PLATFORM",
        }
    }
}

#[derive(Clone, Debug)]
enum SearchPath {
    Folder { root: PathBuf, path_id: PathId },
    Pack(Arc<Pak>),
}

/// A file found in the filesystem search path. A pak entry carries its archive and its exact
/// byte range; callers cannot accidentally turn it into a disk path.
#[derive(Debug)]
enum Found {
    Disk {
        path: PathBuf,
        /// `Open` has already succeeded for a lookup that must fall through on an error.
        file: Option<File>,
    },
    Pack {
        pak: Arc<Pak>,
        entry: PakEntry,
    },
}

#[derive(Debug)]
pub struct FoundFile(Found);

pub(crate) trait FileReader: Read + Seek {}
impl<T: Read + Seek> FileReader for T {}

struct PakReader {
    pak: Arc<Pak>,
    start: u64,
    length: u64,
    position: u64,
}

/// A cursor for an already-open loose file. `read_at` keeps simultaneous download fragments
/// independent, as each CFileHandle's FILE cursor was meant to be.
struct DiskReader {
    file: File,
    position: u64,
}

impl Read for PakReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let left = self.length.saturating_sub(self.position);
        let len = usize::try_from(left.min(out.len() as u64)).unwrap_or(out.len());
        if len == 0 {
            return Ok(0);
        }
        let at = self
            .start
            .checked_add(self.position)
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        let read = read_at(&self.pak.file, &mut out[..len], at)?;
        self.position += read as u64;
        Ok(read)
    }
}

impl Read for DiskReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let read = read_at(&self.file, out, self.position)?;
        self.position = self
            .position
            .checked_add(read as u64)
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        Ok(read)
    }
}

impl Seek for PakReader {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let position = match from {
            SeekFrom::Start(position) => i128::from(position),
            SeekFrom::Current(offset) => i128::from(self.position) + i128::from(offset),
            SeekFrom::End(offset) => i128::from(self.length) + i128::from(offset),
        };
        self.position =
            u64::try_from(position).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        self.start
            .checked_add(self.position)
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        Ok(self.position)
    }
}

impl Seek for DiskReader {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let position = match from {
            SeekFrom::Start(position) => i128::from(position),
            SeekFrom::Current(offset) => i128::from(self.position) + i128::from(offset),
            SeekFrom::End(offset) => i128::from(self.file.metadata()?.len()) + i128::from(offset),
        };
        self.position =
            u64::try_from(position).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        Ok(self.position)
    }
}

impl FoundFile {
    pub(crate) fn read(&self) -> io::Result<Vec<u8>> {
        match &self.0 {
            Found::Disk { path, file } => file.as_ref().map_or_else(
                || std::fs::read(path),
                |file| {
                    let mut bytes = vec![
                        0;
                        usize::try_from(file.metadata()?.len())
                            .map_err(|_| io::Error::other("file is too large"))?
                    ];
                    read_exact_at(file, 0, &mut bytes)?;
                    Ok(bytes)
                },
            ),
            Found::Pack { pak, entry } => {
                let len = usize::try_from(entry.length)
                    .map_err(|_| io::Error::other("pak entry is too large"))?;
                let mut bytes = vec![0; len];
                read_exact_at(&pak.file, entry.offset, &mut bytes)?;
                Ok(bytes)
            }
        }
    }

    pub(crate) fn read_prefix(&self, len: usize) -> io::Result<Vec<u8>> {
        match &self.0 {
            Found::Disk { path, file } => match file {
                Some(file) => read_prefix_at(file, len),
                None => {
                    let mut file = File::open(path)?;
                    let mut bytes = Vec::with_capacity(len);
                    Read::by_ref(&mut file)
                        .take(len as u64)
                        .read_to_end(&mut bytes)?;
                    Ok(bytes)
                }
            },
            Found::Pack { pak, entry } => {
                let len = u64::try_from(len).unwrap_or(u64::MAX).min(entry.length);
                let mut bytes = vec![0; usize::try_from(len).unwrap_or(usize::MAX)];
                read_exact_at(&pak.file, entry.offset, &mut bytes)?;
                Ok(bytes)
            }
        }
    }

    pub(crate) fn size(&self) -> u64 {
        match &self.0 {
            Found::Disk { path, file } => file.as_ref().map_or_else(
                || std::fs::metadata(path).map_or(0, |meta| meta.len()),
                |file| file.metadata().map_or(0, |meta| meta.len()),
            ),
            Found::Pack { entry, .. } => entry.length,
        }
    }

    pub(crate) fn time(&self) -> i64 {
        match &self.0 {
            Found::Disk { path, file } => file.as_ref().map_or_else(
                || std::fs::metadata(path).map_or(0, |data| fs_os::changed(&data)),
                |file| file.metadata().map_or(0, |data| fs_os::changed(&data)),
            ),
            Found::Pack { pak, .. } => pak.time,
        }
    }

    pub(crate) fn open(&self) -> io::Result<Box<dyn FileReader>> {
        match &self.0 {
            Found::Disk { path, file } => match file {
                Some(file) => Ok(Box::new(DiskReader {
                    file: file.try_clone()?,
                    position: 0,
                })),
                None => Ok(Box::new(File::open(path)?)),
            },
            Found::Pack { pak, entry } => Ok(Box::new(PakReader {
                pak: pak.clone(),
                start: entry.offset,
                length: entry.length,
                position: 0,
            })),
        }
    }

    pub(crate) fn disk_path(&self) -> Option<&Path> {
        match &self.0 {
            Found::Disk { path, .. } => Some(path),
            Found::Pack { .. } => None,
        }
    }

    fn local_path(&self, asked: &str) -> PathBuf {
        match &self.0 {
            Found::Disk { path, .. } => path.clone(),
            Found::Pack { pak, .. } => pak
                .path
                .parent()
                .unwrap_or_else(|| Path::new(""))
                .join(text::path(asked.trim_start_matches('/'))),
        }
    }

    fn read_piece_to(&self, offset: usize, len: usize, out: &mut Vec<u8>) -> io::Result<()> {
        let start = out.len();
        let end = start
            .checked_add(len)
            .ok_or_else(|| io::Error::other("pak piece is too large"))?;
        out.resize(end, 0);
        let target = &mut out[start..];
        match &self.0 {
            Found::Disk { path, file } => match file {
                Some(file) => read_exact_at(file, offset as u64, target),
                None => {
                    let mut file = File::open(path)?;
                    file.seek(SeekFrom::Start(offset as u64))?;
                    read_to_end(&mut file, target)
                }
            },
            Found::Pack { pak, entry } => {
                let offset = u64::try_from(offset).map_err(|_| io::Error::other("pak offset"))?;
                let len = u64::try_from(len).map_err(|_| io::Error::other("pak length"))?;
                let _end = offset
                    .checked_add(len)
                    .filter(|&end| end <= entry.length)
                    .ok_or_else(|| io::Error::other("past pak entry"))?;
                let at = entry
                    .offset
                    .checked_add(offset)
                    .ok_or_else(|| io::Error::other("pak offset"))?;
                read_exact_at(&pak.file, at, target)
            }
        }
    }
}

impl FileSource for FoundFile {
    fn size(&self) -> Option<usize> {
        usize::try_from(self.size()).ok()
    }

    fn time(&self) -> Option<u64> {
        u64::try_from(self.time()).ok()
    }

    fn read_all(&self) -> io::Result<Vec<u8>> {
        self.read()
    }

    fn read_piece(&self, offset: usize, size: usize, out: &mut Vec<u8>) {
        let _ = self.read_piece_to(offset, size, out);
    }
}

/// The search path, for example `[<dir>/cstrike, <dir>, <dir>/valve]`.
#[derive(Clone, Debug, Default)]
pub struct GameFs {
    roots: Vec<PathBuf>,
    /// Folder and pak paths in CBaseFileSystem order. Pak directories are parsed only here.
    paths: Vec<SearchPath>,
    /// The CUtlSymbol table of the pak directories. Only there from the first pak until the
    /// search path is complete.
    pak_symbols: Option<PakSymbols>,
    /// How many of `roots` are the game's own (the path id GAME). They come first, the folders
    /// of `resources.toml` before the others.
    game: usize,
    /// How many of `paths` belong to the folders of `resources.toml`. They come first.
    custom: usize,
    /// What is wrong in `resources.toml`, for the console.
    custom_errors: Vec<String>,
    /// The folders of the default game, `valve` (the path id DEFAULTGAME).
    default_game: Vec<PathBuf>,
    /// The folder of the game that this one builds on, which has the path id GAME too. It comes
    /// after the game's own.
    fallback: Option<PathBuf>,
    /// `com_gamedir`, used by `COM_ListMaps` to keep only the matching search paths.
    game_name: String,
    /// The folder selected by GetWritePath(NULL), including a pack's default writable path.
    write_path: Option<PathBuf>,
    liblist: Liblist,
}

/// The settings of the folders that are searched before the game folder.
const RESOURCES: &str = "addons/th/configs/resources.toml";

/// The names in the `folders` of `resources.toml`, and what is wrong in that file. Without the
/// file, or with a wrong one, it is `<game>_custom`.
fn custom_folders(path: Option<PathBuf>, game: &str) -> (Vec<String>, Vec<String>) {
    let default = || vec![format!("{game}_custom")];
    let text = match path.map(std::fs::read_to_string) {
        Some(Ok(text)) => text,
        Some(Err(e)) if e.kind() != io::ErrorKind::NotFound => {
            return (default(), vec![format!("cannot be read: {e}")]);
        }
        _ => return (default(), Vec::new()),
    };
    let table = match text.parse::<toml::Table>() {
        Ok(table) => table,
        Err(e) => return (default(), vec![e.message().replace('\n', " ")]),
    };
    let mut errors: Vec<_> = table
        .keys()
        .filter(|key| *key != "folders")
        .map(|key| format!("there is no setting {key}"))
        .collect();
    let list = match table.get("folders") {
        None => return (default(), errors),
        Some(toml::Value::Array(list)) => list,
        Some(_) => {
            errors.push("folders must be a list of names".into());
            return (default(), errors);
        }
    };
    let mut folders = Vec::new();
    for value in list {
        let name = value.as_str().map(|name| name.replace("{game}", game));
        match name {
            Some(name) if is_folder_name(&name) => folders.push(name),
            _ => errors.push(format!("{value} is not the name of a folder")),
        }
    }
    (folders, errors)
}

/// Whether `name` is one plain folder, not a path.
fn is_folder_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..") && !name.contains(['/', '\\', '\0']) && winname::allowed(name)
}

/// The sizes of liblist.gam that the original takes.
pub const LIBLIST_MAX: u64 = 262_144;
/// The most edicts that the command line or liblist.gam can ask for. With those of the player
/// slots, each index still fits the 16 bits it is kept in.
const EDICTS_MAX: usize = 32_000;
/// The keys of DLL_SetModKey that make the game a mod.
const MOD_KEYS: [&str; 8] = [
    "url_info",
    "url_dl",
    "version",
    "size",
    "svonly",
    "cldll",
    "secure",
    "crcclientdll",
];

/// What liblist.gam and `-num_edicts` say about the game.
#[derive(Debug, Clone)]
pub struct Liblist {
    /// `clientcrccheck`: a map needs `cl_dlls//client.dll`.
    pub client_crc_check: bool,
    /// The size of the file; None without one.
    pub size: Option<u64>,
    /// `gamedll_linux`.
    pub dll: Option<String>,
    /// A key of a mod is in the file.
    pub is_mod: bool,
    edicts: usize,
}

impl Default for Liblist {
    fn default() -> Self {
        Self {
            size: None,
            dll: None,
            is_mod: false,
            client_crc_check: false,
            edicts: crate::spawn::NUM_EDICTS,
        }
    }
}

impl GameFs {
    /// `com_gamedir`: the name of the game folder.
    pub fn game_name(&self) -> &str {
        &self.game_name
    }

    /// Whether `com_gamedir` is `bshift`, whose maps have two lumps in each other's places.
    pub fn is_bshift(&self) -> bool {
        self.game_name.eq_ignore_ascii_case("bshift")
    }

    fn empty() -> Self {
        Self::default()
    }

    /// The files of `roots`, all of them the game's own.
    pub fn new(roots: Vec<PathBuf>) -> Self {
        let game_name = roots
            .last()
            .and_then(|root| root.file_name())
            .map_or_else(String::new, |name| text::of_os(name).into_owned());
        let mut fs = Self {
            roots: Vec::new(),
            paths: Vec::new(),
            pak_symbols: None,
            game: 0,
            custom: 0,
            custom_errors: Vec::new(),
            default_game: Vec::new(),
            fallback: None,
            game_name,
            write_path: None,
            liblist: Liblist::default(),
        };
        for root in roots {
            fs.add_root(root, true, PathId::Game);
        }
        fs.game = fs.roots.len();
        fs.pak_symbols = None;
        fs
    }

    /// The files of the game in folder `game` of an HLDS install, with the `_hd` folders.
    pub fn of_game(game: &Path) -> Self {
        Self::with_default_game(game, "valve", true)
    }

    /// The files of the game in folder `game` of an HLDS install, then those of the folder
    /// `default_game` beside it. `hd` is off with `-nohdmodels`.
    /// Tinyhlds has no `addons_folder` setting, low violence or language folders, which a
    /// dedicated server does not use either.
    ///
    /// Its two options are read in cmdline.rs, and `Cvars::set_game_folder` sets `*gamedir`.
    pub fn with_default_game(game: &Path, default_game: &str, hd: bool) -> Self {
        let base = game.parent().unwrap_or(Path::new("."));
        let next_to = |dir: &Path, end: &str| {
            let mut path = dir.as_os_str().to_owned();
            path.push(end);
            in_any_case(path.into())
        };
        let with_hd = |dir: &Path| {
            let own = in_any_case(dir.to_path_buf());
            hd.then(|| next_to(dir, "_hd")).into_iter().chain([own])
        };
        // GAMECONFIG adds the same game directory after GAME. Sys_FindNext sees both passes.
        let own = in_any_case(game.to_path_buf());
        let mut fs = Self::empty();
        for root in with_hd(game) {
            fs.add_root(root.clone(), root == own, PathId::Game);
        }
        fs.game = fs.roots.len();
        fs.game_name = own
            .file_name()
            .map_or_else(String::new, |name| text::of_os(name).into_owned());
        fs.add_root(own, true, PathId::GameConfig);
        fs.game += 1;
        fs.add_root(next_to(game, "_downloads"), true, PathId::GameDownload);
        fs.note_lookup("liblist.gam");
        let mut below = fallback_dir(&fs);
        while let Some(name) = below {
            let dir = in_any_case(base.join(text::path(&name)));
            if fs.roots.contains(&dir) {
                break;
            }
            for root in with_hd(&base.join(text::path(&name))) {
                fs.add_root(root.clone(), root == dir, PathId::GameFallback);
            }
            fs.fallback.get_or_insert_with(|| dir.clone());
            if name.eq_ignore_ascii_case("valve") {
                break;
            }
            below = fallback_dir_on_disk(&dir);
        }
        fs.default_game = with_hd(&base.join(text::path(default_game))).collect();
        if hd {
            fs.add_root(fs.default_game[0].clone(), false, PathId::DefaultGame);
        }
        fs.add_root(base.to_path_buf(), true, PathId::Base);
        if let Some(root) = fs.default_game.last().cloned() {
            fs.add_root(root, false, PathId::DefaultGame);
        }
        fs.add_root(in_any_case(base.join("platform")), true, PathId::Platform);
        fs.read_liblist(base);
        fs.pak_symbols = None;
        fs.add_custom_folders(base);
        fs
    }

    /// Puts the folders of `resources.toml` before all others. Nothing is written to them, and
    /// liblist.gam and the settings of `addons` never come from them.
    fn add_custom_folders(&mut self, base: &Path) {
        let (folders, errors) = custom_folders(self.game_path(RESOURCES), &self.game_name);
        self.custom_errors = errors;
        let (roots, paths) = (self.roots.len(), self.paths.len());
        for folder in folders {
            self.add_root(
                in_any_case(base.join(text::path(&folder))),
                false,
                PathId::Game,
            );
        }
        let added = self.roots.len() - roots;
        self.custom = self.paths.len() - paths;
        self.roots.rotate_right(added);
        self.paths.rotate_right(self.custom);
        self.game += added;
        self.pak_symbols = None;
    }

    /// What is wrong in `resources.toml`, a line each.
    pub fn custom_errors(&self) -> &[String] {
        &self.custom_errors
    }

    /// Adds the folder followed by `pakN.pak` in decreasing N, as AddSearchPathInternal and
    /// AddPackFiles do. Invalid archives still count while looking for the first missing pak,
    /// but do not enter the search path.
    fn add_root(&mut self, root: PathBuf, allow_write: bool, path_id: PathId) {
        self.roots.push(root.clone());
        self.paths.push(SearchPath::Folder {
            root: root.clone(),
            path_id,
        });
        let mut paks = Vec::new();
        for number in 0i32.. {
            let name = format!("pak{number}.pak");
            let Some(path) = match_path(&root, &name, false) else {
                break;
            };
            paks.push((name, path));
        }
        if let Some(symbols) = &mut self.pak_symbols {
            // AddSearchPathInternal first interns its path and path ID, then its CSearchPath
            // constructor interns "". lossy: an OsStr, all kept
            symbols.intern(&text::of_os(&root).raw());
            symbols.intern(path_id.bytes());
            symbols.intern(b"");
        }
        if allow_write && self.write_path.is_none() {
            self.write_path = Some(root.clone());
        }
        for (name, path) in paks.into_iter().rev() {
            // AddPackFileFromPath calls GetFileTime with this relative numbered-pak name after it
            // has appended the new search path.
            self.note_lookup(&name);
            let time = self.file_time(&name);
            let pak = {
                let symbols = self.pak_symbols();
                read_pak(path, time, symbols)
            };
            if let Some(pak) = pak {
                if self.write_path.is_none() {
                    // CSearchPath starts writable even when the folder that preceded it did not.
                    self.write_path = Some(root.clone());
                }
                self.paths.push(SearchPath::Pack(Arc::new(pak)));
            }
        }
    }

    /// A lookup that gets as far as a pak puts its name in CUtlSymbol's table too, before the names
    /// of the paks that are added later.
    fn note_lookup(&mut self, name: &str) {
        let reaches_a_pak = self.paths.iter().find_map(|path| match path {
            SearchPath::Folder { root, .. } => match_path(root, name, false).map(|_| false),
            SearchPath::Pack(_) => Some(true),
        });
        if reaches_a_pak == Some(true) {
            self.pak_symbols().intern(&name.raw());
        }
    }

    /// Replays the symbols that each earlier search path already put in CUtlSymbol's global
    /// table. This runs only once a pak needs that table.
    fn pak_symbols(&mut self) -> &mut PakSymbols {
        if self.pak_symbols.is_none() {
            let mut symbols = PakSymbols::default();
            for path in &self.paths {
                let SearchPath::Folder { root, path_id } = path else {
                    continue;
                };
                // lossy: an OsStr, all kept
                symbols.intern(&text::of_os(root).raw());
                symbols.intern(path_id.bytes());
                symbols.intern(b"");
            }
            self.pak_symbols = Some(symbols);
        }
        self.pak_symbols.as_mut().expect("set above")
    }

    /// What liblist.gam says about the game.
    pub fn liblist(&self) -> &Liblist {
        &self.liblist
    }

    /// `-num_edicts` of the command line, which only raises the number.
    pub fn raise_edicts(&mut self, edicts: i32) {
        let edicts = usize::try_from(edicts).unwrap_or(0).min(EDICTS_MAX);
        self.liblist.edicts = self.liblist.edicts.max(edicts);
    }

    /// The edicts of a server with this many player slots.
    pub fn ents_for_player_slots(&self, players: usize) -> usize {
        crate::spawn::ents_for_player_slots(players) + self.liblist.edicts
            - crate::spawn::NUM_EDICTS
    }

    /// Reads liblist.gam. Each `fallback_dir` adds its folder at the end of the search path, also
    /// one that has no quotes, which CheckLiblistForFallbackDir does not take.
    ///
    /// Of the other keys, only `edicts`, `clientcrccheck`, the game library and whether there is
    /// a mod key can be seen: the rest reaches only queries that nothing calls (SV_GetModInfo is NOXREF).
    fn read_liblist(&mut self, base: &Path) {
        let size = self.file_size("liblist.gam");
        let Ok(size) = u64::try_from(size) else {
            return;
        };
        self.liblist.size = Some(size);
        // Sys_Error in the caller, which has the console.
        if size == 0 || size > LIBLIST_MAX {
            return;
        }
        let Ok(mut text) = self.read("liblist.gam") else {
            return;
        };
        // com_ignorecolons: a colon does not end a word. No key or folder here has one.
        text.iter_mut()
            .filter(|c| **c == b':')
            .for_each(|c| *c = b'_');
        let (mut quotes, mut key, mut value) = (false, Vec::new(), Vec::new());
        let mut at = Some(0);
        while let Some(start) = at {
            let after_key = com_parse(&text, start, &mut quotes, &mut key);
            let Some(after_key) = after_key.filter(|_| !key.is_empty()) else {
                return;
            };
            at = com_parse(&text, after_key, &mut quotes, &mut value);
            let is = |name: &[u8]| key.eq_ignore_ascii_case(name);
            if is(b"gamedll_linux") {
                value.truncate(255);
                self.liblist.dll = Some(gs_proto::text::decode(&value).into_owned());
                continue;
            }
            self.liblist.is_mod |= MOD_KEYS.iter().any(|name| is(&name.raw()));
            if is(b"clientcrccheck") {
                self.liblist.client_crc_check = gs_proto::strtools::atoi(&value) != 0;
            }
            if is(b"edicts") {
                self.raise_edicts(gs_proto::strtools::atoi(&value));
            }
            if is(b"fallback_dir") && !value.is_empty() {
                let dir = in_any_case(base.join(text::path(&text::decode(&value))));
                self.fallback.get_or_insert_with(|| dir.clone());
                if !self.roots.contains(&dir) {
                    self.add_root(dir, true, PathId::Game);
                }
            }
        }
    }

    /// The bytes of `rel` in the default game's folder, or None when it has no such file.
    pub fn read_default_game(&self, rel: &str) -> io::Result<Option<Vec<u8>>> {
        find(&self.default_game, rel).map(std::fs::read).transpose()
    }

    /// The bytes of `rel` in the game's own folder, or None when it has no such file.
    pub fn read_game(&self, rel: &str) -> io::Result<Option<Vec<u8>>> {
        find(&self.roots[..self.game], rel)
            .map(std::fs::read)
            .transpose()
    }

    /// At most the first `len` bytes of a search-path file. `COM_ListMaps` reads one
    /// `dheader_t` (124 bytes), never a map's lumps.
    pub fn read_prefix(&self, rel: &str, len: usize) -> io::Result<Option<Vec<u8>>> {
        let Some(file) = self.find_open(rel) else {
            return Ok(None);
        };
        file.read_prefix(len).map(Some)
    }

    /// The bytes of `rel` in the folder that the server writes to (the path id GAMECONFIG), or
    /// None when it has no such file.
    pub fn read_game_config(&self, rel: &str) -> io::Result<Option<Vec<u8>>> {
        self.own_file(rel).map(std::fs::read).transpose()
    }

    /// The file `rel`, in any letter case, in the folder that the server writes to.
    pub fn own_file(&self, rel: &str) -> Option<PathBuf> {
        let folder = self.roots[..self.game].last();
        find(folder.map_or(&[], std::slice::from_ref), rel)
    }

    /// The file that `exec` runs: the one in the folder that the server writes to (GAMECONFIG),
    /// else the game's (GAME), else the first of the search path.
    pub fn read_script(&self, rel: &str) -> io::Result<Vec<u8>> {
        let rel = &*fix_slashes(rel);
        if let Some(data) = self.read_game_config(rel)? {
            return Ok(data);
        }
        let fallback = self.fallback.as_slice();
        let game = find(&self.roots[..self.game], rel).or_else(|| find(fallback, rel));
        game.map_or_else(|| self.read(rel), std::fs::read)
    }

    /// The first existing file for `rel`, a game path where a back slash is a slash too.
    /// Paths that climb out of a root with `..` are refused.
    pub fn resolve(&self, rel: &str) -> Option<FoundFile> {
        find_search_path(&self.paths, &fix_slashes(rel))
    }

    /// The first search-path file that CBaseFileSystem::Open can actually open for reading.
    /// `resolve` remains the FS_stat-style query used by FileExists and GetLocalPath.
    pub(crate) fn find_open(&self, rel: &str) -> Option<FoundFile> {
        find_open_search_path(&self.paths, &fix_slashes(rel))
    }

    /// Size in bytes, or -1 when the file is missing (the `FS_FileSize`
    /// convention that `SV_CreateResourceList` relies on).
    pub fn file_size(&self, rel: &str) -> i32 {
        self.resolve(rel)
            .map_or(-1, |file| i32::try_from(file.size()).unwrap_or(i32::MAX))
    }

    /// Writes `rel` into the game folder. A path that climbs out of it is an error.
    pub fn write_game(&self, rel: &str, data: &[u8]) -> io::Result<()> {
        let rel = fix_slashes(rel);
        let rel = rel.trim_start_matches('/');
        let path = match self.roots[..self.game].last() {
            Some(root) if self.game_path(rel).is_some() => match_path(root, rel, true),
            _ => None,
        };
        let path = path.ok_or_else(|| io::Error::other("not in the game folder"))?;
        std::fs::write(path, data)
    }

    /// Writes navigation data for `map`. The engine supplies the running map name; this is not
    /// a general game-file writer. It refuses a link at the destination and atomically replaces
    /// only `maps/<map>.nav` in the game's own folder. The folder itself may be a link: owners
    /// share one folder of maps between servers that way.
    pub(crate) fn begin_nav_file(&self, map: &str) -> io::Result<NavFile> {
        let name = nav_file_name(map)?;
        let root = self.roots[..self.game]
            .last()
            .ok_or_else(|| io::Error::other("no game folder"))?;
        let maps = root.join("maps");
        let target = maps.join(&name);
        let folder = target
            .parent()
            .expect("navigation file is below the maps folder");
        let mut parent = maps.clone();
        for part in name.parent().unwrap_or(Path::new("")).components() {
            let Component::Normal(part) = part else {
                unreachable!("navigation map components were checked")
            };
            parent.push(part);
            match std::fs::symlink_metadata(&parent) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err(io::Error::other("navigation map folder is a link"));
                }
                Ok(meta) if !meta.is_dir() => {
                    return Err(io::Error::other("navigation map folder is not a directory"));
                }
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        let file_name = target
            .file_name()
            .map(text::of_os)
            .expect("a navigation file has a name");
        let previous_mode = match std::fs::symlink_metadata(&target) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(io::Error::other("navigation file is a link"));
            }
            Ok(meta) if !meta.is_file() => {
                return Err(io::Error::other("navigation file is not a regular file"));
            }
            Ok(meta) if !fs_os::is_writable(&meta) => {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "navigation file is not writable",
                ));
            }
            Ok(meta) => Some(fs_os::mode(&meta)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };

        let mut temporary = None;
        let mut opened = None;
        for _ in 0..NAV_TEMP_FILE_ATTEMPTS {
            let serial = NAV_TEMP_FILE.fetch_add(1, Ordering::Relaxed);
            let candidate = format!(".{file_name}.{}.{}.tmp", std::process::id(), serial);
            let candidate = folder.join(text::path(&candidate));
            match fs_os::create_new(&candidate, previous_mode) {
                Ok(file) => {
                    temporary = Some(candidate);
                    opened = Some(file);
                    break;
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        let temporary = temporary.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::AlreadyExists,
                "could not create navigation temporary file",
            )
        })?;
        Ok(NavFile {
            file: opened,
            temporary,
            target,
        })
    }

    /// Makes the folders that the file `rel` of the game folder needs.
    pub fn make_folders(&self, rel: &str) {
        if let Some(root) = self.roots[..self.game].last() {
            make_folders(root, rel);
        }
    }

    /// Appends `data` in the game folder, as `FS_Open(..., "a+t")` does.
    pub fn append_game(&self, rel: &str, data: &[u8]) -> io::Result<()> {
        let path = self
            .game_path(rel)
            .ok_or_else(|| io::Error::other("not in the game folder"))?;
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?
            .write_all(data)
    }

    /// The `maps/*.bsp` names `COM_ListMaps` sees. The native find walks every search path and
    /// stops when its first name repeats. It filters each name by the path that a separate lookup
    /// resolves, rather than by the path currently being walked. `failed` gets each `maps` folder
    /// that is there and cannot be read.
    ///
    /// The maps of the folders of `resources.toml` follow, those that are not named yet.
    pub fn list_maps(&self, mut failed: impl FnMut(&Path)) -> Vec<String> {
        let (custom, paths) = self.paths.split_at(self.custom);
        let mut names = Vec::new();
        for name in find_in_all(paths, "maps", b"*.bsp", &mut failed) {
            let name = text::of_os(&name).into_owned();
            let rel = format!("maps/{name}");
            let local = self.resolve(&rel).map(|file| file.local_path(&rel));
            if local.is_some_and(|path| text::of_os(&path).contains(&self.game_name)) {
                names.push(name);
            }
        }
        for name in find_in_all(custom, "maps", b"*.bsp", &mut failed) {
            let name = text::of_os(&name);
            let name = name.rsplit('/').next().unwrap_or_default();
            if !names.iter().any(|known| known.eq_ignore_ascii_case(name)) {
                names.push(name.to_owned());
            }
        }
        names
    }

    /// The name of the newest `SAVE/*.sav`, None without one. Of files with one time it is the
    /// one that FindNextFile hands out first.
    pub fn newest_save(&self, failed: impl FnMut(&Path)) -> Option<OsString> {
        let mut newest = None;
        for name in find_in_all(&self.paths[self.custom..], SAVE_FOLDER, b"*.sav", failed) {
            if name.eq_ignore_ascii_case("HLSave.sav") {
                continue;
            }
            let time = self.file_time(&format!("{SAVE_FOLDER}/{}", text::of_os(&name)));
            if time > 0 && newest.as_ref().is_none_or(|&(last, _)| last < time) {
                newest = Some((time, name));
            }
        }
        newest.map(|(_, name)| name)
    }

    /// When the file `rel` last changed, its data or its place on the disk, in seconds since
    /// 1970. 0 when it is missing.
    fn file_time(&self, rel: &str) -> i64 {
        self.find_open(rel).map_or(0, |file| file.time())
    }

    /// The saved game `rel` of the game folder, at most `max` bytes of it. None without one.
    pub(crate) fn read_save(&self, rel: &str, max: u64) -> Option<Vec<u8>> {
        let path = self.own_file(rel).filter(|path| path.is_file())?;
        let mut data = Vec::new();
        let file = std::fs::File::open(path).ok()?;
        file.take(max).read_to_end(&mut data).ok()?;
        Some(data)
    }

    /// Writes the file `name` of a saved game into `SAVE` of the game folder. The name comes
    /// from that file: one with a folder in it, and a link or anything but a file in its
    /// place, is left alone.
    pub(crate) fn write_level_file(&self, name: &[u8], data: &[u8]) -> bool {
        let plain = !matches!(name, b"" | b"." | b"..")
            && !name.iter().any(|c| matches!(c, b'/' | b'\\'))
            && winname::allowed(&text::decode(name));
        let (Some(root), true) = (self.roots[..self.game].last(), plain) else {
            return false;
        };
        let Some(folder) = match_path(root, SAVE_FOLDER, false) else {
            return false;
        };
        let path = folder.join(os_name(name));
        if std::fs::symlink_metadata(&path).is_ok_and(|meta| !meta.is_file()) {
            return false;
        }
        std::fs::write(path, data).is_ok()
    }

    /// Writes the file `name` into `SAVE` of the game folder, which it makes when there is
    /// none. Nothing is written through a link. False when the file was not written.
    pub(crate) fn write_save(&self, name: &str, data: &[u8]) -> bool {
        let Some(root) = self.roots[..self.game].last() else {
            return false;
        };
        let Some(folder) = match_path(root, SAVE_FOLDER, true) else {
            return false;
        };
        let linked = std::fs::symlink_metadata(&folder).is_ok_and(|m| m.file_type().is_symlink());
        if linked || std::fs::create_dir_all(&folder).is_err() {
            return false;
        }
        self.write_level_file(&name.raw(), data)
    }

    /// Deletes the files `SAVE/*.HL?` of the game folder: the levels of the last saved game.
    pub fn clear_save_directory(&self, failed: impl FnMut(&Path)) {
        let Some(root) = self.roots[..self.game].last() else {
            return;
        };
        for name in find_in(root, SAVE_FOLDER, b"*.HL?", failed) {
            let path = match_path(root, SAVE_FOLDER, false).map(|dir| dir.join(name));
            let _ = path.map(std::fs::remove_file);
        }
    }

    /// Where `rel` is in the game's own folder, whether it exists or not. None for a path that
    /// climbs out of the folder with `..`.
    pub fn game_path(&self, rel: &str) -> Option<PathBuf> {
        let rel = text::path(rel.trim_start_matches('/'));
        let inside = |c| matches!(c, Component::Normal(_) | Component::CurDir);
        if !rel.components().all(inside) || !winname::allowed(&text::of_os(&*rel)) {
            return None;
        }
        Some(self.roots[..self.game].last()?.join(&*rel))
    }

    /// The whole file.
    pub fn read(&self, rel: &str) -> io::Result<Vec<u8>> {
        match self.find_open(rel) {
            Some(file) => file.read(),
            None => Err(io::Error::new(io::ErrorKind::NotFound, rel.to_string())),
        }
    }
}

/// Where the saved games are, in the game folder.
pub const SAVE_FOLDER: &str = "SAVE";

fn nav_file_name(map: &str) -> io::Result<PathBuf> {
    if map.is_empty()
        || !winname::allowed(map)
        || map.contains(['\\', '\0'])
        || Path::new(map).is_absolute()
        || Path::new(map)
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid map name for navigation file",
        ));
    }
    Ok(text::path(&format!("{map}.nav")).into_owned())
}

/// The file name that has these bytes.
fn os_name(bytes: &[u8]) -> OsString {
    text::path(&text::decode(bytes))
        .into_owned()
        .into_os_string()
}

/// The names that fit `mask` in the folder `folder` of every one of `paths`, up to where the
/// first name comes again. `failed` gets each folder that is there and cannot be read.
fn find_in_all(
    paths: &[SearchPath],
    folder: &str,
    mask: &[u8],
    mut failed: impl FnMut(&Path),
) -> Vec<OsString> {
    let mut names: Vec<OsString> = Vec::new();
    let mut wildcard = Vec::with_capacity(folder.len() + 1 + mask.len());
    wildcard.extend_from_slice(&folder.raw());
    wildcard.push(b'/');
    wildcard.extend_from_slice(mask);
    let mut first = true;
    for path in paths {
        let pack = matches!(path, SearchPath::Pack(_));
        let found = match path {
            SearchPath::Folder { root, .. } => find_in(root, folder, mask, &mut failed),
            SearchPath::Pack(pak) => pak
                .entries
                .iter()
                .filter(|entry| is_wildcard_match(&wildcard, &entry.name))
                .map(|entry| os_name(&entry.name))
                .collect(),
        };
        for mut name in found {
            // FindFirstHelper returns the full name for its first pak hit, while
            // FindNextFileHelper strips every later pak hit.
            if pack && !first {
                let bytes = text::of_os(&name).raw().into_owned();
                let bytes = bytes
                    .rsplit(|&byte| byte == b'/')
                    .next()
                    .unwrap_or_default();
                name = os_name(bytes);
            }
            if names.first() == Some(&name) {
                return names;
            }
            names.push(name);
            first = false;
        }
    }
    names
}

/// The names that fit `mask` in the folder `folder` of `root`. `failed` gets a folder that is
/// there and cannot be read.
fn find_in(root: &Path, folder: &str, mask: &[u8], mut failed: impl FnMut(&Path)) -> Vec<OsString> {
    let Some(dir) = match_path(root, folder, false).filter(|dir| dir.is_dir()) else {
        return Vec::new();
    };
    find_files(&dir, mask).unwrap_or_else(|_| {
        failed(&dir);
        Vec::new()
    })
}

/// The names in the folder `dir` that fit `mask`, folders too, in the order the original hands them
/// out: scandir sorts them by their bytes, and FindNextFile takes them from the end.
///
/// The mode of each file, which FillDataStruct looks up too, is only read by
/// CBaseFileSystem::FindIsDirectory, which nothing calls.
fn find_files(dir: &Path, mask: &[u8]) -> io::Result<Vec<OsString>> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let name = entry?.file_name();
        if file_select(mask, &text::of_os(&name).raw()) {
            names.push(name);
        }
    }
    names.sort_unstable_by(|left, right| right.cmp(left));
    Ok(names)
}

/// Whether `name` fits `mask`, in any letter case. A `*` runs only to the first character equal
/// to the one after it in the mask, and never tries a later one: `aim_x.v2.bsp` does not fit
/// `*.bsp`.
fn file_select(mut mask: &[u8], mut name: &[u8]) -> bool {
    if name == b"." || name == b".." {
        return false;
    }
    if mask == b"*.*" {
        return true;
    }
    while let (Some((&m, mask_rest)), Some((&n, name_rest))) =
        (mask.split_first(), name.split_first())
    {
        match m {
            b'*' => {
                mask = mask_rest;
                let Some(&next) = mask.first() else {
                    return true;
                };
                let found = name.iter().position(|c| c.eq_ignore_ascii_case(&next));
                name = found.map_or(&[], |at| &name[at..]);
            }
            b'?' => (mask, name) = (mask_rest, name_rest),
            _ if m.eq_ignore_ascii_case(&n) => (mask, name) = (mask_rest, name_rest),
            _ => return false,
        }
    }
    mask.is_empty() && name.is_empty()
}

/// Pack enumeration uses this function rather than Linux's FileSelect, including its trailing-star
/// rule.
fn is_wildcard_match(wildcard: &[u8], name: &[u8]) -> bool {
    if matches!(name, b"." | b"..") {
        return false;
    }
    if matches!(wildcard, b"*" | b"*.*") {
        return true;
    }
    let (mut wildcard_at, mut name_at) = (0, 0);
    while name_at < name.len() && wildcard_at < wildcard.len() {
        let current_name = name[name_at];
        let current_wildcard = wildcard[wildcard_at];
        name_at += 1;
        wildcard_at += 1;
        match current_wildcard.to_ascii_uppercase() {
            b'*' => {
                name_at -= 1;
                while name_at < name.len() {
                    if is_wildcard_match(&wildcard[wildcard_at..], &name[name_at..]) {
                        return true;
                    }
                    name_at += 1;
                }
                break;
            }
            b'?' => {}
            current if current != current_name.to_ascii_uppercase() => return false,
            _ => {}
        }
    }
    while wildcard_at < wildcard.len() && wildcard[wildcard_at] == b'*' {
        wildcard_at += 1;
    }
    name_at == name.len() && wildcard_at == wildcard.len()
}

/// The files of a client's channel: downloads come from the search path.
impl Files for GameFs {
    fn find(&self, name: &str) -> Option<Arc<dyn FileSource>> {
        // Netchan keeps a backslash in a requested download name. The old disk implementation
        // did too; it must not become a second spelling that makes a pak file downloadable.
        if name.contains('\\') {
            return None;
        }
        self.find_open(name)
            .map(|file| Arc::new(file) as Arc<dyn FileSource>)
    }

    fn target(&self, name: &str) -> PathBuf {
        self.write_path.as_ref().map_or_else(
            || text::path(name).into_owned(),
            |root| root.join(text::path(name)),
        )
    }
}

/// A compact port of the insertion and lookup parts of CUtlRBTree. It is built only for a pak
/// with duplicate names: a unique-name archive keeps the previous O(n) hash index construction.
#[derive(Clone, Copy, Default)]
struct PakTreeNode {
    left: Option<usize>,
    right: Option<usize>,
    parent: Option<usize>,
    red: bool,
}

struct PakTree {
    nodes: Vec<PakTreeNode>,
    root: Option<usize>,
}

impl PakTree {
    fn new(entries: &[PakEntry]) -> Self {
        let mut tree = Self {
            nodes: Vec::with_capacity(entries.len()),
            root: None,
        };
        for index in 0..entries.len() {
            tree.insert(entries, index);
        }
        tree
    }

    fn insert(&mut self, entries: &[PakEntry], index: usize) {
        let (mut current, mut parent, mut left) = (self.root, None, false);
        while let Some(node) = current {
            parent = Some(node);
            if entries[index].name_id < entries[node].name_id {
                left = true;
                current = self.nodes[node].left;
            } else {
                left = false;
                current = self.nodes[node].right;
            }
        }
        self.nodes.push(PakTreeNode {
            parent,
            red: true,
            ..PakTreeNode::default()
        });
        if let Some(parent) = parent {
            if left {
                self.nodes[parent].left = Some(index);
            } else {
                self.nodes[parent].right = Some(index);
            }
        } else {
            self.root = Some(index);
        }
        self.rebalance(index);
    }

    fn red(&self, node: Option<usize>) -> bool {
        node.is_some_and(|node| self.nodes[node].red)
    }

    fn set_red(&mut self, node: Option<usize>, red: bool) {
        if let Some(node) = node {
            self.nodes[node].red = red;
        }
    }

    fn rotate_left(&mut self, element: usize) {
        let right = self.nodes[element]
            .right
            .expect("a red-black left rotation has a right child");
        self.nodes[element].right = self.nodes[right].left;
        if let Some(child) = self.nodes[right].left {
            self.nodes[child].parent = Some(element);
        }
        let parent = self.nodes[element].parent;
        self.nodes[right].parent = parent;
        if let Some(parent) = parent {
            if self.nodes[parent].left == Some(element) {
                self.nodes[parent].left = Some(right);
            } else {
                self.nodes[parent].right = Some(right);
            }
        } else {
            self.root = Some(right);
        }
        self.nodes[right].left = Some(element);
        self.nodes[element].parent = Some(right);
    }

    fn rotate_right(&mut self, element: usize) {
        let left = self.nodes[element]
            .left
            .expect("a red-black right rotation has a left child");
        self.nodes[element].left = self.nodes[left].right;
        if let Some(child) = self.nodes[left].right {
            self.nodes[child].parent = Some(element);
        }
        let parent = self.nodes[element].parent;
        self.nodes[left].parent = parent;
        if let Some(parent) = parent {
            if self.nodes[parent].right == Some(element) {
                self.nodes[parent].right = Some(left);
            } else {
                self.nodes[parent].left = Some(left);
            }
        } else {
            self.root = Some(left);
        }
        self.nodes[left].right = Some(element);
        self.nodes[element].parent = Some(left);
    }

    fn rebalance(&mut self, mut element: usize) {
        while let Some(parent) = self.nodes[element]
            .parent
            .filter(|&parent| self.nodes[parent].red)
        {
            let grandparent = self.nodes[parent]
                .parent
                .expect("a red parent is not the root");
            if self.nodes[grandparent].left == Some(parent) {
                let uncle = self.nodes[grandparent].right;
                if self.red(uncle) {
                    self.set_red(Some(parent), false);
                    self.set_red(uncle, false);
                    self.set_red(Some(grandparent), true);
                    element = grandparent;
                } else {
                    let mut parent = parent;
                    let mut grandparent = grandparent;
                    if self.nodes[parent].right == Some(element) {
                        element = parent;
                        self.rotate_left(element);
                        parent = self.nodes[element].parent.expect("rotation parent");
                        grandparent = self.nodes[parent].parent.expect("rotation grandparent");
                    }
                    self.set_red(Some(parent), false);
                    self.set_red(Some(grandparent), true);
                    self.rotate_right(grandparent);
                }
            } else {
                let uncle = self.nodes[grandparent].left;
                if self.red(uncle) {
                    self.set_red(Some(parent), false);
                    self.set_red(uncle, false);
                    self.set_red(Some(grandparent), true);
                    element = grandparent;
                } else {
                    let mut parent = parent;
                    let mut grandparent = grandparent;
                    if self.nodes[parent].left == Some(element) {
                        element = parent;
                        self.rotate_right(element);
                        parent = self.nodes[element].parent.expect("rotation parent");
                        grandparent = self.nodes[parent].parent.expect("rotation grandparent");
                    }
                    self.set_red(Some(parent), false);
                    self.set_red(Some(grandparent), true);
                    self.rotate_left(grandparent);
                }
            }
        }
        self.set_red(self.root, false);
    }

    fn find(&self, entries: &[PakEntry], name_id: u32) -> Option<usize> {
        let mut current = self.root;
        while let Some(node) = current {
            match name_id.cmp(&entries[node].name_id) {
                std::cmp::Ordering::Less => current = self.nodes[node].left,
                std::cmp::Ordering::Greater => current = self.nodes[node].right,
                std::cmp::Ordering::Equal => return Some(node),
            }
        }
        None
    }
}

/// Reads a pak directory once, keeping even an unreadable entry in the original's lookup tree. A
/// selected entry whose range cannot be read safely is reported missing rather than read. No caller
/// uses AddPackFile's `PACKAPPE` branch, so appended paks are not part of this filesystem path.
fn read_pak(path: PathBuf, time: i64, symbols: &mut PakSymbols) -> Option<Pak> {
    let mut file = File::open(&path).ok()?;
    let metadata = file.metadata().ok()?;
    let file_len = metadata.len();
    let mut id = [0; 4];
    file.read_exact(&mut id).ok()?;
    let (name_len, entry_len, directory_at, directory_len) = match &id {
        b"PACK" => {
            let mut rest = [0; 8];
            file.read_exact(&mut rest).ok()?;
            let at = i32::from_le_bytes(rest[..4].try_into().ok()?);
            let len = i32::from_le_bytes(rest[4..].try_into().ok()?);
            (
                56usize,
                64usize,
                u64::try_from(at).ok()?,
                u64::try_from(len).ok()?,
            )
        }
        b"PK64" => {
            let mut rest = [0; 16];
            file.read_exact(&mut rest).ok()?;
            let at = i64::from_le_bytes(rest[..8].try_into().ok()?);
            let len = i64::from_le_bytes(rest[8..].try_into().ok()?);
            (
                112usize,
                128usize,
                u64::try_from(at).ok()?,
                u64::try_from(len).ok()?,
            )
        }
        _ => return None,
    };
    let count = usize::try_from(directory_len / entry_len as u64).ok()?;
    let directory_len = count.checked_mul(entry_len)?;
    let directory_end = directory_at.checked_add(directory_len as u64)?;
    if directory_end > file_len {
        return None;
    }
    if count == 0 || count > MAX_DIR_PACK_FILES {
        return None;
    }
    let mut directory = vec![0; directory_len];
    file.seek(SeekFrom::Start(directory_at)).ok()?;
    file.read_exact(&mut directory).ok()?;

    let mut entries = Vec::with_capacity(count);
    for record in directory.chunks_exact(entry_len) {
        // Q_strlwr and FixSlashes receive `packfile_t::name` as a C string. A full name field
        // therefore continues into filepos/filelen, mutating any ASCII capitals or backslashes
        // there before the original reads those fields. Preserve that visible lookup quirk while
        // refusing an entry whose string would leave its fixed record.
        let mut record = record.to_vec();
        let Some(name_end) = record.iter().position(|&byte| byte == 0) else {
            continue;
        };
        record[..name_end].make_ascii_lowercase();
        record[..name_end]
            .iter_mut()
            .filter(|byte| **byte == b'\\')
            .for_each(|byte| *byte = b'/');
        let name = record[..name_end].to_vec();
        let (offset, length, readable) =
            if entry_len == 64 {
                let offset = i32::from_le_bytes(record[name_len..name_len + 4].try_into().unwrap());
                let length = i32::from_le_bytes(record[name_len + 4..].try_into().unwrap());
                let (offset, length) = (u64::try_from(offset), u64::try_from(length));
                let readable = offset.as_ref().ok().zip(length.as_ref().ok()).is_some_and(
                    |(&offset, &length)| {
                        offset
                            .checked_add(length)
                            .is_some_and(|end| end <= file_len)
                    },
                );
                (
                    offset.unwrap_or_default(),
                    length.unwrap_or_default(),
                    readable,
                )
            } else {
                let offset = i64::from_le_bytes(record[name_len..name_len + 8].try_into().unwrap());
                let length = i64::from_le_bytes(record[name_len + 8..].try_into().unwrap());
                let (offset, length) = (u64::try_from(offset), u64::try_from(length));
                let readable = offset.as_ref().ok().zip(length.as_ref().ok()).is_some_and(
                    |(&offset, &length)| {
                        offset
                            .checked_add(length)
                            .is_some_and(|end| end <= file_len)
                    },
                );
                (
                    offset.unwrap_or_default(),
                    length.unwrap_or_default(),
                    readable,
                )
            };
        entries.push(PakEntry {
            name_id: symbols.intern(&name),
            name,
            offset,
            length,
            readable,
        });
    }
    let mut by_name = HashMap::with_capacity(entries.len());
    let mut duplicates = false;
    for (index, entry) in entries.iter().enumerate() {
        duplicates |= by_name.insert(entry.name.clone(), index).is_some();
    }
    if duplicates {
        let tree = PakTree::new(&entries);
        for (name, index) in &mut by_name {
            let id = symbols.find(name).expect("name came from this pak");
            *index = tree.find(&entries, id).expect("name came from this pak");
        }
    }
    Some(Pak {
        path,
        file,
        time,
        entries,
        by_name,
    })
}

fn find_search_path(paths: &[SearchPath], rel: &str) -> Option<FoundFile> {
    let disk_rel = rel.trim_start_matches('/');
    if Path::new(disk_rel)
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return None;
    }
    // FindFile lowercases and fixes the original pak query, without stripping a leading slash.
    let name = LazyCell::new(|| normalize_pak_name(&rel.raw()));
    paths
        .iter()
        .find_map(|path| search_path_file(path, disk_rel, &name))
}

fn find_open_search_path(paths: &[SearchPath], rel: &str) -> Option<FoundFile> {
    let disk_rel = rel.trim_start_matches('/');
    if Path::new(disk_rel)
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return None;
    }
    let name = LazyCell::new(|| normalize_pak_name(&rel.raw()));
    paths
        .iter()
        .filter_map(|path| search_path_file(path, disk_rel, &name))
        .find_map(|file| match file.0 {
            Found::Disk { path, .. } => File::open(&path).ok().map(|file| {
                FoundFile(Found::Disk {
                    path,
                    file: Some(file),
                })
            }),
            Found::Pack { .. } => Some(file),
        })
}

/// `name` is only made when a pak is asked: most servers have none.
fn search_path_file(
    path: &SearchPath,
    disk_rel: &str,
    name: &LazyCell<Vec<u8>, impl FnOnce() -> Vec<u8>>,
) -> Option<FoundFile> {
    match path {
        SearchPath::Folder { root, .. } => match_path(root, disk_rel, false)
            .filter(|path| path.exists())
            .map(|path| FoundFile(Found::Disk { path, file: None })),
        SearchPath::Pack(pak) => pak
            .by_name
            .get(name.as_slice())
            .filter(|&&index| pak.entries[index].readable)
            .map(|&index| {
                FoundFile(Found::Pack {
                    pak: pak.clone(),
                    entry: pak.entries[index].clone(),
                })
            }),
    }
}

fn normalize_pak_name(name: &[u8]) -> Vec<u8> {
    let mut name = name.to_vec();
    name.make_ascii_lowercase();
    name.iter_mut()
        .filter(|byte| **byte == b'\\')
        .for_each(|byte| *byte = b'/');
    name
}

fn read_to_end(file: &mut File, mut out: &mut [u8]) -> io::Result<()> {
    while !out.is_empty() {
        match file.read(out) {
            Ok(0) => return Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
            Ok(read) => out = &mut out[read..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// FileExt::read_at keeps a pak's shared descriptor cursor-free for map loaders and download
/// fragments. It has the same exact-read contract that the old per-read File used here had.
fn read_exact_at(file: &File, offset: u64, mut out: &mut [u8]) -> io::Result<()> {
    let mut at = offset;
    while !out.is_empty() {
        match read_at(file, out, at) {
            Ok(0) => return Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
            Ok(read) => {
                at = at
                    .checked_add(read as u64)
                    .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
                out = &mut out[read..];
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Up to `len` bytes from an open loose file, preserving `Read::take`'s short-at-EOF result.
fn read_prefix_at(file: &File, len: usize) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0; len];
    let mut done = 0;
    while done < bytes.len() {
        match read_at(file, &mut bytes[done..], done as u64) {
            Ok(0) => break,
            Ok(read) => done += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    bytes.truncate(done);
    Ok(bytes)
}

/// The first of `roots` with a file `rel`. A leading slash means the same folder: cs_747 has a
/// model `/models/hostage.mdl`.
fn find(roots: &[PathBuf], rel: &str) -> Option<PathBuf> {
    let rel = rel.trim_start_matches('/');
    if Path::new(rel)
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return None;
    }
    let file = |root: &PathBuf| match_path(root, rel, false).filter(|path| path.exists());
    roots.iter().find_map(file)
}

/// Where `rel` is under `root`. Maps made on Windows do not match the case of their files' names,
/// so a name that is not there becomes the one in lower case, then any that differs only in
/// case. A `new` file only needs its folders.
pub(crate) fn match_path(root: &Path, rel: &str, new: bool) -> Option<PathBuf> {
    // On Windows a path that starts with a separator would replace the folder.
    if !winname::allowed(rel) || cfg!(windows) && rel.starts_with(['/', '\\']) {
        return None;
    }
    let path = root.join(text::path(rel));
    if path.exists() {
        return Some(path);
    }
    let path = root.join(text::path(&rel.to_ascii_lowercase()));
    if path.exists() {
        return Some(path);
    }
    // A disk of Windows finds a name in any case, so the folders need no reading for a file
    // that is not there, which a plugin asks about in the middle of a frame.
    if cfg!(windows) && !new {
        return None;
    }
    let (folders, name) = rel.rsplit_once('/').unwrap_or(("", rel));
    let folders = folders.to_ascii_lowercase();
    let mut parts: Vec<&str> = folders.split('/').filter(|part| !part.is_empty()).collect();
    parts.push(name);
    descend(root, &parts, new)
}

fn descend(dir: &Path, parts: &[&str], new: bool) -> Option<PathBuf> {
    let (part, rest) = parts.split_first()?;
    let enter = |path: PathBuf| {
        if rest.is_empty() {
            return Some(path);
        }
        descend(&path, rest, new)
    };
    let part = &*text::path(part);
    let path = dir.join(part);
    if let Some(found) = path.exists().then(|| enter(path.clone())).flatten() {
        return Some(found);
    }
    // The folder of a relative `-game cstrike` is the empty path.
    let folder = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let entries = std::fs::read_dir(folder).into_iter().flatten();
    let mut twins: Vec<_> = entries
        .filter_map(|entry| Some(entry.ok()?.file_name()))
        .filter(|name| name.eq_ignore_ascii_case(part) && name != part.as_os_str())
        .collect();
    twins.sort();
    let twin = twins.iter().find_map(|name| enter(dir.join(name)));
    twin.or_else(|| (new && rest.is_empty()).then_some(path))
}

/// A back slash is a slash. A name without one is not copied: models are looked up in play.
fn fix_slashes(rel: &str) -> Cow<'_, str> {
    if rel.contains('\\') {
        rel.replace('\\', "/").into()
    } else {
        rel.into()
    }
}

/// The path with its last name as it is on the disk, in any case. The folders of the games are
/// part of the paths that pathmatch sees.
pub fn in_any_case(path: PathBuf) -> PathBuf {
    let name = path.file_name().map(text::of_os);
    let found = name
        .zip(path.parent())
        .and_then(|(name, parent)| match_path(parent, &name, true));
    found.unwrap_or(path)
}

/// Makes the folders on the way to the file `rel` under `root`, which only the owner can enter.
/// One that is there already, in any case, is used.
pub(crate) fn make_folders(root: &Path, rel: &str) {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut maker = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut maker, 0o744);
    for (end, _) in rel.match_indices('/').filter(|&(end, _)| end > 0) {
        if let Some(path) = match_path(root, rel[..end].trim_start_matches('/'), true) {
            let _ = maker.create(path);
        }
    }
}

/// The `fallback_dir` in the first search-path liblist.gam: the game whose files it also uses, as
/// Condition Zero uses Counter-Strike's. CheckLiblistForFallbackDir uses FS_Open without a path
/// id, so this includes a liblist inside a pak.
fn fallback_dir(fs: &GameFs) -> Option<String> {
    fallback_name(&fs.read("liblist.gam").ok()?)
}

/// A fallback game's `liblist.gam` is opened through `../<dir>/liblist.gam`, whose name does
/// not match an entry in a pak. Only the first fallback lookup takes the normal search path.
fn fallback_dir_on_disk(dir: &Path) -> Option<String> {
    fallback_name(&std::fs::read(match_path(dir, "liblist.gam", false)?).ok()?)
}

fn fallback_name(text: &[u8]) -> Option<String> {
    /// What is left of `szFallback` beside two bytes.
    const NAME_MAX: usize = 126;
    let text = gs_proto::text::decode(text);
    for line in text.lines() {
        let key = line.get(.."fallback_dir".len());
        if !key.is_some_and(|key| key.eq_ignore_ascii_case("fallback_dir")) {
            continue;
        }
        let name = line
            .split('"')
            .nth(1)
            .filter(|_| line.matches('"').count() > 1)?;
        if name.raw().len() > NAME_MAX {
            return None;
        }
        if !name.is_empty() {
            return Some(name.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy)]
    enum PakFormat {
        Pack,
        Pk64,
    }

    /// A little-endian `PACK` or `PK64` archive written only for these filesystem tests.
    fn write_pak(path: &Path, format: PakFormat, entries: &[(&str, &[u8])]) {
        let (header_len, name_len, entry_len) = match format {
            PakFormat::Pack => (12, 56, 64),
            PakFormat::Pk64 => (20, 112, 128),
        };
        let mut bytes = vec![0; header_len];
        let mut directory = Vec::with_capacity(entries.len() * entry_len);
        for &(name, data) in entries {
            let offset = bytes.len();
            bytes.extend_from_slice(data);
            let mut entry = vec![0; entry_len];
            let name = name.as_bytes();
            assert!(name.len() <= name_len, "test pack entry name");
            entry[..name.len()].copy_from_slice(name);
            match format {
                PakFormat::Pack => {
                    entry[name_len..name_len + 4].copy_from_slice(&(offset as i32).to_le_bytes());
                    entry[name_len + 4..].copy_from_slice(&(data.len() as i32).to_le_bytes());
                }
                PakFormat::Pk64 => {
                    entry[name_len..name_len + 8].copy_from_slice(&(offset as i64).to_le_bytes());
                    entry[name_len + 8..].copy_from_slice(&(data.len() as i64).to_le_bytes());
                }
            }
            directory.extend_from_slice(&entry);
        }
        let directory_at = bytes.len();
        bytes.extend_from_slice(&directory);
        match format {
            PakFormat::Pack => {
                bytes[..4].copy_from_slice(b"PACK");
                bytes[4..8].copy_from_slice(&(directory_at as i32).to_le_bytes());
                bytes[8..12].copy_from_slice(&(directory.len() as i32).to_le_bytes());
            }
            PakFormat::Pk64 => {
                bytes[..4].copy_from_slice(b"PK64");
                bytes[4..12].copy_from_slice(&(directory_at as i64).to_le_bytes());
                bytes[12..20].copy_from_slice(&(directory.len() as i64).to_le_bytes());
            }
        }
        std::fs::write(path, bytes).unwrap();
    }

    fn pak_dir(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("tinyhlds-pak-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn pack_files_supply_maps_models_sounds_and_keep_the_c_search_order() {
        let base = pak_dir("files");
        let full_name = "n".repeat(56);
        write_pak(
            &base.join("pak0.pak"),
            PakFormat::Pack,
            &[
                ("maps/PakMap.bsp", b"map"),
                ("models\\PAK.MDL", b"model"),
                ("sound/pak.wav", b"sound"),
                ("same.txt", b"first"),
                ("same.txt", b"second"),
                ("from0.txt", b"pak0"),
                (&full_name, b"full-name"),
            ],
        );
        write_pak(
            &base.join("pak1.pak"),
            PakFormat::Pk64,
            &[("from1.txt", b"pak1"), ("priority.txt", b"pak1")],
        );
        std::fs::write(base.join("priority.txt"), b"loose").unwrap();
        let later = pak_dir("later");
        std::fs::write(later.join("from0.txt"), b"later loose").unwrap();

        let fs = GameFs::new(vec![base.clone(), later.clone()]);
        assert_eq!(fs.read("MAPS\\pakmap.bsp").unwrap(), b"map");
        assert_eq!(fs.read("models/pak.mdl").unwrap(), b"model");
        assert_eq!(fs.read("sound/PAK.WAV").unwrap(), b"sound");
        let mut sound = fs.resolve("sound/pak.wav").unwrap().open().unwrap();
        let mut bounded = Vec::new();
        sound.read_to_end(&mut bounded).unwrap();
        assert_eq!(bounded, b"sound", "an open pak entry ends at its length");
        sound.seek(SeekFrom::Start(5)).unwrap();
        assert_eq!(sound.read(&mut [0]).unwrap(), 0);
        assert_eq!(
            fs.read("same.txt").unwrap(),
            b"first",
            "CUtlRBTree orders CUtlSymbol IDs, not the name text"
        );
        assert!(
            fs.read(&full_name).is_err(),
            "a 56-byte name runs into its file position before original finds its NUL"
        );
        assert_eq!(
            fs.read("from1.txt").unwrap(),
            b"pak1",
            "highest pak number first"
        );
        assert_eq!(
            fs.read("priority.txt").unwrap(),
            b"loose",
            "folder before its paks"
        );
        assert_eq!(
            fs.read("from0.txt").unwrap(),
            b"pak0",
            "earlier folder pak before later folder"
        );
        assert_eq!(fs.file_size("sound/pak.wav"), 5);
        assert_eq!(
            fs.read_prefix("maps/pakmap.bsp", 124).unwrap(),
            Some(b"map".to_vec())
        );
        let only_this_folder = GameFs::new(vec![base.clone()]);
        assert_eq!(
            only_this_folder.list_maps(|_| ()),
            Vec::<String>::new(),
            "FindFirst keeps the full pak name, so COM_ListMaps asks for maps/maps/PakMap.bsp"
        );

        std::fs::remove_dir_all(base).unwrap();
        std::fs::remove_dir_all(later).unwrap();
    }

    #[test]
    fn path_ids_do_not_see_the_paks_that_an_unqualified_open_sees() {
        let base = pak_dir("ids");
        let game = base.join("game");
        let valve = base.join("valve");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::create_dir_all(&valve).unwrap();
        write_pak(
            &game.join("pak0.pak"),
            PakFormat::Pack,
            &[("only-pak.txt", b"game")],
        );
        write_pak(
            &valve.join("pak0.pak"),
            PakFormat::Pack,
            &[("only-pak.txt", b"default")],
        );

        let fs = GameFs::with_default_game(&game, "valve", false);
        assert_eq!(fs.read("only-pak.txt").unwrap(), b"game");
        assert_eq!(fs.read_game("only-pak.txt").unwrap(), None);
        assert_eq!(fs.read_default_game("only-pak.txt").unwrap(), None);
        assert!(fs.own_file("only-pak.txt").is_none());

        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn broken_pack_files_are_not_searchable() {
        let invalid = |tag: &str, bytes: Vec<u8>| {
            let base = pak_dir(tag);
            std::fs::write(base.join("pak0.pak"), bytes).unwrap();
            let fs = GameFs::new(vec![base.clone()]);
            assert!(fs.read("missing.txt").is_err(), "{tag}");
            std::fs::remove_dir_all(base).unwrap();
        };
        invalid("cut", b"PACK\0\0".to_vec());
        invalid(
            "empty",
            [b"PACK".as_slice(), &[12, 0, 0, 0, 0, 0, 0, 0]].concat(),
        );
        let directory = 12i32.to_le_bytes();
        let too_many = (64 * 32_769i32).to_le_bytes();
        let mut too_many_pak = [b"PACK".as_slice(), &directory, &too_many].concat();
        too_many_pak.resize(12 + 64 * 32_769, 0);
        invalid("count", too_many_pak);
        invalid(
            "cut64",
            [
                b"PK64".as_slice(),
                &20i64.to_le_bytes(),
                &128i64.to_le_bytes(),
            ]
            .concat(),
        );

        let outside = pak_dir("outside");
        write_pak(
            &outside.join("pak0.pak"),
            PakFormat::Pack,
            &[("missing.txt", b"x")],
        );
        let mut bytes = std::fs::read(outside.join("pak0.pak")).unwrap();
        let directory = i32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
        bytes[directory + 56..directory + 60].copy_from_slice(&(-1i32).to_le_bytes());
        std::fs::write(outside.join("pak0.pak"), bytes).unwrap();
        let fs = GameFs::new(vec![outside.clone()]);
        assert!(
            fs.read("missing.txt").is_err(),
            "negative offsets are not opened"
        );
        std::fs::remove_dir_all(outside).unwrap();

        let huge = pak_dir("huge");
        write_pak(
            &huge.join("pak0.pak"),
            PakFormat::Pack,
            &[("missing.txt", b"x")],
        );
        let mut bytes = std::fs::read(huge.join("pak0.pak")).unwrap();
        let directory = i32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
        bytes[directory + 60..directory + 64].copy_from_slice(&i32::MAX.to_le_bytes());
        std::fs::write(huge.join("pak0.pak"), bytes).unwrap();
        let fs = GameFs::new(vec![huge.clone()]);
        assert!(
            fs.read("missing.txt").is_err(),
            "large lengths are not allocated or opened"
        );
        std::fs::remove_dir_all(huge).unwrap();

        let overlap = pak_dir("overlap");
        write_pak(
            &overlap.join("pak0.pak"),
            PakFormat::Pk64,
            &[("first.txt", b"first"), ("second.txt", b"second")],
        );
        let mut bytes = std::fs::read(overlap.join("pak0.pak")).unwrap();
        let directory = i64::from_le_bytes(bytes[4..12].try_into().unwrap()) as usize;
        bytes[directory + 128 + 112..directory + 128 + 120].copy_from_slice(&20i64.to_le_bytes());
        std::fs::write(overlap.join("pak0.pak"), bytes).unwrap();
        let fs = GameFs::new(vec![overlap.clone()]);
        assert_eq!(fs.read("first.txt").unwrap(), b"first");
        assert_eq!(
            fs.read("second.txt").unwrap(),
            b"firsts",
            "overlapping ranges are two legal pak entries"
        );
        std::fs::remove_dir_all(overlap).unwrap();
    }

    /// `PreparePackFile` inserts each complete directory record. Its ranges may share bytes or be
    /// empty; only the record that cannot be read safely is absent in this port.
    #[test]
    fn odd_pack_records_do_not_discard_the_other_records() {
        let base = pak_dir("odd-records");
        let rewrite = |name: &str, change: &dyn Fn(&mut Vec<u8>, usize)| {
            let path = base.join(name);
            let mut bytes = std::fs::read(&path).unwrap();
            let directory = i32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
            change(&mut bytes, directory);
            std::fs::write(path, bytes).unwrap();
        };

        write_pak(
            &base.join("pak0.pak"),
            PakFormat::Pack,
            &[("one", b"one"), ("two", b"two")],
        );
        rewrite("pak0.pak", &|bytes, directory| {
            bytes[directory + 64 + 56..directory + 64 + 60].copy_from_slice(&12i32.to_le_bytes());
        });
        let fs = GameFs::new(vec![base.clone()]);
        assert_eq!(fs.read("one").unwrap(), b"one");
        assert_eq!(fs.read("two").unwrap(), b"one", "shared data range");
        drop(fs);

        write_pak(
            &base.join("pak0.pak"),
            PakFormat::Pack,
            &[("empty-zero", b"x"), ("neighbour", b"y")],
        );
        rewrite("pak0.pak", &|bytes, directory| {
            bytes[directory + 56..directory + 60].copy_from_slice(&0i32.to_le_bytes());
            bytes[directory + 60..directory + 64].copy_from_slice(&0i32.to_le_bytes());
        });
        let fs = GameFs::new(vec![base.clone()]);
        assert_eq!(fs.read("empty-zero").unwrap(), b"");
        assert_eq!(fs.read("neighbour").unwrap(), b"y");
        drop(fs);

        write_pak(
            &base.join("pak0.pak"),
            PakFormat::Pack,
            &[("neighbour", b"y"), ("empty-neighbour", b"")],
        );
        rewrite("pak0.pak", &|bytes, directory| {
            let neighbour = bytes[directory + 56..directory + 60].to_vec();
            bytes[directory + 64 + 56..directory + 64 + 60].copy_from_slice(&neighbour);
        });
        let fs = GameFs::new(vec![base.clone()]);
        assert_eq!(fs.read("empty-neighbour").unwrap(), b"");
        assert_eq!(fs.read("neighbour").unwrap(), b"y");
        drop(fs);

        write_pak(
            &base.join("pak0.pak"),
            PakFormat::Pack,
            &[("spare", b"directory bytes")],
        );
        rewrite("pak0.pak", &|bytes, _| {
            let length = i32::from_le_bytes(bytes[8..12].try_into().unwrap());
            bytes[8..12].copy_from_slice(&(length + 3).to_le_bytes());
        });
        let fs = GameFs::new(vec![base.clone()]);
        assert_eq!(fs.read("spare").unwrap(), b"directory bytes");
        drop(fs);

        write_pak(
            &base.join("pak0.pak"),
            PakFormat::Pack,
            &[("good", b"good"), ("outside", b"bad")],
        );
        rewrite("pak0.pak", &|bytes, directory| {
            bytes[directory + 64 + 60..directory + 64 + 64]
                .copy_from_slice(&i32::MAX.to_le_bytes());
        });
        let fs = GameFs::new(vec![base.clone()]);
        assert_eq!(fs.read("good").unwrap(), b"good");
        assert!(
            fs.read("outside").is_err(),
            "only the outside entry is absent"
        );

        write_pak(
            &base.join("pak0.pak"),
            PakFormat::Pack,
            &[("a.txt", b"first"), ("a.txt", b"outside"), ("b.txt", b"b")],
        );
        rewrite("pak0.pak", &|bytes, directory| {
            bytes[directory + 64 + 60..directory + 64 + 64]
                .copy_from_slice(&i32::MAX.to_le_bytes());
        });
        let fs = GameFs::new(vec![base.clone()]);
        assert!(
            fs.read("a.txt").is_err(),
            "the original tree can select an outside entry over its readable twin"
        );
        std::fs::remove_dir_all(base).unwrap();
    }

    /// The table was generated by a small the original program, compiled outside this repository,
    /// that includes the original engine's symbol table, assigns symbols as the directory is read,
    /// and prints `tree[tree.Find({"a.txt", 0})].value`. It covers every ordering of two equal
    /// names and a different name, then 96 seeded orders with many duplicates.
    #[test]
    fn duplicate_pak_names_follow_the_original_red_black_tree() {
        let entries = |order: &[(&str, u64)]| {
            let mut symbols = PakSymbols::default();
            order
                .iter()
                .map(|&(name, offset)| PakEntry {
                    name: name.as_bytes().to_vec(),
                    name_id: symbols.intern(name.as_bytes()),
                    offset,
                    length: 0,
                    readable: true,
                })
                .collect::<Vec<_>>()
        };
        for (order, wanted) in [
            (&[("a.txt", 1), ("a.txt", 2), ("b.txt", 3)][..], 2),
            (&[("a.txt", 2), ("a.txt", 1), ("b.txt", 3)][..], 1),
            (&[("a.txt", 1), ("b.txt", 3), ("a.txt", 2)][..], 2),
            (&[("a.txt", 2), ("b.txt", 3), ("a.txt", 1)][..], 1),
            (&[("b.txt", 3), ("a.txt", 1), ("a.txt", 2)][..], 1),
            (&[("b.txt", 3), ("a.txt", 2), ("a.txt", 1)][..], 2),
        ] {
            let entries = entries(order);
            let tree = PakTree::new(&entries);
            let name_id = entries
                .iter()
                .find(|entry| entry.name == b"a.txt")
                .unwrap()
                .name_id;
            let index = tree.find(&entries, name_id).unwrap();
            assert_eq!(entries[index].offset, wanted, "{order:?}");
        }

        // Generated by the original tree for 96 orders of 23 names. The LCG and name table below
        // are deliberately duplicated from that program, so each number is its input index.
        let expected = [
            9, 8, 2, 1, 3, 11, 3, 9, 5, 9, 3, 10, 4, 11, 4, 14, 4, 4, 7, 9, 5, 9, 11, 3, 6, 8, 4,
            5, 17, 4, 6, 10, 11, 10, 3, 7, 6, 6, 2, 4, 11, 8, 5, 3, 3, 16, 12, 5, 4, 9, 13, 7, 1,
            3, 7, 10, 10, 3, 3, 2, 10, 6, 13, 6, 10, 5, 10, 9, 3, 3, 6, 10, 7, 7, 4, 11, 8, 3, 3,
            3, 9, 7, 3, 6, 10, 8, 7, 10, 15, 7, 8, 4, 3, 10, 3, 1,
        ];
        let names = [
            "a.txt", "b.txt", "a.txt", "c.txt", "d.txt", "a.txt", "e.txt",
        ];
        let mut seed = 0x9e37_79b9u32;
        for wanted in expected {
            let mut entries = Vec::new();
            let mut symbols = PakSymbols::default();
            for index in 0..23 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let name = names[((seed >> 27) % 7) as usize];
                entries.push(PakEntry {
                    name: name.as_bytes().to_vec(),
                    name_id: symbols.intern(name.as_bytes()),
                    offset: index,
                    length: 0,
                    readable: true,
                });
            }
            let tree = PakTree::new(&entries);
            let name_id = entries
                .iter()
                .find(|entry| entry.name == b"a.txt")
                .unwrap()
                .name_id;
            let index = tree.find(&entries, name_id).unwrap();
            assert_eq!(index, wanted);
        }
    }

    /// FS_stat and FS_fopen retry the numbered archives in any letter case before the normal search
    /// begins.
    #[test]
    fn a_numbered_pak_is_found_in_any_letter_case() {
        let base = pak_dir("uppercase-pak");
        write_pak(
            &base.join("PAK0.PAK"),
            PakFormat::Pack,
            &[("in-pak.txt", b"case-insensitive pak name")],
        );
        assert_eq!(
            GameFs::new(vec![base.clone()]).read("in-pak.txt").unwrap(),
            b"case-insensitive pak name"
        );
        std::fs::remove_dir_all(base).unwrap();
    }

    /// The WAD reader gets the bytes through COM_LoadFile, so a valid WAD3 in a pak is an input
    /// to the same parser as a loose decal WAD.
    #[test]
    fn a_wad_is_read_from_a_pak() {
        let base = pak_dir("pak-wad");
        let wad = [
            b"WAD3".as_slice(),
            &0i32.to_le_bytes(),
            &12i32.to_le_bytes(),
        ]
        .concat();
        write_pak(
            &base.join("pak0.pak"),
            PakFormat::Pack,
            &[("decals.wad", wad.as_slice())],
        );
        let bytes = GameFs::new(vec![base.clone()]).read("decals.wad").unwrap();
        assert!(crate::decals::read_wad3(&bytes).unwrap().is_empty());
        std::fs::remove_dir_all(base).unwrap();
    }

    /// AddPackFileFromPath asks GetFileTime for `pak0.pak` after it has added the pak search path.
    /// Thus a valve pak keeps the earlier cstrike pak's time.
    #[test]
    fn a_pak_uses_the_first_search_path_time_of_its_numbered_file() {
        use std::fs::FileTimes;
        use std::time::{Duration, SystemTime};

        let base = pak_dir("pak-time");
        let (game, valve) = (base.join("cstrike"), base.join("valve"));
        std::fs::create_dir_all(&game).unwrap();
        std::fs::create_dir_all(&valve).unwrap();
        let (first, later) = (game.join("pak0.pak"), valve.join("pak0.pak"));
        write_pak(&first, PakFormat::Pack, &[("game.txt", b"game")]);
        write_pak(&later, PakFormat::Pack, &[("valve.txt", b"valve")]);
        let time = |path: &Path, seconds| {
            let file = File::options().write(true).open(path).unwrap();
            file.set_times(
                FileTimes::new()
                    .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)),
            )
            .unwrap();
        };
        time(&first, 2_000_000_000);
        time(&later, 2_100_000_000);
        let expected = fs_os::changed(&std::fs::metadata(&first).unwrap());
        let fs = GameFs::new(vec![game, valve.clone()]);
        let valve_time = fs
            .paths
            .iter()
            .find_map(|path| match path {
                SearchPath::Pack(pak) if pak.path.parent() == Some(valve.as_path()) => {
                    Some(pak.time)
                }
                _ => None,
            })
            .unwrap();
        assert_eq!(valve_time, expected);
        std::fs::remove_dir_all(base).unwrap();
    }

    /// The fixed Sys_FindNext stops only when it receives the first string again. A pak FindFirst
    /// result is `maps/a.bsp`, but all following pak results are stripped to `a.bsp`; COM_ListMaps
    /// therefore prints b, a, b and reaches the later pak rather than stopping at its a.
    #[test]
    fn map_listing_keeps_the_first_pak_name_but_strips_the_rest() {
        let base = pak_dir("pak-listing");
        let (game, valve) = (base.join("cstrike"), base.join("valve"));
        std::fs::create_dir_all(&game).unwrap();
        std::fs::create_dir_all(&valve).unwrap();
        for root in [&game, &valve] {
            write_pak(
                &root.join("pak0.pak"),
                PakFormat::Pack,
                &[("maps/a.bsp", b"a"), ("maps/b.bsp", b"b")],
            );
        }
        let mut fs = GameFs::new(vec![game.clone(), valve]);
        fs.game_name = "cstrike".into();
        assert_eq!(fs.list_maps(|_| ()), ["b.bsp", "a.bsp", "b.bsp"]);
        std::fs::remove_dir_all(base).unwrap();
    }

    /// A CFileHandle for a pak uses the FILE opened while it was mounted (AddPackFileFromPath).
    /// Replacing its name cannot change an in-progress map read or download.
    #[test]
    fn a_mounted_pak_keeps_its_open_file_after_its_name_is_replaced() {
        let base = pak_dir("open-handle");
        let old = base.join("pak0.pak");
        let new = base.join("new.pak");
        write_pak(
            &old,
            PakFormat::Pack,
            &[
                ("keep.txt", b"old bytes"),
                ("keep.txt.ztmp", b"old packed bytes"),
            ],
        );
        let fs = GameFs::new(vec![base.clone()]);
        let found = fs.resolve("keep.txt").unwrap();
        let packed = Files::find(&fs, "keep.txt.ztmp").unwrap();
        write_pak(
            &new,
            PakFormat::Pack,
            &[
                ("keep.txt", b"new bytes"),
                ("keep.txt.ztmp", b"new packed bytes"),
            ],
        );
        // Std renames over an open file by the POSIX rules of NTFS, which Wine lacks.
        if let Err(error) = std::fs::rename(new, old) {
            if !cfg!(windows) {
                panic!("{error}");
            }
            eprintln!("skipped: this system does not rename over an open file: {error}");
            std::fs::remove_dir_all(base).unwrap();
            return;
        }
        assert_eq!(found.read().unwrap(), b"old bytes");
        assert_eq!(packed.read_all().unwrap(), b"old packed bytes");
        let mut reader = found.open().unwrap();
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"old bytes");
        std::fs::remove_dir_all(base).unwrap();
    }

    /// `Open` and `GetFileTime` retry a later search path after `fopen` fails.
    #[cfg(unix)]
    #[test]
    fn an_unopenable_loose_file_falls_through_to_a_pak() {
        use std::os::unix::fs::PermissionsExt;

        let base = pak_dir("open-fallthrough");
        let loose = base.join("maps/x.bsp");
        std::fs::create_dir_all(loose.parent().unwrap()).unwrap();
        std::fs::write(&loose, b"loose").unwrap();
        std::fs::set_permissions(&loose, std::fs::Permissions::from_mode(0o000)).unwrap();
        write_pak(
            &base.join("pak0.pak"),
            PakFormat::Pack,
            &[("maps/x.bsp", b"pak")],
        );
        let fs = GameFs::new(vec![base.clone()]);
        assert!(File::open(&loose).is_err(), "the test needs fopen to fail");
        assert_eq!(fs.read("maps/x.bsp").unwrap(), b"pak");
        let pak_time = fs
            .paths
            .iter()
            .find_map(|path| match path {
                SearchPath::Pack(pak) => Some(pak.time),
                _ => None,
            })
            .unwrap();
        assert_eq!(fs.file_time("maps/x.bsp"), pak_time);
        std::fs::set_permissions(&loose, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::remove_dir_all(base).unwrap();
    }

    /// FindFile does not trim a leading slash before its pak lookup.
    #[test]
    fn a_leading_slash_is_literal_for_a_pak_but_not_for_a_loose_file() {
        let base = pak_dir("leading-slash");
        write_pak(
            &base.join("pak0.pak"),
            PakFormat::Pack,
            &[("models/x.mdl", b"pak model")],
        );
        let fs = GameFs::new(vec![base.clone()]);
        assert!(fs.read("/models/x.mdl").is_err());
        assert_eq!(fs.read("models/x.mdl").unwrap(), b"pak model");
        std::fs::remove_dir_all(base).unwrap();
    }

    /// `resources.toml`: its folders come first for reading, and nothing is written there.
    #[test]
    fn the_custom_folder_comes_before_the_game_folder() {
        let base = pak_dir("custom-folder");
        let write = |path: &str, text: &str| {
            let path = base.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        for folder in ["cstrike", "cstrike_hd", "cstrike_custom", "extra"] {
            write(&format!("{folder}/models/all.mdl"), folder);
            write(&format!("{folder}/maps/{folder}.bsp"), folder);
            write(&format!("{folder}/maps/both.bsp"), folder);
        }
        write("cstrike/models/stock.mdl", "stock");
        write("extra/models/extra.mdl", "extra");
        write("cstrike_custom/liblist.gam", "edicts \"5000\"");
        write("cstrike_custom/server.cfg", "custom");
        write("cstrike/server.cfg", "own");
        write_pak(
            &base.join("cstrike_custom/pak0.pak"),
            PakFormat::Pack,
            &[("sound/packed.wav", b"packed")],
        );
        let game = base.join("cstrike");
        let text = |fs: &GameFs, rel: &str| {
            fs.read(rel)
                .ok()
                .map(|data| String::from_utf8(data).unwrap())
        };
        let maps = |fs: &GameFs| {
            let mut maps = fs.list_maps(|_| ());
            maps.sort();
            let custom = maps.iter().filter(|map| *map == "cstrike_custom.bsp");
            assert!(custom.count() <= 1, "{maps:?}");
            // The passes over the game folder name its maps more than once, as the original does.
            maps.dedup();
            maps
        };

        // Without the file.
        let fs = GameFs::of_game(&game);
        assert!(fs.custom_errors().is_empty());
        assert_eq!(text(&fs, "models/all.mdl").unwrap(), "cstrike_custom");
        assert_eq!(text(&fs, "models/stock.mdl").unwrap(), "stock");
        assert_eq!(text(&fs, "sound/packed.wav").unwrap(), "packed");
        assert_eq!(text(&fs, "models/extra.mdl"), None);
        assert!(Files::find(&fs, "models/all.mdl").is_some_and(|file| file.size() == Some(14)));
        assert_eq!(fs.read_script("server.cfg").unwrap(), b"own");
        assert_eq!(fs.liblist().edicts, GameFs::default().liblist().edicts);
        assert_eq!(
            maps(&fs),
            [
                "both.bsp",
                "cstrike.bsp",
                "cstrike_custom.bsp",
                "cstrike_hd.bsp"
            ]
        );
        fs.write_game("new.txt", b"new").unwrap();
        assert!(game.join("new.txt").is_file());
        assert_eq!(Files::target(&fs, "x.ztmp"), game.join("x.ztmp"));
        // A file that comes while the server runs.
        write("cstrike_custom/models/stock.mdl", "later");
        assert_eq!(text(&fs, "models/stock.mdl").unwrap(), "later");

        let config = "cstrike/addons/th/configs/resources.toml";
        write(config, "folders = [\"extra\", \"{game}_custom\"]");
        let fs = GameFs::of_game(&game);
        assert_eq!(text(&fs, "models/all.mdl").unwrap(), "extra");
        assert_eq!(text(&fs, "models/stock.mdl").unwrap(), "later");
        assert!(maps(&fs).contains(&"extra.bsp".to_owned()));

        write(config, "folders = []");
        let fs = GameFs::of_game(&game);
        assert_eq!(text(&fs, "models/all.mdl").unwrap(), "cstrike_hd");
        assert_eq!(maps(&fs), ["both.bsp", "cstrike.bsp", "cstrike_hd.bsp"]);

        // A wrong name is left out; the others count.
        write(
            config,
            "folder = 1\nfolders = [\"../extra\", \"..\", \"\", 3, \"extra\"]",
        );
        let fs = GameFs::of_game(&game);
        assert_eq!(fs.custom_errors().len(), 5, "{:?}", fs.custom_errors());
        assert_eq!(text(&fs, "models/all.mdl").unwrap(), "extra");
        for wrong in ["folders = 1", "folders = ["] {
            write(config, wrong);
            let fs = GameFs::of_game(&game);
            assert_eq!(fs.custom_errors().len(), 1);
            assert_eq!(text(&fs, "models/all.mdl").unwrap(), "cstrike_custom");
        }
        // The file that the server writes is the default.
        write(
            config,
            include_str!("../../../plugins/th/configs/resources.toml"),
        );
        let fs = GameFs::of_game(&game);
        assert!(fs.custom_errors().is_empty());
        assert_eq!(text(&fs, "models/all.mdl").unwrap(), "cstrike_custom");
        std::fs::remove_dir_all(base).unwrap();
    }

    /// `GetWritePath(NULL)` sees the default-writable pak path between the no-write `_hd` directory
    /// and the ordinary game folder.
    #[test]
    fn a_pak_of_the_hd_folder_is_the_target_for_a_compressed_download() {
        let base = pak_dir("pak-write-path");
        let (game, hd, valve) = (
            base.join("cstrike"),
            base.join("cstrike_hd"),
            base.join("valve"),
        );
        std::fs::create_dir_all(&game).unwrap();
        std::fs::create_dir_all(&hd).unwrap();
        std::fs::create_dir_all(&valve).unwrap();
        write_pak(&hd.join("pak0.pak"), PakFormat::Pack, &[("x.txt", b"x")]);
        let fs = GameFs::with_default_game(&game, "valve", true);
        assert_eq!(
            Files::target(&fs, "x.txt.ztmp"),
            hd.join("x.txt.ztmp"),
            "the first writable search path is the mounted hd pak"
        );
        std::fs::remove_dir_all(base).unwrap();
    }

    /// CheckLiblistForFallbackDir opens through the search path, so a game's fallback can be
    /// supplied by its pak.
    #[test]
    fn a_liblist_inside_a_pak_adds_its_fallback_game() {
        let base = pak_dir("pak-liblist");
        let game = base.join("czero");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::create_dir_all(base.join("cstrike")).unwrap();
        write_pak(
            &game.join("pak0.pak"),
            PakFormat::Pack,
            &[("liblist.gam", b"fallback_dir \"cstrike\"\n")],
        );
        std::fs::write(base.join("cstrike/fallback.txt"), b"fallback").unwrap();
        std::fs::create_dir_all(base.join("valve")).unwrap();
        std::fs::write(base.join("valve/fallback.txt"), b"default game").unwrap();
        assert_eq!(
            GameFs::of_game(&game).read("fallback.txt").unwrap(),
            b"fallback"
        );
        std::fs::remove_dir_all(base).unwrap();
    }

    /// Only the game's own `liblist.gam` uses the ordinary search path. A nested fallback is opened
    /// as `../<dir>/liblist.gam`, so its pak entry is not considered.
    #[test]
    fn a_nested_fallback_does_not_read_liblist_from_a_pak() {
        let base = pak_dir("nested-pak-liblist");
        let (game, fallback, nested) =
            (base.join("czero"), base.join("cstrike"), base.join("other"));
        for dir in [&game, &fallback, &nested] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(game.join("liblist.gam"), "fallback_dir \"cstrike\"\n").unwrap();
        write_pak(
            &fallback.join("pak0.pak"),
            PakFormat::Pack,
            &[("liblist.gam", b"fallback_dir \"other\"\n")],
        );
        std::fs::write(nested.join("only-nested.txt"), b"nested").unwrap();

        assert!(
            GameFs::of_game(&game).read("only-nested.txt").is_err(),
            "a fallback's pak cannot add another fallback"
        );
        std::fs::remove_dir_all(base).unwrap();
    }

    /// As before, a fallback's own setting is found in any letter case.
    #[test]
    fn a_nested_fallback_setting_is_found_in_any_letter_case() {
        let base = pak_dir("nested-liblist-case");
        for (dir, name, below) in [
            ("czero", "liblist.gam", "mymod"),
            ("mymod", "Liblist.gam", "other"),
        ] {
            std::fs::create_dir_all(base.join(dir)).unwrap();
            let text = format!("fallback_dir \"{below}\"\n");
            std::fs::write(base.join(dir).join(name), text).unwrap();
        }
        std::fs::create_dir_all(base.join("other")).unwrap();
        std::fs::write(base.join("other/only-nested.txt"), b"nested").unwrap();
        let fs = GameFs::of_game(&base.join("czero"));
        assert_eq!(fs.read("only-nested.txt").unwrap(), b"nested");
        std::fs::remove_dir_all(base).unwrap();
    }

    /// Two full paks have more names than the 16-bit numbers of CUtlSymbol.
    #[test]
    fn two_full_paks_do_not_stop_the_server() {
        let base = pak_dir("full-paks");
        for number in 0..2 {
            let names: Vec<String> = (0..MAX_DIR_PACK_FILES)
                .map(|file| format!("p{number}/{file}"))
                .collect();
            let files: Vec<_> = names.iter().map(|name| (name.as_str(), &b""[..])).collect();
            let path = base.join(format!("pak{number}.pak"));
            write_pak(&path, PakFormat::Pack, &files);
        }
        let fs = GameFs::new(vec![base.clone()]);
        assert_eq!(fs.file_size("p0/32767"), 0);
        assert_eq!(fs.file_size("p1/32767"), 0);
        std::fs::remove_dir_all(base).unwrap();
    }

    /// The search for the fallback setting reaches the first pak, so `liblist.gam` has a lower
    /// number than the names of the later pak.
    #[test]
    fn a_lookup_between_two_paks_numbers_its_name() {
        let base = pak_dir("lookup-symbol");
        let (game, valve) = (base.join("cstrike"), base.join("valve"));
        std::fs::create_dir_all(&game).unwrap();
        std::fs::create_dir_all(&valve).unwrap();
        write_pak(&game.join("pak0.pak"), PakFormat::Pack, &[("x", b"x")]);
        write_pak(
            &valve.join("pak0.pak"),
            PakFormat::Pack,
            &[
                ("b.txt", b"b"),
                ("liblist.gam", b"1"),
                ("liblist.gam", b"2"),
            ],
        );
        let fs = GameFs::of_game(&game);
        assert_eq!(fs.read("liblist.gam").unwrap(), b"2");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_folder_counts_as_a_found_file() {
        let base = pak_dir("folder");
        std::fs::create_dir_all(base.join("maps/folder.bsp")).unwrap();
        let fs = GameFs::new(vec![base.clone()]);
        assert!(fs.resolve("maps/folder.bsp").is_some());
        assert!(
            fs.read("maps/folder.bsp").is_err(),
            "opening the folder still fails"
        );
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_game_reads_its_own_files_then_those_of_the_games_it_builds_on() {
        let base = std::env::temp_dir().join(format!("tinyhlds-fs-{}", std::process::id()));
        let put = |rel: &str, text: &str| {
            let path = base.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        put(
            "czero/liblist.gam",
            "game \"CZ\"\r\nfallback_dir \"cstrike\"\r\n",
        );
        for dir in ["czero", "cstrike", "valve"] {
            put(&format!("{dir}/in_{dir}.txt"), dir);
            put(&format!("{dir}/first.txt"), dir);
        }
        put("valve/Sound/Door.WAV", "case");
        let fs = GameFs::of_game(&base.join("czero"));
        let read = |rel: &str| String::from_utf8(fs.read(rel).unwrap()).unwrap();
        assert_eq!(read("first.txt"), "czero");
        assert_eq!(read("in_cstrike.txt"), "cstrike");
        assert_eq!(read("in_valve.txt"), "valve");
        assert_eq!(read("Sound/door.wav"), "case");
        assert_eq!(read("/first.txt"), "czero", "a leading slash is ignored");
        assert_eq!(fs.read_game("in_valve.txt").unwrap(), None);
        assert_eq!(
            fs.read_default_game("first.txt").unwrap().unwrap(),
            b"valve"
        );
        fs.write_game("listip.cfg", b"").unwrap();
        assert!(base.join("czero/listip.cfg").is_file());
        std::fs::remove_dir_all(base).unwrap();
    }

    /// What pathmatch makes of a name on a disk that tells the cases apart.
    #[test]
    fn a_file_and_its_folders_are_found_and_written_in_any_case() {
        let base = std::env::temp_dir().join(format!("tinyhlds-case-{}", std::process::id()));
        let game = base.join("cstrike");
        for dir in ["sub/Deep", "Twin", "twin"] {
            std::fs::create_dir_all(game.join(dir)).unwrap();
        }
        std::fs::write(game.join("sub/Old.cfg"), "old").unwrap();
        std::fs::write(game.join("Twin/a.txt"), "a").unwrap();
        let fs = GameFs::new(vec![game.clone()]);
        assert_eq!(fs.read("SUB/OLD.CFG").unwrap(), b"old");
        assert_eq!(fs.read("TWIN/a.txt").unwrap(), b"a", "only one twin has it");
        for (name, file) in [
            ("SUB/z.cfg", "sub/z.cfg"),
            ("Sub\\DEEP\\New.cfg", "sub/Deep/New.cfg"),
            // A file that is there is written over, whatever the case of the name.
            ("sub/old.cfg", "sub/Old.cfg"),
            ("/top.cfg", "top.cfg"),
        ] {
            fs.write_game(name, name.as_bytes()).unwrap();
            assert_eq!(std::fs::read(game.join(file)).unwrap(), name.as_bytes());
        }
        // On Windows the disk itself finds both.
        if cfg!(unix) {
            assert!(!game.join("SUB").exists() && !game.join("sub/old.cfg").exists());
        }
        for name in ["none/z.cfg", "../z.cfg", "SUB/../../z.cfg", "sub"] {
            assert!(fs.write_game(name, b"").is_err(), "{name}");
        }
        assert!(!base.join("z.cfg").exists());
        std::fs::remove_dir_all(base).unwrap();
    }

    fn nav_fs(tag: &str) -> (PathBuf, GameFs) {
        let base = install(&format!("nav-{tag}"), &["cstrike/maps/de_dust2.bsp"]);
        let fs = GameFs::new(vec![base.join("cstrike")]);
        (base, fs)
    }

    fn navigation_temporaries(folder: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(folder)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with('.') && name.ends_with(".tmp"))
            })
            .collect()
    }

    #[test]
    fn navigation_save_replaces_an_existing_file_and_removes_its_temporary_file() {
        let (base, fs) = nav_fs("bytes");
        let nav = base.join("cstrike/maps/de_dust2.nav");
        std::fs::write(&nav, b"old navigation bytes").unwrap();
        let bytes = b"navigation bytes\0stay intact";
        let file = fs.begin_nav_file("de_dust2").unwrap();
        let temporary = file.temporary.clone();
        assert_eq!(
            navigation_temporaries(nav.parent().unwrap()),
            vec![temporary.clone()]
        );
        file.finish(bytes).unwrap();
        assert_eq!(
            fs.read_game("maps/de_dust2.nav").unwrap().as_deref(),
            Some(bytes.as_slice())
        );
        assert_eq!(std::fs::read(&nav).unwrap(), bytes);
        assert!(!temporary.exists());
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn navigation_save_removes_its_temporary_file_after_a_failed_finish() {
        let (base, fs) = nav_fs("failed-finish");
        let nav = base.join("cstrike/maps/de_dust2.nav");
        std::fs::write(&nav, b"old navigation bytes").unwrap();
        let file = fs.begin_nav_file("de_dust2").unwrap();
        let temporary = file.temporary.clone();
        std::fs::remove_file(&temporary).unwrap();
        assert!(file.finish(b"new navigation bytes").is_err());
        assert!(!temporary.exists());
        assert_eq!(std::fs::read(&nav).unwrap(), b"old navigation bytes");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn navigation_save_removes_an_unfinished_temporary_file() {
        let (base, fs) = nav_fs("unfinished");
        let nav = base.join("cstrike/maps/de_dust2.nav");
        std::fs::write(&nav, b"old navigation bytes").unwrap();
        let file = fs.begin_nav_file("de_dust2").unwrap();
        let temporary = file.temporary.clone();
        drop(file);
        assert!(!temporary.exists());
        assert_eq!(std::fs::read(&nav).unwrap(), b"old navigation bytes");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn navigation_save_accepts_a_map_below_maps() {
        let (base, fs) = nav_fs("nested");
        std::fs::create_dir(base.join("cstrike/maps/sub")).unwrap();
        fs.begin_nav_file("sub/de_x")
            .unwrap()
            .finish(b"nested navigation bytes")
            .unwrap();
        assert_eq!(
            std::fs::read(base.join("cstrike/maps/sub/de_x.nav")).unwrap(),
            b"nested navigation bytes"
        );
        std::fs::remove_dir_all(base).unwrap();
    }

    // Symbolic links need a right that a Windows user lacks.
    #[cfg(unix)]
    #[test]
    fn navigation_save_does_not_follow_a_map_folder_link() {
        use std::os::unix::fs::symlink;

        let (base, fs) = nav_fs("nested-link");
        let outside = base.join("outside");
        std::fs::create_dir(&outside).unwrap();
        symlink(&outside, base.join("cstrike/maps/sub")).unwrap();
        assert!(fs.begin_nav_file("sub/de_x").is_err());
        assert!(!outside.join("de_x.nav").exists());
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn navigation_save_refuses_a_bad_map_name() {
        let (base, fs) = nav_fs("bad-name");
        for map in [
            "",
            ".",
            "..",
            "../outside",
            "./outside",
            "sub/../outside",
            "/tmp/outside",
            "de\\dust2",
            "a\0b",
        ] {
            assert!(fs.begin_nav_file(map).is_err(), "{map:?}");
        }
        assert_eq!(
            std::fs::read_dir(base.join("cstrike/maps"))
                .unwrap()
                .count(),
            1
        );
        std::fs::remove_dir_all(base).unwrap();
    }

    // Unix file modes.
    #[cfg(unix)]
    #[test]
    fn navigation_save_reports_a_read_only_folder() {
        use std::os::unix::fs::PermissionsExt;

        let (base, fs) = nav_fs("read-only");
        let maps = base.join("cstrike/maps");
        std::fs::set_permissions(&maps, std::fs::Permissions::from_mode(0o000)).unwrap();
        let readable = std::fs::read_dir(&maps).is_ok();
        let result = fs.begin_nav_file("de_dust2");
        std::fs::set_permissions(&maps, std::fs::Permissions::from_mode(0o700)).unwrap();
        if readable {
            eprintln!("skipped: this user reads every folder");
            std::fs::remove_dir_all(base).unwrap();
            return;
        }
        assert!(result.is_err());
        std::fs::remove_dir_all(base).unwrap();
    }

    // Unix file modes.
    #[cfg(unix)]
    #[test]
    fn navigation_save_refuses_a_read_only_existing_file() {
        use std::os::unix::fs::PermissionsExt;

        let (base, fs) = nav_fs("read-only-file");
        let nav = base.join("cstrike/maps/de_dust2.nav");
        std::fs::write(&nav, b"old navigation bytes").unwrap();
        std::fs::set_permissions(&nav, std::fs::Permissions::from_mode(0o444)).unwrap();
        let writable = OpenOptions::new().write(true).open(&nav).is_ok();
        let result = fs.begin_nav_file("de_dust2");
        std::fs::set_permissions(&nav, std::fs::Permissions::from_mode(0o644)).unwrap();
        if writable {
            eprintln!("skipped: this user writes every file");
            std::fs::remove_dir_all(base).unwrap();
            return;
        }
        assert_eq!(
            result.err().expect("the read-only file is refused").kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(std::fs::read(&nav).unwrap(), b"old navigation bytes");
        std::fs::remove_dir_all(base).unwrap();
    }

    // Unix file modes.
    #[cfg(unix)]
    #[test]
    fn navigation_save_keeps_the_old_mode_and_gives_a_new_file_mode_0640() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        let (base, fs) = nav_fs("mode");
        let maps = base.join("cstrike/maps");
        let old = maps.join("de_dust2.nav");
        std::fs::write(&old, b"old navigation bytes").unwrap();
        std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o641)).unwrap();
        let file = fs.begin_nav_file("de_dust2").unwrap();
        assert_eq!(
            std::fs::metadata(&file.temporary).unwrap().mode() & 0o7777,
            0o641
        );
        file.finish(b"replacement").unwrap();
        assert_eq!(std::fs::metadata(&old).unwrap().mode() & 0o7777, 0o641);

        let file = fs.begin_nav_file("de_aztec").unwrap();
        assert_eq!(
            std::fs::metadata(&file.temporary).unwrap().mode() & 0o7777,
            0o640
        );
        file.finish(b"new file").unwrap();
        assert_eq!(
            std::fs::metadata(maps.join("de_aztec.nav")).unwrap().mode() & 0o7777,
            0o640
        );
        std::fs::remove_dir_all(base).unwrap();
    }

    // Symbolic links need a right that a Windows user lacks.
    #[cfg(unix)]
    #[test]
    fn navigation_save_does_not_follow_a_file_link() {
        use std::os::unix::fs::symlink;

        let (base, fs) = nav_fs("link");
        let outside = base.join("outside.nav");
        std::fs::write(&outside, b"keep this file").unwrap();
        let nav = base.join("cstrike/maps/de_dust2.nav");
        symlink(&outside, &nav).unwrap();
        assert!(fs.begin_nav_file("de_dust2").is_err());
        assert_eq!(std::fs::read(&outside).unwrap(), b"keep this file");
        assert!(std::fs::symlink_metadata(&nav)
            .unwrap()
            .file_type()
            .is_symlink());
        std::fs::remove_file(&nav).unwrap();
        std::fs::hard_link(&outside, &nav).unwrap();
        fs.begin_nav_file("de_dust2")
            .unwrap()
            .finish(b"new bytes")
            .unwrap();
        assert_eq!(std::fs::read(outside).unwrap(), b"keep this file");
        assert_eq!(std::fs::read(&nav).unwrap(), b"new bytes");
        std::fs::remove_dir_all(base).unwrap();
    }

    // Symbolic links need a right that a Windows user lacks.
    #[cfg(unix)]
    #[test]
    fn navigation_save_works_in_a_linked_maps_folder() {
        let base = install("nav-linked-folder", &["shared/de_dust2.bsp", "cstrike/a"]);
        std::os::unix::fs::symlink(base.join("shared"), base.join("cstrike/maps")).unwrap();
        let fs = GameFs::new(vec![base.join("cstrike")]);
        fs.begin_nav_file("de_dust2")
            .unwrap()
            .finish(b"nav")
            .unwrap();
        assert_eq!(
            std::fs::read(base.join("shared/de_dust2.nav")).unwrap(),
            b"nav"
        );
        std::fs::remove_dir_all(base).unwrap();
    }

    /// A folder with the `files` in it, each with its own path as its text.
    fn install(tag: &str, files: &[&str]) -> PathBuf {
        let base = std::env::temp_dir().join(format!("tinyhlds-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for file in files {
            let path = base.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, file).unwrap();
        }
        base
    }

    /// BEnabledHDAddon: the game, the one it builds on and the default one each have an `_hd`
    /// folder.
    #[test]
    fn the_hd_folders_are_left_out_with_nohdmodels() {
        let files = ["czero", "cstrike", "valve"]
            .map(|dir| [format!("{dir}/{dir}.txt"), format!("{dir}_hd/{dir}.txt")]);
        let files: Vec<_> = files.iter().flatten().map(String::as_str).collect();
        let base = install("hd", &files);
        std::fs::write(base.join("czero/liblist.gam"), "fallback_dir \"cstrike\"").unwrap();
        for dir in ["czero", "cstrike", "valve"] {
            let first = |hd| {
                let fs = GameFs::with_default_game(&base.join("czero"), "valve", hd);
                String::from_utf8(fs.read(&format!("{dir}.txt")).unwrap()).unwrap()
            };
            assert_eq!(first(true), format!("{dir}_hd/{dir}.txt"));
            assert_eq!(first(false), format!("{dir}/{dir}.txt"));
        }
        std::fs::remove_dir_all(base).unwrap();
    }

    /// `-basedir` names the default game (COM_SetupDirectories).
    #[test]
    fn the_default_game_can_have_another_name() {
        let base = install("basedir", &["hl/a.txt", "hl_hd/b.txt", "valve/v.txt"]);
        let fs = GameFs::with_default_game(&base.join("cstrike"), "hl", true);
        assert_eq!(fs.read("a.txt").ok().as_deref(), Some(&b"hl/a.txt"[..]));
        assert_eq!(
            fs.read_default_game("b.txt").unwrap().unwrap(),
            b"hl_hd/b.txt"
        );
        assert!(fs.read("v.txt").is_err());
        std::fs::remove_dir_all(base).unwrap();
    }

    /// The path match sees the whole path, so the folders of the games too.
    #[test]
    fn the_folders_of_the_games_are_found_in_any_case() {
        let base = install(
            "folders",
            &["CStrike/b.txt", "Valve/v.txt", "czero_HD/h.txt"],
        );
        std::fs::create_dir(base.join("czero")).unwrap();
        std::fs::write(base.join("czero/LibList.gam"), "fallback_dir \"cstrike\"").unwrap();
        let fs = GameFs::of_game(&base.join("czero"));
        for (name, text) in [("b.txt", "CStrike/b.txt"), ("v.txt", "Valve/v.txt")] {
            assert_eq!(fs.read(name).ok().as_deref(), Some(text.as_bytes()));
        }
        assert_eq!(
            fs.read("h.txt").ok().as_deref(),
            Some(&b"czero_HD/h.txt"[..])
        );
        std::fs::remove_dir_all(base).unwrap();
    }

    /// CheckLiblistForFallbackDir: what valve builds on is not asked, and a name has 126 bytes at
    /// most. A longer one comes after valve.
    #[test]
    fn the_games_below_end_at_valve_and_at_a_name_that_is_too_long() {
        let long = "x".repeat(127);
        let files = [format!("{long}/l.txt"), format!("{}/m.txt", &long[1..])];
        let base = install(
            "below",
            &[
                "other/o.txt",
                "cstrike/c.txt",
                "valve/l.txt",
                "valve/m.txt",
                &files[0],
                &files[1],
            ],
        );
        let builds_on = |dir: &str, on: &str| {
            let text = format!("fallback_dir \"{on}\"");
            std::fs::write(base.join(dir).join("liblist.gam"), text).unwrap();
            GameFs::of_game(&base.join("cstrike"))
        };
        builds_on("valve", "other");
        assert!(builds_on("cstrike", "valve").read("o.txt").is_err());
        let l = builds_on("cstrike", &long).read("l.txt").unwrap();
        assert_eq!(l, b"valve/l.txt");
        let m = builds_on("cstrike", &long[1..]).read("m.txt").unwrap();
        assert_eq!(m, files[1].as_bytes());
        assert!(builds_on("cstrike", "other").read("o.txt").is_ok());
        std::fs::remove_dir_all(base).unwrap();
    }

    /// COM_AddDefaultDir: the other reader of liblist.gam takes a name without quotes too, and puts
    /// its folder at the end of the search path, without an `_hd` folder.
    #[test]
    fn a_fallback_dir_without_quotes_comes_last() {
        let base = install(
            "unquoted",
            &[
                "cstrike/c.txt",
                "cstrike/v.txt",
                "cstrike_hd/h.txt",
                "valve/v.txt",
            ],
        );
        std::fs::create_dir(base.join("czero")).unwrap();
        let text = "url_info http://x\nFallback_Dir cstrike // Counter-Strike\n";
        std::fs::write(base.join("czero/liblist.gam"), text).unwrap();
        let fs = GameFs::of_game(&base.join("czero"));
        assert_eq!(
            fs.read("c.txt").ok().as_deref(),
            Some(&b"cstrike/c.txt"[..])
        );
        assert_eq!(fs.read("v.txt").unwrap(), b"valve/v.txt");
        assert_eq!(fs.read_script("v.txt").unwrap(), b"cstrike/v.txt");
        assert!(fs.read("h.txt").is_err());
        std::fs::remove_dir_all(base).unwrap();
    }

    /// DLL_SetModKey: `edicts` raises the entity limit, never lowers it, and a key other than
    /// these makes the game a mod only for the folder `valve`.
    #[test]
    fn liblist_edicts_raises_the_entity_limit() {
        let base = install("edicts", &["valve/v.txt"]);
        let liblist = base.join("valve/liblist.gam");
        for (text, slots, is_mod) in [
            ("edicts \"1800\"\n", 1800 + 45, false),
            ("Edicts 100\n", 900 + 45, false),
            ("url_info x\ngamedll_linux \"dlls/cs.so\"\n", 900 + 45, true),
        ] {
            std::fs::write(&liblist, text).unwrap();
            let fs = GameFs::of_game(&base.join("valve"));
            assert_eq!(fs.ents_for_player_slots(4), slots, "{text}");
            assert_eq!(fs.liblist().is_mod, is_mod, "{text}");
        }
        // COM_EntsForPlayerSlots: -num_edicts only raises the number.
        let mut fs = GameFs::of_game(&base.join("valve"));
        fs.raise_edicts(1000);
        fs.raise_edicts(950);
        assert_eq!(fs.ents_for_player_slots(1), 1000);
        fs.raise_edicts(i32::MAX);
        assert_eq!(fs.ents_for_player_slots(1), 32_000);
        assert!(i16::try_from(fs.ents_for_player_slots(32)).is_ok());
        std::fs::remove_dir_all(base).unwrap();
    }

    /// FixSlashes. What a player names keeps its bytes.
    #[test]
    fn a_back_slash_in_a_name_is_a_slash() {
        let base = install("slash", &["game/sub/a.txt"]);
        let fs = GameFs::of_game(&base.join("game"));
        assert_eq!(fs.file_size("sub\\a.txt"), 14);
        assert!(fs.resolve("..\\game\\sub\\a.txt").is_none());
        assert!(Files::find(&fs, "sub\\a.txt").is_none());
        std::fs::remove_dir_all(base).unwrap();
    }

    /// Cmd_Exec_f: GAMECONFIG, then GAME, then all. The game that this one builds on is in GAME
    /// too.
    #[test]
    fn a_script_is_taken_from_the_games_own_folder_first() {
        let base = install(
            "script",
            &[
                "czero/a.cfg",
                "czero/sub/a.cfg",
                "czero_hd/sub/a.cfg",
                "czero_hd/a.cfg",
                "czero_hd/b.cfg",
                "czero_downloads/b.cfg",
                "czero_downloads/c.cfg",
                "cstrike/c.cfg",
                "cstrike_hd/c.cfg",
                "valve/d.cfg",
            ],
        );
        std::fs::write(base.join("czero/liblist.gam"), "fallback_dir \"cstrike\"").unwrap();
        let fs = GameFs::of_game(&base.join("czero"));
        let read = |name: &str| String::from_utf8(fs.read_script(name).unwrap()).unwrap();
        assert_eq!(read("a.cfg"), "czero/a.cfg");
        assert_eq!(read("b.cfg"), "czero_hd/b.cfg");
        assert_eq!(read("c.cfg"), "cstrike/c.cfg");
        assert_eq!(read("d.cfg"), "valve/d.cfg");
        assert_eq!(read("sub\\a.cfg"), "czero/sub/a.cfg");
        assert!(fs.read_script("e.cfg").is_err());
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn missing_files_have_size_minus_one_and_no_path() {
        let fs = GameFs::new(vec![PathBuf::from("/nonexistent-tinyhlds")]);
        assert_eq!(fs.file_size("maps/x.bsp"), -1);
        assert!(fs.resolve("../etc/passwd").is_none());
        assert!(fs.read("maps/x.bsp").is_err());
    }

    #[test]
    fn map_listing_walks_the_c_search_path_and_skips_an_unreadable_folder() {
        let base = std::env::temp_dir().join(format!("tinyhlds-maps-{}", std::process::id()));
        let cstrike = base.join("cstrike");
        for dir in [
            base.join("cstrike_hd/maps"),
            base.join("cstrike_downloads/maps"),
            cstrike.join("maps"),
        ] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(
            cstrike.join("maps/a.bsp"),
            [30i32.to_le_bytes().as_slice(), &[7; 200]].concat(),
        )
        .unwrap();
        std::fs::write(cstrike.join("maps/z.bsp"), b"old").unwrap();
        std::fs::write(cstrike.join("maps/v.bsp"), b"head").unwrap();
        std::fs::write(base.join("cstrike_hd/maps/h.bsp"), b"head").unwrap();
        std::fs::write(base.join("cstrike_downloads/maps/d.bsp"), b"head").unwrap();
        std::fs::create_dir_all(base.join("valve/maps")).unwrap();
        std::fs::write(base.join("valve/maps/v.bsp"), b"head").unwrap();
        std::fs::write(base.join("valve/maps/ignored.bsp"), b"head").unwrap();
        let fs = GameFs::of_game(&cstrike);
        assert_eq!(
            fs.list_maps(|_| ()),
            ["h.bsp", "z.bsp", "v.bsp", "a.bsp", "z.bsp", "v.bsp", "a.bsp", "d.bsp", "v.bsp"]
        );
        assert_eq!(
            fs.read_prefix("maps/a.bsp", 124).unwrap().unwrap().len(),
            124
        );
        std::fs::write(cstrike.join("maps/aim_x.v2.bsp"), b"head").unwrap();
        assert!(
            !fs.list_maps(|_| ()).contains(&"aim_x.v2.bsp".to_string()),
            "the Linux C wildcard uses the first dot after *"
        );
        let unreadable = base.join("unreadable");
        std::fs::create_dir(&unreadable).unwrap();
        std::fs::write(unreadable.join("maps"), b"not a directory").unwrap();
        assert_eq!(
            match_path(&unreadable, "maps", false),
            Some(unreadable.join("maps")),
            "the listing reaches read_dir for this search path"
        );
        let fs = GameFs::new(vec![unreadable, cstrike.clone()]);
        assert_eq!(
            fs.list_maps(|_| ()),
            ["z.bsp", "v.bsp", "a.bsp"],
            "one non-directory maps path does not end original enumeration"
        );
        std::fs::remove_dir_all(base).unwrap();
    }

    /// The answers are those of the original function, compiled.
    #[test]
    fn a_mask_picks_the_names_that_the_c_file_select_picks() {
        for (mask, name, fits) in [
            ("*.bsp", "de_dust2.bsp", true),
            ("*.bsp", "DE_DUST2.BSP", true),
            ("*.bsp", ".bsp", true),
            ("*.bsp", "aim_x.v2.bsp", false),
            ("*.bsp", "a..bsp", false),
            ("*.bsp", "a.bspx", false),
            ("*.bsp", "a.bs", false),
            ("*.bsp", "bsp", false),
            ("*.bsp", "\u{e9}.bsp", true),
            ("*.*", "noext", true),
            ("*.*", "..", false),
            ("*", "a", true),
            ("*", ".", false),
            ("*.HL?", "save.hl1", true),
            ("*.HL?", "save.hl", false),
            ("*.HL?", "save.hl12", false),
            ("a?c", "ABC", true),
            ("a?c", "ac", false),
            ("*b*d", "abcd", true),
            ("*bd", "abbd", false),
            ("a*", "a", false),
            ("*?", "abc", false),
            ("*?", "ab?", true),
            ("abc", "ABC", true),
            ("abc", "abcd", false),
            ("", "a", false),
        ] {
            assert_eq!(
                file_select(mask.as_bytes(), name.as_bytes()),
                fits,
                "{mask} {name}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_name_of_windows_never_leaves_the_game_folder() {
        let base = std::env::temp_dir().join(format!("tinyhlds-winname-{}", std::process::id()));
        std::fs::create_dir_all(base.join("cstrike/sub")).unwrap();
        std::fs::write(base.join("outside.txt"), b"outside").unwrap();
        std::fs::write(base.join("cstrike/in.txt"), b"in").unwrap();
        let fs = GameFs::new(vec![base.join("cstrike")]);
        let absolute = base.join("outside.txt").to_str().unwrap().to_owned();
        for name in [
            "../outside.txt",
            "..\\outside.txt",
            "sub/../../outside.txt",
            "sub\\..\\..\\outside.txt",
            absolute.as_str(),
            "C:outside.txt",
            "\\\\localhost\\c$\\x",
            "NUL",
            "nul.txt",
            "sub/CON",
            "com1.cfg",
            "in.txt:stream",
            "in.txt.",
            "in.txt ",
            ".. /outside.txt",
        ] {
            assert!(fs.read(name).is_err(), "{name:?} is read");
            assert!(fs.write_game(name, b"x").is_err(), "{name:?} is written");
        }
        for name in [
            "\\in.txt",
            "/in.txt",
            "\\\\localhost\\c$\\x",
            "//localhost/c$/x",
        ] {
            assert!(match_path(&base, name, true).is_none(), "{name:?}");
        }
        assert_eq!(fs.read("IN.TXT").unwrap(), b"in");
        assert_eq!(std::fs::read(base.join("outside.txt")).unwrap(), b"outside");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_folder_with_a_map_name_is_listed_as_stat_finds_it() {
        let base = std::env::temp_dir().join(format!("tinyhlds-mapdir-{}", std::process::id()));
        std::fs::create_dir_all(base.join("cstrike/maps/dir.bsp")).unwrap();
        for name in ["a.bsp", "Z.bsp", "z.bsp", "\u{e9}.BSP", "_x.bsp"] {
            std::fs::write(base.join("cstrike/maps").join(name), b"").unwrap();
        }
        let fs = GameFs::new(vec![base.join("cstrike")]);
        // The order FindFirstFile and FindNextFile give for these names.
        assert_eq!(
            fs.list_maps(|_| ()),
            // On Windows z.bsp and Z.bsp are one file, under the name that made it.
            ["\u{e9}.BSP", "z.bsp", "dir.bsp", "a.bsp", "_x.bsp", "Z.bsp"]
                .into_iter()
                .filter(|name| cfg!(unix) || *name != "z.bsp")
                .collect::<Vec<_>>()
        );
        std::fs::remove_dir_all(base).unwrap();
    }
}
