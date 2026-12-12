//! Base data: what the world looks like on the first day, per cell.
//!
//! The Python ETL (`etl/`) turns historical sources into one value per (cell,
//! variable), each with its provenance: which source it came from and how
//! (observed, interpolated, imputed, assumed). `xix-data` loads those files
//! into the types here. This module only holds and summarizes the numbers;
//! it reads no files.
//!
//! Each variable says how it aggregates (see `data/catalog/variables.toml`):
//! *extensive* values (counts, dollars) add up, while *intensive* and
//! *categorical* values (rates, shares) average, weighted by land area or by
//! another variable.

use std::collections::HashMap;

use crate::CellIdx;

/// How a variable combines across cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VarKind {
    /// Counts and totals: sum over cells.
    Extensive,
    /// Rates, means, indices: weighted mean over cells.
    Intensive,
    /// Shares of a category: weighted mean over cells.
    Categorical,
}

impl VarKind {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "extensive" => Some(Self::Extensive),
            "intensive" => Some(Self::Intensive),
            "categorical" => Some(Self::Categorical),
            _ => None,
        }
    }
}

/// How a value was obtained, best first. Mirrors `Quality` in
/// `etl/xixetl/canonical.py`, including the numeric codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Quality {
    /// From the source for this year, allocated to cells by area overlap.
    Observed = 0,
    /// Between observed years.
    Interpolated = 1,
    /// Estimated from other variables (e.g. a state total spread by a proxy).
    Imputed = 2,
    /// A stand-in (e.g. modern climate for 1850).
    Assumed = 3,
}

impl Quality {
    pub fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Observed),
            1 => Some(Self::Interpolated),
            2 => Some(Self::Imputed),
            3 => Some(Self::Assumed),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Observed => "observed",
            Self::Interpolated => "interpolated",
            Self::Imputed => "imputed",
            Self::Assumed => "assumed",
        }
    }

    /// One line on what the quality means, for tooltips.
    pub fn explain(self) -> &'static str {
        match self {
            Self::Observed => "from the source for this year, split over cells by land area",
            Self::Interpolated => "interpolated between observed years",
            Self::Imputed => "estimated: a coarser total spread by a related variable",
            Self::Assumed => "a stand-in where no historical data exist",
        }
    }
}

/// Index into [`CellData::sources`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SourceIdx(pub u16);

/// Where one cell's value of one variable came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Provenance {
    pub source: SourceIdx,
    pub quality: Quality,
}

/// A source from `data/catalog/sources.toml`.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceInfo {
    pub id: String,
    pub title: String,
    pub url: String,
    pub license: String,
}

/// A variable from `data/catalog/variables.toml`.
#[derive(Debug, Clone, PartialEq)]
pub struct VariableInfo {
    pub name: String,
    /// Short name for the UI, e.g. "Population".
    pub label: String,
    pub unit: String,
    pub kind: VarKind,
    /// The theme it belongs to, e.g. `"population"` or `"terrain"`: the
    /// app's map modes group variables by it.
    pub group: String,
    /// For intensive and categorical variables: `"area"` or the name of an
    /// extensive variable to weight averages by.
    pub weight: Option<String>,
    pub description: String,
}

/// One variable's values for every cell.
#[derive(Debug, Clone)]
pub struct CellVariable {
    pub info: VariableInfo,
    /// Indexed by `CellIdx`; `NaN` where there is no data.
    pub values: Vec<f64>,
    /// Indexed by `CellIdx`; `None` where there is no data.
    pub provenance: Vec<Option<Provenance>>,
}

impl CellVariable {
    /// The value in a cell, if there is one.
    pub fn get(&self, cell: CellIdx) -> Option<f64> {
        self.values
            .get(cell.index())
            .copied()
            .filter(|v| !v.is_nan())
    }

    /// Sum over the cells that have data.
    pub fn total(&self) -> f64 {
        self.values.iter().filter(|v| !v.is_nan()).sum()
    }

    pub fn cells_with_data(&self) -> usize {
        self.values.iter().filter(|v| !v.is_nan()).count()
    }
}

/// Everything that can be wrong with base data while it is assembled.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum BaseDataError {
    #[error("unknown variable {0:?} (not in the variable registry)")]
    UnknownVariable(String),
    #[error("unknown source {0:?} (not in the source catalog)")]
    UnknownSource(String),
    #[error("cell {0} is outside the grid")]
    CellOutOfRange(u32),
    #[error("two values for {variable} in cell {cell}")]
    Duplicate { variable: String, cell: u32 },
    #[error("variable {variable} is weighted by {weight:?}, which has no data")]
    MissingWeight { variable: String, weight: String },
}

/// Per-cell values of every variable that has data, with provenance.
#[derive(Debug, Clone)]
pub struct CellData {
    year: i32,
    n_cells: usize,
    variables: Vec<CellVariable>,
    by_name: HashMap<String, usize>,
    registry: HashMap<String, VariableInfo>,
    sources: Vec<SourceInfo>,
    source_ids: HashMap<String, SourceIdx>,
}

impl CellData {
    /// Empty data for `n_cells` cells. `registry` lists the variables values
    /// may use, `sources` the sources they may cite.
    pub fn new(
        year: i32,
        n_cells: usize,
        registry: Vec<VariableInfo>,
        sources: Vec<SourceInfo>,
    ) -> Self {
        let source_ids = sources
            .iter()
            .enumerate()
            .map(|(i, s)| (s.id.clone(), SourceIdx(i as u16)))
            .collect();
        Self {
            year,
            n_cells,
            variables: Vec::new(),
            by_name: HashMap::new(),
            registry: registry.into_iter().map(|v| (v.name.clone(), v)).collect(),
            sources,
            source_ids,
        }
    }

    /// Records one value. The variable gets a column the first time it is
    /// used, so only variables with data appear in [`CellData::variables`].
    pub fn set(
        &mut self,
        variable: &str,
        cell: CellIdx,
        value: f64,
        source_id: &str,
        quality: Quality,
    ) -> Result<(), BaseDataError> {
        if cell.index() >= self.n_cells {
            return Err(BaseDataError::CellOutOfRange(cell.0));
        }
        let source = *self
            .source_ids
            .get(source_id)
            .ok_or_else(|| BaseDataError::UnknownSource(source_id.to_owned()))?;
        let column = match self.by_name.get(variable) {
            Some(&i) => i,
            None => self.add_column(variable)?,
        };
        let var = &mut self.variables[column];
        if var.provenance[cell.index()].is_some() {
            return Err(BaseDataError::Duplicate {
                variable: variable.to_owned(),
                cell: cell.0,
            });
        }
        var.values[cell.index()] = value;
        var.provenance[cell.index()] = Some(Provenance { source, quality });
        Ok(())
    }

    fn add_column(&mut self, name: &str) -> Result<usize, BaseDataError> {
        let info = self
            .registry
            .get(name)
            .cloned()
            .ok_or_else(|| BaseDataError::UnknownVariable(name.to_owned()))?;
        self.variables.push(CellVariable {
            info,
            values: vec![f64::NAN; self.n_cells],
            provenance: vec![None; self.n_cells],
        });
        let i = self.variables.len() - 1;
        self.by_name.insert(name.to_owned(), i);
        Ok(i)
    }

    /// Sorts the variables into registry order (as written in
    /// `variables.toml`) and checks that every weight has data. Call once all
    /// values are in.
    pub fn finish(&mut self, order: &[String]) -> Result<(), BaseDataError> {
        let rank = |name: &str| order.iter().position(|n| n == name).unwrap_or(usize::MAX);
        self.variables.sort_by_key(|v| rank(&v.info.name));
        self.by_name = self
            .variables
            .iter()
            .enumerate()
            .map(|(i, v)| (v.info.name.clone(), i))
            .collect();
        for v in &self.variables {
            if let Some(w) = &v.info.weight {
                let name = if w == "area" { LAND_AREA } else { w.as_str() };
                if !self.by_name.contains_key(name) {
                    return Err(BaseDataError::MissingWeight {
                        variable: v.info.name.clone(),
                        weight: name.to_owned(),
                    });
                }
            }
        }
        Ok(())
    }

    /// The year the values describe.
    pub fn year(&self) -> i32 {
        self.year
    }

    pub fn n_cells(&self) -> usize {
        self.n_cells
    }

    /// Variables with data, in registry order.
    pub fn variables(&self) -> &[CellVariable] {
        &self.variables
    }

    pub fn get(&self, name: &str) -> Option<&CellVariable> {
        self.by_name.get(name).map(|&i| &self.variables[i])
    }

    pub fn source(&self, idx: SourceIdx) -> &SourceInfo {
        &self.sources[idx.0 as usize]
    }

    /// Land area of a cell in km², if known.
    pub fn land_km2(&self, cell: CellIdx) -> Option<f64> {
        self.get(LAND_AREA).and_then(|v| v.get(cell))
    }

    /// The per-cell weights for averaging `var`: land area for `"area"`,
    /// another variable's values otherwise, `None` for extensive variables.
    pub fn weights(&self, var: &CellVariable) -> Option<&[f64]> {
        let w = var.info.weight.as_deref()?;
        let name = if w == "area" { LAND_AREA } else { w };
        self.get(name).map(|v| v.values.as_slice())
    }

    /// The value to draw on a map: density per km² of land for extensive
    /// variables (so big and small cells compare fairly), the value itself
    /// otherwise.
    pub fn map_value(&self, var: &CellVariable, cell: CellIdx) -> Option<f64> {
        let v = var.get(cell)?;
        match var.info.kind {
            VarKind::Extensive if var.info.name != LAND_AREA => {
                let land = self.land_km2(cell)?;
                (land > 0.0).then(|| v / land)
            }
            _ => Some(v),
        }
    }
}

/// Name of the land-area variable, used for densities and area weights.
pub const LAND_AREA: &str = "land_area_km2";

/// Index into [`Regions`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RegionIdx(pub u16);

impl RegionIdx {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// A region: an 1850 state or territory, for now. In Phase 5 regions become
/// jurisdictions with their own institutions.
#[derive(Debug, Clone, PartialEq)]
pub struct Region {
    pub id: String,
    pub name: String,
    pub kind: RegionKind,
}

/// What a region was politically in the data's year.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RegionKind {
    State,
    /// An organized territory, governed from Washington.
    Territory,
    /// The District of Columbia.
    District,
    /// US land with no territorial government yet.
    Unorganized,
    /// Not part of the country then (e.g. land bought from Mexico in 1853).
    Foreign,
}

impl RegionKind {
    pub const ALL: [RegionKind; 5] = [
        RegionKind::State,
        RegionKind::Territory,
        RegionKind::District,
        RegionKind::Unorganized,
        RegionKind::Foreign,
    ];

    /// The ETL's codes: `"state"`, `"territory"`, `"district"`,
    /// `"unorganized"`, `"foreign"`.
    pub fn parse(code: &str) -> Option<Self> {
        Some(match code {
            "state" => RegionKind::State,
            "territory" => RegionKind::Territory,
            "district" => RegionKind::District,
            "unorganized" => RegionKind::Unorganized,
            "foreign" => RegionKind::Foreign,
            _ => return None,
        })
    }

    /// Best guess from a name, for processed folders written before kinds
    /// were: "… Territory" is a territory, anything else a state.
    pub fn guess(name: &str) -> Self {
        if name.starts_with("Unorganized") {
            RegionKind::Unorganized
        } else if name.ends_with("Territory") {
            RegionKind::Territory
        } else if name.starts_with("District of Columbia") {
            RegionKind::District
        } else if name.starts_with("Not US") {
            RegionKind::Foreign
        } else {
            RegionKind::State
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            RegionKind::State => "State",
            RegionKind::Territory => "Territory",
            RegionKind::District => "Federal district",
            RegionKind::Unorganized => "Unorganized territory",
            RegionKind::Foreign => "Not part of the US",
        }
    }
}

/// A partition of the cells into regions (each cell in at most one).
#[derive(Debug, Clone)]
pub struct Regions {
    regions: Vec<Region>,
    cell_region: Vec<Option<RegionIdx>>,
}

impl Regions {
    /// `cell_region` is indexed by `CellIdx`.
    pub fn new(regions: Vec<Region>, cell_region: Vec<Option<RegionIdx>>) -> Self {
        Self {
            regions,
            cell_region,
        }
    }

    pub fn len(&self) -> usize {
        self.regions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.regions.is_empty()
    }

    pub fn get(&self, idx: RegionIdx) -> &Region {
        &self.regions[idx.index()]
    }

    /// All regions with their indices.
    pub fn iter(&self) -> impl Iterator<Item = (RegionIdx, &Region)> {
        self.regions
            .iter()
            .enumerate()
            .map(|(i, r)| (RegionIdx(i as u16), r))
    }

    /// The region a cell belongs to.
    pub fn of(&self, cell: CellIdx) -> Option<RegionIdx> {
        self.cell_region.get(cell.index()).copied().flatten()
    }

    /// Number of cells in each region.
    pub fn cell_counts(&self) -> Vec<usize> {
        let mut counts = vec![0; self.regions.len()];
        for r in self.cell_region.iter().flatten() {
            counts[r.index()] += 1;
        }
        counts
    }

    /// One variable aggregated per region, following its kind: the sum for
    /// extensive variables, the weighted mean otherwise. `NaN` for a region
    /// with no data.
    pub fn aggregate(&self, data: &CellData, var: &CellVariable) -> Vec<f64> {
        let weights = data.weights(var);
        let mut sum = vec![0.0; self.regions.len()];
        let mut weight_sum = vec![0.0; self.regions.len()];
        let mut seen = vec![false; self.regions.len()];
        for (c, region) in self.cell_region.iter().enumerate() {
            let (Some(r), v) = (region, var.values[c]) else {
                continue;
            };
            if v.is_nan() {
                continue;
            }
            let r = r.index();
            seen[r] = true;
            match weights {
                None => sum[r] += v,
                Some(w) if !w[c].is_nan() => {
                    sum[r] += v * w[c];
                    weight_sum[r] += w[c];
                }
                Some(_) => {}
            }
        }
        (0..self.regions.len())
            .map(|r| match (seen[r], weights) {
                (false, _) => f64::NAN,
                (true, None) => sum[r],
                (true, Some(_)) if weight_sum[r] > 0.0 => sum[r] / weight_sum[r],
                (true, Some(_)) => f64::NAN,
            })
            .collect()
    }

    /// Like [`Regions::aggregate`], but in map units: extensive totals become
    /// densities per km² of the region's land.
    pub fn map_values(&self, data: &CellData, var: &CellVariable) -> Vec<f64> {
        let values = self.aggregate(data, var);
        if var.info.kind != VarKind::Extensive || var.info.name == LAND_AREA {
            return values;
        }
        let Some(land) = data.get(LAND_AREA) else {
            return vec![f64::NAN; values.len()];
        };
        let land = self.aggregate(data, land);
        values.iter().zip(&land).map(|(v, a)| v / a).collect()
    }
}

/// Display names for cells, such as "Suffolk County": for people reading
/// the map, never used as keys.
#[derive(Debug, Clone, Default)]
pub struct CellNames {
    /// Indexed by `CellIdx`.
    names: Vec<Option<String>>,
    /// Other places with a real share of the cell, indexed by `CellIdx`.
    also: Vec<Vec<String>>,
}

impl CellNames {
    /// No names yet for `n_cells` cells.
    pub fn new(n_cells: usize) -> Self {
        Self {
            names: vec![None; n_cells],
            also: vec![Vec::new(); n_cells],
        }
    }

    /// Names `cell`; `also` lists other places, separated by `"; "`.
    pub fn set(&mut self, cell: CellIdx, name: &str, also: &str) {
        let i = cell.index();
        self.names[i] = Some(name.to_owned());
        self.also[i] = also
            .split("; ")
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
    }

    pub fn name(&self, cell: CellIdx) -> Option<&str> {
        self.names.get(cell.index())?.as_deref()
    }

    pub fn also(&self, cell: CellIdx) -> &[String] {
        self.also.get(cell.index()).map_or(&[], Vec::as_slice)
    }
}

/// Base data loaded for a scenario: per-cell values, the regions, and names.
#[derive(Debug, Clone)]
pub struct BaseData {
    pub cells: CellData,
    pub regions: Regions,
    pub names: CellNames,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(name: &str, kind: VarKind, weight: Option<&str>) -> VariableInfo {
        VariableInfo {
            name: name.to_owned(),
            label: name.to_owned(),
            unit: String::new(),
            kind,
            group: "test".into(),
            weight: weight.map(str::to_owned),
            description: String::new(),
        }
    }

    #[test]
    fn names_split_their_also_list() {
        let mut names = CellNames::new(2);
        names.set(
            CellIdx(0),
            "Suffolk County",
            "Middlesex County; Norfolk County",
        );
        names.set(CellIdx(1), "Orleans Parish", "");
        assert_eq!(names.name(CellIdx(0)), Some("Suffolk County"));
        assert_eq!(
            names.also(CellIdx(0)),
            ["Middlesex County", "Norfolk County"]
        );
        assert!(names.also(CellIdx(1)).is_empty());
        assert_eq!(names.name(CellIdx(5)), None, "out of range is no name");
        assert_eq!(RegionKind::guess("Utah Territory"), RegionKind::Territory);
        assert_eq!(RegionKind::parse("foreign"), Some(RegionKind::Foreign));
    }

    /// Three cells: 0 and 1 in region A, 2 in region B.
    fn sample() -> (CellData, Regions) {
        let registry = vec![
            info(LAND_AREA, VarKind::Extensive, None),
            info("pop", VarKind::Extensive, None),
            info("rail", VarKind::Categorical, Some("area")),
        ];
        let sources = vec![SourceInfo {
            id: "census".into(),
            title: "Census".into(),
            url: String::new(),
            license: String::new(),
        }];
        let mut d = CellData::new(1850, 3, registry, sources);
        let obs = Quality::Observed;
        for (c, land, pop, rail) in [(0, 100.0, 500.0, 1.0), (1, 300.0, 100.0, 0.0)] {
            d.set(LAND_AREA, CellIdx(c), land, "census", obs).unwrap();
            d.set("pop", CellIdx(c), pop, "census", obs).unwrap();
            d.set("rail", CellIdx(c), rail, "census", obs).unwrap();
        }
        d.set(LAND_AREA, CellIdx(2), 50.0, "census", obs).unwrap();
        d.finish(&[LAND_AREA.into(), "pop".into(), "rail".into()])
            .unwrap();
        let regions = Regions::new(
            vec![
                Region {
                    id: "A".into(),
                    name: "A".into(),
                    kind: RegionKind::State,
                },
                Region {
                    id: "B".into(),
                    name: "B".into(),
                    kind: RegionKind::Territory,
                },
            ],
            vec![Some(RegionIdx(0)), Some(RegionIdx(0)), Some(RegionIdx(1))],
        );
        (d, regions)
    }

    #[test]
    fn values_and_provenance() {
        let (d, _) = sample();
        let pop = d.get("pop").unwrap();
        assert_eq!(pop.get(CellIdx(0)), Some(500.0));
        assert_eq!(pop.get(CellIdx(2)), None, "no data is None, not zero");
        assert_eq!(pop.total(), 600.0);
        assert_eq!(pop.cells_with_data(), 2);
        let p = pop.provenance[0].unwrap();
        assert_eq!(d.source(p.source).title, "Census");
        assert_eq!(p.quality, Quality::Observed);
        // Densities per km² of land.
        assert_eq!(d.map_value(pop, CellIdx(0)), Some(5.0));
    }

    #[test]
    fn rejects_bad_values() {
        let (mut d, _) = sample();
        let obs = Quality::Observed;
        assert_eq!(
            d.set("pop", CellIdx(0), 1.0, "census", obs),
            Err(BaseDataError::Duplicate {
                variable: "pop".into(),
                cell: 0
            })
        );
        assert!(matches!(
            d.set("nope", CellIdx(0), 1.0, "census", obs),
            Err(BaseDataError::UnknownVariable(_))
        ));
        assert!(matches!(
            d.set("pop", CellIdx(9), 1.0, "census", obs),
            Err(BaseDataError::CellOutOfRange(9))
        ));
        assert!(matches!(
            d.set("pop", CellIdx(2), 1.0, "nobody", obs),
            Err(BaseDataError::UnknownSource(_))
        ));
    }

    #[test]
    fn regions_aggregate_by_kind() {
        let (d, regions) = sample();
        let pop = regions.aggregate(&d, d.get("pop").unwrap());
        assert_eq!(pop[0], 600.0);
        assert!(pop[1].is_nan(), "region B has no population data");
        // Rail share weighted by land: (1.0 × 100 + 0.0 × 300) / 400.
        let rail = regions.aggregate(&d, d.get("rail").unwrap());
        assert_eq!(rail[0], 0.25);
        // Map values: population per km² of the region's land.
        let density = regions.map_values(&d, d.get("pop").unwrap());
        assert_eq!(density[0], 1.5);
        assert_eq!(regions.cell_counts(), vec![2, 1]);
    }
}
