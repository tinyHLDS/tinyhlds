//! What Windows does in its own way: the sandbox of `hl.file` and the local time.

use std::os::windows::io::AsRawHandle as _;
use std::path::Path;

use windows_sys::Win32::Storage::FileSystem::{
    GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
};

extern "C" {
    fn _mktime64(tm: *mut libc::tm) -> i64;
    fn _mkgmtime64(tm: *mut libc::tm) -> i64;
}

/// `secs` since 1970 as the local date and time.
pub(crate) fn local_tm(secs: i64) -> Option<libc::tm> {
    // SAFETY: a zeroed tm is valid, both pointers are live, and a time out of range is an
    // error that the call returns.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        (libc::localtime_s(&mut tm, &secs) == 0).then_some(tm)
    }
}

/// The seconds since 1970 of a local date and time, whose parts may be out of their range.
pub(crate) fn local_seconds([year, month, day, hour, minute, second]: [i32; 6]) -> Option<i64> {
    // SAFETY: a zeroed tm is valid and the call only reads and normalizes it.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        tm.tm_year = year - 1900;
        tm.tm_mon = month - 1;
        tm.tm_mday = day;
        tm.tm_hour = hour;
        tm.tm_min = minute;
        tm.tm_sec = second;
        tm.tm_isdst = -1;
        let secs = _mktime64(&mut tm);
        (secs != -1).then_some(secs)
    }
}

/// strftime of the C locale. The C library of Windows ends the process at a part that it does
/// not know, so it is written out here. `%Z` gives the offset of `%z`. A text of 256 bytes
/// or more is empty, as on Linux.
pub(crate) fn local_format(format: &str, secs: i64) -> String {
    let Some(tm) = local_tm(secs) else {
        return String::new();
    };
    let offset = {
        let mut utc = tm;
        // SAFETY: `utc` is a copy of a tm that the C library filled.
        let as_utc = unsafe { _mkgmtime64(&mut utc) };
        as_utc - secs
    };
    let mut out = String::new();
    strftime(&mut out, format, &tm, offset);
    if out.len() < 256 {
        out
    } else {
        String::new()
    }
}

const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The ISO 8601 year and week of a date.
fn iso_week(tm: &libc::tm) -> (i32, i32) {
    let leap = |y: i32| y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = |y: i32| 365 + i32::from(leap(y));
    let mut year = tm.tm_year + 1900;
    let monday_based = (tm.tm_wday + 6) % 7;
    // The day of the year of the Thursday of this week.
    let mut thursday = tm.tm_yday - monday_based + 3;
    if thursday < 0 {
        year -= 1;
        thursday += days(year);
    } else if thursday >= days(year) {
        thursday -= days(year);
        year += 1;
    }
    (year, thursday / 7 + 1)
}

fn strftime(out: &mut String, format: &str, tm: &libc::tm, offset: i64) {
    use std::fmt::Write as _;
    let day = DAYS[(tm.tm_wday as usize) % 7];
    let month = MONTHS[(tm.tm_mon as usize) % 12];
    let year = tm.tm_year + 1900;
    let hour12 = (tm.tm_hour + 11) % 12 + 1;
    let mut chars = format.chars();
    while let Some(c) = chars.next() {
        if out.len() >= 256 {
            return;
        }
        if c != '%' {
            out.push(c);
            continue;
        }
        let mut part = chars.next();
        let bare = part == Some('-');
        if bare {
            part = chars.next();
        }
        let mut number = |value: i32, width: usize| {
            let width = if bare { 1 } else { width };
            let _ = write!(out, "{value:0width$}");
        };
        match part {
            Some('d') => number(tm.tm_mday, 2),
            Some('H') => number(tm.tm_hour, 2),
            Some('I') => number(hour12, 2),
            Some('j') => number(tm.tm_yday + 1, 3),
            Some('m') => number(tm.tm_mon + 1, 2),
            Some('M') => number(tm.tm_min, 2),
            Some('S') => number(tm.tm_sec, 2),
            Some('u') => number((tm.tm_wday + 6) % 7 + 1, 1),
            Some('w') => number(tm.tm_wday, 1),
            Some('U') => number((tm.tm_yday + 7 - tm.tm_wday) / 7, 2),
            Some('W') => number((tm.tm_yday + 7 - (tm.tm_wday + 6) % 7) / 7, 2),
            Some('V') => number(iso_week(tm).1, 2),
            Some('G') => number(iso_week(tm).0, 1),
            Some('g') => number(iso_week(tm).0 % 100, 2),
            Some('y') => number(year % 100, 2),
            Some('Y') => number(year, 1),
            Some('C') => number(year / 100, 2),
            Some('e') if bare => number(tm.tm_mday, 1),
            Some('e') => {
                let _ = write!(out, "{:2}", tm.tm_mday);
            }
            Some('a') => out.push_str(&day[..3]),
            Some('A') => out.push_str(day),
            Some('b' | 'h') => out.push_str(&month[..3]),
            Some('B') => out.push_str(month),
            Some('p') => out.push_str(if tm.tm_hour < 12 { "AM" } else { "PM" }),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('%') => out.push('%'),
            Some('D' | 'x') => strftime(out, "%m/%d/%y", tm, offset),
            Some('F') => strftime(out, "%Y-%m-%d", tm, offset),
            Some('R') => strftime(out, "%H:%M", tm, offset),
            Some('T' | 'X') => strftime(out, "%H:%M:%S", tm, offset),
            Some('r') => strftime(out, "%I:%M:%S %p", tm, offset),
            Some('c') => strftime(out, "%a %b %e %H:%M:%S %Y", tm, offset),
            Some('z' | 'Z') => {
                let sign = if offset < 0 { '-' } else { '+' };
                let minutes = offset.abs() / 60;
                let _ = write!(out, "{sign}{:02}{:02}", minutes / 60, minutes % 60);
            }
            Some(other) => {
                out.push('%');
                out.push(other);
            }
            None => out.push('%'),
        }
    }
}

/// Which file a handle is of: the volume and the number of the file on it.
fn identity(file: &std::fs::File) -> Option<(u32, u64)> {
    // SAFETY: the structure is plain numbers, for which zeros are valid.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: the handle is open for the call, and `info` is writable.
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
    let index = u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow);
    (ok != 0).then_some((info.dwVolumeSerialNumber, index))
}

/// Whether `file` is the file at `path`, under whatever name it was opened.
fn is_same(file: &std::fs::File, path: &Path) -> bool {
    let Ok(other) = std::fs::File::open(path) else {
        return false;
    };
    // A file that cannot be told apart from a secret one counts as it.
    identity(file).is_none_or(|a| identity(&other) == Some(a))
}

/// `hl.file` on Windows. There is no open relative to a folder, so each folder on the way is
/// opened without following a link and held: a folder that is held open without the sharing
/// of deletion cannot be renamed or removed, and neither can the ones that hold it, so the
/// path goes on to mean the folders that were looked at.
pub(crate) mod os {
    use std::fs::{File, OpenOptions};
    use std::io::{Error, ErrorKind, Result};
    use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
    use std::path::PathBuf;

    use crate::files::{make_base, next_temp, Mode, Target, MAX_ENTRIES, TEMP};

    const FILE_SHARE_READ: u32 = 1;
    const FILE_SHARE_WRITE: u32 = 2;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const LINK: &str = "a link is not followed";

    fn link() -> Error {
        Error::other(LINK)
    }

    fn is_link(meta: &std::fs::Metadata) -> bool {
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }

    pub(crate) fn reason(e: &Error) -> String {
        match e.get_ref() {
            Some(inner) if inner.to_string() == LINK => LINK.to_string(),
            _ => e.kind().to_string(),
        }
    }

    /// A folder that is held, and its path. A link is refused.
    fn hold(path: &std::path::Path, follow: bool) -> Result<File> {
        let flags = FILE_FLAG_BACKUP_SEMANTICS
            | if follow {
                0
            } else {
                FILE_FLAG_OPEN_REPARSE_POINT
            };
        let dir = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(flags)
            .open(path)?;
        let meta = dir.metadata()?;
        if !follow && is_link(&meta) {
            return Err(link());
        }
        if !meta.is_dir() {
            return Err(ErrorKind::NotADirectory.into());
        }
        Ok(dir)
    }

    /// The folders that are held, and the path of the last of them.
    struct Dir {
        _held: Vec<File>,
        path: PathBuf,
    }

    /// The folder of `target`'s own, and of each name in `folders` below it. The first may be
    /// a link: the owner of the server makes it.
    fn walk(target: &Target, folders: &[String]) -> Result<Dir> {
        let mut path = target.base.clone();
        let mut held = vec![hold(&path, true)?];
        for name in folders {
            path.push(name);
            held.push(hold(&path, false)?);
        }
        Ok(Dir { _held: held, path })
    }

    fn parent(target: &Target, create: bool) -> Result<(Dir, &str)> {
        if create {
            make_base(&target.base)?;
        }
        let Some((last, folders)) = target.parts.split_last() else {
            return Ok((walk(target, &[])?, "."));
        };
        Ok((walk(target, folders)?, last))
    }

    /// Refuses a new name in a folder that is full.
    fn room(dir: &Dir, name: &str) -> Result<()> {
        if fstatat(dir, name)?.is_none() && names(dir)?.len() >= MAX_ENTRIES {
            return Err(Error::other("the folder is full"));
        }
        Ok(())
    }

    pub(crate) fn open(target: &Target, mode: Mode) -> Result<File> {
        let create = mode == Mode::Append;
        let (dir, name) = parent(target, create)?;
        let mut options = OpenOptions::new();
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        match mode {
            Mode::Read => options.read(true),
            Mode::Append => {
                room(&dir, name)?;
                options.append(true).create(true)
            }
            _ => options.read(true).write(true),
        };
        let file = options.open(dir.path.join(name))?;
        let meta = file.metadata()?;
        if is_link(&meta) {
            return Err(link());
        }
        if !meta.is_file() {
            return Err(ErrorKind::InvalidInput.into());
        }
        let secret = ["databases.toml", "admins.toml"]
            .iter()
            .any(|name| super::is_same(&file, &target.roots.configs.join(name)));
        if secret {
            return Err(ErrorKind::PermissionDenied.into());
        }
        Ok(file)
    }

    /// A new file beside the target, which `commit` gives the target's name.
    pub(crate) struct Place {
        dir: Dir,
        temp: String,
        name: String,
    }

    impl Place {
        pub(crate) fn commit(self) -> Result<()> {
            let done = std::fs::rename(
                self.dir.path.join(&self.temp),
                self.dir.path.join(&self.name),
            );
            if done.is_err() {
                self.discard();
            }
            done
        }

        pub(crate) fn discard(&self) {
            let _ = std::fs::remove_file(self.dir.path.join(&self.temp));
        }
    }

    pub(crate) fn temp(target: &Target) -> Result<(File, Place)> {
        let (dir, name) = parent(target, true)?;
        room(&dir, name)?;
        if fstatat(&dir, name)?.is_some_and(|s| s.kind != "file") {
            return Err(ErrorKind::InvalidInput.into());
        }
        let temp = next_temp();
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(dir.path.join(&temp))?;
        let name = name.to_string();
        Ok((file, Place { dir, temp, name }))
    }

    pub(crate) fn remove(target: &Target, folder: bool) -> Result<()> {
        let (dir, name) = parent(target, false)?;
        let path = dir.path.join(name);
        if folder {
            std::fs::remove_dir(path)
        } else {
            std::fs::remove_file(path)
        }
    }

    pub(crate) fn rename(from: &Target, to: &Target) -> Result<()> {
        // The second walk must hold the folder that the first one renames, when that is a
        // folder on its way: the rename then fails, which it would anyway.
        let (a, x) = parent(from, false)?;
        let (b, y) = parent(to, true)?;
        room(&b, y)?;
        std::fs::rename(a.path.join(x), b.path.join(y))
    }

    pub(crate) fn mkdir(target: &Target) -> Result<()> {
        let (dir, name) = parent(target, true)?;
        room(&dir, name)?;
        std::fs::create_dir(dir.path.join(name))
    }

    pub(crate) struct Stat {
        pub(crate) kind: &'static str,
        pub(crate) size: u64,
        pub(crate) time: i64,
    }

    /// The kind of an entry that is a file or a folder and no link.
    fn entry(meta: &std::fs::Metadata) -> Option<Stat> {
        let kind = match () {
            () if is_link(meta) => return None,
            () if meta.is_file() => "file",
            () if meta.is_dir() => "dir",
            () => return None,
        };
        let time = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs() as i64);
        Some(Stat {
            kind,
            size: if kind == "file" { meta.len() } else { 0 },
            time,
        })
    }

    fn fstatat(dir: &Dir, name: &str) -> Result<Option<Stat>> {
        match std::fs::symlink_metadata(dir.path.join(name)) {
            Ok(meta) => Ok(entry(&meta)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub(crate) fn stat(target: &Target) -> Result<Option<Stat>> {
        match parent(target, false) {
            Ok((dir, name)) => fstatat(&dir, name),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The names in a held folder, at most one more than a folder may hold.
    fn names(dir: &Dir) -> Result<Vec<String>> {
        let mut out = Vec::new();
        for found in std::fs::read_dir(&dir.path)? {
            if out.len() > MAX_ENTRIES {
                break;
            }
            if let Ok(name) = found?.file_name().into_string() {
                if !name.to_ascii_lowercase().starts_with(TEMP) {
                    out.push(name);
                }
            }
        }
        Ok(out)
    }

    /// Folders end with `/`. Links and other things are left out.
    pub(crate) fn list(target: &Target) -> Result<Vec<String>> {
        let dir = match walk(target, &target.parts) {
            Ok(dir) => dir,
            Err(e) if e.kind() == ErrorKind::NotFound && target.parts.is_empty() => {
                return Ok(Vec::new())
            }
            Err(e) => return Err(e),
        };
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
