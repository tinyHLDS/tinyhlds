//! The vector and angle functions of the engine, bit for bit.
//!
//! The published Linux build runs the SSE versions, so here every step is rounded to a float and
//! the order of the sums is theirs. A few functions run on the x87 unit, which rounds only what it
//! stores: f64 stands for a value that is not stored. The tests compare them with
//! recorded results.
//!
//! The game library has its own copies of some of them, which round differently: movement and bones
//! use those.

pub type Vec3 = [f32; 3];
/// Three rows of a rotation and an offset, as `float[3][4]`.
pub type Matrix = [[f32; 4]; 3];

pub fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `start + scale * dir`.
pub fn vector_ma(start: Vec3, scale: f32, dir: Vec3) -> Vec3 {
    std::array::from_fn(|i| scale * dir[i] + start[i])
}

pub fn length(v: Vec3) -> f32 {
    dot(v, v).sqrt()
}

pub fn length_2d(v: Vec3) -> f32 {
    (v[0] * v[0] + v[1] * v[1]).sqrt()
}

pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - b[1] * a[2],
        a[2] * b[0] - b[2] * a[0],
        a[0] * b[1] - b[0] * a[1],
    ]
}

/// Scales `v` to length 1 and returns its old length. A zero vector stays as it is.
pub fn vector_normalize(v: &mut Vec3) -> f32 {
    let length = length(*v);
    if length != 0.0 {
        let scale = 1.0 / f64::from(length);
        *v = v.map(|c| (f64::from(c) * scale) as f32);
    }
    length
}

/// The pitch and the yaw, 0 to 360, of a direction.
pub fn vector_angles(forward: Vec3) -> Vec3 {
    if forward[0] == 0.0 && forward[1] == 0.0 {
        return [if forward[2] > 0.0 { 90.0 } else { 270.0 }, 0.0, 0.0];
    }
    let degrees = |y: f32, x: f32| {
        let angle = (f64::from(y).atan2(f64::from(x)) * 180.0 / std::f64::consts::PI) as f32;
        if angle < 0.0 {
            angle + 360.0
        } else {
            angle
        }
    };
    [
        degrees(forward[2], length_2d(forward)),
        degrees(forward[1], forward[0]),
        0.0,
    ]
}

pub fn vector_transform(v: Vec3, m: &Matrix) -> Vec3 {
    m.map(|row| dot(v, [row[0], row[1], row[2]]) + row[3])
}

pub fn concat_transforms(a: &Matrix, b: &Matrix) -> Matrix {
    a.map(|row| {
        let mut out: [f32; 4] =
            std::array::from_fn(|k| row[0] * b[0][k] + (row[1] * b[1][k] + row[2] * b[2][k]));
        out[3] += row[3];
        out
    })
}

/// The forward, right and up directions of an angle.
pub fn angle_vectors(angles: Vec3) -> [Vec3; 3] {
    let [(sp, cp), (sy, cy), (sr, cr)] = sin_cos_degrees(angles);
    [
        [cp * cy, cp * sy, -sp],
        [
            -(sr * (cy * sp) + -cr * sy),
            -(sr * (sy * sp) + cy * cr),
            -(sr * cp),
        ],
        [sp * (cy * cr) + sr * sy, sy * (sp * cr) + -sr * cy, cp * cr],
    ]
}

pub fn angle_vectors_transpose(angles: Vec3) -> [Vec3; 3] {
    let [(sp, cp), (sy, cy), (sr, cr)] = sin_cos_degrees(angles);
    [
        [cp * cy, sr * (sp * cy) + -sy * cr, cr * (sp * cy) + sy * sr],
        [cp * sy, sr * (sy * sp) + cr * cy, cr * (sy * sp) + -cy * sr],
        [-sp, sr * cp, cp * cr],
    ]
}

pub fn angle_matrix(angles: Vec3) -> Matrix {
    let [(sp, cp), (sy, cy), (sr, cr)] = sin_cos_degrees(angles);
    [
        [
            cp * cy,
            sp * (sr * cy) + -sy * cr,
            sp * (cr * cy) + sy * sr,
            0.0,
        ],
        [
            sy * cp,
            sp * (sr * sy) + cy * cr,
            sp * (cr * sy) + -cy * sr,
            0.0,
        ],
        [-sp, sr * cp, cr * cp, 0.0],
    ]
}

fn sin_cos_degrees(angles: Vec3) -> [(f32, f32); 3] {
    const DEG2RAD: f32 = std::f32::consts::PI / 180.0;
    angles.map(|a| sin_cos(a * DEG2RAD))
}

/// The sine and the cosine by the engine's polynomials, which no libm returns.
fn sin_cos(x: f32) -> (f32, f32) {
    const FOUR_OVER_PI: f32 = 1.273_239_5;
    const MINUS_DP: [f32; 3] = [-0.785_156_25, -2.418_756_5e-4, -3.774_895e-8];
    const SIN: [f32; 3] = [-1.951_529_6e-4, 8.332_161e-3, -1.666_665_5e-1];
    const COS: [f32; 3] = [2.443_315_7e-5, -1.388_731_6e-3, 4.166_664_6e-2];

    let sign = |negative: bool, v: f32| if negative { -v } else { v };
    let scaled = x.abs() * FOUR_OVER_PI;
    // cvttps2dq: what does not fit becomes the smallest integer.
    let octant = if scaled < 2_147_483_648.0 {
        scaled as i32
    } else {
        i32::MIN
    };
    let octant = octant.wrapping_add(1) & !1;
    let n = octant as f32;
    let r = x.abs() + n * MINUS_DP[0] + n * MINUS_DP[1] + n * MINUS_DP[2];
    let z = r * r;
    let cos = ((COS[0] * z + COS[1]) * z + COS[2]) * z * z - z * 0.5 + 1.0;
    let sin = ((SIN[0] * z + SIN[1]) * z + SIN[2]) * z * r + r;
    let (s, c) = if octant & 2 == 0 {
        (sin, cos)
    } else {
        (cos, sin)
    };
    (
        sign(x.is_sign_negative() != (octant & 4 != 0), s),
        sign(octant.wrapping_sub(2) & 4 == 0, c),
    )
}

// The numbers have the digits of the original.
#[cfg(test)]
#[allow(clippy::excessive_precision)]
mod tests {
    use super::*;

    const V1: Vec3 = [41.5, 7.32, -9.22];
    const V2: Vec3 = [-16.1, -0.09, 1.2];
    /// Two angles, and the forward, right and up directions of each.
    const VECTORS: [(Vec3, [Vec3; 3]); 2] = [
        (
            [21.0, 65.0, 162.0],
            [
                [0.39455, 0.84611, -0.35837],
                [-0.90875, 0.30156, -0.28849],
                [0.13602, -0.43949, -0.88789],
            ],
        ),
        (
            [106.0, 142.0, 62.0],
            [
                [0.21721, -0.16970, -0.96126],
                [0.95785, -0.15259, 0.24337],
                [0.18798, 0.97361, -0.12940],
            ],
        ),
    ];
    /// The same two angles, and the rows of their matrix.
    const TRANSPOSED: [(Vec3, [Vec3; 3]); 2] = [
        (
            [21.0, 65.0, 162.0],
            [
                [0.39455, 0.90875, 0.13602],
                [0.84611, -0.30157, -0.43949],
                [-0.35837, 0.28849, -0.88789],
            ],
        ),
        (
            [106.0, 142.0, 62.0],
            [
                [0.21721, -0.95785, 0.18798],
                [-0.16970, 0.15259, 0.97361],
                [-0.96126, -0.24337, -0.12940],
            ],
        ),
    ];

    /// DOUBLES_EQUAL of the original for each number.
    #[track_caller]
    fn close(expected: &[f32], got: &[f32], limit: f64) {
        assert_eq!(expected.len(), got.len());
        for (&e, &g) in expected.iter().zip(got) {
            let apart = (f64::from(e) - f64::from(g)).abs();
            assert!(apart <= limit, "{expected:?} {got:?}");
        }
    }

    // Test: MathLib.AngleVectorsTest, MathLib.AngleVectorsTransposeTest, MathLib.AngleMatrixTest
    #[test]
    fn directions_and_the_matrix_of_an_angle() {
        for (angles, expected) in VECTORS {
            close(
                expected.as_flattened(),
                angle_vectors(angles).as_flattened(),
                0.00001,
            );
        }
        for (angles, expected) in TRANSPOSED {
            let got = angle_vectors_transpose(angles);
            close(expected.as_flattened(), got.as_flattened(), 0.00001);
            let rows = expected.map(|[x, y, z]| [x, y, z, 0.0]);
            let got = angle_matrix(angles);
            close(rows.as_flattened(), got.as_flattened(), 0.00001);
        }
    }

    // Test: MathLib.DotProductTest, MathLib.CrossProductTest
    #[test]
    fn products_of_two_vectors() {
        for (a, b, dotted, crossed) in [
            (
                V1,
                [13.3, -0.5, 8.09],
                473.70020,
                [54.60880, -458.36102, -118.10600],
            ),
            (
                V2,
                [8.2, 1.2, -6.66],
                -140.12000,
                [-0.84060, -97.38600, -18.58200],
            ),
        ] {
            close(&[dotted], &[dot(a, b)], 0.0001);
            close(&crossed, &cross(a, b), 0.00001);
        }
    }

    // Test: MathLib.LengthTest, MathLib.Length2DTest, MathLib.VectorNormalizeTest
    #[test]
    fn lengths_and_the_vector_of_length_one() {
        for (v, long, flat, one) in [
            (V1, 43.13746, 42.14063, [0.96204, 0.16969, -0.21374]),
            (V2, 16.14491, 16.10025, [-0.99722, -0.00557, 0.07433]),
        ] {
            close(&[long], &[length(v)], 0.00001);
            close(&[flat], &[length_2d(v)], 0.00001);
            let mut scaled = v;
            close(&[long], &[vector_normalize(&mut scaled)], 0.00001);
            close(&one, &scaled, 0.00001);
        }
    }

    // Test: MathLib.VectorAnglesTest
    #[test]
    fn the_angles_of_a_direction() {
        for (forward, angles) in [
            ([0.96204, 0.16969, -0.21374], [347.65839, 10.00326, 0.0]),
            ([-0.99722, -0.00557, 0.07433], [4.26272, 180.32002, 0.0]),
        ] {
            close(&angles, &vector_angles(forward), 0.00001);
        }
    }

    /// VectorCompare is `==` on arrays here. Vectors of four numbers go in, and only the
    /// first three count.
    // Test: MathLib.VectorCompareTest
    #[test]
    fn vectors_are_equal_only_to_the_last_bit() {
        let first: [f32; 4] = [41.5, 7.32, -9.22, -16.1];
        for (a, b, same) in [
            (first, [41.5, 7.32, -9.22, -16.1009], true),
            (first, [41.5, 7.32, -9.220002, -16.1], false),
            (first, [41.49, 7.32, -9.22, -16.1], false),
            ([41.5, 7.32001, -9.22, -16.1], first, false),
        ] {
            let vec3 = |[x, y, z, _]: [f32; 4]| -> Vec3 { [x, y, z] };
            assert_eq!(vec3(a) == vec3(b), same, "{a:?} {b:?}");
        }
    }

    // Test: MathLib.VectorMATest
    #[test]
    fn a_step_along_a_direction() {
        for (a, dir, scale, expected) in [
            (V1, V2, 42.14063, [-636.964111, 3.527344, 41.348755]),
            (
                [0.96204, 0.16969, -0.21374],
                [347.65839, 10.00326, 0.0],
                16.10025,
                [5598.349121, 161.224670, -0.213740],
            ),
        ] {
            close(&expected, &vector_ma(a, scale, dir), 0.00001);
        }
    }

    // Test: MathLib.R_ConcatTransformsTest
    #[test]
    fn one_matrix_after_another() {
        let a = [
            [0.41, 13.34, 41.69, 14.78],
            [34.67, 15.00, 7.24, 43.58],
            [19.62, 7.05, 32.81, 49.61],
        ];
        let b = [
            [44.64, 31.45, 18.27, 4.91],
            [29.95, 48.27, 23.91, 39.02],
            [19.42, 4.36, 46.04, 1.53],
        ];
        let expected: Matrix = [
            [1227.455200, 838.584717, 2245.857666, 601.105591],
            [2137.519531, 1845.987793, 1325.400513, 810.186890],
            [1724.154541, 1100.404175, 2037.595459, 471.234528],
        ];
        let got = concat_transforms(&a, &b);
        close(expected.as_flattened(), got.as_flattened(), 0.001);
    }

    /// The engine and the game library have the same sincos_ps. Here the engine's is
    /// `sin_cos`, and the bones of the game library use `libm::sincosf`: both must be exact.
    // Test: SseMathFun.SinCosPrecision
    #[test]
    fn sines_and_cosines_are_exact() {
        use std::f64::consts::PI;
        let mut angle = 0.0f64;
        while angle < 2.0 * PI {
            for (s, c) in [sin_cos(angle as f32), crate::libm::sincosf(angle as f32)] {
                let (s, c) = (f64::from(s), f64::from(c));
                assert!((angle.sin() - s).abs() <= 0.000001, "sin {angle} {s}");
                assert!((angle.cos() - c).abs() <= 0.000001, "cos {angle} {c}");
            }
            angle += PI / 10000.0;
        }
    }
}
