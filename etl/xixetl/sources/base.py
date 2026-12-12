"""The interface every source adapter implements."""

from __future__ import annotations

from abc import ABC, abstractmethod
from pathlib import Path

import pyarrow as pa

from .. import DATA_DIR


class SourceAdapter(ABC):
    """Turns one source's raw files into the canonical long table.

    Subclasses set ``source_id`` to their key in ``sources.toml`` and implement
    :meth:`to_canonical`. Raw files live in ``data/raw/<source_id>/``.
    """

    source_id: str

    @property
    def raw_dir(self) -> Path:
        return DATA_DIR / "raw" / self.source_id

    def check_raw_files(self) -> list[str]:
        """Names of expected raw files that are missing (empty when ready)."""
        return []

    @abstractmethod
    def to_canonical(self, cells: pa.Table, year: int) -> pa.Table:
        """Allocates the source's values onto ``cells`` for ``year``.

        ``cells`` is the scenario's cell table (see ``xixetl.grid``). The result
        must follow ``xixetl.canonical.SCHEMA``.
        """
