"""A tiny processed folder for the Rust tests, written by the same code as
``xixetl build``, so the two sides cannot drift apart unnoticed.

Regenerate the committed copy after changing the processed format::

    uv run python -m xixetl.fixture ../crates/xix-data/tests/fixtures/tiny

Three resolution-4 cells near St. Louis: two in state ``A``, one in territory
``B``, each with a display name (the last one named after a later county).
The values include rows the loader must skip (another year, a settlement)
and one imputed value, for the provenance checks.
"""

from __future__ import annotations

import sys
from pathlib import Path

import h3
import pandas as pd
import pyarrow as pa

from .build import write_processed
from .canonical import SCHEMA, Quality
from .grid import cells_table

YEAR = 1850


def tiny_cells() -> list[str]:
    """A cell and two of its neighbors, sorted like the Rust grid."""
    home = h3.latlng_to_cell(38.6, -90.2, 4)
    ring = sorted(c for c in h3.grid_disk(home, 1) if c != home)
    return sorted([home, *ring[:2]], key=h3.str_to_int)


def write_tiny(out_dir: Path) -> None:
    cells = tiny_cells()
    table = cells_table(cells)
    ids = [h3.str_to_int(c) for c in cells]
    regions = pd.Series(["A", "A", "B"], index=ids)
    region_names = {"A": "Alpha", "B": "Beta Territory"}
    cell_names = pd.Series(["St. Louis County", "Jefferson County", "Madison County (as of 1900)"], index=ids)
    also = pd.Series(["Jefferson County", "", ""], index=ids)

    obs, imp = int(Quality.OBSERVED), int(Quality.IMPUTED)
    rows = []
    for i, (land, pop, white, free_colored, rail) in enumerate(
        [(1000.0, 5000.0, 4000.0, 100.0, 1.0), (2000.0, 1000.0, 1000.0, 0.0, 0.0), (500.0, 0.0, 0.0, 0.0, 0.0)]
    ):
        for variable, value, quality in [
            ("land_area_km2", land, obs),
            ("pop_total", pop, obs),
            ("pop_white", white, obs),
            ("pop_free_colored", free_colored, obs),
            ("rail_transport", rail, obs),
            ("mfg_establishments", float(i), imp),
        ]:
            rows.append((ids[i], None, YEAR, variable, value, "nhgis_1850", quality))
    # Rows the loader skips: a later year and a settlement.
    rows.append((ids[0], None, 1860, "pop_total", 9999.0, "nhgis_1850", obs))
    rows.append((ids[0], "St. Louis", YEAR, "pop_total", 4000.0, "nhgis_1850", obs))

    values = pa.Table.from_pylist([dict(zip(SCHEMA.names, r)) for r in rows], schema=SCHEMA)
    write_processed(out_dir, table, regions, region_names, values, names=cell_names, also=also)


if __name__ == "__main__":
    write_tiny(Path(sys.argv[1]))
