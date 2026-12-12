"""NOAA ETOPO 2022 global relief model -> elevation and ruggedness per cell.

Raw file (direct download, public domain), in ``data/raw/etopo/``:

    ETOPO_2022_v1_60s_N90W180_surface.tif   (444 MB)

from https://www.ngdc.noaa.gov/mgg/global/relief/ETOPO2022/data/60s/60s_surface_elev_gtif/.
It is one global grid of 1-arc-minute pixels (about 1.85 km north-south,
1.3 km east-west at 45°N), float32 meters above sea level, with sea-floor
depths as negative values. A resolution-4 cell holds ~700 pixels, a
resolution-5 cell ~100.

For each cell, over the pixels whose centers lie in the cell *and on land*:

- ``elevation_mean_m``: the mean elevation;
- ``ruggedness_m``: the mean, over those pixels, of Riley's terrain
  ruggedness index: a pixel's mean absolute elevation difference to its eight
  neighbors, counting land neighbors only (so a coast doesn't look rugged
  because the sea floor drops away).

Land is given as polygons (the counties); without them, every pixel above sea
level counts as land, which misses Death Valley and counts the Great Lakes'
shores wrongly, so the build passes the counties. A cell with no land pixel
(a sliver of coast smaller than a pixel) falls back to its pixels above sea
level.

The terrain is today's, a fine stand-in for 1850 at this scale (no dams or
reservoirs shift a cell's mean elevation noticeably), so values are marked
observed and written for whatever year is asked.
"""

from __future__ import annotations

from collections.abc import Iterable
from pathlib import Path

import h3
import numpy as np
import pyarrow as pa
import rasterio
import shapely
from rasterio.features import rasterize
from rasterio.windows import from_bounds

from ..canonical import SCHEMA, Quality
from .base import SourceAdapter

FILE = "ETOPO_2022_v1_60s_N90W180_surface.tif"

#: Degrees of raster read around the cells, so edge pixels have neighbors.
MARGIN_DEG = 0.1


class Etopo(SourceAdapter):
    source_id = "etopo"

    def __init__(self, land: Iterable[shapely.Geometry] | None = None, path: Path | None = None):
        """``land``: land polygons in longitude/latitude (EPSG:4326)."""
        self.land = None if land is None else list(land)
        self.path = path or self.raw_dir / FILE

    def check_raw_files(self) -> list[str]:
        return [] if self.path.exists() else [str(self.path)]

    def to_canonical(self, cells: pa.Table, year: int) -> pa.Table:
        ids = cells.column("cell").to_numpy()
        polygons = [shapely.Polygon([(lng, lat) for lat, lng in h3.cell_to_boundary(c)]) for c in cells.column("h3").to_pylist()]
        elevation, ruggedness = zonal_terrain(self.path, polygons, self.land)
        rows = [(ids, "elevation_mean_m", elevation), (ids, "ruggedness_m", ruggedness)]
        cell = np.concatenate([i[np.isfinite(v)] for i, _, v in rows])
        variable = np.concatenate([[name] * int(np.isfinite(v).sum()) for _, name, v in rows])
        value = np.concatenate([v[np.isfinite(v)] for _, _, v in rows])
        n = len(cell)
        return pa.table(
            {
                "cell": pa.array(cell.astype(np.uint64), pa.uint64()),
                "settlement": pa.nulls(n, pa.string()),
                "year": pa.array(np.full(n, year, dtype=np.int16), pa.int16()),
                "variable": pa.array(variable, pa.string()),
                "value": pa.array(value.astype(np.float64), pa.float64()),
                "source_id": pa.array([self.source_id] * n, pa.string()),
                "quality": pa.array(np.full(n, Quality.OBSERVED.value, dtype=np.uint8), pa.uint8()),
            },
            schema=SCHEMA,
        )


def zonal_terrain(
    path: Path, polygons: list[shapely.Polygon], land: list[shapely.Geometry] | None
) -> tuple[np.ndarray, np.ndarray]:
    """Mean elevation and mean ruggedness for each polygon (``NaN`` where a
    polygon holds no land pixel at all). See the module docs."""
    minx, miny, maxx, maxy = shapely.total_bounds(polygons)
    with rasterio.open(path) as src:
        window = from_bounds(minx - MARGIN_DEG, miny - MARGIN_DEG, maxx + MARGIN_DEG, maxy + MARGIN_DEG, src.transform)
        window = window.round_offsets().round_lengths()
        elev = src.read(1, window=window).astype(np.float64)
        transform = src.window_transform(window)
        if src.nodata is not None:
            elev[elev == src.nodata] = np.nan

    # Each pixel's cell (1-based; 0 = none): H3 cells never overlap.
    cell_of = rasterize(
        ((p, i + 1) for i, p in enumerate(polygons)), out_shape=elev.shape, transform=transform, fill=0, dtype="int32"
    )
    if land is not None:
        on_land = rasterize(((g, 1) for g in land), out_shape=elev.shape, transform=transform, fill=0, dtype="uint8") > 0
    else:
        on_land = elev > 0

    n = len(polygons)
    above_sea = np.where(elev > 0, elev, np.nan)
    land_elev = np.where(on_land, elev, np.nan)
    mean_land, count = _cell_means(cell_of, land_elev, n)
    rugged_land, _ = _cell_means(cell_of, terrain_ruggedness(land_elev), n)
    mean_above, _ = _cell_means(cell_of, above_sea, n)
    rugged_above, _ = _cell_means(cell_of, terrain_ruggedness(above_sea), n)
    has_land = count > 0
    return np.where(has_land, mean_land, mean_above), np.where(has_land, rugged_land, rugged_above)


def _cell_means(cell_of: np.ndarray, values: np.ndarray, n: int) -> tuple[np.ndarray, np.ndarray]:
    """Per-cell mean of the finite ``values`` and their count."""
    ok = (cell_of > 0) & np.isfinite(values)
    idx = cell_of[ok]
    count = np.bincount(idx, minlength=n + 1)[1:]
    total = np.bincount(idx, weights=values[ok], minlength=n + 1)[1:]
    with np.errstate(invalid="ignore", divide="ignore"):
        return total / count, count


def terrain_ruggedness(elev: np.ndarray) -> np.ndarray:
    """Riley's terrain ruggedness index per pixel: the mean absolute
    difference to the (finite) neighbors among the eight around it. ``NaN``
    pixels have none, and count for no one."""
    padded = np.pad(elev, 1, constant_values=np.nan)
    rows, cols = elev.shape
    total = np.zeros_like(elev)
    count = np.zeros_like(elev)
    for dy in (-1, 0, 1):
        for dx in (-1, 0, 1):
            if dy == dx == 0:
                continue
            neighbor = padded[1 + dy : 1 + dy + rows, 1 + dx : 1 + dx + cols]
            diff = np.abs(elev - neighbor)
            ok = np.isfinite(diff)
            total += np.where(ok, diff, 0.0)
            count += ok
    with np.errstate(invalid="ignore", divide="ignore"):
        return np.where(count > 0, total / count, np.nan)
