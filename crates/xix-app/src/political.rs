//! The political map: one color per region, never the same as a neighbor's.

use std::collections::BTreeSet;

use eframe::egui::Color32;
use xix_core::Grid;
use xix_core::base::{Region, RegionKind, Regions};

use crate::colors;

/// Which kinds of region get a political color; the others get neutral fills.
fn colored(kind: RegionKind) -> bool {
    matches!(
        kind,
        RegionKind::State | RegionKind::Territory | RegionKind::District
    )
}

/// A color slot for each region, so that regions sharing a border never
/// share a slot.
///
/// This is graph coloring, done greedily in the "DSatur" order: next comes
/// the region whose neighbors already use the most different slots (the
/// hardest to fit), and it takes a slot none of them uses: the least used so
/// far, so all six colors appear instead of the three or four the 1850 map
/// strictly needs. If a region's neighbors ever used all six, slots would
/// repeat; a map of states never comes close.
pub fn color_slots(grid: &Grid, regions: &Regions) -> Vec<usize> {
    let n = regions.len();
    // `BTreeSet` keeps the neighbor sets sorted, so the order (and so the
    // colors) are the same on every run.
    let mut adjacent = vec![BTreeSet::new(); n];
    for a in grid.indices() {
        let Some(ra) = regions.of(a) else { continue };
        if !colored(regions.get(ra).kind) {
            continue;
        }
        for &b in grid.neighbors(a) {
            if let Some(rb) = regions.of(b)
                && rb != ra
                && colored(regions.get(rb).kind)
            {
                adjacent[ra.index()].insert(rb.index());
            }
        }
    }

    const NONE: usize = usize::MAX;
    let mut slot = vec![NONE; n];
    for _ in 0..n {
        let used_by_neighbors = |r: usize| -> BTreeSet<usize> {
            adjacent[r]
                .iter()
                .map(|&q| slot[q])
                .filter(|&s| s != NONE)
                .collect()
        };
        // Most-constrained first; ties go to the region with more neighbors,
        // then to the lower index (`Reverse` turns "max" into "min" there).
        let Some(next) = (0..n).filter(|&r| slot[r] == NONE).max_by_key(|&r| {
            (
                used_by_neighbors(r).len(),
                adjacent[r].len(),
                std::cmp::Reverse(r),
            )
        }) else {
            break;
        };
        let taken = used_by_neighbors(next);
        let mut counts = [0usize; colors::POLITICAL_SLOTS];
        for &s in slot.iter().filter(|&&s| s != NONE) {
            counts[s] += 1;
        }
        // `min_by_key` keeps the first of equal keys: the lowest slot.
        slot[next] = (0..colors::POLITICAL_SLOTS)
            .filter(|s| !taken.contains(s))
            .min_by_key(|&s| counts[s])
            .unwrap_or(0);
    }
    slot
}

/// A region's fill: its slot's color for states and the District, a paler
/// tint for territories (governed from Washington, not yet states), and
/// neutral fills for unorganized and foreign land.
pub fn region_color(region: &Region, slot: usize, dark_mode: bool) -> Color32 {
    let background = if dark_mode {
        Color32::from_gray(0x1b)
    } else {
        Color32::WHITE
    };
    match region.kind {
        RegionKind::State | RegionKind::District => colors::political(slot),
        RegionKind::Territory => colors::blend(colors::political(slot), background, 0.5),
        RegionKind::Unorganized => colors::unorganized(dark_mode),
        RegionKind::Foreign => colors::no_data(dark_mode),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xix_core::base::RegionIdx;
    use xix_core::h3o::{LatLng, Resolution};

    #[test]
    fn neighbors_never_share_a_color() {
        // A ring of cells around one center: seven regions, each touching
        // the center and two others.
        let home = LatLng::new(38.6, -90.2).unwrap().to_cell(Resolution::Four);
        let mut cells: Vec<_> = home.grid_disk::<Vec<_>>(1);
        cells.sort();
        let grid = Grid::from_cells(cells).unwrap();
        let regions = Regions::new(
            (0..grid.len())
                .map(|i| Region {
                    id: i.to_string(),
                    name: i.to_string(),
                    kind: RegionKind::State,
                })
                .collect(),
            (0..grid.len()).map(|i| Some(RegionIdx(i as u16))).collect(),
        );
        let slots = color_slots(&grid, &regions);
        for a in grid.indices() {
            for &b in grid.neighbors(a) {
                assert_ne!(slots[a.index()], slots[b.index()], "{a:?} and {b:?}");
            }
        }
        // Seven regions, six colors, spread: every color is used.
        let mut used = slots.clone();
        used.sort();
        used.dedup();
        assert_eq!(used.len(), colors::POLITICAL_SLOTS, "{slots:?}");
    }

    /// On the real 1850 map, where the ETL has been run: no two neighboring
    /// states or territories share a color, and there are slots to spare.
    #[test]
    fn real_1850_neighbors_differ() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let scenario = xix_data::Scenario::load(root.join("scenarios/us1850.toml")).unwrap();
        let world = scenario.load_world().unwrap();
        let Some(base) = world.base else {
            eprintln!("skipped: no processed data (run `uv run xixetl build`)");
            return;
        };
        let (grid, regions) = (&world.grid, &base.regions);
        let slots = color_slots(grid, regions);
        for a in grid.indices() {
            for &b in grid.neighbors(a) {
                if let (Some(ra), Some(rb)) = (regions.of(a), regions.of(b))
                    && ra != rb
                    && colored(regions.get(ra).kind)
                    && colored(regions.get(rb).kind)
                {
                    assert_ne!(
                        slots[ra.index()],
                        slots[rb.index()],
                        "{} and {}",
                        regions.get(ra).name,
                        regions.get(rb).name
                    );
                }
            }
        }
        let mut counts = [0; colors::POLITICAL_SLOTS];
        for (idx, region) in regions.iter() {
            if colored(region.kind) {
                counts[slots[idx.index()]] += 1;
            }
        }
        eprintln!("regions per color: {counts:?}");
        assert!(counts.iter().all(|&n| n > 0), "every color used");
    }
}
