# XIX: design

Living design document for the simulation. It started as the project plan
(December 2026) and is kept in step with the code: when a model choice changes,
change it here in the same commit.

**Goal:** a personal simulation for exploring industrialization: how it changes
people, and how people, institutions, health, knowledge and geography shape it.
First calibrated scenario: the United States, 1850 → 1900.

**Stack:** Rust workspace (`xix-core`, `xix-data`, `xix-cli`, `xix-app` with
egui/eframe), Python ETL in `etl/` producing a canonical, language-neutral data
format. See `DATA.md` for sources and `rust-notes.md` for the Rust learning log.

## Modeling foundations
- **Agent-based stock-flow-consistent (AB-SFC), not DSGE.** Heterogeneous agents follow heuristics, and double-entry accounting ties every money flow to a real flow.
- **Weighted particles.** Each hex and settlement holds a few representative households and producers, each standing for N identical units. Particles merge and split to keep distributions at a bounded count.
- **Scope management** (the main pushback):
  - The feature list is large, so each subsystem gets a crude **v1 that runs end to end** before getting deeper.
  - `docs/BACKLOG.md` parks ideas so the core keeps moving.
  - The kernel stays generic (data-driven goods, techs, institutions, government levels), so depth can be added without rewrites.
- **Literature anchors:**

  | Area | Sources |
  |---|---|
  | Macro core | Caiani et al. 2016 (AB-SFC); Dosi et al. K+S (vintages, innovation) |
  | Technology adoption | Allen / Habakkuk (directed adoption) |
  | Households and gender | de Vries (industrious revolution); Becker / Reid (household production); Goldin & Sokoloff, Goldin (gender) |
  | Demography and health | Easterlin / Yasuba (US fertility and land); Fogel / Komlos / Costa (nutrition, heights, health); Haines (urban mortality) |
  | Informality | de Soto (dead capital) |
  | Consumption | Veblen / Duesenberry / Frank (status consumption) |
  | Information and markets | Jensen 2007, Steinwender 2018, Garbade & Silber (information and markets); Cronon (grading makes commodities) |
  | Trade | Hidalgo & Hausmann (complexity); the Francis tariff–cotton–federal revenue link |
  | Knowledge | Nelson & Sampat, Mokyr (social technologies, useful knowledge) |
  | Institutions and politics | Ostrom IAD and Institutional Grammar 2.0, MAIA (Ghorbani); Tsebelis, Krehbiel; Acemoglu & Robinson; Tiebout; Donaldson & Hornbeck |
- **Infrastructure crates:**
  - map and UI: `h3o`, `eframe`/`egui`/`egui_plot`, plus an egui node-graph crate (confirmed at implementation);
  - core: `chrono`, `rayon`, `rand`/`rand_pcg`/`rand_distr`, `petgraph`, `serde`/`toml`;
  - data and tooling: `polars` (data crate only), `thiserror`/`anyhow`, `tracing`, `proptest`, `criterion`.
- **No ECS:** plain data-oriented structs.

## Architecture
```
XIXProject/
  Cargo.toml                       # [workspace]
  crates/
    xix-core/   # headless sim library (no UI, no file I/O beyond serde types)
      calendar.rs   # Date, Cadence (daily/every/monthly/yearly/staggered), staggered bins
      events.rs     # date-keyed event queue
      rng.rs        # deterministic RNG streams per (seed, stream, day, entity)
      ids.rs        # stable EntityIds
      money.rs      # Money: exact integer mills
      sim.rs        # Kernel, Model trait, system schedule, daily step
      recorder.rs   # daily time series of indicators
      demo.rs       # Phase 2 toy economy (temporary; replaced in Phase 3)
      grid.rs       # CellIdx <-> h3o CellIndex, neighbors
      base.rs       # base data: per-cell values with provenance, regions, aggregation
      projection.rs # map projections (Albers equal-area) for drawing and picking
      geography.rs  # static geography, depleting stocks, weather/seasons, disease ecology
      settlement.rs # sub-cell settlements (shares of land/pop/producers)
      particles.rs  # ParticleSet<T: ParticleState>: weights, merge/split, stable ids
      ledger.rs     # double-entry balance sheets, flow matrix, revaluations, invariants
      people/       # members, demography, health & nutrition, time budget, class
      households/   # consumption (incl. status), portfolio, formality, household enterprise
      producers/    # Producer trait, organization forms, techniques, capital vintages
      goods.rs      # taxonomy + Geneva crosswalk ids
      markets/      # labor, commodity exchanges, differentiated, local; information frictions
      finance/      # banks, money regimes, bonds by jurisdiction, equity, informal credit
      trade.rs      # transport flows, goods in transit, rest-of-world sector
      epidemics.rs  # per-cell SEIR for epidemic diseases over transport links
      knowledge/    # DAG of physical + social technologies, diffusion, invention
      institutions/ # jurisdictions, control graph, rule statements, compiled params
      politics/     # action situations, groups, power, veto/pivots, movements, conflict
      stats.rs      # aggregation, mobility, flow of funds, complexity (ECI), dispersion
    xix-data/   # scenario + catalog TOML, processed Parquet -> World; writes run outputs
    xix-cli/    # headless runs and parameter sweeps
    xix-app/    # eframe UI
  content/  scenarios/  etl/  data/  docs/   # DESIGN.md, DATA.md, rust-notes.md, BACKLOG.md
```
**Map:** H3 resolution 4 (about 1,770 km² per cell; 4,265 cells for the contiguous US: land in the 1850 or 1900 counties). `scenarios/us1850_r5.toml` runs the same data at resolution 5 (about 250 km², 29,867 cells) for comparison: everything per cell costs 7× as much, and the 1850 census adds nothing inside a county (see the backlog). Settlements give detail below cell level. Adaptive H3 refinement is possible later (cities, battlefields). The UI uses a US Albers Equal-Area projection with cell meshes cached.

## Time and scheduling
- **One tick = one day.** Systems declare a cadence: daily, every N days, seasonal (crop windows by climate) or yearly on a date. Discrete events (elections, sessions, court terms, bank runs, battles) sit on a date-keyed queue.
- **Two execution modes per system:**
  - **Synchronous:** everything runs on the scheduled day (elections, census snapshots, year-end accounts).
  - **Staggered (the user's idea, adopted):** each entity gets a stable bin from `hash(entity_id) mod period`, and one bin runs per day.

  Staggering smooths frame time and removes artificial synchronization (everyone repricing on the 1st). That makes it the agent-level version of Taylor-style staggered pricing. Rules:
  - staggered periods are fixed day counts (7/30/91/365);
  - bins come from stable ids, so results don't depend on thread count;
  - merge and split assign bins deterministically.
- **Default cadences:**
  - daily: events, transit, hub price discovery, bank liquidity, weather and crops, epidemics, (later) military;
  - staggered 7 days: wages, hiring, retail purchases;
  - staggered 30 days: production booking, local prices, rents and interest, time allocation;
  - staggered 91 days: investment, technique choice, credit, entry and exit;
  - yearly or seasonal: demography, migration, schooling, knowledge diffusion, infrastructure, census.

  Cadences are scenario-configurable.
- **Determinism and invariants:**
  - cross-cell steps use compute-then-apply passes;
  - RNG is seeded per (seed, day, entity);
  - debug builds check stock-flow and material invariants daily.

### The kernel as built (Phase 2)
- **Kernel and model.** `Kernel<E>` ([sim.rs](../crates/xix-core/src/sim.rs)) holds what every model shares: date, `RngStreams`, `IdGen`, `Ledger`, `EventQueue<E>` and the shared `Arc<Grid>`. A model implements `Model`: it has an `Event` type, handles events (`on_event`), reports daily indicators (`observe`) and per-cell map layers (`cell_layers`). Systems are plain functions `fn(&mut Kernel, &mut M, Bin) -> Result<(), SimError>`, registered with a name and a `Cadence`.
- **One day** (`Sim::step`):
  1. events due today, in scheduling order (an event may schedule more for the same day);
  2. systems whose cadence fires, in registration order; staggered systems get the `Bin` of entities that run today;
  3. the ledger closes the day (invariant check every `check_every` days and on 31 December; every day in debug builds);
  4. the model's indicators and the day's gross flows are recorded, and flows are added into a yearly matrix;
  5. the date advances.

  An event a system schedules for today runs the next morning.
- **Staggered bins:** `bin_of(id, period) = mix64(id ^ salt) % period`; the day's bin is `day_number % period`, with day numbers counted from year 1, so the phase does not depend on the start date. Each entity runs exactly once per period (tested). A particle that survives a merge keeps its id, and so its bin.
- **RNG streams:** a `Pcg32` seeded by SplitMix64-mixing (scenario seed, stream name hash, day, entity id). `Stream::named` hashes at compile time. Draws do not depend on processing order or thread count.
- **Money** is an `i64` count of mills (1/1000 dollar). Behaviour uses `f64`; amounts are rounded to mills before they reach the ledger, so the identities hold exactly.
- **Ledger** ([ledger.rs](../crates/xix-core/src/ledger.rs)):
  - Positions are keyed by (holder, instrument, issuer), each an asset of the holder and a liability of the issuer. Specie has no issuer (outside money). No position is negative.
  - Sectors: households, producers, banks, one per government jurisdiction, central bank, rest of world. Flows: consumption, investment, government purchases, exports, imports, wages, rent, interest, dividends, taxes, transfers.
  - Changes only through `pay` (moves a claim and records a flow), `exchange` (equal-value claims swap, no flow: loans, repayments, bond purchases), `endow` (outside money appears: opening balances, mining) and `merge`/`split` (particle bookkeeping, same sector). Paying with your own IOU creates it; receiving a claim on yourself extinguishes it.
  - `check` recounts everything. Flow rows must sum to zero. Each sector's net financial assets must equal opening + net flows + outside money received. The running totals and the issuer index must match the recount.
  - A property test applies random sequences of payments, loans, repayments, merges and splits. After each it asserts that the check passes, total specie is unchanged, and a failed operation changed nothing.
- **Particles** ([particles.rs](../crates/xix-core/src/particles.rs)): `ParticleSet<T: ParticleState>` stores (id, weight, per-unit state). Merges are allowed only between equal `merge_key`s; the heavier particle survives; states combine by weighted average. A split clones the state. `plan_merges(max_per_key, distance)` greedily picks the closest pairs in each crowded key. Merge and split return records the caller mirrors in the ledger.
- **Recorder:** one row per day, columns fixed by the first observation. `xix run --out DIR` writes `timeseries.csv` and `flows_yearly.csv` (via `xix-data`).
- **UI:** the simulation runs on its own thread, which owns the `Sim`. The UI sends commands (play, pause, step, speed) over a channel and receives updates (date, new recorder rows, map layers) over another, at most ~30 a second.
- **Toy economy** ([demo.rs](../crates/xix-core/src/demo.rs)): stands in until Phase 3.
  - Synthetic population, one producer per cell, specie only.
  - Wages are staggered over 7 days, consumption over 30 days with a 20% share spent in neighbouring cells, government spending on the 1st of the month, a tax on 31 December, demography on 1 January (growth, splits, merges), and elections every four years that shift the tax rate.
  - Total specie is conserved while the population grows, so wages deflate. That is expected: there is no money creation until banks arrive.
- **Measured** (release build, US grid, 4,388 cells, 4,400–8,700 household particles): a 50-year run takes 24 s, about 124 simulated years per minute, against a target of 5.

## People and households
- **The household is the consumption, labor-supply and portfolio unit.** Each particle carries:
  - location (cell and settlement);
  - nativity;
  - a compact **member roster**: groups by sex × age bin × education × legal status × occupation, each with **health state** and a **time budget**.
- **Health and nutrition:**
  - Each member group has net nutrition (calories against workload and disease drain), morbidity and a cohort height index.
  - Endemic hazards come from geography and settlement: malaria ecology (climate, wetlands), crowding and TB, water/sanitation and typhoid, plus age-specific hazards with infant mortality central.
  - Epidemic diseases (cholera, yellow fever, smallpox) run as **per-cell SEIR on daily ticks**, spreading along transport flows, so geography and connectivity shape epidemiology.
  - Effects: mortality, lost work days, productivity, fertility, child schooling.
  - Interventions: vaccination (tech), water works (local government capital), quarantine (rule), boards of health (social tech).
  - Fertility responds to child mortality, women's wages, returns to schooling and **land availability** (Easterlin/Yasuba), so a demographic transition can emerge.
  - Validation targets: the "antebellum puzzle" (falling heights while income grew) and the urban mortality penalty.
- **Time budget:** market work, enterprise work, **domestic production** (cooking, laundry, sewing, childcare, fuel and water hauling), schooling, sickness, leisure.
  - Domestic labor requirements depend on household composition, **domestic technology** (cookstove, sewing machine, kerosene, piped water) and **market substitutes** (ready-made clothes, bakery bread, canned food).
  - Your "shift from subsistence to wage labor" factor is an **emergent index** (subsistence share, market-time share: de Vries's industrious revolution) driven by these, plus one calibrated taste parameter. It is not hard-coded (a pushback), so the shift can be explained rather than assumed.
- **Household enterprise (consistent with your suggestion):**
  - The household *owns* at most one household enterprise and *provides family labor* to it at an imputed shadow wage.
  - It is a component of the household particle, so the two merge and split together and stay consistent, and it implements the same `Producer` trait as standalone firms, so markets treat both alike.
  - Liability is unlimited and the balance sheet is consolidated with the owner's.
  - When it outgrows family labor, or its owners incorporate, it **spins off** as a standalone producer owned through equity. That event *is* the cottage→firm transition.
- **Dynamic class:** `classify(&Household)` uses assets, employment relation (employer, self-employed, employee, unfree), occupation and education, with HISCLASS-style labels. Class changes over time, and the model reports mobility tables. Particles merge only within compatible discrete keys and nearby wealth.
- **Gender:**
  - Model: sex-specific time allocation, occupations, wages, education and health.
  - Related institutions: coverture vs. married women's property acts, inheritance, suffrage, protective labor laws.
- **Portfolio (savings → investment):** hoarding, deposits, bonds by issuing jurisdiction, direct stakes and insider lending, shares (where law allows), land, informal loans. A flow-of-funds Sankey in the UI shows household savings → intermediaries → producers and governments.
- **Formal vs. informal (de Soto):**
  - Assets (land, dwellings, enterprises) carry a **formality status**.
  - Formal assets can serve as bank collateral, be enforced in court and sell at full value.
  - Informal ones get only informal credit (store credit, crop liens, kin) at higher rates, sell at a discount and risk expropriation.
  - Unregistered enterprises avoid taxes and regulation but cannot incorporate or scale.
  - Formalization costs come from institutions and capacity: survey coverage (the Public Land Survey System), land offices, fees, distance, corruption. Squatting and preemption follow.
  - Output: a **"dead capital"** stock.
- **Status consumption (Veblen):**
  - Goods have a *visibility* attribute. Utility includes visible consumption relative to a reference group (same settlement × class).
  - For luxury varieties, price can signal status, so a Veblen effect is possible.
  - This affects saving rates; sumptuary laws are possible rules.
- **Enslaved people** are modeled as people (with demography, health and welfare) and also as owners' assets in period accounting.

## Producers, capital, goods, markets
- **Organization spectrum:** household enterprise → artisan shop → putting-out network (a merchant contracts many household enterprises) → proprietorship or partnership factory → special-charter corporation → general-incorporation limited-liability corporation. Each form differs in liability, equity access, scale limits and labor source (family, hired, unfree), and the formal or informal flag applies.
- **Capital formation and depreciation:**
  - Capital goods are *produced* (machinery, structures, transport equipment, land improvements such as clearing, fencing and drainage). Investment is a purchase plus installation with a **gestation lag**, tracked in work-in-progress accounts (a mill takes 1–2 years; rail lines take longer).
  - Installed capital is tracked as **vintages**: cohorts of capital installed at the same time, carrying the technique and quality of that date, like wine years. New technology is mostly *embodied*: to use power looms you must buy power looms. Older vintages keep running alongside newer ones until scrapped, so a mill can hold 1840 water-frame vintages and 1860 power-loom vintages at once.
  - Depreciation:
    - physical (geometric wear by type, sensitive to use);
    - obsolescence (a vintage is scrapped when its operating cost exceeds output value or a new vintage's full cost);
    - destruction (fire, flood, war).
  - Accounting holds real units by vintage plus book values, with revaluations through the stock-flow revaluation account.
  - Movable capital has second-hand markets at a discount. Immobile structures can become **stranded** when a region declines.
  - Validation: Gallman's US capital stock estimates (1840–1900).
- **Goods taxonomy:**
  - *nature*: commodity (fungible, graded), differentiated (a variety with attributes), service (non-storable) or structure (immobile).
  - *tradability*: tradable (bulk/value gives transport cost; perishability), local, or network-delivered.
  - *durability*, *use* (consumption, intermediate, capital), *visibility*, *gradeable*.
- **Product tree (Geneva-based) and a scenario "cut":**
  - The League of Nations Geneva (1937) list (exact edition to confirm) forms a hierarchy: section → group → item. Services, structures and capital goods are added, since Geneva covers only merchandise.
  - **Any node can be a simulated product.** A scenario picks a **cut** through the tree, and the nodes on the cut are the goods. Depth can vary by branch: the textile chain can be split into raw cotton → yarn → cloth, while "other vegetable products" stays one good.
  - Content (recipes, demand, data) is written at the finest level known. An **aggregation compiler** maps it to the cut: quantities and coefficients are summed or weighted at base-year (1850) prices, and attributes are inherited or overridden.
  - Units: physical (bushels, tons, yards) where a cut node is homogeneous; constant-1850-dollar units for aggregates. Calories and other characteristics per unit are averaged.
  - Trade-off: an aggregated good has one price, so movements inside it are lost (for example, wheat vs. corn diverging by region). Cut deep where the story lives.
  - The tree also supplies the **substitution structure** for input groups in recipes and for the lower levels of demand. Above the group level, Geneva sorts by origin and material, not by use: wheat and meat sit in different sections but substitute for each other as food. So demand puts a small **needs tree** on top (next section).
- **Differentiated goods:**
  - A variety has attributes: quality, embodied technique/vintage, durability, compatibility standard, status.
  - Buyers choose among the suppliers they know through logit, with search radius, distance and relationships, so varieties are imperfect substitutes.
  - Interchangeable parts and standardization raise substitutability.
- **Markets and information efficiency (Jensen / Steinwender):**
  - Participants act on *believed* prices of other markets. These arrive with delay and noise set by communication technology (horse post, steamboat, rail mail, telegraph, transatlantic cable) and network coverage.
  - Stale information gives price dispersion, misallocation and spoilage of perishables.
  - Regulatory and organizational innovations change market efficiency: grading standards, exchanges and futures, weights and measures, anti-fraud rules.
  - **Commodity status is endogenous:** a good becomes fungible and exchange-traded only once grading exists. That is Cronon's story of Chicago wheat.
  - Metrics: cross-market price dispersion, arbitrage margins, waste.
  - Counterfactual example: "no telegraph".
- **Money and finance:**
  - Ledger sectors: households, producers, banks, every government jurisdiction, an optional central bank, and the rest of the world.
  - Monetary regimes: specie, free-banking notes, national banking, fiat, central bank.
  - Panics are emergent.
- **Rest of world and trade:**
  - At first the rest of the world is an exogenous sector built from historical series: British/European demand for cotton and wheat, manufactured imports, capital inflows, immigration, specie flows.
  - Federal revenue comes from tariffs on imports, which are financed by cotton exports. The **slavery → cotton → customs → federal finance** mechanism (Francis) can then emerge and be checked against the customs share of revenue.
  - Later the exogenous sector is replaced by simulated countries.
- **Economic complexity (Hidalgo & Hausmann)** is an *output lens*, not a separate system. Products require capabilities (knowledge nodes, skills, institutions), so product-space proximity emerges from the knowledge DAG. The model computes ECI and diversification paths per state or region.

## Consumption: how households decide what to buy
Households use bounded-rational **multi-stage budgeting** over a **nested, non-homothetic CES**. Each stage is closed-form and cheap, with no optimizer per household.
1. **Spend vs. save:** a buffer-stock rule (Carroll). Spending = estimated permanent income + a fraction of the gap between wealth and target wealth. Target wealth depends on age, risk and credit access.
2. **Subsistence tier:**
   - First, each member's minimum needs are met at least cost: calories (from the nutrition system), clothing, shelter, and fuel scaled by local winter climate.
   - If cash falls short, the household turns to home production or credit, or goes without, which hits nutrition and health.
   - Engel's law, poverty traps and Giffen behavior (Jensen & Miller 2008) can emerge.
3. **Discretionary tier:**
   - The rest of the budget is split across a **needs tree**: food, clothing, shelter, fuel & light, household goods, transport & communication, health, education, recreation & status.
   - Each need's weight shifts with income through its income elasticity (non-homothetic CES, Comin–Lashkari–Mestieri).
   - As income rises, food's share shrinks and manufactures and services grow. That is the demand side of structural transformation.
4. **Within each need,** CES nests follow the **product tree**, with an elasticity per node: high within cereals, lower between cereals and meat.
5. **Make or buy:** where a good has a home-made substitute (homespun vs. store cloth, home-baked vs. bakery bread), the household compares the market price with the shadow cost of making it (members' time × shadow wage + materials). This ties demand to the time budget and to the cottage→factory shift.
6. **Variety choice** for differentiated goods: logit over known suppliers on price, quality, status, distance and loyalty.
7. **Modifiers:**
   - status weight on visible goods, relative to the reference group (Veblen/Duesenberry);
   - habit persistence (shares move gradually toward targets);
   - decisions use *believed* local prices.
- **Calibration:** Engel curves from the 1874 Massachusetts Bureau of Statistics of Labor budget study and the 1888–1890 Commissioner of Labor cost-of-living survey (Haines microdata).

## Production chains
- **Techniques (activity analysis).** Each technique specifies:
  - **outputs:** a main product plus **joint products** (meatpacking: meat + hides + tallow);
  - **intermediate inputs** at fixed coefficients (Leontief). An input can be a product-tree **group** with substitution inside it, for example "fuel" = wood | coal | charcoal, or "fibre" = cotton | wool;
  - a **value-added nest:** labor by sex × age × skill (substitutability depends on the technique; textile mills employed women and children), plus capital of a required type, land of a given quality, and energy (water-power site, or steam from wood or coal);
  - minimum efficient scale and fixed costs.
- **Putty-clay vintages:**
  - At investment time, the producer picks the technique and factor mix that is cheapest at *expected* local prices among the techniques it knows. That choice is frozen into the new vintage.
  - In the short run, vintages run in **merit order** by unit variable cost, and the worst ones sit idle when demand is slack.
  - This is the link between technology, capital and adoption.
- **Chains emerge rather than being hard-coded.** Producers buy intermediates in markets, so a chain like cotton (South) → yarn and cloth (New England) → clothing (cities) arises from techniques, transport costs and prices. The resulting input-output network (sector × region) is shown as a flow graph.
- **Coordination along chains:**
  - inventories and lead times at each stage;
  - adaptive ordering (expected sales → output → input orders), so shortages and bullwhip effects propagate;
  - **trade credit** between stages, recorded in the ledger;
  - persistent supplier links for differentiated inputs;
  - a **merchant/wholesale sector** that buys, stores, ships and finances goods (cotton factors advancing credit to planters) and resells at a markup;
  - putting-out as a contract between a merchant and household enterprises.
- **Agriculture:** farmers choose their crop and livestock mix by expected profit per acre, given soil and climate suitability. A "safety-first" subsistence floor follows Wright's account of the cotton South. Seasons play out on daily ticks.
- **Calibration:** technique coefficients come from the manufacturing census (materials, capital, labor and output by industry and county) and the Atack–Bateman establishment records. The agricultural census supplies yields and inputs.

## Knowledge: physical and social technologies
- One DAG holds both **physical** technologies (steam engine, power loom, Bessemer, telegraph, sewing machine, vaccination) and **social** technologies (general incorporation, central banking, civil service, boards of health, unions, cooperatives, women's suffrage, antitrust, regulatory commissions, grading standards).
- Ideas **diffuse** like techs, through print, literacy, newspapers, migration, travel and telegraph.
- Physical techs unlock techniques and good varieties. Adoption requires local knowledge, finance, scale and positive NPV at local factor prices. Invention is directed toward profitable targets.
- **Social techs unlock institutional node types and rule templates (your idea).**
  - A **reform movement** forms as an organization node when the idea is known locally, grievance is high and organizational capacity exists (literacy, density, communications).
  - Proposals can only use templates their proposers know, which captures the intellectual history of reform.
- Historical mode unlocks knowledge on real dates; endogenous mode lets it emerge.

## Institutions and government
- **Generic jurisdictions.** A jurisdiction is a territory (cells or settlements) + a level + competences + a budget + offices.
  - Levels are scenario data, not hard-coded. US 1850 is **national → state/territory → local**, with "local government" as a single abstraction, as you suggested.
  - Unitary states delegate competences to local bodies. Confederations give members vetoes and exit.
  - Local governments levy taxes, issue bonds and provide public goods (schools, roads, water, police, land-use rules). Households and producers choose among settlements on that basis (Tiebout), so fragmentation and annexation emerge.
- **Power balance between levels evolves.** Competence allocation is itself a set of constitutional rule statements, changed through action situations (amendments, court rulings, war outcomes). It also drifts with de facto capacity (revenue, bureaucracy, army).
  - A centralization index tracks this (revenue and spending share by level, competence counts).
  - Validation narrative: 19th-century US federal empowerment (Civil War taxes, greenbacks, national banks, the 14th Amendment).
- **Institutional model:**
  1. **STPA-style control graph** (structure and diagram). Nodes are offices and organizations; edges are control actions (legislate, veto, override, impeach, appoint, tax, borrow, charter, preempt, adjudicate) and feedback channels (elections, petitions, lawsuits, prices, unrest).
  2. **Institutional Grammar 2.0** statements as rule content. Attribute, Deontic, aIm, Conditions, Or-else; constitutive statements create offices and jurisdictions.
  3. **Ostrom action situations** for execution, with outcomes resolved by aggregation rules: majorities, veto-player chains, Krehbiel pivots.
  4. **Enforcement and de facto power.** Sanctions apply with a probability set by local enforcement capacity; de facto power can override (squatting, nullification, secession), following Acemoglu–Robinson.
  5. **Compilation.** Rules compile into typed per-jurisdiction parameter structs for the hot path.
- Higher-order effects travel through the ledger and rules. Examples: federal tax on state bank notes → state banks fold; railroad aid bonds → local defaults.

## Politics
- Interest groups are aggregated from derived classes, sex, region and owners.
- Preferences come from bounded-rational payoff estimates plus ideology.
- Power has a de jure part (franchise, representation) and a de facto part (wealth, organization, coercion).
- Reform movements come from the knowledge DAG.
- Conflict and secession are possible.
- Political institutions themselves can be reformed. Elite veto makes reforming an autocracy hard.

## Data pipeline (Python ETL into a canonical format)
- **Canonical format:**
  - spatial key is the H3 id;
  - `variables.toml` registry (name, unit, kind, aggregation rule);
  - `sources.toml` catalog (citation, license, access, coverage, priority);
  - one adapter per source, emitting a long table `cell, settlement?, year, variable, value, source_id, quality`.
- **Processing:**
  - generic allocators: areal interpolation with year-matched boundaries, raster zonal statistics, line and point allocation;
  - crosswalks: OCC1950 → HISCO/HISCLASS, census industries → sectors, and source goods → Geneva product-tree nodes (the scenario cut is applied later, in Rust);
  - a merge step with priorities, interpolation, a disagreement log and provenance shown in the UI.
- **Sources:**
  - Population and households: NHGIS 1850 (county, place, boundaries); IPUMS USA 1850 and the slave samples; Haines ICPSR 2896; agricultural census "home manufactures" (1850/1860).
  - Producers and transport: Atack–Bateman manufacturing samples (to confirm); Atack railroad and canal GIS.
  - Health: census mortality schedules (1850–1880); Union Army health and height records (Costa/Fogel Early Indicators).
  - Capital and public finance: Gallman capital estimates; 1870/1880 census wealth, debt and taxation reports; Sylla–Legler–Wallis public finance.
  - Trade: Commerce and Navigation trade and customs reports; Liverpool cotton prices.
  - Consumption: 1874 Massachusetts budget study; 1888–90 Commissioner of Labor cost-of-living survey.
  - Geography: ETOPO/GMTED, WorldClim (flagged as a modern proxy), GAEZ or Galor–Özak, Natural Earth, USGS MRDS.
- **Validation:** later censuses, MeasuringWorth, Friedman–Schwartz.
- **Access:** NHGIS and IPUMS require the **user's** free accounts and acceptance of their terms; the user downloads those extracts. Claude asks before any other download.

### The data layer as built (Phase 1)
- **Two sources so far:** NOAA's ETOPO 2022 relief model (mean elevation and ruggedness per cell) and the NHGIS 1850 county tables (`1850_cPAX`) and state tables (`1850_sPAX`), with the 2008-basis county boundaries of 1850 and 1900. 19 variables reach the map: population by status, sex, nativity and urban residence; farms, improved acres and farm value; home manufactures; manufacturing capital, employment, output and establishments; water and rail transport. Method, checks and caveats: [DATA.md](DATA.md).
- **The cell list is data.** `xixetl build` decides which cells exist (`cells.parquet`), and Rust builds its `Grid` from that list (`Grid::from_cells`), so both sides agree by construction. Without the processed folder the scenario falls back to the rough outline, with a notice.
- **Allocation:** area shares of county-by-cell pieces, renormalized over on-map pieces so totals are preserved; state-only totals spread by a proxy (*imputed*). Cell sums match the census rows exactly (0.0000% gap, nationally and in every state).
- **Base data in Rust** (`xix_core::base`): `CellData` holds one `CellVariable` per variable, `values: Vec<f64>` indexed by `CellIdx` (NaN = no data) beside `provenance: Vec<Option<Provenance>>` (source index + quality). `Regions` is a partition of cells (each 1850 state or territory, by population majority) with `aggregate`: sums for extensive variables, weighted means for the rest (weight `"area"` = land area). `xix-data::processed` fills them from Parquet; `xix-core` stays free of file I/O.
- **World:** `Scenario::load_world()` returns the grid, the optional `BaseData` and a notice. The toy economy places its households by free population (white + free colored: enslaved people held no money) and skips empty cells; its producers trade only with neighboring cells that have households, since a producer without workers would absorb money and never pay it out.
- **Names and kinds:** each cell has a display name, the county holding most of its people within its own state ("Suffolk County"; land decides where nobody was counted; cells with no 1850 county take the 1900 one, marked "as of 1900"), plus the other counties holding a tenth or more. Each region has a kind (state, territory, district, unorganized, foreign). Names are for people only, never keys (`CellNames`, `RegionKind` in `xix_core::base`).
- **Viewer: map modes.** A row of modes picks the theme; each lists its own layers and remembers the last one shown.
  - *Political*: regions in six fills chosen so every pair stays distinct to normal and red-green color-blind vision; neighbors never share one (greedy DSatur graph coloring, `political.rs`). Territories take a paler tint of their color, unorganized land a warm neutral.
  - *Terrain*: elevation in ten fixed bands (100 m … 2,500 m) with hypsometric tints, so a color always means one height, plus relief shading: each cell's slope is the least-squares plane through its neighbors' elevations, lit from the northwest with 40× vertical exaggeration (`terrain.rs`). Ruggedness on the viridis scale.
  - *Theme modes* come from the catalog's variable `group` (population, agriculture, manufacturing, transport; climate or vegetation will appear by themselves once they have data), with the *By state* toggle.
  - *Economy* shows the toy model's live layers; *Geography* the grid itself and land area.
  - Sequential layers are binned into at most 10 classes (viridis; equal steps on a log or linear scale, or deciles), with the legend floating on the map. State borders follow cell edges; a gray marks no data.
  - **Clicking a hex** opens a window: name, state and kind, the other counties, population and density, then every variable grouped by theme with its quality and source, the toy economy's values, and the hex's H3 id and geometry. Escape or the close button deselects.
  - A states table, and `xix data` for the same summary in the terminal.

## Phases (each ends runnable; v1 first, depth later)
- **Phase 0: Foundations.** *(done)*
  - Install the tools above (with OK); `git init` and `.gitignore`.
  - Create the 4-crate workspace; fmt/clippy/test; bacon.
  - H3 res-4 grid for the US; the app draws the map with pan, zoom and hover.
  - ETL skeleton (uv, registry, catalog).
- **Phase 1: Geography and the 1850 data layer.** *(done: NHGIS 1850; see "The data layer as built")* Adapters, allocators and merge produce Parquet. Load into `World`. UI: layers, inspector with provenance, state aggregation.
- **Phase 2: Kernel.** *(done, with a toy economy standing in for Phase 3)* Calendar, synchronous and staggered scheduler, event queue, RNG streams, `ParticleSet`, multi-jurisdiction ledger with invariants, recorder, CLI, background sim thread with play/pause/speed. Leave room for mobile entities (armies, ships).
- **Phase 3: Aspatial economy v1 (one "island").**
  - Product tree, aggregation compiler and a coarse first cut (about 30–40 goods).
  - Households: rosters, time budget with domestic production, household enterprise, portfolio, multi-stage demand (subsistence → needs → product nests → varieties).
  - Producers across the organization spectrum. Techniques with joint products and input groups; putty-clay vintages in merit order; gestation and depreciation; inventories, trade credit, merchants.
  - Commodity and differentiated markets; labor; specie banks; minimal government; rest-of-world stub.
  - Target: a stable path, fluctuations, fat-tailed firm sizes, cottage→factory displacement.
- **Phase 4: Space, people and information.**
  - Every cell and settlement; transport and goods in transit.
  - Information delays and noise; hub exchanges and arbitrage; seasons and agriculture; mining.
  - Demography; health v1 (nutrition plus endemic hazards).
  - Initialize from 1850, run to 1860 and compare. Rayon.
- **Phase 4b.** Epidemic SEIR over transport links; status consumption; formality and informal credit.
- **Phase 5: Institutions and government.**
  - Generic jurisdictions and competences; control graph, grammar and compilation.
  - Local finance and Tiebout; enforcement.
  - UI control-structure view; historical timeline and counterfactual toggles.
- **Phase 6: Knowledge.**
  - Physical and social tech DAG; diffusion, invention and adoption.
  - Grading and exchanges; telegraph; endogenous railroads; complexity metrics.
- **Phase 7: Politics.** Groups, action situations at all levels, veto players and pivots, reform movements, conflict and secession, drift in competences.
- **Phase 8: Calibration and experiments.** Sweeps; dashboards against 1860–1900 targets; scenario library (no slavery, central bank in 1850, no limited liability, no telegraph, no fragmentation).
- **Phase 9: Military.** Units drawn from members; daily movement; supply from real stocks; destruction; war finance; occupation changes enforcement.
- **Later:** other countries (HISCO, Geneva crosswalks, unitary/confederal presets), adaptive H3, a "play as a group or state" layer.
- **Working style:** Claude writes each step and explains the Rust concepts, logged in `docs/rust-notes.md`. `docs/DESIGN.md` keeps the equations in step with the code. `docs/BACKLOG.md` holds parked ideas.

## Verification
- Every phase: `cargo fmt --check`, `cargo clippy --workspace`, `cargo test --workspace`.
- **ETL:** hex totals match NHGIS national and state totals within 0.1%; spot-check counties; categorical shares sum to 1.
- **Accounting (proptest):**
  - flow-matrix rows and columns sum to zero every day;
  - assets equal liabilities for every sector and jurisdiction;
  - money stock matches the regime's definition;
  - per good: production = consumption + investment + Δinventory + Δin-transit + net exports;
  - capital: Σ vintages(t+1) = Σ vintages(t) + installations − scrapping − destruction.
- **Aggregation robustness:** content compiled at a coarse cut and at a fine cut reproduces base-year value totals exactly, and 10-year aggregate outcomes are close between the two cuts.
- **Demand:** budget shares sum to 1, subsistence is met before discretionary spending, and Engel-curve slopes match the budget-study targets.
- **Demography and health:** persons are conserved through aging, migration and household formation; SEIR compartments sum to population.
- **Determinism:** the same seed gives byte-identical output with 1 or N threads, and staggered bins are stable across merge and split.
- **Behavior:**
  - `xix-cli run --scenario us1850 --years 10` produces an error report against the 1860 census.
  - Stylized facts: fat-tailed firm sizes, a shift out of agriculture, declining home manufactures, occasional panics, an urban mortality penalty, and a telegraph-era fall in price dispersion.
- **UI:** `cargo run -p xix-app --release`. Check the map layers, provenance, flow of funds, institution graph and play loop.
- **Performance:** a `criterion` benchmark of one simulated year. Target ≥ 5 simulated years per minute at res 4, with daily work O(cells + events) and heavy work staggered.
