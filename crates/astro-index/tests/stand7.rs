//! Integrationstests für Stand 7: Angaben des Nutzers merken, wiederherstellen und Projekte zusammenlegen.

use astro_fits::{Rgb8, encode_jpeg};
use astro_index::model::{LinkSource, ProjectStatus, RemovalImpact, RootConfig, RootRole, ScanPhase};
use astro_index::{IndexError, Library, ScanOptions};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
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

fn wcs_cards(width: u32, height: u32, ra: f64, dec: f64) -> Vec<FitsCard<'static>> {
    vec![
        FitsCard::Logical("PLTSOLVD", true),
        FitsCard::Text("CTYPE1", "RA---TAN"),
        FitsCard::Text("CTYPE2", "DEC--TAN"),
        FitsCard::Real("CRVAL1", ra),
        FitsCard::Real("CRVAL2", dec),
        FitsCard::Real("CRPIX1", f64::from(width) / 2.0 + 0.5),
        FitsCard::Real("CRPIX2", f64::from(height) / 2.0 + 0.5),
        FitsCard::Real("CD1_1", -0.001),
        FitsCard::Real("CD1_2", 0.0),
        FitsCard::Real("CD2_1", 0.0),
        FitsCard::Real("CD2_2", 0.001),
    ]
}

fn write_light(path: &Path, object: &str, filter: &str, exptime: f64, date_obs: &str, ra: f64, dec: f64) {
    let cards = [
        FitsCard::Text("OBJECT", object),
        FitsCard::Text("FILTER", filter),
        FitsCard::Real("EXPTIME", exptime),
        FitsCard::Real("GAIN", 80.0),
        FitsCard::Real("CCD-TEMP", 12.5),
        FitsCard::Int("FOCUSPOS", 1500),
        FitsCard::Text("DATE-OBS", date_obs),
        FitsCard::Real("RA", ra),
        FitsCard::Real("DEC", dec),
        FitsCard::Real("SITELAT", 50.0),
        FitsCard::Real("SITELONG", 10.0),
        FitsCard::Text("CREATOR", "ZWO Seestar S30 Pro"),
    ];
    write_fits(path, 16, 16, 1, &cards);
}

fn write_jpg(path: &Path, width: u32, height: u32) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("Elternordner anlegen");
    }
    let rgb = Rgb8 { width, height, pixels: vec![96u8; (width * height * 3) as usize] };
    let bytes = encode_jpeg(&rgb, 85).expect("JPEG kodieren");
    fs::write(path, bytes).expect("JPEG schreiben");
}

fn sample_wcs(width: u32, height: u32, ra: f64, dec: f64) -> astro_sky::Wcs {
    astro_sky::Wcs {
        width,
        height,
        crval: [ra, dec],
        crpix: [f64::from(width) / 2.0 + 0.5, f64::from(height) / 2.0 + 0.5],
        cd: [[-0.0005, 0.0], [0.0, 0.0005]],
        sip: None,
        top_down: false,
    }
}

fn now_ms() -> i64 {
    i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH).expect("Systemzeit").as_millis())
        .unwrap_or(i64::MAX)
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

    fn lib_root(&self) -> RootConfig {
        RootConfig { path: self.lib_dir.clone(), role: RootRole::Library }
    }

    fn arch_root(&self) -> RootConfig {
        RootConfig { path: self.arch_dir.clone(), role: RootRole::Archive }
    }
}

/// 1. Bibliothekswurzel mit zwei Projekten (eines mit Angaben, eines ohne) entfernen und wieder hinzufügen.
#[test]
fn removed_library_root_remembers_user_data_and_recalls_it() {
    let env = TestEnv::new();

    write_fits(
        &env.lib_dir.join("RosetteNebula/final_Rosette.fit"),
        32,
        24,
        3,
        &wcs_cards(32, 24, 97.97, 4.95),
    );
    write_fits(&env.lib_dir.join("RosetteNebula/variant_a.fit"), 32, 24, 3, &wcs_cards(32, 24, 97.97, 4.95));
    write_light(
        &env.lib_dir.join("RosetteNebula/lights/Light_001.fit"),
        "NGC 2237",
        "LP",
        20.0,
        "2026-12-05T21:00:00",
        97.97,
        4.95,
    );
    write_fits(&env.lib_dir.join("Orion/Orion.fit"), 32, 24, 3, &wcs_cards(32, 24, 83.82, -5.39));
    write_light(
        &env.lib_dir.join("Orion/lights/Light_001.fit"),
        "M 42",
        "IRCUT",
        10.0,
        "2026-12-05T22:00:00",
        83.82,
        -5.39,
    );
    env.scan();

    // Zusätzliche Aufnahme nach dem ersten Einlesen bekommt `first_ms > 0`: Prüft, dass `status_ms`
    // unverändert zurückkommt und das abgeschlossene Projekt nicht wieder geöffnet wird.
    write_light(
        &env.lib_dir.join("RosetteNebula/lights/Light_002.fit"),
        "NGC 2237",
        "LP",
        20.0,
        "2026-12-05T21:01:00",
        97.97,
        4.95,
    );
    env.scan();

    let projects = env.library.projects().expect("Projekte");
    let rosette = projects.iter().find(|p| p.name == "RosetteNebula").expect("RosetteNebula");
    let detail = env.library.project(rosette.id).expect("Detail");
    let variant_id = detail.images.iter().find(|i| i.rel_path == "variant_a.fit").expect("variant_a").id;

    let done_ms = now_ms() + 60_000;
    env.library.set_title(rosette.id, Some("Mein Rosettennebel")).expect("Titel");
    env.library.set_notes(rosette.id, "Gute Nacht, wenig Mond").expect("Notiz");
    env.library.set_main_image(rosette.id, Some(variant_id)).expect("Hauptbild");
    env.library.set_status(&[(rosette.id, ProjectStatus::Done)], done_ms).expect("Status");

    // Bibliothekswurzel entfernen.
    env.library.set_roots(&[env.arch_root()]).expect("Bibliothek entfernen");
    assert!(env.library.projects().expect("Leer").is_empty());
    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 1);

    // Wieder hinzufügen und einlesen.
    env.library.set_roots(&[env.lib_root(), env.arch_root()]).expect("Bibliothek wieder hinzufügen");
    let report = env.scan();
    assert!(report.reopened.is_empty(), "Abgeschlossenes Projekt darf nicht wieder geöffnet werden");
    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 0);

    let after = env.library.projects().expect("Projekte danach");
    assert_eq!(after.len(), 2);
    let rosette_after = after.iter().find(|p| p.name == "RosetteNebula").expect("RosetteNebula danach");
    assert_eq!(rosette_after.title.as_deref(), Some("Mein Rosettennebel"));
    assert_eq!(rosette_after.status, ProjectStatus::Done);
    assert_eq!(rosette_after.status_ms, Some(done_ms));
    assert_eq!(rosette_after.reopened_ms, None);
    assert!(rosette_after.main_image_pinned);

    let detail_after = env.library.project(rosette_after.id).expect("Detail danach");
    assert_eq!(detail_after.notes, "Gute Nacht, wenig Mond");
    let variant_after =
        detail_after.images.iter().find(|i| i.rel_path == "variant_a.fit").expect("variant_a danach");
    assert_eq!(detail_after.card.main_image.as_ref().map(|m| m.id), Some(variant_after.id));

    let orion_after = after.iter().find(|p| p.name == "Orion").expect("Orion danach");
    assert_eq!(orion_after.title, None);
    assert_eq!(orion_after.status, ProjectStatus::Open);
    assert_eq!(orion_after.status_ms, None);
    assert!(!orion_after.main_image_pinned);
}

/// 2. Ganze Bibliothekswurzel liegt beim Wiederhinzufügen unter einem anderen Pfad.
#[test]
fn readding_renamed_library_root_path_still_recalls_user_data() {
    let env = TestEnv::new();

    write_fits(&env.lib_dir.join("HeartNebula/final_Heart.fit"), 32, 24, 3, &wcs_cards(32, 24, 38.2, 61.4));
    write_fits(&env.lib_dir.join("HeartNebula/alt.fit"), 32, 24, 3, &wcs_cards(32, 24, 38.2, 61.4));
    write_light(
        &env.lib_dir.join("HeartNebula/lights/Light_001.fit"),
        "IC 1805",
        "LP",
        20.0,
        "2026-11-15T21:00:00",
        38.2,
        61.4,
    );
    env.scan();

    let heart = env.library.projects().expect("Projekte").remove(0);
    let detail = env.library.project(heart.id).expect("Detail");
    let alt_id = detail.images.iter().find(|i| i.rel_path == "alt.fit").expect("alt").id;
    let done_ms = now_ms() + 60_000;
    env.library.set_title(heart.id, Some("Herznebel")).expect("Titel");
    env.library.set_notes(heart.id, "Verschobenes Laufwerk").expect("Notiz");
    env.library.set_main_image(heart.id, Some(alt_id)).expect("Hauptbild");
    env.library.set_status(&[(heart.id, ProjectStatus::Done)], done_ms).expect("Status");

    env.library.set_roots(&[]).expect("Alle Wurzeln entfernen");
    assert!(env.library.projects().expect("Leer").is_empty());
    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 1);

    let moved_lib = env._tmp.path().join("bibliothek_verschoben");
    fs::rename(&env.lib_dir, &moved_lib).expect("Wurzelordner umbenennen");

    env.library
        .set_roots(&[RootConfig { path: moved_lib, role: RootRole::Library }])
        .expect("Verschobene Wurzel setzen");
    let report = env.scan();
    assert!(report.reopened.is_empty());
    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 0);

    let after = env.library.projects().expect("Projekte danach").remove(0);
    assert_eq!(after.name, "HeartNebula");
    assert_eq!(after.title.as_deref(), Some("Herznebel"));
    assert_eq!(after.status, ProjectStatus::Done);
    assert_eq!(after.status_ms, Some(done_ms));
    assert_eq!(after.reopened_ms, None);
    assert!(after.main_image_pinned);

    let detail_after = env.library.project(after.id).expect("Detail danach");
    assert_eq!(detail_after.notes, "Verschobenes Laufwerk");
    let alt_after = detail_after.images.iter().find(|i| i.rel_path == "alt.fit").expect("alt danach");
    assert_eq!(detail_after.card.main_image.as_ref().map(|m| m.id), Some(alt_after.id));
}

/// 3. Gelöstes Bild wird nach dem Zurückkommen erneut zum Lösen gemeldet, Header-WCS nicht.
#[test]
fn solved_image_is_marked_to_solve_after_recall_while_header_wcs_is_not() {
    let env = TestEnv::new();

    write_jpg(&env.lib_dir.join("Nordamerika/Nordamerika_jpg.jpg"), 40, 30);
    write_fits(
        &env.lib_dir.join("Nordamerika/Nordamerika_fits.fit"),
        32,
        24,
        3,
        &wcs_cards(32, 24, 314.7, 44.3),
    );
    env.scan();

    let proj = env.library.projects().expect("Projekte").remove(0);
    let detail = env.library.project(proj.id).expect("Detail");
    let jpg = detail.images.iter().find(|i| i.rel_path == "Nordamerika_jpg.jpg").expect("JPG");
    let fits = detail.images.iter().find(|i| i.rel_path == "Nordamerika_fits.fit").expect("FITS");
    assert_eq!(fits.wcs_source.as_deref(), Some("header"));
    assert!(jpg.wcs.is_none());

    let version = env.library.current_image(jpg.id).expect("Dateiversion").version;
    let wcs = sample_wcs(40, 30, 314.7, 44.3);
    env.library.set_solved_wcs(jpg.id, version, &wcs).expect("Lösung speichern");
    assert!(env.library.images_to_solve().expect("Offene Bilder").is_empty());

    env.library.set_roots(&[]).expect("Wurzeln entfernen");
    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 1);

    env.library.set_roots(&[env.lib_root()]).expect("Bibliothek wieder hinzufügen");
    env.scan();
    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 0);

    let to_solve = env.library.images_to_solve().expect("Offene Bilder danach");
    assert_eq!(to_solve.len(), 1);
    assert_eq!(to_solve[0].rel_path, "Nordamerika_jpg.jpg");
}

/// 4. Projekt in Bibliothek und Archiv: Nur Bibliothek entfernen behält Projekt; beide entfernen merkt es.
#[test]
fn removing_only_library_root_keeps_project_with_archive_and_removing_both_remembers() {
    let env = TestEnv::new();

    let mut cards = vec![FitsCard::Text("OBJECT", "M 31")];
    cards.extend(wcs_cards(32, 24, 10.6847, 41.2687));
    write_fits(&env.lib_dir.join("Andromeda/Andromeda.fit"), 32, 24, 3, &cards);
    write_light(
        &env.arch_dir.join("Andromeda/lights/Light_001.fit"),
        "M 31",
        "IRCUT",
        20.0,
        "2026-10-08T22:00:00",
        10.6847,
        41.2687,
    );
    env.scan();

    let proj = env.library.projects().expect("Projekte").remove(0);
    let done_ms = 1_700_000_000_000;
    env.library.set_title(proj.id, Some("Andromedagalaxie")).expect("Titel");
    env.library.set_notes(proj.id, "Bleibt über das Archiv bestehen").expect("Notiz");
    env.library.set_status(&[(proj.id, ProjectStatus::Done)], done_ms).expect("Status");

    // Nur die Bibliothek entfernen: Projekt bleibt über den Archivordner bestehen, nichts gemerkt.
    env.library.set_roots(&[env.arch_root()]).expect("Bibliothek entfernen");
    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 0);
    let remaining = env.library.projects().expect("Verbleibende Projekte");
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, proj.id);
    assert_eq!(remaining[0].title.as_deref(), Some("Andromedagalaxie"));
    assert_eq!(remaining[0].status, ProjectStatus::Done);
    assert_eq!(remaining[0].status_ms, Some(done_ms));
    assert_eq!(env.library.project(proj.id).expect("Detail").notes, "Bleibt über das Archiv bestehen");

    // Auch das Archiv entfernen: Projekt verschwindet, Angaben werden gemerkt.
    env.library.set_roots(&[]).expect("Archiv ebenfalls entfernen");
    assert!(env.library.projects().expect("Leer").is_empty());
    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 1);

    // Beide zurück: Angaben kommen wieder.
    env.library.set_roots(&[env.lib_root(), env.arch_root()]).expect("Beide wieder hinzufügen");
    env.scan();
    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 0);
    let back = env.library.projects().expect("Zurück").remove(0);
    assert_eq!(back.title.as_deref(), Some("Andromedagalaxie"));
    assert_eq!(back.status, ProjectStatus::Done);
    assert_eq!(back.status_ms, Some(done_ms));
    assert_eq!(env.library.project(back.id).expect("Detail zurück").notes, "Bleibt über das Archiv bestehen");
}

/// 5. Vom Nutzer zugeordneter Archivordner übersteht Entfernen und Wiederhinzufügen der Archivwurzel.
#[test]
fn user_linked_archive_folder_is_recalled_even_when_name_matches_another_project() {
    let env = TestEnv::new();

    let mut m31_cards = vec![FitsCard::Text("OBJECT", "M 31")];
    m31_cards.extend(wcs_cards(32, 24, 10.6847, 41.2687));
    write_fits(&env.lib_dir.join("Andromeda/Andromeda.fit"), 32, 24, 3, &m31_cards);

    let mut ngc_cards = vec![FitsCard::Text("OBJECT", "NGC 7000")];
    ngc_cards.extend(wcs_cards(32, 24, 314.7, 44.3));
    write_fits(&env.lib_dir.join("Nordamerika/Nordamerika.fit"), 32, 24, 3, &ngc_cards);

    // Archivordner heißt wie `Nordamerika` und trägt auch dessen Objekt und Koordinaten.
    write_light(
        &env.arch_dir.join("Nordamerika/lights/Light_001.fit"),
        "NGC 7000",
        "LP",
        20.0,
        "2026-09-30T22:00:00",
        314.7,
        44.3,
    );
    env.scan();

    let projects = env.library.projects().expect("Projekte");
    let andromeda = projects.iter().find(|p| p.name == "Andromeda").expect("Andromeda");
    let nordamerika = projects.iter().find(|p| p.name == "Nordamerika").expect("Nordamerika");
    let nord_detail = env.library.project(nordamerika.id).expect("Nordamerika Detail");
    let arch_loc = nord_detail
        .locations
        .iter()
        .find(|l| l.role == RootRole::Archive)
        .expect("Automatisch zugeordnetes Archiv");
    assert_eq!(arch_loc.link_source, LinkSource::Auto);

    // Nutzer ordnet den Archivordner ausdrücklich `Andromeda` zu.
    env.library.link_location(arch_loc.id, andromeda.id).expect("Archiv umhängen");

    // Archivwurzel entfernen und wieder hinzufügen.
    env.library.set_roots(&[env.lib_root()]).expect("Archiv entfernen");
    assert_eq!(env.count("SELECT COUNT(*) FROM link_memory"), 1);

    env.library.set_roots(&[env.lib_root(), env.arch_root()]).expect("Archiv wieder hinzufügen");
    env.scan();
    assert_eq!(env.count("SELECT COUNT(*) FROM link_memory"), 0);

    let andromeda_after = env.library.project(andromeda.id).expect("Andromeda danach");
    let recalled_arch = andromeda_after
        .locations
        .iter()
        .find(|l| l.role == RootRole::Archive)
        .expect("Wiederhergestellter Archivort bei Andromeda");
    assert_eq!(recalled_arch.link_source, LinkSource::User);
    assert_eq!(recalled_arch.path, env.arch_dir.join("Nordamerika"));

    let nord_after = env.library.project(nordamerika.id).expect("Nordamerika danach");
    assert!(
        nord_after.locations.iter().all(|l| l.role == RootRole::Library),
        "Nordamerika darf das Archiv nicht behalten"
    );
}

/// 6. Neue Angaben vor dem Wiederherstellen gelten weiter, fehlende kommen dazu, Notizen stehen untereinander.
#[test]
fn new_user_data_before_recall_wins_while_missing_fields_are_filled_and_notes_merged() {
    let env = TestEnv::new();

    write_fits(&env.lib_dir.join("M31/final_M31.fit"), 32, 24, 3, &wcs_cards(32, 24, 10.68, 41.27));
    write_fits(&env.lib_dir.join("M31/alt_M31.fit"), 32, 24, 3, &wcs_cards(32, 24, 10.68, 41.27));
    write_light(
        &env.lib_dir.join("M31/lights/Light_001.fit"),
        "M 31",
        "IRCUT",
        20.0,
        "2026-10-08T22:00:00",
        10.68,
        41.27,
    );

    write_fits(&env.lib_dir.join("M42/final_M42.fit"), 32, 24, 3, &wcs_cards(32, 24, 83.82, -5.39));
    write_fits(&env.lib_dir.join("M42/alt_M42.fit"), 32, 24, 3, &wcs_cards(32, 24, 83.82, -5.39));
    write_light(
        &env.lib_dir.join("M42/lights/Light_001.fit"),
        "M 42",
        "IRCUT",
        10.0,
        "2026-12-01T22:00:00",
        83.82,
        -5.39,
    );
    env.scan();

    let projects = env.library.projects().expect("Projekte");
    let m31 = projects.iter().find(|p| p.name == "M31").expect("M31");
    let m42 = projects.iter().find(|p| p.name == "M42").expect("M42");
    let m31_alt = env
        .library
        .project(m31.id)
        .expect("M31 Detail")
        .images
        .into_iter()
        .find(|i| i.rel_path == "alt_M31.fit")
        .expect("alt_M31")
        .id;
    let m42_alt = env
        .library
        .project(m42.id)
        .expect("M42 Detail")
        .images
        .into_iter()
        .find(|i| i.rel_path == "alt_M42.fit")
        .expect("alt_M42")
        .id;

    let old_status_ms = 1_700_000_000_000;
    env.library.set_title(m31.id, Some("Alter M31")).expect("M31 Titel");
    env.library.set_notes(m31.id, "Alte Notiz").expect("M31 Notiz");
    env.library.set_main_image(m31.id, Some(m31_alt)).expect("M31 Hauptbild");
    env.library.set_status(&[(m31.id, ProjectStatus::Done)], old_status_ms).expect("M31 Status");

    env.library.set_title(m42.id, Some("Alter Orion")).expect("M42 Titel");
    env.library.set_notes(m42.id, "Orion alt").expect("M42 Notiz");
    env.library.set_main_image(m42.id, Some(m42_alt)).expect("M42 Hauptbild");
    env.library.set_status(&[(m42.id, ProjectStatus::Done)], old_status_ms).expect("M42 Status");

    // Entfernen und wieder hinzufügen.
    env.library.set_roots(&[]).expect("Entfernen");
    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 2);
    env.library.set_roots(&[env.lib_root()]).expect("Wieder hinzufügen");

    // Scan vor dem Abschluss abbrechen, damit die neuen Projekte schon da sind, `recall` aber noch aussteht.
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
    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 2);

    let mid = env.library.projects().expect("Neue Projekte");
    let m31_new = mid.iter().find(|p| p.name == "M31").expect("M31 neu");
    let m42_new = mid.iter().find(|p| p.name == "M42").expect("M42 neu");
    let m42_final_new = env
        .library
        .project(m42_new.id)
        .expect("M42 neu Detail")
        .images
        .into_iter()
        .find(|i| i.rel_path == "final_M42.fit")
        .expect("final_M42 neu")
        .id;

    let new_status_ms = 1_700_000_050_000;
    env.library.set_title(m31_new.id, Some("Neuer M31")).expect("M31 neuer Titel");
    env.library.set_notes(m31_new.id, "Neue Notiz").expect("M31 neue Notiz");
    env.library.set_status(&[(m42_new.id, ProjectStatus::Open)], new_status_ms).expect("M42 neuer Status");
    env.library.set_main_image(m42_new.id, Some(m42_final_new)).expect("M42 neues Hauptbild");

    // Vollständiger Scan holt Gemerktes zurück.
    env.scan();
    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 0);

    let m31_after = env.library.project(m31_new.id).expect("M31 danach");
    assert_eq!(m31_after.card.title.as_deref(), Some("Neuer M31"));
    assert_eq!(m31_after.notes, "Neue Notiz\n\nAlte Notiz");
    assert_eq!(m31_after.card.status, ProjectStatus::Done);
    assert_eq!(m31_after.card.status_ms, Some(old_status_ms));
    assert!(m31_after.card.main_image_pinned);
    let m31_alt_after =
        m31_after.images.iter().find(|i| i.rel_path == "alt_M31.fit").expect("alt_M31 danach");
    assert_eq!(m31_after.card.main_image.as_ref().map(|m| m.id), Some(m31_alt_after.id));

    let m42_after = env.library.project(m42_new.id).expect("M42 danach");
    assert_eq!(m42_after.card.title.as_deref(), Some("Alter Orion"));
    assert_eq!(m42_after.notes, "Orion alt");
    assert_eq!(m42_after.card.status, ProjectStatus::Open);
    assert_eq!(m42_after.card.status_ms, Some(new_status_ms));
    assert!(m42_after.card.main_image_pinned);
    assert_eq!(m42_after.card.main_image.as_ref().map(|m| m.id), Some(m42_final_new));
}

/// 7. `link_location`: Verliert das alte Projekt seinen letzten Ort, gehen Notizen und Aufträge im Zielprojekt auf.
#[test]
fn link_location_absorbs_empty_project_notes_and_jobs_while_keeping_target_fields() {
    let env = TestEnv::new();

    write_fits(&env.lib_dir.join("M31/M31.fit"), 32, 24, 3, &wcs_cards(32, 24, 10.68, 41.27));
    write_light(
        &env.lib_dir.join("M31/lights/l1.fit"),
        "M 31",
        "IRCUT",
        20.0,
        "2026-10-08T22:00:00",
        10.68,
        41.27,
    );
    write_light(
        &env.arch_dir.join("Unbekannt/lights/l2.fit"),
        "XYZ 999",
        "LP",
        20.0,
        "2026-10-09T22:00:00",
        120.0,
        20.0,
    );
    env.scan();

    let projects = env.library.projects().expect("Projekte");
    assert_eq!(projects.len(), 2);
    let target = projects.iter().find(|p| p.name == "M31").expect("M31");
    let source = projects.iter().find(|p| p.name == "Unbekannt").expect("Unbekannt");
    let source_loc_id = env.library.project(source.id).expect("Quelle Detail").locations[0].id;

    let target_status_ms = 1_700_000_000_000;
    let source_status_ms = 1_600_000_000_000;
    env.library.set_title(target.id, Some("Zielname")).expect("Zieltitel");
    env.library.set_notes(target.id, "Zielnotiz").expect("Zielnotiz");
    env.library.set_status(&[(target.id, ProjectStatus::Done)], target_status_ms).expect("Zielstatus");

    env.library.set_title(source.id, Some("Alter Name")).expect("Quelltitel");
    env.library.set_notes(source.id, "Archivnotiz").expect("Quellnotiz");
    env.library.set_status(&[(source.id, ProjectStatus::Open)], source_status_ms).expect("Quellstatus");

    {
        let conn = rusqlite::Connection::open(&env.db_path).expect("SQLite öffnen");
        conn.execute(
            "INSERT INTO job (id, kind, project_id, title, source_volume, source_dir, target_volume, target_dir,
                              write_manifest, state, message, created_ms, updated_ms, finished_ms)
             VALUES (42, 'move', ?1, 'Archivieren', 'v1', 'a', 'v2', 'b', 1, 'done', 'Fertig', 11, 12, 13)",
            [source.id],
        )
        .expect("Auftrag anlegen");
    }

    env.library.link_location(source_loc_id, target.id).expect("Archiv umhängen");

    let after = env.library.projects().expect("Projekte danach");
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].id, target.id);
    assert_eq!(after[0].name, "M31");
    assert_eq!(after[0].title.as_deref(), Some("Zielname"));
    assert_eq!(after[0].status, ProjectStatus::Done);
    assert_eq!(after[0].status_ms, Some(target_status_ms));

    let detail_after = env.library.project(target.id).expect("Ziel Detail");
    assert_eq!(detail_after.notes, "Zielnotiz\n\nArchivnotiz");
    let linked = detail_after.locations.iter().find(|l| l.id == source_loc_id).expect("Umgehängter Ort");
    assert_eq!(linked.link_source, LinkSource::User);

    {
        let conn = rusqlite::Connection::open(&env.db_path).expect("SQLite öffnen");
        let job_project: Option<i64> = conn
            .query_row("SELECT project_id FROM job WHERE id = 42", [], |r| r.get(0))
            .expect("Auftrag prüfen");
        assert_eq!(job_project, Some(target.id));
    }
}

/// 8. `removal_impact` für keine, eine und alle Wurzeln: verändert nichts und deckt sich mit `set_roots`.
#[test]
fn removal_impact_matches_actual_removals_and_leaves_index_unchanged() {
    let env = TestEnv::new();

    // Andromeda liegt in Bibliothek UND Archiv (inkl. einer doppelten Einzelaufnahme).
    let mut m31_cards = vec![FitsCard::Text("OBJECT", "M 31")];
    m31_cards.extend(wcs_cards(32, 24, 10.6847, 41.2687));
    write_fits(&env.lib_dir.join("Andromeda/a1.fit"), 32, 24, 3, &m31_cards);
    write_fits(&env.lib_dir.join("Andromeda/a2.fit"), 32, 24, 3, &m31_cards);
    let lib_l1 = env.lib_dir.join("Andromeda/lights/l1.fit");
    write_light(&lib_l1, "M 31", "IRCUT", 20.0, "2026-10-08T22:00:00", 10.6847, 41.2687);
    write_light(
        &env.lib_dir.join("Andromeda/lights/l2.fit"),
        "M 31",
        "IRCUT",
        20.0,
        "2026-10-08T22:01:00",
        10.6847,
        41.2687,
    );
    write_fits(&env.arch_dir.join("Andromeda/arch_a.fit"), 32, 24, 3, &m31_cards);
    let arch_l1 = env.arch_dir.join("Andromeda/lights/l1.fit");
    fs::create_dir_all(arch_l1.parent().expect("Archiv-lights")).expect("Ordner");
    fs::copy(&lib_l1, &arch_l1).expect("Light kopieren");

    // Orion liegt nur in der Bibliothek.
    write_fits(&env.lib_dir.join("Orion/o1.fit"), 32, 24, 3, &wcs_cards(32, 24, 83.82, -5.39));
    for i in 1..=3 {
        write_light(
            &env.lib_dir.join(format!("Orion/lights/o_{i}.fit")),
            "M 42",
            "IRCUT",
            10.0,
            &format!("2026-12-01T22:0{i}:00"),
            83.82,
            -5.39,
        );
    }

    // SoloArchiv liegt nur im Archiv.
    write_fits(&env.arch_dir.join("SoloArchiv/s1.fit"), 32, 24, 3, &wcs_cards(32, 24, 311.4, 30.7));
    for i in 1..=2 {
        write_light(
            &env.arch_dir.join(format!("SoloArchiv/lights/s_{i}.fit")),
            "NGC 6960",
            "LP",
            20.0,
            &format!("2026-08-10T22:0{i}:00"),
            311.4,
            30.7,
        );
    }
    env.scan();

    let projects = env.library.projects().expect("Projekte");
    assert_eq!(projects.len(), 3);
    let andromeda = projects.iter().find(|p| p.name == "Andromeda").expect("Andromeda");
    let orion = projects.iter().find(|p| p.name == "Orion").expect("Orion");
    let solo = projects.iter().find(|p| p.name == "SoloArchiv").expect("SoloArchiv");

    let a2_id = env
        .library
        .project(andromeda.id)
        .expect("Andromeda Detail")
        .images
        .into_iter()
        .find(|i| i.rel_path == "a2.fit")
        .expect("a2")
        .id;
    let o1_id = env.library.project(orion.id).expect("Orion Detail").images[0].id;

    env.library.set_title(andromeda.id, Some("M 31")).expect("Titel");
    env.library.set_notes(andromeda.id, "In beiden Wurzeln").expect("Notiz");
    env.library.set_main_image(andromeda.id, Some(a2_id)).expect("Pin");
    env.library.set_status(&[(andromeda.id, ProjectStatus::Done)], 1_700_000_000_000).expect("Status");

    env.library.set_title(orion.id, Some("Orionnebel")).expect("Titel");
    env.library.set_notes(orion.id, "Nur Bibliothek").expect("Notiz");
    env.library.set_main_image(orion.id, Some(o1_id)).expect("Pin");
    env.library.set_status(&[(orion.id, ProjectStatus::Done)], 1_700_000_000_000).expect("Status");

    env.library.set_notes(solo.id, "Nur Archiv").expect("Notiz");

    let before_projects = env.count("SELECT COUNT(*) FROM project");
    let before_images = env.count("SELECT COUNT(*) FROM image");
    let before_lights = env.count("SELECT COUNT(*) FROM light");
    assert_eq!((before_projects, before_images, before_lights), (3, 5, 8));

    // Keine Wurzel entfernen.
    let impact_none = env.library.removal_impact(&[env.lib_root(), env.arch_root()]).expect("Impact keine");
    assert_eq!(impact_none, RemovalImpact::default());

    // Eine Wurzel (Bibliothek) entfernen: Andromeda überlebt, seine 2 Bibliotheksbilder und 2 Lights fallen mit weg,
    // und mit ihnen sein Hauptbild.
    let impact_lib = env.library.removal_impact(&[env.arch_root()]).expect("Impact Bibliothek");
    assert_eq!(
        impact_lib,
        RemovalImpact {
            projects: 1,
            titles: 1,
            notes: 1,
            pinned_images: 2,
            statuses: 1,
            images: 3,
            lights: 5,
        }
    );

    // Alle Wurzeln entfernen.
    let impact_all = env.library.removal_impact(&[]).expect("Impact alle");
    assert_eq!(
        impact_all,
        RemovalImpact {
            projects: 3,
            titles: 2,
            notes: 3,
            pinned_images: 2,
            statuses: 2,
            images: 5,
            lights: 8,
        }
    );

    // Index ist nach den Vorschauen komplett unverändert.
    assert_eq!(env.count("SELECT COUNT(*) FROM project"), before_projects);
    assert_eq!(env.count("SELECT COUNT(*) FROM image"), before_images);
    assert_eq!(env.count("SELECT COUNT(*) FROM light"), before_lights);
    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 0);
    assert_eq!(env.count("SELECT COUNT(*) FROM link_memory"), 0);

    // Tatsächlich die Bibliothek entfernen und mit `impact_lib` vergleichen.
    env.library.set_roots(&[env.arch_root()]).expect("Bibliothek entfernen");
    let mid_projects = env.count("SELECT COUNT(*) FROM project");
    let mid_images = env.count("SELECT COUNT(*) FROM image");
    let mid_lights = env.count("SELECT COUNT(*) FROM light");
    assert_eq!(before_projects - mid_projects, i64::from(impact_lib.projects));
    assert_eq!(before_images - mid_images, i64::from(impact_lib.images));
    assert_eq!(before_lights - mid_lights, i64::from(impact_lib.lights));

    // Auch die letzte Wurzel entfernen und mit der Vorschau vergleichen.
    let impact_rest = env.library.removal_impact(&[]).expect("Impact Rest");
    assert_eq!(
        impact_rest,
        RemovalImpact {
            projects: 2,
            titles: 1,
            notes: 2,
            pinned_images: 0,
            statuses: 1,
            images: 2,
            lights: 3,
        }
    );
    env.library.set_roots(&[]).expect("Rest entfernen");
    assert_eq!(mid_projects - env.count("SELECT COUNT(*) FROM project"), i64::from(impact_rest.projects));
    assert_eq!(mid_images - env.count("SELECT COUNT(*) FROM image"), i64::from(impact_rest.images));
    assert_eq!(mid_lights - env.count("SELECT COUNT(*) FROM light"), i64::from(impact_rest.lights));
}

/// 9. `link_library_folder`: reines Archivprojekt bekommt Bibliotheksort, Sonder- und Fehlerfälle.
#[test]
fn link_library_folder_attaches_archive_project_and_validates_inputs() {
    let env = TestEnv::new();

    write_light(
        &env.arch_dir.join("M31_Archiv/lights/l1.fit"),
        "M 31",
        "IRCUT",
        20.0,
        "2026-10-08T22:00:00",
        10.6847,
        41.2687,
    );
    write_fits(&env.lib_dir.join("Bestehend/Bestehend.fit"), 32, 24, 3, &wcs_cards(32, 24, 83.82, -5.39));
    env.scan();

    let projects = env.library.projects().expect("Projekte");
    let arch_proj = projects.iter().find(|p| p.name == "M31_Archiv").expect("Archivprojekt");
    let lib_proj = projects.iter().find(|p| p.name == "Bestehend").expect("Bibliotheksprojekt");
    env.library.set_notes(arch_proj.id, "Wichtige Archivnotiz").expect("Notiz");

    let roots = env.library.roots().expect("Wurzeln");
    let lib_root_id = roots.iter().find(|r| r.role == RootRole::Library).expect("Bibliothekswurzel").id;
    let arch_root_id = roots.iter().find(|r| r.role == RootRole::Archive).expect("Archivwurzel").id;

    // Fehlerfälle.
    assert!(matches!(
        env.library.link_library_folder(arch_proj.id, arch_root_id, "Andromeda"),
        Err(IndexError::Invalid(_))
    ));
    assert!(matches!(
        env.library.link_library_folder(arch_proj.id, lib_root_id, ""),
        Err(IndexError::Invalid(_))
    ));
    assert!(matches!(
        env.library.link_library_folder(arch_proj.id, lib_root_id, "   "),
        Err(IndexError::Invalid(_))
    ));
    assert!(matches!(
        env.library.link_library_folder(arch_proj.id, lib_root_id, "a/b"),
        Err(IndexError::Invalid(_))
    ));
    assert!(matches!(
        env.library.link_library_folder(arch_proj.id, lib_root_id, r"a\b"),
        Err(IndexError::Invalid(_))
    ));
    assert!(matches!(
        env.library.link_library_folder(999_999, lib_root_id, "Andromeda"),
        Err(IndexError::NotFound(_))
    ));
    assert!(matches!(
        env.library.link_library_folder(arch_proj.id, 999_999, "Andromeda"),
        Err(IndexError::NotFound(_))
    ));

    // Ordner schon bekannt -> keine Änderung.
    env.library.link_library_folder(arch_proj.id, lib_root_id, "bestehend").expect("Bekannter Ordner");
    let arch_unchanged = env.library.project(arch_proj.id).expect("Archivprojekt unverändert");
    assert_eq!(arch_unchanged.card.name, "M31_Archiv");
    assert_eq!(arch_unchanged.locations.len(), 1);

    // Projekt hat schon einen Bibliotheksort -> keine Änderung.
    env.library.link_library_folder(lib_proj.id, lib_root_id, "GanzNeu").expect("Schon in Bibliothek");
    let lib_unchanged = env.library.project(lib_proj.id).expect("Bibliotheksprojekt unverändert");
    assert_eq!(lib_unchanged.card.name, "Bestehend");
    assert_eq!(lib_unchanged.locations.len(), 1);

    // Reines Archivprojekt bekommt neuen Bibliotheksort; anschließendes Einlesen legt kein zweites Projekt an.
    let mut m31_cards = vec![FitsCard::Text("OBJECT", "M 31")];
    m31_cards.extend(wcs_cards(32, 24, 10.6847, 41.2687));
    write_fits(&env.lib_dir.join("Andromeda/Andromeda.fit"), 32, 24, 3, &m31_cards);

    env.library.link_library_folder(arch_proj.id, lib_root_id, "Andromeda").expect("Verknüpfen");
    let linked = env.library.project(arch_proj.id).expect("Verknüpftes Projekt");
    assert_eq!(linked.card.id, arch_proj.id);
    assert_eq!(linked.card.name, "Andromeda");
    assert_eq!(linked.notes, "Wichtige Archivnotiz");
    assert_eq!(linked.locations.len(), 2);

    env.scan();
    let after = env.library.projects().expect("Projekte nach Scan");
    assert_eq!(after.len(), 2);
    let andromeda = after.iter().find(|p| p.id == arch_proj.id).expect("ID erhalten");
    assert_eq!(andromeda.name, "Andromeda");
    let detail_after = env.library.project(arch_proj.id).expect("Detail nach Scan");
    assert_eq!(detail_after.notes, "Wichtige Archivnotiz");
    assert!(detail_after.images.iter().any(|i| i.rel_path == "Andromeda.fit"));
}

/// 10. `remember` ohne Angaben schreibt nichts; zweimal entfernen und hinzufügen verliert nichts.
#[test]
fn remember_without_user_data_writes_nothing_and_repeated_remove_readd_loses_nothing() {
    let env = TestEnv::new();

    // Projekt ohne Angaben des Nutzers und ohne gelöste Bilder.
    write_fits(&env.lib_dir.join("Leer/Leer.fit"), 32, 24, 3, &wcs_cards(32, 24, 100.0, 20.0));
    write_light(
        &env.lib_dir.join("Leer/lights/l1.fit"),
        "NGC 2264",
        "LP",
        20.0,
        "2026-12-02T22:00:00",
        100.0,
        20.0,
    );
    env.scan();

    env.library.set_roots(&[]).expect("Entfernen ohne Angaben");
    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 0);
    assert_eq!(env.count("SELECT COUNT(*) FROM link_memory"), 0);

    // Projekt mit allen Angaben, gelöstem Bild und manuell verknüpftem Archivordner zweimal entfernen/hinzufügen.
    write_fits(&env.lib_dir.join("Doppelt/final_Doppelt.fit"), 32, 24, 3, &wcs_cards(32, 24, 202.47, 47.2));
    write_fits(&env.lib_dir.join("Doppelt/alt.fit"), 32, 24, 3, &wcs_cards(32, 24, 202.47, 47.2));
    write_jpg(&env.lib_dir.join("Doppelt/solved.jpg"), 40, 30);
    write_light(
        &env.arch_dir.join("FremdesArchiv/lights/l1.fit"),
        "XYZ 123",
        "LP",
        20.0,
        "2026-05-10T22:00:00",
        10.0,
        -20.0,
    );

    env.library.set_roots(&[env.lib_root(), env.arch_root()]).expect("Wurzeln wieder setzen");
    env.scan();

    let projects = env.library.projects().expect("Projekte");
    let doppelt = projects.iter().find(|p| p.name == "Doppelt").expect("Doppelt");
    let arch_only = projects.iter().find(|p| p.name == "FremdesArchiv").expect("FremdesArchiv");
    let arch_loc_id = env.library.project(arch_only.id).expect("Archiv Detail").locations[0].id;
    env.library.link_location(arch_loc_id, doppelt.id).expect("Archiv zuordnen");

    let detail = env.library.project(doppelt.id).expect("Doppelt Detail");
    let alt_id = detail.images.iter().find(|i| i.rel_path == "alt.fit").expect("alt").id;
    let jpg_id = detail.images.iter().find(|i| i.rel_path == "solved.jpg").expect("solved.jpg").id;

    let done_ms = now_ms() + 60_000;
    env.library.set_title(doppelt.id, Some("Mein Nebel")).expect("Titel");
    env.library.set_notes(doppelt.id, "Erste Zeile\nZweite Zeile").expect("Notiz");
    env.library.set_main_image(doppelt.id, Some(alt_id)).expect("Hauptbild");
    env.library.set_status(&[(doppelt.id, ProjectStatus::Done)], done_ms).expect("Status");
    let version = env.library.current_image(jpg_id).expect("Dateiversion").version;
    env.library.set_solved_wcs(jpg_id, version, &sample_wcs(40, 30, 202.47, 47.2)).expect("Lösung");

    for round in 1..=2 {
        env.library.set_roots(&[]).expect("Entfernen");
        assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 1, "Runde {round}");
        assert_eq!(env.count("SELECT COUNT(*) FROM link_memory"), 1, "Runde {round}");

        env.library.set_roots(&[env.lib_root(), env.arch_root()]).expect("Wieder hinzufügen");
        let report = env.scan();
        assert!(report.reopened.is_empty(), "Runde {round}");
        assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 0, "Runde {round}");
        assert_eq!(env.count("SELECT COUNT(*) FROM link_memory"), 0, "Runde {round}");

        let after = env.library.projects().expect("Projekte danach");
        assert_eq!(after.len(), 2, "Runde {round}: Leer und Doppelt, kein Rest-Archivprojekt");
        let doppelt_after = after.iter().find(|p| p.name == "Doppelt").expect("Doppelt danach");
        assert_eq!(doppelt_after.title.as_deref(), Some("Mein Nebel"), "Runde {round}");
        assert_eq!(doppelt_after.status, ProjectStatus::Done, "Runde {round}");
        assert_eq!(doppelt_after.status_ms, Some(done_ms), "Runde {round}");
        assert!(doppelt_after.main_image_pinned, "Runde {round}");

        let d = env.library.project(doppelt_after.id).expect("Detail danach");
        assert_eq!(d.notes, "Erste Zeile\nZweite Zeile", "Runde {round}");
        let alt_after = d.images.iter().find(|i| i.rel_path == "alt.fit").expect("alt danach");
        assert_eq!(d.card.main_image.as_ref().map(|m| m.id), Some(alt_after.id), "Runde {round}");
        let arch_loc = d.locations.iter().find(|l| l.role == RootRole::Archive).expect("Archivort");
        assert_eq!(arch_loc.link_source, LinkSource::User, "Runde {round}");

        let to_solve = env.library.images_to_solve().expect("Offene Bilder");
        assert_eq!(to_solve.len(), 1, "Runde {round}");
        assert_eq!(to_solve[0].rel_path, "solved.jpg", "Runde {round}");
    }
}

/// 11. Gemerktes geht nie an ein anderes Projekt, dessen Archivordner zufällig so heißt.
#[test]
fn remembered_data_never_goes_to_another_project_with_a_folder_of_that_name() {
    let env = TestEnv::new();
    let mut m31 = vec![FitsCard::Text("OBJECT", "M 31")];
    m31.extend(wcs_cards(32, 24, 10.6847, 41.2687));
    write_fits(&env.lib_dir.join("Andromeda/Andromeda.fit"), 32, 24, 3, &m31);
    write_fits(&env.lib_dir.join("Sammlung/Orion.fit"), 32, 24, 3, &wcs_cards(32, 24, 83.82, -5.39));
    write_light(
        &env.arch_dir.join("Sammlung/lights/l1.fit"),
        "M 31",
        "IRCUT",
        20.0,
        "2026-10-08T22:00:00",
        10.6847,
        41.2687,
    );
    env.scan();
    let find = |name: &str| {
        env.library.projects().expect("Projekte").into_iter().find(|p| p.name == name).expect("Projekt").id
    };
    let andromeda = find("Andromeda");
    assert_eq!(
        env.library.project(andromeda).expect("Andromeda").locations.len(),
        2,
        "Archivordner gehört zu M 31"
    );
    env.library.set_notes(find("Sammlung"), "Nur zur Sammlung").expect("Notiz");

    env.library.set_roots(&[env.arch_root()]).expect("Bibliothek entfernen");
    env.scan();
    assert_eq!(env.library.project(andromeda).expect("Andromeda").notes, "");
    assert_eq!(
        env.count("SELECT COUNT(*) FROM project_memory"),
        1,
        "bleibt gemerkt, bis der Ordner wiederkommt"
    );

    env.library.set_roots(&[env.lib_root(), env.arch_root()]).expect("Bibliothek wieder hinzufügen");
    env.scan();
    assert_eq!(env.library.project(find("Sammlung")).expect("Sammlung").notes, "Nur zur Sammlung");
    assert_eq!(find("Andromeda"), andromeda, "Andromeda behält seine ID");
    assert_eq!(env.library.project(andromeda).expect("Andromeda").notes, "");
    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 0);
}

/// 12. Ordnet der Nutzer den Archivordner neu zu, bevor das Einlesen die gemerkte Zuordnung zurückholt, gilt die neue.
#[test]
fn a_newer_link_of_the_user_beats_the_remembered_one() {
    let env = TestEnv::new();
    for (name, ra, dec) in
        [("Andromeda", 10.6847, 41.2687), ("Nordamerika", 314.7, 44.3), ("Orion", 83.82, -5.39)]
    {
        write_fits(&env.lib_dir.join(format!("{name}/{name}.fit")), 32, 24, 3, &wcs_cards(32, 24, ra, dec));
    }
    write_light(
        &env.arch_dir.join("Nordamerika/lights/l1.fit"),
        "NGC 7000",
        "LP",
        20.0,
        "2026-09-30T22:00:00",
        314.7,
        44.3,
    );
    env.scan();
    let find = |name: &str| {
        env.library.projects().expect("Projekte").into_iter().find(|p| p.name == name).expect("Projekt").id
    };
    let archive_location = |project: i64| {
        let detail = env.library.project(project).expect("Detail");
        detail.locations.into_iter().find(|l| l.role == RootRole::Archive)
    };
    let location = archive_location(find("Nordamerika")).expect("Archivort");
    env.library.link_location(location.id, find("Andromeda")).expect("erste Zuordnung");
    env.library.set_roots(&[env.lib_root()]).expect("Archiv entfernen");
    env.library.set_roots(&[env.lib_root(), env.arch_root()]).expect("Archiv wieder hinzufügen");

    let cancel = AtomicBool::new(false);
    let stop = |p: astro_index::model::ScanProgress| {
        if p.phase == ScanPhase::Finishing {
            cancel.store(true, Ordering::Relaxed);
        }
    };
    let partial = env.library.scan(&ScanOptions::default(), &stop, &cancel).expect("Abgebrochener Scan");
    assert!(partial.cancelled);
    // Je nachdem, wo der Abbruch greift, ist die alte Zuordnung schon zurück. Der Nutzer entscheidet jetzt anders.
    let location =
        [find("Nordamerika"), find("Andromeda")].into_iter().find_map(archive_location).expect("Archivort");
    env.library.link_location(location.id, find("Orion")).expect("neue Zuordnung");

    env.scan();
    let orion = archive_location(find("Orion")).expect("bleibt bei Orion");
    assert_eq!(orion.link_source, LinkSource::User);
    assert!(archive_location(find("Andromeda")).is_none());
    assert_eq!(env.count("SELECT COUNT(*) FROM link_memory"), 0);
}

/// 13. Ein überschriebenes Bild, das sich nicht lösen ließ, kommt erst nach der nächsten Änderung wieder dran.
#[test]
fn a_given_up_image_is_tried_again_only_after_the_file_changed() {
    let env = TestEnv::new();
    let file = env.lib_dir.join("Nordamerika/bild.jpg");
    write_jpg(&file, 40, 30);
    env.scan();
    let project = env.library.projects().expect("Projekte").remove(0).id;
    let image = env.library.project(project).expect("Detail").images.remove(0).id;
    let version = env.library.current_image(image).expect("Datei").version;
    env.library.set_solved_wcs(image, version, &sample_wcs(40, 30, 314.7, 44.3)).expect("Lösung");
    let open = || env.library.images_to_solve().expect("offene Bilder").len();

    write_jpg(&file, 36, 30);
    env.scan();
    assert!(
        env.library.image_wcs(image).expect("Koordinaten").is_none(),
        "alte Koordinaten gelten nicht mehr"
    );
    assert_eq!(open(), 1);

    assert!(!env.library.give_up_solving(image, version).expect("alte Fassung"), "gilt nur der gelösten Fassung");
    assert_eq!(open(), 1);
    let version = env.library.current_image(image).expect("Datei").version;
    assert!(env.library.give_up_solving(image, version).expect("aufgeben"));
    assert_eq!(open(), 0);
    let cancel = AtomicBool::new(false);
    env.library.scan(&ScanOptions { force: true, ..ScanOptions::default() }, &|_| {}, &cancel).expect("Scan");
    assert_eq!(open(), 0, "dieselbe Fassung versucht die App nicht noch einmal");

    write_jpg(&file, 32, 30);
    env.scan();
    assert_eq!(open(), 1, "die nächste Fassung schon");
    let version = env.library.current_image(image).expect("Datei").version;
    env.library.set_solved_wcs(image, version, &sample_wcs(32, 30, 314.7, 44.3)).expect("Lösung");
    assert_eq!(open(), 0);
}

/// 14. Ein unsinniger Längengrad im Kopf kostet weder die Nacht noch ein erneutes Lesen bei jedem Scan.
#[test]
fn a_nonsense_longitude_counts_as_none() {
    let env = TestEnv::new();
    write_fits(
        &env.lib_dir.join("Orion/lights/l1.fit"),
        16,
        16,
        1,
        &[
            FitsCard::Text("OBJECT", "M 42"),
            FitsCard::Text("FILTER", "LP"),
            FitsCard::Real("EXPTIME", 20.0),
            FitsCard::Text("DATE-OBS", "2026-12-05T21:00:00"),
            FitsCard::Real("SITELAT", 50.0),
            FitsCard::Real("SITELONG", 999.0),
        ],
    );
    env.scan();
    assert_eq!(env.count("SELECT COUNT(*) FROM light WHERE night = '2026-12-05'"), 1);
    assert_eq!(env.scan().headers_read, 0);
}

/// 15. Umzug der Bibliothek: Das Projekt behält ID und Angaben, auch wenn sein Archivordner ganz anders heißt.
#[test]
fn moving_the_library_keeps_id_and_data_of_projects_with_a_linked_archive() {
    let env = TestEnv::new();
    write_jpg(&env.lib_dir.join("Andromeda/schlicht.jpg"), 40, 30);
    write_jpg(&env.lib_dir.join("Andromeda/bunt.jpg"), 40, 30);
    write_light(
        &env.lib_dir.join("Andromeda/lights/l1.fit"),
        "M 31",
        "IRCUT",
        20.0,
        "2026-10-08T22:00:00",
        10.68,
        41.27,
    );
    // Anderes Objekt und weit weg: Diesen Ordner kann nur der Nutzer zuordnen.
    write_light(
        &env.arch_dir.join("Herbstnacht/lights/a1.fit"),
        "NGC 7000",
        "LP",
        20.0,
        "2026-10-08T23:00:00",
        314.7,
        44.3,
    );
    env.scan();

    let find = |name: &str| env.library.projects().expect("Projekte").into_iter().find(|p| p.name == name);
    let id = find("Andromeda").expect("Andromeda").id;
    let archive_only = find("Herbstnacht").expect("Herbstnacht").id;
    let archive = env.library.project(archive_only).expect("Detail").locations.remove(0);
    env.library.link_location(archive.id, id).expect("Archiv zuordnen");

    let image_id = |rel_path: &str| {
        let images = env.library.project(id).expect("Detail").images;
        images.iter().find(|image| image.rel_path == rel_path).expect("Bild").id
    };
    let chosen = image_id("schlicht.jpg");
    let version = env.library.current_image(chosen).expect("Datei").version;
    env.library.set_solved_wcs(chosen, version, &sample_wcs(40, 30, 10.68, 41.27)).expect("Lösung");
    env.library.set_main_image(id, Some(chosen)).expect("Hauptbild");
    env.library.set_notes(id, "Erste Nacht mit dem Seestar").expect("Notiz");
    env.library.set_status(&[(id, ProjectStatus::Done)], now_ms() + 60_000).expect("Status");

    let impact = env.library.removal_impact(&[env.arch_root()]).expect("Auswirkung");
    assert_eq!((impact.projects, impact.notes, impact.pinned_images), (0, 0, 1));
    env.library.set_roots(&[env.arch_root()]).expect("Bibliothek entfernen");
    assert!(env.scan().merged.is_empty());
    let alone = find("Andromeda").expect("bleibt mit dem Archivordner");
    assert_eq!((alone.id, alone.main_image_pinned), (id, false));

    let moved = env._tmp.path().join("neues_laufwerk");
    fs::rename(&env.lib_dir, &moved).expect("Bibliothek umziehen");
    env.library
        .set_roots(&[RootConfig { path: moved, role: RootRole::Library }, env.arch_root()])
        .expect("neue Bibliothek");
    let report = env.scan();
    assert_eq!(report.merged.len(), 1);
    assert_eq!(report.merged[0].into, id);

    let projects = env.library.projects().expect("Projekte danach");
    assert_eq!(projects.len(), 1);
    let back = &projects[0];
    assert_eq!((back.id, back.name.as_str(), back.status), (id, "Andromeda", ProjectStatus::Done));
    assert!(back.main_image_pinned);
    assert_eq!(back.main_image.as_ref().map(|image| image.id), Some(image_id("schlicht.jpg")));
    let detail = env.library.project(id).expect("Detail danach");
    assert_eq!(detail.notes, "Erste Nacht mit dem Seestar");
    assert_eq!(detail.locations.len(), 2);
    let to_solve = env.library.images_to_solve().expect("offene Bilder");
    assert_eq!(to_solve.iter().map(|image| image.rel_path.as_str()).collect::<Vec<_>>(), ["schlicht.jpg"]);
    assert_eq!(env.count("SELECT COUNT(*) FROM project_memory"), 0);
}

/// 16. Ohne Bibliothek verschmelzen zwei Projekte desselben Objekts nicht, nur weil beide noch im Archiv liegen.
#[test]
fn projects_of_one_object_stay_apart_while_the_library_is_gone() {
    let env = TestEnv::new();
    for year in [2025, 2026] {
        let name = format!("Andromeda {year}");
        let date = format!("{year}-10-08T22:00:00");
        for (root, file) in [(&env.lib_dir, "l"), (&env.arch_dir, "a")] {
            let path = root.join(&name).join(format!("lights/{file}{year}.fit"));
            write_light(&path, "M 31", "IRCUT", 20.0, &date, 10.68, 41.27);
        }
    }
    env.scan();

    let state = || {
        let mut rows: Vec<(String, i64, String, usize)> = env
            .library
            .projects()
            .expect("Projekte")
            .into_iter()
            .map(|project| {
                let detail = env.library.project(project.id).expect("Detail");
                (project.name, project.id, detail.notes, detail.locations.len())
            })
            .collect();
        rows.sort();
        rows
    };
    for (name, id, _, _) in state() {
        env.library.set_notes(id, &format!("Notiz zu {name}")).expect("Notiz");
    }
    let before = state();
    assert_eq!(before.len(), 2);
    assert!(
        before.iter().all(|(name, _, notes, folders)| *notes == format!("Notiz zu {name}") && *folders == 2)
    );

    env.library.set_roots(&[env.arch_root()]).expect("Bibliothek entfernen");
    assert!(env.scan().merged.is_empty());
    let alone: Vec<_> = before.iter().cloned().map(|(name, id, notes, _)| (name, id, notes, 1)).collect();
    assert_eq!(state(), alone);

    env.library.set_roots(&[env.lib_root(), env.arch_root()]).expect("Bibliothek wieder da");
    assert_eq!(env.scan().merged.len(), 2);
    assert_eq!(state(), before);
}

/// 17. Helligkeitswerte gelten nur für die Fassung, aus der sie stammen.
#[test]
fn image_stats_of_an_older_version_are_refused() {
    let env = TestEnv::new();
    let file = env.lib_dir.join("Orion/bild.jpg");
    write_jpg(&file, 40, 30);
    env.scan();
    let project = env.library.projects().expect("Projekte").remove(0).id;
    let image = env.library.project(project).expect("Detail").images.remove(0).id;
    let old = env.library.current_image(image).expect("Datei").version;
    env.library.set_image_stats(image, old, false, "[1]").expect("Werte");

    write_jpg(&file, 36, 30);
    env.scan();
    assert_eq!(env.library.image_stats(image).expect("Werte"), None);
    assert!(matches!(env.library.set_image_stats(image, old, false, "[1]"), Err(IndexError::Stale(_))));
    assert_eq!(env.library.image_stats(image).expect("Werte"), None);
    let new = env.library.current_image(image).expect("Datei").version;
    env.library.set_image_stats(image, new, true, "[2]").expect("neue Werte");
    assert_eq!(env.library.image_stats(image).expect("Werte").as_deref(), Some("[2]"));
    assert!(matches!(env.library.set_image_stats(9999, new, true, "[2]"), Err(IndexError::NotFound(_))));
}

/// 18. Eine Sicherung erscheint erst unter ihrem Namen, wenn sie vollständig ist. Reste eines Abbruchs stören nicht.
#[test]
fn a_backup_replaces_the_rest_of_an_aborted_one() {
    let env = TestEnv::new();
    write_jpg(&env.lib_dir.join("Orion/bild.jpg"), 40, 30);
    env.scan();
    let target = env._tmp.path().join("sicherung.db");
    let partial = env._tmp.path().join("sicherung.db.teil");
    fs::write(&partial, b"abgebrochen").expect("Rest anlegen");
    env.library.backup_to(&target).expect("Sicherung");
    assert!(target.is_file() && !partial.exists());
    let copy = rusqlite::Connection::open(&target).expect("Sicherung öffnen");
    let images: i64 = copy.query_row("SELECT COUNT(*) FROM image", [], |r| r.get(0)).expect("Zählen");
    assert_eq!(images, 1);
}
