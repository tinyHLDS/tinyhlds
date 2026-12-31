//! `hl.file`: files below a plugin's data folder, and reading its own scripting folder
//! and the config folder. A path is a list of names; it is opened name by name from the
//! folder, and no link is followed on the way, so nothing outside can be reached.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// The largest file a script writes or reads at once.
pub(crate) const MAX_FILE: u64 = 16 << 20;
pub(crate) const MAX_READ: u64 = 4 << 20;
/// The handles one plugin holds open.
pub(crate) const MAX_HANDLES: usize = 32;
/// The names in one folder, and the folders in a path.
pub(crate) const MAX_ENTRIES: usize = 1000;
const MAX_DEPTH: usize = 8;
/// The start of the names this module makes for itself.
pub(crate) const TEMP: &str = ".th-tmp-";

/// The folders of one plugin.
#[derive(Clone)]
pub(crate) struct Roots {
    pub(crate) data: PathBuf,
    pub(crate) scripting: PathBuf,
    pub(crate) configs: PathBuf,
}

/// A path a script gave: the folder it starts in and the names below it.
#[derive(Clone)]
pub(crate) struct Target {
    pub(crate) roots: Roots,
    pub(crate) base: PathBuf,
    pub(crate) writable: bool,
    pub(crate) parts: Vec<String>,
    /// As the script wrote it, for messages.
    pub(crate) shown: String,
}

impl Target {
    /// `name`, `configs:name` or `scripting:name`. An empty name is the folder itself.
    pub(crate) fn new(roots: &Roots, path: &[u8]) -> Result<Target, String> {
        let path = std::str::from_utf8(path).map_err(|_| "a path is UTF-8")?;
        let bad = || format!("{}: this path is not allowed", cut(path));
        let (base, writable, rest) = match path.split_once(':') {
            Some(("configs", rest)) => (&roots.configs, false, rest),
            Some(("scripting", rest)) => (&roots.scripting, false, rest),
            Some(_) => return Err(bad()),
            None => (&roots.data, true, path),
        };
        let parts: Vec<String> = match rest {
            "" => Vec::new(),
            rest => rest.split('/').map(str::to_string).collect(),
        };
        let fine = |p: &String| {
            !p.is_empty()
                && p != "."
                && p != ".."
                && p.len() <= 200
                && !starts_with_temp(p)
                && gs_proto::winname::allowed(p)
                && !p.contains(['\\', ':', '\0'])
        };
        if parts.len() > MAX_DEPTH || !parts.iter().all(fine) {
            return Err(bad());
        }
        Ok(Target {
            roots: roots.clone(),
            base: base.clone(),
            writable,
            parts,
            shown: cut(path),
        })
    }
}

fn starts_with_temp(name: &str) -> bool {
    if cfg!(windows) {
        name.to_ascii_lowercase().starts_with(TEMP)
    } else {
        name.starts_with(TEMP)
    }
}

fn cut(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(120).collect()
}

/// What to do with a file.
pub(crate) enum Op {
    Read,
    Write(Vec<u8>),
    Append(Vec<u8>),
    Delete,
    Rename(Target),
    Mkdir,
    Rmdir,
    List,
    Exists,
    Size,
    Time,
    Hash(crate::tools::Hash),
}

impl Op {
    pub(crate) fn changes(&self) -> bool {
        use Op::*;
        matches!(
            self,
            Write(_) | Append(_) | Delete | Rename(_) | Mkdir | Rmdir
        )
    }
}

pub(crate) enum Out {
    Done,
    Bytes(Vec<u8>),
    Names(Vec<String>),
    Number(f64),
    /// "file", "dir" or nothing.
    Kind(Option<&'static str>),
}

/// The modes of `hl.file.open`.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Mode {
    Read,
    Write,
    Append,
    Update,
    Truncate,
}

/// An open file.
pub(crate) struct Handle {
    file: File,
    mode: Mode,
    /// For mode `w`: the new file takes the name when it is closed, so a kill before
    /// that leaves the old one.
    place: Option<os::Place>,
    /// A write did not go through, so the new file holds only a part and never takes the
    /// name.
    failed: bool,
}

impl Handle {
    pub(crate) fn open(target: &Target, mode: Mode) -> Result<Handle, String> {
        if mode != Mode::Read && !target.writable {
            return Err(format!("{}: this folder is read only", target.shown));
        }
        let fail = |e: std::io::Error| say(target, &e);
        let (file, place) = match mode {
            Mode::Write | Mode::Truncate => {
                let (file, place) = os::temp(target).map_err(fail)?;
                (file, Some(place))
            }
            mode => (os::open(target, mode).map_err(fail)?, None),
        };
        Ok(Handle {
            file,
            mode,
            place,
            failed: false,
        })
    }

    pub(crate) fn read(&mut self, most: u64) -> Result<Vec<u8>, String> {
        if self.mode == Mode::Write || self.mode == Mode::Append {
            return Err("the file is not open for reading".to_string());
        }
        let mut out = Vec::new();
        (&mut self.file)
            .take(most.min(MAX_READ))
            .read_to_end(&mut out)
            .map_err(|e| e.to_string())?;
        Ok(out)
    }

    /// The next line without its end, or None at the end of the file.
    pub(crate) fn line(&mut self) -> Result<Option<Vec<u8>>, String> {
        let mut line = Vec::new();
        loop {
            let piece = self.read(256)?;
            if piece.is_empty() {
                break;
            }
            if let Some(end) = piece.iter().position(|&b| b == b'\n') {
                line.extend_from_slice(&piece[..end]);
                let back = (piece.len() - end - 1) as i64;
                self.file
                    .seek(SeekFrom::Current(-back))
                    .map_err(|e| e.to_string())?;
                if line.ends_with(b"\r") {
                    line.pop();
                }
                return Ok(Some(line));
            }
            line.extend_from_slice(&piece);
            if line.len() as u64 > MAX_READ {
                return Err("the line is too long".to_string());
            }
        }
        Ok((!line.is_empty()).then_some(line))
    }

    pub(crate) fn write(&mut self, data: &[u8]) -> Result<(), String> {
        if self.mode == Mode::Read {
            return Err("the file is not open for writing".to_string());
        }
        let done = self.put(data);
        self.failed |= done.is_err();
        done
    }

    fn put(&mut self, data: &[u8]) -> Result<(), String> {
        let at = match self.mode {
            Mode::Append => self.len()?,
            _ => self.file.stream_position().map_err(|e| e.to_string())?,
        };
        if at + data.len() as u64 > MAX_FILE {
            return Err("the file would be too large".to_string());
        }
        self.file.write_all(data).map_err(|e| e.to_string())
    }

    pub(crate) fn len(&self) -> Result<u64, String> {
        Ok(self.file.metadata().map_err(|e| e.to_string())?.len())
    }

    pub(crate) fn seek(&mut self, whence: &str, offset: i64) -> Result<u64, String> {
        let from = match whence {
            "set" => 0,
            "cur" => self.file.stream_position().map_err(|e| e.to_string())? as i64,
            "end" => self.len()? as i64,
            _ => return Err("whence is set, cur or end".to_string()),
        };
        let at = from
            .checked_add(offset)
            .filter(|at| (0..=MAX_FILE as i64).contains(at))
            .ok_or("this place is outside the file")?;
        self.file
            .seek(SeekFrom::Start(at as u64))
            .map_err(|e| e.to_string())
    }

    pub(crate) fn at_end(&mut self) -> Result<bool, String> {
        Ok(self.file.stream_position().map_err(|e| e.to_string())? >= self.len()?)
    }

    pub(crate) fn flush(&mut self) -> Result<(), String> {
        self.file.flush().map_err(|e| e.to_string())
    }

    pub(crate) fn close(mut self) -> Result<(), String> {
        match self.place.take() {
            Some(place) if self.failed => {
                place.discard();
                Err("a write failed, so the file was not changed".to_string())
            }
            Some(place) => place.commit().map_err(|e| e.to_string()),
            None => Ok(()),
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // A plugin that unloads with a file open keeps what it wrote.
        match self.place.take() {
            Some(place) if self.failed => place.discard(),
            Some(place) => {
                let _ = place.commit();
            }
            None => {}
        }
    }
}

fn say(target: &Target, e: &std::io::Error) -> String {
    format!("{}: {}", target.shown, os::reason(e))
}

/// Does `op`. `durable` also waits until a new file is on the disk, which only the file
/// thread may do.
pub(crate) fn run(target: &Target, op: Op, durable: bool) -> Result<Out, String> {
    if op.changes() && (!target.writable || target.parts.is_empty()) {
        return Err(format!("{}: this cannot be changed", target.shown));
    }
    let fail = |e: std::io::Error| say(target, &e);
    Ok(match op {
        Op::Read => {
            let mut file = os::open(target, Mode::Read).map_err(fail)?;
            let mut data = Vec::new();
            (&mut file)
                .take(MAX_READ + 1)
                .read_to_end(&mut data)
                .map_err(fail)?;
            if data.len() as u64 > MAX_READ {
                return Err(format!("{}: too large to read at once", target.shown));
            }
            Out::Bytes(data)
        }
        Op::Hash(kind) => {
            let file = os::open(target, Mode::Read).map_err(fail)?;
            Out::Bytes(kind.of(file.take(MAX_FILE)).map_err(fail)?)
        }
        Op::Write(data) => {
            if data.len() as u64 > MAX_FILE {
                return Err(format!("{}: too large", target.shown));
            }
            let (mut file, place) = os::temp(target).map_err(fail)?;
            let written =
                file.write_all(&data)
                    .and_then(|()| if durable { file.sync_all() } else { Ok(()) });
            if let Err(e) = written {
                place.discard();
                return Err(fail(e));
            }
            place.commit().map_err(fail)?;
            Out::Done
        }
        Op::Append(data) => {
            let mut file = os::open(target, Mode::Append).map_err(fail)?;
            if file.metadata().map_err(fail)?.len() + data.len() as u64 > MAX_FILE {
                return Err(format!("{}: the file would be too large", target.shown));
            }
            file.write_all(&data).map_err(fail)?;
            Out::Done
        }
        Op::Delete => {
            os::remove(target, false).map_err(fail)?;
            Out::Done
        }
        Op::Rmdir => {
            os::remove(target, true).map_err(fail)?;
            Out::Done
        }
        Op::Rename(to) => {
            if !to.writable || to.parts.is_empty() {
                return Err(format!("{}: this cannot be changed", to.shown));
            }
            os::rename(target, &to).map_err(fail)?;
            Out::Done
        }
        Op::Mkdir => {
            os::mkdir(target).map_err(fail)?;
            Out::Done
        }
        Op::List => Out::Names(os::list(target).map_err(fail)?),
        Op::Exists => Out::Kind(os::stat(target).map_err(fail)?.map(|s| s.kind)),
        Op::Size | Op::Time => {
            let stat = os::stat(target)
                .map_err(fail)?
                .ok_or_else(|| format!("{}: there is no such file", target.shown))?;
            Out::Number(match op {
                Op::Size => stat.size as f64,
                _ => stat.time as f64,
            })
        }
    })
}

/// The files no script reads: they hold passwords.
#[cfg(unix)]
fn secret(roots: &Roots, meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    ["databases.toml", "admins.toml"].iter().any(|name| {
        std::fs::metadata(roots.configs.join(name))
            .is_ok_and(|s| s.dev() == meta.dev() && s.ino() == meta.ino())
    })
}

pub(crate) fn next_temp() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!(
        "{TEMP}{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Relaxed)
    )
}

/// Creates the folder the names of `base` start in.
pub(crate) fn make_base(base: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(base)
}

#[cfg(unix)]
mod os {
    use std::ffi::{CStr, CString};
    use std::fs::File;
    use std::io::{Error, ErrorKind, Result};
    use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd};

    use super::*;

    fn c(name: &str) -> Result<CString> {
        CString::new(name).map_err(|_| ErrorKind::InvalidInput.into())
    }

    fn check(ret: libc::c_int) -> Result<libc::c_int> {
        if ret < 0 {
            Err(Error::last_os_error())
        } else {
            Ok(ret)
        }
    }

    fn openat(dir: &File, name: &str, flags: libc::c_int) -> Result<File> {
        let name = c(name)?;
        let flags = flags | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK;
        // SAFETY: `dir` is open and `name` ends with a zero byte.
        let fd = check(unsafe {
            libc::openat(dir.as_raw_fd(), name.as_ptr(), flags, 0o644 as libc::c_uint)
        })?;
        // SAFETY: the descriptor is new and only this file owns it.
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    pub(super) fn reason(e: &Error) -> String {
        match e.raw_os_error() {
            Some(libc::ELOOP) => "a link is not followed".to_string(),
            _ => e.kind().to_string(),
        }
    }

    /// The folder that holds the last name of `target`, and that name. The folder is
    /// opened one name at a time and no link is followed.
    fn parent(target: &Target, create: bool) -> Result<(File, &str)> {
        if create {
            make_base(&target.base)?;
        }
        let mut dir = File::open(&target.base)?;
        let Some((last, folders)) = target.parts.split_last() else {
            return Ok((dir, "."));
        };
        for name in folders {
            dir = openat(&dir, name, libc::O_RDONLY | libc::O_DIRECTORY)?;
        }
        Ok((dir, last))
    }

    fn regular(target: &Target, file: File) -> Result<File> {
        let meta = file.metadata()?;
        if !meta.is_file() {
            return Err(ErrorKind::InvalidInput.into());
        }
        if secret(&target.roots, &meta) {
            return Err(ErrorKind::PermissionDenied.into());
        }
        Ok(file)
    }

    /// Refuses a new name in a folder that is full.
    fn room(dir: &File, name: &str) -> Result<()> {
        if fstatat(dir, name)?.is_none() && names(dir)?.len() >= MAX_ENTRIES {
            return Err(Error::other("the folder is full"));
        }
        Ok(())
    }

    pub(super) fn open(target: &Target, mode: Mode) -> Result<File> {
        let create = mode == Mode::Append;
        let (dir, name) = parent(target, create)?;
        let flags = match mode {
            Mode::Read => libc::O_RDONLY,
            Mode::Append => {
                room(&dir, name)?;
                libc::O_WRONLY | libc::O_APPEND | libc::O_CREAT
            }
            _ => libc::O_RDWR,
        };
        regular(target, openat(&dir, name, flags)?)
    }

    /// A new file beside the target, which `commit` gives the target's name.
    pub(crate) struct Place {
        dir: File,
        temp: String,
        name: String,
    }

    impl Place {
        pub(crate) fn commit(self) -> Result<()> {
            let done = renameat(&self.dir, &self.temp, &self.dir, &self.name);
            if done.is_err() {
                self.discard();
            }
            done
        }

        pub(crate) fn discard(&self) {
            let _ = unlinkat(&self.dir, &self.temp, 0);
        }
    }

    pub(super) fn temp(target: &Target) -> Result<(File, Place)> {
        let (dir, name) = parent(target, true)?;
        room(&dir, name)?;
        if fstatat(&dir, name)?.is_some_and(|s| s.kind != "file") {
            return Err(ErrorKind::InvalidInput.into());
        }
        let temp = next_temp();
        let file = openat(&dir, &temp, libc::O_RDWR | libc::O_CREAT | libc::O_EXCL)?;
        let name = name.to_string();
        Ok((file, Place { dir, temp, name }))
    }

    fn renameat(from: &File, a: &str, to: &File, b: &str) -> Result<()> {
        let (a, b) = (c(a)?, c(b)?);
        // SAFETY: both folders are open and both names end with a zero byte.
        check(unsafe { libc::renameat(from.as_raw_fd(), a.as_ptr(), to.as_raw_fd(), b.as_ptr()) })
            .map(drop)
    }

    fn unlinkat(dir: &File, name: &str, flags: libc::c_int) -> Result<()> {
        let name = c(name)?;
        // SAFETY: `dir` is open and `name` ends with a zero byte.
        check(unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), flags) }).map(drop)
    }

    pub(super) fn remove(target: &Target, folder: bool) -> Result<()> {
        let (dir, name) = parent(target, false)?;
        unlinkat(&dir, name, if folder { libc::AT_REMOVEDIR } else { 0 })
    }

    pub(super) fn rename(from: &Target, to: &Target) -> Result<()> {
        let (a, x) = parent(from, false)?;
        let (b, y) = parent(to, true)?;
        room(&b, y)?;
        renameat(&a, x, &b, y)
    }

    pub(super) fn mkdir(target: &Target) -> Result<()> {
        let (dir, name) = parent(target, true)?;
        room(&dir, name)?;
        let name = c(name)?;
        // SAFETY: `dir` is open and `name` ends with a zero byte.
        check(unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), 0o755) }).map(drop)
    }

    pub(super) struct Stat {
        pub(super) kind: &'static str,
        pub(super) size: u64,
        pub(super) time: i64,
    }

    fn fstatat(dir: &File, name: &str) -> Result<Option<Stat>> {
        let name = c(name)?;
        // SAFETY: a zeroed stat is a valid value for the call to fill.
        let mut s: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: `dir` is open, `name` ends with a zero byte and `s` is writable.
        let ret = unsafe {
            libc::fstatat(
                dir.as_raw_fd(),
                name.as_ptr(),
                &mut s,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if ret < 0 {
            let e = Error::last_os_error();
            return match e.kind() {
                ErrorKind::NotFound => Ok(None),
                _ => Err(e),
            };
        }
        let kind = match s.st_mode & libc::S_IFMT {
            libc::S_IFREG => "file",
            libc::S_IFDIR => "dir",
            _ => return Ok(None),
        };
        #[allow(clippy::unnecessary_cast)]
        Ok(Some(Stat {
            kind,
            size: s.st_size as u64,
            time: s.st_mtime as i64,
        }))
    }

    pub(super) fn stat(target: &Target) -> Result<Option<Stat>> {
        match parent(target, false) {
            Ok((dir, name)) => fstatat(&dir, name),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The names in an open folder, at most one more than a folder may hold.
    fn names(dir: &File) -> Result<Vec<String>> {
        // A second descriptor with its own place, which the stream takes and closes.
        let fd = openat(dir, ".", libc::O_RDONLY | libc::O_DIRECTORY)?.into_raw_fd();
        // SAFETY: `fd` is an open folder that nothing else owns.
        let stream = unsafe { libc::fdopendir(fd) };
        if stream.is_null() {
            let e = Error::last_os_error();
            // SAFETY: the stream did not take the descriptor.
            unsafe { libc::close(fd) };
            return Err(e);
        }
        let mut out = Vec::new();
        while out.len() <= MAX_ENTRIES {
            // SAFETY: `stream` is open.
            let entry = unsafe { libc::readdir(stream) };
            if entry.is_null() {
                break;
            }
            // SAFETY: the name of an entry ends with a zero byte.
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
            if let Ok(name) = name.to_str() {
                if name != "." && name != ".." && !name.starts_with(TEMP) {
                    out.push(name.to_string());
                }
            }
        }
        // SAFETY: `stream` is open and is closed once.
        unsafe { libc::closedir(stream) };
        Ok(out)
    }

    /// Folders end with `/`. Links and other things are left out.
    pub(super) fn list(target: &Target) -> Result<Vec<String>> {
        let mut dir = match File::open(&target.base) {
            Ok(dir) => dir,
            Err(e) if e.kind() == ErrorKind::NotFound && target.parts.is_empty() => {
                return Ok(Vec::new())
            }
            Err(e) => return Err(e),
        };
        for name in &target.parts {
            dir = openat(&dir, name, libc::O_RDONLY | libc::O_DIRECTORY)?;
        }
        let mut out = Vec::new();
        for name in names(&dir)? {
            match fstatat(&dir, &name)? {
                Some(s) if s.kind == "dir" => out.push(format!("{name}/")),
                Some(_) => out.push(name),
                None => {}
            }
        }
        out.sort();
        Ok(out)
    }
}

#[cfg(windows)]
use crate::win::os;

/// The names of the kinds of number, little endian.
pub(crate) fn number_size(kind: &str) -> Result<usize, String> {
    match kind {
        "i8" | "u8" => Ok(1),
        "i16" | "u16" => Ok(2),
        "i32" | "u32" | "f32" => Ok(4),
        _ => Err("a number kind is i8, u8, i16, u16, i32, u32 or f32".to_string()),
    }
}

/// `value` as `kind`; a whole number that does not fit keeps its low bytes.
pub(crate) fn pack(kind: &str, value: f64, out: &mut Vec<u8>) -> Result<(), String> {
    let size = number_size(kind)?;
    if kind == "f32" {
        out.extend_from_slice(&(value as f32).to_le_bytes());
    } else {
        out.extend_from_slice(&(value as i64).to_le_bytes()[..size]);
    }
    Ok(())
}

/// The number at the start of `bytes`, which holds at least its size.
pub(crate) fn unpack(kind: &str, b: &[u8]) -> f64 {
    let four = || [b[0], b[1], b[2], b[3]];
    match kind {
        "i8" => f64::from(b[0] as i8),
        "u8" => f64::from(b[0]),
        "i16" => f64::from(i16::from_le_bytes([b[0], b[1]])),
        "u16" => f64::from(u16::from_le_bytes([b[0], b[1]])),
        "i32" => f64::from(i32::from_le_bytes(four())),
        "u32" => f64::from(u32::from_le_bytes(four())),
        _ => f64::from(f32::from_le_bytes(four())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Symbolic links need a right that a Windows user lacks; `links_of_windows` is its pair.
    #[cfg(unix)]
    #[test]
    fn o4_no_path_leaves_the_folder() {
        let top = std::env::temp_dir().join(format!("th-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let roots = Roots {
            data: top.join("data"),
            scripting: top.join("scripting"),
            configs: top.join("configs"),
        };
        for dir in [&roots.data, &roots.configs] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(top.join("outside"), "no").unwrap();
        std::fs::write(roots.configs.join("databases.toml"), "secret").unwrap();
        std::os::unix::fs::symlink(&top, roots.data.join("up")).unwrap();
        std::os::unix::fs::symlink(top.join("outside"), roots.data.join("out")).unwrap();
        std::os::unix::fs::symlink(
            roots.configs.join("databases.toml"),
            roots.configs.join("copy.toml"),
        )
        .unwrap();
        for path in [
            "../outside",
            "/etc/passwd",
            "a/../../outside",
            "a//b",
            "c:x",
            "a\\b",
            ".th-tmp-1",
            "data:x",
        ] {
            assert!(Target::new(&roots, path.as_bytes()).is_err(), "{path}");
        }
        for path in [
            "out",
            "up/outside",
            "configs:databases.toml",
            "configs:copy.toml",
        ] {
            let target = Target::new(&roots, path.as_bytes()).unwrap();
            assert!(run(&target, Op::Read, false).is_err(), "{path}");
            assert!(Handle::open(&target, Mode::Read).is_err(), "{path}");
        }
        for path in ["up/new", "up/outside"] {
            let target = || Target::new(&roots, path.as_bytes()).unwrap();
            assert!(run(&target(), Op::Write(b"x".to_vec()), false).is_err());
            assert!(run(&target(), Op::Append(b"x".to_vec()), false).is_err());
            assert!(run(&target(), Op::Delete, false).is_err());
        }
        let target = Target::new(&roots, b"configs:new").unwrap();
        assert!(run(&target, Op::Write(Vec::new()), false).is_err());
        // Writing over a link replaces the link, not what it points at.
        let target = Target::new(&roots, b"out").unwrap();
        assert!(run(&target, Op::Write(b"mine".to_vec()), false).is_ok());
        assert_eq!(std::fs::read_to_string(top.join("outside")).unwrap(), "no");
        std::fs::remove_dir_all(&top).unwrap();
    }

    #[test]
    fn o4_a_file_opened_for_writing_keeps_the_old_one_until_it_is_closed() {
        let top = std::env::temp_dir().join(format!("th-atomic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let roots = Roots {
            data: top.join("data"),
            scripting: top.join("scripting"),
            configs: top.join("configs"),
        };
        let target = Target::new(&roots, b"a").unwrap();
        run(&target, Op::Write(b"old".to_vec()), true).ok().unwrap();
        let mut handle = Handle::open(&target, Mode::Write).ok().unwrap();
        handle.write(b"new").unwrap();
        assert_eq!(std::fs::read(top.join("data/a")).unwrap(), b"old");
        handle.close().unwrap();
        assert_eq!(std::fs::read(top.join("data/a")).unwrap(), b"new");
        std::fs::remove_dir_all(&top).unwrap();
    }

    #[test]
    fn a_file_of_which_a_write_failed_does_not_take_the_name() {
        let top = std::env::temp_dir().join(format!("th-failed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let roots = Roots {
            data: top.join("data"),
            scripting: top.join("scripting"),
            configs: top.join("configs"),
        };
        let target = Target::new(&roots, b"a").unwrap();
        run(&target, Op::Write(b"old".to_vec()), true).ok().unwrap();
        for close in [true, false] {
            let mut handle = Handle::open(&target, Mode::Write).ok().unwrap();
            handle.write(b"half").unwrap();
            handle.seek("set", MAX_FILE as i64).unwrap();
            assert!(handle.write(b"rest").is_err());
            match close {
                true => assert!(handle.close().is_err()),
                false => drop(handle),
            }
            assert_eq!(std::fs::read(top.join("data/a")).unwrap(), b"old");
            let left = std::fs::read_dir(top.join("data")).unwrap().count();
            assert_eq!(left, 1, "the new file is gone");
        }
        std::fs::remove_dir_all(&top).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn links_of_windows() {
        let top = std::env::temp_dir().join(format!("th-files-win-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let roots = Roots {
            data: top.join("data"),
            scripting: top.join("scripting"),
            configs: top.join("configs"),
        };
        for dir in [&roots.data, &roots.configs] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(top.join("outside"), "no").unwrap();
        std::fs::write(roots.configs.join("databases.toml"), "secret").unwrap();
        for path in [
            "../outside",
            "..\\outside",
            "/etc/passwd",
            "c:/x",
            "c:x",
            "a\\b",
            "NUL",
            "con.txt",
            "a/COM1",
            "a.",
            "a ",
            "x:stream",
            ".TH-TMP-1",
        ] {
            assert!(Target::new(&roots, path.as_bytes()).is_err(), "{path}");
        }
        // The secret file under another case and under a hard link.
        std::fs::hard_link(
            roots.configs.join("databases.toml"),
            roots.configs.join("copy.toml"),
        )
        .unwrap();
        for path in ["configs:DATABASES.TOML", "configs:copy.toml"] {
            let target = Target::new(&roots, path.as_bytes()).unwrap();
            assert!(Handle::open(&target, Mode::Read).is_err(), "{path}");
        }
        // Making a link needs a right that not every user has.
        if std::os::windows::fs::symlink_dir(&top, roots.data.join("up")).is_err()
            || std::fs::symlink_metadata(roots.data.join("up")).is_err()
        {
            eprintln!("skipped the links: this user cannot make one");
        } else {
            let target = || Target::new(&roots, b"up/outside").unwrap();
            assert!(Handle::open(&target(), Mode::Read).is_err());
            assert!(run(&target(), Op::Write(b"x".to_vec()), false).is_err());
            assert!(run(&target(), Op::Delete, false).is_err());
            assert_eq!(std::fs::read(top.join("outside")).unwrap(), b"no");
        }
        std::fs::remove_dir_all(&top).unwrap();
    }
}
