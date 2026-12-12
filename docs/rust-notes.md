# Rust learning log

Notes on the Rust ideas used in this project, in the order they show up. Each
entry points to real code in the repo so you can read the idea in context.

## Phase 0: foundations

### Workspaces and crates
A **crate** is Rust's unit of compilation: a library (`lib.rs`) or a program
(`main.rs`). A **workspace** groups several crates that share one `Cargo.lock`
and one `target/` folder. Ours has four crates:

| Crate | Kind | Role |
|---|---|---|
| `xix-core` | library | The simulation. No files, no UI, so it stays easy to test. |
| `xix-data` | library | Reads and writes files (TOML, GeoJSON, later Parquet). |
| `xix-cli` | binary `xix` | Headless runs from the terminal. |
| `xix-app` | binary | The egui desktop viewer. |

- The root [Cargo.toml](../Cargo.toml) lists the members and shared settings. Each crate's own `Cargo.toml` says `version.workspace = true` to inherit them.
- `[profile.dev.package."*"] opt-level = 2` optimizes *dependencies* even in debug builds. egui and h3o run fast while our own code still compiles quickly and stays debuggable.

Useful commands:
- `cargo build -p xix-app` builds one crate.
- `cargo test --workspace` runs every test.
- `cargo run -p xix-cli -- grid` runs a binary; arguments go after `--`.
- `cargo clippy --workspace` runs the linter and suggests more idiomatic code.

### Modules and re-exports
- `pub mod grid;` in [lib.rs](../crates/xix-core/src/lib.rs) means "the module `grid` lives in `grid.rs`". `pub` makes it visible outside the crate.
- `pub use grid::{CellIdx, Grid};` re-exports names, so users write `xix_core::Grid` instead of `xix_core::grid::Grid`.
- `pub use h3o;` re-exports a whole dependency. The other crates then use *our* copy of h3o, so its types always match ours.

### Newtypes
[`CellIdx(pub u32)`](../crates/xix-core/src/grid.rs) wraps a `u32`. It has no runtime cost, but the compiler now refuses to mix a cell index with any other integer.

The `#[derive(...)]` line asks the compiler to write the standard impls for us:
- `Copy`: the value is copied instead of moved;
- `Eq` and `Hash`: it can be a `HashMap` key;
- `Ord`: it can be sorted.

### Ownership and borrowing, first contact
- `fn neighbors(&self, idx: CellIdx) -> &[CellIdx]` returns a *borrowed slice*: a view into the grid's own memory, with no copy. The compiler guarantees the slice can't outlive the grid.
- `fn indices(&self) -> impl Iterator<Item = CellIdx> + use<>` returns "some iterator type" without naming it. The `use<>` says the iterator does **not** borrow `self`: it only counts `0..n`. So you can mutate the grid while iterating. Without `use<>`, edition 2024 assumes the iterator borrows `self`.

### Errors: `Result`, `?`, thiserror and anyhow
- Functions that can fail return `Result<T, E>`. The `?` operator returns early on an error and otherwise unwraps the value.
- **Libraries** define precise error enums: [`GridError`](../crates/xix-core/src/grid.rs), with `thiserror` writing the `Display` impl. Callers can `match` on what went wrong.
- **Applications** use `anyhow::Result` and add context as errors bubble up: `.with_context(|| format!("reading scenario {}", path.display()))` in [scenario.rs](../crates/xix-data/src/scenario.rs). The final message reads like a stack of reasons.
- `#[from]` on a variant lets `?` convert an `h3o` error into our `GridError` automatically.

### Enums and `match`
- [`Layer`](../crates/xix-app/src/layers.rs) is a plain enum. `match` must handle every variant, so adding a layer later produces compile errors at every place that needs updating. That is a feature, not a nuisance.
- [outline.rs](../crates/xix-data/src/outline.rs) uses an **internally tagged serde enum** (`#[serde(tag = "type")]`). Serde reads the GeoJSON `"type"` field and builds the matching variant, so parsing and validation happen in one step.

### Iterators and `collect`
- Chains like `.iter().map(...).filter(...).collect()` replace most loops.
- `collect::<Result<Vec<_>>>()` turns an iterator of `Result`s into one `Result`. It stops at the first error ([outline.rs](../crates/xix-data/src/outline.rs), `to_line_string`).

### Data-oriented layout
- Per-cell data lives in `Vec`s indexed by `CellIdx`, not in one object per cell.
- Adjacency uses **compressed sparse rows** (CSR): one flat `neighbor_list` plus an `offsets` array. The map's projected polygons use the same trick ([map_view.rs](../crates/xix-app/src/map_view.rs)).
- The result is a few large allocations instead of thousands of small ones, which is faster and friendlier to the CPU cache. This matters once the simulation runs every day for 50 years.

### Closures and disjoint borrows
In [main.rs](../crates/xix-app/src/main.rs) `map_panel`, `self.map.show(...)` borrows `self.map` mutably, while the color closure reads `self.layer_data`. This compiles because they are *different fields*: the borrow checker tracks fields separately. Calling a `&self` method inside the closure would fail, because it would borrow all of `self`.

`fill: impl Fn(CellIdx) -> Color32` means "any closure that maps a cell to a color". The compiler generates a specialized version of `show` for each closure, so there is no runtime cost.

### Traits, first contact
`impl eframe::App for XixApp` fills in the one required method (`ui`) of eframe's `App` trait. eframe then calls it every frame. Traits are Rust's interfaces, and we will write our own soon (`Producer`, `ParticleState`).

### Matching on `Result` and `as_deref`
[main.rs](../crates/xix-app/src/main.rs) picks the graphics backend from an environment variable:
`match std::env::var("XIX_RENDERER").as_deref() { Ok("wgpu") => ..., _ => ... }`.
- `env::var` returns `Result<String, VarError>`.
- `.as_deref()` turns it into `Result<&str, &VarError>`, so the `match` can compare against a string literal.
- `_` catches everything else: the variable missing, set to another value, or invalid.

### Tests
- `#[cfg(test)] mod tests { ... }` at the bottom of a file is compiled only by `cargo test`. Tests sit next to the code they check and can reach private items.
- `env!("CARGO_MANIFEST_DIR")` is the crate's folder at compile time. The scenario tests use it to find repository files wherever the tests run from.
