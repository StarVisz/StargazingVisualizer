//! Integrationstests für Index Stand 9: selbst gesetzte Standorte, Verschieben, Löschen, Kartenorte und
//! Teleskopkennung am Bildausschnitt.

use astro_index::model::{
    FramePlan, NewWish, PlacePosition, PlaceSettings, PlaceSky, RootConfig, RootRole, Wish,
};
use astro_index::planning::DEFAULT_PLACE_SETTING;
use astro_index::{IndexError, Library, ScanOptions};
use astro_night::Site;
use astro_plan::{DIRECTIONS, DirectionChoice, distance_km};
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

fn write_light_at(path: &Path, date_obs: &str, site: (f64, f64)) {
    let cards = [
        FitsCard::Text("OBJECT", "M 31"),
        FitsCard::Text("FILTER", "IRCUT"),
        FitsCard::Real("EXPTIME", 20.0),
        FitsCard::Real("GAIN", 80.0),
        FitsCard::Real("CCD-TEMP", 12.5),
        FitsCard::Int("FOCUSPOS", 1500),
        FitsCard::Text("DATE-OBS", date_obs),
        FitsCard::Real("RA", 10.68),
        FitsCard::Real("DEC", 41.27),
        FitsCard::Real("SITELAT", site.0),
        FitsCard::Real("SITELONG", site.1),
        FitsCard::Text("CREATOR", "ZWO Seestar S30 Pro"),
    ];
    write_fits(path, 16, 16, &cards);
}

struct TestEnv {
    _tmp: TempDir,
    lib_dir: PathBuf,
    db_path: PathBuf,
    library: Library,
}

impl TestEnv {
    fn new() -> Self {
        let tmp = TempDir::new().expect("TempDir anlegen");
        let lib_dir = tmp.path().join("bibliothek");
        let db_path = tmp.path().join("db").join("index.sqlite");
        fs::create_dir_all(&lib_dir).expect("bibliothek anlegen");
        let library = Library::open(&db_path).expect("Datenbank öffnen");
        library
            .set_roots(&[RootConfig { path: lib_dir.clone(), role: RootRole::Library }])
            .expect("Wurzel setzen");
        TestEnv { _tmp: tmp, lib_dir, db_path, library }
    }

    fn scan(&self) {
        let cancel = AtomicBool::new(false);
        self.library.scan(&ScanOptions::default(), &|_| {}, &cancel).expect("Scan ausführen");
    }

    fn site_exists(&self, site_id: i64) -> bool {
        let conn = rusqlite::Connection::open(&self.db_path).expect("SQLite öffnen");
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM site WHERE id = ?1", [site_id], |r| r.get(0))
            .expect("site prüfen");
        count > 0
    }
}

/// 1. Migration von Stand 8 auf Stand 9 behält alle Standorte (`manual = 0`) und liest alte Ausschnitte ohne `scope`.
#[test]
fn migration_from_version_eight_keeps_places_and_old_frames() {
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
        ] {
            conn.execute_batch(sql).expect("Stand 8 aufbauen");
        }
        conn.execute_batch(
            r#"INSERT INTO root (id, path, role, scanned_ms) VALUES (1, 'X:\Astro', 'library', 0);
               INSERT INTO site (id, latitude, longitude) VALUES (1, 50.0, 10.0), (2, 50.1, 10.1);
               INSERT INTO project (id, name, kind) VALUES (1, 'Andromeda', 'deepsky');
               INSERT INTO location (id, project_id, root_id, folder, link_source)
                   VALUES (1, 1, 1, 'Andromeda', 'library');
               INSERT INTO light_set (id, location_id, rel_path) VALUES (1, 1, 'lights');
               INSERT INTO light (light_set_id, file_name, size_bytes, modified_ms, filter, exposure_s,
                                  date_obs, night, ra, dec, site_id)
                   VALUES (1, 'L1.fit', 5760, 100, 'IRCUT', 20.0, '2026-12-06T21:00:00',
                           '2026-12-06', 10.68, 41.27, 1);
               INSERT INTO place (site_id, name, roof, directions)
                   VALUES (1, 'Balkon', 1, '["free","learned","blocked","learned","learned","learned","learned","learned"]'),
                          (2, 'Wiese', 0, '["learned","learned","learned","learned","learned","learned","learned","learned"]');
               INSERT INTO wish (id, object_id, title, code, ra, dec, note, frame, added_ms)
                   VALUES (1, 'openngc:NGC7000', 'Nordamerikanebel', 'NGC 7000', 314.7, 44.3, 'Alt',
                           '{"center":[314.7,44.3],"rotation":15.0,"columns":2,"rows":1,"overlap":0.2}', 1000);
               PRAGMA user_version = 8;"#,
        )
        .expect("Stand-8-Daten einfügen");
    }

    let library = Library::open(&db_path).expect("Auf Stand 9 migrieren");

    let backup = tmp.path().join("index-vor-stand-9.db");
    assert!(backup.is_file(), "Sicherung index-vor-stand-9.db fehlt");
    {
        let bconn = rusqlite::Connection::open(&backup).expect("Sicherung öffnen");
        let bver: i64 = bconn.pragma_query_value(None, "user_version", |r| r.get(0)).expect("Stand Sicherung");
        assert_eq!(bver, 8);
    }
    {
        let conn = rusqlite::Connection::open(&db_path).expect("Migrierte DB öffnen");
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0)).expect("Stand");
        assert_eq!(version, 10);
    }

    let places = library.places().expect("Standorte");
    assert_eq!(places.len(), 2);
    assert_eq!(places[0].id, 1);
    assert_eq!(places[0].name.as_deref(), Some("Balkon"));
    assert!(places[0].roof);
    assert!(!places[0].manual);
    assert_eq!(places[0].frames, 1);
    assert_eq!(places[0].directions[0], DirectionChoice::Free);
    assert_eq!(places[0].directions[2], DirectionChoice::Blocked);

    assert_eq!(places[1].id, 2);
    assert_eq!(places[1].name.as_deref(), Some("Wiese"));
    assert!(!places[1].roof);
    assert!(!places[1].manual);
    assert_eq!(places[1].frames, 0);

    let positions = library.place_positions().expect("Positionen");
    assert_eq!(
        positions,
        vec![
            PlacePosition { id: 1, latitude: 50.0, longitude: 10.0 },
            PlacePosition { id: 2, latitude: 50.1, longitude: 10.1 },
        ]
    );

    let wishes = library.wishes().expect("Merkliste");
    assert_eq!(wishes.len(), 1);
    assert_eq!(
        wishes[0].frame,
        Some(FramePlan {
            center: (314.7, 44.3),
            rotation: 15.0,
            columns: 2,
            rows: 1,
            overlap: 0.2,
            scope: None,
        })
    );

    // Frischer Index steht direkt auf Stand 10 ohne Sicherung.
    let fresh_path = tmp.path().join("frisch").join("index.db");
    let _fresh = Library::open(&fresh_path).expect("Frischer Index");
    assert!(!tmp.path().join("frisch").join("index-vor-stand-9.db").exists());
    let fconn = rusqlite::Connection::open(&fresh_path).expect("Frische DB");
    let fver: i64 = fconn.pragma_query_value(None, "user_version", |r| r.get(0)).expect("Stand frisch");
    assert_eq!(fver, 10);
}

/// 2. Leerer Index: gesetzter Ort ist voreingestellt, `place_site`, `place_sky` und `place_positions` funktionieren,
///    `set_place` ändert `manual` nicht.
#[test]
fn empty_index_manual_place_is_default_and_matches_site_sky_and_positions() {
    let tmp = TempDir::new().expect("TempDir");
    let library = Library::open(&tmp.path().join("index.db")).expect("Leerer Index");

    assert!(library.places().expect("Leer").is_empty());
    assert!(library.place_positions().expect("Leer").is_empty());

    // Namensprüfung wie in `set_place`.
    assert!(matches!(library.add_place(50.0, 10.0, Some(&"ä".repeat(61))), Err(IndexError::Invalid(_))));

    let id = library.add_place(50.1234, 10.5678, Some("  Garten  ")).expect("Standort anlegen");
    assert_eq!(library.setting(DEFAULT_PLACE_SETTING).expect("Einstellung"), None);

    let places = library.places().expect("Standorte");
    assert_eq!(places.len(), 1);
    let card = &places[0];
    assert_eq!(card.id, id);
    assert_eq!(card.name.as_deref(), Some("Garten"));
    assert!(!card.roof);
    assert_eq!(card.directions, [DirectionChoice::Learned; DIRECTIONS]);
    assert!(card.is_default);
    assert!(card.manual);
    assert_eq!(card.nights, 0);
    assert_eq!(card.frames, 0);
    assert_eq!(card.first_night, None);
    assert_eq!(card.last_night, None);
    assert!(card.distance_km.abs() < 1e-12);

    assert_eq!(library.place_site(id).expect("Ort"), Site::new(50.1234, 10.5678).expect("Site"));
    assert_eq!(library.place_sky(id).expect("Leerer Himmel"), PlaceSky::default());
    assert_eq!(
        library.place_positions().expect("Positionen"),
        vec![PlacePosition { id, latitude: 50.1234, longitude: 10.5678 }]
    );

    // `set_place` erhält `manual = true` und normalisiert leeren Namen.
    let mut dirs = [DirectionChoice::Learned; DIRECTIONS];
    dirs[4] = DirectionChoice::Free;
    library
        .set_place(id, &PlaceSettings { name: Some("   ".into()), roof: true, directions: dirs })
        .expect("Bearbeiten");
    let after = library.places().expect("Danach");
    assert_eq!(after[0].name, None);
    assert!(after[0].roof);
    assert_eq!(after[0].directions, dirs);
    assert!(after[0].manual);
}

/// 3. Mindestabstand 50 m: gleiche Stelle und 30 m daneben abgelehnt, 200 m daneben erlaubt.
#[test]
fn add_place_enforces_fifty_meter_minimum_distance() {
    let env = TestEnv::new();

    let id_a = env.library.add_place(50.0, 10.0, Some("Punkt A")).expect("Punkt A");

    // Dieselbe Stelle.
    assert!(matches!(env.library.add_place(50.0, 10.0, Some("Nochmal")), Err(IndexError::Invalid(_))));

    // ~33 m nördlich (< 50 m).
    let d_near = distance_km(Site::new(50.0, 10.0).expect("A"), Site::new(50.0003, 10.0).expect("Nah"));
    assert!(d_near > 0.025 && d_near < 0.04, "Abstand {d_near}");
    assert!(matches!(env.library.add_place(50.0003, 10.0, Some("Zu nah")), Err(IndexError::Invalid(_))));

    // ~200 m nördlich (>= 50 m).
    let d_far = distance_km(Site::new(50.0, 10.0).expect("A"), Site::new(50.0018, 10.0).expect("Fern"));
    assert!(d_far > 0.19 && d_far < 0.21, "Abstand {d_far}");
    let id_b = env.library.add_place(50.0018, 10.0, Some("Punkt B")).expect("Punkt B");
    assert_ne!(id_a, id_b);

    let places = env.library.places().expect("Standorte");
    let positions = env.library.place_positions().expect("Positionen");
    assert_eq!(places.len(), 2);
    assert_eq!(
        places.iter().map(|p| p.id).collect::<Vec<_>>(),
        positions.iter().map(|p| p.id).collect::<Vec<_>>()
    );
    assert!((places[1].distance_km - d_far).abs() < 1e-9);

    // Auch neben einem gelernten Standort greifen die 50 m.
    write_light_at(&env.lib_dir.join("P/lights/L1.fit"), "2026-12-06T21:00:00", (50.2, 10.2));
    env.scan();
    assert!(matches!(env.library.add_place(50.2, 10.2, None), Err(IndexError::Invalid(_))));
    assert!(matches!(env.library.add_place(50.2003, 10.2, None), Err(IndexError::Invalid(_))));
    let id_c = env.library.add_place(50.2018, 10.2, Some("Nahe Wiese")).expect("200 m neben gelernt");
    assert!(env.library.places().expect("Mit C").iter().any(|p| p.id == id_c && p.manual));
}

/// 4. Verschieben: Angaben und Voreinstellung ziehen mit, alte `site` weg; mit Aufnahmen an der alten Stelle
///    bleibt `site` stehen und wird wieder ein gelernter Standort.
#[test]
fn move_place_moves_settings_default_and_handles_old_site_with_and_without_lights() {
    // Teil A: ohne Aufnahmen am alten Ort.
    let env = TestEnv::new();
    let id_a = env.library.add_place(50.0, 10.0, Some("Balkon")).expect("A");
    let id_b = env.library.add_place(50.1, 10.1, Some("Hügel")).expect("B");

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
        .set_place(id_a, &PlaceSettings { name: Some("Mein Balkon".into()), roof: true, directions })
        .expect("Angaben setzen");
    env.library.set_default_place(id_a).expect("Als Standard wählen");

    // Verschieben auf dieselbe Stelle (auch erst nach Rundung): kein Fehler, nichts ändert sich.
    assert_eq!(env.library.move_place(id_a, 50.0, 10.0).expect("Gleiche Stelle"), id_a);
    assert_eq!(env.library.move_place(id_a, 50.00004, 10.00004).expect("Gerundet gleich"), id_a);
    assert!(env.site_exists(id_a));

    // Zu nah an B: abgelehnt.
    assert!(matches!(env.library.move_place(id_a, 50.1003, 10.1), Err(IndexError::Invalid(_))));

    // 33 m von sich selbst weg: eigener alter Ort zählt nicht.
    let id_mid = env.library.move_place(id_a, 50.0003, 10.0).expect("33 m weiter");
    assert_ne!(id_mid, id_a);
    assert!(!env.site_exists(id_a), "alte unbenutzte site muss weg sein");
    assert_eq!(env.library.setting(DEFAULT_PLACE_SETTING).expect("Setting"), Some(id_mid.to_string()));

    // Weiter verschieben nach (50.2, 10.2).
    let id_new = env.library.move_place(id_mid, 50.2, 10.2).expect("Nach (50.2, 10.2)");
    assert_ne!(id_new, id_mid);
    assert!(!env.site_exists(id_mid));
    assert!(matches!(env.library.place_site(id_mid), Err(IndexError::NotFound(_))));
    assert_eq!(env.library.setting(DEFAULT_PLACE_SETTING).expect("Setting"), Some(id_new.to_string()));

    let places = env.library.places().expect("Standorte");
    let positions = env.library.place_positions().expect("Positionen");
    assert_eq!(places.len(), 2);
    assert_eq!(places[0].id, id_new);
    assert!(places[0].is_default);
    assert!(places[0].manual);
    assert_eq!(places[0].name.as_deref(), Some("Mein Balkon"));
    assert!(places[0].roof);
    assert_eq!(places[0].directions, directions);
    assert_eq!(places[1].id, id_b);
    assert!(!places[1].is_default);
    assert_eq!(
        positions,
        vec![
            PlacePosition { id: id_new, latitude: 50.2, longitude: 10.2 },
            PlacePosition { id: id_b, latitude: 50.1, longitude: 10.1 },
        ]
    );

    // Teil B: mit Aufnahmen genau am alten Ort bleibt `site` stehen und wird wieder ein gelernter Standort.
    let env_b = TestEnv::new();
    let old_id = env_b.library.add_place(50.0, 10.0, Some("Garten")).expect("Garten");
    env_b
        .library
        .set_place(old_id, &PlaceSettings { name: Some("Garten".into()), roof: true, directions })
        .expect("Angaben");
    env_b.library.set_default_place(old_id).expect("Standard");

    write_light_at(&env_b.lib_dir.join("P/lights/L1.fit"), "2026-12-06T21:00:00", (50.0, 10.0));
    write_light_at(&env_b.lib_dir.join("P/lights/L2.fit"), "2026-12-06T21:01:00", (50.0, 10.0));
    env_b.scan();

    let before = env_b.library.places().expect("Vor Verschieben");
    assert_eq!(before.len(), 1);
    assert_eq!(before[0].id, old_id);
    assert!(before[0].manual);
    assert_eq!(before[0].frames, 2);

    let moved_id = env_b.library.move_place(old_id, 50.2, 10.2).expect("Wegziehen");
    assert_ne!(moved_id, old_id);
    assert!(env_b.site_exists(old_id), "site mit Aufnahmen muss erhalten bleiben");

    let after = env_b.library.places().expect("Nach Verschieben");
    let after_pos = env_b.library.place_positions().expect("Positionen danach");
    assert_eq!(after.len(), 2);
    assert_eq!(after[0].id, moved_id);
    assert!(after[0].is_default);
    assert!(after[0].manual);
    assert_eq!(after[0].name.as_deref(), Some("Garten"));
    assert!(after[0].roof);
    assert_eq!(after[0].directions, directions);
    assert_eq!(after[0].frames, 0);

    assert_eq!(after[1].id, old_id);
    assert!(!after[1].is_default);
    assert!(!after[1].manual, "alte Stelle mit Aufnahmen wird wieder gelernt");
    assert_eq!(after[1].name, None);
    assert!(!after[1].roof);
    assert_eq!(after[1].frames, 2);
    assert_eq!(
        after_pos,
        vec![
            PlacePosition { id: moved_id, latitude: 50.2, longitude: 10.2 },
            PlacePosition { id: old_id, latitude: 50.0, longitude: 10.0 },
        ]
    );
}

/// 5. Gelernte Standorte lassen sich nicht verschieben oder löschen, auch nicht mit Namen;
///    angeschlossene Aufnahmen bilden nach dem Löschen eines gesetzten Standorts wieder einen gelernten.
#[test]
fn learned_places_cannot_be_moved_or_removed_and_nearby_lights_recover() {
    let env = TestEnv::new();
    write_light_at(&env.lib_dir.join("A/lights/A1.fit"), "2026-12-06T21:00:00", (50.0, 10.0));
    write_light_at(&env.lib_dir.join("B/lights/B1.fit"), "2026-12-06T21:05:00", (50.1, 10.1));
    env.scan();

    let places = env.library.places().expect("Standorte");
    assert_eq!(places.len(), 2);
    assert!(places.iter().all(|p| !p.manual));
    let positions = env.library.place_positions().expect("Positionen");
    let unnamed_id = positions.iter().find(|p| (p.latitude - 50.0).abs() < 1e-9).expect("50.0").id;
    let named_id = positions.iter().find(|p| (p.latitude - 50.1).abs() < 1e-9).expect("50.1").id;

    env.library
        .set_place(
            named_id,
            &PlaceSettings { name: Some("Heimwiese".into()), ..PlaceSettings::default() },
        )
        .expect("Namen vergeben");
    assert!(env.library.places().expect("Mit Name").iter().all(|p| !p.manual));

    for learned_id in [unnamed_id, named_id] {
        assert!(matches!(env.library.move_place(learned_id, 50.3, 10.3), Err(IndexError::Invalid(_))));
        assert!(matches!(env.library.remove_place(learned_id), Err(IndexError::Invalid(_))));
    }
    assert!(matches!(env.library.move_place(999_999, 50.3, 10.3), Err(IndexError::NotFound(_))));
    assert!(matches!(env.library.remove_place(999_999), Err(IndexError::NotFound(_))));

    // Gesetzter Standort 220 m neben dem unbenannten gelernten Ort zieht dessen Aufnahme an.
    let manual_id = env.library.add_place(50.002, 10.0, Some("Nahe Bank")).expect("Gesetzt");
    let attached = env.library.places().expect("Angeschlossen");
    let bank = attached.iter().find(|p| p.id == manual_id).expect("Bank");
    assert!(bank.manual);
    assert_eq!(bank.frames, 1);
    assert!(!attached.iter().any(|p| p.id == unnamed_id));

    // Nach dem Löschen der Bank entsteht der gelernte Standort wieder von selbst.
    env.library.remove_place(manual_id).expect("Bank löschen");
    assert!(!env.site_exists(manual_id));
    let recovered = env.library.places().expect("Wieder gelernt");
    let back = recovered.iter().find(|p| p.id == unnamed_id).expect("Alter Ort wieder da");
    assert!(!back.manual);
    assert_eq!(back.frames, 1);
}

/// 6. Löschen des voreingestellten Orts entfernt die Einstellung und macht einen anderen voreingestellt.
#[test]
fn moving_the_first_place_keeps_it_default_without_an_explicit_choice() {
    let dir = tempfile::tempdir().expect("Temp-Ordner");
    let library = Library::open(&dir.path().join("index.db")).expect("Index");
    let first = library.add_place(50.0, 10.0, Some("Garten")).expect("erster");
    let second = library.add_place(50.5, 10.5, Some("Feld")).expect("zweiter");
    assert!(library.places().expect("Standorte")[0].is_default);
    assert_eq!(library.places().expect("Standorte")[0].id, first);

    let moved = library.move_place(first, 50.01, 10.0).expect("verschoben");
    let places = library.places().expect("Standorte");
    assert_eq!((places[0].id, places[0].is_default, places[0].name.as_deref()), (moved, true, Some("Garten")));
    assert_eq!(places[1].id, second);
}

#[test]
fn removing_default_place_clears_setting_and_promotes_another() {
    let env = TestEnv::new();
    write_light_at(&env.lib_dir.join("A/lights/A1.fit"), "2026-12-06T21:00:00", (50.0, 10.0));
    env.scan();

    let learned_id = env.library.places().expect("Gelernt")[0].id;
    let manual_a = env.library.add_place(50.2, 10.2, Some("Berg")).expect("Berg");
    let manual_b = env.library.add_place(50.3, 10.3, Some("See")).expect("See");
    env.library.set_default_place(manual_a).expect("Berg als Standard");
    assert_eq!(env.library.places().expect("Berg vorn")[0].id, manual_a);

    // Nicht voreingestellten Standort löschen lässt die Einstellung stehen.
    env.library.remove_place(manual_b).expect("See löschen");
    assert!(!env.site_exists(manual_b));
    assert_eq!(env.library.setting(DEFAULT_PLACE_SETTING).expect("Setting"), Some(manual_a.to_string()));

    // Voreingestellten Standort löschen entfernt die Einstellung, der verbliebene rückt nach vorn.
    env.library.remove_place(manual_a).expect("Berg löschen");
    assert!(!env.site_exists(manual_a));
    assert_eq!(env.library.setting(DEFAULT_PLACE_SETTING).expect("Setting weg"), None);

    let remaining = env.library.places().expect("Rest");
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, learned_id);
    assert!(remaining[0].is_default);
    assert!(remaining[0].distance_km.abs() < 1e-12);
    assert_eq!(
        env.library.place_positions().expect("Rest-Position"),
        vec![PlacePosition { id: learned_id, latitude: 50.0, longitude: 10.0 }]
    );
}

/// 7. Ungültige Koordinaten, −180 wird 180, −0.0 wird 0.0, Runden auf vier Nachkommastellen.
#[test]
fn coordinates_validation_rounding_negative_zero_and_antimeridian() {
    let env = TestEnv::new();
    let valid_id = env.library.add_place(50.0, 10.0, None).expect("Basis");

    let invalid = [
        (f64::NAN, 10.0),
        (50.0, f64::NAN),
        (f64::INFINITY, 10.0),
        (50.0, f64::NEG_INFINITY),
        (91.0, 10.0),
        (-91.0, 10.0),
        (90.0001, 10.0),
        (50.0, 181.0),
        (50.0, -181.0),
        (50.0, 180.0001),
    ];
    for (lat, lon) in invalid {
        assert!(matches!(env.library.add_place(lat, lon, None), Err(IndexError::Invalid(_))));
        assert!(matches!(env.library.move_place(valid_id, lat, lon), Err(IndexError::Invalid(_))));
    }

    // Runden auf vier Nachkommastellen.
    let rounded_id = env.library.add_place(50.12344, 10.56786, None).expect("Gerundet");
    assert_eq!(
        env.library.place_site(rounded_id).expect("Site gerundet"),
        Site::new(50.1234, 10.5679).expect("Site")
    );
    let rounded_pos = env
        .library
        .place_positions()
        .expect("Positionen")
        .into_iter()
        .find(|p| p.id == rounded_id)
        .expect("rounded_id");
    assert_eq!(rounded_pos, PlacePosition { id: rounded_id, latitude: 50.1234, longitude: 10.5679 });

    // −0.0 und −0.00004 werden zu positivem 0.0.
    let zero_id = env.library.add_place(-0.0, -0.00004, None).expect("Nullpunkt");
    let zero_site = env.library.place_site(zero_id).expect("Site Nullpunkt");
    assert!(zero_site.latitude == 0.0 && zero_site.latitude.is_sign_positive());
    assert!(zero_site.longitude == 0.0 && zero_site.longitude.is_sign_positive());

    // Länge −180 wird 180; danach ist +180 derselbe Standort.
    let anti_id = env.library.add_place(50.0, -180.0, None).expect("Datumsgrenze");
    let anti_site = env.library.place_site(anti_id).expect("Site Datumsgrenze");
    assert_eq!(anti_site, Site::new(50.0, 180.0).expect("Site 180"));
    assert!(matches!(env.library.add_place(50.0, 180.0, None), Err(IndexError::Invalid(_))));
    assert!(matches!(env.library.add_place(50.0, -179.99996, None), Err(IndexError::Invalid(_))));
}

/// 8. `Debug` von `PlacePosition` und alle Fehlermeldungen enthalten keine Koordinaten.
#[test]
fn debug_and_error_messages_never_leak_coordinates() {
    let pos = PlacePosition { id: 42, latitude: 50.1234, longitude: 10.5678 };
    let dbg = format!("{pos:?}");
    assert!(dbg.contains("42"), "{dbg}");
    for secret in ["50", "1234", "10", "5678", "latitude", "longitude"] {
        assert!(!dbg.to_lowercase().contains(secret), "{secret} in {dbg}");
    }

    let env = TestEnv::new();
    write_light_at(&env.lib_dir.join("P/lights/L1.fit"), "2026-12-06T21:00:00", (50.12, 10.56));
    env.scan();
    let learned_id = env.library.places().expect("Gelernt")[0].id;
    let manual_id = env.library.add_place(50.4321, 10.8765, Some("Test")).expect("Gesetzt");

    let errors = [
        env.library.add_place(91.2345, 10.6789, None).unwrap_err().to_string(),
        env.library.add_place(50.1234, 181.6789, None).unwrap_err().to_string(),
        env.library.add_place(50.4321, 10.8765, None).unwrap_err().to_string(),
        env.library.add_place(50.4323, 10.8765, None).unwrap_err().to_string(),
        env.library.move_place(manual_id, 91.2345, 10.6789).unwrap_err().to_string(),
        env.library.move_place(manual_id, 50.1202, 10.5600).unwrap_err().to_string(),
        env.library.move_place(learned_id, 50.7777, 10.9999).unwrap_err().to_string(),
        env.library.remove_place(learned_id).unwrap_err().to_string(),
    ];
    for message in &errors {
        for forbidden in [
            "91", "2345", "181", "6789", "50.12", "50.43", "50.77", "10.56", "10.87", "10.99",
            "4321", "8765", "7777", "9999",
        ] {
            assert!(!message.contains(forbidden), "{forbidden} in {message:?}");
        }
    }
}

/// 9. `save_wish` und `update_wish` mit `scope`: gültige Kennungen, Weglassen bei `None`, ungültige ablehnen.
#[test]
fn wish_frame_scope_validation_and_serialization() {
    let env = TestEnv::new();

    let with_scope = FramePlan {
        center: (314.7, 44.3),
        rotation: 10.0,
        columns: 2,
        rows: 1,
        overlap: 0.15,
        scope: Some("s50".into()),
    };
    let id_s50 = env
        .library
        .save_wish(
            &NewWish {
                object_id: Some("openngc:NGC7000".into()),
                title: "Nordamerikanebel".into(),
                code: Some("NGC 7000".into()),
                ra: 314.7,
                dec: 44.3,
                note: None,
                frame: Some(with_scope.clone()),
            },
            1_000,
        )
        .expect("Mit scope s50");

    let without_scope = FramePlan { scope: None, ..with_scope.clone() };
    let id_plain = env
        .library
        .save_wish(
            &NewWish {
                object_id: None,
                title: "Ohne Teleskop".into(),
                code: None,
                ra: 83.82,
                dec: -5.39,
                note: None,
                frame: Some(without_scope.clone()),
            },
            2_000,
        )
        .expect("Ohne scope");

    let wishes = env.library.wishes().expect("Merkliste");
    let found_s50 = wishes.iter().find(|w| w.id == id_s50).expect("s50");
    assert_eq!(found_s50.frame, Some(with_scope.clone()));
    let found_plain = wishes.iter().find(|w| w.id == id_plain).expect("plain");
    assert_eq!(found_plain.frame, Some(without_scope));

    // Serialisierung: `scope: None` lässt das Feld weg, `Some("s50")` schreibt es mit.
    {
        let conn = rusqlite::Connection::open(&env.db_path).expect("SQLite");
        let json_s50: String =
            conn.query_row("SELECT frame FROM wish WHERE id = ?1", [id_s50], |r| r.get(0)).expect("json s50");
        let json_plain: String = conn
            .query_row("SELECT frame FROM wish WHERE id = ?1", [id_plain], |r| r.get(0))
            .expect("json plain");
        assert!(json_s50.contains("\"scope\":\"s50\""), "{json_s50}");
        assert!(!json_plain.contains("scope"), "{json_plain}");
    }

    // Erlaubte Grenzen: 1 Zeichen, nur Ziffern, 20 Zeichen.
    for valid_scope in ["a", "50", "a1234567890123456789"] {
        let mut updated = found_s50.clone();
        updated.frame = Some(FramePlan { scope: Some(valid_scope.into()), ..with_scope.clone() });
        env.library.update_wish(&updated).expect(valid_scope);
    }

    // Ungültige `scope`-Werte bei `save_wish` und `update_wish`.
    let too_long = "a".repeat(21);
    let invalid_scopes = [
        "",
        "S50",
        "s50-pro",
        "s50_pro",
        " s50",
        "s50 ",
        "s50ä",
        "../s50",
        too_long.as_str(),
    ];
    for bad_scope in invalid_scopes {
        let bad_frame = FramePlan { scope: Some(bad_scope.into()), ..with_scope.clone() };
        let new_wish = NewWish {
            object_id: None,
            title: "Ungültig".into(),
            code: None,
            ra: 100.0,
            dec: 20.0,
            note: None,
            frame: Some(bad_frame.clone()),
        };
        assert!(
            matches!(env.library.save_wish(&new_wish, 3_000), Err(IndexError::Invalid(_))),
            "save_wish: {bad_scope:?}"
        );
        let update_wish = Wish { frame: Some(bad_frame), ..found_s50.clone() };
        assert!(
            matches!(env.library.update_wish(&update_wish), Err(IndexError::Invalid(_))),
            "update_wish: {bad_scope:?}"
        );
    }

    // Ungültiges `scope` direkt in der Datenbank: Ausschnitt wird verworfen, kein Fehler beim Lesen.
    {
        let conn = rusqlite::Connection::open(&env.db_path).expect("SQLite");
        conn.execute(
            r#"UPDATE wish SET frame = '{"center":[314.7,44.3],"rotation":0.0,"columns":1,"rows":1,"overlap":0.0,"scope":"S50!"}' WHERE id = ?1"#,
            [id_plain],
        )
        .expect("Kaputten scope schreiben");
    }
    let after_corrupt = env
        .library
        .wishes()
        .expect("Lesen trotz ungültigem scope")
        .into_iter()
        .find(|w| w.id == id_plain)
        .expect("id_plain");
    assert_eq!(after_corrupt.frame, None);
}
