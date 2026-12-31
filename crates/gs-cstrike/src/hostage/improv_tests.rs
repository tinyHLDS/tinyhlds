//! Tests of the improved hostage's movement math, as used to set its move direction.

use super::improv::{
    debug_beam_start, direction, direction_2d, seam_points, step_point, step_trace_points,
    touch_ahead,
};

/// NormalizeInPlace: a 3D direction keeps its length and unit vector.
#[test]
fn direction_keeps_length_and_normalizes_each_axis() {
    let (unit, length) = direction([3.0, 4.0, 12.0]);

    assert_eq!(length, 13.0);
    assert_eq!(unit, [3.0 / 13.0, 4.0 / 13.0, 12.0 / 13.0]);
}

/// NormalizeInPlace: a zero 3D vector has the engine's upward fallback.
#[test]
fn zero_direction_uses_upward_fallback() {
    assert_eq!(direction([0.0; 3]), ([0.0, 0.0, 1.0], 0.0));
}

/// NormalizeInPlace of Vector2D: ground movement uses a unit 2D direction.
#[test]
fn flat_direction_keeps_length_and_normalizes() {
    let (unit, length) = direction_2d([3.0, 4.0]);

    assert_eq!(length, 5.0);
    assert_eq!(unit, [1.0 / 5.0 * 3.0, 1.0 / 5.0 * 4.0]);
}

/// NormalizeInPlace of Vector2D: a zero ground vector defaults to +X.
#[test]
fn zero_flat_direction_uses_positive_x_fallback() {
    assert_eq!(direction_2d([0.0; 2]), ([1.0, 0.0], 0.0));
}

/// The pinned x87 OnTouch has different stores at 0x28f, 0x31c, 0x405, 0x5ef and 0x6c3.
/// Each chosen input changes a bit if the adjacent expression is rounded at the other point.
#[test]
fn touch_world_rounds_at_the_pinned_instruction_stores() {
    let ahead = touch_ahead(
        [
            f32::from_bits(0x3f30_5810),
            f32::from_bits(0x3f04_1299),
            0.0,
        ],
        [
            f32::from_bits(0xbe22_ab5e),
            f32::from_bits(0xbef6_de87),
            0.0,
        ],
    );
    assert_eq!(
        ahead[2].to_bits(),
        0xc0f0_2ca9,
        "0x28f pos uses the unrounded cross product"
    );

    let (start, end) = step_trace_points(
        [0.0, 0.0, f32::from_bits(0x4084_786e)],
        [0.0, 0.0, f32::from_bits(0xc1c0_21dd)],
        13.0,
    );
    assert_eq!(
        start[2].to_bits(),
        0x4189_1e1c,
        "0x2f9 stores the trace start"
    );
    assert_eq!(
        end[2].to_bits(),
        0xc0dc_0f06,
        "0x31c rounds the unrounded end z once"
    );

    let step = step_point(
        [f32::from_bits(0x456c_03c3), 0.0, 0.0],
        [f32::from_bits(0xbf41_da49), 0.0, 0.0],
        21.0,
        0.0,
    );
    assert_eq!(
        step[0].to_bits(),
        0x456b_0555,
        "0x405 has no rounded product temporary"
    );

    let (from, to) = seam_points(
        [0.0, 0.0, f32::from_bits(0x4651_afd2)],
        [0.0, 0.0, f32::from_bits(0x3ef1_a21e)],
        50.0,
    );
    assert_eq!(
        from[2].to_bits(),
        0x4652_0e35,
        "0x5ef stores the seam start"
    );
    assert_eq!(
        to[2].to_bits(),
        0x4557_48d5,
        "0x6c3 rounds the unrounded seam end once"
    );

    let beam = debug_beam_start(
        [f32::from_bits(0xc5e9_68c7), 0.0, 0.0],
        [f32::from_bits(0x3f53_5948), 0.0, 0.0],
    );
    assert_eq!(
        beam[0].to_bits(),
        0xc5e8_1e8c,
        "0x540 adds the rounded normal product"
    );
}
