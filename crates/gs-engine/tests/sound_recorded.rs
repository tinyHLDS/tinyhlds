//! Differential test of SV_BuildSoundMsg against recorded messages of the
//! original function. The first line of the recording is the precache; each later line is one call: its
//! arguments, whether the original wrote a message (ok), and the bytes.

#[path = "../../gs-bsp/tests/common/mod.rs"]
mod common;

use gs_engine::sound::{build_sound_msg, Sound};
use serde_json::Value;

use common::{hex_bytes, vec3};

const COUNT: u32 = 2000;

#[test]
fn sound_message_bytes_match_the_original() {
    let text = recorded::recorded("sound");
    let mut lines = text.lines();
    let header: Value = serde_json::from_str(lines.next().expect("header")).expect("json");
    let names: Vec<String> = header["precache"]
        .as_array()
        .expect("precache")
        .iter()
        .map(|v| v.as_str().expect("name").to_owned())
        .collect();
    // Index 0 is the empty slot, as in the engine: name i is at i + 1.
    let lookup = |s: &str| -> u16 {
        names
            .iter()
            .position(|n| n.eq_ignore_ascii_case(s))
            .map_or(0, |i| (i + 1) as u16)
    };

    let (mut calls, mut refused, mut large, mut sentences) = (0, 0, 0, 0);
    for line in lines {
        let v: Value = serde_json::from_str(line).expect("json");
        let sample = v["sample"].as_str().expect("sample");
        let sound = Sound {
            ent: v["ent"].as_u64().expect("ent") as usize,
            channel: v["channel"].as_i64().expect("channel") as i32,
            sample,
            volume: v["volume"].as_i64().expect("volume") as i32,
            attenuation: v["attenuation"].as_f64().expect("attenuation") as f32,
            flags: v["flags"].as_u64().expect("flags") as u32,
            pitch: v["pitch"].as_i64().expect("pitch") as i32,
            origin: vec3(&v["origin"]),
        };
        let got = build_sound_msg(&sound, lookup);
        let want_ok = v["ok"].as_i64() == Some(1);
        assert_eq!(got.is_some(), want_ok, "vector {}: {line}", v["i"]);
        match got {
            Some(bytes) => {
                let want = hex_bytes(v["out"].as_str().expect("out"));
                assert_eq!(bytes, want, "vector {}: {line}", v["i"]);
                if lookup(sample) > 255 {
                    large += 1;
                }
            }
            None => refused += 1,
        }
        if sample.starts_with('!') || sample.starts_with('#') {
            sentences += 1;
        }
        calls += 1;
    }

    assert_eq!(calls, COUNT, "one line per vector");
    // The generator must reach each path, or the match above proves little.
    assert!(refused > 0, "no refused sound in {COUNT} vectors");
    assert!(large > 0, "no 16-bit sound index in {COUNT} vectors");
    assert!(sentences > 0, "no sentence in {COUNT} vectors");
}
