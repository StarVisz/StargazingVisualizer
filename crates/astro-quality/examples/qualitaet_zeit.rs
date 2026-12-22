//! Misst einzelne Aufnahmen und die Zeit dafür (nur lesend).
//!
//! `cargo run --release -p astro-quality --example qualitaet_zeit -- <Datei.fit> [weitere …]`

use astro_quality::{QualityConfig, luminance_plane, measure};
use std::time::Instant;

fn main() {
    let config = QualityConfig::default();
    for arg in std::env::args().skip(1) {
        let path = std::path::Path::new(&arg);
        let started = Instant::now();
        let image = match astro_fits::FitsImage::open(path) {
            Ok(image) => image,
            Err(error) => {
                println!("{arg}: {error}");
                continue;
            }
        };
        let plane = match luminance_plane(&image) {
            Ok(plane) => plane,
            Err(error) => {
                println!("{arg}: {error}");
                continue;
            }
        };
        let read = started.elapsed();
        let measured = Instant::now();
        let quality = measure(&plane, &config);
        let measure_time = measured.elapsed();
        let name = path.file_name().map_or_else(|| arg.clone(), |name| name.to_string_lossy().into_owned());
        println!(
            "{name}: Lesen {:.0} ms, Messen {:.0} ms | Hintergrund {:.5}, Rauschen {:.5}, Sterne {} (gesättigt {}), \
             FWHM {:?}, HFD {:?}, Exzentrizität {:?}, Spuren {}",
            read.as_secs_f64() * 1000.0,
            measure_time.as_secs_f64() * 1000.0,
            quality.background,
            quality.noise,
            quality.stars,
            quality.saturated,
            quality.fwhm,
            quality.hfd,
            quality.eccentricity,
            quality.trails.len(),
        );
        for trail in &quality.trails {
            println!("  Spur ({:.0}, {:.0}) bis ({:.0}, {:.0})", trail.x0, trail.y0, trail.x1, trail.y1);
        }
    }
}
