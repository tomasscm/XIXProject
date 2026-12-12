//! Reading region outlines from GeoJSON.
//!
//! Only the small part of GeoJSON we need: a `FeatureCollection`, a single
//! `Feature`, or a bare `Polygon` / `MultiPolygon`, with coordinates as
//! `[longitude, latitude]` in degrees.

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use xix_core::geo::{Coord, LineString, Polygon};

/// Serde reads the `"type"` field and picks the matching variant for us
/// ("internally tagged" enum). Unknown types become a clear error.
#[derive(Deserialize)]
#[serde(tag = "type")]
enum GeoJson {
    FeatureCollection { features: Vec<Feature> },
    Feature(Feature),
    Polygon { coordinates: Vec<Ring> },
    MultiPolygon { coordinates: Vec<Vec<Ring>> },
}

#[derive(Deserialize)]
struct Feature {
    geometry: Geometry,
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum Geometry {
    Polygon { coordinates: Vec<Ring> },
    MultiPolygon { coordinates: Vec<Vec<Ring>> },
}

/// A ring is a list of positions; a position is `[lng, lat]` or
/// `[lng, lat, elevation]`.
type Ring = Vec<Vec<f64>>;

/// Loads every polygon in a GeoJSON file.
pub fn load_polygons(path: &Path) -> Result<Vec<Polygon<f64>>> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("reading outline {}", path.display()))?;
    parse_polygons(&text).with_context(|| format!("parsing outline {}", path.display()))
}

/// Parses every polygon in a GeoJSON string.
pub fn parse_polygons(text: &str) -> Result<Vec<Polygon<f64>>> {
    let doc: GeoJson = serde_json::from_str(text)?;
    let mut out = Vec::new();
    match doc {
        GeoJson::FeatureCollection { features } => {
            for feature in features {
                push_geometry(feature.geometry, &mut out)?;
            }
        }
        GeoJson::Feature(feature) => push_geometry(feature.geometry, &mut out)?,
        GeoJson::Polygon { coordinates } => out.push(to_polygon(coordinates)?),
        GeoJson::MultiPolygon { coordinates } => {
            for rings in coordinates {
                out.push(to_polygon(rings)?);
            }
        }
    }
    if out.is_empty() {
        bail!("no polygons found");
    }
    Ok(out)
}

fn push_geometry(geometry: Geometry, out: &mut Vec<Polygon<f64>>) -> Result<()> {
    match geometry {
        Geometry::Polygon { coordinates } => out.push(to_polygon(coordinates)?),
        Geometry::MultiPolygon { coordinates } => {
            for rings in coordinates {
                out.push(to_polygon(rings)?);
            }
        }
    }
    Ok(())
}

/// The first ring is the exterior; any others are holes.
fn to_polygon(rings: Vec<Ring>) -> Result<Polygon<f64>> {
    let mut rings = rings.into_iter().map(to_line_string);
    let exterior = rings.next().context("polygon without rings")??;
    let interiors = rings.collect::<Result<Vec<_>>>()?;
    Ok(Polygon::new(exterior, interiors))
}

fn to_line_string(ring: Ring) -> Result<LineString<f64>> {
    let coords = ring
        .into_iter()
        .map(|pos| match pos.as_slice() {
            [x, y, ..] => Ok(Coord { x: *x, y: *y }),
            _ => bail!("position with fewer than two numbers"),
        })
        .collect::<Result<Vec<_>>>()?;
    if coords.len() < 4 {
        bail!("ring with {} positions (need at least 4)", coords.len());
    }
    Ok(LineString::new(coords))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SQUARE: &str = r#"{"type":"Polygon","coordinates":[[[0,0],[1,0],[1,1],[0,1],[0,0]]]}"#;

    #[test]
    fn parses_bare_polygon() {
        let polys = parse_polygons(SQUARE).unwrap();
        assert_eq!(polys.len(), 1);
        assert_eq!(polys[0].exterior().0.len(), 5);
    }

    #[test]
    fn parses_feature_collection_with_multipolygon() {
        let text = r#"{"type":"FeatureCollection","features":[
            {"type":"Feature","properties":{},"geometry":
              {"type":"MultiPolygon","coordinates":[
                [[[0,0],[1,0],[1,1],[0,0]]],
                [[[5,5],[6,5],[6,6],[5,5,12.5]]]
              ]}}]}"#;
        assert_eq!(parse_polygons(text).unwrap().len(), 2);
    }

    #[test]
    fn rejects_unsupported_geometry() {
        let text = r#"{"type":"Point","coordinates":[0,0]}"#;
        assert!(parse_polygons(text).is_err());
    }

    #[test]
    fn rejects_degenerate_ring() {
        let text = r#"{"type":"Polygon","coordinates":[[[0,0],[1,0],[0,0]]]}"#;
        assert!(parse_polygons(text).is_err());
    }
}
