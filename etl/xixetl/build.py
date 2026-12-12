"""``xixetl build``: raw extracts -> the processed files the simulation loads.

Steps:

1. pick the map's cells from the boundary source (cells on land in any year
   of the scenario);
2. run each source adapter, producing canonical long tables
   (``data/interim/<scenario>/canonical_<source>.parquet``). The census
   adapter is required; others (terrain) are skipped, with a note in the
   report, when their raw files are missing;
3. merge them by source priority, logging disagreements;
4. write the processed folder named in the scenario's ``[data]`` table:

   ``cells.parquet``    cell, h3, lat, lng, area_km2, region, name, also
   ``regions.parquet``  region, name, kind
   ``values.parquet``   the merged canonical table
   ``disagreements.csv``
   ``report.md``        checks against published totals

5. check that cell totals match the census rows they came from, nationally
   and by state, within ``TOLERANCE``; the build fails otherwise. The report
   also compares those rows with the source's own published national totals.
"""

from __future__ import annotations

import tomllib
from dataclasses import dataclass
from pathlib import Path

import pandas as pd
import pyarrow as pa
import pyarrow.parquet as pq

from . import DATA_DIR
from .canonical import validate
from .grid import cells_table
from .merge import merge
from .registry import load_sources, load_variables
from .sources.etopo import Etopo
from .sources.nhgis_1850 import Nhgis1850, region_kind

#: Largest relative gap allowed between cell sums and the input rows.
TOLERANCE = 0.001

#: NHGIS's 1850 nation table stores farm value as 2,147,483,647: the largest
#: 32-bit integer, so the true total (~$3.27 billion) overflowed.
INT32_MAX = 2**31 - 1


@dataclass
class BuildResult:
    out_dir: Path
    n_cells: int
    n_values: int
    report: str
    ok: bool


class BuildError(RuntimeError):
    pass


def scenario_settings(scenario_path: Path) -> tuple[int, int, Path]:
    """(H3 resolution, data year, processed folder) from a scenario file."""
    spec = tomllib.loads(scenario_path.read_text(encoding="utf-8"))
    resolution = int(spec["map"]["resolution"])
    year = int(str(spec["start_date"])[:4])
    processed = spec.get("data", {}).get("processed")
    out = (scenario_path.parent / processed).resolve() if processed else DATA_DIR / "processed" / scenario_path.stem
    return resolution, year, out


def build(scenario_path: Path, out_dir: Path | None = None, adapter: Nhgis1850 | None = None) -> BuildResult:
    resolution, year, default_out = scenario_settings(scenario_path)
    out_dir = out_dir or default_out
    interim = DATA_DIR / "interim" / scenario_path.stem
    variables = load_variables()
    sources = load_sources(variables=variables)

    adapter = adapter or Nhgis1850()
    missing = adapter.check_raw_files()
    if missing:
        raise BuildError("missing raw files:\n  " + "\n  ".join(missing))

    # 1. Cells.
    cells = cells_table(adapter.extent_cells(resolution))

    # 2. Adapters: the census first (it also names the cells and their
    # states), then the optional ones.
    interim.mkdir(parents=True, exist_ok=True)
    canonicals = []
    skipped = []
    optional = [Etopo(land=adapter.land().to_crs(4326).geometry)]
    for source in [adapter, *optional]:
        missing = source.check_raw_files()
        if missing:
            skipped.append(f"- `{source.source_id}`: skipped, missing {', '.join(missing)}")
            continue
        table = source.to_canonical(cells, year)
        validate(table, set(variables), set(sources))
        pq.write_table(table, interim / f"canonical_{source.source_id}.parquet")
        canonicals.append(table)

    # 3. Merge.
    merged, disagreements = merge(canonicals, sources)

    # 4. Processed files.
    cells = write_processed(
        out_dir,
        cells,
        adapter.cell_regions,
        adapter.region_names,
        merged,
        names=adapter.cell_names,
        also=adapter.cell_also,
    )
    disagreements.to_csv(out_dir / "disagreements.csv", index=False)

    # 5. Checks.
    report, ok = check_report(adapter, merged, cells, variables, scenario_path)
    if skipped:
        report += "\n## Sources skipped\n\n" + "\n".join(skipped) + "\n"
    (out_dir / "report.md").write_text(report, encoding="utf-8")
    return BuildResult(out_dir, cells.num_rows, merged.num_rows, report, ok)


def write_processed(
    out_dir: Path,
    cells: pa.Table,
    cell_regions: pd.Series,
    region_names: dict[str, str],
    values: pa.Table,
    names: pd.Series | None = None,
    also: pd.Series | None = None,
) -> pa.Table:
    """Writes ``cells``, ``regions`` and ``values.parquet``: what the Rust side
    reads (``crates/xix-data/src/processed.rs``). ``cell_regions`` maps cell ids
    to region ids; ``names`` and ``also`` map them to display names (see
    ``xixetl.names``). Returns the cells table with its added columns."""
    ids = cells.column("cell").to_numpy()
    cells = cells.append_column("region", pa.array(cell_regions.reindex(ids).to_numpy(), pa.string()))
    for column, series in [("name", names), ("also", also)]:
        texts = series.reindex(ids) if series is not None else pd.Series([None] * len(ids))
        cells = cells.append_column(column, pa.array(texts.where(texts.notna(), None).tolist(), pa.string()))
    region_ids = sorted(region_names)
    region_table = pa.table(
        {
            "region": pa.array(region_ids, pa.string()),
            "name": pa.array([region_names[r] for r in region_ids], pa.string()),
            "kind": pa.array([region_kind(r, region_names[r]) for r in region_ids], pa.string()),
        }
    )
    out_dir.mkdir(parents=True, exist_ok=True)
    pq.write_table(cells, out_dir / "cells.parquet")
    pq.write_table(region_table, out_dir / "regions.parquet")
    pq.write_table(values, out_dir / "values.parquet")
    return cells


def check_report(adapter: Nhgis1850, merged: pa.Table, cells: pa.Table, variables, scenario_path) -> tuple[str, bool]:
    """The build report. Two kinds of comparison:

    - **Allocation** (pass/fail): do the cells add up to the source's own
      input rows, nationally and by state? Anything lost or counted twice
      between counties and cells shows up here.
    - **Source consistency** (information): do the source's county rows add up
      to its own published national totals? Gaps here are in the source.
    """
    values = merged.to_pandas()
    lines = [
        f"# Build report: {scenario_path.name}",
        "",
        f"{cells.num_rows:,} cells, {values['variable'].nunique()} variables, {len(values):,} values.",
        "",
    ]
    ok = True
    inputs = adapter.input_state_totals()
    national_in = inputs.sum(min_count=1)
    published = adapter.published_totals()
    sums = values.groupby("variable")["value"].sum()

    lines += [
        "## National totals",
        "",
        "*Cells* is the sum over all cells; *input* the sum of the census rows they were allocated",
        "from; *published* the source's own national table.",
        "",
        "| variable | cells | input | gap | published | input vs published |",
        "|---|---:|---:|---:|---:|---:|",
    ]
    for var, total in published.items():
        got, inp = float(sums.get(var, 0.0)), float(national_in[var])
        gap = _gap(got, inp)
        ok &= gap <= TOLERANCE
        flag = " (capped: 32-bit overflow)" if total == INT32_MAX else ""
        lines.append(
            f"| {var} | {got:,.0f} | {inp:,.0f} | {gap:.4%} | {total:,.0f}{flag} | {_rel(inp, total):+.2%} |"
        )

    alloc = adapter.state_allocated.reindex(inputs.index)
    worst = []
    for var in published:
        p, a = inputs[var], alloc[var].fillna(0.0)
        has = p.notna() & (p != 0)
        gap = float(((a[has] - p[has]).abs() / p[has].abs()).max()) if has.any() else 0.0
        ok &= gap <= TOLERANCE
        worst.append(gap)
    lines += [
        "",
        "## State totals",
        "",
        f"Allocated state totals match the input rows for all {len(published)} variables: "
        f"largest gap {max(worst):.4%}.",
    ]

    # Each cell belongs to one state, so border cells move people across state
    # lines. Informative, not a pass/fail check.
    region = pd.Series(cells.column("region").to_numpy(), index=cells.column("cell").to_numpy())
    pop = values[values["variable"] == "pop_total"].set_index("cell")["value"]
    by_region = pop.groupby(region.reindex(pop.index)).sum()
    n_cells = region.value_counts()
    names = adapter.region_names
    lines += [
        "",
        "## Population by state, cells assigned whole to one state",
        "",
        "Each cell belongs to the 1850 state with the most people in it, so cells on a state line carry",
        "their neighbors' people with them. States only a few cells wide gain or lose the most.",
        "",
        "| state | cells | population | census | gap |",
        "|---|---:|---:|---:|---:|",
    ]
    for state, p in inputs["pop_total"].dropna().sort_values(ascending=False).items():
        got = float(by_region.get(state, 0.0))
        lines.append(
            f"| {names.get(state, state)} | {n_cells.get(state, 0)} | {got:,.0f} | {p:,.0f} | {_rel(got, p):+.1%} |"
        )
    for state in sorted(set(n_cells.index) - set(inputs["pop_total"].dropna().index)):
        lines.append(f"| {names.get(state, state)} | {n_cells[state]} | – | – | – |")

    lines += ["", "## Coverage", "", "| variable | label | cells with a value |", "|---|---|---:|"]
    for var, n in values.groupby("variable")["cell"].nunique().items():
        lines.append(f"| {var} | {variables[var].label} | {n:,} of {cells.num_rows:,} |")

    lines += ["", "## Notes", ""] + [f"- {n}" if not n.startswith("  ") else n for n in adapter.notes]
    lines += ["", f"Result: {'PASS' if ok else 'FAIL'} (allocation tolerance {TOLERANCE:.1%})", ""]
    return "\n".join(lines), ok


def _rel(got: float, expected: float) -> float:
    """Signed relative difference."""
    if expected == 0:
        return 0.0 if got == 0 else float("inf")
    return (got - expected) / abs(expected)


def _gap(got: float, expected: float) -> float:
    """Absolute relative difference."""
    return abs(_rel(got, expected))
