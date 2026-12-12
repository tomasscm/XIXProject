import h3
import numpy as np
import pandas as pd
import pyarrow as pa
import rasterio
import shapely
from rasterio.transform import from_origin

from xixetl.names import LATER, cell_names, unit_label
from xixetl.sources.etopo import Etopo, terrain_ruggedness
from xixetl.sources.nhgis_1850 import OUTSIDE, region_kind


def test_unit_labels():
    assert unit_label("Suffolk", "Massachusetts") == "Suffolk County"
    assert unit_label("Orleans", "Louisiana") == "Orleans Parish"
    assert unit_label("Washington City", "District of Columbia") == "Washington City"
    assert unit_label("Monroe (W.Va.)", "Virginia") == "Monroe County"
    assert unit_label("Kiowa, Comanche, And Apache Indian Reservations", "Oklahoma Territory") == (
        "Kiowa, Comanche, and Apache Indian Reservations"
    )
    assert unit_label("Unorganized (No Data)", "Unorganized Territory") is None


def test_region_kinds():
    assert region_kind("G250", "Massachusetts") == "state"
    assert region_kind("G275", "Minnesota Territory") == "territory"
    assert region_kind("G115", "District of Columbia") == "district"
    assert region_kind("G999", "Unorganized Territory") == "unorganized"
    assert region_kind(OUTSIDE, "Not US territory in 1850") == "foreign"


def test_cell_names_follow_people_then_later_counties():
    weights = pd.DataFrame(
        {
            "cell": [1, 1, 1, 2],
            "unit": ["big_land", "city", "sliver", "unorg"],
            # The city holds most people; the sliver less than a tenth.
            "weight": [30.0, 60.0, 5.0, 1.0],
        }
    )
    labels = pd.Series({"big_land": "Big County", "city": "City County", "sliver": "Sliver County", "unorg": None})
    later = pd.DataFrame({"cell": [2, 2], "unit": ["a", "b"], "km2": [10.0, 90.0]})
    names, also = cell_names(weights, labels, later, pd.Series({"a": "A County", "b": "B County"}))
    assert names[1] == "City County"
    assert also[1] == "Big County"
    assert names[2] == "B County" + LATER
    assert also[2] == ""
    # Only counties in the cell's own state can name it; the rest are "also".
    in_state = weights["unit"] != "city"
    names, also = cell_names(weights, labels, later, pd.Series({"a": "A County", "b": "B County"}), eligible=in_state)
    assert names[1] == "Big County"
    assert also[1] == "City County"


def test_ruggedness_counts_finite_neighbors_only():
    flat = np.full((3, 3), 100.0)
    assert np.allclose(terrain_ruggedness(flat), 0.0)
    step = np.array([[0.0, 0.0, 0.0], [0.0, 80.0, 0.0], [np.nan, np.nan, np.nan]])
    tri = terrain_ruggedness(step)
    assert tri[1, 1] == 80.0  # five finite neighbors, each 80 m lower
    assert np.isnan(tri[2, 0])


def test_etopo_means_over_land(tmp_path):
    # A synthetic 1-arc-minute raster around one res-4 cell: elevation rises
    # 1 m per pixel eastward, and the western half is sea (-50 m).
    home = h3.latlng_to_cell(38.6, -90.2, 4)
    lat, lng = h3.cell_to_latlng(home)
    step = 1 / 60
    width = height = 120
    west, north = lng - width / 2 * step, lat + height / 2 * step
    cols = np.arange(width, dtype=np.float32)
    elev = np.tile(cols, (height, 1))
    elev[:, : width // 2] = -50.0
    path = tmp_path / "relief.tif"
    profile = dict(driver="GTiff", width=width, height=height, count=1, dtype="float32", crs="EPSG:4326",
                   transform=from_origin(west, north, step, step), nodata=-99999.0)
    with rasterio.open(path, "w", **profile) as dst:
        dst.write(elev, 1)

    cells = pa.table({"cell": pa.array([h3.str_to_int(home)], pa.uint64()), "h3": [home]})
    # Land = the eastern half of the raster.
    land = [shapely.box(lng, lat - 2, lng + 2, lat + 2)]
    table = Etopo(land=land, path=path).to_canonical(cells, 1850).to_pandas().set_index("variable")
    elevation = table.loc["elevation_mean_m", "value"]
    ruggedness = table.loc["ruggedness_m", "value"]
    # Land pixels in the cell run from column 60 to about 60 + the cell's
    # half-width in pixels (~23 km / 1.3 km), so the mean is in the 60s-70s.
    assert 60 < elevation < 80
    # One meter per pixel east-west, counted over land neighbors only: a
    # pixel's neighbors differ by 0 or 1 m, never by the drop to the sea.
    assert 0.5 < ruggedness < 1.0
    assert set(table["quality"]) == {0}
