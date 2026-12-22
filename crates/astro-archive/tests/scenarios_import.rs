//! Import vom Seestar mit eingespielten Fehlern. Das Gerät ist exFAT, bekommt nach jedem Anschließen eine neue Kennung,
//! und auf ihm darf sich nie etwas ändern.

use astro_archive::fake::{FakeFs, Fault};
use astro_archive::plan::{AllowedRoot, ImportRequest, plan_import};
use astro_archive::run::{discard_job, run_job};
use astro_archive::{ArchiveError, FileState, JobId, JobKind, JobPlan, JobState, Journal};
use astro_index::Library;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use tempfile::TempDir;

const VOL_E: &str = r"\\?\Volume{eeee}\";
const VOL_D: &str = r"\\?\Volume{dddd}\";
const DEVICE: &str = r"\\?\Volume{f001}\";
const DEVICE_AGAIN: &str = r"\\?\Volume{f002}\";
const SOURCE: &str = r"F:\MyWorks\IC 63_sub";
const TARGET: &str = r"E:\Astro\Geist_IC63\lights";
const NOW: i64 = 1_797_085_800_000;
const COUNT: usize = 4;

fn now() -> i64 {
    NOW
}

fn name(index: usize) -> String {
    format!("Light_IC 63_30.0s_LP_20261113-2308{index:02}.fit")
}

fn data(index: usize) -> Vec<u8> {
    (0..150_000).map(|pos| ((pos * 11 + index * 53) % 253) as u8).collect()
}

struct Env {
    _tmp: TempDir,
    db: PathBuf,
    fs: FakeFs,
}

impl Env {
    fn new() -> Env {
        let tmp = TempDir::new().expect("TempDir");
        let db = tmp.path().join("index.db");
        drop(Library::open(&db).expect("Index"));
        let fs = FakeFs::new();
        fs.add_volume(VOL_E, "E:", 8 << 30);
        fs.add_volume(VOL_D, "D:", 8 << 30);
        fs.add_volume(DEVICE, "F:", 1 << 30);
        fs.put_dir(Path::new(r"E:\Astro"));
        fs.put_dir(Path::new(r"D:\Archiv"));
        for index in 1..=COUNT {
            fs.put(&Path::new(SOURCE).join(name(index)), &data(index));
            fs.put(&Path::new(SOURCE).join(name(index).replace(".fit", ".jpg")), b"jpg");
        }
        fs.set_exfat(DEVICE);
        fs.set_invariant(|view| {
            let Some(drive) = ["F", "H"].iter().find(|drive| {
                view.content(Path::new(&format!(r"{drive}:\MyWorks\IC 63_sub\{}", name(1)))).is_some()
            }) else {
                return Ok(());
            };
            for index in 1..=COUNT {
                let path = format!(r"{drive}:\MyWorks\IC 63_sub\{}", name(index));
                if view.content(Path::new(&path)) != Some(data(index).as_slice()) {
                    return Err(format!("{path} auf dem Gerät hat sich geändert"));
                }
            }
            Ok(())
        });
        Env { _tmp: tmp, db, fs }
    }

    fn plan(&self) -> JobPlan {
        plan_import(&self.fs, &request((1..=COUNT).map(name).collect())).expect("Plan")
    }

    fn start(&self) -> (Journal, JobId) {
        let plan = self.plan();
        assert!(plan.is_ready(), "{:?}", plan.problems);
        let mut journal = Journal::open(&self.db).expect("Auftragsbuch");
        let id = journal.create_job(&plan, NOW).expect("Auftrag");
        (journal, id)
    }

    /// App neu gestartet, Gerät neu angeschlossen: neue Kennung, neuer Buchstabe, neue Datei-IDs.
    fn restart_and_replug(&self, id: JobId) -> Journal {
        self.fs.clear_faults();
        self.fs.replug_as(DEVICE, DEVICE_AGAIN, "H:");
        let mut journal = Journal::open(&self.db).expect("Auftragsbuch");
        journal.mark_interrupted(NOW + 1).expect("Neustart");
        if !matches!(journal.job(id).expect("Auftrag").state, JobState::Done | JobState::Cancelled) {
            journal.rebind_source(id, DEVICE_AGAIN).expect("neu zuordnen");
        }
        journal
    }

    /// Nummern der Aufnahmen, die vollständig am Ziel liegen.
    fn fetched(&self) -> Vec<usize> {
        (1..=COUNT).filter(|i| self.fs.content(&Path::new(TARGET).join(name(*i))) == Some(data(*i))).collect()
    }

    fn files_on_e(&self) -> Vec<PathBuf> {
        self.fs.file_paths().into_iter().filter(|path| path.starts_with(r"E:\")).collect()
    }

    /// Am Ziel liegt nur Vollständiges, auf dem Gerät hat sich nichts geändert und keine Operation es versucht.
    fn assert_clean(&self, context: &str) {
        assert!(self.fs.violations().is_empty(), "{context}: {:?}", self.fs.violations());
        assert_eq!(self.files_on_e().len(), self.fetched().len(), "{context}: {:?}", self.files_on_e());
        let reading = ["probe", "list_dir", "volume_of", "hash_uncached", "same_file", "read_head", "free_bytes"];
        for (op, path) in self.fs.op_names().iter().zip(self.fs.op_paths()) {
            let on_device = path.starts_with(r"F:\") || path.starts_with(r"H:\");
            assert!(!on_device || reading.contains(op), "{context}: {op} auf {}", path.display());
        }
    }
}

fn request(files: Vec<String>) -> ImportRequest {
    ImportRequest {
        project_id: None,
        title: "Geist der Kassiopeia: 4 Aufnahmen vom Seestar".into(),
        device_root: r"F:\".into(),
        device_volume: DEVICE.into(),
        works: "MyWorks".into(),
        device_name: "Seestar".into(),
        source_dir: SOURCE.into(),
        files,
        target_dir: TARGET.into(),
        roots: vec![
            AllowedRoot { path: r"E:\Astro".into(), volume: VOL_E.into(), archive: false },
            AllowedRoot { path: r"D:\Archiv".into(), volume: VOL_D.into(), archive: true },
        ],
    }
}

fn run(env: &Env, journal: &mut Journal, id: JobId) -> Result<JobState, ArchiveError> {
    run_job(&env.fs, journal, id, &AtomicBool::new(false), &now, &mut |_| {})
}

fn message(journal: &Journal, id: JobId) -> String {
    journal.job(id).expect("Auftrag").message.unwrap_or_default()
}

/// Operationen eines fehlerfreien Laufs und ihre erste Nummer.
fn dry_run() -> (u64, Vec<&'static str>) {
    let env = Env::new();
    let (mut journal, id) = env.start();
    let first = env.fs.ops();
    run(&env, &mut journal, id).expect("ohne Fehler");
    (first, env.fs.op_names()[first as usize..].to_vec())
}

#[test]
fn a_clean_import_copies_checks_and_leaves_the_device_alone() {
    let env = Env::new();
    let plan = env.plan();
    assert_eq!((plan.kind, plan.files.len(), plan.existing, plan.copy_bytes), (JobKind::Import, 4, 0, 600_000));
    let (mut journal, id) = env.start();
    assert_eq!(run(&env, &mut journal, id).expect("Lauf"), JobState::Done);
    assert_eq!(env.fetched(), [1, 2, 3, 4]);
    for index in 1..=COUNT {
        let source = env.fs.stamp_of(&Path::new(SOURCE).join(name(index))).expect("Quelle");
        let copy = env.fs.stamp_of(&Path::new(TARGET).join(name(index))).expect("Kopie");
        assert_eq!(copy.modified, source.modified, "die Änderungszeit kommt mit");
    }
    assert!(message(&journal, id).starts_with("Fertig: 4 Dateien vom Teleskop geholt und geprüft"));
    let checked = env.fs.op_names().iter().filter(|op| **op == "hash_uncached").count();
    assert_eq!(checked, 4, "jede Kopie wird zurückgelesen");
    env.assert_clean("ohne Fehler");
}

#[test]
fn a_crash_at_every_operation_continues_after_replugging() {
    let (first, names) = dry_run();
    for op in first + 1..=first + names.len() as u64 {
        for fault in [Fault::CrashBefore(op), Fault::CrashAfter(op), Fault::CrashMidWrite(op)] {
            let context = format!("{fault:?}");
            let env = Env::new();
            let (mut journal, id) = env.start();
            env.fs.inject(fault);
            let _ = run(&env, &mut journal, id);
            let mut journal = env.restart_and_replug(id);
            assert_eq!(run(&env, &mut journal, id).expect(&context), JobState::Done, "{context}: {}", message(&journal, id));
            assert_eq!(env.fetched(), [1, 2, 3, 4], "{context}");
            env.assert_clean(&context);
        }
    }
}

#[test]
fn pulling_the_cable_pauses_and_replugging_continues() {
    let (first, names) = dry_run();
    for op in first + 1..=first + names.len() as u64 {
        let context = format!("Kabel gezogen vor {op}");
        let env = Env::new();
        let (mut journal, id) = env.start();
        env.fs.inject(Fault::UnplugBefore(op, DEVICE.into()));
        let state = run(&env, &mut journal, id).expect(&context);
        if state == JobState::Paused {
            assert!(message(&journal, id).contains("Teleskop"), "{context}: {}", message(&journal, id));
            let complete = env.fetched().len();
            assert!(env.files_on_e().len() <= complete + 1, "{context}: höchstens eine halbe Kopie");
        } else {
            assert_eq!(state, JobState::Done, "{context}");
        }
        let mut journal = env.restart_and_replug(id);
        assert_eq!(run(&env, &mut journal, id).expect(&context), JobState::Done, "{context}");
        assert_eq!(env.fetched(), [1, 2, 3, 4], "{context}");
        env.assert_clean(&context);
    }
}

#[test]
fn losing_the_target_drive_is_never_mistaken_for_missing_files() {
    let (first, names) = dry_run();
    for op in first + 1..=first + names.len() as u64 {
        for looks_missing in [false, true] {
            for discard in [false, true] {
                let context = format!("E: weg vor {op}, sieht leer aus: {looks_missing}, verwerfen: {discard}");
                let env = Env::new();
                if looks_missing {
                    env.fs.set_unplugged_looks_missing();
                }
                let (mut journal, id) = env.start();
                env.fs.inject(Fault::UnplugBefore(op, VOL_E.into()));
                let state = run(&env, &mut journal, id).expect(&context);
                if state == JobState::Paused {
                    assert!(message(&journal, id).contains("Laufwerk des Ziels"), "{context}: {}", message(&journal, id));
                }
                env.fs.plug(VOL_E, "E:");
                let mut journal = env.restart_and_replug(id);
                if discard && state != JobState::Done {
                    assert_eq!(discard_job(&env.fs, &mut journal, id, &now).expect(&context), JobState::Cancelled, "{context}");
                } else {
                    assert_eq!(run(&env, &mut journal, id).expect(&context), JobState::Done, "{context}");
                    assert_eq!(env.fetched(), [1, 2, 3, 4], "{context}");
                }
                env.assert_clean(&context);
                assert!(env.fs.dir_paths().contains(&PathBuf::from(r"E:\Astro")), "{context}: fremder Ordner gelöscht");
            }
        }
    }
}

#[test]
fn losing_the_target_drive_while_cancelling_leaves_no_half_copy() {
    let (first, names) = dry_run();
    let copying = first + 1 + names.iter().position(|op| *op == "copy_new").expect("Kopieren") as u64;
    let crashed = |fault: Fault| {
        let env = Env::new();
        env.fs.set_unplugged_looks_missing();
        let (mut journal, id) = env.start();
        env.fs.inject(fault);
        run(&env, &mut journal, id).expect_err("Absturz");
        (env.restart_and_replug(id), env, id)
    };
    for op in copying..=copying + 4 {
        for fault in [Fault::CrashAfter(op), Fault::CrashMidWrite(op)] {
            if matches!(fault, Fault::CrashMidWrite(at) if at != copying) {
                continue;
            }
            let (mut journal, clean, id) = crashed(fault.clone());
            let start = clean.fs.ops();
            discard_job(&clean.fs, &mut journal, id, &now).expect("ohne Fehler");
            for offset in 1..=clean.fs.ops() - start {
                let context = format!("{fault:?}, E: weg nach {offset}");
                let (mut journal, env, id) = crashed(fault.clone());
                env.fs.inject(Fault::UnplugBefore(env.fs.ops() + offset, VOL_E.into()));
                let state = discard_job(&env.fs, &mut journal, id, &now).expect(&context);
                env.fs.clear_faults();
                env.fs.plug(VOL_E, "E:");
                if state == JobState::Cancelling {
                    discard_job(&env.fs, &mut journal, id, &now).expect(&context);
                }
                env.assert_clean(&context);
            }
        }
    }
}

#[test]
fn another_seestar_does_not_finish_the_import() {
    let env = Env::new();
    let (mut journal, id) = env.start();
    let cancelled = AtomicBool::new(false);
    env.fs.inject(Fault::UnplugBefore(env.fs.ops() + 8, DEVICE.into()));
    assert_eq!(run_job(&env.fs, &mut journal, id, &cancelled, &now, &mut |_| {}).expect("Lauf"), JobState::Paused);
    let before = env.files_on_e();

    env.fs.clear_faults();
    let other = r"\\?\Volume{f0f0}\";
    env.fs.add_volume(other, "H:", 1 << 30);
    env.fs.put(Path::new(r"H:\MyWorks\M 42_sub\Light_M 42_20.0s_LP_20261201-220000.fit"), b"andere");
    journal.rebind_source(id, other).expect("falsches Gerät");
    assert_eq!(run(&env, &mut journal, id).expect("Lauf"), JobState::Paused);
    assert!(message(&journal, id).contains("keine der übrigen Aufnahmen"), "{}", message(&journal, id));
    assert_eq!(env.files_on_e(), before);

    env.fs.replug_as(DEVICE, DEVICE_AGAIN, "F:");
    journal.rebind_source(id, DEVICE_AGAIN).expect("richtiges Gerät");
    assert_eq!(run(&env, &mut journal, id).expect("Lauf"), JobState::Done);
    assert_eq!(env.fetched(), [1, 2, 3, 4]);
}

#[test]
fn a_missing_source_leaves_no_empty_project_folder() {
    let env = Env::new();
    let (mut journal, id) = env.start();
    env.fs.set_invariant(|_| Ok(()));
    // Bis auf die letzte sind alle weg, und die hat sich geändert: Es gibt nichts zu holen.
    for index in 1..COUNT {
        env.fs.inject(Fault::RemoveBefore(env.fs.ops() + 1, Path::new(SOURCE).join(name(index))));
    }
    env.fs.inject(Fault::ModifyBefore(env.fs.ops() + 1, Path::new(SOURCE).join(name(COUNT))));
    assert_eq!(run(&env, &mut journal, id).expect("Lauf"), JobState::Done);
    assert!(journal.files(id).expect("Dateien").iter().all(|file| file.state == FileState::Skipped));
    assert!(!env.fs.dir_paths().contains(&PathBuf::from(r"E:\Astro\Geist_IC63")), "{:?}", env.fs.dir_paths());
}

#[test]
fn a_checked_copy_counts_even_if_the_original_is_gone_after_a_crash() {
    let (first, names) = dry_run();
    let rename = first + 1 + names.iter().position(|op| *op == "rename_new").expect("Umbenennen") as u64;
    let env = Env::new();
    let (mut journal, id) = env.start();
    env.fs.inject(Fault::CrashAfter(rename));
    run(&env, &mut journal, id).expect_err("Absturz");
    let mut journal = env.restart_and_replug(id);
    env.fs.set_invariant(|_| Ok(()));
    // Der Nutzer sieht die Aufnahme schon im Ordner und löscht sie vom Seestar.
    env.fs.inject(Fault::RemoveBefore(env.fs.ops() + 1, Path::new(r"H:\MyWorks\IC 63_sub").join(name(1))));
    assert_eq!(run(&env, &mut journal, id).expect("Lauf"), JobState::Done);
    assert_eq!(env.fetched(), [1, 2, 3, 4]);
    assert_eq!(journal.files(id).expect("Dateien")[0].state, FileState::Verified);
    assert!(!message(&journal, id).contains("nicht kopiert"), "{}", message(&journal, id));
}

#[test]
fn cancelling_keeps_what_is_checked_and_the_next_import_fetches_the_rest() {
    let env = Env::new();
    let (mut journal, id) = env.start();
    let cancel = AtomicBool::new(false);
    // Mitten in der dritten Datei abbrechen.
    let state = run_job(&env.fs, &mut journal, id, &cancel, &now, &mut |progress| {
        if progress.state == JobState::Copying && progress.files_done == 2 && progress.bytes_done > 620_000 {
            cancel.store(true, Ordering::Relaxed);
        }
    })
    .expect("Lauf");
    assert_eq!(state, JobState::Cancelled);
    assert_eq!(env.fetched(), [1, 2]);
    assert!(message(&journal, id).starts_with("Abgebrochen. 2 von 4 Aufnahmen sind geholt"), "{}", message(&journal, id));
    env.assert_clean("Abbruch");

    let plan = env.plan();
    assert_eq!((plan.existing, plan.copy_bytes), (2, 300_000));
    let next = journal.create_job(&plan, NOW + 9).expect("zweiter Import");
    assert_eq!(run(&env, &mut journal, next).expect("Lauf"), JobState::Done);
    let states: Vec<_> = journal.files(next).expect("Dateien").iter().map(|file| file.state).collect();
    assert_eq!(states, [FileState::Same, FileState::Same, FileState::Verified, FileState::Verified]);
    env.assert_clean("zweiter Import");
}

#[test]
fn discarding_after_a_crash_needs_no_device_and_leaves_nothing_half_done() {
    let (first, names) = dry_run();
    for op in first + 1..=first + names.len() as u64 {
        for fault in [Fault::CrashBefore(op), Fault::CrashAfter(op), Fault::CrashMidWrite(op)] {
            let context = format!("{fault:?}");
            let env = Env::new();
            let (mut journal, id) = env.start();
            env.fs.inject(fault);
            if run(&env, &mut journal, id).is_ok() {
                continue;
            }
            env.fs.clear_faults();
            env.fs.unplug(DEVICE);
            let mut journal = Journal::open(&env.db).expect("Auftragsbuch");
            journal.mark_interrupted(NOW + 1).expect("Neustart");
            let before = env.fetched();
            assert_eq!(discard_job(&env.fs, &mut journal, id, &now).expect(&context), JobState::Cancelled, "{context}");
            assert_eq!(env.fetched(), before, "{context}: nichts Vollständiges darf verschwinden");
            env.assert_clean(&context);
            let has_project = env.fs.dir_paths().contains(&PathBuf::from(r"E:\Astro\Geist_IC63"));
            assert_eq!(has_project, !before.is_empty(), "{context}: leere Ordner verschwinden");
            assert!(env.fs.dir_paths().contains(&PathBuf::from(r"E:\Astro")), "{context}");
        }
    }
}

#[test]
fn a_different_file_with_the_same_name_is_skipped_and_named() {
    let env = Env::new();
    let taken = Path::new(TARGET).join(name(2));
    env.fs.put(&taken, b"etwas anderes");
    let (mut journal, id) = env.start();
    assert_eq!(run(&env, &mut journal, id).expect("Lauf"), JobState::Done, "ein Import fragt nicht nach");
    assert_eq!(env.fetched(), [1, 3, 4]);
    assert_eq!(env.fs.content(&taken).as_deref(), Some(b"etwas anderes".as_slice()));
    let file = &journal.files(id).expect("Dateien")[1];
    assert_eq!(file.state, FileState::Skipped);
    assert!(file.message.as_deref().is_some_and(|text| text.contains("andere Datei")));
    assert!(message(&journal, id).contains("1 Datei wurde nicht kopiert"), "{}", message(&journal, id));
}

#[test]
fn a_name_taken_at_the_last_moment_is_not_overwritten() {
    let (first, names) = dry_run();
    let rename = first + 1 + names.iter().position(|op| *op == "rename_new").expect("Umbenennen") as u64;
    let env = Env::new();
    let (mut journal, id) = env.start();
    let taken = Path::new(TARGET).join(name(1));
    env.fs.inject(Fault::CreateBefore(rename, taken.clone(), b"gerade angelegt".to_vec()));
    assert_eq!(run(&env, &mut journal, id).expect("Lauf"), JobState::Done);
    assert_eq!(env.fs.content(&taken).as_deref(), Some(b"gerade angelegt".as_slice()));
    assert_eq!(env.fetched(), [2, 3, 4]);
    assert_eq!(env.files_on_e().len(), 4, "keine eigene Zwischendatei bleibt: {:?}", env.files_on_e());
}

#[test]
fn a_full_disk_pauses_and_a_damaged_copy_is_made_again() {
    let env = Env::new();
    let (mut journal, id) = env.start();
    env.fs.set_capacity(VOL_E, 400_000);
    assert_eq!(run(&env, &mut journal, id).expect("Lauf"), JobState::Paused);
    assert!(message(&journal, id).contains("Platte voll"), "{}", message(&journal, id));
    assert_eq!(env.fetched(), [1, 2]);
    env.assert_clean("Platte voll");
    env.fs.set_capacity(VOL_E, 8 << 30);
    assert_eq!(run(&env, &mut journal, id).expect("Fortsetzen"), JobState::Done);
    assert_eq!(env.fetched(), [1, 2, 3, 4]);

    let (first, names) = dry_run();
    let copy = first + 1 + names.iter().position(|op| *op == "copy_new").expect("Kopieren") as u64;
    let env = Env::new();
    let (mut journal, id) = env.start();
    env.fs.inject(Fault::CorruptWrite(copy));
    assert_eq!(run(&env, &mut journal, id).expect("Lauf"), JobState::Done);
    assert_eq!(env.fetched(), [1, 2, 3, 4]);
    env.assert_clean("gekipptes Bit");
}

#[test]
fn files_that_changed_or_vanished_on_the_device_are_skipped() {
    let env = Env::new();
    let (mut journal, id) = env.start();
    env.fs.set_invariant(|_| Ok(()));
    let op = env.fs.ops() + 1;
    env.fs.inject(Fault::ModifyBefore(op, Path::new(SOURCE).join(name(1))));
    env.fs.inject(Fault::RemoveBefore(op, Path::new(SOURCE).join(name(2))));
    assert_eq!(run(&env, &mut journal, id).expect("Lauf"), JobState::Done);
    assert_eq!(env.fetched(), [3, 4]);
    assert_eq!(env.files_on_e().len(), 2);
    let states: Vec<_> = journal.files(id).expect("Dateien").iter().map(|file| file.state).collect();
    assert_eq!(states, [FileState::Skipped, FileState::Skipped, FileState::Verified, FileState::Verified]);
}

#[test]
fn plans_reject_wrong_places() {
    let env = Env::new();
    let problem = |change: &dyn Fn(&mut ImportRequest)| {
        let mut request = request((1..=COUNT).map(name).collect());
        change(&mut request);
        let plan = plan_import(&env.fs, &request).expect("Plan");
        assert!(!plan.is_ready(), "darf nicht gehen: {request:?}");
        plan.problems.join(" ")
    };
    assert!(problem(&|r| r.target_dir = r"D:\Archiv\Geist\lights".into()).contains("nie ins Archiv"));
    assert!(problem(&|r| r.target_dir = r"E:\Astro\Geist\Bilder".into()).contains("lights"));
    assert!(problem(&|r| r.target_dir = r"E:\Astro\lights".into()).contains("Projektordner"));
    assert!(problem(&|r| r.target_dir = r"E:\Privat\Geist\lights".into()).contains("Bibliotheksordner"));
    assert!(problem(&|r| r.target_dir = r"E:\Astro\Geist\aussortiert".into()).contains("lights"));
    assert!(problem(&|r| r.source_dir = r"F:\others".into()).contains("MyWorks"));
    assert!(problem(&|r| r.source_dir = r"F:\MyWorks".into()).contains("MyWorks"));
    assert!(problem(&|r| r.device_volume = VOL_E.into()).contains("kein Seestar"));
    assert!(problem(&|r| r.device_volume = DEVICE_AGAIN.into()).contains("anderen Laufwerk"));
    assert!(problem(&|r| r.files = vec![r"..\andere.fit".into()]).contains("kein gültiger Dateiname"));
    env.fs.set_capacity(VOL_E, 1 << 30);
    assert!(problem(&|_| {}).contains("nicht genug Platz"));
    assert!(env.files_on_e().is_empty(), "Planen legt nichts an");
}

#[test]
fn only_an_open_import_can_be_rebound() {
    let env = Env::new();
    let (mut journal, id) = env.start();
    journal.rebind_source(id, DEVICE_AGAIN).expect("offen");
    journal.rebind_source(id, DEVICE).expect("offen");
    run(&env, &mut journal, id).expect("Lauf");
    assert!(matches!(journal.rebind_source(id, DEVICE_AGAIN), Err(ArchiveError::Invalid(_))));
    let other = journal.create_job(&env.plan(), NOW).expect("zweiter");
    for wrong in ["", VOL_E, &VOL_E.to_uppercase()] {
        assert!(matches!(journal.rebind_source(other, wrong), Err(ArchiveError::Invalid(_))), "{wrong:?}");
    }
    assert!(matches!(journal.create_undo_job(&env.plan(), id, NOW), Err(ArchiveError::Invalid(_))));
}

#[test]
fn plans_accept_dwarf_astronomy_and_reject_invalid_works_or_outside_source() {
    let env = Env::new();
    let direct_dir = r"F:\Astronomy\DWARF_RAW_TELE_M 31_EXP_30_GAIN_70_2025-10-24-22-41-19-941";
    let nested_dir = r"F:\Astronomy\DWARF_RAW\DWARF_RAW_M 31_EXP_15_GAIN_60_2025-12-18-22-47-35-207";
    let frame_a = "2025-10-24-22-41-19-941.fits";
    let frame_b = "M 31_15s60_Astro_20251218-224735207.fits";
    env.fs.put(&Path::new(direct_dir).join(frame_a), &data(1));
    env.fs.put(&Path::new(nested_dir).join(frame_b), &data(2));

    let dwarf_request = |source_dir: &str, files: Vec<String>| ImportRequest {
        project_id: None,
        title: "Andromedagalaxie: 1 Aufnahme vom DWARF".into(),
        device_root: r"F:\".into(),
        device_volume: DEVICE.into(),
        works: "Astronomy".into(),
        device_name: "DWARF".into(),
        source_dir: source_dir.into(),
        files,
        target_dir: r"E:\Astro\Andromedagalaxie_M31\lights".into(),
        roots: vec![
            AllowedRoot { path: r"E:\Astro".into(), volume: VOL_E.into(), archive: false },
            AllowedRoot { path: r"D:\Archiv".into(), volume: VOL_D.into(), archive: true },
        ],
    };

    // Direkt unter Astronomy und eine Ebene tiefer unter Astronomy\DWARF_RAW.
    let direct_plan = plan_import(&env.fs, &dwarf_request(direct_dir, vec![frame_a.into()])).expect("Plan direkt");
    assert!(direct_plan.is_ready(), "{:?}", direct_plan.problems);
    assert_eq!(direct_plan.files.len(), 1);
    assert_eq!(direct_plan.source_dir, r"Astronomy\DWARF_RAW_TELE_M 31_EXP_30_GAIN_70_2025-10-24-22-41-19-941");

    let nested_plan = plan_import(&env.fs, &dwarf_request(nested_dir, vec![frame_b.into()])).expect("Plan tief");
    assert!(nested_plan.is_ready(), "{:?}", nested_plan.problems);
    assert_eq!(nested_plan.files.len(), 1);

    // Fehlende Datei nennt DWARF in den Hinweisen.
    let with_missing =
        plan_import(&env.fs, &dwarf_request(direct_dir, vec![frame_a.into(), "fehlt.fits".into()])).expect("Plan");
    assert!(with_missing.is_ready(), "{:?}", with_missing.problems);
    assert!(with_missing.notes.iter().any(|note| note.contains("auf dem DWARF")), "{:?}", with_missing.notes);

    // Unerlaubte Werte für works werden abgelehnt.
    for bad_works in ["", "Fotos", "myworks", "astronomy", r"Astronomy\DWARF_RAW", r"..\MyWorks"] {
        let mut req = dwarf_request(direct_dir, vec![frame_a.into()]);
        req.works = bad_works.into();
        let plan = plan_import(&env.fs, &req).expect("Plan");
        assert!(!plan.is_ready(), "works={bad_works:?} hätte abgelehnt werden müssen");
        assert!(plan.problems.iter().any(|p| p.contains("erlaubt sind nur MyWorks und Astronomy")), "{:?}", plan.problems);
    }

    // Quelle außerhalb von Astronomy (oder Astronomy selbst) wird abgelehnt und nennt DWARF.
    for outside in [r"F:\Astronomy", r"F:\others\sub", SOURCE] {
        let plan = plan_import(&env.fs, &dwarf_request(outside, vec![frame_a.into()])).expect("Plan");
        assert!(!plan.is_ready(), "Quelle {outside:?} hätte abgelehnt werden müssen");
        let text = plan.problems.join(" ");
        assert!(text.contains("Astronomy") && text.contains("DWARF"), "{outside}: {text}");
    }

    // Meldungen bei Archivziel und eingerichtetem Laufwerk nennen DWARF statt Seestar.
    let mut to_archive = dwarf_request(direct_dir, vec![frame_a.into()]);
    to_archive.target_dir = r"D:\Archiv\Andromeda\lights".into();
    let archive_plan = plan_import(&env.fs, &to_archive).expect("Plan");
    assert!(!archive_plan.is_ready());
    assert!(archive_plan.problems.join(" ").contains("Vom DWARF"), "{:?}", archive_plan.problems);

    let mut wrong_vol = dwarf_request(direct_dir, vec![frame_a.into()]);
    wrong_vol.device_volume = VOL_E.into();
    let vol_plan = plan_import(&env.fs, &wrong_vol).expect("Plan");
    assert!(!vol_plan.is_ready());
    assert!(vol_plan.problems.join(" ").contains("kein DWARF"), "{:?}", vol_plan.problems);
}
