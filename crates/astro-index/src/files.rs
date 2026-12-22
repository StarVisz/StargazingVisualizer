//! Dateien so öffnen, wie der Index sie kennt. Zwischen zwei Einlesungen kann eine Datei überschrieben worden sein, oder
//! unter demselben Laufwerksbuchstaben steckt ein anderer Datenträger: Dann passen Maße, Koordinaten und Vorschauen nicht
//! mehr dazu.

use crate::db::{i64_to_u64, join_rel_path};
use crate::{IndexError, Library};
use rusqlite::OptionalExtension;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Werte der Spalte `image.solve_pending`, siehe `migration_7.sql`.
pub(crate) const SOLVE_DONE: i64 = 0;
pub(crate) const SOLVE_PENDING: i64 = 1;
pub(crate) const SOLVE_GIVEN_UP: i64 = 2;

/// Woran der Index eine Datei wiedererkennt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileVersion {
    pub size_bytes: u64,
    /// Änderungszeit in ms seit 1970, wie sie auch in den Adressen der Vorschauen und Kacheln steht.
    pub modified_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedFile {
    pub path: PathBuf,
    pub version: FileVersion,
}

impl Library {
    /// Datei eines Bildes, wenn dort noch die liegt, die der Index kennt. [`IndexError::Stale`], wenn sie inzwischen eine
    /// andere ist, [`IndexError::Io`], wenn sie nicht erreichbar ist.
    pub fn current_image(&self, image_id: i64) -> Result<IndexedFile, IndexError> {
        self.current_file(
            "SELECT r.path, l.folder, i.rel_path, i.size_bytes, i.modified_ms
             FROM image i
             JOIN location l ON l.id = i.location_id
             JOIN root r ON r.id = l.root_id
             WHERE i.id = ?1",
            image_id,
            "Bild",
        )
    }

    /// Wie [`Library::current_image`] für eine Einzelaufnahme.
    pub fn current_light(&self, light_id: i64) -> Result<IndexedFile, IndexError> {
        self.current_file(
            "SELECT r.path, l.folder, ls.rel_path || '/' || li.file_name, li.size_bytes, li.modified_ms
             FROM light li
             JOIN light_set ls ON ls.id = li.light_set_id
             JOIN location l ON l.id = ls.location_id
             JOIN root r ON r.id = l.root_id
             WHERE li.id = ?1",
            light_id,
            "Einzelaufnahme",
        )
    }

    fn current_file(&self, sql: &str, id: i64, what: &str) -> Result<IndexedFile, IndexError> {
        let row: Option<(String, String, String, i64, i64)> = self
            .lock()
            .query_row(sql, [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
            .optional()?;
        let Some((root, folder, rel_path, size_bytes, modified_ms)) = row else {
            return Err(IndexError::NotFound(format!("{what} {id}")));
        };
        let path = join_rel_path(Path::new(&root), &folder, &rel_path);
        let version = FileVersion { size_bytes: i64_to_u64(size_bytes), modified_ms };
        let meta =
            std::fs::metadata(&path).map_err(|source| IndexError::Io { path: path.clone(), source })?;
        let found = FileVersion { size_bytes: meta.len(), modified_ms: system_time_to_ms(meta.modified()) };
        if found == version { Ok(IndexedFile { path, version }) } else { Err(IndexError::Stale(path)) }
    }
}

pub(crate) fn system_time_to_ms(time: std::io::Result<SystemTime>) -> i64 {
    let Ok(t) = time else {
        return 0;
    };
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_millis()).unwrap_or(i64::MAX),
        Err(err) => {
            let ms = i64::try_from(err.duration().as_millis()).unwrap_or(i64::MAX);
            -ms
        }
    }
}
