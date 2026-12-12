"""IPUMS NHGIS: the 1850 census by county, on 1850 county boundaries.

Raw files (the user's extract, see docs/DATA.md) live anywhere under
``data/raw/nhgis_1850/``, unzipped. They are found by name pattern, so a newer
extract (``nhgis0002_...``) works too:

- ``*_ds10_1850_county.csv`` and ``*_ds10_1850_nation.csv``: 1850_cPAX,
  population, agriculture and manufacturing by county;
- ``*_ds12_1850_state.csv`` and ``*_ds12_1850_nation.csv``: 1850_sPAX, the
  manufacturing establishment count, which exists only by state;
- ``*_shapefile_tl2008_us_county_1850.zip`` and ``..._1900.zip``: county
  boundaries, 2008 TIGER/Line basis.

**Allocation.** County values are split over cells by land-area share (see
``xixetl.allocate``). A few census rows are *multi-county reporting areas*
("Adams-Sauk") with no boundary of their own; their values are spread over
their member counties' land. Manufacturing establishments, known only by
state, are spread over each state's cells in proportion to manufacturing
employment.

**Regions.** Each cell belongs to one 1850 state or territory: the one with
the most people in the cell, or, where nobody was counted, the most land.
Counting people rather than land keeps cities with their state: the cell
around Manhattan has more New Jersey land than New York land, but far more
New Yorkers.

**Map extent.** A cell belongs to the map when its center lies in an 1850 or
a 1900 county of the contiguous US. The map then covers all the land the US
held in any year of the 1850-1900 scenario, so the grid never changes during
a run. In practice the 1900 boundaries add the Gadsden Purchase (1854).
County boundaries follow the shoreline, so cells in the Great Lakes and the
sea are left out.
"""

from __future__ import annotations

import zipfile
from pathlib import Path

import geopandas as gpd
import numpy as np
import pandas as pd
import pyarrow as pa

from .. import DATA_DIR
from ..allocate import (
    allocate_by_proxy,
    allocate_extensive,
    allocate_intensive,
    attach_orphans,
    cells_with_centers_in,
    hex_frame,
    majority,
    overlay_pieces,
)
from ..canonical import SCHEMA, Quality
from ..names import cell_names, unit_label
from .base import SourceAdapter

YEAR = 1850

#: Census years whose boundaries define the map (see module docs).
EXTENT_YEARS = (1850, 1900)

#: Search box for the contiguous US: (lat_min, lng_min, lat_max, lng_max).
CONUS_BOX = (23.0, -126.0, 51.0, -65.0)

#: Boundary simplification tolerance, in meters. Cells are ~45 km across, so
#: 200 m changes overlap areas by well under 1%, and overlays run ~10x faster.
SIMPLIFY_M = 200.0

#: Extensive variables: registry name -> 1850_cPAX county column.
COUNTY_COUNTS = {
    "pop_total": "ADQ001",
    "pop_white": "AE6001",
    "pop_free_colored": "AE6002",
    "pop_enslaved": "AE6003",
    "pop_male": "AE1001",
    "pop_female": "AE1002",
    "pop_foreign_born": "AEM002",
    "pop_urban": "ADZ001",
    "farms": "AEP001",
    "improved_acres": "AED001",
    "farm_value_usd": "AEE001",
    "home_manufactures_usd": "AEG004",
    "mfg_capital_usd": "AEQ001",
    "mfg_employees": "AER001",
    "mfg_output_usd": "AES001",
}

#: County yes/no flags, allocated as the share of a cell's land they cover.
COUNTY_SHARES = {
    "water_transport": "AE4001",
    "rail_transport": "AE5001",
}

#: State-only totals: registry name -> (1850_sPAX column, county proxy variable).
STATE_TOTALS = {
    "mfg_establishments": ("AFP001", "mfg_employees"),
}

#: How NHGIS marks a multi-county reporting area in the COUNTY column.
MULTI_COUNTY = "[multi-county reporting area]"

#: Version of the cached simplified boundaries' columns.
CACHE_VERSION = 2

#: Region id for cells that were not US territory in 1850.
OUTSIDE = "OUTSIDE"
OUTSIDE_NAME = "Not US territory in 1850"


def region_kind(region: str, name: str) -> str:
    """What a region was in 1850, for the political map: ``state``,
    ``territory``, ``district`` (of Columbia), ``unorganized`` (US land with
    no territorial government) or ``foreign``."""
    if region == OUTSIDE:
        return "foreign"
    if name.startswith("Unorganized"):
        return "unorganized"
    if name.endswith("Territory"):
        return "territory"
    if name.startswith("District of Columbia"):
        return "district"
    return "state"


class Nhgis1850(SourceAdapter):
    source_id = "nhgis_1850"

    def __init__(self, raw_dir: Path | None = None, cache_dir: Path | None = None):
        self._raw_dir = raw_dir
        self.cache_dir = cache_dir or DATA_DIR / "interim" / self.source_id
        self._counties: dict[int, gpd.GeoDataFrame] = {}
        #: Filled by `to_canonical`: lines for the build report.
        self.notes: list[str] = []
        #: Filled by `to_canonical`: cell -> region id, and region id -> name.
        self.cell_regions: pd.Series | None = None
        self.region_names: dict[str, str] = {}
        self.cell_names: pd.Series | None = None
        self.cell_also: pd.Series | None = None
        #: Filled by `to_canonical`: allocated totals by state, for validation.
        self.state_allocated: pd.DataFrame | None = None
        self._table: pd.DataFrame | None = None

    @property
    def raw_dir(self) -> Path:
        return self._raw_dir or super().raw_dir

    # --- Raw files ----------------------------------------------------------

    PATTERNS = {
        "county table": "*_ds10_1850_county.csv",
        "nation table": "*_ds10_1850_nation.csv",
        "state table (sPAX)": "*_ds12_1850_state.csv",
        "nation table (sPAX)": "*_ds12_1850_nation.csv",
        **{f"{y} county boundaries": f"*_shapefile_tl2008_us_county_{y}.zip" for y in EXTENT_YEARS},
    }

    def check_raw_files(self) -> list[str]:
        return [
            f"{what} ({pattern})"
            for what, pattern in self.PATTERNS.items()
            if not any(self.raw_dir.rglob(pattern))
        ]

    def _find(self, what: str) -> Path:
        matches = sorted(self.raw_dir.rglob(self.PATTERNS[what]))
        if not matches:
            raise FileNotFoundError(
                f"NHGIS {what} not found: no {self.PATTERNS[what]} under {self.raw_dir} (see docs/DATA.md)"
            )
        return matches[-1]  # the newest extract number sorts last

    def _read_csv(self, what: str) -> pd.DataFrame:
        # NHGIS CSVs are Latin-1 encoded.
        return pd.read_csv(self._find(what), encoding="latin-1", dtype={"STATEA": str, "COUNTYA": str})

    def county_table(self) -> pd.DataFrame:
        """1850_cPAX county rows, indexed by GISJOIN."""
        if self._table is None:
            self._table = self._read_csv("county table").set_index("GISJOIN")
        return self._table

    def state_table(self) -> pd.DataFrame:
        """1850_sPAX state rows, indexed by state id (``G`` + 3-digit code)."""
        table = self._read_csv("state table (sPAX)")
        table.index = "G" + table["STATEA"].str.zfill(3)
        return table

    def published_totals(self) -> dict[str, float]:
        """National totals from the published nation tables."""
        nation = self._read_csv("nation table").iloc[0]
        nation_s = self._read_csv("nation table (sPAX)").iloc[0]
        totals = {var: float(nation[col]) for var, col in COUNTY_COUNTS.items()}
        totals.update({var: float(nation_s[col]) for var, (col, _) in STATE_TOTALS.items()})
        return totals

    def input_state_totals(self) -> pd.DataFrame:
        """What allocation starts from, by state (state id x variable): sums of
        the county rows, and the state table for state-only variables."""
        table = self.county_table()
        counts = table[list(COUNTY_COUNTS.values())].set_axis(list(COUNTY_COUNTS), axis=1)
        out = counts.groupby(table.index.str[:4]).sum(min_count=1)
        states = self.state_table()
        for var, (col, _) in STATE_TOTALS.items():
            out[var] = states[col]
        return out

    # --- Boundaries ---------------------------------------------------------

    def land(self) -> gpd.GeoDataFrame:
        """Land: the counties of the last extent year, which cover every
        cell (and give ``land_area_km2``)."""
        return self.counties(EXTENT_YEARS[-1])

    def counties(self, year: int) -> gpd.GeoDataFrame:
        """Simplified county polygons for ``year``, contiguous US only.

        Columns: ``unit`` (GISJOIN), ``name``, ``state`` (``G`` + 3-digit
        code), ``state_name``, ``geometry`` (US Albers, meters). Simplifying ~9
        million vertices takes a while, so the result is cached in
        ``data/interim`` (bump ``CACHE_VERSION`` when the columns change).
        """
        if year in self._counties:
            return self._counties[year]
        source = self._find(f"{year} county boundaries")
        cache = self.cache_dir / f"county_{year}_s{SIMPLIFY_M:.0f}m_v{CACHE_VERSION}.parquet"
        if cache.exists() and cache.stat().st_mtime >= source.stat().st_mtime:
            frame = gpd.read_parquet(cache)
        else:
            frame = self._read_counties(source)
            cache.parent.mkdir(parents=True, exist_ok=True)
            frame.to_parquet(cache)
        self._counties[year] = frame
        return frame

    def _read_counties(self, zip_path: Path) -> gpd.GeoDataFrame:
        with zipfile.ZipFile(zip_path) as z:
            shp = next(n for n in z.namelist() if n.endswith(".shp"))
        columns = ["GISJOIN", "NHGISNAM", "NHGISST", "STATENAM"]
        raw = gpd.read_file(f"zip://{zip_path.resolve()}!{shp}", columns=columns)
        # Keep the contiguous US: drop units whose bounding box is outside the box.
        lat0, lng0, lat1, lng1 = CONUS_BOX
        ll = raw.geometry.to_crs(4326).bounds
        inside = (ll["maxy"] > lat0) & (ll["miny"] < lat1) & (ll["maxx"] > lng0) & (ll["minx"] < lng1)
        raw = raw[inside.to_numpy()]
        geometry = raw.geometry.simplify(SIMPLIFY_M, preserve_topology=True).make_valid()
        return gpd.GeoDataFrame(
            {
                "unit": raw["GISJOIN"].to_numpy(),
                "name": raw["NHGISNAM"].to_numpy(),
                "state": ("G" + raw["NHGISST"].astype(str).str.zfill(3)).to_numpy(),
                "state_name": raw["STATENAM"].to_numpy(),
            },
            geometry=geometry.to_numpy(),
            crs=raw.crs,
        )

    # --- Cells ----------------------------------------------------------------

    def extent_cells(self, resolution: int) -> list[str]:
        """The map's cells (H3 strings): centers on land in any extent year."""
        frames = [self.counties(y) for y in EXTENT_YEARS]
        cells = cells_with_centers_in(frames, CONUS_BOX, resolution)
        by_year = {
            y: len(cells_with_centers_in([f], CONUS_BOX, resolution))
            for y, f in zip(EXTENT_YEARS, frames, strict=True)
        }
        counts = ", ".join(f"{n:,} with centers in {y} counties" for y, n in by_year.items())
        self.notes.append(f"Map cells: {counts}; {len(cells):,} in all.")
        return cells

    # --- Allocation -----------------------------------------------------------

    def to_canonical(self, cells: pa.Table, year: int) -> pa.Table:
        if year != YEAR:
            raise ValueError(f"{self.source_id} has data for {YEAR} only, not {year}")
        counties = self.counties(YEAR)
        hexes = hex_frame(cells.column("h3").to_pylist(), counties.crs)
        table = self.county_table()

        pieces = overlay_pieces(counties, hexes)
        pieces, orphans = attach_orphans(pieces, counties, hexes)
        pieces = self._add_reporting_areas(table, pieces)
        # GISJOIN codes start with the state's code: "G3600610" is in "G360".
        state_of = pd.Series(pieces["unit"].unique()).pipe(lambda u: pd.Series(u.str[:4].to_numpy(), index=u))

        counts = table[list(COUNTY_COUNTS.values())].set_axis(list(COUNTY_COUNTS), axis=1)
        shares = table[list(COUNTY_SHARES.values())].set_axis(list(COUNTY_SHARES), axis=1)
        observed = [allocate_extensive(pieces, counts), allocate_intensive(pieces, shares)]

        imputed = []
        states = self.state_table()
        for var, (col, proxy) in STATE_TOTALS.items():
            out = allocate_by_proxy(pieces, state_of, states[col], counts[proxy])
            imputed.append(out.assign(variable=var))

        # Land area comes from the latest extent year, which covers every cell.
        land_units = self.counties(EXTENT_YEARS[-1])
        land_pieces = overlay_pieces(land_units, hexes)
        land = land_pieces.groupby("cell")["km2"].sum()
        observed.append(pd.DataFrame({"cell": land.index, "variable": "land_area_km2", "value": land.to_numpy()}))

        # Region: the state with the most people in the cell; land breaks ties
        # and decides where nobody was counted (1 km² weighs like 0.001 people).
        share = pieces["km2"] / pieces.groupby("unit")["km2"].transform("sum")
        people = pieces["unit"].map(counts["pop_total"]).fillna(0.0) * share
        weighted = pieces.assign(weight=people + 1e-3 * pieces["km2"])
        regions = majority(weighted, state_of, weight="weight").reindex(hexes["cell"].to_numpy())
        self.cell_regions = regions.fillna(OUTSIDE)
        self.region_names = dict(zip(counties["state"], counties["state_name"], strict=True))
        self.region_names[OUTSIDE] = OUTSIDE_NAME

        # Names: the county with the most people in the cell. A reporting
        # area's pieces count for the member county they lie in.
        named = weighted.assign(unit=weighted["name_unit"].fillna(weighted["unit"]))
        labels = counties.set_index("unit").apply(lambda c: unit_label(c["name"], c["state_name"]), axis=1)
        later_labels = land_units.set_index("unit").apply(lambda c: unit_label(c["name"], c["state_name"]), axis=1)
        same_state = named["unit"].str[:4] == named["cell"].map(self.cell_regions)
        names, also = cell_names(named, labels, land_pieces, later_labels, eligible=same_state)
        self.cell_names = names.reindex(hexes["cell"].to_numpy())
        self.cell_also = also.reindex(hexes["cell"].to_numpy())

        # The same allocators, totalled by each piece's state instead of its
        # cell: a check that nothing was lost or counted twice on the way.
        by_state = pieces.assign(state=pieces["unit"].map(state_of))
        state_long = allocate_extensive(by_state, counts, to="state")
        allocated = state_long.pivot(index="state", columns="variable", values="value")
        for var, (col, proxy) in STATE_TOTALS.items():
            out = allocate_by_proxy(by_state, state_of, states[col], counts[proxy], to="state")
            allocated[var] = out.set_index("state")["value"]
        self.state_allocated = allocated

        self._note_gaps(table, counties, orphans)
        return pa.concat_tables(
            [
                _to_canonical(observed, Quality.OBSERVED, self.source_id),
                _to_canonical(imputed, Quality.IMPUTED, self.source_id),
            ]
        )

    def _add_reporting_areas(self, table: pd.DataFrame, pieces: pd.DataFrame) -> pd.DataFrame:
        """Gives each multi-county reporting area ("Adams-Sauk") the pieces of
        its member counties, found by name in the same state."""
        areas = table[table["COUNTY"].str.contains(MULTI_COUNTY, regex=False, na=False)]
        extra = []
        for unit, row in areas.iterrows():
            if table.loc[unit, list(COUNTY_COUNTS.values())].isna().all():
                continue  # no data to spread
            names = row["COUNTY"].replace(MULTI_COUNTY, "").strip().split("-")
            same_state = table[table.index.str[:4] == unit[:4]]
            members = same_state.index[same_state["COUNTY"].isin(names)]
            found = pieces[pieces["unit"].isin(members)]
            if found.empty:
                self.notes.append(f"Reporting area {row['COUNTY']} ({row['STATE']}): no member counties found; dropped.")
                continue
            # `name_unit` keeps the member county, for cell names.
            extra.append(found.assign(unit=unit, name_unit=found["unit"]))
            missing = sorted(set(names) - set(same_state.loc[members, "COUNTY"]))
            note = f"Reporting area {row['COUNTY'].replace(MULTI_COUNTY, '').strip()} ({row['STATE']}): spread over"
            note += f" {', '.join(same_state.loc[members, 'COUNTY'])}"
            self.notes.append(note + (f"; not found: {', '.join(missing)}." if missing else "."))
        return pd.concat([pieces.assign(name_unit=None), *extra], ignore_index=True)

    def _note_gaps(self, table, counties, orphans):
        """Report lines on units with boundaries but no data, and vice versa."""
        pop = table["ADQ001"]
        no_data = counties[~counties["unit"].isin(pop[pop.notna()].index)]
        area = no_data.geometry.area / 1e6
        self.notes.append(
            f"{len(no_data)} county units have boundaries but no population data "
            f"({area.sum():,.0f} km² in all): unorganized land, where the census did not "
            "enumerate Native nations, and counties whose returns are lost:"
        )
        for (_, row), km2 in sorted(zip(no_data.iterrows(), area, strict=True), key=lambda x: -x[1]):
            self.notes.append(f"  - {row['state_name']}: {row['name']} ({km2:,.0f} km²)")
        values = list(COUNTY_COUNTS.values())
        no_shape = table[~table.index.isin(counties["unit"])]
        empty = no_shape[values].isna().all(axis=1)
        self.notes.append(
            f"{len(no_shape)} census rows have no boundary of their own: "
            f"{int((~empty).sum())} multi-county reporting areas with data (see above), "
            f"{int(empty.sum())} rows with no data at all."
        )
        if orphans:
            names = ", ".join(counties.set_index("unit").loc[orphans, "name"])
            self.notes.append(f"Counties joined whole to the nearest cell (no cell center on them): {names}.")
        county_km2 = counties.set_index("unit").geometry.area / 1e6
        self.notes.append(f"County land in the extent: {county_km2.sum():,.0f} km².")


def _to_canonical(frames: list[pd.DataFrame], quality: Quality, source_id: str) -> pa.Table:
    rows = pd.concat(frames, ignore_index=True)
    rows = rows[np.isfinite(rows["value"])]
    n = len(rows)
    return pa.table(
        {
            "cell": pa.array(rows["cell"].astype(np.uint64).to_numpy(), pa.uint64()),
            "settlement": pa.nulls(n, pa.string()),
            "year": pa.array(np.full(n, YEAR, dtype=np.int16), pa.int16()),
            "variable": pa.array(rows["variable"].to_numpy(), pa.string()),
            "value": pa.array(rows["value"].to_numpy(dtype=np.float64), pa.float64()),
            "source_id": pa.array([source_id] * n, pa.string()),
            "quality": pa.array(np.full(n, quality.value, dtype=np.uint8), pa.uint8()),
        },
        schema=SCHEMA,
    )
