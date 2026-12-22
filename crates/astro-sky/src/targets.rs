//! Kuratierte Ziele für das Seestar S30 Pro (Bildfeld 2,2° × 3,9°): eine eigene Auswahl aus Bezeichnungen mit Filter
//! und Klasse. Lage, Größe, Helligkeit und Name kommen aus dem Katalog, deshalb steht hier nichts aus fremden Daten.

use crate::{Catalog, ObjectSummary};
use astro_plan::{FilterChoice, TargetClass};
use serde::Serialize;
use std::collections::HashSet;
use std::sync::OnceLock;

const TARGETS_CSV: &str = include_str!("../data/ziele.csv");
const EXPECTED_HEADER: &str = "code;filter;klasse;name;groesse";

static CURATED_ENTRIES: OnceLock<Vec<TargetEntry<'static>>> = OnceLock::new();

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanTarget {
    pub object: ObjectSummary,
    pub filter: FilterChoice,
    pub class: TargetClass,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlanTargets {
    /// In der Reihenfolge der Datei, jedes Katalogobjekt einmal.
    pub targets: Vec<PlanTarget>,
    /// Bezeichnungen aus der Datei, die der Katalog nicht kennt.
    pub unresolved: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
struct TargetEntry<'a> {
    code: &'a str,
    filter: FilterChoice,
    class: TargetClass,
    name: Option<&'a str>,
    size_arcmin: Option<(f32, f32)>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
enum ParseError {
    #[error("Kopfzeile ungültig: erwartet \"code;filter;klasse;name;groesse\", gefunden {found:?}")]
    Header { found: String },
    #[error("Zeile {line}: {reason}")]
    Row { line: usize, reason: RowError },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
enum RowError {
    #[error("erwartet 5 Spalten (code;filter;klasse;name;groesse), gefunden {found}")]
    ColumnCount { found: usize },
    #[error("Bezeichnung fehlt")]
    EmptyCode,
    #[error("unbekannter Filter: {0:?}")]
    UnknownFilter(String),
    #[error("unbekannte Klasse: {0:?}")]
    UnknownClass(String),
    #[error("ungültige Größe: {0:?}")]
    InvalidSize(String),
}

#[derive(Hash, PartialEq, Eq)]
enum DedupKey {
    Id(String),
    Code(String),
}

impl Catalog {
    /// Alle kuratierten Ziele mit ihren Daten aus dem Katalog. Muss mit den echten Katalogen unter 100 ms bleiben.
    pub fn plan_targets(&self) -> PlanTargets {
        self.plan_targets_from(curated_entries())
    }

    fn plan_targets_from(&self, entries: &[TargetEntry<'_>]) -> PlanTargets {
        let mut targets = Vec::with_capacity(entries.len());
        let mut unresolved = Vec::new();
        let mut seen = HashSet::with_capacity(entries.len());

        for entry in entries {
            let Some(mut object) = self.resolve(entry.code) else {
                unresolved.push(entry.code.to_owned());
                continue;
            };
            let key = if object.id.is_empty() {
                // Fallback für künstliche Testkataloge ohne stabile Katalogkennung.
                DedupKey::Code(object.code.clone())
            } else {
                DedupKey::Id(object.id.clone())
            };
            if !seen.insert(key) {
                continue;
            }
            // Der Name aus der Liste ist von Hand gewählt, der Katalog kennt oft nur einen englischen (IC 434: „Flame Nebula“).
            if let Some(name) = entry.name {
                object.name = Some(name.to_owned());
            }
            if let Some(size) = entry.size_arcmin {
                object.size_arcmin = Some(size);
            }
            // Angezeigt wird die Bezeichnung aus der Liste, sie ist geläufiger als manche im Katalog („PN ARO 121“).
            if object.code != entry.code {
                let catalog_code = std::mem::replace(&mut object.code, entry.code.to_owned());
                object.aliases.retain(|alias| alias != entry.code);
                object.aliases.insert(0, catalog_code);
            }
            targets.push(PlanTarget { object, filter: entry.filter, class: entry.class });
        }

        PlanTargets { targets, unresolved }
    }
}

fn curated_entries() -> &'static [TargetEntry<'static>] {
    CURATED_ENTRIES
        .get_or_init(|| {
            // Die eingebettete ziele.csv wird durch Unit-Tests vollständig auf Form und Werte geprüft.
            parse_csv(TARGETS_CSV).expect("eingebettete ziele.csv ist gültig")
        })
        .as_slice()
}

fn parse_csv(csv: &str) -> Result<Vec<TargetEntry<'_>>, ParseError> {
    let mut lines = csv.lines().enumerate();
    let header = lines
        .next()
        .map_or("", |(_, line)| line.trim_start_matches('\u{feff}').trim());
    if header != EXPECTED_HEADER {
        return Err(ParseError::Header { found: header.to_owned() });
    }

    let mut entries = Vec::new();
    for (index, raw_line) in lines {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let entry = parse_line(line).map_err(|reason| ParseError::Row { line: index + 1, reason })?;
        entries.push(entry);
    }
    Ok(entries)
}

fn parse_line(line: &str) -> Result<TargetEntry<'_>, RowError> {
    let mut parts = line.split(';');
    let raw = [parts.next(), parts.next(), parts.next(), parts.next(), parts.next()];
    let extra = parts.count();
    let [Some(code), Some(filter), Some(class), Some(name), Some(size)] = raw else {
        let found = raw.into_iter().flatten().count();
        return Err(RowError::ColumnCount { found });
    };
    if extra > 0 {
        return Err(RowError::ColumnCount { found: 5 + extra });
    }

    let code = code.trim();
    if code.is_empty() {
        return Err(RowError::EmptyCode);
    }
    let filter = match filter.trim() {
        "LP" => FilterChoice::Lp,
        "IRCUT" => FilterChoice::IrCut,
        other => return Err(RowError::UnknownFilter(other.to_owned())),
    };
    let class = match class.trim() {
        "haufen" => TargetClass::Cluster,
        "hell" => TargetClass::Bright,
        "schwach" => TargetClass::Faint,
        other => return Err(RowError::UnknownClass(other.to_owned())),
    };
    let name = match name.trim() {
        "" => None,
        value => Some(value),
    };
    let size_arcmin = match size.trim() {
        "" => None,
        value => Some(parse_size(value)?),
    };

    Ok(TargetEntry { code, filter, class, name, size_arcmin })
}

fn parse_size(raw: &str) -> Result<(f32, f32), RowError> {
    let err = || RowError::InvalidSize(raw.to_owned());
    let (major_str, minor_str) = raw.split_once('x').ok_or_else(err)?;
    if major_str.is_empty()
        || minor_str.is_empty()
        || major_str.chars().any(char::is_whitespace)
        || minor_str.chars().any(char::is_whitespace)
    {
        return Err(err());
    }
    let major: f32 = major_str.parse().map_err(|_| err())?;
    let minor: f32 = minor_str.parse().map_err(|_| err())?;
    if !major.is_finite() || !minor.is_finite() || major <= 0.0 || minor <= 0.0 || major < minor {
        return Err(err());
    }
    Ok((major, minor))
}

#[cfg(test)]
mod tests {
    use super::*;
    use seiza::objects::{ObjectCatalog, ObjectKind, ObjectMetadata, SkyObject};
    use std::path::PathBuf;
    use std::time::Instant;
    use tempfile::TempDir;

    struct TestCatalog {
        // Katalog vor dem Temp-Ordner freigeben, damit Windows die gemappten Dateien löschen kann.
        catalog: Catalog,
        _dir: TempDir,
    }

    fn build_test_catalog(objects: Vec<SkyObject>) -> TestCatalog {
        let dir = tempfile::tempdir().expect("Temp-Ordner anlegen");
        ObjectCatalog::new(objects)
            .write_to(&dir.path().join("objects.bin"))
            .expect("Test-Objektkatalog schreiben");
        let catalog = Catalog::open(dir.path()).expect("Test-Katalog öffnen");
        TestCatalog { catalog, _dir: dir }
    }

    /// Vergleichsform einer Bezeichnung wie in `seiza`, um Schreibvarianten als Duplikate zu erkennen.
    fn normalize_key(code: &str) -> String {
        let compact: String = code
            .chars()
            .filter(|ch| ch.is_alphanumeric())
            .flat_map(char::to_uppercase)
            .collect();
        let number_start = if compact.starts_with("SH2") {
            3
        } else {
            compact
                .char_indices()
                .find_map(|(idx, ch)| ch.is_ascii_digit().then_some(idx))
                .unwrap_or(compact.len())
        };
        if number_start == compact.len() {
            return compact;
        }
        let number_end = compact[number_start..]
            .char_indices()
            .find_map(|(idx, ch)| (!ch.is_ascii_digit()).then_some(number_start + idx))
            .unwrap_or(compact.len());
        let trimmed = compact[number_start..number_end].trim_start_matches('0');
        let number = if trimmed.is_empty() { "0" } else { trimmed };
        format!("{}{}{}", &compact[..number_start], number, &compact[number_end..])
    }

    #[test]
    fn embedded_csv_is_valid_unique_and_in_expected_range() {
        assert!(!TARGETS_CSV.contains('\r'), "ziele.csv muss LF-Zeilenenden haben");
        assert!(!TARGETS_CSV.starts_with('\u{feff}'), "ziele.csv darf kein UTF-8-BOM tragen");

        let entries = parse_csv(TARGETS_CSV).expect("eingebettete ziele.csv muss gültig sein");
        assert!(
            (260..=360).contains(&entries.len()),
            "Erwartet 260 bis 360 Ziele, gefunden {}",
            entries.len()
        );

        let mut seen_raw = HashSet::with_capacity(entries.len());
        let mut seen_norm = HashSet::with_capacity(entries.len());
        for entry in &entries {
            assert!(seen_raw.insert(entry.code), "Doppelte Bezeichnung: {}", entry.code);
            let norm = normalize_key(entry.code);
            assert!(
                seen_norm.insert(norm.clone()),
                "Doppelte Bezeichnung nach Normalisierung: {} ({norm})",
                entry.code
            );
        }

        assert_eq!(curated_entries().len(), entries.len());
    }

    #[test]
    fn embedded_csv_contains_all_required_messiers_and_ngc_5866() {
        let excluded: [u32; 10] = [6, 7, 40, 54, 55, 62, 69, 70, 73, 102];
        let codes: HashSet<&str> = curated_entries().iter().map(|entry| entry.code).collect();

        let mut included_messier = 0usize;
        for number in 1..=110 {
            let code = format!("M {number}");
            if excluded.contains(&number) {
                assert!(!codes.contains(code.as_str()), "{code} darf nicht in ziele.csv stehen");
            } else {
                assert!(codes.contains(code.as_str()), "{code} fehlt in ziele.csv");
                included_messier += 1;
            }
        }
        assert_eq!(included_messier, 100);
        assert!(codes.contains("NGC 5866"), "NGC 5866 (statt M 102) fehlt in ziele.csv");
    }

    #[test]
    fn parse_line_handles_optional_fields_and_rejects_broken_input() {
        assert_eq!(
            parse_line("M 42;LP;hell;;"),
            Ok(TargetEntry {
                code: "M 42",
                filter: FilterChoice::Lp,
                class: TargetClass::Bright,
                name: None,
                size_arcmin: None,
            })
        );
        assert_eq!(
            parse_line("Sh2-240;LP;schwach;Spaghettinebel;"),
            Ok(TargetEntry {
                code: "Sh2-240",
                filter: FilterChoice::Lp,
                class: TargetClass::Faint,
                name: Some("Spaghettinebel"),
                size_arcmin: None,
            })
        );
        assert_eq!(
            parse_line("IC 1805;LP;hell;;150x120"),
            Ok(TargetEntry {
                code: "IC 1805",
                filter: FilterChoice::Lp,
                class: TargetClass::Bright,
                name: None,
                size_arcmin: Some((150.0, 120.0)),
            })
        );
        assert_eq!(
            parse_line("NGC 6960;IRCUT;haufen;Cirrusnebel;180.5x160"),
            Ok(TargetEntry {
                code: "NGC 6960",
                filter: FilterChoice::IrCut,
                class: TargetClass::Cluster,
                name: Some("Cirrusnebel"),
                size_arcmin: Some((180.5, 160.0)),
            })
        );

        for broken_size in [
            "180", "ax5", "5x0", "0x5", "-5x3", "5x-3", "10x20", "10x5x2", "NaNx5", "infx5",
            "180X160", "10 x 5", "x5", "5x",
        ] {
            let line = format!("M 42;LP;hell;;{broken_size}");
            assert!(
                matches!(parse_line(&line), Err(RowError::InvalidSize(_))),
                "Kaputte Größe {broken_size:?} wurde nicht abgelehnt"
            );
        }

        assert!(matches!(parse_line("M 42;Ha;hell;;"), Err(RowError::UnknownFilter(_))));
        assert!(matches!(parse_line("M 42;LP;mittel;;"), Err(RowError::UnknownClass(_))));
        assert!(matches!(parse_line(";LP;hell;;"), Err(RowError::EmptyCode)));
        assert!(matches!(parse_line("M 42;LP;hell;"), Err(RowError::ColumnCount { found: 4 })));
        assert!(matches!(parse_line("M 42;LP;hell;;;"), Err(RowError::ColumnCount { found: 6 })));

        let csv = "code;filter;klasse;name;groesse\n\n# Kommentar\nM 42;LP;hell;;\n";
        assert_eq!(parse_csv(csv).expect("CSV mit Kommentar und Leerzeile").len(), 1);
        assert!(matches!(parse_csv("falsch;kopf\nM 42;LP;hell;;\n"), Err(ParseError::Header { .. })));
        assert!(matches!(
            parse_csv("code;filter;klasse;name;groesse\nM 42;FALSCH;hell;;\n"),
            Err(ParseError::Row { line: 2, reason: RowError::UnknownFilter(_) })
        ));
    }

    #[test]
    fn plan_targets_resolves_deduplicates_and_applies_name_and_size_rules() {
        let env = build_test_catalog(vec![
            SkyObject {
                kind: ObjectKind::Nebula,
                ra: 97.95,
                dec: 4.95,
                mag: None,
                major_arcmin: Some(20.0),
                minor_arcmin: Some(15.0),
                position_angle_deg: None,
                name: "NGC 2237".into(),
                common_name: String::new(),
                metadata: ObjectMetadata {
                    id: "openngc:NGC2237".into(),
                    aliases: vec!["C 49".into()],
                    ..ObjectMetadata::default()
                },
            },
            SkyObject {
                kind: ObjectKind::Galaxy,
                ra: 180.0,
                dec: 25.0,
                mag: Some(10.5),
                major_arcmin: None,
                minor_arcmin: None,
                position_angle_deg: None,
                name: "NGC 9998".into(),
                common_name: String::new(),
                metadata: ObjectMetadata {
                    id: "test:NGC9998".into(),
                    ..ObjectMetadata::default()
                },
            },
            SkyObject {
                kind: ObjectKind::OpenCluster,
                ra: 60.0,
                dec: 20.0,
                mag: Some(6.0),
                major_arcmin: Some(15.0),
                minor_arcmin: Some(10.0),
                position_angle_deg: None,
                name: "NGC 9997".into(),
                common_name: "English Name".into(),
                metadata: ObjectMetadata {
                    id: "test:NGC9997".into(),
                    ..ObjectMetadata::default()
                },
            },
            SkyObject {
                kind: ObjectKind::HiiRegion,
                ra: 83.8221,
                dec: -5.3911,
                mag: Some(4.0),
                major_arcmin: Some(85.0),
                minor_arcmin: Some(60.0),
                position_angle_deg: None,
                name: "M 42".into(),
                common_name: "Orion Nebula".into(),
                metadata: ObjectMetadata {
                    id: "openngc:NGC1976".into(),
                    aliases: vec!["NGC 1976".into()],
                    ..ObjectMetadata::default()
                },
            },
        ]);

        let csv = "\
code;filter;klasse;name;groesse
NGC 2237;LP;hell;Ersatzname;80x80
C 49;IRCUT;schwach;;
NGC 9998;IRCUT;schwach;Eigener Name;12x6
UNBEKANNT 42;LP;hell;;
NGC 9997;IRCUT;haufen;Deutscher Ersatz;
";
        let entries = parse_csv(csv).expect("Test-CSV gültig");
        let plan = env.catalog.plan_targets_from(&entries);

        assert_eq!(plan.unresolved, vec!["UNBEKANNT 42"]);
        assert_eq!(plan.targets.len(), 3);

        // Erster Treffer gewinnt, Name und Größe aus der Liste haben Vorrang, auch vor objekte_de.csv.
        assert_eq!(plan.targets[0].object.id, "openngc:NGC2237");
        assert_eq!(plan.targets[0].filter, FilterChoice::Lp);
        assert_eq!(plan.targets[0].class, TargetClass::Bright);
        assert_eq!(plan.targets[0].object.name.as_deref(), Some("Ersatzname"));
        assert_eq!(plan.targets[0].object.size_arcmin, Some((80.0, 80.0)));

        // Fehlt object.name im Katalog, wird der Name aus der CSV eingesetzt.
        assert_eq!(plan.targets[1].object.id, "test:NGC9998");
        assert_eq!(plan.targets[1].object.name.as_deref(), Some("Eigener Name"));
        assert_eq!(plan.targets[1].object.size_arcmin, Some((12.0, 6.0)));

        // Ein englischer Katalogname wird ersetzt, die Größe bleibt ohne Angabe in der Liste die des Katalogs.
        assert_eq!(plan.targets[2].object.id, "test:NGC9997");
        assert_eq!(plan.targets[2].object.name.as_deref(), Some("Deutscher Ersatz"));
        assert_eq!(plan.targets[2].object.size_arcmin, Some((15.0, 10.0)));

        // Öffentliche Methode gegen die eingebettete ziele.csv prüfen: M 42 und NGC 2237 werden gefunden.
        let full = env.catalog.plan_targets();
        assert_eq!(full.targets.len(), 2);
        assert_eq!(full.targets[0].object.code, "M 42");
        assert_eq!(full.targets[1].object.code, "NGC 2237");
        assert_eq!(full.unresolved.len(), curated_entries().len() - 2);
    }

    #[test]
    fn real_catalog_plan_targets_resolves_quickly() {
        let folder = match std::env::var("STARGAZING_KATALOGE") {
            Ok(value) if !value.trim().is_empty() => PathBuf::from(value),
            _ => {
                println!("STARGAZING_KATALOGE nicht gesetzt, Katalog-Test übersprungen.");
                return;
            }
        };

        let catalog = Catalog::open(&folder).expect("Kataloge in STARGAZING_KATALOGE nicht lesbar");
        let started = Instant::now();
        let plan = catalog.plan_targets();
        let elapsed = started.elapsed();
        println!(
            "plan_targets: {} Ziele, {} unbekannt in {:.1} ms",
            plan.targets.len(),
            plan.unresolved.len(),
            elapsed.as_secs_f64() * 1000.0
        );
        if !plan.unresolved.is_empty() {
            println!("Unbekannt: {:?}", plan.unresolved);
        }
        assert!(plan.targets.len() >= 250, "Zu wenige aufgelöste Ziele: {}", plan.targets.len());
        assert!(
            plan.targets.iter().all(|target| target.object.dec >= -30.0),
            "Mindestens ein Ziel liegt unter -30° Deklination"
        );
        assert!(elapsed.as_millis() < 200, "plan_targets zu langsam: {:.1} ms", elapsed.as_secs_f64() * 1000.0);
    }
}
