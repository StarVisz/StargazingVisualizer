//! Integrationstests für den SQLite-Kachelspeicher in `astro-hips`.

use astro_hips::{
    HipsError, HipsPath, MAX_ENTRY_BYTES, StoreUsage, TileFormat, TileStore, all_tiles,
};
use rusqlite::Connection;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use tempfile::TempDir;

#[test]
fn put_get_and_survey_isolation() {
    let dir = TempDir::new().expect("TempDir");
    let store = TileStore::open(&dir.path().join("himmel.db"), 1024 * 1024).expect("open");
    let tile = HipsPath::Tile { order: 0, npix: 0, format: TileFormat::Jpeg };

    assert_eq!(store.get("dss", &tile).expect("get leer"), None);
    assert_eq!(store.get("mellinger", &tile).expect("get leer"), None);

    store.put("dss", &tile, b"dss-kachel", false).expect("put dss");
    store.put("mellinger", &tile, b"mellinger-kachel", true).expect("put mellinger");
    store.put("mellinger", &HipsPath::Properties, b"hips_order = 4\n", true).expect("put props");

    assert_eq!(store.get("dss", &tile).expect("get dss"), Some(b"dss-kachel".to_vec()));
    assert_eq!(
        store.get("mellinger", &tile).expect("get mellinger"),
        Some(b"mellinger-kachel".to_vec())
    );
    assert_eq!(store.get("dss", &HipsPath::Properties).expect("dss props"), None);
    assert_eq!(
        store.get("mellinger", &HipsPath::Properties).expect("mellinger props"),
        Some(b"hips_order = 4\n".to_vec())
    );
}

#[test]
fn reopen_persists_entries() {
    let dir = TempDir::new().expect("TempDir");
    let db_path = dir.path().join("unterordner").join("himmel.db");
    let tile = HipsPath::Tile { order: 3, npix: 42, format: TileFormat::Png };

    {
        let store = TileStore::open(&db_path, 1024 * 1024).expect("open 1");
        store.put("dss", &tile, b"png-daten", false).expect("put tile");
        store.put("mellinger", &HipsPath::Properties, b"obs_title = Mellinger\n", true)
            .expect("put props");
    }

    let reopened = TileStore::open(&db_path, 1024 * 1024).expect("open 2");
    assert_eq!(reopened.get("dss", &tile).expect("get tile"), Some(b"png-daten".to_vec()));
    assert_eq!(
        reopened.get("mellinger", &HipsPath::Properties).expect("get props"),
        Some(b"obs_title = Mellinger\n".to_vec())
    );
    assert_eq!(
        reopened.usage().expect("usage"),
        StoreUsage { entries: 2, bytes: 9 + 22, pinned_bytes: 22 }
    );
}

#[test]
fn rejects_unknown_version_and_corrupt_file() {
    let dir = TempDir::new().expect("TempDir");

    let version_path = dir.path().join("fassung7.db");
    {
        let conn = Connection::open(&version_path).expect("rusqlite open");
        conn.pragma_update(None, "user_version", 7).expect("user_version setzen");
    }
    assert!(matches!(TileStore::open(&version_path, 1_024), Err(HipsError::Version(7))));

    let corrupt_path = dir.path().join("zufallsbytes.db");
    let garbage: Vec<u8> = (0..4_096u32).map(|n| ((n * 73 + 19) & 0xFF) as u8).collect();
    std::fs::write(&corrupt_path, garbage).expect("Zufallsbytes schreiben");
    assert!(TileStore::open(&corrupt_path, 1_024).is_err());
}

#[test]
fn validates_survey_names() {
    let dir = TempDir::new().expect("TempDir");
    let store = TileStore::open(&dir.path().join("himmel.db"), 1024 * 1024).expect("open");
    let tile = HipsPath::Tile { order: 0, npix: 0, format: TileFormat::Jpeg };

    let too_long = "a".repeat(33);
    for invalid in ["", "DSS", "dss/x", "d ss", too_long.as_str()] {
        assert!(
            matches!(store.put(invalid, &tile, b"x", false), Err(HipsError::Survey(_))),
            "put akzeptierte ungültige Quelle {invalid:?}"
        );
        assert!(
            matches!(store.get(invalid, &tile), Err(HipsError::Survey(_))),
            "get akzeptierte ungültige Quelle {invalid:?}"
        );
        assert!(
            matches!(store.contains(invalid, &tile), Err(HipsError::Survey(_))),
            "contains akzeptierte ungültige Quelle {invalid:?}"
        );
        assert!(
            matches!(store.missing(invalid, &[tile]), Err(HipsError::Survey(_))),
            "missing akzeptierte ungültige Quelle {invalid:?}"
        );
    }

    for valid in ["dss", "mellinger", "dss-2"] {
        store.put(valid, &tile, b"ok", false).expect("gültige Quelle speichern");
        assert_eq!(store.get(valid, &tile).expect("gültige Quelle lesen"), Some(b"ok".to_vec()));
    }
}

#[test]
fn rejects_empty_and_oversized_entries() {
    let dir = TempDir::new().expect("TempDir");
    let limit = (MAX_ENTRY_BYTES as u64) * 2;
    let store = TileStore::open(&dir.path().join("himmel.db"), limit).expect("open");
    let allsky = HipsPath::Allsky { order: 3, format: TileFormat::Jpeg };

    assert!(matches!(store.put("dss", &allsky, &[], false), Err(HipsError::Empty)));

    let too_large = vec![0x5Au8; MAX_ENTRY_BYTES + 1];
    assert!(matches!(
        store.put("dss", &allsky, &too_large, false),
        Err(HipsError::TooLarge(size)) if size == MAX_ENTRY_BYTES + 1
    ));

    let exact = vec![0xA5u8; MAX_ENTRY_BYTES];
    store.put("dss", &allsky, &exact, false).expect("genau MAX_ENTRY_BYTES erlaubt");
    assert!(store.contains("dss", &allsky).expect("contains"));
    assert_eq!(store.get("dss", &allsky).expect("get").map(|d| d.len()), Some(MAX_ENTRY_BYTES));
}

#[test]
fn evicts_oldest_entries_to_ninety_percent() {
    let dir = TempDir::new().expect("TempDir");
    let store = TileStore::open(&dir.path().join("himmel.db"), 1_000).expect("open");

    for i in 0u64..5 {
        let tile = HipsPath::Tile { order: 0, npix: i, format: TileFormat::Jpeg };
        store.put_at("dss", &tile, &[i as u8; 300], false, (i + 1) as i64).expect("put_at");
    }

    let deleted = store.evict().expect("evict");
    assert_eq!(deleted, 2);
    assert_eq!(store.usage().expect("usage"), StoreUsage { entries: 3, bytes: 900, pinned_bytes: 0 });

    for removed in 0u64..2 {
        let tile = HipsPath::Tile { order: 0, npix: removed, format: TileFormat::Jpeg };
        assert!(!store.contains("dss", &tile).expect("contains entfernt"));
    }
    for kept in 2u64..5 {
        let tile = HipsPath::Tile { order: 0, npix: kept, format: TileFormat::Jpeg };
        assert!(store.contains("dss", &tile).expect("contains erhalten"));
    }
}

#[test]
fn get_at_refreshes_last_used_only_after_600s() {
    let dir = TempDir::new().expect("TempDir");
    let a = HipsPath::Tile { order: 0, npix: 0, format: TileFormat::Jpeg };
    let b = HipsPath::Tile { order: 0, npix: 1, format: TileFormat::Jpeg };

    // Lesen bei t = 100 liegt innerhalb von 600 s: a bleibt älter und fliegt zuerst.
    let store_no_touch = TileStore::open(&dir.path().join("ohne-update.db"), 500).expect("open 1");
    store_no_touch.put_at("dss", &a, &[1u8; 300], false, 0).expect("put a");
    store_no_touch.put_at("dss", &b, &[2u8; 300], false, 10).expect("put b");
    assert_eq!(store_no_touch.get_at("dss", &a, 100).expect("get a"), Some(vec![1u8; 300]));
    assert_eq!(store_no_touch.evict().expect("evict 1"), 1);
    assert!(!store_no_touch.contains("dss", &a).expect("a weg"));
    assert!(store_no_touch.contains("dss", &b).expect("b da"));

    // Lesen bei t = 700 überschreitet 600 s: a wird aufgefrischt und b fliegt zuerst.
    let store_touch = TileStore::open(&dir.path().join("mit-update.db"), 500).expect("open 2");
    store_touch.put_at("dss", &a, &[1u8; 300], false, 0).expect("put a");
    store_touch.put_at("dss", &b, &[2u8; 300], false, 10).expect("put b");
    assert_eq!(store_touch.get_at("dss", &a, 700).expect("get a"), Some(vec![1u8; 300]));
    assert_eq!(store_touch.evict().expect("evict 2"), 1);
    assert!(store_touch.contains("dss", &a).expect("a da"));
    assert!(!store_touch.contains("dss", &b).expect("b weg"));
}

#[test]
fn pinned_entries_survive_eviction_and_stay_pinned() {
    let dir = TempDir::new().expect("TempDir");
    let store = TileStore::open(&dir.path().join("himmel.db"), 100).expect("open");
    let allsky = HipsPath::Allsky { order: 3, format: TileFormat::Jpeg };

    store.put_at("mellinger", &allsky, &[7u8; 1_000], true, 1).expect("put pinned");
    assert_eq!(store.evict().expect("evict 1"), 0);
    assert!(store.contains("mellinger", &allsky).expect("bleibt geschützt"));

    store.put_at("mellinger", &allsky, &[9u8; 1_000], false, 2).expect("ersetzen mit pinned=false");
    assert_eq!(store.evict().expect("evict 2"), 0);
    assert_eq!(store.get_at("mellinger", &allsky, 3).expect("get"), Some(vec![9u8; 1_000]));
    assert_eq!(
        store.usage().expect("usage"),
        StoreUsage { entries: 1, bytes: 1_000, pinned_bytes: 1_000 }
    );
}

#[test]
fn auto_eviction_on_put_keeps_unpinned_within_limit() {
    const MIB: usize = 1024 * 1024;
    let limit = 10 * (MIB as u64);
    let dir = TempDir::new().expect("TempDir");
    let store = TileStore::open(&dir.path().join("himmel.db"), limit).expect("open");

    for i in 0u64..15 {
        let tile = HipsPath::Tile { order: 1, npix: i, format: TileFormat::Jpeg };
        let payload = vec![i as u8; MIB];
        store.put("dss", &tile, &payload, false).expect("put 1 MiB");
    }

    let usage = store.usage().expect("usage");
    let unpinned = usage.bytes - usage.pinned_bytes;
    assert!(
        unpinned <= limit,
        "ungeschützte Daten ({unpinned} Bytes) überschreiten Obergrenze ({limit} Bytes)"
    );

    let last = HipsPath::Tile { order: 1, npix: 14, format: TileFormat::Jpeg };
    assert_eq!(store.get("dss", &last).expect("letzter Eintrag"), Some(vec![14u8; MIB]));
}

#[test]
fn missing_preserves_order_and_is_fast() {
    let dir = TempDir::new().expect("TempDir");
    let store = TileStore::open(&dir.path().join("himmel.db"), 10 * 1024 * 1024).expect("open");

    for npix in 0u64..10 {
        let tile = HipsPath::Tile { order: 0, npix, format: TileFormat::Jpeg };
        store.put("mellinger", &tile, b"kachel", true).expect("put");
    }

    let order0 = all_tiles(0, TileFormat::Jpeg);
    let missing0 = store.missing("mellinger", &order0).expect("missing stufe 0");
    assert_eq!(
        missing0,
        vec![
            HipsPath::Tile { order: 0, npix: 10, format: TileFormat::Jpeg },
            HipsPath::Tile { order: 0, npix: 11, format: TileFormat::Jpeg },
        ]
    );

    let panorama = all_tiles(4, TileFormat::Jpeg);
    assert_eq!(panorama.len(), 4_092);

    let started = Instant::now();
    let missing_all = store.missing("mellinger", &panorama).expect("missing 0..=4");
    let elapsed = started.elapsed();

    assert_eq!(missing_all.len(), 4_082);
    assert_eq!(missing_all[0], HipsPath::Tile { order: 0, npix: 10, format: TileFormat::Jpeg });
    assert_eq!(
        missing_all.last(),
        Some(&HipsPath::Tile { order: 4, npix: 3_071, format: TileFormat::Jpeg })
    );
    assert!(
        elapsed < Duration::from_millis(100),
        "missing für 4.092 Kacheln dauerte {elapsed:?} (Grenze 100 ms)"
    );
}

#[test]
fn usage_counts_correctly_and_contains_does_not_affect_eviction() {
    let dir = TempDir::new().expect("TempDir");
    let store = TileStore::open(&dir.path().join("himmel.db"), 500).expect("open");
    assert_eq!(store.usage().expect("leer"), StoreUsage { entries: 0, bytes: 0, pinned_bytes: 0 });

    let a = HipsPath::Tile { order: 0, npix: 0, format: TileFormat::Jpeg };
    let b = HipsPath::Tile { order: 0, npix: 1, format: TileFormat::Jpeg };
    store.put_at("mellinger", &HipsPath::Properties, &[0x11u8; 120], true, 0).expect("put props");
    store.put_at("dss", &a, &[1u8; 300], false, 0).expect("put a");
    store.put_at("dss", &b, &[2u8; 300], false, 10).expect("put b");

    assert_eq!(
        store.usage().expect("usage vor evict"),
        StoreUsage { entries: 3, bytes: 720, pinned_bytes: 120 }
    );

    // contains darf last_used nicht auf die aktuelle Uhrzeit anheben; sonst würde b statt a fliegen.
    assert!(store.contains("dss", &a).expect("contains a"));
    assert_eq!(store.evict().expect("evict"), 1);
    assert!(!store.contains("dss", &a).expect("a entfernt"));
    assert!(store.contains("dss", &b).expect("b erhalten"));
    assert!(store.contains("mellinger", &HipsPath::Properties).expect("props erhalten"));
    assert_eq!(
        store.usage().expect("usage nach evict"),
        StoreUsage { entries: 2, bytes: 420, pinned_bytes: 120 }
    );
}

#[test]
fn concurrent_threads_read_and_write() {
    let dir = TempDir::new().expect("TempDir");
    let store = Arc::new(TileStore::open(&dir.path().join("himmel.db"), 64 * 1024 * 1024).expect("open"));

    let mut handles = Vec::with_capacity(8);
    for thread_idx in 0u64..8 {
        let store = Arc::clone(&store);
        handles.push(thread::spawn(move || {
            for i in 0u64..200 {
                let npix = thread_idx * 200 + i;
                let path = HipsPath::Tile { order: 4, npix, format: TileFormat::Jpeg };
                let payload = vec![thread_idx as u8, (i & 0xFF) as u8, (i >> 8) as u8, 0x42];
                store.put("dss", &path, &payload, false).expect("put im Thread");
                assert_eq!(store.get("dss", &path).expect("get im Thread"), Some(payload));
            }
        }));
    }

    for handle in handles {
        handle.join().expect("Thread ohne Panik beendet");
    }

    assert_eq!(store.usage().expect("usage").entries, 1_600);
    for thread_idx in 0u64..8 {
        for i in 0u64..200 {
            let npix = thread_idx * 200 + i;
            let path = HipsPath::Tile { order: 4, npix, format: TileFormat::Jpeg };
            let expected = vec![thread_idx as u8, (i & 0xFF) as u8, (i >> 8) as u8, 0x42];
            assert_eq!(store.get("dss", &path).expect("get nach Join"), Some(expected));
        }
    }
}

#[test]
fn a_whole_survey_can_be_removed() {
    let folder = tempfile::tempdir().expect("Temp-Ordner");
    let store = TileStore::open(&folder.path().join("himmel.db"), u64::MAX).expect("öffnen");
    let paths = all_tiles(1, TileFormat::Jpeg);
    for path in &paths {
        store.put("mellinger", path, &vec![7u8; 1_000_000], true).expect("geschützt");
        store.put("dss", path, &[9u8; 1_000], false).expect("dss");
    }
    let before = std::fs::metadata(folder.path().join("himmel.db")).expect("Datei").len();
    assert_eq!(store.remove_survey("mellinger").expect("löschen"), 60);
    assert_eq!(store.remove_survey("mellinger").expect("nichts mehr da"), 0);
    assert!(matches!(store.remove_survey("../dss"), Err(HipsError::Survey(_))));
    assert!(store.compact().expect("verkleinern"));
    assert!(!store.compact().expect("nichts mehr zu holen"));
    let after = std::fs::metadata(folder.path().join("himmel.db")).expect("Datei").len();
    assert!(after < before / 10, "{before} → {after}");
    for path in &paths {
        assert_eq!(store.get("dss", path).expect("lesen"), Some(vec![9u8; 1_000]), "andere Quellen bleiben");
    }
}
