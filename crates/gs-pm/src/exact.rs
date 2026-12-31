//! Expressions of the published 32-bit game and engine, with the floats they store.
//!
//! Their code runs on the x87 unit: a value on its stack has 64 bits of mantissa and is
//! rounded to a float only when it is stored. `x87!` gives the stored float. It works the
//! expression out in doubles, with a bound on how far the register can be from the double.
//! Nearly always every number within the bound is stored as the same float; when a halfway
//! case between two floats is within it, the expression is done again in `F80`, which is slow.

use gs_bsp::x87::F80;
use std::ops::{Add, Div, Mul, Neg, Sub};

/// Runs an expression in `Near`, and in `F80` when that leaves a doubt. `w(x)` loads a float
/// or a double; `dot` and `length` are those of pm_math, on the stack.
macro_rules! in_registers {
    ($answer:ident: $($e:tt)*) => {{
        let near = {
            #[allow(unused)]
            fn w(x: impl Into<$crate::exact::Near>) -> $crate::exact::Near { x.into() }
            #[allow(unused)]
            fn dot(a: [f32; 3], b: [f32; 3]) -> $crate::exact::Near {
                $crate::exact::dot(a.map(w), b)
            }
            #[allow(unused)]
            fn length(v: [f32; 3]) -> $crate::exact::Near { dot(v, v).sqrt() }
            $($e)*
        };
        match $crate::exact::Registers::$answer(near) {
            Some(answer) => answer,
            None => $crate::exact::slow(|| {
                #[allow(unused)]
                fn w(x: impl Into<gs_bsp::x87::F80>) -> gs_bsp::x87::F80 { x.into() }
                #[allow(unused)]
                fn dot(a: [f32; 3], b: [f32; 3]) -> gs_bsp::x87::F80 {
                    $crate::exact::dot(a.map(w), b)
                }
                #[allow(unused)]
                fn length(v: [f32; 3]) -> gs_bsp::x87::F80 { dot(v, v).sqrt() }
                $crate::exact::Registers::$answer({ $($e)* }).expect("an F80 leaves no doubt")
            }),
        }
    }};
}

/// The float that the x87 stores for an expression, or the floats of an array of them.
macro_rules! x87 {
    ($($e:tt)*) => { $crate::exact::in_registers!(stored: $($e)*) };
}

/// Whether an expression is below 0 on the x87 stack, before it is rounded.
macro_rules! x87_is_negative {
    ($($e:tt)*) => { $crate::exact::in_registers!(negative: $($e)*) };
}
pub(crate) use {in_registers, x87, x87_is_negative};

/// What an `x87!` expression ends in: a register, or an array of them.
pub(crate) trait Registers: Sized {
    type Floats;
    /// The floats they are stored as, or None when the bounds leave a choice.
    fn stored(self) -> Option<Self::Floats>;
    /// Whether all are below 0.
    fn negative(self) -> Option<bool>;
    /// The smaller of two. The second when they cannot be compared.
    fn least(self, other: Self) -> Self;
}

impl<T: Registers<Floats = f32>, const N: usize> Registers for [T; N] {
    type Floats = [f32; N];
    #[inline(always)]
    fn stored(self) -> Option<[f32; N]> {
        let mut sure = true;
        let floats = self.map(|x| {
            let float = x.stored();
            sure &= float.is_some();
            float.unwrap_or(0.0)
        });
        sure.then_some(floats)
    }
    fn negative(self) -> Option<bool> {
        let mut all = true;
        for x in self {
            all &= x.negative()?;
        }
        Some(all)
    }
    fn least(self, other: Self) -> Self {
        let mut other = other.into_iter();
        self.map(|x| x.least(other.next().expect("as many")))
    }
}

impl Registers for F80 {
    type Floats = f32;
    fn stored(self) -> Option<f32> {
        Some(self.to_f32())
    }
    fn negative(self) -> Option<bool> {
        Some(self < 0.0f32)
    }
    fn least(self, other: F80) -> F80 {
        if self < other {
            self
        } else {
            other
        }
    }
}

impl Registers for Near {
    type Floats = f32;
    #[inline(always)]
    fn stored(self) -> Option<f32> {
        let off = self.reach();
        let (low, high) = ((self.value - off) as f32, (self.value + off) as f32);
        (low.to_bits() == high.to_bits()).then_some(low)
    }
    #[inline(always)]
    fn negative(self) -> Option<bool> {
        let off = self.reach();
        if off == 0.0 || self.value + off < 0.0 {
            Some(self.value < 0.0)
        } else if self.value - off > 0.0 {
            Some(false)
        } else {
            None
        }
    }
    #[inline(always)]
    fn least(self, other: Near) -> Near {
        // The smaller of two numbers moves no more than the one that moves more.
        Near {
            value: if self.value < other.value {
                self.value
            } else {
                other.value
            },
            off: self.off.max(other.off),
        }
    }
}

/// One register, for code that is written once for `Near` and `F80`.
pub(crate) trait Register:
    Registers<Floats = f32>
    + Copy
    + From<f32>
    + From<f64>
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Neg<Output = Self>
{
    /// `if (x < 0) x = 0`.
    #[inline(always)]
    fn at_least_zero(self) -> Self {
        let zero = Self::from(0.0f32);
        zero - (-self).least(zero)
    }
}
impl Register for Near {}
impl Register for F80 {}

#[inline(always)]
pub(crate) fn dot<R: Register>(a: [R; 3], b: [f32; 3]) -> R {
    a[0] * R::from(b[0]) + a[1] * R::from(b[1]) + a[2] * R::from(b[2])
}

/// Keeps the F80 form of an expression out of the caller's code.
#[cold]
#[inline(never)]
pub(crate) fn slow<T>(f: impl FnOnce() -> T) -> T {
    f()
}

/// The double nearest to a register as far as doubles can tell, and how far off it can be.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Near {
    value: f64,
    off: f64,
}

/// Twice the rounding of one double operation, as a share of the result. The register's own
/// rounding is 2^-11 of it.
const ROUNDING: f64 = f64::EPSILON;

impl From<f32> for Near {
    #[inline(always)]
    fn from(x: f32) -> Near {
        Near::from(f64::from(x))
    }
}

impl From<f64> for Near {
    #[inline(always)]
    fn from(value: f64) -> Near {
        Near { value, off: 0.0 }
    }
}

impl Near {
    #[inline(always)]
    pub(crate) fn sqrt(self) -> Near {
        let value = self.value.sqrt();
        // A root of at most 24 bits that squares to the number is the root itself.
        let exact =
            self.off == 0.0 && value.to_bits() & 0x1fff_ffff == 0 && value * value == self.value;
        let mut off = if exact { 0.0 } else { value * ROUNDING };
        if self.off != 0.0 {
            off += self.off / value;
        }
        Near { value, off }
    }

    /// The bound, with room for the rounding of adding it to the value.
    #[inline(always)]
    fn reach(self) -> f64 {
        if self.off == 0.0 {
            0.0
        } else {
            (self.off + self.value.abs() * ROUNDING) * 1.001
        }
    }
}

impl<T: Into<Near>> Add<T> for Near {
    type Output = Near;
    #[inline(always)]
    fn add(self, other: T) -> Near {
        let (a, b) = (self, other.into());
        let value = a.value + b.value;
        // What the sum lost, exactly. The register loses no more than that.
        let of_b = value - a.value;
        let lost = (a.value - (value - of_b)) + (b.value - of_b);
        Near {
            value,
            off: a.off + b.off + 2.0 * lost.abs(),
        }
    }
}

impl<T: Into<Near>> Sub<T> for Near {
    type Output = Near;
    #[inline(always)]
    fn sub(self, other: T) -> Near {
        self + -other.into()
    }
}

impl Neg for Near {
    type Output = Near;
    #[inline(always)]
    fn neg(self) -> Near {
        Near {
            value: -self.value,
            off: self.off,
        }
    }
}

impl<T: Into<Near>> Mul<T> for Near {
    type Output = Near;
    #[inline(always)]
    fn mul(self, other: T) -> Near {
        let (a, b) = (self, other.into());
        let value = a.value * b.value;
        // The product of two floats fits in a double.
        let floats =
            (a.value.to_bits() | b.value.to_bits()) & 0x1fff_ffff == 0 && a.off + b.off == 0.0;
        let rounding = if floats { 0.0 } else { value.abs() * ROUNDING };
        let carried = a.off * b.value.abs() + b.off * a.value.abs() + a.off * b.off;
        Near {
            value,
            off: carried * 1.001 + rounding,
        }
    }
}

impl<T: Into<Near>> Div<T> for Near {
    type Output = Near;
    #[inline(always)]
    fn div(self, other: T) -> Near {
        let (a, b) = (self, other.into());
        let value = a.value / b.value;
        let mut off = value.abs() * ROUNDING;
        if a.off != 0.0 || b.off != 0.0 {
            let least = b.value.abs() - b.off;
            off += if least > 0.0 {
                (a.off + value.abs() * b.off) / least * 1.001
            } else {
                f64::INFINITY
            };
        }
        Near { value, off }
    }
}

/// `(p2 - p1) * f + p1` per component, as PM_RecursiveHullCheck and _PM_PlayerTrace write it.
#[inline]
pub(crate) fn along(p1: [f32; 3], p2: [f32; 3], f: f32) -> [f32; 3] {
    x87!([0, 1, 2].map(|k| (w(p2[k]) - p1[k]) * f + p1[k]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A float of any size that movement sees, with few or many bits, so that exact halfway
    /// cases come up.
    fn float(seed: &mut u64) -> f32 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        let r = *seed;
        let mantissa = (r as u32 & 0x7f_ffff) & (!0u32 << ((r >> 23) & 31).min(22));
        let exponent = 127 + (r >> 32) as u32 % 30 - 16;
        f32::from_bits((((r >> 63) as u32) << 31) | (exponent << 23) | mantissa)
    }

    #[test]
    fn x87_gives_the_float_of_the_80_bit_form() {
        let mut seed = 0x9E37_79B9_7F4A_7C15;
        let mut same = 0;
        let mut roots = 0;
        for _ in 0..2_000_000 {
            let [a, b, c, d] = std::array::from_fn(|_| float(&mut seed));
            let wide = F80::from;
            let all = [
                (x87!((w(a) - b) * c + b), (wide(a) - b) * c + b),
                (x87!(w(a) * b + w(c) * d), wide(a) * b + wide(c) * d),
                (
                    x87!((w(a) - b + 0.03125) / (w(a) - b - (w(c) - b))),
                    (wide(a) - b + 0.03125) / (wide(a) - b - (wide(c) - b)),
                ),
                (
                    x87!(w(a) * 0.1 * b - w(c) * 0.001 * d),
                    wide(a) * 0.1 * b - wide(c) * 0.001 * d,
                ),
                (x87!(w(a) + b + c + d), wide(a) + b + c + d),
            ];
            for (n, (near, slow)) in all.into_iter().enumerate() {
                assert_eq!(
                    near.to_bits(),
                    slow.to_f32().to_bits(),
                    "{n}: {a} {b} {c} {d}"
                );
                same += 1;
            }
            let square = |x: f32| wide(x) * x;
            let len = (square(a) + square(b) + square(c)).sqrt();
            let near = [
                x87!((w(a) * a + w(b) * b + w(c) * c).sqrt()),
                x87!(w(a) / (w(a) * a + w(b) * b + w(c) * c).sqrt() * d),
                x87!(w(a.abs()).sqrt()),
            ];
            let slow = [len, wide(a) / len * d, wide(a.abs()).sqrt()];
            assert_eq!(near.map(f32::to_bits), slow.map(|x| x.to_f32().to_bits()));
            roots += 1;
            assert_eq!(
                x87_is_negative!(w(a) * b + w(c) * d - w(b) * a),
                wide(a) * b + wide(c) * d - wide(b) * a < 0.0f32
            );
            let cap = (wide(b) * c).least(wide(d));
            assert_eq!(
                x87!((w(b) * c).least(w(d)) * c + a).to_bits(),
                (cap * c + a).to_f32().to_bits()
            );
        }
        assert_eq!((same, roots), (10_000_000, 2_000_000));
    }
}
