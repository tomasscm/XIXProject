//! The data catalog shared with the Python ETL: `data/catalog/variables.toml`
//! (what each variable means and how it aggregates) and `sources.toml` (where
//! the numbers come from).
//!
//! The ETL validates both files thoroughly (`uv run xixetl check`). Here we
//! read only the fields the simulation and the app need, and ignore the rest.

use std::path::Path;

use anyhow::{Context, Result, anyhow};
use serde::Deserialize;
use xix_core::base::{SourceInfo, VarKind, VariableInfo};

#[derive(Deserialize)]
struct VariableSpec {
    label: String,
    unit: String,
    kind: String,
    group: String,
    #[serde(default)]
    weight: Option<String>,
    description: String,
}

#[derive(Deserialize)]
struct SourceSpec {
    title: String,
    url: String,
    license: String,
}

/// The variable registry, in file order.
pub fn load_variables(path: &Path) -> Result<Vec<VariableInfo>> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    parse_variables(&text).with_context(|| format!("parsing {}", path.display()))
}

pub fn parse_variables(text: &str) -> Result<Vec<VariableInfo>> {
    // `toml::Table` keeps the file's order because xix-data enables toml's
    // `preserve_order` feature. Each entry is then read into a typed struct.
    let table: toml::Table = toml::from_str(text)?;
    table
        .into_iter()
        .map(|(name, value)| {
            let spec: VariableSpec = value
                .try_into()
                .with_context(|| format!("variable {name}"))?;
            let kind = VarKind::parse(&spec.kind)
                .ok_or_else(|| anyhow!("variable {name}: unknown kind {:?}", spec.kind))?;
            Ok(VariableInfo {
                name,
                label: spec.label,
                unit: spec.unit,
                kind,
                group: spec.group,
                weight: spec.weight,
                description: spec.description,
            })
        })
        .collect()
}

/// The source catalog, in file order.
pub fn load_sources(path: &Path) -> Result<Vec<SourceInfo>> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    parse_sources(&text).with_context(|| format!("parsing {}", path.display()))
}

pub fn parse_sources(text: &str) -> Result<Vec<SourceInfo>> {
    let table: toml::Table = toml::from_str(text)?;
    table
        .into_iter()
        .map(|(id, value)| {
            let spec: SourceSpec = value.try_into().with_context(|| format!("source {id}"))?;
            Ok(SourceInfo {
                id,
                title: spec.title,
                url: spec.url,
                license: spec.license,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn catalog() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/catalog")
    }

    #[test]
    fn reads_the_real_catalog_in_file_order() {
        let vars = load_variables(&catalog().join("variables.toml")).unwrap();
        assert_eq!(vars[0].name, "land_area_km2");
        let pop = vars.iter().find(|v| v.name == "pop_total").unwrap();
        assert_eq!(pop.label, "Population");
        assert_eq!(pop.kind, VarKind::Extensive);
        assert_eq!(pop.group, "population");
        let rail = vars.iter().find(|v| v.name == "rail_transport").unwrap();
        assert_eq!(rail.weight.as_deref(), Some("area"));

        let sources = load_sources(&catalog().join("sources.toml")).unwrap();
        assert_eq!(sources[0].id, "nhgis_1850");
    }

    #[test]
    fn rejects_unknown_kinds() {
        let text = r#"
            [x]
            label = "X"
            unit = "u"
            kind = "sideways"
            group = "test"
            description = ""
        "#;
        assert!(parse_variables(text).is_err());
    }
}
