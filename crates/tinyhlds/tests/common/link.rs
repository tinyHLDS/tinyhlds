//! Puts a file or a folder of the game under another name, for a game folder of a test.

use std::path::Path;

#[cfg(unix)]
pub fn link(from: &Path, to: &Path) {
    std::os::unix::fs::symlink(from, to).expect("link");
}

/// A symbolic link needs a right that a user of Windows does not have: the folders are made
/// and each file gets a hard link. A test that writes into such a file writes into the game
/// it was linked from, as through a link.
#[cfg(windows)]
pub fn link(from: &Path, to: &Path) {
    if from.is_dir() {
        std::fs::create_dir_all(to).expect("folder");
        for entry in std::fs::read_dir(from).expect("read").flatten() {
            link(&entry.path(), &to.join(entry.file_name()));
        }
    } else if std::fs::hard_link(from, to).is_err() {
        std::fs::copy(from, to).expect("copy");
    }
}
