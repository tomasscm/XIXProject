"""Building the scenario's H3 cell set.

Mirrors ``Grid::from_polygons`` in ``xix-core`` (a cell belongs to the map
when its center lies inside the outline), so the Python and Rust sides agree
on which cells exist. ``xix grid --csv`` on the Rust side and this module's
output can be compared directly.
"""

from __future__ import annotations

import json
import tomllib
from pathlib import Path

import h3
import pyarrow as pa
import pyarrow.parquet as pq


def load_scenario_map(scenario_path: Path) -> tuple[int, Path]:
    """Returns (resolution, outline path) from a scenario TOML file."""
    spec = tomllib.loads(scenario_path.read_text(encoding="utf-8"))
    outline = (scenario_path.parent / spec["map"]["outline"]).resolve()
    return int(spec["map"]["resolution"]), outline


def outline_cells(outline: Path, resolution: int) -> list[str]:
    """H3 cells whose centers fall inside the GeoJSON outline."""
    doc = json.loads(outline.read_text(encoding="utf-8"))
    geometries = (
        [f["geometry"] for f in doc["features"]] if doc["type"] == "FeatureCollection" else [doc]
    )
    cells: set[str] = set()
    for geom in geometries:
        cells.update(h3.geo_to_cells(geom, resolution))
    return sorted(cells, key=h3.str_to_int)


def cells_table(cells: list[str]) -> pa.Table:
    centers = [h3.cell_to_latlng(c) for c in cells]
    return pa.table(
        {
            "cell": pa.array([h3.str_to_int(c) for c in cells], pa.uint64()),
            "h3": pa.array(cells, pa.string()),
            "lat": pa.array([lat for lat, _ in centers], pa.float64()),
            "lng": pa.array([lng for _, lng in centers], pa.float64()),
            "area_km2": pa.array([h3.cell_area(c, unit="km^2") for c in cells], pa.float64()),
        }
    )


def build(scenario_path: Path, out_path: Path) -> pa.Table:
    resolution, outline = load_scenario_map(scenario_path)
    table = cells_table(outline_cells(outline, resolution))
    out_path.parent.mkdir(parents=True, exist_ok=True)
    pq.write_table(table, out_path)
    return table
