//! `xix-app`: the desktop viewer.
//!
//! Usage: `cargo run -p xix-app --release -- [scenario.toml] [--play]`
//!
//! `--play` starts the simulation as soon as the window opens.

mod charts;
mod colors;
mod layers;
mod map_view;
mod sim_thread;

use std::sync::Arc;

use anyhow::{Result, anyhow};
use eframe::egui::{self, RichText, Stroke};
use layers::{Layer, LayerChoice, LayerData, Scale};
use map_view::MapView;
use sim_thread::{Command, SimHandle, Speed, Update};
use xix_core::base::{BaseData, CellVariable};
use xix_core::{AlbersEqualArea, CellIdx, CellLayer, Date, Grid};
use xix_data::{Scenario, World};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let autoplay = args.iter().any(|a| a == "--play");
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
            Ok(Box::new(XixApp::new(scenario, world, handle)))
        }),
    )
    .map_err(|e| anyhow!("window error: {e}"))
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
    /// Show census layers per state instead of per cell.
    by_state: bool,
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
            Some(LayerData::base(i, &b.cells, &b.regions, &grid, false))
        });
        let layer_data = population.unwrap_or_else(|| LayerData::geo(Layer::Latitude, &grid));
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
            by_state: false,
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

    /// Computes the values of a layer.
    fn layer(&self, choice: LayerChoice) -> LayerData {
        match (choice, &self.base) {
            (LayerChoice::Base(i), Some(b)) => {
                LayerData::base(i, &b.cells, &b.regions, &self.grid, self.by_state)
            }
            (LayerChoice::Sim(i), _) if i < self.sim_layers.len() => {
                LayerData::sim(i, &self.sim_layers[i])
            }
            (LayerChoice::Geo(layer), _) => LayerData::geo(layer, &self.grid),
            // A base layer without base data, or a sim layer that is gone.
            _ => LayerData::geo(Layer::Latitude, &self.grid),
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
            self.layer_data = LayerData::sim(i, layer);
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

        self.layer_picker(ui);
        ui.add_space(4.0);
        self.legend(ui);
        if self.base.is_some() {
            ui.checkbox(&mut self.show_borders, "State borders");
        }
        ui.separator();

        // Show the hovered cell, or else the selected one.
        match self
            .hovered
            .map(|c| ("Hovered cell", c))
            .or(self.selected.map(|c| ("Selected cell", c)))
        {
            Some((title, idx)) => self.cell_info(ui, title, idx),
            None => {
                ui.weak("Hover over a cell to inspect it; click to select.");
            }
        }
        ui.separator();

        self.states_table(ui);

        ui.add_space(4.0);
        if ui.button("Reset view").clicked() {
            self.map.reset_view();
        }
        ui.weak("Drag to pan · scroll to zoom · Space to play/pause");
    }

    fn layer_picker(&mut self, ui: &mut egui::Ui) {
        let mut choice = self.layer_data.choice;
        let by_state_before = self.by_state;

        ui.label(RichText::new("Geography").strong());
        for layer in Layer::ALL {
            ui.radio_value(&mut choice, LayerChoice::Geo(layer), layer.label());
        }

        // A clone of the `Arc` (a pointer copy), so the closure below can
        // read the data while `self.by_state` is borrowed mutably.
        if let Some(base) = self.base.clone() {
            ui.add_space(4.0);
            let year = base.cells.year();
            egui::CollapsingHeader::new(RichText::new(format!("Census {year}")).strong())
                .default_open(true)
                .show(ui, |ui| {
                    for (i, var) in base.cells.variables().iter().enumerate() {
                        ui.radio_value(&mut choice, LayerChoice::Base(i), var.info.label.as_str())
                            .on_hover_text(var.info.description.as_str());
                    }
                    ui.checkbox(&mut self.by_state, "By state").on_hover_text(
                        "Each cell shows its state's value: totals become densities over the \
                         state's land, rates and shares become the state's mean.",
                    );
                });
        }

        ui.add_space(4.0);
        let placeholder = if self.base.is_some() {
            "Phase 2 placeholder: households placed by the 1850 free population, \
             nothing else calibrated"
        } else {
            "Phase 2 placeholder: synthetic population, not 1850 data"
        };
        ui.label(RichText::new("Toy economy").strong())
            .on_hover_text(placeholder);
        for (i, layer) in self.sim_layers.iter().enumerate() {
            ui.radio_value(&mut choice, LayerChoice::Sim(i), layer.name);
        }

        let by_state_changed = self.by_state != by_state_before;
        if choice != self.layer_data.choice
            || (by_state_changed && matches!(choice, LayerChoice::Base(_)))
        {
            self.layer_data = self.layer(choice);
        }
    }

    /// A horizontal color bar with the layer's range, plus a swatch for
    /// cells with no data.
    fn legend(&self, ui: &mut egui::Ui) {
        let dark = ui.visuals().dark_mode;
        let data = &self.layer_data;
        ui.label(&data.label);
        let width = ui.available_width().min(260.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 12.0), egui::Sense::hover());
        let steps = 48;
        for k in 0..steps {
            let t0 = k as f32 / steps as f32;
            let t1 = (k + 1) as f32 / steps as f32;
            let seg = egui::Rect::from_x_y_ranges(
                rect.left() + t0 * width..=rect.left() + t1 * width,
                rect.y_range(),
            );
            ui.painter()
                .rect_filled(seg, 0.0, colors::sequential((t0 + t1) / 2.0, dark));
        }
        ui.horizontal(|ui| {
            ui.set_width(width);
            if data.min.is_finite() {
                // On a log scale the lowest values (and zeros) share the
                // bottom color.
                let low = if data.scale == Scale::Log { "≤ " } else { "" };
                ui.label(format!("{low}{}", data.format(data.min)));
                if data.scale == Scale::Log {
                    // The middle of a log scale is the geometric mean.
                    ui.weak(format!("· {} ·", data.format(data.value_at(0.5))));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(data.format(data.max));
                });
            } else {
                ui.weak("no values");
            }
        });
        ui.horizontal(|ui| {
            if data.scale == Scale::Log {
                ui.weak("log scale")
                    .on_hover_text("Equal color steps are equal ratios (×10, ×100…).");
            }
            if data.has_missing {
                let (swatch, _) =
                    ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                ui.painter().rect_filled(swatch, 2.0, colors::no_data(dark));
                ui.weak("no data");
            }
        });
    }

    fn cell_info(&self, ui: &mut egui::Ui, title: &str, idx: CellIdx) {
        ui.label(RichText::new(title).strong());
        let center = self.grid.center(idx);
        egui::Grid::new("cell_info")
            .num_columns(2)
            .striped(true)
            .show(ui, |ui| {
                if let Some(base) = &self.base {
                    ui.label("State");
                    let region = base.regions.of(idx).map(|r| base.regions.get(r));
                    ui.label(region.map_or("–", |r| r.name.as_str()));
                    ui.end_row();
                }
                ui.label("H3 id");
                ui.monospace(self.grid.h3(idx).to_string());
                ui.end_row();
                ui.label("Center");
                ui.label(format!("{:.3}°, {:.3}°", center.lat(), center.lng()));
                ui.end_row();
                ui.label("Area");
                ui.label(format!("{:.0} km²", self.grid.area_km2(idx)));
                ui.end_row();
                if self.by_state && matches!(self.layer_data.choice, LayerChoice::Base(_)) {
                    ui.label(&self.layer_data.label);
                    ui.label(self.layer_data.format_cell(idx));
                    ui.end_row();
                }
                for layer in &self.sim_layers {
                    ui.label(layer.name);
                    let value = layer.values.get(idx.index()).copied().unwrap_or(f64::NAN);
                    ui.label(layers::format_value(value, layer.unit, layer.decimals));
                    ui.end_row();
                }
            });

        if let Some(base) = &self.base {
            ui.add_space(4.0);
            ui.label(RichText::new(format!("Census {}", base.cells.year())).strong())
                .on_hover_text("Hover over a quality for the source.");
            egui::Grid::new("cell_census")
                .num_columns(3)
                .striped(true)
                .show(ui, |ui| {
                    for var in base.cells.variables() {
                        census_row(ui, base, var, idx);
                    }
                });
        }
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
        let map = self.map.show(
            ui,
            &self.grid,
            |idx| {
                layer_data
                    .normalized(idx)
                    .map_or(no_data, |t| colors::sequential(t, dark))
            },
            borders,
            &outlines,
        );

        self.hovered = map.hovered;
        if map.clicked.is_some() {
            self.selected = map.clicked;
        }
        if let Some(idx) = map.hovered {
            let mut text = format!("{}: {}", layer_data.label, layer_data.format_cell(idx));
            if let Some(base) = &self.base
                && let Some(r) = base.regions.of(idx)
            {
                text = format!("{}\n{text}", base.regions.get(r).name);
            }
            map.response.on_hover_ui_at_pointer(|ui| {
                ui.label(text);
            });
        }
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
