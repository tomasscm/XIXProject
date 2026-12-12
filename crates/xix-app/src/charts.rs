//! Time-series charts of the recorder's indicators.

use eframe::egui;
use egui_plot::{GridMark, Legend, Line, Plot};

use crate::colors;

/// The simulation's history as received so far, one `Vec` per column.
#[derive(Default)]
pub struct History {
    columns: Vec<&'static str>,
    x: Vec<f64>,
    data: Vec<Vec<f64>>,
}

impl History {
    pub fn set_columns(&mut self, columns: Vec<&'static str>) {
        self.data = vec![Vec::new(); columns.len()];
        self.columns = columns;
        self.x.clear();
    }

    pub fn push(&mut self, x: f64, row: &[f64]) {
        self.x.push(x);
        for (column, &value) in self.data.iter_mut().zip(row) {
            column.push(value);
        }
    }

    fn column(&self, name: &str) -> Option<&[f64]> {
        let i = self.columns.iter().position(|&c| c == name)?;
        Some(&self.data[i])
    }

    pub fn is_empty(&self) -> bool {
        self.x.is_empty()
    }
}

/// One chart: series sharing a unit (never two scales on one axis).
pub struct Chart {
    pub title: &'static str,
    pub unit: &'static str,
    /// Multiplier from recorded values to the unit shown.
    pub scale: f64,
    /// Trailing mean over this many days (1 = raw values).
    pub smooth_days: usize,
    /// (recorder column, legend label)
    pub series: &'static [(&'static str, &'static str)],
}

pub const CHARTS: &[Chart] = &[
    Chart {
        title: "Money held, by sector",
        unit: "$ millions",
        scale: 1e-6,
        smooth_days: 1,
        series: &[
            ("money.households", "Households"),
            ("money.producers", "Producers"),
            ("money.government", "Government"),
        ],
    },
    Chart {
        title: "Flows (30-day average)",
        unit: "$ millions per day",
        scale: 1e-6,
        smooth_days: 30,
        series: &[
            ("flow.wages", "Wages"),
            ("flow.consumption", "Consumption"),
            ("flow.government_purchases", "Government purchases"),
            ("flow.taxes", "Taxes"),
        ],
    },
    Chart {
        title: "Mean wage",
        unit: "$ per worker-day",
        scale: 1.0,
        smooth_days: 1,
        series: &[("wage.mean", "Wage")],
    },
    Chart {
        title: "Households",
        unit: "millions",
        scale: 1e-6,
        smooth_days: 1,
        series: &[("households", "Households")],
    },
    Chart {
        title: "Household particles",
        unit: "particles",
        scale: 1.0,
        smooth_days: 1,
        series: &[("particles", "Particles")],
    },
    Chart {
        title: "Tax rate",
        unit: "% of money holdings, yearly",
        scale: 100.0,
        smooth_days: 1,
        series: &[("tax_rate", "Tax rate")],
    },
];

pub fn show(ui: &mut egui::Ui, history: &History, chart: &Chart) {
    let dark = ui.visuals().dark_mode;
    let mut plot = Plot::new(chart.title)
        .y_axis_label(chart.unit)
        .allow_scroll(false)
        .x_axis_formatter(|mark: GridMark, _range| {
            // Whole years as "1855", anything finer with two decimals.
            if mark.value.fract().abs() < 1e-9 {
                format!("{:.0}", mark.value)
            } else {
                format!("{:.2}", mark.value)
            }
        });
    // A legend only when there is more than one series to tell apart.
    if chart.series.len() > 1 {
        plot = plot.legend(Legend::default());
    }
    plot.show(ui, |plot_ui| {
        for (slot, &(column, label)) in chart.series.iter().enumerate() {
            let Some(values) = history.column(column) else {
                continue;
            };
            let points = trailing_mean(values, chart.smooth_days)
                .zip(&history.x)
                .map(|(y, &x)| [x, y * chart.scale])
                .collect::<Vec<[f64; 2]>>();
            plot_ui.line(
                Line::new(label, points)
                    .color(colors::categorical(slot, dark))
                    .width(2.0),
            );
        }
    });
}

/// Mean of the last `window` values at each point (fewer at the start).
fn trailing_mean(values: &[f64], window: usize) -> impl Iterator<Item = f64> + '_ {
    let window = window.max(1);
    let mut sum = 0.0;
    values.iter().enumerate().map(move |(i, &v)| {
        sum += v;
        if i >= window {
            sum -= values[i - window];
        }
        sum / (i + 1).min(window) as f64
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trailing_mean_windows() {
        let v = [1.0, 2.0, 3.0, 4.0];
        let m: Vec<f64> = trailing_mean(&v, 2).collect();
        assert_eq!(m, vec![1.0, 1.5, 2.5, 3.5]);
        let raw: Vec<f64> = trailing_mean(&v, 1).collect();
        assert_eq!(raw, v.to_vec());
    }
}
