//! `xix-core`: the headless simulation library.
//!
//! This crate knows nothing about windows, files or data formats. It holds the
//! world state and the rules that change it, so it can be driven by the desktop
//! app, the command-line runner or tests alike.

pub mod base;
pub mod calendar;
pub mod demo;
pub mod events;
pub mod grid;
pub mod ids;
pub mod ledger;
pub mod money;
pub mod particles;
pub mod projection;
pub mod recorder;
pub mod rng;
pub mod sim;

// Re-export the geometry crates so the other workspace crates use exactly the
// same versions as the core (their types must match ours).
pub use geo;
pub use h3o;

pub use base::{BaseData, CellData, CellNames, Quality, RegionKind, Regions};
pub use calendar::{Bin, Cadence, Date};
pub use events::EventQueue;
pub use grid::{CellIdx, Grid, GridError};
pub use ids::{EntityId, IdGen};
pub use ledger::{
    Flow, FlowMatrix, Instrument, JurisdictionId, Ledger, LedgerError, Means, Sector,
};
pub use money::Money;
pub use particles::{Particle, ParticleSet, ParticleState};
pub use projection::AlbersEqualArea;
pub use recorder::{Observation, Recorder};
pub use rng::{RngStreams, SimRng, Stream};
pub use sim::{CellLayer, Kernel, Model, Sim, SimError};
