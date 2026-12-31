//! include/tinyhlds.h is hand-written, so this checks it against the crate: every
//! #[no_mangle] function in src/lib.rs is declared in the header, and every
//! `tinyhlds_*` function the header declares is exported by the crate, and the
//! `TINYHLDS_*` constants have the same values in both.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

fn repo_file(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel)
}

/// The name after each `#[no_mangle]` line's `fn`.
fn exported_symbols(src: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut lines = src.lines();
    while let Some(line) = lines.next() {
        if line.trim() != "#[no_mangle]" {
            continue;
        }
        let decl = lines
            .find(|l| !l.trim_start().starts_with("///"))
            .unwrap_or("");
        let after_fn = decl.split("fn ").nth(1).expect("a fn after #[no_mangle]");
        let name: String = after_fn
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        names.insert(name);
    }
    names
}

/// Every `tinyhlds_*` identifier followed by `(` outside `#define` lines.
fn declared_functions(header: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for line in header.lines().filter(|l| !l.starts_with("#define")) {
        let mut rest = line;
        while let Some(at) = rest.find("tinyhlds_") {
            let tail = &rest[at..];
            let name: String = tail
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if tail[name.len()..].trim_start().starts_with('(') {
                names.insert(name.clone());
            }
            rest = &tail[name.len()..];
        }
    }
    names
}

#[test]
fn the_header_and_the_crate_name_the_same_functions() {
    let src = fs::read_to_string(repo_file("crates/tinyhlds-ffi/src/lib.rs")).expect("src");
    let header = fs::read_to_string(repo_file("include/tinyhlds.h")).expect("header");
    let exported = exported_symbols(&src);
    let declared = declared_functions(&header);
    assert_eq!(
        exported.iter().map(String::as_str).collect::<Vec<_>>(),
        [
            "tinyhlds_command",
            "tinyhlds_start",
            "tinyhlds_stop",
            "tinyhlds_version"
        ],
        "the crate's exported symbols changed; update include/tinyhlds.h too"
    );
    assert_eq!(exported, declared, "header and crate disagree");
}

/// `pub const TINYHLDS_X: c_int = N;` lines of the crate, by name.
fn crate_constants(src: &str) -> BTreeMap<String, i64> {
    src.lines()
        .filter_map(|l| {
            let rest = l.trim().strip_prefix("pub const TINYHLDS_")?;
            let (name, value) = rest.split_once(": c_int = ")?;
            let value = value.trim_end_matches(';').parse().ok()?;
            Some((format!("TINYHLDS_{name}"), value))
        })
        .collect()
}

/// `#define TINYHLDS_X N` lines of the header, by name, without the include guard.
fn header_constants(header: &str) -> BTreeMap<String, i64> {
    header
        .lines()
        .filter_map(|l| {
            let mut words = l.strip_prefix("#define ")?.split_whitespace();
            let name = words.next()?;
            let value = words.next()?.parse().ok()?;
            Some((name.to_string(), value))
        })
        .collect()
}

#[test]
fn the_header_and_the_crate_agree_on_the_constants() {
    let src = fs::read_to_string(repo_file("crates/tinyhlds-ffi/src/lib.rs")).expect("src");
    let header = fs::read_to_string(repo_file("include/tinyhlds.h")).expect("header");
    let consts = crate_constants(&src);
    assert!(consts.contains_key("TINYHLDS_ERR_STOPPED"), "{consts:?}");
    assert_eq!(
        consts,
        header_constants(&header),
        "header and crate disagree"
    );
}
