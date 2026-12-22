//! Besonderheiten beim Import vom Seestar. Kopiert und geprüft wird wie beim Zurückholen ([`super`]), mit vier
//! Unterschieden:
//!
//! - **Das Gerät ist austauschbar angeschlossen.** Windows gibt ihm bei jedem Anschließen eine neue Kennung, der
//!   Aufrufer trägt sie vor dem Fortsetzen ein ([`crate::Journal::rebind_source`]). Auf exFAT ist `ChangeTime` immer 0,
//!   und die Datei-ID gilt nur für eine Verbindung. Quellen werden deshalb an Größe und Änderungszeit erkannt.
//! - **Namenskonflikte halten nicht an.** Liegt am Ziel eine andere Datei mit demselben Namen, wird nur diese eine
//!   ausgelassen und genannt. Auf dem Gerät bleibt sie ja liegen.
//! - **Abbrechen behält das Geprüfte** (Entscheidung des Nutzers vom 2026-12-16). Entfernt werden nur die eigene halbe
//!   Kopie und leere Ordner. Der nächste Import erkennt, was schon da ist. Dafür braucht es das Gerät nicht.
//! - **Gelöscht wird auf dem Gerät nie etwas.**

use super::{MSG_DISCARD_DRIVE, count_text, join_rel, part_path};
use crate::ArchiveError;
use crate::fs::{EntryKind, FileStamp, Fs, FsError, FsErrorKind};
use crate::journal::{FileState, Job, JobFile, JobState, Journal};

pub(super) const MSG_DEVICE: &str = "Das Teleskop ist nicht erreichbar. Schließe es per USB an und setze den Import fort. \
     Was schon geholt ist, bleibt.";

/// Dieselbe Datei auf dem Gerät, auch nach erneutem Anschließen. exFAT speichert Zeiten auf 10 ms, Windows liefert sie
/// für dieselbe Datei immer gleich.
pub(super) fn same_source(a: &FileStamp, b: &FileStamp) -> bool {
    a.size == b.size && a.modified == b.modified
}

/// Beendet einen Import: eigene halbe Kopie weg, alles Geprüfte bleibt. Fehlt das Ziel-Laufwerk, bleibt er in
/// `Cancelling` und wird später zu Ende geführt.
pub(super) fn stop(
    fs: &dyn Fs,
    journal: &mut Journal,
    job: &Job,
    files: &[JobFile],
    now: &dyn Fn() -> i64,
) -> Result<JobState, ArchiveError> {
    let id = job.id;
    let mount_now = || job.target_volume.as_deref().and_then(|volume| fs.mount_of(volume));
    let (Some(mount), Some(target_dir)) = (mount_now(), job.target_dir.as_deref()) else {
        journal.set_state(id, JobState::Cancelling, Some(MSG_DISCARD_DRIVE), now())?;
        return Ok(JobState::Cancelling);
    };
    let target_root = join_rel(&mount, target_dir);
    let mut fetched = files.iter().filter(|file| matches!(file.state, FileState::Verified | FileState::Same)).count();

    for file in files.iter().filter(|file| file.state == FileState::Copying) {
        let target = join_rel(&target_root, &file.rel_path);
        match finish_copying(fs, journal, job, file, &target, &|| mount_now().as_ref() == Some(&mount)) {
            Ok(true) => fetched += 1,
            Ok(false) => {}
            Err(Stop::Abort(error)) => return Err(error),
            Err(Stop::Fs(error)) if error.kind == FsErrorKind::Crashed => return Err(error.into()),
            Err(Stop::Fs(error)) => {
                let message = if mount_now().as_ref() == Some(&mount) {
                    format!("{} Das Abbrechen geht beim nächsten Versuch weiter.", error.message)
                } else {
                    MSG_DISCARD_DRIVE.to_string()
                };
                journal.set_state(id, JobState::Cancelling, Some(&message), now())?;
                return Ok(JobState::Cancelling);
            }
        }
    }
    // Nur leere Ordner verschwinden: `lights` und der Projektordner bleiben, sobald eine Aufnahme darin liegt.
    for rel_dir in journal.dirs(id)?.iter().rev() {
        if let Err(error) = fs.remove_empty_dir(&join_rel(&mount, rel_dir))
            && error.kind == FsErrorKind::Crashed
        {
            return Err(error.into());
        }
    }
    let fetched = u32::try_from(fetched).unwrap_or(u32::MAX);
    let message = if fetched == 0 {
        "Abgebrochen, keine Aufnahme geholt.".to_string()
    } else {
        format!(
            "Abgebrochen. {} von {} {} geholt und geprüft und {}. Der Rest kommt beim nächsten Import.",
            fetched,
            count_text(u32::try_from(files.len()).unwrap_or(u32::MAX), "Aufnahme", "Aufnahmen"),
            if fetched == 1 { "ist" } else { "sind" },
            if fetched == 1 { "bleibt" } else { "bleiben" },
        )
    };
    journal.set_state(id, JobState::Cancelled, Some(&message), now())?;
    Ok(JobState::Cancelled)
}

enum Stop {
    Abort(ArchiveError),
    Fs(FsError),
}

impl From<ArchiveError> for Stop {
    fn from(error: ArchiveError) -> Stop {
        Stop::Abort(error)
    }
}

impl From<FsError> for Stop {
    fn from(error: FsError) -> Stop {
        Stop::Fs(error)
    }
}

/// Eine Datei, bei der das Kopieren unterbrochen wurde. `true`: Sie lag schon geprüft unter ihrem endgültigen Namen.
fn finish_copying(
    fs: &dyn Fs,
    journal: &mut Journal,
    job: &Job,
    file: &JobFile,
    target: &std::path::Path,
    drive_ok: &dyn Fn() -> bool,
) -> Result<bool, Stop> {
    let part = part_path(target, job.id, job.created_ms);
    if let Some(EntryKind::File(found)) = fs.probe(&part)?
        && file.dst_file_id.is_none_or(|own| own == found.file_id)
    {
        if file.dst_file_id.is_some() {
            journal.clear_part(job.id, file.seq)?;
        }
        match fs.remove_file(&part) {
            Err(error) if error.kind != FsErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
        journal.set_file_state(job.id, file.seq, FileState::Pending, None)?;
        return Ok(false);
    }
    // Umbenannt wird erst nach bestandener Prüfung: Liegt die eigene Datei schon unter ihrem endgültigen Namen, ist sie
    // geprüft, auch wenn das Buch es wegen eines Absturzes noch nicht weiß.
    if let (Some(own), Some(EntryKind::File(found))) = (file.dst_file_id, fs.probe(target)?)
        && found.file_id == own
        && found.size == file.stamp.size
    {
        journal.set_file_state(job.id, file.seq, FileState::Verified, None)?;
        return Ok(true);
    }
    if !drive_ok() {
        // Ohne Laufwerk sieht es aus, als gäbe es keine halbe Kopie. Sie muss noch weg.
        let message = format!("{}: das Laufwerk ist nicht erreichbar", target.display());
        return Err(FsError::new(FsErrorKind::DeviceGone, target, message).into());
    }
    if file.dst_file_id.is_some() {
        journal.clear_part(job.id, file.seq)?;
    }
    journal.set_file_state(job.id, file.seq, FileState::Pending, None)?;
    Ok(false)
}
