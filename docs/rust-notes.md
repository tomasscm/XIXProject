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

## Phase 2: the simulation kernel

### Generics, trait bounds and associated types
- `ParticleSet<T>` ([particles.rs](../crates/xix-core/src/particles.rs)) works for any per-unit state `T`. The `impl<T: ParticleState> ParticleSet<T>` block says its methods need `T` to implement our `ParticleState` trait.
- `trait ParticleState: Clone` makes `Clone` a **supertrait**: every `ParticleState` must also be `Clone`.
- `type Key: Ord + Clone;` inside the trait is an **associated type**: each implementation picks its key (the demo uses `CellIdx`). `Model::Event` ([sim.rs](../crates/xix-core/src/sim.rs)) works the same way, so `Kernel<M::Event>` holds exactly the model's own event type.
- `impl<E> Default for EventQueue<E>` is written by hand ([events.rs](../crates/xix-core/src/events.rs)) because `#[derive(Default)]` would also demand `E: Default`.

### Function pointers and closures as arguments
- A system is a `fn(&mut Kernel<..>, &mut M, Bin) -> Result<..>` ([sim.rs](../crates/xix-core/src/sim.rs), `SystemFn`): a plain function pointer, stored in a `Vec`. That is enough while systems keep their state in the model; trait objects (`Box<dyn System>`) can come later.
- `plan_merges(max, distance: F) where F: Fn(&Particle<T>, &Particle<T>) -> f64` takes any closure. In [demo.rs](../crates/xix-core/src/demo.rs) `demography`, the closure reads the ledger to compare money per household. Particles don't know about the ledger, but the caller's closure does.

### Exact money and operator overloading
- `Money(i64)` counts mills ([money.rs](../crates/xix-core/src/money.rs)). Implementing `Add`, `Sub`, `Neg`, `AddAssign` and `Sum` lets us write `a + b`, `total -= x` and `.sum()`.
- Integer sums are exact, so "every row sums to zero" can be checked with `==` rather than "close enough".

### Determinism: `BTreeMap` vs `HashMap`
- A `HashMap` iterates in a random order that changes between runs. Use one only for lookups (the particle index, the ledger's owner map).
- A `BTreeMap` keeps keys sorted. The ledger's positions are keyed by `(holder, instrument, issuer)`, so `held.range(start..).take_while(..)` jumps straight to one holder's positions, and iterating everything always goes in the same order.

### Collect, then mutate
You cannot change a map while iterating over it: the iterator borrows the map. `Ledger::merge` first collects the positions into a `Vec` (`let held: Vec<_> = self.holdings(absorbed).collect();`), the borrow ends, and then the loop mutates the map.

### Destructuring for disjoint borrows
`let Demo { params, producers, households, .. } = m;` in [demo.rs](../crates/xix-core/src/demo.rs) `wages` turns one `&mut Demo` into separate `&mut` references to each field. We can then mutate `producers` while reading `households`, which a method call on `m` would not allow.

### `const fn`, `macro_rules!` and `cfg!`
- `Stream::named("demo.spending")` is a `const fn` ([rng.rs](../crates/xix-core/src/rng.rs)): in a `const` item, the hash is computed at compile time. Const functions may use `while` loops but not iterators yet.
- `labelled_enum!` ([ledger.rs](../crates/xix-core/src/ledger.rs)) is a declarative macro. It writes each enum together with its `ALL` list, `COUNT`, `index()` and `label()`, so adding a variant cannot leave those out of sync.
- `cfg!(debug_assertions)` is `true` in debug builds. `Sim::new` uses it to check the ledger daily in debug builds and every 30 days in release builds.

### More error handling
- `#[error(transparent)] Ledger(#[from] LedgerError)` in `SimError` lets `?` turn a ledger error into a simulation error automatically.
- `SimError::During { source: Box<SimError>, .. }` wraps an error with context (which system, which day). The `Box` is needed because a type cannot contain itself directly: its size would be infinite.
- `let Some(x) = ... else { return ... };` ("let-else") and `if let A = a && let B = b { .. }` (let-chains, Rust 2024) keep the happy path unindented ([ledger.rs](../crates/xix-core/src/ledger.rs) `check`, [main.rs](../crates/xix-app/src/main.rs) `apply`).

### serde helpers
- `#[serde(try_from = "String", into = "String")]` on `Date` ([calendar.rs](../crates/xix-core/src/calendar.rs)) makes serde read a date via `TryFrom<String>`. A bad date in a scenario file is then rejected at load time with a clear message.
- `#[serde(default)]` on `DemoParams` fills any field the `[demo]` table leaves out from `impl Default`.

### Threads, channels, `Send` and `Drop`
- [sim_thread.rs](../crates/xix-app/src/sim_thread.rs) moves the `Sim` into a thread with a `move` closure. Only that thread owns it, so no locks are needed.
- Two `mpsc` channels carry commands one way and updates the other.
- `where M: Model + Send + 'static` states what crossing threads needs. `Send`: the value may be moved to another thread. `'static`: it holds no borrowed data that could disappear first.
- `impl Drop for SimHandle` runs when the window closes: it sends `Shutdown` and `join`s the thread, so the simulation never outlives the app.
- `std::mem::replace(&mut self.flows, fresh)` ([ledger.rs](../crates/xix-core/src/ledger.rs) `close_day`) takes a value out of a `&mut` field by putting a new one in its place.

### Property-based tests
[ledger.rs](../crates/xix-core/src/ledger.rs) `props` uses **proptest**. Instead of hand-picked cases, it generates hundreds of random sequences of operations and checks that invariants hold after every step. When a sequence fails, proptest shrinks it to a minimal failing example.
