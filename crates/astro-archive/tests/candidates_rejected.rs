//! Unabhängige Tests für Angebote und Aussortier-Anfragen mit `aussortiert` (`light_set.rejected = 1`) in
//! `candidates`. Alle Ordner und Dateien liegen nur im künstlichen Index (TempDir) und in `FakeFs`.

use astro_archive::candidates::{
    CleanupKind, RejectedPart, allowed_roots, archive_offers, cleanup_offers, restore_offers, sort_requests,
};
use astro_archive::fake::FakeFs;
use astro_archive::plan::plan_sort;
use astro_archive::{AllowedRoot, JobKind};
use astro_index::Library;
use rusqlite::{Connection, params};
use std::path::{Path, PathBuf};
use tempfile::TempDir;

const VOL_E: &str = r"\\?\Volume{eeee}\";
const VOL_D: &str = r"\\?\Volume{dddd}\";
const VOL_F: &str = r"\\?\Volume{ffff}\";

/// Künstlicher Index mit direkt eingefügten Tabellenzeilen.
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

    fn set_location_present(&self, id: i64, present: bool) {
        self.conn
            .execute("UPDATE location SET present = ?1 WHERE id = ?2", params![present, id])
            .unwrap();
    }

    fn light_set(&self, id: i64, location: i64, rel_path: &str, files: &[(&str, u64)]) {
        self.light_set_full(id, location, rel_path, "present", false, files);
    }

    fn rejected_set(&self, id: i64, location: i64, rel_path: &str, files: &[(&str, u64)]) {
        self.light_set_full(id, location, rel_path, "present", true, files);
    }

    fn light_set_full(
        &self,
        id: i64,
        location: i64,
        rel_path: &str,
        state: &str,
        rejected: bool,
        files: &[(&str, u64)],
    ) {
        self.conn
            .execute(
                "INSERT INTO light_set (id, location_id, rel_path, state, rejected) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, location, rel_path, state, rejected],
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

fn lights_input(items: &[(&str, u64)]) -> Vec<(String, u64)> {
    items.iter().map(|(name, size)| ((*name).to_string(), *size)).collect()
}

// ---------------------------------------------------------------------------------------------------------------
// 1. archive_offers (Regeln 1 bis 5)

#[test]
fn archive_lights_with_rejected_beside_produces_single_offer_counting_only_lights() {
    let world = World::new();
    standard_roots(&world);
    world.project(1, "Sichel");
    world.location(1, 1, 1, "Sichel", "library");
    world.light_set(1, 1, "lights", &[("a.fit", 100), ("b.fit", 250)]);
    world.rejected_set(2, 1, "aussortiert", &[("bad1.fit", 40), ("bad2.fit", 50), ("bad3.fit", 60)]);

    let offers = archive_offers(&world.lib, &world.roots()).unwrap();
    assert_eq!(offers.len(), 1);
    let offer = &offers[0];
    assert_eq!(offer.project_id, 1);
    assert_eq!(offer.light_set_id, 1);
    assert_eq!(offer.source, p(r"E:\ZzLib\Sichel\lights"));
    assert_eq!(offer.target, p(r"D:\ZzArch\Sichel\lights"));
    assert_eq!(offer.files, 2);
    assert_eq!(offer.bytes, 350);
    assert_eq!(offer.existing_at_target, 0);
    assert!(!offer.only_rejected);
    assert_eq!(
        offer.rejected,
        Some(RejectedPart {
            light_set_id: 2,
            source: p(r"E:\ZzLib\Sichel\aussortiert"),
            target: p(r"D:\ZzArch\Sichel\aussortiert"),
            files: 3,
            bytes: 150,
        })
    );
}

#[test]
fn archive_lights_ignores_empty_or_missing_rejected_beside() {
    let world = World::new();
    standard_roots(&world);

    world.project(1, "Leer");
    world.location(1, 1, 1, "Leer", "library");
    world.light_set(1, 1, "lights", &[("a.fit", 100)]);
    world.rejected_set(2, 1, "aussortiert", &[]);

    world.project(2, "Fehlt");
    world.location(2, 2, 1, "Fehlt", "library");
    world.light_set(3, 2, "lights", &[("b.fit", 200)]);
    world.light_set_full(4, 2, "aussortiert", "missing", true, &[("bad.fit", 50)]);

    let mut offers = archive_offers(&world.lib, &world.roots()).unwrap();
    offers.sort_by_key(|offer| offer.project_id);
    assert_eq!(offers.len(), 2);
    assert!(!offers[0].only_rejected);
    assert_eq!(offers[0].rejected, None);
    assert!(!offers[1].only_rejected);
    assert_eq!(offers[1].rejected, None);
}

#[test]
fn archive_lights_already_in_archive_places_rejected_target_beside_it() {
    let world = World::new();
    standard_roots(&world);
    world.project(1, "Sichel");
    world.location(1, 1, 1, "Sichel", "library");
    world.light_set(1, 1, "lights", &[("a.fit", 10), ("b.fit", 20)]);
    world.rejected_set(2, 1, "aussortiert", &[("bad1.fit", 7), ("bad2.fit", 8)]);
    // Bestehende lights liegen im zweiten Archiv unter anderem Projektnamen.
    world.location(2, 1, 3, "SichelAlt", "auto");
    world.light_set(3, 2, "Lights", &[("A.FIT", 10)]);
    // Selbst ein aussortiert im ersten Archiv darf rejected.target nicht von den lights weglenken.
    world.location(3, 1, 2, "Sichel", "auto");
    world.rejected_set(4, 3, "aussortiert", &[("bad1.fit", 7)]);

    // Auch verschachtelt unter einem Unterordner.
    world.project(2, "M42");
    world.location(4, 2, 1, "M42", "library");
    world.light_set(5, 4, "2026-12-06/lights", &[("c.fit", 30)]);
    world.rejected_set(6, 4, "2026-12-06/aussortiert", &[("bad3.fit", 9)]);
    world.location(5, 2, 3, "M42Archiv", "auto");
    world.light_set(7, 5, "2026-12-06/Lights", &[("c.fit", 30)]);

    let mut offers = archive_offers(&world.lib, &world.roots()).unwrap();
    offers.sort_by_key(|offer| offer.project_id);
    assert_eq!(offers.len(), 2);

    assert_eq!(offers[0].target, p(r"D:\ZzArch2\SichelAlt\Lights"));
    assert_eq!(offers[0].existing_at_target, 1);
    assert_eq!(offers[0].files, 2);
    assert_eq!(offers[0].bytes, 30);
    assert!(!offers[0].only_rejected);
    assert_eq!(
        offers[0].rejected,
        Some(RejectedPart {
            light_set_id: 2,
            source: p(r"E:\ZzLib\Sichel\aussortiert"),
            target: p(r"D:\ZzArch2\SichelAlt\aussortiert"),
            files: 2,
            bytes: 15,
        })
    );

    assert_eq!(offers[1].target, p(r"D:\ZzArch2\M42Archiv\2026-12-06\Lights"));
    assert_eq!(
        offers[1].rejected,
        Some(RejectedPart {
            light_set_id: 6,
            source: p(r"E:\ZzLib\M42\2026-12-06\aussortiert"),
            target: p(r"D:\ZzArch2\M42Archiv\2026-12-06\aussortiert"),
            files: 1,
            bytes: 9,
        })
    );
}

#[test]
fn archive_standalone_rejected_when_lights_are_gone_empty_or_missing() {
    let world = World::new();
    standard_roots(&world);

    // lights weg (gar nicht im Index)
    world.project(1, "Weg");
    world.location(1, 1, 1, "Weg", "library");
    world.rejected_set(1, 1, "aussortiert", &[("r1.fit", 10), ("r2.fit", 25)]);

    // lights leer
    world.project(2, "Leer");
    world.location(2, 2, 1, "Leer", "library");
    world.light_set(2, 2, "lights", &[]);
    world.rejected_set(3, 2, "aussortiert", &[("r3.fit", 40)]);

    // lights als fehlend markiert
    world.project(3, "Fehlt");
    world.location(3, 3, 1, "Fehlt", "library");
    world.light_set_full(4, 3, "lights", "missing", false, &[("l.fit", 99)]);
    world.rejected_set(5, 3, "aussortiert", &[("r4.fit", 50)]);

    let mut offers = archive_offers(&world.lib, &world.roots()).unwrap();
    offers.sort_by_key(|offer| offer.project_id);
    assert_eq!(offers.len(), 3);

    assert_eq!(offers[0].light_set_id, 1);
    assert_eq!(offers[0].source, p(r"E:\ZzLib\Weg\aussortiert"));
    assert_eq!(offers[0].target, p(r"D:\ZzArch\Weg\aussortiert"));
    assert_eq!(offers[0].files, 2);
    assert_eq!(offers[0].bytes, 35);
    assert_eq!(offers[0].existing_at_target, 0);
    assert!(offers[0].only_rejected);
    assert_eq!(offers[0].rejected, None);

    assert_eq!(offers[1].light_set_id, 3);
    assert_eq!(offers[1].source, p(r"E:\ZzLib\Leer\aussortiert"));
    assert_eq!(offers[1].target, p(r"D:\ZzArch\Leer\aussortiert"));
    assert_eq!(offers[1].files, 1);
    assert_eq!(offers[1].bytes, 40);
    assert!(offers[1].only_rejected);
    assert_eq!(offers[1].rejected, None);

    assert_eq!(offers[2].light_set_id, 5);
    assert_eq!(offers[2].source, p(r"E:\ZzLib\Fehlt\aussortiert"));
    assert_eq!(offers[2].target, p(r"D:\ZzArch\Fehlt\aussortiert"));
    assert_eq!(offers[2].files, 1);
    assert_eq!(offers[2].bytes, 50);
    assert!(offers[2].only_rejected);
    assert_eq!(offers[2].rejected, None);
}

#[test]
fn archive_standalone_rejected_reuses_existing_archive_rejected_folder() {
    let world = World::new();
    standard_roots(&world);
    world.project(1, "M31");
    world.location(1, 1, 1, "M31", "library");
    world.rejected_set(1, 1, "aussortiert", &[("r1.fit", 10), ("r2.fit", 20)]);
    world.location(2, 1, 3, "M31Alt", "auto");
    world.light_set(2, 2, "lights", &[("r1.fit", 10), ("r2.fit", 20)]);
    world.rejected_set(3, 2, "Aussortiert", &[("R1.FIT", 10), ("r2.fit", 99)]);

    let offers = archive_offers(&world.lib, &world.roots()).unwrap();
    assert_eq!(offers.len(), 1);
    let offer = &offers[0];
    assert_eq!(offer.light_set_id, 1);
    assert_eq!(offer.target, p(r"D:\ZzArch2\M31Alt\Aussortiert"));
    assert_eq!(offer.existing_at_target, 1);
    assert_eq!(offer.files, 2);
    assert_eq!(offer.bytes, 30);
    assert!(offer.only_rejected);
    assert_eq!(offer.rejected, None);
}

#[test]
fn archive_standalone_rejected_goes_beside_the_archived_lights_never_into_them() {
    // Der Archivordner heißt anders als der Projektordner: Ziel ist `aussortiert` neben den lights von dort (Prüfung 33,
    // B13), nie der lights-Ordner selbst und kein aussortiert unter anderem rel_path. Leeres aussortiert ergibt nichts.
    let world = World::new();
    standard_roots(&world);

    world.project(1, "M31");
    world.location(1, 1, 1, "M31", "library");
    world.rejected_set(1, 1, "aussortiert", &[("r1.fit", 10)]);
    world.location(2, 1, 3, "M31Alt", "auto");
    world.light_set(2, 2, "lights", &[("r1.fit", 10)]);
    world.rejected_set(4, 2, "2026-12-05/aussortiert", &[("r1.fit", 10)]);

    world.project(2, "NurLeer");
    world.location(3, 2, 1, "NurLeer", "library");
    world.rejected_set(5, 3, "aussortiert", &[]);

    let offers = archive_offers(&world.lib, &world.roots()).unwrap();
    assert_eq!(offers.len(), 1);
    let offer = &offers[0];
    assert_eq!(offer.project_id, 1);
    assert_eq!(offer.target, p(r"D:\ZzArch2\M31Alt\aussortiert"));
    assert_eq!(offer.existing_at_target, 0);
    assert!(offer.only_rejected);
    assert_eq!(offer.rejected, None);
}

#[test]
fn archive_rejected_in_other_subfolder_or_other_location_gets_own_offer() {
    let world = World::new();
    standard_roots(&world);
    world.root(4, r"E:\ZzLib2", "library", Some(VOL_E), true);

    // Anderer Unterordner im selben Projektordner.
    world.project(1, "M42");
    world.location(1, 1, 1, "M42", "library");
    world.light_set(1, 1, "2026-12-06/lights", &[("a.fit", 100)]);
    world.rejected_set(2, 1, "2026-12-05/aussortiert", &[("b.fit", 50)]);

    // Gleicher relativer Elternordner (""), aber zwei verschiedene Bibliotheks-Orte desselben Projekts.
    world.project(2, "M45");
    world.location(2, 2, 1, "M45", "library");
    world.light_set(3, 2, "lights", &[("c.fit", 80)]);
    world.location(3, 2, 4, "M45", "library");
    world.rejected_set(4, 3, "aussortiert", &[("d.fit", 40)]);

    let mut offers = archive_offers(&world.lib, &world.roots()).unwrap();
    offers.sort_by_key(|offer| offer.light_set_id);
    assert_eq!(offers.len(), 4);

    assert_eq!(offers[0].source, p(r"E:\ZzLib\M42\2026-12-06\lights"));
    assert_eq!(offers[0].target, p(r"D:\ZzArch\M42\2026-12-06\lights"));
    assert!(!offers[0].only_rejected);
    assert_eq!(offers[0].rejected, None);

    assert_eq!(offers[1].source, p(r"E:\ZzLib\M42\2026-12-05\aussortiert"));
    assert_eq!(offers[1].target, p(r"D:\ZzArch\M42\2026-12-05\aussortiert"));
    assert!(offers[1].only_rejected);
    assert_eq!(offers[1].rejected, None);

    assert_eq!(offers[2].source, p(r"E:\ZzLib\M45\lights"));
    assert!(!offers[2].only_rejected);
    assert_eq!(offers[2].rejected, None);

    assert_eq!(offers[3].source, p(r"E:\ZzLib2\M45\aussortiert"));
    assert_eq!(offers[3].target, p(r"D:\ZzArch\M45\aussortiert"));
    assert!(offers[3].only_rejected);
    assert_eq!(offers[3].rejected, None);
}

#[test]
fn archive_rejected_in_same_subfolder_attaches_to_lights() {
    // Gegenprobe zu Regel 4: Liegen lights und aussortiert im selben Unterordner (auch mit anderer
    // Groß-/Kleinschreibung), entsteht nur ein Angebot.
    let world = World::new();
    standard_roots(&world);

    world.project(1, "M42");
    world.location(1, 1, 1, "M42", "library");
    world.light_set(1, 1, "2026-12-06/lights", &[("a.fit", 100)]);
    world.rejected_set(2, 1, "2026-12-06/aussortiert", &[("b.fit", 50)]);

    world.project(2, "M33");
    world.location(2, 2, 1, "M33", "library");
    world.light_set(3, 2, "Nacht1/Lights", &[("c.fit", 70)]);
    world.rejected_set(4, 2, "NACHT1/aussortiert", &[("d.fit", 60)]);

    let mut offers = archive_offers(&world.lib, &world.roots()).unwrap();
    offers.sort_by_key(|offer| offer.project_id);
    assert_eq!(offers.len(), 2);

    assert!(!offers[0].only_rejected);
    assert_eq!(
        offers[0].rejected,
        Some(RejectedPart {
            light_set_id: 2,
            source: p(r"E:\ZzLib\M42\2026-12-06\aussortiert"),
            target: p(r"D:\ZzArch\M42\2026-12-06\aussortiert"),
            files: 1,
            bytes: 50,
        })
    );

    assert!(!offers[1].only_rejected);
    assert_eq!(
        offers[1].rejected,
        Some(RejectedPart {
            light_set_id: 4,
            source: p(r"E:\ZzLib\M33\NACHT1\aussortiert"),
            target: p(r"D:\ZzArch\M33\Nacht1\aussortiert"),
            files: 1,
            bytes: 60,
        })
    );
}

#[test]
fn archive_skips_unreachable_drives_and_missing_rejected() {
    let world = World::new();
    standard_roots(&world);
    world.root(4, r"F:\ZzOfflineLib", "library", Some(VOL_F), false);

    // Nicht erreichbares Bibliotheks-Laufwerk: weder lights+aussortiert noch einzelnes aussortiert.
    world.project(1, "OfflineBeide");
    world.location(1, 1, 4, "OfflineBeide", "library");
    world.light_set(1, 1, "lights", &[("a.fit", 10)]);
    world.rejected_set(2, 1, "aussortiert", &[("b.fit", 20)]);

    world.project(2, "OfflineNurAussortiert");
    world.location(2, 2, 4, "OfflineNurAussortiert", "library");
    world.rejected_set(3, 2, "aussortiert", &[("c.fit", 30)]);

    // Ort verschwunden (present = 0) oder Ordner fehlt (state = missing).
    world.project(3, "OrtWeg");
    world.location(3, 3, 1, "OrtWeg", "library");
    world.set_location_present(3, false);
    world.rejected_set(4, 3, "aussortiert", &[("d.fit", 40)]);

    world.project(4, "OrdnerFehlt");
    world.location(4, 4, 1, "OrdnerFehlt", "library");
    world.light_set_full(5, 4, "aussortiert", "missing", true, &[("e.fit", 50)]);

    assert!(archive_offers(&world.lib, &world.roots()).unwrap().is_empty());

    // Archivlaufwerk noch nie erreichbar gewesen (keine volume_guid): kein Ziel, also kein Angebot.
    let no_archive = World::new();
    no_archive.root(1, r"E:\ZzLib", "library", Some(VOL_E), true);
    no_archive.root(2, r"D:\ZzArch", "archive", None, false);
    no_archive.project(1, "M31");
    no_archive.location(1, 1, 1, "M31", "library");
    no_archive.rejected_set(1, 1, "aussortiert", &[("a.fit", 50)]);
    assert!(archive_offers(&no_archive.lib, &no_archive.roots()).unwrap().is_empty());
}

// ---------------------------------------------------------------------------------------------------------------
// 2. restore_offers

#[test]
fn restore_never_offers_rejected_as_source() {
    let world = World::new();
    standard_roots(&world);

    // Nur aussortiert im Archiv.
    world.project(1, "NurAussortiert");
    world.location(1, 1, 1, "NurAussortiert", "library");
    world.location(2, 1, 2, "NurAussortiert", "auto");
    world.rejected_set(1, 2, "aussortiert", &[("r1.fit", 100)]);

    // lights und aussortiert im Archiv: nur lights darf angeboten werden.
    world.project(2, "Beide");
    world.location(3, 2, 1, "Beide", "library");
    world.location(4, 2, 2, "Beide", "auto");
    world.light_set(2, 4, "lights", &[("l1.fit", 200)]);
    world.rejected_set(3, 4, "aussortiert", &[("r2.fit", 100)]);

    let offers = restore_offers(&world.lib, &world.roots()).unwrap();
    assert_eq!(offers.len(), 1);
    assert_eq!(offers[0].project_id, 2);
    assert_eq!(offers[0].light_set_id, 2);
    assert_eq!(offers[0].source, p(r"D:\ZzArch\Beide\lights"));
    assert_eq!(offers[0].target, p(r"E:\ZzLib\Beide\lights"));
}

#[test]
fn restore_never_uses_rejected_as_target_or_existing_copy() {
    let world = World::new();
    standard_roots(&world);

    // Dateien liegen in der Bibliothek nur in aussortiert: kein Ziel und nicht als vorhanden gezählt.
    world.project(1, "M31");
    world.location(1, 1, 1, "M31", "library");
    world.rejected_set(1, 1, "aussortiert", &[("a.fit", 10), ("b.fit", 20)]);
    world.location(2, 1, 2, "M31", "auto");
    world.light_set(2, 2, "lights", &[("a.fit", 10), ("b.fit", 20)]);

    // Selbst bei gleichem rel_path darf ein als rejected markierter Bibliotheksordner nicht als Ziel zählen.
    world.project(2, "M42");
    world.location(3, 2, 1, "M42", "library");
    world.rejected_set(3, 3, "lights", &[("c.fit", 30)]);
    world.location(4, 2, 2, "M42", "auto");
    world.light_set(4, 4, "lights", &[("c.fit", 30)]);

    let mut offers = restore_offers(&world.lib, &world.roots()).unwrap();
    offers.sort_by_key(|offer| offer.project_id);
    assert_eq!(offers.len(), 2);
    assert_eq!(offers[0].target, p(r"E:\ZzLib\M31\lights"));
    assert_eq!(offers[0].existing_at_target, 0);
    assert_eq!(offers[1].target, p(r"E:\ZzLib\M42\lights"));
    assert_eq!(offers[1].existing_at_target, 0);
}

// ---------------------------------------------------------------------------------------------------------------
// 3. cleanup_offers (duplicateLights)

#[test]
fn cleanup_duplicate_lights_ignores_pairs_involving_rejected() {
    let world = World::new();
    standard_roots(&world);
    let files: &[(&str, u64)] = &[("a.fit", 10)];
    let superset: &[(&str, u64)] = &[("a.fit", 10), ("b.fit", 20)];

    // Projekt 1: lights Teilmenge von aussortiert in anderem Archiv.
    world.project(1, "P1");
    world.location(1, 1, 2, "P1", "auto");
    world.location(2, 1, 3, "P1", "auto");
    world.light_set(1, 1, "lights", files);
    world.rejected_set(2, 2, "aussortiert", superset);

    // Projekt 2: aussortiert Teilmenge von lights in anderem Archiv.
    world.project(2, "P2");
    world.location(3, 2, 2, "P2", "auto");
    world.location(4, 2, 3, "P2", "auto");
    world.rejected_set(3, 3, "aussortiert", files);
    world.light_set(4, 4, "lights", superset);

    // Projekt 3: lights und aussortiert im selben Archivordner mit gleichen Dateien.
    world.project(3, "P3");
    world.location(5, 3, 2, "P3", "auto");
    world.light_set(5, 5, "lights", files);
    world.rejected_set(6, 5, "aussortiert", files);

    // Projekt 4: zwei aussortiert-Ordner in zwei Archiven.
    world.project(4, "P4");
    world.location(6, 4, 2, "P4", "auto");
    world.location(7, 4, 3, "P4", "auto");
    world.rejected_set(7, 6, "aussortiert", files);
    world.rejected_set(8, 7, "aussortiert", files);

    // Gegenprobe (Projekt 5): zwei echte lights-Ordner in zwei Archiven ergeben ein Angebot.
    world.project(5, "P5");
    world.location(8, 5, 2, "P5", "auto");
    world.location(9, 5, 3, "P5", "auto");
    world.light_set(9, 8, "lights", files);
    world.light_set(10, 9, "lights", files);

    let fs = base_fs();
    let offers: Vec<_> = cleanup_offers(&world.lib, &world.roots(), &fs)
        .unwrap()
        .into_iter()
        .filter(|offer| offer.kind == CleanupKind::DuplicateLights)
        .collect();
    assert_eq!(offers.len(), 1);
    assert_eq!(offers[0].project_id, 5);
}

// ---------------------------------------------------------------------------------------------------------------
// 4. sort_requests (Regeln 6 bis 10)

#[test]
fn sort_out_creates_request_for_each_matching_non_rejected_folder_on_e_and_d() {
    let world = World::new();
    standard_roots(&world);
    world.project(1, "M31");
    world.location(1, 1, 1, "M31", "library");
    world.location(2, 1, 2, "M31", "auto");
    world.light_set(1, 1, "lights", &[("Light_01.fit", 100), ("keep.fit", 200)]);
    world.light_set(2, 2, "lights", &[("light_01.FIT", 100), ("light_02.fit", 300)]);
    world.light_set(3, 1, "2026-12-06/Lights", &[("light_02.fit", 300)]);
    // Ordner ohne Treffer und schon aussortierter Ordner dürfen keine Anfrage ergeben.
    world.light_set(4, 1, "2026-12-07/lights", &[("other.fit", 400)]);
    world.rejected_set(5, 1, "aussortiert", &[("light_01.fit", 100)]);

    let roots = world.roots();
    let mut requests = sort_requests(
        &world.lib,
        &roots,
        1,
        &lights_input(&[("LIGHT_01.FIT", 100), ("LIGHT_02.FIT", 300)]),
        true,
        "M31: aussortieren",
    )
    .unwrap();
    requests.sort_by(|a, b| a.source_dir.cmp(&b.source_dir));

    assert_eq!(requests.len(), 3);

    assert_eq!(requests[0].source_dir, p(r"D:\ZzArch\M31\lights"));
    assert_eq!(requests[0].target_dir, p(r"D:\ZzArch\M31\aussortiert"));
    assert_eq!(requests[0].files, ["light_01.FIT", "light_02.fit"]);

    assert_eq!(requests[1].source_dir, p(r"E:\ZzLib\M31\2026-12-06\Lights"));
    assert_eq!(requests[1].target_dir, p(r"E:\ZzLib\M31\2026-12-06\aussortiert"));
    assert_eq!(requests[1].files, ["light_02.fit"]);

    assert_eq!(requests[2].source_dir, p(r"E:\ZzLib\M31\lights"));
    assert_eq!(requests[2].target_dir, p(r"E:\ZzLib\M31\aussortiert"));
    assert_eq!(requests[2].files, ["Light_01.fit"]);

    for req in &requests {
        assert_eq!(req.project_id, Some(1));
        assert_eq!(req.title, "M31: aussortieren");
        assert_eq!(req.roots, roots);
    }
}

#[test]
fn sort_back_targets_non_empty_lights_neighbour_regardless_of_spelling() {
    let world = World::new();
    standard_roots(&world);
    world.project(1, "M31");
    world.location(1, 1, 1, "M31", "library");
    world.location(2, 1, 2, "M31", "auto");

    // Neben aussortiert liegt `light` (E:), `Lights` (D:) und `LIGHT` (Unterordner).
    world.light_set(1, 1, "light", &[("keep.fit", 50)]);
    world.rejected_set(2, 1, "aussortiert", &[("r1.fit", 100)]);
    world.light_set(3, 2, "Lights", &[("keep.fit", 50)]);
    world.rejected_set(4, 2, "aussortiert", &[("R1.FIT", 100)]);
    world.light_set(5, 1, "2026-12-06/LIGHT", &[("keep.fit", 50)]);
    world.rejected_set(6, 1, "2026-12-06/aussortiert", &[("r2.fit", 200)]);

    let roots = world.roots();
    let mut requests = sort_requests(
        &world.lib,
        &roots,
        1,
        &lights_input(&[("r1.fit", 100), ("R2.FIT", 200)]),
        false,
        "M31: zurücklegen",
    )
    .unwrap();
    requests.sort_by(|a, b| a.source_dir.cmp(&b.source_dir));

    assert_eq!(requests.len(), 3);
    assert_eq!(requests[0].source_dir, p(r"D:\ZzArch\M31\aussortiert"));
    assert_eq!(requests[0].target_dir, p(r"D:\ZzArch\M31\Lights"));
    assert_eq!(requests[0].files, ["R1.FIT"]);

    assert_eq!(requests[1].source_dir, p(r"E:\ZzLib\M31\2026-12-06\aussortiert"));
    assert_eq!(requests[1].target_dir, p(r"E:\ZzLib\M31\2026-12-06\LIGHT"));
    assert_eq!(requests[1].files, ["r2.fit"]);

    assert_eq!(requests[2].source_dir, p(r"E:\ZzLib\M31\aussortiert"));
    assert_eq!(requests[2].target_dir, p(r"E:\ZzLib\M31\light"));
    assert_eq!(requests[2].files, ["r1.fit"]);
}

#[test]
fn sort_back_falls_back_to_lights_when_no_usable_neighbour_exists() {
    // Gegenprobe zu Regel 7: Fehlt ein lights-Ordner daneben, ist er leer, als fehlend markiert oder liegt er
    // woanders, ist das Ziel `lights`. Aufnahmen, die nur in lights liegen, ergeben bei out = false keine Anfrage.
    let world = World::new();
    standard_roots(&world);

    // 1: gar kein lights-Ordner daneben
    world.project(1, "KeinNachbar");
    world.location(1, 1, 1, "KeinNachbar", "library");
    world.rejected_set(1, 1, "aussortiert", &[("r.fit", 10)]);

    // 2: leerer Ordner `light` daneben
    world.project(2, "Leer");
    world.location(2, 2, 1, "Leer", "library");
    world.light_set(2, 2, "light", &[]);
    world.rejected_set(3, 2, "aussortiert", &[("r.fit", 10)]);

    // 3: als fehlend markierter Ordner `Lights` daneben
    world.project(3, "Fehlt");
    world.location(3, 3, 1, "Fehlt", "library");
    world.light_set_full(4, 3, "Lights", "missing", false, &[("keep.fit", 50)]);
    world.rejected_set(5, 3, "aussortiert", &[("r.fit", 10)]);

    // 4: nicht leerer `light` in einem anderen Unterordner
    world.project(4, "AndererUnterordner");
    world.location(4, 4, 1, "AndererUnterordner", "library");
    world.light_set(6, 4, "2026-12-05/light", &[("keep.fit", 50)]);
    world.rejected_set(7, 4, "2026-12-06/aussortiert", &[("r.fit", 10)]);

    // 5: nicht leerer `light` in anderem Ort (Bibliothek), aussortiert im Archiv
    world.project(5, "AndererOrt");
    world.location(5, 5, 1, "AndererOrt", "library");
    world.light_set(8, 5, "light", &[("keep.fit", 50)]);
    world.location(6, 5, 2, "AndererOrt", "auto");
    world.rejected_set(9, 6, "aussortiert", &[("r.fit", 10)]);

    // 6: Aufnahme liegt nur in lights, nicht in aussortiert
    world.project(6, "NichtAussortiert");
    world.location(7, 6, 1, "NichtAussortiert", "library");
    world.light_set(10, 7, "lights", &[("r.fit", 10)]);

    let roots = world.roots();
    let wanted = lights_input(&[("r.fit", 10)]);

    let expected = [
        (1, r"E:\ZzLib\KeinNachbar\lights"),
        (2, r"E:\ZzLib\Leer\lights"),
        (3, r"E:\ZzLib\Fehlt\lights"),
        (4, r"E:\ZzLib\AndererUnterordner\2026-12-06\lights"),
        (5, r"D:\ZzArch\AndererOrt\lights"),
    ];
    for (project_id, target) in expected {
        let requests = sort_requests(&world.lib, &roots, project_id, &wanted, false, "zurück").unwrap();
        assert_eq!(requests.len(), 1, "Projekt {project_id}");
        assert_eq!(requests[0].target_dir, p(target), "Projekt {project_id}");
    }
    assert!(sort_requests(&world.lib, &roots, 6, &wanted, false, "zurück").unwrap().is_empty());
}

#[test]
fn sort_requests_excludes_other_projects_wrong_sizes_unreachable_and_no_matches() {
    let world = World::new();
    standard_roots(&world);
    world.root(4, r"F:\ZzOffLib", "library", Some(VOL_F), false);
    world.root(5, r"G:\ZzOffArch", "archive", Some(VOL_F), false);

    // Projekt 1: Treffer für `a.fit (100)` nur in nicht erreichbaren Ordnern; online nur andere Größe.
    world.project(1, "P1");
    world.location(1, 1, 1, "P1", "library");
    world.light_set(1, 1, "lights", &[("same_name.fit", 100)]);
    world.rejected_set(2, 1, "aussortiert", &[("same_name.fit", 100)]);

    // Offline-Bibliothek und Offline-Archiv
    world.location(2, 1, 4, "P1", "library");
    world.light_set(3, 2, "lights", &[("a.fit", 100)]);
    world.rejected_set(4, 2, "aussortiert", &[("a.fit", 100)]);
    world.location(3, 1, 5, "P1", "auto");
    world.light_set(5, 3, "lights", &[("a.fit", 100)]);
    world.rejected_set(6, 3, "aussortiert", &[("a.fit", 100)]);

    // Verschwundener Ort (present = 0)
    world.location(4, 1, 2, "P1Weg", "auto");
    world.set_location_present(4, false);
    world.light_set(7, 4, "lights", &[("a.fit", 100)]);
    world.rejected_set(8, 4, "aussortiert", &[("a.fit", 100)]);

    // Fehlender Ordner (state = missing)
    world.location(5, 1, 3, "P1Fehlt", "auto");
    world.light_set_full(9, 5, "lights", "missing", false, &[("a.fit", 100)]);
    world.light_set_full(10, 5, "aussortiert", "missing", true, &[("a.fit", 100)]);

    // Anderes Projekt hat genau die gesuchte Datei online.
    world.project(2, "P2");
    world.location(6, 2, 1, "P2", "library");
    world.light_set(11, 6, "lights", &[("a.fit", 100)]);
    world.rejected_set(12, 6, "aussortiert", &[("a.fit", 100)]);

    let roots = world.roots();
    for out in [true, false] {
        // Anderes Projekt und nicht erreichbare Ordner von Projekt 1: leer.
        assert!(sort_requests(&world.lib, &roots, 1, &lights_input(&[("a.fit", 100)]), out, "t").unwrap().is_empty());
        // Gleicher Name, andere Größe: leer.
        assert!(
            sort_requests(&world.lib, &roots, 1, &lights_input(&[("same_name.fit", 101)]), out, "t")
                .unwrap()
                .is_empty()
        );
        // Leere Eingabe und unbekannte Datei: leer.
        assert!(sort_requests(&world.lib, &roots, 1, &[], out, "t").unwrap().is_empty());
        assert!(
            sort_requests(&world.lib, &roots, 1, &lights_input(&[("unbekannt.fit", 100)]), out, "t")
                .unwrap()
                .is_empty()
        );

        // Gegenproben: passendes Projekt und passende Größe im erreichbaren Ordner liefern genau eine Anfrage.
        let p2 = sort_requests(&world.lib, &roots, 2, &lights_input(&[("a.fit", 100)]), out, "t").unwrap();
        assert_eq!(p2.len(), 1);
        assert_eq!(p2[0].project_id, Some(2));

        let exact = sort_requests(&world.lib, &roots, 1, &lights_input(&[("same_name.fit", 100)]), out, "t").unwrap();
        assert_eq!(exact.len(), 1);
        assert_eq!(exact[0].source_dir, if out { p(r"E:\ZzLib\P1\lights") } else { p(r"E:\ZzLib\P1\aussortiert") });
    }
}

#[test]
fn sort_requests_preserves_exact_file_names_from_index() {
    let world = World::new();
    standard_roots(&world);
    world.project(1, "M31");
    world.location(1, 1, 1, "M31", "library");
    world.location(2, 1, 2, "M31", "auto");
    world.light_set(1, 1, "lights", &[("Light_M31_0001.FIT", 100), ("Sub_AbC_02.Fit", 200)]);
    world.light_set(2, 2, "lights", &[("light_m31_0001.fit", 100)]);
    world.rejected_set(3, 1, "aussortiert", &[("IMG_MixedCase.FIT", 300)]);

    let roots = world.roots();
    let mut out_reqs = sort_requests(
        &world.lib,
        &roots,
        1,
        &lights_input(&[("light_m31_0001.fit", 100), ("SUB_ABC_02.FIT", 200)]),
        true,
        "aussortieren",
    )
    .unwrap();
    out_reqs.sort_by(|a, b| a.source_dir.cmp(&b.source_dir));
    assert_eq!(out_reqs.len(), 2);
    assert_eq!(out_reqs[0].files, ["light_m31_0001.fit"]);
    assert_eq!(out_reqs[1].files, ["Light_M31_0001.FIT", "Sub_AbC_02.Fit"]);

    let back_reqs =
        sort_requests(&world.lib, &roots, 1, &lights_input(&[("img_mixedcase.fit", 300)]), false, "zurück").unwrap();
    assert_eq!(back_reqs.len(), 1);
    assert_eq!(back_reqs[0].files, ["IMG_MixedCase.FIT"]);
}

#[test]
fn sort_requests_out_and_back_yield_problem_free_plans_with_plan_sort() {
    let world = World::new();
    standard_roots(&world);
    world.project(1, "M31");
    world.location(1, 1, 1, "M31", "library");
    world.location(2, 1, 2, "M31", "auto");

    // Für out = true: E:\ZzLib\M31\lights, D:\ZzArch\M31\lights und Unterordner 2026-12-06\Lights.
    world.light_set(1, 1, "lights", &[("Light_01.FIT", 100), ("keep.fit", 50)]);
    world.light_set(2, 2, "lights", &[("light_01.fit", 100)]);
    world.light_set(3, 1, "2026-12-06/Lights", &[("Light_02.fit", 200)]);

    // Für out = false: neben `light` (Projekt 2), neben `Lights` (Projekt 3), ohne lights-Ordner (Projekt 4).
    world.project(2, "MitLight");
    world.location(3, 2, 1, "MitLight", "library");
    world.light_set(4, 3, "light", &[("keep.fit", 50)]);
    world.rejected_set(5, 3, "aussortiert", &[("Back_01.FIT", 120)]);

    world.project(3, "MitLightsGross");
    world.location(4, 3, 2, "MitLightsGross", "auto");
    world.light_set(6, 4, "Lights", &[("keep.fit", 50)]);
    world.rejected_set(7, 4, "aussortiert", &[("Back_02.fit", 140)]);

    world.project(4, "OhneLights");
    world.location(5, 4, 1, "OhneLights", "library");
    world.rejected_set(8, 5, "aussortiert", &[("Back_03.fit", 160)]);

    let fs = base_fs();
    fs.put(Path::new(r"E:\ZzLib\M31\lights\Light_01.FIT"), &[1u8; 100]);
    fs.put(Path::new(r"E:\ZzLib\M31\lights\keep.fit"), &[2u8; 50]);
    fs.put(Path::new(r"D:\ZzArch\M31\lights\light_01.fit"), &[1u8; 100]);
    fs.put(Path::new(r"E:\ZzLib\M31\2026-12-06\Lights\Light_02.fit"), &[3u8; 200]);

    fs.put(Path::new(r"E:\ZzLib\MitLight\light\keep.fit"), &[4u8; 50]);
    fs.put(Path::new(r"E:\ZzLib\MitLight\aussortiert\Back_01.FIT"), &[5u8; 120]);
    fs.put(Path::new(r"D:\ZzArch\MitLightsGross\Lights\keep.fit"), &[6u8; 50]);
    fs.put(Path::new(r"D:\ZzArch\MitLightsGross\aussortiert\Back_02.fit"), &[7u8; 140]);
    fs.put(Path::new(r"E:\ZzLib\OhneLights\aussortiert\Back_03.fit"), &[8u8; 160]);

    let roots = world.roots();

    let out_reqs = sort_requests(
        &world.lib,
        &roots,
        1,
        &lights_input(&[("light_01.fit", 100), ("light_02.fit", 200)]),
        true,
        "M31: aussortieren",
    )
    .unwrap();
    assert_eq!(out_reqs.len(), 3);
    for req in &out_reqs {
        let plan = plan_sort(&fs, req).unwrap();
        assert!(plan.problems.is_empty(), "Probleme für {:?}: {:?}", req.source_dir, plan.problems);
        assert!(plan.is_ready());
        assert_eq!(plan.kind, JobKind::Sort);
        assert_eq!(plan.project_id, Some(1));
        assert_eq!(plan.files.len(), req.files.len());
        assert_eq!(plan.target_volume.as_deref(), Some(plan.source_volume.as_str()));
    }

    let back_cases: &[(i64, &str, u64)] = &[
        (2, "back_01.fit", 120),
        (3, "back_02.fit", 140),
        (4, "back_03.fit", 160),
    ];
    for &(project_id, file_name, size) in back_cases {
        let reqs = sort_requests(&world.lib, &roots, project_id, &lights_input(&[(file_name, size)]), false, "zurück")
            .unwrap();
        assert_eq!(reqs.len(), 1, "Projekt {project_id}");
        let plan = plan_sort(&fs, &reqs[0]).unwrap();
        assert!(plan.problems.is_empty(), "Probleme für Projekt {project_id}: {:?}", plan.problems);
        assert!(plan.is_ready());
        assert_eq!(plan.kind, JobKind::Sort);
        assert_eq!(plan.project_id, Some(project_id));
        assert_eq!(plan.files.len(), 1);
        assert_eq!(plan.total_bytes, size);
        assert_eq!(plan.target_volume.as_deref(), Some(plan.source_volume.as_str()));
    }
}
