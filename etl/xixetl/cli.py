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

    p_grid = sub.add_parser("grid", help="build the scenario's H3 cell table")
    p_grid.add_argument("--scenario", type=Path, default=REPO_ROOT / "scenarios" / "us1850.toml")
    p_grid.add_argument("--out", type=Path, default=None)
    p_grid.set_defaults(func=cmd_grid)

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


def cmd_grid(args: argparse.Namespace) -> None:
    from .grid import build

    out = args.out or DATA_DIR / "processed" / args.scenario.stem / "cells.parquet"
    table = build(args.scenario, out)
    area = sum(table.column("area_km2").to_pylist())
    print(f"{table.num_rows} cells, {area:,.0f} km² -> {out}")


if __name__ == "__main__":
    main()
