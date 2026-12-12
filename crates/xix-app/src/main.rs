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
use layers::{Layer, LayerChoice, LayerData};
use map_view::MapView;
use sim_thread::{Command, SimHandle, Speed, Update};
use xix_core::{AlbersEqualArea, CellIdx, CellLayer, Date, Grid};
use xix_data::Scenario;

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
    let sim = scenario.build_demo()?;
    let grid = Arc::clone(&sim.kernel.grid);

    // Graphics backend: OpenGL ("glow") by default, or wgpu with XIX_RENDERER=wgpu.
    let renderer = match std::env::var("XIX_RENDERER").as_deref() {
        Ok("wgpu") => eframe::Renderer::Wgpu,
        _ => eframe::Renderer::Glow,
    };

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(format!("XIX — {}", scenario.name))
            .with_inner_size([1240.0, 760.0])
            .with_min_inner_size([800.0, 520.0]),
        renderer,
        ..Default::default()
    };
    eframe::run_native(
        "xix",
        options,
        // `move` hands `sim`, `scenario` and `grid` to this closure, which
        // runs once when the window exists. The simulation thread starts there
        // because it needs the window's `egui::Context` to request repaints.
        Box::new(move |cc| {
            let handle = SimHandle::spawn(sim, cc.egui_ctx.clone());
            if autoplay {
                handle.send(Command::Play);
            }
            Ok(Box::new(XixApp::new(scenario, grid, handle)))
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
    map: MapView,
    layer_data: LayerData,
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
    fn new(scenario: Scenario, grid: Arc<Grid>, sim: SimHandle) -> Self {
        let map = MapView::new(&grid, AlbersEqualArea::conus());
        let layer_data = LayerData::geo(Layer::Latitude, &grid);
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
            map,
            layer_data,
            hovered: None,
            selected: None,
            sim,
            sim_layers: Vec::new(),
            history: charts::History::default(),
            speed: Speed::DaysPerSecond(30.0),
            chart: 0,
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
        ui.add_space(6.0);
        ui.heading(&self.scenario.name);
        ui.label(format!(
            "{} cells · H3 resolution {} · {:.2} million km²",
            self.grid.len(),
            self.grid.resolution(),
            self.grid.total_area_km2() / 1e6
        ));
        ui.weak(format!("{} days simulated", self.status.days_run));
        ui.separator();

        let mut choice = self.layer_data.choice;
        ui.label(RichText::new("Geography").strong());
        for layer in Layer::ALL {
            ui.radio_value(&mut choice, LayerChoice::Geo(layer), layer.label());
        }
        ui.add_space(4.0);
        ui.label(RichText::new("Toy economy").strong())
            .on_hover_text("Phase 2 placeholder: synthetic population, not 1850 data");
        for (i, layer) in self.sim_layers.iter().enumerate() {
            ui.radio_value(&mut choice, LayerChoice::Sim(i), layer.name);
        }
        if choice != self.layer_data.choice {
            self.layer_data = match choice {
                LayerChoice::Geo(layer) => LayerData::geo(layer, &self.grid),
                LayerChoice::Sim(i) => LayerData::sim(i, &self.sim_layers[i]),
            };
        }
        ui.add_space(4.0);
        self.legend(ui);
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

        if ui.button("Reset view").clicked() {
            self.map.reset_view();
        }
        ui.weak("Drag to pan · scroll to zoom · Space to play/pause");
    }

    /// A horizontal color bar with the layer's min and max.
    fn legend(&self, ui: &mut egui::Ui) {
        let dark = ui.visuals().dark_mode;
        let width = ui.available_width().min(240.0);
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
            ui.label(self.layer_data.format(self.layer_data.min));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(self.layer_data.format(self.layer_data.max));
            });
        });
    }

    fn cell_info(&self, ui: &mut egui::Ui, title: &str, idx: CellIdx) {
        ui.label(RichText::new(title).strong());
        let center = self.grid.center(idx);
        egui::Grid::new("cell_info")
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
                for layer in &self.sim_layers {
                    ui.label(layer.name);
                    let value = layer.values.get(idx.index()).copied().unwrap_or(f64::NAN);
                    ui.label(layers::format_value(value, layer.unit, layer.decimals));
                    ui.end_row();
                }
            });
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

        // `self.map` is borrowed mutably while the closure reads
        // `self.layer_data`: Rust allows this because they are different fields.
        let layer_data = &self.layer_data;
        let map = self.map.show(
            ui,
            &self.grid,
            |idx| colors::sequential(layer_data.normalized(idx), dark),
            &outlines,
        );

        self.hovered = map.hovered;
        if map.clicked.is_some() {
            self.selected = map.clicked;
        }
        if let Some(idx) = map.hovered {
            let text = format!("{}: {}", layer_data.label, layer_data.format_cell(idx));
            map.response.on_hover_ui_at_pointer(|ui| {
                ui.label(text);
            });
        }
    }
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
            .default_size(300.0)
            .show(ui, |ui| self.side_panel(ui));
        egui::Panel::bottom("charts")
            .resizable(true)
            .default_size(240.0)
            .show(ui, |ui| self.chart_panel(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(ui.visuals().extreme_bg_color))
            .show(ui, |ui| self.map_panel(ui));
    }
}
