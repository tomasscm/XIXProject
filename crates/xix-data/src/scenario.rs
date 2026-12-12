//! Scenario files: which map, start date, seed, base data and (later)
//! content and institutions a run uses.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use serde::Deserialize;
use xix_core::demo::{Demo, DemoParams};
use xix_core::h3o::Resolution;
use xix_core::{BaseData, Date, Grid, Sim};

/// A scenario as written in `scenarios/*.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub name: String,
    /// ISO date (`YYYY-MM-DD`). `Date` knows how to read itself from a
    /// string, so a typo like `1850-13-01` fails when the file is loaded.
    pub start_date: Date,
    pub seed: u64,
    pub map: MapConfig,
    /// Where the ETL's processed data and the data catalog live. Optional:
    /// without it the map is tiled from the outline and has no base data.
    #[serde(default)]
    pub data: Option<DataConfig>,
    /// Parameters of the Phase 2 toy economy. Optional: missing fields take
    /// their defaults.
    #[serde(default)]
    pub demo: DemoParams,
    /// Folder of the scenario file; relative paths inside it start here.
    /// Not read from TOML (`skip`), filled in by [`Scenario::load`].
    #[serde(skip)]
    pub base_dir: PathBuf,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapConfig {
    /// H3 resolution, 0 (continent-sized) to 15 (about 1 m²).
    pub resolution: u8,
    /// GeoJSON outline of the playable area, used when there is no processed
    /// data.
    pub outline: PathBuf,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DataConfig {
    /// Folder written by `uv run xixetl build`.
    pub processed: PathBuf,
    /// Folder with `variables.toml` and `sources.toml`.
    pub catalog: PathBuf,
}

/// The map and what is known about it on the start date.
pub struct World {
    pub grid: Arc<Grid>,
    /// Per-cell base data and regions, when the processed folder exists.
    pub base: Option<Arc<BaseData>>,
    /// Why there is no base data, when the scenario expects some.
    pub notice: Option<String>,
}

impl Scenario {
    /// Reads and validates a scenario file.
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading scenario {}", path.display()))?;
        let mut scenario: Scenario = toml::from_str(&text)
            .with_context(|| format!("parsing scenario {}", path.display()))?;
        scenario.base_dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        scenario.resolution()?; // fail early on a bad resolution
        Ok(scenario)
    }

    /// Resolves a path written in the scenario file.
    pub fn resolve(&self, path: &Path) -> PathBuf {
        self.base_dir.join(path)
    }

    pub fn resolution(&self) -> Result<Resolution> {
        Resolution::try_from(self.map.resolution)
            .with_context(|| format!("invalid H3 resolution {}", self.map.resolution))
    }

    /// Loads the map and its base data. With processed data, the grid is the
    /// ETL's cell list; otherwise it is tiled from the outline, and `notice`
    /// says what is missing.
    pub fn load_world(&self) -> Result<World> {
        let mut notice = None;
        if let Some(data) = &self.data {
            let dir = self.resolve(&data.processed);
            if dir.join("cells.parquet").exists() {
                let year = self.start_date.year();
                let loaded = crate::processed::load(&dir, &self.resolve(&data.catalog), year)
                    .with_context(|| format!("loading processed data from {}", dir.display()))?;
                return Ok(World {
                    grid: Arc::new(loaded.grid),
                    base: Some(Arc::new(loaded.base)),
                    notice: None,
                });
            }
            notice = Some(format!(
                "No processed data in {}: run `uv run xixetl build` in etl/ (see docs/DATA.md). \
                 Using the rough outline.",
                dir.display()
            ));
        }
        Ok(World {
            grid: Arc::new(self.build_grid()?),
            base: None,
            notice,
        })
    }

    /// Builds the hex grid covering the scenario's outline.
    pub fn build_grid(&self) -> Result<Grid> {
        let outline = self.resolve(&self.map.outline);
        let polygons = crate::outline::load_polygons(&outline)?;
        let grid = Grid::from_polygons(polygons, self.resolution()?)
            .with_context(|| format!("tiling outline {}", outline.display()))?;
        Ok(grid)
    }

    /// Builds the Phase 2 toy simulation on `world`. With base data, its
    /// households live where the census found free people; otherwise they
    /// follow a synthetic density.
    pub fn build_demo(&self, world: &World) -> Result<Sim<Demo>> {
        let population = world.base.as_ref().and_then(|b| free_population(b));
        let sim = xix_core::demo::build(
            Arc::clone(&world.grid),
            self.start_date,
            self.seed,
            self.demo.clone(),
            population.as_deref(),
        )
        .context("setting up the demo economy")?;
        Ok(sim)
    }
}

/// White plus free colored population per cell (0 where there is no data).
/// The toy economy's households hold money, which enslaved people could not.
fn free_population(base: &BaseData) -> Option<Vec<f64>> {
    let white = base.cells.get("pop_white")?;
    let free_colored = base.cells.get("pop_free_colored")?;
    let sum = white
        .values
        .iter()
        .zip(&free_colored.values)
        .map(|(a, b)| a.max(0.0) + b.max(0.0)) // `NaN.max(0.0)` is 0.0
        .collect();
    Some(sum)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo_path(rel: &str) -> PathBuf {
        // Tests run with the crate folder as working directory.
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(rel)
    }

    #[test]
    fn us1850_loads_and_tiles() {
        let scenario = Scenario::load(repo_path("scenarios/us1850.toml")).unwrap();
        assert_eq!(scenario.seed, 1850);
        assert_eq!(scenario.start_date.to_string(), "1850-06-01");
        let grid = scenario.build_grid().unwrap();
        // Contiguous US ≈ 8.1 million km² (incl. the US share of the Great
        // Lakes); at ~1,770 km² per cell that is roughly 4,600 cells.
        let n = grid.len();
        assert!((4_000..5_200).contains(&n), "got {n} cells");
        let area = grid.total_area_km2();
        assert!((7.2e6..9.0e6).contains(&area), "got {area} km²");
    }

    #[test]
    fn falls_back_to_the_outline_without_processed_data() {
        let text = r#"
            name = "x"
            start_date = "1850-06-01"
            seed = 1
            [map]
            resolution = 4
            outline = "../data/regions/conus_rough.geojson"
            [data]
            processed = "../data/processed/does-not-exist"
            catalog = "../data/catalog"
        "#;
        let mut scenario: Scenario = toml::from_str(text).unwrap();
        scenario.base_dir = repo_path("scenarios");
        let world = scenario.load_world().unwrap();
        assert!(world.base.is_none());
        assert!(world.notice.as_deref().unwrap().contains("xixetl build"));
        assert!(world.grid.len() > 4_000);
        // The toy economy still builds, on its synthetic density.
        assert!(scenario.build_demo(&world).is_ok());
    }

    /// Runs only where the ETL has been run (the raw NHGIS extract is the
    /// user's own and never in git).
    #[test]
    fn processed_us1850_matches_the_census() {
        let scenario = Scenario::load(repo_path("scenarios/us1850.toml")).unwrap();
        let data = scenario.data.as_ref().unwrap();
        if !scenario
            .resolve(&data.processed)
            .join("cells.parquet")
            .exists()
        {
            eprintln!("skipped: no processed data (run `uv run xixetl build`)");
            return;
        }
        let world = scenario.load_world().unwrap();
        let base = world.base.as_ref().unwrap();
        let pop = base.cells.get("pop_total").unwrap();
        // The 1850 census count, exactly (to rounding of the area shares).
        assert_eq!(pop.total().round(), 23_191_876.0);
        let enslaved = base.cells.get("pop_enslaved").unwrap();
        assert_eq!(enslaved.total().round(), 3_204_313.0);
        // Cells are assigned whole to one state; New York keeps New York City.
        let by_state = base.regions.aggregate(&base.cells, pop);
        let (ny, _) = base
            .regions
            .iter()
            .find(|(_, r)| r.name == "New York")
            .unwrap();
        let ny_pop = by_state[ny.index()];
        assert!((3.0e6..3.3e6).contains(&ny_pop), "New York: {ny_pop}");
        // Every cell has a land area and a region.
        assert_eq!(
            base.cells.get("land_area_km2").unwrap().cells_with_data(),
            world.grid.len()
        );
        assert!(world.grid.indices().all(|c| base.regions.of(c).is_some()));
    }

    #[test]
    fn rejects_bad_resolution() {
        let text = r#"
            name = "x"
            start_date = "1850-06-01"
            seed = 1
            [map]
            resolution = 16
            outline = "nowhere.geojson"
        "#;
        let scenario: Scenario = toml::from_str(text).unwrap();
        assert!(scenario.resolution().is_err());
    }

    #[test]
    fn rejects_unknown_fields() {
        let text = r#"
            name = "x"
            start_date = "1850-06-01"
            seed = 1
            typo_field = 3
            [map]
            resolution = 4
            outline = "x.geojson"
        "#;
        assert!(toml::from_str::<Scenario>(text).is_err());
    }

    #[test]
    fn rejects_bad_dates_and_reads_demo_overrides() {
        let base = r#"
            name = "x"
            seed = 1
            [map]
            resolution = 4
            outline = "x.geojson"
        "#;
        let bad = format!("start_date = \"1850-13-01\"\n{base}");
        assert!(toml::from_str::<Scenario>(&bad).is_err());
        let good = format!("start_date = \"1850-06-01\"\n{base}\n[demo]\nspend_rate = 0.4\n");
        let s: Scenario = toml::from_str(&good).unwrap();
        assert_eq!(s.demo.spend_rate, 0.4);
        assert_eq!(s.demo.households, DemoParams::default().households);
    }
}
