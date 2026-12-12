"""Allocator tests on toy geometry: square "cells" and rectangular "counties"
in a meter-based equal-area CRS, so every area is easy to check by hand."""

import geopandas as gpd
import numpy as np
import pandas as pd
import pytest
import shapely

from xixetl.allocate import (
    allocate_by_proxy,
    allocate_extensive,
    allocate_intensive,
    attach_orphans,
    majority,
    overlay_pieces,
)

CRS = 5070  # US Albers equal-area, meters
KM = 1000.0


def box_km(x0, y0, x1, y1):
    return shapely.box(x0 * KM, y0 * KM, x1 * KM, y1 * KM)


@pytest.fixture
def hexes():
    # Two 10x10 km cells side by side: cell 1 at x 0..10, cell 2 at x 10..20.
    return gpd.GeoDataFrame(
        {"cell": np.array([1, 2], dtype=np.uint64)},
        geometry=[box_km(0, 0, 10, 10), box_km(10, 0, 20, 10)],
        crs=CRS,
    )


@pytest.fixture
def units():
    return gpd.GeoDataFrame(
        {"unit": ["A", "B", "C"]},
        geometry=[
            box_km(0, 0, 15, 10),  # A: all of cell 1, half of cell 2
            box_km(15, 0, 25, 10),  # B: half of cell 2, half outside the map
            box_km(40, 0, 41, 1),  # C: an "island" touching no cell
        ],
        crs=CRS,
    )


def pieces_of(units, hexes):
    pieces = overlay_pieces(units, hexes)
    pieces, orphans = attach_orphans(pieces, units, hexes)
    return pieces, orphans


def as_dict(long, variable):
    rows = long[long["variable"] == variable]
    return dict(zip(rows["cell"].tolist(), rows["value"].tolist(), strict=True))


def test_overlay_measures_piece_areas(units, hexes):
    pieces = overlay_pieces(units, hexes)
    areas = {(u, int(c)): round(a, 6) for u, c, a in pieces.itertuples(index=False)}
    assert areas == {("A", 1): 100.0, ("A", 2): 50.0, ("B", 2): 50.0}


def test_orphans_join_the_nearest_cell(units, hexes):
    pieces, orphans = pieces_of(units, hexes)
    assert orphans == ["C"]
    c = pieces[pieces["unit"] == "C"]
    assert c["cell"].tolist() == [2]
    assert c["km2"].iloc[0] == pytest.approx(1.0)


def test_extensive_values_keep_their_totals(units, hexes):
    pieces, _ = pieces_of(units, hexes)
    values = pd.DataFrame({"pop": [150.0, 40.0, 7.0], "farms": [3.0, np.nan, 0.0]}, index=["A", "B", "C"])
    out = allocate_extensive(pieces, values)
    pop = as_dict(out, "pop")
    # A splits 100:50. B's half outside the map is renormalized onto cell 2.
    # The island C joins cell 2.
    assert pop[1] == pytest.approx(100.0)
    assert pop[2] == pytest.approx(50.0 + 40.0 + 7.0)
    assert sum(pop.values()) == pytest.approx(values["pop"].sum())
    # Missing data adds nothing (B has no farm count).
    assert sum(as_dict(out, "farms").values()) == pytest.approx(3.0)


def test_intensive_values_are_area_weighted_means(units, hexes):
    pieces, _ = pieces_of(units, hexes)
    values = pd.DataFrame({"rail": [1.0, 0.0, np.nan]}, index=["A", "B", "C"])
    rail = as_dict(allocate_intensive(pieces, values), "rail")
    assert rail[1] == pytest.approx(1.0)
    assert rail[2] == pytest.approx(0.5)  # half A (1.0), half B (0.0); C has no data


def test_group_totals_follow_the_proxy(units, hexes):
    pieces, _ = pieces_of(units, hexes)
    group = pd.Series({"A": "S", "B": "S", "C": "T"})
    totals = pd.Series({"S": 90.0, "T": 4.0})
    proxy = pd.Series({"A": 2.0, "B": 1.0, "C": 0.0})
    out = allocate_by_proxy(pieces, group, totals, proxy)
    v = dict(zip(out["cell"].tolist(), out["value"].tolist(), strict=True))
    # State S: A gets 60 (split 40:20 by area), B gets 30 (all in cell 2).
    # State T has no proxy, so it is spread by area: all 4 in cell 2.
    assert v[1] == pytest.approx(40.0)
    assert v[2] == pytest.approx(20.0 + 30.0 + 4.0)


def test_majority_picks_the_largest_group(units, hexes):
    pieces, _ = pieces_of(units, hexes)
    group = pd.Series({"A": "S", "B": "T", "C": "T"})
    best = majority(pieces, group)
    assert best[1] == "S"
    # Cell 2: S has 50 km² (A), T has 50 + 1 km² (B and the island C).
    assert best[2] == "T"
