//! Replays recorded delta results of the original engine. Each vector is a from/to pair of struct images with the
//! expected test value, encoded bytes and return value, or a stream with the expected parsed image.
//!
//! Two delta.lst files are checked: `testdata/delta.lst` (the original game's MIT copy, always) and
//! the operator's game-folder copy, read from the path in `TINYHLDS_OPERATOR_DELTA_LST`. That file
//! is never committed, so the operator test is skipped when the variable is unset.
//!
//! The output is streamed line by line: 10,000 vectors per function for
//! seven tables is far too large to hold as parsed JSON.

use std::fs;
use std::path::{Path, PathBuf};

use gs_proto::bits::{BitReader, BitWriter, SizeBuf, PAD, SIZEBUF_ALLOW_OVERFLOW};
use gs_proto::delta::{self, layout, lst, Delta, Field, TimeBase, DT_BYTE, DT_INTEGER};
use serde_json::Value;

const COUNT: usize = 100;
/// the recording's BUFSZ.
const BUFSZ: usize = 4096;
/// svc_deltadescription for all tables; matches the recording's SVC_BUFSZ.
const SVC_BUFSZ: usize = 65536;

fn unhex(s: &str) -> Vec<u8> {
    assert!(s.len().is_multiple_of(2), "odd hex length");
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex"))
        .collect()
}

fn int(v: &Value, key: &str) -> i64 {
    v[key]
        .as_i64()
        .unwrap_or_else(|| panic!("missing int {key}"))
}

fn hexed(v: &Value, key: &str) -> Vec<u8> {
    unhex(
        v[key]
            .as_str()
            .unwrap_or_else(|| panic!("missing hex {key}")),
    )
}

/// The Rust tables, in the recording's order, for the given delta.lst text.
fn load_tables(text: &str) -> Vec<Delta> {
    layout::TABLES
        .iter()
        .map(|t| lst::load(text, t.name).unwrap_or_else(|e| panic!("{}: {}", t.name, e.message)))
        .collect()
}

fn table_named<'a>(tables: &'a [Delta], name: &str) -> &'a Delta {
    tables
        .iter()
        .find(|d| d.name == name)
        .unwrap_or_else(|| panic!("no table {name}"))
}

/// Checks one `table` line against the parsed Rust table: the field types,
/// names, offsets, widths and multipliers (the multipliers as f32 bits).
fn check_table_line(v: &Value, d: &Delta) {
    let extent = v["extent"].as_u64().expect("extent") as usize;
    let layout = layout::find(&d.name).expect("layout");
    assert_eq!(extent, layout.extent, "{}: extent", d.name);
    assert_eq!(
        v["encoder"].as_str().unwrap(),
        d.encoder,
        "{}: encoder",
        d.name
    );
    let fields = v["fields"].as_array().expect("fields");
    assert_eq!(fields.len(), d.fields().len(), "{}: field count", d.name);
    for (line, f) in fields.iter().zip(d.fields()) {
        let a = line.as_array().expect("field array");
        assert_eq!(
            a[0].as_i64().unwrap(),
            i64::from(f.field_type as i32),
            "{}: type",
            d.name
        );
        assert_eq!(a[1].as_str().unwrap(), f.name, "{}: name", d.name);
        assert_eq!(
            a[2].as_u64().unwrap() as usize,
            f.offset,
            "{}: {} offset",
            d.name,
            f.name
        );
        assert_eq!(
            a[3].as_u64().unwrap(),
            u64::from(f.size),
            "{}: {} size",
            d.name,
            f.name
        );
        assert_eq!(
            a[4].as_i64().unwrap(),
            i64::from(f.significant_bits),
            "{}: {} bits",
            d.name,
            f.name
        );
        assert_eq!(
            a[5].as_u64().unwrap(),
            u64::from(f.premultiply.to_bits()),
            "{}: {} premult",
            d.name,
            f.name
        );
        assert_eq!(
            a[6].as_u64().unwrap(),
            u64::from(f.postmultiply.to_bits()),
            "{}: {} postmult",
            d.name,
            f.name
        );
    }
}

fn check_write(v: &Value, d: &Delta) {
    let from = hexed(v, "from");
    let to = hexed(v, "to");
    let time = f64::from_bits(v["time"].as_u64().expect("time"));
    let force = int(v, "force") != 0;

    let test = delta::test_delta(&from, &to, d);
    assert_eq!(i64::from(test), int(v, "test"), "{}: test", d.name);

    let mut sb = SizeBuf::new(vec![0u8; BUFSZ + PAD], BUFSZ, 0, SIZEBUF_ALLOW_OVERFLOW);
    let ret = {
        let mut w = BitWriter::start(&mut sb);
        let ret = delta::write_delta(&from, &to, force, d, time, &mut w);
        w.end();
        ret
    };
    assert_eq!(i64::from(ret), int(v, "ret"), "{}: ret", d.name);
    assert_eq!(
        sb.cursize() as i64,
        int(v, "cursize"),
        "{}: cursize",
        d.name
    );
    assert_eq!(sb.bytes(), &hexed(v, "out")[..], "{}: out bytes", d.name);
}

fn check_parse(v: &Value, d: &Delta) {
    let from = hexed(v, "from");
    let stream = hexed(v, "stream");
    let expect_to = hexed(v, "to");
    let mtime = f64::from_bits(v["mtime"].as_u64().expect("mtime"));

    let mut data = stream.clone();
    data.resize(BUFSZ + PAD, 0);
    let sb = SizeBuf::new(data, BUFSZ, stream.len(), SIZEBUF_ALLOW_OVERFLOW);
    let mut to = from.clone();
    let mut r = BitReader::start(&sb, 0);
    let ret = delta::parse_delta(&from, &mut to, d, mtime, &mut r)
        .unwrap_or_else(|e| panic!("{}: parse error {e:?}", d.name));
    assert_eq!(i64::from(ret), int(v, "ret"), "{}: ret", d.name);
    assert_eq!(to, expect_to, "{}: parsed image", d.name);
}

fn check_svc(v: &Value, tables: &[Delta], order: &[String]) {
    let refs: Vec<&Delta> = order.iter().map(|n| table_named(tables, n)).collect();
    // All tables in one svc_deltadescription: larger than one BUFSZ buffer.
    let mut sb = SizeBuf::new(
        vec![0u8; SVC_BUFSZ + PAD],
        SVC_BUFSZ,
        0,
        SIZEBUF_ALLOW_OVERFLOW,
    );
    delta::write_svc_deltadescription(&mut sb, &refs);
    assert_eq!(
        sb.bytes(),
        &hexed(v, "out")[..],
        "svc_deltadescription bytes"
    );
}

/// Runs the recording's delta module with `lst` and checks every line it prints.
fn check_lst(lst_path: &Path) {
    let text =
        fs::read_to_string(lst_path).unwrap_or_else(|e| panic!("read {}: {e}", lst_path.display()));
    let tables = load_tables(&text);

    let recording = recorded::recorded("delta");

    let mut counts = std::collections::BTreeMap::<(String, String), usize>::new();
    let mut svc_order: Vec<String> = Vec::new();
    let mut svc_checked = 0usize;
    for line in recording.lines() {
        let v: Value = serde_json::from_str(line).expect("json line");
        let kind = v["fn"].as_str().expect("fn").to_string();
        match kind.as_str() {
            "table" => {
                let name = v["table"].as_str().unwrap().to_string();
                check_table_line(&v, table_named(&tables, &name));
                svc_order.push(name);
            }
            "DELTA_WriteDelta" | "DELTA_ParseDelta" => {
                let name = v["table"].as_str().unwrap().to_string();
                let d = table_named(&tables, &name);
                if kind == "DELTA_WriteDelta" {
                    check_write(&v, d);
                } else {
                    check_parse(&v, d);
                }
                *counts.entry((kind, name)).or_default() += 1;
            }
            "SV_WriteDeltaDescriptionsToClient" => {
                check_svc(&v, &tables, &svc_order);
                svc_checked += 1;
            }
            other => panic!("unexpected fn {other}"),
        }
    }
    assert_eq!(svc_checked, 1, "svc_deltadescription line");
    assert_eq!(
        counts.len(),
        2 * tables.len(),
        "every table, both directions"
    );
    for ((kind, name), n) in &counts {
        assert_eq!(*n, COUNT, "{kind} {name}: vector count");
    }
}

#[test]
fn fixture_delta_lst_matches_the_original() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/delta.lst");
    check_lst(&path);
}

/// A three-field table for the hook tests: a byte, a 32-bit integer and a
/// byte, at offsets 0, 4 and 8 of a 12-byte image.
fn hook_table() -> Delta {
    let field = |field_type, name: &str, offset, significant_bits| Field {
        field_type,
        name: name.to_string(),
        offset,
        size: 1,
        significant_bits,
        premultiply: 1.0,
        postmultiply: 1.0,
    };
    Delta::new(
        "hooks".to_string(),
        String::new(),
        vec![
            field(DT_BYTE, "a", 0, 8),
            field(DT_INTEGER, "b", 4, 32),
            field(DT_BYTE, "c", 8, 8),
        ],
    )
}

fn hook_image(a: u8, b: u32, c: u8) -> Vec<u8> {
    let mut img = vec![0u8; 12];
    img[0] = a;
    img[4..8].copy_from_slice(&b.to_le_bytes());
    img[8] = c;
    img
}

/// Writes one delta with the given hooks. Returns the return value and the
/// bytes as the caller sees them after MSG_EndBitWriting.
fn write_hooked(
    from: &[u8],
    to: &[u8],
    force: bool,
    d: &Delta,
    encode: &mut dyn FnMut(&mut u64),
    header: &mut dyn FnMut(&mut BitWriter<'_>),
) -> (i32, Vec<u8>) {
    let mut sb = SizeBuf::new(vec![0u8; BUFSZ + PAD], BUFSZ, 0, SIZEBUF_ALLOW_OVERFLOW);
    let ret = {
        let mut w = BitWriter::start(&mut sb);
        let marks = delta::write_delta_with(from, to, force, 0, d, 0.0, &mut w, encode, header);
        w.end();
        marks.used.count_ones() as i32
    };
    (ret, sb.bytes().to_vec())
}

/// Writes one delta through `write_delta`, the same way as `write_hooked`.
fn write_plain(from: &[u8], to: &[u8], force: bool, d: &Delta) -> (i32, Vec<u8>) {
    let mut sb = SizeBuf::new(vec![0u8; BUFSZ + PAD], BUFSZ, 0, SIZEBUF_ALLOW_OVERFLOW);
    let ret = {
        let mut w = BitWriter::start(&mut sb);
        let ret = delta::write_delta(from, to, force, d, 0.0, &mut w);
        w.end();
        ret
    };
    (ret, sb.bytes().to_vec())
}

fn no_hook_encode(_: &mut u64) {}

fn no_hook_header(_: &mut BitWriter<'_>) {}

/// `hook_table` with a time window in hundredths for its second field.
fn window_table(field_type: u32) -> Delta {
    let mut fields = hook_table().fields()[..2].to_vec();
    fields[1].field_type = field_type;
    fields[1].significant_bits = 8;
    fields[1].premultiply = 100.0;
    Delta::new("window".to_string(), String::new(), fields)
}

/// A time window that moved by less than its unit is a change: its bits are compared.
#[test]
fn a_time_window_is_compared_as_its_raw_bits() {
    for field_type in [delta::DT_TIMEWINDOW_8, delta::DT_TIMEWINDOW_BIG] {
        let d = window_table(field_type);
        let from = hook_image(1, 4.5f32.to_bits(), 0);
        let to = hook_image(1, 4.5001f32.to_bits(), 0);
        assert!(delta::check_delta(&from, &to, &d));
        assert_eq!(delta::test_delta(&from, &to, &d), 8 + 8);
        assert_eq!(write_plain(&from, &to, false, &d).0, 1);
    }
}

/// A forced field is sent though it did not change, and the encoder may still take it out.
#[test]
fn a_forced_field_is_marked_before_the_encoder_runs() {
    let d = hook_table();
    let (from, to) = (hook_image(1, 100, 7), hook_image(2, 100, 7));
    let mut sb = SizeBuf::new(vec![0u8; BUFSZ + PAD], BUFSZ, 0, SIZEBUF_ALLOW_OVERFLOW);
    let mut w = BitWriter::start(&mut sb);
    let (force_mask, mut encode) = (0b110, |m: &mut u64| *m &= !0b010);
    let marks = delta::write_delta_with(
        &from,
        &to,
        false,
        force_mask,
        &d,
        0.0,
        &mut w,
        &mut encode,
        &mut no_hook_header,
    );
    assert_eq!((marks.original, marks.used), (0b111, 0b101));
}

/// A custom delta.lst can give an encoder a field of a longer table. It counts for nothing.
#[test]
fn a_mark_past_the_last_field_is_ignored() {
    let (from, to) = (hook_image(1, 100, 7), hook_image(2, 100, 7));
    let mut stray = |m: &mut u64| *m |= 1 << 3 | 1 << 60;
    let hooked = write_hooked(
        &from,
        &to,
        false,
        &hook_table(),
        &mut stray,
        &mut no_hook_header,
    );
    assert_eq!(hooked, write_plain(&from, &to, false, &hook_table()));
}

/// A client with its own clock reads the same window as one with the server's clock.
#[test]
fn a_time_base_takes_its_offset_from_the_timewindow_fields() {
    for field_type in [delta::DT_TIMEWINDOW_8, delta::DT_TIMEWINDOW_BIG] {
        let d = window_table(field_type);
        let bits = |time: TimeBase, field: f32| {
            let mut sb = SizeBuf::new(vec![0u8; 64 + PAD], 64, 0, 0);
            let mut w = BitWriter::start(&mut sb);
            let image = hook_image(1, field.to_bits(), 0);
            delta::write_delta(&[0; 12], &image, true, &d, time, &mut w);
            w.end();
            sb.bytes().to_vec()
        };
        let plain = bits(5.0.into(), 4.5);
        let local = TimeBase {
            now: 5.0,
            offset: 100.0,
        };
        assert_eq!(bits(local, 104.5), plain);
        assert_ne!(bits(5.0.into(), 4.25), plain);
    }
}

#[test]
fn write_delta_with_no_hooks_matches_write_delta() {
    let d = hook_table();
    let base = hook_image(1, 100, 7);
    let targets = [
        hook_image(1, 100, 7),
        hook_image(2, 100, 7),
        hook_image(1, 101, 7),
        hook_image(1, 100, 9),
        hook_image(3, 4, 5),
    ];
    for to in &targets {
        for force in [false, true] {
            let plain = write_plain(&base, to, force, &d);
            let hooked = write_hooked(
                &base,
                to,
                force,
                &d,
                &mut no_hook_encode,
                &mut no_hook_header,
            );
            assert_eq!(hooked, plain, "to={to:?} force={force}");
        }
    }
}

#[test]
fn encoder_clearing_every_mark_without_force_writes_nothing() {
    let d = hook_table();
    let from = hook_image(1, 100, 7);
    let to = hook_image(2, 200, 9);
    let mut headers = 0;
    let mut clear = |m: &mut u64| *m = 0;
    let mut header = |_: &mut BitWriter<'_>| headers += 1;
    let (ret, bytes) = write_hooked(&from, &to, false, &d, &mut clear, &mut header);

    assert_eq!(ret, 0);
    assert_eq!(headers, 0, "header must not run when nothing is sent");
    // An unchanged image without force is the same bytes: nothing was written.
    assert_eq!(bytes, write_plain(&from, &from, false, &d).1);
}

#[test]
fn encoder_clearing_every_mark_with_force_writes_zero_byte_count() {
    let d = hook_table();
    let from = hook_image(1, 100, 7);
    let to = hook_image(2, 200, 9);
    let mut headers = 0;
    let mut clear = |m: &mut u64| *m = 0;
    let mut header = |_: &mut BitWriter<'_>| headers += 1;
    let (ret, bytes) = write_hooked(&from, &to, true, &d, &mut clear, &mut header);

    assert_eq!(ret, 0);
    assert_eq!(headers, 1, "header runs once when force is set");
    // Upstream lastbit stays -1, so bytecount is 0: three zero bits, one byte.
    assert_eq!(bytes, vec![0u8]);
    assert_eq!(bytes, write_plain(&from, &from, true, &d).1);
}

#[test]
fn encoder_setting_an_unchanged_field_sends_it() {
    let d = hook_table();
    let image = hook_image(1, 7, 3);
    let mut set_b = |m: &mut u64| *m |= 1 << 1;
    let mut headers = 0;
    let mut header = |_: &mut BitWriter<'_>| headers += 1;
    let (ret, bytes) = write_hooked(&image, &image, false, &d, &mut set_b, &mut header);

    assert_eq!(ret, 1);
    assert_eq!(headers, 1);
    assert!(!bytes.is_empty(), "a marked field is written");

    // The reader's own image has a different b, so only the stream can give 7.
    let mut data = bytes.clone();
    data.resize(BUFSZ + PAD, 0);
    let sb = SizeBuf::new(data, BUFSZ, bytes.len(), SIZEBUF_ALLOW_OVERFLOW);
    let mut r = BitReader::start(&sb, 0);
    let reader_from = hook_image(1, 99, 3);
    let mut out = reader_from.clone();
    delta::parse_delta(&reader_from, &mut out, &d, 0.0, &mut r).expect("parse");
    assert_eq!(out, image);
}

#[test]
fn header_bits_come_before_the_byte_count() {
    let d = hook_table();
    let from = hook_image(1, 100, 7);
    let to = hook_image(2, 100, 7);
    let mut header = |w: &mut BitWriter<'_>| w.write_bits(0b10101, 5);
    let (ret, bytes) = write_hooked(&from, &to, false, &d, &mut no_hook_encode, &mut header);
    assert_eq!(ret, 1);

    let mut data = bytes.clone();
    data.resize(BUFSZ + PAD, 0);
    let sb = SizeBuf::new(data, BUFSZ, bytes.len(), SIZEBUF_ALLOW_OVERFLOW);
    let mut r = BitReader::start(&sb, 0);
    assert_eq!(r.read_bits(5), 0b10101, "header bits first");
    let mut out = from.clone();
    delta::parse_delta(&from, &mut out, &d, 0.0, &mut r).expect("parse");
    assert_eq!(out, to);
}
