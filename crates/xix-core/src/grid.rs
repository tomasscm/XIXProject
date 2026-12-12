//! The hex grid: which H3 cells exist in the world and how they connect.
//!
//! H3 identifies every hexagon on Earth with a 64-bit [`CellIndex`]. Those ids
//! are sparse and not contiguous, so the simulation gives each cell in the world
//! a dense [`CellIdx`] (0, 1, 2, ...). Per-cell data then lives in plain
//! `Vec`s indexed by `CellIdx`, which is fast and cache-friendly.

use std::collections::HashMap;

use geo::Polygon;
use h3o::geom::{ContainmentMode, TilerBuilder};
use h3o::{Boundary, CellIndex, LatLng, Resolution};
use serde::{Deserialize, Serialize};

/// Dense index of a cell inside a [`Grid`], in `0..grid.len()`.
///
/// A "newtype" around `u32`: it costs nothing at runtime, but the compiler
/// stops us from mixing it up with other integers (a household id, a year...).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CellIdx(pub u32);

impl CellIdx {
    /// The index as a `usize`, for indexing into per-cell `Vec`s.
    #[inline]
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// Everything that can go wrong while building a grid.
#[derive(Debug, thiserror::Error)]
pub enum GridError {
    #[error("invalid outline geometry: {0}")]
    InvalidGeometry(#[from] h3o::error::InvalidGeometry),
    #[error("the grid would contain no cells")]
    Empty,
    #[error("cells have mixed resolutions ({0} and {1})")]
    MixedResolution(Resolution, Resolution),
    #[error("too many cells for a u32 index: {0}")]
    TooManyCells(usize),
}

/// The set of cells that make up the simulated world, with cached geometry and
/// adjacency.
#[derive(Debug, Clone)]
pub struct Grid {
    resolution: Resolution,
    /// H3 ids, sorted, so `CellIdx(i)` is `cells[i]`.
    cells: Vec<CellIndex>,
    lookup: HashMap<CellIndex, CellIdx>,
    centers: Vec<LatLng>,
    areas_km2: Vec<f64>,
    /// Adjacency in "compressed sparse row" form: the neighbors of cell `i` are
    /// `neighbor_list[neighbor_offsets[i]..neighbor_offsets[i + 1]]`. One flat
    /// allocation instead of one `Vec` per cell.
    neighbor_offsets: Vec<u32>,
    neighbor_list: Vec<CellIdx>,
}

impl Grid {
    /// Builds a grid from an explicit set of H3 cells (duplicates are ignored).
    pub fn from_cells(cells: impl IntoIterator<Item = CellIndex>) -> Result<Self, GridError> {
        let mut cells: Vec<CellIndex> = cells.into_iter().collect();
        cells.sort_unstable();
        cells.dedup();

        let first = *cells.first().ok_or(GridError::Empty)?;
        let resolution = first.resolution();
        if let Some(other) = cells.iter().find(|c| c.resolution() != resolution) {
            return Err(GridError::MixedResolution(resolution, other.resolution()));
        }
        if u32::try_from(cells.len()).is_err() {
            return Err(GridError::TooManyCells(cells.len()));
        }

        let lookup: HashMap<CellIndex, CellIdx> = cells
            .iter()
            .enumerate()
            .map(|(i, &cell)| (cell, CellIdx(i as u32)))
            .collect();
        let centers = cells.iter().map(|&c| LatLng::from(c)).collect();
        let areas_km2 = cells.iter().map(|&c| c.area_km2()).collect();

        let mut neighbor_offsets = Vec::with_capacity(cells.len() + 1);
        let mut neighbor_list = Vec::with_capacity(cells.len() * 6);
        neighbor_offsets.push(0);
        for &cell in &cells {
            // `grid_disk(1)` returns the cell itself plus its ring of neighbors.
            let disk: Vec<CellIndex> = cell.grid_disk(1);
            let mut ring: Vec<CellIdx> = disk
                .into_iter()
                .filter(|&n| n != cell)
                .filter_map(|n| lookup.get(&n).copied())
                .collect();
            ring.sort_unstable();
            neighbor_list.extend(ring);
            neighbor_offsets.push(neighbor_list.len() as u32);
        }

        Ok(Self {
            resolution,
            cells,
            lookup,
            centers,
            areas_km2,
            neighbor_offsets,
            neighbor_list,
        })
    }

    /// Builds a grid from outline polygons in degrees (x = longitude,
    /// y = latitude). A cell is included when its center lies inside a polygon.
    pub fn from_polygons(
        polygons: impl IntoIterator<Item = Polygon<f64>>,
        resolution: Resolution,
    ) -> Result<Self, GridError> {
        let mut tiler = TilerBuilder::new(resolution)
            .containment_mode(ContainmentMode::ContainsCentroid)
            .build();
        for polygon in polygons {
            tiler.add(polygon)?;
        }
        Self::from_cells(tiler.into_coverage())
    }

    pub fn resolution(&self) -> Resolution {
        self.resolution
    }

    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// Iterates over all dense indices `0..len`.
    pub fn indices(&self) -> impl Iterator<Item = CellIdx> + use<> {
        (0..self.cells.len() as u32).map(CellIdx)
    }

    /// The H3 id of a cell.
    pub fn h3(&self, idx: CellIdx) -> CellIndex {
        self.cells[idx.index()]
    }

    /// The dense index of an H3 cell, if it belongs to this grid.
    pub fn idx_of(&self, cell: CellIndex) -> Option<CellIdx> {
        self.lookup.get(&cell).copied()
    }

    /// The cell containing a point, if that cell belongs to this grid.
    pub fn locate(&self, point: LatLng) -> Option<CellIdx> {
        self.idx_of(point.to_cell(self.resolution))
    }

    pub fn center(&self, idx: CellIdx) -> LatLng {
        self.centers[idx.index()]
    }

    pub fn area_km2(&self, idx: CellIdx) -> f64 {
        self.areas_km2[idx.index()]
    }

    pub fn total_area_km2(&self) -> f64 {
        self.areas_km2.iter().sum()
    }

    /// The neighbors of a cell that are part of this grid (at most 6; fewer on
    /// the edge of the map).
    pub fn neighbors(&self, idx: CellIdx) -> &[CellIdx] {
        let start = self.neighbor_offsets[idx.index()] as usize;
        let end = self.neighbor_offsets[idx.index() + 1] as usize;
        &self.neighbor_list[start..end]
    }

    /// The polygon of a cell (usually 6 vertices, sometimes more near the
    /// icosahedron edges H3 is built on).
    pub fn boundary(&self, idx: CellIdx) -> Boundary {
        self.h3(idx).boundary()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use geo::{LineString, polygon};

    /// A 4°×4° box over Ohio/Indiana.
    fn midwest_box() -> Polygon<f64> {
        polygon![
            (x: -87.0, y: 38.0),
            (x: -83.0, y: 38.0),
            (x: -83.0, y: 42.0),
            (x: -87.0, y: 42.0),
            (x: -87.0, y: 38.0),
        ]
    }

    #[test]
    fn box_produces_plausible_cell_count() {
        let grid = Grid::from_polygons([midwest_box()], Resolution::Four).unwrap();
        // About 4° × 4° ≈ 380 km × 445 km ≈ 170,000 km², at ~1,770 km² per cell.
        let n = grid.len();
        assert!((70..130).contains(&n), "got {n} cells");
        let area = grid.total_area_km2();
        assert!((140_000.0..200_000.0).contains(&area), "got {area} km²");
    }

    #[test]
    fn neighbors_are_symmetric_and_bounded() {
        let grid = Grid::from_polygons([midwest_box()], Resolution::Four).unwrap();
        for a in grid.indices() {
            let ns = grid.neighbors(a);
            assert!(ns.len() <= 6);
            assert!(!ns.contains(&a), "a cell is not its own neighbor");
            for &b in ns {
                assert!(
                    grid.neighbors(b).contains(&a),
                    "{a:?} -> {b:?} not symmetric"
                );
            }
        }
        // Interior cells have all six neighbors.
        assert!(grid.indices().any(|i| grid.neighbors(i).len() == 6));
    }

    #[test]
    fn locate_finds_cell_from_its_center() {
        let grid = Grid::from_polygons([midwest_box()], Resolution::Four).unwrap();
        for i in grid.indices() {
            assert_eq!(grid.locate(grid.center(i)), Some(i));
        }
        let far_away = LatLng::new(0.0, 0.0).unwrap();
        assert_eq!(grid.locate(far_away), None);
    }

    #[test]
    fn rejects_empty_and_mixed_resolutions() {
        assert!(matches!(Grid::from_cells([]), Err(GridError::Empty)));

        let p = LatLng::new(40.0, -85.0).unwrap();
        let mixed = [p.to_cell(Resolution::Four), p.to_cell(Resolution::Five)];
        assert!(matches!(
            Grid::from_cells(mixed),
            Err(GridError::MixedResolution(..))
        ));
    }

    #[test]
    fn rejects_invalid_polygon() {
        let bad = Polygon::new(LineString::from(vec![(f64::NAN, 0.0), (1.0, 1.0)]), vec![]);
        assert!(Grid::from_polygons([bad], Resolution::Four).is_err());
    }
}
