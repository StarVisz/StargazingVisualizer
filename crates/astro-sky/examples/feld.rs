//! Zeigt, was die Feldabfrage für ein Bild liefert, und misst die Zeit. Liest nur den Dateikopf.
//!
//!   cargo run --release -p astro-sky --example feld -- <Katalogordner> <Bild.fit>

use astro_fits::FitsImage;
use astro_sky::{Catalog, FieldLimits, Wcs};
use std::path::Path;
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let folder = args.next().ok_or("Katalogordner fehlt")?;
    let image = args.next().ok_or("Bild fehlt")?;
    let started = Instant::now();
    let catalog = Catalog::open(Path::new(&folder))?;
    println!("Katalog geöffnet in {:?}", started.elapsed());

    let fits = FitsImage::open(Path::new(&image))?;
    let wcs = Wcs::from_header(fits.header(), fits.layout()).ok_or("Bild hat keine Himmelskoordinaten")?;
    let (w, h) = wcs.field_deg();
    println!("Bildfeld {w:.2}° x {h:.2}°, {:.2}″/px", wcs.scale_arcsec());

    let mut field = Default::default();
    for round in 1..=3 {
        let started = Instant::now();
        field = catalog.field(&wcs, FieldLimits::default())?;
        println!("Durchgang {round}: {:?}", started.elapsed());
    }
    let astro_sky::Field { objects, stars } = field;
    println!("\n{} Objekte, die ersten 30:", objects.len());
    for object in objects.iter().take(30) {
        let s = &object.summary;
        println!(
            "{:6.1}  {:<14} {:<28} {:<22} Größe {:>12} Umrisse {}",
            object.base_score,
            s.code,
            s.name.as_deref().unwrap_or("-"),
            s.kind_label,
            s.size_arcmin.map(|(a, b)| format!("{a:.1}′x{b:.1}′")).unwrap_or_default(),
            object.outlines.iter().map(Vec::len).sum::<usize>()
        );
    }
    let mut kinds = std::collections::BTreeMap::<&str, usize>::new();
    for object in &objects {
        *kinds.entry(object.summary.kind_label).or_default() += 1;
    }
    println!("\nArten: {kinds:?}");
    println!("\n{} Sterne, die ersten 15:", stars.len());
    for star in stars.iter().take(15) {
        println!(
            "{:6.1}  {:<12} mag {:>5}  {}",
            star.base_score,
            star.name,
            star.magnitude.map(|m| format!("{m:.1}")).unwrap_or_default(),
            star.designations.join(", ")
        );
    }
    Ok(())
}
