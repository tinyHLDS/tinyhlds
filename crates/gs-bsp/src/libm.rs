//! Float functions of the C library the server runs on: `sinf`, `sincosf`, `acosf` and `powf` of
//! the 32-bit glibc, bit for bit. The bones of a model turn by them. The standard library's own
//! round a few results another way, and may differ from one host to the next.
//!
//! All but the angle are those of the Arm Optimized Routines (MIT licence), which glibc has had
//! since 2.28. They count in double.

use std::f64::consts::{FRAC_PI_2, PI};

/// The cosine is `1 + C[0] x^2 + C[1] x^4 + ..`, the sine `x + S[0] x^3 + S[1] x^5 + ..`.
#[allow(clippy::excessive_precision)]
const C: [f64; 4] = [
    -0.49999999725108224,
    0.041666623324344516,
    -0.001388676379437604,
    2.4390450703564542e-5,
];
#[allow(clippy::excessive_precision)]
const S: [f64; 3] = [
    -0.16666654943701084,
    0.008332178146138854,
    -0.00019517298981385725,
];

/// 2/pi, 32 bits of it from each byte on.
const INV_PIO4: [u32; 24] = [
    0xa2, 0xa2f9, 0xa2f983, 0xa2f9836e, 0xf9836e4e, 0x836e4e44, 0x6e4e4415, 0x4e441529, 0x441529fc,
    0x1529fc27, 0x29fc2757, 0xfc2757d1, 0x2757d1f5, 0x57d1f534, 0xd1f534dd, 0xf534ddc0, 0x34ddc0db,
    0xddc0db62, 0xc0db6295, 0xdb629599, 0x6295993c, 0x95993c43, 0x993c4390, 0x3c439041,
];

/// The size below which the C reduces an angle with one multiplication.
const NEAR: f32 = 120.0;

/// `y` less its nearest multiple of pi/2, and the number of that multiple modulo 4. `y` is
/// finite and not below `NEAR` in size.
fn reduce_far(y: f32) -> (f64, i32) {
    let bits = y.to_bits();
    let arr = &INV_PIO4[(bits >> 26 & 15) as usize..];
    let m = (bits & 0xff_ffff | 0x80_0000) << (bits >> 23 & 7);
    let high = u64::from(m.wrapping_mul(arr[0])) << 32;
    let mid = u64::from(m) * u64::from(arr[4]);
    let low = u64::from(m) * u64::from(arr[8]);
    let turn = (low >> 32 | high).wrapping_add(mid);
    let n = turn.wrapping_add(1 << 61) >> 62;
    let rest = turn.wrapping_sub(n << 62) as i64;
    // pi * 2^-63. The C reduces the size of `y`, then puts the sign back.
    let x = rest as f64 * 3.4061215800865545e-19;
    if bits >> 31 == 1 {
        (-x, -(n as i32))
    } else {
        (x, n as i32)
    }
}

/// `reduce_far` for a `y` below `NEAR` in size.
#[inline(always)]
fn reduce_near(y: f32) -> (f64, i32) {
    /// Added to a small double, it leaves the nearest integer in the low bits.
    const TO_INT: f64 = 6_755_399_441_055_744.0;
    let x = f64::from(y);
    // 2/pi * 2^24.
    let r = x * 10680707.430881744;
    let n = ((r + TO_INT).to_bits() as i32).wrapping_add(0x80_0000) >> 24;
    (x - f64::from(n) * FRAC_PI_2, n)
}

/// The sine of `x`, at most pi/4 in size, in the C's order.
#[inline(always)]
fn sin_poly(x: f64) -> f32 {
    let x2 = x * x;
    let x3 = x * x2;
    let s = x + x3 * S[0];
    (s + x3 * x2 * (S[1] + x2 * S[2])) as f32
}

/// The cosine of `x`, at most pi/4 in size, in the C's order.
#[inline(always)]
fn cos_poly(x: f64) -> f32 {
    let x2 = x * x;
    let x4 = x2 * x2;
    let c = (1.0 + x2 * C[0]) + x4 * C[1];
    (c + x4 * x2 * (C[2] + x2 * C[3])) as f32
}

/// The sine and the cosine of `x` and `n` quarter turns. No branch, so that the compiler can
/// take several angles at once.
#[inline(always)]
fn turned(x: f64, n: i32) -> (f32, f32) {
    let (s, c) = (sin_poly(x), cos_poly(x));
    let (sine, cosine) = if n & 1 == 0 { (s, c) } else { (c, s) };
    let sign = |quarters: i32| (quarters as u32 & 2) << 30;
    (
        f32::from_bits(sine.to_bits() ^ sign(n)),
        f32::from_bits(cosine.to_bits() ^ sign(n.wrapping_add(1))),
    )
}

/// `sincosf`: the sine and the cosine of `y` radians.
///
/// The C has shorter ways for a small angle, which give the same floats, but for -0.
pub fn sincosf(y: f32) -> (f32, f32) {
    if y == 0.0 {
        return (y, 1.0);
    }
    if !y.is_finite() {
        return (f32::NAN, f32::NAN);
    }
    let (x, n) = if y.abs() < NEAR {
        reduce_near(y)
    } else {
        reduce_far(y)
    };
    turned(x, n)
}

/// `sincosf` of three angles at once: the sines, then the cosines.
#[inline]
pub fn sincosf3(y: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let (mut sines, mut cosines) = ([0.0; 3], [0.0; 3]);
    if y.iter().all(|y| y.abs() < NEAR) {
        for i in 0..3 {
            let (x, n) = reduce_near(y[i]);
            let (s, c) = turned(x, n);
            sines[i] = if y[i] == 0.0 { y[i] } else { s };
            cosines[i] = c;
        }
    } else {
        for i in 0..3 {
            (sines[i], cosines[i]) = sincosf(y[i]);
        }
    }
    (sines, cosines)
}

/// `sinf`: the sine of `y` radians.
pub fn sinf(y: f32) -> f32 {
    if y.abs() < NEAR && y != 0.0 {
        let (x, n) = reduce_near(y);
        let size = if n & 1 == 0 { sin_poly(x) } else { cos_poly(x) };
        if n & 2 == 0 {
            size
        } else {
            -size
        }
    } else {
        sincosf(y).0
    }
}

/// `acosf`: the angle in radians whose cosine is `x`, rounded once.
///
/// The angle comes from the quotient of two polynomials (`e_acos.c` of FreeBSD's msun, by Sun
/// Microsystems), within two units of a double.
pub fn acosf(x: f32) -> f32 {
    /// The floats whose angle is within two units of a double from the middle of two floats,
    /// where a double is not enough.
    const CLOSE: [(u32, u32); 5] = [
        (0x3288_85a3, 0x3fc9_0fdb),
        (0x3982_6222, 0x3fc9_07b5),
        (0x3c8a_2f9b, 0x3fc6_e716),
        (0xba9d_5f75, 0x3fc9_3733),
        (0xbc40_6ccd, 0x3fca_90b6),
    ];
    // Each of them is near 0.
    if x.abs() < 0.03125 {
        if let Some(&(_, angle)) = CLOSE.iter().find(|(from, _)| *from == x.to_bits()) {
            return f32::from_bits(angle);
        }
    }
    let x = f64::from(x);
    let size = x.abs();
    if size < 0.5 {
        return (FRAC_PI_2 - (x + x * asin_rest(x * x))) as f32;
    }
    // The half angle, from its sine. Above 1 this is the root of a negative: NaN.
    let z = (1.0 - size) * 0.5;
    let s = z.sqrt();
    let angle = 2.0 * (s + s * asin_rest(z));
    (if x < 0.0 { PI - angle } else { angle }) as f32
}

/// `powf`: `x` to the power `y`, rounded once.
pub fn powf(x: f32, y: f32) -> f32 {
    /// `1 / c` and `log2(c)` for a `c` near the middle of each sixteenth of an octave.
    #[allow(clippy::excessive_precision)]
    const LOG2: [(f64, f64); 16] = [
        (1.398907162146528, -0.48430022186289673),
        (1.3403141896637998, -0.42257122959194704),
        (1.286432210124115, -0.3633754347673556),
        (1.2367150214269895, -0.30651309567405577),
        (1.1906977166711752, -0.25180720160537634),
        (1.1479821020556429, -0.19910014943794563),
        (1.1082251448272158, -0.14825100623281615),
        (1.0711297413057381, -0.09913323807318392),
        (1.036437278977283, -0.051632812977629436),
        (1.0, 0.0),
        (0.9492859795739057, 0.07508531937943004),
        (0.8951049428609004, 0.15987125980713107),
        (0.8476821620351103, 0.2384046664317681),
        (0.8050314851692001, 0.31288288605863257),
        (0.7664671008843108, 0.38370422656453185),
        (0.731428603316328, 0.451211048935815),
    ];
    let bits = x.to_bits();
    // A normal positive base. The standard library knows the others, which have no rounding.
    if !(0x0080_0000..0x7f80_0000).contains(&bits) || !y.is_finite() {
        return x.powf(y);
    }
    let from = bits.wrapping_sub(0x3f33_0000);
    let (inverse, log) = LOG2[(from >> 19 & 15) as usize];
    let octave = from & 0xff80_0000;
    let r = f64::from(f32::from_bits(bits.wrapping_sub(octave))) * inverse - 1.0;
    let r2 = r * r;
    let high = 0.288457581109214 * r + -0.36092606229713164;
    let low = 0.480898481472577 * r + -0.7213474675006291;
    let first = 1.4426950408774342 * r + (log + f64::from(octave as i32 >> 23));
    let power = f64::from(y) * (high * (r2 * r2) + (low * r2 + first));
    if power.abs() >= 126.0 {
        return x.powf(y);
    }

    // 2 to the power, from its 32nds and the rest. The sum leaves the number of 32nds in the
    // low bits.
    const SHIFT: f64 = 211_106_232_532_992.0;
    let sum = power + SHIFT;
    let r = power - (sum - SHIFT);
    let count = sum.to_bits() as i32;
    let scale = 2f64.powi(count >> 5) * EXP2[(count & 31) as usize];
    let high = 0.05550361559341535 * r + 0.2402284522445722;
    let low = 0.6931471806916203 * r + 1.0;
    ((high * (r * r) + low) * scale) as f32
}

/// 2 to each 32nd part of 1.
#[allow(clippy::excessive_precision, clippy::approx_constant)]
const EXP2: [f64; 32] = [
    1.0,
    1.0218971486541166,
    1.0442737824274138,
    1.0671404006768237,
    1.0905077326652577,
    1.1143867425958924,
    1.1387886347566916,
    1.1637248587775775,
    1.189207115002721,
    1.215247359980469,
    1.241857812073484,
    1.2690509571917332,
    1.2968395546510096,
    1.3252366431597413,
    1.3542555469368927,
    1.383909881963832,
    1.4142135623730951,
    1.4451808069770467,
    1.4768261459394993,
    1.5091644275934228,
    1.5422108254079407,
    1.5759808451078865,
    1.6104903319492543,
    1.645755478153965,
    1.681792830507429,
    1.718619298122478,
    1.7562521603732995,
    1.7947090750031072,
    1.8340080864093424,
    1.8741676341103,
    1.9152065613971474,
    1.9571441241754002,
];

/// `asin(x) / x - 1` for `z`, the square of an `x` of at most 0.5.
#[allow(clippy::excessive_precision)]
#[inline(always)]
fn asin_rest(z: f64) -> f64 {
    let p = 1.66666666666666657415e-01
        + z * (-3.25565818622400915405e-01
            + z * (2.01212532134862925881e-01
                + z * (-4.00555345006794114027e-02
                    + z * (7.91534994289814532176e-04 + z * 3.47933107596021167570e-05))));
    let q = 1.0
        + z * (-2.40339491173441421878e+00
            + z * (2.02094576023350569471e+00
                + z * (-6.88283971605453293030e-01 + z * 7.70381505559019352791e-02)));
    z * p / q
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Results of the 32-bit glibc 2.43: the sine, the cosine and the angle of each float. The
    /// sines are from each range of the argument, the angles from the table above.
    #[test]
    fn results_are_those_of_the_c_library() {
        let nan = f32::NAN.to_bits();
        let golden = [
            (0x3288_85a3, 0x3288_85a3, 0x3f80_0000, 0x3fc9_0fdb),
            (0x3982_6222, 0x3982_6222, 0x3f7f_ffff, 0x3fc9_07b5),
            (0x3c8a_2f9b, 0x3c8a_2dee, 0x3f7f_f6ad, 0x3fc6_e716),
            (0xba9d_5f75, 0xba9d_5f73, 0x3f7f_fff4, 0x3fc9_3733),
            (0xbc40_6ccd, 0xbc40_6bab, 0x3f7f_fb7b, 0x3fca_90b6),
            (0x3f00_0000, 0x3ef5_7744, 0x3f60_a940, 0x3f86_0a92),
            (0x3f7f_ffff, 0x3f57_6aa4, 0x3f0a_5141, 0x39b5_04f3),
            (0xbf80_0000, 0xbf57_6aa4, 0x3f0a_5140, 0x4049_0fdb),
            (0x42f0_0000, 0x3f14_a2ef, 0x3f50_6e2a, nan),
            (0xc049_0fdb, 0x33bb_bd2e, 0xbf80_0000, nan),
            (0x7f7f_ffff, 0xbf05_99b3, 0x3f5a_5f96, nan),
            (0xff7f_ffff, 0x3f05_99b3, 0x3f5a_5f96, nan),
        ];
        for (x, sine, cosine, angle) in golden {
            let y = f32::from_bits(x);
            let (s, c) = sincosf(y);
            let got = [sinf(y), s, c].map(f32::to_bits);
            assert_eq!(got, [sine, sine, cosine], "{x:#x}");
            let three = sincosf3([y, 1.0, y]);
            let of_one = sincosf(1.0);
            let want = ([s, of_one.0, s], [c, of_one.1, c]);
            assert_eq!(three, want, "{x:#x}");
            let a = acosf(y);
            assert!(a.to_bits() == angle || a.is_nan() && angle == nan, "{x:#x}");
        }
    }

    /// Results of the 32-bit glibc 2.43: a base, a power, and the base to that power.
    #[test]
    fn powers_are_those_of_the_c_library() {
        for [x, y, want] in [
            [0x3ef2_d213, 0x3f28_cdcd, 0x3f1c_889f],
            [0x3f5c_7328, 0x3dea_c9e2, 0x3f7b_a64a],
            [0x1261_0f40, 0x3c98_cd5f, 0x3e9f_8aea],
            [0x3d07_3e81, 0x4018_b11f, 0x3999_52c9],
            [0x3f7c_bcf1, 0x4036_9bda, 0x3f76_cd64],
            [0x6eef_571b, 0x411d_61fa, 0x7f80_0000],
            [0x0b39_0505, 0x403a_be59, 0x0000_0000],
        ] {
            let got = powf(f32::from_bits(x), f32::from_bits(y));
            assert_eq!(got.to_bits(), want, "{x:#x} {y:#x}");
        }
    }
}
