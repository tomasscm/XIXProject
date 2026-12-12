//! The terrain map: fixed elevation bands and relief shading.

use xix_core::{CellIdx, Grid};

/// The variable the terrain map draws with hypsometric tints.
pub const ELEVATION: &str = "elevation_mean_m";

/// Upper bounds of the elevation bands, in meters: finer low down, where
/// most of the country (and the difference between a river valley and a
/// plateau) lies.
pub const BANDS_M: [f64; 9] = [
    100.0, 200.0, 300.0, 500.0, 750.0, 1000.0, 1500.0, 2000.0, 2500.0,
];

/// Light from the northwest, 45° above the horizon: the cartographers'
/// convention, which makes ridges read as raised rather than sunken.
const LIGHT_AZIMUTH_DEG: f64 = 315.0;
const LIGHT_ALTITUDE_DEG: f64 = 45.0;

/// Vertical exaggeration. Cells are ~45 km apart, so even the Front Range
/// rises only ~30 m per km between cell centers; at true scale the shading
/// would be invisible.
const EXAGGERATION: f64 = 40.0;

/// Kilometers per degree of latitude.
const KM_PER_DEG: f64 = 110.6;

/// How lit each cell is, 1.0 for flat ground: below 1 on slopes facing away
/// from the light, above on slopes facing it. Clamped to 0.55–1.3 so colors
/// stay readable. Cells without elevation get 1.0.
///
/// Each cell's slope is the plane that best fits its neighbors' elevations
/// (least squares), with distances in a local flat approximation.
pub fn hillshade(grid: &Grid, elevation: &[f64]) -> Vec<f32> {
    let (az, alt) = (
        LIGHT_AZIMUTH_DEG.to_radians(),
        LIGHT_ALTITUDE_DEG.to_radians(),
    );
    // Unit vector toward the light: x east, y north, z up.
    let light = [az.sin() * alt.cos(), az.cos() * alt.cos(), alt.sin()];
    grid.indices()
        .map(|i| match slope(grid, elevation, i) {
            Some((gx, gy)) => {
                // The surface normal of z = gx·x + gy·y (exaggerated) is
                // (-gx, -gy, 1), normalized.
                let (nx, ny) = (-gx * EXAGGERATION, -gy * EXAGGERATION);
                let len = (nx * nx + ny * ny + 1.0).sqrt();
                let lit = (nx * light[0] + ny * light[1] + light[2]) / len;
                (lit.max(0.0) / light[2]).clamp(0.55, 1.3) as f32
            }
            None => 1.0,
        })
        .collect()
}

/// The slope (rise per run, both in km) of the plane through a cell's
/// neighbors, relative to the cell: `None` without enough data.
fn slope(grid: &Grid, elevation: &[f64], i: CellIdx) -> Option<(f64, f64)> {
    let z0 = *elevation.get(i.index())?;
    if !z0.is_finite() {
        return None;
    }
    let c = grid.center(i);
    let km_per_deg_lng = KM_PER_DEG * c.lat().to_radians().cos();
    // Sums for the 2×2 normal equations of the least-squares fit.
    let (mut sxx, mut sxy, mut syy, mut sxz, mut syz) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for &j in grid.neighbors(i) {
        let z = elevation[j.index()];
        if !z.is_finite() {
            continue;
        }
        let p = grid.center(j);
        let dx = (p.lng() - c.lng()) * km_per_deg_lng;
        let dy = (p.lat() - c.lat()) * KM_PER_DEG;
        let dz = (z - z0) / 1000.0; // m → km
        sxx += dx * dx;
        sxy += dx * dy;
        syy += dy * dy;
        sxz += dx * dz;
        syz += dy * dz;
    }
    let det = sxx * syy - sxy * sxy;
    // Fewer than two neighbors in different directions: no plane.
    if det.abs() < 1e-6 {
        return None;
    }
    Some(((syy * sxz - sxy * syz) / det, (sxx * syz - sxy * sxz) / det))
}

#[cfg(test)]
mod tests {
    use super::*;
    use xix_core::h3o::{LatLng, Resolution};

    fn disk() -> Grid {
        let home = LatLng::new(39.0, -105.0).unwrap().to_cell(Resolution::Four);
        let mut cells: Vec<_> = home.grid_disk::<Vec<_>>(2);
        cells.sort();
        Grid::from_cells(cells).unwrap()
    }

    /// Elevation rising toward `(east, north)`, in meters per degree.
    fn tilted(grid: &Grid, east: f64, north: f64) -> Vec<f64> {
        grid.indices()
            .map(|i| {
                let c = grid.center(i);
                1000.0 + east * (c.lng() + 105.0) + north * (c.lat() - 39.0)
            })
            .collect()
    }

    #[test]
    fn flat_ground_is_neutral_and_slopes_face_the_light_or_not() {
        let grid = disk();
        let flat = hillshade(&grid, &vec![500.0; grid.len()]);
        assert!(flat.iter().all(|&s| (s - 1.0).abs() < 1e-6));

        // Ground rising to the east faces west, toward a northwestern light:
        // lighter. Ground rising to the west faces away from it: darker.
        let mean = |shade: &[f32]| shade.iter().copied().sum::<f32>() / shade.len() as f32;
        let rising_east = hillshade(&grid, &tilted(&grid, 300.0, 0.0));
        let rising_west = hillshade(&grid, &tilted(&grid, -300.0, 0.0));
        assert!(mean(&rising_east) > 1.05, "{}", mean(&rising_east));
        assert!(mean(&rising_west) < 0.95, "{}", mean(&rising_west));
    }

    /// On the real map, where the ETL has been run: the shading is visible
    /// (mountain slopes well away from 1) but flat land stays near 1.
    #[test]
    fn real_relief_is_visible() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let scenario = xix_data::Scenario::load(root.join("scenarios/us1850.toml")).unwrap();
        let world = scenario.load_world().unwrap();
        let Some(elevation) = world.base.as_ref().and_then(|b| b.cells.get(ELEVATION)) else {
            eprintln!("skipped: no elevation data (run `uv run xixetl build`)");
            return;
        };
        let mut shade = hillshade(&world.grid, &elevation.values);
        shade.sort_by(f32::total_cmp);
        let at = |q: f64| shade[((shade.len() - 1) as f64 * q) as usize];
        eprintln!(
            "hillshade p5 {:.2} p25 {:.2} p50 {:.2} p75 {:.2} p95 {:.2}",
            at(0.05),
            at(0.25),
            at(0.5),
            at(0.75),
            at(0.95)
        );
        assert!(at(0.05) < 0.85 && at(0.95) > 1.1, "relief too faint");
        assert!((at(0.5) - 1.0).abs() < 0.05, "flat land stays near 1");
    }

    #[test]
    fn the_fit_recovers_a_plane() {
        let grid = disk();
        // 111 m per degree north ≈ 1 m per km: a slope of 0.001.
        let elevation = tilted(&grid, 0.0, 110.6);
        let center = grid
            .indices()
            .find(|&i| grid.neighbors(i).len() == 6)
            .unwrap();
        let (gx, gy) = slope(&grid, &elevation, center).unwrap();
        assert!(gx.abs() < 1e-5, "{gx}");
        assert!((gy - 0.001).abs() < 1e-5, "{gy}");
    }
}
