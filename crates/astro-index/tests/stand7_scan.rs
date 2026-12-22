//! Tests für verlustfreies Einlesen (Stand 7): unlesbare Ordner, Umbenennungen, Projektzusammenlegung,
//! überschriebene gelöste Bilder, erneutes Lesen fehlerhafter Dateien und Dateiköpfe.

use astro_fits::{Rgb8, encode_jpeg};
#[cfg(windows)]
use astro_index::model::LightsState;
use astro_index::model::{ProjectStatus, RootConfig, RootRole, ScanReport};
use astro_index::rules::night_of;
use astro_index::{Library, ScanOptions};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;
use tempfile::TempDir;

enum FitsCard<'a> {
    Logical(&'a str, bool),
    Int(&'a str, i64),
    Real(&'a str, f64),
    Text(&'a str, &'a str),
}

fn format_card(card: &FitsCard<'_>) -> [u8; 80] {
    let raw = match card {
        FitsCard::Logical(key, val) => format!("{key:<8}= {:>20}", if *val { "T" } else { "F" }),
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

#[cfg(windows)]
fn lock_dir(dir: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    // 0x0200_0000: FILE_FLAG_BACKUP_SEMANTICS, nötig zum Öffnen von Ordnern.
    fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .custom_flags(0x0200_0000)
        .open(dir)
        .expect("Ordner exklusiv öffnen")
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

    fn scan(&self) -> ScanReport {
        let cancel = AtomicBool::new(false);
        self.library.scan(&ScanOptions::default(), &|_| {}, &cancel).expect("Scan ausführen")
    }

    fn scan_force(&self) -> ScanReport {
        let cancel = AtomicBool::new(false);
        self.library
            .scan(&ScanOptions { force: true, ..ScanOptions::default() }, &|_| {}, &cancel)
            .expect("Force-Scan ausführen")
    }
}

#[cfg(windows)]
#[test]
fn locked_old_subfolder_keeps_pinned_solved_image_and_folder_size() {
    let env = TestEnv::new();
    let proj_dir = env.lib_dir.join("Andromeda");
    let old_dir = proj_dir.join("old");

    write_jpg(&proj_dir.join("aktuell.jpg"), 32, 24);
    write_jpg(&proj_dir.join("loeschbar.jpg"), 32, 24);
    write_jpg(&old_dir.join("alt_haupt.jpg"), 40, 30);
    write_jpg(&old_dir.join("alt_weg.jpg"), 32, 24);

    let r1 = env.scan();
    assert!(r1.unread.is_empty());
    let proj_id = env.library.projects().expect("Projekte")[0].id;
    let d1 = env.library.project(proj_id).expect("Detail 1");
    let old_main = d1.images.iter().find(|i| i.rel_path == "old/alt_haupt.jpg").expect("alt_haupt");
    let old_folder_before = d1.locations[0].folders.iter().find(|f| f.rel_path == "old").expect("Ordner old");
    let old_count_before = old_folder_before.file_count;
    let old_bytes_before = old_folder_before.size_bytes;

    let wcs = sample_wcs(40, 30, 10.68, 41.27);
    let version = env.library.current_image(old_main.id).expect("Dateiversion").version;
    env.library.set_solved_wcs(old_main.id, version, &wcs).expect("Lösung speichern");
    env.library.set_main_image(proj_id, Some(old_main.id)).expect("Hauptbild festlegen");

    // Unterordner `old` sperren und gleichzeitig im lesbaren Teil eine Datei löschen.
    let locked = lock_dir(&old_dir);
    fs::remove_file(proj_dir.join("loeschbar.jpg")).expect("loeschbar entfernen");

    let r2 = env.scan();
    assert_eq!(r2.unread, vec![old_dir.clone()]);
    assert!(!r2.issues.is_empty());

    let d2 = env.library.project(proj_id).expect("Detail 2");
    assert!(!d2.images.iter().any(|i| i.rel_path == "loeschbar.jpg"), "lesbare gelöschte Datei verschwindet");
    let kept = d2.images.iter().find(|i| i.rel_path == "old/alt_haupt.jpg").expect("alt_haupt bleibt");
    assert_eq!(kept.id, old_main.id);
    assert_eq!(kept.wcs.as_ref(), Some(&wcs));
    assert_eq!(kept.wcs_source.as_deref(), Some("solved"));
    assert!(d2.images.iter().any(|i| i.rel_path == "old/alt_weg.jpg"), "zweites Bild in old bleibt");
    assert_eq!(d2.card.main_image.as_ref().map(|m| m.id), Some(old_main.id));
    assert!(d2.card.main_image_pinned);
    let old_folder_locked =
        d2.locations[0].folders.iter().find(|f| f.rel_path == "old").expect("Ordner old bleibt");
    assert_eq!(old_folder_locked.file_count, old_count_before);
    assert_eq!(old_folder_locked.size_bytes, old_bytes_before);

    // Entsperren und eine Datei in `old` löschen: jetzt verschwindet sie normal.
    drop(locked);
    fs::remove_file(old_dir.join("alt_weg.jpg")).expect("alt_weg entfernen");

    let r3 = env.scan();
    assert!(r3.unread.is_empty());
    assert!(r3.issues.is_empty());

    let d3 = env.library.project(proj_id).expect("Detail 3");
    assert!(!d3.images.iter().any(|i| i.rel_path == "old/alt_weg.jpg"));
    let still_main = d3.images.iter().find(|i| i.id == old_main.id).expect("alt_haupt weiter da");
    assert_eq!(still_main.wcs_source.as_deref(), Some("solved"));
    assert_eq!(d3.card.main_image.as_ref().map(|m| m.id), Some(old_main.id));
    assert!(d3.card.main_image_pinned);
    let old_folder_after =
        d3.locations[0].folders.iter().find(|f| f.rel_path == "old").expect("Ordner old aktualisiert");
    assert_eq!(old_folder_after.file_count, 1);
    assert!(old_folder_after.size_bytes < old_bytes_before);
}

#[cfg(windows)]
#[test]
fn locked_lights_and_rejected_folders_stay_present_in_library_and_archive() {
    let env = TestEnv::new();
    let lib_proj = env.lib_dir.join("Rosette");
    let lib_lights = lib_proj.join("lights");
    let lib_rejected = lib_proj.join("aussortiert");
    let arch_lights = env.arch_dir.join("Rosette/lights");

    let mut img_cards = vec![FitsCard::Text("OBJECT", "NGC 2237")];
    img_cards.extend(wcs_cards(32, 24, 97.97, 4.95));
    write_fits(&lib_proj.join("Rosette.fit"), 32, 24, 3, &img_cards);
    write_light(&lib_lights.join("L1.fit"), "NGC 2237", "LP", 20.0, "2026-12-05T21:00:00", 97.97, 4.95);
    write_light(&lib_lights.join("L2.fit"), "NGC 2237", "LP", 20.0, "2026-12-05T21:01:00", 97.97, 4.95);
    write_light(&lib_rejected.join("R1.fit"), "NGC 2237", "LP", 20.0, "2026-12-05T21:02:00", 97.97, 4.95);
    write_light(&arch_lights.join("A1.fit"), "NGC 2237", "LP", 30.0, "2026-12-05T21:03:00", 97.97, 4.95);

    env.scan();
    let p1 = env.library.projects().expect("Scan 1");
    assert_eq!(p1.len(), 1);
    assert_eq!(p1[0].exposure.count, 3);
    assert!((p1[0].exposure.seconds - 70.0).abs() < 1e-6);
    assert_eq!(p1[0].rejected.count, 1);
    assert_eq!(p1[0].lights, LightsState::Both);

    let count_sql = |sql: &str| -> i64 {
        let conn = rusqlite::Connection::open(&env.db_path).expect("SQLite öffnen");
        conn.query_row(sql, [], |r| r.get(0)).expect("Abfrage")
    };

    // 1. `lights` in der Bibliothek sperren.
    let locked_lib = lock_dir(&lib_lights);
    let r2 = env.scan();
    assert_eq!(r2.unread, vec![lib_lights.clone()]);
    let p2 = env.library.projects().expect("Scan 2");
    assert_eq!(p2.len(), 1);
    assert_eq!(p2[0].exposure.count, 3);
    assert!((p2[0].exposure.seconds - 70.0).abs() < 1e-6);
    assert_eq!(p2[0].lights, LightsState::Both);
    assert_eq!(count_sql("SELECT COUNT(*) FROM light_set WHERE state = 'missing'"), 0);
    drop(locked_lib);

    // 2. `aussortiert` sperren.
    let locked_rej = lock_dir(&lib_rejected);
    let r3 = env.scan();
    assert_eq!(r3.unread, vec![lib_rejected.clone()]);
    let p3 = env.library.projects().expect("Scan 3");
    assert_eq!(p3.len(), 1);
    assert_eq!(p3[0].rejected.count, 1);
    assert_eq!(p3[0].exposure.count, 3);
    assert_eq!(count_sql("SELECT COUNT(*) FROM light_set WHERE rejected != 0"), 1);
    drop(locked_rej);

    // 3. `lights` im Archiv sperren.
    let locked_arch = lock_dir(&arch_lights);
    let r4 = env.scan();
    assert_eq!(r4.unread, vec![arch_lights.clone()]);
    let p4 = env.library.projects().expect("Scan 4");
    assert_eq!(p4.len(), 1);
    assert_eq!(p4[0].exposure.count, 3);
    assert!((p4[0].exposure.seconds - 70.0).abs() < 1e-6);
    assert_eq!(p4[0].lights, LightsState::Both);
    assert_eq!(count_sql("SELECT COUNT(*) FROM light_set WHERE state = 'missing'"), 0);
    drop(locked_arch);
}

#[cfg(windows)]
#[test]
fn locked_project_folder_stays_present_and_lights2_is_not_treated_as_lights() {
    let env = TestEnv::new();
    let proj_dir = env.lib_dir.join("Orion");
    let lights_dir = proj_dir.join("lights");
    let lights2_dir = proj_dir.join("lights2");

    write_fits(&proj_dir.join("M42.fit"), 32, 24, 3, &wcs_cards(32, 24, 83.82, -5.39));
    write_light(&lights_dir.join("L1.fit"), "M 42", "IRCUT", 10.0, "2026-12-01T22:00:00", 83.82, -5.39);
    write_jpg(&lights2_dir.join("extra.jpg"), 32, 24);

    env.scan();
    let orig_id = env.library.projects().expect("Scan 1")[0].id;
    assert_eq!(env.library.project(orig_id).expect("Detail 1").images.len(), 2);

    // `lights` sperren und gleichzeitig `lights2/extra.jpg` löschen: `lights2` liegt nicht unter `lights`.
    let locked_lights = lock_dir(&lights_dir);
    fs::remove_file(lights2_dir.join("extra.jpg")).expect("extra.jpg entfernen");
    let r2 = env.scan();
    assert_eq!(r2.unread, vec![lights_dir.clone()]);
    let d2 = env.library.project(orig_id).expect("Detail 2");
    assert_eq!(d2.card.exposure.count, 1);
    assert!(!d2.images.iter().any(|i| i.rel_path == "lights2/extra.jpg"));
    drop(locked_lights);

    // Ganzen Projektordner sperren: bleibt `present`, kein neues Projekt.
    let locked_proj = lock_dir(&proj_dir);
    let r3 = env.scan();
    assert_eq!(r3.unread, vec![proj_dir.clone()]);
    let projects = env.library.projects().expect("Scan 3");
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].id, orig_id);
    assert_eq!(projects[0].exposure.count, 1);
    assert_eq!(projects[0].lights, LightsState::Local);

    let d3 = env.library.project(orig_id).expect("Detail 3");
    assert!(d3.locations[0].available);
    assert_eq!(d3.images.len(), 1);
    {
        let conn = rusqlite::Connection::open(&env.db_path).expect("SQLite öffnen");
        let present: i64 = conn
            .query_row("SELECT present FROM location WHERE project_id = ?1", [orig_id], |r| r.get(0))
            .expect("present lesen");
        assert_eq!(present, 1);
    }
    drop(locked_proj);
}

#[cfg(windows)]
#[test]
fn renamed_and_then_locked_project_waits_until_unlocked() {
    let env = TestEnv::new();
    let old_dir = env.lib_dir.join("NGC2237");
    let new_dir = env.lib_dir.join("Rosettennebel");

    write_fits(&old_dir.join("Rosette.fit"), 32, 24, 3, &wcs_cards(32, 24, 97.97, 4.95));
    for i in 1..=3 {
        write_light(
            &old_dir.join(format!("lights/L{i}.fit")),
            "NGC 2237",
            "LP",
            20.0,
            &format!("2026-12-05T21:0{i}:00"),
            97.97,
            4.95,
        );
    }

    env.scan();
    let orig_id = env.library.projects().expect("Scan 1")[0].id;
    env.library.set_notes(orig_id, "Bleibt erhalten").expect("Notiz setzen");

    // Erst umbenennen, dann den neuen Ordner sperren.
    fs::rename(&old_dir, &new_dir).expect("Projektordner umbenennen");
    let locked = lock_dir(&new_dir);

    let r2 = env.scan();
    assert_eq!(r2.unread, vec![new_dir.clone()]);
    let p2 = env.library.projects().expect("Scan 2");
    assert_eq!(p2.len(), 1, "kein neues Projekt bei unlesbarem möglichem Umbenennungsziel");
    assert_eq!(p2[0].id, orig_id);
    assert_eq!(p2[0].name, "NGC2237");
    assert_eq!(p2[0].lights, LightsState::Local);
    let d2 = env.library.project(orig_id).expect("Detail 2");
    assert_eq!(d2.notes, "Bleibt erhalten");
    assert!(d2.locations[0].available);

    // Nach dem Entsperren erkennt das nächste Einlesen die Umbenennung.
    drop(locked);
    let r3 = env.scan();
    assert!(r3.unread.is_empty());
    let p3 = env.library.projects().expect("Scan 3");
    assert_eq!(p3.len(), 1);
    assert_eq!(p3[0].id, orig_id);
    assert_eq!(p3[0].name, "Rosettennebel");
    let d3 = env.library.project(orig_id).expect("Detail 3");
    assert_eq!(d3.notes, "Bleibt erhalten");
}

#[test]
fn two_vanished_folders_matching_one_new_rename_only_one_and_mark_other_absent() {
    let env = TestEnv::new();
    let dir_a = env.lib_dir.join("ProjektA");
    let dir_b = env.lib_dir.join("ProjektB");

    write_fits(&dir_a.join("bild.fit"), 32, 24, 3, &wcs_cards(32, 24, 10.68, 41.27));
    for i in 1..=3 {
        write_light(
            &dir_a.join(format!("lights/L{i}.fit")),
            "M 31",
            "IRCUT",
            20.0,
            &format!("2026-10-08T22:0{i}:00"),
            10.68,
            41.27,
        );
    }

    // Identische Dateien (Name und Größe) in ProjektB kopieren.
    fs::create_dir_all(dir_b.join("lights")).expect("ProjektB anlegen");
    fs::copy(dir_a.join("bild.fit"), dir_b.join("bild.fit")).expect("bild kopieren");
    for i in 1..=3 {
        let name = format!("lights/L{i}.fit");
        fs::copy(dir_a.join(&name), dir_b.join(&name)).expect("light kopieren");
    }

    env.scan();
    assert_eq!(env.library.projects().expect("Scan 1").len(), 2);

    // Beide bekannten Ordner verschwinden, ein neuer Ordner passt zu beiden.
    fs::rename(&dir_a, env.lib_dir.join("ProjektNeu")).expect("ProjektA umbenennen");
    fs::remove_dir_all(&dir_b).expect("ProjektB entfernen");

    env.scan();
    assert_eq!(env.library.projects().expect("Scan 2").len(), 2);

    let conn = rusqlite::Connection::open(&env.db_path).expect("SQLite öffnen");
    let mut stmt = conn.prepare("SELECT folder, present FROM location ORDER BY id").expect("Abfrage");
    let rows: Vec<(String, i64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("lesen")
        .collect::<rusqlite::Result<_>>()
        .expect("sammeln");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows.iter().filter(|(f, p)| f == "ProjektNeu" && *p == 1).count(), 1);
    assert_eq!(rows.iter().filter(|(_, p)| *p == 0).count(), 1);
}

#[test]
fn solo_archive_project_merges_into_library_keeping_archive_id_and_job() {
    let env = TestEnv::new();

    write_light(
        &env.arch_dir.join("M31_Archiv/lights/L1.fit"),
        "M 31",
        "IRCUT",
        20.0,
        "2026-10-08T22:00:00",
        10.6847,
        41.2687,
    );

    env.scan();
    let p1 = env.library.projects().expect("Scan 1");
    assert_eq!(p1.len(), 1);
    let arch_pid = p1[0].id;
    env.library.set_notes(arch_pid, "Archiv-Notiz").expect("Notiz setzen");
    env.library.set_title(arch_pid, Some("Meine Andromeda")).expect("Titel setzen");
    env.library.set_status(&[(arch_pid, ProjectStatus::Done)], 1_700_000_000_000).expect("Status setzen");

    let job_id: i64 = {
        let conn = rusqlite::Connection::open(&env.db_path).expect("SQLite öffnen");
        conn.execute(
            "INSERT INTO job (kind, project_id, title, source_volume, source_dir, write_manifest, state,
                              created_ms, updated_ms)
             VALUES ('move', ?1, 'Archivieren', 'vol1', 'src', 0, 'done', 100, 200)",
            [arch_pid],
        )
        .expect("Auftrag anlegen");
        conn.last_insert_rowid()
    };

    // Passender Bibliotheksordner taucht auf.
    let mut lib_cards = vec![FitsCard::Text("OBJECT", "M 31")];
    lib_cards.extend(wcs_cards(32, 24, 10.6847, 41.2687));
    write_fits(&env.lib_dir.join("Andromeda/Andromeda.fit"), 32, 24, 3, &lib_cards);

    env.scan();
    let p2 = env.library.projects().expect("Scan 2");
    assert_eq!(p2.len(), 1);
    assert_eq!(p2[0].id, arch_pid, "Archivprojekt behält seine ID");
    assert_eq!(p2[0].name, "Andromeda", "Name wie der Bibliotheksordner");
    assert_eq!(p2[0].title.as_deref(), Some("Meine Andromeda"));
    assert_eq!(p2[0].status, ProjectStatus::Done);
    assert_eq!(p2[0].status_ms, Some(1_700_000_000_000));

    let detail = env.library.project(arch_pid).expect("Detail");
    assert_eq!(detail.notes, "Archiv-Notiz");
    assert_eq!(detail.locations.len(), 2);
    assert!(detail.locations.iter().any(|l| l.role == RootRole::Library));
    assert!(detail.locations.iter().any(|l| l.role == RootRole::Archive));

    let conn = rusqlite::Connection::open(&env.db_path).expect("SQLite öffnen");
    let job_pid: Option<i64> = conn
        .query_row("SELECT project_id FROM job WHERE id = ?1", [job_id], |r| r.get(0))
        .expect("Auftrag lesen");
    assert_eq!(job_pid, Some(arch_pid));
}

#[test]
fn both_library_and_archive_with_user_data_keep_library_id_and_combine_notes() {
    let env = TestEnv::new();

    write_light(
        &env.arch_dir.join("M31_Archiv/lights/L1.fit"),
        "M 31",
        "IRCUT",
        20.0,
        "2026-10-08T22:00:00",
        10.6847,
        41.2687,
    );
    // Bibliotheksordner zuerst ohne Objektcode/Koordinaten, damit er noch nicht zugeordnet wird.
    write_jpg(&env.lib_dir.join("Andromeda/vorschau.jpg"), 32, 24);

    env.scan();
    let p1 = env.library.projects().expect("Scan 1");
    assert_eq!(p1.len(), 2);
    let lib_pid = p1.iter().find(|p| p.name == "Andromeda").expect("Bibliotheksprojekt").id;
    let arch_pid = p1.iter().find(|p| p.name == "M31_Archiv").expect("Archivprojekt").id;

    env.library.set_notes(arch_pid, "Notiz Archiv").expect("Archivnotiz");
    env.library.set_title(arch_pid, Some("Archivtitel")).expect("Archivtitel");
    env.library.set_status(&[(arch_pid, ProjectStatus::Done)], 1000).expect("Archivstatus");

    env.library.set_notes(lib_pid, "Notiz Bibliothek").expect("Bibliotheksnotiz");
    env.library.set_title(lib_pid, Some("Bibliothekstitel")).expect("Bibliothekstitel");
    env.library.set_status(&[(lib_pid, ProjectStatus::Open)], 2000).expect("Bibliotheksstatus");

    // Jetzt bekommt der Bibliotheksordner Objekt und Koordinaten und passt zum Archiv.
    let mut lib_cards = vec![FitsCard::Text("OBJECT", "M 31")];
    lib_cards.extend(wcs_cards(32, 24, 10.6847, 41.2687));
    write_fits(&env.lib_dir.join("Andromeda/Andromeda.fit"), 32, 24, 3, &lib_cards);

    env.scan();
    let p2 = env.library.projects().expect("Scan 2");
    assert_eq!(p2.len(), 1);
    assert_eq!(p2[0].id, lib_pid, "ID des Bibliotheksprojekts bleibt");
    assert_eq!(p2[0].name, "Andromeda");
    assert_eq!(p2[0].title.as_deref(), Some("Bibliothekstitel"));
    assert_eq!(p2[0].status, ProjectStatus::Open);
    assert_eq!(p2[0].status_ms, Some(2000));

    let detail = env.library.project(lib_pid).expect("Detail");
    assert_eq!(detail.notes, "Notiz Bibliothek\n\nNotiz Archiv");
    assert_eq!(detail.locations.len(), 2);
}

#[test]
fn same_object_different_most_common_filter_keeps_two_projects() {
    let env = TestEnv::new();

    write_light(
        &env.arch_dir.join("Rosette_LP/lights/A1.fit"),
        "NGC 2237",
        "LP",
        20.0,
        "2026-12-05T21:00:00",
        97.97,
        4.95,
    );
    write_light(
        &env.arch_dir.join("Rosette_LP/lights/A2.fit"),
        "NGC 2237",
        " lp ",
        20.0,
        "2026-12-05T21:01:00",
        97.97,
        4.95,
    );
    env.scan();
    assert_eq!(env.library.projects().expect("Scan 1").len(), 1);

    write_light(
        &env.lib_dir.join("Rosette_IRCUT/lights/L1.fit"),
        "NGC 2237",
        "IRCUT",
        20.0,
        "2026-12-05T22:00:00",
        97.97,
        4.95,
    );
    write_light(
        &env.lib_dir.join("Rosette_IRCUT/lights/L2.fit"),
        "NGC 2237",
        "IRCUT",
        20.0,
        "2026-12-05T22:01:00",
        97.97,
        4.95,
    );

    env.scan();
    assert_eq!(env.library.projects().expect("Scan 2").len(), 2);

    env.scan();
    assert_eq!(env.library.projects().expect("Scan 3").len(), 2);
}

#[test]
fn overwritten_solved_jpg_clears_wcs_sets_pending_or_inherits_sibling() {
    let env = TestEnv::new();
    let solo_dir = env.lib_dir.join("PlejadenSolo");
    let sib_dir = env.lib_dir.join("PlejadenMitFits");
    let jpg_plain = solo_dir.join("M45_solo.jpg");
    let jpg_sibling = sib_dir.join("M45_mit_fits.jpg");

    write_jpg(&jpg_plain, 40, 30);
    write_jpg(&jpg_sibling, 40, 30);
    write_fits(&sib_dir.join("M45_mit_fits.fit"), 64, 48, 3, &wcs_cards(64, 48, 56.75, 24.12));

    env.scan();
    let projects = env.library.projects().expect("Projekte");
    let solo_pid = projects.iter().find(|p| p.name == "PlejadenSolo").expect("PlejadenSolo").id;
    let sib_pid = projects.iter().find(|p| p.name == "PlejadenMitFits").expect("PlejadenMitFits").id;
    let solo_id = env
        .library
        .project(solo_pid)
        .expect("Detail solo")
        .images
        .iter()
        .find(|i| i.rel_path == "M45_solo.jpg")
        .expect("solo")
        .id;
    let sib_id = env
        .library
        .project(sib_pid)
        .expect("Detail sib")
        .images
        .iter()
        .find(|i| i.rel_path == "M45_mit_fits.jpg")
        .expect("sib")
        .id;

    let wcs = sample_wcs(40, 30, 56.75, 24.12);
    let v_solo = env.library.current_image(solo_id).expect("solo version").version;
    let v_sib = env.library.current_image(sib_id).expect("sib version").version;
    env.library.set_solved_wcs(solo_id, v_solo, &wcs).expect("solo lösen");
    env.library.set_solved_wcs(sib_id, v_sib, &wcs).expect("sib lösen");

    // Erzwungenes Einlesen ohne Änderung behält die Lösung.
    env.scan_force();
    let solo_force = env
        .library
        .project(solo_pid)
        .expect("Detail nach Force")
        .images
        .into_iter()
        .find(|i| i.id == solo_id)
        .expect("solo nach Force");
    assert_eq!(solo_force.wcs_source.as_deref(), Some("solved"));
    assert_eq!(solo_force.wcs.as_ref(), Some(&wcs));
    assert!(env.library.images_to_solve().expect("Offene Bilder nach Force").is_empty());

    // Beide JPGs mit neuen Maßen (64x48) überschreiben; nur im Ordner mit 64x48-FITS erbt es Koordinaten.
    let mtime_solo = fs::metadata(&jpg_plain).expect("meta").modified().expect("mtime");
    let mtime_sib = fs::metadata(&jpg_sibling).expect("meta").modified().expect("mtime");
    write_jpg(&jpg_plain, 64, 48);
    write_jpg(&jpg_sibling, 64, 48);
    // Zeitstempel sicher verschieben, falls der Lauf innerhalb derselben Millisekunde stattfindet.
    fs::OpenOptions::new()
        .write(true)
        .open(&jpg_plain)
        .expect("solo öffnen")
        .set_modified(mtime_solo + Duration::from_secs(2))
        .expect("solo mtime");
    fs::OpenOptions::new()
        .write(true)
        .open(&jpg_sibling)
        .expect("sib öffnen")
        .set_modified(mtime_sib + Duration::from_secs(2))
        .expect("sib mtime");

    env.scan();
    let solo_after = env
        .library
        .project(solo_pid)
        .expect("Detail solo nach Überschreiben")
        .images
        .into_iter()
        .find(|i| i.id == solo_id)
        .expect("solo");
    assert!(solo_after.wcs.is_none());
    assert!(solo_after.wcs_source.is_none());

    let sib_after = env
        .library
        .project(sib_pid)
        .expect("Detail sib nach Überschreiben")
        .images
        .into_iter()
        .find(|i| i.id == sib_id)
        .expect("sib");
    assert!(sib_after.wcs.is_some());
    assert_eq!(sib_after.wcs_source.as_deref(), Some("sibling"));

    let pending = env.library.images_to_solve().expect("Offene Bilder");
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].image_id, solo_id);
    assert_eq!(pending[0].project_id, solo_pid);
    assert_eq!(pending[0].rel_path, "M45_solo.jpg");

    // Weiterer Scan ohne Änderung hält das überschriebene Bild offen.
    env.scan();
    assert_eq!(env.library.images_to_solve().expect("Offene Bilder 2").len(), 1);
}

#[test]
fn corrupt_fits_rechecked_without_writing_and_recovers_when_repaired_same_version() {
    let env = TestEnv::new();
    let proj_dir = env.lib_dir.join("Hercules");
    let img_path = proj_dir.join("kaputt.fit");
    let light_path = proj_dir.join("lights/kaputt_light.fit");

    // Gültige Vergleichsdateien erzeugen, um exakt gleiche Byte-Größen zu erhalten.
    let tmp_img = env._tmp.path().join("valid_img.fit");
    let tmp_light = env._tmp.path().join("valid_light.fit");
    write_fits(&tmp_img, 32, 24, 3, &wcs_cards(32, 24, 250.42, 36.46));
    write_light(&tmp_light, "M 13", "IRCUT", 10.0, "2026-07-10T23:00:00", 250.42, 36.46);
    let valid_img_bytes = fs::read(&tmp_img).expect("valid_img lesen");
    let valid_light_bytes = fs::read(&tmp_light).expect("valid_light lesen");

    fs::create_dir_all(light_path.parent().expect("lights")).expect("lights anlegen");
    fs::write(&img_path, vec![b'X'; valid_img_bytes.len()]).expect("kaputtes Bild schreiben");
    fs::write(&light_path, vec![b'Y'; valid_light_bytes.len()]).expect("kaputtes Light schreiben");
    let img_mtime = fs::metadata(&img_path).expect("meta img").modified().expect("mtime img");
    let light_mtime = fs::metadata(&light_path).expect("meta light").modified().expect("mtime light");

    let r1 = env.scan();
    assert_eq!(r1.issues.len(), 2);

    // Zweiter Scan meldet dieselben Fehler erneut, schreibt aber nichts in den Index.
    let observer = rusqlite::Connection::open(&env.db_path).expect("Beobachter öffnen");
    let dv_before: i64 =
        observer.pragma_query_value(None, "data_version", |r| r.get(0)).expect("data_version vor Scan 2");

    let r2 = env.scan();
    assert_eq!(r2.issues.len(), 2);
    assert_eq!(r2.headers_read, 2);

    let dv_after: i64 =
        observer.pragma_query_value(None, "data_version", |r| r.get(0)).expect("data_version nach Scan 2");
    assert_eq!(dv_after, dv_before, "unveränderter Fehler darf nichts in den Index schreiben");

    // Beide Dateien mit exakt gleicher Größe und Änderungszeit reparieren.
    fs::write(&img_path, &valid_img_bytes).expect("Bild reparieren");
    fs::OpenOptions::new()
        .write(true)
        .open(&img_path)
        .expect("Bild öffnen")
        .set_modified(img_mtime)
        .expect("Bild mtime zurücksetzen");
    fs::write(&light_path, &valid_light_bytes).expect("Light reparieren");
    fs::OpenOptions::new()
        .write(true)
        .open(&light_path)
        .expect("Light öffnen")
        .set_modified(light_mtime)
        .expect("Light mtime zurücksetzen");

    assert_eq!(fs::metadata(&img_path).expect("meta").len(), valid_img_bytes.len() as u64);
    assert_eq!(fs::metadata(&img_path).expect("meta").modified().expect("mtime"), img_mtime);
    assert_eq!(fs::metadata(&light_path).expect("meta").len(), valid_light_bytes.len() as u64);
    assert_eq!(fs::metadata(&light_path).expect("meta").modified().expect("mtime"), light_mtime);

    let r3 = env.scan();
    assert!(r3.issues.is_empty());
    let projects = env.library.projects().expect("Projekte");
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].exposure.count, 1);
    let detail = env.library.project(projects[0].id).expect("Detail");
    let repaired = detail.images.iter().find(|i| i.rel_path == "kaputt.fit").expect("repariertes Bild");
    assert!(repaired.error.is_none());
    assert_eq!(repaired.width, Some(32));
    assert_eq!(repaired.height, Some(24));
}

#[test]
fn night_of_variants_and_swapped_crval_axes_and_missing_night_reread() {
    assert_eq!(night_of("2026-12-06 19:59:39", Some(10.0)).as_deref(), Some("2026-12-06"));
    assert_eq!(night_of("2026-12-06 03:20:29", Some(10.0)).as_deref(), Some("2026-12-05"));
    assert_eq!(night_of("2026-12-06T19:59", Some(10.0)).as_deref(), Some("2026-12-06"));
    assert_eq!(night_of("2026-12-06 19:59", Some(10.0)).as_deref(), Some("2026-12-06"));
    assert_eq!(night_of("2026-12-06t03:20:29z", Some(10.0)).as_deref(), Some("2026-12-05"));
    assert_eq!(night_of("2026-12-06", Some(10.0)), None);

    let env = TestEnv::new();
    let light_path = env.lib_dir.join("SwappedAxes/lights/L1.fit");
    // Ohne RA/DEC, mit vertauschten Achsen (CTYPE1=DEC, CTYPE2=RA). CRVAL2=210.5 wäre als Dec ungültig.
    let cards = [
        FitsCard::Text("OBJECT", "M 51"),
        FitsCard::Text("FILTER", "IRCUT"),
        FitsCard::Real("EXPTIME", 20.0),
        FitsCard::Text("DATE-OBS", "2026-12-06 19:59:39"),
        FitsCard::Text("CTYPE1", "DEC--TAN"),
        FitsCard::Text("CTYPE2", "RA---TAN"),
        FitsCard::Real("CRVAL1", 47.20),
        FitsCard::Real("CRVAL2", 210.50),
        FitsCard::Real("SITELAT", 50.0),
        FitsCard::Real("SITELONG", 10.0),
    ];
    write_fits(&light_path, 16, 16, 1, &cards);

    let r1 = env.scan();
    assert!(r1.issues.is_empty());
    let projects = env.library.projects().expect("Projekte");
    assert_eq!(projects.len(), 1);
    let center = projects[0].center.expect("Mittelpunkt aus CRVAL1/2");
    assert!((center.0 - 210.50).abs() < 1e-6 && (center.1 - 47.20).abs() < 1e-6, "{center:?}");

    {
        let conn = rusqlite::Connection::open(&env.db_path).expect("SQLite öffnen");
        let (ra, dec, night): (Option<f64>, Option<f64>, Option<String>) = conn
            .query_row("SELECT ra, dec, night FROM light", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .expect("Light lesen");
        assert!((ra.expect("RA") - 210.50).abs() < 1e-6);
        assert!((dec.expect("Dec") - 47.20).abs() < 1e-6);
        assert_eq!(night.as_deref(), Some("2026-12-06"));

        // Simuliere eine Alt-Zeile, bei der `night` fehlte: nächster Scan liest sie neu ein.
        conn.execute("UPDATE light SET night = NULL", []).expect("night leeren");
    }

    let r2 = env.scan();
    assert_eq!(r2.headers_read, 1);
    let conn = rusqlite::Connection::open(&env.db_path).expect("SQLite öffnen");
    let night_after: Option<String> =
        conn.query_row("SELECT night FROM light", [], |r| r.get(0)).expect("night lesen");
    assert_eq!(night_after.as_deref(), Some("2026-12-06"));

    let r3 = env.scan();
    assert_eq!(r3.headers_read, 0);
}

#[cfg(windows)]
#[test]
fn remembered_main_image_waits_for_an_unreadable_folder() {
    let env = TestEnv::new();
    let old_dir = env.lib_dir.join("Andromeda/old");
    write_jpg(&env.lib_dir.join("Andromeda/neu.jpg"), 40, 30);
    write_jpg(&old_dir.join("alt.jpg"), 40, 30);
    env.scan();
    let detail = || {
        let project = env.library.projects().expect("Projekte").remove(0);
        env.library.project(project.id).expect("Detail")
    };
    let pinned_path = || {
        let detail = detail();
        let main = detail.card.main_image.as_ref().filter(|_| detail.card.main_image_pinned)?;
        detail.images.iter().find(|image| image.id == main.id).map(|image| image.rel_path.clone())
    };

    let before = detail();
    let old = before.images.iter().find(|image| image.rel_path == "old/alt.jpg").expect("alt.jpg").id;
    env.library.set_main_image(before.card.id, Some(old)).expect("Hauptbild");
    env.library.set_notes(before.card.id, "Die alte Fassung gefällt mir besser").expect("Notiz");
    let library = RootConfig { path: env.lib_dir.clone(), role: RootRole::Library };
    let archive = RootConfig { path: env.arch_dir.clone(), role: RootRole::Archive };
    env.library.set_roots(std::slice::from_ref(&archive)).expect("Bibliothek entfernen");
    env.library.set_roots(&[library, archive]).expect("Bibliothek wieder da");

    let locked = lock_dir(&old_dir);
    env.scan();
    assert_eq!(detail().notes, "Die alte Fassung gefällt mir besser", "Notizen warten nicht");
    assert_eq!(pinned_path(), None);

    let observer = rusqlite::Connection::open(&env.db_path).expect("SQLite öffnen");
    let data_version =
        || observer.pragma_query_value(None, "data_version", |r| r.get::<_, i64>(0)).expect("data_version");
    let unchanged = data_version();
    env.scan();
    assert_eq!(data_version(), unchanged, "Wartendes wird nicht bei jedem Einlesen neu geschrieben");

    drop(locked);
    env.scan();
    assert_eq!(pinned_path().as_deref(), Some("old/alt.jpg"));
    let rows: i64 =
        observer.query_row("SELECT COUNT(*) FROM project_memory", [], |r| r.get(0)).expect("zählen");
    assert_eq!(rows, 0);
}
