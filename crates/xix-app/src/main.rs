//! `xix-app`: the desktop viewer.
//!
//! Usage: `cargo run -p xix-app --release -- [scenario.toml] [--play]
//! [--mode=<mode>] [--select=<lat>,<lng>]`
//!
//! - `--play` starts the simulation as soon as the window opens.
//! - `--mode=terrain` opens in a map mode, by its label (any case).
//! - `--select=42.36,-71.06` opens the details window of the hex there.

mod charts;
mod colors;
mod layers;
mod map_view;
mod modes;
mod political;
mod sim_thread;
mod terrain;

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use eframe::egui::{self, Color32, RichText, Stroke};
use layers::{Classes, Layer, LayerChoice, LayerData, Style};
use map_view::MapView;
use modes::{MapMode, Modes};
use sim_thread::{Command, SimHandle, Speed, Update};
use xix_core::base::{BaseData, CellVariable, RegionKind};
use xix_core::{AlbersEqualArea, CellIdx, CellLayer, Date, Grid};
use xix_data::{Scenario, World};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let autoplay = args.iter().any(|a| a == "--play");
    let open = Opening::parse(&args)?;
    let scenario_path = args
        .iter()
        .find(|a| !a.starts_with("--"))
        .cloned()
        .unwrap_or_else(|| "scenarios/us1850.toml".to_owned());
    // Load everything before opening the window, so errors go to the terminal.
    let scenario = Scenario::load(&scenario_path)?;
    let world = scenario.load_world()?;
    if let Some(notice) = &world.notice {
        eprintln!("note: {notice}");
    }
    let sim = scenario.build_demo(&world)?;

    // Graphics backend: OpenGL ("glow") by default, or wgpu with XIX_RENDERER=wgpu.
    let renderer = match std::env::var("XIX_RENDERER").as_deref() {
        Ok("wgpu") => eframe::Renderer::Wgpu,
        _ => eframe::Renderer::Glow,
    };

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(format!("XIX — {}", scenario.name))
            .with_inner_size([1280.0, 760.0])
            .with_min_inner_size([800.0, 520.0]),
        renderer,
        ..Default::default()
    };
    eframe::run_native(
        "xix",
        options,
        // `move` hands `sim`, `scenario` and `world` to this closure, which
        // runs once when the window exists. The simulation thread starts there
        // because it needs the window's `egui::Context` to request repaints.
        Box::new(move |cc| {
            let handle = SimHandle::spawn(sim, cc.egui_ctx.clone());
            if autoplay {
                handle.send(Command::Play);
            }
            let mut app = XixApp::new(scenario, world, handle);
            app.open(&open);
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow!("window error: {e}"))
}

/// Where the window opens: a map mode and a selected point, from the
/// command line.
#[derive(Default)]
struct Opening {
    mode: Option<String>,
    select: Option<(f64, f64)>,
}

impl Opening {
    fn parse(args: &[String]) -> Result<Self> {
        let mut open = Opening::default();
        for arg in args {
            if let Some(mode) = arg.strip_prefix("--mode=") {
                open.mode = Some(mode.to_lowercase());
            } else if let Some(point) = arg.strip_prefix("--select=") {
                // `split_once` + `parse`: "42.36,-71.06" → (42.36, -71.06).
                let parsed = point.split_once(',').and_then(|(lat, lng)| {
                    Some((lat.trim().parse().ok()?, lng.trim().parse().ok()?))
                });
                open.select = Some(
                    parsed.ok_or_else(|| anyhow!("--select wants <lat>,<lng>, got {point:?}"))?,
                );
            }
        }
        Ok(open)
    }
}

/// The latest status reported by the simulation thread.
struct Status {
    date: Date,
    playing: bool,
    days_run: u64,
    days_per_second: f64,
    next_event: Option<String>,
    error: Option<String>,
}

struct XixApp {
    scenario: Scenario,
    grid: Arc<Grid>,
    /// The 1850 base data, when the processed folder exists.
    base: Option<Arc<BaseData>>,
    /// Why there is no base data.
    notice: Option<String>,
    map: MapView,
    layer_data: LayerData,
    modes: Modes,
    mode: MapMode,
    /// The layer last shown in each mode, to return to.
    last_layer: HashMap<MapMode, LayerChoice>,
    /// Political color slot of each region (see `political.rs`).
    region_slots: Vec<usize>,
    /// Relief shading per cell, when there is elevation data.
    hillshade: Option<Vec<f32>>,
    relief: bool,
    /// Show theme layers per state instead of per cell.
    by_state: bool,
    /// How layers are cut into color classes.
    classes: Classes,
    show_borders: bool,
    hovered: Option<CellIdx>,
    selected: Option<CellIdx>,
    sim: SimHandle,
    status: Status,
    sim_layers: Vec<CellLayer>,
    history: charts::History,
    speed: Speed,
    chart: usize,
}

impl XixApp {
    fn new(scenario: Scenario, world: World, sim: SimHandle) -> Self {
        let World { grid, base, notice } = world;
        let mut map = MapView::new(&grid, AlbersEqualArea::conus());
        if let Some(base) = &base {
            map.set_borders(&grid, |c| base.regions.of(c));
        }
        // Open on population density when there is census data.
        let population = base.as_ref().and_then(|b| {
            let i = b
                .cells
                .variables()
                .iter()
                .position(|v| v.info.name == "pop_total")?;
            Some(LayerData::base(
                i,
                &b.cells,
                &b.regions,
                &grid,
                false,
                Classes::EqualSteps,
            ))
        });
        let layer_data = population
            .unwrap_or_else(|| LayerData::geo(Layer::Latitude, &grid, Classes::EqualSteps));
        // `as_deref` turns `&Option<Arc<BaseData>>` into `Option<&BaseData>`.
        let modes = Modes::new(base.as_deref());
        let mode = modes.mode_of(layer_data.choice, base.as_deref());
        let region_slots = base
            .as_ref()
            .map_or_else(Vec::new, |b| political::color_slots(&grid, &b.regions));
        let hillshade = base
            .as_ref()
            .and_then(|b| b.cells.get(terrain::ELEVATION))
            .map(|elevation| terrain::hillshade(&grid, &elevation.values));
        Self {
            status: Status {
                date: scenario.start_date,
                playing: false,
                days_run: 0,
                days_per_second: 0.0,
                next_event: None,
                error: None,
            },
            scenario,
            grid,
            base,
            notice,
            map,
            layer_data,
            modes,
            mode,
            last_layer: HashMap::new(),
            region_slots,
            hillshade,
            relief: true,
            by_state: false,
            classes: Classes::EqualSteps,
            show_borders: true,
            hovered: None,
            selected: None,
            sim,
            sim_layers: Vec::new(),
            history: charts::History::default(),
            speed: Speed::DaysPerSecond(30.0),
            chart: 0,
        }
    }

    /// Applies the command line's opening mode and selection.
    fn open(&mut self, open: &Opening) {
        if let Some(wanted) = &open.mode {
            let found = self
                .modes
                .list
                .iter()
                .copied()
                .find(|&m| self.modes.label(m).to_lowercase() == *wanted);
            match found {
                Some(mode) => self.set_mode(mode),
                None => eprintln!("note: no map mode called {wanted:?}"),
            }
        }
        if let Some((lat, lng)) = open.select {
            self.selected = xix_core::h3o::LatLng::new(lat, lng)
                .ok()
                .and_then(|ll| self.grid.locate(ll));
            if self.selected.is_none() {
                eprintln!("note: no hex at {lat}, {lng}");
            }
        }
    }

    /// Computes the values of a layer.
    fn layer(&self, choice: LayerChoice) -> LayerData {
        // "By state" belongs to the theme modes (population, farming…).
        let by_state = self.by_state && matches!(self.mode, MapMode::Theme(_));
        match (choice, &self.base) {
            (LayerChoice::Base(i), Some(b)) => {
                LayerData::base(i, &b.cells, &b.regions, &self.grid, by_state, self.classes)
            }
            (LayerChoice::Political, Some(b)) => {
                LayerData::political(&b.regions, &self.grid, b.cells.year())
            }
            (LayerChoice::Sim(i), _) if i < self.sim_layers.len() => {
                LayerData::sim(i, &self.sim_layers[i], self.classes)
            }
            (LayerChoice::Geo(layer), _) => LayerData::geo(layer, &self.grid, self.classes),
            // A base layer without base data, or a sim layer that is gone.
            _ => LayerData::geo(Layer::Latitude, &self.grid, self.classes),
        }
    }

    fn receive_updates(&mut self) {
        // `poll` collects the updates first, so we are not still borrowing
        // `self.sim` while `apply` changes other fields of `self`.
        for update in self.sim.poll() {
            self.apply(update);
        }
    }

    fn apply(&mut self, u: Update) {
        self.status = Status {
            date: u.date,
            playing: u.playing,
            days_run: u.days_run,
            days_per_second: u.days_per_second,
            next_event: u.next_event,
            error: u.error,
        };
        if let Some(columns) = u.columns {
            self.history.set_columns(columns);
        }
        for (x, row) in &u.rows {
            self.history.push(*x, row);
        }
        self.sim_layers = u.layers;
        if let LayerChoice::Sim(i) = self.layer_data.choice
            && let Some(layer) = self.sim_layers.get(i)
        {
            self.layer_data = LayerData::sim(i, layer, self.classes);
        } else if self.mode == MapMode::Economy && !self.sim_layers.is_empty() {
            // The economy mode was opened before the model sent its layers.
            self.layer_data = LayerData::sim(0, &self.sim_layers[0], self.classes);
        }
    }

    fn controls(&mut self, ui: &mut egui::Ui) {
        let playing = self.status.playing;
        let failed = self.status.error.is_some();
        ui.horizontal(|ui| {
            let label = if playing { "Pause" } else { "Play" };
            let space = ui.input(|i| i.key_pressed(egui::Key::Space));
            let toggle =
                ui.add_enabled(!failed, egui::Button::new(label)).clicked() || (space && !failed);
            if toggle {
                self.sim.send(if playing {
                    Command::Pause
                } else {
                    Command::Play
                });
            }
            for (label, days) in [("+1 day", 1), ("+1 month", 30), ("+1 year", 365)] {
                if ui
                    .add_enabled(!playing && !failed, egui::Button::new(label))
                    .clicked()
                {
                    self.sim.send(Command::Step(days));
                }
            }
            let before = self.speed;
            egui::ComboBox::from_id_salt("speed")
                .selected_text(self.speed.label())
                .show_ui(ui, |ui| {
                    for s in Speed::CHOICES {
                        ui.selectable_value(&mut self.speed, s, s.label());
                    }
                });
            if self.speed != before {
                self.sim.send(Command::SetSpeed(self.speed));
            }
            ui.separator();
            ui.label(RichText::new(self.status.date.long()).strong());
            if playing {
                ui.weak(format!("{:.0} days/s", self.status.days_per_second));
            }
            if let Some(next) = &self.status.next_event {
                ui.weak(format!("next event {next}"));
            }
            if let Some(error) = &self.status.error {
                ui.colored_label(ui.visuals().error_fg_color, format!("Stopped: {error}"));
            }
        });
    }

    fn side_panel(&mut self, ui: &mut egui::Ui) {
        // The census list and the inspector are long: let the panel scroll.
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| self.side_panel_contents(ui));
    }

    fn side_panel_contents(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.heading(&self.scenario.name);
        ui.label(format!(
            "{} cells · H3 resolution {} · {:.2} million km²",
            self.grid.len(),
            self.grid.resolution(),
            self.grid.total_area_km2() / 1e6
        ));
        ui.weak(format!("{} days simulated", self.status.days_run));
        if let Some(notice) = &self.notice {
            ui.colored_label(ui.visuals().warn_fg_color, notice);
        }
        ui.separator();

        self.mode_picker(ui);
        ui.add_space(6.0);
        self.layer_list(ui);
        ui.separator();
        ui.weak("Click a hex for its details.");
        ui.separator();

        self.states_table(ui);

        ui.add_space(4.0);
        if ui.button("Reset view").clicked() {
            self.map.reset_view();
        }
        ui.weak("Drag to pan · scroll to zoom · Space to play/pause");
    }

    /// The row of map modes.
    fn mode_picker(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Map mode").strong());
        let mut picked = None;
        ui.horizontal_wrapped(|ui| {
            for &mode in &self.modes.list {
                let label = self.modes.label(mode);
                if ui.selectable_label(self.mode == mode, label).clicked() {
                    picked = Some(mode);
                }
            }
        });
        if let Some(mode) = picked
            && mode != self.mode
        {
            self.set_mode(mode);
        }
    }

    /// Switches mode, coming back to the layer last shown in it.
    fn set_mode(&mut self, mode: MapMode) {
        self.last_layer.insert(self.mode, self.layer_data.choice);
        self.mode = mode;
        let entries = self
            .modes
            .layers(mode, self.base.as_deref(), &self.sim_layers);
        let remembered = self
            .last_layer
            .get(&mode)
            .copied()
            .filter(|c| entries.iter().any(|e| e.choice == *c));
        if let Some(choice) = remembered.or(entries.first().map(|e| e.choice)) {
            self.layer_data = self.layer(choice);
        }
    }

    /// The current mode's layers and options.
    fn layer_list(&mut self, ui: &mut egui::Ui) {
        let entries = self
            .modes
            .layers(self.mode, self.base.as_deref(), &self.sim_layers);
        let mut choice = self.layer_data.choice;
        let by_state_before = self.by_state;
        for entry in &entries {
            let response = ui.radio_value(&mut choice, entry.choice, entry.label.as_str());
            if let Some(hint) = &entry.hint {
                response.on_hover_text(hint.as_str());
            }
        }
        match self.mode {
            MapMode::Political => {
                ui.weak("Colors only tell neighbors apart. Territories are paler.");
            }
            MapMode::Terrain => {
                if self.hillshade.is_some() {
                    ui.checkbox(&mut self.relief, "Relief shading")
                        .on_hover_text(
                            "Shades each hex as if lit from the northwest, with the slope \
                         between hex centers exaggerated 40 times.",
                        );
                }
                ui.weak("NOAA ETOPO 2022: today's terrain, a fine stand-in for 1850.");
            }
            MapMode::Theme(_) => {
                ui.checkbox(&mut self.by_state, "By state").on_hover_text(
                    "Each cell shows its state's value: totals become densities over the \
                     state's land, rates and shares become the state's mean.",
                );
            }
            MapMode::Economy => {
                let placeholder = if self.base.is_some() {
                    "Phase 2 placeholder: households placed by the 1850 free population, \
                     nothing else calibrated."
                } else {
                    "Phase 2 placeholder: synthetic population, not 1850 data."
                };
                ui.weak(placeholder);
                if entries.is_empty() {
                    ui.weak("Press Play (or Space) to start it.");
                }
            }
            MapMode::Geography => {}
        }
        if self.base.is_some() {
            ui.checkbox(&mut self.show_borders, "State borders");
        }

        let by_state_changed = self.by_state != by_state_before;
        if choice != self.layer_data.choice
            || (by_state_changed && matches!(choice, LayerChoice::Base(_)))
        {
            self.layer_data = self.layer(choice);
        }
    }

    /// The legend and the class choice, floating over the map's lower-left
    /// corner (ocean and Mexico), so they stay in view whatever the side
    /// panel shows.
    fn legend_overlay(&mut self, ui: &egui::Ui, map_rect: egui::Rect) {
        egui::Area::new(egui::Id::unique("legend"))
            .fixed_pos(map_rect.left_bottom() + egui::vec2(10.0, -10.0))
            .pivot(egui::Align2::LEFT_BOTTOM)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    if self.layer_data.style == Style::Political {
                        self.political_legend(ui);
                    } else {
                        self.legend(ui);
                    }
                    if self.layer_data.has_class_choice() {
                        ui.add_space(4.0);
                        self.class_picker(ui);
                    }
                });
            });
    }

    fn class_picker(&mut self, ui: &mut egui::Ui) {
        let before = self.classes;
        ui.horizontal(|ui| {
            for classes in [Classes::EqualSteps, Classes::Deciles] {
                let hint = match classes {
                    Classes::EqualSteps => {
                        "Classes of equal width (equal ratios on a log scale): a color \
                         means the same value range everywhere."
                    }
                    Classes::Deciles => {
                        "Each class holds a tenth of the cells: the most contrast, but \
                         two neighboring colors can be close in value."
                    }
                };
                ui.selectable_value(
                    &mut self.classes,
                    classes,
                    classes.label(self.layer_data.scale),
                )
                .on_hover_text(hint);
            }
        });
        if self.classes != before {
            self.layer_data = self.layer(self.layer_data.choice);
        }
    }

    /// One row per class (swatch, value range, cell count), plus a row for
    /// cells with no data.
    fn legend(&self, ui: &mut egui::Ui) {
        let dark = ui.visuals().dark_mode;
        let data = &self.layer_data;
        ui.label(RichText::new(&data.label).strong());
        // The unit, unless the label or the numbers already say it.
        let unit = data.unit();
        if !(unit.is_empty() || unit == "$" || unit == "%" || data.label.ends_with(unit)) {
            ui.weak(unit);
        }
        let swatch = |ui: &mut egui::Ui, color| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(18.0, 12.0), egui::Sense::hover());
            ui.painter().rect_filled(rect, 2.0, color);
        };
        let n = data.n_classes();
        egui::Grid::new("legend")
            .num_columns(3)
            .spacing([8.0, 2.0])
            .show(ui, |ui| {
                // Highest class first, as on most map legends.
                for class in (0..n).rev() {
                    swatch(ui, data.class_color(class, dark));
                    ui.label(data.class_label(class));
                    ui.weak(cells_text(data.counts[class]));
                    ui.end_row();
                }
                if data.has_missing {
                    swatch(ui, colors::no_data(dark));
                    ui.label("no data");
                    let missing = data.values.iter().filter(|v| v.is_nan()).count();
                    ui.weak(cells_text(missing));
                    ui.end_row();
                }
            });
    }

    /// One row per kind of region (state, territory…), with sample colors.
    fn political_legend(&self, ui: &mut egui::Ui) {
        let Some(base) = &self.base else { return };
        let dark = ui.visuals().dark_mode;
        ui.label(RichText::new(&self.layer_data.label).strong());
        let mut regions = HashMap::new();
        let mut cells = HashMap::new();
        for (_, region) in base.regions.iter() {
            *regions.entry(region.kind).or_insert(0) += 1;
        }
        for c in self.grid.indices() {
            if let Some(r) = base.regions.of(c) {
                *cells.entry(base.regions.get(r).kind).or_insert(0) += 1;
            }
        }
        egui::Grid::new("political_legend")
            .num_columns(3)
            .spacing([8.0, 2.0])
            .show(ui, |ui| {
                for kind in RegionKind::ALL {
                    let Some(&n) = regions.get(&kind) else {
                        continue;
                    };
                    // States and territories show three of their colors.
                    let samples: Vec<Color32> = match kind {
                        RegionKind::State | RegionKind::Territory => (0..3)
                            .map(|slot| {
                                let sample = xix_core::base::Region {
                                    id: String::new(),
                                    name: String::new(),
                                    kind,
                                };
                                political::region_color(&sample, slot, dark)
                            })
                            .collect(),
                        _ => base
                            .regions
                            .iter()
                            .find(|(_, r)| r.kind == kind)
                            .map(|(i, r)| {
                                political::region_color(r, self.region_slots[i.index()], dark)
                            })
                            .into_iter()
                            .collect(),
                    };
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(18.0, 12.0), egui::Sense::hover());
                    let w = rect.width() / samples.len().max(1) as f32;
                    for (k, color) in samples.iter().enumerate() {
                        let part = egui::Rect::from_min_size(
                            rect.min + egui::vec2(w * k as f32, 0.0),
                            egui::vec2(w, rect.height()),
                        );
                        ui.painter().rect_filled(part, 0.0, *color);
                    }
                    let plural = if n == 1 { "" } else { "s" };
                    ui.label(format!("{} ({n})", kind.label()))
                        .on_hover_text(format!("{n} region{plural}"));
                    ui.weak(cells_text(cells.get(&kind).copied().unwrap_or(0)));
                    ui.end_row();
                }
            });
    }

    /// The details window of the selected hex. Closing it (or Escape)
    /// clears the selection.
    fn cell_window(&mut self, ctx: &egui::Context, map_rect: egui::Rect) {
        let Some(idx) = self.selected else { return };
        let title = self
            .base
            .as_ref()
            .and_then(|b| b.names.name(idx))
            .map_or_else(|| format!("Hex {}", self.grid.h3(idx)), str::to_owned);
        let mut open = true;
        egui::Window::new(RichText::new(title).strong())
            // A fixed id: the title changes with the hex, the window stays put.
            .id(egui::Id::unique("cell_window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            // Top left: the 1850 frontier, away from the crowded East where
            // most clicks land. The window remembers where it is dragged.
            .default_pos(map_rect.left_top() + egui::vec2(10.0, 10.0))
            .default_width(300.0)
            .show(ctx, |ui| self.cell_details(ui, idx));
        if !open || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.selected = None;
        }
    }

    fn cell_details(&self, ui: &mut egui::Ui, idx: CellIdx) {
        if let Some(base) = &self.base {
            if let Some(region) = base.regions.of(idx).map(|r| base.regions.get(r)) {
                ui.label(format!("{} · {}", region.name, region.kind.label()));
            }
            if base
                .names
                .name(idx)
                .is_some_and(|n| n.ends_with("(as of 1900)"))
            {
                ui.weak("No county here in 1850: named after the county of 1900.");
            }
            let also = base.names.also(idx);
            if !also.is_empty() {
                ui.weak(format!("Also parts of {}", also.join(", ")));
            }
            if let Some(pop) = base.cells.get("pop_total").and_then(|v| v.get(idx)) {
                let land = base.cells.land_km2(idx).filter(|a| *a > 0.0);
                let mut text = layers::format_value(pop, "people", 0);
                if let Some(land) = land {
                    let density = pop / land;
                    let decimals = layers::auto_decimals(density);
                    text += &format!(" · {}", layers::format_value(density, "per km²", decimals));
                }
                ui.label(RichText::new(text).size(16.0).strong());
            }
            ui.add_space(4.0);

            // One section per variable group, in catalog order.
            let mut groups: Vec<&str> = Vec::new();
            for var in base.cells.variables() {
                if !groups.contains(&var.info.group.as_str()) {
                    groups.push(&var.info.group);
                }
            }
            for group in groups {
                egui::CollapsingHeader::new(modes::capitalized(group))
                    .id_salt(("cell_group", group))
                    .default_open(group == "population")
                    .show(ui, |ui| {
                        egui::Grid::new(("cell_vars", group))
                            .num_columns(3)
                            .striped(true)
                            .show(ui, |ui| {
                                for var in base.cells.variables() {
                                    if var.info.group == group {
                                        census_row(ui, base, var, idx);
                                    }
                                }
                            });
                    });
            }
        }

        if !self.sim_layers.is_empty() {
            egui::CollapsingHeader::new("Toy economy")
                .id_salt("cell_economy")
                .show(ui, |ui| {
                    egui::Grid::new("cell_economy_grid")
                        .num_columns(2)
                        .striped(true)
                        .show(ui, |ui| {
                            for layer in &self.sim_layers {
                                ui.label(layer.name);
                                let value =
                                    layer.values.get(idx.index()).copied().unwrap_or(f64::NAN);
                                ui.label(layers::format_value(value, layer.unit, layer.decimals));
                                ui.end_row();
                            }
                        });
                });
        }

        egui::CollapsingHeader::new("Hex")
            .id_salt("cell_hex")
            .show(ui, |ui| {
                let center = self.grid.center(idx);
                egui::Grid::new("cell_hex_grid")
                    .num_columns(2)
                    .striped(true)
                    .show(ui, |ui| {
                        ui.label("H3 id");
                        ui.monospace(self.grid.h3(idx).to_string());
                        ui.end_row();
                        ui.label("Center");
                        ui.label(format!("{:.3}°, {:.3}°", center.lat(), center.lng()));
                        ui.end_row();
                        ui.label("Area");
                        ui.label(format!("{:.0} km²", self.grid.area_km2(idx)));
                        ui.end_row();
                        ui.label("Neighbors");
                        ui.label(self.grid.neighbors(idx).len().to_string());
                        ui.end_row();
                    });
            });
    }

    /// Every state with its cell count and the current census variable (or
    /// population), largest first.
    fn states_table(&self, ui: &mut egui::Ui) {
        let Some(base) = &self.base else { return };
        let cells = &base.cells;
        let var = match self.layer_data.choice {
            LayerChoice::Base(i) => cells.variables().get(i),
            _ => cells.get("pop_total"),
        };
        let Some(var) = var else { return };
        egui::CollapsingHeader::new(RichText::new("States").strong())
            .default_open(false)
            .show(ui, |ui| {
                let values = base.regions.aggregate(cells, var);
                let counts = base.regions.cell_counts();
                let mut rows: Vec<_> = base.regions.iter().collect();
                let key = |r: &xix_core::base::RegionIdx| {
                    let v = values[r.index()];
                    if v.is_nan() { f64::NEG_INFINITY } else { v }
                };
                rows.sort_by(|a, b| key(&b.0).total_cmp(&key(&a.0)));
                let unit = layers::display_unit(&var.info.unit);
                egui::Grid::new("states")
                    .num_columns(3)
                    .striped(true)
                    .show(ui, |ui| {
                        ui.weak("State");
                        ui.weak(&var.info.label);
                        ui.weak("Cells");
                        ui.end_row();
                        for (idx, region) in rows {
                            let v = values[idx.index()];
                            ui.label(&region.name);
                            ui.label(layers::format_value(v, unit, layers::auto_decimals(v)));
                            ui.label(counts[idx.index()].to_string());
                            ui.end_row();
                        }
                    });
            });
        ui.separator();
    }

    fn chart_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("chart")
                .selected_text(charts::CHARTS[self.chart].title)
                .show_ui(ui, |ui| {
                    for (i, chart) in charts::CHARTS.iter().enumerate() {
                        ui.selectable_value(&mut self.chart, i, chart.title);
                    }
                });
            if self.history.is_empty() {
                ui.weak("Press Play (or Space) to start the simulation.");
            }
        });
        charts::show(ui, &self.history, &charts::CHARTS[self.chart]);
    }

    fn map_panel(&mut self, ui: &mut egui::Ui) {
        let dark = ui.visuals().dark_mode;
        let mut outlines = Vec::new();
        if let Some(s) = self.selected {
            outlines.push((s, Stroke::new(2.5, ui.visuals().strong_text_color())));
        }
        if let Some(h) = self.hovered.filter(|&h| Some(h) != self.selected) {
            outlines.push((h, Stroke::new(1.5, ui.visuals().text_color())));
        }
        let borders = if self.show_borders {
            Stroke::new(1.0, ui.visuals().text_color().gamma_multiply(0.6))
        } else {
            Stroke::NONE
        };

        // `self.map` is borrowed mutably while the closure reads
        // `self.layer_data`: Rust allows this because they are different fields.
        let layer_data = &self.layer_data;
        let no_data = colors::no_data(dark);
        // Political colors per region, computed once per frame (a few dozen).
        let region_colors: Vec<Color32> = self.base.as_ref().map_or_else(Vec::new, |b| {
            b.regions
                .iter()
                .map(|(i, r)| political::region_color(r, self.region_slots[i.index()], dark))
                .collect()
        });
        let shading = match (&self.hillshade, layer_data.style, self.relief) {
            (Some(shade), Style::Hypsometric, true) => Some(shade.as_slice()),
            _ => None,
        };
        let map = self.map.show(
            ui,
            &self.grid,
            |idx| match layer_data.style {
                Style::Political => layer_data
                    .values
                    .get(idx.index())
                    .filter(|v| !v.is_nan())
                    .and_then(|&r| region_colors.get(r as usize).copied())
                    .unwrap_or(no_data),
                _ => match layer_data.class_of(idx) {
                    Some(c) => {
                        let color = layer_data.class_color(c, dark);
                        shading.map_or(color, |s| colors::shade(color, s[idx.index()]))
                    }
                    None => no_data,
                },
            },
            borders,
            &outlines,
        );

        let map_rect = map.response.rect;
        self.hovered = map.hovered;
        if map.clicked.is_some() {
            self.selected = map.clicked;
        }
        if let Some(idx) = map.hovered {
            let mut lines = Vec::new();
            if let Some(base) = &self.base {
                let region = base.regions.of(idx).map(|r| base.regions.get(r));
                let place = match (base.names.name(idx), region) {
                    (Some(name), Some(r)) => format!("{name}, {}", r.name),
                    (Some(name), None) => name.to_owned(),
                    (None, Some(r)) => r.name.clone(),
                    (None, None) => String::new(),
                };
                if !place.is_empty() {
                    lines.push(place);
                }
                if layer_data.style == Style::Political
                    && let Some(r) = region
                {
                    lines.push(r.kind.label().to_owned());
                }
            }
            if layer_data.style != Style::Political {
                lines.push(format!(
                    "{}: {}",
                    layer_data.label,
                    layer_data.format_cell(idx)
                ));
            }
            map.response.on_hover_ui_at_pointer(|ui| {
                ui.label(lines.join("\n"));
            });
        }
        self.legend_overlay(ui, map_rect);
        self.cell_window(&ui.ctx().clone(), map_rect);
    }
}

/// "1 cell", "12 cells".
fn cells_text(n: usize) -> String {
    if n == 1 {
        "1 cell".to_owned()
    } else {
        format!("{n} cells")
    }
}

/// One census variable in the inspector: label, the cell's value, and its
/// quality, with the source on hover.
fn census_row(ui: &mut egui::Ui, base: &BaseData, var: &CellVariable, idx: CellIdx) {
    let info = &var.info;
    ui.label(info.label.as_str())
        .on_hover_text(info.description.as_str());
    let unit = layers::display_unit(&info.unit);
    match (var.get(idx), var.provenance[idx.index()]) {
        (Some(v), Some(p)) => {
            ui.label(layers::format_value(v, unit, layers::auto_decimals(v)));
            let source = base.cells.source(p.source);
            ui.weak(p.quality.label()).on_hover_text(format!(
                "{}\n{}: {}",
                source.title,
                p.quality.label(),
                p.quality.explain()
            ));
        }
        _ => {
            ui.weak("no data");
            ui.label("");
        }
    }
    ui.end_row();
}

impl eframe::App for XixApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.receive_updates();
        egui::Panel::top("controls").show(ui, |ui| {
            ui.add_space(3.0);
            self.controls(ui);
            ui.add_space(3.0);
        });
        egui::Panel::right("side_panel")
            .resizable(true)
            .default_size(330.0)
            .show(ui, |ui| self.side_panel(ui));
        egui::Panel::bottom("charts")
            .resizable(true)
            .default_size(220.0)
            .show(ui, |ui| self.chart_panel(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(ui.visuals().extreme_bg_color))
            .show(ui, |ui| self.map_panel(ui));
    }
}
