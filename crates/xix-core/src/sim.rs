//! The simulation loop: kernel state, the [`Model`] trait, the system
//! schedule and the daily step.
//!
//! The *kernel* is what every model shares: the date, random streams, id
//! generator, ledger, event queue and grid. The *model* holds the economy's
//! own state (households, producers, ...). Systems are plain functions that
//! get both, so they can borrow each mutably at the same time.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::calendar::{Bin, Cadence, CadenceError, Date};
use crate::events::EventQueue;
use crate::grid::Grid;
use crate::ids::IdGen;
use crate::ledger::{Flow, FlowMatrix, Ledger, LedgerError};
use crate::particles::ParticleError;
use crate::recorder::{Observation, Recorder, RecorderError};
use crate::rng::RngStreams;

/// State shared by every model. `E` is the model's event type.
#[derive(Debug, Clone)]
pub struct Kernel<E> {
    /// Today.
    pub date: Date,
    pub start: Date,
    pub rng: RngStreams,
    pub ids: IdGen,
    pub ledger: Ledger,
    pub events: EventQueue<E>,
    /// The map. Shared (`Arc`) because the UI draws the same grid while the
    /// simulation runs on another thread.
    pub grid: Arc<Grid>,
}

impl<E> Kernel<E> {
    pub fn new(grid: Arc<Grid>, start: Date, seed: u64) -> Self {
        Self {
            date: start,
            start,
            rng: RngStreams::new(seed),
            ids: IdGen::new(),
            ledger: Ledger::new(),
            events: EventQueue::new(),
            grid,
        }
    }
}

/// A map layer computed by the model, one value per cell.
#[derive(Debug, Clone)]
pub struct CellLayer {
    pub name: &'static str,
    pub unit: &'static str,
    pub decimals: usize,
    pub values: Vec<f64>,
}

/// What a model must provide on top of its systems.
///
/// `Event` is an *associated type*: each model chooses its own event enum,
/// and the kernel's queue holds exactly that type.
pub trait Model: Sized {
    type Event: fmt::Debug;

    /// Handles an event that fell due today.
    fn on_event(&mut self, k: &mut Kernel<Self::Event>, event: Self::Event)
    -> Result<(), SimError>;

    /// Daily indicators for the recorder.
    fn observe(&self, k: &Kernel<Self::Event>, out: &mut Observation);

    /// Per-cell values for the map. Default: none.
    fn cell_layers(&self, _k: &Kernel<Self::Event>) -> Vec<CellLayer> {
        Vec::new()
    }
}

/// A system: a plain function pointer. It gets the kernel, the model and the
/// slice of entities that runs today (`Bin::ALL` unless staggered).
pub type SystemFn<M> = fn(&mut Kernel<<M as Model>::Event>, &mut M, Bin) -> Result<(), SimError>;

#[derive(Debug, thiserror::Error)]
pub enum SimError {
    // `#[from]` lets `?` convert these errors into `SimError` automatically.
    #[error(transparent)]
    Ledger(#[from] LedgerError),
    #[error(transparent)]
    Particle(#[from] ParticleError),
    #[error(transparent)]
    Cadence(#[from] CadenceError),
    #[error(transparent)]
    Recorder(#[from] RecorderError),
    /// The model cannot be set up from the inputs it was given.
    #[error("setup: {0}")]
    Setup(String),
    #[error("{what} on {date}: {source}")]
    During {
        what: String,
        date: Date,
        #[source]
        source: Box<SimError>,
    },
}

/// Run statistics for one system.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemStats {
    pub calls: u64,
    pub time: Duration,
}

struct SystemEntry<M: Model> {
    name: &'static str,
    cadence: Cadence,
    run: SystemFn<M>,
    stats: SystemStats,
}

pub struct Sim<M: Model> {
    pub kernel: Kernel<M::Event>,
    pub model: M,
    systems: Vec<SystemEntry<M>>,
    pub recorder: Recorder,
    /// Flows summed by calendar year.
    pub yearly_flows: BTreeMap<i32, FlowMatrix>,
    /// Check the ledger invariants every this many days (0 = never).
    pub check_every: u32,
    days_run: u64,
    obs: Observation,
}

impl<M: Model> Sim<M> {
    pub fn new(kernel: Kernel<M::Event>, model: M) -> Self {
        Self {
            kernel,
            model,
            systems: Vec::new(),
            recorder: Recorder::new(),
            yearly_flows: BTreeMap::new(),
            // Debug builds check every day; release builds every 30 days.
            check_every: if cfg!(debug_assertions) { 1 } else { 30 },
            days_run: 0,
            obs: Observation::default(),
        }
    }

    /// Adds a system. Systems run in the order they were added.
    pub fn add_system(
        &mut self,
        name: &'static str,
        cadence: Cadence,
        run: SystemFn<M>,
    ) -> Result<(), SimError> {
        cadence.validate()?;
        self.systems.push(SystemEntry {
            name,
            cadence,
            run,
            stats: SystemStats::default(),
        });
        Ok(())
    }

    pub fn date(&self) -> Date {
        self.kernel.date
    }

    pub fn days_run(&self) -> u64 {
        self.days_run
    }

    /// (name, cadence, stats) of every system, in run order.
    pub fn systems(&self) -> impl Iterator<Item = (&'static str, Cadence, SystemStats)> + '_ {
        self.systems.iter().map(|s| (s.name, s.cadence, s.stats))
    }

    /// Simulates one day:
    /// 1. events due today, in scheduling order;
    /// 2. systems whose cadence fires, in registration order;
    /// 3. close the books (and check them on check days);
    /// 4. record the day's indicators and flows;
    /// 5. advance the date.
    pub fn step(&mut self) -> Result<(), SimError> {
        let today = self.kernel.date;
        let during = |what: String| {
            move |e: SimError| SimError::During {
                what,
                date: today,
                source: Box::new(e),
            }
        };

        while let Some((_, event)) = self.kernel.events.pop_due(today) {
            let what = format!("event {event:?}");
            self.model
                .on_event(&mut self.kernel, event)
                .map_err(during(what))?;
        }

        for sys in &mut self.systems {
            if let Some(bin) = sys.cadence.fires(today) {
                let started = Instant::now();
                (sys.run)(&mut self.kernel, &mut self.model, bin)
                    .map_err(during(format!("system {}", sys.name)))?;
                sys.stats.calls += 1;
                sys.stats.time += started.elapsed();
            }
        }

        let check = self.check_every > 0
            && (self.days_run.is_multiple_of(u64::from(self.check_every))
                || today.month() == 12 && today.day() == 31);
        let flows = self
            .kernel
            .ledger
            .close_day(check)
            .map_err(|e| during("closing the books".into())(e.into()))?;

        self.obs.clear();
        self.model.observe(&self.kernel, &mut self.obs);
        for &flow in Flow::ALL {
            self.obs.push(flow.column(), flows.gross(flow).dollars());
        }
        self.recorder.push(today, &self.obs)?;
        self.yearly_flows
            .entry(today.year())
            .or_default()
            .accumulate(&flows);

        self.kernel.date = today.next();
        self.days_run += 1;
        Ok(())
    }

    pub fn run_days(&mut self, days: u32) -> Result<(), SimError> {
        for _ in 0..days {
            self.step()?;
        }
        Ok(())
    }

    /// Runs until the start of `date` (that day not yet simulated).
    pub fn run_until(&mut self, date: Date) -> Result<(), SimError> {
        while self.kernel.date < date {
            self.step()?;
        }
        Ok(())
    }
}
