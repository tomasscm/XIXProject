//! `xix-data`: everything that reads or writes files.
//!
//! Scenario and content files (TOML), map outlines (GeoJSON) and, from Phase 1,
//! the processed Parquet tables produced by the Python ETL. Keeping file I/O
//! here lets `xix-core` stay pure and easy to test.

pub mod catalog;
pub mod outline;
pub mod output;
pub mod processed;
pub mod scenario;

pub use scenario::{Scenario, World};
