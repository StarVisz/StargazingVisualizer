//! Integrationstests für Datenbank, Scan und Abfragen in `astro-index`.

use astro_fits::{Rgb8, encode_jpeg};
use astro_index::model::{
    ImageRole, LightsState, LinkSource, ProjectKind, QualityScope, RootConfig, RootRole, ScanPhase,
};
use astro_index::{IndexError, Library, ScanOptions};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;
use tempfile::TempDir;

enum FitsCard<'a> {
    Logical(&'a str, bool),
    Int(&'a str, i64),
    Real(&'a str, f64),
    Text(&'a str, &'a str),
    History(&'a str),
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
        FitsCard::History(text) => format!("HISTORY {text}"),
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
}

fn snapshot_tree(root: &Path) -> BTreeMap<PathBuf, (bool, u64, SystemTime)> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, (bool, u64, SystemTime)>) {
        if !dir.exists() {
            return;
        }
        for entry in fs::read_dir(dir).expect("Ordner lesen") {
            let entry = entry.expect("Eintrag lesen");
            let path = entry.path();
            // Nicht `entry.metadata()`: NTFS trägt Ordnerzeiten dort erst verzögert nach.
            let meta = fs::metadata(&path).expect("Metadaten lesen");
            let rel = path.strip_prefix(base).expect("Relativpfad").to_path_buf();
            let modified = meta.modified().expect("Änderungszeit");
            if meta.is_dir() {
                out.insert(rel, (true, 0, modified));
                walk(base, &path, out);
            } else {
                out.insert(rel, (false, meta.len(), modified));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

#[test]
fn first_scan_indexes_and_second_scan_reads_no_headers() {
    let env = TestEnv::new();

    let mut img_cards = vec![
        FitsCard::Text("OBJECT", "NGC 2237"),
        FitsCard::Text("FILTER", "mixed"),
        FitsCard::Int("STACKCNT", 42),
        FitsCard::Real("LIVETIME", 840.0),
        FitsCard::Text("DATE-OBS", "2026-12-05T21:00:00"),
        FitsCard::Text("PROGRAM", "Siril 1.4.4"),
        FitsCard::History("Background extraction"),
    ];
    img_cards.extend(wcs_cards(32, 24, 97.97, 4.95));
    write_fits(&env.lib_dir.join("RosetteNebula/RosetteNebula.fit"), 32, 24, 3, &img_cards);
    write_light(
        &env.lib_dir.join("RosetteNebula/lights/Light_001.fit"),
        "NGC 2237",
        "LP",
        20.0,
        "2026-12-05T21:05:00",
        97.97,
        4.95,
    );
    write_light(
        &env.lib_dir.join("RosetteNebula/lights/Light_002.fit"),
        "NGC 2237",
        "LP",
        20.0,
        "2026-12-05T21:06:00",
        97.97,
        4.95,
    );
    // Ausgeschlossener Ordner darf kein Projekt werden.
    write_fits(&env.lib_dir.join("Overlays/overlay.fit"), 16, 16, 1, &[]);

    let r1 = env.scan();
    assert!(!r1.cancelled);
    assert_eq!(r1.projects, 1);
    assert_eq!(r1.images, 1);
    assert_eq!(r1.lights, 2);
    assert_eq!(r1.headers_read, 3);
    assert!(r1.issues.is_empty());

    let projects = env.library.projects().expect("Projekte laden");
    assert_eq!(projects.len(), 1);
    let card = &projects[0];
    assert_eq!(card.name, "RosetteNebula");
    assert_eq!(card.kind, ProjectKind::DeepSky);
    assert_eq!(card.object_code.as_deref(), Some("NGC 2237"));
    assert_eq!(card.image_count, 1);
    assert_eq!(card.exposure.count, 2);
    assert!((card.exposure.seconds - 40.0).abs() < 1e-6);
    assert_eq!(card.lights, LightsState::Local);
    assert!(card.main_image.is_some());

    let detail = env.library.project(card.id).expect("Projektdetail laden");
    assert_eq!(detail.images.len(), 1);
    assert_eq!(detail.images[0].rel_path, "RosetteNebula.fit");
    assert_eq!(detail.images[0].history, vec!["Background extraction"]);
    assert_eq!(detail.sessions.len(), 1);
    assert_eq!(detail.sessions[0].camera.as_deref(), Some("Seestar S30 Pro"));

    // Zweiter Scan ohne Änderungen liest keinen einzigen Dateikopf.
    let r2 = env.scan();
    assert_eq!(r2.headers_read, 0);
    assert_eq!(r2.projects, 1);
    assert_eq!(r2.images, 1);
    assert_eq!(r2.lights, 2);
}

#[test]
fn main_image_auto_pin_and_unpin() {
    let env = TestEnv::new();

    let proj_dir = env.lib_dir.join("HeartNebula");
    let mut final_cards = vec![FitsCard::Text("FILTER", "mixed")];
    final_cards.extend(wcs_cards(32, 24, 38.2, 61.4));
    write_fits(&proj_dir.join("final_HeartNebula.fit"), 32, 24, 3, &final_cards);
    write_fits(&proj_dir.join("HeartNebula_alt.fit"), 32, 24, 3, &wcs_cards(32, 24, 38.2, 61.4));
    write_fits(&proj_dir.join("HeartNebula_og.fit"), 32, 24, 3, &[]);

    env.scan();
    let projects = env.library.projects().expect("Projekte");
    let proj_id = projects[0].id;
    let detail = env.library.project(proj_id).expect("Detail");

    let final_img = detail.images.iter().find(|i| i.rel_path == "final_HeartNebula.fit").expect("final Bild");
    let alt_img = detail.images.iter().find(|i| i.rel_path == "HeartNebula_alt.fit").expect("alt Bild");

    assert_eq!(detail.card.main_image.as_ref().map(|m| m.id), Some(final_img.id));
    assert!(!detail.card.main_image_pinned);

    // Manuell festlegen und prüfen, ob es einen neuen Scan übersteht.
    env.library.set_main_image(proj_id, Some(alt_img.id)).expect("Hauptbild festlegen");
    let after_pin = env.library.project(proj_id).expect("Detail nach Pin");
    assert_eq!(after_pin.card.main_image.as_ref().map(|m| m.id), Some(alt_img.id));
    assert!(after_pin.card.main_image_pinned);

    let cancel = AtomicBool::new(false);
    env.library
        .scan(&ScanOptions { force: true, ..ScanOptions::default() }, &|_| {}, &cancel)
        .expect("Force-Scan");
    let after_scan = env.library.project(proj_id).expect("Detail nach Scan");
    assert_eq!(after_scan.card.main_image.as_ref().map(|m| m.id), Some(alt_img.id));
    assert!(after_scan.card.main_image_pinned);

    // Zurück auf Automatik stellt `final_HeartNebula.fit` sofort wieder her.
    env.library.set_main_image(proj_id, None).expect("Automatik wiederherstellen");
    let after_unpin = env.library.project(proj_id).expect("Detail nach Unpin");
    assert_eq!(after_unpin.card.main_image.as_ref().map(|m| m.id), Some(final_img.id));
    assert!(!after_unpin.card.main_image_pinned);
}

#[test]
fn duplicate_light_in_library_and_archive_counts_once() {
    let env = TestEnv::new();

    let mut img_cards = vec![FitsCard::Text("OBJECT", "M 31")];
    img_cards.extend(wcs_cards(32, 24, 10.6847, 41.2687));
    write_fits(&env.lib_dir.join("Andromeda/Andromeda.fit"), 32, 24, 3, &img_cards);

    let lib_light = env.lib_dir.join("Andromeda/lights/Light_M31_0001.fit");
    write_light(&lib_light, "M 31", "IRCUT", 20.0, "2026-10-08T22:00:00", 10.6847, 41.2687);

    let arch_light = env.arch_dir.join("M31/lights/Light_M31_0001.fit");
    fs::create_dir_all(arch_light.parent().expect("Archiv-lights")).expect("Ordner anlegen");
    fs::copy(&lib_light, &arch_light).expect("Light ins Archiv kopieren");
    let expected_size = fs::metadata(&lib_light).expect("Größe").len();

    env.scan();

    let projects = env.library.projects().expect("Projekte");
    assert_eq!(projects.len(), 1);
    let card = &projects[0];
    assert_eq!(card.exposure.count, 1);
    assert!((card.exposure.seconds - 20.0).abs() < 1e-6);
    assert_eq!(card.lights, LightsState::Both);

    let stats = env.library.statistics().expect("Statistik");
    assert_eq!(stats.exposure.count, 1);
    assert!((stats.exposure.seconds - 20.0).abs() < 1e-6);
    assert_eq!(stats.duplicate_files, 1);
    assert_eq!(stats.duplicate_bytes, expected_size);
}

#[test]
fn offline_archive_root_keeps_exposure_and_recovers() {
    let env = TestEnv::new();

    let mut img_cards = vec![FitsCard::Text("OBJECT", "M 31")];
    img_cards.extend(wcs_cards(32, 24, 10.6847, 41.2687));
    write_fits(&env.lib_dir.join("Andromeda/Andromeda.fit"), 32, 24, 3, &img_cards);
    write_light(
        &env.arch_dir.join("M31/lights/Light_M31_0001.fit"),
        "M 31",
        "IRCUT",
        20.0,
        "2026-10-08T22:00:00",
        10.6847,
        41.2687,
    );
    write_light(
        &env.arch_dir.join("M31/lights/Light_M31_0002.fit"),
        "M 31",
        "IRCUT",
        20.0,
        "2026-10-08T22:01:00",
        10.6847,
        41.2687,
    );

    let r1 = env.scan();
    assert!(r1.offline_roots.is_empty());
    let p1 = env.library.projects().expect("Projekte");
    assert_eq!(p1.len(), 1);
    assert_eq!(p1[0].lights, LightsState::Archived);
    assert!((p1[0].exposure.seconds - 40.0).abs() < 1e-6);

    // Archiv-Wurzel verschwindet durch Umbenennen.
    let hidden_arch = env._tmp.path().join("archiv_weg");
    fs::rename(&env.arch_dir, &hidden_arch).expect("Archiv umbenennen");

    let r2 = env.scan();
    assert_eq!(r2.offline_roots, vec![env.arch_dir.clone()]);
    let p2 = env.library.projects().expect("Projekte offline");
    assert_eq!(p2.len(), 1);
    assert_eq!(p2[0].lights, LightsState::Offline);
    assert_eq!(p2[0].exposure.count, 2);
    assert!((p2[0].exposure.seconds - 40.0).abs() < 1e-6);

    // Archiv-Wurzel taucht wieder auf.
    fs::rename(&hidden_arch, &env.arch_dir).expect("Archiv zurückbenennen");

    let r3 = env.scan();
    assert!(r3.offline_roots.is_empty());
    assert_eq!(r3.headers_read, 0);
    let p3 = env.library.projects().expect("Projekte wieder online");
    assert_eq!(p3[0].lights, LightsState::Archived);
    assert!((p3[0].exposure.seconds - 40.0).abs() < 1e-6);
}

#[test]
fn moving_lights_from_library_to_archive_leaves_no_missing_remnants() {
    let env = TestEnv::new();

    let mut img_cards = vec![FitsCard::Text("OBJECT", "NGC 7000")];
    img_cards.extend(wcs_cards(32, 24, 314.7, 44.3));
    write_fits(&env.lib_dir.join("NorthAmerica/NorthAmerica.fit"), 32, 24, 3, &img_cards);
    for i in 1..=3 {
        write_light(
            &env.lib_dir.join(format!("NorthAmerica/lights/Light_{i:03}.fit")),
            "NGC 7000",
            "LP",
            20.0,
            &format!("2026-09-30T22:0{i}:00"),
            314.7,
            44.3,
        );
    }

    env.scan();
    let before = env.library.projects().expect("Vor Verschieben");
    assert_eq!(before[0].lights, LightsState::Local);
    assert_eq!(before[0].exposure.count, 3);

    // lights-Ordner von Bibliothek ins Archiv verschieben.
    let arch_project = env.arch_dir.join("NorthAmerica");
    fs::create_dir_all(&arch_project).expect("Archivprojekt anlegen");
    fs::rename(env.lib_dir.join("NorthAmerica/lights"), arch_project.join("lights"))
        .expect("lights verschieben");

    env.scan();
    let after = env.library.projects().expect("Nach Verschieben");
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].lights, LightsState::Archived);
    assert_eq!(after[0].exposure.count, 3);
    assert!((after[0].exposure.seconds - 60.0).abs() < 1e-6);

    let stats = env.library.statistics().expect("Statistik");
    assert_eq!(stats.duplicate_files, 0);

    // Prüfen, dass keine `missing`-Einträge in `light_set` übrig sind.
    let conn = rusqlite::Connection::open(&env.db_path).expect("SQLite öffnen");
    let missing_sets: i64 = conn
        .query_row("SELECT COUNT(*) FROM light_set WHERE state = 'missing'", [], |r| r.get(0))
        .expect("missing zählen");
    assert_eq!(missing_sets, 0);
}

#[test]
fn renamed_project_folder_preserves_id_main_image_and_notes() {
    let env = TestEnv::new();

    let old_dir = env.lib_dir.join("NGC2237");
    write_fits(&old_dir.join("final_rosette.fit"), 32, 24, 3, &wcs_cards(32, 24, 97.97, 4.95));
    write_fits(&old_dir.join("variant_a.fit"), 32, 24, 3, &wcs_cards(32, 24, 97.97, 4.95));
    for i in 1..=4 {
        write_light(
            &old_dir.join(format!("lights/Light_{i:03}.fit")),
            "NGC 2237",
            "LP",
            20.0,
            &format!("2026-12-05T21:0{i}:00"),
            97.97,
            4.95,
        );
    }

    env.scan();
    let projects = env.library.projects().expect("Projekte");
    let project_id = projects[0].id;
    let detail = env.library.project(project_id).expect("Detail");
    let pinned_img_id = detail.images.iter().find(|i| i.rel_path == "variant_a.fit").expect("variant_a").id;

    env.library.set_main_image(project_id, Some(pinned_img_id)).expect("Hauptbild festlegen");
    env.library.set_notes(project_id, "Wichtige Bearbeitungsnotiz").expect("Notiz speichern");
    env.library.set_title(project_id, Some("  Mein Rosettennebel ")).expect("Anzeigename speichern");

    // Projektordner umbenennen.
    fs::rename(&old_dir, env.lib_dir.join("Rosettennebel")).expect("Ordner umbenennen");

    let report = env.scan();
    assert_eq!(report.headers_read, 0);
    let after = env.library.projects().expect("Projekte nach Umbenennung");
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].id, project_id);
    assert_eq!(after[0].name, "Rosettennebel");
    assert_eq!(after[0].title.as_deref(), Some("Mein Rosettennebel"));
    assert_eq!(after[0].main_image.as_ref().map(|m| m.id), Some(pinned_img_id));
    assert!(after[0].main_image_pinned);

    let after_detail = env.library.project(project_id).expect("Detail nach Umbenennung");
    assert_eq!(after_detail.notes, "Wichtige Bearbeitungsnotiz");
    assert_eq!(after_detail.card.title.as_deref(), Some("Mein Rosettennebel"));
    env.library.set_title(project_id, Some(" ")).expect("Anzeigename zurücksetzen");
    assert_eq!(env.library.projects().expect("Projekte")[0].title, None);
    assert_eq!(
        env.library.image_path(pinned_img_id).expect("Bildpfad"),
        env.lib_dir.join("Rosettennebel").join("variant_a.fit")
    );
}

#[test]
fn single_deleted_light_disappears_while_deleted_lights_folder_becomes_missing() {
    let env = TestEnv::new();

    let lights_dir = env.lib_dir.join("Orion/lights");
    for i in 1..=3 {
        write_light(
            &lights_dir.join(format!("Light_{i:03}.fit")),
            "M 42",
            "IRCUT",
            10.0,
            &format!("2026-12-01T22:0{i}:00"),
            83.82,
            -5.39,
        );
    }

    env.scan();
    let p1 = env.library.projects().expect("Scan 1");
    assert_eq!(p1[0].exposure.count, 3);
    assert!((p1[0].exposure.seconds - 30.0).abs() < 1e-6);
    assert_eq!(p1[0].lights, LightsState::Local);

    // Einzelne Aufnahme aussortiert -> verschwindet aus dem Index.
    fs::remove_file(lights_dir.join("Light_003.fit")).expect("Datei löschen");
    env.scan();
    let p2 = env.library.projects().expect("Scan 2");
    assert_eq!(p2[0].exposure.count, 2);
    assert!((p2[0].exposure.seconds - 20.0).abs() < 1e-6);
    assert_eq!(p2[0].lights, LightsState::Local);

    // Ganzer lights-Ordner verschwunden -> Zustand `missing`, Belichtung bleibt erhalten.
    fs::remove_dir_all(&lights_dir).expect("lights-Ordner löschen");
    env.scan();
    let p3 = env.library.projects().expect("Scan 3");
    assert_eq!(p3[0].exposure.count, 2);
    assert!((p3[0].exposure.seconds - 20.0).abs() < 1e-6);
    assert_eq!(p3[0].lights, LightsState::Missing);
}

#[test]
fn corrupt_fits_file_is_reported_and_scan_continues() {
    let env = TestEnv::new();

    let proj_dir = env.lib_dir.join("Hercules");
    write_fits(&proj_dir.join("M13.fit"), 32, 24, 3, &wcs_cards(32, 24, 250.42, 36.46));
    fs::write(proj_dir.join("kaputt.fit"), b"Das ist keine FITS-Datei, sondern nur Text.")
        .expect("kaputte Datei schreiben");
    write_light(&proj_dir.join("lights/ok.fit"), "M 13", "IRCUT", 10.0, "2026-07-10T23:00:00", 250.42, 36.46);
    fs::write(proj_dir.join("lights/kaputt_light.fit"), b"kaputtes Einzelbild")
        .expect("kaputtes Light schreiben");

    let report = env.scan();
    assert!(!report.cancelled);
    assert_eq!(report.issues.len(), 2);

    let projects = env.library.projects().expect("Projekte");
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].exposure.count, 1);

    let detail = env.library.project(projects[0].id).expect("Detail");
    let broken = detail.images.iter().find(|i| i.rel_path == "kaputt.fit").expect("kaputt.fit");
    assert!(broken.error.is_some());
    let good = detail.images.iter().find(|i| i.rel_path == "M13.fit").expect("M13.fit");
    assert!(good.error.is_none());
}

#[test]
fn raster_inherits_sibling_wcs_only_on_exact_dimensions_and_never_overwrites_solved() {
    let env = TestEnv::new();

    let proj_dir = env.lib_dir.join("Pleiades");
    write_fits(&proj_dir.join("M45_final.fit"), 32, 24, 3, &wcs_cards(32, 24, 56.75, 24.12));
    write_jpg(&proj_dir.join("M45_final.jpg"), 32, 24);
    write_jpg(&proj_dir.join("M45_klein.jpg"), 16, 12);

    env.scan();
    let projects = env.library.projects().expect("Projekte");
    let detail = env.library.project(projects[0].id).expect("Detail");

    let same_jpg = detail.images.iter().find(|i| i.rel_path == "M45_final.jpg").expect("gleiche Maße");
    assert!(same_jpg.wcs.is_some());
    assert_eq!(same_jpg.wcs_source.as_deref(), Some("sibling"));

    let diff_jpg = detail.images.iter().find(|i| i.rel_path == "M45_klein.jpg").expect("andere Maße");
    assert!(diff_jpg.wcs.is_none());
    assert!(diff_jpg.wcs_source.is_none());

    // Eine gespeicherte `solved`-Lösung darf durch erneutes Scannen nicht überschrieben werden.
    let fits_wcs_json = serde_json::to_string(same_jpg.wcs.as_ref().expect("WCS")).expect("JSON");
    {
        let conn = rusqlite::Connection::open(&env.db_path).expect("SQLite öffnen");
        conn.execute(
            "UPDATE image SET wcs = ?1, wcs_source = 'solved' WHERE id = ?2",
            rusqlite::params![fits_wcs_json, diff_jpg.id],
        )
        .expect("solved setzen");
    }

    let cancel = AtomicBool::new(false);
    env.library
        .scan(&ScanOptions { force: true, ..ScanOptions::default() }, &|_| {}, &cancel)
        .expect("Force-Scan");
    let detail2 = env.library.project(projects[0].id).expect("Detail nach Force-Scan");
    let solved_jpg = detail2.images.iter().find(|i| i.id == diff_jpg.id).expect("solved JPG");
    assert_eq!(solved_jpg.wcs_source.as_deref(), Some("solved"));
    assert!(solved_jpg.wcs.is_some());
}

#[test]
fn solved_wcs_is_stored_survives_rescans_and_sets_the_project_center() {
    let env = TestEnv::new();
    write_jpg(&env.lib_dir.join("Nordamerika").join("Nordamerika_final.jpg"), 40, 30);
    env.scan();
    let project = env.library.projects().expect("Projekte").remove(0);
    assert!(project.center.is_none());
    let image = env.library.project(project.id).expect("Detail").images.remove(0);
    assert!(image.wcs.is_none());

    let wcs = astro_sky::Wcs {
        width: 40,
        height: 30,
        crval: [314.7, 44.3],
        crpix: [20.5, 15.5],
        cd: [[-0.0005, 0.0], [0.0, 0.0005]],
        sip: None,
        top_down: false,
    };
    let version = env.library.current_image(image.id).expect("Datei").version;
    let older = astro_index::FileVersion { modified_ms: version.modified_ms - 1, ..version };
    assert!(matches!(env.library.set_solved_wcs(image.id, older, &wcs), Err(IndexError::Stale(_))));
    env.library.set_solved_wcs(image.id, version, &wcs).expect("Lösung speichern");
    assert_eq!(env.library.image_wcs(image.id).expect("Lösung lesen"), Some(wcs.clone()));

    let cancel = AtomicBool::new(false);
    env.library.scan(&ScanOptions { force: true, ..ScanOptions::default() }, &|_| {}, &cancel).expect("Scan");
    let again = env.library.project(project.id).expect("Detail").images.remove(0);
    assert_eq!(again.wcs_source.as_deref(), Some("solved"));
    let center = env.library.projects().expect("Projekte").remove(0).center.expect("Mittelpunkt");
    assert!((center.0 - 314.7).abs() < 1e-6 && (center.1 - 44.3).abs() < 1e-6, "{center:?}");

    assert!(matches!(env.library.set_solved_wcs(999_999, version, &wcs), Err(IndexError::NotFound(_))));
    assert!(env.library.images_to_solve().expect("Offene Bilder").is_empty());
}

#[test]
fn index_of_version_one_is_migrated_with_a_copy_and_keeps_its_data() {
    let tmp = TempDir::new().expect("TempDir");
    let db_path = tmp.path().join("index.db");
    {
        let conn = rusqlite::Connection::open(&db_path).expect("SQLite öffnen");
        conn.execute_batch(include_str!("../src/schema.sql")).expect("Stand 1 anlegen");
        conn.pragma_update(None, "user_version", 1).expect("Stand setzen");
        conn.execute("INSERT INTO root (path, role) VALUES ('X:\\Astro', 'library')", []).expect("Ordner");
    }

    let library = Library::open(&db_path).expect("Öffnen mit Migration");
    assert_eq!(library.roots().expect("Ordner").len(), 1, "Daten müssen erhalten bleiben");
    assert!(tmp.path().join("index-vor-stand-2.db").is_file(), "Kopie vor der Migration fehlt");
    assert!(tmp.path().join("index-vor-stand-3.db").is_file(), "Kopie vor Stand 3 fehlt");
    assert!(tmp.path().join("index-vor-stand-4.db").is_file(), "Kopie vor Stand 4 fehlt");
    assert!(tmp.path().join("index-vor-stand-5.db").is_file(), "Kopie vor Stand 5 fehlt");
    assert!(tmp.path().join("index-vor-stand-6.db").is_file(), "Kopie vor Stand 6 fehlt");
    assert!(tmp.path().join("index-vor-stand-7.db").is_file(), "Kopie vor Stand 7 fehlt");
    {
        let conn = rusqlite::Connection::open(&db_path).expect("SQLite öffnen");
        let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0)).expect("Stand");
        assert_eq!(version, 10);
        let measured: i64 =
            conn.query_row("SELECT COUNT(*) FROM light_quality", [], |row| row.get(0)).expect("Tabelle aus Stand 5");
        assert_eq!(measured, 0);
        let jobs: i64 = conn.query_row("SELECT COUNT(*) FROM job", [], |row| row.get(0)).expect("Tabelle job");
        assert_eq!(jobs, 0);
        let dst: i64 = conn
            .query_row("SELECT COUNT(dst_changed) FROM job_file", [], |row| row.get(0))
            .expect("Spalte dst_changed aus Stand 4");
        assert_eq!(dst, 0);
    }

    assert_eq!(library.wiki_cached("Pelikannebel").expect("Lesen"), None);
    let entry = astro_index::WikiEntry {
        title: "Pelikannebel".into(),
        extract: "Der Pelikannebel ist ein Emissionsnebel.".into(),
        url: "https://de.wikipedia.org/wiki/Pelikannebel".into(),
    };
    library.wiki_store("Pelikannebel", Some(&entry), 1).expect("Merken");
    library.wiki_store("IC 9999", None, 1).expect("Merken");
    assert_eq!(library.wiki_cached("pelikannebel").expect("Lesen"), Some(Some(entry)));
    assert_eq!(library.wiki_cached("IC 9999").expect("Lesen"), Some(None));
    drop(library);

    // Zweites Öffnen: nichts mehr zu tun, keine weitere Kopie nötig.
    Library::open(&db_path).expect("Erneut öffnen");
    let fresh = tmp.path().join("neu").join("index.db");
    Library::open(&fresh).expect("Neuer Index");
    assert!(!tmp.path().join("neu").join("index-vor-stand-2.db").exists(), "Neuer Index braucht keine Kopie");
}

/// Stand 6 baut `job` und `job_file` neu auf. Kein Auftrag, keine seiner Dateien und keine Verknüpfung darf dabei
/// verloren gehen, und was vorher im Index stand, gilt danach als Bestand.
#[test]
fn migration_to_version_six_keeps_jobs_and_marks_known_lights_as_stock() {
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
        ] {
            conn.execute_batch(sql).expect("Stand 5 anlegen");
        }
        conn.execute_batch(
            "INSERT INTO root (id, path, role) VALUES (1, 'X:\\Astro', 'library');
             INSERT INTO project (id, name, kind) VALUES (7, 'Sichelnebel', 'deepsky');
             INSERT INTO location (id, project_id, root_id, folder, link_source) VALUES (3, 7, 1, 'Sichelnebel', 'library');
             INSERT INTO light_set (id, location_id, rel_path) VALUES (4, 3, 'lights');
             INSERT INTO light (light_set_id, file_name, size_bytes, modified_ms) VALUES (4, 'Light_1.fit', 10, 1);
             INSERT INTO job (id, kind, project_id, title, source_volume, source_dir, target_volume, target_dir,
                              write_manifest, state, message, created_ms, updated_ms, finished_ms)
                 VALUES (5, 'move', 7, 'Archivieren', 'v1', 'a', 'v2', 'b', 1, 'done', 'Fertig', 11, 12, 13);
             INSERT INTO job_file (job_id, seq, rel_path, size_bytes, src_modified, src_changed, src_file_id, hash,
                                   dst_file_id, state, dst_size, dst_modified, dst_changed)
                 VALUES (5, 0, 'Light_1.fit', 10, 21, 22, 'ab', 'cd', 'ef', 'deleted', 10, 31, 32);
             INSERT INTO job_dir (job_id, rel_dir) VALUES (5, 'b');
             PRAGMA user_version = 5;",
        )
        .expect("Auftrag aus Stand 5");
    }

    let library = Library::open(&db_path).expect("Öffnen mit Migration");
    drop(library);
    let conn = rusqlite::Connection::open(&db_path).expect("SQLite öffnen");
    conn.pragma_update(None, "foreign_keys", "ON").expect("Fremdschlüssel");
    let job: (String, i64, String, Option<i64>) = conn
        .query_row("SELECT title, project_id, state, undo_of FROM job WHERE id = 5", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .expect("Auftrag ist noch da");
    assert_eq!(job, ("Archivieren".into(), 7, "done".into(), None));
    let file: (String, String, i64, i64) = conn
        .query_row("SELECT rel_path, hash, src_changed, dst_changed FROM job_file WHERE job_id = 5", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .expect("Datei ist noch da");
    assert_eq!(file, ("Light_1.fit".into(), "cd".into(), 22, 32));
    let count = |sql: &str| conn.query_row(sql, [], |row| row.get::<_, i64>(0)).expect("Zählen");
    assert_eq!(count("SELECT COUNT(*) FROM job_dir WHERE job_id = 5"), 1);
    assert_eq!(count("SELECT first_ms FROM light_seen WHERE file_name = 'light_1.FIT' AND size_bytes = 10"), 0);
    assert_eq!(count("SELECT COUNT(*) FROM project WHERE status = 'open' AND status_ms IS NULL"), 1);
    assert_eq!(count("SELECT scanned_ms FROM root WHERE id = 1"), 0, "eingelesene Ordner gelten nicht als neu");

    // Die Verweise zeigen auf die neuen Tabellen: Löschen räumt Dateien und Ordner des Auftrags mit auf.
    conn.execute("DELETE FROM job WHERE id = 5", []).expect("Löschen");
    assert_eq!(count("SELECT COUNT(*) FROM job_file"), 0);
    assert_eq!(count("SELECT COUNT(*) FROM job_dir"), 0);
}

#[test]
fn sequence_of_forty_numbered_fits_collapses_to_one_sequence_row() {
    let env = TestEnv::new();

    let proj_dir = env.lib_dir.join("Sonne");
    for i in 1..=40 {
        write_fits(&proj_dir.join(format!("Sonne_{i:05}.fit")), 16, 16, 1, &[]);
    }

    let report = env.scan();
    assert_eq!(report.images, 1);
    assert_eq!(report.headers_read, 1);

    let projects = env.library.projects().expect("Projekte");
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].kind, ProjectKind::SolarSystem);

    let detail = env.library.project(projects[0].id).expect("Detail");
    assert_eq!(detail.images.len(), 1);
    assert_eq!(detail.images[0].role, ImageRole::Sequence);
    assert_eq!(detail.images[0].rel_path, "Sonne_00021.fit");
}

#[test]
fn evening_and_early_morning_utc_lights_belong_to_same_night() {
    let env = TestEnv::new();

    let lights_dir = env.lib_dir.join("Whirlpool/lights");
    write_light(
        &lights_dir.join("Light_01.fit"),
        "M 51",
        "IRCUT",
        20.0,
        "2026-12-05T20:00:00",
        202.47,
        47.20,
    );
    write_light(
        &lights_dir.join("Light_02.fit"),
        "M 51",
        "IRCUT",
        20.0,
        "2026-12-06T03:00:00",
        202.47,
        47.20,
    );

    env.scan();
    let projects = env.library.projects().expect("Projekte");
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].nights, 1);
    assert_eq!(projects[0].first_night.as_deref(), Some("2026-12-05"));
    assert_eq!(projects[0].last_night.as_deref(), Some("2026-12-05"));

    let detail = env.library.project(projects[0].id).expect("Detail");
    assert_eq!(detail.sessions.len(), 1);
    assert_eq!(detail.sessions[0].night, "2026-12-05");
    assert_eq!(detail.sessions[0].count, 2);
}

#[test]
fn cancelled_scan_leaves_valid_database_and_next_scan_completes_it() {
    let env = TestEnv::new();

    write_fits(&env.lib_dir.join("M81/M81.fit"), 32, 24, 3, &wcs_cards(32, 24, 148.89, 69.07));
    for i in 1..=5 {
        write_light(
            &env.lib_dir.join(format!("M81/lights/Light_{i:03}.fit")),
            "M 81",
            "IRCUT",
            20.0,
            &format!("2026-11-10T22:0{i}:00"),
            148.89,
            69.07,
        );
    }

    let cancel = AtomicBool::new(false);
    let r1 = env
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
    assert!(r1.cancelled);
    assert_eq!(r1.lights, 0);

    // Datenbank bleibt konsistent und abfragbar.
    let mid_projects = env.library.projects().expect("Projekte nach Abbruch");
    assert_eq!(mid_projects.len(), 1);
    assert_eq!(mid_projects[0].image_count, 1);
    let _ = env.library.statistics().expect("Statistik nach Abbruch");

    // Zweiter Scan vervollständigt den Index.
    let r2 = env.scan();
    assert!(!r2.cancelled);
    assert_eq!(r2.projects, 1);
    assert_eq!(r2.images, 1);
    assert_eq!(r2.lights, 5);
    let done_projects = env.library.projects().expect("Projekte fertig");
    assert_eq!(done_projects[0].exposure.count, 5);
    assert!((done_projects[0].exposure.seconds - 100.0).abs() < 1e-6);
}

#[test]
fn scan_never_modifies_files_sizes_or_timestamps() {
    let env = TestEnv::new();

    write_fits(&env.lib_dir.join("M31/M31.fit"), 32, 24, 3, &wcs_cards(32, 24, 10.68, 41.27));
    write_jpg(&env.lib_dir.join("M31/M31.jpg"), 32, 24);
    write_light(
        &env.lib_dir.join("M31/lights/l1.fit"),
        "M 31",
        "IRCUT",
        20.0,
        "2026-10-08T22:00:00",
        10.68,
        41.27,
    );
    fs::write(env.lib_dir.join("M31/kaputt.fit"), b"kein FITS").expect("kaputt schreiben");
    write_light(
        &env.arch_dir.join("M31/lights/l2.fit"),
        "M 31",
        "LP",
        20.0,
        "2026-10-09T22:00:00",
        10.68,
        41.27,
    );

    let lib_before = snapshot_tree(&env.lib_dir);
    let arch_before = snapshot_tree(&env.arch_dir);

    env.scan();
    assert_eq!(lib_before, snapshot_tree(&env.lib_dir));
    assert_eq!(arch_before, snapshot_tree(&env.arch_dir));

    env.scan();
    assert_eq!(lib_before, snapshot_tree(&env.lib_dir));
    assert_eq!(arch_before, snapshot_tree(&env.arch_dir));
}

#[test]
fn database_validation_backup_settings_statistics_and_link_location() {
    let env = TestEnv::new();

    // Ungültige Wurzeln ablehnen: leer, relativ, ineinander liegend.
    assert!(matches!(
        env.library.set_roots(&[RootConfig { path: PathBuf::new(), role: RootRole::Library }]),
        Err(IndexError::Invalid(_))
    ));
    assert!(matches!(
        env.library
            .set_roots(&[RootConfig { path: PathBuf::from("relativ/ordner"), role: RootRole::Library }]),
        Err(IndexError::Invalid(_))
    ));
    assert!(matches!(
        env.library.set_roots(&[
            RootConfig { path: env.lib_dir.clone(), role: RootRole::Library },
            RootConfig { path: env.lib_dir.join("Unterordner"), role: RootRole::Archive },
        ]),
        Err(IndexError::Invalid(_))
    ));

    // Einstellungen speichern und lesen.
    assert_eq!(env.library.setting("sprache").expect("lesen"), None);
    env.library.set_setting("sprache", "de").expect("schreiben");
    assert_eq!(env.library.setting("sprache").expect("lesen"), Some("de".into()));

    // Lückenlose Monate und Kameranamen ohne Seriennummer testen.
    write_fits(
        &env.lib_dir.join("M31/lights/a.fit"),
        16,
        16,
        1,
        &[
            FitsCard::Text("OBJECT", "M 31"),
            FitsCard::Text("FILTER", "LP"),
            FitsCard::Real("EXPTIME", 20.0),
            FitsCard::Text("DATE-OBS", "2026-08-10T22:00:00"),
            FitsCard::Text("TELESCOP", "DWARFII_98765432"),
            FitsCard::Real("SITELAT", 50.0),
            FitsCard::Real("SITELONG", 10.0),
        ],
    );
    write_fits(
        &env.lib_dir.join("M31/lights/b.fit"),
        16,
        16,
        1,
        &[
            FitsCard::Text("OBJECT", "M 31"),
            FitsCard::Text("FILTER", "LP"),
            FitsCard::Real("EXPTIME", 20.0),
            FitsCard::Text("DATE-OBS", "2026-10-10T22:00:00"),
            FitsCard::Text("TELESCOP", "DWARFII_98765432"),
            FitsCard::Real("SITELAT", 50.0),
            FitsCard::Real("SITELONG", 10.0),
        ],
    );
    // Unbekannter Archivordner entsteht zunächst als eigenes Projekt und wird per `link_location` zugeordnet.
    write_light(
        &env.arch_dir.join("UnbekanntesArchiv/lights/c.fit"),
        "XYZ 999",
        "IRCUT",
        15.0,
        "2026-10-11T22:00:00",
        120.0,
        20.0,
    );

    env.scan();
    let stats = env.library.statistics().expect("Statistik");
    let month_labels: Vec<&str> = stats.months.iter().map(|m| m.period.as_str()).collect();
    assert_eq!(month_labels, vec!["2026-08", "2026-09", "2026-10"]);
    assert_eq!(stats.months[1].exposure.count, 0);
    assert!(stats.cameras.iter().any(|c| c.filter == "DWARFII"));
    assert!(!stats.cameras.iter().any(|c| c.filter.contains("98765432")));

    let projects = env.library.projects().expect("Projekte");
    assert_eq!(projects.len(), 2);
    let m31 = projects.iter().find(|p| p.name == "M31").expect("M31");
    let unb = projects.iter().find(|p| p.name == "UnbekanntesArchiv").expect("Archivprojekt");
    let unb_detail = env.library.project(unb.id).expect("Archivdetail");
    let arch_loc_id = unb_detail.locations[0].id;

    env.library.link_location(arch_loc_id, m31.id).expect("Archiv zuordnen");
    // Das leere automatische Archivprojekt verschwindet; der Scan ändert `link_source = 'user'` nicht mehr.
    assert_eq!(env.library.projects().expect("Projekte nach Link").len(), 1);
    env.scan();
    let m31_detail = env.library.project(m31.id).expect("M31 Detail");
    let linked = m31_detail.locations.iter().find(|l| l.id == arch_loc_id).expect("Archivort");
    assert_eq!(linked.link_source, LinkSource::User);

    // Sicherungskopie erstellen und lesbar öffnen.
    let backup = env._tmp.path().join("backup/copy.sqlite");
    env.library.backup_to(&backup).expect("Backup erstellen");
    let reopened = Library::open(&backup).expect("Backup öffnen");
    assert_eq!(reopened.projects().expect("Projekte aus Backup").len(), 1);

    // Höhere Schemaversion wird mit `NewerSchema` abgelehnt.
    let newer_path = env._tmp.path().join("newer.sqlite");
    {
        let conn = rusqlite::Connection::open(&newer_path).expect("Neuere DB anlegen");
        conn.pragma_update(None, "user_version", 99).expect("user_version setzen");
    }
    assert!(matches!(Library::open(&newer_path), Err(IndexError::NewerSchema { found: 99, known: 10 })));

    // Speicherübersicht läuft fehlerfrei.
    let storage = env.library.storage().expect("Speicherübersicht");
    assert_eq!(storage.projects.len(), 1);
    #[cfg(windows)]
    assert!(!storage.volumes.is_empty());

    // Wurzel entfernen löscht verwaiste Projekte.
    env.library.set_roots(&[]).expect("Wurzeln leeren");
    assert!(env.library.projects().expect("Leer").is_empty());
}

#[test]
fn archive_images_are_indexed_with_archive_location_and_stay_read_only() {
    let env = TestEnv::new();

    let mut lib_cards = vec![FitsCard::Text("OBJECT", "M 31"), FitsCard::Text("FILTER", "mixed")];
    lib_cards.extend(wcs_cards(32, 24, 10.6847, 41.2687));
    write_fits(&env.lib_dir.join("Andromeda/Andromeda_final.fit"), 32, 24, 3, &lib_cards);

    let mut arch_cards = vec![FitsCard::Text("OBJECT", "M 31")];
    arch_cards.extend(wcs_cards(32, 24, 10.6847, 41.2687));
    write_fits(&env.arch_dir.join("Andromeda/result.fit"), 32, 24, 3, &arch_cards);
    write_light(
        &env.arch_dir.join("Andromeda/lights/Light_001.fit"),
        "M 31",
        "IRCUT",
        20.0,
        "2026-10-08T22:00:00",
        10.6847,
        41.2687,
    );
    write_jpg(&env.arch_dir.join("Andromeda/old/Andromeda_2025.jpg"), 32, 24);

    let lib_before = snapshot_tree(&env.lib_dir);
    let arch_before = snapshot_tree(&env.arch_dir);

    let events = std::sync::Mutex::new(Vec::<(ScanPhase, u64, u64)>::new());
    let cancel = AtomicBool::new(false);
    let r1 = env
        .library
        .scan(
            &ScanOptions::default(),
            &|p| {
                events.lock().expect("Fortschritt sperren").push((p.phase, p.done, p.total));
            },
            &cancel,
        )
        .expect("Erster Scan");

    assert!(!r1.cancelled);
    assert!(r1.issues.is_empty());
    assert_eq!(r1.projects, 1);
    assert_eq!(r1.images, 3);
    assert_eq!(r1.lights, 1);
    assert_eq!(r1.headers_read, 4);

    let recorded = events.into_inner().expect("Fortschritt lesen");
    assert!(recorded.iter().all(|&(_, done, total)| done <= total), "done > total: {recorded:?}");
    let last_images = recorded.iter().rfind(|&&(phase, _, _)| phase == ScanPhase::Images).copied();
    let last_lights = recorded.iter().rfind(|&&(phase, _, _)| phase == ScanPhase::Lights).copied();
    assert_eq!(last_images, Some((ScanPhase::Images, 1, 1)));
    assert_eq!(last_lights, Some((ScanPhase::Lights, 3, 3)));

    assert_eq!(lib_before, snapshot_tree(&env.lib_dir));
    assert_eq!(arch_before, snapshot_tree(&env.arch_dir));

    let projects = env.library.projects().expect("Projekte laden");
    assert_eq!(projects.len(), 1);
    let card = &projects[0];
    assert_eq!(card.name, "Andromeda");
    assert_eq!(card.image_count, 3);
    assert_eq!(card.exposure.count, 1);
    assert!((card.exposure.seconds - 20.0).abs() < 1e-6);
    assert_eq!(card.lights, LightsState::Archived);

    let detail = env.library.project(card.id).expect("Projektdetail laden");
    assert_eq!(detail.images.len(), 3);
    let lib_img =
        detail.images.iter().find(|i| i.rel_path == "Andromeda_final.fit").expect("Bibliotheksbild");
    let res_img = detail.images.iter().find(|i| i.rel_path == "result.fit").expect("Archiv-result.fit");
    let old_jpg = detail
        .images
        .iter()
        .find(|i| i.rel_path == "old/Andromeda_2025.jpg")
        .expect("Archiv-old/Andromeda_2025.jpg");
    assert_eq!(lib_img.role, ImageRole::Final);
    assert_eq!(res_img.role, ImageRole::Intermediate);
    assert_eq!(old_jpg.role, ImageRole::Final);
    assert!(!detail.images.iter().any(|i| i.rel_path.contains("Light_001")));
    assert_eq!(detail.card.main_image.as_ref().map(|m| m.id), Some(lib_img.id));

    assert_eq!(
        env.library.image_path(lib_img.id).expect("Pfad Bibliotheksbild"),
        env.lib_dir.join("Andromeda").join("Andromeda_final.fit")
    );
    assert_eq!(
        env.library.image_path(res_img.id).expect("Pfad result.fit"),
        env.arch_dir.join("Andromeda").join("result.fit")
    );
    assert_eq!(
        env.library.image_path(old_jpg.id).expect("Pfad old JPG"),
        env.arch_dir.join("Andromeda").join("old").join("Andromeda_2025.jpg")
    );

    let arch_loc = detail.locations.iter().find(|l| l.role == RootRole::Archive).expect("Archivort");
    {
        let conn = rusqlite::Connection::open(&env.db_path).expect("SQLite öffnen");
        for img in [res_img, old_jpg] {
            let loc_id: i64 = conn
                .query_row("SELECT location_id FROM image WHERE id = ?1", [img.id], |r| r.get(0))
                .expect("location_id lesen");
            assert_eq!(loc_id, arch_loc.id);
        }
    }

    // Zweiter Scan ohne Änderungen liest keinen einzigen Dateikopf und ändert keine Dateien.
    let r2 = env.scan();
    assert_eq!(r2.headers_read, 0);
    assert_eq!(r2.images, 3);
    assert_eq!(r2.lights, 1);
    assert_eq!(lib_before, snapshot_tree(&env.lib_dir));
    assert_eq!(arch_before, snapshot_tree(&env.arch_dir));
}

#[test]
fn archive_main_image_used_only_when_library_has_none_and_pin_survives() {
    let env = TestEnv::new();

    // Projekt nur im Archiv (kein Bibliotheksordner).
    let mut dwarf_cards = vec![FitsCard::Text("OBJECT", "M 31")];
    dwarf_cards.extend(wcs_cards(32, 24, 10.6847, 41.2687));
    write_fits(&env.arch_dir.join("DwarfM31/DwarfM31_2024.fit"), 32, 24, 3, &dwarf_cards);
    write_fits(&env.arch_dir.join("DwarfM31/result.fit"), 32, 24, 3, &[]);

    // Bibliotheksordner ohne Bilder, Archivordner mit `final_`-Bild.
    write_light(
        &env.lib_dir.join("Lagoon/lights/Light_001.fit"),
        "M 8",
        "LP",
        20.0,
        "2026-07-10T22:00:00",
        270.9,
        -24.38,
    );
    let mut lagoon_arch_cards = vec![FitsCard::Text("OBJECT", "M 8"), FitsCard::Text("FILTER", "mixed")];
    lagoon_arch_cards.extend(wcs_cards(32, 24, 270.9, -24.38));
    write_fits(&env.arch_dir.join("Lagoon/final_Lagoon.fit"), 32, 24, 3, &lagoon_arch_cards);

    let r1 = env.scan();
    assert!(!r1.cancelled);
    assert_eq!(r1.projects, 2);
    assert_eq!(r1.images, 3);

    let projects = env.library.projects().expect("Projekte laden");
    let dwarf = projects.iter().find(|p| p.name == "DwarfM31").expect("DwarfM31");
    assert_eq!(dwarf.kind, ProjectKind::DeepSky);
    assert_eq!(dwarf.image_count, 2);
    let dwarf_detail = env.library.project(dwarf.id).expect("DwarfM31 Detail");
    let dwarf_final =
        dwarf_detail.images.iter().find(|i| i.rel_path == "DwarfM31_2024.fit").expect("DwarfM31_2024.fit");
    assert_eq!(dwarf_detail.card.main_image.as_ref().map(|m| m.id), Some(dwarf_final.id));

    let lagoon = projects.iter().find(|p| p.name == "Lagoon").expect("Lagoon");
    assert_eq!(lagoon.image_count, 1);
    let lagoon_detail = env.library.project(lagoon.id).expect("Lagoon Detail");
    let arch_final =
        lagoon_detail.images.iter().find(|i| i.rel_path == "final_Lagoon.fit").expect("final_Lagoon.fit");
    assert_eq!(lagoon_detail.card.main_image.as_ref().map(|m| m.id), Some(arch_final.id));

    // Sobald die Bibliothek ein eigenes passendes Bild bekommt, hat es Vorrang vor `final_` im Archiv.
    write_fits(&env.lib_dir.join("Lagoon/Lagoon.fit"), 32, 24, 3, &wcs_cards(32, 24, 270.9, -24.38));
    env.scan();
    let lagoon_after = env.library.project(lagoon.id).expect("Lagoon nach Bibliotheksbild");
    assert_eq!(lagoon_after.images.len(), 2);
    let lib_lagoon = lagoon_after.images.iter().find(|i| i.rel_path == "Lagoon.fit").expect("Lagoon.fit");
    assert_eq!(lagoon_after.card.main_image.as_ref().map(|m| m.id), Some(lib_lagoon.id));
    assert!(!lagoon_after.card.main_image_pinned);

    // Vom Nutzer festgelegtes Archivbild übersteht auch einen Force-Scan; Unpin stellt Bibliothek wieder her.
    env.library.set_main_image(lagoon.id, Some(arch_final.id)).expect("Archivbild anpinnen");
    let cancel = AtomicBool::new(false);
    env.library
        .scan(&ScanOptions { force: true, ..ScanOptions::default() }, &|_| {}, &cancel)
        .expect("Force-Scan");
    let pinned = env.library.project(lagoon.id).expect("Lagoon nach Force-Scan");
    assert_eq!(pinned.card.main_image.as_ref().map(|m| m.id), Some(arch_final.id));
    assert!(pinned.card.main_image_pinned);

    env.library.set_main_image(lagoon.id, None).expect("Automatik wiederherstellen");
    let unpinned = env.library.project(lagoon.id).expect("Lagoon nach Unpin");
    assert_eq!(unpinned.card.main_image.as_ref().map(|m| m.id), Some(lib_lagoon.id));
    assert!(!unpinned.card.main_image_pinned);
}

#[test]
fn offline_archive_root_keeps_archive_images_and_vanished_folder_clears_them() {
    let env = TestEnv::new();

    let mut lib_cards = vec![FitsCard::Text("OBJECT", "M 31")];
    lib_cards.extend(wcs_cards(32, 24, 10.6847, 41.2687));
    write_fits(&env.lib_dir.join("Andromeda/Andromeda_final.fit"), 32, 24, 3, &lib_cards);
    write_fits(&env.arch_dir.join("Andromeda/result.fit"), 32, 24, 3, &wcs_cards(32, 24, 10.6847, 41.2687));
    write_jpg(&env.arch_dir.join("Andromeda/old/Andromeda_2025.jpg"), 32, 24);
    write_light(
        &env.arch_dir.join("Andromeda/lights/Light_001.fit"),
        "M 31",
        "IRCUT",
        20.0,
        "2026-10-08T22:00:00",
        10.6847,
        41.2687,
    );

    let r1 = env.scan();
    assert!(r1.offline_roots.is_empty());
    assert_eq!(r1.images, 3);
    assert_eq!(r1.lights, 1);
    let proj_id = env.library.projects().expect("Projekte")[0].id;
    assert_eq!(env.library.project(proj_id).expect("Detail 1").images.len(), 3);

    // Archiv-Wurzel geht offline: Archivbilder und Belichtung bleiben erhalten.
    let hidden_arch = env._tmp.path().join("archiv_weg");
    fs::rename(&env.arch_dir, &hidden_arch).expect("Archiv umbenennen");

    let r2 = env.scan();
    assert_eq!(r2.offline_roots, vec![env.arch_dir.clone()]);
    assert_eq!(r2.headers_read, 0);
    assert_eq!(r2.images, 3);
    let d2 = env.library.project(proj_id).expect("Detail offline");
    assert_eq!(d2.images.len(), 3);
    assert_eq!(d2.card.lights, LightsState::Offline);
    assert_eq!(d2.card.exposure.count, 1);

    // Archiv-Wurzel wieder erreichbar: alles wie vorher, ohne Dateiköpfe neu zu lesen.
    fs::rename(&hidden_arch, &env.arch_dir).expect("Archiv zurückbenennen");

    let r3 = env.scan();
    assert!(r3.offline_roots.is_empty());
    assert_eq!(r3.headers_read, 0);
    assert_eq!(r3.images, 3);
    let d3 = env.library.project(proj_id).expect("Detail wieder online");
    assert_eq!(d3.images.len(), 3);
    assert_eq!(d3.card.lights, LightsState::Archived);
    assert_eq!(d3.card.exposure.count, 1);

    // Archivordner verschwindet auf erreichbarer Wurzel: seine Bilder verschwinden mit.
    fs::remove_dir_all(env.arch_dir.join("Andromeda")).expect("Archivordner löschen");

    let r4 = env.scan();
    assert!(r4.offline_roots.is_empty());
    assert_eq!(r4.headers_read, 0);
    assert_eq!(r4.images, 1);
    let d4 = env.library.project(proj_id).expect("Detail nach Ordnerverlust");
    assert_eq!(d4.images.len(), 1);
    assert_eq!(d4.images[0].rel_path, "Andromeda_final.fit");
    assert_eq!(d4.card.lights, LightsState::Missing);
    assert_eq!(d4.card.exposure.count, 1);
}

// ---------------------------------------------------------------------------------------------------------------
// Phase 5: Mond und Höhe, Qualität der Einzelaufnahmen, Duplikate

/// C 9 am 6.12.2026 um 21:00 UTC am erfundenen Ort 50° N, 10° O (Referenz: Astronomy Engine, Auftrag 20).
fn cave_nebula(env: &TestEnv) -> i64 {
    let mut img_cards = vec![FitsCard::Text("OBJECT", "C 9")];
    img_cards.extend(wcs_cards(32, 24, 344.500005, 62.787778));
    write_fits(&env.lib_dir.join("CaveNebula/CaveNebula.fit"), 32, 24, 3, &img_cards);
    for (index, time) in ["2026-12-06T21:00:00", "2026-12-06T21:00:20"].iter().enumerate() {
        write_light(
            &env.lib_dir.join(format!("CaveNebula/lights/Light_{index:03}.fit")),
            "C 9",
            "LP",
            20.0,
            time,
            344.500005,
            62.787778,
        );
    }
    env.scan();
    env.library.projects().expect("Projekte").remove(0).id
}

#[test]
fn sessions_statistics_and_night_chart_carry_moon_altitude_and_darkness() {
    let env = TestEnv::new();
    let id = cave_nebula(&env);

    let detail = env.library.project(id).expect("Detail");
    let sky = detail.sessions[0].sky.as_ref().expect("Mond und Höhe");
    assert!((sky.moon_illumination - 0.045).abs() < 0.01, "{sky:?}");
    assert!((sky.moon_separation - 123.1).abs() < 0.5, "{sky:?}");
    assert_eq!(sky.moon_up, Some(0.0));
    assert_eq!(sky.dark, Some(1.0));
    let (low, high) = (sky.altitude_min.expect("Höhe"), sky.altitude_max.expect("Höhe"));
    assert!((low - 57.8).abs() < 0.3 && high >= low && high - low < 0.3, "{low} {high}");

    let stats = env.library.statistics().expect("Statistik");
    assert!((stats.sky.moon_down.seconds - 40.0).abs() < 1e-6);
    assert_eq!(stats.sky.moon_up.len(), 4);
    assert_eq!(stats.sky.darkness.len(), 1);
    assert_eq!(stats.sky.darkness[0].darkness, astro_night::Darkness::Dark);
    assert_eq!(stats.sky.unknown.count, 0);
    let night = stats.by_night.iter().find(|row| row.period == "2026-12-06").expect("Nacht");
    assert!((night.moon.expect("Mond") - 0.045).abs() < 0.01);
    assert!(stats.months.iter().all(|month| month.moon.is_none()));

    let chart = env.library.night_chart(id, "2026-12-06").expect("Grafik");
    assert_eq!(chart.frames.len(), 2);
    assert!((chart.frames[0].seconds - 20.0).abs() < 1e-9);
    let twilight = chart.twilight.expect("Dämmerung");
    let sunset = twilight.sunset.expect("Untergang");
    let expected = astro_night::parse_utc("2026-12-06T15:18:53Z").expect("Zeit");
    assert!((sunset - expected).abs() < 120_000, "{sunset} {expected}");
    assert!(chart.from_ms <= sunset && chart.to_ms >= twilight.sunrise.expect("Aufgang"));
    assert!(chart.curve.len() > 100);
    let json = serde_json::to_string(&chart).expect("JSON");
    assert!(!json.contains("latitude") && !json.contains("longitude"), "kein Aufnahmeort in der Grafik");
    assert!(matches!(env.library.night_chart(id, "2026-01-01"), Err(IndexError::NotFound(_))));
}

#[test]
fn quality_is_stored_per_identity_and_survives_moving_to_the_archive() {
    let env = TestEnv::new();
    let id = cave_nebula(&env);
    let version = astro_quality::QUALITY_VERSION;

    let targets = env.library.quality_targets(QualityScope::Project(id), version).expect("Ziele");
    assert_eq!(targets.len(), 2);
    assert!(targets.iter().all(|target| target.path.starts_with(&env.lib_dir)));

    let quality = astro_quality::FrameQuality {
        background: 0.05,
        noise: 0.002,
        stars: 412,
        saturated: 3,
        fwhm: Some(2.4),
        hfd: Some(2.6),
        eccentricity: Some(0.31),
        trails: vec![astro_quality::Trail { x0: 1.0, y0: 2.0, x1: 300.0, y1: 900.0 }],
        pixel_scale: Some(3.738),
    };
    let first = &targets[0];
    env.library.store_quality(&first.file_name, first.size_bytes, version, 1, Ok(&quality)).expect("Speichern");
    let second = &targets[1];
    env.library.store_quality(&second.file_name, second.size_bytes, version, 1, Err("kaputt")).expect("Speichern");

    assert!(env.library.quality_targets(QualityScope::Project(id), version).expect("Ziele").is_empty(), "gemessen ist gemessen");
    assert_eq!(env.library.quality_targets(QualityScope::Project(id), version + 1).expect("Ziele").len(), 2, "neue Fassung misst neu");

    // Lights ins Archiv verschieben: Die Messung hängt an Name und Größe, nicht am Ordner.
    let target_dir = env.arch_dir.join("CaveNebula/lights");
    fs::create_dir_all(&target_dir).expect("Archivordner");
    for entry in fs::read_dir(env.lib_dir.join("CaveNebula/lights")).expect("lights lesen") {
        let path = entry.expect("Eintrag").path();
        fs::rename(&path, target_dir.join(path.file_name().expect("Name"))).expect("Verschieben");
    }
    env.scan();

    let lights = env.library.project_quality(id, version).expect("Messwerte");
    assert_eq!(lights.len(), 2);
    let measured = lights.iter().find(|light| light.file_name == first.file_name).expect("erste");
    assert_eq!(measured.quality.as_ref(), Some(&quality));
    assert!(measured.reachable);
    assert_eq!(measured.night.as_deref(), Some("2026-12-06"));
    assert_eq!(measured.start_ms, astro_night::parse_utc("2026-12-06T21:00:00"));
    let failed = lights.iter().find(|light| light.file_name == second.file_name).expect("zweite");
    assert_eq!(failed.error.as_deref(), Some("kaputt"));
    assert!(failed.quality.is_none());
    assert!(env.library.project_quality(id, version + 1).expect("Messwerte").iter().all(|l| l.quality.is_none()));
}

#[test]
fn duplicate_lights_are_grouped_by_folder_with_the_library_first() {
    let env = TestEnv::new();
    let mut img_cards = vec![FitsCard::Text("OBJECT", "M 31")];
    img_cards.extend(wcs_cards(32, 24, 10.6847, 41.2687));
    write_fits(&env.lib_dir.join("Andromeda/Andromeda.fit"), 32, 24, 3, &img_cards);
    let lib_light = env.lib_dir.join("Andromeda/lights/Light_M31_0001.fit");
    write_light(&lib_light, "M 31", "IRCUT", 20.0, "2026-10-08T22:00:00", 10.6847, 41.2687);
    write_light(
        &env.lib_dir.join("Andromeda/lights/Light_M31_0002.fit"),
        "M 31",
        "IRCUT",
        20.0,
        "2026-10-08T22:00:30",
        10.6847,
        41.2687,
    );
    let arch_light = env.arch_dir.join("M31/lights/Light_M31_0001.fit");
    fs::create_dir_all(arch_light.parent().expect("Archiv-lights")).expect("Ordner anlegen");
    fs::copy(&lib_light, &arch_light).expect("Light ins Archiv kopieren");
    let size = fs::metadata(&lib_light).expect("Größe").len();
    env.scan();

    let groups = env.library.duplicate_lights().expect("Duplikate");
    assert_eq!(groups.len(), 1);
    let group = &groups[0];
    assert_eq!((group.files, group.bytes, group.extra_bytes), (1, size, size));
    assert_eq!(group.folders.len(), 2);
    assert_eq!(group.folders[0].role, RootRole::Library);
    assert_eq!(group.folders[0].files, 2);
    assert_eq!(group.folders[1].role, RootRole::Archive);
    assert_eq!(group.folders[1].files, 1);
    assert!(group.folders.iter().all(|folder| folder.available));

    assert!(env.library.same_size_images().expect("Bilder").is_empty(), "nur ein Bild, nichts zu vergleichen");
}
