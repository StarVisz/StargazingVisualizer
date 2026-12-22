//! Integrationstests für Index Stand 10: angenommene Standorte je Projekt für Aufnahmen ohne Ortsangabe.

use astro_index::model::{
    AssumedPlace, LinkSource, MergedProject, PlaceSettings, RootConfig, RootRole, ScanPhase, ScanProgress,
};
use astro_index::{IndexError, Library, ScanOptions};
use astro_night::{Equatorial, Site, parse_utc, sky_at, twilight};
use astro_plan::distance_km;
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

struct LightSpec<'a> {
    object: &'a str,
    filter: &'a str,
    exptime: f64,
    date_obs: &'a str,
    ra: f64,
    dec: f64,
    site: Option<(f64, f64)>,
}

fn write_light_spec(path: &Path, spec: &LightSpec<'_>) {
    let mut cards = vec![
        FitsCard::Text("OBJECT", spec.object),
        FitsCard::Text("FILTER", spec.filter),
        FitsCard::Real("EXPTIME", spec.exptime),
        FitsCard::Real("GAIN", 80.0),
        FitsCard::Real("CCD-TEMP", 12.5),
        FitsCard::Int("FOCUSPOS", 1500),
        FitsCard::Text("DATE-OBS", spec.date_obs),
        FitsCard::Real("RA", spec.ra),
        FitsCard::Real("DEC", spec.dec),
    ];
    if let Some((lat, lon)) = spec.site {
        cards.push(FitsCard::Real("SITELAT", lat));
        cards.push(FitsCard::Real("SITELONG", lon));
        cards.push(FitsCard::Text("CREATOR", "ZWO Seestar S30 Pro"));
    } else {
        cards.push(FitsCard::Text("TELESCOP", "DWARFIII"));
    }
    write_fits(path, 16, 16, &cards);
}

fn write_light_without_site(path: &Path, object: &str, date_obs: &str, ra: f64, dec: f64) {
    write_light_spec(
        path,
        &LightSpec { object, filter: "IRCUT", exptime: 20.0, date_obs, ra, dec, site: None },
    );
}

fn write_light_at(path: &Path, object: &str, date_obs: &str, ra: f64, dec: f64, site: (f64, f64)) {
    write_light_spec(
        path,
        &LightSpec { object, filter: "IRCUT", exptime: 20.0, date_obs, ra, dec, site: Some(site) },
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

    fn force_scan(&self) -> astro_index::model::ScanReport {
        let cancel = AtomicBool::new(false);
        self.library
            .scan(&ScanOptions { force: true, ..ScanOptions::default() }, &|_| {}, &cancel)
            .expect("Force-Scan ausführen")
    }

    fn project_id(&self, name: &str) -> i64 {
        self.library
            .projects()
            .expect("Projekte")
            .into_iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("Projekt {name} nicht gefunden"))
            .id
    }

    fn count(&self, sql: &str) -> i64 {
        let conn = rusqlite::Connection::open(&self.db_path).expect("SQLite öffnen");
        conn.query_row(sql, [], |r| r.get(0)).expect("Zählen")
    }

    fn site_exists(&self, site_id: i64) -> bool {
        let conn = rusqlite::Connection::open(&self.db_path).expect("SQLite öffnen");
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM site WHERE id = ?1", [site_id], |r| r.get(0))
            .expect("site prüfen");
        count > 0
    }

    fn arch_root(&self) -> RootConfig {
        RootConfig { path: self.arch_dir.clone(), role: RootRole::Archive }
    }
}

/// 1. Migration von Stand 9 auf Stand 10 behält vorhandene Daten unverändert und Aufnahmen mit Ort behalten ihn.
#[test]
fn migration_from_version_nine_keeps_existing_data_and_real_sites() {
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
            include_str!("../src/migration_8.sql"),
            include_str!("../src/migration_9.sql"),
        ] {
            conn.execute_batch(sql).expect("Stand 9 aufbauen");
        }
        conn.execute_batch(
            r#"INSERT INTO root (id, path, role, scanned_ms) VALUES (1, 'X:\Astro', 'library', 0);
               INSERT INTO site (id, latitude, longitude) VALUES (1, 50.0, 10.0), (2, 50.2, 10.2);
               INSERT INTO place (site_id, name, roof, directions, manual)
                   VALUES (2, 'Wiese', 0, '["learned","learned","learned","learned","learned","learned","learned","learned"]', 1);
               INSERT INTO project (id, name, title, kind, notes)
                   VALUES (1, 'SeestarM31', 'Andromeda', 'deepsky', 'Notiz'),
                          (2, 'DwarfM42', NULL, 'deepsky', '');
               INSERT INTO location (id, project_id, root_id, folder, link_source)
                   VALUES (1, 1, 1, 'SeestarM31', 'library'),
                          (2, 2, 1, 'DwarfM42', 'library');
               INSERT INTO light_set (id, location_id, rel_path)
                   VALUES (1, 1, 'lights'),
                          (2, 2, 'lights');
               INSERT INTO light (light_set_id, file_name, size_bytes, modified_ms, filter, exposure_s,
                                  date_obs, night, ra, dec, site_id)
                   VALUES (1, 'S1.fit', 5760, 100, 'IRCUT', 20.0, '2026-12-06T21:00:00',
                           '2026-12-06', 10.68, 41.27, 1),
                          (2, 'D1.fit', 5760, 200, 'IRCUT', 20.0, '2026-12-06T21:05:00',
                           '2026-12-06', 83.82, -5.39, NULL);
               INSERT INTO project_memory (folder, title, notes, status, main_image, solved, goals, removed_ms)
                   VALUES ('AltProjekt', 'Alt', 'Merker', 'open', NULL, '[]', '{"LP":7200}', 1000);
               PRAGMA user_version = 9;"#,
        )
        .expect("Stand-9-Daten einfügen");
    }

    let library = Library::open(&db_path).expect("Auf Stand 10 migrieren");

    let backup = tmp.path().join("index-vor-stand-10.db");
    assert!(backup.is_file(), "Sicherung index-vor-stand-10.db fehlt");
    {
        let bconn = rusqlite::Connection::open(&backup).expect("Sicherung öffnen");
        let bver: i64 =
            bconn.pragma_query_value(None, "user_version", |r| r.get(0)).expect("Stand Sicherung");
        assert_eq!(bver, 9);
    }
    {
        let conn = rusqlite::Connection::open(&db_path).expect("Migrierte DB öffnen");
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0)).expect("Stand");
        assert_eq!(version, 10);

        let seestar_light: (Option<i64>, i64) = conn
            .query_row("SELECT site_id, site_assumed FROM light WHERE file_name = 'S1.fit'", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .expect("S1.fit");
        assert_eq!(seestar_light, (Some(1), 0));

        let dwarf_light: (Option<i64>, i64) = conn
            .query_row("SELECT site_id, site_assumed FROM light WHERE file_name = 'D1.fit'", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .expect("D1.fit");
        assert_eq!(dwarf_light, (None, 0));

        let mem_place: Option<i64> = conn
            .query_row("SELECT place_site_id FROM project_memory WHERE folder = 'AltProjekt'", [], |r| {
                r.get(0)
            })
            .expect("project_memory");
        assert_eq!(mem_place, None);
    }

    assert_eq!(library.assumed_place(1).expect("Seestar"), None);
    assert_eq!(
        library.assumed_place(2).expect("DWARF vor Scan"),
        Some(AssumedPlace { place: None, frames: 1, manual: false })
    );
    let places = library.places().expect("Standorte");
    assert_eq!(places.len(), 2);
    assert_eq!(places[0].id, 1);
    assert_eq!(places[0].frames, 1);
    assert_eq!(places[1].id, 2);
    assert!(places[1].manual);

    // Frischer Index steht direkt auf Stand 10 ohne Sicherung.
    let fresh_path = tmp.path().join("frisch").join("index.db");
    let _fresh = Library::open(&fresh_path).expect("Frischer Index");
    assert!(!tmp.path().join("frisch").join("index-vor-stand-10.db").exists());
    let fconn = rusqlite::Connection::open(&fresh_path).expect("Frische DB");
    let fver: i64 = fconn.pragma_query_value(None, "user_version", |r| r.get(0)).expect("Stand frisch");
    assert_eq!(fver, 10);
}

/// 2. Einlesen ohne Standort nimmt nichts an; danach weist `add_place` sofort zu und liefert Richtungen und Höhen.
#[test]
fn scan_without_places_assumes_nothing_then_add_place_assigns_immediately() {
    let env = TestEnv::new();
    for i in 0..3 {
        write_light_without_site(
            &env.lib_dir.join(format!("DwarfM45/lights/L_{i:02}.fit")),
            "M 45",
            &format!("2026-12-06T21:0{i}:00Z"),
            56.75,
            24.12,
        );
    }
    env.scan();

    let proj_id = env.project_id("DwarfM45");
    assert!(env.library.places().expect("Noch kein Standort").is_empty());
    assert_eq!(
        env.library.assumed_place(proj_id).expect("Ohne Standort"),
        Some(AssumedPlace { place: None, frames: 3, manual: false })
    );
    assert_eq!(env.count("SELECT COUNT(*) FROM project_place"), 0);
    assert_eq!(env.count("SELECT COUNT(*) FROM light WHERE site_id IS NOT NULL OR site_assumed != 0"), 0);

    let before_detail = env.library.project(proj_id).expect("Detail ohne Ort");
    assert_eq!(before_detail.sessions[0].sky.as_ref().expect("Sky").altitude_min, None);
    let before_chart = env.library.night_chart(proj_id, "2026-12-06").expect("Grafik ohne Ort");
    assert_eq!(before_chart.twilight, None);
    assert!(before_chart.curve.is_empty());

    // Standort anlegen weist sofort zu, ohne erneuten Scan.
    let place_id = env.library.add_place(50.0, 10.0, Some("Garten")).expect("Standort anlegen");
    let assumed = env.library.assumed_place(proj_id).expect("Angenommen").expect("Some");
    assert_eq!(assumed, AssumedPlace { place: Some(place_id), frames: 3, manual: false });
    let json = serde_json::to_string(&assumed).expect("JSON");
    assert!(!json.contains("50") && !json.contains("latitude") && !json.contains("longitude"), "{json}");

    let places = env.library.places().expect("Standorte danach");
    assert_eq!(places.len(), 1);
    assert_eq!(places[0].id, place_id);
    assert!(places[0].manual);
    assert_eq!(places[0].frames, 3);
    assert_eq!(places[0].nights, 1);
    assert_eq!(places[0].first_night.as_deref(), Some("2026-12-06"));

    let sky = env.library.place_sky(place_id).expect("Himmel am Standort");
    assert_eq!(sky.sights.len(), 3, "Angenommene Aufnahmen liefern Richtungen");

    let after_detail = env.library.project(proj_id).expect("Detail mit Ort");
    let session_sky = after_detail.sessions[0].sky.as_ref().expect("SessionSky");
    assert_eq!(session_sky.site_corrected, 0);
    assert!(session_sky.altitude_min.is_some());

    let after_chart = env.library.night_chart(proj_id, "2026-12-06").expect("Grafik mit Ort");
    assert_eq!(after_chart.site_corrected, 0);
    assert!(after_chart.twilight.is_some());
    assert!(!after_chart.curve.is_empty());
}

/// 3. Voreinstellung wechselt von A auf B: Altes Projekt bleibt bei A (auch bei Force-Scan und neuen Aufnahmen),
///    neues bekommt B; echter Ort gewinnt; `AssumedPlace.place` nennt immer die Gruppenkennung.
#[test]
fn project_keeps_assumed_place_across_default_change_force_scan_real_override_and_grouping() {
    let env = TestEnv::new();
    let place_a = env.library.add_place(50.0, 10.0, Some("Ort A")).expect("Ort A");
    let place_b = env.library.add_place(50.5, 10.5, Some("Ort B")).expect("Ort B");
    env.library.set_default_place(place_a).expect("A als Standard");

    for i in 1..=2 {
        write_light_without_site(
            &env.lib_dir.join(format!("Alt/lights/L{i}.fit")),
            "M 31",
            &format!("2026-12-05T21:0{i}:00Z"),
            10.68,
            41.27,
        );
    }
    env.scan();
    let alt_id = env.project_id("Alt");
    assert_eq!(
        env.library.assumed_place(alt_id).expect("Alt"),
        Some(AssumedPlace { place: Some(place_a), frames: 2, manual: false })
    );

    // Voreinstellung wechselt auf B; Alt bekommt eine weitere Aufnahme ohne Ort, Neu startet frisch.
    env.library.set_default_place(place_b).expect("B als Standard");
    write_light_without_site(
        &env.lib_dir.join("Alt/lights/L3.fit"),
        "M 31",
        "2026-12-05T21:03:00Z",
        10.68,
        41.27,
    );
    for i in 1..=2 {
        write_light_without_site(
            &env.lib_dir.join(format!("Neu/lights/N{i}.fit")),
            "M 42",
            &format!("2026-12-06T21:0{i}:00Z"),
            83.82,
            -5.39,
        );
    }
    env.scan();

    let neu_id = env.project_id("Neu");
    assert_eq!(
        env.library.assumed_place(alt_id).expect("Alt bleibt bei A"),
        Some(AssumedPlace { place: Some(place_a), frames: 3, manual: false })
    );
    assert_eq!(
        env.library.assumed_place(neu_id).expect("Neu bekommt B"),
        Some(AssumedPlace { place: Some(place_b), frames: 2, manual: false })
    );

    // Erzwungenes Einlesen ändert nichts an den gemerkten Standorten.
    env.force_scan();
    assert_eq!(
        env.library.assumed_place(alt_id).expect("Alt nach Force-Scan"),
        Some(AssumedPlace { place: Some(place_a), frames: 3, manual: false })
    );
    assert_eq!(
        env.library.assumed_place(neu_id).expect("Neu nach Force-Scan"),
        Some(AssumedPlace { place: Some(place_b), frames: 2, manual: false })
    );

    // Echter Ort gewinnt: L3.fit nennt nun seinen eigenen Ort (50.2, 10.2).
    write_light_at(
        &env.lib_dir.join("Alt/lights/L3.fit"),
        "M 31",
        "2026-12-05T21:03:00Z",
        10.68,
        41.27,
        (50.2, 10.2),
    );
    env.force_scan();

    assert_eq!(
        env.library.assumed_place(alt_id).expect("Alt mit einer echten Aufnahme"),
        Some(AssumedPlace { place: Some(place_a), frames: 2, manual: false })
    );
    assert_eq!(env.count("SELECT COUNT(*) FROM light WHERE file_name = 'L3.fit' AND site_assumed = 0"), 1);

    // Gruppierung: Ein gesetzter Standort 220 m neben dem gelernten (50.2, 10.2) übernimmt dessen Gruppe.
    let learned_c = env
        .library
        .place_positions()
        .expect("Positionen")
        .into_iter()
        .find(|p| (p.latitude - 50.2).abs() < 1e-6)
        .expect("50.2")
        .id;
    env.library.set_assumed_place(neu_id, learned_c).expect("Neu auf gelernten Ort");
    assert_eq!(
        env.library.assumed_place(neu_id).expect("Vor Gruppierung"),
        Some(AssumedPlace { place: Some(learned_c), frames: 2, manual: true })
    );

    let near_manual = env.library.add_place(50.202, 10.2, Some("Nahe Wiese")).expect("220 m daneben");
    assert!(env.library.places().expect("Mit Gruppe").iter().any(|p| p.id == near_manual));
    assert_eq!(
        env.library.assumed_place(neu_id).expect("Nach Gruppierung"),
        Some(AssumedPlace { place: Some(near_manual), frames: 2, manual: true })
    );
}

/// 4. `set_assumed_place` ändert nur Aufnahmen ohne eigenen Ort, zählt Duplikate einmal und prüft Fehlerfälle.
#[test]
fn set_assumed_place_only_changes_lights_without_own_site_in_mixed_project() {
    let env = TestEnv::new();
    let place_b = env.library.add_place(50.5, 10.5, Some("Feld")).expect("Feld");

    // Projekt mit 2 echten Aufnahmen bei (50.0, 10.0) und 3 Aufnahmen ohne Ort (eine davon doppelt im Archiv).
    for i in 1..=2 {
        write_light_at(
            &env.lib_dir.join(format!("Mix/lights/Real_{i}.fit")),
            "M 31",
            &format!("2026-12-05T21:0{i}:00Z"),
            10.68,
            41.27,
            (50.0, 10.0),
        );
    }
    for i in 1..=3 {
        write_light_without_site(
            &env.lib_dir.join(format!("Mix/lights/Dwarf_{i}.fit")),
            "M 31",
            &format!("2026-12-05T21:1{i}:00Z"),
            10.68,
            41.27,
        );
    }
    copy_file(&env.lib_dir.join("Mix/lights/Dwarf_1.fit"), &env.arch_dir.join("Mix/lights/Dwarf_1.fit"));

    // Zweites Projekt nur mit echten Aufnahmen.
    write_light_at(
        &env.lib_dir.join("NurEcht/lights/E1.fit"),
        "M 42",
        "2026-12-05T22:00:00Z",
        83.82,
        -5.39,
        (50.0, 10.0),
    );
    env.scan();

    let mix_id = env.project_id("Mix");
    let echt_id = env.project_id("NurEcht");
    let learned_a = env
        .library
        .place_positions()
        .expect("Positionen")
        .into_iter()
        .find(|p| (p.latitude - 50.0).abs() < 1e-6)
        .expect("50.0")
        .id;

    assert_eq!(env.library.assumed_place(echt_id).expect("NurEcht"), None);
    assert_eq!(
        env.library.assumed_place(mix_id).expect("Mix vor Wahl"),
        Some(AssumedPlace { place: Some(learned_a), frames: 3, manual: false })
    );

    // Fehlerfälle: unbekanntes Projekt oder unbekannter Standort.
    assert!(matches!(env.library.assumed_place(999_999), Err(IndexError::NotFound(_))));
    assert!(matches!(env.library.set_assumed_place(999_999, place_b), Err(IndexError::NotFound(_))));
    assert!(matches!(env.library.set_assumed_place(mix_id, 999_999), Err(IndexError::NotFound(_))));

    env.library.set_assumed_place(mix_id, place_b).expect("Auf Feld legen");
    assert_eq!(
        env.library.assumed_place(mix_id).expect("Mix nach Wahl"),
        Some(AssumedPlace { place: Some(place_b), frames: 3, manual: true })
    );

    // Echte Aufnahmen bleiben bei (50.0, 10.0) mit `site_assumed = 0`, angenommene liegen bei `place_b`.
    let places = env.library.places().expect("Standorte");
    let card_a = places.iter().find(|p| p.id == learned_a).expect("A");
    let card_b = places.iter().find(|p| p.id == place_b).expect("B");
    assert_eq!(card_a.frames, 3, "2 echte aus Mix + 1 aus NurEcht");
    assert_eq!(card_b.frames, 3, "3 angenommene aus Mix (Duplikat einmal gezählt)");

    assert_eq!(
        env.count(&format!(
            "SELECT COUNT(*) FROM light WHERE file_name LIKE 'Real_%' AND site_id = {learned_a} AND site_assumed = 0"
        )),
        2
    );
    assert_eq!(
        env.count(&format!(
            "SELECT COUNT(*) FROM light WHERE file_name LIKE 'Dwarf_%' AND site_id = {place_b} AND site_assumed = 1"
        )),
        4,
        "alle Kopien (3 in Bibliothek + 1 im Archiv) tragen den gewählten Ort"
    );
}

/// 5. `move_place` zieht Projekte und angenommene Aufnahmen mit; `remove_place` wechselt auf den neuen Standard
///    oder leert die Annahmen, wenn es der einzige Standort war, ohne dass der Standort wieder auftaucht.
#[test]
fn move_and_remove_place_update_assumed_projects_including_last_place() {
    // Teil A: Einziger Standort wird verschoben und dann gelöscht.
    let env_single = TestEnv::new();
    let only_id = env_single.library.add_place(50.0, 10.0, Some("Balkon")).expect("Balkon");
    for i in 1..=3 {
        write_light_without_site(
            &env_single.lib_dir.join(format!("P/lights/L{i}.fit")),
            "M 31",
            &format!("2026-12-06T21:0{i}:00Z"),
            10.68,
            41.27,
        );
    }
    env_single.scan();
    let p_id = env_single.project_id("P");
    env_single.library.set_assumed_place(p_id, only_id).expect("Wählen");

    let moved_id = env_single.library.move_place(only_id, 50.2, 10.2).expect("Verschieben");
    assert_ne!(moved_id, only_id);
    assert!(!env_single.site_exists(only_id), "alter unbenutzter Ort muss weg sein");
    assert_eq!(
        env_single.library.assumed_place(p_id).expect("Nach Verschieben"),
        Some(AssumedPlace { place: Some(moved_id), frames: 3, manual: true })
    );
    let places_moved = env_single.library.places().expect("Standorte nach Verschieben");
    assert_eq!(places_moved.len(), 1);
    assert_eq!(places_moved[0].id, moved_id);
    assert_eq!(places_moved[0].frames, 3);
    assert!(places_moved[0].manual);

    // Einzigen Standort löschen: angenommene Aufnahmen verhindern es nicht und lassen ihn nicht wieder auftauchen.
    env_single.library.remove_place(moved_id).expect("Letzten Standort löschen");
    assert!(!env_single.site_exists(moved_id), "gelöschter Ort muss weg sein");
    assert!(env_single.library.places().expect("Leer nach Löschen").is_empty());
    assert_eq!(
        env_single.library.assumed_place(p_id).expect("Ohne Standort danach"),
        Some(AssumedPlace { place: None, frames: 3, manual: false })
    );
    assert_eq!(env_single.count("SELECT COUNT(*) FROM project_place"), 0);
    assert_eq!(
        env_single.count("SELECT COUNT(*) FROM light WHERE site_id IS NOT NULL OR site_assumed != 0"),
        0
    );

    // Teil B: Zwei Standorte; Löschen des ersten setzt dessen Projekte auf den zweiten mit `manual = 0`.
    let env_two = TestEnv::new();
    let place_a = env_two.library.add_place(50.0, 10.0, Some("A")).expect("A");
    let place_b = env_two.library.add_place(50.5, 10.5, Some("B")).expect("B");
    for i in 1..=2 {
        write_light_without_site(
            &env_two.lib_dir.join(format!("PA/lights/A{i}.fit")),
            "M 31",
            &format!("2026-12-06T21:0{i}:00Z"),
            10.68,
            41.27,
        );
        write_light_without_site(
            &env_two.lib_dir.join(format!("PB/lights/B{i}.fit")),
            "M 42",
            &format!("2026-12-06T22:0{i}:00Z"),
            83.82,
            -5.39,
        );
    }
    env_two.scan();
    let pa = env_two.project_id("PA");
    let pb = env_two.project_id("PB");
    env_two.library.set_assumed_place(pa, place_a).expect("PA -> A");
    env_two.library.set_assumed_place(pb, place_b).expect("PB -> B");

    env_two.library.remove_place(place_a).expect("A löschen");
    assert!(!env_two.site_exists(place_a));
    assert_eq!(
        env_two.library.assumed_place(pa).expect("PA bekommt B automatisch"),
        Some(AssumedPlace { place: Some(place_b), frames: 2, manual: false })
    );
    assert_eq!(
        env_two.library.assumed_place(pb).expect("PB behält seine Wahl B"),
        Some(AssumedPlace { place: Some(place_b), frames: 2, manual: true })
    );
    let remaining = env_two.library.places().expect("Nur B bleibt");
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, place_b);
    assert_eq!(remaining[0].frames, 4);
}

/// 6. `NightSites`: Wenige echte und viele angenommene Aufnahmen in 500 km Abstand behalten beide ihren Ort,
///    und ein falscher echter Ort wird nach den echten Aufnahmen berichtigt, nicht nach den angenommenen.
#[test]
fn night_sites_ignores_assumed_places_and_never_corrects_them() {
    let env = TestEnv::new();
    let site_south = (50.0, 10.0);
    let site_north = (54.5, 10.0);
    let site_wrong = (5.0, -40.0);
    assert!(
        distance_km(
            Site::new(site_south.0, site_south.1).expect("S"),
            Site::new(site_north.0, site_north.1).expect("N")
        ) > 450.0
    );

    let (ra, dec) = (56.75, 24.12);
    let north_id = env.library.add_place(site_north.0, site_north.1, Some("Norden")).expect("Norden");

    // 2 echte Aufnahmen im Süden, 1 falscher echter Ort in derselben Nacht, 12 angenommene 500 km nördlich.
    for (i, ts) in ["2026-12-06T21:00:00Z", "2026-12-06T21:00:20Z"].iter().enumerate() {
        write_light_at(&env.lib_dir.join(format!("Echt/lights/E{i}.fit")), "M 45", ts, ra, dec, site_south);
    }
    write_light_at(
        &env.lib_dir.join("Falsch/lights/W0.fit"),
        "M 45",
        "2026-12-06T21:00:00Z",
        ra,
        dec,
        site_wrong,
    );
    for i in 0..12 {
        write_light_without_site(
            &env.lib_dir.join(format!("Dwarf/lights/D{i:02}.fit")),
            "M 45",
            &format!("2026-12-06T21:00:{:02}Z", 20 + i),
            ra,
            dec,
        );
    }
    env.scan();

    let echt_id = env.project_id("Echt");
    let falsch_id = env.project_id("Falsch");
    let dwarf_id = env.project_id("Dwarf");
    env.library.set_assumed_place(dwarf_id, north_id).expect("Dwarf nach Norden");

    let ms0 = parse_utc("2026-12-06T21:00:00Z").expect("Zeit");
    let eq = Equatorial { ra, dec };
    let alt_south = sky_at(eq, ms0, Site::new(site_south.0, site_south.1)).target_altitude.expect("Süd");
    let alt_north = sky_at(eq, ms0, Site::new(site_north.0, site_north.1)).target_altitude.expect("Nord");
    assert!((alt_south - alt_north).abs() > 2.0, "Höhenunterschied zu klein: {alt_south} vs {alt_north}");

    // Echte Aufnahmen im Süden bleiben unberichtigt bei (50.0, 10.0).
    let detail_echt = env.library.project(echt_id).expect("Echt");
    let sky_echt = detail_echt.sessions[0].sky.as_ref().expect("Sky Echt");
    assert_eq!(sky_echt.site_corrected, 0);
    assert!((sky_echt.altitude_min.expect("min") - alt_south).abs() < 0.1);
    assert!((sky_echt.altitude_max.expect("max") - alt_south).abs() < 0.1);
    let chart_echt = env.library.night_chart(echt_id, "2026-12-06").expect("Grafik Echt");
    assert_eq!(chart_echt.site_corrected, 0);
    assert_eq!(
        chart_echt.twilight,
        twilight("2026-12-06", Site::new(site_south.0, site_south.1).expect("S"))
    );

    // Angenommene Aufnahmen im Norden werden nicht berichtigt und behalten (54.5, 10.0).
    let detail_dwarf = env.library.project(dwarf_id).expect("Dwarf");
    let sky_dwarf = detail_dwarf.sessions[0].sky.as_ref().expect("Sky Dwarf");
    assert_eq!(sky_dwarf.site_corrected, 0);
    assert!((sky_dwarf.altitude_min.expect("min") - alt_north).abs() < 0.1);
    assert!((sky_dwarf.altitude_max.expect("max") - alt_north).abs() < 0.1);
    let chart_dwarf = env.library.night_chart(dwarf_id, "2026-12-06").expect("Grafik Dwarf");
    assert_eq!(chart_dwarf.site_corrected, 0);
    assert_eq!(
        chart_dwarf.twilight,
        twilight("2026-12-06", Site::new(site_north.0, site_north.1).expect("N"))
    );

    // Falscher echter Ort wird zum echten Süd-Ort berichtigt, nicht zu den 12 angenommenen im Norden.
    let detail_falsch = env.library.project(falsch_id).expect("Falsch");
    let sky_falsch = detail_falsch.sessions[0].sky.as_ref().expect("Sky Falsch");
    assert_eq!(sky_falsch.site_corrected, 1);
    assert!((sky_falsch.altitude_min.expect("min") - alt_south).abs() < 0.01);

    // Beide Standorte erscheinen getrennt mit ihren richtigen Anzahlen.
    let places = env.library.places().expect("Standorte");
    assert_eq!(places.len(), 2);
    let card_north = places.iter().find(|p| p.id == north_id).expect("Nord");
    let card_south = places.iter().find(|p| p.id != north_id).expect("Süd");
    assert_eq!(card_north.frames, 12);
    assert_eq!(card_south.frames, 3);
    assert_eq!(env.library.place_sky(north_id).expect("Sky Nord").sights.len(), 12);
}

/// 7. Zusammenlegen: Wahl des Nutzers schlägt Annahme; bei zwei Wahlen gewinnt das Projekt von Name und Status;
///    alle Aufnahmen ohne eigenen Ort passen danach zum Ergebnis.
#[test]
fn merge_prefers_manual_choice_and_otherwise_keeps_winning_project_and_updates_lights() {
    // Fall A: `keep` hat Annahme A, `drop` hat Wahl B -> Wahl B gewinnt über `link_location`.
    let env_a = TestEnv::new();
    let place_a = env_a.library.add_place(50.0, 10.0, Some("A")).expect("A");
    let place_b = env_a.library.add_place(50.5, 10.5, Some("B")).expect("B");
    env_a.library.set_default_place(place_a).expect("Standard A");

    write_light_without_site(
        &env_a.lib_dir.join("Ziel/lights/L1.fit"),
        "M 31",
        "2026-12-05T21:00:00Z",
        10.68,
        41.27,
    );
    write_light_without_site(
        &env_a.arch_dir.join("Fremd/lights/A1.fit"),
        "XYZ 999",
        "2026-12-05T22:00:00Z",
        180.0,
        20.0,
    );
    env_a.scan();

    let ziel = env_a.project_id("Ziel");
    let fremd = env_a.project_id("Fremd");
    let fremd_loc = env_a.library.project(fremd).expect("Fremd").locations[0].id;
    env_a.library.set_assumed_place(fremd, place_b).expect("Fremd wählt B");

    env_a.library.link_location(fremd_loc, ziel).expect("Zusammenlegen A");
    assert_eq!(
        env_a.library.assumed_place(ziel).expect("Wahl B gewinnt"),
        Some(AssumedPlace { place: Some(place_b), frames: 2, manual: true })
    );
    assert_eq!(
        env_a.count(&format!("SELECT COUNT(*) FROM light WHERE site_id = {place_b} AND site_assumed = 1")),
        2
    );

    // Fall B: Beide haben eine Wahl -> `keep` (dessen Titel gewinnt) gewinnt auch beim Standort.
    let env_b = TestEnv::new();
    let p_a = env_b.library.add_place(50.0, 10.0, Some("A")).expect("A");
    let p_b = env_b.library.add_place(50.5, 10.5, Some("B")).expect("B");
    write_light_without_site(
        &env_b.lib_dir.join("Ziel/lights/L1.fit"),
        "M 31",
        "2026-12-05T21:00:00Z",
        10.68,
        41.27,
    );
    write_light_without_site(
        &env_b.arch_dir.join("Fremd/lights/A1.fit"),
        "XYZ 999",
        "2026-12-05T22:00:00Z",
        180.0,
        20.0,
    );
    env_b.scan();

    let ziel_b = env_b.project_id("Ziel");
    let fremd_b = env_b.project_id("Fremd");
    let fremd_loc_b = env_b.library.project(fremd_b).expect("Fremd B").locations[0].id;
    env_b.library.set_title(ziel_b, Some("Zieltitel")).expect("Titel Ziel");
    env_b.library.set_title(fremd_b, Some("Quelltitel")).expect("Titel Fremd");
    env_b.library.set_assumed_place(ziel_b, p_a).expect("Ziel -> A");
    env_b.library.set_assumed_place(fremd_b, p_b).expect("Fremd -> B");

    env_b.library.link_location(fremd_loc_b, ziel_b).expect("Zusammenlegen B");
    let detail_b = env_b.library.project(ziel_b).expect("Detail B");
    assert_eq!(detail_b.card.title.as_deref(), Some("Zieltitel"));
    assert_eq!(
        env_b.library.assumed_place(ziel_b).expect("Ziel gewinnt mit A"),
        Some(AssumedPlace { place: Some(p_a), frames: 2, manual: true })
    );
    assert_eq!(
        env_b.count(&format!("SELECT COUNT(*) FROM light WHERE site_id = {p_a} AND site_assumed = 1")),
        2
    );

    // Fall C: `merge_matched` zählt eine manuelle Standortwahl als Nutzerangabe (`has_user_data`).
    let env_c = TestEnv::new();
    let c_a = env_c.library.add_place(50.0, 10.0, Some("A")).expect("A");
    let c_b = env_c.library.add_place(50.5, 10.5, Some("B")).expect("B");
    write_light_without_site(
        &env_c.arch_dir.join("M31_Arch/lights/a1.fit"),
        "M 31",
        "2026-12-05T21:00:00Z",
        10.68,
        41.27,
    );
    env_c.scan();
    let arch_id = env_c.project_id("M31_Arch");
    env_c.library.set_assumed_place(arch_id, c_b).expect("Archiv -> B");

    write_light_without_site(
        &env_c.lib_dir.join("Andromeda/lights/l1.fit"),
        "M 31",
        "2026-12-06T21:00:00Z",
        10.68,
        41.27,
    );
    let cancel = AtomicBool::new(false);
    let partial = env_c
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
    let lib_id = env_c.project_id("Andromeda");
    env_c.library.set_assumed_place(lib_id, c_a).expect("Bibliothek -> A");

    let report = env_c.scan();
    assert_eq!(report.merged, vec![MergedProject { from: arch_id, into: lib_id }]);
    assert_eq!(
        env_c.library.assumed_place(lib_id).expect("Bibliothek gewinnt"),
        Some(AssumedPlace { place: Some(c_a), frames: 2, manual: true })
    );
    assert_eq!(
        env_c.count(&format!("SELECT COUNT(*) FROM light WHERE site_id = {c_a} AND site_assumed = 1")),
        2
    );
}

/// 8. Merken (`memory.rs`): Eine Wahl des Nutzers überlebt Entfernen/Wiederhinzufügen (auch bei Umzug, Verschieben
///    und neuerer Wahl vor `recall`); bloße Annahmen werden nicht gemerkt; Löschen eines gemerkten Orts räumt auf.
#[test]
fn memory_remembers_only_manual_place_choice_and_tracks_move_remove_and_newer_choice() {
    let env = TestEnv::new();
    let place_a = env.library.add_place(50.0, 10.0, Some("A")).expect("A");
    let place_b = env.library.add_place(50.5, 10.5, Some("B")).expect("B");
    let place_c = env.library.add_place(50.8, 10.8, Some("C")).expect("C");
    env.library.set_default_place(place_a).expect("Standard A");

    write_light_without_site(
        &env.lib_dir.join("Gewaehlt/lights/G1.fit"),
        "M 31",
        "2026-12-05T21:00:00Z",
        10.68,
        41.27,
    );
    write_light_without_site(
        &env.lib_dir.join("NurAngenommen/lights/N1.fit"),
        "M 42",
        "2026-12-05T22:00:00Z",
        83.82,
        -5.39,
    );
    env.scan();

    let gewaehlt = env.project_id("Gewaehlt");
    env.library.set_assumed_place(gewaehlt, place_b).expect("Gewaehlt -> B");

    // Bibliothekswurzel entfernen: nur `Gewaehlt` landet im Gedächtnis, `NurAngenommen` nicht.
    env.library.set_roots(&[env.arch_root()]).expect("Bibliothek entfernen");
    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 1);
    assert_eq!(
        env.count(&format!(
            "SELECT COUNT(*) FROM project_memory WHERE folder = 'Gewaehlt' AND place_site_id = {place_b}"
        )),
        1
    );

    // Während die Wurzel weg ist: Standard wechselt auf C und B wird verschoben.
    env.library.set_default_place(place_c).expect("Standard C");
    let place_b_moved = env.library.move_place(place_b, 50.6, 10.6).expect("B verschieben");
    assert!(!env.site_exists(place_b));

    // Auf neuem Pfad wieder hinzufügen und einlesen.
    let moved_lib = env._tmp.path().join("bibliothek_neu");
    fs::rename(&env.lib_dir, &moved_lib).expect("Bibliothek verschieben");
    let moved_root = RootConfig { path: moved_lib, role: RootRole::Library };
    env.library.set_roots(&[moved_root.clone(), env.arch_root()]).expect("Wieder hinzufügen");
    env.scan();

    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 0);
    let gewaehlt_after = env.project_id("Gewaehlt");
    let auto_after = env.project_id("NurAngenommen");
    assert_eq!(
        env.library.assumed_place(gewaehlt_after).expect("Gewaehlt erinnert verschobenes B"),
        Some(AssumedPlace { place: Some(place_b_moved), frames: 1, manual: true })
    );
    assert_eq!(
        env.library.assumed_place(auto_after).expect("NurAngenommen bekommt neuen Standard C"),
        Some(AssumedPlace { place: Some(place_c), frames: 1, manual: false })
    );

    // Neuere Wahl vor `recall` gewinnt gegen den gemerkten Ort.
    env.library.set_roots(&[env.arch_root()]).expect("Erneut entfernen");
    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 1);
    env.library.set_roots(&[moved_root.clone(), env.arch_root()]).expect("Erneut hinzufügen");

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
    let mid_id = env.project_id("Gewaehlt");
    env.library.set_assumed_place(mid_id, place_a).expect("Neuere Wahl A");
    env.scan();
    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 0);
    assert_eq!(
        env.library.assumed_place(mid_id).expect("Neuere Wahl A bleibt"),
        Some(AssumedPlace { place: Some(place_a), frames: 1, manual: true })
    );

    // Gemerkter manueller Standort wird gelöscht, während die Wurzel weg ist: taucht nicht wieder auf.
    env.library.set_assumed_place(mid_id, place_b_moved).expect("Zurück auf B");
    env.library.set_roots(&[env.arch_root()]).expect("Entfernen vor Löschen");
    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 1);
    env.library.remove_place(place_b_moved).expect("Gemerkten Ort löschen");
    assert!(!env.site_exists(place_b_moved));
    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 0);

    env.library.set_roots(&[moved_root, env.arch_root()]).expect("Zurück nach Löschen");
    env.scan();
    assert!(!env.site_exists(place_b_moved));
    assert_eq!(
        env.library.assumed_place(env.project_id("Gewaehlt")).expect("Bekommt aktuellen Standard C"),
        Some(AssumedPlace { place: Some(place_c), frames: 1, manual: false })
    );
}

/// 9. Unlesbare Dateien und aussortierte Aufnahmen zählen nicht mit und bekommen keinen angenommenen Ort.
#[test]
fn unreadable_and_rejected_lights_are_excluded_from_assumed_places() {
    let env = TestEnv::new();
    let place_a = env.library.add_place(50.0, 10.0, Some("A")).expect("A");

    // Nur kaputte Dateien.
    fs::create_dir_all(env.lib_dir.join("Kaputt/lights")).expect("Ordner");
    fs::write(env.lib_dir.join("Kaputt/lights/bad.fit"), b"kein FITS").expect("kaputt");

    // Nur aussortierte Dateien.
    write_light_without_site(
        &env.lib_dir.join("NurRej/aussortiert/R1.fit"),
        "M 31",
        "2026-12-06T21:00:00Z",
        10.68,
        41.27,
    );

    // Gemischt: 2 gültige ohne Ort, 1 kaputt, 2 in aussortiert, 1 im Archiv und zugleich in aussortiert.
    for i in 1..=2 {
        write_light_without_site(
            &env.lib_dir.join(format!("Gemischt/lights/G{i}.fit")),
            "M 42",
            &format!("2026-12-06T21:0{i}:00Z"),
            83.82,
            -5.39,
        );
    }
    fs::write(env.lib_dir.join("Gemischt/lights/corrupt.fit"), b"kaputt").expect("kaputt 2");
    for i in 1..=2 {
        write_light_without_site(
            &env.lib_dir.join(format!("Gemischt/aussortiert/X{i}.fit")),
            "M 42",
            &format!("2026-12-06T21:1{i}:00Z"),
            83.82,
            -5.39,
        );
    }
    let cross_rej = env.lib_dir.join("Gemischt/aussortiert/Both.fit");
    write_light_without_site(&cross_rej, "M 42", "2026-12-06T21:20:00Z", 83.82, -5.39);
    copy_file(&cross_rej, &env.arch_dir.join("Gemischt/lights/Both.fit"));

    env.scan();

    let kaputt_id = env.project_id("Kaputt");
    let nur_rej_id = env.project_id("NurRej");
    let gemischt_id = env.project_id("Gemischt");

    assert_eq!(env.library.assumed_place(kaputt_id).expect("Kaputt"), None);
    assert_eq!(env.library.assumed_place(nur_rej_id).expect("NurRej"), None);
    assert_eq!(
        env.library.assumed_place(gemischt_id).expect("Gemischt"),
        Some(AssumedPlace { place: Some(place_a), frames: 2, manual: false })
    );
    assert_eq!(env.count("SELECT COUNT(*) FROM project_place"), 1, "nur Gemischt hat einen Eintrag");
    assert_eq!(env.count("SELECT COUNT(*) FROM light WHERE error IS NOT NULL AND site_id IS NOT NULL"), 0);
    assert_eq!(env.count("SELECT COUNT(*) FROM light WHERE site_assumed != 0"), 2);

    let places = env.library.places().expect("Standorte");
    assert_eq!(places.len(), 1);
    assert_eq!(places[0].frames, 2);

    // Wenn eine angenommene Datei kaputt überschrieben wird, verliert sie `site_id` und `site_assumed`.
    fs::write(env.lib_dir.join("Gemischt/lights/G1.fit"), b"nun kaputt").expect("überschreiben");
    env.scan();
    assert_eq!(
        env.library.assumed_place(gemischt_id).expect("Nach Kaputt-Überschreiben"),
        Some(AssumedPlace { place: Some(place_a), frames: 1, manual: false })
    );
    assert_eq!(
        env.count(
            "SELECT COUNT(*) FROM light WHERE file_name = 'G1.fit' AND site_id IS NULL AND site_assumed = 0"
        ),
        1
    );

    // Auch die letzte gültige Aufnahme nach `aussortiert` verschieben -> `assumed_place` wird `None`.
    fs::rename(env.lib_dir.join("Gemischt/lights/G2.fit"), env.lib_dir.join("Gemischt/aussortiert/G2.fit"))
        .expect("nach aussortiert verschieben");
    env.scan();
    assert_eq!(env.library.assumed_place(gemischt_id).expect("Alle aussortiert"), None);

    // Eine Aufnahme aus `aussortiert` zurückholen -> bekommt den Standort wieder.
    fs::rename(env.lib_dir.join("Gemischt/aussortiert/G2.fit"), env.lib_dir.join("Gemischt/lights/G2.fit"))
        .expect("zurück nach lights");
    env.scan();
    assert_eq!(
        env.library.assumed_place(gemischt_id).expect("Wieder zurück"),
        Some(AssumedPlace { place: Some(place_a), frames: 1, manual: false })
    );

    // `Both.fit` aus `aussortiert` löschen: die Archivkopie in `lights` ist nicht mehr aussortiert und bekommt Ort A.
    fs::remove_file(&cross_rej).expect("aussortiert-Kopie entfernen");
    env.scan();
    assert_eq!(
        env.library.assumed_place(gemischt_id).expect("Archivkopie nicht mehr aussortiert"),
        Some(AssumedPlace { place: Some(place_a), frames: 2, manual: false })
    );

    // `LinkSource` prüfen: Archivordner von Gemischt blieb ordentlich zugeordnet.
    let detail = env.library.project(gemischt_id).expect("Detail");
    assert!(detail.locations.iter().any(|l| l.link_source == LinkSource::Auto));
}

/// 10. Ein abgebrochenes „Alles neu lesen“ nimmt den Aufnahmen ihren angenommenen Standort nicht weg.
#[test]
fn cancelled_force_scan_keeps_assumed_places() {
    let env = TestEnv::new();
    let place = env.library.add_place(50.0, 10.0, Some("Ort A")).expect("Ort A");
    for i in 1..=3 {
        write_light_without_site(
            &env.lib_dir.join(format!("Alt/lights/L{i}.fit")),
            "M 31",
            &format!("2026-12-05T21:0{i}:00Z"),
            10.68,
            41.27,
        );
    }
    env.scan();
    let assumed = format!("SELECT COUNT(*) FROM light WHERE site_id = {place} AND site_assumed = 1");
    assert_eq!(env.count(&assumed), 3);

    // Abbruch, sobald alle Aufnahmen neu geschrieben sind, aber vor dem Abschluss.
    let cancel = AtomicBool::new(false);
    let stop = |progress: ScanProgress| {
        if progress.phase == ScanPhase::Finishing {
            cancel.store(true, Ordering::Relaxed);
        }
    };
    let report = env
        .library
        .scan(&ScanOptions { force: true, ..ScanOptions::default() }, &stop, &cancel)
        .expect("abgebrochener Scan");
    assert!(report.cancelled);
    assert_eq!(report.headers_read, 3);
    assert_eq!(env.count(&assumed), 3);
}

/// 11. Wechselt ein Archivordner das Projekt und das alte behält andere Ordner, zieht der Standort mit.
#[test]
fn moved_archive_folder_brings_its_place_along() {
    let env = TestEnv::new();
    let place_a = env.library.add_place(50.0, 10.0, Some("Ort A")).expect("Ort A");
    let place_b = env.library.add_place(50.5, 10.5, Some("Ort B")).expect("Ort B");
    env.library.set_default_place(place_a).expect("A als Standard");
    write_light_without_site(
        &env.lib_dir.join("Quelle/lights/Q1.fit"),
        "M 31",
        "2026-12-05T21:01:00Z",
        10.68,
        41.27,
    );
    write_light_without_site(
        &env.arch_dir.join("Quelle/lights/Q2.fit"),
        "M 31",
        "2026-12-05T21:02:00Z",
        10.68,
        41.27,
    );
    write_light_at(
        &env.lib_dir.join("Ziel/lights/Z1.fit"),
        "M 42",
        "2026-12-06T21:01:00Z",
        83.82,
        -5.39,
        (50.0, 10.0),
    );
    env.scan();
    let (source, target) = (env.project_id("Quelle"), env.project_id("Ziel"));
    env.library.set_assumed_place(source, place_b).expect("Quelle auf B");

    let folder = env
        .library
        .project(source)
        .expect("Quelle")
        .locations
        .into_iter()
        .find(|l| l.link_source == LinkSource::Auto)
        .expect("Archivordner gehört zur Quelle")
        .id;
    env.library.link_location(folder, target).expect("umhängen");

    let expected = Some(AssumedPlace { place: Some(place_b), frames: 1, manual: true });
    assert_eq!(env.library.assumed_place(target).expect("Ziel"), expected);
    assert_eq!(env.library.assumed_place(source).expect("Quelle"), expected);
    assert_eq!(env.count("SELECT COUNT(*) FROM light WHERE file_name = 'Z1.fit' AND site_assumed = 0"), 1);
}

/// 12. Fern von 10° Ost fällt die Grenze zwischen zwei Nächten nicht mitten in die Aufnahmen.
#[test]
fn night_follows_longitude_of_assumed_place() {
    let env = TestEnv::new();
    env.library.add_place(35.0, 140.0, Some("Fern")).expect("Fern");
    let near = env.library.add_place(50.0, 10.0, Some("Nah")).expect("Nah");
    // 20:20 und 21:50 Uhr mittlere Ortszeit bei 140° Ost. Bei 10° Ost wäre das kurz vor und kurz nach Mittag.
    for (name, at) in [("L1", "2026-12-05T11:00:00Z"), ("L2", "2026-12-05T12:30:00Z")] {
        write_light_without_site(
            &env.lib_dir.join(format!("Fern/lights/{name}.fit")),
            "M 31",
            at,
            10.68,
            41.27,
        );
    }
    let first = "SELECT COUNT(*) FROM light WHERE night = '2026-12-05'";
    env.library
        .set_default_place(
            env.library.places().expect("Orte").iter().find(|p| p.id != near).expect("Fern").id,
        )
        .expect("Fern als Standard");
    env.scan();
    assert_eq!(env.count(first), 2);

    env.force_scan();
    assert_eq!(env.count(first), 2);

    env.library.set_assumed_place(env.project_id("Fern"), near).expect("Nah wählen");
    assert_eq!(env.count(first), 1);
    assert_eq!(env.count("SELECT COUNT(*) FROM light WHERE night = '2026-12-04'"), 1);
}

/// Die gemerkten Standorte sind nach jeder Änderung dieselben wie frisch gelesen, egal welche Verbindung schreibt.
#[test]
fn remembered_places_never_lag_behind_the_database() {
    let env = TestEnv::new();
    let compare = |step: &str| {
        // Eine neu geöffnete Bibliothek hat nichts gemerkt.
        let fresh = Library::open(&env.db_path).expect("Datenbank ein zweites Mal öffnen");
        let state = |library: &Library| {
            let places = library.places().expect("Standorte");
            let positions = library.place_positions().expect("Orte");
            let skies: Vec<_> = places.iter().map(|p| library.place_sky(p.id).expect("Himmel")).collect();
            let sites: Vec<_> = places.iter().map(|p| library.place_site(p.id).expect("Ort")).collect();
            format!("{places:?} {positions:?} {skies:?} {sites:?}")
        };
        let known = state(&env.library);
        assert_eq!(known, state(&fresh), "{step}");
        assert_eq!(known, state(&env.library), "{step}, noch einmal gefragt");
        known
    };
    let mut seen = vec![compare("leer")];
    let mut step = |name: &str| {
        let now = compare(name);
        assert_ne!(seen.last(), Some(&now), "{name} muss sichtbar sein");
        seen.push(now);
    };

    let light = |index: u32| env.lib_dir.join(format!("M31/lights/L_{index}.fit"));
    write_light_at(&light(0), "M 31", "2026-12-06T21:00:00Z", 10.68, 41.27, (50.2, 10.2));
    env.scan();
    step("Einlesen über die Verbindung des Scans");
    write_light_at(&light(1), "M 31", "2026-12-07T21:00:00Z", 10.68, 41.27, (50.2, 10.2));
    env.scan();
    step("neue Aufnahme");
    fs::remove_file(light(0)).expect("Aufnahme entfernen");
    env.scan();
    step("Aufnahme weg");

    let own = env.library.add_place(50.5, 10.5, Some("Feld")).expect("anlegen");
    step("Standort angelegt");
    env.library.set_default_place(own).expect("Voreinstellung");
    step("Voreinstellung geändert");
    let settings = PlaceSettings { name: Some("Wiese".into()), roof: true, directions: Default::default() };
    env.library.set_place(own, &settings).expect("Name ändern");
    step("Name und Dach geändert");
    let moved = env.library.move_place(own, 50.6, 10.6).expect("verschieben");
    step("verschoben");
    env.library.remove_place(moved).expect("löschen");
    step("gelöscht");

    let other = rusqlite::Connection::open(&env.db_path).expect("fremde Verbindung");
    other.execute("UPDATE light SET dec = dec + 1", []).expect("fremde Änderung");
    step("fremde Verbindung schreibt");
    assert!(matches!(env.library.place_sky(moved), Err(IndexError::NotFound(_))));
}
