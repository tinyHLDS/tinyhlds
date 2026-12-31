//! Malformed input: every bad file must come back as an error, never a panic,
//! and the entity parser must reject broken text. The base map is our committed
//! testroom.bsp, so these tests need no Valve data.

use gs_bsp::{parse_entities, Bsp, BspError};
use std::path::PathBuf;

fn base() -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/maps/testroom.bsp");
    std::fs::read(path).expect("read testdata/maps/testroom.bsp")
}

/// Offset and length of lump `idx` in the header.
fn lump(bytes: &[u8], idx: usize) -> (usize, usize) {
    let at = 4 + 8 * idx;
    let rd = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().expect("4 bytes")) as usize;
    (rd(at), rd(at + 4))
}

fn set_u32(bytes: &mut [u8], at: usize, v: u32) {
    bytes[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

#[test]
fn short_file_is_truncated() {
    assert!(matches!(Bsp::parse(&[]), Err(BspError::Truncated { .. })));
    assert!(matches!(
        Bsp::parse(&[0u8; 20]),
        Err(BspError::Truncated { .. })
    ));
}

#[test]
fn wrong_version_is_rejected() {
    let mut b = base();
    // Versions 29 and 30 load.
    for (version, loads) in [(28, false), (29, true), (30, true), (31, false)] {
        set_u32(&mut b, 0, version);
        match Bsp::parse(&b) {
            Ok(_) => assert!(loads, "version {version}"),
            Err(BspError::Version { found }) => {
                assert!(!loads, "version {version}");
                assert_eq!(found, version as i32);
            }
            Err(e) => panic!("version {version}: {e}"),
        }
    }
}

#[test]
fn lump_past_end_of_file_is_rejected() {
    let mut b = base();
    let len = b.len() as u32;
    // Lump 1 (PLANES): offset points past the end of the file.
    set_u32(&mut b, 4 + 8, len + 4);
    assert!(matches!(Bsp::parse(&b), Err(BspError::LumpRange { .. })));
}

#[test]
fn lump_length_overflow_is_rejected() {
    let mut b = base();
    // Lump 1 (PLANES): offset plus length overflows 32 bits.
    set_u32(&mut b, 4 + 8, u32::MAX - 4);
    set_u32(&mut b, 4 + 8 + 4, 64);
    assert!(matches!(Bsp::parse(&b), Err(BspError::LumpRange { .. })));
}

#[test]
fn lump_not_a_whole_number_of_records_is_rejected() {
    let mut b = base();
    let (_, len) = lump(&b, 1);
    // PLANES records are 20 bytes; make the lump one byte longer.
    set_u32(&mut b, 4 + 8 + 4, (len + 1) as u32);
    assert!(matches!(Bsp::parse(&b), Err(BspError::LumpSize { .. })));
}

#[test]
fn clip_node_plane_out_of_range_is_rejected() {
    let mut b = base();
    let (ofs, _) = lump(&b, 9);
    set_u32(&mut b, ofs, 0x7FFF_FFF0);
    assert!(matches!(Bsp::parse(&b), Err(BspError::Ref { .. })));
}

/// Only a client draws the faces of a leaf and of a submodel. The original keeps the numbers as
/// they are, so a server runs the map.
#[test]
fn the_faces_that_only_a_client_draws_may_be_any() {
    let mut b = base();
    let ((leaves, _), (models, _)) = (lump(&b, 10), lump(&b, 14));
    set_u32(&mut b, leaves + 20, u32::MAX);
    set_u32(&mut b, models + 56, i32::MAX as u32);
    set_u32(&mut b, models + 60, -1i32 as u32);
    let bsp = Bsp::parse(&b).expect("a map");
    assert_eq!(bsp.models[0].num_faces, -1);
}

#[test]
fn clip_tree_cycle_is_rejected() {
    let mut b = base();
    let (ofs, len) = lump(&b, 9);
    // Every clip node's first child points back at node 0: a cycle from any root.
    for rec in 0..len / 8 {
        let at = ofs + rec * 8 + 4;
        b[at..at + 2].copy_from_slice(&0i16.to_le_bytes());
    }
    assert!(
        matches!(Bsp::parse(&b), Err(BspError::TreeCycle { .. })),
        "expected a cycle error"
    );
}

#[test]
fn every_truncation_is_an_error_or_a_valid_map() {
    let b = base();
    // Parsing and touching the result must not panic at any cut point.
    for cut in (0..b.len()).step_by(7) {
        if let Ok(bsp) = Bsp::parse(&b[..cut]) {
            // Only a file that still parses may be used.
            let _ = bsp.world_point_contents([0.0; 3]);
        }
    }
}

/// Xorshift32, so the corruption sequence is the same on every run.
fn next(state: &mut u32) -> u32 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *state = x;
    x
}

#[test]
fn random_corruption_never_panics() {
    let base = base();
    let mut state = 0xC0FF_EE01u32;
    let mut parsed = 0usize;
    // TINYHLDS_CORRUPT_ITERS raises the count for a longer local soak run.
    let iters: usize = std::env::var("TINYHLDS_CORRUPT_ITERS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(5_000);
    for _ in 0..iters {
        let mut b = base.clone();
        let edits = 1 + next(&mut state) % 8;
        for _ in 0..edits {
            let at = next(&mut state) as usize % b.len();
            b[at] = next(&mut state) as u8;
        }
        if let Ok(bsp) = Bsp::parse(&b) {
            parsed += 1;
            for hull in 0..4 {
                if let Some(h) = bsp.hull(0, hull) {
                    let p = [0.0, 0.0, 0.0];
                    let q = [100.0, -40.0, 30.0];
                    let _ = h.trace(p, q);
                    let _ = h.point_contents(q);
                }
            }
            for leaf in 0..bsp.leaves.len() {
                let _ = bsp.leaf_pvs(leaf);
                let _ = bsp.leaf_pas(leaf);
            }
        }
    }
    // Most single-byte edits leave a file that still parses somewhere, so the
    // trace and PVS paths above actually ran.
    assert!(
        parsed > 0,
        "no corrupted file parsed; the test exercised nothing"
    );
}

#[test]
fn entity_text_parses() {
    let b = base();
    let (ofs, len) = lump(&b, 0);
    let ents = parse_entities(&b[ofs..ofs + len]).expect("entity lump parses");
    assert_eq!(ents.len(), 5);
    assert_eq!(ents[0].get("classname"), Some("worldspawn"));
    assert_eq!(ents[1].get("classname"), Some("info_player_start"));
    assert_eq!(ents[1].get("origin"), Some("-128 128 32"));
}

#[test]
fn broken_entity_text_is_rejected() {
    assert!(
        parse_entities(b"{ \"classname\" \"worldspawn\"").is_err(),
        "unclosed brace"
    );
    assert_eq!(
        parse_entities(b"// { \"x\"\n{ // one\n\"a\" // two\n\"b\" }")
            .expect("comments are skipped")
            .len(),
        1
    );
    assert_eq!(
        parse_entities(b"{ \"a\" \"b\" }\0junk")
            .expect("stops at NUL")
            .len(),
        1
    );
}

/// The words of an entity block are those of COM_Parse, as ED_ParseEdict reads them.
#[test]
fn entity_words_are_read_as_the_original_reads_them() {
    let keys = |text: &str| -> Result<Vec<Vec<(String, String)>>, String> {
        match parse_entities(text.as_bytes()) {
            Ok(entities) => Ok(entities.into_iter().map(|e| e.keys).collect()),
            Err(error) => Err(error.to_string()),
        }
    };
    let pair = |k: &str, v: &str| (k.to_string(), v.to_string());

    // Quotes are not needed, and a single character is a word of its own.
    assert_eq!(
        keys("{ classname x origin \"1 2 3\"}"),
        Ok(vec![vec![pair("classname", "x"), pair("origin", "1 2 3")]])
    );
    assert_eq!(
        keys("{classname a:b}"),
        Ok(vec![vec![pair("classname", "a"), pair(":", "b")]])
    );
    // A quote inside a word is a part of it.
    assert_eq!(
        keys("{ \"classname \"worldspawn\" }"),
        Ok(vec![vec![pair("classname ", "worldspawn\"")]])
    );
    // A key keeps 255 bytes, and a value ends at 2047. Its rest is the next key.
    let (long, value) = ("k".repeat(300), "v".repeat(2050));
    assert_eq!(
        keys(&format!("{{ classname x {long} \"{value}\" 1 }}")),
        Ok(vec![vec![
            pair("classname", "x"),
            pair(&long[..255], &value[..2047]),
            pair("vvv", "1"),
        ]])
    );
    // A block after the world's with no classname is not read, so its first word is one that
    // stands outside a block. At the end of the text nothing follows.
    let world = "{ classname worldspawn }";
    assert_eq!(keys(&format!("{world} {{")).map(|e| e.len()), Ok(1));
    assert_eq!(
        keys(&format!("{world} {{ origin 1 }} x")),
        Ok(vec![
            vec![pair("classname", "worldspawn")],
            vec![pair("origin", "")]
        ])
    );
    assert_eq!(keys("{ a 1 }"), Ok(vec![vec![pair("a", "1")]]));
    for (text, error) in [
        ("{ classname", "ED_ParseEdict: EOF without closing brace"),
        ("{ classname x", "ED_ParseEdict: EOF without closing brace"),
        ("{ classname }", "ED_ParseEdict: closing brace without data"),
        ("x", "ED_LoadFromFile: found x when expecting {"),
    ] {
        assert_eq!(keys(text), Err(error.to_string()), "{text}");
    }
}

/// The original gives every face the placeholder texture when the texture lump is empty, so the
/// numbers of the textures are not looked at.
#[test]
fn a_map_with_an_empty_texture_lump_loads() {
    let mut b = base();
    set_u32(&mut b, 4 + 8 * 2 + 4, 0);
    let (texinfo, _) = lump(&b, 6);
    set_u32(&mut b, texinfo + 32, 7);
    set_u32(&mut b, texinfo + 36, 1);
    let bsp = Bsp::parse(&b).expect("a map");
    assert!(bsp.textures.is_empty());
    assert!(bsp.texinfo.iter().all(|t| t.miptex == -1 && t.flags == 0));
}

/// A texinfo whose texture is not in the file (offset -1) gets the placeholder texture and loses
/// its flags. The other texinfos keep theirs.
#[test]
fn a_missing_texture_clears_the_flags_of_its_texinfo() {
    let mut b = base();
    let before = Bsp::parse(&b).expect("a map");
    let missing = before.texinfo[0].miptex;
    let (textures, _) = lump(&b, 2);
    set_u32(&mut b, textures + 4 + 4 * missing as usize, u32::MAX);
    let (texinfo, _) = lump(&b, 6);
    for i in 0..before.texinfo.len() {
        set_u32(&mut b, texinfo + 40 * i + 36, 1);
    }
    let bsp = Bsp::parse(&b).expect("a map");
    assert!(bsp.textures[missing as usize].is_none());
    assert!(bsp.texinfo.iter().any(|t| t.miptex != missing));
    for t in &bsp.texinfo {
        assert_eq!(t.flags, i32::from(t.miptex != missing), "{t:?}");
    }
}

/// Without a visibility lump the original adds the offset to a null pointer, so an offset of 0
/// means that the leaf sees everything.
#[test]
fn a_map_without_visibility_data_loads() {
    let mut b = base();
    set_u32(&mut b, 4 + 8 * 4 + 4, 0);
    let (leaves, len) = lump(&b, 10);
    for at in (leaves..leaves + len).step_by(28) {
        set_u32(&mut b, at + 4, 0);
    }
    let bsp = Bsp::parse(&b).expect("a map");
    assert!(bsp.leaf_pvs(1).expect("a row").iter().all(|b| *b == 0xFF));
    // An offset past the end stays an error. The original reads outside its memory there.
    set_u32(&mut b, leaves + 4, 1);
    assert!(matches!(Bsp::parse(&b), Err(BspError::Ref { .. })));
}

/// Mod_LoadBrushModel_internal takes the entity lump and the plane lump from each other's places
/// for the game folder `bshift`.
#[test]
fn a_bshift_map_has_its_entities_and_planes_in_each_others_places() {
    let room = base();
    let mut swapped = room.clone();
    swapped[4..12].copy_from_slice(&room[12..20]);
    swapped[12..20].copy_from_slice(&room[4..12]);
    let plain = Bsp::parse(&room).unwrap();
    let got = Bsp::parse_layout(&swapped, true).unwrap();
    assert_eq!(got.entities, plain.entities);
    assert_eq!(got.planes.len(), plain.planes.len());
}

#[test]
fn keys_and_values_keep_bytes_that_are_not_utf8() {
    use gs_proto::text::Text as _;
    let lump = b"{ \"classname\" \"worldspawn\" }\n{ \"classname\" \"info_target\" \"targetname\" \"\xcf\xf0 \xc3\" \"k\x80\" \"\xff\" }";
    let ents = parse_entities(lump).expect("entity lump parses");
    let keys: Vec<_> = (ents[1].keys.iter())
        .map(|(k, v)| (k.raw().into_owned(), v.raw().into_owned()))
        .collect();
    assert_eq!(keys[1].1, b"\xcf\xf0 \xc3");
    assert_eq!(keys[2], (b"k\x80".to_vec(), b"\xff".to_vec()));
}
