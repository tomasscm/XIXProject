"""XIX data pipeline.

Each historical or geographic source has an adapter (``xixetl.sources``) that
turns its raw files into the *canonical long table* (``xixetl.canonical``):
one row per (cell, year, variable) with the source and a quality flag. A merge
step then picks values per variable by priority and writes the processed
tables the Rust simulation loads.
"""

from pathlib import Path

#: Repository root (the folder that contains ``etl/``).
REPO_ROOT = Path(__file__).resolve().parents[2]
DATA_DIR = REPO_ROOT / "data"
CATALOG_DIR = DATA_DIR / "catalog"
