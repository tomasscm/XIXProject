//! Map layers: one number per cell, drawn as a choropleth.
//!
//! Three families: geography computed from the grid, base data loaded from
//! the ETL (the 1850 census), and live layers from the running model.

use xix_core::base::{CellData, LAND_AREA, Regions, VarKind};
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

/// Which layer is shown: a geography layer, the i-th base-data variable, or
/// the i-th simulation layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerChoice {
    Geo(Layer),
    Base(usize),
    Sim(usize),
}

/// How values map to colors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scale {
    Linear,
    /// For skewed positive values (densities run from 0.01 to 10,000 people
    /// per km²): equal color steps for equal ratios.
    Log,
}

/// A layer's values for every cell, plus their range (for the color scale).
pub struct LayerData {
    pub choice: LayerChoice,
    pub label: String,
    unit: String,
    /// `None`: pick decimals from each value's size.
    decimals: Option<usize>,
    pub values: Vec<f64>,
    pub min: f64,
    pub max: f64,
    pub scale: Scale,
    /// Some cells have no data (`NaN`).
    pub has_missing: bool,
}

impl LayerData {
    pub fn geo(layer: Layer, grid: &Grid) -> Self {
        let values = grid.indices().map(|i| layer.value(grid, i)).collect();
        Self::new(
            LayerChoice::Geo(layer),
            layer.label().to_owned(),
            layer.unit().to_owned(),
            Some(layer.decimals()),
            values,
            Scale::Linear,
        )
    }

    pub fn sim(index: usize, layer: &CellLayer) -> Self {
        Self::new(
            LayerChoice::Sim(index),
            layer.name.to_owned(),
            layer.unit.to_owned(),
            Some(layer.decimals),
            layer.values.clone(),
            Scale::Linear,
        )
    }

    /// The `index`-th base variable, as map values: densities per km² of
    /// land for counts and totals, the values themselves for rates and
    /// shares. With `by_region`, each cell shows its whole region's value.
    pub fn base(
        index: usize,
        data: &CellData,
        regions: &Regions,
        grid: &Grid,
        by_region: bool,
    ) -> Self {
        let var = &data.variables()[index];
        let info = &var.info;
        let values: Vec<f64> = if by_region {
            let per_region = regions.map_values(data, var);
            grid.indices()
                .map(|c| regions.of(c).map_or(f64::NAN, |r| per_region[r.index()]))
                .collect()
        } else {
            grid.indices()
                .map(|c| data.map_value(var, c).unwrap_or(f64::NAN))
                .collect()
        };
        let density = info.kind == VarKind::Extensive && info.name != LAND_AREA;
        let unit = display_unit(&info.unit);
        let (label, unit) = if density {
            (format!("{} per km²", info.label), per_km2(unit))
        } else {
            (info.label.clone(), unit.to_owned())
        };
        let label = if by_region {
            format!("{label}, by state")
        } else {
            label
        };
        let scale = if density { Scale::Log } else { Scale::Linear };
        Self::new(LayerChoice::Base(index), label, unit, None, values, scale)
    }

    fn new(
        choice: LayerChoice,
        label: String,
        unit: String,
        decimals: Option<usize>,
        values: Vec<f64>,
        scale: Scale,
    ) -> Self {
        let (min, max) = match scale {
            Scale::Linear => values
                .iter()
                .copied()
                .filter(|v| v.is_finite())
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
                    (lo.min(v), hi.max(v))
                }),
            Scale::Log => log_range(&values),
        };
        let has_missing = values.iter().any(|v| v.is_nan());
        Self {
            choice,
            label,
            unit,
            decimals,
            values,
            min,
            max,
            scale,
            has_missing,
        }
    }

    /// A cell's value scaled to `[0, 1]` along the color ramp, or `None`
    /// where there is no data.
    pub fn normalized(&self, idx: CellIdx) -> Option<f32> {
        let v = self.values.get(idx.index()).copied().unwrap_or(f64::NAN);
        if v.is_nan() {
            return None;
        }
        Some(self.position(v))
    }

    /// Where `v` sits on the color ramp, in `[0, 1]`.
    pub fn position(&self, v: f64) -> f32 {
        let (lo, hi, v) = match self.scale {
            Scale::Linear => (self.min, self.max, v),
            Scale::Log if v <= 0.0 => return 0.0,
            Scale::Log => (self.min.ln(), self.max.ln(), v.ln()),
        };
        let span = hi - lo;
        if span > 0.0 && v.is_finite() {
            ((v - lo) / span).clamp(0.0, 1.0) as f32
        } else {
            0.5
        }
    }

    /// The value at position `t` of the ramp (the inverse of `position`),
    /// for legend labels.
    pub fn value_at(&self, t: f64) -> f64 {
        match self.scale {
            Scale::Linear => self.min + t * (self.max - self.min),
            Scale::Log => (self.min.ln() + t * (self.max.ln() - self.min.ln())).exp(),
        }
    }

    pub fn format(&self, value: f64) -> String {
        format_value(
            value,
            &self.unit,
            self.decimals.unwrap_or_else(|| auto_decimals(value)),
        )
    }

    pub fn format_cell(&self, idx: CellIdx) -> String {
        match self.values.get(idx.index()) {
            Some(v) if !v.is_nan() => self.format(*v),
            _ => "no data".to_owned(),
        }
    }
}

/// Share of the smallest positive values a log scale leaves below its range.
const LOG_LOW_TAIL: f64 = 0.02;

/// The range of a log scale: from the 2nd percentile of the positive values
/// to the largest. Taking the true minimum lets a few slivers (a frontier
/// cell holding a corner of a county, at 0.0000001 people per km²) stretch
/// the scale over ten orders of magnitude and flatten everything else.
/// Values below the range, zeros included, get the bottom color.
fn log_range(values: &[f64]) -> (f64, f64) {
    let mut positive: Vec<f64> = values
        .iter()
        .copied()
        .filter(|v| v.is_finite() && *v > 0.0)
        .collect();
    if positive.is_empty() {
        return (f64::INFINITY, f64::NEG_INFINITY);
    }
    // `total_cmp` orders floats totally (no NaN here anyway), so `sort_by`
    // gets the `Ordering` it needs; plain `<` on floats is only partial.
    positive.sort_by(f64::total_cmp);
    let low = ((positive.len() - 1) as f64 * LOG_LOW_TAIL).floor() as usize;
    (positive[low], positive[positive.len() - 1])
}

/// Registry units as shown to people.
pub fn display_unit(unit: &str) -> &str {
    match unit {
        "usd_current" => "$",
        "km2" => "km²",
        "share" => "%",
        "count" => "",
        other => other,
    }
}

fn per_km2(unit: &str) -> String {
    if unit.is_empty() {
        "per km²".to_owned()
    } else {
        format!("{unit}/km²")
    }
}

/// Enough decimals to show two or three significant digits of small values.
pub fn auto_decimals(value: f64) -> usize {
    match value.abs() {
        v if v == 0.0 || v >= 100.0 => 0,
        v if v >= 10.0 => 1,
        v if v >= 1.0 => 2,
        _ => 3,
    }
}

/// `$12.50`, `$3.20/km²`, `41.20°`, `1770 km²`, `48%` (shares are stored as
/// fractions), `12.5 persons/km²`, and thousands separators on big numbers.
pub fn format_value(value: f64, unit: &str, decimals: usize) -> String {
    if value.is_nan() {
        return "no data".to_owned();
    }
    if let Some(rest) = unit.strip_prefix('$') {
        let sign = if value < 0.0 { "-" } else { "" };
        return format!("{sign}${}{rest}", grouped(value.abs(), decimals));
    }
    match unit {
        "%" => format!("{:.0}%", value * 100.0),
        "" | "°" => format!("{}{unit}", grouped(value, decimals)),
        _ => format!("{} {unit}", grouped(value, decimals)),
    }
}

/// `1234567.891` with 2 decimals → `1,234,567.89`.
fn grouped(value: f64, decimals: usize) -> String {
    let text = format!("{:.decimals$}", value.abs());
    let (int, frac) = text
        .split_once('.')
        .map_or((text.as_str(), None), |(i, f)| (i, Some(f)));
    let mut out = String::new();
    for (i, ch) in int.chars().enumerate() {
        if i > 0 && (int.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if let Some(f) = frac {
        out.push('.');
        out.push_str(f);
    }
    if value < 0.0 { format!("-{out}") } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_units() {
        assert_eq!(format_value(12.5, "$", 2), "$12.50");
        assert_eq!(format_value(3.2, "$/km²", 2), "$3.20/km²");
        assert_eq!(format_value(41.2, "°", 2), "41.20°");
        assert_eq!(format_value(1770.4, "km²", 0), "1,770 km²");
        assert_eq!(format_value(3.0, "", 0), "3");
        assert_eq!(format_value(0.486, "%", 0), "49%");
        assert_eq!(
            format_value(23_191_876.0, "persons", 0),
            "23,191,876 persons"
        );
        assert_eq!(format_value(-1234.5, "$", 1), "-$1,234.5");
        assert_eq!(format_value(f64::NAN, "$", 1), "no data");
    }

    #[test]
    fn log_scale_positions() {
        let layer = LayerData::new(
            LayerChoice::Base(0),
            "x".into(),
            String::new(),
            None,
            vec![0.0, 1.0, 10.0, 100.0, f64::NAN],
            Scale::Log,
        );
        assert_eq!(
            (layer.min, layer.max),
            (1.0, 100.0),
            "zeros are below the range"
        );
        assert_eq!(layer.normalized(CellIdx(0)), Some(0.0));
        assert_eq!(layer.normalized(CellIdx(2)), Some(0.5));
        assert_eq!(layer.normalized(CellIdx(4)), None, "no data");
        assert!((layer.value_at(0.5) - 10.0).abs() < 1e-9);
        assert!(layer.has_missing);
    }

    #[test]
    fn log_scale_ignores_the_smallest_slivers() {
        // One sliver at 1e-7 among 99 values from 1 to 99.
        let mut values: Vec<f64> = (1..100).map(f64::from).collect();
        values.push(1e-7);
        let (lo, hi) = log_range(&values);
        assert_eq!((lo, hi), (1.0, 99.0), "the sliver is below the range");
    }
}
