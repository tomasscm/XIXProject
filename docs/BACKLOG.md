# Backlog

Ideas parked so the core keeps moving. Each one says where it would plug in.

## Map and data
- **Adaptive H3 refinement:** finer cells for cities and battlefields, using H3's parent/child hierarchy. Needs neighbor handling across resolutions (`grid.rs`).
- **Grid tiling speed in debug builds:** `Grid::from_polygons` takes about 3 s for the US in a debug build, but 15 ms in release. h3o's generic tiler is compiled at our crate's debug opt-level. If it gets annoying, set `opt-level = 1` for `xix-core` in the dev profile.
- **Procedural maps:** a generated world with real-calibrated parameters, for "what if" geographies.
- **Climate history:** adjust the modern climatology toward the cooler mid-19th century (end of the Little Ice Age).
- **Native nations:** population estimates, land tenure and treaty/cession mechanics as first-class data and institutions.

## Model
- **Kernel performance:** staggered systems scan every entity to find today's bin (wages and consumption cost ~0.6 ms a day each at 4,400 cells). If that grows, keep a per-bin index in `ParticleSet`, and add rayon with compute-then-apply passes (planned for Phase 4).
- **Merge planning:** `plan_merges` measures distances on the pre-merge states and is O(k²) per crowded key. Fine for k ≤ ~10 particles per cell; revisit if keys get crowded.
- **Real money creation:** the toy economy has fixed specie, so a growing population means deflation. Phase 3 brings banks (notes, deposits, loans) through `Ledger::exchange`.
- **Military (Phase 9):** units drawn from household members; supply lines on the transport graph; battles; occupation.
- **Other countries:** Britain, Germany, Brazil, Japan, Russia via new adapters plus HISCO and Geneva crosswalks; unitary and confederal government presets.
- **Earlier start dates:** 1790 or 1820 scenarios with thinner data.
- **Game layer:** play as an interest group or a state.

## Tooling
- **Window size vs screen:** with the glow renderer, a default window taller than the screen's work area (860 points at 125% scaling on a 1080p display) left a blank strip at the bottom; the default is now 1240×760. A sturdier fix: size the first window from the monitor size.
- **Map color scales:** skewed layers (households per cell) need a log or quantile scale option, and a diverging scale for signed values.
- **Chart downsampling:** charts rebuild all points every frame (18,000 per series for a 50-year run). Downsample or cache if the UI slows.
- **wgpu crashes on window close (diagnosed):** with eframe's wgpu backend, `xix-app` segfaults (exit 139) every time its window closes on this machine. The OpenGL backend (`glow`) exits cleanly, so the app now defaults to glow; `XIX_RENDERER=wgpu` still selects wgpu. Likely a GPU driver/wgpu teardown bug. Retry after eframe or driver updates. If glow keeps working, drop eframe's `wgpu` feature to cut build times.
- **egui node-graph crate** for the institutions view: compare `egui_graphs` and `egui_snarl` when Phase 5 starts.
- **Snapshot tests of the UI** (egui_kittest) once the UI stabilizes.
