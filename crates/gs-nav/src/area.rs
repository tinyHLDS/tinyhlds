//! One navigation area, its data and the geometry that needs no other lookup.

use crate::geom::{cross, diff, direction, dot, length_squared, Extent, NavDir, Ray, Vec3, STEP};
use crate::mesh::{AreaId, LadderId, SpotId};
use crate::places::{Place, UNDEFINED_PLACE};

/// The bits of [`NavArea::attributes`] (NavAttributeType). Bots crouch here.
pub const ATTR_CROUCH: u8 = 0x01;
/// Bots must jump to cross the area.
pub const ATTR_JUMP: u8 = 0x02;
/// Bots walk straight, without steering around obstacles.
pub const ATTR_PRECISE: u8 = 0x04;
/// Bots do not jump over gaps here.
pub const ATTR_NO_JUMP: u8 = 0x08;

/// The bits of [`HidingSpot::flags`]. The spot has cover.
pub const SPOT_IN_COVER: u8 = 0x01;
/// The spot sees far enough for a sniper.
pub const SPOT_GOOD_SNIPER: u8 = 0x02;
/// The spot sees very far, or a large area.
pub const SPOT_IDEAL_SNIPER: u8 = 0x04;

/// `MAX_APPROACH_AREAS`.
pub(crate) const MAX_APPROACH_AREAS: usize = 16;

/// A place to hide in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HidingSpot {
    /// The number in the file. Not a [`SpotId`].
    pub id: u32,
    pub pos: Vec3,
    /// `SPOT_*` bits.
    pub flags: u8,
}

/// A hiding spot that comes into view on an encounter path, `t` of the way along it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpotOrder {
    pub t: f32,
    /// `None` when the file names a spot that does not exist.
    pub spot: Option<SpotId>,
}

/// A way to cross an area, and the spots to look at on the way.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpotEncounter {
    pub from: Option<AreaId>,
    /// A `NavDirType`. A file can hold any number, and saving writes it back.
    pub from_dir: u8,
    pub to: Option<AreaId>,
    /// As `from_dir`.
    pub to_dir: u8,
    pub path: Ray,
    pub spots: Vec<SpotOrder>,
}

/// An area from which an enemy can come into view (CNavArea::ApproachInfo).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ApproachInfo {
    pub here: Option<AreaId>,
    /// The area before `here` on the path.
    pub prev: Option<AreaId>,
    /// A `NavTraverseType`. A file can hold any number, see [`traverse_dir`].
    pub prev_to_here: u8,
    /// The area after `here` on the path.
    pub next: Option<AreaId>,
    /// As `prev_to_here`.
    pub here_to_next: u8,
}

/// The direction in a `NavTraverseType`, `None` for a ladder or a jump: the test
/// `how <= GO_WEST`.
pub fn traverse_dir(how: u8) -> Option<NavDir> {
    NavDir::ALL.get(usize::from(how)).copied()
}

/// The direction that ComputePortal sees in a number from a file: past West, its `else`
/// branches treat it as East.
pub(crate) fn portal_dir(dir: u8) -> NavDir {
    traverse_dir(dir).unwrap_or(NavDir::East)
}

/// The two ladder lists of an area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum LadderDirection {
    /// The area is at the bottom of the ladder.
    Up,
    /// The area is at the top.
    Down,
}

/// A rectangle on the floor that a bot can walk on (CNavArea). North is low Y.
#[derive(Clone, Debug, PartialEq)]
pub struct NavArea {
    /// The number in the file. Not an [`AreaId`].
    pub id: u32,
    /// `ATTR_*` bits.
    pub attributes: u8,
    pub place: Place,
    /// `lo` is the north-west corner and `hi` the south-east one, each with its height.
    pub extent: Extent,
    pub center: Vec3,
    /// The heights of the other two corners.
    pub ne_z: f32,
    pub sw_z: f32,
    /// The adjacent areas on each side, by [`NavDir`]. `None` is a connection of the file to
    /// an area that does not exist: GetAdjacentArea returns null there.
    pub connect: [Vec<Option<AreaId>>; 4],
    /// The ladders, by [`LadderDirection`].
    pub ladders: [Vec<LadderId>; 2],
    pub hiding_spots: Vec<SpotId>,
    /// At most 16.
    pub approach: Vec<ApproachInfo>,
    pub encounters: Vec<SpotEncounter>,
    /// The areas that overlap this one, above or below.
    pub(crate) overlap: Vec<AreaId>,
    /// The chain of areas with the same last id byte, as in the original hash table.
    pub(crate) next_hash: Option<AreaId>,
    pub(crate) prev_hash: Option<AreaId>,
}

impl NavArea {
    pub(crate) fn new(id: u32, extent: Extent, ne_z: f32, sw_z: f32) -> Self {
        let mut area = NavArea {
            id,
            attributes: 0,
            place: UNDEFINED_PLACE,
            extent: Extent::default(),
            center: [0.0; 3],
            ne_z,
            sw_z,
            connect: Default::default(),
            ladders: Default::default(),
            hiding_spots: Vec::new(),
            approach: Vec::new(),
            encounters: Vec::new(),
            overlap: Vec::new(),
            next_hash: None,
            prev_hash: None,
        };
        area.set_extent(extent);
        area
    }

    pub(crate) fn set_extent(&mut self, extent: Extent) {
        self.extent = extent;
        self.center = std::array::from_fn(|i| (extent.lo[i] + extent.hi[i]) / 2.0);
    }

    /// True for an area without a surface.
    pub fn is_degenerate(&self) -> bool {
        let Extent { lo, hi } = &self.extent;
        lo[0] >= hi[0] || lo[1] >= hi[1]
    }

    /// True when the position is above or below the area.
    pub fn is_overlapping_point(&self, pos: Vec3) -> bool {
        let Extent { lo, hi } = &self.extent;
        pos[0] >= lo[0] && pos[0] <= hi[0] && pos[1] >= lo[1] && pos[1] <= hi[1]
    }

    /// The IsOverlapping of two areas. A shared border does not count.
    pub fn is_overlapping(&self, other: &NavArea) -> bool {
        self.is_overlapping_x(other) && self.is_overlapping_y(other)
    }

    pub fn is_overlapping_x(&self, other: &NavArea) -> bool {
        other.extent.lo[0] < self.extent.hi[0] && other.extent.hi[0] > self.extent.lo[0]
    }

    pub fn is_overlapping_y(&self, other: &NavArea) -> bool {
        other.extent.lo[1] < self.extent.hi[1] && other.extent.hi[1] > self.extent.lo[1]
    }

    /// The unit normal of the north-west corner, as IsCoplanar and GetAreaSlope compute it.
    fn normal(&self) -> [f64; 3] {
        let Extent { lo, .. } = &self.extent;
        let rise = |z: f32| f64::from(z) - f64::from(lo[2]);
        let u = [self.extent.size_x(), 0.0, rise(self.ne_z)];
        let v = [0.0, self.extent.size_y(), rise(self.sw_z)];
        direction(cross(u, v)).0
    }

    /// GetAreaSlope: the Z of the normal, not rounded.
    pub fn slope(&self) -> f64 {
        self.normal()[2]
    }

    pub fn is_coplanar(&self, other: &NavArea) -> bool {
        const TOLERANCE: f32 = 0.99;
        // Only this one number is rounded on the way.
        let [x, y, z] = self.normal();
        dot([f64::from(x as f32), y, z], other.normal()) > f64::from(TOLERANCE)
    }

    /// The height of the area at (x, y). Outside the area, the height at the nearest border.
    /// The x87 code of the game does not round it, so it is rounded where it is stored.
    pub fn z_at(&self, x: f32, y: f32) -> f64 {
        let Extent { lo, hi } = self.extent;
        let (lo, hi) = (lo.map(f64::from), hi.map(f64::from));
        let (ne_z, sw_z) = (f64::from(self.ne_z), f64::from(self.sw_z));
        let dx = hi[0] - lo[0];
        let dy = hi[1] - lo[1];
        if dx == 0.0 || dy == 0.0 {
            return ne_z;
        }
        let u = ((f64::from(x) - lo[0]) / dx).clamp(0.0, 1.0);
        let v = ((f64::from(y) - lo[1]) / dy).clamp(0.0, 1.0);
        let north = lo[2] + u * (ne_z - lo[2]);
        let south = sw_z + u * (hi[2] - sw_z);
        north + v * (south - north)
    }

    pub fn closest_point(&self, pos: Vec3) -> Vec3 {
        let Extent { lo, hi } = &self.extent;
        let [x, y] = std::array::from_fn(|i| {
            if pos[i] < lo[i] {
                lo[i]
            } else if pos[i] > hi[i] {
                hi[i]
            } else {
                pos[i]
            }
        });
        [x, y, self.z_at(x, y) as f32]
    }

    /// Beside the area, only the distance to that side counts, not the height.
    pub fn distance_squared(&self, pos: Vec3) -> f64 {
        let Extent { lo, hi } = self.extent;
        let squared = |a: f32, b: f32| (f64::from(a) - f64::from(b)).powi(2);
        let corner = |corner: Vec3| length_squared(diff(corner, pos));
        if pos[0] < lo[0] {
            if pos[1] < lo[1] {
                corner(lo)
            } else if pos[1] > hi[1] {
                corner([lo[0], hi[1], self.sw_z])
            } else {
                squared(lo[0], pos[0])
            }
        } else if pos[0] > hi[0] {
            if pos[1] < lo[1] {
                corner([hi[0], lo[1], self.ne_z])
            } else if pos[1] > hi[1] {
                corner(hi)
            } else {
                // The original takes the Z of the position here by mistake.
                squared(pos[2], hi[0])
            }
        } else if pos[1] < lo[1] {
            squared(lo[1], pos[1])
        } else if pos[1] > hi[1] {
            squared(pos[1], hi[1])
        } else {
            (self.z_at(pos[0], pos[1]) - f64::from(pos[2])).powi(2)
        }
    }

    /// The edge of this area on side `dir`, and the stretch of it that `to` shares: the fixed
    /// axis, its coordinate, and the two ends on the other axis.
    fn portal(&self, to: &NavArea, dir: NavDir) -> (usize, f32, [f32; 2]) {
        let Extent { lo, hi } = &self.extent;
        let (fixed, along) = match dir {
            NavDir::North | NavDir::South => (1, 0),
            NavDir::East | NavDir::West => (0, 1),
        };
        let edge = match dir {
            NavDir::North | NavDir::West => lo[fixed],
            NavDir::East | NavDir::South => hi[fixed],
        };
        // The areas can be disjoint, so both ends stay on this area.
        let on_edge = |v: f32| {
            if v < lo[along] {
                lo[along]
            } else if v > hi[along] {
                hi[along]
            } else {
                v
            }
        };
        let (a, b) = (lo[along], to.extent.lo[along]);
        let start = if a > b { a } else { b };
        let (a, b) = (hi[along], to.extent.hi[along]);
        let end = if a < b { a } else { b };
        (fixed, edge, [on_edge(start), on_edge(end)])
    }

    /// The centre (x, y) and half the width of the opening to the adjacent area `to`.
    pub fn portal_center(&self, to: &NavArea, dir: NavDir) -> ([f32; 2], f32) {
        let (fixed, edge, [start, end]) = self.portal(to, dir);
        let mut center = [(start + end) / 2.0; 2];
        center[fixed] = edge;
        (center, (end - start) / 2.0)
    }

    /// The point (x, y) of the opening to `to` that is closest to `from`.
    /// `edges` is `to.IsEdge` for West and East, or for North and South: a bot keeps half a
    /// step away from such an end. See [`crate::NavMesh::closest_point_in_portal`].
    pub(crate) fn clamp_to_portal(
        &self,
        to: &NavArea,
        dir: NavDir,
        from: Vec3,
        edges: [bool; 2],
    ) -> [f32; 2] {
        const MARGIN: f32 = STEP / 2.0;
        let (fixed, edge, [mut start, mut end]) = self.portal(to, dir);
        if edges[0] {
            start += MARGIN;
        }
        if edges[1] {
            end -= MARGIN;
        }
        let along = from[1 - fixed];
        let mut close = [0.0; 2];
        close[fixed] = edge;
        close[1 - fixed] = if along < start {
            start
        } else if along > end {
            end
        } else {
            along
        };
        close
    }

    /// The side of the area the point is on.
    pub fn direction_to(&self, point: Vec3) -> NavDir {
        let Extent { lo, hi } = &self.extent;
        if point[0] >= lo[0] && point[0] <= hi[0] {
            if point[1] < lo[1] {
                return NavDir::North;
            } else if point[1] > hi[1] {
                return NavDir::South;
            }
        } else if point[1] >= lo[1] && point[1] <= hi[1] {
            if point[0] < lo[0] {
                return NavDir::West;
            } else if point[0] > hi[0] {
                return NavDir::East;
            }
        }

        let to = diff(point, self.center);
        if to[0].abs() > to[1].abs() {
            if to[0] > 0.0 {
                NavDir::East
            } else {
                NavDir::West
            }
        } else if to[1] > 0.0 {
            NavDir::South
        } else {
            NavDir::North
        }
    }

    /// The corners in the order of `NavCornerType`: north-west, north-east, south-east,
    /// south-west.
    pub fn corners(&self) -> [Vec3; 4] {
        let Extent { lo, hi } = self.extent;
        [lo, [hi[0], lo[1], self.ne_z], hi, [lo[0], hi[1], self.sw_z]]
    }
}
