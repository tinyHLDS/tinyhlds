//! The engine's random numbers: pfnRandomLong and pfnRandomFloat, the Numerical Recipes ran1
//! generator of the original server. Byte-exact with the C code, checked by
//! `tests/random_recorded.rs`.

const IA: i32 = 16807;
const IM: i32 = 2147483647;
const IQ: i32 = 127773;
const IR: i32 = 2836;
const NTAB: usize = 32;
const NDIV: i32 = 1 + (IM - 1) / NTAB as i32;

const MAX_RANDOM_RANGE: u32 = 0x7FFF_FFFF;

/// C casts the double 1.0/IM to float.
const AM: f32 = (1.0_f64 / IM as f64) as f32;
const EPS: f64 = 1.2e-7;
/// Kept as a double: fran1 compares in double.
const RNMX: f64 = 1.0 - EPS;

/// The engine's generator. `idum` is the seed; `iy` and `iv` are the function statics of ran1, zero
/// until the first draw.
#[derive(Clone, Debug)]
pub struct EngineRandom {
    idum: i32,
    iy: i32,
    iv: [i32; NTAB],
}

impl EngineRandom {
    /// Seeded from the wall clock at the moment of the call, as the engine's startup does.
    pub fn seeded_now() -> Self {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        Self::seeded(secs)
    }

    /// The generator as SeedRandomNumberGenerator leaves it for `time_secs`
    /// (the value of time(NULL)).
    pub fn seeded(time_secs: i64) -> Self {
        let mut idum = (time_secs as i32).wrapping_neg();
        if idum > 1000 {
            idum = idum.wrapping_neg();
        } else if idum > -1000 {
            idum -= 22261048;
        }
        Self::from_idum(idum)
    }

    /// The generator's state, which every draw changes.
    pub fn idum(&self) -> i32 {
        self.idum
    }

    /// The generator with the seed `idum` set directly, as the recording does. A fresh generator:
    /// ran1 has not drawn yet.
    pub fn from_idum(idum: i32) -> Self {
        Self {
            idum,
            iy: 0,
            iv: [0; NTAB],
        }
    }

    fn ran1(&mut self) -> i32 {
        if self.idum <= 0 || self.iy == 0 {
            if self.idum.wrapping_neg() < 1 {
                self.idum = 1;
            } else {
                self.idum = self.idum.wrapping_neg();
            }
            for j in (0..NTAB + 8).rev() {
                let k = self.idum / IQ;
                self.idum = Self::schrage(self.idum, k);
                if self.idum < 0 {
                    self.idum = self.idum.wrapping_add(IM);
                }
                if j < NTAB {
                    self.iv[j] = self.idum;
                }
            }
            self.iy = self.iv[0];
        }
        let k = self.idum / IQ;
        self.idum = Self::schrage(self.idum, k);
        if self.idum < 0 {
            self.idum = self.idum.wrapping_add(IM);
        }
        let j = (self.iy / NDIV) as usize;
        self.iy = self.iv[j];
        self.iv[j] = self.idum;
        self.iy
    }

    /// `IA*(idum - k*IQ) - IR*k` with the C int wraparound.
    fn schrage(idum: i32, k: i32) -> i32 {
        IA.wrapping_mul(idum.wrapping_sub(k.wrapping_mul(IQ)))
            .wrapping_sub(IR.wrapping_mul(k))
    }

    /// The product stays on the x87 stack: 55 bits, which an f64 rounds by its last two.
    fn fran1(&mut self) -> f64 {
        let temp = f64::from(AM) * f64::from(self.ran1());
        if temp > RNMX {
            f64::from(RNMX as f32)
        } else {
            temp
        }
    }

    /// The dedicated-server path: the client-side pfnRandomFloat hook is not called.
    /// The C function leaves the number on the x87 stack: the caller rounds it when it stores it.
    pub fn random_float(&mut self, lo: f32, hi: f32) -> f64 {
        let fl = self.fran1();
        fl * (f64::from(hi) - f64::from(lo)) + f64::from(lo)
    }

    /// The dedicated-server path: the client-side pfnRandomLong hook is not called.
    /// Returns `lo` when the range is empty or too wide, as the C code does.
    pub fn random_long(&mut self, lo: i32, hi: i32) -> i32 {
        let x = hi.wrapping_sub(lo).wrapping_add(1) as u32;
        if x == 0 || MAX_RANDOM_RANGE < x - 1 {
            return lo;
        }
        // Rejection sampling: the same draws the C loop takes.
        let max_acceptable = MAX_RANDOM_RANGE - ((MAX_RANDOM_RANGE + 1) % x);
        let n = loop {
            let n = self.ran1() as u32;
            if n <= max_acceptable {
                break n;
            }
        };
        lo.wrapping_add((n % x) as i32)
    }
}
