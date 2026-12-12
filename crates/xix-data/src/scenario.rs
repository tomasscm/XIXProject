//! Scenario files: which map, start date, seed and (later) content and
//! institutions a run uses.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;
use xix_core::Grid;
use xix_core::h3o::Resolution;

/// A scenario as written in `scenarios/*.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub name: String,
    /// ISO date (`YYYY-MM-DD`). Parsed into a calendar date in Phase 2.
    pub start_date: String,
    pub seed: u64,
    pub map: MapConfig,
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
    /// GeoJSON outline of the playable area.
    pub outline: PathBuf,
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

    /// Builds the hex grid covering the scenario's outline.
    pub fn build_grid(&self) -> Result<Grid> {
        let outline = self.resolve(&self.map.outline);
        let polygons = crate::outline::load_polygons(&outline)?;
        let grid = Grid::from_polygons(polygons, self.resolution()?)
            .with_context(|| format!("tiling outline {}", outline.display()))?;
        Ok(grid)
    }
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
        let grid = scenario.build_grid().unwrap();
        // Contiguous US ≈ 8.1 million km² (incl. the US share of the Great
        // Lakes); at ~1,770 km² per cell that is roughly 4,600 cells.
        let n = grid.len();
        assert!((4_000..5_200).contains(&n), "got {n} cells");
        let area = grid.total_area_km2();
        assert!((7.2e6..9.0e6).contains(&area), "got {area} km²");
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
}
