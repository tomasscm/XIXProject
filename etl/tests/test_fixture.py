import pyarrow.parquet as pq

from xixetl.canonical import validate
from xixetl.fixture import write_tiny
from xixetl.registry import load_sources, load_variables


def test_tiny_fixture_is_valid_processed_data(tmp_path):
    write_tiny(tmp_path)
    variables = load_variables()
    validate(pq.read_table(tmp_path / "values.parquet"), set(variables), set(load_sources(variables=variables)))
    cells = pq.read_table(tmp_path / "cells.parquet")
    assert cells.num_rows == 3
    assert cells.column("region").to_pylist() == ["A", "A", "B"]
    assert pq.read_table(tmp_path / "regions.parquet").column("name").to_pylist() == ["Alpha", "Beta"]
