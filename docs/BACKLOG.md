# Backlog

Ideas parked so the core keeps moving. Each one says where it would plug in.

## Map and data
- **Adaptive H3 refinement:** finer cells for cities and battlefields, using H3's parent/child hierarchy. Needs neighbor handling across resolutions (`grid.rs`).
- **Grid tiling speed in debug builds:** `Grid::from_polygons` takes about 3 s for the US in a debug build, but 15 ms in release. h3o's generic tiler is compiled at our crate's debug opt-level. If it gets annoying, set `opt-level = 1` for `xix-core` in the dev profile.
- **Procedural maps:** a generated world with real-calibrated parameters, for "what if" geographies.
- **Climate history:** adjust the modern climatology toward the cooler mid-19th century (end of the Little Ice Age).
- **Native nations:** population estimates, land tenure and treaty/cession mechanics as first-class data and institutions.
- **Dasymetric allocation:** spread county counts within the county by settlement suitability (soils, slope, rivers, 1850 places and post offices) instead of evenly by area. Frontier counties are the size of states, so even spreading paints Oregon and Texas as uniformly settled. Plugs into `allocate.py` as a weight on each piece.
- **San Francisco and the lost California returns:** the 1852 California state census covers San Francisco, Contra Costa and Santa Clara. A second adapter at a lower priority than NHGIS would fill those three counties, marked *imputed* (wrong year).
- **More of the 1850 extract:** `1850_cAg` crop quantities (wheat, corn, cotton, tobacco… for Phase 4 agriculture), `1850_sPAX` wages, banks and occupations, and the `1850_1959_cFV` and nominal time series as validation targets for later years.
- **Settlement-level jurisdictions for small states:** DC, Rhode Island and New Jersey are a few cells wide, so assigning whole cells to states distorts their totals. Phase 4 settlements (and Phase 5 jurisdictions over settlements) fix this properly.
- **pandas PerformanceWarning in the build:** the adapter adds many columns one by one to a frame; build them in one `pd.concat` to silence it and save a little time.

## Model
- **Kernel performance:** staggered systems scan every entity to find today's bin (wages and consumption cost ~0.6 ms a day each at 4,400 cells). If that grows, keep a per-bin index in `ParticleSet`, and add rayon with compute-then-apply passes (planned for Phase 4).
- **Merge planning:** `plan_merges` measures distances on the pre-merge states and is O(k²) per crowded key. Fine for k ≤ ~10 particles per cell; revisit if keys get crowded.
- **Real money creation:** the toy economy has fixed specie, so a growing population means deflation. Phase 3 brings banks (notes, deposits, loans) through `Ledger::exchange`.
- **Military (Phase 9):** units drawn from household members; supply lines on the transport graph; battles; occupation.
- **Other countries:** Britain, Germany, Brazil, Japan, Russia via new adapters plus HISCO and Geneva crosswalks; unitary and confederal government presets.
- **Earlier start dates:** 1790 or 1820 scenarios with thinner data.
- **Game layer:** play as an interest group or a state.

## Tooling
- **Window size vs screen:** with the glow renderer, a default window taller than the screen's work area (860 points at 125% scaling on a 1080p display) left a blank strip at the bottom; the default is now 1280×760. A sturdier fix: size the first window from the monitor size.
- **Map color scales:** census densities use a log scale (from the 2nd percentile up). Still missing: a quantile option, a user toggle between scales, and a diverging scale for signed values (e.g. a run's change against the 1860 census).
- **State borders at high zoom:** borders follow cell edges (an assignment, not the real line). Drawing the actual 1850 state boundaries would need the boundary file in the processed folder.
- **Chart downsampling:** charts rebuild all points every frame (18,000 per series for a 50-year run). Downsample or cache if the UI slows.
- **wgpu crashes on window close (diagnosed):** with eframe's wgpu backend, `xix-app` segfaults (exit 139) every time its window closes on this machine. The OpenGL backend (`glow`) exits cleanly, so the app now defaults to glow; `XIX_RENDERER=wgpu` still selects wgpu. Likely a GPU driver/wgpu teardown bug. Retry after eframe or driver updates. If glow keeps working, drop eframe's `wgpu` feature to cut build times.
- **egui node-graph crate** for the institutions view: compare `egui_graphs` and `egui_snarl` when Phase 5 starts.
- **Snapshot tests of the UI** (egui_kittest) once the UI stabilizes.
