//! The version string the server reports, read from steam.inf on the filesystem search path.
//!
//! Host_Version (the original engine). The original server reports `1.1.2.7/Stdio` from its
//! `steam.inf`, so tinyhlds does the same.

use crate::fs::GameFs;
use gs_proto::strtools::com_parse;

/// `gpszVersionString` default when steam.inf has no PatchVersion.
pub const DEFAULT_VERSION: &str = "1.0.1.4";
/// `gpszProductString` default when steam.inf has no ProductName.
pub const DEFAULT_PRODUCT: &str = "valve";
/// The filesystem interface id FS_GetInterfaceVersion gives with filesystem_stdio.
const FILESYSTEM_INTERFACE: &str = "Stdio";
/// `gpszVersionString[32]` with the NUL.
const VERSION_MAX_LEN: usize = 31;

/// Reads both `Host_Version` values once at process startup. A later map change cannot change
/// either text `version` prints. The two lines that the original prints at the start are the
/// caller's.
pub fn host_strings(files: &GameFs) -> (String, String) {
    let Ok(text) = files.read("steam.inf") else {
        return (DEFAULT_VERSION.to_string(), DEFAULT_PRODUCT.to_string());
    };
    let mut version = DEFAULT_VERSION.to_string();
    let mut product = DEFAULT_PRODUCT.to_string();
    let mut keys = 0;
    let mut pos = 0;
    let mut quoted = false;
    let mut token = Vec::new();
    while let Some(next) = com_parse(&text, pos, &mut quoted, &mut token) {
        pos = next;
        if token.is_empty() || keys > 1 {
            break;
        }
        if let Some(patch) = strip_prefix_ci(&token, b"PatchVersion=") {
            let patch = gs_proto::text::decode(patch);
            version = truncate(&format!("{patch}/{FILESYSTEM_INTERFACE}"), VERSION_MAX_LEN);
            keys += 1;
        } else if let Some(name) = strip_prefix_ci(&token, b"ProductName=") {
            product = truncate(&gs_proto::text::decode(name), VERSION_MAX_LEN);
            keys += 1;
        }
    }
    (version, product)
}

/// The version component of [`host_strings`].
pub fn host_version(files: &GameFs) -> String {
    host_strings(files).0
}

/// The product component of [`host_strings`].
pub fn host_product(files: &GameFs) -> String {
    host_strings(files).1
}

/// Case-insensitive `strip_prefix`, as Q_strnicmp.
fn strip_prefix_ci<'a>(s: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &s[prefix.len()..])
}

/// Keeps at most `max` bytes, as the fixed-size buffer does.
fn truncate(s: &str, max: usize) -> String {
    gs_proto::text::cut(s, max).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::GameFs;
    use std::fs;

    /// A scratch game folder that is deleted when the test ends, pass or fail.
    struct GameDir(std::path::PathBuf);

    impl Drop for GameDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    impl std::ops::Deref for GameDir {
        type Target = std::path::Path;
        fn deref(&self) -> &std::path::Path {
            &self.0
        }
    }

    fn game_dir(tag: &str, steam_inf: Option<&str>) -> GameDir {
        let dir =
            std::env::temp_dir().join(format!("tinyhlds-version-{}-{tag}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        if let Some(text) = steam_inf {
            fs::write(dir.join("steam.inf"), text).unwrap();
        }
        GameDir(dir)
    }

    fn game_fs(dir: &GameDir) -> GameFs {
        GameFs::new(vec![dir.0.clone()])
    }

    #[test]
    fn reads_patch_version_and_appends_the_interface() {
        let dir = game_dir("patch", Some("ProductName=cstrike\nPatchVersion=1.1.2.7\n"));
        let files = game_fs(&dir);
        assert_eq!(host_version(&files), "1.1.2.7/Stdio");
        assert_eq!(host_product(&files), "cstrike");
    }

    #[test]
    fn key_match_is_case_insensitive() {
        let dir = game_dir("case", Some("patchversion=1.2.3.4\r\n"));
        assert_eq!(host_version(&game_fs(&dir)), "1.2.3.4/Stdio");
    }

    #[test]
    fn steam_inf_uses_com_parse_for_quoted_tokens_and_comments() {
        let dir = game_dir(
            "parse",
            Some("// ignored\n\"ProductName=Counter Strike\"\nPatchVersion=1.2.3.4\n"),
        );
        assert_eq!(
            host_strings(&game_fs(&dir)),
            ("1.2.3.4/Stdio".into(), "Counter Strike".into())
        );
    }

    #[test]
    fn host_version_stops_after_two_recognized_keys() {
        let dir = game_dir(
            "two-keys",
            Some("PatchVersion=one\nPatchVersion=two\nProductName=cstrike\n"),
        );
        assert_eq!(
            host_strings(&game_fs(&dir)),
            ("two/Stdio".into(), "valve".into())
        );
    }

    #[test]
    fn text_that_is_not_utf8_hides_nothing() {
        let dir = game_dir("latin", None);
        let text = b"ProductName=caf\xe9\nPatchVersion=1.1.2.7\n";
        fs::write(dir.join("steam.inf"), text).unwrap();
        assert_eq!(host_version(&game_fs(&dir)), "1.1.2.7/Stdio");
    }

    #[test]
    fn missing_file_or_key_gives_the_default() {
        let none = game_dir("none", None);
        assert_eq!(host_version(&game_fs(&none)), DEFAULT_VERSION);
        let dir = game_dir("nokey", Some("ProductName=cstrike\n"));
        assert_eq!(host_version(&game_fs(&dir)), DEFAULT_VERSION);
        let no_product = game_dir("none-product", None);
        assert_eq!(host_product(&game_fs(&no_product)), "valve");
    }

    #[test]
    fn long_values_are_cut_to_the_buffer() {
        let long = "9".repeat(40);
        let dir = game_dir("long", Some(&format!("PatchVersion={long}\n")));
        assert_eq!(host_version(&game_fs(&dir)).len(), VERSION_MAX_LEN);
    }

    #[test]
    fn steam_inf_uses_the_first_file_in_the_search_path() {
        let first = game_dir("first", Some("ProductName=search\nPatchVersion=1\n"));
        let game = game_dir("game", Some("ProductName=game\nPatchVersion=2\n"));
        let files = GameFs::new(vec![first.0.clone(), game.0.clone()]);
        assert_eq!(host_strings(&files), ("1/Stdio".into(), "search".into()));
    }
}
