//! Writes simulation results to disk. File I/O lives here, not in the core.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use xix_core::{Flow, FlowMatrix, Recorder, Sector};

/// Files written for one run.
pub struct RunFiles {
    pub timeseries: PathBuf,
    pub flows: PathBuf,
}

/// Writes `timeseries.csv` (one row per day) and `flows_yearly.csv` (the
/// transaction-flow matrix per year, long format) into `dir`.
pub fn write_run(
    dir: &Path,
    recorder: &Recorder,
    yearly_flows: &BTreeMap<i32, FlowMatrix>,
    sectors: &[Sector],
) -> Result<RunFiles> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let files = RunFiles {
        timeseries: dir.join("timeseries.csv"),
        flows: dir.join("flows_yearly.csv"),
    };
    write_timeseries(&files.timeseries, recorder)?;
    write_flows(&files.flows, yearly_flows, sectors)?;
    Ok(files)
}

fn create(path: &Path) -> Result<BufWriter<File>> {
    let file = File::create(path).with_context(|| format!("creating {}", path.display()))?;
    Ok(BufWriter::new(file))
}

pub fn write_timeseries(path: &Path, recorder: &Recorder) -> Result<()> {
    let mut out = create(path)?;
    write!(out, "date")?;
    for name in recorder.names() {
        write!(out, ",{name}")?;
    }
    writeln!(out)?;
    for row in 0..recorder.len() {
        write!(out, "{}", recorder.date(row))?;
        for value in recorder.row(row) {
            // `{}` prints the shortest text that reads back as the same f64.
            write!(out, ",{value}")?;
        }
        writeln!(out)?;
    }
    out.flush()?;
    Ok(())
}

pub fn write_flows(
    path: &Path,
    yearly_flows: &BTreeMap<i32, FlowMatrix>,
    sectors: &[Sector],
) -> Result<()> {
    let mut out = create(path)?;
    writeln!(out, "year,flow,sector,dollars")?;
    for (year, matrix) in yearly_flows {
        for &flow in Flow::ALL {
            for (s, sector) in sectors.iter().enumerate() {
                let amount = matrix.get(flow, s);
                if !amount.is_zero() {
                    writeln!(
                        out,
                        "{year},{},{sector},{:.3}",
                        flow.label(),
                        amount.dollars()
                    )?;
                }
            }
        }
    }
    out.flush()?;
    Ok(())
}
