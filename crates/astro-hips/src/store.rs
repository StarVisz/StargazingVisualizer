//! Kachelspeicher in einer eigenen SQLite-Datei (`himmel.db`), getrennt vom Index des Nutzers.
//!
//! Ein Zwischenspeicher: Geht er verloren, lädt die App die Kacheln neu. Geschützte Einträge
//! werden nie verdrängt, alle anderen nach dem Prinzip „am längsten nicht benutzt zuerst“, sobald
//! sie zusammen die Obergrenze überschreiten.

use crate::{HipsError, HipsPath};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

/// Größte Kachel, die gespeichert wird. HiPS-Kacheln haben 10 bis 300 KB, `Allsky`-Bilder einige MB.
pub const MAX_ENTRY_BYTES: usize = 16 * 1024 * 1024;

const SCHEMA_VERSION: i64 = 1;
const TOUCH_INTERVAL_S: i64 = 600;
const AUTO_EVICT_WRITE_THRESHOLD: u64 = 4 * 1024 * 1024;
const BUSY_TIMEOUT_MS: u64 = 5_000;
/// So viele Kacheln löscht ein Schritt beim Verkleinern und Leeren, dann ist die Datenbank kurz für andere frei.
const BATCH_TILES: u32 = 2_000;
/// Darunter lohnt das Neuschreiben nicht, neue Kacheln füllen den freien Platz ohnehin.
const COMPACT_FROM_BYTES: i64 = 32 * 1024 * 1024;

/// Schema für Fassung 1. `data` steht am Ende, damit Metadaten vor großen BLOB-Überlaufseiten liegen.
const SCHEMA_SQL: &str = "\
CREATE TABLE IF NOT EXISTS tile (
    id INTEGER PRIMARY KEY,
    survey TEXT NOT NULL,
    path TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    pinned INTEGER NOT NULL DEFAULT 0,
    last_used INTEGER NOT NULL,
    data BLOB NOT NULL,
    UNIQUE (survey, path)
);
CREATE INDEX IF NOT EXISTS idx_tile_evict ON tile (pinned, last_used);
CREATE INDEX IF NOT EXISTS idx_tile_usage ON tile (pinned, size_bytes);
";

/// Füllstand des Speichers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StoreUsage {
    /// Gespeicherte Einträge insgesamt.
    pub entries: u64,
    /// Bytes aller Einträge (nur die Nutzdaten).
    pub bytes: u64,
    /// Davon geschützt, also nie verdrängt.
    pub pinned_bytes: u64,
}

struct StoreInner {
    conn: Connection,
    written_since_evict: u64,
}

struct CompactGuard<'a>(&'a AtomicBool);

impl Drop for CompactGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Thread-sicher (`Send + Sync`): Die App teilt ihn über `Arc` zwischen allen Anfragen.
pub struct TileStore {
    inner: Mutex<StoreInner>,
    /// Serialisiert Wartung (`evict`, `remove_survey`, `compact`), damit `VACUUM` und Löschläufe einander
    /// nicht sperren. Sperrreihenfolge immer `maintenance` vor `inner`.
    maintenance: Mutex<()>,
    limit_bytes: AtomicU64,
    /// `None` im Arbeitsspeicher
    path: Option<PathBuf>,
    /// Die Datei wird gerade neu geschrieben: Lesen geht, Schreiben müsste warten und entfällt so lange.
    compacting: AtomicBool,
}

impl TileStore {
    /// Öffnet `path` oder legt die Datei samt fehlender Ordner an. `limit_bytes`: Obergrenze für alle nicht
    /// geschützten Einträge zusammen.
    ///
    /// - Neue Datei (`PRAGMA user_version` 0): Schema anlegen, `user_version` auf 1 setzen.
    /// - `user_version` 1: weiterverwenden. Jede andere Fassung: `Err(HipsError::Version(n))`.
    /// - `journal_mode = WAL`, `synchronous = NORMAL` (verlorene letzte Kacheln nach Stromausfall sind egal),
    ///   `busy_timeout` 5 s.
    /// - Tabelle mit Rowid (große BLOBs, daher nicht `WITHOUT ROWID`), eindeutig über (Quelle, Pfad), dazu ein
    ///   Index, mit dem die Verdrängung die ältesten nicht geschützten Einträge schnell findet.
    pub fn open(path: &Path, limit_bytes: u64) -> Result<TileStore, HipsError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|source| HipsError::Io { path: parent.to_path_buf(), source })?;
        }
        let conn = Connection::open(path)?;
        init_connection(conn, limit_bytes, Some(path))
    }

    /// Wie [`TileStore::open`], aber nur im Arbeitsspeicher (für Tests).
    pub fn in_memory(limit_bytes: u64) -> Result<TileStore, HipsError> {
        let conn = Connection::open_in_memory()?;
        init_connection(conn, limit_bytes, None)
    }

    /// Gespeicherter Inhalt oder `None`. `survey` ist die Kennung der Himmelsquelle, z. B. `dss`:
    /// nur `a-z`, `0-9` und `-`, 1 bis 32 Zeichen, sonst `Err(HipsError::Survey)`.
    pub fn get(&self, survey: &str, path: &HipsPath) -> Result<Option<Vec<u8>>, HipsError> {
        self.get_at(survey, path, now_s())
    }

    /// [`TileStore::get`] mit vorgegebener Uhrzeit (Unix-Sekunden), für Tests der Verdrängung.
    ///
    /// Merkt die Nutzung, schreibt `last_used` aber nur, wenn der gespeicherte Wert mehr als 600 s älter als
    /// `now_s` ist. Sonst würde jedes Lesen schreiben.
    pub fn get_at(&self, survey: &str, path: &HipsPath, now_s: i64) -> Result<Option<Vec<u8>>, HipsError> {
        validate_survey(survey)?;
        let path_str = path.to_path();
        let inner = self.lock();
        let row: Option<(i64, i64, Vec<u8>)> = inner
            .conn
            .query_row(
                "SELECT id, last_used, data FROM tile WHERE survey = ?1 AND path = ?2",
                params![survey, path_str],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((id, last_used, data)) = row else {
            return Ok(None);
        };
        let stale = i128::from(now_s) - i128::from(last_used) > i128::from(TOUCH_INTERVAL_S);
        if stale && !self.compacting.load(Ordering::Acquire) {
            inner.conn.execute("UPDATE tile SET last_used = ?1 WHERE id = ?2", params![now_s, id])?;
        }
        Ok(Some(data))
    }

    /// Speichert oder ersetzt einen Eintrag. `pinned` schützt vor Verdrängung. Ein einmal geschützter Eintrag
    /// bleibt geschützt, auch wenn er später mit `pinned = false` ersetzt wird.
    ///
    /// Leere Daten: `Err(HipsError::Empty)`. Mehr als [`MAX_ENTRY_BYTES`]: `Err(HipsError::TooLarge)`.
    /// Ruft [`TileStore::evict`] selbst auf, sobald seit der letzten Prüfung mehr als 4 MiB geschrieben wurden.
    /// Während [`TileStore::compact`] läuft, wird nichts gespeichert: Die Kachel kommt beim nächsten Mal wieder.
    pub fn put(&self, survey: &str, path: &HipsPath, bytes: &[u8], pinned: bool) -> Result<(), HipsError> {
        self.put_at(survey, path, bytes, pinned, now_s())
    }

    /// [`TileStore::put`] mit vorgegebener Uhrzeit (Unix-Sekunden). Setzt `last_used = now_s`.
    pub fn put_at(
        &self,
        survey: &str,
        path: &HipsPath,
        bytes: &[u8],
        pinned: bool,
        now_s: i64,
    ) -> Result<(), HipsError> {
        validate_survey(survey)?;
        if bytes.is_empty() {
            return Err(HipsError::Empty);
        }
        if bytes.len() > MAX_ENTRY_BYTES {
            return Err(HipsError::TooLarge(bytes.len()));
        }
        let size_i64 = i64::try_from(bytes.len()).map_err(|_| HipsError::TooLarge(bytes.len()))?;
        let size_u64 = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let path_str = path.to_path();

        let mut inner = self.lock();
        if self.compacting.load(Ordering::Acquire) {
            return Ok(());
        }
        inner.conn.execute(
            "INSERT INTO tile (survey, path, size_bytes, pinned, last_used, data)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (survey, path) DO UPDATE SET
                 size_bytes = excluded.size_bytes,
                 pinned = CASE WHEN tile.pinned != 0 OR excluded.pinned != 0 THEN 1 ELSE 0 END,
                 last_used = excluded.last_used,
                 data = excluded.data",
            params![survey, path_str, size_i64, i64::from(pinned), now_s, bytes],
        )?;

        inner.written_since_evict = inner.written_since_evict.saturating_add(size_u64);
        if inner.written_since_evict > AUTO_EVICT_WRITE_THRESHOLD {
            evict_locked(&mut inner.conn, self.limit_bytes.load(Ordering::Relaxed))?;
            inner.written_since_evict = 0;
        }
        Ok(())
    }

    /// Ob ein Eintrag vorhanden ist, ohne ihn zu lesen und ohne `last_used` zu ändern.
    pub fn contains(&self, survey: &str, path: &HipsPath) -> Result<bool, HipsError> {
        validate_survey(survey)?;
        let path_str = path.to_path();
        let inner = self.lock();
        let exists: bool = inner.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM tile WHERE survey = ?1 AND path = ?2)",
            params![survey, path_str],
            |r| r.get(0),
        )?;
        Ok(exists)
    }

    /// Die Pfade aus `paths`, die für `survey` fehlen, in der Reihenfolge von `paths`. Muss für 4.092 Kacheln
    /// unter 100 ms bleiben (eine vorbereitete Abfrage, kein Lesen der Daten).
    pub fn missing(&self, survey: &str, paths: &[HipsPath]) -> Result<Vec<HipsPath>, HipsError> {
        validate_survey(survey)?;
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let mut inner = self.lock();
        // Eine gemeinsame Lesetransaktion spart pro Abfrage eine einzelne Dateisperre.
        let tx = inner.conn.transaction()?;
        let mut result = Vec::new();
        {
            let mut stmt = tx.prepare("SELECT 1 FROM tile WHERE survey = ?1 AND path = ?2")?;
            for path in paths {
                let path_str = path.to_path();
                if !stmt.exists(params![survey, path_str])? {
                    result.push(*path);
                }
            }
        }
        tx.commit()?;
        Ok(result)
    }

    /// Liegen die nicht geschützten Einträge über der Obergrenze, werden die am längsten nicht benutzten gelöscht,
    /// bis höchstens 90 % der Obergrenze übrig sind (damit nicht jede neue Kachel sofort wieder verdrängt).
    /// Geschützte Einträge bleiben immer, auch wenn sie allein die Obergrenze überschreiten. Liefert die Zahl der
    /// gelöschten Einträge.
    pub fn evict(&self) -> Result<u64, HipsError> {
        let _maintenance = self.lock_maintenance();
        let limit = self.limit_bytes.load(Ordering::Relaxed);
        if unpinned_bytes(&self.lock().conn)? <= limit {
            return Ok(0);
        }
        let mut deleted = 0;
        loop {
            // Zwischen den Portionen kommt die Himmelsanzeige an ihre Kacheln.
            let mut inner = self.lock();
            let batch = delete_oldest(&mut inner.conn, keep_bytes(limit), BATCH_TILES as usize)?;
            inner.written_since_evict = 0;
            deleted += batch;
            if batch < u64::from(BATCH_TILES) {
                return Ok(deleted);
            }
        }
    }

    /// Löscht alles zu einer Himmelsquelle, auch Geschütztes. Liefert die Zahl der gelöschten Einträge. Die Datei wird
    /// erst mit [`TileStore::compact`] kleiner.
    pub fn remove_survey(&self, survey: &str) -> Result<u64, HipsError> {
        validate_survey(survey)?;
        let _maintenance = self.lock_maintenance();
        let mut deleted = 0;
        loop {
            let batch = self.lock().conn.execute(
                "DELETE FROM tile WHERE id IN (SELECT id FROM tile WHERE survey = ?1 LIMIT ?2)",
                params![survey, BATCH_TILES],
            )?;
            deleted += batch as u64;
            if batch < BATCH_TILES as usize {
                return Ok(deleted);
            }
        }
    }

    /// Gibt freien Platz an das Laufwerk zurück, wenn es sich lohnt, und liefert, ob es das getan hat. Schreibt die
    /// Datei dafür einmal neu, bei 450 MB rund 7 s. Das geschieht über eine eigene Verbindung, gelesen werden kann
    /// währenddessen weiter.
    pub fn compact(&self) -> Result<bool, HipsError> {
        let Some(path) = &self.path else { return Ok(false) };
        let _maintenance = self.lock_maintenance();
        let _guard = {
            let inner = self.lock();
            let free: i64 = inner.conn.pragma_query_value(None, "freelist_count", |row| row.get(0))?;
            let page: i64 = inner.conn.pragma_query_value(None, "page_size", |row| row.get(0))?;
            if free.saturating_mul(page) < COMPACT_FROM_BYTES {
                return Ok(false);
            }
            // Unter der Sperre: Wer sie danach bekommt, sieht den Vermerk und wartet nicht auf eine gesperrte Datei.
            self.compacting.store(true, Ordering::Release);
            CompactGuard(&self.compacting)
        };
        Connection::open(path).and_then(|conn| {
            conn.busy_timeout(Duration::from_millis(BUSY_TIMEOUT_MS))?;
            conn.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")
        })?;
        Ok(true)
    }

    /// Neue Obergrenze. Verdrängt nicht sofort, das tut der nächste [`TileStore::put`] oder [`TileStore::evict`].
    pub fn set_limit(&self, limit_bytes: u64) {
        self.limit_bytes.store(limit_bytes, Ordering::Relaxed);
    }

    pub fn limit(&self) -> u64 {
        self.limit_bytes.load(Ordering::Relaxed)
    }

    pub fn usage(&self) -> Result<StoreUsage, HipsError> {
        let inner = self.lock();
        let (entries, bytes, pinned_bytes): (i64, i64, i64) = inner.conn.query_row(
            "SELECT
                 COUNT(*),
                 COALESCE(SUM(size_bytes), 0),
                 COALESCE(SUM(CASE WHEN pinned != 0 THEN size_bytes ELSE 0 END), 0)
             FROM tile",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        Ok(StoreUsage {
            entries: i64_to_u64(entries),
            bytes: i64_to_u64(bytes),
            pinned_bytes: i64_to_u64(pinned_bytes),
        })
    }

    /// Anzahl und Nutzdaten (in Bytes) aller nicht geschützten Einträge: genau die Menge, mit der
    /// [`TileStore::evict`] gegen die Obergrenze rechnet.
    pub fn unpinned_usage(&self) -> Result<(u64, u64), HipsError> {
        let inner = self.lock();
        let (entries, bytes): (i64, i64) = inner.conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(size_bytes), 0) FROM tile WHERE pinned = 0",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok((i64_to_u64(entries), i64_to_u64(bytes)))
    }

    fn lock(&self) -> MutexGuard<'_, StoreInner> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn lock_maintenance(&self) -> MutexGuard<'_, ()> {
        self.maintenance.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn init_connection(mut conn: Connection, limit_bytes: u64, path: Option<&Path>) -> Result<TileStore, HipsError> {
    conn.busy_timeout(Duration::from_millis(BUSY_TIMEOUT_MS))?;

    // Fassung prüfen, bevor WAL oder Schema eine fremde oder kaputte Datei verändern.
    let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version != 0 && version != SCHEMA_VERSION {
        return Err(HipsError::Version(version));
    }

    if path.is_some() {
        conn.pragma_update(None, "journal_mode", "WAL")?;
    }
    conn.pragma_update(None, "synchronous", "NORMAL")?;

    if version == 0 {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: i64 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if current == 0 {
            tx.execute_batch(SCHEMA_SQL)?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        } else if current != SCHEMA_VERSION {
            return Err(HipsError::Version(current));
        }
        tx.commit()?;
    }

    Ok(TileStore {
        inner: Mutex::new(StoreInner { conn, written_since_evict: 0 }),
        maintenance: Mutex::new(()),
        limit_bytes: AtomicU64::new(limit_bytes),
        path: path.map(Path::to_path_buf),
        compacting: AtomicBool::new(false),
    })
}

fn evict_locked(conn: &mut Connection, limit_bytes: u64) -> Result<u64, HipsError> {
    if unpinned_bytes(conn)? <= limit_bytes {
        return Ok(0);
    }

    delete_oldest(conn, keep_bytes(limit_bytes), usize::MAX)
}

/// So viel bleibt nach dem Verdrängen: 90 % der Obergrenze.
fn keep_bytes(limit_bytes: u64) -> u64 {
    u64::try_from((u128::from(limit_bytes) * 9) / 10).unwrap_or(u64::MAX)
}

/// Löscht die am längsten nicht benutzten Kacheln, bis `target` erreicht ist, höchstens `max_tiles`.
fn delete_oldest(conn: &mut Connection, target: u64, max_tiles: usize) -> Result<u64, HipsError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut remaining = unpinned_bytes(&tx)?;

    let mut to_delete: Vec<i64> = Vec::new();
    {
        // `id ASC` bricht Gleichstand bei gleicher Sekunde in Einfügereihenfolge auf.
        let mut stmt = tx.prepare(
            "SELECT id, size_bytes FROM tile WHERE pinned = 0 ORDER BY last_used ASC, id ASC",
        )?;
        let mut rows = stmt.query([])?;
        while remaining > target && to_delete.len() < max_tiles {
            let Some(row) = rows.next()? else {
                break;
            };
            let id: i64 = row.get(0)?;
            let size = i64_to_u64(row.get::<_, i64>(1)?);
            to_delete.push(id);
            remaining = remaining.saturating_sub(size);
        }
    }

    let mut deleted: u64 = 0;
    {
        let mut del_stmt = tx.prepare("DELETE FROM tile WHERE id = ?1")?;
        for id in to_delete {
            deleted += u64::try_from(del_stmt.execute([id])?).unwrap_or(0);
        }
    }
    tx.commit()?;
    Ok(deleted)
}

fn unpinned_bytes(conn: &Connection) -> Result<u64, HipsError> {
    let total: i64 = conn.query_row(
        "SELECT COALESCE(SUM(size_bytes), 0) FROM tile WHERE pinned = 0",
        [],
        |r| r.get(0),
    )?;
    Ok(i64_to_u64(total))
}

fn validate_survey(survey: &str) -> Result<(), HipsError> {
    let valid = (1..=32).contains(&survey.len())
        && survey
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if valid {
        Ok(())
    } else {
        Err(HipsError::Survey(survey.to_owned()))
    }
}

fn i64_to_u64(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

fn now_s() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TileFormat;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn tile_store_is_send_and_sync() {
        assert_send_sync::<TileStore>();
    }

    #[test]
    fn survey_validation_checks_bounds_and_charset() {
        let max_len = "a".repeat(32);
        for valid in ["a", "dss", "mellinger", "dss-2", "0-9-az", max_len.as_str()] {
            assert!(validate_survey(valid).is_ok(), "gültige Quelle abgelehnt: {valid:?}");
        }
        let too_long = "a".repeat(33);
        for invalid in ["", "DSS", "dss/x", "d ss", "dss_2", "ä", too_long.as_str()] {
            assert!(
                matches!(validate_survey(invalid), Err(HipsError::Survey(_))),
                "ungültige Quelle akzeptiert: {invalid:?}"
            );
        }
    }

    #[test]
    fn set_limit_does_not_evict_until_evict_called() {
        let store = TileStore::in_memory(1_000).expect("Speicher im RAM");
        assert_eq!(store.limit(), 1_000);

        let a = HipsPath::Tile { order: 0, npix: 0, format: TileFormat::Jpeg };
        let b = HipsPath::Tile { order: 0, npix: 1, format: TileFormat::Jpeg };
        store.put_at("dss", &a, &[1u8; 300], false, 1).expect("a");
        store.put_at("dss", &b, &[2u8; 300], false, 2).expect("b");

        store.set_limit(400);
        assert_eq!(store.limit(), 400);
        assert_eq!(store.usage().expect("usage").entries, 2);

        let deleted = store.evict().expect("evict");
        assert_eq!(deleted, 1);
        assert!(!store.contains("dss", &a).expect("contains a"));
        assert!(store.contains("dss", &b).expect("contains b"));
    }

    #[test]
    fn touch_boundary_at_600_seconds() {
        let a = HipsPath::Tile { order: 0, npix: 0, format: TileFormat::Jpeg };
        let b = HipsPath::Tile { order: 0, npix: 1, format: TileFormat::Jpeg };

        // Genau 600 s Unterschied: noch kein Update, a fliegt zuerst.
        let store_exact = TileStore::in_memory(500).expect("Speicher");
        store_exact.put_at("dss", &a, &[1u8; 300], false, 0).expect("a");
        store_exact.put_at("dss", &b, &[2u8; 300], false, 10).expect("b");
        assert_eq!(store_exact.get_at("dss", &a, 600).expect("get a"), Some(vec![1u8; 300]));
        assert_eq!(store_exact.evict().expect("evict"), 1);
        assert!(!store_exact.contains("dss", &a).expect("a weg"));
        assert!(store_exact.contains("dss", &b).expect("b da"));

        // 601 s Unterschied: Update findet statt, b fliegt zuerst.
        let store_over = TileStore::in_memory(500).expect("Speicher");
        store_over.put_at("dss", &a, &[1u8; 300], false, 0).expect("a");
        store_over.put_at("dss", &b, &[2u8; 300], false, 10).expect("b");
        assert_eq!(store_over.get_at("dss", &a, 601).expect("get a"), Some(vec![1u8; 300]));
        assert_eq!(store_over.evict().expect("evict"), 1);
        assert!(store_over.contains("dss", &a).expect("a da"));
        assert!(!store_over.contains("dss", &b).expect("b weg"));
    }

    #[test]
    fn overwrite_updates_payload_and_upgrades_pin() {
        let store = TileStore::in_memory(50).expect("Speicher");
        let p = HipsPath::Properties;

        store.put_at("mellinger", &p, b"alt", false, 1).expect("put 1");
        assert_eq!(store.usage().expect("usage"), StoreUsage { entries: 1, bytes: 3, pinned_bytes: 0 });

        store.put_at("mellinger", &p, b"neu-und-geschuetzt", true, 2).expect("put 2");
        assert_eq!(
            store.usage().expect("usage"),
            StoreUsage { entries: 1, bytes: 18, pinned_bytes: 18 }
        );
        assert_eq!(store.get_at("mellinger", &p, 3).expect("get"), Some(b"neu-und-geschuetzt".to_vec()));
        assert_eq!(store.evict().expect("evict"), 0);
    }

    #[test]
    fn evict_with_zero_and_max_limit() {
        let store = TileStore::in_memory(0).expect("Speicher");
        let p = HipsPath::Tile { order: 0, npix: 0, format: TileFormat::Png };
        store.put_at("dss", &p, b"abc", false, 1).expect("put");
        assert_eq!(store.evict().expect("evict 0"), 1);
        assert_eq!(store.usage().expect("usage").entries, 0);

        store.set_limit(u64::MAX);
        store.put_at("dss", &p, b"abc", false, 2).expect("put 2");
        assert_eq!(store.evict().expect("evict max"), 0);
        assert_eq!(store.usage().expect("usage").entries, 1);
    }

    #[test]
    fn unpinned_usage_excludes_pinned_entries() {
        let store = TileStore::in_memory(10_000).expect("Speicher");
        assert_eq!(store.unpinned_usage().expect("leer"), (0, 0));

        let a = HipsPath::Tile { order: 0, npix: 0, format: TileFormat::Jpeg };
        let b = HipsPath::Tile { order: 0, npix: 1, format: TileFormat::Jpeg };
        store.put_at("mellinger", &HipsPath::Properties, &[1u8; 500], true, 1).expect("pinned");
        assert_eq!(store.unpinned_usage().expect("nur geschützt"), (0, 0));

        store.put_at("dss", &a, &[2u8; 120], false, 2).expect("dss a");
        store.put_at("dss", &b, &[3u8; 280], false, 3).expect("dss b");
        assert_eq!(store.unpinned_usage().expect("gemischt"), (2, 400));

        assert_eq!(store.remove_survey("dss").expect("dss leeren"), 2);
        assert_eq!(store.unpinned_usage().expect("nach leeren"), (0, 0));
        assert!(store.contains("mellinger", &HipsPath::Properties).expect("andere Quelle bleibt"));
    }

    #[test]
    fn remove_survey_and_compact_with_concurrent_puts_do_not_hang() {
        let store = std::sync::Arc::new(TileStore::in_memory(1024 * 1024).expect("Speicher"));
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let mut writers = Vec::new();
        for worker in 0u64..4 {
            let store = std::sync::Arc::clone(&store);
            let stop = std::sync::Arc::clone(&stop);
            writers.push(std::thread::spawn(move || {
                let mut i = 0u64;
                while !stop.load(Ordering::Acquire) {
                    let path = HipsPath::Tile { order: 2, npix: (worker * 32) + (i % 32), format: TileFormat::Jpeg };
                    store.put("dss", &path, &[worker as u8; 128], false).expect("put");
                    let _ = store.get("dss", &path).expect("get");
                    i += 1;
                }
            }));
        }

        for _ in 0..20 {
            let _ = store.remove_survey("dss").expect("remove_survey");
            assert!(!store.compact().expect("compact im Arbeitsspeicher"));
            let _ = store.evict().expect("evict");
        }
        stop.store(true, Ordering::Release);
        for writer in writers {
            writer.join().expect("Writer beendet");
        }
    }
}
