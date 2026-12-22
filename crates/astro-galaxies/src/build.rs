//! NED-LVS-FITS in die kompakte SQLite-Datei umwandeln, während die Datei geladen wird.

use crate::fits_table::FitsTableParser;
use crate::{GalaxyError, schema};
use rusqlite::{CachedStatement, Connection, OpenFlags, params};
use std::path::{Path, PathBuf};

const TX_BATCH_ROWS: usize = 50_000;
const BUILD_CACHE_KIB: i64 = -65_536;

const CREATE_TABLES_SQL: &str = "\
CREATE TABLE meta (
    format   INTEGER NOT NULL,
    source   TEXT    NOT NULL,
    version  TEXT    NOT NULL,
    rows     INTEGER NOT NULL,
    built_ms INTEGER NOT NULL
);
CREATE TABLE galaxy (
    zone     INTEGER NOT NULL,
    ra       REAL    NOT NULL,
    dec      REAL    NOT NULL,
    name     TEXT    NOT NULL,
    kind     TEXT,
    z        INTEGER,
    z_unc    INTEGER,
    z_spec   INTEGER,
    dist_mpc INTEGER,
    diam     INTEGER,
    diam_ba  INTEGER,
    diam_pa  INTEGER,
    mag_ks   INTEGER
);
";

const CREATE_INDEX_SQL: &str = "CREATE INDEX idx_galaxy_zone_ra ON galaxy (zone, ra);";

const INSERT_GALAXY_SQL: &str = "\
INSERT INTO galaxy (
    zone, ra, dec, name, kind, z, z_unc, z_spec, dist_mpc, diam, diam_ba, diam_pa, mag_ks
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)";

/// Ergebnis eines Baus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildStats {
    /// Zeilen in der FITS-Tabelle.
    pub rows_read: u64,
    /// Davon übernommen (gültige Position).
    pub rows_kept: u64,
    /// Größe der fertigen SQLite-Datei.
    pub bytes: u64,
}

/// Baut die SQLite-Datei aus den Bytes einer NED-LVS-FITS-Datei, die in beliebig großen Stücken ankommen.
///
/// Erwartet: leere Primär-HDU (`NAXIS = 0`), dann eine `BINTABLE` mit den Spalten `objname`, `ra`, `dec` (Pflicht) und
/// wenn vorhanden `objtype`, `z`, `z_unc`, `z_tech`, `DistMpc`, `Diam`, `Diam_ba`, `Diam_pa`, `m_Ks`. Die Lage jeder
/// Spalte ergibt sich aus `TTYPEn`/`TFORMn`, nie aus festen Versätzen. Unbekannte Spalten werden übersprungen.
pub struct NedLvsBuilder {
    target: PathBuf,
    part: PathBuf,
    source_version: String,
    conn: Option<Connection>,
    parser: FitsTableParser,
    rows_kept: u64,
    in_tx: bool,
    tx_rows: usize,
    finished: bool,
    failed: bool,
}

impl NedLvsBuilder {
    /// Legt `<target>.teil` neu an (eine alte Teil-Datei wird ersetzt). `target` bleibt bis [`Self::finish`]
    /// unberührt. `source_version` (z. B. `2026-04-24`) kommt in die Tabelle `meta`.
    pub fn new(target: &Path, source_version: &str) -> Result<NedLvsBuilder, GalaxyError> {
        if target.as_os_str().is_empty() {
            return Err(GalaxyError::Invalid("Zielpfad darf nicht leer sein".into()));
        }
        if let Some(parent) = target.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|source| GalaxyError::Io { path: parent.to_path_buf(), source })?;
        }

        let part = part_path(target);
        remove_if_exists(&part)?;

        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(&part, flags)?;
        if let Err(err) = init_build_db(&conn) {
            let _ = conn.close();
            let _ = std::fs::remove_file(&part);
            return Err(err);
        }

        Ok(NedLvsBuilder {
            target: target.to_path_buf(),
            part,
            source_version: source_version.to_owned(),
            conn: Some(conn),
            parser: FitsTableParser::new(),
            rows_kept: 0,
            in_tx: false,
            tx_rows: 0,
            finished: false,
            failed: false,
        })
    }

    /// Nimmt die nächsten Bytes der Datei. Stückgrößen von 1 Byte bis mehrere MB müssen gleich funktionieren.
    pub fn push(&mut self, bytes: &[u8]) -> Result<(), GalaxyError> {
        if self.failed {
            return Err(GalaxyError::Invalid("Bau wurde nach einem Fehler abgebrochen".into()));
        }
        if bytes.is_empty() {
            return Ok(());
        }
        let Some(conn) = self.conn.as_ref() else {
            return Err(GalaxyError::Invalid("Bau ist bereits abgeschlossen".into()));
        };

        let mut insert_stmt: Option<CachedStatement<'_>> = None;
        let rows_kept = &mut self.rows_kept;
        let in_tx = &mut self.in_tx;
        let tx_rows = &mut self.tx_rows;

        let result = self.parser.push(bytes, |row| {
            let Some(name) = row.name.as_deref() else {
                return Ok(());
            };
            let (Some(ra_raw), Some(dec)) = (row.ra, row.dec) else {
                return Ok(());
            };
            if !ra_raw.is_finite() || !dec.is_finite() || !(-90.0..=90.0).contains(&dec) {
                return Ok(());
            }

            let ra = schema::normalize_ra(ra_raw);
            let zone = schema::dec_to_zone(dec);

            if !*in_tx {
                conn.execute_batch("BEGIN")?;
                *in_tx = true;
                *tx_rows = 0;
            }
            if insert_stmt.is_none() {
                insert_stmt = Some(conn.prepare_cached(INSERT_GALAXY_SQL)?);
            }
            if let Some(stmt) = insert_stmt.as_mut() {
                stmt.execute(params![
                    zone,
                    ra,
                    dec,
                    name,
                    row.kind.as_deref(),
                    schema::encode_scaled(row.z, schema::SCALE_Z),
                    schema::encode_scaled(row.z_unc, schema::SCALE_Z_UNC),
                    row.z_spectroscopic,
                    schema::encode_scaled(row.distance_mpc, schema::SCALE_DIST_MPC),
                    schema::encode_scaled(row.diameter_arcsec, schema::SCALE_DIAM),
                    schema::encode_scaled(row.axis_ratio, schema::SCALE_DIAM_BA),
                    schema::encode_scaled(row.position_angle, schema::SCALE_DIAM_PA),
                    schema::encode_scaled(row.mag_ks, schema::SCALE_MAG_KS),
                ])?;
            }

            *rows_kept += 1;
            *tx_rows += 1;
            if *tx_rows >= TX_BATCH_ROWS {
                insert_stmt = None;
                conn.execute_batch("COMMIT")?;
                *in_tx = false;
                *tx_rows = 0;
            }
            Ok(())
        });

        drop(insert_stmt);
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    /// Gelesene Zeilen und Gesamtzahl laut Tabellenkopf (`None`, solange der Kopf noch nicht da ist).
    pub fn progress(&self) -> (u64, Option<u64>) {
        self.parser.progress()
    }

    /// Prüft, dass alle Zeilen da sind (sonst [`GalaxyError::Incomplete`]), schreibt `meta`, legt nichts Weiteres an
    /// und ersetzt `target` atomar durch die fertige Datei.
    pub fn finish(mut self) -> Result<BuildStats, GalaxyError> {
        match self.finish_inner() {
            Ok(stats) => Ok(stats),
            Err(err) => {
                self.cleanup();
                Err(err)
            }
        }
    }

    /// Verwirft den Bau und löscht `<target>.teil`.
    pub fn abort(mut self) {
        self.cleanup();
    }

    fn finish_inner(&mut self) -> Result<BuildStats, GalaxyError> {
        if self.failed {
            return Err(GalaxyError::Invalid("Bau wurde nach einem Fehler abgebrochen".into()));
        }
        self.parser.finish_check()?;

        let Some(conn) = self.conn.as_ref() else {
            return Err(GalaxyError::Invalid("Bau ist bereits abgeschlossen".into()));
        };
        if self.in_tx {
            conn.execute_batch("COMMIT")?;
            self.in_tx = false;
            self.tx_rows = 0;
        }
        conn.execute_batch(CREATE_INDEX_SQL)?;

        let rows_i64 = i64::try_from(self.rows_kept)
            .map_err(|_| GalaxyError::Invalid("Zeilenzahl passt nicht in SQLite-Ganzzahl".into()))?;
        conn.execute(
            "INSERT INTO meta (format, source, version, rows, built_ms) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                i64::from(crate::FORMAT_VERSION),
                schema::SOURCE_NAME,
                self.source_version.as_str(),
                rows_i64,
                now_ms(),
            ],
        )?;

        if let Some(conn) = self.conn.take() {
            conn.close().map_err(|(_, err)| GalaxyError::Database(err))?;
        }

        replace_file(&self.part, &self.target)?;
        let bytes = std::fs::metadata(&self.target)
            .map_err(|source| GalaxyError::Io { path: self.target.clone(), source })?
            .len();

        self.finished = true;
        Ok(BuildStats { rows_read: self.parser.rows_read(), rows_kept: self.rows_kept, bytes })
    }

    fn cleanup(&mut self) {
        if let Some(conn) = self.conn.take() {
            let _ = conn.close();
        }
        let _ = std::fs::remove_file(&self.part);
        self.in_tx = false;
        self.tx_rows = 0;
        self.finished = true;
    }
}

impl Drop for NedLvsBuilder {
    fn drop(&mut self) {
        if !self.finished {
            self.cleanup();
        }
    }
}

fn init_build_db(conn: &Connection) -> Result<(), GalaxyError> {
    conn.pragma_update(None, "journal_mode", "OFF")?;
    conn.pragma_update(None, "synchronous", "OFF")?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    conn.pragma_update(None, "cache_size", BUILD_CACHE_KIB)?;
    conn.pragma_update(None, "locking_mode", "EXCLUSIVE")?;
    conn.execute_batch(CREATE_TABLES_SQL)?;
    Ok(())
}

fn part_path(target: &Path) -> PathBuf {
    let mut os = target.as_os_str().to_os_string();
    os.push(".teil");
    PathBuf::from(os)
}

fn remove_if_exists(path: &Path) -> Result<(), GalaxyError> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(GalaxyError::Io { path: path.to_path_buf(), source }),
    }
}

fn replace_file(from: &Path, to: &Path) -> Result<(), GalaxyError> {
    if let Err(first_err) = std::fs::rename(from, to) {
        if to.exists() {
            std::fs::remove_file(to).map_err(|source| GalaxyError::Io { path: to.to_path_buf(), source })?;
            std::fs::rename(from, to).map_err(|source| GalaxyError::Io { path: to.to_path_buf(), source })?;
        } else {
            return Err(GalaxyError::Io { path: to.to_path_buf(), source: first_err });
        }
    }
    Ok(())
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send<T: Send>() {}

    #[test]
    fn builder_is_send() {
        assert_send::<NedLvsBuilder>();
    }

    #[test]
    fn part_path_appends_suffix_without_replacing_extension() {
        assert_eq!(part_path(Path::new("galaxien.db")), PathBuf::from("galaxien.db.teil"));
        assert_eq!(part_path(Path::new("galaxien")), PathBuf::from("galaxien.teil"));
    }

    #[test]
    fn empty_target_path_is_rejected() {
        assert!(matches!(NedLvsBuilder::new(Path::new(""), "2026-04-24"), Err(GalaxyError::Invalid(_))));
    }
}
