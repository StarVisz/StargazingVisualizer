//! Tests für Index Stand 6: Projektstatus, aussortierte Aufnahmen, `light_seen`, Qualität und Ortsberichtigung.

use astro_index::model::{
    FolderKind, KnownLight, LightPlace, LightsState, ProjectStatus, QualityCounts, QualityScope, RootConfig,
    RootRole, ScanPhase,
};
use astro_index::{IndexError, Library, ScanOptions};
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

fn write_light(path: &Path, object: &str, filter: &str, exptime: f64, date_obs: &str) {
    write_light_spec(
        path,
        &LightSpec { object, filter, exptime, date_obs, ra: 97.97, dec: 4.95, site: (50.0, 10.0) },
    );
}

fn copy_file(src: &Path, dst: &Path) {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).expect("Zielordner anlegen");
    }
    fs::copy(src, dst).expect("Datei kopieren");
}

fn sample_quality() -> astro_quality::FrameQuality {
    astro_quality::FrameQuality {
        background: 0.04,
        noise: 0.002,
        stars: 350,
        saturated: 2,
        fwhm: Some(2.5),
        hfd: Some(2.7),
        eccentricity: Some(0.32),
        trails: vec![],
        pixel_scale: Some(3.738),
    }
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

#[test]
fn rejected_folder_is_excluded_from_stats_sessions_and_images_but_reported_in_rejected_and_quality() {
    let env = TestEnv::new();
    let proj = env.lib_dir.join("RosetteNebula");

    for i in 1..=5 {
        write_light(
            &proj.join(format!("lights/Light_{i:03}.fit")),
            "NGC 2237",
            "LP",
            20.0,
            &format!("2026-12-05T21:0{i}:00"),
        );
    }
    write_light(&proj.join("aussortiert/Bad_001.fit"), "NGC 2237", "LP", 20.0, "2026-12-06T22:00:00");
    write_light(&proj.join("aussortiert/Bad_002.fit"), "NGC 2237", "IRCUT", 10.0, "2026-12-07T22:00:00");

    let report = env.scan();
    assert!(!report.cancelled);
    assert_eq!(report.images, 0);
    assert_eq!(report.lights, 7);

    let cards = env.library.projects().expect("Projekte");
    assert_eq!(cards.len(), 1);
    let card = &cards[0];
    assert_eq!(card.image_count, 0);
    assert_eq!(card.exposure.count, 5);
    assert!((card.exposure.seconds - 100.0).abs() < 1e-6);
    assert_eq!(card.exposure.by_filter.len(), 1);
    assert_eq!(card.nights, 1);
    assert_eq!(card.first_night.as_deref(), Some("2026-12-05"));
    assert_eq!(card.last_night.as_deref(), Some("2026-12-05"));
    assert_eq!(card.lights, LightsState::Local);
    assert_eq!(card.rejected.count, 2);
    assert!((card.rejected.seconds - 30.0).abs() < 1e-6);
    assert_eq!(card.rejected.by_filter.len(), 2);
    assert_eq!(card.rejected.by_filter[0].filter, "LP");
    assert!((card.rejected.by_filter[0].seconds - 20.0).abs() < 1e-6);
    assert_eq!(card.rejected.by_filter[1].filter, "IRCUT");
    assert!((card.rejected.by_filter[1].seconds - 10.0).abs() < 1e-6);

    let detail = env.library.project(card.id).expect("Detail");
    assert!(detail.images.is_empty());
    assert_eq!(detail.sessions.len(), 1);
    assert_eq!(detail.sessions[0].count, 5);
    assert_eq!(detail.sessions[0].night, "2026-12-05");
    assert_eq!(detail.card.rejected, card.rejected);
    assert!(
        detail.locations[0].folders.iter().any(|f| f.rel_path == "aussortiert" && f.kind == FolderKind::Rejected),
        "aussortiert-Ordner muss als Rejected erfasst sein"
    );

    let stats = env.library.statistics().expect("Statistik");
    assert_eq!(stats.exposure.count, 5);
    assert!((stats.exposure.seconds - 100.0).abs() < 1e-6);
    assert_eq!(stats.nights, 1);
    assert_eq!(stats.by_night.len(), 1);
    assert_eq!(stats.projects_with_lights, 1);

    let storage = env.library.storage().expect("Speicher");
    assert_eq!(storage.projects[0].lights, LightsState::Local);

    let sets = env.library.light_set_files().expect("Light-Sets");
    assert_eq!(sets.len(), 2);
    assert!(sets.iter().any(|s| !s.rejected && s.files.len() == 5));
    assert!(sets.iter().any(|s| s.rejected && s.files.len() == 2));

    let chart = env.library.night_chart(card.id, "2026-12-05").expect("Nachtgrafik");
    assert_eq!(chart.frames.len(), 5);
    assert!(matches!(env.library.night_chart(card.id, "2026-12-06"), Err(IndexError::NotFound(_))));

    let version = astro_quality::QUALITY_VERSION;
    let quality = env.library.project_quality(card.id, version).expect("Projektqualität");
    assert_eq!(quality.len(), 7);
    assert_eq!(quality.iter().filter(|q| q.rejected).count(), 2);
    assert_eq!(quality.iter().filter(|q| !q.rejected).count(), 5);
    for row in &quality {
        assert!(row.light_id > 0);
        assert!(row.size_bytes > 0);
        assert!(env.library.light_path(row.light_id).expect("Pfad").is_file());
    }
    assert_eq!(env.library.quality_targets(QualityScope::Project(card.id), version).expect("Ziele").len(), 5);
}

#[test]
fn rejected_wins_within_same_project_but_does_not_suppress_other_project() {
    let env = TestEnv::new();

    let shared_src = env.lib_dir.join("ProjektB/lights/Shared_001.fit");
    write_light(&shared_src, "NGC 2237", "LP", 20.0, "2026-12-05T21:00:00");
    copy_file(&shared_src, &env.lib_dir.join("ProjektA/aussortiert/Shared_001.fit"));
    copy_file(&shared_src, &env.arch_dir.join("ProjektA/lights/Shared_001.fit"));

    env.scan();

    let cards = env.library.projects().expect("Projekte");
    assert_eq!(cards.len(), 2);
    let proj_a = cards.iter().find(|p| p.name == "ProjektA").expect("ProjektA");
    let proj_b = cards.iter().find(|p| p.name == "ProjektB").expect("ProjektB");

    assert_eq!(proj_a.exposure.count, 0);
    assert!(proj_a.exposure.seconds.abs() < 1e-9);
    assert_eq!(proj_a.nights, 0);
    assert_eq!(proj_a.lights, LightsState::None);
    assert_eq!(proj_a.rejected.count, 1);
    assert!((proj_a.rejected.seconds - 20.0).abs() < 1e-6);

    let detail_a = env.library.project(proj_a.id).expect("Detail A");
    assert!(detail_a.sessions.is_empty());
    assert_eq!(detail_a.card.lights, LightsState::None);

    assert_eq!(proj_b.exposure.count, 1);
    assert!((proj_b.exposure.seconds - 20.0).abs() < 1e-6);
    assert_eq!(proj_b.nights, 1);
    assert_eq!(proj_b.lights, LightsState::Local);
    assert_eq!(proj_b.rejected.count, 0);

    let storage = env.library.storage().expect("Speicher");
    let storage_a = storage.projects.iter().find(|p| p.id == proj_a.id).expect("Speicher A");
    let storage_b = storage.projects.iter().find(|p| p.id == proj_b.id).expect("Speicher B");
    assert_eq!(storage_a.lights, LightsState::None);
    assert_eq!(storage_b.lights, LightsState::Local);

    let stats = env.library.statistics().expect("Statistik");
    assert_eq!(stats.exposure.count, 1);
    assert!((stats.exposure.seconds - 20.0).abs() < 1e-6);
    assert_eq!(stats.projects_with_lights, 1);
    assert_eq!(stats.duplicate_files, 0);
    assert_eq!(stats.duplicate_bytes, 0);

    assert!(env.library.duplicate_lights().expect("Duplikate").is_empty());

    let version = astro_quality::QUALITY_VERSION;
    assert!(env.library.quality_targets(QualityScope::Project(proj_a.id), version).expect("Ziele A").is_empty());
    let all_targets = env.library.quality_targets(QualityScope::All, version).expect("Alle Ziele");
    assert_eq!(all_targets.len(), 1);
    assert_eq!(all_targets[0].project_id, proj_b.id);
    assert_eq!(all_targets[0].file_name, "Shared_001.fit");
}

/// Aussortiert nur auf einem Laufwerk, das gerade fehlt, und noch in `lights` auf dem anderen: Zurücklegen geht nicht.
#[test]
fn rejected_light_is_reachable_only_through_a_rejected_copy() {
    let env = TestEnv::new();
    let local = env.lib_dir.join("Orion/lights/Light_001.fit");
    write_light(&local, "M 42", "LP", 20.0, "2026-12-05T21:00:00");
    copy_file(&local, &env.arch_dir.join("Orion/aussortiert/Light_001.fit"));
    env.scan();
    let id = env.library.projects().expect("Projekte")[0].id;
    let light = || env.library.project_quality(id, astro_quality::QUALITY_VERSION).expect("Qualität").remove(0);
    assert!(light().rejected && light().reachable);

    let away = env.arch_dir.with_file_name("archiv_weg");
    fs::rename(&env.arch_dir, &away).expect("Archiv abziehen");
    env.scan();
    assert!(light().rejected, "bleibt aussortiert, auch wenn das Laufwerk fehlt");
    assert!(!light().reachable, "die Kopie in lights zählt beim Zurücklegen nicht");
}

#[test]
fn moving_between_lights_and_rejected_updates_counts_keeps_quality_and_adds_no_new_lights() {
    let env = TestEnv::new();
    let proj = env.lib_dir.join("Orion");

    for i in 1..=3 {
        write_light(
            &proj.join(format!("lights/Light_{i:03}.fit")),
            "M 42",
            "IRCUT",
            15.0,
            &format!("2026-12-01T22:0{i}:00"),
        );
    }

    let r1 = env.scan();
    assert_eq!(r1.new_lights, 0);
    let id = env.library.projects().expect("Projekte")[0].id;
    let version = astro_quality::QUALITY_VERSION;
    let size = fs::metadata(proj.join("lights/Light_002.fit")).expect("Größe").len();
    let expected_quality = sample_quality();
    env.library
        .store_quality("Light_002.fit", size, version, 100, Ok(&expected_quality))
        .expect("Qualität speichern");

    // Verschieben nach `aussortiert`.
    fs::create_dir_all(proj.join("aussortiert")).expect("aussortiert anlegen");
    fs::rename(proj.join("lights/Light_002.fit"), proj.join("aussortiert/Light_002.fit"))
        .expect("nach aussortiert verschieben");

    let r2 = env.scan();
    assert_eq!(r2.new_lights, 0);
    let card2 = &env.library.projects().expect("Projekte 2")[0];
    assert_eq!(card2.exposure.count, 2);
    assert!((card2.exposure.seconds - 30.0).abs() < 1e-6);
    assert_eq!(card2.rejected.count, 1);
    assert!((card2.rejected.seconds - 15.0).abs() < 1e-6);

    let q2 = env.library.project_quality(id, version).expect("Qualität 2");
    let moved = q2.iter().find(|l| l.file_name == "Light_002.fit").expect("Light_002");
    assert!(moved.rejected);
    assert!(moved.reachable);
    assert_eq!(moved.quality.as_ref(), Some(&expected_quality));
    assert_eq!(
        env.library.light_path(moved.light_id).expect("Pfad"),
        proj.join("aussortiert").join("Light_002.fit")
    );

    // Zurück nach `lights`.
    fs::rename(proj.join("aussortiert/Light_002.fit"), proj.join("lights/Light_002.fit"))
        .expect("zurück verschieben");

    let r3 = env.scan();
    assert_eq!(r3.new_lights, 0);
    let card3 = &env.library.projects().expect("Projekte 3")[0];
    assert_eq!(card3.exposure.count, 3);
    assert!((card3.exposure.seconds - 45.0).abs() < 1e-6);
    assert_eq!(card3.rejected.count, 0);

    let q3 = env.library.project_quality(id, version).expect("Qualität 3");
    let back = q3.iter().find(|l| l.file_name == "Light_002.fit").expect("Light_002 zurück");
    assert!(!back.rejected);
    assert_eq!(back.quality.as_ref(), Some(&expected_quality));
}

#[test]
fn kept_lights_survive_scans_and_new_measurements() {
    let env = TestEnv::new();
    let proj = env.lib_dir.join("Orion");
    for i in 1..=3 {
        write_light(&proj.join(format!("lights/Light_{i:03}.fit")), "M 42", "IRCUT", 15.0, &format!("2026-12-01T22:0{i}:00"));
    }
    env.scan();
    let id = env.library.projects().expect("Projekte")[0].id;
    let version = astro_quality::QUALITY_VERSION;
    let size = fs::metadata(proj.join("lights/Light_002.fit")).expect("Größe").len();
    let kept = || -> Vec<String> {
        let lights = env.library.project_quality(id, version).expect("Qualität");
        lights.into_iter().filter(|light| light.kept).map(|light| light.file_name).collect()
    };
    assert!(kept().is_empty());

    // Schreibweise egal, eine andere Größe ist eine andere Aufnahme.
    let marks = [("LIGHT_002.fit".to_string(), size), ("Light_003.fit".to_string(), size + 1)];
    env.library.set_kept(&marks, true, 5).expect("behalten");
    assert_eq!(kept(), ["Light_002.fit"]);

    env.library.store_quality("Light_002.fit", size, version + 1, 9, Ok(&sample_quality())).expect("neue Fassung");
    env.scan();
    assert_eq!(kept(), ["Light_002.fit"]);

    env.library.set_kept(&marks, false, 6).expect("doch nicht");
    assert!(kept().is_empty());
}

#[test]
fn deleting_rejected_or_project_folder_removes_rejected_sets_without_marking_missing() {
    let env = TestEnv::new();
    let proj = env.lib_dir.join("Lagoon");

    for i in 1..=3 {
        write_light(
            &proj.join(format!("lights/Good_{i:03}.fit")),
            "M 8",
            "LP",
            20.0,
            &format!("2026-07-10T22:0{i}:00"),
        );
    }
    write_light(&proj.join("aussortiert/Bad_001.fit"), "M 8", "LP", 20.0, "2026-07-10T22:10:00");
    write_light(&proj.join("aussortiert/Bad_002.fit"), "M 8", "LP", 20.0, "2026-07-10T22:11:00");

    env.scan();
    let card1 = &env.library.projects().expect("Scan 1")[0];
    assert_eq!(card1.exposure.count, 3);
    assert_eq!(card1.rejected.count, 2);

    // `aussortiert` löschen: light_set verschwindet, nichts wird `missing`.
    fs::remove_dir_all(proj.join("aussortiert")).expect("aussortiert löschen");
    env.scan();

    let card2 = &env.library.projects().expect("Scan 2")[0];
    assert_eq!(card2.exposure.count, 3);
    assert_eq!(card2.rejected.count, 0);
    assert_eq!(card2.lights, LightsState::Local);
    {
        let conn = rusqlite::Connection::open(&env.db_path).expect("SQLite öffnen");
        let rej_sets: i64 =
            conn.query_row("SELECT COUNT(*) FROM light_set WHERE rejected != 0", [], |r| r.get(0)).expect("count");
        let missing_sets: i64 = conn
            .query_row("SELECT COUNT(*) FROM light_set WHERE state = 'missing'", [], |r| r.get(0))
            .expect("count");
        assert_eq!(rej_sets, 0);
        assert_eq!(missing_sets, 0);
    }

    // Aussortiertes wieder anlegen, dann den ganzen Projektordner löschen.
    write_light(&proj.join("aussortiert/Bad_003.fit"), "M 8", "LP", 20.0, "2026-07-10T22:12:00");
    env.scan();
    assert_eq!(env.library.projects().expect("Scan 3")[0].rejected.count, 1);

    fs::remove_dir_all(&proj).expect("Projektordner löschen");
    env.scan();

    let card4 = &env.library.projects().expect("Scan 4")[0];
    assert_eq!(card4.exposure.count, 3);
    assert_eq!(card4.rejected.count, 0);
    assert_eq!(card4.lights, LightsState::Missing);
    {
        let conn = rusqlite::Connection::open(&env.db_path).expect("SQLite öffnen");
        let rej_sets: i64 =
            conn.query_row("SELECT COUNT(*) FROM light_set WHERE rejected != 0", [], |r| r.get(0)).expect("count");
        let missing_lights: i64 = conn
            .query_row("SELECT COUNT(*) FROM light_set WHERE state = 'missing' AND rejected = 0", [], |r| r.get(0))
            .expect("count");
        assert_eq!(rej_sets, 0);
        assert_eq!(missing_lights, 1);
    }
}

#[test]
fn project_status_transitions_reopening_archive_roundtrip_and_atomic_errors() {
    let env = TestEnv::new();
    let proj = env.lib_dir.join("Whirlpool");

    write_light(&proj.join("lights/L1.fit"), "M 51", "IRCUT", 20.0, "2026-12-05T21:00:00");
    write_light(&proj.join("lights/L2.fit"), "M 51", "IRCUT", 20.0, "2026-12-05T21:01:00");

    env.scan();
    let card0 = &env.library.projects().expect("Projekte")[0];
    let id = card0.id;
    assert_eq!(card0.status, ProjectStatus::Open);
    assert_eq!(card0.status_ms, None);
    assert_eq!(card0.reopened_ms, None);

    env.library.set_status(&[(id, ProjectStatus::Done)], 1_000).expect("Done setzen");
    let card_done = &env.library.projects().expect("Done")[0];
    assert_eq!(card_done.status, ProjectStatus::Done);
    assert_eq!(card_done.status_ms, Some(1_000));
    assert_eq!(card_done.reopened_ms, None);

    // Scan ohne Änderung lässt das Projekt abgeschlossen.
    let r_idle = env.scan();
    assert!(r_idle.reopened.is_empty());
    assert_eq!(env.library.project(id).expect("Detail").card.status, ProjectStatus::Done);

    // Verschieben ins Archiv und Zurückholen öffnet nicht.
    let arch_lights = env.arch_dir.join("Whirlpool/lights");
    fs::create_dir_all(&arch_lights).expect("Archivordner");
    fs::rename(proj.join("lights/L1.fit"), arch_lights.join("L1.fit")).expect("ins Archiv");
    let r_arch = env.scan();
    assert!(r_arch.reopened.is_empty());
    assert_eq!(r_arch.new_lights, 0);
    assert_eq!(env.library.projects().expect("Nach Archiv")[0].status, ProjectStatus::Done);

    fs::rename(arch_lights.join("L1.fit"), proj.join("lights/L1.fit")).expect("zurück");
    let r_back = env.scan();
    assert!(r_back.reopened.is_empty());
    assert_eq!(r_back.new_lights, 0);
    assert_eq!(env.library.projects().expect("Nach Zurück")[0].status, ProjectStatus::Done);

    // Neue Aufnahme öffnet das abgeschlossene Projekt wieder.
    write_light(&proj.join("lights/L3.fit"), "M 51", "IRCUT", 20.0, "2026-12-05T21:02:00");
    let r_new = env.scan();
    assert_eq!(r_new.new_lights, 1);
    assert_eq!(r_new.reopened, vec![id]);

    let reopened_card = env.library.project(id).expect("Detail wieder offen").card;
    assert_eq!(reopened_card.status, ProjectStatus::Open);
    assert_eq!(reopened_card.status_ms, Some(1_000));
    let reopened_ms = reopened_card.reopened_ms.expect("reopened_ms gesetzt");
    assert!(reopened_ms > 1_000);

    // Erneute Entscheidung vergisst reopened_ms.
    env.library.set_status(&[(id, ProjectStatus::Done)], reopened_ms).expect("erneut Done");
    let again_done = &env.library.projects().expect("Erneut Done")[0];
    assert_eq!(again_done.status, ProjectStatus::Done);
    assert_eq!(again_done.status_ms, Some(reopened_ms));
    assert_eq!(again_done.reopened_ms, None);

    // Unbekanntes Projekt in derselben Liste: `NotFound`, und nichts ändert sich.
    let err = env.library.set_status(&[(id, ProjectStatus::Open), (999_999, ProjectStatus::Open)], 2_000);
    assert!(matches!(err, Err(IndexError::NotFound(_))));
    let unchanged = &env.library.projects().expect("Unverändert")[0];
    assert_eq!(unchanged.status, ProjectStatus::Done);
    assert_eq!(unchanged.status_ms, Some(reopened_ms));
}

#[test]
fn cancelled_scan_after_inserting_lights_still_reopens_project_on_next_scan() {
    let env = TestEnv::new();
    let proj = env.lib_dir.join("M81");
    write_light(&proj.join("lights/L1.fit"), "M 81", "IRCUT", 20.0, "2026-11-10T22:00:00");

    env.scan();
    let id = env.library.projects().expect("Projekte")[0].id;
    env.library.set_status(&[(id, ProjectStatus::Done)], 1_000).expect("Done setzen");

    write_light(&proj.join("lights/L2.fit"), "M 81", "IRCUT", 20.0, "2026-11-10T22:01:00");

    // Erster Scan bricht beim Start von Finishing ab (nachdem L2 bereits in light und light_seen steht).
    let cancel = AtomicBool::new(false);
    let r_cancelled = env
        .library
        .scan(
            &ScanOptions::default(),
            &|progress| {
                if progress.phase == ScanPhase::Finishing {
                    cancel.store(true, Ordering::Relaxed);
                }
            },
            &cancel,
        )
        .expect("Abgebrochener Scan");
    assert!(r_cancelled.cancelled);
    assert!(r_cancelled.reopened.is_empty());
    let still_done = &env.library.projects().expect("Noch Done")[0];
    assert_eq!(still_done.status, ProjectStatus::Done);
    assert_eq!(still_done.reopened_ms, None);

    // Nächster vollständiger Scan öffnet das Projekt anhand von light_seen.first_ms.
    let r_complete = env.scan();
    assert!(!r_complete.cancelled);
    assert_eq!(r_complete.reopened, vec![id]);
    assert_eq!(r_complete.new_lights, 0);
    let reopened = &env.library.projects().expect("Geöffnet")[0];
    assert_eq!(reopened.status, ProjectStatus::Open);
    assert!(reopened.reopened_ms.is_some());
}

#[test]
fn new_root_marks_initial_lights_as_stock_and_quality_targets_new_handles_new_and_outdated() {
    let env = TestEnv::new();
    let proj = env.lib_dir.join("Pelican");
    write_light(&proj.join("lights/Stock_001.fit"), "IC 5070", "LP", 20.0, "2026-10-01T21:00:00");
    write_light(&proj.join("lights/Stock_002.fit"), "IC 5070", "LP", 20.0, "2026-10-01T21:01:00");

    let r1 = env.scan();
    assert_eq!(r1.new_lights, 0);
    {
        let conn = rusqlite::Connection::open(&env.db_path).expect("SQLite öffnen");
        let first_ms: i64 = conn
            .query_row("SELECT first_ms FROM light_seen WHERE file_name = 'Stock_001.fit'", [], |r| r.get(0))
            .expect("first_ms lesen");
        assert_eq!(first_ms, 0);
        let null_roots: i64 = conn
            .query_row("SELECT COUNT(*) FROM root WHERE scanned_ms IS NULL", [], |r| r.get(0))
            .expect("scanned_ms prüfen");
        assert_eq!(null_roots, 0);
    }

    let version = astro_quality::QUALITY_VERSION;
    assert!(env.library.quality_targets(QualityScope::New, version).expect("New leer").is_empty());
    assert_eq!(env.library.quality_targets(QualityScope::All, version).expect("All").len(), 2);

    // Später hinzugefügte Datei gilt als neu und erscheint in QualityScope::New.
    let fresh_path = proj.join("lights/Fresh_001.fit");
    write_light(&fresh_path, "IC 5070", "LP", 20.0, "2026-10-02T21:00:00");
    let r2 = env.scan();
    assert_eq!(r2.new_lights, 1);

    let targets_new = env.library.quality_targets(QualityScope::New, version).expect("New 1");
    assert_eq!(targets_new.len(), 1);
    assert_eq!(targets_new[0].file_name, "Fresh_001.fit");

    // Mit aktueller Fassung gemessen -> weg aus New.
    let fresh_size = fs::metadata(&fresh_path).expect("Größe").len();
    let q = sample_quality();
    env.library.store_quality("Fresh_001.fit", fresh_size, version, 10, Ok(&q)).expect("aktuell speichern");
    assert!(env.library.quality_targets(QualityScope::New, version).expect("New gemessen").is_empty());

    // Mit älterer Fassung gespeichert -> erscheint wieder in New (und Bestandsdatei mit älterer Fassung auch,
    // sortiert nach first_ms absteigend).
    let stock_size = fs::metadata(proj.join("lights/Stock_001.fit")).expect("Größe Stock").len();
    env.library.store_quality("Fresh_001.fit", fresh_size, version - 1, 10, Ok(&q)).expect("alt speichern");
    env.library
        .store_quality("Stock_001.fit", stock_size, version - 1, 10, Ok(&q))
        .expect("alt Stock speichern");

    let outdated = env.library.quality_targets(QualityScope::New, version).expect("New veraltet");
    assert_eq!(outdated.len(), 2);
    assert_eq!(outdated[0].file_name, "Fresh_001.fit");
    assert_eq!(outdated[1].file_name, "Stock_001.fit");
}

#[test]
fn known_lights_reports_all_places_precedence_gone_and_offline_archive() {
    let env = TestEnv::new();
    let proj_lib = env.lib_dir.join("Andromeda");
    let proj_arch = env.arch_dir.join("Andromeda");

    let lib_only = proj_lib.join("lights/LibOnly.fit");
    let arch_only = proj_arch.join("lights/ArchOnly.fit");
    let rej_only = proj_lib.join("aussortiert/RejOnly.fit");
    let gone_file = proj_lib.join("lights/GoneFile.fit");
    let lib_and_arch = proj_lib.join("lights/LibAndArch.fit");
    let arch_and_rej = proj_arch.join("lights/ArchAndRej.fit");

    write_light(&lib_only, "M 31", "IRCUT", 20.0, "2026-10-08T22:00:00");
    write_light(&arch_only, "M 31", "IRCUT", 20.0, "2026-10-08T22:01:00");
    write_light(&rej_only, "M 31", "IRCUT", 20.0, "2026-10-08T22:02:00");
    write_light(&gone_file, "M 31", "IRCUT", 20.0, "2026-10-08T22:03:00");
    write_light(&lib_and_arch, "M 31", "IRCUT", 20.0, "2026-10-08T22:04:00");
    copy_file(&lib_and_arch, &proj_arch.join("lights/LibAndArch.fit"));
    write_light(&arch_and_rej, "M 31", "IRCUT", 20.0, "2026-10-08T22:05:00");
    copy_file(&arch_and_rej, &proj_lib.join("aussortiert/ArchAndRej.fit"));

    let size_of = |p: &Path| fs::metadata(p).expect("Größe").len();
    let sizes = (
        size_of(&lib_only),
        size_of(&arch_only),
        size_of(&rej_only),
        size_of(&gone_file),
        size_of(&lib_and_arch),
        size_of(&arch_and_rej),
    );

    env.scan();
    let proj_id = env.library.projects().expect("Projekte")[0].id;

    // Einzelne Datei löschen -> wird zu Gone.
    fs::remove_file(&gone_file).expect("GoneFile löschen");
    env.scan();

    let known = env.library.known_lights().expect("known_lights");
    assert_eq!(
        known.get(&("libonly.fit".into(), sizes.0)),
        Some(&KnownLight { place: LightPlace::Library, project_id: Some(proj_id) })
    );
    assert_eq!(
        known.get(&("archonly.fit".into(), sizes.1)),
        Some(&KnownLight { place: LightPlace::Archive, project_id: Some(proj_id) })
    );
    assert_eq!(
        known.get(&("rejonly.fit".into(), sizes.2)),
        Some(&KnownLight { place: LightPlace::Rejected, project_id: Some(proj_id) })
    );
    assert_eq!(
        known.get(&("gonefile.fit".into(), sizes.3)),
        Some(&KnownLight { place: LightPlace::Gone, project_id: None })
    );
    assert_eq!(
        known.get(&("libandarch.fit".into(), sizes.4)),
        Some(&KnownLight { place: LightPlace::Library, project_id: Some(proj_id) })
    );
    assert_eq!(
        known.get(&("archandrej.fit".into(), sizes.5)),
        Some(&KnownLight { place: LightPlace::Archive, project_id: Some(proj_id) })
    );

    // Archiv-Wurzel nicht erreichbar: Aufnahmen dort bleiben `Archive`.
    let hidden_arch = env._tmp.path().join("archiv_offline");
    fs::rename(&env.arch_dir, &hidden_arch).expect("Archiv umbenennen");
    let r_offline = env.scan();
    assert_eq!(r_offline.offline_roots, vec![env.arch_dir.clone()]);

    let known_offline = env.library.known_lights().expect("known_lights offline");
    assert_eq!(
        known_offline.get(&("archonly.fit".into(), sizes.1)),
        Some(&KnownLight { place: LightPlace::Archive, project_id: Some(proj_id) })
    );
    assert_eq!(
        known_offline.get(&("archandrej.fit".into(), sizes.5)),
        Some(&KnownLight { place: LightPlace::Archive, project_id: Some(proj_id) })
    );

    fs::rename(&hidden_arch, &env.arch_dir).expect("Archiv zurückbenennen");
}

#[test]
fn wrong_site_is_corrected_from_same_night_while_near_and_single_site_nights_remain() {
    let env = TestEnv::new();
    let good_site = (50.0, 10.0);
    let bad_site = (5.0, -40.0);
    let near_site = (50.1, 10.1);
    let (ra, dec) = (344.500005, 62.787778);

    // Nacht 2026-12-06: 6 richtige in Projekt "Haupt", 2 falsche in "Falsch", 2 nahe in "Nah".
    for i in 1..=6 {
        write_light_spec(
            &env.lib_dir.join(format!("Haupt/lights/H_{i:02}.fit")),
            &LightSpec {
                object: "C 9",
                filter: "LP",
                exptime: 20.0,
                date_obs: &format!("2026-12-06T21:0{i}:00"),
                ra,
                dec,
                site: good_site,
            },
        );
    }
    let test_times = ["2026-12-06T21:00:00", "2026-12-06T21:00:20"];
    for (i, time) in test_times.iter().enumerate() {
        write_light_spec(
            &env.lib_dir.join(format!("Falsch/lights/W_{i:02}.fit")),
            &LightSpec {
                object: "C 9",
                filter: "LP",
                exptime: 20.0,
                date_obs: time,
                ra,
                dec,
                site: bad_site,
            },
        );
        write_light_spec(
            &env.lib_dir.join(format!("Nah/lights/N_{i:02}.fit")),
            &LightSpec {
                object: "C 9",
                filter: "LP",
                exptime: 20.0,
                date_obs: time,
                ra,
                dec,
                site: near_site,
            },
        );
    }

    // Nacht 2026-12-07: nur ein (falscher) Ort -> bleibt unverändert.
    for (i, time) in ["2026-12-07T21:00:00", "2026-12-07T21:00:20"].iter().enumerate() {
        write_light_spec(
            &env.lib_dir.join(format!("Allein/lights/S_{i:02}.fit")),
            &LightSpec {
                object: "C 9",
                filter: "LP",
                exptime: 20.0,
                date_obs: time,
                ra,
                dec,
                site: bad_site,
            },
        );
    }

    env.scan();
    let cards = env.library.projects().expect("Projekte");
    let find_id = |name: &str| cards.iter().find(|p| p.name == name).expect(name).id;
    let falsch_id = find_id("Falsch");
    let nah_id = find_id("Nah");
    let allein_id = find_id("Allein");

    let expected_good_alts: Vec<f64> = test_times
        .iter()
        .map(|t| {
            let ms = astro_night::parse_utc(t).expect("Zeit");
            astro_night::sky_at(
                astro_night::Equatorial { ra, dec },
                ms,
                astro_night::Site::new(good_site.0, good_site.1),
            )
            .target_altitude
            .expect("Höhe")
        })
        .collect();
    let expected_min = expected_good_alts[0].min(expected_good_alts[1]);
    let expected_max = expected_good_alts[0].max(expected_good_alts[1]);

    // Projekt "Falsch": 2 berichtigt, Höhe entspricht dem richtigen Ort auf 0,01°.
    let detail_falsch = env.library.project(falsch_id).expect("Detail Falsch");
    let sky_falsch = detail_falsch.sessions[0].sky.as_ref().expect("Sky Falsch");
    assert_eq!(sky_falsch.site_corrected, 2);
    assert!((sky_falsch.altitude_min.expect("min") - expected_min).abs() < 0.01);
    assert!((sky_falsch.altitude_max.expect("max") - expected_max).abs() < 0.01);

    let chart_falsch = env.library.night_chart(falsch_id, "2026-12-06").expect("Chart Falsch");
    assert_eq!(chart_falsch.site_corrected, 2);
    let expected_twilight =
        astro_night::twilight("2026-12-06", astro_night::Site::new(good_site.0, good_site.1).expect("Site"));
    assert_eq!(chart_falsch.twilight, expected_twilight);
    let first_point = chart_falsch.curve.first().expect("Kurvenpunkt");
    let expected_alt = astro_night::sky_at(
        astro_night::Equatorial { ra, dec },
        first_point.unix_ms,
        astro_night::Site::new(good_site.0, good_site.1),
    )
    .target_altitude
    .expect("Kurvenhöhe");
    assert!((first_point.target_altitude - expected_alt).abs() < 0.01);

    // Naher Ort wird nicht ersetzt.
    let detail_nah = env.library.project(nah_id).expect("Detail Nah");
    assert_eq!(detail_nah.sessions[0].sky.as_ref().expect("Sky Nah").site_corrected, 0);
    let chart_nah = env.library.night_chart(nah_id, "2026-12-06").expect("Chart Nah");
    assert_eq!(chart_nah.site_corrected, 0);

    // Nacht mit nur einem (falschen) Ort bleibt unverändert.
    let detail_allein = env.library.project(allein_id).expect("Detail Allein");
    let sky_allein = detail_allein.sessions[0].sky.as_ref().expect("Sky Allein");
    assert_eq!(sky_allein.site_corrected, 0);
    let expected_bad_alts: Vec<f64> = ["2026-12-07T21:00:00", "2026-12-07T21:00:20"]
        .iter()
        .map(|t| {
            astro_night::sky_at(
                astro_night::Equatorial { ra, dec },
                astro_night::parse_utc(t).expect("Zeit"),
                astro_night::Site::new(bad_site.0, bad_site.1),
            )
            .target_altitude
            .expect("falsche Höhe")
        })
        .collect();
    let expected_bad_min = expected_bad_alts[0].min(expected_bad_alts[1]);
    assert!((sky_allein.altitude_min.expect("min") - expected_bad_min).abs() < 0.01);
    let chart_allein = env.library.night_chart(allein_id, "2026-12-07").expect("Chart Allein");
    assert_eq!(chart_allein.site_corrected, 0);
    assert_eq!(
        chart_allein.twilight,
        astro_night::twilight("2026-12-07", astro_night::Site::new(bad_site.0, bad_site.1).expect("Site"))
    );

    // Statistik rechnet ebenfalls mit dem berichtigten Ort (10 Aufnahmen in Nacht 1 im Dunkeln,
    // die 2 unberichtigten in Nacht 2 bei 5° N / 40° W liegen um 21 UTC in der Dämmerung).
    let stats = env.library.statistics().expect("Statistik");
    assert_eq!(stats.exposure.count, 12);
    let dark_entry = stats
        .sky
        .darkness
        .iter()
        .find(|d| d.darkness == astro_night::Darkness::Dark)
        .expect("dunkle Aufnahmen");
    assert_eq!(dark_entry.exposure.count, 10);
}

#[test]
fn quality_counts_deduplicates_excludes_rejected_and_errors_and_respects_reachability() {
    let env = TestEnv::new();
    let proj_a = env.lib_dir.join("ProjektA");
    let arch_a = env.arch_dir.join("ProjektA");
    let proj_b = env.lib_dir.join("ProjektB");

    // A1: doppelt (Bibliothek + Archiv), aktuell gemessen -> 1x total, 1x measured.
    let a1 = proj_a.join("lights/A1.fit");
    write_light(&a1, "M 31", "IRCUT", 20.0, "2026-10-08T22:00:00");
    copy_file(&a1, &arch_a.join("lights/A1.fit"));

    // A2: aktuell gemessen, aber mit Fehler -> 1x total, 1x measured.
    let a2 = proj_a.join("lights/A2.fit");
    write_light(&a2, "M 31", "IRCUT", 20.0, "2026-10-08T22:01:00");

    // A3: mit älterer Fassung gemessen, erreichbar -> 1x total, 1x pending.
    let a3 = proj_a.join("lights/A3.fit");
    write_light(&a3, "M 31", "IRCUT", 20.0, "2026-10-08T22:02:00");

    // A4: in Projekt A aussortiert, in Projekt B normal -> zählt 1x über Projekt B (pending).
    let a4 = proj_b.join("lights/A4.fit");
    write_light(&a4, "M 33", "IRCUT", 20.0, "2026-10-08T22:03:00");
    copy_file(&a4, &proj_a.join("aussortiert/A4.fit"));

    // A5: in Projekt A im Archiv und gleichzeitig in aussortiert -> zählt nicht.
    let a5 = proj_a.join("aussortiert/A5.fit");
    write_light(&a5, "M 31", "IRCUT", 20.0, "2026-10-08T22:04:00");
    copy_file(&a5, &arch_a.join("lights/A5.fit"));

    // Kaputte Datei (`light.error IS NOT NULL`) -> zählt nicht.
    fs::write(proj_a.join("lights/kaputt.fit"), b"kein FITS").expect("kaputt schreiben");

    // Nur im Archiv, ungemessen -> pending solange Archiv erreichbar.
    write_light(&arch_a.join("lights/ArchOnly.fit"), "M 31", "IRCUT", 20.0, "2026-10-08T22:05:00");

    env.scan();

    let version = astro_quality::QUALITY_VERSION;
    let q = sample_quality();
    let size_of = |p: &Path| fs::metadata(p).expect("Größe").len();
    env.library.store_quality("A1.fit", size_of(&a1), version, 1, Ok(&q)).expect("A1");
    env.library.store_quality("A2.fit", size_of(&a2), version, 1, Err("nicht messbar")).expect("A2");
    env.library.store_quality("A3.fit", size_of(&a3), version - 1, 1, Ok(&q)).expect("A3");

    assert_eq!(
        env.library.quality_counts(version).expect("Counts online"),
        QualityCounts { total: 5, measured: 2, pending: 3 }
    );

    // Archiv offline: `ArchOnly.fit` ist nicht mehr erreichbar, zählt aber weiter in `total`.
    let hidden_arch = env._tmp.path().join("archiv_weg");
    fs::rename(&env.arch_dir, &hidden_arch).expect("Archiv umbenennen");
    env.scan();

    assert_eq!(
        env.library.quality_counts(version).expect("Counts offline"),
        QualityCounts { total: 5, measured: 2, pending: 2 }
    );

    fs::rename(&hidden_arch, &env.arch_dir).expect("Archiv zurückbenennen");
}
