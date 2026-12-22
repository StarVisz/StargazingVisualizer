//! Auftragsbuch in `index.db`: Tabellen `job`, `job_file` und `job_dir` (angelegt von astro-index, Stand 3, seit Stand 6
//! ohne eigene Wertprüfung: `crates/astro-index/src/migration_6.sql`). Erlaubte Arten und Zustände stehen nur hier.
//!
//! Jede schreibende Methode ist eine abgeschlossene Transaktion, wenn sie zurückkehrt. Die Verbindung läuft mit
//! `synchronous = FULL`: Was hier steht, übersteht auch einen Stromausfall (Regel 5). Schlägt eine schreibende
//! Methode fehl, darf der Aufrufer nichts mehr auf der Platte tun.

use crate::ArchiveError;
use crate::fs::{FileStamp, Hash};
use crate::plan::JobPlan;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, TransactionBehavior, params};
use serde::Serialize;
use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

pub type JobId = i64;

const INTERRUPTED_MESSAGE: &str = "Unterbrochen, weil die App beendet wurde.";

/// Erzeugt eine Aufzählung mit festem Text je Wert (Datenbank und JSON benutzen denselben).
macro_rules! text_enum {
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
        pub enum $name { $($(#[$vmeta])* #[serde(rename = $text)] $variant),+ }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self { $($name::$variant => $text),+ }
            }

            pub fn parse(text: &str) -> Option<$name> {
                Self::ALL.iter().copied().find(|value| value.as_str() == text)
            }
        }
    };
}

text_enum! {
    JobKind {
        /// Archivieren: kopieren, prüfen, dann die Quelle löschen.
        Move => "move",
        /// Zurückholen: kopieren und prüfen, die Quelle bleibt.
        Copy => "copy",
        /// Aufräumen: Dateien in den Papierkorb, nach Vergleich mit ihrem Zwilling.
        Recycle => "recycle",
        /// Einzelaufnahmen zwischen `lights` und `aussortiert` verschieben, in beide Richtungen. Immer auf demselben
        /// Laufwerk, also nur umbenennen.
        Sort => "sort",
        /// Einzelaufnahmen vom Seestar in die Bibliothek kopieren und prüfen. Die Quelle bleibt immer.
        Import => "import",
    }
}

text_enum! {
    JobState {
        /// Angelegt, auf der Platte ist noch nichts passiert.
        Planned => "planned",
        /// Gleichnamige Dateien am Ziel bzw. Zwillinge werden verglichen.
        Comparing => "comparing",
        Copying => "copying",
        /// Quellen werden gelöscht (Verschieben) bzw. in den Papierkorb gelegt (Aufräumen).
        Deleting => "deleting",
        /// Aufnahmen werden umbenannt (`Sort`).
        Moving => "moving",
        Done => "done",
        /// Angehalten wegen eines Fehlers oder weil die App mitten in der Arbeit beendet wurde. `message` sagt warum.
        Paused => "paused",
        /// Am Ziel liegen gleichnamige Dateien mit anderem Inhalt (Regel 4). Wartet auf den Nutzer.
        Conflict => "conflict",
        /// Abbrechen läuft: Eigene Kopien werden wieder entfernt.
        Cancelling => "cancelling",
        Cancelled => "cancelled",
    }
}

text_enum! {
    FileState {
        Pending => "pending",
        /// Am Ziel lag schon eine Datei mit gleichem Inhalt. Sie gehört nicht dem Auftrag und bleibt immer.
        Same => "same",
        /// Am Ziel liegt eine gleichnamige Datei mit anderem Inhalt.
        Conflict => "conflict",
        /// Vom Nutzer ausgelassen, bleibt an der Quelle.
        Skipped => "skipped",
        /// Absicht: Der Zwischenname `…​.part-<Auftrag>` am Ziel kann eine halbe Kopie enthalten.
        Copying => "copying",
        /// Kopie liegt unter dem endgültigen Namen, zurückgelesen und gleich. `dst_file_id` gesetzt.
        Verified => "verified",
        /// Absicht: Die Quelle wird gleich gelöscht.
        Deleting => "deleting",
        Deleted => "deleted",
        /// Quelle bleibt, `message` sagt warum (geändert, in Benutzung, Zwilling weicht ab).
        Kept => "kept",
        /// Absicht beim Abbrechen: Die eigene Kopie am Ziel wird gleich entfernt.
        Removing => "removing",
        Removed => "removed",
        /// Aufräumen: Zwilling ist gleich, Stempel beider Dateien gemerkt.
        Confirmed => "confirmed",
        /// Absicht: Die Datei geht gleich in den Papierkorb.
        Recycling => "recycling",
        Recycled => "recycled",
        /// Absicht (`Sort`): Die Datei wird gleich umbenannt. Sie liegt entweder noch an der Quelle oder schon am Ziel.
        Moving => "moving",
        /// `Sort`: Die Datei liegt am Ziel, erkannt an ihrer Datei-ID.
        Moved => "moved",
    }
}

/// Ein Auftrag, wie er im Buch steht.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: JobId,
    pub kind: JobKind,
    pub project_id: Option<i64>,
    pub title: String,
    /// Kennung des Laufwerks (`\\?\Volume{…}\`).
    pub source_volume: String,
    /// Ordner relativ zum Laufwerk, ohne führenden Backslash, z. B. `Astrofotos\Sichelnebel\lights`. Beim
    /// Aufräumen leer.
    pub source_dir: String,
    pub target_volume: Option<String>,
    pub target_dir: Option<String>,
    /// Prüfsummenliste und Erklärung ins Ziel schreiben (Regel 7, nur beim Archivieren).
    pub write_manifest: bool,
    pub state: JobState,
    pub message: Option<String>,
    pub created_ms: i64,
    pub updated_ms: i64,
    pub finished_ms: Option<i64>,
    /// Dieser Auftrag macht einen früheren rückgängig (nur `Sort`).
    pub undo_of: Option<JobId>,
}

/// Zwilling einer Datei beim Aufräumen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobTwin {
    pub volume: String,
    /// Relativ zum Laufwerk.
    pub path: String,
    /// Verglichener Bereich der Datei selbst: Anfang und Länge in Bytes.
    pub range: (u64, u64),
    /// Verglichener Bereich des Zwillings.
    pub twin_range: (u64, u64),
    /// Stempel des Zwillings beim Vergleich, `None`, solange nicht verglichen.
    pub stamp: Option<FileStamp>,
}

/// Eine Datei eines Auftrags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobFile {
    /// Reihenfolge im Auftrag, ab 0.
    pub seq: u32,
    /// Relativ zu `source_dir` und `target_dir` (beim Aufräumen zum Laufwerk), Trennzeichen `\`.
    pub rel_path: String,
    /// Stempel der Quelle: beim Planen, nach dem Lesen der beim Lesen. Regel 3 vergleicht damit.
    pub stamp: FileStamp,
    /// BLAKE3 der Quelle, sobald gelesen.
    pub hash: Option<Hash>,
    /// Datei-ID der Kopie (`Verified`) bzw. der vorgefundenen gleichen Datei (`Same`) am Ziel. Bei `Copying` die
    /// der eigenen Zwischendatei, sobald sie angelegt ist (Umbenennen behält sie).
    pub dst_file_id: Option<u128>,
    /// Voller Stempel der Kopie am Ziel beim Prüfen (`Verified`, `Same` und danach). Vor dem Löschen der Quelle muss
    /// die Kopie noch so sein, sonst wird sie neu gelesen.
    pub dst_stamp: Option<FileStamp>,
    pub twin: Option<JobTwin>,
    pub state: FileState,
    pub message: Option<String>,
}

/// Ein Auftrag mit Zählern für Liste und Verlauf.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobSummary {
    #[serde(flatten)]
    pub job: Job,
    pub files: u32,
    pub bytes: u64,
    /// Fertig bearbeitete Dateien (`Same`, `Verified` beim Kopieren; `Deleted` beim Verschieben; `Recycled`; `Moved`).
    pub done_files: u32,
    pub done_bytes: u64,
    /// Dateien in `Kept`, `Skipped` oder `Conflict`.
    pub open_files: u32,
    /// Mindestens eine Quelle ist gelöscht, im Papierkorb oder stand unmittelbar davor (Absicht im Buch). Dann lässt sich
    /// der Auftrag nicht mehr verwerfen, siehe [`crate::run::discard_job`].
    pub deletion_started: bool,
    /// Ein späterer Auftrag hat diesen rückgängig gemacht (oder ist gerade dabei).
    pub undone_by: Option<JobId>,
}

/// Verbindung zum Auftragsbuch. Nicht zwischen Threads teilen, jeder Auftrag läuft in einem Thread.
pub struct Journal {
    conn: Connection,
}

impl Journal {
    /// Öffnet `index.db` mit eigener Verbindung: WAL, Fremdschlüssel an, 5 s Wartezeit bei Sperren,
    /// `synchronous = FULL`. Ein Index unter Stand 6 ergibt `Invalid` (astro-index hat ihn noch nicht migriert),
    /// die Datei wird nie angelegt.
    pub fn open(index_db: &Path) -> Result<Journal, ArchiveError> {
        let conn = Connection::open_with_flags(
            index_db,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(Duration::from_secs(5))?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version < 6 {
            return Err(ArchiveError::Invalid(format!(
                "Der Index hat Stand {version}; das Auftragsbuch braucht mindestens Stand 6"
            )));
        }
        let mode: String = conn.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            conn.pragma_update(None, "journal_mode", "WAL")?;
        }
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        Ok(Journal { conn })
    }

    /// Legt einen Auftrag mit allen Dateien im Zustand `Planned`/`Pending` an. Ein Plan mit `problems` oder ohne
    /// Dateien ergibt `Invalid`, ebenso doppelte `rel_path` (ohne Beachtung der Groß-/Kleinschreibung).
    pub fn create_job(&mut self, plan: &JobPlan, now_ms: i64) -> Result<JobId, ArchiveError> {
        self.insert_job(plan, None, now_ms)
    }

    /// Wie [`Journal::create_job`] für einen Auftrag, der `undo_of` rückgängig macht. Beide müssen `Sort` sein.
    pub fn create_undo_job(&mut self, plan: &JobPlan, undo_of: JobId, now_ms: i64) -> Result<JobId, ArchiveError> {
        if plan.kind != JobKind::Sort || self.job(undo_of)?.kind != JobKind::Sort {
            return Err(ArchiveError::Invalid("Rückgängig machen lässt sich nur das Aussortieren.".into()));
        }
        self.insert_job(plan, Some(undo_of), now_ms)
    }

    fn insert_job(&mut self, plan: &JobPlan, undo_of: Option<JobId>, now_ms: i64) -> Result<JobId, ArchiveError> {
        if !plan.problems.is_empty() {
            return Err(ArchiveError::Invalid(format!(
                "Plan hat offene Probleme und darf nicht angelegt werden: {}",
                plan.problems.join("; ")
            )));
        }
        if plan.files.is_empty() {
            return Err(ArchiveError::Invalid("Plan enthält keine Dateien".into()));
        }
        if plan.kind != JobKind::Recycle && (plan.target_volume.is_none() || plan.target_dir.is_none())
        {
            return Err(ArchiveError::Invalid(
                "Aufträge zum Verschieben oder Kopieren brauchen ein Ziel".into(),
            ));
        }

        let mut seen = HashSet::with_capacity(plan.files.len());
        let mut prepared_files = Vec::with_capacity(plan.files.len());
        for (idx, file) in plan.files.iter().enumerate() {
            let seq = u32::try_from(idx)
                .map_err(|_| ArchiveError::Invalid("Zu viele Dateien in einem Auftrag".into()))?;
            if file.rel_path.is_empty() {
                return Err(ArchiveError::Invalid("Dateipfad im Plan darf nicht leer sein".into()));
            }
            if !seen.insert(file.rel_path.to_lowercase()) {
                return Err(ArchiveError::Invalid(format!(
                    "Doppelter Dateipfad im Plan: '{}'",
                    file.rel_path
                )));
            }
            let size_bytes = u64_to_i64(file.stamp.size, "Dateigröße")?;
            let twin_cols = match &file.twin {
                Some(twin) => Some((
                    twin.volume.as_str(),
                    twin.path.as_str(),
                    u64_to_i64(twin.range.0, "Bereichsanfang")?,
                    u64_to_i64(twin.range.1, "Bereichslänge")?,
                    u64_to_i64(twin.twin_range.0, "Zwillingsanfang")?,
                    u64_to_i64(twin.twin_range.1, "Zwillingslänge")?,
                )),
                None => None,
            };
            prepared_files.push((seq, file, size_bytes, twin_cols));
        }

        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO job (
                 kind, project_id, title, source_volume, source_dir, target_volume, target_dir,
                 write_manifest, state, message, created_ms, updated_ms, finished_ms, undo_of
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL, ?10, ?10, NULL, ?11)",
            params![
                plan.kind.as_str(),
                plan.project_id,
                plan.title,
                plan.source_volume,
                plan.source_dir,
                plan.target_volume,
                plan.target_dir,
                i64::from(plan.write_manifest),
                JobState::Planned.as_str(),
                now_ms,
                undo_of,
            ],
        )?;
        let id = tx.last_insert_rowid();

        {
            let mut stmt = tx.prepare(
                "INSERT INTO job_file (
                     job_id, seq, rel_path, size_bytes, src_modified, src_changed, src_file_id,
                     hash, dst_file_id, twin_volume, twin_path, range_offset, range_len,
                     twin_offset, twin_len, twin_modified, twin_changed, twin_file_id, state, message
                 ) VALUES (
                     ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                     NULL, NULL, ?8, ?9, ?10, ?11,
                     ?12, ?13, NULL, NULL, NULL, ?14, NULL
                 )",
            )?;
            for (seq, file, size_bytes, twin_cols) in prepared_files {
                let (t_vol, t_path, r_off, r_len, t_off, t_len) = match twin_cols {
                    Some((v, p, ro, rl, to, tl)) => (Some(v), Some(p), Some(ro), Some(rl), Some(to), Some(tl)),
                    None => (None, None, None, None, None, None),
                };
                stmt.execute(params![
                    id,
                    i64::from(seq),
                    file.rel_path,
                    size_bytes,
                    file.stamp.modified,
                    file.stamp.changed,
                    file.stamp.file_id_hex(),
                    t_vol,
                    t_path,
                    r_off,
                    r_len,
                    t_off,
                    t_len,
                    FileState::Pending.as_str(),
                ])?;
            }
        }

        tx.commit()?;
        Ok(id)
    }

    pub fn job(&self, id: JobId) -> Result<Job, ArchiveError> {
        let raw: Option<RawJobRow> = self
            .conn
            .query_row(
                "SELECT id, kind, project_id, title, source_volume, source_dir, target_volume, target_dir,
                        write_manifest, state, message, created_ms, updated_ms, finished_ms, undo_of
                 FROM job
                 WHERE id = ?1",
                [id],
                read_raw_job,
            )
            .optional()?;
        let Some(raw) = raw else {
            return Err(ArchiveError::NotFound(id));
        };
        decode_job(raw)
    }

    /// Alle Dateien nach `seq`.
    pub fn files(&self, id: JobId) -> Result<Vec<JobFile>, ArchiveError> {
        ensure_job_exists(&self.conn, id)?;
        let mut stmt = self.conn.prepare(
            "SELECT seq, rel_path, size_bytes, src_modified, src_changed, src_file_id,
                    hash, dst_file_id, twin_volume, twin_path, range_offset, range_len,
                    twin_offset, twin_len, twin_modified, twin_changed, twin_file_id, state, message, twin_size,
                    dst_size, dst_modified, dst_changed
             FROM job_file
             WHERE job_id = ?1
             ORDER BY seq ASC",
        )?;
        let rows = stmt.query_map([id], read_raw_file)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(decode_file(row?)?);
        }
        Ok(out)
    }

    /// Setzt Zustand und Meldung (`None` löscht sie) und `updated_ms`. `Done` und `Cancelled` setzen auch
    /// `finished_ms`.
    pub fn set_state(
        &mut self,
        id: JobId,
        state: JobState,
        message: Option<&str>,
        now_ms: i64,
    ) -> Result<(), ArchiveError> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = if matches!(state, JobState::Done | JobState::Cancelled) {
            tx.execute(
                "UPDATE job SET state = ?1, message = ?2, updated_ms = ?3, finished_ms = ?3 WHERE id = ?4",
                params![state.as_str(), message, now_ms, id],
            )?
        } else {
            tx.execute(
                "UPDATE job SET state = ?1, message = ?2, updated_ms = ?3 WHERE id = ?4",
                params![state.as_str(), message, now_ms, id],
            )?
        };
        if changed == 0 {
            return Err(ArchiveError::NotFound(id));
        }
        tx.commit()?;
        Ok(())
    }

    /// Setzt nur Zustand und Meldung einer Datei.
    pub fn set_file_state(
        &mut self,
        id: JobId,
        seq: u32,
        state: FileState,
        message: Option<&str>,
    ) -> Result<(), ArchiveError> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE job_file SET state = ?1, message = ?2 WHERE job_id = ?3 AND seq = ?4",
            params![state.as_str(), message, id, i64::from(seq)],
        )?;
        if changed == 0 {
            return Err(missing_job_or_file(&tx, id, seq)?);
        }
        tx.commit()?;
        Ok(())
    }

    /// Kopie fertig und geprüft: Zustand `Verified`, Prüfsumme, Stempel der Quelle beim Lesen, Stempel der Kopie.
    pub fn record_verified(
        &mut self,
        id: JobId,
        seq: u32,
        hash: Hash,
        source: FileStamp,
        target: FileStamp,
    ) -> Result<(), ArchiveError> {
        self.record_target_match(id, seq, FileState::Verified, hash, source, target)
    }

    /// `Sort`: Die Datei liegt unter ihrem neuen Pfad. Gelesen wurde sie nicht, also gibt es keine Prüfsumme.
    pub fn record_moved(&mut self, id: JobId, seq: u32, target: FileStamp) -> Result<(), ArchiveError> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE job_file
             SET state = ?1, dst_file_id = ?2, dst_size = ?3, dst_modified = ?4, dst_changed = ?5, message = NULL
             WHERE job_id = ?6 AND seq = ?7",
            params![
                FileState::Moved.as_str(),
                target.file_id_hex(),
                u64_to_i64(target.size, "Dateigröße")?,
                target.modified,
                target.changed,
                id,
                i64::from(seq),
            ],
        )?;
        if changed == 0 {
            return Err(missing_job_or_file(&tx, id, seq)?);
        }
        tx.commit()?;
        Ok(())
    }

    /// Windows gibt dem Seestar bei jedem Anschließen eine neue Kennung. Ein unterbrochener Import arbeitet mit der
    /// neuen weiter. Nur für `Import` und nur, solange er nicht abgeschlossen ist.
    pub fn rebind_source(&mut self, id: JobId, volume: &str) -> Result<(), ArchiveError> {
        let job = self.job(id)?;
        if job.kind != JobKind::Import || matches!(job.state, JobState::Done | JobState::Cancelled) {
            return Err(ArchiveError::Invalid("Nur ein offener Import kann sein Gerät neu zuordnen.".into()));
        }
        if volume.is_empty() || job.target_volume.as_deref().is_some_and(|target| target.eq_ignore_ascii_case(volume)) {
            return Err(ArchiveError::Invalid("Dieses Laufwerk ist kein Teleskop.".into()));
        }
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("UPDATE job SET source_volume = ?1 WHERE id = ?2", params![volume, id])?;
        tx.commit()?;
        Ok(())
    }

    /// Am Ziel lag schon dieselbe Datei: Zustand `Same`, Prüfsumme, Stempel der Quelle und der Datei am Ziel.
    pub fn record_same(
        &mut self,
        id: JobId,
        seq: u32,
        hash: Hash,
        source: FileStamp,
        target: FileStamp,
    ) -> Result<(), ArchiveError> {
        self.record_target_match(id, seq, FileState::Same, hash, source, target)
    }

    /// Die eigene Zwischendatei ist angelegt (Zustand bleibt `Copying`): Ihre Datei-ID wird gemerkt. Umbenennen
    /// behält sie, so erkennt das Fortsetzen nach einem Absturz die eigene Datei unter beiden Namen.
    pub fn record_part(&mut self, id: JobId, seq: u32, part_file_id: u128) -> Result<(), ArchiveError> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE job_file
             SET dst_file_id = ?1, dst_size = NULL, dst_modified = NULL, dst_changed = NULL
             WHERE job_id = ?2 AND seq = ?3 AND state = ?4",
            params![format!("{part_file_id:032x}"), id, i64::from(seq), FileState::Copying.as_str()],
        )?;
        if changed == 0 {
            return Err(missing_job_or_file(&tx, id, seq)?);
        }
        tx.commit()?;
        Ok(())
    }

    /// Vergisst die gemerkte Datei-ID der eigenen Zwischendatei (Zustand `Copying`), bevor sie entfernt oder neu
    /// angelegt wird. Ein Absturz im nächsten Versuch blockiert dann weder Fortsetzen noch Verwerfen.
    pub fn clear_part(&mut self, id: JobId, seq: u32) -> Result<(), ArchiveError> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE job_file
             SET dst_file_id = NULL, dst_size = NULL, dst_modified = NULL, dst_changed = NULL
             WHERE job_id = ?1 AND seq = ?2 AND state = ?3",
            params![id, i64::from(seq), FileState::Copying.as_str()],
        )?;
        if changed == 0 {
            return Err(missing_job_or_file(&tx, id, seq)?);
        }
        tx.commit()?;
        Ok(())
    }

    /// Die Kopie am Ziel wurde neu gelesen und ist gleich geblieben, nur ihr Stempel ist neu.
    pub fn update_target(&mut self, id: JobId, seq: u32, target: FileStamp) -> Result<(), ArchiveError> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE job_file SET dst_file_id = ?1, dst_size = ?2, dst_modified = ?3, dst_changed = ?4
             WHERE job_id = ?5 AND seq = ?6",
            params![
                target.file_id_hex(),
                u64_to_i64(target.size, "Dateigröße")?,
                target.modified,
                target.changed,
                id,
                i64::from(seq),
            ],
        )?;
        if changed == 0 {
            return Err(missing_job_or_file(&tx, id, seq)?);
        }
        tx.commit()?;
        Ok(())
    }

    fn record_target_match(
        &mut self,
        id: JobId,
        seq: u32,
        state: FileState,
        hash: Hash,
        source: FileStamp,
        target: FileStamp,
    ) -> Result<(), ArchiveError> {
        let size_bytes = u64_to_i64(source.size, "Dateigröße")?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE job_file
             SET state = ?1, hash = ?2, size_bytes = ?3, src_modified = ?4, src_changed = ?5,
                 src_file_id = ?6, dst_file_id = ?7, dst_size = ?8, dst_modified = ?9, dst_changed = ?10,
                 message = NULL
             WHERE job_id = ?11 AND seq = ?12",
            params![
                state.as_str(),
                hash.to_hex(),
                size_bytes,
                source.modified,
                source.changed,
                source.file_id_hex(),
                target.file_id_hex(),
                u64_to_i64(target.size, "Dateigröße")?,
                target.modified,
                target.changed,
                id,
                i64::from(seq),
            ],
        )?;
        if changed == 0 {
            return Err(missing_job_or_file(&tx, id, seq)?);
        }
        tx.commit()?;
        Ok(())
    }

    /// Aufräumen: Zwilling gleich. Zustand `Confirmed`, Stempel beider Dateien beim Vergleich.
    pub fn record_confirmed(
        &mut self,
        id: JobId,
        seq: u32,
        source: FileStamp,
        twin: FileStamp,
    ) -> Result<(), ArchiveError> {
        let size_bytes = u64_to_i64(source.size, "Dateigröße")?;
        let _ = u64_to_i64(twin.size, "Zwillingsgröße")?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let has_twin: Option<bool> = tx
            .query_row(
                "SELECT twin_volume IS NOT NULL FROM job_file WHERE job_id = ?1 AND seq = ?2",
                params![id, i64::from(seq)],
                |row| row.get(0),
            )
            .optional()?;
        match has_twin {
            None => return Err(missing_job_or_file(&tx, id, seq)?),
            Some(false) => {
                return Err(ArchiveError::Invalid(format!(
                    "Datei {seq} in Auftrag {id} hat keinen Zwilling"
                )));
            }
            Some(true) => {}
        }
        tx.execute(
            "UPDATE job_file
             SET state = ?1, size_bytes = ?2, src_modified = ?3, src_changed = ?4, src_file_id = ?5,
                 twin_modified = ?6, twin_changed = ?7, twin_file_id = ?8, twin_size = ?9, message = NULL
             WHERE job_id = ?10 AND seq = ?11",
            params![
                FileState::Confirmed.as_str(),
                size_bytes,
                source.modified,
                source.changed,
                source.file_id_hex(),
                twin.modified,
                twin.changed,
                twin.file_id_hex(),
                u64_to_i64(twin.size, "twin_size")?,
                id,
                i64::from(seq),
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Merkt einen Ordner, den der Auftrag am Ziel gleich anlegt (relativ zum Laufwerk). Doppelte sind erlaubt.
    pub fn add_dir(&mut self, id: JobId, rel_dir: &str) -> Result<(), ArchiveError> {
        if rel_dir.is_empty() {
            return Err(ArchiveError::Invalid("Ordnerpfad darf nicht leer sein".into()));
        }
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure_job_exists(&tx, id)?;
        tx.execute(
            "INSERT OR IGNORE INTO job_dir (job_id, rel_dir) VALUES (?1, ?2)",
            params![id, rel_dir],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Gemerkte Ordner in der Reihenfolge, in der sie angelegt wurden.
    pub fn dirs(&self, id: JobId) -> Result<Vec<String>, ArchiveError> {
        ensure_job_exists(&self.conn, id)?;
        // `job_dir` ist WITHOUT ROWID ohne Reihenfolge-Spalte; flache Ordner zuerst garantiert, dass beim
        // Rückwärts-Entfernen jeder Unterordner vor seinem übergeordneten Ordner dran ist.
        let mut stmt = self.conn.prepare(
            "SELECT rel_dir
             FROM job_dir
             WHERE job_id = ?1
             ORDER BY LENGTH(rel_dir) - LENGTH(REPLACE(rel_dir, '\\', '')), LENGTH(rel_dir), rel_dir COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([id], |row| row.get::<_, String>(0))?;
        let mut dirs = Vec::new();
        for row in rows {
            dirs.push(row?);
        }
        Ok(dirs)
    }

    /// Ein offener Auftrag (nicht `Done` oder `Cancelled`), der dieselben Ordner betrifft wie der Plan: auf demselben
    /// Laufwerk gleich oder ineinander, als Quelle, Ziel oder Ort von Dateien und Zwillingen. Zwei offene Aufträge auf
    /// denselben Dateien könnten sich gegenseitig die geprüften Kopien entziehen, deshalb startet keiner neben einem
    /// anderen (unabhängige Prüfung, Befund F1).
    ///
    /// `queued` nennt Aufträge, die in der Warteschlange stehen: Sie zählen nicht, denn sie laufen erst, wenn der
    /// vorige fertig ist, und werden vor ihrem Start noch einmal geprüft ([`Journal::started_job_overlapping`]).
    pub fn open_job_overlapping(&self, plan: &JobPlan, queued: &[JobId]) -> Result<Option<Job>, ArchiveError> {
        self.find_overlap(&plan_areas(plan), |job| !queued.contains(&job.id))
    }

    /// Vor dem Start eines wartenden Auftrags: ein anderer, der schon begonnen hat und für dieselben Ordner noch offen
    /// ist (angehalten, im Konflikt oder beim Abbrechen).
    pub fn started_job_overlapping(&self, id: JobId) -> Result<Option<Job>, ArchiveError> {
        let areas = self.job_areas(&self.job(id)?)?;
        self.find_overlap(&areas, |job| job.id != id && job.state != JobState::Planned)
    }

    fn find_overlap(&self, wanted: &[Area], counts: impl Fn(&Job) -> bool) -> Result<Option<Job>, ArchiveError> {
        let ids: Vec<JobId> = {
            let mut stmt =
                self.conn.prepare("SELECT id FROM job WHERE state NOT IN ('done', 'cancelled') ORDER BY id")?;
            stmt.query_map([], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        for id in ids {
            let job = self.job(id)?;
            if !counts(&job) {
                continue;
            }
            let areas = self.job_areas(&job)?;
            if wanted.iter().any(|a| areas.iter().any(|b| overlaps(a, b))) {
                return Ok(Some(job));
            }
        }
        Ok(None)
    }

    /// Ordner, die ein Auftrag liest oder verändert.
    fn job_areas(&self, job: &Job) -> Result<Vec<Area>, ArchiveError> {
        let mut areas = Vec::new();
        if job.kind == JobKind::Recycle {
            for file in self.files(job.id)? {
                areas.push(area(&job.source_volume, parent_of(&file.rel_path)));
                if let Some(twin) = &file.twin {
                    areas.push(area(&twin.volume, parent_of(&twin.path)));
                }
            }
        } else {
            areas.push(area(&job.source_volume, &job.source_dir));
            if let (Some(volume), Some(dir)) = (&job.target_volume, &job.target_dir) {
                areas.push(area(volume, dir));
            }
        }
        Ok(areas)
    }

    /// Aufträge, neueste zuerst. `only_open`: nur solche, die nicht `Done` oder `Cancelled` sind.
    pub fn summaries(&self, only_open: bool, limit: u32) -> Result<Vec<JobSummary>, ArchiveError> {
        // Was je Auftragsart als erledigt zählt.
        const DONE: &str = "(j.kind = 'move' AND f.state = 'deleted')
                          OR (j.kind IN ('copy', 'import') AND f.state IN ('verified', 'same'))
                          OR (j.kind = 'recycle' AND f.state = 'recycled')
                          OR (j.kind = 'sort' AND f.state = 'moved')";
        let filter = if only_open { "WHERE j.state NOT IN ('done', 'cancelled')" } else { "" };
        let sql = format!(
            "SELECT j.id, j.kind, j.project_id, j.title, j.source_volume, j.source_dir,
                    j.target_volume, j.target_dir, j.write_manifest, j.state, j.message,
                    j.created_ms, j.updated_ms, j.finished_ms, j.undo_of,
                    COUNT(f.seq) AS files,
                    COALESCE(SUM(f.size_bytes), 0) AS bytes,
                    COALESCE(SUM(CASE WHEN {DONE} THEN 1 ELSE 0 END), 0) AS done_files,
                    COALESCE(SUM(CASE WHEN {DONE} THEN f.size_bytes ELSE 0 END), 0) AS done_bytes,
                    COALESCE(SUM(CASE
                        WHEN f.state IN ('kept', 'skipped', 'conflict')
                        THEN 1 ELSE 0 END), 0) AS open_files,
                    COALESCE(MAX(f.state IN ('deleting', 'deleted', 'recycling', 'recycled')), 0) AS deletion_started,
                    (SELECT MAX(u.id) FROM job u WHERE u.undo_of = j.id AND u.state <> 'cancelled') AS undone_by
             FROM job j
             LEFT JOIN job_file f ON f.job_id = j.id
             {filter}
             GROUP BY j.id
             ORDER BY j.created_ms DESC, j.id DESC
             LIMIT ?1"
        );

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([i64::from(limit)], |row| {
            Ok((
                read_raw_job(row)?,
                row.get::<_, i64>(15)?,
                row.get::<_, i64>(16)?,
                row.get::<_, i64>(17)?,
                row.get::<_, i64>(18)?,
                row.get::<_, i64>(19)?,
                row.get::<_, bool>(20)?,
                row.get::<_, Option<JobId>>(21)?,
            ))
        })?;

        let mut out = Vec::new();
        for item in rows {
            let (raw_job, files, bytes, done_files, done_bytes, open_files, deletion_started, undone_by) = item?;
            out.push(JobSummary {
                job: decode_job(raw_job)?,
                files: i64_to_u32(files, "Dateizahl")?,
                bytes: i64_to_u64(bytes, "Gesamtgröße")?,
                done_files: i64_to_u32(done_files, "erledigte Dateien")?,
                done_bytes: i64_to_u64(done_bytes, "erledigte Bytes")?,
                open_files: i64_to_u32(open_files, "offene Dateien")?,
                deletion_started,
                undone_by,
            });
        }
        Ok(out)
    }

    /// Beim Start der App: Aufträge in `Comparing`, `Copying`, `Deleting` oder `Moving` waren mitten in der Arbeit, als die
    /// App endete. Sie kommen auf `Paused` mit der Meldung „Unterbrochen, weil die App beendet wurde.“.
    /// `Cancelling` bleibt, damit das Abbrechen zu Ende geführt wird. Liefert die betroffenen Aufträge.
    pub fn mark_interrupted(&mut self, now_ms: i64) -> Result<Vec<JobId>, ArchiveError> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let ids: Vec<JobId> = {
            let mut stmt = tx.prepare(
                "SELECT id FROM job WHERE state IN ('comparing', 'copying', 'deleting', 'moving') ORDER BY id ASC",
            )?;
            let rows = stmt.query_map([], |row| row.get::<_, JobId>(0))?;
            let mut list = Vec::new();
            for row in rows {
                list.push(row?);
            }
            list
        };
        if !ids.is_empty() {
            tx.execute(
                "UPDATE job
                 SET state = ?1, message = ?2, updated_ms = ?3
                 WHERE state IN ('comparing', 'copying', 'deleting', 'moving')",
                params![JobState::Paused.as_str(), INTERRUPTED_MESSAGE, now_ms],
            )?;
        }
        tx.commit()?;
        Ok(ids)
    }
}

struct RawJobRow {
    id: JobId,
    kind: String,
    project_id: Option<i64>,
    title: String,
    source_volume: String,
    source_dir: String,
    target_volume: Option<String>,
    target_dir: Option<String>,
    write_manifest: i64,
    state: String,
    message: Option<String>,
    created_ms: i64,
    updated_ms: i64,
    finished_ms: Option<i64>,
    undo_of: Option<JobId>,
}

fn read_raw_job(row: &Row<'_>) -> rusqlite::Result<RawJobRow> {
    Ok(RawJobRow {
        id: row.get(0)?,
        kind: row.get(1)?,
        project_id: row.get(2)?,
        title: row.get(3)?,
        source_volume: row.get(4)?,
        source_dir: row.get(5)?,
        target_volume: row.get(6)?,
        target_dir: row.get(7)?,
        write_manifest: row.get(8)?,
        state: row.get(9)?,
        message: row.get(10)?,
        created_ms: row.get(11)?,
        updated_ms: row.get(12)?,
        finished_ms: row.get(13)?,
        undo_of: row.get(14)?,
    })
}

fn decode_job(raw: RawJobRow) -> Result<Job, ArchiveError> {
    let kind = JobKind::parse(&raw.kind)
        .ok_or_else(|| ArchiveError::Corrupt(format!("Unbekannte Auftragsart: '{}'", raw.kind)))?;
    let state = JobState::parse(&raw.state)
        .ok_or_else(|| ArchiveError::Corrupt(format!("Unbekannter Auftragszustand: '{}'", raw.state)))?;
    let write_manifest = match raw.write_manifest {
        0 => false,
        1 => true,
        other => {
            return Err(ArchiveError::Corrupt(format!("Ungültiges write_manifest: {other}")));
        }
    };
    Ok(Job {
        id: raw.id,
        kind,
        project_id: raw.project_id,
        title: raw.title,
        source_volume: raw.source_volume,
        source_dir: raw.source_dir,
        target_volume: raw.target_volume,
        target_dir: raw.target_dir,
        write_manifest,
        state,
        message: raw.message,
        created_ms: raw.created_ms,
        updated_ms: raw.updated_ms,
        finished_ms: raw.finished_ms,
        undo_of: raw.undo_of,
    })
}

struct RawFileRow {
    seq: i64,
    rel_path: String,
    size_bytes: i64,
    src_modified: i64,
    src_changed: i64,
    src_file_id: String,
    hash: Option<String>,
    dst_file_id: Option<String>,
    twin_volume: Option<String>,
    twin_path: Option<String>,
    range_offset: Option<i64>,
    range_len: Option<i64>,
    twin_offset: Option<i64>,
    twin_len: Option<i64>,
    twin_modified: Option<i64>,
    twin_changed: Option<i64>,
    twin_file_id: Option<String>,
    state: String,
    message: Option<String>,
    twin_size: Option<i64>,
    dst_size: Option<i64>,
    dst_modified: Option<i64>,
    dst_changed: Option<i64>,
}

fn read_raw_file(row: &Row<'_>) -> rusqlite::Result<RawFileRow> {
    Ok(RawFileRow {
        seq: row.get(0)?,
        rel_path: row.get(1)?,
        size_bytes: row.get(2)?,
        src_modified: row.get(3)?,
        src_changed: row.get(4)?,
        src_file_id: row.get(5)?,
        hash: row.get(6)?,
        dst_file_id: row.get(7)?,
        twin_volume: row.get(8)?,
        twin_path: row.get(9)?,
        range_offset: row.get(10)?,
        range_len: row.get(11)?,
        twin_offset: row.get(12)?,
        twin_len: row.get(13)?,
        twin_modified: row.get(14)?,
        twin_changed: row.get(15)?,
        twin_file_id: row.get(16)?,
        state: row.get(17)?,
        message: row.get(18)?,
        twin_size: row.get(19)?,
        dst_size: row.get(20)?,
        dst_modified: row.get(21)?,
        dst_changed: row.get(22)?,
    })
}

fn decode_file(raw: RawFileRow) -> Result<JobFile, ArchiveError> {
    let seq = i64_to_u32(raw.seq, "seq")?;
    let size = i64_to_u64(raw.size_bytes, "size_bytes")?;
    let src_file_id = FileStamp::parse_file_id(&raw.src_file_id)
        .ok_or_else(|| ArchiveError::Corrupt(format!("Ungültige src_file_id: '{}'", raw.src_file_id)))?;
    let hash = match raw.hash {
        Some(text) => Some(
            Hash::from_hex(&text)
                .ok_or_else(|| ArchiveError::Corrupt(format!("Ungültige Prüfsumme: '{text}'")))?,
        ),
        None => None,
    };
    let dst_file_id = match raw.dst_file_id {
        Some(text) => Some(
            FileStamp::parse_file_id(&text)
                .ok_or_else(|| ArchiveError::Corrupt(format!("Ungültige dst_file_id: '{text}'")))?,
        ),
        None => None,
    };
    let state = FileState::parse(&raw.state)
        .ok_or_else(|| ArchiveError::Corrupt(format!("Unbekannter Dateizustand: '{}'", raw.state)))?;

    let twin = match (
        raw.twin_volume,
        raw.twin_path,
        raw.range_offset,
        raw.range_len,
        raw.twin_offset,
        raw.twin_len,
    ) {
        (None, None, None, None, None, None) => {
            if raw.twin_modified.is_some() || raw.twin_changed.is_some() || raw.twin_file_id.is_some() {
                return Err(ArchiveError::Corrupt("Zwillingsstempel ohne Zwilling".into()));
            }
            None
        }
        (Some(volume), Some(path), Some(ro), Some(rl), Some(to), Some(tl)) => {
            let range = (i64_to_u64(ro, "range_offset")?, i64_to_u64(rl, "range_len")?);
            let twin_range = (i64_to_u64(to, "twin_offset")?, i64_to_u64(tl, "twin_len")?);
            let stamp = match (raw.twin_modified, raw.twin_changed, raw.twin_file_id, raw.twin_size) {
                (None, None, None, None) => None,
                (Some(modified), Some(changed), Some(fid_text), Some(size)) => {
                    let file_id = FileStamp::parse_file_id(&fid_text).ok_or_else(|| {
                        ArchiveError::Corrupt(format!("Ungültige twin_file_id: '{fid_text}'"))
                    })?;
                    Some(FileStamp { size: i64_to_u64(size, "twin_size")?, modified, changed, file_id })
                }
                _ => return Err(ArchiveError::Corrupt("Unvollständiger Zwillingsstempel".into())),
            };
            Some(JobTwin { volume, path, range, twin_range, stamp })
        }
        _ => return Err(ArchiveError::Corrupt("Unvollständige Zwillingsangaben".into())),
    };

    let dst_stamp = match (dst_file_id, raw.dst_size, raw.dst_modified, raw.dst_changed) {
        (Some(file_id), Some(dst_size), Some(modified), Some(changed)) => {
            Some(FileStamp { size: i64_to_u64(dst_size, "dst_size")?, modified, changed, file_id })
        }
        (_, None, None, None) => None,
        _ => return Err(ArchiveError::Corrupt("Unvollständiger Stempel der Kopie".into())),
    };

    Ok(JobFile {
        seq,
        rel_path: raw.rel_path,
        stamp: FileStamp { size, modified: raw.src_modified, changed: raw.src_changed, file_id: src_file_id },
        hash,
        dst_file_id,
        dst_stamp,
        twin,
        state,
        message: raw.message,
    })
}

/// Ordner auf einem Laufwerk: Kennung und Bestandteile, beides klein geschrieben.
type Area = (String, Vec<String>);

fn area(volume: &str, dir: &str) -> Area {
    (
        volume.trim_end_matches('\\').to_lowercase(),
        dir.split(['\\', '/']).filter(|part| !part.is_empty()).map(str::to_lowercase).collect(),
    )
}

fn parent_of(rel_path: &str) -> &str {
    rel_path.rfind(['\\', '/']).map_or("", |index| &rel_path[..index])
}

/// Gleich oder ineinander auf demselben Laufwerk.
fn overlaps(a: &Area, b: &Area) -> bool {
    a.0 == b.0 && (a.1.starts_with(&b.1) || b.1.starts_with(&a.1))
}

fn plan_areas(plan: &JobPlan) -> Vec<Area> {
    let mut areas = Vec::new();
    if plan.kind == JobKind::Recycle {
        for file in &plan.files {
            areas.push(area(&plan.source_volume, parent_of(&file.rel_path)));
            if let Some(twin) = &file.twin {
                areas.push(area(&twin.volume, parent_of(&twin.path)));
            }
        }
    } else {
        areas.push(area(&plan.source_volume, &plan.source_dir));
        if let (Some(volume), Some(dir)) = (&plan.target_volume, &plan.target_dir) {
            areas.push(area(volume, dir));
        }
    }
    areas
}

fn ensure_job_exists(conn: &Connection, id: JobId) -> Result<(), ArchiveError> {
    let exists: bool = conn
        .query_row("SELECT 1 FROM job WHERE id = ?1", [id], |_| Ok(true))
        .optional()?
        .unwrap_or(false);
    if !exists {
        return Err(ArchiveError::NotFound(id));
    }
    Ok(())
}

fn missing_job_or_file(conn: &Connection, id: JobId, seq: u32) -> Result<ArchiveError, ArchiveError> {
    let exists: bool = conn
        .query_row("SELECT 1 FROM job WHERE id = ?1", [id], |_| Ok(true))
        .optional()?
        .unwrap_or(false);
    if !exists {
        Ok(ArchiveError::NotFound(id))
    } else {
        Ok(ArchiveError::Invalid(format!("Datei {seq} existiert in Auftrag {id} nicht")))
    }
}

fn u64_to_i64(value: u64, what: &str) -> Result<i64, ArchiveError> {
    i64::try_from(value)
        .map_err(|_| ArchiveError::Invalid(format!("{what} überschreitet das Limit: {value}")))
}

fn i64_to_u64(value: i64, what: &str) -> Result<u64, ArchiveError> {
    u64::try_from(value)
        .map_err(|_| ArchiveError::Corrupt(format!("Negativer Wert für {what}: {value}")))
}

fn i64_to_u32(value: i64, what: &str) -> Result<u32, ArchiveError> {
    u32::try_from(value)
        .map_err(|_| ArchiveError::Corrupt(format!("Ungültiger Wert für {what}: {value}")))
}
