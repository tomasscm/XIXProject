"""The canonical long table every source adapter produces.

One row per (cell, settlement, year, variable). Keeping all sources in this one
shape is what makes them mixable: the merge step never needs to know where a
number came from beyond ``source_id`` and ``quality``.
"""

from __future__ import annotations

from enum import IntEnum

import pyarrow as pa


class Quality(IntEnum):
    """How a value was obtained, best first."""

    #: From the source for this year, at its finest unit (e.g. a county),
    #: allocated to cells by area overlap.
    OBSERVED = 0
    #: Between observed years.
    INTERPOLATED = 1
    #: Estimated from other variables: a coarser total (e.g. a state's) spread
    #: by a proxy, or a value from neighboring places.
    IMPUTED = 2
    #: A stand-in (e.g. modern climate for 1850).
    ASSUMED = 3


SCHEMA = pa.schema(
    [
        pa.field("cell", pa.uint64(), nullable=False),  # H3 index as an integer
        pa.field("settlement", pa.string()),  # null = whole cell
        pa.field("year", pa.int16(), nullable=False),
        pa.field("variable", pa.string(), nullable=False),
        pa.field("value", pa.float64(), nullable=False),
        pa.field("source_id", pa.string(), nullable=False),
        pa.field("quality", pa.uint8(), nullable=False),
    ]
)


def validate(table: pa.Table, variables: set[str], source_ids: set[str]) -> None:
    """Raises ``ValueError`` if a table breaks the canonical contract."""
    if not table.schema.equals(SCHEMA, check_metadata=False):
        raise ValueError(f"schema mismatch:\n{table.schema}\nexpected:\n{SCHEMA}")
    unknown_vars = set(table.column("variable").unique().to_pylist()) - variables
    if unknown_vars:
        raise ValueError(f"unregistered variables: {sorted(unknown_vars)}")
    unknown_src = set(table.column("source_id").unique().to_pylist()) - source_ids
    if unknown_src:
        raise ValueError(f"unknown sources: {sorted(unknown_src)}")
    qualities = set(table.column("quality").unique().to_pylist())
    if not qualities <= {q.value for q in Quality}:
        raise ValueError(f"invalid quality codes: {sorted(qualities)}")
