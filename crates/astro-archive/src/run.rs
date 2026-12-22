//! Aufträge ausführen, fortsetzen und abbrechen.
//!
//! Hier stehen Archivieren, Zurückholen und Aufräumen. Aussortieren (`Sort`) steht in `run/sort.rs`, die Besonderheiten
//! des Imports vom Seestar (`Import`), der sonst wie das Zurückholen abläuft, in `run/import.rs`.
//!
//! # Ablauf beim Archivieren (`Move`) und Zurückholen (`Copy`)
//!
//! Pfade entstehen immer neu aus `Fs::mount_of(volume)` und dem Pfad im Buch. Fehlt ein Laufwerk, pausiert der
//! Auftrag mit einer Meldung, die „Laufwerk“ enthält. Vor jeder Aktion auf der Platte steht die Absicht im Buch
//! (Regel 5).
//!
//! 0. **Nachsehen** (nur beim Fortsetzen): Dateien in `Verified`, `Same` oder `Deleting`, deren Kopie am Ziel fehlt
//!    oder eine andere Datei-ID hat, kommen zurück auf `Pending`, wenn ihre Quelle noch unverändert da ist.
//! 1. **Vergleichen** (`Comparing`): Für jede Datei in `Pending`, deren Name am Ziel existiert: Quelle und Ziel mit
//!    `hash_uncached` lesen. Gleich: `record_same`. Verschieden, oder am Ziel liegt ein Ordner: `Conflict`. Gibt es
//!    danach Dateien in `Conflict`, endet der Lauf mit Auftragszustand `Conflict` und deutscher Meldung, die die
//!    ersten Namen nennt. Kopiert wird dann noch nichts. Fehlt die Quelle inzwischen: `Skipped`.
//! 2. **Kopieren** (`Copying`), je Datei in `Pending` oder `Copying`:
//!    - Eine Zwischendatei `<Name>.part-<Auftrag>` bei `Copying` (nach Absturz) ist die eigene und wird gelöscht.
//!      Liegt sie dagegen bei `Pending` schon da, gehört sie nicht zum Auftrag: Pause, nichts anfassen.
//!    - Existiert der endgültige Name schon: Quelle und Ziel vergleichen. Bei `Copying` ist es die eigene, schon
//!      umbenannte Kopie (`record_verified`), bei `Pending` eine fremde (`record_same`). Verschieden: `Conflict`.
//!    - Fehlende Zielordner von oben nach unten: erst `add_dir`, dann `create_dir`.
//!    - `set_file_state(Copying)`, dann `copy_new` in die Zwischendatei.
//!    - `hash_uncached` der Zwischendatei. Weicht die Prüfsumme ab: Zwischendatei löschen, noch einmal versuchen
//!      (insgesamt [`COPY_ATTEMPTS`]), dann Pause mit „Prüfsumme“.
//!    - `rename_new` auf den endgültigen Namen. Gibt es ihn inzwischen: vergleichen (gleich: eigene Zwischendatei
//!      löschen und `record_same`, sonst `Conflict`).
//!    - `probe` des endgültigen Namens für die Datei-ID, dann `record_verified`.
//! 3. **Prüfsummenliste** (nur `write_manifest`): [`crate::manifest`] schreibt Liste und Erklärung für alle Dateien,
//!    deren geprüfte Kopie am Ziel liegt. Eigene Dateien dieses Auftrags (Nummer im Namen) werden ersetzt.
//! 4. `Copy` endet hier mit `Done`.
//! 5. **Löschen** (`Deleting`, nur `Move`), je Datei in `Verified`, `Same` oder `Deleting`:
//!    - `set_file_state(Deleting)`.
//!    - Quelle prüfen: fehlt sie, ist sie schon gelöscht (`Deleted`). Weicht ihr Stempel von `JobFile::stamp` ab:
//!      `Kept` mit „Quelle wurde nach dem Kopieren geändert“ (Regel 3). Fehlt das ganze Laufwerk: Pause.
//!    - Ziel prüfen: endgültiger Name existiert, Größe stimmt, Datei-ID gleich `dst_file_id`. Sonst Pause mit
//!      „Kopie am Ziel fehlt oder wurde verändert“, nichts wird gelöscht. Fortsetzen kopiert sie neu (Schritt 0).
//!    - `remove_file`. `InUse` oder `AccessDenied`: `Kept` mit Meldung. Sonst `Deleted`.
//!    - Danach leere Ordner unterhalb der Quelle und die Quelle selbst mit `remove_empty_dir` entfernen, tiefste
//!      zuerst. `NotEmpty` ist kein Fehler.
//! 6. `Done`. Gibt es Dateien in `Kept` oder `Skipped`, nennt die Meldung ihre Zahl.
//!
//! # Ablauf beim Aufräumen (`Recycle`)
//!
//! 1. **Vergleichen**: Je Datei mit Zwilling in `Pending`: beide Bereiche mit `hash_uncached` lesen. Gleich:
//!    `record_confirmed`. Verschieden oder Zwilling fehlt: `Kept`. Dateien ohne Zwilling bleiben `Pending`.
//! 2. **Papierkorb** (`Deleting`): Vorher noch einmal `recycle_bin` prüfen wie beim Planen. Dann je Datei in
//!    `Pending`, `Confirmed` oder `Recycling`: `set_file_state(Recycling)`; fehlt die Datei schon: `Recycled`;
//!    Stempel geändert, oder Zwilling fehlt oder sein Stempel weicht vom gemerkten ab: `Kept`; sonst `recycle`.
//!    `Destroyed`: Datei `Deleted`, sofort Pause mit „endgültig“. Sonst `Recycled`.
//!
//! # Fehler, Abbrechen und Absturz
//!
//! - `FsErrorKind::Crashed`: sofort mit `Err` zurück, **nichts** mehr ins Buch schreiben.
//! - Andere Fehler der Platte (`DiskFull`, `DeviceGone`, `NotFound` am Ziel, Lesefehler): Pause mit deutscher
//!   Meldung, `Ok(JobState::Paused)`. Eine eigene halbe Zwischendatei wird vorher entfernt, wenn das geht.
//! - Fehler beim Schreiben ins Buch: sofort mit `Err` zurück, nichts mehr auf der Platte tun.
//! - Abbrechen (`cancel` gesetzt, geprüft vor jeder Datei und über `Tick` in jedem Block): Vor dem Löschen geht der
//!   Auftrag in `Cancelling` und räumt auf wie [`discard_job`]. Beim Löschen hört er auf, löscht nichts mehr und
//!   endet mit `Cancelled` und einer Meldung, wie viele Quellen schon gelöscht sind. Beim Aufräumen hört er auf.
//! - Ein Auftrag in `Paused` setzt dort fort, wo die Dateien stehen. `Cancelling` führt das Abbrechen zu Ende.

mod import;
mod sort;

use crate::ArchiveError;
use crate::fs::{EntryKind, FileStamp, Fs, FsError, FsErrorKind, Hash, RecycleOutcome};
use crate::journal::{FileState, Job, JobFile, JobId, JobKind, JobState, Journal};
use crate::manifest::{self, ReadmeInfo};
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Versuche je Datei, wenn die zurückgelesene Prüfsumme abweicht.
pub const COPY_ATTEMPTS: u32 = 2;

/// Zwischenname einer Kopie im Zielordner, mit dem Kennzeichen des Auftrags ([`manifest::job_tag`]).
pub fn part_name(file_name: &str, job: JobId, created_ms: i64) -> String {
    format!("{file_name}.part-{}", manifest::job_tag(job, created_ms))
}

/// Fortschritt für die Oberfläche.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub job: JobId,
    pub state: JobState,
    pub files_done: u32,
    pub files_total: u32,
    /// Gelesene und geschriebene Bytes der aktuellen Phase (beim Kopieren zählt jede Datei doppelt: kopieren und
    /// zurücklesen).
    pub bytes_done: u64,
    pub bytes_total: u64,
    /// Datei, an der gerade gearbeitet wird (`rel_path`).
    pub current: Option<String>,
}

impl Progress {
    /// Ein Auftrag räumt nach dem Abbrechen auf. Wie viel dabei zu tun ist, zählt niemand, deshalb ohne Zahlen.
    pub fn cancelling(job: JobId) -> Progress {
        Progress {
            job,
            state: JobState::Cancelling,
            files_done: 0,
            files_total: 0,
            bytes_done: 0,
            bytes_total: 0,
            current: None,
        }
    }
}

/// Führt einen Auftrag aus oder setzt ihn fort, bis er fertig ist, pausiert, auf den Nutzer wartet oder abgebrochen
/// ist. Liefert den Zustand am Ende. Aufträge in `Done`, `Cancelled` oder `Conflict` bleiben unverändert.
/// `now` liefert die Zeit in Millisekunden seit 1970 (Tests geben feste Werte).
pub fn run_job(
    fs: &dyn Fs,
    journal: &mut Journal,
    id: JobId,
    cancel: &AtomicBool,
    now: &dyn Fn() -> i64,
    progress: &mut dyn FnMut(&Progress),
) -> Result<JobState, ArchiveError> {
    let job = journal.job(id)?;
    match job.state {
        JobState::Done | JobState::Cancelled | JobState::Conflict => return Ok(job.state),
        JobState::Cancelling => {
            progress(&Progress::cancelling(id));
            return discard_job(fs, journal, id, now);
        }
        _ => {}
    }
    let files = journal.files(id)?;
    let mut runner = Runner::new(fs, journal, job, files, cancel, now, progress);
    let outcome = match runner.job.kind {
        JobKind::Move | JobKind::Copy | JobKind::Import => runner.transfer(),
        JobKind::Recycle => runner.recycle(),
        JobKind::Sort => runner.sort(),
    };
    runner.finish(outcome)
}

/// Nutzerentscheidung bei `Conflict`: Dateien in `Conflict` werden `Skipped` und bleiben an der Quelle, der Auftrag
/// kommt auf `Paused` und läuft mit [`run_job`] weiter. In jedem anderen Zustand `Invalid`.
pub fn skip_conflicts(journal: &mut Journal, id: JobId, now_ms: i64) -> Result<(), ArchiveError> {
    let job = journal.job(id)?;
    if job.state != JobState::Conflict {
        return Err(ArchiveError::Invalid("Dieser Auftrag wartet auf keine Entscheidung.".into()));
    }
    for file in journal.files(id)? {
        if file.state == FileState::Conflict {
            journal.set_file_state(
                id,
                file.seq,
                FileState::Skipped,
                Some("Am Ziel liegt eine andere Datei mit diesem Namen. Ausgelassen, die Quelle bleibt."),
            )?;
        }
    }
    journal.set_state(id, JobState::Paused, Some("Konflikte ausgelassen, bereit zum Fortsetzen."), now_ms)
}

/// Verwirft einen Auftrag, der nicht fertig ist: entfernt alles, was er selbst am Ziel angelegt hat, und endet mit
/// `Cancelled`. Fehlt das Ziel-Laufwerk, bleibt er in `Cancelling` und wird später zu Ende geführt.
///
/// - Nur erlaubt, solange keine Datei in `Deleting`, `Deleted`, `Recycling` oder `Recycled` steht; sonst `Invalid`
///   (dann bleibt nur Fortsetzen).
/// - `Copying`: eigene Zwischendatei löschen, falls vorhanden (Datei-ID wie gemerkt). Liegt unter `&target` schon die
///   eigene, umbenannte Kopie (Absturz nach `rename_new`), wird sie wie `Verified` behandelt. Sonst wieder `Pending`.
/// - `Verified` / `Removing`: `Removing`, dann die Kopie mit `remove_if_unchanged` löschen, aber nur, wenn der Stempel
///   gleich `dst_stamp` ist (ohne `dst_stamp`: Datei-ID, Größe und ungepufferte Prüfsumme) **und die Quelle
///   unverändert daliegt**. Sonst `Kept` mit Meldung, die Kopie bleibt: Fehlt die Quelle, ist sie vielleicht die
///   einzige (etwa wenn ein anderer Auftrag oder der Nutzer die Quelle inzwischen gelöscht hat). Danach `Removed`.
/// - `Same`, `Conflict`, `Skipped`, `Pending`: Am Ziel bleibt alles, wie es ist.
/// - Prüfsummenliste und Erklärung dieses Auftrags löschen, falls vorhanden und keine Datei `Kept` bleibt.
/// - Gemerkte Ordner (`dirs`) in umgekehrter Reihenfolge mit `remove_empty_dir` entfernen.
///
/// `Sort` legt stattdessen alles zurück (`run/sort.rs`), `Import` behält alles Geprüfte (`run/import.rs`).
pub fn discard_job(
    fs: &dyn Fs,
    journal: &mut Journal,
    id: JobId,
    now: &dyn Fn() -> i64,
) -> Result<JobState, ArchiveError> {
    let job = journal.job(id)?;
    if matches!(job.state, JobState::Done | JobState::Cancelled) {
        return Err(ArchiveError::Invalid(format!("Auftrag {id} ist schon abgeschlossen.")));
    }
    let files = journal.files(id)?;
    if matches!(job.kind, JobKind::Sort | JobKind::Import) {
        journal.set_state(id, JobState::Cancelling, None, now())?;
        return match job.kind {
            JobKind::Sort => sort::discard(fs, journal, &job, &files, now),
            _ => import::stop(fs, journal, &job, &files, now),
        };
    }
    if files.iter().any(|file| {
        matches!(file.state, FileState::Deleting | FileState::Deleted | FileState::Recycling | FileState::Recycled)
    }) {
        return Err(ArchiveError::Invalid(
            "Das Löschen hat schon begonnen. Dieser Auftrag lässt sich nur noch fortsetzen.".into(),
        ));
    }
    journal.set_state(id, JobState::Cancelling, None, now())?;
    if job.kind == JobKind::Recycle {
        journal.set_state(id, JobState::Cancelled, Some("Abgebrochen, nichts wurde in den Papierkorb gelegt."), now())?;
        return Ok(JobState::Cancelled);
    }

    let (Some(volume), Some(target_dir)) = (job.target_volume.as_deref(), job.target_dir.as_deref()) else {
        return Err(ArchiveError::Corrupt(format!("Auftrag {id} hat kein Ziel.")));
    };
    let Some(mount) = fs.mount_of(volume) else {
        journal.set_state(id, JobState::Cancelling, Some(MSG_DISCARD_DRIVE), now())?;
        return Ok(JobState::Cancelling);
    };
    // Ohne erreichbare Quelle lässt sich nicht prüfen, ob eine Kopie noch gebraucht wird: dann nichts entfernen.
    let Some(source_mount) = fs.mount_of(&job.source_volume) else {
        journal.set_state(id, JobState::Cancelling, Some(MSG_DISCARD_SOURCE_DRIVE), now())?;
        return Ok(JobState::Cancelling);
    };
    let source_root = join_rel(&source_mount, &job.source_dir);
    let target_root = join_rel(&mount, target_dir);
    let mut ctx = DiscardCtx {
        fs,
        journal,
        id,
        source_volume: &job.source_volume,
        source_mount: &source_mount,
        source_root,
        target_volume: volume,
        target_mount: &mount,
        now,
    };
    // Bereits früher auf `Kept` gesetzte Dateien mitzählen, damit ein zweiter Lauf nach Absturz Liste und Meldung hält.
    let mut kept = u32::try_from(files.iter().filter(|file| file.state == FileState::Kept).count()).unwrap_or(u32::MAX);

    for file in &files {
        let target = join_rel(&target_root, &file.rel_path);
        match file.state {
            FileState::Copying => {
                let part = part_path(&target, id, job.created_ms);
                let part_found = match ctx.fs.probe(&part) {
                    Ok(kind) => kind,
                    Err(error) => return ctx.pause_target(error),
                };
                let part_is_ours = match part_found {
                    Some(EntryKind::File(stamp)) => file.dst_file_id.is_none_or(|own| own == stamp.file_id),
                    _ => false,
                };
                if part_is_ours {
                    if file.dst_file_id.is_some() {
                        ctx.journal.clear_part(id, file.seq)?;
                    }
                    match ctx.fs.remove_file(&part) {
                        Ok(()) => {}
                        Err(error) if error.kind == FsErrorKind::NotFound => {
                            if !ctx.target_drive_ok() {
                                return ctx.pause_missing_target_drive();
                            }
                        }
                        Err(error) => return ctx.pause_target(error),
                    }
                    ctx.journal.set_file_state(id, file.seq, FileState::Pending, None)?;
                } else if let Some(own_id) = file.dst_file_id {
                    // Absturz nach `rename_new` vor `record_verified`: Die eigene Kopie liegt schon unter `&target`.
                    match ctx.fs.probe(&target) {
                        Ok(Some(EntryKind::File(stamp))) if stamp.file_id == own_id => {
                            if let Some(state) = ctx.discard_verified(file, &target, &mut kept)? {
                                return Ok(state);
                            }
                        }
                        Ok(None) => {
                            if !ctx.target_drive_ok() {
                                return ctx.pause_missing_target_drive();
                            }
                            ctx.journal.clear_part(id, file.seq)?;
                            ctx.journal.set_file_state(id, file.seq, FileState::Pending, None)?;
                        }
                        Ok(_) => {
                            ctx.journal.clear_part(id, file.seq)?;
                            ctx.journal.set_file_state(id, file.seq, FileState::Pending, None)?;
                        }
                        Err(error) => return ctx.pause_target(error),
                    }
                } else {
                    if part_found.is_none() && !ctx.target_drive_ok() {
                        return ctx.pause_missing_target_drive();
                    }
                    ctx.journal.set_file_state(id, file.seq, FileState::Pending, None)?;
                }
            }
            FileState::Verified | FileState::Removing => {
                if let Some(state) = ctx.discard_verified(file, &target, &mut kept)? {
                    return Ok(state);
                }
            }
            _ => {}
        }
    }

    // Die Liste nennt bleibende Kopien noch; dann bleibt sie, damit das Archiv verständlich bleibt.
    if kept == 0 {
        for name in
            [manifest::checksum_file_name(id, job.created_ms), manifest::readme_file_name(id, job.created_ms)]
        {
            if let Err(error) = remove_if_file(ctx.fs, &target_root.join(name)) {
                return ctx.pause_target(error);
            }
        }
        if !ctx.target_drive_ok() {
            return ctx.pause_missing_target_drive();
        }
    }

    for rel_dir in ctx.journal.dirs(id)?.iter().rev() {
        if let Err(error) = ctx.fs.remove_empty_dir(&join_rel(&mount, rel_dir))
            && error.kind == FsErrorKind::Crashed
        {
            return Err(error.into());
        }
    }

    let message = if kept == 0 {
        "Abgebrochen. Am Ziel ist nichts mehr von diesem Auftrag.".to_string()
    } else {
        format!(
            "Abgebrochen. {} am Ziel {}, weil Quelle oder Kopie sich inzwischen geändert haben. Siehe Liste.",
            count_text(kept, "Kopie", "Kopien"),
            if kept == 1 { "bleibt" } else { "bleiben" }
        )
    };
    ctx.journal.set_state(id, JobState::Cancelled, Some(&message), (ctx.now)())?;
    Ok(JobState::Cancelled)
}

const MSG_SOURCE_DRIVE: &str =
    "Das Laufwerk der Quelle ist nicht erreichbar. Schließe es an und setze den Auftrag fort.";
const MSG_TARGET_DRIVE: &str =
    "Das Laufwerk des Ziels ist nicht erreichbar. Schließe es an und setze den Auftrag fort.";
const MSG_TWIN_DRIVE: &str =
    "Das Laufwerk mit den Vergleichsdateien ist nicht erreichbar. Schließe es an und setze den Auftrag fort.";
const MSG_DISCARD_DRIVE: &str =
    "Das Laufwerk des Ziels ist nicht erreichbar. Das Abbrechen geht weiter, sobald es wieder angeschlossen ist.";
const MSG_DISCARD_SOURCE_DRIVE: &str = "Das Laufwerk der Quelle ist nicht erreichbar. Ohne Quelle entfernt die App \
     keine Kopie, das Abbrechen geht weiter, sobald es wieder angeschlossen ist.";
const MSG_SAME_FILE: &str = "Quelle und Ziel sind dieselbe Datei, vermutlich über eine Verknüpfung im Pfad. Die \
     App verschiebt nichts und löscht nichts. Bitte ein anderes Ziel wählen.";
const MSG_TWIN_SAME_FILE: &str =
    "Die Vergleichsdatei ist dieselbe Datei (über eine Verknüpfung), die Datei bleibt.";

struct DiscardCtx<'a> {
    fs: &'a dyn Fs,
    journal: &'a mut Journal,
    id: JobId,
    source_volume: &'a str,
    source_mount: &'a Path,
    source_root: PathBuf,
    target_volume: &'a str,
    target_mount: &'a Path,
    now: &'a dyn Fn() -> i64,
}

impl DiscardCtx<'_> {
    fn target_drive_ok(&self) -> bool {
        self.fs.mount_of(self.target_volume).as_deref() == Some(self.target_mount)
    }

    fn source_drive_ok(&self) -> bool {
        self.fs.mount_of(self.source_volume).as_deref() == Some(self.source_mount)
    }

    fn pause_missing_target_drive(&mut self) -> Result<JobState, ArchiveError> {
        self.journal.set_state(self.id, JobState::Cancelling, Some(MSG_DISCARD_DRIVE), (self.now)())?;
        Ok(JobState::Cancelling)
    }

    fn pause_missing_source_drive(&mut self) -> Result<JobState, ArchiveError> {
        self.journal.set_state(self.id, JobState::Cancelling, Some(MSG_DISCARD_SOURCE_DRIVE), (self.now)())?;
        Ok(JobState::Cancelling)
    }

    /// Fehler beim Verwerfen: Absturz sofort weiterreichen, sonst bleibt der Auftrag in `Cancelling`.
    fn pause(
        &mut self,
        volume: &str,
        mount: &Path,
        drive_message: &str,
        error: FsError,
    ) -> Result<JobState, ArchiveError> {
        if error.kind == FsErrorKind::Crashed {
            return Err(error.into());
        }
        let message = if self.fs.mount_of(volume).as_deref() != Some(mount) {
            drive_message.to_string()
        } else {
            format!("{} Das Abbrechen geht beim nächsten Versuch weiter.", error.message)
        };
        self.journal.set_state(self.id, JobState::Cancelling, Some(&message), (self.now)())?;
        Ok(JobState::Cancelling)
    }

    fn pause_target(&mut self, error: FsError) -> Result<JobState, ArchiveError> {
        let volume = self.target_volume;
        let mount = self.target_mount;
        self.pause(volume, mount, MSG_DISCARD_DRIVE, error)
    }

    fn pause_source(&mut self, error: FsError) -> Result<JobState, ArchiveError> {
        let volume = self.source_volume;
        let mount = self.source_mount;
        self.pause(volume, mount, MSG_DISCARD_SOURCE_DRIVE, error)
    }

    fn keep(&mut self, seq: u32, kept: &mut u32, message: &str) -> Result<(), ArchiveError> {
        *kept = kept.saturating_add(1);
        self.journal.set_file_state(self.id, seq, FileState::Kept, Some(message))
    }

    /// Entfernt eine eigene geprüfte oder bereits umbenannte Kopie am Ziel, nur bei unveränderter Quelle und
    /// unveränderter Kopie (`remove_if_unchanged`). `Some(Cancelling)` bricht die Schleife zum Pausieren ab.
    fn discard_verified(
        &mut self,
        file: &JobFile,
        target: &Path,
        kept: &mut u32,
    ) -> Result<Option<JobState>, ArchiveError> {
        if file.state != FileState::Removing {
            self.journal.set_file_state(self.id, file.seq, FileState::Removing, None)?;
        }
        let source = join_rel(&self.source_root, &file.rel_path);
        let source_intact = match self.fs.probe(&source) {
            Ok(Some(EntryKind::File(stamp))) => stamp == file.stamp,
            Ok(_) => false,
            Err(error) => return self.pause_source(error).map(Some),
        };
        if !source_intact && !self.source_drive_ok() {
            return self.pause_missing_source_drive().map(Some);
        }
        let found = match self.fs.probe(target) {
            Ok(None) => {
                if !self.target_drive_ok() {
                    return self.pause_missing_target_drive().map(Some);
                }
                self.journal.set_file_state(self.id, file.seq, FileState::Removed, None)?;
                return Ok(None);
            }
            Ok(Some(EntryKind::File(stamp))) => stamp,
            Ok(Some(_)) => {
                self.keep(file.seq, kept, "Die Kopie am Ziel wurde inzwischen verändert und bleibt.")?;
                return Ok(None);
            }
            Err(error) => return self.pause_target(error).map(Some),
        };
        if !source_intact {
            self.keep(file.seq, kept, "Die Quelle fehlt oder wurde geändert. Die geprüfte Kopie am Ziel bleibt.")?;
            return Ok(None);
        }
        let expected_stamp = if let Some(dst_stamp) = file.dst_stamp {
            if found != dst_stamp {
                self.keep(file.seq, kept, "Die Kopie am Ziel wurde inzwischen verändert und bleibt.")?;
                return Ok(None);
            }
            dst_stamp
        } else {
            if Some(found.file_id) != file.dst_file_id || found.size != file.stamp.size {
                self.keep(file.seq, kept, "Die Kopie am Ziel wurde inzwischen verändert und bleibt.")?;
                return Ok(None);
            }
            // Älterer Auftrag ohne `dst_stamp` oder Absturz nach `rename_new` vor `record_verified`:
            // Prüfsumme ungepuffert nachrechnen, bevor etwas entfernt wird.
            let expected_hash = match file.hash {
                Some(hash) => hash,
                None => match self.fs.hash_uncached(&source, 0, None, &mut |_| true) {
                    Ok((src_hash, src_stamp)) if src_stamp == file.stamp => src_hash,
                    Ok(_) => {
                        self.keep(
                            file.seq,
                            kept,
                            "Die Quelle fehlt oder wurde geändert. Die geprüfte Kopie am Ziel bleibt.",
                        )?;
                        return Ok(None);
                    }
                    Err(error) if error.kind == FsErrorKind::NotFound => {
                        if !self.source_drive_ok() {
                            return self.pause_missing_source_drive().map(Some);
                        }
                        self.keep(
                            file.seq,
                            kept,
                            "Die Quelle fehlt oder wurde geändert. Die geprüfte Kopie am Ziel bleibt.",
                        )?;
                        return Ok(None);
                    }
                    Err(error) => return self.pause_source(error).map(Some),
                },
            };
            let (dst_hash, checked_stamp) = match self.fs.hash_uncached(target, 0, None, &mut |_| true) {
                Ok(result) => result,
                Err(error) if error.kind == FsErrorKind::NotFound => {
                    if !self.target_drive_ok() {
                        return self.pause_missing_target_drive().map(Some);
                    }
                    self.journal.set_file_state(self.id, file.seq, FileState::Removed, None)?;
                    return Ok(None);
                }
                Err(error) => return self.pause_target(error).map(Some),
            };
            if dst_hash != expected_hash
                || checked_stamp.file_id != found.file_id
                || checked_stamp.size != file.stamp.size
            {
                self.keep(file.seq, kept, "Die Kopie am Ziel wurde inzwischen verändert und bleibt.")?;
                return Ok(None);
            }
            checked_stamp
        };

        match self.fs.remove_if_unchanged(target, &expected_stamp) {
            Ok(true) => {
                self.journal.set_file_state(self.id, file.seq, FileState::Removed, None)?;
            }
            Ok(false) => {
                self.keep(file.seq, kept, "Die Kopie am Ziel wurde inzwischen verändert und bleibt.")?;
            }
            Err(error) if error.kind == FsErrorKind::NotFound => {
                if !self.target_drive_ok() {
                    return self.pause_missing_target_drive().map(Some);
                }
                self.journal.set_file_state(self.id, file.seq, FileState::Removed, None)?;
            }
            Err(error) => return self.pause_target(error).map(Some),
        }
        Ok(None)
    }
}

/// Löscht eine Datei, falls es sie gibt. Nur für eigene Dateien des Auftrags.
fn remove_if_file(fs: &dyn Fs, path: &Path) -> Result<(), FsError> {
    match fs.probe(path)? {
        Some(EntryKind::File(_)) => match fs.remove_file(path) {
            Err(error) if error.kind != FsErrorKind::NotFound => Err(error),
            _ => Ok(()),
        },
        _ => Ok(()),
    }
}

/// Warum ein Lauf vorzeitig endet.
enum Halt {
    /// Absturz (nur `FakeFs`) oder Fehler im Buch: sofort zurück, nichts mehr schreiben.
    Abort(ArchiveError),
    Pause(String),
    Conflict(String),
    Cancel,
    /// Auftrag beenden, ohne etwas zu verwerfen (`Cancelled` mit Meldung). Nur wenn Fortsetzen gefährlich wäre.
    Stop(String),
}

impl From<ArchiveError> for Halt {
    fn from(error: ArchiveError) -> Halt {
        Halt::Abort(error)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Compare,
    Copy,
    Delete,
    Move,
}

struct Reporter<'a> {
    sink: &'a mut dyn FnMut(&Progress),
    progress: Progress,
}

impl Reporter<'_> {
    fn emit(&mut self) {
        (self.sink)(&self.progress);
    }

    fn bytes(&mut self, bytes: u64) {
        self.progress.bytes_done = self.progress.bytes_done.saturating_add(bytes);
        self.emit();
    }
}

struct Runner<'a> {
    fs: &'a dyn Fs,
    journal: &'a mut Journal,
    job: Job,
    files: Vec<JobFile>,
    cancel: &'a AtomicBool,
    now: &'a dyn Fn() -> i64,
    report: Reporter<'a>,
    phase: Phase,
    source_mount: PathBuf,
    source_root: PathBuf,
    target_mount: Option<PathBuf>,
    target_root: Option<PathBuf>,
    /// Zielordner (relativ zum Laufwerk, klein geschrieben), die in diesem Lauf schon geprüft sind.
    known_dirs: HashSet<String>,
}

impl<'a> Runner<'a> {
    fn new(
        fs: &'a dyn Fs,
        journal: &'a mut Journal,
        job: Job,
        files: Vec<JobFile>,
        cancel: &'a AtomicBool,
        now: &'a dyn Fn() -> i64,
        sink: &'a mut dyn FnMut(&Progress),
    ) -> Runner<'a> {
        let progress = Progress {
            job: job.id,
            state: job.state,
            files_done: 0,
            files_total: 0,
            bytes_done: 0,
            bytes_total: 0,
            current: None,
        };
        Runner {
            fs,
            journal,
            job,
            files,
            cancel,
            now,
            report: Reporter { sink, progress },
            phase: Phase::Compare,
            source_mount: PathBuf::new(),
            source_root: PathBuf::new(),
            target_mount: None,
            target_root: None,
            known_dirs: HashSet::new(),
        }
    }

    /// Schreibt das Ende eines Laufs ins Buch.
    fn finish(self, outcome: Result<JobState, Halt>) -> Result<JobState, ArchiveError> {
        let id = self.job.id;
        let halt = match outcome {
            Ok(state) => return Ok(state),
            Err(halt) => halt,
        };
        let Runner { fs, journal, job, files, now, phase, report, .. } = self;
        match halt {
            Halt::Abort(error) => Err(error),
            Halt::Pause(message) => {
                journal.set_state(id, JobState::Paused, Some(&message), now())?;
                Ok(JobState::Paused)
            }
            Halt::Conflict(message) => {
                journal.set_state(id, JobState::Conflict, Some(&message), now())?;
                Ok(JobState::Conflict)
            }
            Halt::Stop(message) => {
                journal.set_state(id, JobState::Cancelled, Some(&message), now())?;
                Ok(JobState::Cancelled)
            }
            Halt::Cancel => match (job.kind, phase) {
                (JobKind::Recycle, _) => {
                    let done = files.iter().filter(|file| file.state == FileState::Recycled).count();
                    let message = format!(
                        "Abgebrochen. {} schon im Papierkorb.",
                        count_text(u32::try_from(done).unwrap_or(u32::MAX), "Datei liegt", "Dateien liegen")
                    );
                    journal.set_state(id, JobState::Cancelled, Some(&message), now())?;
                    Ok(JobState::Cancelled)
                }
                // Auch beim Vergleichen oder Kopieren, wenn ein fortgesetzter Auftrag schon Quellen gelöscht hat:
                // Dann gibt es nichts mehr zu verwerfen, die Kopien bleiben.
                (JobKind::Move, phase)
                    if phase == Phase::Delete
                        || files.iter().any(|file| matches!(file.state, FileState::Deleting | FileState::Deleted)) =>
                {
                    let deleted = files.iter().filter(|file| file.state == FileState::Deleted).count() as u32;
                    let total = files
                        .iter()
                        .filter(|file| !matches!(file.state, FileState::Skipped | FileState::Conflict))
                        .count() as u32;
                    let message = format!(
                        "Abgebrochen beim Löschen: {deleted} von {} sind an der Quelle gelöscht. Die übrigen \
                         liegen jetzt an der Quelle und am Ziel.",
                        count_text(total, "Datei", "Dateien")
                    );
                    journal.set_state(id, JobState::Cancelled, Some(&message), now())?;
                    Ok(JobState::Cancelled)
                }
                _ => {
                    (report.sink)(&Progress::cancelling(id));
                    discard_job(fs, journal, id, now)
                }
            },
        }
    }

    // ---- Archivieren und Zurückholen ----

    fn transfer(&mut self) -> Result<JobState, Halt> {
        let resumed = self.job.state != JobState::Planned;
        self.resolve()?;
        if self.job.kind == JobKind::Import {
            self.check_device()?;
        }
        if resumed {
            self.repair_targets()?;
        }
        self.compare()?;
        self.copy()?;
        if self.job.write_manifest {
            self.write_manifest()?;
        }
        if self.job.kind == JobKind::Move {
            self.delete()?;
            self.remove_empty_source_dirs()?;
        }
        let message = self.done_message();
        self.set_state(JobState::Done, Some(&message))?;
        Ok(JobState::Done)
    }

    /// Was dem Nutzer fehlt, wenn die Quelle nicht erreichbar ist.
    fn source_message(&self) -> &'static str {
        if self.job.kind == JobKind::Import { import::MSG_DEVICE } else { MSG_SOURCE_DRIVE }
    }

    fn resolve(&mut self) -> Result<(), Halt> {
        let source_mount = self
            .fs
            .mount_of(&self.job.source_volume)
            .ok_or_else(|| Halt::Pause(self.source_message().into()))?;
        self.source_root = join_rel(&source_mount, &self.job.source_dir);
        self.source_mount = source_mount;
        if self.job.kind != JobKind::Recycle {
            let (Some(volume), Some(dir)) = (self.job.target_volume.clone(), self.job.target_dir.clone()) else {
                return Err(Halt::Abort(ArchiveError::Corrupt(format!("Auftrag {} hat kein Ziel.", self.job.id))));
            };
            let mount = self.fs.mount_of(&volume).ok_or_else(|| Halt::Pause(MSG_TARGET_DRIVE.into()))?;
            self.target_root = Some(join_rel(&mount, &dir));
            self.target_mount = Some(mount);
        }
        Ok(())
    }

    /// Ein Import darf sich nicht an einem fremden Seestar abarbeiten: Dort fehlt alles, und er wäre „fertig“, ohne je
    /// etwas geholt zu haben. Mindestens eine der offenen Aufnahmen muss da sein.
    fn check_device(&mut self) -> Result<(), Halt> {
        let open: Vec<usize> = (0..self.files.len())
            .filter(|&index| matches!(self.files[index].state, FileState::Pending | FileState::Copying))
            .collect();
        for &index in &open {
            match self.fs.probe(&self.source_path(index)) {
                Ok(Some(_)) => return Ok(()),
                Ok(None) => {}
                Err(error) => return Err(self.fail(error)),
            }
        }
        // Kopien, die schon unter ihrem endgültigen Namen liegen, brauchen das Gerät nicht mehr.
        if open.iter().all(|&index| self.files[index].dst_file_id.is_some()) {
            return Ok(());
        }
        Err(self.missing(format!(
            "Auf dem angeschlossenen Teleskop liegt keine der übrigen Aufnahmen mehr ({}). Schließe das richtige an und \
             setze den Import fort, oder verwirf ihn. Was schon geholt ist, bleibt.",
            self.source_root.display()
        )))
    }

    /// `None`, wenn Quelle und Ziel noch unter denselben Buchstaben eingehängt sind, sonst die Meldung.
    fn drives_changed(&self) -> Option<&'static str> {
        if self.fs.mount_of(&self.job.source_volume).as_deref() != Some(self.source_mount.as_path()) {
            return Some(self.source_message());
        }
        if let (Some(volume), Some(mount)) = (self.job.target_volume.as_deref(), self.target_mount.as_deref())
            && self.fs.mount_of(volume).as_deref() != Some(mount)
        {
            return Some(MSG_TARGET_DRIVE);
        }
        None
    }

    /// Etwas fehlt, das da sein müsste: anhalten, mit dem wahren Grund, falls ein Laufwerk weg ist.
    fn missing(&self, message: String) -> Halt {
        Halt::Pause(self.drives_changed().map_or(message, str::to_owned))
    }

    /// Übersetzt einen Fehler der Platte in das Ende des Laufs.
    fn fail(&self, error: FsError) -> Halt {
        match error.kind {
            FsErrorKind::Crashed => Halt::Abort(error.into()),
            FsErrorKind::Cancelled => Halt::Cancel,
            FsErrorKind::DiskFull => Halt::Pause(format!(
                "Am Ziel ist die Platte voll. Schaffe Platz und setze den Auftrag fort. ({})",
                error.message
            )),
            // Ein abgezogenes Laufwerk zeigt sich je nach Moment als „fehlt“, „nicht erreichbar“ oder als Lesefehler.
            kind => match self.drives_changed() {
                Some(message) => Halt::Pause(message.into()),
                None if kind == FsErrorKind::DeviceGone => Halt::Pause(format!(
                    "Ein Laufwerk ist nicht erreichbar. Schließe es an und setze den Auftrag fort. ({})",
                    error.message
                )),
                None => Halt::Pause(format!("{} Der Auftrag ist angehalten.", error.message)),
            },
        }
    }

    /// Vergisst die gemerkte Datei-ID der eigenen Zwischendatei im Buch und im Speicher.
    fn clear_part(&mut self, index: usize) -> Result<(), Halt> {
        self.journal.clear_part(self.job.id, self.files[index].seq)?;
        self.files[index].dst_file_id = None;
        self.files[index].dst_stamp = None;
        Ok(())
    }

    /// Entfernt die eigene Zwischendatei nach einem Fehlversuch oder einem späten Namenskonflikt.
    /// Prüft vorher die Datei-ID und vergisst sie vor dem Löschen im Buch (Befunde F2 und R1).
    fn remove_own_part(&mut self, index: usize, part: &Path) -> Result<(), Halt> {
        let own_id = self.files[index].dst_file_id;
        match self.fs.probe(part) {
            Ok(None) => {
                if own_id.is_some() {
                    self.clear_part(index)?;
                }
                Ok(())
            }
            Ok(Some(EntryKind::File(found))) if own_id.is_none_or(|own| own == found.file_id) => {
                if own_id.is_some() {
                    self.clear_part(index)?;
                }
                match self.fs.remove_file(part) {
                    Ok(()) => Ok(()),
                    Err(error) if error.kind == FsErrorKind::NotFound => Ok(()),
                    Err(error) => Err(self.fail(error)),
                }
            }
            Ok(Some(_)) => Err(Halt::Pause(format!(
                "Am Ziel liegt schon eine fremde Datei {}. Der Auftrag rührt sie nicht an.",
                part.display()
            ))),
            Err(error) => Err(self.fail(error)),
        }
    }

    /// Wie [`Runner::fail`], entfernt vorher aber die eigene halbe Zwischendatei (außer bei Absturz,
    /// `AlreadyExists` oder fremder Datei-ID).
    fn fail_with_part(&mut self, index: usize, error: FsError, part: &Path) -> Halt {
        if error.kind == FsErrorKind::Crashed {
            return Halt::Abort(error.into());
        }
        if error.kind != FsErrorKind::AlreadyExists {
            let own_id = self.files[index].dst_file_id;
            match self.fs.probe(part) {
                Ok(None) => {
                    if own_id.is_some()
                        && let Err(db_err) = self.clear_part(index)
                    {
                        return db_err;
                    }
                }
                Ok(Some(EntryKind::File(found))) if own_id.is_none_or(|own| own == found.file_id) => {
                    if own_id.is_some()
                        && let Err(db_err) = self.clear_part(index)
                    {
                        return db_err;
                    }
                    if let Err(cleanup) = self.fs.remove_file(part)
                        && cleanup.kind == FsErrorKind::Crashed
                    {
                        return Halt::Abort(cleanup.into());
                    }
                }
                Ok(Some(_)) => {}
                Err(cleanup) if cleanup.kind == FsErrorKind::Crashed => return Halt::Abort(cleanup.into()),
                Err(_) => {}
            }
        }
        self.fail(error)
    }

    /// Wie [`Runner::fail`], entfernt vorher eine eigene halbe Manifestdatei (außer bei Absturz oder `AlreadyExists`).
    fn fail_manifest(&self, error: FsError, path: &Path) -> Halt {
        if error.kind == FsErrorKind::Crashed {
            return Halt::Abort(error.into());
        }
        if error.kind != FsErrorKind::AlreadyExists
            && let Err(cleanup) = remove_if_file(self.fs, path)
            && cleanup.kind == FsErrorKind::Crashed
        {
            return Halt::Abort(cleanup.into());
        }
        self.fail(error)
    }

    fn check_cancel(&self) -> Result<(), Halt> {
        if self.cancel.load(Ordering::Relaxed) { Err(Halt::Cancel) } else { Ok(()) }
    }

    fn set_state(&mut self, state: JobState, message: Option<&str>) -> Result<(), Halt> {
        self.journal.set_state(self.job.id, state, message, (self.now)())?;
        self.job.state = state;
        self.job.message = message.map(str::to_owned);
        Ok(())
    }

    fn set_file(&mut self, index: usize, state: FileState, message: Option<&str>) -> Result<(), Halt> {
        let seq = self.files[index].seq;
        self.journal.set_file_state(self.job.id, seq, state, message)?;
        self.files[index].state = state;
        self.files[index].message = message.map(str::to_owned);
        Ok(())
    }

    fn source_path(&self, index: usize) -> PathBuf {
        join_rel(&self.source_root, &self.files[index].rel_path)
    }

    fn target_path(&self, index: usize) -> PathBuf {
        join_rel(self.target_root.as_deref().unwrap_or(Path::new("")), &self.files[index].rel_path)
    }

    fn start_phase(&mut self, phase: Phase, files_total: usize, bytes_total: u64) {
        self.phase = phase;
        self.report.progress = Progress {
            job: self.job.id,
            state: self.job.state,
            files_done: 0,
            files_total: u32::try_from(files_total).unwrap_or(u32::MAX),
            bytes_done: 0,
            bytes_total,
            current: None,
        };
        self.report.emit();
    }

    fn begin_file(&mut self, index: usize) {
        self.report.progress.current = Some(self.files[index].rel_path.clone());
        self.report.emit();
    }

    fn end_file(&mut self) {
        self.report.progress.files_done = self.report.progress.files_done.saturating_add(1);
        self.report.emit();
    }

    fn hash(&mut self, path: &Path, offset: u64, len: Option<u64>) -> Result<(Hash, FileStamp), FsError> {
        let fs = self.fs;
        let cancel = self.cancel;
        let report = &mut self.report;
        fs.hash_uncached(path, offset, len, &mut |bytes| {
            report.bytes(bytes);
            !cancel.load(Ordering::Relaxed)
        })
    }

    fn copy_file(&mut self, source: &Path, part: &Path) -> Result<(Hash, FileStamp), FsError> {
        let fs = self.fs;
        let cancel = self.cancel;
        let report = &mut self.report;
        fs.copy_new(source, part, &mut |bytes| {
            report.bytes(bytes);
            !cancel.load(Ordering::Relaxed)
        })
    }

    /// Schritt 0: Kopien, die seit dem letzten Lauf verschwunden oder ersetzt sind, werden neu angelegt, solange die
    /// Quelle unverändert da ist. Sonst kümmert sich bei `Move` das Löschen darum (Pause oder `Kept`); bei `Copy`
    /// gibt es keine Löschphase, daher wird die Datei als `Skipped` mit Meldung vermerkt.
    fn repair_targets(&mut self) -> Result<(), Halt> {
        if self.job.kind == JobKind::Recycle {
            return Ok(());
        }
        for index in 0..self.files.len() {
            if !matches!(self.files[index].state, FileState::Verified | FileState::Same | FileState::Deleting) {
                continue;
            }
            if self.verify_copy(index)? {
                continue;
            }
            if let Some(message) = self.drives_changed() {
                return Err(Halt::Pause(message.into()));
            }
            let keeps_source = matches!(self.job.kind, JobKind::Copy | JobKind::Import);
            match self.fs.probe(&self.source_path(index)) {
                Ok(Some(EntryKind::File(stamp))) if self.source_unchanged(index, &stamp) => {
                    self.set_file(
                        index,
                        FileState::Pending,
                        Some("Die Kopie am Ziel fehlte oder war verändert, sie wird neu verglichen."),
                    )?;
                }
                Ok(None) if keeps_source => {
                    if let Some(message) = self.drives_changed() {
                        return Err(Halt::Pause(message.into()));
                    }
                    self.set_file(
                        index,
                        FileState::Skipped,
                        Some("Die Kopie am Ziel fehlte oder war verändert, und die Quelle fehlt inzwischen."),
                    )?;
                }
                Ok(Some(_)) if keeps_source => {
                    self.set_file(
                        index,
                        FileState::Skipped,
                        Some("Die Kopie am Ziel fehlte oder war verändert, und die Quelle wurde inzwischen geändert."),
                    )?;
                }
                Ok(_) => {}
                Err(error) => return Err(self.fail(error)),
            }
        }
        Ok(())
    }

    /// Ist die Datei an der Quelle noch die, die geplant oder zuletzt gelesen wurde?
    fn source_unchanged(&self, index: usize, found: &FileStamp) -> bool {
        let expected = &self.files[index].stamp;
        if self.job.kind == JobKind::Import { import::same_source(found, expected) } else { found == expected }
    }

    /// Am Ziel liegt etwas anderes unter diesem Namen (Regel 4). Der Auftrag fragt den Nutzer, ein Import lässt nur
    /// diese Datei aus.
    fn name_taken(&mut self, index: usize, message: &str) -> Result<(), Halt> {
        let state = if self.job.kind == JobKind::Import { FileState::Skipped } else { FileState::Conflict };
        self.set_file(index, state, Some(message))
    }

    /// Liegt die geprüfte Kopie noch unverändert am Ziel? Gleicht ihr Stempel dem beim Prüfen gemerkten, ja. Sind
    /// nur Größe und Datei-ID gleich, wird sie ungepuffert neu gelesen und mit der Prüfsumme verglichen.
    fn verify_copy(&mut self, index: usize) -> Result<bool, Halt> {
        let target = self.target_path(index);
        let found = match self.fs.probe(&target) {
            Ok(Some(EntryKind::File(stamp))) => stamp,
            Ok(_) => return Ok(false),
            Err(error) => return Err(self.fail(error)),
        };
        let file = &self.files[index];
        if file.dst_stamp == Some(found) {
            return Ok(true);
        }
        let Some(expected) = file.hash else {
            return Ok(false);
        };
        if found.size != file.stamp.size || Some(found.file_id) != file.dst_file_id {
            return Ok(false);
        }
        let (hash, stamp) = self.hash(&target, 0, None).map_err(|error| self.fail(error))?;
        if hash != expected || stamp.file_id != found.file_id {
            return Ok(false);
        }
        self.journal.update_target(self.job.id, self.files[index].seq, stamp)?;
        self.files[index].dst_stamp = Some(stamp);
        Ok(true)
    }

    /// Merkt das Ergebnis eines Vergleichs bzw. einer fertigen Kopie: Prüfsumme und beide Stempel.
    fn record_match(
        &mut self,
        index: usize,
        state: FileState,
        hash: Hash,
        source: FileStamp,
        target: FileStamp,
    ) -> Result<(), Halt> {
        let seq = self.files[index].seq;
        if state == FileState::Verified {
            self.journal.record_verified(self.job.id, seq, hash, source, target)?;
        } else {
            self.journal.record_same(self.job.id, seq, hash, source, target)?;
        }
        let file = &mut self.files[index];
        file.state = state;
        file.hash = Some(hash);
        file.stamp = source;
        file.dst_file_id = Some(target.file_id);
        file.dst_stamp = Some(target);
        file.message = None;
        Ok(())
    }

    /// Prüft über `same_file`, ob zwei Pfade auf dieselbe Datei zeigen (Verknüpfung, Abzweigung).
    fn is_alias(&self, a: &Path, b: &Path) -> Result<bool, Halt> {
        self.fs.same_file(a, b).map_err(|error| self.fail(error))
    }

    /// Dieselbe Datei unter zwei Pfaden (Verknüpfung, Abzweigung) darf nie als Kopie gelten (Befund R1).
    fn refuse_alias(&self, source: &Path, target: &Path) -> Result<(), Halt> {
        if self.is_alias(source, target)? {
            Err(Halt::Pause(MSG_SAME_FILE.into()))
        } else {
            Ok(())
        }
    }

    /// Schritt 1: gleichnamige Dateien am Ziel vergleichen (Regel 4).
    fn compare(&mut self) -> Result<(), Halt> {
        let todo: Vec<usize> =
            (0..self.files.len()).filter(|&index| self.files[index].state == FileState::Pending).collect();
        if !todo.is_empty() {
            self.set_state(JobState::Comparing, None)?;
            self.start_phase(Phase::Compare, todo.len(), 0);
            for index in todo {
                self.check_cancel()?;
                self.begin_file(index);
                match self.fs.probe(&self.target_path(index)) {
                    Ok(None) => {}
                    Ok(Some(EntryKind::File(_))) => self.compare_existing(index, false)?,
                    Ok(Some(_)) => self.name_taken(index, MSG_DIR_AT_TARGET)?,
                    Err(error) => return Err(self.fail(error)),
                }
                self.end_file();
            }
        }
        let conflicts: Vec<&str> = self
            .files
            .iter()
            .filter(|file| file.state == FileState::Conflict)
            .map(|file| file.rel_path.as_str())
            .collect();
        if conflicts.is_empty() { Ok(()) } else { Err(Halt::Conflict(conflict_message(&conflicts))) }
    }

    /// Vergleicht Quelle und vorhandene Datei am Ziel. `ours`: Die Datei am Ziel ist die eigene, schon umbenannte
    /// Kopie eines abgestürzten Laufs (ihre Datei-ID steht im Buch).
    fn compare_existing(&mut self, index: usize, ours: bool) -> Result<(), Halt> {
        let source = self.source_path(index);
        let target = self.target_path(index);
        self.refuse_alias(&source, &target)?;
        let (source_hash, source_stamp) = match self.hash(&source, 0, None) {
            Ok(result) => result,
            Err(error) if error.kind == FsErrorKind::NotFound && self.drives_changed().is_none() => {
                if ours && self.job.kind != JobKind::Move {
                    // Umbenannt wird erst nach bestandener Prüfung. Die eigene Kopie ist also gut, auch ohne Quelle.
                    let (hash, stamp) = self.hash(&target, 0, None).map_err(|error| self.fail(error))?;
                    let source_stamp = self.files[index].stamp;
                    if stamp.size == source_stamp.size {
                        return self.record_match(index, FileState::Verified, hash, source_stamp, stamp);
                    }
                }
                return self.set_file(index, FileState::Skipped, Some("Die Quelle fehlt inzwischen."));
            }
            Err(error) => return Err(self.fail(error)),
        };
        let (target_hash, target_stamp) = self.hash(&target, 0, None).map_err(|error| self.fail(error))?;
        if source_hash != target_hash {
            return self.name_taken(index, MSG_OTHER_AT_TARGET);
        }
        let state = if ours { FileState::Verified } else { FileState::Same };
        self.record_match(index, state, source_hash, source_stamp, target_stamp)
    }

    /// Schritt 2: kopieren, zurücklesen, umbenennen.
    fn copy(&mut self) -> Result<(), Halt> {
        let todo: Vec<usize> = (0..self.files.len())
            .filter(|&index| matches!(self.files[index].state, FileState::Pending | FileState::Copying))
            .collect();
        if todo.is_empty() {
            return Ok(());
        }
        let bytes: u64 = todo.iter().map(|&index| self.files[index].stamp.size.saturating_mul(2)).sum();
        self.set_state(JobState::Copying, None)?;
        self.start_phase(Phase::Copy, todo.len(), bytes);
        for index in todo {
            self.check_cancel()?;
            self.begin_file(index);
            self.copy_one(index)?;
            self.end_file();
        }
        Ok(())
    }

    fn copy_one(&mut self, index: usize) -> Result<(), Halt> {
        let source = self.source_path(index);
        let target = self.target_path(index);
        let part = part_path(&target, self.job.id, self.job.created_ms);
        let resumed = self.files[index].state == FileState::Copying;
        // Datei-ID der eigenen Zwischendatei bzw. Kopie, sobald sie angelegt war (Umbenennen behält sie).
        let own_id = self.files[index].dst_file_id;

        match self.fs.probe(&part) {
            Ok(None) => {}
            Ok(Some(EntryKind::File(found))) if resumed && own_id.is_none_or(|own| own == found.file_id) => {
                // Erst im Buch vergessen, dann löschen: Ein Absturz danach blockiert weder Fortsetzen noch Verwerfen.
                if own_id.is_some() {
                    self.clear_part(index)?;
                }
                if let Err(error) = self.fs.remove_file(&part)
                    && error.kind != FsErrorKind::NotFound
                {
                    return Err(self.fail(error));
                }
            }
            Ok(Some(_)) => {
                return Err(Halt::Pause(format!(
                    "Am Ziel liegt schon eine fremde Datei {}. Der Auftrag rührt sie nicht an.",
                    part.display()
                )));
            }
            Err(error) => return Err(self.fail(error)),
        }

        match self.fs.probe(&target) {
            Ok(None) => {}
            Ok(Some(EntryKind::File(found))) => {
                self.compare_existing(index, resumed && own_id == Some(found.file_id))?;
                return self.conflict_if_needed(index);
            }
            Ok(Some(_)) => {
                self.name_taken(index, MSG_DIR_AT_TARGET)?;
                return self.conflict_if_needed(index);
            }
            Err(error) => return Err(self.fail(error)),
        }
        if self.job.kind == JobKind::Import {
            match self.fs.probe(&source) {
                Ok(Some(EntryKind::File(found))) if self.source_unchanged(index, &found) => {}
                Ok(Some(_)) => {
                    let message = "Die Aufnahme auf dem Teleskop hat sich seit dem Planen geändert.";
                    return self.set_file(index, FileState::Skipped, Some(message));
                }
                // Vor dem Anlegen der Ordner, sonst bliebe ein leerer Projektordner zurück.
                Ok(None) => {
                    if let Some(message) = self.drives_changed() {
                        return Err(Halt::Pause(message.into()));
                    }
                    let message = "Die Aufnahme liegt nicht mehr auf dem Teleskop.";
                    return self.set_file(index, FileState::Skipped, Some(message));
                }
                Err(error) => return Err(self.fail(error)),
            }
        }

        self.ensure_dirs(index)?;
        if !resumed {
            self.set_file(index, FileState::Copying, None)?;
        }
        // Veraltete ID (z. B. nach gelöschter `.part`-Datei oder aus `repair_targets`) vor dem neuen Versuch löschen.
        if self.files[index].dst_file_id.is_some() {
            self.clear_part(index)?;
        }

        let mut attempt = 0u32;
        let (hash, stamp, part_id, part_stamp) = loop {
            attempt += 1;
            let (hash, stamp) = match self.copy_file(&source, &part) {
                Ok(result) => result,
                Err(error) if error.kind == FsErrorKind::AlreadyExists => {
                    // Eine fremde Datei mit diesem Namen entstand erst nach dem vorherigen Prüfen: weder löschen
                    // noch in `Copying` stehen lassen, sonst hielte der nächste Lauf sie ohne ID für die eigene.
                    self.set_file(index, FileState::Pending, None)?;
                    return Err(Halt::Pause(format!(
                        "Am Ziel liegt schon eine fremde Datei {}. Der Auftrag rührt sie nicht an.",
                        part.display()
                    )));
                }
                Err(error) if error.kind == FsErrorKind::NotFound && self.drives_changed().is_none() => {
                    // `copy_new` öffnet erst die Quelle und legt danach die Zwischendatei an; fremde Dateien bleiben.
                    match self.fs.probe(&source) {
                        Ok(None) => {
                            return self.set_file(index, FileState::Skipped, Some("Die Quelle fehlt inzwischen."));
                        }
                        Ok(_) => return Err(self.fail(error)),
                        Err(probe_error) => return Err(self.fail(probe_error)),
                    }
                }
                Err(error) => return Err(self.fail_with_part(index, error, &part)),
            };
            let part_id = match self.fs.probe(&part) {
                Ok(Some(EntryKind::File(found))) => found.file_id,
                Ok(_) => {
                    return Err(self.missing(format!(
                        "Die Zwischendatei {} fehlt gleich nach dem Kopieren. Der Auftrag ist angehalten.",
                        part.display()
                    )));
                }
                Err(error) => return Err(self.fail_with_part(index, error, &part)),
            };
            self.journal.record_part(self.job.id, self.files[index].seq, part_id)?;
            self.files[index].dst_file_id = Some(part_id);
            self.files[index].dst_stamp = None;
            let (back, part_stamp) = match self.hash(&part, 0, None) {
                Ok(result) => result,
                Err(error) => return Err(self.fail_with_part(index, error, &part)),
            };
            if part_stamp.file_id != part_id || part_stamp.size != stamp.size {
                return Err(Halt::Pause(format!(
                    "Die Zwischendatei {} wurde beim Zurücklesen ersetzt oder verändert. Der Auftrag ist angehalten.",
                    part.display()
                )));
            }
            if back == hash {
                break (hash, stamp, part_id, part_stamp);
            }
            self.remove_own_part(index, &part)?;
            if attempt >= COPY_ATTEMPTS {
                return Err(Halt::Pause(format!(
                    "Die Kopie von {} stimmt nach dem Zurücklesen nicht mit der Quelle überein (Prüfsumme), auch \
                     nicht beim zweiten Versuch. Bitte die Zielplatte prüfen. Die Quelle ist unverändert.",
                    self.files[index].rel_path
                )));
            }
        };

        match self.fs.rename_new(&part, &target) {
            Ok(()) => {}
            Err(error) if error.kind == FsErrorKind::AlreadyExists => {
                return self.late_arrival(index, &part, hash, stamp);
            }
            Err(error) => return Err(self.fail_with_part(index, error, &part)),
        }
        let copy = match self.fs.probe(&target) {
            Ok(Some(EntryKind::File(copy))) => copy,
            Ok(_) => {
                return Err(self.missing(format!(
                    "Die Kopie {} ist nach dem Umbenennen nicht zu finden. Der Auftrag ist angehalten.",
                    target.display()
                )));
            }
            Err(error) => return Err(self.fail(error)),
        };
        if copy.file_id != part_id || copy.size != stamp.size || copy.modified != part_stamp.modified {
            return Err(Halt::Pause(format!(
                "Die Kopie am Ziel wurde gleich nach dem Umbenennen ersetzt oder verändert: {}. Der Auftrag ist \
                 angehalten.",
                self.files[index].rel_path
            )));
        }
        self.record_match(index, FileState::Verified, hash, stamp, copy)
    }

    /// Beim Umbenennen war der endgültige Name plötzlich belegt.
    fn late_arrival(&mut self, index: usize, part: &Path, hash: Hash, stamp: FileStamp) -> Result<(), Halt> {
        let target = self.target_path(index);
        self.remove_own_part(index, part)?;
        self.refuse_alias(&self.source_path(index), &target)?;
        let found = self.hash(&target, 0, None).map_err(|error| self.fail(error))?;
        if found.0 != hash {
            self.name_taken(index, MSG_OTHER_AT_TARGET)?;
            return self.conflict_if_needed(index);
        }
        self.record_match(index, FileState::Same, hash, stamp, found.1)
    }

    fn conflict_if_needed(&self, index: usize) -> Result<(), Halt> {
        if self.files[index].state == FileState::Conflict {
            Err(Halt::Conflict(conflict_message(&[self.files[index].rel_path.as_str()])))
        } else {
            Ok(())
        }
    }

    /// Legt fehlende Zielordner von oben nach unten an, jeden erst nach seinem Eintrag im Buch.
    fn ensure_dirs(&mut self, index: usize) -> Result<(), Halt> {
        let Some(mount) = self.target_mount.clone() else {
            return Err(Halt::Abort(ArchiveError::Corrupt(format!("Auftrag {} hat kein Ziel.", self.job.id))));
        };
        let mut parts: Vec<String> =
            split_rel(self.job.target_dir.as_deref().unwrap_or_default()).map(str::to_owned).collect();
        let rel_parts: Vec<&str> = split_rel(&self.files[index].rel_path).collect();
        if let Some((_, parents)) = rel_parts.split_last() {
            parts.extend(parents.iter().map(|part| (*part).to_owned()));
        }
        let mut rel = String::new();
        for part in parts {
            if !rel.is_empty() {
                rel.push('\\');
            }
            rel.push_str(&part);
            let key = rel.to_lowercase();
            if self.known_dirs.contains(&key) {
                continue;
            }
            let dir = join_rel(&mount, &rel);
            match self.fs.probe(&dir) {
                Ok(Some(EntryKind::Dir)) => {}
                Ok(None) => {
                    // Ohne Laufwerk sieht jeder Ordner fehlend aus. Er gälte sonst als selbst angelegt und könnte beim
                    // Verwerfen gelöscht werden (unabhängige Prüfung 33, B2).
                    if let Some(message) = self.drives_changed() {
                        return Err(Halt::Pause(message.into()));
                    }
                    self.journal.add_dir(self.job.id, &rel)?;
                    match self.fs.create_dir(&dir) {
                        Ok(()) => {}
                        Err(error) if error.kind == FsErrorKind::AlreadyExists => {}
                        Err(error) => return Err(self.fail(error)),
                    }
                }
                Ok(Some(_)) => {
                    return Err(Halt::Pause(format!(
                        "Am Ziel liegt eine Datei {}, wo ein Ordner hingehört. Der Auftrag ist angehalten.",
                        dir.display()
                    )));
                }
                Err(error) => return Err(self.fail(error)),
            }
            self.known_dirs.insert(key);
        }
        Ok(())
    }

    /// Schritt 3: Prüfsummenliste und Erklärung (Regel 7).
    fn write_manifest(&mut self) -> Result<(), Halt> {
        let present: Vec<usize> = (0..self.files.len())
            .filter(|&index| {
                let file = &self.files[index];
                file.hash.is_some()
                    && file.dst_file_id.is_some()
                    && matches!(
                        file.state,
                        FileState::Verified
                            | FileState::Same
                            | FileState::Deleting
                            | FileState::Deleted
                            | FileState::Kept
                    )
            })
            .collect();
        if present.is_empty() {
            return Ok(());
        }
        let entries: Vec<(String, Hash)> = present
            .iter()
            .filter_map(|&index| {
                let file = &self.files[index];
                file.hash.map(|hash| (file.rel_path.replace('\\', "/"), hash))
            })
            .collect();
        let bytes: u64 = present.iter().map(|&index| self.files[index].stamp.size).sum();
        let info = ReadmeInfo {
            job: self.job.id,
            created_ms: self.job.created_ms,
            when_ms: (self.now)(),
            source: self.source_root.display().to_string(),
            files: u32::try_from(entries.len()).unwrap_or(u32::MAX),
            bytes,
        };
        let Some(dir) = self.target_root.clone() else {
            return Err(Halt::Abort(ArchiveError::Corrupt(format!("Auftrag {} hat kein Ziel.", self.job.id))));
        };
        let documents = [
            (dir.join(manifest::checksum_file_name(self.job.id, self.job.created_ms)), manifest::checksum_text(&entries)),
            (dir.join(manifest::readme_file_name(self.job.id, self.job.created_ms)), manifest::readme_text(&info)),
        ];
        for (path, text) in documents {
            if let Err(error) = remove_if_file(self.fs, &path) {
                return Err(self.fail(error));
            }
            if let Err(error) = self.fs.write_new(&path, &text) {
                return Err(self.fail_manifest(error, &path));
            }
        }
        Ok(())
    }

    /// Schritt 5: Quellen löschen, deren Kopie geprüft am Ziel liegt (Regeln 2 und 3).
    fn delete(&mut self) -> Result<(), Halt> {
        let todo: Vec<usize> = (0..self.files.len())
            .filter(|&index| {
                matches!(self.files[index].state, FileState::Verified | FileState::Same | FileState::Deleting)
            })
            .collect();
        let bytes: u64 = todo.iter().map(|&index| self.files[index].stamp.size).sum();
        self.set_state(JobState::Deleting, None)?;
        self.start_phase(Phase::Delete, todo.len(), bytes);
        for index in todo {
            self.check_cancel()?;
            self.begin_file(index);
            self.delete_one(index)?;
            let size = self.files[index].stamp.size;
            self.report.progress.bytes_done = self.report.progress.bytes_done.saturating_add(size);
            self.end_file();
        }
        Ok(())
    }

    fn delete_one(&mut self, index: usize) -> Result<(), Halt> {
        let was_deleting = self.files[index].state == FileState::Deleting;
        if !was_deleting {
            self.set_file(index, FileState::Deleting, None)?;
        }
        let source = self.source_path(index);
        let expected = self.files[index].stamp;

        match self.fs.probe(&source) {
            Ok(None) => {
                if let Some(message) = self.drives_changed() {
                    return Err(Halt::Pause(message.into()));
                }
                // Erfolg nur, wenn die geprüfte Kopie noch da ist. Sonst laut melden statt still „archiviert“.
                if !self.verify_copy(index)? {
                    return Err(Halt::Pause(format!(
                        "Die Quelle von {} fehlt, und die geprüfte Kopie am Ziel fehlt auch oder wurde verändert. \
                         Bitte die Datei auf beiden Laufwerken suchen.",
                        self.files[index].rel_path
                    )));
                }
                let note = if was_deleting { None } else { Some("Die Quelle war schon gelöscht.") };
                return self.set_file(index, FileState::Deleted, note);
            }
            Ok(Some(EntryKind::File(stamp))) if stamp == expected => {}
            Ok(Some(EntryKind::File(_))) => {
                return self.set_file(
                    index,
                    FileState::Kept,
                    Some("Die Quelle wurde nach dem Kopieren geändert und bleibt. Am Ziel liegt der alte Stand."),
                );
            }
            Ok(Some(_)) => {
                return self.set_file(index, FileState::Kept, Some("An der Stelle der Quelle liegt jetzt ein Ordner."));
            }
            Err(error) => return Err(self.fail(error)),
        }

        // Regel 1 zum Zeitpunkt des Löschens: Die Kopie muss noch genau die geprüfte sein (Befund R2).
        if !self.verify_copy(index)? {
            if let Some(message) = self.drives_changed() {
                return Err(Halt::Pause(message.into()));
            }
            return Err(Halt::Pause(format!(
                "Die Kopie am Ziel fehlt oder wurde verändert: {}. Die Quelle bleibt. Beim Fortsetzen wird neu \
                 verglichen.",
                self.files[index].rel_path
            )));
        }

        match self.fs.remove_if_unchanged(&source, &expected) {
            Ok(true) => self.set_file(index, FileState::Deleted, None),
            Ok(false) => self.set_file(
                index,
                FileState::Kept,
                Some("Die Quelle wurde nach dem Kopieren geändert und bleibt. Am Ziel liegt der alte Stand."),
            ),
            Err(error) if error.kind == FsErrorKind::InUse => self.set_file(
                index,
                FileState::Kept,
                Some("Die Quelle ist in Benutzung (ein anderes Programm hat sie geöffnet) und bleibt."),
            ),
            Err(error) if error.kind == FsErrorKind::AccessDenied => self.set_file(
                index,
                FileState::Kept,
                Some("Windows verweigert das Löschen der Quelle (schreibgeschützt?). Sie bleibt."),
            ),
            Err(error) if error.kind == FsErrorKind::NotFound && self.drives_changed().is_none() => {
                self.set_file(index, FileState::Deleted, None)
            }
            Err(error) => Err(self.fail(error)),
        }
    }

    /// Leere Ordner unterhalb der Quelle und die Quelle selbst entfernen, tiefste zuerst.
    fn remove_empty_source_dirs(&mut self) -> Result<(), Halt> {
        let root = self.source_root.clone();
        let mut dirs = Vec::new();
        let mut pending = vec![root.clone()];
        while let Some(dir) = pending.pop() {
            match self.fs.list_dir(&dir) {
                Ok(entries) => {
                    for entry in entries {
                        if entry.kind == EntryKind::Dir {
                            let child = dir.join(&entry.name);
                            dirs.push(child.clone());
                            pending.push(child);
                        }
                    }
                }
                Err(error) if error.kind == FsErrorKind::Crashed => return Err(Halt::Abort(error.into())),
                Err(_) => {}
            }
        }
        dirs.sort_by_key(|dir| std::cmp::Reverse(dir.components().count()));
        dirs.push(root);
        for dir in dirs {
            if let Err(error) = self.fs.remove_empty_dir(&dir)
                && error.kind == FsErrorKind::Crashed
            {
                return Err(Halt::Abort(error.into()));
            }
        }
        Ok(())
    }

    fn done_message(&self) -> String {
        let count = |states: &[FileState]| {
            u32::try_from(self.files.iter().filter(|file| states.contains(&file.state)).count()).unwrap_or(u32::MAX)
        };
        let bytes = |states: &[FileState]| -> u64 {
            self.files.iter().filter(|file| states.contains(&file.state)).map(|file| file.stamp.size).sum()
        };
        let (done, done_bytes, verb) = match self.job.kind {
            JobKind::Move => (count(&[FileState::Deleted]), bytes(&[FileState::Deleted]), "archiviert"),
            JobKind::Copy => (
                count(&[FileState::Verified, FileState::Same]),
                bytes(&[FileState::Verified, FileState::Same]),
                "kopiert",
            ),
            JobKind::Import => (
                count(&[FileState::Verified, FileState::Same]),
                bytes(&[FileState::Verified, FileState::Same]),
                "vom Teleskop geholt und geprüft",
            ),
            JobKind::Recycle => (count(&[FileState::Recycled]), bytes(&[FileState::Recycled]), "im Papierkorb"),
            JobKind::Sort => (count(&[FileState::Moved]), bytes(&[FileState::Moved]), "verschoben"),
        };
        let mut message = format!("Fertig: {} {verb} ({}).", count_text(done, "Datei", "Dateien"), gb(done_bytes));
        let left = count(&[FileState::Kept, FileState::Skipped]);
        if left > 0 {
            let rest = match (self.job.kind, left) {
                (JobKind::Copy | JobKind::Import, 1) => "wurde nicht kopiert",
                (JobKind::Copy | JobKind::Import, _) => "wurden nicht kopiert",
                (_, 1) => "bleibt an ihrem Platz",
                _ => "bleiben an ihrem Platz",
            };
            message.push_str(&format!(" {} {rest}, siehe Liste.", count_text(left, "Datei", "Dateien")));
        }
        message
    }

    // ---- Aufräumen ----

    fn recycle(&mut self) -> Result<JobState, Halt> {
        self.resolve()?;
        let todo: Vec<usize> = (0..self.files.len())
            .filter(|&index| self.files[index].state == FileState::Pending && self.files[index].twin.is_some())
            .collect();
        if !todo.is_empty() {
            self.set_state(JobState::Comparing, None)?;
            self.start_phase(Phase::Compare, todo.len(), 0);
            for index in todo {
                self.check_cancel()?;
                self.begin_file(index);
                self.confirm_twin(index)?;
                self.end_file();
            }
        }

        let remaining: Vec<usize> = (0..self.files.len())
            .filter(|&index| {
                let file = &self.files[index];
                matches!(file.state, FileState::Confirmed | FileState::Recycling)
                    || (file.state == FileState::Pending && file.twin.is_none())
            })
            .collect();
        if !remaining.is_empty() {
            let bin = self.fs.recycle_bin(&self.job.source_volume).map_err(|error| self.fail(error))?;
            let remaining_bytes: u64 =
                remaining.iter().fold(0u64, |acc, &index| acc.saturating_add(self.files[index].stamp.size));
            // Beim Fortsetzen zählt auch mit, was dieser Auftrag schon in den Papierkorb gelegt hat, damit er seine
            // eigenen früheren Dateien nicht wieder hinausdrängt.
            let already_recycled: u64 = self
                .files
                .iter()
                .filter(|file| file.state == FileState::Recycled)
                .fold(0u64, |acc, file| acc.saturating_add(file.stamp.size));
            let total = remaining_bytes.saturating_add(already_recycled);
            let largest = remaining.iter().map(|&index| self.files[index].stamp.size).max().unwrap_or(0);
            if bin.nuke_on_delete {
                return Err(Halt::Pause(
                    "Der Papierkorb ist für dieses Laufwerk abgeschaltet. Windows würde endgültig löschen, deshalb \
                     räumt die App nicht auf."
                        .into(),
                ));
            }
            if total > bin.max_bytes || largest > bin.max_bytes {
                return Err(Halt::Pause(format!(
                    "Die Dateien ({}) sind größer als der Papierkorb ({}). Windows würde sie endgültig löschen, \
                     deshalb räumt die App nicht auf.",
                    gb(total),
                    gb(bin.max_bytes)
                )));
            }
            self.set_state(JobState::Deleting, None)?;
            self.start_phase(Phase::Delete, remaining.len(), remaining_bytes);
            for index in remaining {
                self.check_cancel()?;
                self.begin_file(index);
                self.recycle_one(index)?;
                let size = self.files[index].stamp.size;
                self.report.progress.bytes_done = self.report.progress.bytes_done.saturating_add(size);
                self.end_file();
            }
        }
        self.remove_empty_rejected_dirs()?;
        let message = self.done_message();
        self.set_state(JobState::Done, Some(&message))?;
        Ok(JobState::Done)
    }

    /// Ein Ordner `aussortiert`, aus dem alles in den Papierkorb ging, soll nicht leer stehen bleiben.
    fn remove_empty_rejected_dirs(&self) -> Result<(), Halt> {
        let dirs: HashSet<&str> = self
            .files
            .iter()
            .filter(|file| file.state == FileState::Recycled)
            .filter_map(|file| file.rel_path.rfind('\\').map(|index| &file.rel_path[..index]))
            .filter(|dir| sort::is_rejected_dir(dir))
            .collect();
        for dir in dirs {
            if let Err(error) = sort::remove_if_only_own_files(self.fs, &join_rel(&self.source_mount, dir))
                && error.kind == FsErrorKind::Crashed
            {
                return Err(Halt::Abort(error.into()));
            }
        }
        Ok(())
    }

    fn twin_path(&self, index: usize) -> Result<Option<PathBuf>, Halt> {
        let Some(twin) = &self.files[index].twin else {
            return Ok(None);
        };
        let mount = self.fs.mount_of(&twin.volume).ok_or_else(|| Halt::Pause(MSG_TWIN_DRIVE.into()))?;
        Ok(Some(join_rel(&mount, &twin.path)))
    }

    /// Zwilling vergleichen (Regel 9).
    fn confirm_twin(&mut self, index: usize) -> Result<(), Halt> {
        let Some(twin) = self.files[index].twin.clone() else {
            return Ok(());
        };
        let Some(twin_path) = self.twin_path(index)? else {
            return Ok(());
        };
        let path = self.source_path(index);
        if self.is_alias(&path, &twin_path)? {
            return self.set_file(index, FileState::Kept, Some(MSG_TWIN_SAME_FILE));
        }
        let (own_hash, own_stamp) = match self.hash(&path, twin.range.0, Some(twin.range.1)) {
            Ok(result) => result,
            Err(error) if error.kind == FsErrorKind::NotFound && self.drives_changed().is_none() => {
                return self.set_file(index, FileState::Recycled, Some("Die Datei war schon weg."));
            }
            Err(error) => return Err(self.fail(error)),
        };
        let (twin_hash, twin_stamp) = match self.hash(&twin_path, twin.twin_range.0, Some(twin.twin_range.1)) {
            Ok(result) => result,
            Err(error)
                if error.kind == FsErrorKind::NotFound
                    && self.fs.mount_of(&twin.volume).is_some_and(|mount| twin_path.starts_with(mount)) =>
            {
                return self.set_file(index, FileState::Kept, Some("Die Vergleichsdatei fehlt, die Datei bleibt."));
            }
            Err(error) => return Err(self.fail(error)),
        };
        if eq_volume(&self.job.source_volume, &twin.volume) && own_stamp.file_id == twin_stamp.file_id {
            return self.set_file(index, FileState::Kept, Some(MSG_TWIN_SAME_FILE));
        }
        if own_hash != twin_hash {
            return self.set_file(
                index,
                FileState::Kept,
                Some("Die Vergleichsdatei ist nicht gleich, die Datei bleibt."),
            );
        }
        self.journal.record_confirmed(self.job.id, self.files[index].seq, own_stamp, twin_stamp)?;
        let file = &mut self.files[index];
        file.state = FileState::Confirmed;
        file.stamp = own_stamp;
        if let Some(twin) = file.twin.as_mut() {
            twin.stamp = Some(twin_stamp);
        }
        file.message = None;
        Ok(())
    }

    fn recycle_one(&mut self, index: usize) -> Result<(), Halt> {
        let was_recycling = self.files[index].state == FileState::Recycling;
        if !was_recycling {
            self.set_file(index, FileState::Recycling, None)?;
        }
        let path = self.source_path(index);
        match self.fs.probe(&path) {
            Ok(None) => {
                if let Some(message) = self.drives_changed() {
                    return Err(Halt::Pause(message.into()));
                }
                let note = if was_recycling {
                    "Die Datei ist weg. Ob sie im Papierkorb liegt, ließ sich nach der Unterbrechung nicht mehr \
                     feststellen, bitte dort nachsehen."
                } else {
                    "Die Datei war schon weg."
                };
                return self.set_file(index, FileState::Recycled, Some(note));
            }
            Ok(Some(EntryKind::File(stamp))) if stamp == self.files[index].stamp => {}
            Ok(Some(_)) => {
                return self.set_file(index, FileState::Kept, Some("Die Datei wurde inzwischen geändert und bleibt."));
            }
            Err(error) => return Err(self.fail(error)),
        }

        if let Some(twin) = self.files[index].twin.clone() {
            let Some(expected) = twin.stamp else {
                return self.set_file(index, FileState::Kept, Some("Die Vergleichsdatei wurde nicht geprüft."));
            };
            let Some(twin_path) = self.twin_path(index)? else {
                return Ok(());
            };
            match self.fs.probe(&twin_path) {
                Ok(Some(EntryKind::File(stamp))) if stamp == expected => {}
                Ok(_) => {
                    if !self.fs.mount_of(&twin.volume).is_some_and(|mount| twin_path.starts_with(mount)) {
                        return Err(Halt::Pause(MSG_TWIN_DRIVE.into()));
                    }
                    return self.set_file(
                        index,
                        FileState::Kept,
                        Some("Die Vergleichsdatei wurde inzwischen geändert oder entfernt, die Datei bleibt."),
                    );
                }
                Err(error) => return Err(self.fail(error)),
            }
            if self.is_alias(&path, &twin_path)?
                || (eq_volume(&self.job.source_volume, &twin.volume)
                    && self.files[index].stamp.file_id == expected.file_id)
            {
                return self.set_file(index, FileState::Kept, Some(MSG_TWIN_SAME_FILE));
            }
        }

        match self.fs.recycle(&path) {
            Ok(RecycleOutcome::InBin) => self.set_file(index, FileState::Recycled, None),
            Ok(RecycleOutcome::Destroyed) => {
                self.set_file(index, FileState::Deleted, Some("Windows hat die Datei endgültig gelöscht."))?;
                // Fortsetzen könnte jede weitere Datei kosten, solange die Ursache besteht: Der Auftrag endet hier.
                Err(Halt::Stop(format!(
                    "Windows hat {} endgültig gelöscht, statt sie in den Papierkorb zu legen. Das Aufräumen ist \
                     beendet, die übrigen Dateien bleiben. Bitte die Einstellungen des Papierkorbs prüfen.",
                    self.files[index].rel_path
                )))
            }
            Err(error) if error.kind == FsErrorKind::InUse => self.set_file(
                index,
                FileState::Kept,
                Some("Die Datei ist in Benutzung (ein anderes Programm hat sie geöffnet) und bleibt."),
            ),
            Err(error) => Err(self.fail(error)),
        }
    }
}

const MSG_DIR_AT_TARGET: &str = "Am Ziel liegt ein Ordner oder eine Verknüpfung mit diesem Namen.";
const MSG_OTHER_AT_TARGET: &str = "Am Ziel liegt eine andere Datei mit diesem Namen.";

fn conflict_message(names: &[&str]) -> String {
    let shown: Vec<&str> = names.iter().take(3).copied().collect();
    let more = if names.len() > shown.len() { format!(" und {} weitere", names.len() - shown.len()) } else { String::new() };
    format!(
        "Am Ziel {} mit anderem Inhalt: {}{more}. Auslassen oder abbrechen?",
        if names.len() == 1 { "liegt eine gleichnamige Datei" } else { "liegen gleichnamige Dateien" },
        shown.join(", ")
    )
}

/// `1 Datei`, `3 Dateien`.
fn count_text(count: u32, one: &str, many: &str) -> String {
    if count == 1 { format!("1 {one}") } else { format!("{count} {many}") }
}

fn gb(bytes: u64) -> String {
    crate::gb_text(bytes)
}

fn split_rel(rel: &str) -> impl Iterator<Item = &str> {
    rel.split(['\\', '/']).filter(|part| !part.is_empty())
}

fn join_rel(base: &Path, rel: &str) -> PathBuf {
    let mut path = base.to_path_buf();
    for part in split_rel(rel) {
        path.push(part);
    }
    path
}

fn eq_volume(a: &str, b: &str) -> bool {
    a.trim_end_matches('\\').eq_ignore_ascii_case(b.trim_end_matches('\\'))
}

fn part_path(target: &Path, job: JobId, created_ms: i64) -> PathBuf {
    let name = target.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    target.with_file_name(part_name(&name, job, created_ms))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers_format_and_join() {
        assert_eq!(gb(18_570_000_000), "17,29 GB");
        assert_eq!(gb(1_610_612_736), "1,50 GB");
        assert_eq!(gb(83_000_000), "80 MB");
        assert_eq!(gb(0), "0 MB");
        assert_eq!(count_text(1, "Datei", "Dateien"), "1 Datei");
        assert_eq!(count_text(3, "Datei", "Dateien"), "3 Dateien");
        assert_eq!(join_rel(Path::new(r"D:\"), r"Archiv\Sichel/lights"), PathBuf::from(r"D:\Archiv\Sichel\lights"));
        assert_eq!(join_rel(Path::new(r"D:\"), ""), PathBuf::from(r"D:\"));
        assert_eq!(
            part_path(Path::new(r"D:\a\L_1.fit"), 7, 1_797_085_800_000),
            PathBuf::from(r"D:\a\L_1.fit.part-7-20261212-143000")
        );
        assert!(conflict_message(&["a", "b", "c", "d"]).contains("1 weitere"));
        assert!(conflict_message(&["a"]).contains("eine gleichnamige Datei"));
    }
}
