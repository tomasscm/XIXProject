//! A toy economy that exercises the kernel from end to end.
//!
//! **Not a model of 1850.** The population is synthetic (denser in the East
//! and the Ohio–Mississippi valleys), there are no goods, one producer per
//! cell employs everyone in its cell, and the only money is specie. It exists
//! to drive every kernel feature until Phase 3 replaces it:
//!
//! | Kernel feature | Used by |
//! |---|---|
//! | Staggered systems | wages (every 7 days per producer), consumption (every 30 days per household) |
//! | Synchronous systems | government spending (1st of the month), taxes (31 Dec), demography (1 Jan) |
//! | Event queue | presidential elections that shift the tax rate and schedule the next one |
//! | RNG streams | spending noise, population growth noise, election outcomes |
//! | Particles | households grow, split when heavy, merge when a cell has too many |
//! | Ledger | every payment, plus merge/split bookkeeping; total specie is conserved |
//! | Grid adjacency | a share of spending goes to neighbouring cells' producers |

use std::sync::Arc;

use rand::RngExt;
use rand_distr::StandardNormal;
use serde::{Deserialize, Serialize};

use crate::calendar::{Bin, Cadence, Date};
use crate::grid::{CellIdx, Grid};
use crate::ids::EntityId;
use crate::ledger::{Flow, Instrument, JurisdictionId, Ledger, Means, Sector};
use crate::money::Money;
use crate::particles::{Particle, ParticleSet, ParticleState};
use crate::recorder::Observation;
use crate::rng::Stream;
use crate::sim::{CellLayer, Kernel, Model, Sim, SimError};

/// Tunable parameters, readable from a scenario's `[demo]` table.
/// `#[serde(default)]` fills any field the file leaves out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DemoParams {
    /// Households at the start (the 1850 census counted ~3.6 million families).
    pub households: f64,
    /// Opening specie per household, dollars.
    pub money_per_household: f64,
    pub workers_per_household: f64,
    /// Opening wage, dollars per worker-day.
    pub initial_wage: f64,
    /// Share of money holdings a household spends in one 30-day round.
    pub spend_rate: f64,
    /// Standard deviation of the relative noise on `spend_rate`.
    pub spend_noise: f64,
    /// Share of spending that goes to neighbouring cells.
    pub trade_share: f64,
    /// Producers aim to hold this many weeks of wage bill in cash.
    pub cash_target_weeks: f64,
    /// Wage change per week when cash is far from target.
    pub wage_adjust: f64,
    /// Opening yearly tax on household money holdings.
    pub tax_rate: f64,
    /// Standard deviation of the tax-rate change at each election.
    pub election_tax_shift: f64,
    /// Yearly household growth rate and its noise.
    pub growth: f64,
    pub growth_noise: f64,
    /// A particle heavier than this splits in two.
    pub max_particle_households: f64,
    /// Cells with more particles than this merge their closest pair.
    pub max_particles_per_cell: usize,
}

impl Default for DemoParams {
    fn default() -> Self {
        Self {
            households: 3.6e6,
            money_per_household: 50.0,
            workers_per_household: 1.3,
            initial_wage: 0.9,
            spend_rate: 0.5,
            spend_noise: 0.2,
            trade_share: 0.2,
            cash_target_weeks: 8.0,
            wage_adjust: 0.02,
            tax_rate: 0.02,
            election_tax_shift: 0.005,
            growth: 0.03,
            growth_noise: 0.01,
            max_particle_households: 2000.0,
            max_particles_per_cell: 4,
        }
    }
}

/// Per-household state of a particle. Money is in the ledger, not here.
#[derive(Debug, Clone, PartialEq)]
pub struct Household {
    pub cell: CellIdx,
}

impl ParticleState for Household {
    type Key = CellIdx;
    fn merge_key(&self) -> CellIdx {
        self.cell
    }
    fn absorb(&mut self, _w_self: f64, _other: &Self, _w_other: f64) {
        // Nothing per-unit to average yet: same cell, money is in the ledger.
    }
}

#[derive(Debug, Clone)]
pub struct Producer {
    pub id: EntityId,
    pub cell: CellIdx,
    /// Dollars per worker-day.
    pub wage: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DemoEvent {
    /// A presidential election: the tax rate drifts.
    Election,
}

const SPENDING: Stream = Stream::named("demo.spending");
const GROWTH: Stream = Stream::named("demo.growth");
const ELECTION: Stream = Stream::named("demo.election");

#[derive(Debug, Clone)]
pub struct Demo {
    pub params: DemoParams,
    pub government: EntityId,
    pub households: ParticleSet<Household>,
    /// One producer per cell, indexed by `CellIdx`.
    pub producers: Vec<Producer>,
    /// Household particles in each cell; rebuilt after demography.
    cell_members: Vec<Vec<EntityId>>,
    /// Households per cell; rebuilt after demography.
    cell_households: Vec<f64>,
    pub tax_rate: f64,
    monthly_budget: Money,
    pub splits_last_year: usize,
    pub merges_last_year: usize,
}

/// Builds the demo simulation on `grid`.
///
/// `population` (indexed by `CellIdx`) says where households live; the total
/// is scaled to `params.households`. Without it, households follow a
/// synthetic density. Cells with no population get no households, but keep
/// a producer so every cell has one.
pub fn build(
    grid: Arc<Grid>,
    start: Date,
    seed: u64,
    params: DemoParams,
    population: Option<&[f64]>,
) -> Result<Sim<Demo>, SimError> {
    let mut k: Kernel<DemoEvent> = Kernel::new(grid, start, seed);
    let grid = Arc::clone(&k.grid);

    let government = k.ids.next_id();
    k.ledger
        .register(government, Sector::Government(JurisdictionId(0)))?;

    // Spread the households over cells by population, real or synthetic.
    // `filter` turns a population of the wrong length into `None`.
    let density: Vec<f64> = match population.filter(|p| p.len() == grid.len()) {
        Some(p) => p.iter().map(|&v| if v > 0.0 { v } else { 0.0 }).collect(),
        None => grid
            .indices()
            .map(|c| {
                let ll = grid.center(c);
                synthetic_density(ll.lat(), ll.lng()) * grid.area_km2(c)
            })
            .collect(),
    };
    let total_density: f64 = density.iter().sum();
    if total_density <= 0.0 {
        return Err(SimError::Setup("the population is zero everywhere".into()));
    }

    let mut households = ParticleSet::new();
    let mut producers = Vec::with_capacity(grid.len());
    for cell in grid.indices() {
        let weight = params.households * density[cell.index()] / total_density;

        if weight > 0.0 {
            let hh = k.ids.next_id();
            k.ledger.register(hh, Sector::Households)?;
            k.ledger.endow(
                hh,
                Instrument::Specie,
                Money::from_dollars(params.money_per_household * weight),
            )?;
            households.insert(hh, weight, Household { cell })?;
        }

        let id = k.ids.next_id();
        k.ledger.register(id, Sector::Producers)?;
        let weekly_bill = params.initial_wage * params.workers_per_household * weight * 7.0;
        k.ledger.endow(
            id,
            Instrument::Specie,
            Money::from_dollars(weekly_bill * params.cash_target_weeks),
        )?;
        producers.push(Producer {
            id,
            cell,
            wage: params.initial_wage,
        });
    }

    // The first presidential election on or after the start date.
    let mut year = start.year() + (4 - start.year().rem_euclid(4)) % 4;
    if Date::us_election_day(year) < start {
        year += 4;
    }
    k.events
        .schedule(Date::us_election_day(year), DemoEvent::Election);

    let mut demo = Demo {
        tax_rate: params.tax_rate,
        params,
        government,
        households,
        producers,
        cell_members: Vec::new(),
        cell_households: Vec::new(),
        monthly_budget: Money::ZERO,
        splits_last_year: 0,
        merges_last_year: 0,
    };
    demo.rebuild_cell_index(grid.len());

    let mut sim = Sim::new(k, demo);
    sim.add_system("wages", Cadence::Staggered { period: 7 }, wages)?;
    sim.add_system(
        "consumption",
        Cadence::Staggered { period: 30 },
        consumption,
    )?;
    sim.add_system(
        "government spending",
        Cadence::Monthly { day: 1 },
        government_spending,
    )?;
    sim.add_system("taxes", Cadence::Yearly { month: 12, day: 31 }, taxes)?;
    sim.add_system(
        "demography",
        Cadence::Yearly { month: 1, day: 1 },
        demography,
    )?;
    Ok(sim)
}

/// A stand-in for the 1850 census until Phase 1: households per km², up to
/// a constant. Dense along the Atlantic, a band down the Ohio–Mississippi
/// valleys, thin in the West.
fn synthetic_density(lat: f64, lng: f64) -> f64 {
    let atlantic = (-((lng + 75.5) / 5.0).powi(2)).exp();
    let valleys = 0.5 * (-((lng + 87.0) / 4.5).powi(2)).exp();
    let not_too_far_north = 1.0 / (1.0 + ((lat - 45.5) / 1.0).exp());
    0.02 + (atlantic + valleys) * not_too_far_north
}

impl Demo {
    fn rebuild_cell_index(&mut self, n_cells: usize) {
        self.cell_members = vec![Vec::new(); n_cells];
        self.cell_households = vec![0.0; n_cells];
        for p in self.households.iter() {
            let c = p.state.cell.index();
            self.cell_members[c].push(p.id);
            self.cell_households[c] += p.weight;
        }
    }

    fn money(ledger: &Ledger, id: EntityId) -> Money {
        ledger.balance(id, Means::SPECIE)
    }
}

/// Pays `total` from `payer` to `payees`, in proportion to `weights`. The
/// last payee gets the rounding remainder, so exactly `total` is paid.
fn pay_shares(
    ledger: &mut Ledger,
    flow: Flow,
    payer: EntityId,
    payees: &[(EntityId, f64)],
    total: Money,
) -> Result<(), SimError> {
    // Only positive shares: a payee with weight 0 gets nothing, not even the
    // rounding remainder that goes to the last payee.
    let payees: Vec<(EntityId, f64)> = payees.iter().copied().filter(|&(_, w)| w > 0.0).collect();
    let weight_sum: f64 = payees.iter().map(|&(_, w)| w).sum();
    if total.is_zero() || weight_sum <= 0.0 {
        return Ok(());
    }
    let mut left = total;
    for (i, &(payee, w)) in payees.iter().enumerate() {
        let amount = if i + 1 == payees.len() {
            left
        } else {
            total.scale(w / weight_sum).min(left)
        };
        ledger.pay(flow, payer, payee, Means::SPECIE, amount)?;
        left -= amount;
    }
    Ok(())
}

/// Weekly per producer: pay this week's wages (as much as cash allows) to
/// the households of its cell, then nudge the wage toward the level that
/// keeps cash at its target.
fn wages(k: &mut Kernel<DemoEvent>, m: &mut Demo, bin: Bin) -> Result<(), SimError> {
    // Destructuring borrows each field separately, so we can mutate
    // `producers` while reading `households` and the cell index.
    let Demo {
        params,
        producers,
        households,
        cell_members,
        cell_households,
        ..
    } = m;
    for p in producers.iter_mut().filter(|p| bin.contains(p.id)) {
        let c = p.cell.index();
        let workers = cell_households[c] * params.workers_per_household;
        if workers <= 0.0 {
            continue;
        }
        let cash = Demo::money(&k.ledger, p.id);
        let bill = Money::from_dollars(p.wage * workers * f64::from(bin.days()));
        let paid = bill.min(cash);
        let payees: Vec<(EntityId, f64)> = cell_members[c]
            .iter()
            .map(|&id| (id, households.get(id).map_or(0.0, |h| h.weight)))
            .collect();
        pay_shares(&mut k.ledger, Flow::Wages, p.id, &payees, paid)?;

        let target = params.cash_target_weeks * p.wage * workers * 7.0;
        let gap = ((cash - paid).dollars() / target - 1.0).clamp(-1.0, 1.0);
        p.wage *= 1.0 + params.wage_adjust * gap;
    }
    Ok(())
}

/// Monthly per household: spend a noisy share of money holdings, mostly at
/// the home cell's producer, the rest split among neighbouring cells.
fn consumption(k: &mut Kernel<DemoEvent>, m: &mut Demo, bin: Bin) -> Result<(), SimError> {
    let date = k.date;
    for hh in m.households.iter().filter(|p| bin.contains(p.id)) {
        let money = Demo::money(&k.ledger, hh.id);
        if money.is_zero() {
            continue;
        }
        let mut rng = k.rng.rng(SPENDING, date, hh.id);
        let noise: f64 = rng.sample(StandardNormal);
        let rate = (m.params.spend_rate * (1.0 + m.params.spend_noise * noise)).clamp(0.0, 1.0);
        let spend = money.scale(rate);

        let cell = hh.state.cell;
        // Trade only with neighbouring cells where people live: a producer
        // with no workers would keep the money and never pay it out.
        let shops: Vec<(EntityId, f64)> = k
            .grid
            .neighbors(cell)
            .iter()
            .filter(|n| m.cell_households[n.index()] > 0.0)
            .map(|n| (m.producers[n.index()].id, 1.0))
            .collect();
        let away = if shops.is_empty() {
            Money::ZERO
        } else {
            spend.scale(m.params.trade_share)
        };
        let home = m.producers[cell.index()].id;
        k.ledger
            .pay(Flow::Consumption, hh.id, home, Means::SPECIE, spend - away)?;
        pay_shares(&mut k.ledger, Flow::Consumption, hh.id, &shops, away)?;
    }
    Ok(())
}

/// 31 December: a tax on household money holdings. The proceeds become next
/// year's budget, spent in twelve monthly instalments.
fn taxes(k: &mut Kernel<DemoEvent>, m: &mut Demo, _bin: Bin) -> Result<(), SimError> {
    for hh in m.households.iter() {
        let tax = Demo::money(&k.ledger, hh.id).scale(m.tax_rate);
        k.ledger
            .pay(Flow::Taxes, hh.id, m.government, Means::SPECIE, tax)?;
    }
    m.monthly_budget = Demo::money(&k.ledger, m.government).scale(1.0 / 12.0);
    Ok(())
}

/// 1st of the month: the government buys from producers in proportion to
/// each cell's population.
fn government_spending(k: &mut Kernel<DemoEvent>, m: &mut Demo, _bin: Bin) -> Result<(), SimError> {
    let budget = m.monthly_budget.min(Demo::money(&k.ledger, m.government));
    let shops: Vec<(EntityId, f64)> = m
        .producers
        .iter()
        .map(|p| (p.id, m.cell_households[p.cell.index()]))
        .collect();
    pay_shares(
        &mut k.ledger,
        Flow::GovernmentPurchases,
        m.government,
        &shops,
        budget,
    )
}

/// 1 January: households grow by a noisy rate, heavy particles split,
/// crowded cells merge their most similar particles.
fn demography(k: &mut Kernel<DemoEvent>, m: &mut Demo, _bin: Bin) -> Result<(), SimError> {
    let date = k.date;
    for hh in m.households.iter_mut() {
        let mut rng = k.rng.rng(GROWTH, date, hh.id);
        let noise: f64 = rng.sample(StandardNormal);
        let growth = (m.params.growth + m.params.growth_noise * noise).max(-0.5);
        hh.weight *= 1.0 + growth;
    }

    let heavy: Vec<EntityId> = m
        .households
        .iter()
        .filter(|p| p.weight > m.params.max_particle_households)
        .map(|p| p.id)
        .collect();
    for &parent in &heavy {
        let child = k.ids.next_id();
        let split = m.households.split(parent, child, 0.5)?;
        k.ledger.split(split.parent, split.child, split.fraction)?;
    }

    // Distance between two particles: difference in money per household,
    // relative to their average. A closure that reads the ledger.
    let per_household = |p: &Particle<Household>| Demo::money(&k.ledger, p.id).dollars() / p.weight;
    let plan = m
        .households
        .plan_merges(m.params.max_particles_per_cell, |a, b| {
            let (ma, mb) = (per_household(a), per_household(b));
            (ma - mb).abs() / ((ma + mb) / 2.0 + 1.0)
        });
    for &(kept, absorbed) in &plan {
        m.households.merge(kept, absorbed)?;
        k.ledger.merge(kept, absorbed)?;
    }

    m.splits_last_year = heavy.len();
    m.merges_last_year = plan.len();
    m.rebuild_cell_index(k.grid.len());
    Ok(())
}

impl Model for Demo {
    type Event = DemoEvent;

    fn on_event(&mut self, k: &mut Kernel<DemoEvent>, event: DemoEvent) -> Result<(), SimError> {
        match event {
            DemoEvent::Election => {
                let mut rng = k.rng.rng(ELECTION, k.date, self.government);
                let shift: f64 = rng.sample(StandardNormal);
                self.tax_rate =
                    (self.tax_rate + self.params.election_tax_shift * shift).clamp(0.0, 0.1);
                let next = Date::us_election_day(k.date.year() + 4);
                k.events.schedule(next, DemoEvent::Election);
            }
        }
        Ok(())
    }

    fn observe(&self, k: &Kernel<DemoEvent>, out: &mut Observation) {
        let specie = |s| k.ledger.sector_assets(s, Instrument::Specie).dollars();
        let total_hh: f64 = self.cell_households.iter().sum();
        let wage_bill: f64 = self
            .producers
            .iter()
            .map(|p| p.wage * self.cell_households[p.cell.index()])
            .sum();
        out.push("households", self.households.total_weight());
        out.push("particles", self.households.len() as f64);
        out.push("money.households", specie(Sector::Households));
        out.push("money.producers", specie(Sector::Producers));
        out.push(
            "money.government",
            specie(Sector::Government(JurisdictionId(0))),
        );
        out.push("wage.mean", wage_bill / total_hh.max(1.0));
        out.push("tax_rate", self.tax_rate);
    }

    fn cell_layers(&self, k: &Kernel<DemoEvent>) -> Vec<CellLayer> {
        let n = self.producers.len();
        let mut money = vec![0.0; n];
        for p in self.households.iter() {
            money[p.state.cell.index()] += Demo::money(&k.ledger, p.id).dollars();
        }
        let per_hh = money
            .iter()
            .zip(&self.cell_households)
            .map(|(m, &h)| if h > 0.0 { m / h } else { 0.0 })
            .collect();
        vec![
            CellLayer {
                name: "Households",
                unit: "",
                decimals: 0,
                values: self.cell_households.clone(),
            },
            CellLayer {
                name: "Money per household",
                unit: "$",
                decimals: 2,
                values: per_hh,
            },
            CellLayer {
                name: "Wage",
                unit: "$/day",
                decimals: 3,
                values: self.producers.iter().map(|p| p.wage).collect(),
            },
            CellLayer {
                name: "Producer cash",
                unit: "$",
                decimals: 0,
                values: self
                    .producers
                    .iter()
                    .map(|p| Demo::money(&k.ledger, p.id).dollars())
                    .collect(),
            },
            CellLayer {
                name: "Household particles",
                unit: "",
                decimals: 0,
                values: self.cell_members.iter().map(|m| m.len() as f64).collect(),
            },
        ]
    }
}

#[cfg(test)]
mod tests {
    use crate::geo::{LineString, Polygon};
    use crate::h3o::Resolution;

    use super::*;

    /// A small box in the Midwest (about 100 cells) so tests run fast.
    fn small_grid() -> Arc<Grid> {
        let ring = LineString::from(vec![
            (-90.0, 38.0),
            (-86.0, 38.0),
            (-86.0, 41.0),
            (-90.0, 41.0),
            (-90.0, 38.0),
        ]);
        let grid = Grid::from_polygons([Polygon::new(ring, vec![])], Resolution::Four).unwrap();
        Arc::new(grid)
    }

    fn sim(seed: u64) -> Sim<Demo> {
        let params = DemoParams {
            households: 100_000.0,
            max_particle_households: 100.0,
            ..DemoParams::default()
        };
        build(
            small_grid(),
            Date::parse("1850-06-01").unwrap(),
            seed,
            params,
            None,
        )
        .unwrap()
    }

    fn total_specie(s: &Sim<Demo>) -> Money {
        let l = &s.kernel.ledger;
        l.sectors()
            .iter()
            .map(|&sec| l.sector_assets(sec, Instrument::Specie))
            .sum()
    }

    #[test]
    fn runs_conserves_money_and_exercises_particles() {
        let mut s = sim(1);
        s.check_every = 1;
        let specie = total_specie(&s);
        s.run_until(Date::parse("1853-01-02").unwrap()).unwrap();
        assert_eq!(total_specie(&s), specie, "specie is conserved");
        assert!(
            s.model.households.len() > s.model.producers.len(),
            "splits happened"
        );
        assert!(s.model.merges_last_year > 0, "merges happened");
        assert!(
            s.model.tax_rate != s.model.params.tax_rate,
            "the 1852 election ran"
        );
        assert_eq!(s.recorder.len() as u64, s.days_run());
        let years: Vec<i32> = s.yearly_flows.keys().copied().collect();
        assert_eq!(years, vec![1850, 1851, 1852, 1853]);
        // Every year's flow matrix balances row by row.
        for flows in s.yearly_flows.values() {
            for &f in Flow::ALL {
                assert!(flows.row_sum(f).is_zero());
            }
        }
    }

    #[test]
    fn same_seed_same_history_different_seed_different_history() {
        let run = |seed| {
            let mut s = sim(seed);
            s.check_every = 0;
            s.run_days(400).unwrap();
            let rows: Vec<Vec<f64>> = (0..s.recorder.len())
                .map(|r| s.recorder.row(r).to_vec())
                .collect();
            rows
        };
        let a = run(7);
        assert_eq!(a, run(7), "bit-for-bit reproducible");
        assert_ne!(a, run(8));
    }
}
