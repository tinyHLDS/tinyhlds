//! The 80-bit numbers of the x87 stack.
//!
//! The engine is a 32-bit build: an expression on floats stays on the x87 stack and is
//! rounded only when it is stored. `f64` gives the same stored float for most of them. It
//! does not when a double such as host_frametime is in the expression: at 100 frames per
//! second, `16 + 800 * 0.01` is above the halfway point between two floats in 80 bits and
//! exactly on it in 64. `F80` counts in the 64-bit mantissa of the x87 on every CPU.
//!
//! The exponent has no limit, so the numbers that overflow or lose bits only outside the
//! x87's range, which no product of a few floats and doubles reaches, are not modelled.

use std::cmp::Ordering;
use std::ops::{Add, Div, Mul, Neg, Sub};

/// One x87 register.
#[derive(Clone, Copy, Debug)]
pub struct F80(Value);

#[derive(Clone, Copy, Debug)]
enum Value {
    /// `mant * 2^exp`. The top bit of `mant` is set, except in a zero.
    Finite { neg: bool, exp: i32, mant: u64 },
    /// An infinity or a NaN, which f64 already handles as the x87 does.
    Other(f64),
}
use Value::{Finite, Other};

impl From<f64> for F80 {
    #[inline]
    fn from(x: f64) -> F80 {
        let bits = x.to_bits();
        let (neg, field) = (x.is_sign_negative(), (bits >> 52 & 0x7ff) as i32);
        let frac = bits & ((1 << 52) - 1);
        match field {
            1..=0x7fe => F80(Finite {
                neg,
                exp: field - 1075 - 11,
                mant: (frac | 1 << 52) << 11,
            }),
            0 => round(neg, u128::from(frac), -1074),
            _ => F80(Other(x)),
        }
    }
}

impl From<f32> for F80 {
    fn from(x: f32) -> F80 {
        F80::from(f64::from(x))
    }
}

impl From<i32> for F80 {
    fn from(x: i32) -> F80 {
        F80::from(f64::from(x))
    }
}

/// `mant * 2^exp` as a register: 64 bits of mantissa, the halfway case to even.
#[inline]
fn round(neg: bool, mant: u128, exp: i32) -> F80 {
    if mant == 0 {
        return F80(Finite {
            neg,
            exp: 0,
            mant: 0,
        });
    }
    let zeros = mant.leading_zeros();
    let top = mant << zeros;
    let (kept, rest) = ((top >> 64) as u64, top as u64);
    let half = 1 << 63;
    let up = rest > half || (rest == half && kept & 1 == 1);
    let exp = exp + 64 - zeros as i32;
    F80(match kept.overflowing_add(u64::from(up)) {
        // All ones rounded up: the next power of two.
        (_, true) => Finite {
            neg,
            exp: exp + 1,
            mant: half,
        },
        (mant, false) => Finite { neg, exp, mant },
    })
}

/// The quotient of two mantissas with the top bit set: its 64 bits, the power of two they
/// count from, and twice the rest compared with `by`.
///
/// Two digits of 32 bits each, guessed from the quotient of two doubles, which is good to more
/// than 50 bits, and put right with whole numbers. A processor's own division of 128 bits takes
/// several times as long, and most have none.
#[inline]
fn divide(mant: u64, by: u64) -> (u64, i32, Ordering) {
    // So that the quotient is at least 2^63 and below 2^64.
    let exp = if mant >= by { -63 } else { -64 };
    let wide = u128::from(mant) << -exp;
    let share = 1.0 / by as f64;
    // `wide` less its last 32 bits, in units of 2^64: the first digit is one off at most, so
    // the rest is below 2^65 in size and the second digit a few off.
    let high = ((wide >> 64) as u64 as f64 * share * 4294967296.0) as u64;
    let rest = (wide >> 32) as i128 - (u128::from(high) * u128::from(by)) as i128;
    let low = ((rest >> 3) as i64 as f64 * share * (8.0 * 4294967296.0)) as i64;
    let mut quotient = (i128::from(high) << 32) + i128::from(low);
    let by = i128::from(by);
    let mut rest = (rest << 32) + i128::from(wide as u32) - i128::from(low) * by;
    while rest < 0 {
        rest += by;
        quotient -= 1;
    }
    while rest >= by {
        rest -= by;
        quotient += 1;
    }
    (quotient as u64, exp, (rest * 2).cmp(&by))
}

/// `mant / 2^shift` to the nearest integer, the halfway case to even.
fn round_shift(mant: u128, shift: u32) -> u128 {
    match shift {
        0 => mant,
        1..=127 => {
            let (kept, rest) = (mant >> shift, mant & ((1 << shift) - 1));
            let half = 1 << (shift - 1);
            kept + u128::from(rest > half || (rest == half && kept & 1 == 1))
        }
        _ => 0,
    }
}

impl F80 {
    /// The value stored in a double (FST m64) or a float (FST m32), as a double: `bits` of
    /// mantissa, the lowest of which is at least 2^`least`.
    fn narrow(self, bits: i32, least: i32) -> f64 {
        let (neg, exp, mant) = match self.0 {
            Finite { neg, exp, mant } => (neg, exp, mant),
            Other(x) => return x,
        };
        let shift = 64 - bits;
        if (least.max(-1022)..=1023).contains(&(exp + shift)) {
            let (kept, rest) = (mant >> shift, mant & ((1 << shift) - 1));
            let half = 1 << (shift - 1);
            let up = rest > half || (rest == half && kept & 1 == 1);
            let size = (kept + u64::from(up)) as i64 as f64;
            let power = f64::from_bits(((exp + shift + 1023) as u64) << 52);
            return if neg { -size * power } else { size * power };
        }
        let shift = shift.max(least - exp);
        let kept = round_shift(u128::from(mant), shift as u32) as f64;
        // In two steps, because 2^-1074 is not a normal double.
        let exp = (exp + shift).clamp(-1100, 1100);
        let size = kept * 2f64.powi(exp / 2) * 2f64.powi(exp - exp / 2);
        if neg {
            -size
        } else {
            size
        }
    }

    /// A double that meets an infinity, a NaN or a division by zero as the register does.
    fn stand_in(self) -> f64 {
        match self.0 {
            Finite { neg, mant, .. } => {
                let size = if mant == 0 { 0.0 } else { 1.0 };
                if neg {
                    -size
                } else {
                    size
                }
            }
            Other(x) => x,
        }
    }

    /// The square root (FSQRT).
    pub fn sqrt(self) -> F80 {
        let Finite {
            neg: false,
            exp,
            mant: mant @ 1..,
        } = self.0
        else {
            return F80::from(self.stand_in().sqrt());
        };
        // An even power of two, and a root of 64 bits.
        let odd = exp & 1;
        let wide = u128::from(mant) << (63 + (odd ^ 1));
        let root = wide.isqrt();
        // The root is never halfway; a one behind it tells the side of the half.
        let above = u128::from(wide - root * root > root);
        round(
            false,
            root << 2 | above << 1 | u128::from(root * root != wide),
            (exp - 63 - (odd ^ 1)) / 2 - 2,
        )
    }

    /// The register stored in a float.
    pub fn to_f32(self) -> f32 {
        self.narrow(24, -149) as f32
    }

    /// The register stored in a double.
    pub fn to_f64(self) -> f64 {
        self.narrow(53, -1074)
    }

    /// The whole part (FISTTP m64). A value that does not fit gives `i64::MIN`.
    pub fn to_i64(self) -> i64 {
        let size = match self.0 {
            Finite { exp, mant, .. } if exp <= 0 => mant.checked_shr(-exp as u32).unwrap_or(0),
            _ => u64::MAX,
        };
        let neg = matches!(self.0, Finite { neg: true, .. });
        i64::try_from(size).map_or(i64::MIN, |size| if neg { -size } else { size })
    }
}

impl Neg for F80 {
    type Output = F80;
    fn neg(self) -> F80 {
        F80(match self.0 {
            Finite { neg, exp, mant } => Finite {
                neg: !neg,
                exp,
                mant,
            },
            Other(x) => Other(-x),
        })
    }
}

impl<T: Into<F80>> Add<T> for F80 {
    type Output = F80;
    fn add(self, other: T) -> F80 {
        let other = other.into();
        let (
            Finite {
                neg: an,
                exp: ae,
                mant: am,
            },
            Finite {
                neg: bn,
                exp: be,
                mant: bm,
            },
        ) = (self.0, other.0)
        else {
            return F80::from(self.stand_in() + other.stand_in());
        };
        if am == 0 && bm == 0 {
            return F80(Finite {
                neg: an && bn,
                exp: 0,
                mant: 0,
            });
        }
        if am == 0 || bm == 0 {
            return if am == 0 { other } else { self };
        }
        // `big` has the larger exponent, so the larger size unless the exponents are equal.
        let ((neg, exp, big), (small_neg, small_exp, small)) = if ae >= be {
            ((an, ae, am), (bn, be, bm))
        } else {
            ((bn, be, bm), (an, ae, am))
        };
        let big = u128::from(big) << 63;
        let wide = u128::from(small) << 63;
        // The bits of the smaller number that fall off leave a one at the end, which is
        // enough to tell the side of a halfway case.
        let gap = exp.abs_diff(small_exp);
        let small = if gap < 127 { wide >> gap } else { 0 };
        let lost = gap >= 127 || small << gap != wide;
        let small = small | u128::from(lost);
        if neg == small_neg {
            round(neg, big + small, exp - 63)
        } else if big == small {
            F80::from(0.0)
        } else if big > small {
            round(neg, big - small, exp - 63)
        } else {
            round(small_neg, small - big, exp - 63)
        }
    }
}

impl<T: Into<F80>> Sub<T> for F80 {
    type Output = F80;
    fn sub(self, other: T) -> F80 {
        self + -other.into()
    }
}

impl<T: Into<F80>> Mul<T> for F80 {
    type Output = F80;
    fn mul(self, other: T) -> F80 {
        let other = other.into();
        match (self.0, other.0) {
            (
                Finite {
                    neg: an,
                    exp: ae,
                    mant: am,
                },
                Finite {
                    neg: bn,
                    exp: be,
                    mant: bm,
                },
            ) => round(an != bn, u128::from(am) * u128::from(bm), ae + be),
            _ => F80::from(self.stand_in() * other.stand_in()),
        }
    }
}

impl<T: Into<F80>> Div<T> for F80 {
    type Output = F80;
    fn div(self, other: T) -> F80 {
        let other = other.into();
        match (self.0, other.0) {
            (
                Finite {
                    neg: an,
                    exp: ae,
                    mant: am,
                },
                Finite {
                    neg: bn,
                    exp: be,
                    mant: bm,
                },
            ) if bm != 0 => {
                let neg = an != bn;
                if am == 0 {
                    return round(neg, 0, 0);
                }
                let (quotient, exp, rest) = divide(am, bm);
                // Two more bits: whether the rest is half or more, and whether it is neither
                // nothing nor the half.
                let below = match rest {
                    Ordering::Less => 1,
                    Ordering::Equal => 2,
                    Ordering::Greater => 3,
                };
                round(neg, u128::from(quotient) << 2 | below, ae - be + exp - 2)
            }
            _ => F80::from(self.stand_in() / other.stand_in()),
        }
    }
}

impl<T: Copy + Into<F80>> PartialEq<T> for F80 {
    fn eq(&self, other: &T) -> bool {
        self.partial_cmp(other) == Some(Ordering::Equal)
    }
}

impl<T: Copy + Into<F80>> PartialOrd<T> for F80 {
    fn partial_cmp(&self, other: &T) -> Option<Ordering> {
        let other = (*other).into();
        match (self.0, other.0) {
            (
                Finite {
                    neg: an,
                    exp: ae,
                    mant: am,
                },
                Finite {
                    neg: bn,
                    exp: be,
                    mant: bm,
                },
            ) => {
                // The top bit of a mantissa is set, so the larger exponent is the larger size.
                let side = |neg: bool, mant: u64| match mant {
                    0 => 0,
                    _ if neg => -1,
                    _ => 1,
                };
                let (a, b) = (side(an, am), side(bn, bm));
                let size = (ae, am).cmp(&(be, bm));
                Some(a.cmp(&b).then(match a {
                    0 => Ordering::Equal,
                    1 => size,
                    _ => size.reverse(),
                }))
            }
            _ => self.stand_in().partial_cmp(&other.stand_in()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The case in the module's comment: the engine's velocity after one 10 ms frame.
    #[test]
    fn gravity_at_a_hundred_frames_rounds_away_from_the_halfway_point() {
        let velocity = f32::from_bits(0xc100_0001);
        let fall = F80::from(800.0f32) * 0.01f64;
        assert_eq!((F80::from(velocity) - fall).to_f32().to_bits(), 0xc180_0001);
        let in_f64 = f64::from(velocity) - 800.0 * 0.01;
        assert_eq!((in_f64 as f32).to_bits(), 0xc180_0000);
    }

    #[test]
    fn the_whole_part_is_cut_toward_zero() {
        let whole = |x: f64| F80::from(x).to_i64();
        assert_eq!([0.0, 0.99, -0.99].map(whole), [0, 0, 0]);
        assert_eq!([2.5, -2.5, 1e-300].map(whole), [2, -2, 0]);
        assert_eq!(whole(9.0e18), 9_000_000_000_000_000_000);
        assert_eq!(
            [1e19, 1e300, -1e300, f64::INFINITY, f64::NAN].map(whole),
            [i64::MIN; 5]
        );
        // A double would round this up to 1.
        let below_one = F80::from(1.0) - F80::from(2f64.powi(-64));
        assert_eq!(below_one.to_i64(), 0);
    }

    #[cfg(target_arch = "x86_64")]
    mod against_the_cpu {
        use super::*;
        use std::arch::asm;

        /// `(a op b) op c` on the CPU's own x87 stack, stored in a float and a double.
        macro_rules! fpu {
            ($name:ident, $first:literal, $second:literal) => {
                fn $name(a: f64, b: f64, c: f64) -> (f32, f64) {
                    let (mut f, mut d) = (0f32, 0f64);
                    // SAFETY: the block reads three doubles and writes the two results
                    // through valid pointers, and leaves the x87 stack empty.
                    unsafe {
                        asm!(
                            "fld qword ptr [{a}]",
                            concat!($first, " qword ptr [{b}]"),
                            concat!($second, " qword ptr [{c}]"),
                            "fst dword ptr [{f}]",
                            "fstp qword ptr [{d}]",
                            a = in(reg) &a, b = in(reg) &b, c = in(reg) &c,
                            f = in(reg) &mut f, d = in(reg) &mut d,
                            out("st(0)") _, out("st(1)") _, out("st(2)") _, out("st(3)") _,
                            out("st(4)") _, out("st(5)") _, out("st(6)") _, out("st(7)") _,
                        );
                    }
                    (f, d)
                }
            };
        }
        fpu!(mul_add, "fmul", "fadd");
        fpu!(add_sub, "fadd", "fsub");
        fpu!(sub_mul, "fsub", "fmul");
        fpu!(div_sub, "fdiv", "fsub");
        fpu!(mul_div, "fmul", "fdiv");

        /// `sqrt(a * b)` on the CPU's own x87 stack.
        fn root(a: f64, b: f64) -> (f32, f64) {
            let (mut f, mut d) = (0f32, 0f64);
            // SAFETY: as in `fpu!`.
            unsafe {
                asm!(
                    "fld qword ptr [{a}]",
                    "fmul qword ptr [{b}]",
                    "fsqrt",
                    "fst dword ptr [{f}]",
                    "fstp qword ptr [{d}]",
                    a = in(reg) &a, b = in(reg) &b,
                    f = in(reg) &mut f, d = in(reg) &mut d,
                    out("st(0)") _, out("st(1)") _, out("st(2)") _, out("st(3)") _,
                    out("st(4)") _, out("st(5)") _, out("st(6)") _, out("st(7)") _,
                );
            }
            (f, d)
        }

        fn same(x: F80, cpu: (f32, f64), what: &str) {
            let (f, d) = (x.to_f32(), x.to_f64());
            let ok = |a: u64, b: u64, nan: bool| a == b || nan;
            assert!(
                ok(
                    f.to_bits().into(),
                    cpu.0.to_bits().into(),
                    f.is_nan() && cpu.0.is_nan()
                ) && ok(d.to_bits(), cpu.1.to_bits(), d.is_nan() && cpu.1.is_nan()),
                "{what}: {f:e} {d:e}, the CPU has {:e} {:e}",
                cpu.0,
                cpu.1
            );
        }

        #[test]
        fn every_step_rounds_as_the_cpu_does() {
            // Windows starts a thread with the x87 rounding to a double; Linux, and the
            // arithmetic that is tested here, keep all 64 bits.
            #[cfg(windows)]
            // SAFETY: loads the control word of this thread's x87 from a valid pointer.
            unsafe {
                asm!("fldcw word ptr [{word}]", word = in(reg) &0x037f_u16);
            }
            let mut seed = 0x9e37_79b9_7f4a_7c15u64;
            let mut next = || {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed
            };
            let special = [
                0.0,
                -0.0,
                1.0,
                -1.0,
                0.01,
                0.001,
                800.0,
                0.5,
                16.0,
                f64::MAX,
            ];
            let odd = [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, 5e-324, 1e-45];
            let mut number = || {
                let (kind, bits) = (next() % 16, next());
                match kind {
                    0..=5 => f64::from(((bits >> 32) as i32) as f32 / (1u64 << (bits % 40)) as f32),
                    6..=8 => (bits % 2048) as f64 / 8.0 * if bits >> 63 == 1 { -1.0 } else { 1.0 },
                    9 => f64::from(f32::from_bits(bits as u32)),
                    10 => f64::from_bits(bits),
                    11 => odd[(bits % odd.len() as u64) as usize],
                    12 | 13 => special[(bits % special.len() as u64) as usize],
                    _ => (bits >> 11) as f64 / (1u64 << 53) as f64,
                }
            };
            for _ in 0..2_000_000 {
                let (a, b, c) = (number(), number(), number());
                let what = format!("{a:e} {b:e} {c:e}");
                let x = F80::from(a);
                same(x * b + c, mul_add(a, b, c), &what);
                same(x + b - c, add_sub(a, b, c), &what);
                same((x - b) * c, sub_mul(a, b, c), &what);
                same(x / b - c, div_sub(a, b, c), &what);
                same(x * b / c, mul_div(a, b, c), &what);
                same((x * b).sqrt(), root(a, b), &what);
                assert_eq!(x.partial_cmp(&b), a.partial_cmp(&b), "{what}");
            }
        }
    }
}
