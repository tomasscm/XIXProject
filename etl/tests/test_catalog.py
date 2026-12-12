from xixetl.registry import load_sources, load_variables


def test_catalog_is_consistent():
    variables = load_variables()
    sources = load_sources(variables=variables)
    assert "pop_total" in variables
    assert variables["pop_total"].kind == "extensive"
    assert "nhgis_1850" in sources
    assert sources["nhgis_1850"].access == "registration"


def test_grid_matches_rust_cell_count():
    """The Rust side (`xix grid`) produces 4,388 cells for the rough outline."""
    from xixetl import REPO_ROOT
    from xixetl.grid import load_scenario_map, outline_cells

    resolution, outline = load_scenario_map(REPO_ROOT / "scenarios" / "us1850.toml")
    cells = outline_cells(outline, resolution)
    assert len(cells) == 4388
