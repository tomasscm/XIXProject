//! Map projections: converting latitude/longitude to flat x/y and back.
//!
//! The simulation itself works on the sphere (H3 cells, great-circle
//! distances). Projections are needed to *draw* the map, and to turn a mouse
//! position back into a location.

/// Mean Earth radius in km, the same value H3 uses for cell areas.
pub const EARTH_RADIUS_KM: f64 = 6371.007180918475;

/// Albers equal-area conic projection on a sphere.
///
/// Equal-area means that every region keeps its true area on the map, which is
/// what we want for choropleths of population or land use. Shapes are slightly
/// distorted far from the two standard parallels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AlbersEqualArea {
    /// Central meridian (radians).
    lon0: f64,
    n: f64,
    c: f64,
    rho0: f64,
}

impl AlbersEqualArea {
    /// Creates a projection from its parameters in degrees: two standard
    /// parallels, the latitude of origin and the central meridian.
    pub fn new(std_parallel_1: f64, std_parallel_2: f64, lat0: f64, lon0: f64) -> Self {
        let (phi1, phi2, phi0) = (
            std_parallel_1.to_radians(),
            std_parallel_2.to_radians(),
            lat0.to_radians(),
        );
        let n = (phi1.sin() + phi2.sin()) / 2.0;
        let c = phi1.cos().powi(2) + 2.0 * n * phi1.sin();
        let rho0 = EARTH_RADIUS_KM * (c - 2.0 * n * phi0.sin()).sqrt() / n;
        Self {
            lon0: lon0.to_radians(),
            n,
            c,
            rho0,
        }
    }

    /// The standard projection for maps of the contiguous United States
    /// (the parameters of EPSG:5070, on a sphere).
    pub fn conus() -> Self {
        Self::new(29.5, 45.5, 23.0, -96.0)
    }

    /// Latitude/longitude in degrees → (x, y) in km. y points north.
    pub fn project(&self, lat: f64, lng: f64) -> (f64, f64) {
        let theta = self.n * (lng.to_radians() - self.lon0);
        let rho =
            EARTH_RADIUS_KM * (self.c - 2.0 * self.n * lat.to_radians().sin()).sqrt() / self.n;
        (rho * theta.sin(), self.rho0 - rho * theta.cos())
    }

    /// (x, y) in km → latitude/longitude in degrees. Returns `None` for points
    /// outside the area the projection can represent.
    pub fn unproject(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let dy = self.rho0 - y;
        let rho = x.hypot(dy).copysign(self.n);
        let theta = (x * self.n.signum()).atan2(dy * self.n.signum());
        let sin_phi = (self.c - (rho * self.n / EARTH_RADIUS_KM).powi(2)) / (2.0 * self.n);
        if !(-1.0..=1.0).contains(&sin_phi) {
            return None;
        }
        let lat = sin_phi.asin().to_degrees();
        let lng = (self.lon0 + theta / self.n).to_degrees();
        Some((lat, lng))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_maps_to_zero() {
        let p = AlbersEqualArea::conus();
        let (x, y) = p.project(23.0, -96.0);
        assert!(x.abs() < 1e-9 && y.abs() < 1e-9);
    }

    #[test]
    fn round_trip_across_the_us() {
        let p = AlbersEqualArea::conus();
        for lat in (25..=49).step_by(4) {
            for lng in (-124..=-67).step_by(7) {
                let (lat, lng) = (f64::from(lat), f64::from(lng));
                let (x, y) = p.project(lat, lng);
                let (lat2, lng2) = p.unproject(x, y).unwrap();
                assert!((lat - lat2).abs() < 1e-9, "lat {lat} -> {lat2}");
                assert!((lng - lng2).abs() < 1e-9, "lng {lng} -> {lng2}");
            }
        }
    }

    #[test]
    fn preserves_area_of_h3_cells() {
        // Project an H3 cell's boundary and compare the flat polygon area
        // (shoelace formula) with H3's spherical area.
        use h3o::{LatLng, Resolution};
        let p = AlbersEqualArea::conus();
        for (lat, lng) in [(30.0, -90.0), (42.4, -71.1), (47.6, -122.3)] {
            let cell = LatLng::new(lat, lng).unwrap().to_cell(Resolution::Four);
            let pts: Vec<(f64, f64)> = cell
                .boundary()
                .iter()
                .map(|ll| p.project(ll.lat(), ll.lng()))
                .collect();
            let twice_area: f64 = (0..pts.len())
                .map(|i| {
                    let (x1, y1) = pts[i];
                    let (x2, y2) = pts[(i + 1) % pts.len()];
                    x1 * y2 - x2 * y1
                })
                .sum();
            let flat = twice_area.abs() / 2.0;
            let sphere = cell.area_km2();
            let rel_err = (flat - sphere).abs() / sphere;
            // Cell edges are geodesics, drawn here as straight lines, so allow a little slack.
            assert!(rel_err < 0.005, "flat {flat} vs sphere {sphere}");
        }
    }
}
