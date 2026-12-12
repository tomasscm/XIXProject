//! Colors for map layers and charts.
//!
//! Map layers are binned: each cell gets one of at most ten classes, and each
//! class one color. Low classes sit close to the background color, so on a
//! light background the palette runs light→dark and on a dark background
//! dark→light.

pub use eframe::egui::Color32;

/// The ten class colors, low → high on a light background: viridis (CC0),
/// sampled at ten even steps.
///
/// One hue cannot carry ten classes: even spaced evenly in OKLab, ten blues
/// differ by only ~7.5 between neighbors (OKLab × 100), and our earlier blue
/// ramp by 5.3. Viridis changes hue as it darkens, so neighbors differ by
/// 7.9–10.2, its lightness rises evenly, and it stays readable with
/// red-green color blindness.
const CLASSES: [[u8; 3]; 10] = [
    [0xfd, 0xe7, 0x25],
    [0xb5, 0xde, 0x2b],
    [0x6e, 0xce, 0x58],
    [0x35, 0xb7, 0x79],
    [0x1f, 0x9e, 0x89],
    [0x26, 0x82, 0x8e],
    [0x31, 0x68, 0x8e],
    [0x3e, 0x49, 0x89],
    [0x48, 0x28, 0x78],
    [0x44, 0x01, 0x54],
];

/// The most classes a layer can have.
pub const MAX_CLASSES: usize = CLASSES.len();

/// Color of class `class` (0 = lowest) in a layer with `n` classes. Fewer
/// than ten classes spread over the whole palette, so the lowest and highest
/// keep the end colors.
pub fn class_color(class: usize, n: usize, dark_mode: bool) -> Color32 {
    let last = MAX_CLASSES - 1;
    let along = if n <= 1 {
        last / 2
    } else {
        (class.min(n - 1) * last + (n - 1) / 2) / (n - 1) // rounded
    };
    let [r, g, b] = CLASSES[if dark_mode { last - along } else { along }];
    Color32::from_rgb(r, g, b)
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

/// Political map fills: six colors where every pair differs by at least 16
/// (OKLab × 100) to normal vision and 8.4 under protanopia or deuteranopia
/// (Machado 2009), found by a max–min search over light, moderately
/// saturated colors. Neighboring regions always get different slots (see
/// `political.rs`), and borders are drawn too. They are lighter than chart
/// colors on purpose: large areas read better in soft tints.
const POLITICAL: [Color32; 6] = [
    Color32::from_rgb(0xd4, 0x80, 0x53), // terracotta
    Color32::from_rgb(0xee, 0xa3, 0xc9), // pink
    Color32::from_rgb(0xc5, 0xc4, 0x63), // olive
    Color32::from_rgb(0x64, 0xa8, 0x8f), // sea green
    Color32::from_rgb(0x95, 0x8c, 0xde), // periwinkle
    Color32::from_rgb(0x5d, 0xcd, 0xfa), // sky
];

/// Number of political colors.
pub const POLITICAL_SLOTS: usize = POLITICAL.len();

pub fn political(slot: usize) -> Color32 {
    POLITICAL[slot % POLITICAL.len()]
}

/// US land with no territorial government: a warm neutral, between the
/// political tints and the no-data gray.
pub fn unorganized(dark_mode: bool) -> Color32 {
    if dark_mode {
        Color32::from_rgb(0x5c, 0x57, 0x4e)
    } else {
        Color32::from_rgb(0xe6, 0xdf, 0xcf)
    }
}

/// Hypsometric tints for the elevation bands (see `terrain::BANDS_M`), low
/// to high: greens, then tans and browns, then gray and near-white peaks.
/// Neighboring bands differ by 7.9–11 (OKLab × 100), 6.5 or more under
/// red-green color blindness; relief shading adds a second cue.
const TERRAIN: [Color32; 10] = [
    Color32::from_rgb(0x4f, 0x9a, 0x5e),
    Color32::from_rgb(0x86, 0xb8, 0x73),
    Color32::from_rgb(0xbd, 0xd3, 0x89),
    Color32::from_rgb(0xec, 0xe5, 0x9a),
    Color32::from_rgb(0xf0, 0xc4, 0x7f),
    Color32::from_rgb(0xd8, 0xa0, 0x66),
    Color32::from_rgb(0xb9, 0x84, 0x55),
    Color32::from_rgb(0x91, 0x67, 0x4b),
    Color32::from_rgb(0x8e, 0x8b, 0x88),
    Color32::from_rgb(0xe3, 0xe0, 0xdc),
];

/// The color of elevation band `band` (0 = lowest). Fixed colors: a band
/// means the same height on every map and in both themes.
pub fn terrain(band: usize) -> Color32 {
    TERRAIN[band.min(TERRAIN.len() - 1)]
}

/// `a` moved a fraction `t` of the way to `b`.
pub fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let mix = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}

/// Relief shading: `factor` below 1 darkens toward black, above 1 lightens
/// toward white (1 leaves the color as it is).
pub fn shade(color: Color32, factor: f32) -> Color32 {
    if factor < 1.0 {
        blend(color, Color32::BLACK, 1.0 - factor)
    } else {
        blend(color, Color32::WHITE, factor - 1.0)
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
    fn classes_spread_over_the_palette() {
        let yellow = Color32::from_rgb(0xfd, 0xe7, 0x25);
        let purple = Color32::from_rgb(0x44, 0x01, 0x54);
        assert_eq!(class_color(0, 10, false), yellow);
        assert_eq!(class_color(9, 10, false), purple);
        // Dark mode flips the palette: low values are dark.
        assert_eq!(class_color(0, 10, true), purple);
        // Three classes use the ends and the middle.
        assert_eq!(class_color(0, 3, false), yellow);
        assert_eq!(class_color(2, 3, false), purple);
        assert_eq!(class_color(1, 3, false), class_color(5, 10, false));
    }

    #[test]
    fn shading_and_blending() {
        let c = Color32::from_rgb(100, 150, 200);
        assert_eq!(shade(c, 1.0), c);
        assert_eq!(shade(c, 0.5), Color32::from_rgb(50, 75, 100));
        assert_eq!(shade(c, 2.0), Color32::WHITE);
        assert_eq!(
            blend(Color32::BLACK, Color32::WHITE, 0.5),
            Color32::from_gray(128)
        );
        assert_eq!(political(POLITICAL_SLOTS), political(0), "slots wrap");
    }
}
