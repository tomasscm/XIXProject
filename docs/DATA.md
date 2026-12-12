# Data

How historical and geographic data gets onto the hex map.

## Flow

```
data/raw/<source_id>/...           raw downloads, never in git
        │  etl/xixetl/sources/<source_id>.py  (one adapter per source)
        ▼
data/interim/<source_id>.parquet   canonical long table per source
        │  etl/xixetl/merge.py  (priorities, interpolation, provenance)
        ▼
data/processed/<scenario>/*.parquet   what the Rust simulation loads (xix-data)
```

- **Spatial key:** the H3 cell id. It is global, so sources for any country plug in the same way.
- **Variables:** every value uses a name from [`data/catalog/variables.toml`](../data/catalog/variables.toml). Each variable's unit and *kind* decide how it is allocated onto cells:
  - extensive variables are split by area;
  - intensive and categorical variables use a weighted mean.
- **Sources:** each dataset has an entry in [`data/catalog/sources.toml`](../data/catalog/sources.toml): citation, license, how to obtain it, coverage and priority.
- **Canonical long table:** one row per value. The schema is in [`etl/xixetl/canonical.py`](../etl/xixetl/canonical.py):
  `cell, settlement, year, variable, value, source_id, quality`.
  `quality` is one of observed, interpolated, imputed or assumed. The provenance travels with every number all the way to the UI inspector.
- **Boundaries:** historical county data is allocated using the boundary files *of the same year* (NHGIS provides them). Modern counties are never used for this.

## Getting the data

| Access | What to do |
|---|---|
| `registration` (NHGIS, IPUMS, ICPSR) | Create a free account, accept the terms, request the extract listed in the catalog, and unzip it into `data/raw/<source_id>/`. Claude cannot do this for you. |
| `direct` | Public downloads. Claude can fetch them after you OK each one. |

The exact tables and fields for each source are written into the catalog as its adapter is built (Phase 1).

### NHGIS 1850 extract (`data/raw/nhgis_1850/`)

In the [Data Finder](https://data2.nhgis.org/main), set the Years filter to **1850**, then add these to the Data Cart. Dataset codes start with `c` for county-level and `s` for state-level tables.

**Source tables, county level.** These are the core of the 1850 hex layer.

| Dataset | Tables | Feeds |
|---|---|---|
| `1850_cPAX` | **All 50 tables.** Main ones: NT1 total population; NT4 race/slave status by sex by age; NT18 dwellings; NT19 families; NT40 nativity; NT2–3 urban population; NT10–17 births, marriages and deaths; NT20–32 schools and illiteracy; NT33–35 farm totals; NT44–46 manufacturing capital, employment and output; NT57–58 water and rail transport | Population, households, demography, education, starting capital, transport |
| `1850_cAg` | **All 11 tables.** Farms; improved and unimproved land; farm and implement values; livestock; 30 crop quantities, with 1859/60 prices and values; value of non-field-crop groups | Agriculture, land use, the home-production baseline |
| `1850_1959_cFV` | NT001, average value of farmland and buildings | Land values |

At the Options step, choose geographic level **County** for these.

**Source tables, state level.** These calibrate things the county tables lack.

| Dataset | Tables | Feeds |
|---|---|---|
| `1850_sPAX` | **All 55 tables.** Main ones: NT13–14 families and family size; NT15–16 slaveholders by size of holding; NT17–18 occupations of free males; NT19–20 average wages and board; NT21–23 banks, bank assets and money in circulation; NT24 real and personal property; NT25–37 manufacturing establishments, wages, raw materials and profit | Wages, the occupation mix, banking and money, wealth, manufacturing technique coefficients |

At the Options step, choose **State**.

**GIS files** (shapefiles):
- **1850 County, United States, basis 2008 TIGER/Line +.** Use this one rather than the 2000 basis: its coastlines and borders are more accurate.
- **1850 State, United States, basis 2000 TIGER/Line +.** This is the only basis offered for 1850 states.

**Extract options:** source tables as **CSV**, with the extra descriptive header row (names are easier to check). Leave time series tables out.

Unzip everything into `data/raw/nhgis_1850/`; the adapter looks for the CSVs and shapefiles inside it. The first extract (`nhgis0001`, December 2026) is there: `1850_cPAX`, `1850_cAg`, `1850_sPAX`, all years of `1850_1959_cFV`, a nominal time-series table, and county/state shapefiles for 1850–1900 on the 2000 TIGER basis. The adapter will accept either boundary basis. Notes:
- County manufacturing tables give capital, employees and output, but not the number of establishments; that exists only at state level.
- The censuses later than 1850 are for validation (Phase 4 compares a run against 1860). They can wait, or be added now: the same datasets for 1860 plus the 1860 county boundaries.

## Running the pipeline

The pipeline needs [uv](https://docs.astral.sh/uv/).

Its Python libraries live in a project virtual environment, `etl/.venv`, never in the global Python:
- `uv sync` creates or updates the environment from `etl/uv.lock`. The lock file is committed, so the exact versions are reproducible.
- `uv run ...` always uses that environment, so there is nothing to activate.
- To use the environment in VS Code, choose *Python: Select Interpreter* → `etl\.venv\Scripts\python.exe`.
- To activate it in a terminal, run `etl\.venv\Scripts\Activate.ps1`.

From the `etl/` folder:

```powershell
uv run xixetl check
```

```powershell
uv run xixetl grid
```

```powershell
uv run pytest
```

- `check` validates the registry and the catalog.
- `grid` writes `data/processed/us1850/cells.parquet`.
- `pytest` runs the tests. One of them checks that Python finds the same 4,388 cells as Rust.

To compare with the Rust side:

```powershell
cargo run -p xix-cli -- grid --csv data/processed/us1850/cells_rust.csv
```

## Known gaps (to handle explicitly, not silently)
- **Native American populations:** largely excluded from the 1850 census ("Indians not taxed"). They need separate estimates.
- **1890 census:** the population schedules were mostly destroyed by fire. County aggregates survive.
- **Climate:** WorldClim is modern climatology, so it is flagged as `assumed` for the 19th century.
- **Municipal finance:** sparse before the 1870 and 1880 wealth, debt and taxation reports.
- **Map outline:** `data/regions/conus_rough.geojson` is a hand-traced placeholder (about 20–50 km accuracy). Phase 1 replaces it with the 1850 NHGIS state and territory boundaries.
