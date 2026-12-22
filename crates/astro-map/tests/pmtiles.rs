//! Integrationstests für `astro-map` mit einem künstlichen PMTiles-v3-Schreiber.

use astro_map::{MapError, MapFile, TileKey, parse_tile_path, tile_id};
use flate2::Compression as GzCompression;
use flate2::write::GzEncoder;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use tempfile::TempDir;

#[derive(Clone, Copy)]
struct RawEntry {
    tile_id: u64,
    offset: u64,
    length: u32,
    run_length: u32,
    contiguous: bool,
}

struct ArchiveSpec {
    internal_gzip: bool,
    tile_gzip: bool,
    root_section: Vec<u8>,
    metadata_section: Vec<u8>,
    leaves_section: Vec<u8>,
    tile_data_section: Vec<u8>,
    min_zoom: u8,
    max_zoom: u8,
    bounds: [f64; 4],
}

fn push_varint(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let mut byte = (value & 0x7F) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if value == 0 {
            break;
        }
    }
}

fn encode_directory(entries: &[RawEntry]) -> Vec<u8> {
    let mut out = Vec::new();
    push_varint(&mut out, entries.len() as u64);

    let mut last_id = 0u64;
    for entry in entries {
        push_varint(&mut out, entry.tile_id - last_id);
        last_id = entry.tile_id;
    }
    for entry in entries {
        push_varint(&mut out, u64::from(entry.run_length));
    }
    for entry in entries {
        push_varint(&mut out, u64::from(entry.length));
    }
    for (idx, entry) in entries.iter().enumerate() {
        if idx > 0 && entry.contiguous {
            push_varint(&mut out, 0);
        } else {
            push_varint(&mut out, entry.offset + 1);
        }
    }
    out
}

fn gzip_bytes(input: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), GzCompression::fast());
    encoder.write_all(input).expect("gzip schreiben");
    encoder.finish().expect("gzip abschließen")
}

fn pack(input: &[u8], gzip: bool) -> Vec<u8> {
    if gzip { gzip_bytes(input) } else { input.to_vec() }
}

fn gzip_zero_bomb(uncompressed_bytes: usize) -> Vec<u8> {
    let chunk = [0u8; 64 * 1024];
    let mut encoder = GzEncoder::new(Vec::new(), GzCompression::fast());
    let mut remaining = uncompressed_bytes;
    while remaining > 0 {
        let step = remaining.min(chunk.len());
        encoder.write_all(&chunk[..step]).expect("Bombe schreiben");
        remaining -= step;
    }
    encoder.finish().expect("Bombe abschließen")
}

fn build_archive(spec: ArchiveSpec) -> Vec<u8> {
    const HEADER_LEN: usize = 127;
    let root_offset = HEADER_LEN as u64;
    let root_length = spec.root_section.len() as u64;

    let meta_length = spec.metadata_section.len() as u64;
    let meta_offset = if meta_length == 0 { 0 } else { root_offset + root_length };
    let after_meta = root_offset + root_length + meta_length;

    let leaf_length = spec.leaves_section.len() as u64;
    let leaf_offset = if leaf_length == 0 { 0 } else { after_meta };
    let after_leaves = after_meta + leaf_length;

    let tile_length = spec.tile_data_section.len() as u64;
    let tile_offset = if tile_length == 0 { 0 } else { after_leaves };

    let mut header = [0u8; HEADER_LEN];
    header[0..7].copy_from_slice(b"PMTiles");
    header[7] = 3;
    header[8..16].copy_from_slice(&root_offset.to_le_bytes());
    header[16..24].copy_from_slice(&root_length.to_le_bytes());
    header[24..32].copy_from_slice(&meta_offset.to_le_bytes());
    header[32..40].copy_from_slice(&meta_length.to_le_bytes());
    header[40..48].copy_from_slice(&leaf_offset.to_le_bytes());
    header[48..56].copy_from_slice(&leaf_length.to_le_bytes());
    header[56..64].copy_from_slice(&tile_offset.to_le_bytes());
    header[64..72].copy_from_slice(&tile_length.to_le_bytes());
    header[96] = 1;
    header[97] = if spec.internal_gzip { 2 } else { 1 };
    header[98] = if spec.tile_gzip { 2 } else { 1 };
    header[99] = 1;
    header[100] = spec.min_zoom;
    header[101] = spec.max_zoom;
    header[102..106].copy_from_slice(&((spec.bounds[0] * 10_000_000.0).round() as i32).to_le_bytes());
    header[106..110].copy_from_slice(&((spec.bounds[1] * 10_000_000.0).round() as i32).to_le_bytes());
    header[110..114].copy_from_slice(&((spec.bounds[2] * 10_000_000.0).round() as i32).to_le_bytes());
    header[114..118].copy_from_slice(&((spec.bounds[3] * 10_000_000.0).round() as i32).to_le_bytes());
    header[118] = spec.min_zoom;

    let mut out = Vec::with_capacity(
        HEADER_LEN
            + spec.root_section.len()
            + spec.metadata_section.len()
            + spec.leaves_section.len()
            + spec.tile_data_section.len(),
    );
    out.extend_from_slice(&header);
    out.extend_from_slice(&spec.root_section);
    out.extend_from_slice(&spec.metadata_section);
    out.extend_from_slice(&spec.leaves_section);
    out.extend_from_slice(&spec.tile_data_section);
    out
}

fn write_temp_file(dir: &TempDir, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.path().join(name);
    std::fs::write(&path, bytes).expect("Testdatei schreiben");
    path
}

#[test]
fn reads_tiles_run_lengths_contiguous_and_repeated_offsets_with_all_gzip_modes() {
    let dir = TempDir::new().expect("TempDir");

    for internal_gzip in [false, true] {
        for tile_gzip in [false, true] {
            let blob_a = pack(b"mvt-kachel-null", tile_gzip);
            let blob_b = pack(b"mvt-serie-z1", tile_gzip);
            let mut tile_data = Vec::new();
            let off_a = 0u64;
            tile_data.extend_from_slice(&blob_a);
            let off_b = tile_data.len() as u64;
            tile_data.extend_from_slice(&blob_b);

            let z2_shared = tile_id(TileKey { z: 2, x: 0, y: 0 }).expect("2/0/0");
            // Tile-IDs:
            // - 0 (0/0/0): explizit Offset 0 -> blob_a
            // - 1..=3 (1/0/0, 1/0/1, 1/1/1): Run-Length 3, direkt folgend (Offset 0) -> blob_b
            // - 4 (1/1/0): fehlt
            // - 5 (2/0/0): wiederholter Offset 0 -> blob_a
            let root = encode_directory(&[
                RawEntry {
                    tile_id: 0,
                    offset: off_a,
                    length: blob_a.len() as u32,
                    run_length: 1,
                    contiguous: false,
                },
                RawEntry {
                    tile_id: 1,
                    offset: off_b,
                    length: blob_b.len() as u32,
                    run_length: 3,
                    contiguous: true,
                },
                RawEntry {
                    tile_id: z2_shared,
                    offset: off_a,
                    length: blob_a.len() as u32,
                    run_length: 1,
                    contiguous: false,
                },
            ]);

            let meta = br#"{"planetiler:osm:osmosisreplicationtime":"2026-11-20T00:00:00Z","version":"1.0"}"#;
            let bytes = build_archive(ArchiveSpec {
                internal_gzip,
                tile_gzip,
                root_section: pack(&root, internal_gzip),
                metadata_section: pack(meta, internal_gzip),
                leaves_section: Vec::new(),
                tile_data_section: tile_data,
                min_zoom: 0,
                max_zoom: 14,
                bounds: [-10.0, -50.0, 10.0, 50.0],
            });

            let name = format!("karte_{internal_gzip}_{tile_gzip}.pmtiles");
            let path = write_temp_file(&dir, &name, &bytes);
            let map = MapFile::open(&path).expect("Karte öffnen");

            let info = map.info();
            assert_eq!(info.min_zoom, 0);
            assert_eq!(info.max_zoom, 14);
            assert_eq!(info.bounds, [-10.0, -50.0, 10.0, 50.0]);
            assert_eq!(info.bytes, bytes.len() as u64);
            assert_eq!(info.data_date.as_deref(), Some("2026-11-20T00:00:00Z"));

            // JSON-Serialisierung mit camelCase prüfen
            let serialized = serde_json::to_value(info).expect("MapInfo serialisieren");
            assert_eq!(serialized["minZoom"].as_u64(), Some(0));
            assert_eq!(serialized["maxZoom"].as_u64(), Some(14));
            assert_eq!(serialized["dataDate"].as_str(), Some("2026-11-20T00:00:00Z"));

            // Vorhandene Kachel, Run-Length-Bereich, fehlende Kachel, wiederholter Offset
            assert_eq!(
                map.tile(parse_tile_path("0/0/0.mvt").expect("0/0/0")).expect("lesen"),
                Some(b"mvt-kachel-null".to_vec())
            );
            for covered in [
                TileKey { z: 1, x: 0, y: 0 },
                TileKey { z: 1, x: 0, y: 1 },
                TileKey { z: 1, x: 1, y: 1 },
            ] {
                assert_eq!(map.tile(covered).expect("run-length"), Some(b"mvt-serie-z1".to_vec()));
            }
            assert_eq!(map.tile(TileKey { z: 1, x: 1, y: 0 }).expect("fehlend"), None);
            assert_eq!(
                map.tile(TileKey { z: 2, x: 0, y: 0 }).expect("wiederholter Offset"),
                Some(b"mvt-kachel-null".to_vec())
            );
            assert_eq!(map.tile(TileKey { z: 5, x: 0, y: 0 }).expect("jenseits"), None);
            // Ungültige Kachelkoordinaten liefern Ok(None) statt Panik
            assert_eq!(map.tile(TileKey { z: 0, x: 1, y: 0 }).expect("ungültig"), None);
            assert_eq!(map.tile(TileKey { z: 40, x: 0, y: 0 }).expect("z zu groß"), None);
        }
    }
}

#[test]
fn metadata_version_fallback_and_unreadable_metadata_do_not_fail_open() {
    let dir = TempDir::new().expect("TempDir");
    let empty_root = encode_directory(&[]);

    // Fallback auf `version`
    let with_version = build_archive(ArchiveSpec {
        internal_gzip: true,
        tile_gzip: false,
        root_section: pack(&empty_root, true),
        metadata_section: pack(br#"{"version":"2026-12-01"}"#, true),
        leaves_section: Vec::new(),
        tile_data_section: Vec::new(),
        min_zoom: 2,
        max_zoom: 8,
        bounds: [10.0, 50.0, 10.0, 50.0],
    });
    let map_v = MapFile::open(&write_temp_file(&dir, "version.pmtiles", &with_version))
        .expect("öffnen mit version");
    assert_eq!(map_v.info().data_date.as_deref(), Some("2026-12-01"));

    // Kaputte Gzip-/JSON-Metadaten sind kein Fehler
    let broken_meta = build_archive(ArchiveSpec {
        internal_gzip: true,
        tile_gzip: false,
        root_section: pack(&empty_root, true),
        metadata_section: b"kein gueltiges gzip".to_vec(),
        leaves_section: Vec::new(),
        tile_data_section: Vec::new(),
        min_zoom: 0,
        max_zoom: 0,
        bounds: [0.0, 0.0, 10.0, 50.0],
    });
    let map_broken = MapFile::open(&write_temp_file(&dir, "kaputte-meta.pmtiles", &broken_meta))
        .expect("kaputte Metadaten tolerieren");
    assert_eq!(map_broken.info().data_date, None);

    // Gzip-Bombe in Metadaten (> 4 MiB) wird begrenzt und macht open nicht kaputt
    let meta_bomb = build_archive(ArchiveSpec {
        internal_gzip: true,
        tile_gzip: false,
        root_section: pack(&empty_root, true),
        metadata_section: gzip_zero_bomb(5 * 1024 * 1024),
        leaves_section: Vec::new(),
        tile_data_section: Vec::new(),
        min_zoom: 0,
        max_zoom: 0,
        bounds: [0.0, 0.0, 10.0, 50.0],
    });
    let map_bomb = MapFile::open(&write_temp_file(&dir, "meta-bombe.pmtiles", &meta_bomb))
        .expect("Metadaten-Bombe tolerieren");
    assert_eq!(map_bomb.info().data_date, None);
}

#[test]
fn resolves_leaf_directories_up_to_three_levels_and_evicts_cache_cleanly() {
    let dir = TempDir::new().expect("TempDir");

    // 3 Ebenen Blattverzeichnisse (Root -> Blatt 1 -> Blatt 2 -> Blatt 3 -> Kachel)
    let tile_payload = b"mvt-aus-ebene-3";
    let tile_blob = gzip_bytes(tile_payload);
    let target_key = TileKey { z: 3, x: 2, y: 5 };
    let target_id = tile_id(target_key).expect("3/2/5");

    let leaf3 = gzip_bytes(&encode_directory(&[RawEntry {
        tile_id: target_id,
        offset: 0,
        length: tile_blob.len() as u32,
        run_length: 1,
        contiguous: false,
    }]));
    let off_leaf3 = 0u64;

    let leaf2 = gzip_bytes(&encode_directory(&[RawEntry {
        tile_id: target_id,
        offset: off_leaf3,
        length: leaf3.len() as u32,
        run_length: 0,
        contiguous: false,
    }]));
    let off_leaf2 = leaf3.len() as u64;

    let leaf1 = gzip_bytes(&encode_directory(&[RawEntry {
        tile_id: target_id,
        offset: off_leaf2,
        length: leaf2.len() as u32,
        run_length: 0,
        contiguous: false,
    }]));
    let off_leaf1 = off_leaf2 + leaf2.len() as u64;

    let mut leaves_section = Vec::new();
    leaves_section.extend_from_slice(&leaf3);
    leaves_section.extend_from_slice(&leaf2);
    leaves_section.extend_from_slice(&leaf1);

    let root = gzip_bytes(&encode_directory(&[RawEntry {
        tile_id: target_id,
        offset: off_leaf1,
        length: leaf1.len() as u32,
        run_length: 0,
        contiguous: false,
    }]));

    let bytes = build_archive(ArchiveSpec {
        internal_gzip: true,
        tile_gzip: true,
        root_section: root,
        metadata_section: Vec::new(),
        leaves_section,
        tile_data_section: tile_blob,
        min_zoom: 3,
        max_zoom: 3,
        bounds: [10.0, 50.0, 10.0, 50.0],
    });
    let map = MapFile::open(&write_temp_file(&dir, "drei-ebenen.pmtiles", &bytes))
        .expect("3-Ebenen-Karte öffnen");

    assert_eq!(map.tile(target_key).expect("Kachel Ebene 3"), Some(tile_payload.to_vec()));
    assert_eq!(map.tile(TileKey { z: 3, x: 0, y: 0 }).expect("nicht im Blatt"), None);

    // Mehr als 64 Blattverzeichnisse, um Verdrängung und erneutes Laden zu prüfen
    let mut many_leaves = Vec::new();
    let mut many_tiles = Vec::new();
    let mut root_entries = Vec::new();
    for i in 0u32..80 {
        let key = TileKey { z: 4, x: i % 16, y: i / 16 };
        let id = tile_id(key).expect("z4");
        let payload = format!("kachel-{i}").into_bytes();
        let tile_off = many_tiles.len() as u64;
        many_tiles.extend_from_slice(&payload);

        let leaf_bytes = encode_directory(&[RawEntry {
            tile_id: id,
            offset: tile_off,
            length: payload.len() as u32,
            run_length: 1,
            contiguous: false,
        }]);
        let leaf_off = many_leaves.len() as u64;
        many_leaves.extend_from_slice(&leaf_bytes);

        root_entries.push(RawEntry {
            tile_id: id,
            offset: leaf_off,
            length: leaf_bytes.len() as u32,
            run_length: 0,
            contiguous: false,
        });
    }
    root_entries.sort_by_key(|entry| entry.tile_id);

    let many_bytes = build_archive(ArchiveSpec {
        internal_gzip: false,
        tile_gzip: false,
        root_section: encode_directory(&root_entries),
        metadata_section: Vec::new(),
        leaves_section: many_leaves,
        tile_data_section: many_tiles,
        min_zoom: 4,
        max_zoom: 4,
        bounds: [10.0, 50.0, 10.0, 50.0],
    });
    let many_map = MapFile::open(&write_temp_file(&dir, "viele-blaetter.pmtiles", &many_bytes))
        .expect("80-Blätter-Karte öffnen");

    for round in 0..2 {
        for i in 0u32..80 {
            let key = TileKey { z: 4, x: i % 16, y: i / 16 };
            let expected = format!("kachel-{i}").into_bytes();
            assert_eq!(
                many_map.tile(key).expect("Kachel aus Blatt"),
                Some(expected),
                "Fehler in Runde {round} bei Kachel {i}"
            );
        }
    }
    assert_eq!(many_map.tile(TileKey { z: 4, x: 0, y: 15 }).expect("fehlend im Blatt"), None);
}

#[test]
fn rejects_corrupt_and_malicious_files_without_panicking() {
    let dir = TempDir::new().expect("TempDir");

    // 1. Nicht vorhanden -> Io
    assert!(matches!(MapFile::open(&dir.path().join("fehlt.pmtiles")), Err(MapError::Io { .. })));

    // 2. Zu kurz (leer, kurzer Fremdtext, abgeschnittener Kopf)
    assert!(matches!(
        MapFile::open(&write_temp_file(&dir, "leer.pmtiles", &[])),
        Err(MapError::Corrupt(_))
    ));
    assert!(matches!(
        MapFile::open(&write_temp_file(&dir, "kurz-fremd.pmtiles", b"hallo")),
        Err(MapError::NotMapFile)
    ));
    assert!(matches!(
        MapFile::open(&write_temp_file(&dir, "kurz-kopf.pmtiles", b"PMTiles\x03rest")),
        Err(MapError::Corrupt(_))
    ));

    // 3. Falsche Kennung bei voller Kopflänge
    let mut wrong_magic = vec![0u8; 200];
    wrong_magic[0..7].copy_from_slice(b"NotMaps");
    assert!(matches!(
        MapFile::open(&write_temp_file(&dir, "kennung.pmtiles", &wrong_magic)),
        Err(MapError::NotMapFile)
    ));

    // 4. Fassung 2
    let mut v2 = build_archive(ArchiveSpec {
        internal_gzip: false,
        tile_gzip: false,
        root_section: encode_directory(&[]),
        metadata_section: Vec::new(),
        leaves_section: Vec::new(),
        tile_data_section: Vec::new(),
        min_zoom: 0,
        max_zoom: 0,
        bounds: [0.0, 0.0, 0.0, 0.0],
    });
    v2[7] = 2;
    assert!(matches!(
        MapFile::open(&write_temp_file(&dir, "fassung2.pmtiles", &v2)),
        Err(MapError::UnsupportedVersion(2))
    ));

    // 5. Nicht unterstützte Kompression und Kacheltyp
    for (offset, value, name) in [
        (97usize, 3u8, "brotli-intern.pmtiles"),
        (98usize, 4u8, "zstd-kachel.pmtiles"),
        (99usize, 2u8, "png-kachel.pmtiles"),
    ] {
        let mut bad = v2.clone();
        bad[7] = 3;
        bad[offset] = value;
        assert!(
            matches!(MapFile::open(&write_temp_file(&dir, name, &bad)), Err(MapError::Unsupported(_))),
            "erwartet Unsupported für {name}"
        );
    }

    // 6. Stammverzeichnis zeigt hinter das Dateiende
    let mut root_past_eof = v2.clone();
    root_past_eof[7] = 3;
    root_past_eof[16..24].copy_from_slice(&10_000u64.to_le_bytes());
    assert!(matches!(
        MapFile::open(&write_temp_file(&dir, "root-eof.pmtiles", &root_past_eof)),
        Err(MapError::Corrupt(_))
    ));

    // 7. Verzeichnis mit Milliarden Einträgen
    let mut billions = Vec::new();
    push_varint(&mut billions, 5_000_000_000);
    let billions_archive = build_archive(ArchiveSpec {
        internal_gzip: false,
        tile_gzip: false,
        root_section: billions,
        metadata_section: Vec::new(),
        leaves_section: Vec::new(),
        tile_data_section: Vec::new(),
        min_zoom: 0,
        max_zoom: 0,
        bounds: [0.0, 0.0, 0.0, 0.0],
    });
    assert!(matches!(
        MapFile::open(&write_temp_file(&dir, "milliarden.pmtiles", &billions_archive)),
        Err(MapError::Corrupt(_))
    ));

    // 8. Unendlich verschachtelte (zyklische) Blattverzeichnisse
    // Ein Blatt zeigt bei Offset 0 wieder auf sich selbst (Größe genau 5 Bytes).
    let cyclic_leaf = encode_directory(&[RawEntry {
        tile_id: 0,
        offset: 0,
        length: 5,
        run_length: 0,
        contiguous: false,
    }]);
    assert_eq!(cyclic_leaf.len(), 5);
    let cyclic_root = encode_directory(&[RawEntry {
        tile_id: 0,
        offset: 0,
        length: 5,
        run_length: 0,
        contiguous: false,
    }]);
    let cyclic_archive = build_archive(ArchiveSpec {
        internal_gzip: false,
        tile_gzip: false,
        root_section: cyclic_root,
        metadata_section: Vec::new(),
        leaves_section: cyclic_leaf,
        tile_data_section: Vec::new(),
        min_zoom: 0,
        max_zoom: 0,
        bounds: [0.0, 0.0, 0.0, 0.0],
    });
    let cyclic_map = MapFile::open(&write_temp_file(&dir, "zyklus.pmtiles", &cyclic_archive))
        .expect("Kopf und Stammverzeichnis sind gültig");
    assert!(matches!(
        cyclic_map.tile(TileKey { z: 0, x: 0, y: 0 }),
        Err(MapError::Corrupt(_))
    ));

    // 8b. Blattverzeichnis zeigt hinter den Blattbereich
    let oob_leaf_root = encode_directory(&[RawEntry {
        tile_id: 0,
        offset: 0,
        length: 99,
        run_length: 0,
        contiguous: false,
    }]);
    let oob_leaf_archive = build_archive(ArchiveSpec {
        internal_gzip: false,
        tile_gzip: false,
        root_section: oob_leaf_root,
        metadata_section: Vec::new(),
        leaves_section: b"zu-kurz".to_vec(),
        tile_data_section: Vec::new(),
        min_zoom: 0,
        max_zoom: 0,
        bounds: [0.0, 0.0, 0.0, 0.0],
    });
    let oob_leaf_map = MapFile::open(&write_temp_file(&dir, "blatt-eof.pmtiles", &oob_leaf_archive))
        .expect("öffnen");
    assert!(matches!(
        oob_leaf_map.tile(TileKey { z: 0, x: 0, y: 0 }),
        Err(MapError::Corrupt(_))
    ));

    // 8c. Vier Ebenen Blattverzeichnisse überschreiten das Limit von 3
    let l4 = encode_directory(&[RawEntry {
        tile_id: 0,
        offset: 0,
        length: 4,
        run_length: 1,
        contiguous: false,
    }]);
    let l3 = encode_directory(&[RawEntry {
        tile_id: 0,
        offset: 0,
        length: l4.len() as u32,
        run_length: 0,
        contiguous: false,
    }]);
    let off_l3 = l4.len() as u64;
    let l2 = encode_directory(&[RawEntry {
        tile_id: 0,
        offset: off_l3,
        length: l3.len() as u32,
        run_length: 0,
        contiguous: false,
    }]);
    let off_l2 = off_l3 + l3.len() as u64;
    let l1 = encode_directory(&[RawEntry {
        tile_id: 0,
        offset: off_l2,
        length: l2.len() as u32,
        run_length: 0,
        contiguous: false,
    }]);
    let off_l1 = off_l2 + l2.len() as u64;
    let mut deep_leaves = Vec::new();
    deep_leaves.extend_from_slice(&l4);
    deep_leaves.extend_from_slice(&l3);
    deep_leaves.extend_from_slice(&l2);
    deep_leaves.extend_from_slice(&l1);
    let deep_root = encode_directory(&[RawEntry {
        tile_id: 0,
        offset: off_l1,
        length: l1.len() as u32,
        run_length: 0,
        contiguous: false,
    }]);
    let deep_archive = build_archive(ArchiveSpec {
        internal_gzip: false,
        tile_gzip: false,
        root_section: deep_root,
        metadata_section: Vec::new(),
        leaves_section: deep_leaves,
        tile_data_section: b"data".to_vec(),
        min_zoom: 0,
        max_zoom: 0,
        bounds: [0.0, 0.0, 0.0, 0.0],
    });
    let deep_map = MapFile::open(&write_temp_file(&dir, "vier-ebenen.pmtiles", &deep_archive))
        .expect("öffnen");
    assert!(matches!(
        deep_map.tile(TileKey { z: 0, x: 0, y: 0 }),
        Err(MapError::Corrupt(_))
    ));

    // 9. Gzip-Bombe in Kachel (> 16 MiB)
    let tile_bomb = gzip_zero_bomb(17 * 1024 * 1024);
    let tile_bomb_root = encode_directory(&[RawEntry {
        tile_id: 0,
        offset: 0,
        length: tile_bomb.len() as u32,
        run_length: 1,
        contiguous: false,
    }]);
    let tile_bomb_archive = build_archive(ArchiveSpec {
        internal_gzip: false,
        tile_gzip: true,
        root_section: tile_bomb_root,
        metadata_section: Vec::new(),
        leaves_section: Vec::new(),
        tile_data_section: tile_bomb,
        min_zoom: 0,
        max_zoom: 0,
        bounds: [0.0, 0.0, 0.0, 0.0],
    });
    let tile_bomb_map = MapFile::open(&write_temp_file(&dir, "kachel-bombe.pmtiles", &tile_bomb_archive))
        .expect("öffnen vor Bomben-Kachel");
    assert!(matches!(
        tile_bomb_map.tile(TileKey { z: 0, x: 0, y: 0 }),
        Err(MapError::Corrupt(_))
    ));

    // 10. Gzip-Bombe im Stammverzeichnis (> 32 MiB)
    let dir_bomb_archive = build_archive(ArchiveSpec {
        internal_gzip: true,
        tile_gzip: false,
        root_section: gzip_zero_bomb(33 * 1024 * 1024),
        metadata_section: Vec::new(),
        leaves_section: Vec::new(),
        tile_data_section: Vec::new(),
        min_zoom: 0,
        max_zoom: 0,
        bounds: [0.0, 0.0, 0.0, 0.0],
    });
    assert!(matches!(
        MapFile::open(&write_temp_file(&dir, "verzeichnis-bombe.pmtiles", &dir_bomb_archive)),
        Err(MapError::Corrupt(_))
    ));

    // 10b. Gzip-Bombe im Blattverzeichnis (> 32 MiB)
    let leaf_bomb = gzip_zero_bomb(33 * 1024 * 1024);
    let leaf_bomb_root = gzip_bytes(&encode_directory(&[RawEntry {
        tile_id: 0,
        offset: 0,
        length: leaf_bomb.len() as u32,
        run_length: 0,
        contiguous: false,
    }]));
    let leaf_bomb_archive = build_archive(ArchiveSpec {
        internal_gzip: true,
        tile_gzip: false,
        root_section: leaf_bomb_root,
        metadata_section: Vec::new(),
        leaves_section: leaf_bomb,
        tile_data_section: Vec::new(),
        min_zoom: 0,
        max_zoom: 0,
        bounds: [0.0, 0.0, 0.0, 0.0],
    });
    let leaf_bomb_map = MapFile::open(&write_temp_file(&dir, "blatt-bombe.pmtiles", &leaf_bomb_archive))
        .expect("öffnen vor Blatt-Bombe");
    assert!(matches!(
        leaf_bomb_map.tile(TileKey { z: 0, x: 0, y: 0 }),
        Err(MapError::Corrupt(_))
    ));

    // 11. Abgeschnittene Kachel: Verzeichniseintrag ragt über Kacheldaten hinaus
    let truncated_ref_root = encode_directory(&[RawEntry {
        tile_id: 0,
        offset: 0,
        length: 500,
        run_length: 1,
        contiguous: false,
    }]);
    let truncated_ref_archive = build_archive(ArchiveSpec {
        internal_gzip: false,
        tile_gzip: false,
        root_section: truncated_ref_root,
        metadata_section: Vec::new(),
        leaves_section: Vec::new(),
        tile_data_section: b"kurz".to_vec(),
        min_zoom: 0,
        max_zoom: 0,
        bounds: [0.0, 0.0, 0.0, 0.0],
    });
    let truncated_ref_map = MapFile::open(&write_temp_file(&dir, "abgeschnitten-ref.pmtiles", &truncated_ref_archive))
        .expect("öffnen");
    assert!(matches!(
        truncated_ref_map.tile(TileKey { z: 0, x: 0, y: 0 }),
        Err(MapError::Corrupt(_))
    ));

    // 11b. Datei mitten in den Kacheldaten abgeschnitten (Kopf meldet mehr Bytes als vorhanden)
    let raw_payload = b"vollstaendige-kachel-daten";
    let mut cut_file = build_archive(ArchiveSpec {
        internal_gzip: false,
        tile_gzip: false,
        root_section: encode_directory(&[RawEntry {
            tile_id: 0,
            offset: 0,
            length: raw_payload.len() as u32,
            run_length: 1,
            contiguous: false,
        }]),
        metadata_section: Vec::new(),
        leaves_section: Vec::new(),
        tile_data_section: raw_payload.to_vec(),
        min_zoom: 0,
        max_zoom: 0,
        bounds: [0.0, 0.0, 0.0, 0.0],
    });
    cut_file.truncate(cut_file.len() - 10);
    assert!(matches!(
        MapFile::open(&write_temp_file(&dir, "abgeschnitten-datei.pmtiles", &cut_file)),
        Err(MapError::Corrupt(_))
    ));

    // 12. Abgeschnittene Gzip-Kachel (defekter Gzip-Strom innerhalb gültiger Grenzen)
    let valid_gz = gzip_bytes(b"inhalt einer echten kachel mit genug laenge");
    let cut_gz = valid_gz[..valid_gz.len() - 6].to_vec();
    let cut_gz_root = encode_directory(&[RawEntry {
        tile_id: 0,
        offset: 0,
        length: cut_gz.len() as u32,
        run_length: 1,
        contiguous: false,
    }]);
    let cut_gz_archive = build_archive(ArchiveSpec {
        internal_gzip: false,
        tile_gzip: true,
        root_section: cut_gz_root,
        metadata_section: Vec::new(),
        leaves_section: Vec::new(),
        tile_data_section: cut_gz,
        min_zoom: 0,
        max_zoom: 0,
        bounds: [0.0, 0.0, 0.0, 0.0],
    });
    let cut_gz_map = MapFile::open(&write_temp_file(&dir, "abgeschnitten-gz.pmtiles", &cut_gz_archive))
        .expect("öffnen");
    assert!(matches!(
        cut_gz_map.tile(TileKey { z: 0, x: 0, y: 0 }),
        Err(MapError::Corrupt(_))
    ));
}

#[test]
fn concurrent_threads_read_tiles_through_shared_map_file() {
    let dir = TempDir::new().expect("TempDir");

    let mut leaves_section = Vec::new();
    let mut tile_data_section = Vec::new();
    let mut root_entries = Vec::new();

    // 16 Blattverzeichnisse mit jeweils 4 Kacheln (Zoom 3: 64 Kacheln komplett).
    let mut all_keys_and_data: Vec<(TileKey, Vec<u8>)> = Vec::with_capacity(64);
    for x in 0u32..8 {
        for y in 0u32..8 {
            let key = TileKey { z: 3, x, y };
            let payload = format!("mvt-z3-x{x}-y{y}-daten").into_bytes();
            all_keys_and_data.push((key, payload));
        }
    }
    all_keys_and_data.sort_by_key(|(k, _)| tile_id(*k).expect("z3"));

    for group in all_keys_and_data.chunks(4) {
        let mut leaf_entries = Vec::with_capacity(group.len());
        for (idx, (key, payload)) in group.iter().enumerate() {
            let gz = gzip_bytes(payload);
            let offset = tile_data_section.len() as u64;
            tile_data_section.extend_from_slice(&gz);
            leaf_entries.push(RawEntry {
                tile_id: tile_id(*key).expect("z3"),
                offset,
                length: gz.len() as u32,
                run_length: 1,
                contiguous: idx > 0,
            });
        }
        let leaf_gz = gzip_bytes(&encode_directory(&leaf_entries));
        let leaf_offset = leaves_section.len() as u64;
        leaves_section.extend_from_slice(&leaf_gz);
        root_entries.push(RawEntry {
            tile_id: leaf_entries[0].tile_id,
            offset: leaf_offset,
            length: leaf_gz.len() as u32,
            run_length: 0,
            contiguous: false,
        });
    }

    let archive = build_archive(ArchiveSpec {
        internal_gzip: true,
        tile_gzip: true,
        root_section: gzip_bytes(&encode_directory(&root_entries)),
        metadata_section: Vec::new(),
        leaves_section,
        tile_data_section,
        min_zoom: 3,
        max_zoom: 3,
        bounds: [-10.0, -50.0, 10.0, 50.0],
    });
    let map = Arc::new(
        MapFile::open(&write_temp_file(&dir, "parallel.pmtiles", &archive)).expect("öffnen"),
    );

    let expected = Arc::new(all_keys_and_data);
    let mut handles = Vec::with_capacity(8);
    for worker in 0usize..8 {
        let map = Arc::clone(&map);
        let expected = Arc::clone(&expected);
        handles.push(thread::spawn(move || {
            for round in 0usize..4 {
                for step in 0..expected.len() {
                    let idx = (step + worker * 7 + round * 13) % expected.len();
                    let (key, want) = &expected[idx];
                    let got = map.tile(*key).expect("paralleles Lesen");
                    assert_eq!(got.as_deref(), Some(want.as_slice()));
                }
            }
        }));
    }

    for handle in handles {
        handle.join().expect("Thread ohne Panik");
    }
}
