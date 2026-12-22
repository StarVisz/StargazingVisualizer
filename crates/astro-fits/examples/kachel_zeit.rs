//! Misst, wie schnell Kacheln aus einer FITS-Datei kommen. Öffnet die Datei nur lesend.
//!
//!   cargo run --release -p astro-fits --example kachel_zeit -- <Datei.fit>

use astro_fits::{FitsImage, overview_level, tile_grid};
use rayon::prelude::*;
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("Pfad zur FITS-Datei fehlt")?;
    let started = Instant::now();
    let image = FitsImage::open(std::path::Path::new(&path))?;
    let layout = *image.layout();
    println!("{} x {} x {}, geöffnet in {:?}", layout.width, layout.height, layout.channels, started.elapsed());

    let top = overview_level(layout.width, layout.height, 2048);
    let (columns, rows) = tile_grid(layout.width, layout.height, top);
    for round in 1..=2 {
        let started = Instant::now();
        let bytes: usize = (0..columns * rows)
            .into_par_iter()
            .map(|index| {
                let mut out = Vec::new();
                image.read_tile_le(top, index % columns, index / columns, &mut out).map(|_| out.len())
            })
            .collect::<Result<Vec<_>, _>>()?
            .iter()
            .sum();
        println!(
            "Übersicht Stufe {top} ({columns} x {rows} Kacheln, {:.1} MB), Durchgang {round}: {:?}",
            bytes as f64 / 1e6,
            started.elapsed()
        );
    }

    let (columns, rows) = tile_grid(layout.width, layout.height, 0);
    let mut out = Vec::new();
    for (x, y) in [(columns / 2, rows / 2), (columns / 2 + 1, rows / 2), (columns - 1, rows - 1)] {
        let started = Instant::now();
        let info = image.read_tile_le(0, x, y, &mut out)?;
        println!("Stufe 0, Kachel ({x}, {y}) {} x {}: {:?}", info.width, info.height, started.elapsed());
    }
    Ok(())
}
