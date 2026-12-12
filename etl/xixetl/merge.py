"""Merging canonical tables from several sources into one value per
(cell, settlement, year, variable).

For each key, the source with the highest ``priority`` in ``sources.toml``
wins. Every other source's value for the same key is compared with the
winner. When they differ by more than a tolerance, the pair goes to a
disagreement log, so conflicts between sources are visible instead of
silently resolved.
"""

from __future__ import annotations

import pandas as pd
import pyarrow as pa

from .canonical import SCHEMA
from .registry import Source

KEY = ["cell", "settlement", "year", "variable"]


def merge(
    tables: list[pa.Table], sources: dict[str, Source], tolerance: float = 0.01
) -> tuple[pa.Table, pd.DataFrame]:
    """Returns the merged canonical table and the disagreement log.

    ``tolerance`` is relative: two values disagree when
    ``|a - b| > tolerance * max(|a|, |b|)``.
    """
    frames = [t.to_pandas() for t in tables if t.num_rows]
    if not frames:
        return SCHEMA.empty_table(), _empty_log()
    rows = pd.concat(frames, ignore_index=True)
    rows["settlement"] = rows["settlement"].fillna("")  # nulls don't group
    rows["priority"] = rows["source_id"].map(lambda s: sources[s].priority)

    dupes = rows.duplicated(KEY + ["source_id"])
    if dupes.any():
        first = rows[dupes].iloc[0]
        raise ValueError(f"source {first.source_id} gives two values for {tuple(first[KEY])}")

    rows = rows.sort_values(KEY + ["priority", "source_id"], ascending=[True] * len(KEY) + [False, True])
    winners = rows.drop_duplicates(KEY, keep="first")
    losers = rows[rows.duplicated(KEY, keep="first")]

    used = winners[KEY + ["value", "source_id"]].rename(columns={"value": "value_used", "source_id": "source_used"})
    log = losers.rename(columns={"value": "value_other", "source_id": "source_other"}).merge(used, on=KEY)
    scale = log[["value_other", "value_used"]].abs().max(axis=1)
    log = log[(log["value_other"] - log["value_used"]).abs() > tolerance * scale]
    log = log[KEY + ["source_used", "value_used", "source_other", "value_other"]]

    winners = winners.drop(columns="priority")
    winners["settlement"] = winners["settlement"].replace("", None)
    merged = pa.Table.from_pandas(winners.reset_index(drop=True), schema=SCHEMA, preserve_index=False)
    return merged, log.reset_index(drop=True)


def _empty_log() -> pd.DataFrame:
    return pd.DataFrame(columns=KEY + ["source_used", "value_used", "source_other", "value_other"])
