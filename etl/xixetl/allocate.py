"""Generic allocators: moving numbers from source units (counties, states)
onto hex cells.

The core idea is **areal interpolation**. Overlay the source polygons with the
cell polygons, measure the area of every (unit, cell) piece, and split each
unit's value by its pieces' area shares:

- extensive values (counts, totals) are split, so they sum back to the unit;
- intensive values (rates, shares) become area-weighted means per cell.

All areas are measured in an equal-area projection, so the shares are true
area shares.

Two details keep totals exact:

- A unit's shares are renormalized over the pieces that fall in map cells. A
  coastal county whose fringe lies in cells left off the map (cell center in
  the sea) still hands out its whole value.
- A unit with no piece at all (a small island between cell centers) is
  attached whole to the nearest cell.
"""

from __future__ import annotations

import geopandas as gpd
import h3
import numpy as np
import pandas as pd
import shapely

#: Overlay pieces: one row per (unit, cell) with the overlap area in km².
PIECE_COLUMNS = ["unit", "cell", "km2"]


def hex_frame(cells: list[str], crs) -> gpd.GeoDataFrame:
    """Cell polygons in ``crs``, with the cell id as an unsigned integer."""
    polygons = [shapely.Polygon([(lng, lat) for lat, lng in h3.cell_to_boundary(c)]) for c in cells]
    frame = gpd.GeoDataFrame(
        {"cell": np.array([h3.str_to_int(c) for c in cells], dtype=np.uint64)},
        geometry=polygons,
        crs=4326,
    )
    return frame.to_crs(crs)


def cells_with_centers_in(
    units: list[gpd.GeoDataFrame], box: tuple[float, float, float, float], resolution: int
) -> list[str]:
    """H3 cells inside ``box`` whose centers fall inside any of ``units``.

    ``box`` is (lat_min, lng_min, lat_max, lng_max) in degrees: it limits the
    search to the region of interest (e.g. the contiguous US, leaving Alaska and
    Hawaii out). The same rule as ``Grid::from_polygons`` on the Rust side: a
    cell belongs to the map when its center does.
    """
    lat0, lng0, lat1, lng1 = box
    candidates = list(
        h3.polygon_to_cells(h3.LatLngPoly([(lat0, lng0), (lat0, lng1), (lat1, lng1), (lat1, lng0)]), resolution)
    )
    centers = np.array([h3.cell_to_latlng(c) for c in candidates])
    keep: set[str] = set()
    for frame in units:
        points = gpd.GeoDataFrame(
            {"h3": candidates},
            geometry=gpd.points_from_xy(centers[:, 1], centers[:, 0]),
            crs=4326,
        ).to_crs(frame.crs)
        inside = gpd.sjoin(points, frame[["geometry"]], predicate="within", how="inner")
        keep.update(inside["h3"])
    return sorted(keep, key=h3.str_to_int)


def overlay_pieces(units: gpd.GeoDataFrame, hexes: gpd.GeoDataFrame) -> pd.DataFrame:
    """Intersects ``units`` (columns ``unit``, ``geometry``) with ``hexes``
    (``cell``, ``geometry``). Returns ``PIECE_COLUMNS``.

    Both frames must share an equal-area CRS whose unit is meters.
    """
    if units.crs != hexes.crs:
        raise ValueError("units and hexes must share a CRS")
    pieces = gpd.overlay(units[["unit", "geometry"]], hexes[["cell", "geometry"]], how="intersection", keep_geom_type=True)
    pieces["km2"] = pieces.geometry.area / 1e6
    pieces = pieces[pieces["km2"] > 0]
    return pd.DataFrame(pieces[PIECE_COLUMNS]).reset_index(drop=True)


def attach_orphans(
    pieces: pd.DataFrame, units: gpd.GeoDataFrame, hexes: gpd.GeoDataFrame
) -> tuple[pd.DataFrame, list[str]]:
    """Adds one piece for every unit that overlaps no cell, joining it whole to
    the nearest cell. Returns the new pieces and the orphan units' ids."""
    orphans = units[~units["unit"].isin(pieces["unit"])]
    if orphans.empty:
        return pieces, []
    points = gpd.GeoDataFrame(
        {"unit": orphans["unit"].to_numpy(), "km2": orphans.geometry.area.to_numpy() / 1e6},
        # `.to_numpy()` everywhere: a Series would align on the old index.
        geometry=orphans.geometry.representative_point().to_numpy(),
        crs=units.crs,
    )
    nearest = gpd.sjoin_nearest(points, hexes[["cell", "geometry"]], how="left")
    nearest = nearest.drop_duplicates("unit")  # ties: keep one cell
    extra = pd.DataFrame(nearest[PIECE_COLUMNS])
    return pd.concat([pieces, extra], ignore_index=True), sorted(orphans["unit"])


def allocate_extensive(pieces: pd.DataFrame, values: pd.DataFrame, to: str = "cell") -> pd.DataFrame:
    """Splits each unit's values over its pieces by area share.

    ``values`` is indexed by unit, one column per variable. Missing values
    (NaN) are skipped: a unit without data adds nothing to its cells. Returns a
    long frame with columns ``cell``, ``variable``, ``value``.

    ``to`` names the pieces column to total by. The default is cells; another
    column (e.g. each piece's state) gives totals per group instead, with the
    exact same arithmetic, which makes a good cross-check.
    """
    share = pieces["km2"] / pieces.groupby("unit")["km2"].transform("sum")
    out = []
    for variable in values.columns:
        v = pieces["unit"].map(values[variable])
        has = v.notna()
        totals = (v[has] * share[has]).groupby(pieces.loc[has, to]).sum()
        out.append(pd.DataFrame({to: totals.index, "variable": variable, "value": totals.to_numpy()}))
    return _concat_long(out, to)


def allocate_intensive(pieces: pd.DataFrame, values: pd.DataFrame) -> pd.DataFrame:
    """Area-weighted mean of each unit's values in every cell.

    Pieces of units without data are left out of both the sum and the weights,
    so a cell's value is the mean over the part of it that has data.
    """
    out = []
    for variable in values.columns:
        v = pieces["unit"].map(values[variable])
        has = v.notna()
        w = pieces.loc[has, "km2"]
        cells = pieces.loc[has, "cell"]
        mean = (v[has] * w).groupby(cells).sum() / w.groupby(cells).sum()
        out.append(pd.DataFrame({"cell": mean.index, "variable": variable, "value": mean.to_numpy()}))
    return _concat_long(out)


def allocate_by_proxy(
    pieces: pd.DataFrame, group_of_unit: pd.Series, totals: pd.Series, proxy: pd.Series, to: str = "cell"
) -> pd.DataFrame:
    """Splits group totals (e.g. state counts) over cells in proportion to a
    unit-level proxy (e.g. county manufacturing employment).

    ``group_of_unit`` maps unit → group, ``totals`` group → total and ``proxy``
    unit → proxy value. Within a unit, the proxy is spread by area share. A
    group whose proxy sums to zero is spread by area instead. Returns ``cell``
    (or ``to``) and ``value``.
    """
    share = pieces["km2"] / pieces.groupby("unit")["km2"].transform("sum")
    group = pieces["unit"].map(group_of_unit)
    weight = pieces["unit"].map(proxy).fillna(0.0) * share
    group_weight = weight.groupby(group).transform("sum")
    by_area = group_weight <= 0
    weight = weight.where(~by_area, pieces["km2"])
    group_weight = weight.groupby(group).transform("sum")
    value = group.map(totals) * weight / group_weight
    has = value.notna()
    out = value[has].groupby(pieces.loc[has, to]).sum()
    return pd.DataFrame({to: out.index, "value": out.to_numpy()})


def majority(pieces: pd.DataFrame, group_of_unit: pd.Series, weight: str = "km2") -> pd.Series:
    """For each cell, the group (e.g. state) with the largest total ``weight``
    (a pieces column: area by default). Ties go to the first group by name."""
    total = pieces.assign(group=pieces["unit"].map(group_of_unit)).groupby(["cell", "group"])[weight].sum()
    best = total.reset_index().sort_values(["cell", weight, "group"], ascending=[True, False, True])
    return best.drop_duplicates("cell").set_index("cell")["group"]


def _concat_long(frames: list[pd.DataFrame], to: str = "cell") -> pd.DataFrame:
    if not frames:
        return pd.DataFrame({to: [], "variable": [], "value": []})
    out = pd.concat(frames, ignore_index=True)
    if to == "cell":
        out["cell"] = out["cell"].astype(np.uint64)
    return out
