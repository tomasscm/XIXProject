//! `xix`: the headless command-line runner.
//!
//! - `xix grid` inspects a scenario's hex grid.
//! - `xix data` summarizes the base data loaded for the start date.
//! - `xix run` simulates a scenario without the UI (for now the Phase 2 toy
//!   economy) and can write the results to CSV.

use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result, anyhow};
use clap::{Parser, Subcommand};
use xix_core::base::{Quality, RegionIdx, VarKind};
use xix_core::demo::Demo;
use xix_core::{Date, Flow, Money, Sim};
use xix_data::{Scenario, World};

#[derive(Parser)]
#[command(name = "xix", version, about = "XIX simulation command-line tools")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Build a scenario's hex grid and print statistics about it.
    Grid {
        /// Scenario file.
        #[arg(long, default_value = "scenarios/us1850.toml")]
        scenario: PathBuf,
        /// Also write one row per cell (H3 id, center, area, neighbors) to this CSV file.
        #[arg(long)]
        csv: Option<PathBuf>,
    },
    /// Summarize the base data loaded for a scenario's start date.
    Data {
        /// Scenario file.
        #[arg(long, default_value = "scenarios/us1850.toml")]
        scenario: PathBuf,
        /// Also list this variable by region (state), largest first.
        #[arg(long, default_value = "pop_total")]
        variable: String,
    },
    /// Simulate a scenario without the UI (Phase 2: the toy economy).
    Run {
        /// Scenario file.
        #[arg(long, default_value = "scenarios/us1850.toml")]
        scenario: PathBuf,
        /// Number of simulated years.
        #[arg(long, default_value_t = 10)]
        years: u32,
        /// Folder for timeseries.csv and flows_yearly.csv, e.g. runs/demo.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Check the ledger every N days; 0 = never. [default: 30, or 1 in debug builds]
        #[arg(long)]
        check_every: Option<u32>,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Grid { scenario, csv } => grid(scenario, csv),
        Command::Data { scenario, variable } => data(scenario, &variable),
        Command::Run {
            scenario,
            years,
            out,
            check_every,
        } => run(scenario, years, out, check_every),
    }
}

fn run(
    scenario_path: PathBuf,
    years: u32,
    out: Option<PathBuf>,
    check_every: Option<u32>,
) -> Result<()> {
    let scenario = Scenario::load(&scenario_path)?;
    let setup_started = Instant::now();
    let world = load_world(&scenario)?;
    let mut sim = scenario.build_demo(&world)?;
    let setup = setup_started.elapsed();
    if let Some(n) = check_every {
        sim.check_every = n;
    }
    let start = sim.date();
    let end = Date::from_ymd(
        start.year() + i32::try_from(years)?,
        start.month(),
        start.day(),
    )?;

    let population = if world.base.is_some() {
        "households placed by the 1850 census"
    } else {
        "synthetic population"
    };
    println!(
        "{}: toy economy ({population}, not calibrated)",
        scenario.name
    );
    println!(
        "  {} cells, {} household particles, set up in {:.0} ms; ledger checked every {} days",
        sim.kernel.grid.len(),
        sim.model.households.len(),
        setup.as_secs_f64() * 1000.0,
        sim.check_every
    );
    println!();
    println!(
        "{:<12} {:>11} {:>9} {:>11} {:>11} {:>11} {:>8} {:>6}",
        "date", "households", "particles", "money: hh", "producers", "government", "wage", "tax"
    );

    let started = Instant::now();
    while sim.date() < end {
        sim.step()?;
        let d = sim.date();
        if (d.month() == 1 && d.day() == 1) || d >= end {
            print_status(&sim);
        }
    }
    let elapsed = started.elapsed().as_secs_f64();
    let days = sim.days_run() as f64;

    println!();
    println!(
        "Simulated {days:.0} days in {elapsed:.2} s: {:.0} days/s, {:.0} simulated years per minute.",
        days / elapsed,
        days / 365.25 / elapsed * 60.0
    );
    println!();
    println!(
        "{:<22} {:<26} {:>7} {:>10} {:>9}",
        "system", "cadence", "runs", "total ms", "µs/run"
    );
    for (name, cadence, stats) in sim.systems() {
        let ms = stats.time.as_secs_f64() * 1000.0;
        let per_run = if stats.calls > 0 {
            ms * 1000.0 / stats.calls as f64
        } else {
            0.0
        };
        println!(
            "{name:<22} {:<26} {:>7} {ms:>10.1} {per_run:>9.1}",
            cadence.to_string(),
            stats.calls
        );
    }
    println!();
    print_flow_matrix(&sim);

    if let Some(dir) = out {
        let files = xix_data::output::write_run(
            &dir,
            &sim.recorder,
            &sim.yearly_flows,
            sim.kernel.ledger.sectors(),
        )?;
        println!();
        println!("Wrote {}", files.timeseries.display());
        println!("Wrote {}", files.flows.display());
    }
    Ok(())
}

fn print_status(sim: &Sim<Demo>) {
    let r = &sim.recorder;
    let last = |name: &str| r.last(name).unwrap_or(f64::NAN);
    let millions = |name: &str| format!("${:.1}M", last(name) / 1e6);
    println!(
        "{:<12} {:>11.0} {:>9.0} {:>11} {:>11} {:>11} {:>8.3} {:>5.1}%",
        r.date(r.len() - 1).to_string(),
        last("households"),
        last("particles"),
        millions("money.households"),
        millions("money.producers"),
        millions("money.government"),
        last("wage.mean"),
        last("tax_rate") * 100.0
    );
}

/// Prints the transaction-flow matrix of the last complete year: rows are
/// flows, columns sectors, in millions of dollars. Each row sums to zero
/// (every payment is someone's receipt); each column sum is that sector's
/// net lending.
fn print_flow_matrix(sim: &Sim<Demo>) {
    let year = sim.date().year() - 1;
    let Some(matrix) = sim.yearly_flows.get(&year) else {
        return;
    };
    let sectors = sim.kernel.ledger.sectors();
    let m = |x: Money| format!("{:.1}", x.dollars() / 1e6);
    println!("Transaction flows in {year}, $ millions (+ received, − paid)");
    print!("{:<22}", "");
    for s in sectors {
        print!(" {:>14}", s.to_string());
    }
    println!(" {:>8}", "row sum");
    for &flow in Flow::ALL {
        if (0..sectors.len()).all(|s| matrix.get(flow, s).is_zero()) {
            continue;
        }
        print!("{:<22}", flow.label());
        for s in 0..sectors.len() {
            print!(" {:>14}", m(matrix.get(flow, s)));
        }
        println!(" {:>8}", m(matrix.row_sum(flow)));
    }
    print!("{:<22}", "net lending");
    for s in 0..sectors.len() {
        print!(" {:>14}", m(matrix.column_sum(s)));
    }
    println!();
}

fn grid(scenario_path: PathBuf, csv: Option<PathBuf>) -> Result<()> {
    let scenario = Scenario::load(&scenario_path)?;
    let started = Instant::now();
    let world = load_world(&scenario)?;
    let grid = &world.grid;
    let elapsed = started.elapsed();

    let areas: Vec<f64> = grid.indices().map(|i| grid.area_km2(i)).collect();
    let min = areas.iter().copied().fold(f64::INFINITY, f64::min);
    let max = areas.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let edge_cells = grid
        .indices()
        .filter(|&i| grid.neighbors(i).len() < 6)
        .count();
    let pentagons = grid.indices().filter(|&i| grid.h3(i).is_pentagon()).count();

    println!("{}", scenario.name);
    let from = if world.base.is_some() {
        "processed data (land in 1850 or 1900 counties)"
    } else {
        "the rough outline"
    };
    println!("  cells from      {from}");
    println!("  resolution      {}", grid.resolution());
    println!("  cells           {}", grid.len());
    println!("  total area      {:.0} km²", grid.total_area_km2());
    println!("  cell area       {min:.0} – {max:.0} km²");
    println!("  edge cells      {edge_cells} (fewer than 6 neighbors in the grid)");
    println!("  pentagons       {pentagons}");
    println!("  loaded in       {:.1} ms", elapsed.as_secs_f64() * 1000.0);

    if let Some(path) = csv {
        let file =
            std::fs::File::create(&path).with_context(|| format!("creating {}", path.display()))?;
        let mut out = BufWriter::new(file);
        writeln!(out, "h3,lat,lng,area_km2,neighbors")?;
        for i in grid.indices() {
            let c = grid.center(i);
            writeln!(
                out,
                "{},{:.5},{:.5},{:.2},{}",
                grid.h3(i),
                c.lat(),
                c.lng(),
                grid.area_km2(i),
                grid.neighbors(i).len()
            )?;
        }
        out.flush()?;
        println!("  wrote           {}", path.display());
    }
    Ok(())
}

/// Loads the map and base data, printing why base data is missing if the
/// scenario expects some.
fn load_world(scenario: &Scenario) -> Result<World> {
    let world = scenario.load_world()?;
    if let Some(notice) = &world.notice {
        eprintln!("note: {notice}");
    }
    Ok(world)
}

fn data(scenario_path: PathBuf, variable: &str) -> Result<()> {
    let scenario = Scenario::load(&scenario_path)?;
    let started = Instant::now();
    let world = load_world(&scenario)?;
    let elapsed = started.elapsed();
    let base = world
        .base
        .as_ref()
        .ok_or_else(|| anyhow!("no base data for this scenario"))?;
    let cells = &base.cells;
    println!(
        "{}: {} cells, {} variables for {} (loaded in {:.0} ms)",
        scenario.name,
        cells.n_cells(),
        cells.variables().len(),
        cells.year(),
        elapsed.as_secs_f64() * 1000.0
    );
    println!();
    println!(
        "{:<28} {:>18} {:<12} {:>7}  quality",
        "variable", "total or mean", "unit", "cells"
    );
    for var in cells.variables() {
        let info = &var.info;
        let summary = match info.kind {
            VarKind::Extensive => var.total(),
            // A weighted mean over the whole map: one region holding every cell.
            _ => weighted_mean(&var.values, cells.weights(var)),
        };
        let mut qualities: Vec<Quality> =
            var.provenance.iter().flatten().map(|p| p.quality).collect();
        qualities.sort();
        qualities.dedup();
        let quality: Vec<&str> = qualities.iter().map(|q| q.label()).collect();
        println!(
            "{:<28} {:>18} {:<12} {:>7}  {}",
            info.label,
            number(summary, info.kind),
            info.unit,
            var.cells_with_data(),
            quality.join(", ")
        );
    }

    let var = cells
        .get(variable)
        .ok_or_else(|| anyhow!("no data for variable {variable:?}"))?;
    let values = base.regions.aggregate(cells, var);
    let counts = base.regions.cell_counts();
    let mut rows: Vec<_> = base.regions.iter().collect();
    // Largest first; regions without data (NaN) last.
    let key = |r: RegionIdx| {
        let v = values[r.index()];
        if v.is_nan() { f64::NEG_INFINITY } else { v }
    };
    rows.sort_by(|a, b| key(b.0).total_cmp(&key(a.0)));
    println!();
    println!("{} by region ({}):", var.info.label, var.info.unit);
    for (idx, region) in rows {
        let v = values[idx.index()];
        let shown = if v.is_nan() {
            "–".to_owned()
        } else {
            number(v, var.info.kind)
        };
        println!(
            "  {:<28} {:>16}  {:>4} cells",
            region.name,
            shown,
            counts[idx.index()]
        );
    }
    Ok(())
}

fn weighted_mean(values: &[f64], weights: Option<&[f64]>) -> f64 {
    let (mut sum, mut weight) = (0.0, 0.0);
    for (i, &v) in values.iter().enumerate() {
        let w = weights.map_or(1.0, |w| w[i]);
        if !v.is_nan() && !w.is_nan() {
            sum += v * w;
            weight += w;
        }
    }
    sum / weight
}

/// Totals as whole numbers with thousands separators (`1,234,568`); means
/// and shares with three decimals.
fn number(v: f64, kind: VarKind) -> String {
    if kind != VarKind::Extensive {
        return format!("{v:.3}");
    }
    let digits = format!("{:.0}", v.abs());
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if v < 0.0 { format!("-{out}") } else { out }
}
