//! The .hpk files that hold what players upload, above all `custom.hpk` with their logos: a
//! 12-byte header, the lumps, and a directory with a resource, an offset and a length for each.
//!
//! Every byte of such a file can come from a player. A length, offset or count of it is only a
//! request: what is read is bounded by the file and by the limits below, and what the original
//! takes from memory it never wrote is zero here.

use gs_proto::text::Text as _;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use gs_hooks::surface::CvarRef;
use gs_proto::md5::md5;
use gs_proto::strtools::atoi;

use crate::cmd::{Args, Env};
use crate::cvars::Cvars;
use crate::fs::{FileReader, GameFs};

const STAMP: &[u8; 4] = b"HPAK";
const HASHPAK_VERSION: i32 = 1;
const HEADER_LEN: usize = 12;
/// sizeof(hash_pack_entry_t): the resource, nOffset and nFileLength.
const ENTRY_LEN: usize = PakResource::LEN + 8;
const MAX_FILE_SIZE: i32 = 0x20000;
const MAX_FILE_ENTRIES: i32 = 0x8000;
/// The longest file name, MAX_PATH without its NUL.
const NAME_MAX: usize = 259;
/// Where a name without an end stops. The original has room for 260 bytes of it.
const RUN_MAX: usize = 4096;
/// hpkremove writes a lump to its full length up to this one, also when the file ends before it.
const PAD_MAX: u64 = 1 << 20;
/// hpkremove stops when the new file is this much longer than the old one. Only a file whose
/// entries share their bytes, or ask for bytes that it does not have, gets there.
const GROW_MAX: u64 = 16 << 20;
/// The queue takes no more than this until the next map, some thousand logos. The original has no
/// limit, so a player who comes back with a new logo each time fills its memory.
const QUEUE_MAX: usize = 32 << 20;
/// How long a lookup trusts what it knows of the file, before it looks for a change from outside.
const TRUSTED: Duration = Duration::from_secs(1);

/// resource_t, as the engine keeps it in memory and in an .hpk file. The two list pointers behind
/// it are zero in our files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PakResource {
    /// szFileName. Nothing says that it ends with a NUL.
    pub name: [u8; 64],
    /// The resourcetype_t, unchecked.
    pub kind: i32,
    pub index: i32,
    pub download_size: i32,
    pub flags: u8,
    pub md5: [u8; 16],
    pub playernum: u8,
    pub reserved: [u8; 32],
}

impl PakResource {
    pub const LEN: usize = 136;

    pub fn from_bytes(b: &[u8; Self::LEN]) -> Self {
        Self {
            name: array(b, 0),
            kind: int(b, 64),
            index: int(b, 68),
            download_size: int(b, 72),
            flags: b[76],
            md5: array(b, 77),
            playernum: b[93],
            reserved: array(b, 94),
        }
    }

    pub fn to_bytes(&self) -> [u8; Self::LEN] {
        let mut b = [0; Self::LEN];
        b[..64].copy_from_slice(&self.name);
        b[64..68].copy_from_slice(&self.kind.to_le_bytes());
        b[68..72].copy_from_slice(&self.index.to_le_bytes());
        b[72..76].copy_from_slice(&self.download_size.to_le_bytes());
        b[76] = self.flags;
        b[77..93].copy_from_slice(&self.md5);
        b[93] = self.playernum;
        b[94..126].copy_from_slice(&self.reserved);
        b
    }

    /// The name up to its NUL.
    pub fn file_name(&self) -> String {
        c_string(&self.to_bytes())
    }
}

fn array<const N: usize>(b: &[u8], at: usize) -> [u8; N] {
    std::array::from_fn(|i| b[at + i])
}

fn int(b: &[u8], at: usize) -> i32 {
    i32::from_le_bytes(array(b, at))
}

/// The text at the start of `b`. A name that fills its field runs on into the next one, as in C.
fn c_string(b: &[u8]) -> String {
    let text = b.split(|&c| c == 0).next().unwrap_or_default();
    gs_proto::text::decode(text).into_owned()
}

pub(crate) fn hex(md5: &[u8]) -> String {
    md5.iter().map(|b| format!("{b:02x}")).collect()
}

/// One hash_pack_entry_t of a directory, with what is behind it.
#[derive(Clone, Copy)]
struct Entry<'a>(&'a [u8]);

impl Entry<'_> {
    fn resource(self) -> PakResource {
        PakResource::from_bytes(&array(self.0, 0))
    }

    fn md5(self) -> [u8; 16] {
        array(self.0, 77)
    }

    fn offset(self) -> i32 {
        int(self.0, PakResource::LEN)
    }

    fn length(self) -> i32 {
        int(self.0, PakResource::LEN + 4)
    }

    /// The start of the line that the commands print for an entry.
    fn line(self) -> String {
        let res = self.resource();
        let kind = match res.kind {
            0 => "sound",
            1 => "skin",
            2 => "model",
            3 => "decal",
            4 => "generic",
            5 => "event",
            _ => "?",
        };
        // The pinned build divides without rounding to a float first.
        let size = f64::from(res.download_size) / 1024.0;
        // A name without a NUL runs on into the next entries, as in memory.
        let name = file_base(&self.0[..self.0.len().min(RUN_MAX)]);
        format!("{kind:>10} {size:.2}K {name}")
    }
}

/// The directory of a file: its entries, one after the other.
struct Directory(Vec<u8>);

impl Directory {
    fn iter(&self) -> impl DoubleEndedIterator<Item = Entry<'_>> {
        (0..self.0.len())
            .step_by(ENTRY_LEN)
            .map(|at| Entry(&self.0[at..]))
    }

    fn find(&self, md5: &[u8; 16]) -> Option<Entry<'_>> {
        self.iter().find(|e| e.md5() == *md5)
    }

    fn count(&self) -> i32 {
        (self.0.len() / ENTRY_LEN) as i32
    }
}

/// An open .hpk file. The methods keep the rules of the C library that the original relies on: a
/// seek to a negative place does nothing, and a read stops at the end of the file.
struct Pak {
    file: Box<dyn FileReader>,
    stamp: [u8; 4],
    version: i32,
    directory: i32,
}

/// Why a file has no directory.
enum BadPak {
    Stamp,
    Version,
    Count(i32),
}

impl BadPak {
    fn text(&self, name: &str, who: &str) -> String {
        match self {
            Self::Stamp => format!("{name} is not an HPAK file\n"),
            Self::Version => format!("{who}:  version mismatch\n"),
            Self::Count(n) => bogus_count(*n),
        }
    }
}

impl Pak {
    fn open(file: Box<dyn FileReader>) -> Option<Self> {
        let mut pak = Self {
            file,
            stamp: [0; 4],
            version: 0,
            directory: 0,
        };
        let mut b = [0; HEADER_LEN];
        pak.read(&mut b);
        pak.stamp = array(&b, 0);
        pak.version = int(&b, 4);
        pak.directory = int(&b, 8);
        Some(pak)
    }

    fn header(&self, directory: i32) -> [u8; HEADER_LEN] {
        let mut b = [0; HEADER_LEN];
        b[..4].copy_from_slice(&self.stamp);
        b[4..8].copy_from_slice(&self.version.to_le_bytes());
        b[8..].copy_from_slice(&directory.to_le_bytes());
        b
    }

    fn seek(&mut self, at: i32) {
        if let Ok(at) = u64::try_from(at) {
            let _ = self.file.seek(SeekFrom::Start(at));
        }
    }

    /// Fills `buf` from the file. What the file does not have stays as it is.
    fn read(&mut self, buf: &mut [u8]) {
        let mut done = 0;
        while done < buf.len() {
            match self.file.read(&mut buf[done..]) {
                Ok(0) => break,
                Ok(n) => done += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
    }

    /// The entries, or the count that the limits refuse.
    fn entries(&mut self) -> Result<Directory, i32> {
        self.seek(self.directory);
        let mut count = [0; 4];
        self.read(&mut count);
        let count = i32::from_le_bytes(count);
        if !(1..=MAX_FILE_ENTRIES).contains(&count) {
            return Err(count);
        }
        let mut entries = vec![0; count as usize * ENTRY_LEN];
        self.read(&mut entries);
        Ok(Directory(entries))
    }

    /// The directory, after the checks in the order that every reader has.
    fn checked(&mut self) -> Result<Directory, BadPak> {
        if self.stamp != *STAMP {
            return Err(BadPak::Stamp);
        }
        if self.version != HASHPAK_VERSION {
            return Err(BadPak::Version);
        }
        self.entries().map_err(BadPak::Count)
    }

    /// The whole lump, for a length that the caller has checked.
    fn lump<'a>(&mut self, entry: Entry, buf: &'a mut Vec<u8>) -> &'a [u8] {
        buf.clear();
        buf.resize(entry.length().max(0) as usize, 0);
        self.seek(entry.offset());
        self.read(buf);
        buf
    }

    /// What HPAK_GetDataPointer gives when a lump runs past EOF: the bytes that the file has.
    fn short_lump(&mut self, entry: Entry) -> Vec<u8> {
        self.seek(entry.offset());
        let mut lump = Vec::new();
        let length = entry.length().max(0) as u64;
        let _ = self.file.by_ref().take(length).read_to_end(&mut lump);
        lump
    }
}

/// A lump that waits in memory for the next map (hash_pack_queue_t).
#[derive(Debug)]
struct Queued {
    pak: String,
    resource: PakResource,
    data: Vec<u8>,
}

/// gp_hpak_queue, and what the last lookup read from a file.
#[derive(Debug, Default)]
pub(crate) struct HpakQueue {
    /// The newest is last here; the original has it first.
    lumps: Vec<Queued>,
    /// The newest lump with each hash.
    newest: HashMap<[u8; 16], usize>,
    /// The length of all lumps.
    bytes: usize,
    /// The operator knows that the queue is full.
    told: bool,
    known: Option<Known>,
}

impl HpakQueue {
    fn find(&self, pak: &str, md5: &[u8; 16]) -> Option<&Queued> {
        let newest = *self.newest.get(md5)?;
        let same = |q: &&Queued| q.pak.eq_ignore_ascii_case(pak) && q.resource.md5 == *md5;
        self.lumps[..=newest].iter().rev().find(same)
    }

    fn fits(&self, size: usize) -> bool {
        self.bytes + size <= QUEUE_MAX
    }
}

/// The directory of a file in memory. A player can ask for a lookup a thousand times with one
/// packet, so the file is read again only when it has changed.
#[derive(Debug)]
struct Known {
    pak: String,
    looked: Instant,
    stamp: Option<Stamp>,
    /// The first entry with each hash, or the text that says why there is no directory.
    entries: Result<HashMap<[u8; 16], PakResource>, String>,
}

/// Which file it is, when it was written and its length.
type Stamp = (Option<std::path::PathBuf>, i64, u64);

impl Known {
    fn read(fs: &GameFs, pak: &str, old: Option<Self>) -> Self {
        let name = pak_name(pak, NAME_MAX);
        let found = fs.find_open(&name.replace('\\', "/"));
        let stamp = found.as_ref().map(|file| {
            (
                file.disk_path().map(Path::to_path_buf),
                file.time(),
                file.size(),
            )
        });
        let looked = Instant::now();
        if let Some(old) = old.filter(|old| old.pak == pak && old.stamp == stamp) {
            return Self { looked, ..old };
        }
        let mut entries = Ok(HashMap::new());
        if let Some(mut file) = found.and_then(|file| file.open().ok()).and_then(Pak::open) {
            entries = match file.checked() {
                // The first of two with the same hash counts, so it goes in last.
                Ok(directory) => Ok(directory
                    .iter()
                    .rev()
                    .map(|e| (e.md5(), e.resource()))
                    .collect()),
                Err(bad) => Err(bad.text(&name, "HPAK_List")),
            };
        }
        Self {
            pak: pak.to_string(),
            looked,
            stamp,
            entries,
        }
    }
}

/// Whether the queue takes a lump of `size` bytes. The operator hears once for each map that it
/// does not. A lump that is too long for a file is refused when it comes, so it counts as a long one.
pub(crate) fn has_room(cvars: &mut Cvars, size: usize) -> bool {
    if cvars.hpak.fits(size.min(MAX_FILE_SIZE as usize)) {
        return true;
    }
    if !std::mem::replace(&mut cvars.hpak.told, true) {
        let note = "the players brought too many new logos: no more until the next map";
        cvars.log_mut().diag(note);
    }
    false
}

/// Con_Printf.
macro_rules! con {
    ($cvars:expr, $($text:tt)*) => {
        $cvars.log_mut().print(&format!($($text)*))
    };
}
pub(crate) use con;

/// `pak` in a buffer of `max` bytes, with `.hpk` when it has no extension.
fn pak_name(pak: &str, max: usize) -> String {
    default_extension(&gs_proto::text::cut(pak, max), ".hpk")
}

pub(crate) fn default_extension(path: &str, extension: &str) -> String {
    let file = path.rfind(['/', '\\']).map_or(0, |i| i + 1);
    // The first byte of the path is not looked at.
    if path[file..].rfind('.').is_some_and(|i| file + i > 0) {
        return path.to_string();
    }
    format!("{path}{extension}")
}

fn strip_extension(path: &str) -> &str {
    let file = path.rfind(['/', '\\']).map_or(0, |i| i + 1);
    path[file..].find('.').map_or(path, |i| &path[..file + i])
}

/// The file name without its folders and its last extension, of a name in C memory.
fn file_base(name: &[u8]) -> String {
    let name = name.split(|&c| c == 0).next().unwrap_or_default();
    // PATHSEPARATOR is only this on Linux.
    let separator = |c: &u8| *c == b'/';
    let start = name.iter().rposition(separator).map_or(0, |i| i + 1);
    // A dot counts only behind the last separator.
    let end = match name.iter().rposition(|c| separator(c) || *c == b'.') {
        Some(i) if name[i] == b'.' => i,
        _ => name.len(),
    };
    gs_proto::text::decode(&name[start..end.max(start)]).into_owned()
}

/// The file that a reader opens through the full filesystem search path, including a pak entry.
fn open(fs: &GameFs, name: &str) -> Option<Pak> {
    fs.find_open(&name.replace('\\', "/"))
        .and_then(|file| file.open().ok())
        .and_then(Pak::open)
}

/// The file that a writer reads through the full search path, and the one that FS_Unlink then
/// deletes: the first that is there, also when it did not open. A pak has no disk file to delete.
fn open_for_replace(fs: &GameFs, name: &str) -> Option<(Pak, Option<std::path::PathBuf>)> {
    let name = name.replace('\\', "/");
    let pak = Pak::open(fs.find_open(&name)?.open().ok()?)?;
    let first = fs.resolve(&name);
    let old = first.and_then(|file| file.disk_path().map(Path::to_path_buf));
    Some((pak, old))
}

/// The directory of a file that a reader opened, or None after the text that says why not.
fn directory(cvars: &mut Cvars, pak: &mut Pak, name: &str, who: &str) -> Option<Directory> {
    match pak.checked() {
        Ok(directory) => Some(directory),
        Err(bad) => {
            cvars.log_mut().print(&bad.text(name, who));
            None
        }
    }
}

fn bogus_count(n: i32) -> String {
    format!("ERROR: HPAK had bogus # of directory entries:  {n}\n")
}

/// The lump with the hash `md5`: from the queue, else from the file. A lump that is longer than
/// the file gives the bytes that the file has.
pub fn data(cvars: &mut Cvars, fs: &GameFs, pak: &str, md5: &[u8; 16]) -> Option<Vec<u8>> {
    if let Some(queued) = cvars.hpak.find(pak, md5) {
        return Some(queued.data.clone());
    }
    let name = pak_name(pak, NAME_MAX);
    let mut file = open(fs, &name)?;
    let directory = directory(cvars, &mut file, &name, "HPAK_List")?;
    let entry = directory.find(md5)?;
    Some(file.short_lump(entry))
}

/// The resource with the hash `md5`: from the queue, else from the file.
pub fn resource_for_hash(
    cvars: &mut Cvars,
    fs: &GameFs,
    pak: &str,
    md5: &[u8; 16],
) -> Option<PakResource> {
    if let Some(queued) = cvars.hpak.find(pak, md5) {
        return Some(queued.resource.clone());
    }
    let mut known = cvars.hpak.known.take();
    if !(known.as_ref()).is_some_and(|k| k.pak == pak && k.looked.elapsed() < TRUSTED) {
        known = Some(Known::read(fs, pak, known));
    }
    match &cvars.hpak.known.insert(known?).entries {
        Ok(entries) => entries.get(md5).cloned(),
        Err(text) => {
            let text = text.clone();
            cvars.log_mut().print(&text);
            None
        }
    }
}

/// The resource at `index` of the file, from 1.
pub fn resource_for_index(
    cvars: &mut Cvars,
    fs: &GameFs,
    pak: &str,
    index: i32,
) -> Option<PakResource> {
    let name = pak_name(pak, NAME_MAX);
    let Some(mut file) = open(fs, &name) else {
        con!(cvars, "ERROR: couldn't open {name}.\n");
        return None;
    };
    let directory = directory(cvars, &mut file, &name, "HPAK_List")?;
    if index < 1 || index > directory.count() {
        con!(
            cvars,
            "ERROR: HPAK bogus directory entry request:  {index}\n"
        );
        return None;
    }
    let entry = directory.iter().nth(index as usize - 1)?;
    Some(entry.resource())
}

/// Adds the lump `data` to a file, or to the queue: the file is then written at the next map.
///
/// No caller of the original gives an open file in place of the data.
pub fn add_lump(
    cvars: &mut Cvars,
    fs: &GameFs,
    queue: bool,
    pak: &str,
    resource: &PakResource,
    data: &[u8],
) {
    let size = resource.download_size;
    if !(1024..=MAX_FILE_SIZE).contains(&size) {
        con!(
            cvars,
            "HPAK_AddLump called with bogus lump, size:  {size}\n"
        );
        return;
    }
    let Some(data) = data.get(..size as usize) else {
        con!(
            cvars,
            "HPAK_AddLump called with invalid arguments:  no file handle\n"
        );
        return;
    };
    let actual = md5(data);
    if actual != resource.md5 {
        con!(cvars, "HPAK_AddLump called with bogus lump, md5 mismatch\n");
        con!(cvars, "Purported:  {}\n", hex(&resource.md5));
        con!(cvars, "Actual   :  {}\n", hex(&actual));
        con!(cvars, "Ignoring lump addition\n");
        return;
    }
    if queue {
        add_to_queue(cvars, pak, resource, data);
        return;
    }
    write_lumps(cvars, fs, pak, &[Lump { resource, data }]);
}

/// A lump whose size and hash are right.
struct Lump<'a> {
    resource: &'a PakResource,
    data: &'a [u8],
}

/// The part of HPAK_AddLump behind its checks, for several lumps with one copy of the file. The
/// file is the same as after one call for each. Returns how many lumps are done: a file that
/// cannot take all of them is looked at again for the next one, which says why.
fn write_lumps(cvars: &mut Cvars, fs: &GameFs, pak: &str, lumps: &[Lump]) -> usize {
    cvars.hpak.known = None;
    let name = pak_name(pak, NAME_MAX).replace('\\', "/");
    let opened = open_for_replace(fs, &name);
    let Some((mut file, old)) = opened else {
        create_pak(cvars, fs, pak, lumps[0].resource, lumps[0].data);
        return 1;
    };
    let Some(mut temp) = Temp::create(fs, &name) else {
        con!(cvars, "ERROR: couldn't open {}.\n", temp_name(&name));
        return 1;
    };
    if file.version != HASHPAK_VERSION {
        con!(cvars, "Invalid .hpk version in HPAK_AddLump\n");
        return 1;
    }
    // The original has copied the file by now, so a seek that fails leaves it at the end.
    let directory = if file.directory < 0 {
        Err(0)
    } else {
        file.entries()
    };
    let directory = match directory {
        Ok(directory) => directory,
        Err(n) => {
            con!(
                cvars,
                "ERROR: .hpk had bogus # of directory entries:  {n}\n"
            );
            return 1;
        }
    };
    let mut known: HashSet<_> = directory.iter().map(Entry::md5).collect();
    let mut new = Vec::new();
    let mut end = file.directory;
    let mut done = 0;
    for lump in lumps {
        // The file is full, or its directory is too far behind for an offset.
        if end < 0 || directory.count() + new.len() as i32 > MAX_FILE_ENTRIES {
            break;
        }
        done += 1;
        if known.insert(lump.resource.md5) {
            new.push((lump, end));
            end = end.wrapping_add(lump.resource.download_size);
        }
    }
    if new.is_empty() {
        return done;
    }
    let written = (|| {
        file.file.rewind()?;
        io::copy(&mut file.file, &mut temp.file)?;
        temp.file.seek(SeekFrom::Start(file.directory as u64))?;
        for (lump, _) in &new {
            temp.file.write_all(lump.data)?;
        }
        let count = directory.count() + new.len() as i32;
        let mut tail = count.to_le_bytes().to_vec();
        tail.extend(merged(&directory, new));
        temp.file.write_all(&tail)?;
        temp.file.rewind()?;
        temp.file.write_all(&file.header(end))
    })();
    // Windows does not give a name to another file while the old one is open.
    drop(file);
    let written = written.and_then(|()| temp.replace(fs, old.as_deref(), &name));
    report(cvars, &name, written);
    done
}

/// The entries with the new ones, each in front of the first whose hash is not above its own.
fn merged(old: &Directory, mut new: Vec<(&Lump, i32)>) -> Vec<u8> {
    new.sort_by_key(|(lump, _)| std::cmp::Reverse(lump.resource.md5));
    let mut new = new.into_iter().peekable();
    let mut all = Vec::with_capacity(old.0.len() + new.len() * ENTRY_LEN);
    for e in old.iter() {
        while let Some((lump, at)) = new.next_if(|(lump, _)| lump.resource.md5 >= e.md5()) {
            all.extend(entry(lump.resource, at));
        }
        all.extend(&e.0[..ENTRY_LEN]);
    }
    for (lump, at) in new {
        all.extend(entry(lump.resource, at));
    }
    all
}

fn entry(resource: &PakResource, offset: i32) -> [u8; ENTRY_LEN] {
    let mut b = [0; ENTRY_LEN];
    b[..PakResource::LEN].copy_from_slice(&resource.to_bytes());
    b[PakResource::LEN..][..4].copy_from_slice(&offset.to_le_bytes());
    b[PakResource::LEN + 4..].copy_from_slice(&resource.download_size.to_le_bytes());
    b
}

/// Tells the operator that a disk error kept the file as it was. The original does not look.
fn report(cvars: &mut Cvars, name: &str, written: io::Result<()>) {
    if let Err(e) = written {
        let note = format!("{name} is not changed: {e}");
        cvars.log_mut().diag(&note);
    }
}

/// The `.hp2` file that a new version is written to. It is deleted unless it replaces the file.
struct Temp {
    file: File,
    path: std::path::PathBuf,
}

fn temp_name(name: &str) -> String {
    default_extension(strip_extension(name), ".hp2")
}

impl Temp {
    fn create(fs: &GameFs, name: &str) -> Option<Self> {
        let path = fs.game_path(&temp_name(name).replace('\\', "/"))?;
        let file = File::create(&path).ok()?;
        Some(Self { file, path })
    }

    /// Puts the new loose version in the place of the disk file `old`, when there was one. There
    /// is no moment without a file; the original deletes the old one first.
    fn replace(&mut self, fs: &GameFs, old: Option<&Path>, name: &str) -> io::Result<()> {
        let new = fs
            .game_path(&name.replace('\\', "/"))
            .ok_or(io::ErrorKind::InvalidInput)?;
        // The old file can have the name in another letter case, or be in another folder. That
        // folder can be a link to this one.
        let same = old.is_some_and(|old| match (old.canonicalize(), new.canonicalize()) {
            (Ok(old), Ok(new)) => old == new,
            _ => false,
        });
        std::fs::rename(&self.path, &new)?;
        if !same {
            if let Some(old) = old {
                let _ = std::fs::remove_file(old);
            }
        }
        Ok(())
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        // Not there any more after `replace`.
        let _ = std::fs::remove_file(&self.path);
    }
}

fn add_to_queue(cvars: &mut Cvars, pak: &str, resource: &PakResource, data: &[u8]) {
    if !has_room(cvars, data.len()) {
        return;
    }
    let queue = &mut cvars.hpak;
    queue.newest.insert(resource.md5, queue.lumps.len());
    queue.bytes += data.len();
    queue.lumps.push(Queued {
        pak: pak.to_string(),
        resource: resource.clone(),
        data: data.to_vec(),
    });
}

/// Writes the lumps that wait in memory to their files, the newest first.
pub fn flush(cvars: &mut Cvars, fs: &GameFs) {
    let mut queue = std::mem::take(&mut cvars.hpak).lumps;
    queue.reverse();
    for same in queue.chunk_by(|a, b| a.pak == b.pak) {
        let lumps: Vec<_> = same
            .iter()
            .map(|q| Lump {
                resource: &q.resource,
                data: &q.data,
            })
            .collect();
        let mut left = &lumps[..];
        while !left.is_empty() {
            left = &left[write_lumps(cvars, fs, &same[0].pak, left)..];
        }
    }
}

/// A new file with one lump. The hash of the lump is checked by the caller.
fn create_pak(cvars: &mut Cvars, fs: &GameFs, pak: &str, resource: &PakResource, data: &[u8]) {
    let name = pak_name(pak, NAME_MAX);
    con!(cvars, "Creating HPAK {name}.\n");
    let file = fs.game_path(&name.replace('\\', "/")).map(File::create);
    let Some(Ok(mut file)) = file else {
        con!(
            cvars,
            "ERROR: couldn't open new .hpk, check access rights to {name}.\n"
        );
        return;
    };
    let mut bytes = Vec::with_capacity(HEADER_LEN + data.len() + 4 + ENTRY_LEN);
    bytes.extend(STAMP);
    bytes.extend(HASHPAK_VERSION.to_le_bytes());
    bytes.extend((HEADER_LEN as i32 + data.len() as i32).to_le_bytes());
    bytes.extend(data);
    bytes.extend(1i32.to_le_bytes());
    bytes.extend(entry(resource, HEADER_LEN as i32));
    if let Err(e) = file.write_all(&bytes) {
        let note = format!("{name} is not whole: {e}");
        cvars.log_mut().diag(&note);
    }
}

/// Takes the lump with the hash of `resource` out of a file. The last one takes the file with it,
/// whatever its hash is.
pub fn remove_lump(cvars: &mut Cvars, fs: &GameFs, pak: &str, resource: &PakResource) {
    if pak.is_empty() {
        con!(cvars, "HPAK_RemoveLump:  Invalid arguments\n");
        return;
    }
    flush(cvars, fs);
    let name = pak_name(pak, NAME_MAX);
    let opened = open_for_replace(fs, &name);
    let Some((mut file, old)) = opened else {
        con!(
            cvars,
            "Error:  couldn't open HPAK file {name} for removal.\n"
        );
        return;
    };
    let Some(mut temp) = Temp::create(fs, &name) else {
        con!(cvars, "ERROR: couldn't create {}.\n", temp_name(&name));
        return;
    };
    let directory = match file.checked() {
        Ok(directory) => directory,
        Err(bad) => {
            match bad {
                BadPak::Stamp => con!(cvars, "{name} is not an HPAK file\n"),
                BadPak::Version => con!(cvars, "ERROR: HPAK version outdated\n"),
                BadPak::Count(n) => con!(cvars, "{}", bogus_count(n)),
            }
            return;
        }
    };
    if directory.count() == 1 {
        drop(temp);
        if let Some(old) = old {
            let _ = std::fs::remove_file(old);
        }
        con!(
            cvars,
            "Removing final lump from HPAK, deleting HPAK:\n  {name}\n"
        );
        return;
    }
    let lump = resource.file_name();
    if directory.find(&resource.md5).is_none() {
        con!(
            cvars,
            "ERROR: HPAK doesn't contain specified lump:  {lump}\n"
        );
        return;
    }
    con!(cvars, "Removing {lump} from HPAK {name}.\n");
    let written = (|| {
        temp.file.write_all(&file.header(0))?;
        let mut at = HEADER_LEN as u64;
        let limit = file.file.seek(SeekFrom::End(0))?.saturating_add(GROW_MAX);
        let mut kept = Vec::with_capacity(directory.0.len());
        for e in directory.iter().filter(|e| e.md5() != resource.md5) {
            kept.extend(&e.0[..PakResource::LEN]);
            kept.extend((at as i32).to_le_bytes());
            kept.extend(e.length().to_le_bytes());
            file.seek(e.offset());
            at += copy_lump(&mut *file.file, &mut temp.file, e.length().max(0) as u64)?;
            if at > limit {
                return Err(io::Error::other("its lumps are longer than the file"));
            }
        }
        // One less than before, also when a damaged file has the hash twice. The original then
        // writes what its memory held for the entries that are missing.
        kept.resize(directory.0.len() - ENTRY_LEN, 0);
        temp.file
            .write_all(&(directory.count() - 1).to_le_bytes())?;
        temp.file.write_all(&kept)?;
        temp.file.rewind()?;
        temp.file.write_all(&file.header(at as i32))
    })();
    drop(file);
    let written = written.and_then(|()| temp.replace(fs, old.as_deref(), &name));
    report(cvars, &name, written);
}

/// Copies a lump and returns the length of the copy. What the file lacks is filled with zeros,
/// where the original writes what its buffer held. A lump that is longer than the file and than any
/// real one gets no filling.
fn copy_lump(from: &mut dyn Read, to: &mut File, length: u64) -> io::Result<u64> {
    let copied = io::copy(&mut from.take(length), to)?;
    let missing = length - copied;
    if missing == 0 || length > PAD_MAX {
        return Ok(copied);
    }
    to.write_all(&vec![0; missing as usize])?;
    Ok(length)
}

/// Deletes a file that is longer than `hpk_maxsize` million bytes. 0 is no limit.
pub fn check_size(cvars: &mut Cvars, fs: &GameFs, pak: &str) {
    let max = cvars.float(CvarRef::Name("hpk_maxsize"));
    if max == 0.0 {
        return;
    }
    if max < 0.0 {
        con!(cvars, "hpk_maxsize < 0, setting to 0\n");
        let _ = cvars.set_string(CvarRef::Name("hpk_maxsize"), "0");
        return;
    }
    let name = pak_name(pak, NAME_MAX).replace('\\', "/");
    let size = fs
        .find_open(&name)
        .map_or(0.0, |file| file.size() as u32 as f32);
    if size >= max * 1_000_000.0 {
        let line = format!("Server: Size of {name} > {max:.6} MB, deleting.\n");
        cvars.log_mut().print(&line);
        cvars.log_line(&line.raw());
        cvars.hpak.known = None;
        remove_file(fs, &name);
    }
}

/// Deletes the file of this name, in any letter case, in the game's own folder.
fn remove_file(fs: &GameFs, name: &str) {
    if let Some(path) = fs.own_file(&name.replace('\\', "/")) {
        let _ = std::fs::remove_file(path);
    }
}

/// Deletes a file that is not whole: one bad lump takes all of them with it.
fn validate_pak(cvars: &mut Cvars, fs: &GameFs, name: &str) {
    flush(cvars, fs);
    let Some(mut file) = open(fs, name) else {
        return;
    };
    let directory = match file.checked() {
        Ok(directory) => directory,
        Err(BadPak::Count(n)) => {
            con!(
                cvars,
                "ERROR: HPAK {name} had bogus # of directory entries:  {n}, deleting\n"
            );
            remove_file(fs, name);
            return;
        }
        Err(BadPak::Stamp | BadPak::Version) => {
            con!(cvars, "{name} is not a PAK file, deleting\n");
            remove_file(fs, name);
            return;
        }
    };
    let mut buf = Vec::new();
    for (i, e) in directory.iter().enumerate() {
        let length = e.length();
        let sized = (0..MAX_FILE_SIZE).contains(&length);
        if sized && md5(file.lump(e, &mut buf)) == e.md5() {
            continue;
        }
        con!(cvars, "Mismatched data in HPAK file {name}, deleting\n");
        if !sized {
            con!(
                cvars,
                "Unable to MD5 hash data lump {}, size invalid:  {length}\n",
                i + 1
            );
        }
        remove_file(fs, name);
        return;
    }
}

pub fn check_integrity(cvars: &mut Cvars, fs: &GameFs, pak: &str) {
    let name = pak_name(pak, 255).replace('\\', "/");
    validate_pak(cvars, fs, &name);
}

/// The file that a command reads, with its directory, after the lines that all three print.
fn listed(env: &mut Env, fs: &GameFs, name: &str, who: &str) -> Option<(Pak, Directory)> {
    let Some(mut file) = open(fs, name) else {
        con!(env.cvars, "ERROR: couldn't open {name}.\n");
        return None;
    };
    let directory = directory(env.cvars, &mut file, name, who)?;
    con!(env.cvars, "# of Entries:  {}\n", directory.count());
    con!(env.cvars, "# Type Size FileName : MD5 Hash\n");
    Some((file, directory))
}

/// The files of a command, after the queue is written to them.
fn files(env: &mut Env) -> GameFs {
    let fs = env.files.cloned().unwrap_or_default();
    flush(env.cvars, &fs);
    fs
}

fn argument(args: &Args, i: usize) -> String {
    gs_proto::text::decode(args.argv(i)).into_owned()
}

/// `hpklist`: the lumps of a file.
pub fn hpklist(env: &mut Env, args: &Args) {
    let fs = files(env);
    let name = pak_name(&argument(args, 1), NAME_MAX);
    con!(env.cvars, "Contents for {name}.\n");
    let Some((_, directory)) = listed(env, &fs, &name, "HPAK_List") else {
        return;
    };
    for (i, e) in directory.iter().enumerate() {
        con!(
            env.cvars,
            "{}: {}\n  :  {}\n",
            i + 1,
            e.line(),
            hex(&e.md5())
        );
    }
}

/// `hpkremove`: takes one lump out of a file, by its number in `hpklist`.
pub fn hpkremove(env: &mut Env, args: &Args) {
    let fs = files(env);
    if args.argc() != 3 {
        con!(env.cvars, "Usage:  hpkremove <hpk> <index>\n");
        return;
    }
    let pak = argument(args, 1);
    let index = atoi(args.argv(2));
    match resource_for_index(env.cvars, &fs, &pak, index) {
        Some(resource) => remove_lump(env.cvars, &fs, &pak, &resource),
        None => con!(env.cvars, "Could not locate resource {index} in {pak}\n"),
    }
}

/// `hpkval`: compares each lump with its hash.
pub fn hpkval(env: &mut Env, args: &Args) {
    let fs = files(env);
    if args.argc() != 2 {
        con!(env.cvars, "Usage:  hpkval hpkname\n");
        return;
    }
    let name = pak_name(&argument(args, 1), NAME_MAX);
    con!(env.cvars, "Validating {name}.\n");
    let Some((mut file, directory)) = listed(env, &fs, &name, "hpkval") else {
        return;
    };
    let mut buf = Vec::new();
    for (i, e) in directory.iter().enumerate() {
        con!(env.cvars, "{}: {}:  ", i + 1, e.line());
        let length = e.length();
        if !(1..MAX_FILE_SIZE).contains(&length) {
            con!(
                env.cvars,
                "Unable to MD5 hash data, size invalid:  {length}\n"
            );
            continue;
        }
        let actual = md5(file.lump(e, &mut buf));
        if actual == e.md5() {
            con!(env.cvars, " OK\n");
            continue;
        }
        con!(env.cvars, " MISMATCHED\n");
        con!(env.cvars, "--------------------\n");
        con!(env.cvars, " File  :  {}\n", hex(&e.md5()));
        con!(env.cvars, " Actual:  {}\n", hex(&actual));
        con!(env.cvars, "--------------------\n");
    }
}

/// `hpkextract`: writes one lump, or all of them, to files in `hpklmps`. The number is from 0,
/// not the one of `hpklist`.
pub fn hpkextract(env: &mut Env, args: &Args) {
    let fs = files(env);
    if args.argc() != 3 {
        con!(
            env.cvars,
            "Usage:  hpkextract hpkname [all | single index]\n"
        );
        return;
    }
    let pak = argument(args, 1);
    let (name, index) = if args.argv(2).eq_ignore_ascii_case(b"all") {
        let name = pak_name(&pak, NAME_MAX);
        con!(env.cvars, "Extracting all lumps from {name}.\n");
        (name, -1)
    } else {
        // No extension is added here.
        let index = atoi(args.argv(2));
        let name = gs_proto::text::cut(&pak, NAME_MAX).into_owned();
        if index != -1 {
            con!(env.cvars, "Extracting lump {index} from {name}\n");
        }
        (name, index)
    };
    let Some((mut file, directory)) = listed(env, &fs, &name, "hpkextract") else {
        return;
    };
    let mut buf = Vec::new();
    for (i, e) in directory.iter().enumerate() {
        if index != -1 && index != i as i32 {
            continue;
        }
        con!(env.cvars, "Extracting {i}: {}\n", e.line());
        let length = e.length();
        if !(1..MAX_FILE_SIZE).contains(&length) {
            // The original gives the number to a %s: 0 prints this, any other one ends it.
            let length = match length {
                0 => "(null)".to_string(),
                n => n.to_string(),
            };
            con!(
                env.cvars,
                "Unable to extract data, size invalid:  {length}\n"
            );
            continue;
        }
        let out = format!("hpklmps/lmp{i:04}.wad");
        let lump = file.lump(e, &mut buf);
        fs.make_folders(&out);
        if fs.write_game(&out, lump).is_err() {
            con!(env.cvars, "Error creating lump file {out}\n");
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::cmd::Console;
    use std::path::PathBuf;

    /// A game folder of one test, with the cvars of a server.
    pub(crate) struct Folder {
        pub dir: PathBuf,
        pub fs: GameFs,
        pub cvars: Cvars,
    }

    impl Folder {
        pub fn new(test: &str) -> Self {
            let base = std::env::temp_dir();
            let dir = base.join(format!("tinyhlds-hpk-{test}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self {
                fs: GameFs::new(vec![dir.clone()]),
                dir,
                cvars: Cvars::engine(),
            }
        }

        pub fn read(&self, name: &str) -> Option<Vec<u8>> {
            std::fs::read(self.dir.join(name)).ok()
        }

        pub fn write(&self, name: &str, data: &[u8]) {
            std::fs::write(self.dir.join(name), data).unwrap();
        }

        fn files(&self) -> Vec<String> {
            let name = |e: io::Result<std::fs::DirEntry>| e.unwrap().file_name();
            let mut files: Vec<String> = std::fs::read_dir(&self.dir)
                .unwrap()
                .map(|e| name(e).into_string().unwrap())
                .collect();
            files.sort();
            files
        }

        /// Runs `f` and returns the text that it prints.
        pub fn printed(&mut self, f: impl FnOnce(&mut Cvars, &GameFs)) -> String {
            let mut out = String::new();
            let nested = self.cvars.log_mut().begin_redirect(&mut out);
            f(&mut self.cvars, &self.fs);
            self.cvars.log_mut().end_redirect(&mut out, nested);
            out
        }

        fn add(&mut self, queue: bool, lump: &(PakResource, Vec<u8>)) -> String {
            self.printed(|c, fs| add_lump(c, fs, queue, "custom.hpk", &lump.0, &lump.1))
        }

        fn command(&mut self, line: &str) -> String {
            let mut out = String::new();
            let mut env = Env {
                cvars: &mut self.cvars,
                files: Some(&self.fs),
                out: &mut out,
                sv: None,
                meta: None,
                game: None,
                engine_hooks: None,
            };
            Console::new().execute_string(&mut env, line.as_bytes());
            out
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// A lump of `len` bytes with its resource, as a player announces it.
    pub(crate) fn lump(name: &str, fill: u8, len: usize) -> (PakResource, Vec<u8>) {
        let data = vec![fill; len];
        (announce(name, &data), data)
    }

    pub(crate) fn announce(name: &str, data: &[u8]) -> PakResource {
        let mut res = PakResource::from_bytes(&[0; PakResource::LEN]);
        res.name[..name.len()].copy_from_slice(name.as_bytes());
        res.kind = 3;
        res.download_size = data.len() as i32;
        res.flags = 4;
        res.md5 = md5(data);
        res
    }

    /// The file that holds `lumps`, in the order of their data and with `order` as the directory.
    fn pak(lumps: &[&(PakResource, Vec<u8>)], order: &[usize]) -> Vec<u8> {
        let mut data: Vec<u8> = Vec::new();
        let mut offsets = Vec::new();
        for (_, d) in lumps {
            offsets.push(12 + data.len() as i32);
            data.extend(d);
        }
        let mut file = b"HPAK\x01\0\0\0".to_vec();
        file.extend((12 + data.len() as i32).to_le_bytes());
        file.extend(data);
        file.extend((order.len() as i32).to_le_bytes());
        for &i in order {
            file.extend(lumps[i].0.to_bytes());
            file.extend(offsets[i].to_le_bytes());
            file.extend(lumps[i].0.download_size.to_le_bytes());
        }
        file
    }

    /// A PACK archive that contains `custom.hpk` as its only entry.
    fn packed_hpk(hpk: &[u8]) -> Vec<u8> {
        let directory = 12 + hpk.len();
        let mut archive = b"PACK".to_vec();
        archive.extend((directory as i32).to_le_bytes());
        archive.extend(64i32.to_le_bytes());
        archive.extend(hpk);
        let mut entry = [0; 64];
        entry[..10].copy_from_slice(b"custom.hpk");
        entry[56..60].copy_from_slice(&12i32.to_le_bytes());
        entry[60..64].copy_from_slice(&(hpk.len() as i32).to_le_bytes());
        archive.extend(entry);
        archive
    }

    #[test]
    fn a_file_holds_the_lumps_then_the_directory_with_the_highest_hash_first() {
        let mut f = Folder::new("layout");
        let (a, b, c) = (
            lump("a", 1, 1024),
            lump("b", 2, 3000),
            lump("c", 3, 0x20000),
        );
        assert_eq!(f.add(false, &a), "Creating HPAK custom.hpk.\n");
        assert_eq!(f.read("custom.hpk").unwrap(), pak(&[&a], &[0]));
        assert_eq!(f.add(false, &b), "");
        assert_eq!(f.add(false, &c), "");
        let mut order = [0, 1, 2];
        order.sort_by_key(|&i| std::cmp::Reverse([&a, &b, &c][i].0.md5));
        let whole = pak(&[&a, &b, &c], &order);
        assert_eq!(f.read("custom.hpk").unwrap(), whole);
        // The same lump again changes nothing, and no temporary file stays.
        assert_eq!(f.add(false, &b), "");
        assert_eq!(f.read("custom.hpk").unwrap(), whole);
        assert_eq!(f.files(), ["custom.hpk"]);
        for l in [&a, &b, &c] {
            assert_eq!(
                data(&mut f.cvars, &f.fs, "custom", &l.0.md5),
                Some(l.1.clone())
            );
            let found = resource_for_hash(&mut f.cvars, &f.fs, "custom", &l.0.md5);
            assert_eq!(found, Some(l.0.clone()));
        }
        // Without the first one, the data moves up.
        let left: Vec<usize> = order.iter().filter(|&&i| i > 0).map(|i| i - 1).collect();
        let mut want = pak(&[&b, &c], &left);
        // The data is in the order of the directory now.
        if left[0] == 1 {
            want = pak(&[&c, &b], &[0, 1]);
        }
        let out = f.printed(|cv, fs| remove_lump(cv, fs, "custom", &a.0));
        assert_eq!(out, "Removing a from HPAK custom.hpk.\n");
        assert_eq!(f.read("custom.hpk").unwrap(), want);
    }

    /// HPAK_GetDataPointer and HPAK_ResourceForHash use FS_Open, including a hit in a pak before a
    /// loose file of a later search path.
    #[test]
    fn a_custom_hpk_inside_a_pak_is_read_before_a_later_loose_copy() {
        let mut first = Folder::new("pak-reader");
        let later = first.dir.join("later");
        std::fs::create_dir_all(&later).unwrap();
        let (inside, loose) = (lump("inside", 3, 23), lump("loose", 4, 17));
        let hpk = pak(&[&inside], &[0]);
        first.write("pak0.pak", &packed_hpk(&hpk));
        std::fs::write(later.join("custom.hpk"), pak(&[&loose], &[0])).unwrap();
        first.fs = GameFs::new(vec![first.dir.clone(), later.clone()]);

        assert_eq!(
            data(&mut first.cvars, &first.fs, "custom", &inside.0.md5),
            Some(inside.1.clone())
        );
        assert_eq!(
            resource_for_hash(&mut first.cvars, &first.fs, "custom", &inside.0.md5),
            Some(inside.0.clone())
        );
        std::fs::remove_dir_all(later).unwrap();
    }

    /// HPAK_AddLump opens its old copy through FS_Open, including a pak entry, then writes a loose
    /// replacement that hides it.
    #[test]
    fn adding_to_a_custom_hpk_inside_a_pak_keeps_its_old_lumps() {
        let mut f = Folder::new("pak-add");
        let (old, new) = (lump("old", 3, 1024), lump("new", 4, 1024));
        f.write("pak0.pak", &packed_hpk(&pak(&[&old], &[0])));
        f.fs = GameFs::new(vec![f.dir.clone()]);

        assert_eq!(f.add(false, &new), "");
        assert_eq!(data(&mut f.cvars, &f.fs, "custom", &old.0.md5), Some(old.1));
        assert_eq!(data(&mut f.cvars, &f.fs, "custom", &new.0.md5), Some(new.1));
    }

    /// FS_Unlink takes the first file that is there, not the later one that the read fell through
    /// to.
    #[cfg(unix)]
    #[test]
    fn a_custom_hpk_of_a_later_folder_is_kept_when_the_first_does_not_open() {
        use std::os::unix::fs::PermissionsExt;

        let mut f = Folder::new("unreadable-first");
        let (game, valve) = (f.dir.join("cstrike"), f.dir.join("valve"));
        std::fs::create_dir_all(&game).unwrap();
        std::fs::create_dir_all(&valve).unwrap();
        let (old, new) = (lump("old", 3, 1024), lump("new", 4, 1024));
        let first = game.join("custom.hpk");
        std::fs::write(&first, b"closed").unwrap();
        std::fs::set_permissions(&first, std::fs::Permissions::from_mode(0o000)).unwrap();
        std::fs::write(valve.join("custom.hpk"), pak(&[&old], &[0])).unwrap();
        f.fs = GameFs::of_game(&game);

        assert_eq!(f.add(false, &new), "");
        assert!(valve.join("custom.hpk").exists());
        assert_eq!(data(&mut f.cvars, &f.fs, "custom", &old.0.md5), Some(old.1));
        assert_eq!(data(&mut f.cvars, &f.fs, "custom", &new.0.md5), Some(new.1));
    }

    /// HPAK_RemoveLump makes the same search-path read before writing the remaining lumps loose.
    #[test]
    fn removing_from_a_custom_hpk_inside_a_pak_writes_the_remaining_lumps_loose() {
        let mut f = Folder::new("pak-remove");
        let (gone, kept) = (lump("gone", 3, 23), lump("kept", 4, 17));
        f.write("pak0.pak", &packed_hpk(&pak(&[&gone, &kept], &[0, 1])));
        f.fs = GameFs::new(vec![f.dir.clone()]);

        assert_eq!(
            f.printed(|cvars, fs| remove_lump(cvars, fs, "custom", &gone.0)),
            "Removing gone from HPAK custom.hpk.\n"
        );
        assert_eq!(data(&mut f.cvars, &f.fs, "custom", &gone.0.md5), None);
        assert_eq!(
            data(&mut f.cvars, &f.fs, "custom", &kept.0.md5),
            Some(kept.1)
        );
    }

    #[test]
    fn a_lump_of_a_wrong_size_or_hash_is_refused() {
        let mut f = Folder::new("refused");
        let small = lump("small", 1, 1023);
        let large = lump("large", 1, 0x20001);
        let says = "HPAK_AddLump called with bogus lump, size:  ";
        assert_eq!(f.add(true, &small), format!("{says}1023\n"));
        assert_eq!(f.add(false, &large), format!("{says}131073\n"));
        let mut wrong = lump("wrong", 1, 1024);
        wrong.1[0] = 2;
        assert!(f
            .add(true, &wrong)
            .starts_with("HPAK_AddLump called with bogus lump, md5 mismatch\nPurported:  "));
        // Fewer bytes than the player announced.
        wrong.1.truncate(1000);
        assert!(f.add(true, &wrong).contains("invalid arguments"));
        flush(&mut f.cvars, &f.fs);
        assert!(f.files().is_empty());
    }

    #[test]
    fn an_upload_waits_in_memory_and_is_found_there_until_the_flush() {
        let mut f = Folder::new("queue");
        let (a, b) = (lump("a", 1, 1024), lump("b", 2, 1024));
        assert_eq!(f.add(true, &a), "");
        assert_eq!(f.add(true, &b), "");
        assert!(f.files().is_empty());
        let found = data(&mut f.cvars, &f.fs, "CUSTOM.HPK", &a.0.md5);
        assert_eq!(found, Some(a.1.clone()));
        // The queue knows the name as it was given, without an extension added.
        assert_eq!(data(&mut f.cvars, &f.fs, "custom", &a.0.md5), None);
        flush(&mut f.cvars, &f.fs);
        // The newest is written first.
        let order = if b.0.md5 > a.0.md5 { [0, 1] } else { [1, 0] };
        assert_eq!(f.read("custom.hpk").unwrap(), pak(&[&b, &a], &order));
    }

    /// The original keeps them all until the next map, however many a player sends.
    #[test]
    fn a_full_queue_takes_no_more_until_the_flush() {
        let mut f = Folder::new("limit");
        let most = QUEUE_MAX >> 17;
        let lumps: Vec<_> = (0..most)
            .map(|i| {
                let mut data = vec![0; 1 << 17];
                data[..8].copy_from_slice(&(i as u64).to_le_bytes());
                (announce("a", &data), data)
            })
            .collect();
        for l in &lumps {
            assert_eq!(f.add(true, l), "");
        }
        let last = lump("b", 64, 1024);
        assert!(!f.cvars.hpak.told);
        assert_eq!(f.add(true, &last), "");
        assert!(f.cvars.hpak.told);
        let mut found = |l: &(PakResource, Vec<u8>)| {
            resource_for_hash(&mut f.cvars, &f.fs, "custom.hpk", &l.0.md5).is_some()
        };
        assert!(lumps.iter().all(&mut found));
        assert!(!found(&last));
        assert!(f.files().is_empty(), "no write in a frame");
        f.printed(flush);
        assert_eq!(f.add(true, &last), "");
        for l in lumps.iter().chain([&last]) {
            assert!(resource_for_hash(&mut f.cvars, &f.fs, "custom.hpk", &l.0.md5).is_some());
        }
    }

    /// One packet can ask for a thousand lookups.
    #[test]
    fn a_lookup_reads_a_file_again_only_when_it_has_changed() {
        let mut f = Folder::new("known");
        let (a, b) = (lump("a", 1, 1024), lump("b", 2, 1024));
        f.write("custom.hpk", &pak(&[&a], &[0]));
        let found = |f: &mut Folder, l: &(PakResource, Vec<u8>)| {
            resource_for_hash(&mut f.cvars, &f.fs, "custom.hpk", &l.0.md5).is_some()
        };
        assert!(found(&mut f, &a) && !found(&mut f, &b));
        // Another program writes the file. A second later the server sees it.
        f.write("custom.hpk", &pak(&[&a, &b], &[0, 1]));
        assert!(!found(&mut f, &b));
        let wait = |f: &mut Folder| f.cvars.hpak.known.as_mut().unwrap().looked -= TRUSTED;
        wait(&mut f);
        assert!(found(&mut f, &a) && found(&mut f, &b));
        std::fs::remove_file(f.dir.join("custom.hpk")).unwrap();
        assert!(found(&mut f, &a));
        wait(&mut f);
        assert!(!found(&mut f, &a));
        // What the server writes itself is there at once.
        f.add(false, &a);
        assert!(found(&mut f, &a) && !found(&mut f, &b));
        f.add(false, &b);
        assert!(found(&mut f, &b));
        f.printed(|c, fs| remove_lump(c, fs, "custom.hpk", &a.0));
        assert!(!found(&mut f, &a) && found(&mut f, &b));
        // A file without a directory says so each time.
        f.write("custom.hpk", b"HPAK\x02\0\0\0");
        wait(&mut f);
        for _ in 0..2 {
            let out = f.printed(|c, fs| {
                assert!(resource_for_hash(c, fs, "custom.hpk", &a.0.md5).is_none());
            });
            assert_eq!(out, "HPAK_List:  version mismatch\n");
        }
    }

    /// The flush writes many lumps with one copy of the file.
    #[test]
    fn a_flush_leaves_the_file_of_one_lump_after_the_other() {
        let known: Vec<_> = (0..4).map(|i| lump("old", i, 1100)).collect();
        let refs: Vec<_> = known.iter().collect();
        // A directory in any order, as no check asks for one, and a full one.
        let mut full = pak(&refs, &[2, 0, 3, 1]);
        let at = 12 + 4 * 1100;
        full[at..at + 4].copy_from_slice(&(MAX_FILE_ENTRIES - 1).to_le_bytes());
        full.resize(at + 4 + (MAX_FILE_ENTRIES as usize - 1) * ENTRY_LEN, 0);
        let mut far = pak(&refs, &[0, 1, 2, 3]);
        far[4] = 2;
        let files = [
            None,
            Some(pak(&refs, &[1, 3, 0, 2])),
            Some(full),
            Some(far),
            Some(b"HPAK\x01\0\0\0\xff\xff\xff\xff".to_vec()),
        ];
        for (i, file) in files.iter().enumerate() {
            let (mut one, mut many) = (Folder::new("one"), Folder::new("many"));
            for f in [&one, &many] {
                if let Some(file) = file {
                    f.write("custom.hpk", file);
                }
            }
            // Some are there already, and some come twice.
            let lumps: Vec<_> = [9, 1, 7, 8, 7, 3, 6, 20, 21, 9, 22]
                .map(|n| lump("new", n, if n < 4 { 1100 } else { 1024 + n as usize }))
                .into();
            let want: String = lumps.iter().rev().map(|l| one.add(false, l)).collect();
            for l in &lumps {
                assert_eq!(many.add(true, l), "");
            }
            let out = many.printed(flush);
            assert_eq!(out, want, "{i}");
            let full = "ERROR: .hpk had bogus # of directory entries:  32769\n";
            assert_eq!(out.matches(full).count(), if i == 2 { 9 } else { 0 });
            assert_eq!(many.read("custom.hpk"), one.read("custom.hpk"), "{i}");
            assert_eq!(many.files(), ["custom.hpk"]);
        }
    }

    #[test]
    fn the_newest_of_two_equal_uploads_is_found() {
        let mut f = Folder::new("newest");
        let (a, b) = (lump("a", 1, 1024), lump("b", 1, 1024));
        f.add(true, &a);
        f.add(true, &b);
        let found = resource_for_hash(&mut f.cvars, &f.fs, "custom.hpk", &a.0.md5);
        assert_eq!(found, Some(b.0));
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_is_a_link_to_the_game_keeps_the_file() {
        let mut f = Folder::new("link");
        let (game, hd) = (f.dir.join("game"), f.dir.join("game_hd"));
        std::fs::create_dir(&game).unwrap();
        std::os::unix::fs::symlink(&game, &hd).unwrap();
        f.fs = GameFs::new(vec![hd, game]);
        let lumps = [lump("a", 1, 1024), lump("b", 2, 1024)];
        for l in &lumps {
            f.add(false, l);
        }
        for l in &lumps {
            let found = data(&mut f.cvars, &f.fs, "custom", &l.0.md5);
            assert_eq!(found.as_ref(), Some(&l.1));
        }
    }

    #[test]
    fn a_removal_stops_when_the_new_file_grows_far_over_the_old_one() {
        let mut f = Folder::new("grows");
        let a = lump("a", 1, 1024);
        let mut file = pak(&[&a], &[0; 40]);
        let directory = 12 + 1024 + 4;
        for i in 0..40 {
            let entry = directory + i * ENTRY_LEN;
            file[entry + 77] ^= i as u8;
            file[entry + 140..][..4].copy_from_slice(&(PAD_MAX as i32).to_le_bytes());
        }
        f.write("custom.hpk", &file);
        f.command("hpkremove custom 1");
        assert_eq!(f.read("custom.hpk"), Some(file));
        assert_eq!(f.files(), ["custom.hpk"]);
    }

    #[test]
    fn the_last_lump_takes_the_file_with_it_whatever_its_hash_is() {
        let mut f = Folder::new("last");
        let (a, b) = (lump("a", 1, 1024), lump("b", 2, 1024));
        f.add(false, &a);
        let out = f.printed(|c, fs| remove_lump(c, fs, "custom", &b.0));
        assert_eq!(
            out,
            "Removing final lump from HPAK, deleting HPAK:\n  custom.hpk\n"
        );
        assert!(f.files().is_empty());
    }

    #[test]
    fn a_write_that_fails_leaves_the_old_file() {
        let mut f = Folder::new("fails");
        let (a, b) = (lump("a", 1, 1024), lump("b", 2, 1024));
        f.add(false, &a);
        let before = f.read("custom.hpk");
        std::fs::create_dir(f.dir.join("custom.hp2")).unwrap();
        assert_eq!(f.add(false, &b), "ERROR: couldn't open custom.hp2.\n");
        let out = f.printed(|c, fs| remove_lump(c, fs, "custom", &a.0));
        assert_eq!(out, "ERROR: couldn't create custom.hp2.\n");
        assert_eq!(f.read("custom.hpk"), before);
        // A file of another version keeps its bytes too, and the temporary file goes.
        std::fs::remove_dir(f.dir.join("custom.hp2")).unwrap();
        let mut old = before.unwrap();
        old[4] = 2;
        f.write("custom.hpk", &old);
        assert_eq!(f.add(false, &b), "Invalid .hpk version in HPAK_AddLump\n");
        assert_eq!(f.files(), ["custom.hpk"]);
        assert_eq!(f.read("custom.hpk"), Some(old));
    }

    #[test]
    fn a_file_with_one_bad_lump_is_deleted_at_the_start() {
        let mut f = Folder::new("integrity");
        let (a, b) = (lump("a", 1, 1024), lump("b", 2, 0x1ffff));
        f.add(false, &a);
        f.add(false, &b);
        let good = f.read("custom.hpk").unwrap();
        let check = |f: &mut Folder| f.printed(|c, fs| check_integrity(c, fs, "custom"));
        assert_eq!(check(&mut f), "");
        assert_eq!(f.read("custom.hpk").unwrap(), good);
        let mut bad = good.clone();
        bad[100] ^= 1;
        f.write("custom.hpk", &bad);
        assert_eq!(
            check(&mut f),
            "Mismatched data in HPAK file custom.hpk, deleting\n"
        );
        assert!(f.files().is_empty());
        f.write("custom.hpk", b"HPAK\x02\0\0\0\x0c\0\0\0");
        assert_eq!(check(&mut f), "custom.hpk is not a PAK file, deleting\n");
        // The path match finds the file to delete in any case too.
        f.write("Custom.HPK", b"HPAK\x02\0\0\0\x0c\0\0\0");
        assert_eq!(check(&mut f), "custom.hpk is not a PAK file, deleting\n");
        assert!(f.files().is_empty());
        f.write("custom.hpk", &good[..good.len() - 400]);
        assert_eq!(
            check(&mut f),
            "ERROR: HPAK custom.hpk had bogus # of directory entries:  0, deleting\n"
        );
        assert!(f.files().is_empty());
        // A lump of the largest size that is stored is one byte too long for this check.
        f.add(false, &lump("c", 3, 0x20000));
        assert_eq!(
            check(&mut f),
            "Mismatched data in HPAK file custom.hpk, deleting\n\
             Unable to MD5 hash data lump 1, size invalid:  131072\n"
        );
        assert!(f.files().is_empty());
    }

    #[test]
    fn a_file_over_hpk_maxsize_is_deleted() {
        let mut f = Folder::new("maxsize");
        let max = CvarRef::Name("hpk_maxsize");
        let check = |f: &mut Folder| f.printed(|c, fs| check_size(c, fs, "custom"));
        f.write("custom.hpk", &vec![0; 3_999_999]);
        assert_eq!(check(&mut f), "");
        f.write("custom.hpk", &vec![0; 4_000_000]);
        let _ = f.cvars.set_string(max, "0");
        assert_eq!(check(&mut f), "");
        let _ = f.cvars.set_string(max, "-1");
        assert_eq!(check(&mut f), "hpk_maxsize < 0, setting to 0\n");
        assert_eq!(f.cvars.string(max), "0");
        assert_eq!(f.files(), ["custom.hpk"]);
        let _ = f.cvars.set_string(max, "4");
        assert_eq!(
            check(&mut f),
            "Server: Size of custom.hpk > 4.000000 MB, deleting.\n"
        );
        assert!(f.files().is_empty());
    }

    #[test]
    fn the_commands_list_check_extract_and_remove() {
        let mut f = Folder::new("commands");
        let (a, b) = (lump("models/a.mdl", 1, 1024), lump("b.wad", 2, 1536));
        f.add(true, &a);
        // A command writes the queue first.
        let head = "# of Entries:  1\n# Type Size FileName : MD5 Hash\n";
        let sum = hex(&a.0.md5);
        assert_eq!(
            f.command("hpklist custom"),
            format!(
                "Creating HPAK custom.hpk.\nContents for custom.hpk.\n{head}\
                 1:      decal 1.00K a\n  :  {sum}\n"
            )
        );
        assert_eq!(
            f.command("hpkval custom"),
            format!("Validating custom.hpk.\n{head}1:      decal 1.00K a:   OK\n")
        );
        assert_eq!(
            f.command("hpkextract custom.hpk 0"),
            format!("Extracting lump 0 from custom.hpk\n{head}Extracting 0:      decal 1.00K a\n")
        );
        assert_eq!(f.read("hpklmps/lmp0000.wad"), Some(a.1.clone()));
        f.add(false, &b);
        assert!(f.command("hpkextract custom all").contains("Extracting 1:"));
        assert!(f.read("hpklmps/lmp0001.wad").is_some());
        assert_eq!(
            f.command("hpkremove custom 3"),
            "ERROR: HPAK bogus directory entry request:  3\n\
             Could not locate resource 3 in custom\n"
        );
        assert!(f.command("hpkremove custom 1").starts_with("Removing "));
        assert!(f
            .command("hpkremove custom 1")
            .starts_with("Removing final"));
        assert_eq!(f.files(), ["hpklmps"]);
        assert_eq!(f.command("hpkval"), "Usage:  hpkval hpkname\n");
        assert_eq!(
            f.command("hpkremove x"),
            "Usage:  hpkremove <hpk> <index>\n"
        );
        assert_eq!(
            f.command("hpkextract x"),
            "Usage:  hpkextract hpkname [all | single index]\n"
        );
    }

    #[test]
    fn a_path_never_leaves_the_game_folder() {
        let mut f = Folder::new("climb");
        let a = lump("a", 1, 1024);
        f.add(false, &a);
        std::fs::create_dir(f.dir.join("game")).unwrap();
        f.fs = GameFs::new(vec![f.dir.join("game")]);
        let before = f.read("custom.hpk");
        for name in [
            "../custom",
            "..\\custom.hpk",
            "/../custom",
            "x/../../custom",
        ] {
            for line in [
                format!("hpkremove {name} 1"),
                format!("hpkextract {name} all"),
                format!("hpklist {name}"),
            ] {
                assert!(f.command(&line).contains("couldn't open"), "{line}");
            }
            f.printed(|c, fs| {
                add_lump(c, fs, false, name, &a.0, &a.1);
                check_integrity(c, fs, name);
                c.set_string(CvarRef::Name("hpk_maxsize"), "0.0001");
                check_size(c, fs, name);
            });
        }
        assert_eq!(f.read("custom.hpk"), before);
        assert_eq!(f.files(), ["custom.hpk", "game"]);
    }

    /// Damaged files with every number of the original format wrong in some of them: nothing
    /// panics, and no answer is larger than the file it is from.
    #[test]
    fn a_damaged_file_is_read_without_a_panic() {
        let mut f = Folder::new("damaged");
        let lumps = [lump("a", 1, 1024), lump("b", 2, 2000), lump("c", 3, 5000)];
        let good = pak(&lumps.each_ref(), &[2, 0, 1]);
        let directory = good.len() - 3 * ENTRY_LEN - 4;
        let mut seed = 1u32;
        let mut random = |n: usize| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as usize % n
        };
        let numbers = [i32::MIN, -1, 0, 1, 2, 0x8000, 0x8001, 0x20000, i32::MAX];
        for _ in 0..3000 {
            let mut bad = good.clone();
            for _ in 0..=random(3) {
                let at = match random(3) {
                    0 => 4 * random(3),
                    1 => directory + 4 * random(1 + 3 * ENTRY_LEN / 4),
                    _ => random(good.len() - 4),
                };
                let n = numbers[random(numbers.len())];
                bad[at..at + 4].copy_from_slice(&n.to_le_bytes());
            }
            if random(4) == 0 {
                bad.truncate(random(good.len()));
            }
            f.write("custom.hpk", &bad);
            let (md5, index) = (lumps[random(3)].0.md5, random(5));
            let found = data(&mut f.cvars, &f.fs, "custom", &md5);
            assert!(found.is_none_or(|d| d.len() <= bad.len()));
            f.command("hpkval custom");
            f.command("hpkextract custom all");
            match random(3) {
                0 => drop(f.command(&format!("hpkremove custom {index}"))),
                1 => drop(f.add(false, &lump("d", 4, 1500))),
                _ => drop(f.printed(|c, fs| check_integrity(c, fs, "custom"))),
            }
            let left = f.read("custom.hpk").map_or(0, |d| d.len());
            // Each entry can ask for PAD_MAX bytes of filling.
            assert!(left <= bad.len() + 3 * PAD_MAX as usize + 0x8000 * ENTRY_LEN);
        }
    }
}
