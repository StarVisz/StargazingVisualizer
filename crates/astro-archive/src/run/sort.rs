//! Aufnahmen zwischen `lights` und `aussortiert` verschieben, rückgängig machen und abbrechen.
//!
//! Beide Ordner liegen auf demselben Laufwerk nebeneinander, deshalb wird nur umbenannt. Eine Datei liegt damit in jedem
//! Augenblick vollständig an genau einer der beiden Stellen, kopiert oder gelöscht wird nie. Erkannt wird sie an ihrer
//! Datei-ID, die NTFS beim Umbenennen behält.
//!
//! # Ablauf, je Datei in `Pending` oder `Moving`
//!
//! 1. Bei `Moving` (Absturz nach dem Umbenennen) zuerst am Ziel nachsehen: Liegt dort dieselbe Datei (gleiche ID, Größe
//!    und Änderungszeit), ist sie schon verschoben (`Moved`), egal was inzwischen an der Quelle liegt.
//!    Dann die Quelle prüfen. Fehlt sie: `Skipped`, auch wenn ein anderer sie schon ans Ziel gelegt hat, denn dann gehört
//!    sie nicht diesem Auftrag und kommt beim Rückgängigmachen nicht zurück. Geändert: `Kept`.
//! 2. Liegt am Ziel etwas mit diesem Namen: `Kept`, nichts wird überschrieben.
//! 3. Fehlende Zielordner anlegen (erst ins Buch, dann auf die Platte), `Moving` ins Buch, umbenennen.
//! 4. Am Ziel nachsehen, ob es dieselbe Datei ist, dann `Moved` mit ihrem Stempel.
//!
//! Danach werden die Prüfsummenlisten beider Ordner angepasst ([`crate::lists`]) und ein leer gewordener Ordner
//! `aussortiert` entfernt. `lights` bleibt immer, auch leer.
//!
//! Abbrechen und Verwerfen legen alles zurück ([`discard`]).

use super::{MSG_SOURCE_DRIVE, Phase, Runner, count_text, gb, join_rel, split_rel};
use crate::ArchiveError;
use crate::fs::{EntryKind, FileStamp, Fs, FsError, FsErrorKind};
use crate::journal::{FileState, Job, JobFile, JobId, JobState, Journal};
use crate::lists;
use crate::manifest::{self, is_own_file};
use crate::run::Halt;
use astro_index::model::FolderKind;
use astro_index::rules::classify_folder;
use std::path::{Path, PathBuf};

const MSG_TARGET_TAKEN: &str = "Am Ziel liegt schon etwas mit diesem Namen. Die Aufnahme bleibt, wo sie ist.";
const MSG_IN_USE: &str = "Ein anderes Programm hat die Datei geöffnet oder Windows verweigert den Zugriff. Sie bleibt.";

/// Geht ein Auftrag nach `aussortiert` (`true`) oder zurück nach `lights`?
pub(crate) fn sorts_out(job: &Job) -> bool {
    job.target_dir.as_deref().is_some_and(is_rejected_dir)
}

pub(super) fn is_rejected_dir(rel_dir: &str) -> bool {
    split_rel(rel_dir).last().is_some_and(|name| classify_folder(name) == FolderKind::Rejected)
}

/// Dieselbe Datei unter einem anderen Namen: Umbenennen ändert nur `changed`.
fn same_file(found: &FileStamp, expected: &FileStamp) -> bool {
    found.file_id == expected.file_id && found.size == expected.size && found.modified == expected.modified
}

impl Runner<'_> {
    pub(super) fn sort(&mut self) -> Result<JobState, Halt> {
        self.resolve()?;
        let todo: Vec<usize> = (0..self.files.len())
            .filter(|&index| matches!(self.files[index].state, FileState::Pending | FileState::Moving))
            .collect();
        if !todo.is_empty() {
            self.set_state(JobState::Moving, None)?;
            self.start_phase(Phase::Move, todo.len(), 0);
            for index in todo {
                self.check_cancel()?;
                self.begin_file(index);
                self.move_one(index)?;
                self.end_file();
            }
        }
        let list_problem = self.tidy_after_sort()?;
        let message = self.sort_message(list_problem.as_deref());
        self.set_state(JobState::Done, Some(&message))?;
        Ok(JobState::Done)
    }

    fn move_one(&mut self, index: usize) -> Result<(), Halt> {
        let source = self.source_path(index);
        let target = self.target_path(index);
        let expected = self.files[index].stamp;

        if self.files[index].state == FileState::Moving {
            match self.fs.probe(&target) {
                Ok(Some(EntryKind::File(found))) if same_file(&found, &expected) => return self.moved(index, found),
                Ok(_) => {}
                Err(error) => return Err(self.fail(error)),
            }
        }
        match self.fs.probe(&source) {
            Ok(Some(EntryKind::File(found))) if found == expected => {}
            Ok(Some(EntryKind::File(_))) => {
                return self.set_file(index, FileState::Kept, Some("Die Datei wurde inzwischen geändert und bleibt."));
            }
            Ok(Some(_)) => {
                return self.set_file(
                    index,
                    FileState::Kept,
                    Some("An ihrer Stelle liegt jetzt ein Ordner oder eine Verknüpfung."),
                );
            }
            Ok(None) => return self.source_gone(index, &target),
            Err(error) => return Err(self.fail(error)),
        }
        match self.fs.probe(&target) {
            Ok(None) => {}
            Ok(Some(_)) => return self.set_file(index, FileState::Kept, Some(MSG_TARGET_TAKEN)),
            Err(error) => return Err(self.fail(error)),
        }

        self.ensure_dirs(index)?;
        if self.files[index].state != FileState::Moving {
            self.set_file(index, FileState::Moving, None)?;
        }
        match self.fs.rename_new(&source, &target) {
            Ok(()) => {}
            Err(error) if error.kind == FsErrorKind::AlreadyExists => {
                return self.set_file(index, FileState::Kept, Some(MSG_TARGET_TAKEN));
            }
            Err(error) if matches!(error.kind, FsErrorKind::InUse | FsErrorKind::AccessDenied) => {
                return self.set_file(index, FileState::Kept, Some(MSG_IN_USE));
            }
            Err(error) if error.kind == FsErrorKind::NotFound && self.drives_changed().is_none() => {
                return match self.fs.probe(&source) {
                    Ok(None) => self.source_gone(index, &target),
                    // Die Quelle ist da, also fehlt der Zielordner: nicht raten, anhalten.
                    Ok(Some(_)) => Err(self.fail(error)),
                    Err(error) => Err(self.fail(error)),
                };
            }
            Err(error) => return Err(self.fail(error)),
        }
        match self.fs.probe(&target) {
            Ok(Some(EntryKind::File(found))) if same_file(&found, &expected) => self.moved(index, found),
            Ok(_) => Err(self.missing(format!(
                "{} ist nach dem Verschieben nicht unter dem neuen Pfad zu finden. Der Auftrag ist angehalten, bitte in \
                 beiden Ordnern nachsehen.",
                self.files[index].rel_path
            ))),
            Err(error) => Err(self.fail(error)),
        }
    }

    /// Die Quelle fehlt: schon verschoben oder inzwischen gelöscht?
    fn source_gone(&mut self, index: usize, target: &Path) -> Result<(), Halt> {
        if let Some(message) = self.drives_changed() {
            return Err(Halt::Pause(message.into()));
        }
        match self.fs.probe(target) {
            Ok(Some(EntryKind::File(found))) if same_file(&found, &self.files[index].stamp) => {
                if self.files[index].state == FileState::Moving {
                    self.moved(index, found)
                } else {
                    self.set_file(index, FileState::Skipped, Some("Die Datei liegt schon im neuen Ordner."))
                }
            }
            Ok(_) => self.set_file(index, FileState::Skipped, Some("Die Datei fehlt inzwischen.")),
            Err(error) => Err(self.fail(error)),
        }
    }

    fn moved(&mut self, index: usize, target: FileStamp) -> Result<(), Halt> {
        self.journal.record_moved(self.job.id, self.files[index].seq, target)?;
        let file = &mut self.files[index];
        file.state = FileState::Moved;
        file.dst_file_id = Some(target.file_id);
        file.dst_stamp = Some(target);
        file.message = None;
        Ok(())
    }

    /// Prüfsummenlisten anpassen und einen leeren Ordner `aussortiert` entfernen. Die Aufnahmen liegen schon richtig,
    /// deshalb hält ein Problem dabei den Auftrag nicht an, steht aber in der Meldung.
    fn tidy_after_sort(&mut self) -> Result<Option<String>, Halt> {
        let moved: Vec<String> = self
            .files
            .iter()
            .filter(|file| file.state == FileState::Moved)
            .map(|file| file.rel_path.clone())
            .collect();
        if moved.is_empty() {
            return Ok(None);
        }
        let target_root = self.target_root.clone().unwrap_or_default();
        let tag = manifest::job_tag(self.job.id, self.job.created_ms);
        let result = lists::move_entries(self.fs, &self.source_root, &target_root, &moved, &tag);
        if !matches!(&result, Err(error) if error.kind == FsErrorKind::Crashed)
            && let Some(message) = self.drives_changed()
        {
            // Ohne Laufwerk sieht es aus, als gäbe es keine Listen. Der nächste Lauf führt sie nach.
            return Err(Halt::Pause(message.into()));
        }
        let problem = match result {
            Ok(()) => None,
            Err(error) if error.kind == FsErrorKind::Crashed => return Err(Halt::Abort(error.into())),
            Err(error) => Some(error.message),
        };
        if problem.is_none()
            && is_rejected_dir(&self.job.source_dir)
            && let Err(error) = remove_if_only_own_files(self.fs, &self.source_root)
            && error.kind == FsErrorKind::Crashed
        {
            return Err(Halt::Abort(error.into()));
        }
        Ok(problem)
    }

    fn sort_message(&self, list_problem: Option<&str>) -> String {
        let count = |states: &[FileState]| {
            u32::try_from(self.files.iter().filter(|file| states.contains(&file.state)).count()).unwrap_or(u32::MAX)
        };
        let bytes: u64 =
            self.files.iter().filter(|file| file.state == FileState::Moved).map(|file| file.stamp.size).sum();
        let verb = if sorts_out(&self.job) { "aussortiert" } else { "zurückgelegt" };
        let mut message =
            format!("Fertig: {} {verb} ({}).", count_text(count(&[FileState::Moved]), "Aufnahme", "Aufnahmen"), gb(bytes));
        let left = count(&[FileState::Kept, FileState::Skipped]);
        if left > 0 {
            message.push_str(&format!(
                " {} nicht verschoben, siehe Liste.",
                count_text(left, "Aufnahme wurde", "Aufnahmen wurden")
            ));
        }
        if let Some(problem) = list_problem {
            message.push_str(&format!(" Die Prüfsummenliste ließ sich nicht anpassen: {problem}"));
        }
        message
    }
}

/// Entfernt `dir` samt den eigenen Dateien der App darin, aber nur, wenn sonst nichts mehr darin liegt.
pub(super) fn remove_if_only_own_files(fs: &dyn Fs, dir: &Path) -> Result<(), FsError> {
    let entries = fs.list_dir(dir)?;
    if entries.iter().any(|entry| !matches!(entry.kind, EntryKind::File(_)) || !is_own_file(&entry.name)) {
        return Ok(());
    }
    for entry in entries {
        fs.remove_file(&dir.join(entry.name))?;
    }
    fs.remove_empty_dir(dir)
}

/// Bricht einen Auftrag ab: Was schon verschoben ist, kommt zurück an seinen alten Platz. Fehlt das Laufwerk, bleibt er
/// in `Cancelling` und wird später zu Ende geführt.
///
/// - `Moved`, `Moving`, `Removing`: Liegt die Datei am Ziel (gleiche Datei-ID), wird sie zurück umbenannt (`Removing`,
///   dann `Removed`). Liegt sie schon an der Quelle, ist nichts zu tun. Ist der alte Platz inzwischen belegt, bleibt sie
///   am Ziel (`Kept` mit Meldung). An der gemerkten Datei-ID am Ziel (`dst_file_id`) erkennt man solche später noch:
///   Beim Hinweg liegen gebliebene haben keine.
/// - Danach Prüfsummenlisten zurück und selbst angelegte Ordner entfernen, falls leer.
pub(super) fn discard(
    fs: &dyn Fs,
    journal: &mut Journal,
    job: &Job,
    files: &[JobFile],
    now: &dyn Fn() -> i64,
) -> Result<JobState, ArchiveError> {
    let id = job.id;
    let (Some(target_dir), Some(mount)) = (job.target_dir.as_deref(), fs.mount_of(&job.source_volume)) else {
        return wait(journal, id, MSG_SOURCE_DRIVE, now);
    };
    let source_root = join_rel(&mount, &job.source_dir);
    let target_root = join_rel(&mount, target_dir);
    if files.iter().any(|file| matches!(file.state, FileState::Moved | FileState::Moving | FileState::Removing)) {
        // Ist der alte Ordner inzwischen weg (leer geworden und gelöscht), braucht die Rückkehr ihn wieder.
        match fs.create_dir(&source_root) {
            Err(error) if error.kind == FsErrorKind::Crashed => return Err(error.into()),
            _ => {}
        }
    }
    let drive_ok = || fs.mount_of(&job.source_volume).as_deref() == Some(mount.as_path());
    let mut back = Vec::new();
    for file in files.iter().rev() {
        if !matches!(file.state, FileState::Moved | FileState::Moving | FileState::Removing) {
            continue;
        }
        match move_back(fs, journal, id, file, &source_root, &target_root, &drive_ok) {
            Ok(true) => back.push(file.rel_path.clone()),
            Ok(false) => {}
            Err(Stop::Abort(error)) => return Err(error),
            Err(Stop::Fs(error)) if error.kind == FsErrorKind::Crashed => return Err(error.into()),
            Err(Stop::Fs(error)) => {
                let message = if drive_ok() {
                    format!("{} Das Abbrechen geht beim nächsten Versuch weiter.", error.message)
                } else {
                    MSG_SOURCE_DRIVE.to_string()
                };
                return wait(journal, id, &message, now);
            }
        }
    }

    // Schon früher zurückgelegte zählen mit: Nach einem Absturz dazwischen könnten die Listen noch alt sein.
    back.extend(files.iter().filter(|file| file.state == FileState::Removed).map(|file| file.rel_path.clone()));
    let mut note = String::new();
    if !back.is_empty() {
        let tag = manifest::job_tag(id, job.created_ms);
        match lists::move_entries(fs, &target_root, &source_root, &back, &tag) {
            Ok(()) => {}
            Err(error) if error.kind == FsErrorKind::Crashed => return Err(error.into()),
            Err(error) => note = format!(" Die Prüfsummenliste ließ sich nicht anpassen: {}", error.message),
        }
    }
    for rel_dir in journal.dirs(id)?.iter().rev() {
        if let Err(error) = fs.remove_empty_dir(&join_rel(&mount, rel_dir))
            && error.kind == FsErrorKind::Crashed
        {
            return Err(error.into());
        }
    }
    if !drive_ok() {
        // Dann sah es nur so aus, als gäbe es keine Listen und keine leeren Ordner.
        return wait(journal, id, MSG_SOURCE_DRIVE, now);
    }
    let left = journal.files(id)?.iter().filter(|file| file.state == FileState::Kept && file.dst_file_id.is_some()).count();
    let message = if left > 0 {
        let count = count_text(u32::try_from(left).unwrap_or(u32::MAX), "Aufnahme ließ", "Aufnahmen ließen");
        format!("Abgebrochen. {count} sich nicht zurücklegen, siehe Liste.{note}")
    } else {
        format!("Abgebrochen. Alle Aufnahmen liegen wieder an ihrem alten Platz.{note}")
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

/// `true`: Die Datei liegt wieder an der Quelle, ihr Eintrag in den Prüfsummenlisten muss mit. `false`: Sie war nie weg
/// oder bleibt am Ziel.
fn move_back(
    fs: &dyn Fs,
    journal: &mut Journal,
    id: JobId,
    file: &JobFile,
    source_root: &Path,
    target_root: &Path,
    drive_ok: &dyn Fn() -> bool,
) -> Result<bool, Stop> {
    let source: PathBuf = join_rel(source_root, &file.rel_path);
    let target: PathBuf = join_rel(target_root, &file.rel_path);
    let is_ours = |kind: &Option<EntryKind>| {
        matches!(kind, Some(EntryKind::File(found)) if found.file_id == file.stamp.file_id)
    };
    let at_source = fs.probe(&source)?;
    if is_ours(&at_source) {
        journal.set_file_state(id, file.seq, FileState::Removed, None)?;
        // Auch wenn der Nutzer sie selbst zurückgelegt hat, steht ihre Prüfsumme noch drüben.
        return Ok(file.state != FileState::Moving);
    }
    let at_target = fs.probe(&target)?;
    if file.dst_file_id.is_none() {
        // Absturz nach dem Umbenennen: Dass sie einmal verschoben war, muss im Buch stehen, falls sie dort bleibt.
        journal.record_moved(id, file.seq, file.stamp)?;
    }
    if !is_ours(&at_target) {
        if !drive_ok() {
            let message = format!("{}: das Laufwerk ist nicht erreichbar", target.display());
            return Err(FsError::new(FsErrorKind::DeviceGone, &target, message).into());
        }
        // Weder hier noch dort: Jemand hat sie inzwischen weggenommen oder ersetzt. Die App rät nicht.
        journal.set_file_state(id, file.seq, FileState::Kept, Some("Die Datei liegt an keinem der beiden Plätze mehr."))?;
        return Ok(false);
    }
    if at_source.is_some() {
        let message = "Am alten Platz liegt inzwischen etwas anderes. Die Aufnahme bleibt, wo sie jetzt ist.";
        journal.set_file_state(id, file.seq, FileState::Kept, Some(message))?;
        return Ok(false);
    }
    if file.state != FileState::Removing {
        journal.set_file_state(id, file.seq, FileState::Removing, None)?;
    }
    match fs.rename_new(&target, &source) {
        Ok(()) => {
            journal.set_file_state(id, file.seq, FileState::Removed, None)?;
            Ok(true)
        }
        Err(error) if matches!(error.kind, FsErrorKind::InUse | FsErrorKind::AccessDenied | FsErrorKind::AlreadyExists) => {
            let message = "Die Aufnahme ließ sich nicht zurücklegen (geöffnet oder Name belegt). Sie bleibt, wo sie jetzt ist.";
            journal.set_file_state(id, file.seq, FileState::Kept, Some(message))?;
            Ok(false)
        }
        Err(error) => Err(error.into()),
    }
}

fn wait(journal: &mut Journal, id: JobId, message: &str, now: &dyn Fn() -> i64) -> Result<JobState, ArchiveError> {
    journal.set_state(id, JobState::Cancelling, Some(message), now())?;
    Ok(JobState::Cancelling)
}
