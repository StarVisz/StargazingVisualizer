//! Thread-sicheres Lesen aus einer PMTiles-v3-Datei mit LRU-Zwischenspeicher für Blattverzeichnisse.

use crate::error::MapError;
use crate::format::{
    Compression, DirEntry, HEADER_LEN, Header, MAGIC, MAX_DIRECTORY_BYTES, MAX_LEAF_DEPTH,
    MAX_METADATA_BYTES, MAX_TILE_BYTES, checked_range_end, decode_directory, extract_data_date,
    find_entry, parse_header,
};
use crate::tile::{TileKey, tile_id};
use flate2::read::GzDecoder;
use serde::Serialize;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

const MAX_CACHED_LEAVES: usize = 64;
/// Spielraum über der entpackten Obergrenze für Gzip-Kopf, Stored-Blöcke und Prüfsumme.
const GZIP_SIZE_MARGIN: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MapInfo {
    pub min_zoom: u8,
    pub max_zoom: u8,
    /// West, Süd, Ost, Nord in Grad.
    pub bounds: [f64; 4],
    pub bytes: u64,
    /// `planetiler:osm:osmosisreplicationtime` oder sonst `version` aus den Metadaten, wenn vorhanden.
    pub data_date: Option<String>,
}

/// Eine geöffnete Kartendatei. Nur lesend, von mehreren Fäden zugleich benutzbar.
#[derive(Debug)]
pub struct MapFile {
    file: File,
    path: PathBuf,
    file_len: u64,
    header: Header,
    info: MapInfo,
    root: Vec<DirEntry>,
    leaf_cache: Mutex<LeafCache>,
}

impl MapFile {
    /// Öffnet und prüft Kopf und oberstes Verzeichnis.
    pub fn open(path: &Path) -> Result<MapFile, MapError> {
        let file =
            File::open(path).map_err(|source| MapError::Io { path: path.to_path_buf(), source })?;
        let file_len = file
            .metadata()
            .map_err(|source| MapError::Io { path: path.to_path_buf(), source })?
            .len();

        let file_view = FileView { file: &file, path, file_len };

        if file_len < HEADER_LEN as u64 {
            let prefix_len = usize::try_from(file_len).unwrap_or(MAGIC.len()).min(MAGIC.len());
            if prefix_len > 0 {
                let mut prefix = [0u8; 7];
                file_view.read_exact_at(0, &mut prefix[..prefix_len])?;
                if prefix[..prefix_len] != MAGIC[..prefix_len] {
                    return Err(MapError::NotMapFile);
                }
            }
            return Err(MapError::Corrupt(format!(
                "Datei hat nur {file_len} Bytes, erwartet mindestens {HEADER_LEN} Bytes für den Kopf"
            )));
        }

        let mut header_bytes = [0u8; HEADER_LEN];
        file_view.read_exact_at(0, &mut header_bytes)?;
        let header = parse_header(&header_bytes, file_len)?;

        let root_bytes = file_view.read_section(Section {
            offset: header.root_directory_offset,
            length: header.root_directory_length,
            compression: header.internal_compression,
            max_uncompressed: MAX_DIRECTORY_BYTES,
            label: "Stammverzeichnis",
        })?;
        let root = decode_directory(&root_bytes)?;

        let data_date = if header.metadata_length > 0 && header.metadata_offset >= HEADER_LEN as u64
        {
            file_view
                .read_section(Section {
                    offset: header.metadata_offset,
                    length: header.metadata_length,
                    compression: header.internal_compression,
                    max_uncompressed: MAX_METADATA_BYTES,
                    label: "Metadaten",
                })
                .ok()
                .and_then(|bytes| extract_data_date(&bytes))
        } else {
            None
        };

        let info = MapInfo {
            min_zoom: header.min_zoom,
            max_zoom: header.max_zoom,
            bounds: header.bounds,
            bytes: file_len,
            data_date,
        };

        Ok(MapFile {
            file,
            path: path.to_path_buf(),
            file_len,
            header,
            info,
            root,
            leaf_cache: Mutex::new(LeafCache::default()),
        })
    }

    pub fn info(&self) -> &MapInfo {
        &self.info
    }

    /// Kachel, entpackt (rohes MVT). `Ok(None)`: Diese Kachel gibt es in der Datei nicht.
    pub fn tile(&self, key: TileKey) -> Result<Option<Vec<u8>>, MapError> {
        let Some(target_id) = tile_id(key) else {
            return Ok(None);
        };

        let Some(mut entry) = find_entry(&self.root, target_id) else {
            return Ok(None);
        };

        let mut depth = 0usize;
        while entry.run_length == 0 {
            if depth >= MAX_LEAF_DEPTH {
                return Err(MapError::Corrupt(
                    "Blattverzeichnisse sind tiefer als 3 Ebenen verschachtelt".to_owned(),
                ));
            }
            let leaf = self.load_leaf(entry.offset, entry.length)?;
            let Some(next) = find_entry(&leaf, target_id) else {
                return Ok(None);
            };
            entry = next;
            depth += 1;
        }

        self.read_tile_data(entry.offset, entry.length).map(Some)
    }

    fn load_leaf(&self, rel_offset: u64, length: u32) -> Result<Arc<Vec<DirEntry>>, MapError> {
        if length == 0 {
            return Err(MapError::Corrupt("Blattverzeichnis hat Länge 0".to_owned()));
        }
        checked_range_end(
            rel_offset,
            u64::from(length),
            self.header.leaf_directories_length,
            "Blattverzeichnis",
        )?;
        let abs_offset = self
            .header
            .leaf_directories_offset
            .checked_add(rel_offset)
            .ok_or_else(|| MapError::Corrupt("Offset-Überlauf beim Blattverzeichnis".to_owned()))?;

        let cache_key = (abs_offset, length);
        {
            let mut cache = self.lock_cache();
            if let Some(dir) = cache.get(cache_key) {
                return Ok(dir);
            }
        }

        // Lesen, Entpacken und Decodieren ohne Sperre, damit parallele Kachelanfragen nicht warten.
        let raw = self.file_view().read_section(Section {
            offset: abs_offset,
            length: u64::from(length),
            compression: self.header.internal_compression,
            max_uncompressed: MAX_DIRECTORY_BYTES,
            label: "Blattverzeichnis",
        })?;
        let decoded = Arc::new(decode_directory(&raw)?);

        {
            let mut cache = self.lock_cache();
            cache.insert(cache_key, Arc::clone(&decoded));
        }

        Ok(decoded)
    }

    fn read_tile_data(&self, rel_offset: u64, length: u32) -> Result<Vec<u8>, MapError> {
        checked_range_end(
            rel_offset,
            u64::from(length),
            self.header.tile_data_length,
            "Kachel",
        )?;
        let abs_offset = self
            .header
            .tile_data_offset
            .checked_add(rel_offset)
            .ok_or_else(|| MapError::Corrupt("Offset-Überlauf bei Kachel".to_owned()))?;

        self.file_view().read_section(Section {
            offset: abs_offset,
            length: u64::from(length),
            compression: self.header.tile_compression,
            max_uncompressed: MAX_TILE_BYTES,
            label: "Kachel",
        })
    }

    fn file_view(&self) -> FileView<'_> {
        FileView { file: &self.file, path: &self.path, file_len: self.file_len }
    }

    fn lock_cache(&self) -> MutexGuard<'_, LeafCache> {
        self.leaf_cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[derive(Debug)]
struct CachedLeaf {
    key: (u64, u32),
    dir: Arc<Vec<DirEntry>>,
}

/// Einfacher LRU-Speicher für höchstens [`MAX_CACHED_LEAVES`] Blattverzeichnisse.
/// Index 0 ist der am längsten unbenutzte Eintrag, das Ende der jüngste.
#[derive(Debug, Default)]
struct LeafCache {
    entries: Vec<CachedLeaf>,
}

impl LeafCache {
    fn get(&mut self, key: (u64, u32)) -> Option<Arc<Vec<DirEntry>>> {
        let pos = self.entries.iter().position(|item| item.key == key)?;
        let item = self.entries.remove(pos);
        let dir = Arc::clone(&item.dir);
        self.entries.push(item);
        Some(dir)
    }

    fn insert(&mut self, key: (u64, u32), dir: Arc<Vec<DirEntry>>) {
        if let Some(pos) = self.entries.iter().position(|item| item.key == key) {
            self.entries.remove(pos);
        } else if self.entries.len() >= MAX_CACHED_LEAVES {
            self.entries.remove(0);
        }
        self.entries.push(CachedLeaf { key, dir });
    }
}

struct FileView<'a> {
    file: &'a File,
    path: &'a Path,
    file_len: u64,
}

struct Section {
    offset: u64,
    length: u64,
    compression: Compression,
    max_uncompressed: usize,
    label: &'static str,
}

impl FileView<'_> {
    fn read_exact_at(&self, mut offset: u64, mut buf: &mut [u8]) -> Result<(), MapError> {
        while !buf.is_empty() {
            match read_chunk_at(self.file, offset, buf) {
                Ok(0) => {
                    return Err(MapError::Corrupt(
                        "Unerwartetes Dateiende beim Lesen".to_owned(),
                    ));
                }
                Ok(n) => {
                    offset = offset
                        .checked_add(n as u64)
                        .ok_or_else(|| MapError::Corrupt("Datei-Offset-Überlauf".to_owned()))?;
                    buf = &mut buf[n..];
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(source) => {
                    return Err(MapError::Io { path: self.path.to_path_buf(), source });
                }
            }
        }
        Ok(())
    }

    fn read_section(&self, section: Section) -> Result<Vec<u8>, MapError> {
        let end = checked_range_end(section.offset, section.length, self.file_len, section.label)?;
        match section.compression {
            Compression::None => {
                let len = usize::try_from(section.length)
                    .ok()
                    .filter(|&n| n <= section.max_uncompressed)
                    .ok_or_else(|| {
                        MapError::Corrupt(format!(
                            "{} überschreitet Obergrenze von {} Bytes",
                            section.label, section.max_uncompressed
                        ))
                    })?;
                let mut buf = vec![0u8; len];
                self.read_exact_at(section.offset, &mut buf)?;
                Ok(buf)
            }
            Compression::Gzip => {
                let max_compressed = u64::try_from(section.max_uncompressed)
                    .ok()
                    .and_then(|n| n.checked_add(GZIP_SIZE_MARGIN))
                    .ok_or_else(|| {
                        MapError::Corrupt(format!("Obergrenze für {} ungültig", section.label))
                    })?;
                if section.length > max_compressed {
                    return Err(MapError::Corrupt(format!(
                        "{} überschreitet gepackt die Obergrenze ({} Bytes)",
                        section.label, section.length
                    )));
                }

                let limit = u64::try_from(section.max_uncompressed)
                    .ok()
                    .and_then(|n| n.checked_add(1))
                    .ok_or_else(|| {
                        MapError::Corrupt(format!("Obergrenze für {} ungültig", section.label))
                    })?;
                let reader = SectionReader {
                    file: self.file,
                    pos: section.offset,
                    end,
                    io_error: None,
                };
                let mut limited = GzDecoder::new(reader).take(limit);
                let mut out = Vec::new();
                if let Err(err) = limited.read_to_end(&mut out) {
                    let inner = limited.into_inner().into_inner();
                    if let Some(source) = inner.io_error {
                        return Err(MapError::Io { path: self.path.to_path_buf(), source });
                    }
                    return Err(MapError::Corrupt(format!(
                        "{} konnte nicht entpackt werden: {err}",
                        section.label
                    )));
                }
                if out.len() > section.max_uncompressed {
                    return Err(MapError::Corrupt(format!(
                        "{} überschreitet entpackt die Obergrenze von {} Bytes",
                        section.label, section.max_uncompressed
                    )));
                }
                Ok(out)
            }
        }
    }
}

struct SectionReader<'a> {
    file: &'a File,
    pos: u64,
    end: u64,
    io_error: Option<std::io::Error>,
}

impl Read for SectionReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let remaining = self.end.saturating_sub(self.pos);
        if remaining == 0 || buf.is_empty() {
            return Ok(0);
        }
        let max_len = usize::try_from(remaining).unwrap_or(usize::MAX);
        let len = buf.len().min(max_len);
        let target = &mut buf[..len];
        loop {
            match read_chunk_at(self.file, self.pos, target) {
                Ok(0) => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "unerwartetes Dateiende",
                    ));
                }
                Ok(n) => {
                    self.pos = self.pos.saturating_add(n as u64);
                    return Ok(n);
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err) => {
                    let kind = err.kind();
                    self.io_error = Some(err);
                    return Err(std::io::Error::new(kind, "Lesefehler"));
                }
            }
        }
    }
}

#[cfg(windows)]
fn read_chunk_at(file: &File, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
    use std::os::windows::fs::FileExt;
    file.seek_read(buf, offset)
}

#[cfg(unix)]
fn read_chunk_at(file: &File, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
    use std::os::unix::fs::FileExt;
    file.read_at(buf, offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn map_file_is_send_and_sync() {
        assert_send_sync::<MapFile>();
    }

    #[test]
    fn leaf_cache_evicts_least_recently_used_beyond_limit() {
        let mut cache = LeafCache::default();
        for i in 0..MAX_CACHED_LEAVES {
            cache.insert((i as u64, 10), Arc::new(Vec::new()));
        }
        // Eintrag 0 auffrischen, damit Eintrag 1 als ältester zuerst verdrängt wird.
        assert!(cache.get((0, 10)).is_some());

        cache.insert((MAX_CACHED_LEAVES as u64, 10), Arc::new(Vec::new()));
        assert_eq!(cache.entries.len(), MAX_CACHED_LEAVES);
        assert!(cache.get((0, 10)).is_some());
        assert!(cache.get((1, 10)).is_none());
        assert!(cache.get((MAX_CACHED_LEAVES as u64, 10)).is_some());
    }

    #[test]
    fn leaf_cache_deduplicates_reinserted_keys() {
        let mut cache = LeafCache::default();
        let first = Arc::new(vec![DirEntry { tile_id: 1, offset: 0, length: 5, run_length: 1 }]);
        let second = Arc::new(vec![DirEntry { tile_id: 2, offset: 5, length: 5, run_length: 1 }]);
        cache.insert((42, 16), first);
        cache.insert((42, 16), Arc::clone(&second));
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(cache.get((42, 16)), Some(second));
    }

    #[test]
    fn poisoned_leaf_cache_mutex_does_not_panic() {
        let dir = tempfile::TempDir::new().expect("TempDir");
        let path = dir.path().join("leer.pmtiles");
        let mut bytes = vec![0u8; HEADER_LEN + 1];
        bytes[0..7].copy_from_slice(MAGIC);
        bytes[7] = 3;
        bytes[8..16].copy_from_slice(&(HEADER_LEN as u64).to_le_bytes());
        bytes[16..24].copy_from_slice(&1u64.to_le_bytes());
        bytes[97] = 1;
        bytes[98] = 1;
        bytes[99] = 1;
        // Leeres Stammverzeichnis: 0 Einträge
        bytes[HEADER_LEN] = 0;
        std::fs::write(&path, bytes).expect("Datei schreiben");

        let map = Arc::new(MapFile::open(&path).expect("öffnen"));
        let poisoned = Arc::clone(&map);
        let _ = std::thread::spawn(move || {
            let _guard = poisoned.leaf_cache.lock().expect("Sperre");
            panic!("absichtliche Vergiftung im Test");
        })
        .join();

        assert!(map.leaf_cache.is_poisoned());
        let mut guard = map.lock_cache();
        guard.insert((10, 5), Arc::new(Vec::new()));
        assert!(guard.get((10, 5)).is_some());
    }
}
