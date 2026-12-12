//! `xix`: the headless command-line runner.
//!
//! - `xix grid` inspects a scenario's hex grid.
//! - `xix run` simulates a scenario without the UI (for now the Phase 2 toy
//!   economy) and can write the results to CSV.

use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use xix_core::demo::Demo;
use xix_core::{Date, Flow, Money, Sim};
use xix_data::Scenario;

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
    let mut sim = scenario.build_demo()?;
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

    println!(
        "{}: toy economy (synthetic population, not calibrated)",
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
    let grid = scenario.build_grid()?;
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
    println!("  resolution      {}", grid.resolution());
    println!("  cells           {}", grid.len());
    println!("  total area      {:.0} km²", grid.total_area_km2());
    println!("  cell area       {min:.0} – {max:.0} km²");
    println!("  edge cells      {edge_cells} (fewer than 6 neighbors in the grid)");
    println!("  pentagons       {pentagons}");
    println!("  built in        {:.1} ms", elapsed.as_secs_f64() * 1000.0);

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
