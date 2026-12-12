//! Map modes: the themes the map can show (political, terrain, population,
//! …), each with its own list of layers.
//!
//! The theme modes come from the data: every variable group in
//! `data/catalog/variables.toml` with data in this scenario becomes one, so a
//! new group (say, climate) shows up without code changes. Political,
//! terrain, economy and geography have their own drawing or their own layers.

use xix_core::CellLayer;
use xix_core::base::BaseData;

use crate::layers::{Layer, LayerChoice};

/// Groups with a mode of their own rather than a theme mode.
const TERRAIN_GROUP: &str = "terrain";
const GEOGRAPHY_GROUP: &str = "geography";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MapMode {
    /// States and territories in distinct colors.
    Political,
    /// Elevation with relief shading, and ruggedness.
    Terrain,
    /// The variables of the i-th theme group (population, agriculture, …).
    Theme(usize),
    /// Live layers from the running model.
    Economy,
    /// The grid itself (latitude, cell area…) and land area.
    Geography,
}

/// One entry in a mode's layer list.
pub struct LayerEntry {
    pub choice: LayerChoice,
    pub label: String,
    pub hint: Option<String>,
}

/// The modes this scenario has data for.
pub struct Modes {
    pub list: Vec<MapMode>,
    /// Theme group names, indexed by `MapMode::Theme`.
    themes: Vec<String>,
}

impl Modes {
    pub fn new(base: Option<&BaseData>) -> Self {
        let mut list = Vec::new();
        let mut themes: Vec<String> = Vec::new();
        let mut has_terrain = false;
        if let Some(base) = base {
            list.push(MapMode::Political);
            for var in base.cells.variables() {
                let group = var.info.group.as_str();
                if group == TERRAIN_GROUP {
                    has_terrain = true;
                } else if group != GEOGRAPHY_GROUP && !themes.iter().any(|t| t == group) {
                    themes.push(group.to_owned());
                }
            }
            if has_terrain {
                list.push(MapMode::Terrain);
            }
            list.extend((0..themes.len()).map(MapMode::Theme));
        }
        list.push(MapMode::Economy);
        list.push(MapMode::Geography);
        Self { list, themes }
    }

    pub fn label(&self, mode: MapMode) -> String {
        match mode {
            MapMode::Political => "Political".to_owned(),
            MapMode::Terrain => "Terrain".to_owned(),
            MapMode::Theme(i) => capitalized(&self.themes[i]),
            MapMode::Economy => "Economy".to_owned(),
            MapMode::Geography => "Geography".to_owned(),
        }
    }

    fn group(&self, mode: MapMode) -> Option<&str> {
        match mode {
            MapMode::Terrain => Some(TERRAIN_GROUP),
            MapMode::Theme(i) => Some(&self.themes[i]),
            MapMode::Geography => Some(GEOGRAPHY_GROUP),
            _ => None,
        }
    }

    /// The layers a mode lists, in catalog order.
    pub fn layers(
        &self,
        mode: MapMode,
        base: Option<&BaseData>,
        sim: &[CellLayer],
    ) -> Vec<LayerEntry> {
        let mut out = Vec::new();
        match mode {
            MapMode::Political => out.push(LayerEntry {
                choice: LayerChoice::Political,
                label: "States and territories".to_owned(),
                hint: None,
            }),
            MapMode::Economy => {
                out.extend(sim.iter().enumerate().map(|(i, layer)| LayerEntry {
                    choice: LayerChoice::Sim(i),
                    label: layer.name.to_owned(),
                    hint: None,
                }));
            }
            MapMode::Geography => {
                out.extend(Layer::ALL.iter().map(|&layer| LayerEntry {
                    choice: LayerChoice::Geo(layer),
                    label: layer.label().to_owned(),
                    hint: None,
                }));
            }
            _ => {}
        }
        if let (Some(group), Some(base)) = (self.group(mode), base) {
            for (i, var) in base.cells.variables().iter().enumerate() {
                if var.info.group == group {
                    out.push(LayerEntry {
                        choice: LayerChoice::Base(i),
                        label: var.info.label.clone(),
                        hint: Some(var.info.description.clone()),
                    });
                }
            }
        }
        out
    }

    /// The mode a layer belongs to.
    pub fn mode_of(&self, choice: LayerChoice, base: Option<&BaseData>) -> MapMode {
        match choice {
            LayerChoice::Political => MapMode::Political,
            LayerChoice::Sim(_) => MapMode::Economy,
            LayerChoice::Geo(_) => MapMode::Geography,
            LayerChoice::Base(i) => {
                let group = base
                    .and_then(|b| b.cells.variables().get(i))
                    .map(|v| v.info.group.as_str());
                match group {
                    Some(TERRAIN_GROUP) => MapMode::Terrain,
                    Some(g) => self
                        .themes
                        .iter()
                        .position(|t| t == g)
                        .map_or(MapMode::Geography, MapMode::Theme),
                    None => MapMode::Geography,
                }
            }
        }
    }
}

/// "population" → "Population".
pub fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_base_data_only_economy_and_geography() {
        let modes = Modes::new(None);
        assert_eq!(modes.list, [MapMode::Economy, MapMode::Geography]);
        assert_eq!(modes.layers(MapMode::Geography, None, &[]).len(), 4);
        assert_eq!(capitalized("agriculture"), "Agriculture");
    }
}
