//! PMTiles-v3-Binärformat: Kopf, Verzeichnis-Varints, Suche und Metadaten-Auswertung.

use crate::MapError;

pub(crate) const HEADER_LEN: usize = 127;
pub(crate) const MAGIC: &[u8; 7] = b"PMTiles";
pub(crate) const SPEC_VERSION: u8 = 3;

const COMPRESSION_NONE: u8 = 1;
const COMPRESSION_GZIP: u8 = 2;
const TILE_TYPE_MVT: u8 = 1;

/// Obergrenzen für entpackte Abschnitte gegen kaputte oder bösartige Dateien.
pub(crate) const MAX_DIRECTORY_BYTES: usize = 32 * 1024 * 1024;
pub(crate) const MAX_TILE_BYTES: usize = 16 * 1024 * 1024;
pub(crate) const MAX_METADATA_BYTES: usize = 4 * 1024 * 1024;
pub(crate) const MAX_LEAF_DEPTH: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Compression {
    None,
    Gzip,
}

impl Compression {
    fn from_byte(byte: u8, label: &str) -> Result<Self, MapError> {
        match byte {
            COMPRESSION_NONE => Ok(Self::None),
            COMPRESSION_GZIP => Ok(Self::Gzip),
            other => Err(MapError::Unsupported(format!(
                "{label} mit Kennung {other} wird nicht unterstützt (erlaubt: keine oder gzip)"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Header {
    pub root_directory_offset: u64,
    pub root_directory_length: u64,
    pub metadata_offset: u64,
    pub metadata_length: u64,
    pub leaf_directories_offset: u64,
    pub leaf_directories_length: u64,
    pub tile_data_offset: u64,
    pub tile_data_length: u64,
    pub internal_compression: Compression,
    pub tile_compression: Compression,
    pub min_zoom: u8,
    pub max_zoom: u8,
    pub bounds: [f64; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DirEntry {
    pub tile_id: u64,
    pub offset: u64,
    pub length: u32,
    pub run_length: u32,
}

pub(crate) fn checked_range_end(
    offset: u64,
    length: u64,
    limit: u64,
    label: &str,
) -> Result<u64, MapError> {
    let end = offset
        .checked_add(length)
        .ok_or_else(|| MapError::Corrupt(format!("Bereichsüberlauf bei {label}")))?;
    if end > limit {
        return Err(MapError::Corrupt(format!(
            "{label} reicht über das zulässige Ende hinaus ({end} > {limit})"
        )));
    }
    Ok(end)
}

pub(crate) fn parse_header(bytes: &[u8; HEADER_LEN], file_len: u64) -> Result<Header, MapError> {
    if !bytes.starts_with(MAGIC) {
        return Err(MapError::NotMapFile);
    }
    let version = bytes[7];
    if version != SPEC_VERSION {
        return Err(MapError::UnsupportedVersion(version));
    }

    let root_directory_offset = read_u64_le(bytes, 8);
    let root_directory_length = read_u64_le(bytes, 16);
    let metadata_offset = read_u64_le(bytes, 24);
    let metadata_length = read_u64_le(bytes, 32);
    let leaf_directories_offset = read_u64_le(bytes, 40);
    let leaf_directories_length = read_u64_le(bytes, 48);
    let tile_data_offset = read_u64_le(bytes, 56);
    let tile_data_length = read_u64_le(bytes, 64);

    let internal_compression = Compression::from_byte(bytes[97], "Interne Kompression")?;
    let tile_compression = Compression::from_byte(bytes[98], "Kachel-Kompression")?;
    let tile_type = bytes[99];
    if tile_type != TILE_TYPE_MVT {
        return Err(MapError::Unsupported(format!(
            "Kacheltyp {tile_type} wird nicht unterstützt (erwartet MVT)"
        )));
    }

    let header_len_u64 = HEADER_LEN as u64;
    if root_directory_length == 0 {
        return Err(MapError::Corrupt("Stammverzeichnis ist leer".to_owned()));
    }
    if root_directory_offset < header_len_u64 {
        return Err(MapError::Corrupt("Stammverzeichnis überschneidet den Kopf".to_owned()));
    }
    checked_range_end(root_directory_offset, root_directory_length, file_len, "Stammverzeichnis")?;

    if leaf_directories_length > 0 {
        if leaf_directories_offset < header_len_u64 {
            return Err(MapError::Corrupt("Blattverzeichnisse überschneiden den Kopf".to_owned()));
        }
        checked_range_end(
            leaf_directories_offset,
            leaf_directories_length,
            file_len,
            "Blattverzeichnisse",
        )?;
    }

    if tile_data_length > 0 {
        if tile_data_offset < header_len_u64 {
            return Err(MapError::Corrupt("Kacheldaten überschneiden den Kopf".to_owned()));
        }
        checked_range_end(tile_data_offset, tile_data_length, file_len, "Kacheldaten")?;
    }

    let min_zoom = bytes[100];
    let max_zoom = bytes[101];
    let min_lon = f64::from(read_i32_le(bytes, 102)) / 10_000_000.0;
    let min_lat = f64::from(read_i32_le(bytes, 106)) / 10_000_000.0;
    let max_lon = f64::from(read_i32_le(bytes, 110)) / 10_000_000.0;
    let max_lat = f64::from(read_i32_le(bytes, 114)) / 10_000_000.0;

    Ok(Header {
        root_directory_offset,
        root_directory_length,
        metadata_offset,
        metadata_length,
        leaf_directories_offset,
        leaf_directories_length,
        tile_data_offset,
        tile_data_length,
        internal_compression,
        tile_compression,
        min_zoom,
        max_zoom,
        bounds: [min_lon, min_lat, max_lon, max_lat],
    })
}

pub(crate) fn decode_directory(data: &[u8]) -> Result<Vec<DirEntry>, MapError> {
    let mut cursor = 0usize;
    let num_entries = read_varint(data, &mut cursor)?;
    // Jeder Eintrag braucht mindestens 4 Varint-Bytes (Tile-ID-Differenz, Run-Length, Länge, Offset).
    let remaining = data.len().saturating_sub(cursor);
    let max_possible = remaining / 4;
    let count = usize::try_from(num_entries)
        .ok()
        .filter(|&n| n <= max_possible)
        .ok_or_else(|| {
            MapError::Corrupt(format!(
                "Verzeichnis meldet {num_entries} Einträge bei nur {remaining} verbleibenden Bytes"
            ))
        })?;

    let mut entries = vec![
        DirEntry { tile_id: 0, offset: 0, length: 0, run_length: 0 };
        count
    ];

    let mut last_id = 0u64;
    for entry in &mut entries {
        let delta = read_varint(data, &mut cursor)?;
        last_id = last_id
            .checked_add(delta)
            .ok_or_else(|| MapError::Corrupt("Tile-ID-Überlauf im Verzeichnis".to_owned()))?;
        entry.tile_id = last_id;
    }

    for entry in &mut entries {
        let raw = read_varint(data, &mut cursor)?;
        entry.run_length = u32::try_from(raw).map_err(|_| {
            MapError::Corrupt("Run-Length im Verzeichnis überschreitet 32 Bit".to_owned())
        })?;
    }

    for entry in &mut entries {
        let raw = read_varint(data, &mut cursor)?;
        entry.length = u32::try_from(raw).map_err(|_| {
            MapError::Corrupt("Eintragslänge im Verzeichnis überschreitet 32 Bit".to_owned())
        })?;
    }

    let mut prev: Option<(u64, u32)> = None;
    for entry in &mut entries {
        let raw = read_varint(data, &mut cursor)?;
        let offset = if raw == 0 {
            let Some((prev_offset, prev_length)) = prev else {
                return Err(MapError::Corrupt(
                    "Erster Verzeichniseintrag hat ungültigen Offset 0".to_owned(),
                ));
            };
            prev_offset
                .checked_add(u64::from(prev_length))
                .ok_or_else(|| MapError::Corrupt("Offset-Überlauf im Verzeichnis".to_owned()))?
        } else {
            raw - 1
        };
        entry.offset = offset;
        prev = Some((offset, entry.length));
    }

    Ok(entries)
}

/// Findet den Eintrag für `target_id` in einem nach `tile_id` sortierten Verzeichnis.
///
/// Einträge mit `run_length == 0` zeigen auf ein Blattverzeichnis ab `tile_id` bis zum nächsten
/// Eintrag und werden zurückgegeben, damit der Aufrufer im Blatt weitersucht.
pub(crate) fn find_entry(entries: &[DirEntry], target_id: u64) -> Option<DirEntry> {
    let idx = entries.partition_point(|entry| entry.tile_id <= target_id);
    if idx == 0 {
        return None;
    }
    let entry = entries[idx - 1];
    (entry.run_length == 0 || target_id - entry.tile_id < u64::from(entry.run_length))
        .then_some(entry)
}

/// Liest `planetiler:osm:osmosisreplicationtime` oder ersatzweise `version` aus den JSON-Metadaten.
pub(crate) fn extract_data_date(bytes: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let object = value.as_object()?;
    non_empty_string(object.get("planetiler:osm:osmosisreplicationtime"))
        .or_else(|| non_empty_string(object.get("version")))
}

fn non_empty_string(value: Option<&serde_json::Value>) -> Option<String> {
    let text = value?.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn read_varint(data: &[u8], cursor: &mut usize) -> Result<u64, MapError> {
    let mut value = 0u64;
    let mut shift = 0u32;
    for _ in 0..10 {
        let Some(&byte) = data.get(*cursor) else {
            return Err(MapError::Corrupt(
                "Varint im Verzeichnis vorzeitig abgeschnitten".to_owned(),
            ));
        };
        *cursor += 1;
        if shift == 63 && byte > 1 {
            return Err(MapError::Corrupt(
                "Varint im Verzeichnis überschreitet 64 Bit".to_owned(),
            ));
        }
        value |= u64::from(byte & 0x7F) << shift;
        if (byte & 0x80) == 0 {
            return Ok(value);
        }
        shift += 7;
    }
    Err(MapError::Corrupt("Varint im Verzeichnis ist länger als 10 Bytes".to_owned()))
}

fn read_u64_le(bytes: &[u8; HEADER_LEN], start: usize) -> u64 {
    u64::from_le_bytes([
        bytes[start],
        bytes[start + 1],
        bytes[start + 2],
        bytes[start + 3],
        bytes[start + 4],
        bytes[start + 5],
        bytes[start + 6],
        bytes[start + 7],
    ])
}

fn read_i32_le(bytes: &[u8; HEADER_LEN], start: usize) -> i32 {
    i32::from_le_bytes([
        bytes[start],
        bytes[start + 1],
        bytes[start + 2],
        bytes[start + 3],
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_varint(out: &mut Vec<u8>, mut val: u64) {
        loop {
            let mut byte = (val & 0x7F) as u8;
            val >>= 7;
            if val != 0 {
                byte |= 0x80;
            }
            out.push(byte);
            if val == 0 {
                break;
            }
        }
    }

    #[test]
    fn read_varint_handles_bounds_and_errors() {
        let samples = [0u64, 1, 127, 128, 16_384, u64::from(u32::MAX), u64::MAX];
        for value in samples {
            let mut buf = Vec::new();
            push_varint(&mut buf, value);
            let mut cursor = 0;
            assert_eq!(read_varint(&buf, &mut cursor).expect("gültiges Varint"), value);
            assert_eq!(cursor, buf.len());
        }

        // Abgeschnittenes Varint
        let mut cursor = 0;
        assert!(matches!(read_varint(&[0x80], &mut cursor), Err(MapError::Corrupt(_))));

        // Überlauf im 10. Byte (> 64 Bit)
        let overflow = [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x02];
        let mut cursor = 0;
        assert!(matches!(read_varint(&overflow, &mut cursor), Err(MapError::Corrupt(_))));

        // Mehr als 10 Bytes
        let too_long = [0x80; 11];
        let mut cursor = 0;
        assert!(matches!(read_varint(&too_long, &mut cursor), Err(MapError::Corrupt(_))));
    }

    #[test]
    fn decode_directory_handles_empty_contiguous_and_repeated_offsets() {
        assert_eq!(decode_directory(&[0]).expect("leeres Verzeichnis"), Vec::new());

        let mut buf = Vec::new();
        push_varint(&mut buf, 3);
        // Tile-IDs: 0, 5, 6 (Differenzen: 0, 5, 1)
        push_varint(&mut buf, 0);
        push_varint(&mut buf, 5);
        push_varint(&mut buf, 1);
        // RunLengths: 1, 2, 1
        push_varint(&mut buf, 1);
        push_varint(&mut buf, 2);
        push_varint(&mut buf, 1);
        // Lengths: 10, 20, 10
        push_varint(&mut buf, 10);
        push_varint(&mut buf, 20);
        push_varint(&mut buf, 10);
        // Offsets: explizit 0 (-> 1), direkt folgend (-> 0 => 10), wiederholt 0 (-> 1)
        push_varint(&mut buf, 1);
        push_varint(&mut buf, 0);
        push_varint(&mut buf, 1);

        let entries = decode_directory(&buf).expect("Verzeichnis decodieren");
        assert_eq!(
            entries,
            vec![
                DirEntry { tile_id: 0, offset: 0, length: 10, run_length: 1 },
                DirEntry { tile_id: 5, offset: 10, length: 20, run_length: 2 },
                DirEntry { tile_id: 6, offset: 0, length: 10, run_length: 1 },
            ]
        );
    }

    #[test]
    fn decode_directory_rejects_billions_of_entries_and_invalid_first_offset() {
        let mut huge = Vec::new();
        push_varint(&mut huge, 10_000_000_000);
        assert!(matches!(decode_directory(&huge), Err(MapError::Corrupt(_))));

        let mut bad_first_offset = Vec::new();
        push_varint(&mut bad_first_offset, 1);
        push_varint(&mut bad_first_offset, 0);
        push_varint(&mut bad_first_offset, 1);
        push_varint(&mut bad_first_offset, 10);
        push_varint(&mut bad_first_offset, 0);
        assert!(matches!(decode_directory(&bad_first_offset), Err(MapError::Corrupt(_))));
    }

    #[test]
    fn find_entry_respects_run_lengths_and_leaf_entries() {
        let entries = [
            DirEntry { tile_id: 2, offset: 0, length: 10, run_length: 3 },
            DirEntry { tile_id: 10, offset: 100, length: 50, run_length: 0 },
            DirEntry { tile_id: 20, offset: 10, length: 5, run_length: 1 },
        ];

        assert_eq!(find_entry(&entries, 0), None);
        assert_eq!(find_entry(&entries, 1), None);
        assert_eq!(find_entry(&entries, 2), Some(entries[0]));
        assert_eq!(find_entry(&entries, 4), Some(entries[0]));
        assert_eq!(find_entry(&entries, 5), None);
        assert_eq!(find_entry(&entries, 10), Some(entries[1]));
        assert_eq!(find_entry(&entries, 19), Some(entries[1]));
        assert_eq!(find_entry(&entries, 20), Some(entries[2]));
        assert_eq!(find_entry(&entries, 21), None);
    }

    #[test]
    fn extract_data_date_prefers_planetiler_then_version() {
        let both = br#"{"planetiler:osm:osmosisreplicationtime":"2026-11-10T00:00:00Z","version":"1.2"}"#;
        assert_eq!(extract_data_date(both), Some("2026-11-10T00:00:00Z".to_owned()));

        let only_version = br#"{"version":"2026-10-01"}"#;
        assert_eq!(extract_data_date(only_version), Some("2026-10-01".to_owned()));

        let empty_primary = br#"{"planetiler:osm:osmosisreplicationtime":"  ","version":"2.0"}"#;
        assert_eq!(extract_data_date(empty_primary), Some("2.0".to_owned()));

        assert_eq!(extract_data_date(br#"{"name":"karte"}"#), None);
        assert_eq!(extract_data_date(b"kein json"), None);
    }
}
