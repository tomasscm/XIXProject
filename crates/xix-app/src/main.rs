//! `xix-app`: the desktop viewer.
//!
//! Usage: `cargo run -p xix-app --release -- [scenario.toml]`

mod colors;
mod layers;
mod map_view;

use anyhow::{Result, anyhow};
use eframe::egui::{self, RichText, Stroke};
use layers::{Layer, LayerData};
use map_view::MapView;
use xix_core::{AlbersEqualArea, CellIdx, Grid};
use xix_data::Scenario;

fn main() -> Result<()> {
    let scenario_path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "scenarios/us1850.toml".to_owned());
    // Load everything before opening the window, so errors go to the terminal.
    let scenario = Scenario::load(&scenario_path)?;
    let grid = scenario.build_grid()?;

    // Graphics backend: OpenGL ("glow") by default, or wgpu with XIX_RENDERER=wgpu.
    let renderer = match std::env::var("XIX_RENDERER").as_deref() {
        Ok("wgpu") => eframe::Renderer::Wgpu,
        _ => eframe::Renderer::Glow,
    };

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(format!("XIX — {}", scenario.name))
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([640.0, 400.0]),
        renderer,
        ..Default::default()
    };
    eframe::run_native(
        "xix",
        options,
        Box::new(|_cc| Ok(Box::new(XixApp::new(scenario, grid)))),
    )
    .map_err(|e| anyhow!("window error: {e}"))
}

struct XixApp {
    scenario: Scenario,
    grid: Grid,
    map: MapView,
    layer_data: LayerData,
    hovered: Option<CellIdx>,
    selected: Option<CellIdx>,
}

impl XixApp {
    fn new(scenario: Scenario, grid: Grid) -> Self {
        let map = MapView::new(&grid, AlbersEqualArea::conus());
        let layer_data = LayerData::compute(Layer::Latitude, &grid);
        Self {
            scenario,
            grid,
            map,
            layer_data,
            hovered: None,
            selected: None,
        }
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
        ui.separator();

        ui.label(RichText::new("Layer").strong());
        let mut layer = self.layer_data.layer;
        for candidate in Layer::ALL {
            ui.radio_value(&mut layer, candidate, candidate.label());
        }
        if layer != self.layer_data.layer {
            self.layer_data = LayerData::compute(layer, &self.grid);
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
        ui.weak("Drag to pan · scroll to zoom");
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
                ui.label("Neighbors");
                ui.label(self.grid.neighbors(idx).len().to_string());
                ui.end_row();
                ui.label(self.layer_data.layer.label());
                ui.label(self.layer_data.format(self.layer_data.values[idx.index()]));
                ui.end_row();
            });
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
            let text = format!(
                "{}: {}",
                layer_data.layer.label(),
                layer_data.format(layer_data.values[idx.index()])
            );
            map.response.on_hover_ui_at_pointer(|ui| {
                ui.label(text);
            });
        }
    }
}

impl eframe::App for XixApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::right("side_panel")
            .resizable(true)
            .default_size(300.0)
            .show(ui, |ui| self.side_panel(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(ui.visuals().extreme_bg_color))
            .show(ui, |ui| self.map_panel(ui));
    }
}
