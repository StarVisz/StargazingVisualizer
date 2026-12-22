//! Prüft die kuratierte Zielliste gegen die echten Objektkataloge und meldet Auffälligkeiten.
//!
//!   cargo run --release -p astro-sky --example ziele -- <Katalogordner>

use astro_plan::{FilterChoice, TargetClass};
use astro_sky::{Catalog, names};
use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

const TARGETS_CSV: &str = include_str!("../data/ziele.csv");

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = std::env::args().nth(1).ok_or("Katalogordner fehlt")?;
    let catalog = Catalog::open(Path::new(&folder))?;

    let started = Instant::now();
    let plan = catalog.plan_targets();
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;

    println!("Bezeichnung\tName\tArt\tFilter\tKlasse\tRA\tDec\tGröße\tHelligkeit");
    for target in &plan.targets {
        let obj = &target.object;
        let size = obj
            .size_arcmin
            .map(|(major, minor)| format!("{major:.1}′x{minor:.1}′"))
            .unwrap_or_else(|| "-".to_owned());
        let mag = obj
            .magnitude
            .map(|m| format!("{m:.1}"))
            .unwrap_or_else(|| "-".to_owned());
        println!(
            "{}\t{}\t{}\t{}\t{}\t{:.3}°\t{:+.3}°\t{}\t{}",
            obj.code,
            obj.name.as_deref().unwrap_or("-"),
            obj.kind_label,
            filter_label(target.filter),
            class_label(target.class),
            obj.ra,
            obj.dec,
            size,
            mag,
        );
    }

    // 1. Unbekannte Bezeichnungen
    println!("\n1. Unbekannte Bezeichnungen ({}):", plan.unresolved.len());
    if plan.unresolved.is_empty() {
        println!("  keine");
    } else {
        for code in &plan.unresolved {
            println!("  {code}");
        }
    }

    // 2. Zeilen, deren Katalogobjekt schon durch eine frühere Zeile vertreten ist
    let mut seen: HashMap<String, &str> = HashMap::new();
    let mut csv_names: HashMap<String, &str> = HashMap::new();
    let mut duplicates: Vec<(&str, &str, String, String)> = Vec::new();
    for raw_line in TARGETS_CSV.lines().skip(1) {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split(';');
        let code = parts.next().map(str::trim).unwrap_or("");
        let _filter = parts.next();
        let _class = parts.next();
        let csv_name = parts.next().map(str::trim).unwrap_or("");
        if code.is_empty() {
            continue;
        }
        if let Some(obj) = catalog.resolve(code) {
            let key = object_key(&obj.id, &obj.code);
            if let Some(&first_code) = seen.get(&key) {
                duplicates.push((code, first_code, obj.id, obj.code));
            } else {
                seen.insert(key.clone(), code);
                if !csv_name.is_empty() {
                    csv_names.insert(key, csv_name);
                }
            }
        }
    }
    println!("\n2. Doppelte Katalogobjekte ({}):", duplicates.len());
    if duplicates.is_empty() {
        println!("  keine");
    } else {
        for (code, first_code, id, catalog_code) in &duplicates {
            println!("  {code} -> bereits durch {first_code} vertreten ({id}, {catalog_code})");
        }
    }

    // 3. Ziele unter −30° Deklination
    let too_south: Vec<_> = plan.targets.iter().filter(|t| t.object.dec < -30.0).collect();
    println!("\n3. Ziele unter -30° Deklination ({}):", too_south.len());
    if too_south.is_empty() {
        println!("  keine");
    } else {
        for target in &too_south {
            println!("  {} ({:+.2}°)", target.object.code, target.object.dec);
        }
    }

    // 4. Ziele ohne Größe oder kleiner als 1′
    let bad_size: Vec<_> = plan
        .targets
        .iter()
        .filter(|t| t.object.size_arcmin.is_none_or(|(major, _)| !major.is_finite() || major < 1.0))
        .collect();
    println!("\n4. Ziele ohne Größe oder kleiner als 1′ ({}):", bad_size.len());
    if bad_size.is_empty() {
        println!("  keine");
    } else {
        for target in &bad_size {
            let size = target
                .object
                .size_arcmin
                .map(|(a, b)| format!("{a:.2}′x{b:.2}′"))
                .unwrap_or_else(|| "fehlt".to_owned());
            println!("  {} ({}, Größe: {size})", target.object.code, target.object.kind_label);
        }
    }

    // 5. Filter, der nicht zur Objektart passt
    let wrong_filter: Vec<_> = plan
        .targets
        .iter()
        .filter(|t| {
            matches!(
                (t.object.kind, t.filter),
                ("galaxy" | "globular-cluster" | "open-cluster", FilterChoice::Lp)
                    | ("planetary-nebula", FilterChoice::IrCut)
            )
        })
        .collect();
    println!("\n5. Unpassender Filter zur Objektart ({}):", wrong_filter.len());
    if wrong_filter.is_empty() {
        println!("  keine");
    } else {
        for target in &wrong_filter {
            println!(
                "  {} ({}, Filter {})",
                target.object.code,
                target.object.kind_label,
                filter_label(target.filter)
            );
        }
    }

    // 6. Ziele ohne deutschen Namen (nur zur Ansicht)
    let without_german_name: Vec<_> = plan
        .targets
        .iter()
        .filter(|t| {
            let obj = &t.object;
            let in_de_csv = names::german_name_for(
                std::iter::once(obj.code.as_str()).chain(obj.aliases.iter().map(String::as_str)),
            )
            .is_some();
            if in_de_csv {
                return false;
            }
            let key = object_key(&obj.id, &obj.code);
            let from_targets_csv = csv_names
                .get(&key)
                .is_some_and(|&name| obj.name.as_deref() == Some(name));
            !from_targets_csv
        })
        .collect();
    println!("\n6. Ziele ohne deutschen Namen ({}):", without_german_name.len());
    if without_german_name.is_empty() {
        println!("  keine");
    } else {
        for target in &without_german_name {
            let obj = &target.object;
            match obj.name.as_deref() {
                Some(english) => println!("  {} ({}, engl.: {english})", obj.code, obj.kind_label),
                None => println!("  {} ({})", obj.code, obj.kind_label),
            }
        }
    }

    // 7. Anzahl je Stunde der Rektaszension und je Klasse
    let mut by_hour = [0usize; 24];
    let mut clusters = 0usize;
    let mut bright = 0usize;
    let mut faint = 0usize;
    for target in &plan.targets {
        if target.object.ra.is_finite() {
            let ra = target.object.ra.rem_euclid(360.0);
            let hour = ((ra / 15.0).floor() as usize).min(23);
            by_hour[hour] += 1;
        }
        match target.class {
            TargetClass::Cluster => clusters += 1,
            TargetClass::Bright => bright += 1,
            TargetClass::Faint => faint += 1,
        }
    }
    println!("\n7. Anzahl je Stunde der Rektaszension und je Klasse:");
    for (hour, count) in by_hour.iter().enumerate() {
        println!("  {hour:02}h: {count}");
    }
    let winter: usize = by_hour[3..9].iter().sum();
    let spring: usize = by_hour[9..15].iter().sum();
    let summer: usize = by_hour[15..21].iter().sum();
    let autumn: usize = by_hour[21..24].iter().sum::<usize>() + by_hour[0..3].iter().sum::<usize>();
    println!("  Jahreszeiten: Winter (03-09h) {winter}, Frühling (09-15h) {spring}, Sommer (15-21h) {summer}, Herbst (21-03h) {autumn}");
    println!("  Klassen: haufen {clusters}, hell {bright}, schwach {faint}, gesamt {}", plan.targets.len());

    // 8. Dauer von plan_targets in Millisekunden
    println!(
        "\n8. Dauer von plan_targets: {elapsed_ms:.2} ms ({} Ziele, {} unbekannt)",
        plan.targets.len(),
        plan.unresolved.len()
    );

    Ok(())
}

fn object_key(id: &str, code: &str) -> String {
    if id.is_empty() {
        format!("code:{code}")
    } else {
        format!("id:{id}")
    }
}

fn filter_label(filter: FilterChoice) -> &'static str {
    match filter {
        FilterChoice::Lp => "LP",
        FilterChoice::IrCut => "IRCUT",
    }
}

fn class_label(class: TargetClass) -> &'static str {
    match class {
        TargetClass::Cluster => "haufen",
        TargetClass::Bright => "hell",
        TargetClass::Faint => "schwach",
    }
}
