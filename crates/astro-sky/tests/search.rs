use astro_sky::{Catalog, HitKind};
use std::path::PathBuf;
use std::time::Instant;

#[test]
fn real_catalog_search_finds_expected_targets_quickly() {
    let folder = match std::env::var("STARGAZING_KATALOGE") {
        Ok(value) if !value.trim().is_empty() => PathBuf::from(value),
        _ => {
            println!("STARGAZING_KATALOGE nicht gesetzt, Such-Test übersprungen.");
            return;
        }
    };

    let catalog = Catalog::open(&folder).expect("Kataloge in STARGAZING_KATALOGE nicht lesbar");
    let ic5070 = catalog.resolve("IC 5070").expect("IC 5070 fehlt im Katalog");
    let m31 = catalog.resolve("M 31").expect("M 31 fehlt im Katalog");

    let run = |query: &str| {
        let started = Instant::now();
        let hits = catalog.search(query, 10);
        let elapsed = started.elapsed();
        let elapsed_ms = elapsed.as_secs_f64() * 1000.0;
        let first = hits
            .first()
            .map(|hit| format!("{} ({:?})", hit.label, hit.kind))
            .unwrap_or_else(|| "-".to_owned());
        println!("Suche {query:?}: {} Treffer in {elapsed_ms:.1} ms, erster: {first}", hits.len());
        assert!(elapsed.as_millis() < 200, "Suche nach {query:?} zu langsam: {elapsed_ms:.1} ms");
        hits
    };

    let pelikan = run("Pelikan");
    assert!(!pelikan.is_empty(), "Pelikan lieferte keine Treffer");
    assert_eq!(pelikan[0].kind, HitKind::Object);
    assert_eq!(pelikan[0].label, "Pelikannebel");
    assert_eq!(pelikan[0].object_id.as_deref(), Some(ic5070.id.as_str()));

    let vega = run("Vega");
    assert!(!vega.is_empty(), "Vega lieferte keine Treffer");
    assert_eq!(vega[0].kind, HitKind::Star, "Erster Treffer für Vega war: {:?}", vega[0]);
    assert_eq!(vega[0].label, "Vega");
    assert_eq!(vega[0].object_id, None);
    assert!(
        vega[0].detail.starts_with("Stern · ") && vega[0].detail.ends_with("Leier"),
        "Unerwartetes Detail für Vega: {}",
        vega[0].detail
    );

    let andromeda = run("M 31");
    assert!(!andromeda.is_empty(), "M 31 lieferte keine Treffer");
    assert_eq!(andromeda[0].kind, HitKind::Object);
    assert_eq!(andromeda[0].label, "Andromedagalaxie");
    assert_eq!(andromeda[0].object_id.as_deref(), Some(m31.id.as_str()));

    let schwan = run("Schwan");
    assert!(!schwan.is_empty(), "Schwan lieferte keine Treffer");
    assert_eq!(schwan[0].kind, HitKind::Constellation);
    assert_eq!(schwan[0].label, "Schwan");
    assert_eq!(schwan[0].detail, "Sternbild · Cygnus");
    assert_eq!(schwan[0].object_id, None);
}
