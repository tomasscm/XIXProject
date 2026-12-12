//! `xix-core`: the headless simulation library.
//!
//! This crate knows nothing about windows, files or data formats. It holds the
//! world state and the rules that change it, so it can be driven by the desktop
//! app, the command-line runner or tests alike.

pub mod grid;
pub mod projection;

// Re-export the geometry crates so the other workspace crates use exactly the
// same versions as the core (their types must match ours).
pub use geo;
pub use h3o;

pub use grid::{CellIdx, Grid, GridError};
pub use projection::AlbersEqualArea;
