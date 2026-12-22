use astro_sky::{Catalog, FieldLimits, Wcs, separation_deg};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Instant;

fn pelican_wcs() -> Wcs {
    Wcs {
        width: 2160,
        height: 3840,
        crval: [312.75, 44.37],
        crpix: [1080.5, 1920.5],
        cd: [[-0.001022, 0.0], [0.0, 0.001022]],
        sip: None,
        top_down: false,
    }
}

#[test]
fn pelican_field_returns_objects_outlines_and_stars() {
    let folder = match std::env::var("STARGAZING_KATALOGE") {
        Ok(value) if !value.trim().is_empty() => PathBuf::from(value),
        _ => {
            println!("STARGAZING_KATALOGE nicht gesetzt, Feldabfrage-Test übersprungen.");
            return;
        }
    };

    let catalog = Catalog::open(&folder).expect("Kataloge in STARGAZING_KATALOGE nicht lesbar");
    let wcs = pelican_wcs();

    let started = Instant::now();
    let field = catalog.field(&wcs, FieldLimits::default()).expect("Feldabfrage fehlgeschlagen");
    let elapsed = started.elapsed();
    let elapsed_ms = elapsed.as_secs_f64() * 1000.0;
    println!(
        "Pelikan-Feldabfrage: {} Objekte, {} Sterne in {elapsed_ms:.1} ms",
        field.objects.len(),
        field.stars.len()
    );
    assert!(elapsed.as_millis() < 200, "Feldabfrage zu langsam: {elapsed_ms:.1} ms");

    let pelican = field
        .objects
        .iter()
        .find(|obj| obj.summary.code == "IC 5070" || obj.summary.aliases.iter().any(|alias| alias == "IC 5070"))
        .expect("IC 5070 fehlt im Pelikan-Feld");
    assert_eq!(pelican.summary.name.as_deref(), Some("Pelikannebel"));

    let north_america = field
        .objects
        .iter()
        .find(|obj| obj.summary.code == "NGC 7000" || obj.summary.aliases.iter().any(|alias| alias == "NGC 7000"))
        .expect("NGC 7000 fehlt trotz Überlappung im Pelikan-Feld");
    assert!(
        !wcs.contains(north_america.summary.ra, north_america.summary.dec),
        "Mitte von NGC 7000 liegt erwartet außerhalb des Bildes"
    );

    for pair in field.objects.windows(2) {
        assert!(
            pair[0].base_score >= pair[1].base_score,
            "Objekte nicht absteigend sortiert: {} ({}) vor {} ({})",
            pair[0].summary.code,
            pair[0].base_score,
            pair[1].summary.code,
            pair[1].base_score
        );
    }

    if folder.join("stars-lite-tycho2.ids.bin").is_file() {
        assert!(!field.stars.is_empty(), "Keine Sterne im Pelikan-Feld gefunden");
    }
    for pair in field.stars.windows(2) {
        assert!(
            pair[0].base_score >= pair[1].base_score,
            "Sterne nicht absteigend sortiert: {} ({}) vor {} ({})",
            pair[0].name,
            pair[0].base_score,
            pair[1].name,
            pair[1].base_score
        );
    }
    for star in &field.stars {
        assert!(
            wcs.contains(star.ra, star.dec),
            "Stern {} ({}, {}) liegt außerhalb des Bildes",
            star.name,
            star.ra,
            star.dec
        );
    }
    for (idx, a) in field.stars.iter().enumerate() {
        for b in &field.stars[idx + 1..] {
            let sep_arcsec = separation_deg((a.ra, a.dec), (b.ra, b.dec)) * 3600.0;
            assert!(
                sep_arcsec >= 2.0,
                "Sterne {} und {} sind nur {sep_arcsec:.2}″ voneinander entfernt",
                a.name,
                b.name
            );
        }
    }

    let mut has_detailed_outline = false;
    for obj in &field.objects {
        for ring in &obj.outlines {
            assert!(ring.len() >= 4 && ring.len() <= 2_000, "Ungültige Umrisslänge: {}", ring.len());
            assert_eq!(ring.first(), ring.last(), "Umriss von {} ist nicht geschlossen", obj.summary.code);
            for &[ra, dec] in ring {
                assert!((0.0..360.0).contains(&ra), "RA außerhalb 0..360: {ra}");
                assert!((-90.0..=90.0).contains(&dec), "Dec außerhalb -90..=90: {dec}");
            }
            if ring.len() > 10 {
                has_detailed_outline = true;
            }
        }
    }
    assert!(has_detailed_outline, "Kein Umriss mit mehr als 10 Punkten im Pelikan-Feld");

    let mirrored_wcs = Wcs { cd: [[0.001022, 0.0], [0.0, 0.001022]], ..wcs };
    assert!(mirrored_wcs.mirrored());
    let mirrored_field = catalog
        .field(&mirrored_wcs, FieldLimits::default())
        .expect("Gespiegelte Feldabfrage fehlgeschlagen");
    let normal_ids: BTreeSet<(&str, &str)> = field
        .objects
        .iter()
        .map(|obj| (obj.summary.id.as_str(), obj.summary.code.as_str()))
        .collect();
    let mirrored_ids: BTreeSet<(&str, &str)> = mirrored_field
        .objects
        .iter()
        .map(|obj| (obj.summary.id.as_str(), obj.summary.code.as_str()))
        .collect();
    assert_eq!(normal_ids, mirrored_ids, "Gespiegeltes WCS findet andere Objekte");
}
