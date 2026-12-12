"""Loading and validating the variable registry and the source catalog.

Uses only the standard library, so it works before the heavy GIS packages are
installed.
"""

from __future__ import annotations

import tomllib
from dataclasses import dataclass, field
from pathlib import Path

from . import CATALOG_DIR

KINDS = {"extensive", "intensive", "categorical"}
#: Variable groups, in the order the app lists them.
GROUPS = ("geography", "population", "agriculture", "manufacturing", "transport", "terrain", "climate")
ACCESS = {"registration", "direct", "request"}


@dataclass(frozen=True)
class Variable:
    name: str
    label: str
    unit: str
    kind: str
    group: str
    description: str
    weight: str | None = None


@dataclass(frozen=True)
class Source:
    id: str
    title: str
    url: str
    access: str
    license: str
    priority: int
    coverage: dict = field(default_factory=dict)
    provides: tuple[str, ...] = ()
    # Upstream dataset codes to request, e.g. NHGIS "1850_cPAX".
    datasets: tuple[str, ...] = ()
    notes: str = ""


class CatalogError(ValueError):
    pass


def load_variables(path: Path = CATALOG_DIR / "variables.toml") -> dict[str, Variable]:
    raw = tomllib.loads(path.read_text(encoding="utf-8"))
    variables: dict[str, Variable] = {}
    for name, spec in raw.items():
        try:
            var = Variable(name=name, **spec)
        except TypeError as e:
            raise CatalogError(f"variable {name!r}: {e}") from e
        if var.kind not in KINDS:
            raise CatalogError(f"variable {name!r}: unknown kind {var.kind!r}")
        if var.group not in GROUPS:
            raise CatalogError(f"variable {name!r}: unknown group {var.group!r} (one of {', '.join(GROUPS)})")
        if var.kind == "extensive" and var.weight is not None:
            raise CatalogError(f"variable {name!r}: extensive variables take no weight")
        if var.kind != "extensive" and var.weight is None:
            raise CatalogError(f"variable {name!r}: {var.kind} variables need a weight")
        variables[name] = var

    # Weights must be "area" or an extensive variable.
    for var in variables.values():
        if var.weight not in (None, "area"):
            w = variables.get(var.weight)
            if w is None or w.kind != "extensive":
                raise CatalogError(
                    f"variable {var.name!r}: weight {var.weight!r} is not an extensive variable"
                )
    return variables


def load_sources(
    path: Path = CATALOG_DIR / "sources.toml",
    variables: dict[str, Variable] | None = None,
) -> dict[str, Source]:
    raw = tomllib.loads(path.read_text(encoding="utf-8"))
    sources: dict[str, Source] = {}
    for sid, spec in raw.items():
        spec = dict(spec)
        spec["provides"] = tuple(spec.get("provides", ()))
        spec["datasets"] = tuple(spec.get("datasets", ()))
        try:
            src = Source(id=sid, **spec)
        except TypeError as e:
            raise CatalogError(f"source {sid!r}: {e}") from e
        if src.access not in ACCESS:
            raise CatalogError(f"source {sid!r}: unknown access {src.access!r}")
        if variables is not None:
            unknown = [v for v in src.provides if v not in variables]
            if unknown:
                raise CatalogError(f"source {sid!r} provides unregistered variables: {unknown}")
        sources[sid] = src
    return sources
