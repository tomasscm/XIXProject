"""Display names for cells: the county each cell mostly belongs to.

Names are for people reading the map ("Suffolk County"), not keys: the
simulation never uses them. A cell takes the name of the county that holds
most of its people (most of its land where nobody was counted), and lists
the other counties that hold a real share of it.
"""

from __future__ import annotations

import re

import pandas as pd

#: Another county is listed under "also" when it holds at least this share
#: of the cell's weight (people, or land where nobody was counted).
ALSO_SHARE = 0.10
ALSO_MAX = 3

#: Names that are a whole kind of territory, not a county. A cell inside one
#: is named after the later county it falls in.
NOT_COUNTIES = ("Unorganized", "Unincorporated Territory")

#: Names that already say what they are, so "County" is not added.
SELF_DESCRIBED = ("City", "Nation", "Reservation", "Territory", "Park", "District", "County", "Georgetown")

LATER = " (as of 1900)"


def unit_label(name: str, state_name: str) -> str | None:
    """How a county is called on the map: "Suffolk County", "Orleans Parish",
    "Washington City", "Cherokee Nation". ``None`` for names that are not a
    county ("Unorganized")."""
    if any(name.startswith(n) for n in NOT_COUNTIES):
        return None
    # "Cass (old)", "Monroe (W.Va.)", "Standing Rock ... (South Dakota" -> the name.
    name = re.sub(r"\s*\(.*$", "", name).strip()
    # NHGIS title-cases every word: "Kiowa, Comanche, And Apache".
    name = re.sub(r"\b(And|Of|In)\b", lambda m: m.group(1).lower(), name)
    name = re.sub(r"\bcounty\b", "County", name)  # "Rural Washington county"
    if any(word in name for word in SELF_DESCRIBED):
        return name
    if state_name == "Louisiana":
        return f"{name} Parish"
    return f"{name} County"


def cell_names(
    weights: pd.DataFrame,
    labels: pd.Series,
    later: pd.DataFrame,
    later_labels: pd.Series,
    eligible: pd.Series | None = None,
) -> tuple[pd.Series, pd.Series]:
    """Each cell's name and its other counties.

    ``weights`` has columns ``cell``, ``unit``, ``weight``: how much of each
    cell each county holds. ``labels`` maps units to :func:`unit_label`
    results (``None`` for non-counties). Cells with no named county take the
    county with the most land in ``later`` (columns ``cell``, ``unit``,
    ``km2``), named by ``later_labels`` and marked as later.

    ``eligible`` (a boolean per ``weights`` row) limits which counties can
    give the name, e.g. to those in the cell's own state, so a cell shown as
    Illinois is not named after a Missouri county; the others can still be
    listed as "also".

    Returns two Series indexed by cell: the name, and the others joined by
    ``"; "`` (empty when there are none).
    """
    w = weights.assign(label=weights["unit"].map(labels), eligible=True if eligible is None else eligible)
    w = w.dropna(subset=["label"])
    w = w.groupby(["cell", "label"], as_index=False).agg(weight=("weight", "sum"), eligible=("eligible", "any"))
    w["share"] = w["weight"] / w.groupby("cell")["weight"].transform("sum")
    # Largest first; ties by name, so the result does not depend on row order.
    w = w.sort_values(["cell", "weight", "label"], ascending=[True, False, True])
    first = w[w["eligible"]].drop_duplicates("cell")
    names = first.set_index("cell")["label"]

    rest = w[~w.index.isin(first.index) & (w["share"] >= ALSO_SHARE)]
    also = rest.groupby("cell")["label"].apply(lambda s: "; ".join(s.head(ALSO_MAX)))

    late = later.assign(label=later["unit"].map(later_labels)).dropna(subset=["label"])
    late = late[~late["cell"].isin(names.index)]
    late = late.groupby(["cell", "label"], as_index=False)["km2"].sum()
    late = late.sort_values(["cell", "km2", "label"], ascending=[True, False, True]).drop_duplicates("cell")
    names = pd.concat([names, late.set_index("cell")["label"] + LATER])
    return names, also.reindex(names.index).fillna("")
