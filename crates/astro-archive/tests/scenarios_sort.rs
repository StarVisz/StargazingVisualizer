//! Aussortieren und Zurücklegen mit eingespielten Fehlern. Nach jeder Operation muss jede Aufnahme vollständig an genau
//! einem der beiden Plätze liegen.

use astro_archive::fake::{FakeFs, Fault};
use astro_archive::manifest::{checksum_text, parse_checksums};
use astro_archive::plan::{AllowedRoot, SortRequest, plan_sort};
use astro_archive::run::{discard_job, run_job};
use astro_archive::{FileState, Hash, JobId, JobKind, JobPlan, JobState, Journal};
use astro_index::Library;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use tempfile::TempDir;

const VOL: &str = r"\\?\Volume{dddd}\";
const ROOT: &str = r"D:\Astro";
const LIGHTS: &str = r"D:\Astro\Nebel\lights";
const OUT: &str = r"D:\Astro\Nebel\aussortiert";
const LIST: &str = "_Pruefsummen-3-20261212-143000.b3";
const NOW: i64 = 1_797_085_800_000;

fn now() -> i64 {
    NOW
}

fn name(index: usize) -> String {
    format!("Light_{index}.fit")
}

fn data(index: usize) -> Vec<u8> {
    (0..5000).map(|pos| ((pos * 7 + index * 31) % 251) as u8).collect()
}

struct Env {
    _tmp: TempDir,
    db: PathBuf,
    fs: FakeFs,
}

impl Env {
    /// Fünf Aufnahmen in `lights`, auf Wunsch mit Prüfsummenliste wie im Archiv.
    fn new(with_list: bool) -> Env {
        let tmp = TempDir::new().expect("TempDir");
        let db = tmp.path().join("index.db");
        drop(Library::open(&db).expect("Index"));
        let fs = FakeFs::new();
        fs.add_volume(VOL, "D:", 1 << 24);
        for index in 1..=5 {
            fs.put(&Path::new(LIGHTS).join(name(index)), &data(index));
        }
        if with_list {
            let entries: Vec<_> = (1..=5).map(|index| (name(index), Hash::of(&data(index)))).collect();
            fs.put(&Path::new(LIGHTS).join(LIST), checksum_text(&entries).as_bytes());
        }
        fs.set_invariant(|view| {
            for index in 1..=5 {
                let places = ["D", "G"]
                    .iter()
                    .flat_map(|drive| [LIGHTS, OUT].map(|dir| format!("{drive}{}\\{}", &dir[1..], name(index))))
                    .filter(|path| view.content(Path::new(path)) == Some(data(index).as_slice()))
                    .count();
                // Bei abgezogenem Laufwerk ist nichts sichtbar, dann gibt es nichts zu prüfen.
                let mounted = ["D", "G"].iter().any(|drive| view.content(Path::new(&format!("{drive}:\\_da"))).is_some());
                if mounted && places != 1 {
                    return Err(format!("{} liegt {places}-mal vollständig", name(index)));
                }
            }
            Ok(())
        });
        fs.put(Path::new(r"D:\_da"), b"");
        Env { _tmp: tmp, db, fs }
    }

    fn journal(&self) -> Journal {
        Journal::open(&self.db).expect("Auftragsbuch")
    }

    fn restart(&self) -> Journal {
        self.fs.clear_faults();
        let mut journal = self.journal();
        journal.mark_interrupted(NOW + 1).expect("Neustart");
        journal
    }

    fn plan(&self, from: &str, to: &str, files: &[usize]) -> JobPlan {
        plan_sort(&self.fs, &request(from, to, files.iter().map(|index| name(*index)).collect())).expect("Plan")
    }

    fn start(&self, files: &[usize]) -> (Journal, JobId) {
        let plan = self.plan(LIGHTS, OUT, files);
        assert!(plan.is_ready(), "{:?}", plan.problems);
        let mut journal = self.journal();
        let id = journal.create_job(&plan, NOW).expect("Auftrag");
        (journal, id)
    }

    fn at(&self, dir: &str) -> Vec<usize> {
        (1..=5).filter(|index| self.fs.content(&Path::new(dir).join(name(*index))) == Some(data(*index))).collect()
    }

    fn list(&self, dir: &str, file: &str) -> Vec<String> {
        let bytes = self.fs.content(&Path::new(dir).join(file)).unwrap_or_else(|| panic!("{dir}\\{file} fehlt"));
        let entries = parse_checksums(&String::from_utf8(bytes).expect("Text")).expect("gültige Liste");
        for (path, hash) in &entries {
            let index: usize = path[6..7].parse().expect("Nummer");
            assert_eq!(*hash, Hash::of(&data(index)), "Prüfsumme von {path}");
        }
        entries.into_iter().map(|(path, _)| path).collect()
    }

    /// Alle Listen eines Ordners zusammen.
    fn listed(&self, dir: &str) -> Vec<String> {
        let mut names: Vec<String> = self
            .fs
            .file_paths()
            .iter()
            .filter(|path| path.parent() == Some(Path::new(dir)))
            .filter_map(|path| path.file_name().map(|name| name.to_string_lossy().into_owned()))
            .filter(|name| name.ends_with(".b3"))
            .flat_map(|file| self.list(dir, &file))
            .collect();
        names.sort();
        names
    }

    fn has_dir(&self, dir: &str) -> bool {
        self.fs.dir_paths().contains(&PathBuf::from(dir))
    }

    fn assert_no_leftovers(&self, context: &str) {
        assert!(self.fs.violations().is_empty(), "{context}: {:?}", self.fs.violations());
        let odd: Vec<_> = self
            .fs
            .file_paths()
            .into_iter()
            .filter(|path| [".neu", ".alt"].iter().any(|end| path.to_string_lossy().ends_with(end)))
            .collect();
        assert!(odd.is_empty(), "{context}: {odd:?}");
    }
}

fn request(from: &str, to: &str, files: Vec<String>) -> SortRequest {
    SortRequest {
        project_id: None,
        title: "Nebel: aussortieren".into(),
        source_dir: from.into(),
        target_dir: to.into(),
        files,
        roots: vec![AllowedRoot { path: ROOT.into(), volume: VOL.into(), archive: true }],
    }
}

fn run(env: &Env, journal: &mut Journal, id: JobId) -> Result<JobState, astro_archive::ArchiveError> {
    run_job(&env.fs, journal, id, &AtomicBool::new(false), &now, &mut |_| {})
}

fn states(journal: &Journal, id: JobId) -> Vec<FileState> {
    journal.files(id).expect("Dateien").iter().map(|file| file.state).collect()
}

#[test]
fn sorting_out_and_undoing_restores_the_original_state() {
    let env = Env::new(false);
    let before: Vec<_> = (1..=5).map(|i| env.fs.stamp_of(&Path::new(LIGHTS).join(name(i))).expect("Stempel")).collect();
    let (mut journal, id) = env.start(&[2, 4]);
    assert_eq!(run(&env, &mut journal, id).expect("Lauf"), JobState::Done);
    assert_eq!((env.at(LIGHTS), env.at(OUT)), (vec![1, 3, 5], vec![2, 4]));
    let message = journal.job(id).expect("Auftrag").message.expect("Meldung");
    assert!(message.starts_with("Fertig: 2 Aufnahmen aussortiert"), "{message}");
    assert!(!env.fs.op_names().iter().any(|op| ["copy_new", "remove_file", "remove_if_unchanged"].contains(op)));

    let undo = env.plan(OUT, LIGHTS, &[2, 4]);
    let undo_id = journal.create_undo_job(&undo, id, NOW + 5).expect("Rückgängig");
    assert_eq!(run(&env, &mut journal, undo_id).expect("Lauf"), JobState::Done);
    assert_eq!(env.at(LIGHTS), [1, 2, 3, 4, 5]);
    assert!(!env.has_dir(OUT), "der leere Ordner verschwindet");
    for (index, stamp) in before.iter().enumerate() {
        let after = env.fs.stamp_of(&Path::new(LIGHTS).join(name(index + 1))).expect("Stempel");
        assert_eq!((after.file_id, after.modified, after.size), (stamp.file_id, stamp.modified, stamp.size));
    }
    let summaries = journal.summaries(false, 10).expect("Verlauf");
    assert_eq!(summaries.iter().find(|s| s.job.id == id).expect("Auftrag").undone_by, Some(undo_id));
    let message = journal.job(undo_id).expect("Auftrag").message.expect("Meldung");
    assert!(message.contains("zurückgelegt"), "{message}");
    env.assert_no_leftovers("Rückgängig");
}

#[test]
fn a_crash_at_every_operation_can_be_resumed() {
    for with_list in [false, true] {
        let clean = Env::new(with_list);
        let (mut journal, id) = clean.start(&[1, 3, 5]);
        let first = clean.fs.ops();
        run(&clean, &mut journal, id).expect("ohne Fehler");
        for op in first + 1..=clean.fs.ops() {
            for fault in [Fault::CrashBefore(op), Fault::CrashAfter(op), Fault::CrashMidWrite(op)] {
                let context = format!("Liste {with_list}, {fault:?}");
                let env = Env::new(with_list);
                let (mut journal, id) = env.start(&[1, 3, 5]);
                env.fs.inject(fault);
                let _ = run(&env, &mut journal, id);
                let mut journal = env.restart();
                assert_eq!(run(&env, &mut journal, id).expect(&context), JobState::Done, "{context}");
                assert_eq!((env.at(LIGHTS), env.at(OUT)), (vec![2, 4], vec![1, 3, 5]), "{context}");
                assert_eq!(states(&journal, id), [FileState::Moved; 3], "{context}");
                if with_list {
                    assert_eq!(env.list(LIGHTS, LIST), [name(2), name(4)], "{context}");
                    assert_eq!(env.listed(OUT), [name(1), name(3), name(5)], "{context}");
                }
                env.assert_no_leftovers(&context);
            }
        }
    }
}

#[test]
fn a_crash_at_every_operation_can_be_discarded_even_if_discarding_crashes_too() {
    for with_list in [false, true] {
        let clean = Env::new(with_list);
        let (mut journal, id) = clean.start(&[1, 3, 5]);
        let first = clean.fs.ops();
        run(&clean, &mut journal, id).expect("ohne Fehler");
        for op in first + 1..=clean.fs.ops() {
            // Wie viele Operationen das Verwerfen an dieser Stelle braucht, zeigt ein Lauf ohne zweiten Absturz.
            let mut second = 0;
            loop {
                let env = Env::new(with_list);
                let (mut journal, id) = env.start(&[1, 3, 5]);
                env.fs.inject(Fault::CrashAfter(op));
                let finished = run(&env, &mut journal, id).is_ok();
                let mut journal = env.restart();
                if finished {
                    break;
                }
                let start = env.fs.ops();
                if second > 0 {
                    env.fs.inject(Fault::CrashAfter(start + second));
                }
                let result = discard_job(&env.fs, &mut journal, id, &now);
                let used = env.fs.ops() - start;
                if second > 0 && result.is_err() {
                    journal = env.restart();
                    discard_job(&env.fs, &mut journal, id, &now).expect("zweites Verwerfen");
                }
                let context = format!("Liste {with_list}, Absturz nach {op}, beim Verwerfen nach {second}");
                assert_eq!(journal.job(id).expect("Auftrag").state, JobState::Cancelled, "{context}");
                assert_eq!((env.at(LIGHTS), env.at(OUT)), (vec![1, 2, 3, 4, 5], vec![]), "{context}");
                assert!(!env.has_dir(OUT), "{context}: leerer Ordner bleibt liegen: {:?}", env.fs.file_paths());
                if with_list {
                    assert_eq!(env.listed(LIGHTS), (1..=5).map(name).collect::<Vec<_>>(), "{context}");
                }
                env.assert_no_leftovers(&context);
                if second >= used {
                    break;
                }
                second += 1;
            }
        }
    }
}

#[test]
fn undoing_survives_a_crash_at_every_operation() {
    let prepare = || {
        let env = Env::new(true);
        let (mut journal, id) = env.start(&[2, 3]);
        run(&env, &mut journal, id).expect("aussortieren");
        let plan = env.plan(OUT, LIGHTS, &[2, 3]);
        let undo = journal.create_undo_job(&plan, id, NOW + 5).expect("Rückgängig");
        (env, journal, undo)
    };
    let (clean, mut journal, undo) = prepare();
    let first = clean.fs.ops();
    run(&clean, &mut journal, undo).expect("ohne Fehler");
    for op in first + 1..=clean.fs.ops() {
        for fault in [Fault::CrashBefore(op), Fault::CrashAfter(op), Fault::CrashMidWrite(op)] {
            let context = format!("{fault:?}");
            let (env, mut journal, undo) = prepare();
            env.fs.inject(fault);
            let _ = run(&env, &mut journal, undo);
            let mut journal = env.restart();
            assert_eq!(run(&env, &mut journal, undo).expect(&context), JobState::Done, "{context}");
            assert_eq!(env.at(LIGHTS), [1, 2, 3, 4, 5], "{context}");
            assert!(!env.has_dir(OUT), "{context}");
            assert_eq!(env.list(LIGHTS, LIST), (1..=5).map(name).collect::<Vec<_>>(), "{context}");
            env.assert_no_leftovers(&context);
        }
    }
}

#[test]
fn a_taken_name_is_never_overwritten() {
    // Schon beim Planen belegt.
    let env = Env::new(false);
    let foreign = Path::new(OUT).join(name(2));
    env.fs.put(&foreign, b"fremd");
    let plan = env.plan(LIGHTS, OUT, &[2, 3]);
    assert!(plan.is_ready() && plan.existing == 1 && plan.notes.len() == 1, "{plan:?}");
    let (mut journal, id) = env.start(&[2, 3]);
    assert_eq!(run(&env, &mut journal, id).expect("Lauf"), JobState::Done);
    assert_eq!(states(&journal, id), [FileState::Kept, FileState::Moved]);
    assert_eq!(env.fs.content(&foreign).as_deref(), Some(b"fremd".as_slice()));
    assert_eq!(env.at(LIGHTS), [1, 2, 4, 5]);
    assert!(journal.job(id).expect("Auftrag").message.expect("Meldung").contains("1 Aufnahme wurde nicht verschoben"));

    // Erst unmittelbar vor dem Umbenennen belegt.
    let env = Env::new(false);
    let (mut journal, id) = env.start(&[2]);
    let rename = env.fs.ops() + 1 + position(&dry_run(&[2]), "rename_new");
    env.fs.inject(Fault::CreateBefore(rename, foreign.clone(), b"fremd".to_vec()));
    assert_eq!(run(&env, &mut journal, id).expect("Lauf"), JobState::Done);
    assert_eq!(states(&journal, id), [FileState::Kept]);
    assert_eq!(env.fs.content(&foreign).as_deref(), Some(b"fremd".as_slice()));
    env.assert_no_leftovers("spät belegt");
}

/// Namen der Operationen eines fehlerfreien Laufs.
fn dry_run(files: &[usize]) -> Vec<&'static str> {
    let env = Env::new(false);
    let (mut journal, id) = env.start(files);
    let first = env.fs.ops() as usize;
    run(&env, &mut journal, id).expect("ohne Fehler");
    env.fs.op_names()[first..].to_vec()
}

fn position(names: &[&str], wanted: &str) -> u64 {
    names.iter().position(|name| *name == wanted).expect("Operation") as u64
}

#[test]
fn open_changed_and_missing_files_stay_out_of_the_way() {
    let env = Env::new(false);
    let (mut journal, id) = env.start(&[1, 2, 3, 4]);
    let op = env.fs.ops() + 1;
    let path = |index| Path::new(LIGHTS).join(name(index));
    env.fs.inject(Fault::LockBefore(op, path(1)));
    env.fs.inject(Fault::TouchBefore(op, path(2)));
    assert_eq!(run(&env, &mut journal, id).expect("Lauf"), JobState::Done);
    assert_eq!(states(&journal, id), [FileState::Kept, FileState::Kept, FileState::Moved, FileState::Moved]);
    assert_eq!((env.at(LIGHTS), env.at(OUT)), (vec![1, 2, 5], vec![3, 4]));
    env.assert_no_leftovers("offen und geändert");

    let env = Env::new(false);
    let (mut journal, id) = env.start(&[1, 2]);
    // Die Prüfung nach jeder Operation erwartet alle Aufnahmen, hier verschwindet absichtlich eine.
    env.fs.set_invariant(|_| Ok(()));
    env.fs.inject(Fault::RemoveBefore(env.fs.ops() + 1, path(1)));
    assert_eq!(run(&env, &mut journal, id).expect("Lauf"), JobState::Done);
    assert_eq!(states(&journal, id), [FileState::Skipped, FileState::Moved]);
}

#[test]
fn an_unplugged_drive_pauses_and_continues_under_another_letter() {
    // Ein fehlendes Laufwerk zeigt sich als „nicht erreichbar“ oder wie ein leeres. Beides muss gleich enden.
    for (looks_missing, offset) in [false, true].into_iter().flat_map(|mode| (1..=dry_run_with_list()).map(move |op| (mode, op))) {
        let env = Env::new(true);
        if looks_missing {
            env.fs.set_unplugged_looks_missing();
        }
        let (mut journal, id) = env.start(&[1, 2, 3]);
        env.fs.inject(Fault::UnplugBefore(env.fs.ops() + offset, VOL.into()));
        let state = run(&env, &mut journal, id).expect("Lauf");
        if state == JobState::Paused {
            let message = journal.job(id).expect("Auftrag").message.expect("Meldung");
            assert!(message.contains("Laufwerk"), "{offset}: {message}");
        }
        env.fs.plug(VOL, "G:");
        let mut journal = env.restart();
        if state != JobState::Done {
            assert_eq!(run(&env, &mut journal, id).expect("Fortsetzen"), JobState::Done, "{offset}");
        }
        let at = |dir: &str| -> Vec<usize> {
            let dir = dir.replacen("D:", "G:", 1);
            (1..=5).filter(|i| env.fs.content(&Path::new(&dir).join(name(*i))) == Some(data(*i))).collect()
        };
        let context = format!("sieht leer aus: {looks_missing}, Operation {offset}");
        assert_eq!((at(LIGHTS), at(OUT)), (vec![4, 5], vec![1, 2, 3]), "{context}");
        env.fs.plug(VOL, "D:");
        assert_eq!(env.listed(LIGHTS), [name(4), name(5)], "{context}");
        assert_eq!(env.listed(OUT), [name(1), name(2), name(3)], "{context}");
        env.assert_no_leftovers(&context);
    }
}

/// Operationen eines fehlerfreien Laufs mit drei Aufnahmen und Prüfsummenliste.
fn dry_run_with_list() -> u64 {
    let env = Env::new(true);
    let (mut journal, id) = env.start(&[1, 2, 3]);
    let first = env.fs.ops();
    run(&env, &mut journal, id).expect("ohne Fehler");
    env.fs.ops() - first
}

/// Ein Auftrag, der nach dem letzten Umbenennen abgestürzt ist: Alle drei liegen in `aussortiert`, er ist offen.
fn crashed_after_moving(with_list: bool) -> (Env, Journal, JobId) {
    let clean = Env::new(with_list);
    let (mut journal, id) = clean.start(&[1, 2, 3]);
    let first = clean.fs.ops();
    run(&clean, &mut journal, id).expect("ohne Fehler");
    let names = clean.fs.op_names()[first as usize..].to_vec();
    // Beim Austausch der Listen wird auch umbenannt, gemeint ist das dritte Mal.
    let last = names.iter().enumerate().filter(|(_, op)| **op == "rename_new").nth(2).expect("Umbenennen").0 as u64;

    let env = Env::new(with_list);
    let (mut journal, id) = env.start(&[1, 2, 3]);
    env.fs.inject(Fault::CrashAfter(env.fs.ops() + last + 1));
    run(&env, &mut journal, id).expect_err("Absturz");
    let journal = env.restart();
    (env, journal, id)
}

#[test]
fn unplugging_while_discarding_never_pretends_to_be_finished() {
    let (clean, mut journal, id) = crashed_after_moving(true);
    let first = clean.fs.ops();
    discard_job(&clean.fs, &mut journal, id, &now).expect("ohne Fehler");
    let ops = clean.fs.ops() - first;
    for (looks_missing, offset) in [false, true].into_iter().flat_map(|mode| (1..=ops).map(move |op| (mode, op))) {
        let context = format!("sieht leer aus: {looks_missing}, Operation {offset}");
        let (env, mut journal, id) = crashed_after_moving(true);
        if looks_missing {
            env.fs.set_unplugged_looks_missing();
        }
        env.fs.inject(Fault::UnplugBefore(env.fs.ops() + offset, VOL.into()));
        let state = discard_job(&env.fs, &mut journal, id, &now).expect(&context);
        assert_eq!(state, JobState::Cancelling, "{context}: {:?}", journal.job(id).expect("Auftrag").message);
        env.fs.plug(VOL, "D:");
        let mut journal = env.restart();
        assert_eq!(discard_job(&env.fs, &mut journal, id, &now).expect(&context), JobState::Cancelled, "{context}");
        assert_eq!((env.at(LIGHTS), env.at(OUT)), (vec![1, 2, 3, 4, 5], vec![]), "{context}");
        assert_eq!(env.listed(LIGHTS), (1..=5).map(name).collect::<Vec<_>>(), "{context}");
        assert!(!env.has_dir(OUT), "{context}: {:?}", env.fs.file_paths());
        env.assert_no_leftovers(&context);
    }
}

#[test]
fn a_file_somebody_else_already_moved_does_not_belong_to_the_job() {
    let env = Env::new(false);
    let (mut journal, id) = env.start(&[1, 2]);
    // Der Nutzer war im Explorer schneller.
    env.fs.put_dir(Path::new(OUT));
    let (from, to) = (Path::new(LIGHTS).join(name(1)), Path::new(OUT).join(name(1)));
    astro_archive::Fs::rename_new(&env.fs, &from, &to).expect("Explorer");
    assert_eq!(run(&env, &mut journal, id).expect("Lauf"), JobState::Done);
    assert_eq!(states(&journal, id), [FileState::Skipped, FileState::Moved]);
    let undone: Vec<String> = journal
        .files(id)
        .expect("Dateien")
        .into_iter()
        .filter(|file| file.state == FileState::Moved)
        .map(|file| file.rel_path)
        .collect();
    assert_eq!(undone, [name(2)], "Rückgängig holt nur zurück, was dieser Auftrag verschoben hat");
}

#[test]
fn after_a_crash_the_moved_file_counts_even_if_a_new_one_took_its_place() {
    let env = Env::new(true);
    let (mut journal, id) = env.start(&[1]);
    let rename = env.fs.ops() + 1 + position(&dry_run(&[1]), "rename_new");
    env.fs.inject(Fault::CrashAfter(rename));
    run(&env, &mut journal, id).expect_err("Absturz");
    env.fs.set_invariant(|_| Ok(()));
    let mut journal = env.restart();
    env.fs.put(&Path::new(LIGHTS).join(name(1)), b"neu");
    assert_eq!(run(&env, &mut journal, id).expect("Lauf"), JobState::Done);
    assert_eq!(states(&journal, id), [FileState::Moved]);
    assert_eq!(env.at(OUT), [1]);
    assert_eq!(env.listed(OUT), [name(1)], "die Prüfsumme zieht mit um");
    assert_eq!(env.fs.content(&Path::new(LIGHTS).join(name(1))).as_deref(), Some(b"neu".as_slice()));
}

#[test]
fn what_stays_behind_is_named_even_after_a_crash_while_discarding() {
    let prepare = || {
        let (env, journal, id) = crashed_after_moving(false);
        env.fs.set_invariant(|_| Ok(()));
        env.fs.put(&Path::new(LIGHTS).join(name(3)), b"neu");
        (env, journal, id)
    };
    let (clean, mut journal, id) = prepare();
    let first = clean.fs.ops();
    discard_job(&clean.fs, &mut journal, id, &now).expect("ohne Fehler");
    for op in 1..=clean.fs.ops() - first {
        let (env, mut journal, id) = prepare();
        env.fs.inject(Fault::CrashAfter(env.fs.ops() + op));
        let _ = discard_job(&env.fs, &mut journal, id, &now);
        let mut journal = env.restart();
        if journal.job(id).expect("Auftrag").state != JobState::Cancelled {
            discard_job(&env.fs, &mut journal, id, &now).expect("zweiter Anlauf");
        }
        let message = journal.job(id).expect("Auftrag").message.expect("Meldung");
        assert!(message.contains("1 Aufnahme ließ sich nicht zurücklegen"), "Absturz nach {op}: {message}");
        assert_eq!(env.at(OUT), [3], "Absturz nach {op}");
    }
}

#[test]
fn checksums_come_back_even_if_the_user_moved_the_file_himself() {
    // Absturz ganz am Ende: Die Prüfsummen sind schon umgezogen, der Auftrag ist noch offen.
    let clean = Env::new(true);
    let (mut journal, id) = clean.start(&[1]);
    run(&clean, &mut journal, id).expect("ohne Fehler");
    let env = Env::new(true);
    let (mut journal, id) = env.start(&[1]);
    env.fs.inject(Fault::CrashAfter(clean.fs.ops()));
    run(&env, &mut journal, id).expect_err("Absturz");
    let mut journal = env.restart();
    let (from, to) = (Path::new(OUT).join(name(1)), Path::new(LIGHTS).join(name(1)));
    astro_archive::Fs::rename_new(&env.fs, &from, &to).expect("Explorer");
    assert_eq!(discard_job(&env.fs, &mut journal, id, &now).expect("Verwerfen"), JobState::Cancelled);
    assert_eq!(env.listed(LIGHTS), (1..=5).map(name).collect::<Vec<_>>());
    assert!(!env.has_dir(OUT), "{:?}", env.fs.file_paths());
}

#[test]
fn cancelling_puts_everything_back() {
    let env = Env::new(true);
    let (mut journal, id) = env.start(&[1, 2, 3, 4]);
    let cancel = AtomicBool::new(false);
    let state = run_job(&env.fs, &mut journal, id, &cancel, &now, &mut |progress| {
        if progress.files_done == 2 {
            cancel.store(true, Ordering::Relaxed);
        }
    })
    .expect("Lauf");
    assert_eq!(state, JobState::Cancelled);
    assert_eq!((env.at(LIGHTS), env.at(OUT)), (vec![1, 2, 3, 4, 5], vec![]));
    assert!(!env.has_dir(OUT));
    assert_eq!(env.list(LIGHTS, LIST).len(), 5);
    assert!(journal.job(id).expect("Auftrag").message.expect("Meldung").contains("alten Platz"));
    env.assert_no_leftovers("Abbruch");
}

#[test]
fn discarding_does_not_overwrite_what_took_the_old_place() {
    let env = Env::new(false);
    let (mut journal, id) = env.start(&[1, 2]);
    // Absturz nach dem letzten Umbenennen: beide sind verschoben, der Auftrag ist offen.
    let names = dry_run(&[1, 2]);
    let last = names.iter().rposition(|op| *op == "rename_new").expect("Umbenennen") as u64 + 1;
    env.fs.inject(Fault::CrashAfter(env.fs.ops() + last));
    run(&env, &mut journal, id).expect_err("Absturz");
    let mut journal = env.restart();
    env.fs.put(&Path::new(LIGHTS).join(name(1)), b"neu");
    assert_eq!(discard_job(&env.fs, &mut journal, id, &now).expect("Verwerfen"), JobState::Cancelled);
    assert_eq!(env.fs.content(&Path::new(LIGHTS).join(name(1))).as_deref(), Some(b"neu".as_slice()));
    assert_eq!((env.at(LIGHTS), env.at(OUT)), (vec![2, 3, 4, 5], vec![1]));
    assert!(journal.job(id).expect("Auftrag").message.expect("Meldung").contains("nicht zurücklegen"));
}

#[test]
fn a_vanished_lights_folder_is_created_again() {
    let env = Env::new(false);
    let (mut journal, id) = env.start(&[1, 2, 3, 4, 5]);
    run(&env, &mut journal, id).expect("aussortieren");
    assert!(env.has_dir(LIGHTS), "lights bleibt auch leer stehen");
    astro_archive::Fs::remove_empty_dir(&env.fs, Path::new(LIGHTS)).expect("der Nutzer räumt auf");
    let plan = env.plan(OUT, LIGHTS, &[1, 2, 3, 4, 5]);
    let undo = journal.create_undo_job(&plan, id, NOW).expect("Rückgängig");
    assert_eq!(run(&env, &mut journal, undo).expect("Lauf"), JobState::Done);
    assert_eq!(env.at(LIGHTS), [1, 2, 3, 4, 5]);
}

#[test]
fn foreign_files_in_the_rejected_folder_survive_the_undo() {
    let env = Env::new(false);
    let (mut journal, id) = env.start(&[1]);
    run(&env, &mut journal, id).expect("aussortieren");
    let note = Path::new(OUT).join("Notiz.txt");
    env.fs.put(&note, b"mein Text");
    let plan = env.plan(OUT, LIGHTS, &[1]);
    let undo = journal.create_undo_job(&plan, id, NOW).expect("Rückgängig");
    run(&env, &mut journal, undo).expect("Lauf");
    assert_eq!(env.fs.content(&note).as_deref(), Some(b"mein Text".as_slice()));
}

#[test]
fn plans_only_allow_the_two_neighbouring_folders() {
    let env = Env::new(false);
    env.fs.put_dir(Path::new(r"D:\Astro\Anderes\aussortiert"));
    env.fs.put_dir(Path::new(r"D:\Privat\aussortiert"));
    env.fs.put(Path::new(r"D:\Privat\lights\Light_1.fit"), b"x");
    let problem = |from: &str, to: &str, files: Vec<String>| {
        let plan = plan_sort(&env.fs, &request(from, to, files)).expect("Plan");
        assert!(!plan.is_ready(), "{from} → {to} darf nicht gehen");
        plan.problems.join(" ")
    };
    let one = || vec![name(1)];
    assert!(problem(LIGHTS, r"D:\Astro\Anderes\aussortiert", one()).contains("nebeneinander"));
    assert!(problem(LIGHTS, r"D:\Astro\Nebel\process", one()).contains("nebeneinander"));
    assert!(problem(LIGHTS, LIGHTS, one()).contains("nebeneinander"));
    assert!(problem(r"D:\Privat\lights", r"D:\Privat\aussortiert", one()).contains("außerhalb"));
    assert!(problem(LIGHTS, OUT, vec![r"..\..\Geheim.fit".into()]).contains("kein gültiger Dateiname"));
    for odd in ["Light_1.fit.", "Light_1.fit ", "Light_1.fit\0", LIST] {
        assert!(problem(LIGHTS, OUT, vec![odd.into()]).contains("kein gültiger Dateiname"), "{odd:?}");
    }
    // Kein Nebeneinander unterhalb von lights: Sonst entstünde dort ein zweiter Ordner lights.
    env.fs.put(Path::new(r"D:\Astro\Nebel\lights\aussortiert\Light_1.fit"), b"x");
    assert!(problem(r"D:\Astro\Nebel\lights\aussortiert", r"D:\Astro\Nebel\lights\lights", one()).contains("nebeneinander"));
    assert!(problem(LIGHTS, OUT, vec!["Light_9.fit".into()]).contains("Keine der gewählten"));
    assert!(problem(LIGHTS, OUT, vec![]).contains("Keine der gewählten"));
    env.fs.set_unplugged_looks_missing();
    let request_all = request(LIGHTS, OUT, (1..=5).map(name).collect());
    let clean = plan_sort(&env.fs, &request_all).expect("Plan");
    assert!(clean.is_ready(), "{:?}", clean.problems);
    let planning = env.fs.ops();
    plan_sort(&env.fs, &request_all).expect("Plan");
    for offset in 1..=env.fs.ops() - planning {
        env.fs.inject(Fault::UnplugBefore(env.fs.ops() + offset, VOL.into()));
        // Ein abgezogenes Laufwerk darf den Plan nie still verkürzen. Anhalten oder Fehler ist beides recht.
        if let Ok(plan) = plan_sort(&env.fs, &request_all) {
            assert!(!plan.is_ready() || plan.files.len() == 5, "{offset}: {plan:?}");
        }
        env.fs.clear_faults();
        env.fs.plug(VOL, "D:");
    }
    env.fs.put_other(Path::new(OUT));
    assert!(!problem(LIGHTS, OUT, one()).is_empty(), "eine Verknüpfung als Ziel ist nicht erlaubt");

    let env = Env::new(false);
    let plan = plan_sort(&env.fs, &request(LIGHTS, OUT, vec![name(1), name(1).to_uppercase(), "Light_9.fit".into()]))
        .expect("Plan");
    assert!(plan.is_ready());
    assert_eq!((plan.files.len(), plan.notes.len(), plan.kind), (1, 1, JobKind::Sort));
    assert!(env.fs.op_names().iter().all(|op| !["create_dir", "rename_new", "write_new"].contains(op)), "Planen ändert nichts");
}

/// Papierkorb für Aussortiertes beim Archivieren (Entscheidung des Nutzers: mitnehmen oder Papierkorb).
mod recycling {
    use super::*;
    use astro_archive::plan::{RecycleItem, RecycleRequest, RecycleTwin, plan_recycle};

    fn recycle(env: &Env, dir: &str, files: &[usize]) -> JobPlan {
        let items = files.iter().map(|index| RecycleItem { path: Path::new(dir).join(name(*index)), twin: None }).collect();
        let roots = vec![AllowedRoot { path: ROOT.into(), volume: VOL.into(), archive: true }];
        plan_recycle(&env.fs, &RecycleRequest { project_id: None, title: "Nebel: Aussortierte".into(), items, roots })
            .expect("Plan")
    }

    #[test]
    fn rejected_frames_go_to_the_bin_and_the_empty_folder_disappears() {
        let env = Env::new(true);
        let (mut journal, id) = env.start(&[2, 4]);
        run(&env, &mut journal, id).expect("aussortieren");
        env.fs.set_invariant(|_| Ok(()));
        let plan = recycle(&env, OUT, &[2, 4]);
        assert!(plan.is_ready(), "{:?}", plan.problems);
        let id = journal.create_job(&plan, NOW).expect("Auftrag");
        assert_eq!(run(&env, &mut journal, id).expect("Lauf"), JobState::Done);
        assert_eq!(env.fs.recycled().len(), 2, "im Papierkorb, nicht gelöscht");
        assert!(!env.has_dir(OUT), "{:?}", env.fs.file_paths());
        assert_eq!((env.at(LIGHTS), env.list(LIGHTS, LIST).len()), (vec![1, 3, 5], 3));
    }

    #[test]
    fn a_folder_with_anything_else_in_it_stays() {
        let env = Env::new(false);
        let (mut journal, id) = env.start(&[2]);
        run(&env, &mut journal, id).expect("aussortieren");
        env.fs.set_invariant(|_| Ok(()));
        let note = Path::new(OUT).join("Notiz.txt");
        env.fs.put(&note, b"mein Text");
        let id = journal.create_job(&recycle(&env, OUT, &[2]), NOW).expect("Auftrag");
        run(&env, &mut journal, id).expect("Lauf");
        assert_eq!(env.fs.content(&note).as_deref(), Some(b"mein Text".as_slice()));
    }

    #[test]
    fn lights_never_go_to_the_bin_without_a_second_copy() {
        let env = Env::new(false);
        let plan = recycle(&env, LIGHTS, &[1]);
        assert!(plan.problems.iter().any(|problem| problem.contains("ohne geprüfte zweite Kopie")), "{:?}", plan.problems);
        // Mit Zwilling an anderer Stelle schon: so räumt die App doppelte Archivordner auf.
        let twin_path = Path::new(r"D:\Astro\Kopie\lights").join(name(1));
        env.fs.put(&twin_path, &data(1));
        let size = data(1).len() as u64;
        let twin = RecycleTwin { path: twin_path, range: (0, size), twin_range: (0, size) };
        let items = vec![RecycleItem { path: Path::new(LIGHTS).join(name(1)), twin: Some(twin) }];
        let roots = vec![AllowedRoot { path: ROOT.into(), volume: VOL.into(), archive: true }];
        let request = RecycleRequest { project_id: None, title: "Doppelt".into(), items, roots };
        assert!(plan_recycle(&env.fs, &request).expect("Plan").is_ready());
    }
}
