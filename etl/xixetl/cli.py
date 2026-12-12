"""Command line: ``uv run xixetl <command>`` from the ``etl/`` folder."""

from __future__ import annotations

import argparse
from pathlib import Path

from . import DATA_DIR, REPO_ROOT


def main(argv: list[str] | None = None) -> None:
    parser = argparse.ArgumentParser(prog="xixetl", description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)

    p_check = sub.add_parser("check", help="validate the variable registry and source catalog")
    p_check.set_defaults(func=cmd_check)

    p_grid = sub.add_parser("grid", help="tile the scenario's rough outline (for comparison with Rust)")
    p_grid.add_argument("--scenario", type=Path, default=REPO_ROOT / "scenarios" / "us1850.toml")
    p_grid.add_argument("--out", type=Path, default=None)
    p_grid.set_defaults(func=cmd_grid)

    p_build = sub.add_parser("build", help="build the scenario's processed data from the raw extracts")
    p_build.add_argument("--scenario", type=Path, default=REPO_ROOT / "scenarios" / "us1850.toml")
    p_build.add_argument("--out", type=Path, default=None, help="default: the scenario's [data] processed folder")
    p_build.set_defaults(func=cmd_build)

    args = parser.parse_args(argv)
    args.func(args)


def cmd_check(_args: argparse.Namespace) -> None:
    from .registry import load_sources, load_variables

    variables = load_variables()
    sources = load_sources(variables=variables)
    print(f"{len(variables)} variables, {len(sources)} sources: OK")
    unprovided = sorted(set(variables) - {v for s in sources.values() for v in s.provides})
    if unprovided:
        print(f"variables with no source yet: {', '.join(unprovided)}")


def cmd_build(args: argparse.Namespace) -> None:
    import time

    from .build import BuildError, build

    start = time.perf_counter()
    try:
        result = build(args.scenario, args.out)
    except BuildError as e:
        raise SystemExit(f"build failed: {e}") from None
    secs = time.perf_counter() - start
    print(f"{result.n_cells:,} cells, {result.n_values:,} values in {secs:.1f} s -> {result.out_dir}")
    print(f"report: {result.out_dir / 'report.md'}")
    if not result.ok:
        raise SystemExit("checks FAILED: cell totals do not match published totals (see the report)")
    print("checks passed")


def cmd_grid(args: argparse.Namespace) -> None:
    from .grid import build

    out = args.out or DATA_DIR / "interim" / args.scenario.stem / "outline_cells.parquet"
    table = build(args.scenario, out)
    area = sum(table.column("area_km2").to_pylist())
    print(f"{table.num_rows} cells, {area:,.0f} km² -> {out}")


if __name__ == "__main__":
    main()
