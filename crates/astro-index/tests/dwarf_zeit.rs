//! Integrationstests für die Umrechnung von DWARF-Aufnahmezeiten beim Scan.

use astro_index::model::{RootConfig, RootRole};
use astro_index::{Library, ScanOptions, rules};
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

    fn scan(&self) -> astro_index::model::ScanReport {
        let cancel = AtomicBool::new(false);
        self.library.scan(&ScanOptions::default(), &|_| {}, &cancel).expect("Scan ausführen")
    }
}

fn assert_plausible_tz_offset(header_text: &str, stored_utc: &str, exposure_ms: i64) {
    assert!(!stored_utc.ends_with('Z'), "ohne Z speichern: {stored_utc}");
    let header_wall_ms = astro_night::parse_utc(header_text).expect("Kopfzeit lesbar");
    let stored_utc_ms = astro_night::parse_utc(stored_utc).expect("gespeicherte UTC-Zeit lesbar");
    let tz_offset_ms = (header_wall_ms - exposure_ms) - stored_utc_ms;
    assert!(
        tz_offset_ms.unsigned_abs() <= 14 * 3_600_000,
        "Zeitzonenabstand größer als 14 h: {tz_offset_ms} ms ({header_text} -> {stored_utc})"
    );
    assert!(
        tz_offset_ms.unsigned_abs().is_multiple_of(15 * 60_000),
        "Zeitzonenabstand kein Vielfaches von 15 min: {tz_offset_ms} ms ({header_text} -> {stored_utc})"
    );
}

#[test]
fn scan_keeps_seestar_exact_and_converts_dwarf_to_utc_start() {
    let env = TestEnv::new();

    // Seestar: fertiges Bild und Einzelaufnahme bleiben Byte für Byte unverändert.
    write_fits(
        &env.lib_dir.join("SeestarM31/SeestarM31.fit"),
        16,
        16,
        3,
        &[
            FitsCard::Text("OBJECT", "M 31"),
            FitsCard::Text("CREATOR", "ZWO Seestar S30 Pro"),
            FitsCard::Text("TELESCOP", "Seestar S30 Pro"),
            FitsCard::Text("INSTRUME", "Seestar S30 Pro"),
            FitsCard::Real("EXPTIME", 840.0),
            FitsCard::Text("DATE-OBS", "2026-12-06T20:15:00.123456"),
        ],
    );
    write_fits(
        &env.lib_dir.join("SeestarM31/lights/Light_001.fit"),
        16,
        16,
        1,
        &[
            FitsCard::Text("OBJECT", "M 31"),
            FitsCard::Text("FILTER", "IRCUT"),
            FitsCard::Real("EXPTIME", 20.0),
            FitsCard::Text("DATE-OBS", "2026-12-06T19:59:39.372914"),
            FitsCard::Text("CREATOR", "ZWO Seestar S30 Pro"),
            FitsCard::Text("TELESCOP", "Seestar S30 Pro"),
            FitsCard::Text("INSTRUME", "Seestar S30 Pro"),
            FitsCard::Real("RA", 10.68),
            FitsCard::Real("DEC", 41.27),
            FitsCard::Real("SITELAT", 50.0),
            FitsCard::Real("SITELONG", 10.0),
        ],
    );

    // DWARF: fertiges Bild (ohne Abzug der Belichtung) und verschiedene Einzelaufnahmen.
    let winter_raw = "2026-01-15T22:04:20.123";
    let summer_raw = "2026-07-15T22:04:20.456";
    write_fits(
        &env.lib_dir.join("DwarfM42/stacked.fit"),
        16,
        16,
        3,
        &[
            FitsCard::Text("OBJECT", "M 42"),
            FitsCard::Text("ORIGIN", "DWARFLAB"),
            FitsCard::Text("TELESCOP", "DWARF mini"),
            FitsCard::Text("INSTRUME", "DWARF mini"),
            FitsCard::Real("EXPTIME", 900.0),
            FitsCard::Text("DATE-OBS", winter_raw),
        ],
    );
    write_fits(
        &env.lib_dir.join("DwarfM42/lights/winter.fits"),
        16,
        16,
        1,
        &[
            FitsCard::Text("OBJECT", "M 42"),
            FitsCard::Text("FILTER", "Astro"),
            FitsCard::Text("ORIGIN", "DWARFLAB"),
            FitsCard::Text("TELESCOP", "DWARF mini"),
            FitsCard::Text("INSTRUME", "DWARF mini"),
            FitsCard::Real("EXPTIME", 15.0),
            FitsCard::Text("DATE-OBS", winter_raw),
            FitsCard::Real("RA", 83.82),
            FitsCard::Real("DEC", -5.39),
        ],
    );
    write_fits(
        &env.lib_dir.join("DwarfM42/lights/summer.fits"),
        16,
        16,
        1,
        &[
            FitsCard::Text("OBJECT", "M 42"),
            FitsCard::Text("FILTER", "Duo-Band"),
            FitsCard::Text("TELESCOP", "DWARFIII"),
            FitsCard::Real("EXPTIME", 15.0),
            FitsCard::Text("DATE-OBS", summer_raw),
            FitsCard::Real("RA", 83.82),
            FitsCard::Real("DEC", -5.39),
        ],
    );
    write_fits(
        &env.lib_dir.join("DwarfM42/lights/draco.fits"),
        16,
        16,
        1,
        &[
            FitsCard::Text("OBJECT", "M 42"),
            FitsCard::Text("FILTER", "HO"),
            FitsCard::Text("ORIGIN", "DWARFLAB"),
            FitsCard::Text("TELESCOP", "Draco"),
            FitsCard::Text("INSTRUME", "OV50Q40"),
            FitsCard::Real("EXPTIME", 30.0),
            FitsCard::Text("DATE-OBS", winter_raw),
            FitsCard::Real("RA", 83.82),
            FitsCard::Real("DEC", -5.39),
        ],
    );
    // 11:20:05 UTC liegt bei 10° Ost nach Mittag (Nacht 2026-01-15); 15 s früher liegt davor (Nacht 2026-01-14).
    write_fits(
        &env.lib_dir.join("DwarfM42/lights/explicit_z.fits"),
        16,
        16,
        1,
        &[
            FitsCard::Text("OBJECT", "M 42"),
            FitsCard::Text("FILTER", "Astro"),
            FitsCard::Text("INSTRUME", "DWARF mini"),
            FitsCard::Real("EXPTIME", 15.0),
            FitsCard::Text("DATE-OBS", "2026-01-15T11:20:05.000Z"),
        ],
    );
    write_fits(
        &env.lib_dir.join("DwarfM42/lights/date_only.fits"),
        16,
        16,
        1,
        &[
            FitsCard::Text("OBJECT", "M 42"),
            FitsCard::Text("ORIGIN", "DWARFLAB"),
            FitsCard::Real("EXPTIME", 15.0),
            FitsCard::Text("DATE-OBS", "2026-01-15"),
        ],
    );

    let report = env.scan();
    assert!(!report.cancelled);
    assert!(report.issues.is_empty(), "unerwartete Scan-Probleme: {:?}", report.issues);
    assert_eq!(report.projects, 2);

    let projects = env.library.projects().expect("Projekte laden");
    let seestar = projects.iter().find(|p| p.name == "SeestarM31").expect("SeestarM31");
    let dwarf = projects.iter().find(|p| p.name == "DwarfM42").expect("DwarfM42");

    // Seestar: Bild und Einzelaufnahme unverändert.
    let seestar_detail = env.library.project(seestar.id).expect("Seestar-Detail");
    assert_eq!(seestar_detail.images[0].date_obs.as_deref(), Some("2026-12-06T20:15:00.123456"));
    assert_eq!(seestar_detail.sessions[0].first.as_deref(), Some("2026-12-06T19:59:39.372914"));

    // DWARF-Bild: umgerechnet, aber ohne Abzug der 900 s Belichtung.
    let dwarf_detail = env.library.project(dwarf.id).expect("DWARF-Detail");
    let img_obs = dwarf_detail.images[0].date_obs.as_deref().expect("DWARF-Bild hat date_obs");
    assert_plausible_tz_offset(winter_raw, img_obs, 0);
    let img_utc_ms = astro_night::parse_utc(img_obs).expect("DWARF-Bild UTC");

    // Einzelaufnahmen direkt im Index prüfen.
    let conn = rusqlite::Connection::open(&env.db_path).expect("SQLite öffnen");
    let load_light = |name: &str| -> (Option<String>, Option<String>) {
        conn.query_row("SELECT date_obs, night FROM light WHERE file_name = ?1", [name], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .expect("Einzelaufnahme lesen")
    };

    let (seestar_obs, _) = load_light("Light_001.fit");
    assert_eq!(seestar_obs.as_deref(), Some("2026-12-06T19:59:39.372914"));

    let (winter_obs, winter_night) = load_light("winter.fits");
    let winter_obs = winter_obs.expect("winter date_obs");
    assert_plausible_tz_offset(winter_raw, &winter_obs, 15_000);
    let winter_utc_ms = astro_night::parse_utc(&winter_obs).expect("winter UTC");
    assert_eq!(img_utc_ms - winter_utc_ms, 15_000, "Bild zieht keine Belichtung ab, Einzelaufnahme schon");
    assert_eq!(winter_night, rules::night_of(&winter_obs, None));

    let (summer_obs, summer_night) = load_light("summer.fits");
    let summer_obs = summer_obs.expect("summer date_obs");
    assert_plausible_tz_offset(summer_raw, &summer_obs, 15_000);
    assert_eq!(summer_night, rules::night_of(&summer_obs, None));

    let (draco_obs, draco_night) = load_light("draco.fits");
    let draco_obs = draco_obs.expect("draco date_obs");
    assert_plausible_tz_offset(winter_raw, &draco_obs, 30_000);
    let draco_utc_ms = astro_night::parse_utc(&draco_obs).expect("draco UTC");
    assert_eq!(img_utc_ms - draco_utc_ms, 30_000, "Draco wird über ORIGIN erkannt und zieht 30 s ab");
    assert_eq!(draco_night, rules::night_of(&draco_obs, None));

    let (explicit_obs, explicit_night) = load_light("explicit_z.fits");
    assert_eq!(explicit_obs.as_deref(), Some("2026-01-15T11:19:50.000"));
    assert_eq!(explicit_night.as_deref(), Some("2026-01-14"));

    let (date_only_obs, date_only_night) = load_light("date_only.fits");
    assert_eq!(date_only_obs.as_deref(), Some("2026-01-15"));
    assert_eq!(date_only_night, None);

    assert_eq!(env.scan().headers_read, 0);
}
