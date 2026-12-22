//! Integrationstests für `astro-import`: Gerät lesen, Zuordnung gegen einen echten Index, Zielwahl.

use astro_import::{
    ArchivedFiles, Device, DeviceKind, ImportError, ImportTarget, ObjectNames, ResolvedObject, assign::NoNames,
    read_device, suggest, target_for_folder, target_for_free_folder, target_for_project,
};
use astro_index::model::{RootConfig, RootRole};
use astro_index::rules::normalize_code;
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
    let padded_header = data.len().div_ceil(2880) * 2880;
    data.resize(padded_header, b' ');

    let pixel_bytes = width as usize * height as usize * channels as usize * 2;
    let padded_pixels = pixel_bytes.div_ceil(2880) * 2880;
    data.resize(data.len() + padded_pixels, 0u8);

    fs::write(path, data).expect("FITS schreiben");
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

fn write_bytes(path: &Path, len: usize) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("Elternordner anlegen");
    }
    fs::write(path, vec![0u8; len]).expect("Datei schreiben");
}

struct TestCatalog;

impl ObjectNames for TestCatalog {
    fn resolve(&self, code: &str) -> Option<ResolvedObject> {
        match normalize_code(code).as_str() {
            "C9" | "SH2-155" => Some(ResolvedObject {
                id: "sh2:155".into(),
                code: "Sh2-155".into(),
                name: Some("Höhlennebel".into()),
            }),
            "NGC6960" => Some(ResolvedObject {
                id: "ngc:6960".into(),
                code: "NGC 6960".into(),
                name: Some("Westlicher Cirrusnebel".into()),
            }),
            "NGC2237" | "NGC2244" => Some(ResolvedObject {
                id: "ngc:2244".into(),
                code: "NGC 2244".into(),
                name: Some("Rosettennebel".into()),
            }),
            "M31" | "NGC224" => Some(ResolvedObject {
                id: "ngc:224".into(),
                code: "M 31".into(),
                name: Some("Andromedagalaxie".into()),
            }),
            "C20" | "NGC7000" => Some(ResolvedObject {
                id: "ngc:7000".into(),
                code: "NGC 7000".into(),
                name: Some("Nordamerikanebel".into()),
            }),
            "M100" => Some(ResolvedObject { id: "ngc:4321".into(), code: "M 100".into(), name: None }),
            "REGULUS" => Some(ResolvedObject {
                id: "star:regulus".into(),
                code: "Regulus".into(),
                name: Some("Regulus".into()),
            }),
            _ => None,
        }
    }
}

fn fake_device(kind: DeviceKind, root: PathBuf) -> Device {
    Device {
        kind,
        root,
        label: kind.name().into(),
        volume: r"\\?\Volume{test}\".into(),
        total_bytes: 64 << 30,
        free_bytes: 32 << 30,
    }
}

struct TestEnv {
    _tmp: TempDir,
    lib_dir: PathBuf,
    arch_dir: PathBuf,
    dev_dir: PathBuf,
    library: Library,
}

impl TestEnv {
    fn new() -> Self {
        let tmp = TempDir::new().expect("TempDir anlegen");
        let lib_dir = tmp.path().join("bibliothek");
        let arch_dir = tmp.path().join("archiv");
        let dev_dir = tmp.path().join("seestar");
        let db_path = tmp.path().join("db").join("index.db");
        fs::create_dir_all(&lib_dir).expect("bibliothek anlegen");
        fs::create_dir_all(&arch_dir).expect("archiv anlegen");
        fs::create_dir_all(dev_dir.join("MyWorks")).expect("MyWorks anlegen");

        let library = Library::open(&db_path).expect("Index öffnen");
        library
            .set_roots(&[
                RootConfig { path: lib_dir.clone(), role: RootRole::Library },
                RootConfig { path: arch_dir.clone(), role: RootRole::Archive },
            ])
            .expect("Wurzeln setzen");

        TestEnv { _tmp: tmp, lib_dir, arch_dir, dev_dir, library }
    }

    fn scan(&self) {
        let cancel = AtomicBool::new(false);
        self.library.scan(&ScanOptions::default(), &|_| {}, &cancel).expect("Scan ausführen");
    }

    fn read_device(&self) -> astro_import::DeviceContent {
        let cancel = AtomicBool::new(false);
        let device = fake_device(DeviceKind::Seestar, self.dev_dir.clone());
        read_device(&device, &cancel).expect("Gerät lesen")
    }

    fn works(&self, rel: &str) -> PathBuf {
        self.dev_dir.join("MyWorks").join(rel)
    }
}

#[test]
fn t01_read_device_finds_lights_previews_issues_and_errors() {
    let env = TestEnv::new();

    // C 9: gestackte Vorschaubilder (jüngstes nach Zeit im Namen gewinnt gegen größere Stack-Zahl und _thn).
    write_bytes(&env.works("C 9/Stacked_674_C 9_20.0s_LP_20261206-220000.jpg"), 32);
    write_bytes(&env.works("C 9/Stacked_100_C 9_20.0s_LP_20261207-012933.jpg"), 32);
    write_bytes(&env.works("C 9/Stacked_999_C 9_20.0s_LP_20261208-010000_thn.jpg"), 32);
    write_bytes(&env.works("C 9/Stacked_999_C 9_20.0s_LP_20261209-010000.fit"), 5760);

    // C 9_sub: zwei Filter, JPG/Thumbnail und eine unvollständige Datei (100 Bytes).
    write_bytes(&env.works("C 9_sub/Light_C 9_20.0s_LP_20261206-191545.fit"), 5760);
    write_bytes(&env.works("C 9_sub/Light_C 9_20.0s_LP_20261206-191545.jpg"), 32);
    write_bytes(&env.works("C 9_sub/Light_C 9_20.0s_LP_20261206-191545_thn.jpg"), 32);
    write_bytes(&env.works("C 9_sub/Light_C 9_30.0s_IRCUT_20261205-201010.fit"), 2880);
    write_bytes(&env.works("C 9_sub/Light_C 9_20.0s_LP_20261206-192000.fit"), 100);

    // NGC 6960_mosaic_sub: kein Nachbarordner -> fällt auf jüngstes Light_*.jpg im Ordner zurück.
    write_bytes(&env.works("NGC 6960_mosaic_sub/Light_mosaic_NGC 6960_20.0s_LP_20260907-233015.fit"), 5760);
    write_bytes(&env.works("NGC 6960_mosaic_sub/Light_mosaic_NGC 6960_20.0s_LP_20260907-233015.jpg"), 32);
    write_bytes(&env.works("NGC 6960_mosaic_sub/Light_mosaic_NGC 6960_20.0s_LP_20260907-234500_thn.jpg"), 32);

    // SH2-155_sub: ohne Vorschaubild.
    write_bytes(&env.works("SH2-155_sub/Light_SH2-155_30.0s_IRCUT_20261205-215501.fit"), 5760);

    // Übersprungene Ordner: Videos, reine JPGs, leer.
    write_bytes(&env.works("Solar_video/2026-08-12-192001-Solar-timelapse.mp4"), 500);
    write_bytes(&env.works("MilkyWay_sub/20260911-012233.jpg"), 32);
    write_bytes(&env.works("MilkyWay_sub/20260911-012233_thn.jpg"), 32);
    fs::create_dir_all(env.works("M 45_sub")).expect("leeren Ordner anlegen");

    let content = env.read_device();
    assert_eq!(content.folders.len(), 3);
    assert_eq!(content.folders[0].path, env.works("C 9_sub"));
    assert_eq!(content.folders[1].path, env.works("NGC 6960_mosaic_sub"));
    assert_eq!(content.folders[2].path, env.works("SH2-155_sub"));

    assert_eq!(content.folders[0].lights.len(), 2);
    assert_eq!(content.folders[0].lights[0].name.filter, "LP");
    assert_eq!(content.folders[0].lights[1].name.filter, "IRCUT");
    assert_eq!(content.folders[0].preview, Some(env.works("C 9/Stacked_100_C 9_20.0s_LP_20261207-012933.jpg")));

    assert_eq!(content.folders[1].lights.len(), 1);
    assert!(content.folders[1].lights[0].name.mosaic);
    assert_eq!(
        content.folders[1].preview,
        Some(env.works("NGC 6960_mosaic_sub/Light_mosaic_NGC 6960_20.0s_LP_20260907-233015.jpg"))
    );

    assert_eq!(content.folders[2].lights.len(), 1);
    assert_eq!(content.folders[2].preview, None);

    assert_eq!(content.issues.len(), 1);
    assert!(content.issues[0].contains("100"), "unerwartete Meldung: {}", content.issues[0]);

    // Fehlendes MyWorks -> Device.
    let no_works = env._tmp.path().join("ohne_myworks");
    fs::create_dir_all(&no_works).expect("Ordner anlegen");
    let cancel = AtomicBool::new(false);
    assert!(matches!(
        read_device(&fake_device(DeviceKind::Seestar, no_works), &cancel),
        Err(ImportError::Device { .. })
    ));

    // Gesetztes cancel -> Cancelled.
    cancel.store(true, Ordering::Relaxed);
    assert!(matches!(
        read_device(&fake_device(DeviceKind::Seestar, env.dev_dir.clone()), &cancel),
        Err(ImportError::Cancelled)
    ));
}

#[test]
fn t02_suggest_with_empty_library_creates_expected_new_folders() {
    let env = TestEnv::new();
    env.scan();

    write_bytes(&env.works("C 9_sub/Light_C 9_20.0s_LP_20261206-191545.fit"), 5760);
    write_bytes(&env.works("C 9_sub/Light_C 9_10.0s_LP_20261206-192000.fit"), 2880);
    write_bytes(&env.works("NGC 6960_mosaic_sub/Light_mosaic_NGC 6960_20.0s_LP_20260907-233015.fit"), 5760);
    write_bytes(&env.works("M 100_sub/Light_M 100_30.0s_IRCUT_20261110-030000.fit"), 5760);

    let content = env.read_device();
    let groups = suggest(&env.library, &TestCatalog, &content).expect("suggest");
    assert_eq!(groups.len(), 3);

    let c9 = groups.iter().find(|g| g.key == "c 9_sub|lp").expect("C 9");
    assert_eq!(c9.name, "Höhlennebel");
    assert_eq!(c9.code, "Sh2-155");
    assert_eq!(c9.new_count, 2);
    assert_eq!(c9.new_bytes, 5760 + 2880);
    assert!((c9.new_seconds - 30.0).abs() < 1e-9);
    assert_eq!(c9.exposures, [10.0, 20.0]);
    assert_eq!(c9.nights, ["2026-12-06"]);
    assert_eq!(
        c9.target,
        ImportTarget::NewFolder {
            folder: "Hoehlennebel_Sh2-155".into(),
            lights_dir: env.lib_dir.join("Hoehlennebel_Sh2-155").join("lights"),
            other_filter: false,
        }
    );

    let m100 = groups.iter().find(|g| g.key == "m 100_sub|ircut").expect("M 100");
    assert_eq!(m100.name, "M 100");
    assert_eq!(m100.code, "M 100");
    assert_eq!(m100.nights, ["2026-11-09"]);
    assert_eq!(
        m100.target,
        ImportTarget::NewFolder {
            folder: "M100".into(),
            lights_dir: env.lib_dir.join("M100").join("lights"),
            other_filter: false,
        }
    );

    let cirrus = groups.iter().find(|g| g.key == "ngc 6960_mosaic_sub|lp").expect("Cirrus");
    assert!(cirrus.mosaic);
    assert_eq!(
        cirrus.target,
        ImportTarget::NewFolder {
            folder: "WestlicherCirrusnebel_NGC6960_Mosaik".into(),
            lights_dir: env.lib_dir.join("WestlicherCirrusnebel_NGC6960_Mosaik").join("lights"),
            other_filter: false,
        }
    );
}

#[test]
fn t03_suggest_matches_alias_code_and_separates_other_filter() {
    let env = TestEnv::new();

    // Bestehendes LP-Projekt mit C 9 und einem kleinen IRCUT-Ausreißer.
    for i in 1..=3 {
        write_light(
            &env.lib_dir.join(format!("Hoehlennebel/lights/Light_C 9_20.0s_LP_20261201-21000{i}.fit")),
            "C 9",
            "LP",
            20.0,
            &format!("2026-12-01T20:00:0{i}"),
            344.2,
            62.6,
        );
    }
    write_light(
        &env.lib_dir.join("Hoehlennebel/lights/Light_C 9_10.0s_IRCUT_20261201-210500.fit"),
        "C 9",
        "IRCUT",
        10.0,
        "2026-12-01T20:05:00",
        344.2,
        62.6,
    );

    // Bestehendes IRCUT-Projekt für NGC 2237 (Rosettennebel).
    write_light(
        &env.lib_dir.join("Rosette_Breitband/lights/Light_NGC 2237_20.0s_IRCUT_20261201-220000.fit"),
        "NGC 2237",
        "IRCUT",
        20.0,
        "2026-12-01T21:00:00",
        97.97,
        4.95,
    );
    env.scan();

    let cave_id = env
        .library
        .projects()
        .expect("Projekte")
        .into_iter()
        .find(|p| p.name == "Hoehlennebel")
        .expect("Hoehlennebel")
        .id;

    // Gerät liefert SH2-155 (Alias für C 9) mit LP und IRCUT sowie NGC 2244 (Alias für NGC 2237) mit LP.
    write_bytes(&env.works("SH2-155_sub/Light_SH2-155_20.0s_LP_20261206-210000.fit"), 5760);
    write_bytes(&env.works("SH2-155_sub/Light_SH2-155_30.0s_IRCUT_20261206-220000.fit"), 5760);
    write_bytes(&env.works("NGC 2244_sub/Light_NGC 2244_20.0s_LP_20261206-230000.fit"), 5760);

    let content = env.read_device();
    let groups = suggest(&env.library, &TestCatalog, &content).expect("suggest");

    let sh_lp = groups.iter().find(|g| g.key == "sh2-155_sub|lp").expect("sh2 lp");
    assert_eq!(
        sh_lp.target,
        ImportTarget::Project {
            project_id: cave_id,
            folder: "Hoehlennebel".into(),
            lights_dir: env.lib_dir.join("Hoehlennebel").join("lights"),
            archived_count: 0,
            archived_bytes: 0,
            archived: vec![],
        }
    );

    let sh_ircut = groups.iter().find(|g| g.key == "sh2-155_sub|ircut").expect("sh2 ircut");
    assert_eq!(
        sh_ircut.target,
        ImportTarget::NewFolder {
            folder: "Hoehlennebel_Sh2-155_Breitband".into(),
            lights_dir: env.lib_dir.join("Hoehlennebel_Sh2-155_Breitband").join("lights"),
            other_filter: true,
        }
    );

    let ros_lp = groups.iter().find(|g| g.key == "ngc 2244_sub|lp").expect("ros lp");
    assert_eq!(
        ros_lp.target,
        ImportTarget::NewFolder {
            folder: "Rosettennebel_NGC2244_Dualband".into(),
            lights_dir: env.lib_dir.join("Rosettennebel_NGC2244_Dualband").join("lights"),
            other_filter: true,
        }
    );
}

#[test]
fn t04_suggest_separates_mosaic_from_normal_projects() {
    let env = TestEnv::new();

    write_light(
        &env.lib_dir.join("Cirrus_Normal/lights/Light_NGC 6960_20.0s_LP_20260901-220000.fit"),
        "NGC 6960",
        "LP",
        20.0,
        "2026-09-01T20:00:00",
        311.4,
        30.7,
    );
    write_light(
        &env.lib_dir.join("Rosette_Mosaik/lights/Light_mosaic_NGC 2244_20.0s_LP_20260902-220000.fit"),
        "NGC 2244",
        "LP",
        20.0,
        "2026-09-02T20:00:00",
        97.97,
        4.95,
    );
    env.scan();

    let projects = env.library.projects().expect("Projekte");
    let cirrus_id = projects.iter().find(|p| p.name == "Cirrus_Normal").expect("Cirrus").id;
    let rosette_id = projects.iter().find(|p| p.name == "Rosette_Mosaik").expect("Rosette").id;

    write_bytes(&env.works("NGC 6960_mosaic_sub/Light_mosaic_NGC 6960_20.0s_LP_20260907-233015.fit"), 5760);
    write_bytes(&env.works("NGC 6960_sub/Light_NGC 6960_20.0s_LP_20260908-220000.fit"), 5760);
    write_bytes(&env.works("NGC 2244_sub/Light_NGC 2244_20.0s_LP_20260908-221000.fit"), 5760);
    write_bytes(&env.works("NGC 2244_mosaic_sub/Light_mosaic_NGC 2244_20.0s_LP_20260908-222000.fit"), 5760);

    let content = env.read_device();
    let groups = suggest(&env.library, &TestCatalog, &content).expect("suggest");

    let cirrus_mosaic = groups.iter().find(|g| g.key == "ngc 6960_mosaic_sub|lp").expect("cirrus mosaic");
    assert_eq!(
        cirrus_mosaic.target,
        ImportTarget::NewFolder {
            folder: "WestlicherCirrusnebel_NGC6960_Mosaik".into(),
            lights_dir: env.lib_dir.join("WestlicherCirrusnebel_NGC6960_Mosaik").join("lights"),
            other_filter: false,
        }
    );

    let cirrus_normal = groups.iter().find(|g| g.key == "ngc 6960_sub|lp").expect("cirrus normal");
    assert!(matches!(cirrus_normal.target, ImportTarget::Project { project_id, .. } if project_id == cirrus_id));

    let ros_normal = groups.iter().find(|g| g.key == "ngc 2244_sub|lp").expect("rosette normal");
    assert_eq!(
        ros_normal.target,
        ImportTarget::NewFolder {
            folder: "Rosettennebel_NGC2244".into(),
            lights_dir: env.lib_dir.join("Rosettennebel_NGC2244").join("lights"),
            other_filter: false,
        }
    );

    let ros_mosaic = groups.iter().find(|g| g.key == "ngc 2244_mosaic_sub|lp").expect("rosette mosaic");
    assert!(matches!(ros_mosaic.target, ImportTarget::Project { project_id, .. } if project_id == rosette_id));
}

#[test]
fn t05_suggest_classifies_known_rejected_gone_and_different_size() {
    let env = TestEnv::new();

    let f_lib = env.lib_dir.join("Hoehlennebel/lights/Light_C 9_20.0s_LP_20261206-190001.fit");
    let f_gone = env.lib_dir.join("Hoehlennebel/lights/Light_C 9_20.0s_LP_20261206-190002.fit");
    let f_rej = env.lib_dir.join("Hoehlennebel/aussortiert/Light_C 9_20.0s_LP_20261206-190003.fit");
    let f_arch = env.arch_dir.join("Hoehlennebel/lights/Light_C 9_20.0s_LP_20261206-190004.fit");
    let f_size = env.lib_dir.join("Hoehlennebel/lights/Light_C 9_20.0s_LP_20261206-190005.fit");

    write_light(&f_lib, "C 9", "LP", 20.0, "2026-12-06T18:00:01", 344.2, 62.6);
    write_light(&f_gone, "C 9", "LP", 20.0, "2026-12-06T18:00:02", 344.2, 62.6);
    write_light(&f_rej, "C 9", "LP", 20.0, "2026-12-06T18:00:03", 344.2, 62.6);
    write_light(&f_arch, "C 9", "LP", 20.0, "2026-12-06T18:00:04", 344.2, 62.6);
    write_light(&f_size, "C 9", "LP", 20.0, "2026-12-06T18:00:05", 344.2, 62.6);
    env.scan();

    // Eine einzelne Datei entfernen, damit sie im Index als gelöscht (Gone) gilt.
    fs::remove_file(&f_gone).expect("Datei entfernen");
    env.scan();

    let known_size = fs::metadata(&f_lib).expect("Größe").len() as usize;
    let other_size = known_size + 2880;

    write_bytes(&env.works("C 9_sub/Light_C 9_20.0s_LP_20261206-190001.fit"), known_size);
    write_bytes(&env.works("C 9_sub/Light_C 9_20.0s_LP_20261206-190002.fit"), known_size);
    write_bytes(&env.works("C 9_sub/Light_C 9_20.0s_LP_20261206-190003.fit"), known_size);
    write_bytes(&env.works("C 9_sub/Light_C 9_20.0s_LP_20261206-190004.fit"), known_size);
    write_bytes(&env.works("C 9_sub/Light_C 9_20.0s_LP_20261206-190005.fit"), other_size);
    write_bytes(&env.works("C 9_sub/Light_C 9_20.0s_LP_20261206-190006.fit"), known_size);

    let content = env.read_device();
    let groups = suggest(&env.library, &TestCatalog, &content).expect("suggest");
    assert_eq!(groups.len(), 1);
    let g = &groups[0];

    assert_eq!(g.known_count, 3);
    assert_eq!(g.gone_count, 1);
    assert_eq!(g.gone_bytes, known_size as u64);
    assert_eq!(g.gone_files, ["Light_C 9_20.0s_LP_20261206-190002.fit"]);
    assert_eq!(g.new_count, 2);
    assert_eq!(g.new_bytes, (other_size + known_size) as u64);
    assert_eq!(
        g.new_files,
        [
            "Light_C 9_20.0s_LP_20261206-190005.fit",
            "Light_C 9_20.0s_LP_20261206-190006.fit",
        ]
    );
}

#[test]
fn t06_suggest_archive_only_project_and_partial_library_overlap() {
    let env = TestEnv::new();

    let arch_1 = env.arch_dir.join("Andromeda_Archiv/lights/Light_M 31_20.0s_IRCUT_20261008-220001.fit");
    let arch_2 = env.arch_dir.join("Andromeda_Archiv/lights/Light_M 31_20.0s_IRCUT_20261008-220002.fit");
    let arch_3 = env.arch_dir.join("Andromeda_Archiv/lights/Light_M 31_20.0s_IRCUT_20261008-220003.fit");
    write_light(&arch_1, "M 31", "IRCUT", 20.0, "2026-10-08T20:00:01", 10.68, 41.27);
    write_light(&arch_2, "M 31", "IRCUT", 20.0, "2026-10-08T20:00:02", 10.68, 41.27);
    write_light(&arch_3, "M 31", "IRCUT", 20.0, "2026-10-08T20:00:03", 10.68, 41.27);
    let file_size = fs::metadata(&arch_1).expect("Größe").len();
    env.scan();

    let arch_set_id = env
        .library
        .light_set_files()
        .expect("light_sets")
        .into_iter()
        .find(|ls| ls.root_role == RootRole::Archive)
        .expect("Archiv-Ordner")
        .light_set_id;

    write_bytes(&env.works("M 31_sub/Light_M 31_20.0s_IRCUT_20261206-210000.fit"), 5760);
    let content = env.read_device();

    // Teil A: Projekt liegt nur im Archiv -> Ziel trotzdem in der Bibliothek, alle 3 Dateien in archived_*.
    let groups_a = suggest(&env.library, &TestCatalog, &content).expect("suggest A");
    assert_eq!(groups_a.len(), 1);
    match &groups_a[0].target {
        ImportTarget::Project {
            folder,
            lights_dir,
            archived_count,
            archived_bytes,
            archived,
            ..
        } => {
            assert_eq!(folder, "Andromeda_Archiv");
            assert_eq!(lights_dir, &env.lib_dir.join("Andromeda_Archiv").join("lights"));
            assert_eq!(*archived_count, 3);
            assert_eq!(*archived_bytes, 3 * file_size);
            assert_eq!(
                *archived,
                [ArchivedFiles {
                    light_set_id: arch_set_id,
                    files: vec![
                        "Light_M 31_20.0s_IRCUT_20261008-220001.fit".into(),
                        "Light_M 31_20.0s_IRCUT_20261008-220002.fit".into(),
                        "Light_M 31_20.0s_IRCUT_20261008-220003.fit".into(),
                    ],
                }]
            );
        }
        other => panic!("Projektziel erwartet, erhalten: {other:?}"),
    }

    // Teil B: Eine Kopie liegt auch in der Bibliothek -> nur die übrigen 2 zählen und stehen in archived.
    let lib_copy = env.lib_dir.join("Andromeda_Archiv/lights/Light_M 31_20.0s_IRCUT_20261008-220001.fit");
    fs::create_dir_all(lib_copy.parent().expect("Elternordner")).expect("Ordner anlegen");
    fs::copy(&arch_1, &lib_copy).expect("Kopie anlegen");
    env.scan();

    let groups_b = suggest(&env.library, &TestCatalog, &content).expect("suggest B");
    assert_eq!(groups_b.len(), 1);
    match &groups_b[0].target {
        ImportTarget::Project {
            folder,
            lights_dir,
            archived_count,
            archived_bytes,
            archived,
            ..
        } => {
            assert_eq!(folder, "Andromeda_Archiv");
            assert_eq!(lights_dir, &env.lib_dir.join("Andromeda_Archiv").join("lights"));
            assert_eq!(*archived_count, 2);
            assert_eq!(*archived_bytes, 2 * file_size);
            assert_eq!(
                *archived,
                [ArchivedFiles {
                    light_set_id: arch_set_id,
                    files: vec![
                        "Light_M 31_20.0s_IRCUT_20261008-220002.fit".into(),
                        "Light_M 31_20.0s_IRCUT_20261008-220003.fit".into(),
                    ],
                }]
            );
        }
        other => panic!("Projektziel erwartet, erhalten: {other:?}"),
    }
}

#[test]
fn t07_suggest_picks_project_with_newest_last_night() {
    let env = TestEnv::new();

    write_light(
        &env.lib_dir.join("Hoehlennebel_Alt/lights/Light_C 9_20.0s_LP_20261001-220000.fit"),
        "C 9",
        "LP",
        20.0,
        "2026-10-01T20:00:00",
        344.2,
        62.6,
    );
    write_light(
        &env.lib_dir.join("Hoehlennebel_Neu/lights/Light_C 9_20.0s_LP_20261202-220000.fit"),
        "C 9",
        "LP",
        20.0,
        "2026-12-02T20:00:00",
        344.2,
        62.6,
    );
    env.scan();

    let newest_id = env
        .library
        .projects()
        .expect("Projekte")
        .into_iter()
        .find(|p| p.name == "Hoehlennebel_Neu")
        .expect("Hoehlennebel_Neu")
        .id;

    write_bytes(&env.works("C 9_sub/Light_C 9_20.0s_LP_20261206-210000.fit"), 5760);
    let content = env.read_device();
    let groups = suggest(&env.library, &TestCatalog, &content).expect("suggest");
    assert_eq!(groups.len(), 1);
    assert!(matches!(
        groups[0].target,
        ImportTarget::Project { project_id, ref folder, .. }
            if project_id == newest_id && folder == "Hoehlennebel_Neu"
    ));
}

#[test]
fn t08_suggest_resolves_name_collisions_and_shares_folder_for_same_new_object() {
    let env = TestEnv::new();

    // Vorhandener Ordner gleichen Namens (ohne Aufnahmen) in der Bibliothek.
    fs::create_dir_all(env.lib_dir.join("Hoehlennebel_Sh2-155_Dualband")).expect("Kollisionsordner anlegen");
    env.scan();

    // Das Objekt kommt mit zwei Filtern neu dazu -> je Filter ein Ordner mit dem Filter im Namen, LP kollidiert -> _2.
    // C 9_sub und SH2-155_sub mit IRCUT sind dasselbe neue Objekt mit demselben Filter -> beide in denselben Ordner.
    write_bytes(&env.works("C 9_sub/Light_C 9_20.0s_LP_20261206-191545.fit"), 5760);
    write_bytes(&env.works("C 9_sub/Light_C 9_30.0s_IRCUT_20261205-201010.fit"), 5760);
    write_bytes(&env.works("SH2-155_sub/Light_SH2-155_30.0s_IRCUT_20261205-215501.fit"), 5760);

    let content = env.read_device();
    let groups = suggest(&env.library, &TestCatalog, &content).expect("suggest");
    assert_eq!(groups.len(), 3);

    let c9_lp = groups.iter().find(|g| g.key == "c 9_sub|lp").expect("c9 lp");
    let c9_ircut = groups.iter().find(|g| g.key == "c 9_sub|ircut").expect("c9 ircut");
    let sh_ircut = groups.iter().find(|g| g.key == "sh2-155_sub|ircut").expect("sh2 ircut");

    assert_eq!(
        c9_lp.target,
        ImportTarget::NewFolder {
            folder: "Hoehlennebel_Sh2-155_Dualband_2".into(),
            lights_dir: env.lib_dir.join("Hoehlennebel_Sh2-155_Dualband_2").join("lights"),
            other_filter: true,
        }
    );
    assert_eq!(
        c9_ircut.target,
        ImportTarget::NewFolder {
            folder: "Hoehlennebel_Sh2-155_Breitband".into(),
            lights_dir: env.lib_dir.join("Hoehlennebel_Sh2-155_Breitband").join("lights"),
            other_filter: true,
        }
    );
    assert_eq!(sh_ircut.target, c9_ircut.target);
}

#[test]
fn t09_suggest_orders_groups_and_works_without_catalog() {
    let env = TestEnv::new();

    let m31_file = env.lib_dir.join("Andromeda/lights/Light_M 31_20.0s_IRCUT_20261201-220000.fit");
    let ros_file = env.lib_dir.join("Rosette/lights/Light_NGC 2237_20.0s_LP_20261201-220000.fit");
    // Im Dateikopf ohne Leerzeichen (`M31`), damit `normalize_code` ohne Katalog geprüft wird.
    write_light(&m31_file, "M31", "IRCUT", 20.0, "2026-12-01T21:00:00", 10.68, 41.27);
    write_light(&ros_file, "NGC 2237", "LP", 20.0, "2026-12-01T21:00:00", 97.97, 4.95);
    env.scan();

    let m31_size = fs::metadata(&m31_file).expect("Größe").len() as usize;
    let ros_size = fs::metadata(&ros_file).expect("Größe").len() as usize;

    // Zwei Gruppen ohne neue Aufnahmen (nur bekannte), drei Gruppen mit neuen Aufnahmen aus zwei Nächten.
    write_bytes(&env.works("M 31_sub/Light_M 31_20.0s_IRCUT_20261201-220000.fit"), m31_size);
    write_bytes(&env.works("NGC 2237_sub/Light_NGC 2237_20.0s_LP_20261201-220000.fit"), ros_size);
    write_bytes(&env.works("C 9_sub/Light_C 9_20.0s_LP_20261205-220000.fit"), 5760);
    write_bytes(&env.works("Regulus_sub/Light_Regulus_10.0s_IRCUT_20261205-230000.fit"), 5760);
    write_bytes(&env.works("NGC 6960_mosaic_sub/Light_mosaic_NGC 6960_20.0s_LP_20261206-210000.fit"), 5760);

    let content = env.read_device();

    // Mit Katalog: erst neue (2026-12-06, dann 2026-12-05 nach Name: Höhlennebel vor Regulus),
    // dann bekannte nach Name (Andromedagalaxie vor Rosettennebel).
    let with_cat = suggest(&env.library, &TestCatalog, &content).expect("suggest mit Katalog");
    let keys_cat: Vec<&str> = with_cat.iter().map(|g| g.key.as_str()).collect();
    assert_eq!(
        keys_cat,
        [
            "ngc 6960_mosaic_sub|lp",
            "c 9_sub|lp",
            "regulus_sub|ircut",
            "m 31_sub|ircut",
            "ngc 2237_sub|lp",
        ]
    );
    assert_eq!(with_cat[3].new_count, 0);
    assert_eq!(with_cat[3].known_count, 1);

    // Ohne Katalog (`NoNames`): Bezeichnung aus dem Dateinamen als Name und Code; M 31 findet M31 über normalize_code.
    let without_cat = suggest(&env.library, &NoNames, &content).expect("suggest ohne Katalog");
    let keys_no_cat: Vec<&str> = without_cat.iter().map(|g| g.key.as_str()).collect();
    assert_eq!(
        keys_no_cat,
        [
            "ngc 6960_mosaic_sub|lp",
            "c 9_sub|lp",
            "regulus_sub|ircut",
            "m 31_sub|ircut",
            "ngc 2237_sub|lp",
        ]
    );
    assert_eq!(without_cat[1].name, "C 9");
    assert_eq!(without_cat[1].code, "C 9");
    assert_eq!(
        without_cat[1].target,
        ImportTarget::NewFolder {
            folder: "C9".into(),
            lights_dir: env.lib_dir.join("C9").join("lights"),
            other_filter: false,
        }
    );
    assert!(matches!(without_cat[3].target, ImportTarget::Project { ref folder, .. } if folder == "Andromeda"));
}

#[test]
fn t10_target_for_project_and_target_for_folder_and_errors() {
    let env = TestEnv::new();

    // Projekt 1: zwei lights-Ordner (1 Datei vs. 3 Dateien) plus aussortiert mit 5 Dateien -> 3-Dateien-Ordner gewinnt.
    write_light(
        &env.lib_dir.join("MultiLights/lights/Light_C 9_20.0s_LP_20261201-210001.fit"),
        "C 9",
        "LP",
        20.0,
        "2026-12-01T20:00:01",
        344.2,
        62.6,
    );
    for i in 1..=3 {
        write_light(
            &env.lib_dir.join(format!("MultiLights/2026-12/lights/Light_C 9_20.0s_LP_20261202-21000{i}.fit")),
            "C 9",
            "LP",
            20.0,
            &format!("2026-12-02T20:00:0{i}"),
            344.2,
            62.6,
        );
    }
    for i in 1..=5 {
        write_light(
            &env.lib_dir.join(format!("MultiLights/aussortiert/Light_C 9_20.0s_LP_20261203-21000{i}.fit")),
            "C 9",
            "LP",
            20.0,
            &format!("2026-12-03T20:00:0{i}"),
            344.2,
            62.6,
        );
    }

    // Projekt 2: nur ein Endbild, kein lights-Ordner -> <Projektordner>\lights.
    write_fits(&env.lib_dir.join("NurBild/final.fit"), 16, 16, 1, &[]);

    // Projekt 3: nur im Archiv.
    write_light(
        &env.arch_dir.join("NurArchiv/lights/Light_M 31_20.0s_IRCUT_20261008-220000.fit"),
        "M 31",
        "IRCUT",
        20.0,
        "2026-10-08T20:00:00",
        10.68,
        41.27,
    );

    env.scan();

    let projects = env.library.projects().expect("Projekte");
    let multi_id = projects.iter().find(|p| p.name == "MultiLights").expect("MultiLights").id;
    let only_img_id = projects.iter().find(|p| p.name == "NurBild").expect("NurBild").id;
    let only_arch_id = projects.iter().find(|p| p.name == "NurArchiv").expect("NurArchiv").id;

    assert!(matches!(
        target_for_project(&env.library, 999_999),
        Err(ImportError::Index(IndexError::NotFound(_)))
    ));

    let t_multi = target_for_project(&env.library, multi_id).expect("MultiLights Ziel");
    assert!(matches!(
        t_multi,
        ImportTarget::Project { ref folder, ref lights_dir, .. }
            if folder == "MultiLights"
                && lights_dir == &env.lib_dir.join("MultiLights").join("2026-12").join("lights")
    ));

    let t_img = target_for_project(&env.library, only_img_id).expect("NurBild Ziel");
    assert!(matches!(
        t_img,
        ImportTarget::Project { ref folder, ref lights_dir, archived_count: 0, .. }
            if folder == "NurBild" && lights_dir == &env.lib_dir.join("NurBild").join("lights")
    ));

    let t_arch = target_for_project(&env.library, only_arch_id).expect("NurArchiv Ziel");
    assert!(matches!(
        t_arch,
        ImportTarget::Project { ref folder, ref lights_dir, archived_count: 1, .. }
            if folder == "NurArchiv" && lights_dir == &env.lib_dir.join("NurArchiv").join("lights")
    ));

    // target_for_folder: gültiger Name.
    let t_new = target_for_folder(&env.library, "Höhlennebel Neu").expect("neuer Ordner");
    assert_eq!(
        t_new,
        ImportTarget::NewFolder {
            folder: "Höhlennebel Neu".into(),
            lights_dir: env.lib_dir.join("Höhlennebel Neu").join("lights"),
            other_filter: false,
        }
    );

    // target_for_free_folder: freier Name bleibt, ein vergebener bekommt eine Nummer, auch bei voller Länge.
    let folder_of = |target| match target {
        ImportTarget::NewFolder { folder, .. } => folder,
        ImportTarget::Project { .. } => panic!("kein neuer Ordner"),
    };
    assert_eq!(folder_of(target_for_free_folder(&env.library, "Neu").expect("frei")), "Neu");
    assert_eq!(folder_of(target_for_free_folder(&env.library, "MultiLights").expect("vergeben")), "MultiLights_2");
    let long = "L".repeat(80);
    fs::create_dir_all(env.lib_dir.join(&long)).expect("langen Ordner anlegen");
    let numbered = folder_of(target_for_free_folder(&env.library, &long).expect("langer Name"));
    assert_eq!(numbered, format!("{}_2", "L".repeat(78)));

    // Ungültige Namen.
    for bad in ["", "CON", "Overlays", "presets", "a/b", " Rand "] {
        assert!(
            matches!(target_for_folder(&env.library, bad), Err(ImportError::Invalid(_))),
            "Name {bad:?} hätte abgelehnt werden müssen"
        );
    }

    // Kollision mit bestehendem Projekt (Groß-/Kleinschreibung egal).
    assert!(matches!(target_for_folder(&env.library, "multilights"), Err(ImportError::Invalid(_))));

    // Kollision mit noch nicht eingelesenem Ordner auf der Platte.
    fs::create_dir_all(env.lib_dir.join("SchonDa")).expect("Ordner anlegen");
    assert!(matches!(target_for_folder(&env.library, "schonda"), Err(ImportError::Invalid(_))));

    // Kein Bibliotheksordner erreichbar -> Invalid bei target_for_folder und Archiv-Projekt.
    let hidden_lib = env._tmp.path().join("bibliothek_weg");
    fs::rename(&env.lib_dir, &hidden_lib).expect("Bibliothek verstecken");
    assert!(matches!(target_for_folder(&env.library, "GanzNeu"), Err(ImportError::Invalid(_))));
    assert!(matches!(target_for_project(&env.library, only_arch_id), Err(ImportError::Invalid(_))));
}

#[test]
fn t11_suggest_archived_deduplicates_skips_rejected_and_lists_missing_only() {
    let env = TestEnv::new();
    let arch_dir_2 = env._tmp.path().join("archiv2");
    fs::create_dir_all(&arch_dir_2).expect("archiv2 anlegen");
    env.library
        .set_roots(&[
            RootConfig { path: env.lib_dir.clone(), role: RootRole::Library },
            RootConfig { path: env.arch_dir.clone(), role: RootRole::Archive },
            RootConfig { path: arch_dir_2.clone(), role: RootRole::Archive },
        ])
        .expect("Wurzeln setzen");

    let copy_file = |from: &Path, to: &Path| {
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).expect("Elternordner anlegen");
        }
        fs::copy(from, to).expect("Datei kopieren");
    };

    let n1 = "Light_M 31_20.0s_IRCUT_20261008-220001.fit";
    let n2 = "Light_M 31_20.0s_IRCUT_20261008-220002.fit";
    let n2_lower = "light_m 31_20.0s_ircut_20261008-220002.fit";
    let n3 = "Light_M 31_20.0s_IRCUT_20261008-220003.fit";
    let n4 = "Light_M 31_20.0s_IRCUT_20261008-220004.fit";
    let n5 = "Light_M 31_20.0s_IRCUT_20261008-220005.fit";

    let nacht1 = env.arch_dir.join("Andromeda_Archiv/nacht1/lights");
    write_light(&nacht1.join(n1), "M 31", "IRCUT", 20.0, "2026-10-08T20:00:01", 10.68, 41.27);
    write_light(&nacht1.join(n2), "M 31", "IRCUT", 20.0, "2026-10-08T20:00:02", 10.68, 41.27);
    write_light(&nacht1.join(n3), "M 31", "IRCUT", 20.0, "2026-10-08T20:00:03", 10.68, 41.27);
    write_light(&nacht1.join(n4), "M 31", "IRCUT", 20.0, "2026-10-08T20:00:04", 10.68, 41.27);
    let file_size = fs::metadata(nacht1.join(n2)).expect("Größe").len();

    // n1 liegt schon in der Bibliothek, n3 ist erreichbar aussortiert, n4 auf einem später fehlenden Laufwerk.
    copy_file(&nacht1.join(n1), &env.lib_dir.join("Andromeda_Archiv/lights").join(n1));
    copy_file(&nacht1.join(n3), &env.lib_dir.join("Andromeda_Archiv/aussortiert").join(n3));
    copy_file(&nacht1.join(n4), &arch_dir_2.join("Andromeda_Archiv/aussortiert").join(n4));
    env.scan();

    // Zweiter Archivordner: doppelte Aufnahme (andere Groß-/Kleinschreibung) plus eine eigene.
    let nacht2 = env.arch_dir.join("Andromeda_Archiv/nacht2/lights");
    copy_file(&nacht1.join(n2), &nacht2.join(n2_lower));
    write_light(&nacht2.join(n5), "M 31", "IRCUT", 20.0, "2026-10-08T20:00:05", 10.68, 41.27);
    env.scan();

    // Dritter Archivordner enthält nur eine bereits gelistete Aufnahme -> taucht gar nicht auf.
    // Zweite Archivwurzel verschwindet -> ihre aussortierte Datei zählt trotzdem weiter als aussortiert.
    let nacht3 = env.arch_dir.join("Andromeda_Archiv/nacht3/lights");
    copy_file(&nacht1.join(n2), &nacht3.join(n2));
    fs::rename(&arch_dir_2, env._tmp.path().join("archiv2_weg")).expect("archiv2 verstecken");
    env.scan();

    let project_id = env
        .library
        .projects()
        .expect("Projekte")
        .into_iter()
        .find(|p| p.name == "Andromeda_Archiv")
        .expect("Andromeda_Archiv")
        .id;
    let sets = env.library.light_set_files().expect("light_sets");
    let find_set = |rel: &str| {
        sets.iter()
            .find(|ls| ls.project_id == project_id && ls.root_role == RootRole::Archive && ls.rel_path == rel)
            .expect("Archiv-Set")
            .light_set_id
    };
    let nacht1_id = find_set("nacht1/lights");
    let nacht2_id = find_set("nacht2/lights");
    let nacht3_id = find_set("nacht3/lights");
    assert!(nacht1_id < nacht2_id && nacht2_id < nacht3_id);
    assert!(
        sets.iter().any(|ls| {
            ls.project_id == project_id
                && ls.rejected
                && !ls.available
                && ls.files.iter().any(|(name, _)| name == n4)
        }),
        "offline aussortierte Aufnahme im Index erwartet"
    );

    write_bytes(&env.works("M 31_sub/Light_M 31_20.0s_IRCUT_20261206-210000.fit"), 5760);
    let content = env.read_device();
    let groups = suggest(&env.library, &TestCatalog, &content).expect("suggest");
    assert_eq!(groups.len(), 1);

    let expected_archived = vec![
        ArchivedFiles { light_set_id: nacht1_id, files: vec![n2.into()] },
        ArchivedFiles { light_set_id: nacht2_id, files: vec![n5.into()] },
    ];
    for target in [&groups[0].target, &target_for_project(&env.library, project_id).expect("target_for_project")] {
        match target {
            ImportTarget::Project { archived_count, archived_bytes, archived, .. } => {
                assert_eq!(*archived_count, 2);
                assert_eq!(*archived_bytes, 2 * file_size);
                assert_eq!(*archived, expected_archived);
            }
            other => panic!("Projektziel erwartet, erhalten: {other:?}"),
        }
    }
}

fn write_text(path: &Path, text: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("Elternordner anlegen");
    }
    fs::write(path, text).expect("Text schreiben");
}

#[test]
fn t12_read_dwarf_handles_formats_filters_previews_sorting_and_errors() {
    let tmp = TempDir::new().expect("TempDir anlegen");
    let dwarf_root = tmp.path().join("dwarf");
    let astro = dwarf_root.join("Astronomy");

    // 1) Direkt unter Astronomy: Schreibweise 2, Filter aus shotsInfo.json, failed_/stacked/staced/img_reference,
    //    stacked.jpg gewinnt vor stacked_thumbnail.jpg, dazu unvollständige Dateien (0 und 100 Bytes).
    let s_m31_oct = astro.join("DWARF_RAW_TELE_M 31_EXP_30_GAIN_70_2025-10-24-22-41-19-941");
    write_bytes(&s_m31_oct.join("2025-10-24-22-41-19-941.fits"), 5760);
    write_bytes(&s_m31_oct.join("2025-10-24-22-42-00-100.fits"), 2880);
    write_bytes(&s_m31_oct.join("2025-10-24-22-43-00-000.fits"), 100);
    write_bytes(&s_m31_oct.join("2025-10-24-22-43-10-000.fits"), 0);
    write_bytes(&s_m31_oct.join("failed_2025-10-24-22-42-30-000.fits"), 5760);
    write_bytes(&s_m31_oct.join("FAILED_0001.fits"), 5760);
    write_bytes(&s_m31_oct.join("stacked.fits"), 5760);
    write_bytes(&s_m31_oct.join("staced.fits"), 5760);
    write_bytes(&s_m31_oct.join("img_reference.fits"), 5760);
    write_bytes(&s_m31_oct.join("stacked.jpg"), 32);
    write_bytes(&s_m31_oct.join("stacked_thumbnail.jpg"), 32);
    write_text(&s_m31_oct.join("shotsInfo.json"), r#"{"exp":"30","gain":70,"ir":"  Duo-Band  "}"#);

    // 2) Eine Ebene tiefer unter Astronomy\DWARF_RAW, ohne TELE_: Schreibweise 1 (Filter aus Dateiname schlägt JSON),
    //    nur stacked_thumbnail.jpg vorhanden.
    let s_m31_dec = astro.join("DWARF_RAW/DWARF_RAW_M 31_EXP_15_GAIN_60_2025-12-18-22-47-35-207");
    write_bytes(&s_m31_dec.join("M 31_15s60_Astro_20251218-224735207.fits"), 5760);
    write_bytes(&s_m31_dec.join("stacked_thumbnail.jpg"), 32);
    write_text(&s_m31_dec.join("shotsInfo.json"), r#"{"ir":"VIS"}"#);

    // 3) Eine Ebene tiefer unter Astronomy\Draco_RAW: Draco_RAW_TELE_ mit Mosaik C 20(1) und kaputtem JSON -> Rückfall Astro.
    let s_draco = astro.join("Draco_RAW/Draco_RAW_TELE_C 20(1)_EXP_300_GAIN_130_2026-10-22-22-00-00-000");
    write_bytes(&s_draco.join("2026-10-22-22-00-00-000.fits"), 5760);
    write_text(&s_draco.join("shotsInfo.json"), "{kaputtes json");

    // 4) Ziel mit Unterstrich, ohne shotsInfo.json -> Rückfall Astro.
    let s_underscore = astro.join("DWARF_RAW_TELE_My_Target_EXP_15_GAIN_60_2025-11-01-21-00-00-000");
    write_bytes(&s_underscore.join("2025-11-01-21-00-00-000.fits"), 5760);

    // 5) Schreibweise 3 (laufende Nummern): nicht mitnehmen, genau eine Meldung je Sitzung.
    let numbered_name = "DWARF_RAW_TELE_NGC 7000_EXP_30_GAIN_60_2025-10-20-21-00-00-000";
    let s_numbered = astro.join(numbered_name);
    write_bytes(&s_numbered.join("0000.fits"), 5760);
    write_bytes(&s_numbered.join("0001.fits"), 5760);
    write_bytes(&s_numbered.join("M31_0002.fits"), 5760);
    write_bytes(&s_numbered.join("failed_0003.fits"), 5760);

    // 6) Unlesbare Belichtung im Sitzungsnamen -> gemeldet und übersprungen.
    let bad_exp_name = "DWARF_RAW_TELE_Sun_EXP_unlesbar_GAIN_10_2025-10-24-12-00-00-000";
    write_bytes(&astro.join(bad_exp_name).join("2025-10-24-12-00-00-000.fits"), 5760);

    // 7) Auszulassende Ordner: WIDE und Kalibrier-/Restack-/Sonderordner.
    for ignored in [
        "DWARF_RAW_WIDE_MilkyWay_EXP_15_GAIN_60_2025-08-01-23-00-00-000",
        "DWARF_DARK",
        "CALI_FRAME",
        "RESTACKED",
        "Solving_Failed",
        "StarTrails",
    ] {
        write_bytes(&astro.join(ignored).join("2025-10-24-22-00-00-000.fits"), 5760);
    }

    let device = fake_device(DeviceKind::Dwarf, dwarf_root);
    let cancel = AtomicBool::new(false);
    let content = read_device(&device, &cancel).expect("DWARF lesen");

    // Sortiert nach Ziel, dann Zeit: C 20, M 31 (Oktober), M 31 (Dezember), My_Target.
    let paths: Vec<&Path> = content.folders.iter().map(|f| f.path.as_path()).collect();
    assert_eq!(paths, [s_draco.as_path(), s_m31_oct.as_path(), s_m31_dec.as_path(), s_underscore.as_path()]);

    // C 20(1): Mosaik, Rückfall Astro, keine Vorschau.
    assert_eq!(content.folders[0].lights.len(), 1);
    assert_eq!(content.folders[0].lights[0].name.object, "C 20");
    assert!(content.folders[0].lights[0].name.mosaic);
    assert_eq!(content.folders[0].lights[0].name.exposure_s, 300.0);
    assert_eq!(content.folders[0].lights[0].name.filter, "Astro");
    assert_eq!(content.folders[0].lights[0].name.local_time, "20261022-220000");
    assert_eq!(content.folders[0].preview, None);

    // M 31 (Oktober): 2 gültige Aufnahmen, Duo-Band aus shotsInfo.json, stacked.jpg als Vorschau.
    assert_eq!(content.folders[1].lights.len(), 2);
    assert_eq!(content.folders[1].lights[0].name.object, "M 31");
    assert!(!content.folders[1].lights[0].name.mosaic);
    assert_eq!(content.folders[1].lights[0].name.exposure_s, 30.0);
    assert_eq!(content.folders[1].lights[0].name.filter, "Duo-Band");
    assert_eq!(content.folders[1].lights[0].name.local_time, "20251024-224119");
    assert_eq!(content.folders[1].preview, Some(s_m31_oct.join("stacked.jpg")));

    // M 31 (Dezember): Schreibweise 1 mit Filter Astro aus Dateiname, stacked_thumbnail.jpg als Vorschau.
    assert_eq!(content.folders[2].lights.len(), 1);
    assert_eq!(content.folders[2].lights[0].name.object, "M 31");
    assert_eq!(content.folders[2].lights[0].name.exposure_s, 15.0);
    assert_eq!(content.folders[2].lights[0].name.filter, "Astro");
    assert_eq!(content.folders[2].lights[0].name.local_time, "20251218-224735");
    assert_eq!(content.folders[2].preview, Some(s_m31_dec.join("stacked_thumbnail.jpg")));

    // My_Target: fehlende shotsInfo.json -> Rückfall Astro.
    assert_eq!(content.folders[3].lights.len(), 1);
    assert_eq!(content.folders[3].lights[0].name.object, "My_Target");
    assert_eq!(content.folders[3].lights[0].name.filter, "Astro");

    // Genau 4 Meldungen: 2 unvollständige Dateien (100 und 0 Bytes), 1 laufende Nummern, 1 unlesbare Belichtung.
    assert_eq!(content.issues.len(), 5, "unerwartete Meldungen: {:?}", content.issues);
    assert!(content.issues.iter().any(|msg| msg.starts_with("3 Aufnahmen hat das Teleskop selbst verworfen")));
    assert!(content.issues.iter().any(|msg| msg.contains("100 Bytes")));
    assert!(content.issues.iter().any(|msg| msg.contains("0 Bytes")));
    let expected_numbered = format!(
        "{numbered_name}: Die Aufnahmen heißen nur 0000, 0001 … und lassen sich nicht eindeutig benennen. Bitte von \
         Hand kopieren."
    );
    assert_eq!(content.issues.iter().filter(|msg| *msg == &expected_numbered).count(), 1);
    assert!(content.issues.iter().any(|msg| msg.contains(bad_exp_name)));

    // Fehlendes Astronomy -> Device.
    let no_astro = tmp.path().join("ohne_astronomy");
    fs::create_dir_all(&no_astro).expect("Ordner anlegen");
    assert!(matches!(
        read_device(&fake_device(DeviceKind::Dwarf, no_astro), &cancel),
        Err(ImportError::Device { .. })
    ));

    // Gesetztes cancel -> Cancelled.
    cancel.store(true, Ordering::Relaxed);
    assert!(matches!(read_device(&device, &cancel), Err(ImportError::Cancelled)));
}

#[test]
fn t13_suggest_dwarf_two_sessions_share_new_folder_and_filter_matching() {
    let env = TestEnv::new();
    env.scan();

    let dwarf_root = env._tmp.path().join("dwarf");
    let astro = dwarf_root.join("Astronomy");
    let s1 = astro.join("DWARF_RAW_TELE_M 31_EXP_30_GAIN_70_2025-10-24-22-41-19-941");
    let s2 = astro.join("DWARF_RAW_TELE_M 31_EXP_30_GAIN_70_2025-10-25-21-15-00-123");
    write_bytes(&s1.join("2025-10-24-22-41-19-941.fits"), 5760);
    write_bytes(&s2.join("2025-10-25-21-15-00-123.fits"), 5760);

    let device = fake_device(DeviceKind::Dwarf, dwarf_root);
    let cancel = AtomicBool::new(false);

    // Zwei Sitzungen desselben neuen Objekts mit gleichem Filter (Rückfall Astro) bekommen denselben neuen Ordner.
    let content = read_device(&device, &cancel).expect("DWARF lesen");
    let groups = suggest(&env.library, &TestCatalog, &content).expect("suggest");
    assert_eq!(groups.len(), 2);
    assert_ne!(groups[0].key, groups[1].key);
    let expected_same = ImportTarget::NewFolder {
        folder: "Andromedagalaxie_M31".into(),
        lights_dir: env.lib_dir.join("Andromedagalaxie_M31").join("lights"),
        other_filter: false,
    };
    assert_eq!(groups[0].target, expected_same);
    assert_eq!(groups[1].target, expected_same);

    // Kommt eine dritte Sitzung mit Duo-Band hinzu, trennen sich Breitband und Dualband sauber.
    let s3 = astro.join("DWARF_RAW_TELE_M 31_EXP_30_GAIN_70_2025-10-26-21-00-00-000");
    write_bytes(&s3.join("2025-10-26-21-00-00-000.fits"), 5760);
    write_text(&s3.join("shotsInfo.json"), r#"{"ir":"Duo-Band"}"#);

    let content = read_device(&device, &cancel).expect("DWARF lesen");
    let groups = suggest(&env.library, &TestCatalog, &content).expect("suggest");
    assert_eq!(groups.len(), 3);
    let broad: Vec<_> = groups.iter().filter(|g| g.filter == "Astro").collect();
    let dual = groups.iter().find(|g| g.filter == "Duo-Band").expect("Duo-Band");
    assert_eq!(broad.len(), 2);
    let expected_broad = ImportTarget::NewFolder {
        folder: "Andromedagalaxie_M31_Breitband".into(),
        lights_dir: env.lib_dir.join("Andromedagalaxie_M31_Breitband").join("lights"),
        other_filter: true,
    };
    assert_eq!(broad[0].target, expected_broad);
    assert_eq!(broad[1].target, expected_broad);
    assert_eq!(
        dual.target,
        ImportTarget::NewFolder {
            folder: "Andromedagalaxie_M31_Dualband".into(),
            lights_dir: env.lib_dir.join("Andromedagalaxie_M31_Dualband").join("lights"),
            other_filter: true,
        }
    );

    // Ein Seestar-Projekt mit LP nimmt keine DWARF-Aufnahmen mit Duo-Band auf (setzt aber other_filter = true);
    // ein Projekt mit Duo-Band schon (ohne Beachtung der Groß-/Kleinschreibung).
    write_light(
        &env.lib_dir.join("Andromeda_Seestar/lights/Light_M 31_20.0s_LP_20261001-220000.fit"),
        "M 31",
        "LP",
        20.0,
        "2026-10-01T20:00:00",
        10.68,
        41.27,
    );
    write_light(
        &env.lib_dir.join("Hoehlennebel_Dwarf/lights/2025-10-20-22-00-00-000.fits"),
        "C 9",
        "Duo-Band",
        30.0,
        "2025-10-20T22:00:00",
        344.2,
        62.6,
    );
    env.scan();

    let dwarf_proj_id = env
        .library
        .projects()
        .expect("Projekte")
        .into_iter()
        .find(|p| p.name == "Hoehlennebel_Dwarf")
        .expect("Hoehlennebel_Dwarf")
        .id;

    let dwarf_root_2 = env._tmp.path().join("dwarf2");
    let astro_2 = dwarf_root_2.join("Astronomy");
    let s_m31_dual = astro_2.join("DWARF_RAW_TELE_M 31_EXP_30_GAIN_70_2025-10-26-21-00-00-000");
    write_bytes(&s_m31_dual.join("2025-10-26-21-00-00-000.fits"), 5760);
    write_text(&s_m31_dual.join("shotsInfo.json"), r#"{"ir":"Duo-Band"}"#);

    let s_c9 = astro_2.join("DWARF_RAW_TELE_SH2-155_EXP_30_GAIN_60_2025-10-27-21-00-00-000");
    write_bytes(&s_c9.join("2025-10-27-21-00-00-000.fits"), 5760);
    write_text(&s_c9.join("shotsInfo.json"), r#"{"ir":"duo-band"}"#);

    let device_2 = fake_device(DeviceKind::Dwarf, dwarf_root_2);
    let content = read_device(&device_2, &cancel).expect("DWARF 2 lesen");
    let groups = suggest(&env.library, &TestCatalog, &content).expect("suggest");

    let m31_dual = groups.iter().find(|g| g.code == "M 31").expect("M 31 Duo-Band");
    assert_eq!(
        m31_dual.target,
        ImportTarget::NewFolder {
            folder: "Andromedagalaxie_M31_Dualband".into(),
            lights_dir: env.lib_dir.join("Andromedagalaxie_M31_Dualband").join("lights"),
            other_filter: true,
        }
    );

    let c9_dual = groups.iter().find(|g| g.code == "Sh2-155").expect("Sh2-155");
    assert!(matches!(
        c9_dual.target,
        ImportTarget::Project { project_id, ref folder, .. }
            if project_id == dwarf_proj_id && folder == "Hoehlennebel_Dwarf"
    ));
}
