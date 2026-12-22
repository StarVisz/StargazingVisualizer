//! Öffnet eine Kartendatei, nennt ihren Kopf und liest alle Kacheln bis zu einer Zoomstufe (nur lesend).
//!
//! `cargo run --release -p astro-map --example karte_pruefen -- <Datei> [Zoomstufe]`

use astro_map::{MapFile, TileKey};
use std::path::PathBuf;
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let path = PathBuf::from(args.next().ok_or("Datei fehlt")?);
    let zoom: u8 = args.next().and_then(|text| text.to_str()?.parse().ok()).unwrap_or(10);
    let start = Instant::now();
    let map = MapFile::open(&path)?;
    println!("{:?}, geöffnet in {:?}", map.info(), start.elapsed());
    let [west, south, east, north] = map.info().bounds;
    let (mut found, mut bytes, start) = (0u32, 0usize, Instant::now());
    for z in map.info().min_zoom..=map.info().max_zoom.min(zoom) {
        let side = f64::from(1u32 << z);
        let column = |lon: f64| ((lon + 180.0) / 360.0 * side) as u32;
        let row = |lat: f64| ((1.0 - lat.to_radians().tan().asinh() / std::f64::consts::PI) / 2.0 * side) as u32;
        for x in column(west)..=column(east) {
            for y in row(north)..=row(south) {
                if let Some(tile) = map.tile(TileKey { z, x, y })? {
                    found += 1;
                    bytes += tile.len();
                }
            }
        }
    }
    println!("{found} Kacheln, entpackt {bytes} Bytes, in {:?}", start.elapsed());
    Ok(())
}
