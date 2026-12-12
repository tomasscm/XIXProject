//! Color ramps for map layers.
//!
//! A sequential (magnitude) layer uses one hue, light to dark. Low values sit
//! close to the background color, so on a dark background the ramp runs
//! dark→light and on a light background light→dark.

use eframe::egui::Color32;

/// Sequential blue ramp, steps 100 → 700 (lightest → darkest).
const BLUE: [[u8; 3]; 13] = [
    [0xcc, 0xe3, 0xfd], // 100
    [0xb6, 0xd5, 0xf8], // 150
    [0x9d, 0xc8, 0xf7], // 200
    [0x84, 0xb9, 0xf3], // 250
    [0x6a, 0xab, 0xf1], // 300
    [0x51, 0x9c, 0xed], // 350
    [0x33, 0x8c, 0xed], // 400
    [0x25, 0x7d, 0xe0], // 450
    [0x23, 0x70, 0xcd], // 500
    [0x1b, 0x64, 0xbe], // 550
    [0x17, 0x57, 0xac], // 600
    [0x0f, 0x4a, 0x96], // 650
    [0x0e, 0x3d, 0x7e], // 700
];

/// Maps `t` in `[0, 1]` (low → high) to a color on the sequential ramp.
pub fn sequential(t: f32, dark_mode: bool) -> Color32 {
    let t = if t.is_finite() {
        t.clamp(0.0, 1.0)
    } else {
        0.0
    };
    // In dark mode, low values are the dark end of the ramp.
    let along = if dark_mode { 1.0 - t } else { t };
    let pos = along * (BLUE.len() - 1) as f32;
    let i = (pos.floor() as usize).min(BLUE.len() - 2);
    let frac = pos - i as f32;
    let [r0, g0, b0] = BLUE[i];
    let [r1, g1, b1] = BLUE[i + 1];
    let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * frac).round() as u8;
    Color32::from_rgb(mix(r0, r1), mix(g0, g1), mix(b0, b1))
}

/// Cells with no data: a neutral gray, clearly off the blue ramp at both
/// ends, so "not counted" never reads as "zero".
pub fn no_data(dark_mode: bool) -> Color32 {
    if dark_mode {
        Color32::from_rgb(0x4a, 0x4a, 0x4a)
    } else {
        Color32::from_rgb(0xd6, 0xd6, 0xd6)
    }
}

/// Categorical palette (dataviz reference, slots 1–8), for telling series
/// apart. Assigned in fixed order, never cycled into new hues.
const CATEGORICAL_LIGHT: [Color32; 8] = [
    Color32::from_rgb(0x25, 0x7d, 0xe0), // blue
    Color32::from_rgb(0xf4, 0x72, 0x30), // orange
    Color32::from_rgb(0x00, 0xb8, 0x94), // aqua
    Color32::from_rgb(0xf2, 0xa6, 0x00), // yellow
    Color32::from_rgb(0xee, 0x7f, 0xac), // magenta
    Color32::from_rgb(0x00, 0x8a, 0x17), // green
    Color32::from_rgb(0x6a, 0x4c, 0xe2), // violet
    Color32::from_rgb(0xec, 0x46, 0x47), // red
];
const CATEGORICAL_DARK: [Color32; 8] = [
    Color32::from_rgb(0x33, 0x8c, 0xed),
    Color32::from_rgb(0xe7, 0x66, 0x24),
    Color32::from_rgb(0x00, 0xa8, 0x88),
    Color32::from_rgb(0xd2, 0x8e, 0x05),
    Color32::from_rgb(0xe2, 0x4d, 0x8b),
    Color32::from_rgb(0x0a, 0xac, 0x23),
    Color32::from_rgb(0x98, 0x87, 0xef),
    Color32::from_rgb(0xeb, 0x62, 0x63),
];

/// Color of series `slot` (0-based). Charts have at most 8 series.
pub fn categorical(slot: usize, dark_mode: bool) -> Color32 {
    let palette = if dark_mode {
        &CATEGORICAL_DARK
    } else {
        &CATEGORICAL_LIGHT
    };
    palette[slot.min(palette.len() - 1)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ends_of_the_ramp() {
        assert_eq!(sequential(0.0, false), Color32::from_rgb(0xcc, 0xe3, 0xfd));
        assert_eq!(sequential(1.0, false), Color32::from_rgb(0x0e, 0x3d, 0x7e));
        assert_eq!(sequential(0.0, true), Color32::from_rgb(0x0e, 0x3d, 0x7e));
        assert_eq!(sequential(f32::NAN, false), sequential(0.0, false));
    }
}
