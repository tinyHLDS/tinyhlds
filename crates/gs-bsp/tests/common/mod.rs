//! Helpers shared by the tests against recorded results.
#![allow(dead_code)]

use serde_json::Value;

pub fn vec3(v: &Value) -> [f32; 3] {
    let a = v.as_array().expect("vec3 array");
    // Nine digits name one f32, so the way over f64 loses nothing.
    [0, 1, 2].map(|i| a[i].as_f64().expect("number") as f32)
}

pub fn flag(v: &Value) -> bool {
    v.as_i64().expect("flag") != 0
}

pub fn hex_bytes(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex"))
        .collect()
}
