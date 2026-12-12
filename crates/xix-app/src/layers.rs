//! Map layers: one number per cell, drawn as a choropleth.
//!
//! Geography layers are computed from the grid. Simulation layers come from
//! the running model, refreshed with every update. Phase 1 adds layers from
//! the processed 1850 data.

use xix_core::{CellIdx, CellLayer, Grid};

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

    fn unit(self) -> &'static str {
        match self {
            Layer::Latitude | Layer::Longitude => "°",
            Layer::CellArea => "km²",
            Layer::Neighbors => "",
        }
    }

    fn value(self, grid: &Grid, idx: CellIdx) -> f64 {
        match self {
            Layer::Latitude => grid.center(idx).lat(),
            Layer::Longitude => grid.center(idx).lng(),
            Layer::CellArea => grid.area_km2(idx),
            Layer::Neighbors => grid.neighbors(idx).len() as f64,
        }
    }

    fn decimals(self) -> usize {
        match self {
            Layer::Latitude | Layer::Longitude => 2,
            Layer::CellArea | Layer::Neighbors => 0,
        }
    }
}

/// Which layer is shown: a geography layer, or the i-th simulation layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerChoice {
    Geo(Layer),
    Sim(usize),
}

/// A layer's values for every cell, plus their range (for the color scale).
pub struct LayerData {
    pub choice: LayerChoice,
    pub label: String,
    unit: &'static str,
    decimals: usize,
    pub values: Vec<f64>,
    pub min: f64,
    pub max: f64,
}

impl LayerData {
    pub fn geo(layer: Layer, grid: &Grid) -> Self {
        let values = grid.indices().map(|i| layer.value(grid, i)).collect();
        Self::new(
            LayerChoice::Geo(layer),
            layer.label().to_owned(),
            layer.unit(),
            layer.decimals(),
            values,
        )
    }

    pub fn sim(index: usize, layer: &CellLayer) -> Self {
        Self::new(
            LayerChoice::Sim(index),
            layer.name.to_owned(),
            layer.unit,
            layer.decimals,
            layer.values.clone(),
        )
    }

    fn new(
        choice: LayerChoice,
        label: String,
        unit: &'static str,
        decimals: usize,
        values: Vec<f64>,
    ) -> Self {
        let finite = values.iter().copied().filter(|v| v.is_finite());
        let (min, max) = finite.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(v), hi.max(v))
        });
        Self {
            choice,
            label,
            unit,
            decimals,
            values,
            min,
            max,
        }
    }

    /// The value of a cell scaled to `[0, 1]` between the layer's min and max.
    pub fn normalized(&self, idx: CellIdx) -> f32 {
        let span = self.max - self.min;
        let v = self.values.get(idx.index()).copied().unwrap_or(f64::NAN);
        if span > 0.0 && v.is_finite() {
            ((v - self.min) / span) as f32
        } else {
            0.5
        }
    }

    pub fn format(&self, value: f64) -> String {
        format_value(value, self.unit, self.decimals)
    }

    pub fn format_cell(&self, idx: CellIdx) -> String {
        self.values
            .get(idx.index())
            .map_or_else(|| "–".to_owned(), |&v| self.format(v))
    }
}

/// `$12.50`, `41.20°`, `1770 km²`, `0.640 $/day`.
pub fn format_value(value: f64, unit: &str, decimals: usize) -> String {
    match unit {
        "$" => format!("${value:.decimals$}"),
        "" | "°" => format!("{value:.decimals$}{unit}"),
        _ => format!("{value:.decimals$} {unit}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_units() {
        assert_eq!(format_value(12.5, "$", 2), "$12.50");
        assert_eq!(format_value(41.2, "°", 2), "41.20°");
        assert_eq!(format_value(1770.4, "km²", 0), "1770 km²");
        assert_eq!(format_value(3.0, "", 0), "3");
    }
}
