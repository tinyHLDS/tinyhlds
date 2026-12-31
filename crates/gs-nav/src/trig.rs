//! The quick sine and cosine of the bots. They are coarse, and the bots' moves depend on that.

use std::sync::LazyLock;

use crate::geom::normalize_angle_positive;

const COS_TABLE_SIZE: usize = 256;

static COS_TABLE: LazyLock<[f32; COS_TABLE_SIZE]> = LazyLock::new(|| {
    let last = (COS_TABLE_SIZE - 1) as f64;
    std::array::from_fn(|i| {
        let angle = (2.0 * std::f64::consts::PI * i as f64 / last) as f32;
        angle.cos()
    })
});

/// The cosine of an angle in degrees.
pub fn bot_cos(angle: f32) -> f32 {
    cosine(f64::from(angle))
}

/// The sine of an angle in degrees.
pub fn bot_sin(angle: f32) -> f32 {
    cosine(f64::from(angle) - 90.0)
}

fn cosine(angle: f64) -> f32 {
    const PER_DEGREE: f32 = (COS_TABLE_SIZE - 1) as f32 / 360.0;
    COS_TABLE[(normalize_angle_positive(angle) * f64::from(PER_DEGREE)) as usize]
}
