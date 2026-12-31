//! The mesh: the owner of all areas, spots and ladders, and the questions that need more than
//! one of them.

use std::num::NonZeroU32;

use crate::area::{HidingSpot, LadderDirection, NavArea};
use crate::geom::{length_squared, raise, Extent, NavDir, Vec3, HALF_HUMAN_HEIGHT};
use crate::grid::Grid;
use crate::ladder::NavLadder;
use crate::places::{Place, PlaceDirectory, UNDEFINED_PLACE};
use crate::world::{ground_height, NavWorld, IGNORE_GLASS, IGNORE_MONSTERS};

macro_rules! ids {
    ($($(#[$doc:meta])* $name:ident,)*) => {$(
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub struct $name(NonZeroU32);

        impl $name {
            /// `index` is below the length of a `Vec` that holds more than a byte per item,
            /// so it always fits.
            pub(crate) fn new(index: usize) -> Self {
                let number = u32::try_from(index + 1).ok().and_then(NonZeroU32::new);
                $name(number.expect("too many items"))
            }

            pub(crate) fn index(self) -> usize {
                self.0.get() as usize - 1
            }

            /// The id as a number above 0, for code that cannot hold the type.
            pub fn number(self) -> u32 {
                self.0.get()
            }

            /// The id that [`Self::number`] gave. `None` for 0.
            pub fn from_number(number: u32) -> Option<Self> {
                NonZeroU32::new(number).map($name)
            }
        }
    )*};
}

ids! {
    /// A [`NavArea`] of the mesh. It stays the same until the area is deleted, and no other
    /// area gets it before the next [`NavMesh::load`] or [`NavMesh::destroy`].
    AreaId,
    /// A [`HidingSpot`] of the mesh, until the spots are destroyed.
    SpotId,
    /// A [`NavLadder`] of the mesh, until the ladders are built again.
    LadderId,
}

/// The navigation mesh of one map.
#[derive(Debug)]
pub struct NavMesh {
    /// Indexed by [`AreaId`]. A deleted area leaves a hole.
    pub(crate) areas: Vec<Option<NavArea>>,
    /// TheNavAreaList.
    pub(crate) order: Vec<AreaId>,
    /// TheHidingSpotList, indexed by [`SpotId`].
    pub(crate) spots: Vec<HidingSpot>,
    /// TheNavLadderList, indexed by [`LadderId`].
    pub(crate) ladders: Vec<NavLadder>,
    pub(crate) grid: Grid,
    /// The first area for each low byte of an area number.
    hash: [Option<AreaId>; 256],
    /// `m_areaCount` of the grid.
    area_count: u32,
    pub(crate) directory: PlaceDirectory,
    /// `CNavArea::m_nextID`.
    pub(crate) next_area_id: u32,
    /// `HidingSpot::m_nextID`.
    pub(crate) next_spot_id: u32,
}

impl Default for NavMesh {
    fn default() -> Self {
        NavMesh {
            areas: Vec::new(),
            order: Vec::new(),
            spots: Vec::new(),
            ladders: Vec::new(),
            grid: Grid::default(),
            hash: [None; 256],
            area_count: 0,
            directory: PlaceDirectory::default(),
            next_area_id: 1,
            next_spot_id: 1,
        }
    }
}

impl std::ops::Index<AreaId> for NavMesh {
    type Output = NavArea;

    /// Panics for a deleted area. The ids of [`NavArea::connect`] and the ladders are always
    /// alive. Those of encounters and approach areas may not be: use [`NavMesh::get`].
    fn index(&self, id: AreaId) -> &NavArea {
        self.get(id).expect("a live navigation area")
    }
}

impl std::ops::Index<SpotId> for NavMesh {
    type Output = HidingSpot;

    fn index(&self, id: SpotId) -> &HidingSpot {
        &self.spots[id.index()]
    }
}

impl std::ops::Index<LadderId> for NavMesh {
    type Output = NavLadder;

    fn index(&self, id: LadderId) -> &NavLadder {
        &self.ladders[id.index()]
    }
}

/// The areas and what they hold.
impl NavMesh {
    pub fn get(&self, id: AreaId) -> Option<&NavArea> {
        self.areas.get(id.index())?.as_ref()
    }

    pub(crate) fn area_mut(&mut self, id: AreaId) -> &mut NavArea {
        let area = self.areas[id.index()].as_mut();
        area.expect("a live navigation area")
    }

    /// Every area, in the order of TheNavAreaList.
    pub fn areas(&self) -> impl ExactSizeIterator<Item = (AreaId, &NavArea)> {
        self.order.iter().map(|&id| (id, &self[id]))
    }

    pub fn hiding_spots(&self) -> &[HidingSpot] {
        &self.spots
    }

    pub fn ladder(&self, id: LadderId) -> Option<&NavLadder> {
        self.ladders.get(id.index())
    }

    pub fn ladders(&self) -> &[NavLadder] {
        &self.ladders
    }

    /// A flat area between two opposite corners, for [`NavMesh::add_area`]. The south-west corner
    /// gets the height of `other` (CNavArea::CNavArea).
    pub fn new_flat_area(&mut self, corner: Vec3, other: Vec3) -> NavArea {
        let (mut lo, mut hi) = (corner, [other[0], other[1], corner[2]]);
        for i in 0..2 {
            if corner[i] >= other[i] || corner[i].is_nan() || other[i].is_nan() {
                (lo[i], hi[i]) = (other[i], corner[i]);
            }
        }
        NavArea::new(self.take_area_id(), Extent { lo, hi }, corner[2], other[2])
    }

    /// An area with a height for each corner, for [`NavMesh::add_area`] (CNavArea::CNavArea). The
    /// corners are in the order of [`NavArea::corners`].
    pub fn new_area(&mut self, corners: [Vec3; 4]) -> NavArea {
        let [lo, ne, hi, sw] = corners;
        NavArea::new(self.take_area_id(), Extent { lo, hi }, ne[2], sw[2])
    }

    pub(crate) fn take_area_id(&mut self) -> u32 {
        let id = self.next_area_id;
        self.next_area_id = id.wrapping_add(1);
        id
    }

    /// Adds an area at the end of the list and to the lookup grid.
    pub fn add_area(&mut self, area: NavArea) -> AreaId {
        let id = self.push_area(area);
        self.add_to_grid(&[id]);
        id
    }

    /// Adds an area to the list only. The lookups do not find it yet.
    pub(crate) fn push_area(&mut self, area: NavArea) -> AreaId {
        let id = AreaId::new(self.areas.len());
        self.areas.push(Some(area));
        self.order.push(id);
        id
    }

    /// for each area in turn.
    pub(crate) fn add_to_grid(&mut self, ids: &[AreaId]) {
        if !self.grid.is_allocated() {
            self.grid.initialize([0.0; 2], [0.0; 2]);
        }
        let areas = &self.areas;
        let extent = |id: AreaId| areas[id.index()].as_ref().map(|area| (id, area.extent));
        self.grid.add(ids.iter().copied().filter_map(extent));
        for &id in ids {
            let key = hash_key(self[id].id);
            let next = self.hash[key].replace(id);
            let area = self.area_mut(id);
            area.next_hash = next;
            area.prev_hash = None;
            if let Some(next) = next {
                self.area_mut(next).prev_hash = Some(id);
            }
            self.area_count = self.area_count.wrapping_add(1);
        }
    }

    /// Frees one area, and every other area forgets it. Encounters and approach areas keep the dead
    /// id, where the original keeps a dangling pointer.
    pub fn delete_area(&mut self, dead: AreaId) {
        let Some(area) = self.areas.get_mut(dead.index()).and_then(Option::take) else {
            return;
        };
        self.order.retain(|&id| id != dead);
        for other in self.areas.iter_mut().flatten() {
            for side in &mut other.connect {
                side.retain(|&to| to != Some(dead));
            }
            other.overlap.retain(|&id| id != dead);
        }
        for id in area.ladders.iter().flatten() {
            self.ladders[id.index()].forget(dead);
        }

        self.grid.remove(dead);
        match area.prev_hash {
            Some(prev) => self.area_mut(prev).next_hash = area.next_hash,
            None => self.hash[hash_key(area.id)] = area.next_hash,
        }
        if let Some(next) = area.next_hash {
            self.area_mut(next).prev_hash = area.prev_hash;
        }
        self.area_count = self.area_count.wrapping_sub(1);
    }

    /// The encounters go too. The next spot gets the number 0.
    pub fn destroy_hiding_spots(&mut self) {
        self.spots.clear();
        for area in self.areas.iter_mut().flatten() {
            area.hiding_spots.clear();
            area.encounters.clear();
        }
        self.next_spot_id = 0;
    }

    pub fn destroy(&mut self) {
        *self = NavMesh {
            next_area_id: self.next_area_id,
            next_spot_id: 0,
            directory: std::mem::take(&mut self.directory),
            ..NavMesh::default()
        };
    }

    /// Forgets what map learning analysed.
    pub fn strip(&mut self) {
        for area in self.areas.iter_mut().flatten() {
            area.approach.clear();
            area.encounters.clear();
        }
    }
}

/// How areas connect.
impl NavMesh {
    pub fn connect(&mut self, from: AreaId, to: AreaId, dir: NavDir) {
        let side = &mut self.area_mut(from).connect[dir as usize];
        if !side.contains(&Some(to)) {
            side.push(Some(to));
        }
    }

    /// in every direction.
    pub fn disconnect(&mut self, from: AreaId, to: AreaId) {
        for side in &mut self.area_mut(from).connect {
            side.retain(|&area| area != Some(to));
        }
    }

    /// `None` checks all sides, the tops of the ladders up and the bottoms of those down.
    pub fn is_connected(&self, from: AreaId, to: AreaId, dir: Option<NavDir>) -> bool {
        if from == to {
            return true;
        }
        let area = &self[from];
        let target = Some(to);
        if let Some(dir) = dir {
            return area.connect[dir as usize].contains(&target);
        }
        let [up, down] = [LadderDirection::Up, LadderDirection::Down]
            .map(|dir| area.ladders[dir as usize].iter().map(|&id| &self[id]));
        area.connect.iter().any(|side| side.contains(&target))
            || up.into_iter().any(|ladder| ladder.tops().contains(&target))
            || down.into_iter().any(|ladder| ladder.bottom_area == target)
    }

    /// True when no area on that side leads back. A missing area crashes the original. Here it does
    /// not lead back.
    pub fn is_edge(&self, area: AreaId, dir: NavDir) -> bool {
        let side = self[area].connect[dir as usize].iter().flatten();
        !side
            .into_iter()
            .any(|&next| self.is_connected(next, area, Some(dir.opposite())))
    }

    pub fn random_adjacent_area(
        &self,
        area: AreaId,
        dir: NavDir,
        world: &mut dyn NavWorld,
    ) -> Option<AreaId> {
        let side = &self[area].connect[dir as usize];
        let which = world.random_long(0, side.len() as i32 - 1);
        *side.get(usize::try_from(which).ok()?)?
    }

    /// How much higher the centre of `to` is, not rounded.
    pub fn height_change(&self, from: AreaId, to: AreaId) -> f64 {
        let center_z = |area: &NavArea| area.z_at(area.center[0], area.center[1]);
        center_z(&self[to]) - center_z(&self[from])
    }

    /// The point (x, y) to cross from `area` to the adjacent area `to`, closest to `from`.
    pub fn closest_point_in_portal(
        &self,
        area: AreaId,
        to: AreaId,
        dir: NavDir,
        from: Vec3,
    ) -> [f32; 2] {
        let ends = match dir {
            NavDir::North | NavDir::South => [NavDir::West, NavDir::East],
            NavDir::East | NavDir::West => [NavDir::North, NavDir::South],
        };
        let edges = ends.map(|end| self.is_edge(to, end));
        self[area].clamp_to_portal(&self[to], dir, from, edges)
    }

    /// True when the point is on or above the area, with no overlapping area in between.
    pub fn contains(&self, area: AreaId, pos: Vec3) -> bool {
        let area = &self[area];
        if !area.is_overlapping_point(pos) {
            return false;
        }
        let our_z = area.z_at(pos[0], pos[1]);
        if our_z > f64::from(pos[2]) {
            return false;
        }
        let our_z = f64::from(our_z as f32);
        let closer = |&id: &AreaId| {
            let other = &self[id];
            let z = other.z_at(pos[0], pos[1]);
            other.is_overlapping_point(pos) && z <= f64::from(pos[2]) && z > our_z
        };
        !area.overlap.iter().any(closer)
    }
}

/// Lookups by position and by number (CNavAreaGrid).
impl NavMesh {
    pub fn is_valid(&self) -> bool {
        self.grid.is_allocated() && self.area_count > 0
    }

    /// GetNavAreaCount.
    pub fn area_count(&self) -> u32 {
        self.area_count
    }

    /// The closest area under the position, at most `beneath_limit` below it. The original default
    /// limit is [`BENEATH_LIMIT`].
    pub fn area_at(&self, pos: Vec3, beneath_limit: f32) -> Option<AreaId> {
        if !self.grid.is_allocated() {
            return None;
        }
        let test = raise(pos, 5.0);
        let mut found = None;
        let mut found_z = -99999999.9;
        for id in self.grid.at(pos[0], pos[1]) {
            let area = &self[id];
            if !area.is_overlapping_point(test) {
                continue;
            }
            let z = area.z_at(test[0], test[1]);
            if z > f64::from(test[2]) || z < f64::from(pos[2]) - f64::from(beneath_limit) {
                continue;
            }
            // Only the best height so far is rounded. This decides between areas of one height.
            if z > found_z {
                found = Some(id);
                found_z = f64::from(z as f32);
            }
        }
        found
    }

    /// The area under the position, or else the closest area that can be seen from there. With
    /// `any_z`, the closest area without that test.
    pub fn nearest_area(&self, pos: Vec3, any_z: bool, world: &mut dyn NavWorld) -> Option<AreaId> {
        if !self.grid.is_allocated() {
            return None;
        }
        if let Some(area) = self.area_at(pos, BENEATH_LIMIT) {
            return Some(area);
        }
        let (ground, _) = ground_height(world, pos)?;
        let source = [pos[0], pos[1], ground + HALF_HUMAN_HEIGHT];

        let mut close = None;
        let mut close_distance = 100_000_000.0;
        for (id, area) in self.areas() {
            let [x, y, _] = area.closest_point(source);
            let [east, south] = [
                f64::from(x) - f64::from(source[0]),
                f64::from(y) - f64::from(source[1]),
            ];
            // The height can only add to the distance, so most areas need no look at it.
            if length_squared([east, south, 0.0]) >= f64::from(close_distance) {
                continue;
            }
            let z = area.z_at(x, y);
            let way = [east, south, z - f64::from(source[2])];
            let distance = length_squared(way);
            if distance >= f64::from(close_distance) || distance.is_nan() {
                continue;
            }
            if !any_z {
                let height = (z + f64::from(HALF_HUMAN_HEIGHT)) as f32;
                let eyes = [x + 0.0, y + 0.0, height];
                let flags = IGNORE_MONSTERS | IGNORE_GLASS;
                if world.trace_line(source, eyes, flags, None).fraction != 1.0 {
                    continue;
                }
            }
            close_distance = distance as f32;
            close = Some(id);
        }
        close
    }

    /// The area with the number `id`. Of two with the same number, the one added last.
    pub fn area_by_number(&self, id: u32) -> Option<AreaId> {
        if id == 0 {
            return None;
        }
        let mut next = self.hash[hash_key(id)];
        while let Some(area) = next {
            if self[area].id == id {
                return Some(area);
            }
            next = self[area].next_hash;
        }
        None
    }

    pub fn place_at(&self, pos: Vec3, world: &mut dyn NavWorld) -> Place {
        let area = self.nearest_area(pos, true, world);
        area.map_or(UNDEFINED_PLACE, |id| self[id].place)
    }
}

/// The default of [`NavMesh::area_at`]: an area further down is not the one we stand on.
pub const BENEATH_LIMIT: f32 = 120.0;

/// ComputeHashKey.
fn hash_key(id: u32) -> usize {
    usize::from(id as u8)
}
