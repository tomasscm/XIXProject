//! Map layers: one number per cell, drawn as a choropleth.
//!
//! Phase 0 only has layers computed from the grid itself. Phase 1 adds layers
//! from the processed 1850 data (population, elevation, land use...).

use xix_core::{CellIdx, Grid};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Latitude,
    Longitude,
    CellArea,
    Neighbors,
}

impl Layer {
    pub const ALL: [Layer; 4] = [
        Layer::Latitude,
        Layer::Longitude,
        Layer::CellArea,
        Layer::Neighbors,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Layer::Latitude => "Latitude",
            Layer::Longitude => "Longitude",
            Layer::CellArea => "Cell area",
            Layer::Neighbors => "Neighbors in grid",
        }
    }

    pub fn unit(self) -> &'static str {
        match self {
            Layer::Latitude | Layer::Longitude => "°",
            Layer::CellArea => "km²",
            Layer::Neighbors => "",
        }
    }

    pub fn value(self, grid: &Grid, idx: CellIdx) -> f64 {
        match self {
            Layer::Latitude => grid.center(idx).lat(),
            Layer::Longitude => grid.center(idx).lng(),
            Layer::CellArea => grid.area_km2(idx),
            Layer::Neighbors => grid.neighbors(idx).len() as f64,
        }
    }

    /// How many decimals to show for this layer's values.
    pub fn decimals(self) -> usize {
        match self {
            Layer::Latitude | Layer::Longitude => 2,
            Layer::CellArea | Layer::Neighbors => 0,
        }
    }
}

/// A layer's values for every cell, plus their range (for the color scale).
pub struct LayerData {
    pub layer: Layer,
    pub values: Vec<f64>,
    pub min: f64,
    pub max: f64,
}

impl LayerData {
    pub fn compute(layer: Layer, grid: &Grid) -> Self {
        let values: Vec<f64> = grid.indices().map(|i| layer.value(grid, i)).collect();
        let min = values.iter().copied().fold(f64::INFINITY, f64::min);
        let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        Self {
            layer,
            values,
            min,
            max,
        }
    }

    /// The value of a cell scaled to `[0, 1]` between the layer's min and max.
    pub fn normalized(&self, idx: CellIdx) -> f32 {
        let span = self.max - self.min;
        if span > 0.0 {
            ((self.values[idx.index()] - self.min) / span) as f32
        } else {
            0.5
        }
    }

    pub fn format(&self, value: f64) -> String {
        let unit = self.layer.unit();
        let sep = if unit.is_empty() || unit == "°" {
            ""
        } else {
            " "
        };
        format!("{value:.*}{sep}{unit}", self.layer.decimals())
    }
}
