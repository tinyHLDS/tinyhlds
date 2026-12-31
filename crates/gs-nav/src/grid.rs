//! The lookup of areas by position. Each cell lists the areas that reach into it.

use crate::geom::{to_int, Extent};
use crate::mesh::AreaId;

/// `m_cellSize`.
const CELL_SIZE: f32 = 300.0;
/// Above these limits a corrupt file would make the original allocate gigabytes. The grid then
/// tests every area instead. The answers are the same, only slower. A real map stays far below:
/// 65536 cells are 76800 units on a side.
const MAX_CELLS: i64 = 1 << 16;
const MAX_ENTRIES: u64 = 1 << 22;

/// The cells an area covers, the borders included.
#[derive(Clone, Copy, Debug)]
struct CellRange {
    lo: [i32; 2],
    hi: [i32; 2],
}

impl CellRange {
    fn has(&self, cell: [i32; 2]) -> bool {
        (0..2).all(|i| self.lo[i] <= cell[i] && cell[i] <= self.hi[i])
    }

    fn cells(&self) -> impl Iterator<Item = [i32; 2]> {
        let (lo, hi) = (self.lo, self.hi);
        (lo[1]..=hi[1]).flat_map(move |y| (lo[0]..=hi[0]).map(move |x| [x, y]))
    }

    fn count(&self) -> u64 {
        let side = |i: usize| (i64::from(self.hi[i]) - i64::from(self.lo[i]) + 1).max(0) as u64;
        side(0).saturating_mul(side(1))
    }
}

/// CNavAreaGrid without the id lookup, which [`crate::NavMesh`] keeps.
#[derive(Debug, Default)]
pub(crate) struct Grid {
    /// False until `initialize`, as a null `m_grid`.
    allocated: bool,
    min: [f32; 2],
    size: [i32; 2],
    /// Every area in the order it was added, which is the order inside a cell.
    members: Vec<(AreaId, CellRange)>,
    /// `entries[starts[c]..starts[c + 1]]` are the areas of cell `c`. Both are empty when the
    /// grid is over a limit.
    starts: Vec<u32>,
    entries: Vec<AreaId>,
}

impl Grid {
    pub fn is_allocated(&self) -> bool {
        self.allocated
    }

    pub fn initialize(&mut self, min: [f32; 2], max: [f32; 2]) {
        let cells = |i: usize| to_int(f64::from((max[i] - min[i]) / CELL_SIZE + 1.0));
        *self = Grid {
            allocated: true,
            min,
            size: [cells(0), cells(1)],
            ..Grid::default()
        };
        self.rebuild();
    }

    pub fn add(&mut self, areas: impl IntoIterator<Item = (AreaId, Extent)>) {
        for (id, extent) in areas {
            let range = CellRange {
                lo: self.cell(extent.lo[0], extent.lo[1]),
                hi: self.cell(extent.hi[0], extent.hi[1]),
            };
            self.members.push((id, range));
        }
        self.rebuild();
    }

    pub fn remove(&mut self, id: AreaId) {
        self.members.retain(|&(member, _)| member != id);
        self.rebuild();
    }

    /// The areas of the cell at (x, y), in the order they were added.
    pub fn at(&self, x: f32, y: f32) -> impl Iterator<Item = AreaId> + '_ {
        let cell = self.cell(x, y);
        let (entries, members) = match self.slot(cell) {
            Some(slot) => {
                let range = self.starts[slot] as usize..self.starts[slot + 1] as usize;
                (&self.entries[range], &[][..])
            }
            None => (&[][..], &self.members[..]),
        };
        let scanned = members.iter().filter(move |(_, range)| range.has(cell));
        entries.iter().copied().chain(scanned.map(|&(id, _)| id))
    }

    /// WorldToGridX and WorldToGridY: positions outside land in the border cells.
    fn cell(&self, x: f32, y: f32) -> [i32; 2] {
        let along = |v: f32, i: usize| {
            let cell = to_int((f64::from(v) - f64::from(self.min[i])) / f64::from(CELL_SIZE));
            if cell < 0 {
                0
            } else if cell >= self.size[i] {
                self.size[i].wrapping_sub(1)
            } else {
                cell
            }
        };
        [along(x, 0), along(y, 1)]
    }

    /// The index of a cell in `starts`. `None` when the grid is over a limit.
    fn slot(&self, cell: [i32; 2]) -> Option<usize> {
        let slot = || cell[0] as usize + cell[1] as usize * self.size[0] as usize;
        (!self.starts.is_empty()).then(slot)
    }

    fn rebuild(&mut self) {
        self.starts.clear();
        self.entries.clear();
        let [x, y] = self.size.map(i64::from);
        let entries = self.members.iter().map(|(_, range)| range.count());
        let entries = entries.fold(0, u64::saturating_add);
        if x < 1 || y < 1 || x.saturating_mul(y) > MAX_CELLS || entries > MAX_ENTRIES {
            return;
        }

        // Count into the slot after each cell, sum up, then fill from the front.
        let width = x as usize;
        let slot = |[x, y]: [i32; 2]| x as usize + y as usize * width;
        self.starts.resize(width * y as usize + 1, 0);
        for cell in self.members.iter().flat_map(|(_, range)| range.cells()) {
            self.starts[slot(cell) + 1] += 1;
        }
        for i in 1..self.starts.len() {
            self.starts[i] += self.starts[i - 1];
        }
        let Some(&(first, _)) = self.members.first() else {
            return;
        };
        self.entries.resize(entries as usize, first);
        let mut next = self.starts.clone();
        for &(id, range) in &self.members {
            for cell in range.cells() {
                let at = &mut next[slot(cell)];
                self.entries[*at as usize] = id;
                *at += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CNavAreaGrid::GetNavArea: a point just left of a cell border is not rounded onto it.
    #[test]
    fn a_point_just_before_a_border_is_in_the_cell_before_it() {
        let mut grid = Grid::default();
        grid.initialize([-300.0; 2], [300.0; 2]);
        assert_eq!(grid.cell(-1e-6, 0.0), [0, 1]);
    }
}
