//! Baut die Galaxien-Datei aus einer geladenen NED-LVS-FITS-Datei und sucht um eine Himmelsposition.
//!
//! `cargo run --release -p astro-galaxies --example bauen -- <NEDLVS.fits> <galaxien.db> [ra dec radius]`

use astro_galaxies::{GalaxyCatalog, NedLvsBuilder};
use std::io::Read;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(source), Some(target)) = (args.first(), args.get(1)) else {
        eprintln!("Aufruf: bauen <NEDLVS.fits> <galaxien.db> [ra dec radius]");
        return;
    };
    let started = Instant::now();
    let mut file = std::fs::File::open(source).expect("FITS-Datei");
    let mut builder = NedLvsBuilder::new(std::path::Path::new(target), "2026-04-24").expect("Bau beginnen");
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let read = file.read(&mut buffer).expect("lesen");
        if read == 0 {
            break;
        }
        builder.push(&buffer[..read]).expect("Stück verarbeiten");
    }
    let stats = builder.finish().expect("Bau abschließen");
    println!(
        "Gebaut in {:.1} s: {} Zeilen gelesen, {} übernommen, {:.1} MB ({:.0} Bytes je Zeile)",
        started.elapsed().as_secs_f64(),
        stats.rows_read,
        stats.rows_kept,
        stats.bytes as f64 / 1e6,
        stats.bytes as f64 / stats.rows_kept.max(1) as f64
    );

    let catalog = GalaxyCatalog::open(std::path::Path::new(target)).expect("öffnen");
    let parse = |index: usize, default: f64| args.get(index).and_then(|v| v.parse().ok()).unwrap_or(default);
    let (ra, dec, radius) = (parse(2, 10.6847), parse(3, 41.2690), parse(4, 2.0));
    let started = Instant::now();
    let found = catalog.cone(ra, dec, radius).expect("Kegelsuche");
    println!(
        "{} Objekte in {radius}° um ({ra}, {dec}) in {:.1} ms",
        found.len(),
        started.elapsed().as_secs_f64() * 1000.0
    );
    let with_z = found.iter().filter(|galaxy| galaxy.z.is_some()).count();
    let max_z = found.iter().filter_map(|galaxy| galaxy.z).fold(f64::NEG_INFINITY, f64::max);
    println!("davon mit z: {with_z}, größtes z: {max_z:.4}");
    for galaxy in found.iter().take(12) {
        println!(
            "  {:<32} {:>9.4} {:>9.4} z={:<9} {:>6} Ks={:?}",
            galaxy.name,
            galaxy.ra,
            galaxy.dec,
            galaxy.z.map_or("-".into(), |z| format!("{z:.5}")),
            galaxy.kind,
            galaxy.mag_ks
        );
    }
}
