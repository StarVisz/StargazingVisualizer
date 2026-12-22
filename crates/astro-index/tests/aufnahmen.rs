//! Integrationstests für [`Library::light_summaries`].

use astro_index::model::{LightQuery, LightSummary, RootConfig, RootRole};
use astro_index::{IndexError, Library, ScanOptions};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use tempfile::TempDir;

enum FitsCard<'a> {
    Logical(&'a str, bool),
    Int(&'a str, i64),
    Real(&'a str, f64),
    Text(&'a str, &'a str),
}

fn format_card(card: &FitsCard<'_>) -> [u8; 80] {
    let raw = match card {
        FitsCard::Logical(key, val) => {
            format!("{key:<8}= {:>20}", if *val { "T" } else { "F" })
        }
        FitsCard::Int(key, val) => format!("{key:<8}= {val:>20}"),
        FitsCard::Real(key, val) => format!("{key:<8}= {val:>20.10}"),
        FitsCard::Text(key, val) => {
            let escaped = val.replace('\'', "''");
            let quoted = format!("'{escaped:<8}'");
            format!("{key:<8}= {quoted}")
        }
    };
    let mut buf = [b' '; 80];
    let bytes = raw.as_bytes();
    let len = bytes.len().min(80);
    buf[..len].copy_from_slice(&bytes[..len]);
    buf
}

fn write_fits(path: &Path, width: u32, height: u32, extra_cards: &[FitsCard<'_>]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("Elternordner anlegen");
    }

    let mut cards = vec![
        format_card(&FitsCard::Logical("SIMPLE", true)),
        format_card(&FitsCard::Int("BITPIX", 16)),
        format_card(&FitsCard::Int("NAXIS", 2)),
        format_card(&FitsCard::Int("NAXIS1", i64::from(width))),
        format_card(&FitsCard::Int("NAXIS2", i64::from(height))),
        format_card(&FitsCard::Int("BZERO", 32768)),
        format_card(&FitsCard::Int("BSCALE", 1)),
    ];
    for card in extra_cards {
        cards.push(format_card(card));
    }
    let mut end_card = [b' '; 80];
    end_card[..3].copy_from_slice(b"END");
    cards.push(end_card);

    let mut data: Vec<u8> = Vec::with_capacity(cards.len() * 80 + 2880);
    for card in cards {
        data.extend_from_slice(&card);
    }
    let header_rem = data.len() % 2880;
    if header_rem != 0 {
        data.resize(data.len() + (2880 - header_rem), b' ');
    }

    let pixel_bytes = width as usize * height as usize * 2;
    let padded_pixels = pixel_bytes.div_ceil(2880) * 2880;
    data.resize(data.len() + padded_pixels, 0u8);

    fs::write(path, data).expect("FITS schreiben");
}

fn write_light_sized(
    path: &Path,
    side: u32,
    object: &str,
    exptime: Option<f64>,
    date_obs: Option<&str>,
    coords: (f64, f64),
) {
    let mut cards = vec![
        FitsCard::Text("OBJECT", object),
        FitsCard::Text("FILTER", "LP"),
        FitsCard::Real("GAIN", 80.0),
        FitsCard::Real("RA", coords.0),
        FitsCard::Real("DEC", coords.1),
        FitsCard::Real("SITELAT", 50.0),
        FitsCard::Real("SITELONG", 10.0),
        FitsCard::Text("CREATOR", "ZWO Seestar S30 Pro"),
    ];
    if let Some(secs) = exptime {
        cards.push(FitsCard::Real("EXPTIME", secs));
    }
    if let Some(date) = date_obs {
        cards.push(FitsCard::Text("DATE-OBS", date));
    }
    write_fits(path, side, side, &cards);
}

fn write_light(path: &Path, object: &str, exptime: f64, date_obs: &str, ra: f64, dec: f64) {
    write_light_sized(path, 16, object, Some(exptime), Some(date_obs), (ra, dec));
}

fn copy_file(src: &Path, dst: &Path) {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).expect("Zielordner anlegen");
    }
    fs::copy(src, dst).expect("Datei kopieren");
}

struct TestEnv {
    _tmp: TempDir,
    lib_dir: PathBuf,
    arch_dir: PathBuf,
    db_path: PathBuf,
    library: Library,
}

impl TestEnv {
    fn new() -> Self {
        let tmp = TempDir::new().expect("TempDir anlegen");
        let lib_dir = tmp.path().join("bibliothek");
        let arch_dir = tmp.path().join("archiv");
        let db_path = tmp.path().join("db").join("index.sqlite");
        fs::create_dir_all(&lib_dir).expect("bibliothek anlegen");
        fs::create_dir_all(&arch_dir).expect("archiv anlegen");
        let library = Library::open(&db_path).expect("Datenbank öffnen");
        library
            .set_roots(&[
                RootConfig { path: lib_dir.clone(), role: RootRole::Library },
                RootConfig { path: arch_dir.clone(), role: RootRole::Archive },
            ])
            .expect("Wurzeln setzen");
        TestEnv { _tmp: tmp, lib_dir, arch_dir, db_path, library }
    }

    fn scan(&self) {
        let cancel = AtomicBool::new(false);
        self.library.scan(&ScanOptions::default(), &|_| {}, &cancel).expect("Scan ausführen");
    }

    fn project_id(&self, name: &str) -> i64 {
        self.library
            .projects()
            .expect("Projekte")
            .into_iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("Projekt {name} fehlt"))
            .id
    }
}

fn query(projects: Vec<i64>, from: Option<&str>, to: Option<&str>) -> LightQuery {
    LightQuery { projects, from: from.map(str::to_owned), to: to.map(str::to_owned) }
}

fn assert_summary(
    got: &LightSummary,
    seconds: f64,
    count: u32,
    nights: u32,
    first_night: Option<&str>,
    last_night: Option<&str>,
) {
    assert!((got.seconds - seconds).abs() < 1e-9, "Sekunden: {got:?} erwartet {seconds}");
    assert_eq!(got.count, count, "Anzahl: {got:?}");
    assert_eq!(got.nights, nights, "Nächte: {got:?}");
    assert_eq!(got.first_night.as_deref(), first_night, "Erste Nacht: {got:?}");
    assert_eq!(got.last_night.as_deref(), last_night, "Letzte Nacht: {got:?}");
}

/// Zwei Projekte mit je eigenen Aufnahmen und einer gemeinsamen (gleicher Name ohne Groß-/Kleinschreibung,
/// gleiche Größe): einzeln, zusammen, alle, doppelte Projekt-ID, unbekanntes Projekt und leere Anfrage.
#[test]
fn two_projects_with_shared_frame_single_combined_and_all() {
    let env = TestEnv::new();

    write_light(&env.lib_dir.join("ProjektA/lights/A1.fit"), "M 31", 20.0, "2026-01-10T21:00:00", 10.68, 41.27);
    write_light(&env.lib_dir.join("ProjektA/lights/A2.fit"), "M 31", 30.0, "2026-01-11T21:00:00", 10.68, 41.27);
    let shared_a = env.lib_dir.join("ProjektA/lights/Shared.fit");
    write_light(&shared_a, "M 31", 40.0, "2026-01-12T21:00:00", 10.68, 41.27);
    let diff_a = env.lib_dir.join("ProjektA/lights/SameName.fit");
    write_light_sized(&diff_a, 16, "M 31", Some(10.0), Some("2026-01-14T21:00:00"), (10.68, 41.27));

    write_light(&env.lib_dir.join("ProjektB/lights/B1.fit"), "M 42", 50.0, "2026-01-13T21:00:00", 83.82, -5.39);
    // Gleicher Dateiname in anderer Groß-/Kleinschreibung und gleiche Dateigröße -> zählt zusammen einmal.
    copy_file(&shared_a, &env.lib_dir.join("ProjektB/lights/SHARED.FIT"));
    // Gleicher Name, aber größere FITS-Datei -> zwei verschiedene Aufnahmen.
    let diff_b = env.lib_dir.join("ProjektB/lights/SameName.fit");
    write_light_sized(&diff_b, 40, "M 42", Some(15.0), Some("2026-01-15T21:00:00"), (83.82, -5.39));
    assert_ne!(
        fs::metadata(&diff_a).expect("meta A").len(),
        fs::metadata(&diff_b).expect("meta B").len()
    );

    env.scan();
    let a = env.project_id("ProjektA");
    let b = env.project_id("ProjektB");

    assert!(env.library.light_summaries(&[]).expect("leer").is_empty());

    let sums = env
        .library
        .light_summaries(&[
            query(vec![a], None, None),
            query(vec![b], None, None),
            query(vec![a, b], None, None),
            query(vec![], None, None),
            query(vec![a, a], None, None),
            query(vec![999_999], None, None),
        ])
        .expect("Summen");

    assert_eq!(sums.len(), 6);
    assert_summary(&sums[0], 100.0, 4, 4, Some("2026-01-10"), Some("2026-01-14"));
    assert_summary(&sums[1], 105.0, 3, 3, Some("2026-01-12"), Some("2026-01-15"));
    assert_summary(&sums[2], 165.0, 6, 6, Some("2026-01-10"), Some("2026-01-15"));
    assert_summary(&sums[3], 165.0, 6, 6, Some("2026-01-10"), Some("2026-01-15"));
    assert_summary(&sums[4], 100.0, 4, 4, Some("2026-01-10"), Some("2026-01-14"));
    assert_eq!(sums[5], LightSummary::default());
}

/// Zeitraum: Grenzen (genau erste und letzte Nacht, ein Tag daneben), nur `from`, nur `to`, vertauscht,
/// und das Jahr 2026 bei Aufnahmen aus 2025, 2026 und 2027.
#[test]
fn date_ranges_boundaries_open_inverted_and_years() {
    let env = TestEnv::new();

    let frames = [
        ("N1.fit", 10.0, "2025-12-30T21:00:00"),
        ("N2.fit", 20.0, "2025-12-31T21:00:00"),
        ("N3.fit", 30.0, "2026-01-01T21:00:00"),
        ("N4.fit", 40.0, "2026-06-15T21:00:00"),
        ("N5.fit", 50.0, "2026-12-31T21:00:00"),
        ("N6.fit", 60.0, "2027-01-01T21:00:00"),
    ];
    for (name, secs, date_obs) in frames {
        write_light(&env.lib_dir.join("Nebel/lights").join(name), "M 31", secs, date_obs, 10.68, 41.27);
    }

    env.scan();
    let p = env.project_id("Nebel");

    let sums = env
        .library
        .light_summaries(&[
            // Genau erste Nacht.
            query(vec![p], Some("2025-12-30"), Some("2025-12-30")),
            // Genau letzte Nacht.
            query(vec![p], Some("2027-01-01"), Some("2027-01-01")),
            // Genau erste bis letzte Nacht.
            query(vec![p], Some("2025-12-30"), Some("2027-01-01")),
            // Ein Tag vor der ersten Nacht.
            query(vec![p], Some("2025-12-28"), Some("2025-12-29")),
            // Ein Tag nach der letzten Nacht.
            query(vec![p], Some("2027-01-02"), Some("2027-01-03")),
            // Ein Tag nach Beginn bis ein Tag vor Jahresende 2026.
            query(vec![p], Some("2025-12-31"), Some("2026-12-30")),
            // Nur `from`.
            query(vec![p], Some("2026-06-15"), None),
            // Nur `to`.
            query(vec![p], None, Some("2026-01-01")),
            // Vertauscht: leere Summe, kein Fehler.
            query(vec![p], Some("2026-12-31"), Some("2026-01-01")),
            // Genau das Jahr 2026.
            query(vec![], Some("2026-01-01"), Some("2026-12-31")),
            // Genau das Jahr 2025.
            query(vec![], Some("2025-01-01"), Some("2025-12-31")),
        ])
        .expect("Zeiträume");

    assert_summary(&sums[0], 10.0, 1, 1, Some("2025-12-30"), Some("2025-12-30"));
    assert_summary(&sums[1], 60.0, 1, 1, Some("2027-01-01"), Some("2027-01-01"));
    assert_summary(&sums[2], 210.0, 6, 6, Some("2025-12-30"), Some("2027-01-01"));
    assert_eq!(sums[3], LightSummary::default());
    assert_eq!(sums[4], LightSummary::default());
    assert_summary(&sums[5], 90.0, 3, 3, Some("2025-12-31"), Some("2026-06-15"));
    assert_summary(&sums[6], 150.0, 3, 3, Some("2026-06-15"), Some("2027-01-01"));
    assert_summary(&sums[7], 60.0, 3, 3, Some("2025-12-30"), Some("2026-01-01"));
    assert_eq!(sums[8], LightSummary::default());
    assert_summary(&sums[9], 120.0, 3, 3, Some("2026-01-01"), Some("2026-12-31"));
    assert_summary(&sums[10], 30.0, 2, 2, Some("2025-12-30"), Some("2025-12-31"));

    // Auch allein (ohne andere Anfragen) ergibt ein vertauschter Zeitraum eine leere Summe.
    let only_inverted = env
        .library
        .light_summaries(&[query(vec![], Some("2026-06-02"), Some("2026-06-01"))])
        .expect("vertauscht allein");
    assert_eq!(only_inverted, vec![LightSummary::default()]);
}

/// Dieselbe Aufnahme in `lights` und im Archiv (sowie in einem zweiten Unterordner) desselben Projekts zählt einmal.
#[test]
fn same_frame_in_lights_and_archive_of_same_project_counts_once() {
    let env = TestEnv::new();

    let l1 = env.lib_dir.join("Orion/lights/L1.fit");
    let l2 = env.lib_dir.join("Orion/lights/L2.fit");
    write_light(&l1, "M 42", 20.0, "2026-02-01T21:00:00", 83.82, -5.39);
    write_light(&l2, "M 42", 30.0, "2026-02-02T21:00:00", 83.82, -5.39);
    copy_file(&l1, &env.arch_dir.join("Orion/lights/L1.fit"));
    copy_file(&l2, &env.lib_dir.join("Orion/lights/2026-02-02/l2.fit"));
    write_light(&env.arch_dir.join("Orion/lights/L3.fit"), "M 42", 40.0, "2026-02-03T21:00:00", 83.82, -5.39);

    env.scan();
    let projects = env.library.projects().expect("Projekte");
    assert_eq!(projects.len(), 1, "Archivordner muss Orion zugeordnet sein");
    let orion = projects[0].id;

    let sums = env
        .library
        .light_summaries(&[query(vec![orion], None, None), query(vec![], None, None)])
        .expect("Orion");
    assert_summary(&sums[0], 90.0, 3, 3, Some("2026-02-01"), Some("2026-02-03"));
    assert_summary(&sums[1], 90.0, 3, 3, Some("2026-02-01"), Some("2026-02-03"));
}

/// Aussortiert gilt je Projekt: eine Kopie in `lights` desselben Projekts entfällt, eine Kopie in `lights`
/// eines anderen Projekts B zählt für B und für die Anfrage über A und B.
#[test]
fn rejected_frames_excluded_per_project_including_copy_in_lights() {
    let env = TestEnv::new();

    write_light(&env.lib_dir.join("ProjektA/lights/A_ok.fit"), "M 31", 20.0, "2026-03-01T21:00:00", 10.68, 41.27);
    let rej_both = env.lib_dir.join("ProjektA/lights/RejBoth.fit");
    write_light(&rej_both, "M 31", 30.0, "2026-03-02T21:00:00", 10.68, 41.27);
    copy_file(&rej_both, &env.lib_dir.join("ProjektA/aussortiert/rejboth.fit"));

    write_light(
        &env.lib_dir.join("ProjektA/aussortiert/RejOnly.fit"),
        "M 31",
        40.0,
        "2026-03-03T21:00:00",
        10.68,
        41.27,
    );

    // In Projekt A aussortiert (samt Kopie in lights), in Projekt B regulär in lights.
    let rej_in_a = env.lib_dir.join("ProjektA/lights/CrossRej.fit");
    write_light(&rej_in_a, "M 31", 50.0, "2026-03-04T21:00:00", 10.68, 41.27);
    copy_file(&rej_in_a, &env.lib_dir.join("ProjektA/aussortiert/CrossRej.fit"));

    write_light(&env.lib_dir.join("ProjektB/lights/B_ok.fit"), "M 42", 60.0, "2026-03-05T21:00:00", 83.82, -5.39);
    copy_file(&rej_in_a, &env.lib_dir.join("ProjektB/lights/CrossRej.fit"));

    env.scan();
    let a = env.project_id("ProjektA");
    let b = env.project_id("ProjektB");

    let sums = env
        .library
        .light_summaries(&[
            query(vec![a], None, None),
            query(vec![b], None, None),
            query(vec![a, b], None, None),
            query(vec![], None, None),
        ])
        .expect("Aussortiert");

    assert_summary(&sums[0], 20.0, 1, 1, Some("2026-03-01"), Some("2026-03-01"));
    assert_summary(&sums[1], 110.0, 2, 2, Some("2026-03-04"), Some("2026-03-05"));
    assert_summary(&sums[2], 130.0, 3, 3, Some("2026-03-01"), Some("2026-03-05"));
    assert_summary(&sums[3], 130.0, 3, 3, Some("2026-03-01"), Some("2026-03-05"));
}

/// Summe über alle Projekte ohne Zeitraum stimmt mit `statistics()` überein – samt Duplikaten, Aussortierten,
/// unlesbarer Datei, fehlender/unsinniger Belichtungszeit und fehlender/leerer Nacht.
#[test]
fn all_projects_unbounded_matches_statistics_and_handles_missing_metadata() {
    let env = TestEnv::new();

    let a1 = env.lib_dir.join("ProjektA/lights/A1.fit");
    write_light(&a1, "M 31", 20.0, "2026-04-01T21:00:00", 10.68, 41.27);
    copy_file(&a1, &env.arch_dir.join("ProjektA/lights/A1.fit"));
    copy_file(&a1, &env.lib_dir.join("ProjektB/lights/A1.fit"));

    write_light(&env.lib_dir.join("ProjektB/lights/B1.fit"), "M 42", 35.5, "2026-04-02T21:00:00", 83.82, -5.39);
    // Aussortiert in A samt Kopie in lights.
    let rej = env.lib_dir.join("ProjektA/lights/Rej.fit");
    write_light(&rej, "M 31", 99.0, "2026-04-03T21:00:00", 10.68, 41.27);
    copy_file(&rej, &env.lib_dir.join("ProjektA/aussortiert/Rej.fit"));

    // Unlesbare Datei: zählt nirgends mit.
    fs::write(env.lib_dir.join("ProjektA/lights/kaputt.fit"), b"kein fits").expect("kaputte Datei");

    // Fehlende Belichtungszeit: zählt als Aufnahme mit 0 s.
    write_light_sized(
        &env.lib_dir.join("ProjektA/lights/NoExp.fit"),
        16,
        "M 31",
        None,
        Some("2026-04-04T21:00:00"),
        (10.68, 41.27),
    );

    // Ohne Datum (`night IS NULL`): zählt nur ohne Zeitraum, nie als Nacht.
    write_light_sized(
        &env.lib_dir.join("ProjektA/lights/NoNight.fit"),
        16,
        "M 31",
        Some(25.0),
        None,
        (10.68, 41.27),
    );

    // Wird nach dem Scan auf leere Nacht `""` und negative Belichtungszeit gesetzt.
    write_light(&env.lib_dir.join("ProjektB/lights/EmptyNight.fit"), "M 42", 15.0, "2026-04-05T21:00:00", 83.82, -5.39);

    env.scan();

    {
        let conn = rusqlite::Connection::open(&env.db_path).expect("SQLite öffnen");
        let changed = conn
            .execute(
                "UPDATE light SET night = '', exposure_s = -10.0 WHERE file_name = 'EmptyNight.fit'",
                [],
            )
            .expect("Update");
        assert_eq!(changed, 1);
    }

    let stats = env.library.statistics().expect("Statistik");
    let sums = env
        .library
        .light_summaries(&[
            LightQuery::default(),
            query(vec![], Some("2020-01-01"), None),
            query(vec![], None, Some("2030-12-31")),
        ])
        .expect("Summen");

    // A1 (20.0, 2026-04-01), B1 (35.5, 2026-04-02), NoExp (0.0, 2026-04-04),
    // NoNight (25.0, NULL), EmptyNight (0.0, "") -> 80.5 s, 5 Aufnahmen, 3 Nächte.
    assert_summary(&sums[0], 80.5, 5, 3, Some("2026-04-01"), Some("2026-04-04"));
    assert!((sums[0].seconds - stats.exposure.seconds).abs() < 1e-9);
    assert_eq!(sums[0].count, stats.exposure.count);
    assert_eq!(sums[0].nights, stats.nights);

    // Mit `from` oder `to` entfallen die beiden Aufnahmen ohne Nacht (NoNight und EmptyNight).
    assert_summary(&sums[1], 55.5, 3, 3, Some("2026-04-01"), Some("2026-04-04"));
    assert_summary(&sums[2], 55.5, 3, 3, Some("2026-04-01"), Some("2026-04-04"));
}

/// Unsinnige Datumsangaben ergeben `IndexError::Invalid`.
#[test]
fn invalid_dates_return_error() {
    let env = TestEnv::new();
    let bad_dates = [
        "2026-13-01",
        "2026-00-01",
        "2026-01-00",
        "2026-01-32",
        "2026-1-1",
        "26-01-01",
        "2026/01/01",
        "2026-01-01T21:00:00",
        " 2026-01-01",
        "2026-01-01 ",
        "2026-ab-01",
        "gestern",
        "",
    ];

    for bad in bad_dates {
        let err_from = env.library.light_summaries(&[query(vec![], Some(bad), None)]);
        assert!(
            matches!(err_from, Err(IndexError::Invalid(_))),
            "from={bad:?} hätte Err(Invalid) ergeben müssen, kam: {err_from:?}"
        );
        let err_to = env.library.light_summaries(&[query(vec![], None, Some(bad))]);
        assert!(
            matches!(err_to, Err(IndexError::Invalid(_))),
            "to={bad:?} hätte Err(Invalid) ergeben müssen, kam: {err_to:?}"
        );
    }

    // Auch nach einer gültigen (oder vertauschten) Anfrage bricht eine ungültige die ganze Abfrage ab.
    let mixed = env.library.light_summaries(&[
        query(vec![], Some("2026-12-31"), Some("2026-01-01")),
        query(vec![], Some("2026-13-01"), None),
    ]);
    assert!(matches!(mixed, Err(IndexError::Invalid(_))));
}
