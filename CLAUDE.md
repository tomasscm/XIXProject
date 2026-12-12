# XIX: notes for Claude

## Working style
- The user is learning Rust. Claude writes the code, then explains the Rust idioms it used. Add new concepts to `docs/rust-notes.md`, with links to the code.
- The user welcomes pushback on design ideas. Say so when an idea has a cost, and suggest alternatives.
- Keep `docs/DESIGN.md` in step with the code. Park new ideas in `docs/BACKLOG.md` instead of growing the current phase.

## Architecture rules
- `xix-core` does no file I/O and has no UI dependencies. All file reading and writing goes in `xix-data`.
- Per-cell data lives in `Vec`s indexed by `CellIdx`; adjacency and polygons use flat CSR arrays.
- Content (goods, techniques, techs, institutions) is data-driven TOML under `content/`, never hard-coded.
- The simulation must be deterministic: seeded RNG per (seed, day, entity), and results must not depend on thread count.

## Commands
- Cargo may not be on PATH in this app's shell. Prefix commands with `export PATH="$HOME/.cargo/bin:$PATH"` (Bash) or `$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"` (PowerShell).
- Rust checks: `cargo fmt --all`, `cargo clippy --workspace --all-targets`, `cargo test --workspace`.
- Python ETL (needs uv): `cd etl; uv run xixetl check`, `uv run pytest`.

## Data rules
- NHGIS, IPUMS and ICPSR need the user's own accounts, so the user downloads those extracts into `data/raw/<source_id>/`.
- Ask before downloading anything else.
- Never commit `data/raw`, `data/interim` or `data/processed`.
