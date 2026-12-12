//! Loading the processed folder written by `uv run xixetl build`:
//!
//! - `cells.parquet`: the map's cells (`cell` as a u64 H3 id), the region
//!   each belongs to (`region`), and display names (`name`, `also`);
//! - `regions.parquet`: region ids, names and kinds (`state`, `territory`…);
//! - `values.parquet`: one row per (cell, year, variable) with the value, its
//!   source and its quality: the ETL's canonical long table, merged.
//!
//! The cell list defines the grid, so the Rust and Python sides always agree
//! on which cells exist. Names and kinds are optional, so folders built
//! before they existed still load (kinds are then guessed from names).

use std::collections::HashMap;
use std::fs::File;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use parquet::file::reader::{FileReader, SerializedFileReader};
use parquet::record::{Field, Row, RowAccessor};
use xix_core::base::{
    BaseData, CellData, CellNames, Quality, Region, RegionIdx, RegionKind, Regions,
};
use xix_core::h3o::CellIndex;
use xix_core::{CellIdx, Grid};

use crate::catalog;

/// The grid and base data of a processed folder.
pub struct Processed {
    pub grid: Grid,
    pub base: BaseData,
}

/// Loads `dir` for `year`, checking every value against the catalog in
/// `catalog_dir` (variables and sources must be registered).
pub fn load(dir: &Path, catalog_dir: &Path, year: i32) -> Result<Processed> {
    let cells = Table::read(&dir.join("cells.parquet"))?;
    let (cell_col, region_col) = (cells.col("cell")?, cells.col("region")?);
    let mut ids = Vec::with_capacity(cells.rows.len());
    for row in &cells.rows {
        ids.push(cell_index(row.get_ulong(cell_col)?)?);
    }
    let grid = Grid::from_cells(ids).context("building the grid from cells.parquet")?;

    // Regions, and each cell's region.
    let table = Table::read(&dir.join("regions.parquet"))?;
    let (id_col, name_col) = (table.col("region")?, table.col("name")?);
    let kind_col = table.optional_col("kind");
    let mut regions = Vec::new();
    let mut region_idx = HashMap::new();
    for row in &table.rows {
        let id = row.get_string(id_col)?.clone();
        let name = row.get_string(name_col)?.clone();
        // `Option::map` + `transpose`: an `Option<Result<_>>` becomes a
        // `Result<Option<_>>`, so `?` can stop on a bad kind.
        let kind = kind_col
            .and_then(|c| optional_string(row, c))
            .map(|code| {
                RegionKind::parse(code).ok_or_else(|| anyhow!("unknown region kind {code:?}"))
            })
            .transpose()?
            .unwrap_or_else(|| RegionKind::guess(&name));
        region_idx.insert(id.clone(), RegionIdx(regions.len() as u16));
        regions.push(Region { id, name, kind });
    }
    let (name_col, also_col) = (cells.optional_col("name"), cells.optional_col("also"));
    let mut cell_region = vec![None; grid.len()];
    let mut names = CellNames::new(grid.len());
    for row in &cells.rows {
        let idx = grid_idx(&grid, row.get_ulong(cell_col)?)?;
        if let Some(id) = optional_string(row, region_col) {
            let r = region_idx
                .get(id)
                .ok_or_else(|| anyhow!("cells.parquet: unknown region {id:?}"))?;
            cell_region[idx.index()] = Some(*r);
        }
        if let Some(name) = name_col.and_then(|c| optional_string(row, c)) {
            let also = also_col.and_then(|c| optional_string(row, c)).unwrap_or("");
            names.set(idx, name, also);
        }
    }

    // Values.
    let registry = catalog::load_variables(&catalog_dir.join("variables.toml"))?;
    let order: Vec<String> = registry.iter().map(|v| v.name.clone()).collect();
    let sources = catalog::load_sources(&catalog_dir.join("sources.toml"))?;
    let mut data = CellData::new(year, grid.len(), registry, sources);

    let values = Table::read(&dir.join("values.parquet"))?;
    let c = values.col("cell")?;
    let settlement = values.col("settlement")?;
    let y = values.col("year")?;
    let var = values.col("variable")?;
    let val = values.col("value")?;
    let src = values.col("source_id")?;
    let q = values.col("quality")?;
    let mut used = 0usize;
    for row in &values.rows {
        // Settlement-level values come with settlements (Phase 4).
        if i32::from(row.get_short(y)?) != year || optional_string(row, settlement).is_some() {
            continue;
        }
        let cell = grid_idx(&grid, row.get_ulong(c)?)?;
        let code = row.get_ubyte(q)?;
        let quality =
            Quality::from_code(code).ok_or_else(|| anyhow!("unknown quality code {code}"))?;
        let name = row.get_string(var)?;
        data.set(
            name,
            cell,
            row.get_double(val)?,
            row.get_string(src)?,
            quality,
        )
        .with_context(|| format!("values.parquet: {name} in cell {cell:?}"))?;
        used += 1;
    }
    if used == 0 {
        bail!(
            "{} has no values for {year}; rebuild it with `uv run xixetl build`",
            dir.display()
        );
    }
    data.finish(&order)?;

    Ok(Processed {
        grid,
        base: BaseData {
            cells: data,
            regions: Regions::new(regions, cell_region),
            names,
        },
    })
}

/// A whole Parquet file read as rows, plus where each column is.
struct Table {
    columns: HashMap<String, usize>,
    rows: Vec<Row>,
}

impl Table {
    fn read(path: &Path) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
        let reader = SerializedFileReader::new(file)
            .with_context(|| format!("reading {} as Parquet", path.display()))?;
        let schema = reader.metadata().file_metadata().schema_descr();
        let columns = schema
            .root_schema()
            .get_fields()
            .iter()
            .enumerate()
            .map(|(i, f)| (f.name().to_owned(), i))
            .collect();
        // The row iterator yields `Result<Row>`; collecting into
        // `Result<Vec<_>, _>` stops at the first bad row.
        let rows = reader
            .get_row_iter(None)?
            .collect::<Result<Vec<Row>, _>>()
            .with_context(|| format!("reading rows of {}", path.display()))?;
        Ok(Self { columns, rows })
    }

    fn col(&self, name: &str) -> Result<usize> {
        self.columns
            .get(name)
            .copied()
            .ok_or_else(|| anyhow!("missing column {name:?}"))
    }

    /// A column that older files may lack.
    fn optional_col(&self, name: &str) -> Option<usize> {
        self.columns.get(name).copied()
    }
}

/// A string column that may be null.
fn optional_string(row: &Row, col: usize) -> Option<&str> {
    match row.get_column_iter().nth(col) {
        Some((_, Field::Str(s))) => Some(s.as_str()),
        _ => None,
    }
}

fn cell_index(id: u64) -> Result<CellIndex> {
    CellIndex::try_from(id).map_err(|e| anyhow!("invalid H3 cell {id:#x}: {e}"))
}

fn grid_idx(grid: &Grid, id: u64) -> Result<CellIdx> {
    grid.idx_of(cell_index(id)?)
        .ok_or_else(|| anyhow!("cell {id:#x} is not in cells.parquet"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use xix_core::base::{Quality, VarKind};

    fn repo(path: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(path)
    }

    /// Written by `etl/xixetl/fixture.py` with the ETL's own writer.
    fn tiny() -> Processed {
        load(
            &repo("crates/xix-data/tests/fixtures/tiny"),
            &repo("data/catalog"),
            1850,
        )
        .unwrap()
    }

    #[test]
    fn loads_the_tiny_fixture() {
        let Processed { grid, base } = tiny();
        assert_eq!(grid.len(), 3);
        let cells = &base.cells;
        // Registry order, and only variables with data.
        let names: Vec<&str> = cells
            .variables()
            .iter()
            .map(|v| v.info.name.as_str())
            .collect();
        assert_eq!(names[0], "land_area_km2");
        assert_eq!(names.len(), 6);

        // The 1860 row and the settlement row were skipped.
        let pop = cells.get("pop_total").unwrap();
        assert_eq!(pop.values, vec![5000.0, 1000.0, 0.0]);
        assert_eq!(pop.info.kind, VarKind::Extensive);

        // Provenance survives the trip.
        let mfg = cells.get("mfg_establishments").unwrap();
        let p = mfg.provenance[1].unwrap();
        assert_eq!(p.quality, Quality::Imputed);
        assert_eq!(cells.source(p.source).id, "nhgis_1850");

        // Regions and aggregation: A = cells 0 and 1, B = cell 2.
        let regions = &base.regions;
        let names: Vec<&str> = regions.iter().map(|(_, r)| r.name.as_str()).collect();
        assert_eq!(names, ["Alpha", "Beta Territory"]);
        let kinds: Vec<RegionKind> = regions.iter().map(|(_, r)| r.kind).collect();
        assert_eq!(kinds, [RegionKind::State, RegionKind::Territory]);

        // Cell names, with the other counties.
        assert_eq!(base.names.name(CellIdx(0)), Some("St. Louis County"));
        assert_eq!(base.names.also(CellIdx(0)), ["Jefferson County"]);
        assert!(base.names.also(CellIdx(1)).is_empty());
        assert_eq!(regions.aggregate(cells, pop), vec![6000.0, 0.0]);
        // Rail share weighted by land: (1 × 1000 + 0 × 2000) / 3000.
        let rail = regions.aggregate(cells, cells.get("rail_transport").unwrap());
        assert!((rail[0] - 1.0 / 3.0).abs() < 1e-12);
    }

    #[test]
    fn a_year_without_values_is_an_error() {
        let err = load(
            &repo("crates/xix-data/tests/fixtures/tiny"),
            &repo("data/catalog"),
            1870,
        )
        .err()
        .unwrap();
        assert!(err.to_string().contains("no values for 1870"), "{err}");
    }
}
