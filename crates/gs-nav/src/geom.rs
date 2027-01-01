//! The constants, directions and angle helpers, and the Vector arithmetic they use.
//!
//! The published game rounds a number to a float only when it stores it. So a sum, a length or a
//! dot product is an `f64` here, and the caller rounds it where the original keeps it in a
//! variable.

use std::ops::{AddAssign, SubAssign};

pub type Vec3 = [f32; 3];

/// The grid step of map learning. A `const double` in the original.
pub const GENERATION_STEP_SIZE: f64 = 25.0;
/// The same step where the original passes it as a float.
pub(crate) const STEP: f32 = GENERATION_STEP_SIZE as f32;
/// A higher step needs a jump.
pub const STEP_HEIGHT: f32 = 18.0;
pub const JUMP_HEIGHT: f32 = 41.8;
pub const JUMP_CROUCH_HEIGHT: f32 = 58.0;
/// The steepest slope a bot can walk, as the Z of the plane's normal.
pub const MAX_UNIT_Z_SLOPE: f32 = 0.7;
/// A fall from this height kills.
pub const DEATH_DROP: f32 = 200.0;
pub const HALF_HUMAN_WIDTH: f32 = 16.0;
pub const HALF_HUMAN_HEIGHT: f32 = 36.0;
pub const HUMAN_HEIGHT: f32 = 72.0;

pub(crate) fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// `a - b`, not rounded.
pub(crate) fn diff(a: Vec3, b: Vec3) -> [f64; 3] {
    [0, 1, 2].map(|i| f64::from(a[i]) - f64::from(b[i]))
}

/// A vector where the original keeps it in a variable.
pub(crate) fn stored(v: [f64; 3]) -> Vec3 {
    v.map(|c| c as f32)
}

/// `v + Vector(0, 0, by)`. The added zeros turn a -0 into a 0.
pub(crate) fn raise(v: Vec3, by: f32) -> Vec3 {
    [v[0] + 0.0, v[1] + 0.0, v[2] + by]
}

/// DotProduct.
pub(crate) fn dot<A: Into<f64>, B: Into<f64>>(a: [A; 3], b: [B; 3]) -> f64 {
    let ([ax, ay, az], [bx, by, bz]) = (a.map(Into::into), b.map(Into::into));
    ax * bx + ay * by + az * bz
}

/// Vector::LengthSquared.
pub(crate) fn length_squared<T: Into<f64>>(v: [T; 3]) -> f64 {
    let v = v.map(Into::into);
    dot(v, v)
}

/// CrossProduct.
pub(crate) fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Vector::Length.
pub(crate) fn length<T: Into<f64>>(v: [T; 3]) -> f64 {
    length_squared(v).sqrt()
}

/// Vector::NormalizeInPlace, not rounded, and the old length. A zero vector becomes straight up.
pub(crate) fn direction(v: [f64; 3]) -> ([f64; 3], f64) {
    let len = length(v);
    let direction = if len > 0.0 {
        v.map(|c| c / len)
    } else {
        [0.0, 0.0, 1.0]
    };
    (direction, len)
}

/// Vector::NormalizeInPlace. Returns the old length.
pub(crate) fn normalize_in_place(v: &mut Vec3) -> f64 {
    let (direction, len) = direction(v.map(f64::from));
    *v = stored(direction);
    len
}

/// Vector::Normalize, not rounded. It multiplies, so it differs from [`direction`].
pub(crate) fn normalize(v: [f64; 3]) -> [f64; 3] {
    let len = length(v);
    if len == 0.0 {
        return [0.0, 0.0, 1.0];
    }
    let factor = 1.0 / len;
    v.map(|c| c * factor)
}

/// Vector2D::LengthSquared of the X and Y.
pub(crate) fn length_squared_2d<T: Into<f64>>(v: [T; 3]) -> f64 {
    let [x, y, _] = v.map(Into::into);
    x * x + y * y
}

/// Vector::Length2D.
pub(crate) fn length_2d<T: Into<f64>>(v: [T; 3]) -> f64 {
    length_squared_2d(v).sqrt()
}

/// `sum += v.Length()` for a float `sum`.
pub(crate) fn add_length(sum: f32, v: [f64; 3]) -> f32 {
    (f64::from(sum) + length(v)) as f32
}

/// The x86 conversion of a float to an int: toward zero, and `i32::MIN` for a NaN or a value
/// out of range. Rust's `as` gives 0 and the nearest limit instead.
pub(crate) fn to_int(v: f64) -> i32 {
    if v > -2_147_483_649.0 && v < 2_147_483_648.0 {
        v as i32
    } else {
        i32::MIN
    }
}

/// A compass direction, with the numbers of `NavDirType`. North is negative Y.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum NavDir {
    North,
    East,
    South,
    West,
}

impl NavDir {
    pub const ALL: [NavDir; 4] = [NavDir::North, NavDir::East, NavDir::South, NavDir::West];

    pub fn opposite(self) -> NavDir {
        match self {
            NavDir::North => NavDir::South,
            NavDir::East => NavDir::West,
            NavDir::South => NavDir::North,
            NavDir::West => NavDir::East,
        }
    }

    pub fn left(self) -> NavDir {
        match self {
            NavDir::North => NavDir::West,
            NavDir::East => NavDir::North,
            NavDir::South => NavDir::East,
            NavDir::West => NavDir::South,
        }
    }

    pub fn right(self) -> NavDir {
        self.left().opposite()
    }

    pub fn angle(self) -> f32 {
        match self {
            NavDir::North => 270.0,
            NavDir::East => 0.0,
            NavDir::South => 90.0,
            NavDir::West => 180.0,
        }
    }

    pub fn vector(self) -> [f32; 2] {
        match self {
            NavDir::North => [0.0, -1.0],
            NavDir::East => [1.0, 0.0],
            NavDir::South => [0.0, 1.0],
            NavDir::West => [-1.0, 0.0],
        }
    }
}

pub fn add_direction_vector<T: AddAssign + SubAssign>(v: &mut [T; 3], dir: NavDir, amount: T) {
    match dir {
        NavDir::North => v[1] -= amount,
        NavDir::East => v[0] += amount,
        NavDir::South => v[1] += amount,
        NavDir::West => v[0] -= amount,
    }
}

/// An angle that the loops below can bring into range. They take one turn off at a time, so an
/// infinite or a huge angle would never end. Such an angle has no turns left here.
fn few_turns(angle: f64) -> f64 {
    if angle.abs() < 1e6 {
        angle
    } else {
        angle % 360.0
    }
}

pub fn angle_to_direction(angle: f64) -> NavDir {
    let mut angle = few_turns(angle);
    while angle < 0.0 {
        angle += 360.0;
    }
    while angle > 360.0 {
        angle -= 360.0;
    }
    if !(45.0..=315.0).contains(&angle) && !angle.is_nan() {
        NavDir::East
    } else if (45.0..135.0).contains(&angle) {
        NavDir::South
    } else if (135.0..225.0).contains(&angle) {
        NavDir::West
    } else {
        NavDir::North
    }
}

pub fn snap_to_grid(value: f32) -> f32 {
    let cell = to_int(f64::from(value) / GENERATION_STEP_SIZE);
    (f64::from(cell) * GENERATION_STEP_SIZE) as f32
}

/// The SnapToGrid of a position. The height stays.
pub fn snap_position_to_grid(pos: &mut Vec3) {
    pos[0] = snap_to_grid(pos[0]);
    pos[1] = snap_to_grid(pos[1]);
}

pub fn normalize_angle(angle: f64) -> f64 {
    let mut angle = few_turns(angle);
    while angle < -180.0 {
        angle += 360.0;
    }
    while angle > 180.0 {
        angle -= 360.0;
    }
    angle
}

pub fn normalize_angle_positive(angle: f64) -> f64 {
    let mut angle = few_turns(angle);
    while angle < 0.0 {
        angle += 360.0;
    }
    while angle >= 360.0 {
        angle -= 360.0;
    }
    angle
}

pub fn angle_difference(a: f32, b: f32) -> f64 {
    let mut diff = few_turns(f64::from(a) - f64::from(b));
    while diff > 180.0 {
        diff -= 360.0;
    }
    while diff < -180.0 {
        diff += 360.0;
    }
    diff
}

/// The default tolerance is 5.
pub fn angles_are_equal(a: f32, b: f32, tolerance: f32) -> bool {
    angle_difference(a, b).abs() < f64::from(tolerance)
}

/// The default tolerance is 0.1.
pub fn vectors_are_equal(a: Vec3, b: Vec3, tolerance: f32) -> bool {
    diff(a, b).iter().all(|d| d.abs() < f64::from(tolerance))
}

/// A box in world units. The Z of `lo` and `hi` is the height of that corner of an area, and
/// `lo` can be the higher one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Extent {
    pub lo: Vec3,
    pub hi: Vec3,
}

impl Extent {
    /// The IsOverlapping of two areas, seen from above. A shared border does not count.
    #[inline]
    pub(crate) fn overlaps(&self, other: &Extent) -> bool {
        (0..2).all(|i| other.lo[i] < self.hi[i] && other.hi[i] > self.lo[i])
    }

    /// Whether the box shares a point with the box from `lo` to `hi`.
    pub fn touches(&self, lo: Vec3, hi: Vec3) -> bool {
        (0..3).all(|i| self.lo[i] <= hi[i] && self.hi[i] >= lo[i])
    }

    /// The size along X, not rounded.
    pub fn size_x(&self) -> f64 {
        f64::from(self.hi[0]) - f64::from(self.lo[0])
    }

    /// The size along Y, not rounded.
    pub fn size_y(&self) -> f64 {
        f64::from(self.hi[1]) - f64::from(self.lo[1])
    }

    pub fn area(&self) -> f64 {
        self.size_x() * self.size_y()
    }

    pub fn contains(&self, pos: Vec3) -> bool {
        (0..3).all(|i| pos[i] >= self.lo[i] && pos[i] <= self.hi[i])
    }
}

/// A path segment.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ray {
    pub from: Vec3,
    pub to: Vec3,
}
