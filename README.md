# XIX

A hex-map economic and geographic simulation of 19th-century industrialization.

It combines households and firms as boundedly rational agents, money and real resources, institutions that can be changed through politics, health, technology and geography. The first scenario is the United States, 1850 → 1900.

- Design: [docs/DESIGN.md](docs/DESIGN.md)
- Data sources and pipeline: [docs/DATA.md](docs/DATA.md)
- Rust learning log: [docs/rust-notes.md](docs/rust-notes.md)
- Parked ideas: [docs/BACKLOG.md](docs/BACKLOG.md)

## Run

To open the map viewer (add `-- --play` to start the simulation right away):

```powershell
cargo run -p xix-app --release
```

To run the simulation without the UI for 10 years and write CSV results:

```powershell
cargo run -p xix-cli --release -- run --years 10 --out runs/demo
```

To print grid statistics for a scenario:

```powershell
cargo run -p xix-cli -- grid
```

To run all tests:

```powershell
cargo test --workspace
```

The Python data pipeline lives in `etl/` (see [docs/DATA.md](docs/DATA.md)).

## Layout

| Path | What |
|---|---|
| `crates/xix-core` | Simulation library (no I/O, no UI) |
| `crates/xix-data` | Scenario, content and data file loading |
| `crates/xix-cli` | `xix` command-line tool |
| `crates/xix-app` | egui desktop viewer |
| `scenarios/` | Scenario definitions (TOML) |
| `content/` | Goods, techniques, techs, institutions (from Phase 3) |
| `data/catalog/` | Variable registry and source catalog |
| `etl/` | Python data pipeline |
