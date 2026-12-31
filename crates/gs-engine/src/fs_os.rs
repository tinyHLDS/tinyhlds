//! What [`crate::fs`] asks of the system, which is not the same on every one.

use std::fs::{File, Metadata, OpenOptions};
use std::io;
use std::path::Path;

/// Reads at `offset`, whatever the file's cursor says, so that many readers share one file.
#[cfg(unix)]
pub(crate) fn read_at(file: &File, out: &mut [u8], offset: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, out, offset)
}

/// Reads at `offset`. Windows moves the file's cursor too, which no reader of these files uses.
#[cfg(windows)]
pub(crate) fn read_at(file: &File, out: &mut [u8], offset: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, out, offset)
}

/// When the file last changed, its data or its place on the disk, in seconds since 1970.
#[cfg(unix)]
pub(crate) fn changed(data: &Metadata) -> i64 {
    use std::os::unix::fs::MetadataExt as _;
    data.ctime().max(data.mtime())
}

/// The newer of the times of the data and of the file's making: a copy keeps the first only.
#[cfg(windows)]
pub(crate) fn changed(data: &Metadata) -> i64 {
    let seconds = |time: io::Result<std::time::SystemTime>| {
        let since = time.ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
        i64::try_from(since.as_secs()).ok()
    };
    let (written, made) = (seconds(data.modified()), seconds(data.created()));
    written.max(made).unwrap_or(0)
}

#[cfg(unix)]
pub(crate) fn is_writable(data: &Metadata) -> bool {
    mode(data) & 0o222 != 0
}

#[cfg(windows)]
pub(crate) fn is_writable(data: &Metadata) -> bool {
    !data.permissions().readonly()
}

/// The permission bits, which [`create_new`] gives to the file that replaces this one.
#[cfg(unix)]
pub(crate) fn mode(data: &Metadata) -> u32 {
    use std::os::unix::fs::MetadataExt as _;
    data.mode() & 0o7777
}

#[cfg(windows)]
pub(crate) fn mode(_: &Metadata) -> u32 {
    0
}

/// A file that was not there, with these permission bits, or 0640.
#[cfg(unix)]
pub(crate) fn create_new(path: &Path, mode: Option<u32>) -> io::Result<File> {
    use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o640)
        .open(path)?;
    let bits = std::fs::Permissions::from_mode(mode.unwrap_or(0o640));
    if let Err(error) = file.set_permissions(bits) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(error);
    }
    Ok(file)
}

/// A file that was not there. It has the access rights of its folder.
#[cfg(windows)]
pub(crate) fn create_new(path: &Path, _: Option<u32>) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}
