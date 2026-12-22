//! Integrationstests für Index Stand 8: Migration, Standorte, Himmelsrichtungen, Zielzeiten und Merkliste.

use astro_index::model::{
    FramePlan, MergedProject, NewWish, PlaceSettings, ProjectStatus, RootConfig, RootRole, ScanPhase, Wish,
};
use astro_index::planning::{DEFAULT_PLACE_SETTING, GOAL_RANGE};
use astro_index::{IndexError, Library, ScanOptions};
use astro_night::{Equatorial, Site, horizontal, julian_day, parse_utc, precess_from_j2000, sky_at};
use astro_plan::{DIRECTIONS, DirectionChoice, distance_km};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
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

/// Schreibt eine kleine gültige FITS-Datei (2880-Byte-Blöcke, 16-Bit-Bild) an `path`.
fn write_fits(path: &Path, width: u32, height: u32, channels: u32, extra_cards: &[FitsCard<'_>]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("Elternordner anlegen");
    }

    let mut cards =
        vec![format_card(&FitsCard::Logical("SIMPLE", true)), format_card(&FitsCard::Int("BITPIX", 16))];
    if channels > 1 {
        cards.push(format_card(&FitsCard::Int("NAXIS", 3)));
        cards.push(format_card(&FitsCard::Int("NAXIS1", i64::from(width))));
        cards.push(format_card(&FitsCard::Int("NAXIS2", i64::from(height))));
        cards.push(format_card(&FitsCard::Int("NAXIS3", i64::from(channels))));
    } else {
        cards.push(format_card(&FitsCard::Int("NAXIS", 2)));
        cards.push(format_card(&FitsCard::Int("NAXIS1", i64::from(width))));
        cards.push(format_card(&FitsCard::Int("NAXIS2", i64::from(height))));
    }
    cards.push(format_card(&FitsCard::Int("BZERO", 32768)));
    cards.push(format_card(&FitsCard::Int("BSCALE", 1)));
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

    let pixel_bytes = width as usize * height as usize * channels as usize * 2;
    let padded_pixels = pixel_bytes.div_ceil(2880) * 2880;
    data.resize(data.len() + padded_pixels, 0u8);

    fs::write(path, data).expect("FITS schreiben");
}

struct LightSpec<'a> {
    object: &'a str,
    filter: &'a str,
    exptime: f64,
    date_obs: &'a str,
    ra: f64,
    dec: f64,
    site: (f64, f64),
}

fn write_light_spec(path: &Path, spec: &LightSpec<'_>) {
    let cards = [
        FitsCard::Text("OBJECT", spec.object),
        FitsCard::Text("FILTER", spec.filter),
        FitsCard::Real("EXPTIME", spec.exptime),
        FitsCard::Real("GAIN", 80.0),
        FitsCard::Real("CCD-TEMP", 12.5),
        FitsCard::Int("FOCUSPOS", 1500),
        FitsCard::Text("DATE-OBS", spec.date_obs),
        FitsCard::Real("RA", spec.ra),
        FitsCard::Real("DEC", spec.dec),
        FitsCard::Real("SITELAT", spec.site.0),
        FitsCard::Real("SITELONG", spec.site.1),
        FitsCard::Text("CREATOR", "ZWO Seestar S30 Pro"),
    ];
    write_fits(path, 16, 16, 1, &cards);
}

fn write_light(path: &Path, object: &str, filter: &str, exptime: f64, date_obs: &str, ra: f64, dec: f64) {
    write_light_spec(
        path,
        &LightSpec { object, filter, exptime, date_obs, ra, dec, site: (50.0, 10.0) },
    );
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

    fn scan(&self) -> astro_index::model::ScanReport {
        let cancel = AtomicBool::new(false);
        self.library.scan(&ScanOptions::default(), &|_| {}, &cancel).expect("Scan ausführen")
    }

    fn count(&self, sql: &str) -> i64 {
        let conn = rusqlite::Connection::open(&self.db_path).expect("SQLite öffnen");
        conn.query_row(sql, [], |r| r.get(0)).expect("Zählen")
    }
}

/// 1. Migration von Stand 7 auf Stand 8 behält alle Daten und legt eine Sicherung auf Stand 7 an;
///    ein frischer Index startet direkt auf Stand 8 ohne Sicherung.
#[test]
fn migration_from_version_seven_keeps_data_and_creates_backup() {
    let tmp = TempDir::new().expect("TempDir");
    let db_path = tmp.path().join("index.db");
    {
        let conn = rusqlite::Connection::open(&db_path).expect("SQLite öffnen");
        for sql in [
            include_str!("../src/schema.sql"),
            include_str!("../src/migration_2.sql"),
            include_str!("../src/migration_3.sql"),
            include_str!("../src/migration_4.sql"),
            include_str!("../src/migration_5.sql"),
            include_str!("../src/migration_6.sql"),
            include_str!("../src/migration_7.sql"),
        ] {
            conn.execute_batch(sql).expect("Stand 7 aufbauen");
        }
        conn.execute_batch(
            "INSERT INTO root (id, path, role, scanned_ms) VALUES (1, 'X:\\Astro', 'library', 0);
             INSERT INTO site (id, latitude, longitude) VALUES (1, 50.0, 10.0);
             INSERT INTO project (id, name, title, kind, notes, status, status_ms)
                 VALUES (7, 'Rosette', 'Rosettennebel', 'deepsky', 'Gute Nacht', 'done', 123456);
             INSERT INTO location (id, project_id, root_id, folder, link_source)
                 VALUES (3, 7, 1, 'Rosette', 'library');
             INSERT INTO light_set (id, location_id, rel_path) VALUES (4, 3, 'lights');
             INSERT INTO light (light_set_id, file_name, size_bytes, modified_ms, filter, exposure_s,
                                date_obs, night, ra, dec, site_id)
                 VALUES (4, 'Light_1.fit', 5760, 100, 'LP', 20.0, '2026-12-06T21:00:00',
                         '2026-12-06', 97.97, 4.95, 1);
             INSERT INTO light_seen (file_name, size_bytes, first_ms) VALUES ('Light_1.fit', 5760, 0);
             INSERT INTO light_quality (file_name, size_bytes, version, measured_ms, background, noise,
                                        stars, saturated, fwhm, hfd, eccentricity, pixel_scale)
                 VALUES ('Light_1.fit', 5760, 1, 500, 0.05, 0.002, 320, 1, 2.6, 2.8, 0.35, 3.74);
             INSERT INTO project_memory (folder, title, notes, status, status_ms, main_image, solved, removed_ms)
                 VALUES ('AltProjekt', 'Gemerkter Nebel', 'Alte Notiz', 'done', 999,
                         'bild.fit', '[\"bild.jpg\"]', 2000);
             INSERT INTO link_memory (folder, project_folder) VALUES ('AltArchiv', 'AltProjekt');
             PRAGMA user_version = 7;",
        )
        .expect("Beispieldaten für Stand 7 anlegen");
    }

    let library = Library::open(&db_path).expect("Auf Stand 8 migrieren");

    // Sicherung vorhanden und auf Stand 7.
    let backup = tmp.path().join("index-vor-stand-8.db");
    assert!(backup.is_file(), "Sicherung index-vor-stand-8.db fehlt");
    {
        let bconn = rusqlite::Connection::open(&backup).expect("Sicherung öffnen");
        let bver: i64 = bconn.pragma_query_value(None, "user_version", |r| r.get(0)).expect("Stand Sicherung");
        assert_eq!(bver, 7);
        let title: Option<String> = bconn
            .query_row("SELECT title FROM project WHERE id = 7", [], |r| r.get(0))
            .expect("Projekt in Sicherung");
        assert_eq!(title.as_deref(), Some("Rosettennebel"));
    }

    // Aktuelle Datenbank ist auf Stand 10 und hält alle alten Daten unverändert.
    {
        let conn = rusqlite::Connection::open(&db_path).expect("Migrierte DB öffnen");
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0)).expect("Stand");
        assert_eq!(version, 10);
        let mem: (Option<String>, String, String) = conn
            .query_row("SELECT title, notes, goals FROM project_memory WHERE folder = 'AltProjekt'", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .expect("Gedächtnis erhalten");
        assert_eq!(mem, (Some("Gemerkter Nebel".into()), "Alte Notiz".into(), "{}".into()));
        let link: String = conn
            .query_row("SELECT project_folder FROM link_memory WHERE folder = 'AltArchiv'", [], |r| r.get(0))
            .expect("Link-Gedächtnis erhalten");
        assert_eq!(link, "AltProjekt");
    }

    let projects = library.projects().expect("Projekte");
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].title.as_deref(), Some("Rosettennebel"));
    assert_eq!(projects[0].status, ProjectStatus::Done);
    assert_eq!(projects[0].status_ms, Some(123_456));
    assert_eq!(library.project(7).expect("Detail").notes, "Gute Nacht");

    let quality = library.project_quality(7, 1).expect("Qualität");
    assert_eq!(quality.len(), 1);
    assert_eq!(quality[0].quality.as_ref().map(|q| q.stars), Some(320));

    let places = library.places().expect("Standorte");
    assert_eq!(places.len(), 1);
    assert_eq!(places[0].frames, 1);
    assert!(library.goals().expect("Zielzeiten").is_empty());
    assert!(library.wishes().expect("Merkliste").is_empty());

    // Frischer Index steht direkt auf 10 ohne Sicherung.
    let fresh_path = tmp.path().join("frisch").join("index.db");
    let _fresh = Library::open(&fresh_path).expect("Frischer Index");
    assert!(!tmp.path().join("frisch").join("index-vor-stand-8.db").exists());
    let fconn = rusqlite::Connection::open(&fresh_path).expect("Frische DB öffnen");
    let fver: i64 = fconn.pragma_query_value(None, "user_version", |r| r.get(0)).expect("Stand frisch");
    assert_eq!(fver, 10);
}

/// 2. Standorte: Gruppieren bei 0,7 km vs. Trennen bei > 1 km, falscher Ort einer Nacht zählt mit,
///    Nächte nicht doppelt, aussortierte zählen nicht, voreingestellt mit/ohne Einstellung und Abstand.
#[test]
fn places_grouping_correction_rejected_default_and_distances() {
    let env = TestEnv::new();
    let site_a = (50.00, 10.00);
    // ~0,715 km östlich von A -> gehört zum selben Standort.
    let site_b = (50.00, 10.01);
    // ~1,112 km nördlich von A (~1,322 km von B) -> eigener Standort.
    let site_c = (50.01, 10.00);
    // Offensichtlich falscher Ort (> 300 km entfernt).
    let site_wrong = (5.00, -40.00);

    // Standort A: 4 Aufnahmen in Nacht 1, 2 in Nacht 2 (davon eine zusätzlich aussortiert -> zählt nicht),
    // eine Kopie von A1 im Archiv (doppelt -> zählt einmal), eine weitere aussortierte in Nacht 5.
    let a1 = env.lib_dir.join("ProjektA/lights/A1.fit");
    for i in 1..=4 {
        write_light_spec(
            &env.lib_dir.join(format!("ProjektA/lights/A{i}.fit")),
            &LightSpec {
                object: "M 31",
                filter: "IRCUT",
                exptime: 20.0,
                date_obs: &format!("2026-12-05T21:0{i}:00"),
                ra: 10.68,
                dec: 41.27,
                site: site_a,
            },
        );
    }
    copy_file(&a1, &env.arch_dir.join("ProjektA/lights/A1.fit"));

    write_light_spec(
        &env.lib_dir.join("ProjektA/lights/A5.fit"),
        &LightSpec {
            object: "M 31",
            filter: "IRCUT",
            exptime: 20.0,
            date_obs: "2026-12-06T21:01:00",
            ra: 10.68,
            dec: 41.27,
            site: site_a,
        },
    );
    let a6 = env.lib_dir.join("ProjektA/lights/A6.fit");
    write_light_spec(
        &a6,
        &LightSpec {
            object: "M 31",
            filter: "IRCUT",
            exptime: 20.0,
            date_obs: "2026-12-06T21:02:00",
            ra: 10.68,
            dec: 41.27,
            site: site_a,
        },
    );
    copy_file(&a6, &env.lib_dir.join("ProjektA/aussortiert/A6.fit"));
    write_light_spec(
        &env.lib_dir.join("ProjektA/aussortiert/RejOnly.fit"),
        &LightSpec {
            object: "M 31",
            filter: "IRCUT",
            exptime: 20.0,
            date_obs: "2026-12-09T21:00:00",
            ra: 10.68,
            dec: 41.27,
            site: site_a,
        },
    );

    // Falscher Ort in derselben Nacht wie A1..A4 -> zählt zu A, bildet keinen eigenen Standort.
    for i in 1..=2 {
        write_light_spec(
            &env.lib_dir.join(format!("ProjektW/lights/W{i}.fit")),
            &LightSpec {
                object: "C 9",
                filter: "LP",
                exptime: 20.0,
                date_obs: &format!("2026-12-05T21:1{i}:00"),
                ra: 344.5,
                dec: 62.8,
                site: site_wrong,
            },
        );
    }

    // Nachbarort B (~0,7 km von A): 2 Aufnahmen in Nacht 2 (gleiche Nacht wie A5 -> nicht doppelt zählen)
    // und 1 Aufnahme in Nacht 3.
    for (idx, date_obs) in
        ["2026-12-06T21:10:00", "2026-12-06T21:11:00", "2026-12-07T21:00:00"].iter().enumerate()
    {
        write_light_spec(
            &env.lib_dir.join(format!("ProjektB/lights/B{idx}.fit")),
            &LightSpec {
                object: "M 42",
                filter: "LP",
                exptime: 20.0,
                date_obs,
                ra: 83.82,
                dec: -5.39,
                site: site_b,
            },
        );
    }

    // Getrennter Ort C (~1,11 km von A, ~1,32 km von B): 4 Aufnahmen in Nacht 4.
    for i in 1..=4 {
        write_light_spec(
            &env.lib_dir.join(format!("ProjektC/lights/C{i}.fit")),
            &LightSpec {
                object: "NGC 7000",
                filter: "LP",
                exptime: 20.0,
                date_obs: &format!("2026-12-08T21:0{i}:00"),
                ra: 314.7,
                dec: 44.3,
                site: site_c,
            },
        );
    }

    env.scan();

    let expected_dist = distance_km(
        Site::new(site_a.0, site_a.1).expect("A"),
        Site::new(site_c.0, site_c.1).expect("C"),
    );
    assert!(expected_dist > 1.0 && expected_dist < 1.3);

    // Ohne Einstellung ist der Standort mit den meisten Aufnahmen (A+B+W = 10) voreingestellt.
    let places = env.library.places().expect("Standorte");
    assert_eq!(places.len(), 2, "B gehört zu A, falscher Ort entfällt, C bleibt getrennt");

    let ab = &places[0];
    let c = &places[1];
    assert!(ab.is_default);
    assert_eq!(ab.frames, 10);
    assert_eq!(ab.nights, 3);
    assert_eq!(ab.first_night.as_deref(), Some("2026-12-05"));
    assert_eq!(ab.last_night.as_deref(), Some("2026-12-07"));
    assert!(ab.distance_km.abs() < 1e-12);
    assert_eq!(env.library.place_site(ab.id).expect("Ort AB"), Site::new(site_a.0, site_a.1).expect("A"));

    assert!(!c.is_default);
    assert_eq!(c.frames, 4);
    assert_eq!(c.nights, 1);
    assert_eq!(c.first_night.as_deref(), Some("2026-12-08"));
    assert_eq!(c.last_night.as_deref(), Some("2026-12-08"));
    assert!((c.distance_km - expected_dist).abs() < 1e-9);
    assert_eq!(env.library.place_site(c.id).expect("Ort C"), Site::new(site_c.0, site_c.1).expect("C"));

    // Kennung des Mitglieds B ermitteln: kein eigener Standort.
    let b_id: i64 = {
        let conn = rusqlite::Connection::open(&env.db_path).expect("SQLite öffnen");
        conn.query_row("SELECT id FROM site WHERE latitude = 50.0 AND longitude = 10.01", [], |r| r.get(0))
            .expect("site B")
    };
    assert!(matches!(env.library.place_site(b_id), Err(IndexError::NotFound(_))));
    assert!(matches!(env.library.set_default_place(b_id), Err(IndexError::NotFound(_))));
    assert!(matches!(env.library.set_default_place(999_999), Err(IndexError::NotFound(_))));

    // Unbrauchbare Einstellung fällt auf die meisten Aufnahmen zurück.
    env.library.set_setting(DEFAULT_PLACE_SETTING, "keine-zahl").expect("Einstellung");
    assert_eq!(env.library.places().expect("Fallback")[0].id, ab.id);
    env.library.set_setting(DEFAULT_PLACE_SETTING, "999999").expect("Einstellung");
    assert_eq!(env.library.places().expect("Fallback 2")[0].id, ab.id);

    // Standort C als voreingestellt wählen: C rückt nach vorn, Abstand misst nun zu C.
    env.library.set_default_place(c.id).expect("Standard setzen");
    let swapped = env.library.places().expect("Standorte nach Wechsel");
    assert_eq!(swapped[0].id, c.id);
    assert!(swapped[0].is_default);
    assert!(swapped[0].distance_km.abs() < 1e-12);
    assert_eq!(swapped[1].id, ab.id);
    assert!(!swapped[1].is_default);
    assert!((swapped[1].distance_km - expected_dist).abs() < 1e-9);

    // Steht in der Einstellung die Kennung eines Gruppenmitglieds (B), gilt dessen Gruppe (AB) als voreingestellt.
    env.library.set_setting(DEFAULT_PLACE_SETTING, &b_id.to_string()).expect("Mitglied als Standard");
    let via_member = env.library.places().expect("Standard über Mitglied");
    assert_eq!(via_member[0].id, ab.id);
    assert!(via_member[0].is_default);
    assert!(via_member[0].distance_km.abs() < 1e-12);

    // Zwei Orte exakt 1,2 km auseinander sind zwei Standorte (direkt in der Datenbank geprüft).
    let tmp2 = TempDir::new().expect("TempDir 2");
    let db2 = tmp2.path().join("index.db");
    let lib2 = Library::open(&db2).expect("DB 2");
    {
        let conn = rusqlite::Connection::open(&db2).expect("SQLite 2");
        conn.execute_batch(
            "INSERT INTO root (id, path, role, scanned_ms) VALUES (1, 'X:\\A', 'library', 0);
             INSERT INTO project (id, name, kind) VALUES (1, 'P', 'deepsky');
             INSERT INTO location (id, project_id, root_id, folder, link_source) VALUES (1, 1, 1, 'P', 'library');
             INSERT INTO light_set (id, location_id, rel_path) VALUES (1, 1, 'lights');
             INSERT INTO site (id, latitude, longitude) VALUES (1, 50.0, 10.0), (2, 50.0108, 10.0);
             INSERT INTO light (light_set_id, file_name, size_bytes, modified_ms, night, site_id)
                 VALUES (1, 'a.fit', 100, 1, '2026-12-05', 1),
                        (1, 'b.fit', 100, 2, '2026-12-06', 2);",
        )
        .expect("1,2 km Orte anlegen");
    }
    let two = lib2.places().expect("1,2 km getrennt");
    assert_eq!(two.len(), 2);
    assert!((two[1].distance_km - 1.2).abs() < 0.02);
}

/// 3. `set_place`: Name, Dach und Richtungen überleben Neustart, neuen Scan, häufigeren Nachbarort und das
///    Entfernen aller Ordner; leerer Name wird `None`; Grenzen und kaputtes JSON.
#[test]
fn set_place_persists_pins_site_validates_and_handles_corrupt_directions() {
    let env = TestEnv::new();
    let site_a = (50.00, 10.00);
    let site_b = (50.00, 10.01);

    for i in 1..=4 {
        write_light_spec(
            &env.lib_dir.join(format!("P/lights/A{i}.fit")),
            &LightSpec {
                object: "M 31",
                filter: "IRCUT",
                exptime: 20.0,
                date_obs: &format!("2026-12-05T21:0{i}:00"),
                ra: 10.68,
                dec: 41.27,
                site: site_a,
            },
        );
    }
    for i in 1..=2 {
        write_light_spec(
            &env.lib_dir.join(format!("P/lights/B{i}.fit")),
            &LightSpec {
                object: "M 31",
                filter: "IRCUT",
                exptime: 20.0,
                date_obs: &format!("2026-12-06T21:0{i}:00"),
                ra: 10.68,
                dec: 41.27,
                site: site_b,
            },
        );
    }
    env.scan();

    let places = env.library.places().expect("Standorte");
    assert_eq!(places.len(), 1);
    let a_id = places[0].id;
    let b_id: i64 = {
        let conn = rusqlite::Connection::open(&env.db_path).expect("SQLite");
        conn.query_row("SELECT id FROM site WHERE latitude = 50.0 AND longitude = 10.01", [], |r| r.get(0))
            .expect("site B")
    };

    // Gruppenmitglied und unbekannte Kennung: NotFound.
    assert!(matches!(env.library.set_place(b_id, &PlaceSettings::default()), Err(IndexError::NotFound(_))));
    assert!(matches!(env.library.set_place(999_999, &PlaceSettings::default()), Err(IndexError::NotFound(_))));

    // Namensgrenze: 60 Zeichen erlaubt (auch Umlaute), 61 abgelehnt.
    let too_long = PlaceSettings { name: Some("ä".repeat(61)), ..PlaceSettings::default() };
    assert!(matches!(env.library.set_place(a_id, &too_long), Err(IndexError::Invalid(_))));
    let max_name = "ä".repeat(60);
    let max_ok = PlaceSettings { name: Some(max_name.clone()), ..PlaceSettings::default() };
    env.library.set_place(a_id, &max_ok).expect("60 Zeichen erlaubt");
    assert_eq!(env.library.places().expect("60 Zeichen")[0].name.as_deref(), Some(max_name.as_str()));

    // Leerer oder nur aus Leerzeichen bestehender Name zählt als None.
    env.library
        .set_place(a_id, &PlaceSettings { name: Some("   ".into()), ..PlaceSettings::default() })
        .expect("Leerer Name");
    assert_eq!(env.library.places().expect("Kein Name")[0].name, None);

    // Name, Dach und Richtungen setzen.
    let directions = [
        DirectionChoice::Blocked,
        DirectionChoice::Free,
        DirectionChoice::Learned,
        DirectionChoice::Free,
        DirectionChoice::Blocked,
        DirectionChoice::Learned,
        DirectionChoice::Free,
        DirectionChoice::Blocked,
    ];
    env.library
        .set_place(
            a_id,
            &PlaceSettings { name: Some("  Balkon Süd  ".into()), roof: true, directions },
        )
        .expect("Standort speichern");

    // Nachbarort B bekommt deutlich mehr Aufnahmen als A, danach Neustart und neuer Scan.
    for i in 3..=12 {
        write_light_spec(
            &env.lib_dir.join(format!("P/lights/B{i:02}.fit")),
            &LightSpec {
                object: "M 31",
                filter: "IRCUT",
                exptime: 20.0,
                date_obs: &format!("2026-12-06T22:{i:02}:00"),
                ra: 10.68,
                dec: 41.27,
                site: site_b,
            },
        );
    }

    let db_path = env.db_path.clone();
    let _tmp = env._tmp;
    drop(env.library);

    let reopened = Library::open(&db_path).expect("Neustart");
    let cancel = AtomicBool::new(false);
    reopened.scan(&ScanOptions::default(), &|_| {}, &cancel).expect("Neuer Scan");

    let after = reopened.places().expect("Standorte nach Neustart");
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].id, a_id, "festgehaltener Standort bleibt Anker trotz häufigerem Nachbar");
    assert_eq!(after[0].frames, 16);
    assert_eq!(after[0].name.as_deref(), Some("Balkon Süd"));
    assert!(after[0].roof);
    assert_eq!(after[0].directions, directions);

    // Alle Ordner entfernen: festgehaltener Standort bleibt mit 0 Aufnahmen erhalten.
    reopened.set_roots(&[]).expect("Ordner entfernen");
    let zero = reopened.places().expect("Standort mit 0 Aufnahmen");
    assert_eq!(zero.len(), 1);
    assert_eq!(zero[0].id, a_id);
    assert_eq!(zero[0].frames, 0);
    assert_eq!(zero[0].nights, 0);
    assert_eq!(zero[0].name.as_deref(), Some("Balkon Süd"));
    assert!(zero[0].roof);
    assert_eq!(zero[0].directions, directions);
    assert!(reopened.place_sky(a_id).expect("Leerer Himmel").sights.is_empty());

    // Kaputte oder zu kurze JSON-Liste in `directions` gilt als lauter `learned`.
    for bad in ["{kaputt", "[\"free\",\"blocked\"]"] {
        {
            let conn = rusqlite::Connection::open(&db_path).expect("SQLite");
            conn.execute("UPDATE place SET directions = ?1 WHERE site_id = ?2", rusqlite::params![bad, a_id])
                .expect("Kaputte Richtungen schreiben");
        }
        let cards = reopened.places().expect("Kaputte Richtungen lesen");
        assert_eq!(cards[0].directions, [DirectionChoice::Learned; DIRECTIONS]);
    }
}

/// 4. `place_sky`: Richtung zur Mitte der Belichtung stimmt auf 0,05° mit `sky_at` und `horizontal` überein,
///    Höhen <= 0° entfallen, Bahnen trennen bei Pause (> 20 min) und Sprung (> 2°), höchstens 24 Punkte, < 5 entfallen.
#[test]
fn place_sky_matches_astronomy_and_builds_and_thins_tracks() {
    // Teil A: Einzelaufnahme mit 120 s Belichtung (Mitte = +60 s) gegen sky_at und horizontal prüfen,
    // dazu eine Aufnahme unter dem Horizont (Dec -60° bei 50° N ist immer unter 0°).
    let env_a = TestEnv::new();
    let eq_c9 = Equatorial { ra: 344.500_005, dec: 62.787_778 };
    let site = Site::new(50.0, 10.0).expect("Site");
    write_light(
        &env_a.lib_dir.join("Cave/lights/L1.fit"),
        "C 9",
        "LP",
        120.0,
        "2026-12-06T21:00:00",
        eq_c9.ra,
        eq_c9.dec,
    );
    write_light(
        &env_a.lib_dir.join("Sued/lights/Under.fit"),
        "Suedpol",
        "LP",
        20.0,
        "2026-12-06T21:05:00",
        83.82,
        -60.0,
    );
    env_a.scan();

    let place_id = env_a.library.places().expect("Standorte")[0].id;
    assert!(matches!(env_a.library.place_sky(999_999), Err(IndexError::NotFound(_))));

    let sky_a = env_a.library.place_sky(place_id).expect("place_sky");
    assert_eq!(sky_a.sights.len(), 1, "Aufnahme unter 0° muss entfallen");
    assert!(sky_a.tracks.is_empty(), "einzelne Aufnahme bildet keine Bahn");

    let mid_ms = parse_utc("2026-12-06T21:01:00Z").expect("Mitte");
    let expected_sky = sky_at(eq_c9, mid_ms, Some(site));
    let jd_mid = julian_day(mid_ms);
    let expected_hor = horizontal(precess_from_j2000(eq_c9, jd_mid), jd_mid, site);

    let got = sky_a.sights[0];
    assert!(
        (got.altitude - expected_sky.target_altitude.expect("Höhe")).abs() < 0.05,
        "Höhe weicht von sky_at ab: {got:?} vs {expected_sky:?}"
    );
    assert!(
        (got.altitude - expected_hor.altitude).abs() < 0.05,
        "Höhe weicht von horizontal ab: {got:?} vs {expected_hor:?}"
    );
    let az_diff = ((got.azimuth - expected_hor.azimuth + 540.0).rem_euclid(360.0) - 180.0).abs();
    assert!(az_diff < 0.05, "Azimut weicht von horizontal ab: {got:?} vs {expected_hor:?}");

    // Teil B: Bahnen mit Sprung (> 2°), Pause (20 min bleibt zusammen, 26 min trennt),
    // zu kurzer Reihe (4 Aufnahmen entfallen) und langer Reihe (40 -> 24 Punkte, Enden bleiben).
    let env_b = TestEnv::new();

    // Bahn 1: 6 Aufnahmen C 9 (20:00..20:05).
    for i in 0..6 {
        write_light(
            &env_b.lib_dir.join(format!("P/lights/T1_{i:02}.fit")),
            "C 9",
            "LP",
            20.0,
            &format!("2026-12-06T20:{i:02}:00"),
            344.5,
            62.8,
        );
    }

    // Sprung > 2° sofort danach (20:06) auf M 31 -> Bahn 2 (5 Aufnahmen), inklusive genau 20 min Pause
    // (20:08 -> 20:28) und kleinem Versatz (< 2°), was noch zusammenbleibt.
    let track2_specs = [
        ("2026-12-06T20:06:00", 10.7, 41.3),
        ("2026-12-06T20:07:00", 10.7, 41.3),
        ("2026-12-06T20:08:00", 10.7, 41.3),
        ("2026-12-06T20:28:00", 11.7, 41.3),
        ("2026-12-06T20:29:00", 11.7, 41.3),
    ];
    for (i, &(ts, ra, dec)) in track2_specs.iter().enumerate() {
        write_light(&env_b.lib_dir.join(format!("P/lights/T2_{i:02}.fit")), "M 31", "IRCUT", 20.0, ts, ra, dec);
    }

    // Pause 26 min (20:29 -> 20:55), danach nur 4 Aufnahmen -> entfällt aus tracks, bleibt in sights.
    for i in 0..4 {
        write_light(
            &env_b.lib_dir.join(format!("P/lights/Short_{i:02}.fit")),
            "M 31",
            "IRCUT",
            20.0,
            &format!("2026-12-06T20:{:02}:00", 55 + i),
            11.7,
            41.3,
        );
    }

    // Pause 27 min (20:58 -> 21:25), danach 40 Aufnahmen im Minutenabstand -> auf 24 Punkte ausgedünnt.
    for i in 0..40 {
        let total_min = 25 + i;
        let hour = 21 + total_min / 60;
        let minute = total_min % 60;
        write_light(
            &env_b.lib_dir.join(format!("P/lights/T3_{i:02}.fit")),
            "M 31",
            "IRCUT",
            20.0,
            &format!("2026-12-06T{hour:02}:{minute:02}:00"),
            11.7,
            41.3,
        );
    }

    env_b.scan();
    let place_b = env_b.library.places().expect("Standort B")[0].id;
    let sky_b = env_b.library.place_sky(place_b).expect("place_sky B");

    assert_eq!(sky_b.sights.len(), 6 + 5 + 4 + 40);
    assert_eq!(sky_b.tracks.len(), 3);
    assert_eq!(sky_b.tracks[0].len(), 6);
    assert_eq!(sky_b.tracks[1].len(), 5);
    assert_eq!(sky_b.tracks[2].len(), 24);
    assert_eq!(sky_b.tracks[0][0], sky_b.sights[0]);
    assert_eq!(sky_b.tracks[0][5], sky_b.sights[5]);
    assert_eq!(sky_b.tracks[1][0], sky_b.sights[6]);
    assert_eq!(sky_b.tracks[1][4], sky_b.sights[10]);
    assert_eq!(sky_b.tracks[2][0], sky_b.sights[15]);
    assert_eq!(sky_b.tracks[2][23], sky_b.sights[54]);
}

/// 5. Zielzeiten: setzen, ändern, löschen, Schreibweise des Filters egal, Grenzen, Zusammenlegen,
///    Entfernen und Wiederhinzufügen auf anderem Pfad (inkl. `complete_from` und kaputtem JSON), Löschen mit Projekt.
#[test]
fn goals_validation_merge_memory_recall_and_cascade_delete() {
    let env = TestEnv::new();

    write_light(&env.lib_dir.join("Orion/lights/L1.fit"), "M 42", "LP", 20.0, "2026-12-05T21:00:00", 83.82, -5.39);
    write_light(
        &env.arch_dir.join("Fremd/lights/A1.fit"),
        "XYZ 999",
        "IRCUT",
        20.0,
        "2026-12-05T22:00:00",
        180.0,
        20.0,
    );
    env.scan();

    let projects = env.library.projects().expect("Projekte");
    let orion_id = projects.iter().find(|p| p.name == "Orion").expect("Orion").id;
    let fremd_id = projects.iter().find(|p| p.name == "Fremd").expect("Fremd").id;
    let fremd_loc_id = env.library.project(fremd_id).expect("Fremd Detail").locations[0].id;

    // Grenzen und Fehlerfälle.
    assert!(env.library.goals().expect("Leer").is_empty());
    assert!(matches!(env.library.set_goal(orion_id, "", Some(3_600)), Err(IndexError::Invalid(_))));
    assert!(matches!(env.library.set_goal(orion_id, "   ", Some(3_600)), Err(IndexError::Invalid(_))));
    assert!(matches!(
        env.library.set_goal(orion_id, &"F".repeat(21), Some(3_600)),
        Err(IndexError::Invalid(_))
    ));
    assert!(matches!(
        env.library.set_goal(orion_id, "LP", Some(*GOAL_RANGE.start() - 1)),
        Err(IndexError::Invalid(_))
    ));
    assert!(matches!(
        env.library.set_goal(orion_id, "LP", Some(*GOAL_RANGE.end() + 1)),
        Err(IndexError::Invalid(_))
    ));
    assert!(matches!(env.library.set_goal(999_999, "LP", Some(3_600)), Err(IndexError::NotFound(_))));
    assert!(matches!(env.library.set_goal(999_999, "LP", None), Err(IndexError::NotFound(_))));

    // Setzen, Groß-/Kleinschreibung, Ändern, Löschen.
    env.library.set_goal(orion_id, "  lp ", Some(*GOAL_RANGE.start())).expect("Untergrenze");
    env.library.set_goal(orion_id, "Ircut", Some(*GOAL_RANGE.end())).expect("Obergrenze");
    env.library.set_goal(orion_id, &"x".repeat(20), Some(7_200)).expect("20 Zeichen");
    env.library.set_goal(orion_id, &"X".repeat(20), None).expect("20 Zeichen löschen");
    env.library.set_goal(orion_id, "Lp", Some(14_400)).expect("Ändern");
    env.library.set_goal(orion_id, "ircut", None).expect("Löschen");
    env.library.set_goal(orion_id, "HA", None).expect("Nicht vorhandenes löschen");

    let goals = env.library.goals().expect("Zielzeiten");
    assert_eq!(goals.get(&orion_id).and_then(|m| m.get("LP")), Some(&14_400));
    assert_eq!(goals[&orion_id].len(), 1);

    // Zusammenlegen über `link_location`: `keep` (Orion) gewinnt bei LP, erbt IRCUT von `drop` (Fremd).
    env.library.set_goal(fremd_id, "LP", Some(28_800)).expect("Fremd LP");
    env.library.set_goal(fremd_id, "IRCUT", Some(7_200)).expect("Fremd IRCUT");
    env.library.link_location(fremd_loc_id, orion_id).expect("Zusammenlegen");

    let merged_goals = env.library.goals().expect("Nach Zusammenlegen");
    assert!(!merged_goals.contains_key(&fremd_id));
    let orion_goals = merged_goals.get(&orion_id).expect("Orion Zielzeiten");
    assert_eq!(orion_goals.get("LP"), Some(&14_400), "keep gewinnt je Filter");
    assert_eq!(orion_goals.get("IRCUT"), Some(&7_200), "fehlender Filter wandert von drop");

    // Alle Ordner entfernen: Projekt verschwindet (inkl. Zielzeiten aus `goal`), landet im Gedächtnis
    // obwohl Orion sonst keine Nutzerangaben hat.
    env.library.set_roots(&[]).expect("Wurzeln entfernen");
    assert!(env.library.goals().expect("Keine aktiven Zielzeiten").is_empty());
    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 1);

    // Auf anderem Pfad wieder hinzufügen, Scan vor recall abbrechen, eigene Zielzeit für LP setzen ->
    // beim vollständigen Scan gewinnt die neue Zielzeit, IRCUT kommt aus dem Gedächtnis zurück.
    let moved_lib = env._tmp.path().join("neues_laufwerk");
    fs::rename(&env.lib_dir, &moved_lib).expect("Bibliothek verschieben");
    let moved_root = RootConfig { path: moved_lib, role: RootRole::Library };
    env.library.set_roots(std::slice::from_ref(&moved_root)).expect("Neuen Pfad setzen");

    let cancel = AtomicBool::new(false);
    let partial = env
        .library
        .scan(
            &ScanOptions::default(),
            &|p| {
                if p.phase == ScanPhase::Lights {
                    cancel.store(true, Ordering::Relaxed);
                }
            },
            &cancel,
        )
        .expect("Abgebrochener Scan");
    assert!(partial.cancelled);

    let orion_new = env.library.projects().expect("Orion neu")[0].id;
    env.library.set_goal(orion_new, "LP", Some(21_600)).expect("Neue Zielzeit LP");
    env.scan();
    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 0);

    let recalled = env.library.goals().expect("Nach Wiederherstellen");
    let map = recalled.get(&orion_new).expect("Wiederhergestellt");
    assert_eq!(map.get("LP"), Some(&21_600), "neue Angabe gewinnt");
    assert_eq!(map.get("IRCUT"), Some(&7_200), "gemerkter Filter kehrt zurück");

    // Zweimal entfernen ohne recall dazwischen prüft `complete_from`: neue Filter gewinnen, alte bleiben.
    env.library.set_roots(&[]).expect("Erstes Entfernen");
    env.library.set_roots(std::slice::from_ref(&moved_root)).expect("Wieder anlegen");
    let cancel2 = AtomicBool::new(false);
    env.library
        .scan(
            &ScanOptions::default(),
            &|p| {
                if p.phase == ScanPhase::Lights {
                    cancel2.store(true, Ordering::Relaxed);
                }
            },
            &cancel2,
        )
        .expect("Zweiter abgebrochener Scan");
    let orion_mid = env.library.projects().expect("Orion Mitte")[0].id;
    env.library.set_goal(orion_mid, "LP", Some(36_000)).expect("Neuere LP");
    env.library.set_goal(orion_mid, "HA", Some(18_000)).expect("Neuer Filter HA");
    env.library.set_roots(&[]).expect("Zweites Entfernen vor recall");
    env.library.set_roots(std::slice::from_ref(&moved_root)).expect("Erneut hinzufügen");
    env.scan();

    let orion_final = env.library.projects().expect("Orion final")[0].id;
    let final_goals = env.library.goals().expect("Nach complete_from");
    let final_map = final_goals.get(&orion_final).expect("Alle drei Filter");
    assert_eq!(final_map.get("LP"), Some(&36_000));
    assert_eq!(final_map.get("HA"), Some(&18_000));
    assert_eq!(final_map.get("IRCUT"), Some(&7_200));

    // Kaputtes JSON in `project_memory.goals` bricht den Scan nicht ab.
    env.library.set_roots(&[]).expect("Entfernen für Kaputt-Test");
    {
        let conn = rusqlite::Connection::open(&env.db_path).expect("SQLite");
        conn.execute("UPDATE project_memory SET goals = '{kaputt'", []).expect("Kaputtes JSON schreiben");
    }
    env.library.set_roots(&[moved_root]).expect("Zurück für Kaputt-Test");
    env.scan();
    assert!(env.library.goals().expect("Keine Zielzeiten bei kaputtem JSON").is_empty());
    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 0);

    // Projekt löschen löscht seine Zielzeiten über ON DELETE CASCADE mit.
    let pid = env.library.projects().expect("Projekt")[0].id;
    env.library.set_goal(pid, "LP", Some(10_000)).expect("Zielzeit vor Löschen");
    assert_eq!(env.count("SELECT COUNT(*) FROM goal"), 1);
    {
        let conn = rusqlite::Connection::open(&env.db_path).expect("SQLite");
        conn.pragma_update(None, "foreign_keys", "ON").expect("FK an");
        conn.execute("DELETE FROM project WHERE id = ?1", [pid]).expect("Projekt löschen");
    }
    assert_eq!(env.count("SELECT COUNT(*) FROM goal"), 0);

    // Eine geänderte Zielzeit zählt als Nutzerangabe (`has_user_data`): Beim Zusammenführen von Bibliothek
    // und Archiv bleibt das Bibliotheksprojekt mit seiner Kennung bestehen, wenn es nur eine Zielzeit hat.
    let env_u = TestEnv::new();
    write_light(
        &env_u.arch_dir.join("M31_Archiv/lights/a1.fit"),
        "M 31",
        "IRCUT",
        20.0,
        "2026-10-08T22:00:00",
        10.68,
        41.27,
    );
    env_u.scan();
    let arch_id = env_u.library.projects().expect("Archivprojekt")[0].id;

    write_light(
        &env_u.lib_dir.join("Andromeda/lights/l1.fit"),
        "M 31",
        "IRCUT",
        20.0,
        "2026-10-09T22:00:00",
        10.68,
        41.27,
    );
    let cancel_u = AtomicBool::new(false);
    let partial_u = env_u
        .library
        .scan(
            &ScanOptions::default(),
            &|p| {
                if p.phase == ScanPhase::Lights {
                    cancel_u.store(true, Ordering::Relaxed);
                }
            },
            &cancel_u,
        )
        .expect("Abgebrochener Scan für has_user_data");
    assert!(partial_u.cancelled);
    let lib_id = env_u
        .library
        .projects()
        .expect("Beide Projekte")
        .into_iter()
        .find(|p| p.name == "Andromeda")
        .expect("Andromeda")
        .id;
    env_u.library.set_goal(lib_id, "IRCUT", Some(10_800)).expect("Nur Zielzeit setzen");

    let report_u = env_u.scan();
    assert_eq!(report_u.merged, vec![MergedProject { from: arch_id, into: lib_id }]);
    assert_eq!(env_u.library.goals().expect("Zielzeit nach Merge")[&lib_id].get("IRCUT"), Some(&10_800));
}

/// 6. Merkliste: hinzufügen, doppelt hinzufügen (Upsert), Ausschnitt ändern, entfernen, freie Stelle,
///    kaputtes JSON und alle Grenzen.
#[test]
fn wishes_upsert_update_remove_corrupt_frame_and_all_bounds() {
    let env = TestEnv::new();

    let frame1 = FramePlan {
        center: (314.7, 44.3),
        rotation: 15.0,
        columns: 1,
        rows: 1,
        overlap: 0.0,
        scope: None,
    };
    let frame2 = FramePlan {
        center: (315.0, 44.5),
        rotation: -45.0,
        columns: 3,
        rows: 2,
        overlap: 0.25,
        scope: None,
    };

    // Hinzufügen eines Katalogziels.
    let id1 = env
        .library
        .save_wish(
            &NewWish {
                object_id: Some("openngc:NGC7000".into()),
                title: "  Nordamerikanebel  ".into(),
                code: Some("NGC 7000".into()),
                ra: 314.7,
                dec: 44.3,
                note: Some("Erste Notiz".into()),
                frame: Some(frame1.clone()),
            },
            1_000,
        )
        .expect("Ersten Eintrag speichern");

    let list = env.library.wishes().expect("Merkliste");
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].id, id1);
    assert_eq!(list[0].title, "Nordamerikanebel");
    assert_eq!(list[0].note, "Erste Notiz");
    assert_eq!(list[0].frame, Some(frame1.clone()));
    assert_eq!(list[0].added_ms, 1_000);

    // Doppelt hinzufügen desselben Katalogobjekts: aktualisiert vorhandene Zeile, behält added_ms,
    // ändert note/frame nur, wenn angegeben.
    let id1_again = env
        .library
        .save_wish(
            &NewWish {
                object_id: Some("openngc:NGC7000".into()),
                title: "Nordamerikanebel Mosaik".into(),
                code: None,
                ra: 314.7,
                dec: 44.3,
                note: None,
                frame: Some(frame2.clone()),
            },
            2_000,
        )
        .expect("Upsert mit neuem Ausschnitt");
    assert_eq!(id1_again, id1);
    let after_upsert1 = env.library.wishes().expect("Nach Upsert 1");
    assert_eq!(after_upsert1.len(), 1);
    assert_eq!(after_upsert1[0].title, "Nordamerikanebel Mosaik");
    assert_eq!(after_upsert1[0].code.as_deref(), Some("NGC 7000"));
    assert_eq!(after_upsert1[0].note, "Erste Notiz");
    assert_eq!(after_upsert1[0].frame, Some(frame2.clone()));
    assert_eq!(after_upsert1[0].added_ms, 1_000);

    let id1_note = env
        .library
        .save_wish(
            &NewWish {
                object_id: Some("openngc:NGC7000".into()),
                title: "Nordamerikanebel Mosaik".into(),
                code: Some("NGC 7000".into()),
                ra: 314.7,
                dec: 44.3,
                note: Some("Zweite Notiz".into()),
                frame: None,
            },
            3_000,
        )
        .expect("Upsert mit neuer Notiz");
    assert_eq!(id1_note, id1);
    let after_upsert2 = env.library.wishes().expect("Nach Upsert 2");
    assert_eq!(after_upsert2[0].note, "Zweite Notiz");
    assert_eq!(after_upsert2[0].frame, Some(frame2.clone()));
    assert_eq!(after_upsert2[0].added_ms, 1_000);

    // Freie Stellen ohne object_id sind immer neue Einträge; Liste ist neueste zuerst.
    let free1 = env
        .library
        .save_wish(
            &NewWish {
                object_id: None,
                title: "Dunkelnebel im Schwan".into(),
                code: None,
                ra: 300.0,
                dec: 40.0,
                note: None,
                frame: None,
            },
            4_000,
        )
        .expect("Freie Stelle 1");
    let free2 = env
        .library
        .save_wish(
            &NewWish {
                object_id: None,
                title: "Dunkelnebel im Schwan".into(),
                code: None,
                ra: 300.0,
                dec: 40.0,
                note: Some("Andere Stelle".into()),
                frame: None,
            },
            5_000,
        )
        .expect("Freie Stelle 2");
    assert_ne!(free1, free2);
    let ids: Vec<i64> = env.library.wishes().expect("Reihenfolge").iter().map(|w| w.id).collect();
    assert_eq!(ids, vec![free2, free1, id1]);

    // `update_wish` auf Katalogeintrag ändert nur title, note, frame (nie ra/dec/object_id/added_ms).
    env.library
        .update_wish(&Wish {
            id: id1,
            object_id: None,
            title: "  Geänderter Titel  ".into(),
            code: None,
            ra: 10.0,
            dec: 20.0,
            note: "Bearbeitete Notiz".into(),
            frame: None,
            added_ms: 9_999,
        })
        .expect("Katalogeintrag ändern");
    let updated1 = env.library.wishes().expect("Nach Update 1").into_iter().find(|w| w.id == id1).expect("id1");
    assert_eq!(updated1.title, "Geänderter Titel");
    assert_eq!(updated1.note, "Bearbeitete Notiz");
    assert_eq!(updated1.frame, None);
    assert_eq!(updated1.object_id.as_deref(), Some("openngc:NGC7000"));
    assert!((updated1.ra - 314.7).abs() < 1e-12);
    assert!((updated1.dec - 44.3).abs() < 1e-12);
    assert_eq!(updated1.added_ms, 1_000);

    // `update_wish` auf freier Stelle ändert auch ra und dec.
    env.library
        .update_wish(&Wish {
            id: free1,
            object_id: None,
            title: "Verschobene Stelle".into(),
            code: None,
            ra: 305.5,
            dec: 42.25,
            note: "Mit Ausschnitt".into(),
            frame: Some(frame2.clone()),
            added_ms: 4_000,
        })
        .expect("Freie Stelle ändern");
    let updated_free =
        env.library.wishes().expect("Nach Update 2").into_iter().find(|w| w.id == free1).expect("free1");
    assert_eq!(updated_free.title, "Verschobene Stelle");
    assert_eq!(updated_free.note, "Mit Ausschnitt");
    assert_eq!(updated_free.frame, Some(frame2));
    assert!((updated_free.ra - 305.5).abs() < 1e-12);
    assert!((updated_free.dec - 42.25).abs() < 1e-12);

    // Unbekannte Kennung bei `update_wish`: NotFound.
    assert!(matches!(
        env.library.update_wish(&Wish { id: 999_999, ..updated_free.clone() }),
        Err(IndexError::NotFound(_))
    ));

    // Kaputtes JSON in `frame`: Eintrag erscheint ohne Ausschnitt, kein Fehler.
    {
        let conn = rusqlite::Connection::open(&env.db_path).expect("SQLite");
        conn.execute("UPDATE wish SET frame = '{kaputt' WHERE id = ?1", [free1])
            .expect("Kaputtes JSON setzen");
    }
    let broken_free =
        env.library.wishes().expect("Trotz kaputtem JSON").into_iter().find(|w| w.id == free1).expect("free1");
    assert_eq!(broken_free.frame, None);

    // Entfernen (auch doppelt und unbekannt: kein Fehler).
    env.library.remove_wish(free2).expect("Entfernen");
    env.library.remove_wish(free2).expect("Erneut entfernen");
    env.library.remove_wish(999_999).expect("Unbekannt entfernen");
    assert_eq!(env.library.wishes().expect("Nach Entfernen").len(), 2);

    // Alle Grenzen prüfen: erlaubte Extremwerte.
    let edge_frame = FramePlan {
        center: (0.0, -90.0),
        rotation: 0.0,
        columns: 10,
        rows: 10,
        overlap: 0.5,
        scope: None,
    };
    let edge_id = env
        .library
        .save_wish(
            &NewWish {
                object_id: None,
                title: "ü".repeat(120),
                code: None,
                ra: 0.0,
                dec: 90.0,
                note: None,
                frame: Some(edge_frame),
            },
            6_000,
        )
        .expect("Erlaubte Grenzen");
    env.library.remove_wish(edge_id).expect("Aufräumen");

    // Ungültige Werte bei `save_wish` und `update_wish`.
    let base = NewWish {
        object_id: None,
        title: "Test".into(),
        code: None,
        ra: 100.0,
        dec: 20.0,
        note: None,
        frame: Some(frame1.clone()),
    };
    let bad_wishes = [
        NewWish { title: String::new(), ..base.clone() },
        NewWish { title: "   ".into(), ..base.clone() },
        NewWish { title: "ü".repeat(121), ..base.clone() },
        NewWish { ra: -0.01, ..base.clone() },
        NewWish { ra: 360.0, ..base.clone() },
        NewWish { ra: f64::NAN, ..base.clone() },
        NewWish { ra: f64::INFINITY, ..base.clone() },
        NewWish { dec: -90.01, ..base.clone() },
        NewWish { dec: 90.01, ..base.clone() },
        NewWish { dec: f64::NAN, ..base.clone() },
        NewWish { frame: Some(FramePlan { center: (-1.0, 0.0), ..frame1.clone() }), ..base.clone() },
        NewWish { frame: Some(FramePlan { center: (360.0, 0.0), ..frame1.clone() }), ..base.clone() },
        NewWish { frame: Some(FramePlan { center: (10.0, 90.1), ..frame1.clone() }), ..base.clone() },
        NewWish { frame: Some(FramePlan { center: (10.0, -90.1), ..frame1.clone() }), ..base.clone() },
        NewWish { frame: Some(FramePlan { rotation: f64::NAN, ..frame1.clone() }), ..base.clone() },
        NewWish { frame: Some(FramePlan { rotation: f64::INFINITY, ..frame1.clone() }), ..base.clone() },
        NewWish { frame: Some(FramePlan { columns: 0, ..frame1.clone() }), ..base.clone() },
        NewWish { frame: Some(FramePlan { columns: 11, ..frame1.clone() }), ..base.clone() },
        NewWish { frame: Some(FramePlan { rows: 0, ..frame1.clone() }), ..base.clone() },
        NewWish { frame: Some(FramePlan { rows: 11, ..frame1.clone() }), ..base.clone() },
        NewWish { frame: Some(FramePlan { overlap: -0.01, ..frame1.clone() }), ..base.clone() },
        NewWish { frame: Some(FramePlan { overlap: 0.51, ..frame1.clone() }), ..base.clone() },
        NewWish { frame: Some(FramePlan { overlap: f64::NAN, ..frame1.clone() }), ..base.clone() },
    ];
    for bad in &bad_wishes {
        assert!(matches!(env.library.save_wish(bad, 7_000), Err(IndexError::Invalid(_))), "save_wish: {bad:?}");
        let as_wish = Wish {
            id: id1,
            object_id: bad.object_id.clone(),
            title: bad.title.clone(),
            code: bad.code.clone(),
            ra: bad.ra,
            dec: bad.dec,
            note: String::new(),
            frame: bad.frame.clone(),
            added_ms: 1_000,
        };
        assert!(matches!(env.library.update_wish(&as_wish), Err(IndexError::Invalid(_))), "update_wish: {bad:?}");
    }
}
