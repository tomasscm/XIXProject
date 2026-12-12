import pyarrow as pa
import pytest

from xixetl.canonical import SCHEMA, Quality
from xixetl.merge import merge
from xixetl.registry import Source


def source(sid, priority):
    return Source(id=sid, title=sid, url="", access="direct", license="", priority=priority)


SOURCES = {"good": source("good", 100), "rough": source("rough", 50)}


def table(rows):
    cols = list(zip(*rows, strict=True)) if rows else [[]] * 7
    names = ["cell", "settlement", "year", "variable", "value", "source_id", "quality"]
    return pa.table(dict(zip(names, cols, strict=True)), schema=SCHEMA)


def row(cell, variable, value, sid, settlement=None):
    return (cell, settlement, 1850, variable, value, sid, Quality.OBSERVED.value)


def test_higher_priority_wins_and_conflicts_are_logged():
    good = table([row(1, "pop_total", 100.0, "good"), row(2, "pop_total", 50.0, "good")])
    rough = table(
        [
            row(1, "pop_total", 100.5, "rough"),  # within 1%: no log entry
            row(2, "pop_total", 80.0, "rough"),  # conflict
            row(3, "pop_total", 7.0, "rough"),  # only source for cell 3
        ]
    )
    merged, log = merge([rough, good], SOURCES)
    got = {(r["cell"], r["source_id"]): r["value"] for r in merged.to_pylist()}
    assert got == {(1, "good"): 100.0, (2, "good"): 50.0, (3, "rough"): 7.0}
    assert merged.schema.equals(SCHEMA)
    assert log[["cell", "value_used", "value_other"]].values.tolist() == [[2, 50.0, 80.0]]


def test_settlements_are_separate_keys():
    t = table([row(1, "pop_total", 10.0, "good"), row(1, "pop_total", 4.0, "good", settlement="Boston")])
    merged, _ = merge([t], SOURCES)
    assert merged.num_rows == 2
    assert sorted(merged.column("settlement").to_pylist(), key=str) == ["Boston", None]


def test_a_source_may_not_repeat_a_key():
    t = table([row(1, "pop_total", 10.0, "good"), row(1, "pop_total", 11.0, "good")])
    with pytest.raises(ValueError, match="two values"):
        merge([t], SOURCES)
