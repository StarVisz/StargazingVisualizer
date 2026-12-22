//! Tests für `candidates`: Index in einem TempDir, alle Ordner und Dateien über `FakeFs`. Die Pfade der Wurzeln
//! (`E:\ZzLib` usw.) gibt es auf der echten Platte nicht, nichts davon wird dort angelegt oder gelesen.

use astro_archive::candidates::{
    CleanupKind, CleanupOffer, allowed_roots, archive_offers, cleanup_offers, restore_offers,
};
use astro_archive::fake::FakeFs;
use astro_archive::{AllowedRoot, Fs};
use astro_index::Library;
use rusqlite::{Connection, params};
use std::path::{Path, PathBuf};
use tempfile::TempDir;

const VOL_E: &str = r"\\?\Volume{eeee}\";
const VOL_D: &str = r"\\?\Volume{dddd}\";

/// Index mit direkt eingefügten Zeilen.
struct World {
    _tmp: TempDir,
    lib: Library,
    conn: Connection,
}

impl World {
    fn new() -> World {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("index.db");
        let lib = Library::open(&path).unwrap();
        let conn = Connection::open(&path).unwrap();
        World { _tmp: tmp, lib, conn }
    }

    fn root(&self, id: i64, path: &str, role: &str, guid: Option<&str>, online: bool) {
        self.conn
            .execute(
                "INSERT INTO root (id, path, role, volume_guid, online) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, path, role, guid, online],
            )
            .unwrap();
    }

    fn project(&self, id: i64, name: &str) {
        self.conn
            .execute("INSERT INTO project (id, name, kind) VALUES (?1, ?2, 'deepsky')", params![id, name])
            .unwrap();
    }

    fn location(&self, id: i64, project: i64, root: i64, folder: &str, source: &str) {
        self.conn
            .execute(
                "INSERT INTO location (id, project_id, root_id, folder, link_source) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, project, root, folder, source],
            )
            .unwrap();
    }

    fn folder(&self, location: i64, rel_path: &str, kind: &str) {
        self.conn
            .execute(
                "INSERT INTO folder (location_id, rel_path, kind, file_count, size_bytes) VALUES (?1, ?2, ?3, 1, 1)",
                params![location, rel_path, kind],
            )
            .unwrap();
    }

    fn light_set(&self, id: i64, location: i64, rel_path: &str, files: &[(&str, u64)]) {
        self.light_set_state(id, location, rel_path, "present", files);
    }

    fn light_set_state(&self, id: i64, location: i64, rel_path: &str, state: &str, files: &[(&str, u64)]) {
        self.conn
            .execute(
                "INSERT INTO light_set (id, location_id, rel_path, state) VALUES (?1, ?2, ?3, ?4)",
                params![id, location, rel_path, state],
            )
            .unwrap();
        for (name, size) in files {
            self.conn
                .execute(
                    "INSERT INTO light (light_set_id, file_name, size_bytes, modified_ms) VALUES (?1, ?2, ?3, 0)",
                    params![id, name, *size as i64],
                )
                .unwrap();
        }
    }

    fn image(&self, id: i64, location: i64, rel_path: &str, role: &str) {
        self.conn
            .execute(
                "INSERT INTO image (id, location_id, rel_path, role, size_bytes, modified_ms)
                 VALUES (?1, ?2, ?3, ?4, 1, 0)",
                params![id, location, rel_path, role],
            )
            .unwrap();
    }

    fn roots(&self) -> Vec<AllowedRoot> {
        allowed_roots(&self.lib).unwrap()
    }
}

fn base_fs() -> FakeFs {
    let fs = FakeFs::new();
    fs.add_volume(VOL_E, "E:", 1 << 30);
    fs.add_volume(VOL_D, "D:", 1 << 30);
    fs
}

/// Wurzeln: 1 = Bibliothek auf E:, 2 = Archiv auf D:, 3 = zweites Archiv auf D:.
fn standard_roots(world: &World) {
    world.root(1, r"E:\ZzLib", "library", Some(VOL_E), true);
    world.root(2, r"D:\ZzArch", "archive", Some(VOL_D), true);
    world.root(3, r"D:\ZzArch2", "archive", Some(VOL_D), true);
}

fn p(text: &str) -> PathBuf {
    PathBuf::from(text)
}

fn card(key: &str, value: &str) -> String {
    format!("{key:<8}= {value:>20}")
}

/// FITS-Datei: Kopf aus 80-Zeichen-Karten auf 2.880 Bytes aufgefüllt, danach `data_len` Bytes. `extra_cards`
/// verschiebt den Datenteil, wenn es mehr als 36 Karten werden.
fn fits(naxis1: u32, naxis2: u32, extra_cards: usize, data_len: usize) -> Vec<u8> {
    let mut cards = vec![
        card("SIMPLE", "T"),
        card("BITPIX", "16"),
        card("NAXIS", "2"),
        card("NAXIS1", &naxis1.to_string()),
        card("NAXIS2", &naxis2.to_string()),
    ];
    for i in 0..extra_cards {
        cards.push(format!("COMMENT Fuellkarte {i}"));
    }
    cards.push("END".to_string());
    let mut bytes = Vec::new();
    for text in cards {
        let mut line = text.into_bytes();
        line.resize(80, b' ');
        bytes.extend_from_slice(&line);
    }
    let blocks = bytes.len().div_ceil(2880);
    bytes.resize(blocks * 2880, b' ');
    bytes.extend((0..data_len).map(|i| (i % 251) as u8));
    bytes
}

// ---------------------------------------------------------------------------------------------------------------
// 1. allowed_roots

#[test]
fn allowed_roots_skips_unknown_volume_and_keeps_order() {
    let world = World::new();
    world.root(5, r"D:\ZzArch", "archive", Some(VOL_D), true);
    world.root(2, r"E:\ZzNeu", "library", None, true);
    world.root(1, r"E:\ZzLib", "library", Some(VOL_E), true);
    world.root(3, r"D:\ZzLeer", "archive", Some("  "), true);

    let roots = world.roots();
    assert_eq!(roots.len(), 2);
    assert_eq!(roots[0].path, p(r"E:\ZzLib"));
    assert_eq!(roots[0].volume, VOL_E);
    assert!(!roots[0].archive);
    assert_eq!(roots[1].path, p(r"D:\ZzArch"));
    assert_eq!(roots[1].volume, VOL_D);
    assert!(roots[1].archive);
}

// ---------------------------------------------------------------------------------------------------------------
// 2. Archivieren

#[test]
fn archive_target_from_existing_archive_folder_counts_name_and_size() {
    let world = World::new();
    standard_roots(&world);
    world.project(1, "Sichel");
    world.location(1, 1, 1, "Sichel", "library");
    world.light_set(1, 1, "lights", &[("a.fit", 10), ("b.fit", 20), ("c.fit", 30)]);
    // Archiv: andere Schreibweise des Ordners und der Namen, b.fit hat eine andere Größe.
    world.location(2, 1, 3, "SichelAlt", "auto");
    world.light_set(2, 2, "Lights", &[("A.FIT", 10), ("b.fit", 21)]);

    let offers = archive_offers(&world.lib, &world.roots()).unwrap();
    assert_eq!(offers.len(), 1);
    let offer = &offers[0];
    assert_eq!(offer.project_id, 1);
    assert_eq!(offer.light_set_id, 1);
    assert_eq!(offer.source, p(r"E:\ZzLib\Sichel\lights"));
    assert_eq!(offer.target, p(r"D:\ZzArch2\SichelAlt\Lights"));
    assert_eq!(offer.files, 3);
    assert_eq!(offer.bytes, 60);
    assert_eq!(offer.existing_at_target, 1);
}

#[test]
fn archive_existing_target_prefers_available_then_smallest_id() {
    let world = World::new();
    standard_roots(&world);
    world.project(1, "Sichel");
    world.location(1, 1, 1, "Sichel", "library");
    world.light_set(1, 1, "lights", &[("a.fit", 10)]);
    world.location(2, 1, 2, "Fehlt", "auto");
    world.light_set_state(2, 2, "lights", "missing", &[("a.fit", 10)]);
    world.location(3, 1, 3, "Da", "auto");
    world.light_set(3, 3, "lights", &[("a.fit", 10)]);

    let offers = archive_offers(&world.lib, &world.roots()).unwrap();
    assert_eq!(offers.len(), 1);
    assert_eq!(offers[0].target, p(r"D:\ZzArch2\Da\lights"));
}

#[test]
fn archive_target_without_existing_uses_first_archive_root_and_folder_name() {
    let world = World::new();
    standard_roots(&world);
    world.project(1, "Mond");
    world.location(1, 1, 1, "Mond", "library");
    world.light_set(1, 1, "lights", &[("a.fit", 5)]);
    world.light_set(2, 1, "sessions/nacht1", &[("b.fit", 7)]);

    let mut offers = archive_offers(&world.lib, &world.roots()).unwrap();
    offers.sort_by_key(|offer| offer.light_set_id);
    assert_eq!(offers.len(), 2);
    assert_eq!(offers[0].target, p(r"D:\ZzArch\Mond\lights"));
    assert_eq!(offers[0].existing_at_target, 0);
    assert_eq!(offers[1].target, p(r"D:\ZzArch\Mond\sessions\nacht1"));
}

#[test]
fn archive_skips_unavailable_and_empty_folders() {
    let world = World::new();
    standard_roots(&world);
    world.root(4, r"E:\ZzOffline", "library", Some(VOL_E), false);
    world.project(1, "A");
    world.location(1, 1, 1, "A", "library");
    world.light_set_state(1, 1, "fehlt", "missing", &[("a.fit", 1)]);
    world.light_set(2, 1, "leer", &[]);
    world.project(2, "B");
    world.location(2, 2, 4, "B", "library");
    world.light_set(3, 2, "lights", &[("a.fit", 1)]);
    world.project(3, "C");
    world.location(3, 3, 1, "C", "library");
    // Ort nicht mehr vorhanden (present = 0).
    world.conn.execute("UPDATE location SET present = 0 WHERE id = 3", []).unwrap();
    world.light_set(4, 3, "lights", &[("a.fit", 1)]);

    assert!(archive_offers(&world.lib, &world.roots()).unwrap().is_empty());
}

#[test]
fn archive_without_archive_root_offers_nothing() {
    let world = World::new();
    world.root(1, r"E:\ZzLib", "library", Some(VOL_E), true);
    world.project(1, "A");
    world.location(1, 1, 1, "A", "library");
    world.light_set(1, 1, "lights", &[("a.fit", 1)]);

    assert!(archive_offers(&world.lib, &world.roots()).unwrap().is_empty());
}

// ---------------------------------------------------------------------------------------------------------------
// 3. Zurückholen

#[test]
fn restore_target_is_project_folder_plus_rel_path() {
    let world = World::new();
    standard_roots(&world);
    world.project(1, "Sichel");
    world.location(1, 1, 1, "Sichel", "library");
    world.location(2, 1, 2, "SichelArchiv", "auto");
    world.light_set(1, 2, "lights", &[("a.fit", 10), ("b.fit", 20)]);
    // In der Bibliothek liegt nur eine der beiden Dateien: kein vollständiger Treffer.
    world.light_set(2, 1, "LIGHTS", &[("A.fit", 10)]);

    let offers = restore_offers(&world.lib, &world.roots()).unwrap();
    assert_eq!(offers.len(), 1);
    let offer = &offers[0];
    assert_eq!(offer.light_set_id, 1);
    assert_eq!(offer.source, p(r"D:\ZzArch\SichelArchiv\lights"));
    assert_eq!(offer.target, p(r"E:\ZzLib\Sichel\lights"));
    assert_eq!(offer.files, 2);
    assert_eq!(offer.bytes, 30);
    assert_eq!(offer.existing_at_target, 1);
}

#[test]
fn restore_nothing_when_everything_is_already_there() {
    let world = World::new();
    standard_roots(&world);
    world.project(1, "Sichel");
    world.location(1, 1, 1, "Sichel", "library");
    world.location(2, 1, 2, "SichelArchiv", "auto");
    world.light_set(1, 2, "lights", &[("a.fit", 10), ("b.fit", 20)]);
    world.light_set(2, 1, "lights", &[("a.fit", 10), ("B.FIT", 20), ("extra.fit", 1)]);

    assert!(restore_offers(&world.lib, &world.roots()).unwrap().is_empty());
}

#[test]
fn restore_nothing_without_library_location_or_when_unavailable() {
    let world = World::new();
    standard_roots(&world);
    // Projekt 1: nur Archiv.
    world.project(1, "Nur Archiv");
    world.location(1, 1, 2, "NurArchiv", "auto");
    world.light_set(1, 1, "lights", &[("a.fit", 1)]);
    // Projekt 2: Archivordner fehlt.
    world.project(2, "Fehlt");
    world.location(2, 2, 1, "Fehlt", "library");
    world.location(3, 2, 2, "FehltArchiv", "auto");
    world.light_set_state(2, 3, "lights", "missing", &[("a.fit", 1)]);
    // Projekt 3: leerer Archivordner.
    world.project(3, "Leer");
    world.location(4, 3, 1, "Leer", "library");
    world.location(5, 3, 2, "LeerArchiv", "auto");
    world.light_set(3, 5, "lights", &[]);

    assert!(restore_offers(&world.lib, &world.roots()).unwrap().is_empty());
}

// ---------------------------------------------------------------------------------------------------------------
// 4. Siril-Zwischendateien

const PROCESS_DIR: &str = r"E:\ZzLib\M31\process";

fn default_log() -> String {
    [
        r"'C:\Astro\M31\lights\l1.fit' -> 'E:\ZzLib\M31\process\light_00001.fit'",
        "",
        "'C:/Astro/M31/lights/L2.FIT' -> 'E:/ZzLib/M31/process/light_00002.fit'\r",
        r"  'D:\x\l3.fit' -> 'E:\ZzLib\M31\process\light_00003.fit'  ",
        "",
    ]
    .join("\n")
}

/// Index und Dateien eines Projekts mit `process`-Ordner. `log` ist der Inhalt von `light_conversion.txt`.
fn siril_world(log: Option<&str>) -> (World, FakeFs) {
    let world = World::new();
    standard_roots(&world);
    world.project(1, "M31");
    world.location(1, 1, 1, "M31", "library");
    world.folder(1, "lights", "lights");
    world.folder(1, "process", "process");
    world.light_set(1, 1, "lights", &[("l1.fit", 100), ("L2.fit", 100), ("l3.FIT", 100)]);

    let fs = base_fs();
    let lights_dir = Path::new(r"E:\ZzLib\M31\lights");
    for name in ["l1.fit", "L2.fit", "l3.FIT"] {
        fs.put(&lights_dir.join(name), &[0u8; 100]);
    }
    let dir = Path::new(PROCESS_DIR);
    for prefix in ["", "pp_", "r_pp_"] {
        for i in 1..=3 {
            fs.put(&dir.join(format!("{prefix}light_{i:05}.fit")), &[0u8; 1000]);
        }
        fs.put(&dir.join(format!("{prefix}light_.seq")), &[0u8; 10]);
    }
    fs.put(&dir.join("cache").join("a.lst"), &[0u8; 5]);
    fs.put(&dir.join("lights.fit"), &[0u8; 5000]);
    fs.put(&dir.join("result.fit"), &[0u8; 5000]);
    fs.put(&dir.join("r_pp_light_stacked.fit"), &[0u8; 5000]);
    if let Some(text) = log {
        fs.put(&dir.join("light_conversion.txt"), text.as_bytes());
    }
    (world, fs)
}

fn offers_of(world: &World, fs: &FakeFs, kind: CleanupKind) -> Vec<CleanupOffer> {
    cleanup_offers(&world.lib, &world.roots(), fs)
        .unwrap()
        .into_iter()
        .filter(|offer| offer.kind == kind)
        .collect()
}

#[test]
fn siril_offer_lists_exactly_the_intermediates() {
    let (world, fs) = siril_world(Some(&default_log()));
    let offers = offers_of(&world, &fs, CleanupKind::SirilIntermediates);
    assert_eq!(offers.len(), 1);
    let offer = &offers[0];

    let dir = Path::new(PROCESS_DIR);
    let mut expected: Vec<PathBuf> = Vec::new();
    for prefix in ["", "pp_", "r_pp_"] {
        for i in 1..=3 {
            expected.push(dir.join(format!("{prefix}light_{i:05}.fit")));
        }
        expected.push(dir.join(format!("{prefix}light_.seq")));
    }
    expected.push(dir.join("light_conversion.txt"));
    expected.push(dir.join("cache").join("a.lst"));
    expected.sort();

    let mut actual: Vec<PathBuf> = offer.request.items.iter().map(|item| item.path.clone()).collect();
    actual.sort();
    assert_eq!(actual, expected);
    assert!(offer.request.items.iter().all(|item| item.twin.is_none()));
    assert_eq!(offer.files, 14);
    // 9 Bilder zu 1000, 3 Sequenzen zu 10, Protokoll, a.lst zu 5.
    assert_eq!(offer.bytes, 9000 + 30 + fs.stamp_of(&dir.join("light_conversion.txt")).unwrap().size + 5);
    assert_eq!(offer.key, format!("siril:{}", PROCESS_DIR.to_lowercase()));
    assert_eq!(offer.title, format!("Siril-Zwischendateien in {PROCESS_DIR}"));
    assert!(offer.detail.starts_with("3 light_, 3 pp_light_, 3 r_pp_light_"), "{}", offer.detail);
    assert!(offer.detail.contains("3 Sequenzdateien"), "{}", offer.detail);
    assert!(offer.detail.contains("Siril erzeugt sie aus den 3 lights neu."), "{}", offer.detail);
    assert_eq!(offer.project_id, 1);
    assert_eq!(offer.request.project_id, Some(1));
    assert_eq!(offer.request.title, offer.title);
    assert_eq!(offer.request.roots.len(), 3);
}

#[test]
fn siril_never_offers_stacks_and_results() {
    let (world, fs) = siril_world(Some(&default_log()));
    let offers = offers_of(&world, &fs, CleanupKind::SirilIntermediates);
    let names: Vec<String> = offers[0]
        .request
        .items
        .iter()
        .map(|item| item.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    for forbidden in ["lights.fit", "result.fit", "r_pp_light_stacked.fit"] {
        assert!(!names.iter().any(|name| name == forbidden), "{forbidden} darf nicht angeboten werden");
    }
}

#[test]
fn siril_no_offer_when_original_missing_in_index() {
    let log = format!("{}'C:\\x\\l4.fit' -> 'E:\\ZzLib\\M31\\process\\light_00004.fit'\n", default_log());
    let (world, fs) = siril_world(Some(&log));
    assert!(offers_of(&world, &fs, CleanupKind::SirilIntermediates).is_empty());
}

#[test]
fn siril_no_offer_without_log() {
    let (world, fs) = siril_world(None);
    assert!(offers_of(&world, &fs, CleanupKind::SirilIntermediates).is_empty());
}

#[test]
fn siril_no_offer_with_broken_log_line() {
    let log = format!("{}das ist keine Zeile\n", default_log());
    let (world, fs) = siril_world(Some(&log));
    assert!(offers_of(&world, &fs, CleanupKind::SirilIntermediates).is_empty());

    let (world, fs) = siril_world(Some("'a.fit' -> \n"));
    assert!(offers_of(&world, &fs, CleanupKind::SirilIntermediates).is_empty());
}

#[test]
fn siril_no_offer_when_original_only_in_unavailable_folder() {
    let (world, fs) = siril_world(Some(&default_log()));
    world.conn.execute("UPDATE light_set SET state = 'missing' WHERE id = 1", []).unwrap();
    assert!(offers_of(&world, &fs, CleanupKind::SirilIntermediates).is_empty());
}

#[test]
fn siril_no_offer_when_more_images_than_log_lines() {
    let (world, fs) = siril_world(Some(&default_log()));
    fs.put(&Path::new(PROCESS_DIR).join("light_00004.fit"), &[0u8; 10]);
    assert!(offers_of(&world, &fs, CleanupKind::SirilIntermediates).is_empty());
}

#[test]
fn siril_log_alone_is_not_an_offer() {
    let world = World::new();
    standard_roots(&world);
    world.project(1, "M31");
    world.location(1, 1, 1, "M31", "library");
    world.folder(1, "process", "process");
    world.light_set(1, 1, "lights", &[("l1.fit", 100), ("L2.fit", 100), ("l3.FIT", 100)]);
    let fs = base_fs();
    let lights_dir = Path::new(r"E:\ZzLib\M31\lights");
    for name in ["l1.fit", "L2.fit", "l3.FIT"] {
        fs.put(&lights_dir.join(name), &[0u8; 100]);
    }
    fs.put(&Path::new(PROCESS_DIR).join("light_conversion.txt"), default_log().as_bytes());
    assert!(offers_of(&world, &fs, CleanupKind::SirilIntermediates).is_empty());
}

// ---------------------------------------------------------------------------------------------------------------
// 5. Doppelter Original-Stack

const LIGHTS_FIT: &str = r"E:\ZzLib\M31\process\lights.fit";
const OG_FIT: &str = r"E:\ZzLib\M31\process\M31_og.fit";

fn stack_world() -> (World, FakeFs) {
    let world = World::new();
    standard_roots(&world);
    world.project(1, "M31");
    world.location(1, 1, 1, "M31", "library");
    world.image(1, 1, "process/lights.fit", "masterstack");
    world.image(2, 1, "process/M31_og.fit", "stack");
    (world, base_fs())
}

#[test]
fn stack_pair_with_equal_dimensions_is_offered_with_data_ranges() {
    let (world, fs) = stack_world();
    // Gleiche Maße, aber der Kopf der og-Datei ist länger: anderer Anfang des Datenteils.
    fs.put(Path::new(LIGHTS_FIT), &fits(4, 3, 0, 24));
    fs.put(Path::new(OG_FIT), &fits(4, 3, 40, 24));

    let offers = offers_of(&world, &fs, CleanupKind::DuplicateStack);
    assert_eq!(offers.len(), 1);
    let offer = &offers[0];
    assert_eq!(offer.key, format!("stack:{}", LIGHTS_FIT.to_lowercase()));
    assert_eq!(offer.title, format!("Original-Stack {LIGHTS_FIT}"));
    assert!(offer.detail.contains("M31_og.fit"), "{}", offer.detail);
    assert_eq!(offer.files, 1);
    assert_eq!(offer.bytes, 2880 + 24);
    assert_eq!(offer.project_id, 1);
    assert_eq!(offer.request.items.len(), 1);
    let item = &offer.request.items[0];
    assert_eq!(item.path, p(LIGHTS_FIT));
    let twin = item.twin.as_ref().unwrap();
    assert_eq!(twin.path, p(OG_FIT));
    assert_eq!(twin.range, (2880, 24));
    assert_eq!(twin.twin_range, (5760, 24));
}

#[test]
fn stack_without_pair_when_dimensions_differ() {
    let (world, fs) = stack_world();
    fs.put(Path::new(LIGHTS_FIT), &fits(4, 3, 0, 24));
    fs.put(Path::new(OG_FIT), &fits(5, 3, 0, 30));
    assert!(offers_of(&world, &fs, CleanupKind::DuplicateStack).is_empty());
}

#[test]
fn stack_without_pair_when_data_is_longer_than_file() {
    let (world, fs) = stack_world();
    fs.put(Path::new(LIGHTS_FIT), &fits(4, 3, 0, 10));
    fs.put(Path::new(OG_FIT), &fits(4, 3, 0, 24));
    assert!(offers_of(&world, &fs, CleanupKind::DuplicateStack).is_empty());

    let (world, fs) = stack_world();
    fs.put(Path::new(LIGHTS_FIT), &fits(4, 3, 0, 24));
    fs.put(Path::new(OG_FIT), &fits(4, 3, 0, 10));
    assert!(offers_of(&world, &fs, CleanupKind::DuplicateStack).is_empty());
}

#[test]
fn stack_broken_or_missing_heads_are_no_error_and_no_offer() {
    let (world, fs) = stack_world();
    fs.put(Path::new(LIGHTS_FIT), b"das ist kein FITS");
    fs.put(Path::new(OG_FIT), &fits(4, 3, 0, 24));
    assert!(offers_of(&world, &fs, CleanupKind::DuplicateStack).is_empty());

    // og-Datei fehlt ganz.
    let (world, fs) = stack_world();
    fs.put(Path::new(LIGHTS_FIT), &fits(4, 3, 0, 24));
    assert!(offers_of(&world, &fs, CleanupKind::DuplicateStack).is_empty());
}

#[test]
fn stack_third_axis_must_match_and_defaults_to_one() {
    let (world, fs) = stack_world();
    let mut color = fits(4, 3, 0, 0);
    // NAXIS 3 mit NAXIS3 = 3: Karten ersetzen den Anfang des Kopfes nicht, daher neu bauen.
    let mut cards = vec![
        card("SIMPLE", "T"),
        card("BITPIX", "16"),
        card("NAXIS", "3"),
        card("NAXIS1", "4"),
        card("NAXIS2", "3"),
        card("NAXIS3", "3"),
        "END".to_string(),
    ];
    color.clear();
    for text in cards.drain(..) {
        let mut line = text.into_bytes();
        line.resize(80, b' ');
        color.extend_from_slice(&line);
    }
    color.resize(2880, b' ');
    color.extend(std::iter::repeat_n(7u8, 72));
    fs.put(Path::new(LIGHTS_FIT), &fits(4, 3, 0, 24));
    fs.put(Path::new(OG_FIT), &color);
    assert!(offers_of(&world, &fs, CleanupKind::DuplicateStack).is_empty());
}

// ---------------------------------------------------------------------------------------------------------------
// 6. Doppelte lights-Ordner

fn lights_pair(world: &World, project: i64, loc_base: i64, set_base: i64, a: (i64, &[(&str, u64)]), b: (i64, &[(&str, u64)])) {
    world.project(project, &format!("P{project}"));
    world.location(loc_base, project, a.0, &format!("P{project}"), "auto");
    world.location(loc_base + 1, project, b.0, &format!("P{project}"), "auto");
    world.light_set(set_base, loc_base, "lights", a.1);
    world.light_set(set_base + 1, loc_base + 1, "lights", b.1);
}

#[test]
fn duplicate_lights_subset_is_offered_with_twins_in_larger_folder() {
    let world = World::new();
    standard_roots(&world);
    lights_pair(
        &world,
        1,
        1,
        1,
        (2, &[("f1.fit", 1), ("f2.fit", 2)]),
        (3, &[("f1.FIT", 1), ("f2.fit", 2), ("f3.fit", 3)]),
    );
    // Bibliothek mit denselben Dateien: nie Zwilling.
    world.location(10, 1, 1, "P1", "library");
    world.light_set(10, 10, "lights", &[("f1.fit", 1), ("f2.fit", 2), ("f3.fit", 3), ("f4.fit", 4)]);

    let fs = base_fs();
    let offers = offers_of(&world, &fs, CleanupKind::DuplicateLights);
    assert_eq!(offers.len(), 1);
    let offer = &offers[0];
    assert_eq!(offer.key, r"lights:d:\zzarch\p1\lights");
    assert_eq!(offer.title, r"Doppelte lights: D:\ZzArch\P1\lights");
    assert_eq!(
        offer.detail,
        r"Alle 2 Dateien liegen gleich auch in D:\ZzArch2\P1\lights (3 Dateien). Vor dem Löschen wird jede Datei verglichen."
    );
    assert_eq!(offer.files, 2);
    assert_eq!(offer.bytes, 3);
    assert_eq!(offer.project_id, 1);
    assert_eq!(offer.request.project_id, Some(1));
    let items = &offer.request.items;
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].path, p(r"D:\ZzArch\P1\lights\f1.fit"));
    let twin = items[0].twin.as_ref().unwrap();
    assert_eq!(twin.path, p(r"D:\ZzArch2\P1\lights\f1.FIT"));
    assert_eq!((twin.range, twin.twin_range), ((0, 1), (0, 1)));
    assert_eq!(items[1].path, p(r"D:\ZzArch\P1\lights\f2.fit"));
    let twin = items[1].twin.as_ref().unwrap();
    assert_eq!(twin.path, p(r"D:\ZzArch2\P1\lights\f2.fit"));
    assert_eq!((twin.range, twin.twin_range), ((0, 2), (0, 2)));
}

#[test]
fn duplicate_lights_equal_folders_offer_only_the_later_root() {
    let world = World::new();
    standard_roots(&world);
    let files: &[(&str, u64)] = &[("f1.fit", 1), ("f2.fit", 2)];
    lights_pair(&world, 1, 1, 1, (2, files), (3, files));

    let offers = offers_of(&world, &base_fs(), CleanupKind::DuplicateLights);
    assert_eq!(offers.len(), 1);
    assert_eq!(offers[0].title, r"Doppelte lights: D:\ZzArch2\P1\lights");
    assert!(offers[0].detail.contains(r"D:\ZzArch\P1\lights"), "{}", offers[0].detail);
}

#[test]
fn duplicate_lights_equal_folders_in_same_root_offer_the_larger_id() {
    let world = World::new();
    standard_roots(&world);
    world.project(1, "P1");
    world.location(1, 1, 2, "P1", "auto");
    world.location(2, 1, 2, "P1b", "auto");
    let files: &[(&str, u64)] = &[("f1.fit", 1)];
    world.light_set(1, 1, "lights", files);
    world.light_set(2, 2, "lights", files);

    let offers = offers_of(&world, &base_fs(), CleanupKind::DuplicateLights);
    assert_eq!(offers.len(), 1);
    assert_eq!(offers[0].title, r"Doppelte lights: D:\ZzArch\P1b\lights");
}

#[test]
fn duplicate_lights_library_is_never_candidate() {
    let world = World::new();
    standard_roots(&world);
    world.project(1, "P1");
    world.location(1, 1, 1, "P1", "library");
    world.location(2, 1, 2, "P1", "auto");
    let files: &[(&str, u64)] = &[("f1.fit", 1), ("f2.fit", 2)];
    world.light_set(1, 1, "lights", files);
    world.light_set(2, 2, "lights", files);
    // Archiv hat zusätzlich mehr: Bibliothek wäre Teilmenge, darf aber nicht angeboten werden.
    world.light_set(3, 2, "mehr", &[("f1.fit", 1), ("f2.fit", 2), ("f3.fit", 3)]);

    let offers = offers_of(&world, &base_fs(), CleanupKind::DuplicateLights);
    // Nur der Archivordner `lights` ist Teilmenge des Archivordners `mehr`, nie die Bibliothek.
    assert_eq!(offers.len(), 1);
    assert_eq!(offers[0].title, r"Doppelte lights: D:\ZzArch\P1\lights");
    assert!(offers[0].detail.contains(r"D:\ZzArch\P1\mehr"));
}

#[test]
fn duplicate_lights_different_size_is_no_duplicate() {
    let world = World::new();
    standard_roots(&world);
    lights_pair(
        &world,
        1,
        1,
        1,
        (2, &[("f1.fit", 1), ("f2.fit", 2)]),
        (3, &[("f1.fit", 1), ("f2.fit", 9), ("f3.fit", 3)]),
    );
    assert!(offers_of(&world, &base_fs(), CleanupKind::DuplicateLights).is_empty());
}

#[test]
fn duplicate_lights_ignores_other_projects_and_unavailable_folders() {
    let world = World::new();
    standard_roots(&world);
    world.project(1, "P1");
    world.project(2, "P2");
    world.location(1, 1, 2, "P1", "auto");
    world.location(2, 2, 3, "P2", "auto");
    world.location(3, 1, 3, "P1", "auto");
    let files: &[(&str, u64)] = &[("f1.fit", 1)];
    world.light_set(1, 1, "lights", files);
    world.light_set(2, 2, "lights", files);
    world.light_set_state(3, 3, "lights", "missing", files);

    assert!(offers_of(&world, &base_fs(), CleanupKind::DuplicateLights).is_empty());
}

#[test]
fn duplicate_lights_twin_is_the_largest_folder() {
    let world = World::new();
    standard_roots(&world);
    world.project(1, "P1");
    world.location(1, 1, 2, "P1", "auto");
    world.location(2, 1, 3, "P1", "auto");
    world.location(3, 1, 3, "P1x", "auto");
    world.light_set(1, 1, "lights", &[("a.fit", 1)]);
    world.light_set(2, 2, "lights", &[("a.fit", 1), ("b.fit", 1)]);
    world.light_set(3, 3, "lights", &[("a.fit", 1), ("b.fit", 1), ("c.fit", 1)]);

    let offers = offers_of(&world, &base_fs(), CleanupKind::DuplicateLights);
    let offer = offers.iter().find(|offer| offer.title.ends_with(r"D:\ZzArch\P1\lights")).unwrap();
    assert!(offer.detail.contains(r"D:\ZzArch2\P1x\lights (3 Dateien)"), "{}", offer.detail);
    // Auch der Ordner mit zwei Dateien ist Teilmenge des mit drei.
    assert_eq!(offers.len(), 2);
}

// ---------------------------------------------------------------------------------------------------------------
// 7. Reihenfolge, Schlüssel, Pfade

#[test]
fn cleanup_offers_are_sorted_by_bytes_with_stable_keys() {
    let world = World::new();
    standard_roots(&world);
    // Doppelte lights, klein und groß.
    lights_pair(&world, 1, 1, 1, (2, &[("a.fit", 3)]), (3, &[("a.fit", 3), ("b.fit", 3)]));
    lights_pair(&world, 2, 3, 3, (2, &[("a.fit", 5000), ("b.fit", 5000)]), (3, &[("a.fit", 5000), ("b.fit", 5000)]));
    // Stack mit 2.904 Bytes.
    world.project(3, "M31");
    world.location(5, 3, 1, "M31", "library");
    world.image(1, 5, "process/lights.fit", "masterstack");
    world.image(2, 5, "process/M31_og.fit", "stack");
    let fs = base_fs();
    fs.put(Path::new(LIGHTS_FIT), &fits(4, 3, 0, 24));
    fs.put(Path::new(OG_FIT), &fits(4, 3, 40, 24));

    let first = cleanup_offers(&world.lib, &world.roots(), &fs).unwrap();
    let second = cleanup_offers(&world.lib, &world.roots(), &fs).unwrap();
    let keys = |offers: &[CleanupOffer]| offers.iter().map(|offer| offer.key.clone()).collect::<Vec<_>>();
    assert_eq!(keys(&first), keys(&second));

    assert_eq!(first.len(), 3);
    assert!(first.windows(2).all(|pair| pair[0].bytes >= pair[1].bytes));
    assert_eq!(first[0].kind, CleanupKind::DuplicateLights);
    assert_eq!(first[0].bytes, 10000);
    assert_eq!(first[1].kind, CleanupKind::DuplicateStack);
    assert_eq!(first[2].kind, CleanupKind::DuplicateLights);
    assert_eq!(first[2].bytes, 3);
    for offer in &first {
        let (prefix, path) = offer.key.split_once(':').unwrap();
        assert!(matches!(prefix, "siril" | "stack" | "lights"));
        assert_eq!(path, path.to_lowercase());
        assert_eq!(offer.request.roots.len(), 3);
        assert_eq!(offer.request.title, offer.title);
        assert_eq!(offer.request.project_id, Some(offer.project_id));
    }
    assert_eq!(first[0].request.items[0].path, p(r"D:\ZzArch2\P2\lights\a.fit"));
}

#[test]
fn thousands_in_messages_use_a_dot() {
    let world = World::new();
    standard_roots(&world);
    let names: Vec<String> = (0..1134).map(|i| format!("f{i:04}.fit")).collect();
    let files: Vec<(&str, u64)> = names.iter().map(|name| (name.as_str(), 1u64)).collect();
    lights_pair(&world, 1, 1, 1, (2, &files), (3, &files));

    let offers = offers_of(&world, &base_fs(), CleanupKind::DuplicateLights);
    assert_eq!(offers.len(), 1);
    assert!(offers[0].detail.starts_with("Alle 1.134 Dateien"), "{}", offers[0].detail);
    assert!(offers[0].detail.contains("(1.134 Dateien)"), "{}", offers[0].detail);
}

#[test]
fn cleanup_does_not_touch_the_file_system_beyond_reading() {
    let (world, fs) = siril_world(Some(&default_log()));
    let before = fs.file_paths();
    let _ = cleanup_offers(&world.lib, &world.roots(), &fs).unwrap();
    assert_eq!(fs.file_paths(), before);
    assert!(fs.op_names().iter().all(|name| matches!(*name, "list_dir" | "read_head" | "probe")));
    let _: &dyn Fs = &fs;
}
