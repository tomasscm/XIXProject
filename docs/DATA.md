# Data

How historical and geographic data gets onto the hex map.

## Flow

```
data/raw/<source_id>/...           raw downloads, never in git
        │  etl/xixetl/sources/<source_id>.py  (one adapter per source)
        ▼
data/interim/<scenario>/canonical_<source_id>.parquet   canonical long table per source
        │  etl/xixetl/merge.py  (priorities, disagreement log, provenance)
        ▼
data/processed/<scenario>/*.parquet   what the Rust simulation loads (xix-data)
```

`uv run xixetl build` runs the whole chain for a scenario ([build.py](../etl/xixetl/build.py)); the scenario's `[data]` table names the processed folder.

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

### ETOPO 2022 relief (`data/raw/etopo/`)

`direct`, public domain. One file, downloaded December 2026: `ETOPO_2022_v1_60s_N90W180_surface.tif` (444 MB) from [NOAA NCEI](https://www.ngdc.noaa.gov/mgg/global/relief/ETOPO2022/data/60s/60s_surface_elev_gtif/). It is a single global grid of 1-arc-minute pixels (about 1.85 km north–south), meters above sea level, sea floor negative. The finer 30-second version (1.5 GB) would add nothing at our cell sizes. The build skips terrain, with a note in the report, if the file is missing.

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

Unzip everything into `data/raw/nhgis_1850/`; the adapter searches the folder (subfolders included) for these files, by name pattern:

| File | Used for |
|---|---|
| `*_ds10_1850_county.csv` | the county counts (`1850_cPAX`) |
| `*_ds10_1850_nation.csv` | the published national totals, for the report |
| `*_ds12_1850_state.csv`, `*_ds12_1850_nation.csv` | state-only tables (`1850_sPAX`) |
| `*_shapefile_tl2008_us_county_1850.zip` | allocating the 1850 counts |
| `*_shapefile_tl2008_us_county_1900.zip` | the map's extent and each cell's land area |

`uv run xixetl build` lists any that are missing. The first extracts (December 2026) are there: `1850_cPAX`, `1850_cAg`, `1850_sPAX`, all years of `1850_1959_cFV`, a nominal time-series table, county shapefiles for 1850–1900 on both TIGER bases, state shapefiles, and 1900 places. Notes:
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
uv run xixetl build
```

```powershell
uv run pytest
```

- `check` validates the registry and the catalog.
- `build` turns the raw NHGIS extract and the ETOPO grid into `data/processed/us1850/` (about 45 s; 3 minutes the first time, while it caches simplified boundaries in `data/interim/`). It exits with an error if the checks below fail.
- `pytest` runs the tests. They use small synthetic shapes and need no downloads.

`build` writes:

| File | Contents |
|---|---|
| `cells.parquet` | the map's cells: `cell` (H3 id as an integer), `h3`, `lat`, `lng`, `area_km2`, `region`, `name` (display name), `also` (other counties, separated by `; `) |
| `regions.parquet` | `region` (an NHGIS state code such as `G360`), `name`, `kind` (`state`, `territory`, `district`, `unorganized`, `foreign`) |
| `values.parquet` | the merged canonical table |
| `disagreements.csv` | values where two sources disagree (empty while there is one source) |
| `report.md` | the checks: totals, state totals, coverage, notes on every unit handled specially |

Then, from the repository root, see what the simulation loads:

```powershell
cargo run -p xix-cli --release -- data
```

For the resolution-5 variant, `uv run xixetl build --scenario ../scenarios/us1850_r5.toml` (about 70 s) writes `data/processed/us1850_r5/`.

`xixetl grid` still tiles the rough outline (`data/regions/conus_rough.geojson`, into `data/interim/us1850/outline_cells.parquet`); the scenario falls back to that outline when the processed folder is missing.

## How the 1850 layer is built

Adapter: [nhgis_1850.py](../etl/xixetl/sources/nhgis_1850.py); allocators: [allocate.py](../etl/xixetl/allocate.py).

1. **Map extent.** A cell is on the map if its center lies in a county of 1850 or of 1900, inside the contiguous US. Using 1900 too keeps the map fixed for the whole run: it adds 33 cells, mostly the Gadsden Purchase (1853). Each cell's land area is its overlap with the 1900 counties, whose coastlines are clipped to the shore.
2. **Pieces.** The 1850 county polygons (2008 TIGER basis, simplified to 200 m, in an equal-area projection) are intersected with the cells. Each piece is (county, cell, km²).
3. **Counts** (population, farms, dollars) are split over a county's pieces by area. Pieces in off-map cells are dropped, and the shares renormalized, so every county's total lands on the map.
4. **Shares** (water and rail transport) are area-weighted means.
5. **State-only totals** (manufacturing establishments) are spread over each state's counties by a proxy (manufacturing employment), and marked *imputed*.
6. **Special units.** A county no cell center falls in (small islands, small Virginia counties) joins its nearest cell whole. A multi-county reporting area with no boundary of its own is spread over its member counties.
7. **Regions.** Each cell belongs to the 1850 state or territory with the most people in it (people + 0.001 × km², so land decides where nobody was counted). Assigning by land instead put Manhattan's cell in New Jersey.
8. **Names** ([names.py](../etl/xixetl/names.py)). A cell is named after the county with the most people in it (same weight as for regions), among the counties of its own state, so a cell shown as Illinois isn't called "St Louis County". Louisiana's are parishes; names that say what they are ("Washington City", "Cherokee Nation") stay as they are. Other counties holding at least a tenth of the cell are listed as `also`. Cells with no county in 1850, or only "Unorganized", take the 1900 county with the most land, marked "(as of 1900)": 1,280 of 4,265. Names are for display; nothing keys on them.
9. **Checks.** Cell sums must match the census rows they came from within 0.1%, nationally and by state, or the build fails. The report also compares those rows with NHGIS's published national table, and lists population by majority-assigned state. These two are for information.

## How the terrain layer is built

Adapter: [etopo.py](../etl/xixetl/sources/etopo.py). For each cell, over the ETOPO pixels whose centers lie in the cell and on land (inside a 1900 county, so lakes and the sea are left out, and Death Valley is kept):

- `elevation_mean_m`: the mean elevation;
- `ruggedness_m`: the mean of Riley's terrain ruggedness index, each pixel's mean absolute difference to its eight neighbors, counting land neighbors only (otherwise a coast would look rugged where the sea floor drops away).

Pixels are assigned to cells by rasterizing the cell polygons onto the grid (a res-4 cell holds ~700 pixels). A cell with no land pixel falls back to its pixels above sea level. The terrain is today's, a fine stand-in for 1850 at this scale, so values are marked *observed*. Results: elevation runs from −34 m (the Salton Sink, then in San Diego County) to 3,439 m in the Colorado Rockies; ruggedness from 0.1 m on the Gulf coast to 304 m.

In Rust, [processed.rs](../crates/xix-data/src/processed.rs) reads the three Parquet files into `xix_core::base` types, keeping rows for the scenario's start year and whole cells (no settlement). Each value carries its source and quality, which the viewer's inspector shows. A tiny fixture written by the same Python code ([fixture.py](../etl/xixetl/fixture.py), copy in `crates/xix-data/tests/fixtures/tiny/`) keeps the two sides in step.

## Known gaps (to handle explicitly, not silently)
- **Native American populations:** largely excluded from the 1850 census ("Indians not taxed"). They need separate estimates.
- **1890 census:** the population schedules were mostly destroyed by fire. County aggregates survive.
- **Climate:** WorldClim is modern climatology, so it is flagged as `assumed` for the 19th century.
- **Municipal finance:** sparse before the 1870 and 1880 wealth, debt and taxation reports.
- **Unenumerated land:** 720 cells (the Unorganized Territory) and large parts of Utah and New Mexico have no census values. They show as *no data*, not zero.
- **Lost returns:** the 1850 returns for Contra Costa, San Francisco and Santa Clara (California) are lost, as are El Paso (Texas) and Ringgold (Iowa). California's 1852 state census could fill San Francisco (see the backlog).
- **Uniform spreading:** area allocation spreads a county evenly, so a frontier county the size of a state (Oregon Territory's) looks thinly settled everywhere. Dasymetric allocation (by soils, rivers, places) is in the backlog.
- **Small states:** with whole cells assigned to one state, states a few cells wide gain or lose people at their borders: New Jersey −30%, Rhode Island −12.5%, and DC is a single cell holding 68,102 people against 51,687 counted. Cell values are exact; only the by-state view is affected.
- **Off-map slivers:** about 1.5% of the counties' land lies in coastal cells whose centers are in water. Its share of each county's counts is moved to the county's on-map pieces.
- **The published national table** caps farm value at 2,147,483,647 (a 32-bit overflow; the county rows sum to $3,271,575,445) and differs slightly from the county rows elsewhere (foreign-born −0.21%, manufacturing output +0.96%). The build uses the county rows.
- **Map outline:** `data/regions/conus_rough.geojson` is a hand-traced placeholder (about 20–50 km accuracy), used only without processed data.
