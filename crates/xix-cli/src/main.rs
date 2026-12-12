//! `xix`: the headless command-line runner.
//!
//! For now it only inspects the map grid. Phase 2 adds `xix run` to simulate a
//! scenario without the UI, and Phase 8 parameter sweeps.

use std::io::{BufWriter, Write};
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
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
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Grid { scenario, csv } => grid(scenario, csv),
    }
}

fn grid(scenario_path: PathBuf, csv: Option<PathBuf>) -> Result<()> {
    let scenario = Scenario::load(&scenario_path)?;
    let started = std::time::Instant::now();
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
