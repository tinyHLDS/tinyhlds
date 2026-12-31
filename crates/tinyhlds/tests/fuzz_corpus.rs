//! The committed corpus of fuzz/, through the same functions, without the fuzzer.
//! `FUZZ_CORPUS` names another folder, for example the one that `scripts/fuzz.sh` fills. Run it
//! with `--nocapture` to see how many of its inputs got to the code of their target.

#[path = "../../../fuzz/src/lib.rs"]
mod targets;

use std::path::{Path, PathBuf};

#[test]
fn every_input_of_the_corpus_keeps_the_rules_of_its_reader() {
    let corpus = match std::env::var_os("FUZZ_CORPUS") {
        Some(folder) => PathBuf::from(folder),
        None => Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/corpus"),
    };
    let mut blind = Vec::new();
    for (name, target) in targets::TARGETS {
        let folder = corpus.join(name);
        let files = std::fs::read_dir(&folder).expect("a corpus folder for each target");
        let mut paths: Vec<_> = files.map(|f| f.expect("a file").path()).collect();
        paths.sort();
        let mut reached = 0;
        for path in &paths {
            println!("{}", path.display());
            reached += u32::from(target(&std::fs::read(path).expect("an input")));
        }
        println!("{name}: {reached} of {} inputs got there", paths.len());
        if reached == 0 {
            blind.push(name);
        }
    }
    // A target whose inputs all end in front of the code that it is for finds nothing.
    assert!(blind.is_empty(), "no input gets there: {blind:?}");
}
