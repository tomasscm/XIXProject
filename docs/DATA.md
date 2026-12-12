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
