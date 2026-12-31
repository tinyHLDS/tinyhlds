//! Builds the vendored libopus 1.5.2 and libspeex 1.2.1 (both BSD, see the COPYING file
//! beside each) with the C compiler of the target. The file lists are the ones of the
//! upstream makefiles, without the multichannel parts of libopus. Plain C, no SIMD, so that
//! one list works on every target.

use std::path::Path;

fn build(name: &str, dirs: &[&str], defines: &[(&str, &str)]) {
    let root = Path::new("vendor").join(name);
    let list = std::fs::read_to_string(root.join("sources.txt")).expect("the list of sources");
    let mut cc = cc::Build::new();
    // A debug build of a codec is too slow to test with.
    cc.opt_level(3).warnings(false);
    for dir in dirs {
        cc.include(root.join(dir));
    }
    for &(key, value) in defines {
        cc.define(key, value);
    }
    cc.files(list.lines().map(|file| root.join(file)));
    cc.compile(&format!("tinyhlds_{name}"));
}

fn main() {
    println!("cargo:rerun-if-changed=vendor");
    build(
        "opus",
        &["include", "celt", "silk", "silk/float", "src", "."],
        &[
            ("OPUS_BUILD", "1"),
            ("VAR_ARRAYS", "1"),
            ("HAVE_LRINT", "1"),
            ("HAVE_LRINTF", "1"),
            ("PACKAGE_VERSION", "\"1.5.2\""),
        ],
    );
    build(
        "speex",
        &["include", "libspeex"],
        &[
            ("FLOATING_POINT", "1"),
            ("USE_SMALLFT", "1"),
            ("VAR_ARRAYS", "1"),
            ("EXPORT", ""),
            // The library would print a line for each broken frame a client sends.
            ("DISABLE_WARNINGS", "1"),
            ("DISABLE_NOTIFICATIONS", "1"),
        ],
    );
    if std::env::var("CARGO_CFG_UNIX").is_ok() {
        println!("cargo:rustc-link-lib=m");
    }
}
