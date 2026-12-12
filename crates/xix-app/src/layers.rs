//! Map layers: one number per cell, drawn as a choropleth.
//!
//! Four families: geography computed from the grid, base data loaded from
//! the ETL (the 1850 census, terrain), the political map, and live layers
//! from the running model.

use xix_core::base::{CellData, LAND_AREA, Regions, VarKind};

use crate::{colors, terrain};
use xix_core::{CellIdx, CellLayer, Grid};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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

/// Which layer is shown: a geography layer, the i-th base-data variable,
/// the regions, or the i-th simulation layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LayerChoice {
    Geo(Layer),
    Base(usize),
    Political,
    Sim(usize),
}

/// How a layer's classes become colors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// Classes cut from the data, on the viridis ramp.
    Sequential,
    /// Fixed elevation bands with hypsometric tints, and relief shading.
    Hypsometric,
    /// Values are region indices; each region gets its political color.
    Political,
}

/// How values map to colors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scale {
    Linear,
    /// For skewed positive values (densities run from 0.01 to 10,000 people
    /// per km²): equal color steps for equal ratios.
    Log,
}

/// How a layer's values are cut into classes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Classes {
    /// Ten classes of equal width, on the layer's scale (equal ratios on a
    /// log scale). Colors keep their meaning across the map.
    EqualSteps,
    /// Ten classes holding a tenth of the cells each: the most contrast,
    /// but neighboring colors may be close in value.
    Deciles,
}

impl Classes {
    pub fn label(self, scale: Scale) -> &'static str {
        match (self, scale) {
            (Classes::EqualSteps, Scale::Linear) => "Equal steps",
            (Classes::EqualSteps, Scale::Log) => "Equal steps (log)",
            (Classes::Deciles, _) => "Deciles",
        }
    }
}

/// A layer's values for every cell, cut into at most ten classes.
pub struct LayerData {
    pub choice: LayerChoice,
    pub label: String,
    unit: String,
    /// `None`: pick decimals from each value's size.
    decimals: Option<usize>,
    pub values: Vec<f64>,
    pub style: Style,
    pub scale: Scale,
    /// Upper bounds of every class but the last, ascending: a value `v` is in
    /// class `breaks.partition_point(|b| b <= v)`. Empty when all values are
    /// equal (one class).
    pub breaks: Vec<f64>,
    /// Cells in each class (`breaks.len() + 1` entries).
    pub counts: Vec<usize>,
    /// Some cells have no data (`NaN`).
    pub has_missing: bool,
}

impl LayerData {
    pub fn geo(layer: Layer, grid: &Grid, classes: Classes) -> Self {
        let values = grid.indices().map(|i| layer.value(grid, i)).collect();
        Self::new(
            LayerChoice::Geo(layer),
            layer.label().to_owned(),
            layer.unit().to_owned(),
            Some(layer.decimals()),
            values,
            Scale::Linear,
            classes,
        )
    }

    /// The regions, as region indices (`NaN` for cells in none).
    pub fn political(regions: &Regions, grid: &Grid, year: i32) -> Self {
        let values = grid
            .indices()
            .map(|c| regions.of(c).map_or(f64::NAN, |r| r.index() as f64))
            .collect();
        Self {
            choice: LayerChoice::Political,
            label: format!("States and territories, {year}"),
            unit: String::new(),
            decimals: Some(0),
            values,
            style: Style::Political,
            scale: Scale::Linear,
            breaks: Vec::new(),
            counts: vec![0],
            has_missing: false,
        }
    }

    pub fn sim(index: usize, layer: &CellLayer, classes: Classes) -> Self {
        Self::new(
            LayerChoice::Sim(index),
            layer.name.to_owned(),
            layer.unit.to_owned(),
            Some(layer.decimals),
            layer.values.clone(),
            Scale::Linear,
            classes,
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
        classes: Classes,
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
        let mut layer = Self::new(
            LayerChoice::Base(index),
            label,
            unit,
            None,
            values,
            scale,
            classes,
        );
        // Elevation keeps fixed bands, so a color always means one height.
        if info.name == terrain::ELEVATION && !by_region {
            layer.style = Style::Hypsometric;
            layer.set_breaks(terrain::BANDS_M.to_vec());
        }
        layer
    }

    fn new(
        choice: LayerChoice,
        label: String,
        unit: String,
        decimals: Option<usize>,
        values: Vec<f64>,
        scale: Scale,
        classes: Classes,
    ) -> Self {
        let breaks = class_breaks(&values, scale, classes);
        let has_missing = values.iter().any(|v| v.is_nan());
        let mut layer = Self {
            choice,
            label,
            unit,
            decimals,
            values,
            style: Style::Sequential,
            scale,
            breaks: Vec::new(),
            counts: Vec::new(),
            has_missing,
        };
        layer.set_breaks(breaks);
        layer
    }

    /// Sets the class breaks and recounts the cells in each class.
    fn set_breaks(&mut self, breaks: Vec<f64>) {
        let mut counts = vec![0; breaks.len() + 1];
        for v in self.values.iter().filter(|v| !v.is_nan()) {
            counts[breaks.partition_point(|b| b <= v)] += 1;
        }
        self.breaks = breaks;
        self.counts = counts;
    }

    /// Whether the user can choose how classes are cut (not for fixed bands
    /// or regions).
    pub fn has_class_choice(&self) -> bool {
        self.style == Style::Sequential
    }

    /// A class's color.
    pub fn class_color(&self, class: usize, dark_mode: bool) -> colors::Color32 {
        match self.style {
            Style::Hypsometric => colors::terrain(class),
            _ => colors::class_color(class, self.n_classes(), dark_mode),
        }
    }

    /// Number of classes (at most ten).
    pub fn n_classes(&self) -> usize {
        self.breaks.len() + 1
    }

    /// A cell's class (0 = lowest), or `None` where there is no data.
    pub fn class_of(&self, idx: CellIdx) -> Option<usize> {
        let v = self.values.get(idx.index()).copied().unwrap_or(f64::NAN);
        // `partition_point` is a binary search: the number of breaks `<= v`.
        (!v.is_nan()).then(|| self.breaks.partition_point(|b| *b <= v))
    }

    /// The legend text for a class: "below 2.5", "2.5 – 5", "40 and up".
    pub fn class_label(&self, class: usize) -> String {
        let n = |v: f64| self.format_break(v);
        let last = self.breaks.len();
        match (class, last) {
            (_, 0) => "all values".to_owned(),
            (0, _) => format!("below {}", n(self.breaks[0])),
            (c, l) if c >= l => format!("{} and up", n(self.breaks[l - 1])),
            (c, _) => format!("{} – {}", n(self.breaks[c - 1]), n(self.breaks[c])),
        }
    }

    /// The layer's unit for the legend heading ("" if none).
    pub fn unit(&self) -> &str {
        &self.unit
    }

    pub fn format(&self, value: f64) -> String {
        format_value(value, &self.unit, self.decimals(value))
    }

    /// A class break for the legend: two significant digits, no trailing
    /// zeros, no unit (the heading shows it) except `$` and `%`, which change
    /// how the number is written.
    fn format_break(&self, value: f64) -> String {
        let unit = if self.unit.starts_with('$') {
            "$"
        } else if self.unit == "%" {
            "%"
        } else {
            ""
        };
        let text = format_value(value, unit, sig_decimals(value));
        if text.contains('.') {
            text.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            text
        }
    }

    fn decimals(&self, value: f64) -> usize {
        self.decimals.unwrap_or_else(|| auto_decimals(value))
    }

    pub fn format_cell(&self, idx: CellIdx) -> String {
        match self.values.get(idx.index()) {
            Some(v) if !v.is_nan() => self.format(*v),
            _ => "no data".to_owned(),
        }
    }
}

/// The class breaks for `values` (see [`LayerData::breaks`]).
fn class_breaks(values: &[f64], scale: Scale, classes: Classes) -> Vec<f64> {
    let n = colors::MAX_CLASSES;
    let mut finite: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if finite.is_empty() {
        return Vec::new();
    }
    finite.sort_by(f64::total_cmp);
    let mut breaks: Vec<f64> = match classes {
        Classes::EqualSteps => {
            let (lo, hi) = match scale {
                Scale::Linear => (finite[0], finite[finite.len() - 1]),
                Scale::Log => log_range(&finite),
            };
            if !(lo.is_finite() && hi > lo) {
                return Vec::new();
            }
            (1..n)
                .map(|k| {
                    let t = k as f64 / n as f64;
                    match scale {
                        Scale::Linear => lo + t * (hi - lo),
                        Scale::Log => (lo.ln() + t * (hi.ln() - lo.ln())).exp(),
                    }
                })
                .collect()
        }
        // The k-th break is the value a k-tenth of the way through the
        // sorted list.
        Classes::Deciles => (1..n).map(|k| finite[k * finite.len() / n]).collect(),
    };
    // Two significant digits make legend labels that match the boundaries
    // exactly ("below 10", not "below 10.0" for 10.000000001). Ties (many
    // cells with the same value, e.g. zero) and rounding give repeated
    // breaks: merge them, and drop breaks at or below the smallest value,
    // which would leave the lowest class empty.
    for b in &mut breaks {
        *b = round_sig(*b);
    }
    breaks.dedup();
    breaks.retain(|b| *b > finite[0]);
    breaks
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

/// `v` rounded to two significant digits: 0.001349 → 0.0013, 48.7 → 49.
fn round_sig(v: f64) -> f64 {
    if v == 0.0 || !v.is_finite() {
        return v;
    }
    let step = 10f64.powi(v.abs().log10().floor() as i32 - 1);
    (v / step).round() * step
}

/// Decimals that show two significant digits: 0.0013 → 4, 2.5 → 1, 49 → 0.
fn sig_decimals(v: f64) -> usize {
    if v == 0.0 || !v.is_finite() {
        return 0;
    }
    (1 - v.abs().log10().floor() as i32).clamp(0, 8) as usize
}

/// Enough decimals to show about two significant digits of small values:
/// 12.5, 3.25, 0.50, 0.0013.
pub fn auto_decimals(value: f64) -> usize {
    match value.abs() {
        v if v == 0.0 || v >= 100.0 || !v.is_finite() => 0,
        v if v >= 10.0 => 1,
        v if v >= 1.0 => 2,
        // 0.5 → 2 decimals, 0.05 → 3, 0.0013 → 4.
        v => ((-v.log10()).floor() as usize + 2).min(8),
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

    fn layer(values: Vec<f64>, scale: Scale, classes: Classes) -> LayerData {
        LayerData::new(
            LayerChoice::Base(0),
            "x".into(),
            String::new(),
            None,
            values,
            scale,
            classes,
        )
    }

    #[test]
    fn equal_steps_on_a_log_scale() {
        // 1, 10, …, 10^10: ten equal steps in the logarithm, one decade each.
        let values: Vec<f64> = (0..=10).map(|k| 10f64.powi(k)).collect();
        let l = layer(values, Scale::Log, Classes::EqualSteps);
        assert_eq!(l.n_classes(), 10);
        assert!((l.breaks[0] - 10.0).abs() < 1e-6);
        assert_eq!(l.class_of(CellIdx(0)), Some(0));
        assert_eq!(l.class_of(CellIdx(10)), Some(9));
        assert_eq!(l.counts.iter().sum::<usize>(), 11);
        assert_eq!(l.class_label(0), "below 10");
        assert_eq!(l.class_label(9), "1,000,000,000 and up");
    }

    #[test]
    fn deciles_hold_a_tenth_each_and_merge_ties() {
        let values: Vec<f64> = (0..100).map(f64::from).collect();
        let l = layer(values, Scale::Linear, Classes::Deciles);
        assert_eq!(l.counts, vec![10; 10]);
        // Half the cells at zero: the zero class absorbs the tied breaks.
        let mut values = vec![0.0; 50];
        values.extend((1..=50).map(f64::from));
        values.push(f64::NAN);
        let l = layer(values, Scale::Linear, Classes::Deciles);
        assert_eq!(l.class_of(CellIdx(0)), Some(0));
        assert_eq!(l.counts[0], 50);
        assert_eq!(l.n_classes(), 6, "zeros, then five deciles of the rest");
        assert_eq!(l.class_of(CellIdx(100)), None, "no data");
        assert!(l.has_missing);
    }

    #[test]
    fn fixed_breaks_recount_the_classes() {
        let mut l = layer(
            vec![50.0, 150.0, 3000.0, f64::NAN],
            Scale::Linear,
            Classes::Deciles,
        );
        l.set_breaks(terrain::BANDS_M.to_vec());
        assert_eq!(l.n_classes(), 10);
        assert_eq!(l.class_of(CellIdx(1)), Some(1));
        assert_eq!(l.class_of(CellIdx(2)), Some(9));
        assert_eq!(l.counts.iter().sum::<usize>(), 3);
        assert_eq!(l.class_label(9), "2,500 and up");
    }

    #[test]
    fn a_constant_layer_has_one_class() {
        let l = layer(vec![6.0; 5], Scale::Linear, Classes::EqualSteps);
        assert_eq!(l.n_classes(), 1);
        assert_eq!(l.class_label(0), "all values");
    }

    #[test]
    fn decimals_follow_the_size() {
        assert_eq!(auto_decimals(0.5), 2);
        assert_eq!(auto_decimals(0.0013), 4);
        assert_eq!(auto_decimals(250.0), 0);
        assert!((round_sig(0.001349) - 0.0013).abs() < 1e-12);
        assert_eq!(round_sig(48.7), 49.0);
        assert_eq!(sig_decimals(0.0013), 4);
        assert_eq!(sig_decimals(2.5), 1);
        assert_eq!(sig_decimals(49.0), 0);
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
