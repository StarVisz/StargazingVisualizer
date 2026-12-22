//! Tests für die Befunde der zweiten Prüfung.
//! Alle Tests laufen ausschließlich mit `FakeFs`, nie gegen echte Ordner.

use astro_archive::candidates::{CleanupKind, allowed_roots, cleanup_offers};
use astro_archive::fake::{FakeFs, Fault};
use astro_archive::manifest::{checksum_file_name, parse_checksums, readme_file_name};
use astro_archive::plan::{RecycleTwin, plan_recycle};
use astro_archive::run::{discard_job, part_name, run_job};
use astro_archive::{
    AllowedRoot, ArchiveError, FileState, Fs, FsErrorKind, Hash, JobId, JobKind, JobPlan, JobState, Journal,
    PlannedFile, PlannedTwin, RecycleBin, RecycleItem, RecycleRequest,
};
use astro_index::Library;
use rusqlite::{Connection, params};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use tempfile::TempDir;

const VOL_E: &str = r"\\?\Volume{eeee}\";
const VOL_D: &str = r"\\?\Volume{dddd}\";
const SRC_DIR: &str = r"Astro\Sichel\lights";
const DST_DIR: &str = r"Archiv\Sichel\lights";
const REC_SRC_DIR: &str = r"Astro\Alt";
const REC_TWIN_DIR: &str = r"Archiv\Alt";
const FILE_SIZE: usize = 200 * 1024;
const NOW: i64 = 1_797_085_800_000;

fn now() -> i64 {
    NOW
}

fn sample_data(index: usize, len: usize) -> Vec<u8> {
    let seed = (index as u8).wrapping_mul(37).wrapping_add(11);
    (0..len)
        .map(|pos| seed.wrapping_add(((pos.wrapping_mul(13)) ^ (pos >> 8)) as u8))
        .collect()
}

fn new_db() -> (TempDir, PathBuf) {
    let tmp = TempDir::new().unwrap();
    let db_path = tmp.path().join("index.db");
    let lib = Library::open(&db_path).unwrap();
    drop(lib);
    (tmp, db_path)
}

fn make_base_fs() -> FakeFs {
    let fs = FakeFs::new();
    fs.add_volume(VOL_E, "E:", 1 << 30);
    fs.add_volume(VOL_D, "D:", 1 << 30);
    let bin = RecycleBin { max_bytes: 100 << 20, used_bytes: 0, nuke_on_delete: false };
    fs.set_recycle_bin(VOL_E, bin);
    fs.set_recycle_bin(VOL_D, bin);
    fs.put(Path::new(r"E:\_vol_e"), b"");
    fs.put(Path::new(r"D:\_vol_d"), b"");
    fs
}

fn default_roots() -> Vec<AllowedRoot> {
    vec![
        AllowedRoot { path: PathBuf::from(r"E:\Astro"), volume: VOL_E.to_string(), archive: false },
        AllowedRoot { path: PathBuf::from(r"D:\Archiv"), volume: VOL_D.to_string(), archive: true },
    ]
}

fn src_path(name: &str) -> PathBuf {
    PathBuf::from(format!(r"E:\{SRC_DIR}\{name}"))
}

fn dst_path(name: &str) -> PathBuf {
    PathBuf::from(format!(r"D:\{DST_DIR}\{name}"))
}

fn setup_transfer(count: usize, kind: JobKind, write_manifest: bool) -> (FakeFs, Vec<(String, Vec<u8>)>, JobPlan) {
    let fs = make_base_fs();
    let mut files = Vec::with_capacity(count);
    let mut planned = Vec::with_capacity(count);
    let mut total_bytes = 0u64;

    for i in 1..=count {
        let name = format!("Light_{i:03}.fit");
        let data = sample_data(i, FILE_SIZE);
        let path = src_path(&name);
        fs.put(&path, &data);
        let stamp = fs.stamp_of(&path).unwrap();
        total_bytes += stamp.size;
        planned.push(PlannedFile { rel_path: name.clone(), stamp, twin: None });
        files.push((name, data));
    }

    let plan = JobPlan {
        kind,
        project_id: None,
        title: "Sichelnebel: lights".to_string(),
        source_volume: VOL_E.to_string(),
        source_dir: SRC_DIR.to_string(),
        target_volume: Some(VOL_D.to_string()),
        target_dir: Some(DST_DIR.to_string()),
        write_manifest,
        files: planned,
        total_bytes,
        copy_bytes: total_bytes,
        free_bytes: Some(1 << 30),
        existing: 0,
        problems: Vec::new(),
        notes: Vec::new(),
    };
    (fs, files, plan)
}

fn attach_transfer_invariant(fs: &FakeFs, files: &[(String, Vec<u8>)]) {
    let expected = files.to_vec();
    fs.set_invariant(move |view| {
        for (name, bytes) in &expected {
            let at_src = view.content(&src_path(name)) == Some(bytes.as_slice());
            let at_dst = view.content(&dst_path(name)) == Some(bytes.as_slice());
            if !at_src && !at_dst {
                return Err(format!("Datei {name} fehlt mit ursprünglichem Inhalt an Quelle und Ziel"));
            }
        }
        Ok(())
    });
}

fn measure_clean_move_ops() -> (Vec<&'static str>, Vec<PathBuf>) {
    let (_tmp, db_path) = new_db();
    let (fs, _files, plan) = setup_transfer(3, JobKind::Move, true);
    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    assert_eq!(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap(), JobState::Done);
    (fs.op_names(), fs.op_paths())
}

fn nth_op(names: &[&'static str], wanted: &str, zero_based_index: usize) -> u64 {
    names
        .iter()
        .enumerate()
        .filter(|(_, name)| **name == wanted)
        .nth(zero_based_index)
        .map(|(idx, _)| idx as u64 + 1)
        .unwrap_or_else(|| panic!("Operation '{wanted}' #{zero_based_index} nicht gefunden in {names:?}"))
}

fn assert_crashed(err: ArchiveError) {
    assert!(
        matches!(err, ArchiveError::Fs(ref e) if e.kind == FsErrorKind::Crashed),
        "Crashed erwartet, erhalten: {err:?}"
    );
}

fn restart_journal(db_path: &Path, fs: &FakeFs) -> Journal {
    fs.clear_faults();
    let mut journal = Journal::open(db_path).unwrap();
    let _ = journal.mark_interrupted(NOW + 1_000).unwrap();
    journal
}

fn assert_cleanly_moved(fs: &FakeFs, journal: &Journal, id: JobId, files: &[(String, Vec<u8>)]) {
    assert!(fs.violations().is_empty(), "Invarianten-Verletzungen: {:?}", fs.violations());
    for (name, orig) in files {
        assert_eq!(fs.content(&dst_path(name)).as_deref(), Some(orig.as_slice()));
        assert_eq!(fs.content(&src_path(name)), None);
    }
    assert!(fs.file_paths().iter().all(|p| !p.to_string_lossy().contains(".part-")));
    let checksum_name = checksum_file_name(id, NOW);
    let manifest_text =
        String::from_utf8(fs.content(&dst_path(&checksum_name)).expect("Prüfsummenliste fehlt")).unwrap();
    let parsed = parse_checksums(&manifest_text).expect("Prüfsummenliste ungültig");
    assert_eq!(parsed.len(), files.len());
    for (name, orig) in files {
        let expected_hash = Hash::of(orig);
        assert!(parsed.iter().any(|(p, h)| p == name && *h == expected_hash));
    }
    assert!(fs.content(&dst_path(&readme_file_name(id, NOW))).is_some());
    assert!(journal.files(id).unwrap().iter().all(|f| f.state == FileState::Deleted));
}

// ---------------------------------------------------------------------------------------------------------------
// 1. F1: Verknüpfungen und identische Zwillinge beim Aufräumen

#[test]
fn f1_recycle_rejects_alias_twin_in_plan_and_keeps_it_at_runtime() {
    let data = sample_data(1, 4096);
    let src = PathBuf::from(format!(r"E:\{REC_SRC_DIR}\Light_001.fit"));
    let twin = PathBuf::from(format!(r"D:\{REC_TWIN_DIR}\Light_001.fit"));
    let req = RecycleRequest {
        project_id: None,
        title: "Aufräumen mit Alias-Zwilling".to_string(),
        items: vec![RecycleItem {
            path: src.clone(),
            twin: Some(RecycleTwin { path: twin.clone(), range: (0, 4096), twin_range: (0, 4096) }),
        }],
        roots: default_roots(),
    };

    // (a) Gleichheit schon beim Planen bekannt: Problem im Plan, Posten fällt nicht still weg.
    let fs_plan = make_base_fs();
    fs_plan.put(&src, &data);
    fs_plan.put(&twin, &data);
    fs_plan.declare_same_file(&src, &twin);
    let bad_plan = plan_recycle(&fs_plan, &req).unwrap();
    assert!(!bad_plan.is_ready());
    assert_eq!(bad_plan.files.len(), 1, "Posten darf nicht still wegfallen");
    assert!(
        bad_plan.problems.iter().any(|p| p.contains("dieselbe Datei")),
        "Problem zu identischem Zwilling erwartet: {:?}",
        bad_plan.problems
    );

    // (b) Gleichheit erst nach dem Planen erklärt: Ausführung behält die Datei (`Kept`), nichts im Papierkorb.
    let (_tmp, db_path) = new_db();
    let fs_run = make_base_fs();
    fs_run.put(&src, &data);
    fs_run.put(&twin, &data);
    let ready_plan = plan_recycle(&fs_run, &req).unwrap();
    assert!(ready_plan.is_ready(), "unerwartete Probleme: {:?}", ready_plan.problems);

    fs_run.declare_same_file(&src, &twin);
    let expected = data.clone();
    let src_check = src.clone();
    fs_run.set_invariant(move |view| {
        if view.content(&src_check) == Some(expected.as_slice()) {
            Ok(())
        } else {
            Err("Einzige Datei wurde trotz Alias-Zwilling entfernt".to_string())
        }
    });

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&ready_plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    let state = run_job(&fs_run, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();

    assert_eq!(state, JobState::Done);
    let db_files = journal.files(id).unwrap();
    assert_eq!(db_files.len(), 1);
    assert_eq!(db_files[0].state, FileState::Kept);
    assert!(
        db_files[0].message.as_deref().unwrap_or_default().contains("dieselbe Datei"),
        "Meldung erwartet: {:?}",
        db_files[0].message
    );
    assert!(fs_run.recycled().is_empty());
    assert_eq!(fs_run.content(&src).as_deref(), Some(data.as_slice()));
    assert!(fs_run.violations().is_empty(), "{:?}", fs_run.violations());
}

#[test]
fn f1_recycle_rejects_link_in_parent_path_of_item_or_twin() {
    let data = sample_data(2, 4096);

    // Verknüpfung im Elternpfad eines Postens: `put` zuerst, dann `put_other` auf den Elternordner.
    let fs_item_link = make_base_fs();
    let linked_src = PathBuf::from(r"E:\Astro\Link\Light_001.fit");
    let clean_twin = PathBuf::from(format!(r"D:\{REC_TWIN_DIR}\Light_001.fit"));
    fs_item_link.put(&linked_src, &data);
    fs_item_link.put_other(Path::new(r"E:\Astro\Link"));
    fs_item_link.put(&clean_twin, &data);

    let plan_item = plan_recycle(
        &fs_item_link,
        &RecycleRequest {
            project_id: Some(1),
            title: "Posten unter Verknüpfung".to_string(),
            items: vec![RecycleItem {
                path: linked_src,
                twin: Some(RecycleTwin { path: clean_twin, range: (0, 4096), twin_range: (0, 4096) }),
            }],
            roots: default_roots(),
        },
    )
    .unwrap();
    assert!(!plan_item.is_ready());
    assert_eq!(plan_item.files.len(), 1);
    assert!(
        plan_item.problems.iter().any(|p| p.contains("Verknüpfung")),
        "Verknüpfungsproblem erwartet: {:?}",
        plan_item.problems
    );

    // Verknüpfung im Elternpfad des Zwillings.
    let fs_twin_link = make_base_fs();
    let clean_src = PathBuf::from(format!(r"E:\{REC_SRC_DIR}\Light_001.fit"));
    let linked_twin = PathBuf::from(r"D:\Archiv\Link\Light_001.fit");
    fs_twin_link.put(&clean_src, &data);
    fs_twin_link.put(&linked_twin, &data);
    fs_twin_link.put_other(Path::new(r"D:\Archiv\Link"));

    let plan_twin = plan_recycle(
        &fs_twin_link,
        &RecycleRequest {
            project_id: Some(1),
            title: "Zwilling unter Verknüpfung".to_string(),
            items: vec![RecycleItem {
                path: clean_src,
                twin: Some(RecycleTwin { path: linked_twin, range: (0, 4096), twin_range: (0, 4096) }),
            }],
            roots: default_roots(),
        },
    )
    .unwrap();
    assert!(!plan_twin.is_ready());
    assert!(
        plan_twin.problems.iter().any(|p| p.contains("Verknüpfung")),
        "Verknüpfungsproblem beim Zwilling erwartet: {:?}",
        plan_twin.problems
    );
}

// ---------------------------------------------------------------------------------------------------------------
// 2. F2: Fremde `.part`-Datei unmittelbar vor `copy_new` nie löschen

#[test]
fn f2_foreign_part_created_before_copy_new_is_never_deleted() {
    let (op_names, _) = measure_clean_move_ops();
    let first_copy = nth_op(&op_names, "copy_new", 0);

    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    attach_transfer_invariant(&fs, &files);

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let foreign_part = dst_path(&part_name("Light_001.fit", id, NOW));
    let foreign_data = b"fremde zwischendatei vor copy_new".to_vec();
    fs.inject(Fault::CreateBefore(first_copy, foreign_part.clone(), foreign_data.clone()));

    let cancel = AtomicBool::new(false);
    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();

    assert_eq!(state, JobState::Paused);
    assert_eq!(journal.job(id).unwrap().state, JobState::Paused);
    assert_eq!(journal.files(id).unwrap()[0].state, FileState::Pending);
    assert_eq!(fs.content(&foreign_part).as_deref(), Some(foreign_data.as_slice()));
    for (name, orig) in &files {
        assert_eq!(fs.content(&src_path(name)).as_deref(), Some(orig.as_slice()));
    }

    // Auch ein weiterer Start oder Verwerfen rührt die fremde Datei nicht an.
    fs.clear_faults();
    assert_eq!(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap(), JobState::Paused);
    assert_eq!(fs.content(&foreign_part).as_deref(), Some(foreign_data.as_slice()));
    assert_eq!(discard_job(&fs, &mut journal, id, &now).unwrap(), JobState::Cancelled);
    assert_eq!(fs.content(&foreign_part).as_deref(), Some(foreign_data.as_slice()));
    assert!(fs.violations().is_empty(), "{:?}", fs.violations());
}

// ---------------------------------------------------------------------------------------------------------------
// 3. F3: Ersetzte Zieldatei zwischen `rename_new` und `probe` darf nicht `Verified` werden

#[test]
fn f3_target_replaced_between_rename_and_probe_pauses_without_verified() {
    let (op_names, op_paths) = measure_clean_move_ops();
    let first_rename = nth_op(&op_names, "rename_new", 0);
    let probe_after_rename = first_rename + 1;
    assert_eq!(op_names[(probe_after_rename - 1) as usize], "probe");
    assert!(op_paths[(probe_after_rename - 1) as usize].ends_with("Light_001.fit"));

    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    attach_transfer_invariant(&fs, &files);

    let dst1 = dst_path("Light_001.fit");
    let foreign = vec![0xAA; FILE_SIZE];
    fs.inject(Fault::RemoveBefore(probe_after_rename, dst1.clone()));
    fs.inject(Fault::CreateBefore(probe_after_rename, dst1.clone(), foreign.clone()));

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();

    assert_eq!(state, JobState::Paused);
    let msg = journal.job(id).unwrap().message.unwrap_or_default();
    assert!(msg.contains("nach dem Umbenennen"), "Meldung erwartet: {msg}");
    let db_files = journal.files(id).unwrap();
    assert_ne!(db_files[0].state, FileState::Verified);
    assert_eq!(db_files[0].state, FileState::Copying);
    assert_eq!(fs.content(&dst1).as_deref(), Some(foreign.as_slice()));
    for (name, orig) in &files {
        assert_eq!(fs.content(&src_path(name)).as_deref(), Some(orig.as_slice()));
    }
    assert!(fs.violations().is_empty(), "{:?}", fs.violations());
}

// ---------------------------------------------------------------------------------------------------------------
// 4. R1: `CorruptWrite` im ersten und `CrashMidWrite` im zweiten Versuch -> Fortsetzen und Verwerfen

#[test]
fn r1_corrupt_then_crash_mid_write_recovers_on_resume_and_cleans_on_discard() {
    let (op_names, _) = measure_clean_move_ops();
    let first_copy = nth_op(&op_names, "copy_new", 0);

    // Operationsnummer des zweiten Versuchs derselben Datei messen.
    let retry_copy = {
        let (_tmp, db_path) = new_db();
        let (probe_fs, _files, plan) = setup_transfer(3, JobKind::Move, true);
        probe_fs.inject(Fault::CorruptWrite(first_copy));
        let mut journal = Journal::open(&db_path).unwrap();
        let id = journal.create_job(&plan, NOW).unwrap();
        let cancel = AtomicBool::new(false);
        assert_eq!(run_job(&probe_fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap(), JobState::Done);
        let op = nth_op(&probe_fs.op_names(), "copy_new", 1);
        assert!(probe_fs.op_paths()[(op - 1) as usize].to_string_lossy().contains("Light_001.fit"));
        op
    };

    // (a) Fortsetzen läuft durch und endet `Done`.
    {
        let (_tmp, db_path) = new_db();
        let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
        attach_transfer_invariant(&fs, &files);
        fs.inject(Fault::CorruptWrite(first_copy));
        fs.inject(Fault::CrashMidWrite(retry_copy));

        let mut journal = Journal::open(&db_path).unwrap();
        let id = journal.create_job(&plan, NOW).unwrap();
        let cancel = AtomicBool::new(false);
        assert_crashed(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap_err());

        let part1 = dst_path(&part_name("Light_001.fit", id, NOW));
        assert!(fs.content(&part1).is_some(), "halbe Zwischendatei aus Versuch 2 erwartet");
        let after_crash = journal.files(id).unwrap();
        assert_eq!(after_crash[0].state, FileState::Copying);
        assert_eq!(after_crash[0].dst_file_id, None, "alte Datei-ID muss vor dem zweiten Versuch gelöscht sein");

        drop(journal);
        let mut journal = restart_journal(&db_path, &fs);
        let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();
        assert_eq!(state, JobState::Done);
        assert_cleanly_moved(&fs, &journal, id, &files);
    }

    // (b) Verwerfen entfernt die eigene halbe Datei aus dem zweiten Versuch.
    {
        let (_tmp, db_path) = new_db();
        let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
        attach_transfer_invariant(&fs, &files);
        fs.inject(Fault::CorruptWrite(first_copy));
        fs.inject(Fault::CrashMidWrite(retry_copy));

        let mut journal = Journal::open(&db_path).unwrap();
        let id = journal.create_job(&plan, NOW).unwrap();
        let cancel = AtomicBool::new(false);
        assert_crashed(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap_err());

        let part1 = dst_path(&part_name("Light_001.fit", id, NOW));
        assert!(fs.content(&part1).is_some());

        drop(journal);
        let mut journal = restart_journal(&db_path, &fs);
        let state = discard_job(&fs, &mut journal, id, &now).unwrap();
        assert_eq!(state, JobState::Cancelled);
        assert_eq!(fs.content(&part1), None, "eigene halbe Zwischendatei muss beim Verwerfen entfernt werden");
        assert!(fs.file_paths().iter().all(|p| !p.to_string_lossy().to_ascii_lowercase().starts_with(r"d:\archiv")));
        assert!(fs.dir_paths().iter().all(|d| !d.to_string_lossy().to_ascii_lowercase().starts_with(r"d:\archiv")));
        for (name, orig) in &files {
            assert_eq!(fs.content(&src_path(name)).as_deref(), Some(orig.as_slice()));
        }
        assert_eq!(journal.files(id).unwrap()[0].state, FileState::Pending);
        assert!(fs.violations().is_empty(), "{:?}", fs.violations());
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 5. R2: `discard_job` (geänderte Kopie, Absturz nach `rename_new`, `Kept` über Absturz hinweg)

/// Liefert die `write_new`-Nummer nach dem Manifest sowie die ersten beiden `remove_if_unchanged`-Nummern beim
/// anschließenden Verwerfen.
fn measure_discard_after_manifest() -> (u64, u64, u64) {
    let (op_names, _) = measure_clean_move_ops();
    let second_write = nth_op(&op_names, "write_new", 1);

    let (_tmp, db_path) = new_db();
    let (fs, _files, plan) = setup_transfer(3, JobKind::Move, true);
    fs.inject(Fault::CrashAfter(second_write));

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    assert_crashed(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap_err());
    drop(journal);

    let mut journal = restart_journal(&db_path, &fs);
    let before_discard = fs.ops() as usize;
    assert_eq!(discard_job(&fs, &mut journal, id, &now).unwrap(), JobState::Cancelled);

    let rm_ops: Vec<u64> = fs
        .op_names()
        .into_iter()
        .zip(fs.op_paths())
        .enumerate()
        .skip(before_discard)
        .filter(|(_, (name, path))| {
            *name == "remove_if_unchanged" && path.to_string_lossy().to_ascii_lowercase().starts_with(r"d:\")
        })
        .map(|(i, _)| i as u64 + 1)
        .collect();
    assert_eq!(rm_ops.len(), 3, "Drei remove_if_unchanged am Ziel erwartet: {rm_ops:?}");
    (second_write, rm_ops[0], rm_ops[1])
}

#[test]
fn r2_1_discard_keeps_modified_target_copy_and_manifest() {
    let (second_write, rm1, _) = measure_discard_after_manifest();

    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    attach_transfer_invariant(&fs, &files);
    fs.inject(Fault::CrashAfter(second_write));

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    assert_crashed(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap_err());
    drop(journal);

    let mut journal = restart_journal(&db_path, &fs);
    let dst1 = dst_path("Light_001.fit");
    // Unmittelbar vor `remove_if_unchanged` verändert: Kopie darf nicht gelöscht werden.
    fs.inject(Fault::ModifyBefore(rm1, dst1.clone()));

    let state = discard_job(&fs, &mut journal, id, &now).unwrap();
    assert_eq!(state, JobState::Cancelled);

    let db_files = journal.files(id).unwrap();
    assert_eq!(db_files[0].state, FileState::Kept);
    assert_eq!(db_files[1].state, FileState::Removed);
    assert_eq!(db_files[2].state, FileState::Removed);

    let kept_bytes = fs.content(&dst1).expect("Geänderte Kopie am Ziel muss bleiben");
    assert_ne!(kept_bytes, files[0].1);
    assert_eq!(fs.content(&dst_path("Light_002.fit")), None);
    assert_eq!(fs.content(&dst_path("Light_003.fit")), None);
    assert!(fs.content(&dst_path(&checksum_file_name(id, NOW))).is_some(), "Prüfsummenliste muss bleiben");
    assert!(fs.content(&dst_path(&readme_file_name(id, NOW))).is_some(), "Erklärung muss bleiben");
    for (name, orig) in &files {
        assert_eq!(fs.content(&src_path(name)).as_deref(), Some(orig.as_slice()));
    }
    assert!(fs.violations().is_empty(), "{:?}", fs.violations());
}

#[test]
fn r2_2_discard_removes_already_renamed_copy_after_crash_post_rename() {
    let (op_names, _) = measure_clean_move_ops();
    let first_rename = nth_op(&op_names, "rename_new", 0);

    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    attach_transfer_invariant(&fs, &files);
    fs.inject(Fault::CrashAfter(first_rename));

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    assert_crashed(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap_err());

    let after_crash = journal.files(id).unwrap();
    assert_eq!(after_crash[0].state, FileState::Copying);
    assert!(after_crash[0].dst_file_id.is_some());
    assert_eq!(after_crash[0].dst_stamp, None);
    assert_eq!(fs.content(&dst_path("Light_001.fit")).as_deref(), Some(files[0].1.as_slice()));

    drop(journal);
    let mut journal = restart_journal(&db_path, &fs);
    let state = discard_job(&fs, &mut journal, id, &now).unwrap();
    assert_eq!(state, JobState::Cancelled);
    assert_eq!(journal.files(id).unwrap()[0].state, FileState::Removed);
    assert!(fs.file_paths().iter().all(|p| !p.to_string_lossy().to_ascii_lowercase().starts_with(r"d:\archiv")));
    assert!(fs.dir_paths().iter().all(|d| !d.to_string_lossy().to_ascii_lowercase().starts_with(r"d:\archiv")));
    for (name, orig) in &files {
        assert_eq!(fs.content(&src_path(name)).as_deref(), Some(orig.as_slice()));
    }
    assert!(fs.violations().is_empty(), "{:?}", fs.violations());
}

#[test]
fn r2_3_discard_keeps_manifest_and_readme_when_resumed_after_kept_file() {
    let (second_write, rm1, rm2) = measure_discard_after_manifest();

    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    attach_transfer_invariant(&fs, &files);
    fs.inject(Fault::CrashAfter(second_write));

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    assert_crashed(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap_err());
    drop(journal);

    // Erster Verwerfen-Lauf: Datei 1 wird `Kept`, bei Datei 2 folgt ein Absturz.
    let mut journal = restart_journal(&db_path, &fs);
    let dst1 = dst_path("Light_001.fit");
    fs.inject(Fault::ModifyBefore(rm1, dst1.clone()));
    fs.inject(Fault::CrashBefore(rm2));
    assert_crashed(discard_job(&fs, &mut journal, id, &now).unwrap_err());
    assert_eq!(journal.job(id).unwrap().state, JobState::Cancelling);
    assert_eq!(journal.files(id).unwrap()[0].state, FileState::Kept);

    // Zweiter Verwerfen-Lauf: muss die schon auf `Kept` stehende Datei mitzählen -> Liste und Erklärung bleiben.
    drop(journal);
    let mut journal = restart_journal(&db_path, &fs);
    let state = discard_job(&fs, &mut journal, id, &now).unwrap();
    assert_eq!(state, JobState::Cancelled);

    let db_files = journal.files(id).unwrap();
    assert_eq!(db_files[0].state, FileState::Kept);
    assert_eq!(db_files[1].state, FileState::Removed);
    assert_eq!(db_files[2].state, FileState::Removed);
    assert!(fs.content(&dst1).is_some());
    assert_eq!(fs.content(&dst_path("Light_002.fit")), None);
    assert_eq!(fs.content(&dst_path("Light_003.fit")), None);
    assert!(fs.content(&dst_path(&checksum_file_name(id, NOW))).is_some(), "Prüfsummenliste muss bleiben");
    assert!(fs.content(&dst_path(&readme_file_name(id, NOW))).is_some(), "Erklärung muss bleiben");
    let msg = journal.job(id).unwrap().message.unwrap_or_default();
    assert!(msg.contains("1 Kopie"), "Meldung sollte 1 gebliebene Kopie nennen: {msg}");
    for (name, orig) in &files {
        assert_eq!(fs.content(&src_path(name)).as_deref(), Some(orig.as_slice()));
    }
    assert!(fs.violations().is_empty(), "{:?}", fs.violations());
}

// ---------------------------------------------------------------------------------------------------------------
// 6. R3: Zurückholen (`Copy`) setzt fehlende/geänderte Quelle bei fehlender Kopie auf `Skipped` mit Meldung

#[test]
fn r3_copy_resume_marks_missing_target_with_changed_or_missing_source_as_skipped() {
    // (a) Kopie am Ziel gelöscht und Quelle geändert.
    {
        let (_tmp, db_path) = new_db();
        let (fs, files, plan) = setup_transfer(3, JobKind::Copy, false);
        fs.set_capacity(VOL_D, (FILE_SIZE + FILE_SIZE / 2) as u64);

        let rest_expected: Vec<(String, Vec<u8>)> = files[1..].to_vec();
        fs.set_invariant(move |view| {
            for (name, bytes) in &rest_expected {
                if view.content(&src_path(name)) != Some(bytes.as_slice()) {
                    return Err(format!("Quelle {name} bei Copy verändert oder entfernt"));
                }
            }
            if view.content(&src_path("Light_001.fit")).is_none() {
                return Err("Quelle Light_001.fit bei Copy entfernt".to_string());
            }
            Ok(())
        });

        let mut journal = Journal::open(&db_path).unwrap();
        let id = journal.create_job(&plan, NOW).unwrap();
        let cancel = AtomicBool::new(false);
        assert_eq!(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap(), JobState::Paused);
        assert_eq!(journal.files(id).unwrap()[0].state, FileState::Verified);

        fs.set_capacity(VOL_D, 1 << 30);
        fs.remove_file(&dst_path("Light_001.fit")).unwrap();
        let mut changed = files[0].1.clone();
        changed[0] ^= 0xff;
        fs.put(&src_path("Light_001.fit"), &changed);

        let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();
        assert_eq!(state, JobState::Done);

        let db_files = journal.files(id).unwrap();
        assert_eq!(db_files[0].state, FileState::Skipped);
        assert!(
            db_files[0].message.as_deref().unwrap_or_default().contains("geändert"),
            "Dateimeldung erwartet: {:?}",
            db_files[0].message
        );
        assert_eq!(db_files[1].state, FileState::Verified);
        assert_eq!(db_files[2].state, FileState::Verified);

        let job_msg = journal.job(id).unwrap().message.unwrap_or_default();
        assert!(
            job_msg.contains("1 Datei") && job_msg.contains("nicht kopiert"),
            "Auftragsmeldung muss auf ausgelassene Datei hinweisen: {job_msg}"
        );
        assert_eq!(fs.content(&dst_path("Light_001.fit")), None);
        assert_eq!(fs.content(&dst_path("Light_002.fit")).as_deref(), Some(files[1].1.as_slice()));
        assert_eq!(fs.content(&dst_path("Light_003.fit")).as_deref(), Some(files[2].1.as_slice()));
        assert!(fs.violations().is_empty(), "{:?}", fs.violations());
    }

    // (b) Kopie am Ziel gelöscht und Quelle ebenfalls weg.
    {
        let (_tmp, db_path) = new_db();
        let (fs, files, plan) = setup_transfer(3, JobKind::Copy, false);
        fs.set_capacity(VOL_D, (FILE_SIZE + FILE_SIZE / 2) as u64);

        let mut journal = Journal::open(&db_path).unwrap();
        let id = journal.create_job(&plan, NOW).unwrap();
        let cancel = AtomicBool::new(false);
        assert_eq!(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap(), JobState::Paused);

        fs.set_capacity(VOL_D, 1 << 30);
        fs.remove_file(&dst_path("Light_001.fit")).unwrap();
        fs.remove_file(&src_path("Light_001.fit")).unwrap();

        let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();
        assert_eq!(state, JobState::Done);

        let db_files = journal.files(id).unwrap();
        assert_eq!(db_files[0].state, FileState::Skipped);
        assert!(
            db_files[0].message.as_deref().unwrap_or_default().contains("fehlt"),
            "Dateimeldung erwartet: {:?}",
            db_files[0].message
        );
        let job_msg = journal.job(id).unwrap().message.unwrap_or_default();
        assert!(job_msg.contains("nicht kopiert"), "{job_msg}");
        assert_eq!(fs.content(&dst_path("Light_002.fit")).as_deref(), Some(files[1].1.as_slice()));
        assert_eq!(fs.content(&dst_path("Light_003.fit")).as_deref(), Some(files[2].1.as_slice()));
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 7. R6: Fortsetzen eines Aufräumauftrags zählt bereits entsorgte Dateien mit

#[test]
fn r6_recycle_resume_counts_already_recycled_bytes_against_bin_limit() {
    let build = || {
        let fs = make_base_fs();
        let mut planned = Vec::new();
        let mut total_bytes = 0u64;
        for i in 1..=3 {
            let name = format!("Light_{i:03}.fit");
            let data = sample_data(i, FILE_SIZE);
            let rel_src = format!(r"{REC_SRC_DIR}\{name}");
            let rel_twin = format!(r"{REC_TWIN_DIR}\{name}");
            let src = PathBuf::from(format!(r"E:\{rel_src}"));
            let twin = PathBuf::from(format!(r"D:\{rel_twin}"));
            fs.put(&src, &data);
            fs.put(&twin, &data);
            let stamp = fs.stamp_of(&src).unwrap();
            total_bytes += stamp.size;
            planned.push(PlannedFile {
                rel_path: rel_src,
                stamp,
                twin: Some(PlannedTwin {
                    volume: VOL_D.to_string(),
                    path: rel_twin,
                    range: (0, FILE_SIZE as u64),
                    twin_range: (0, FILE_SIZE as u64),
                }),
            });
        }
        let plan = JobPlan {
            kind: JobKind::Recycle,
            project_id: None,
            title: "Aufräumen mit Größenprüfung".to_string(),
            source_volume: VOL_E.to_string(),
            source_dir: String::new(),
            target_volume: None,
            target_dir: None,
            write_manifest: false,
            files: planned,
            total_bytes,
            copy_bytes: 0,
            free_bytes: None,
            existing: 0,
            problems: Vec::new(),
            notes: Vec::new(),
        };
        (fs, plan)
    };

    let second_recycle = {
        let (_tmp, db_path) = new_db();
        let (probe_fs, plan) = build();
        let mut journal = Journal::open(&db_path).unwrap();
        let id = journal.create_job(&plan, NOW).unwrap();
        assert_eq!(run_job(&probe_fs, &mut journal, id, &AtomicBool::new(false), &now, &mut |_| {}).unwrap(), JobState::Done);
        nth_op(&probe_fs.op_names(), "recycle", 1)
    };

    let (_tmp, db_path) = new_db();
    let (fs, plan) = build();
    fs.inject(Fault::CrashBefore(second_recycle));

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    assert_crashed(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap_err());
    assert_eq!(journal.files(id).unwrap()[0].state, FileState::Recycled);
    assert_eq!(fs.recycled().len(), 1);

    drop(journal);
    let mut journal = restart_journal(&db_path, &fs);
    // Zwei verbliebene Dateien (400 KiB) passen unter 500 KiB, zusammen mit der ersten (600 KiB) aber nicht mehr.
    fs.set_recycle_bin(
        VOL_E,
        RecycleBin {
            max_bytes: (2 * FILE_SIZE + FILE_SIZE / 2) as u64,
            used_bytes: FILE_SIZE as u64,
            nuke_on_delete: false,
        },
    );

    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();
    assert_eq!(state, JobState::Paused);
    let msg = journal.job(id).unwrap().message.unwrap_or_default();
    assert!(msg.contains("Papierkorb"), "Meldung erwartet: {msg}");
    assert_eq!(fs.recycled().len(), 1, "Keine weitere Datei darf in den Papierkorb gelangen");
    assert!(fs.content(Path::new(&format!(r"E:\{REC_SRC_DIR}\Light_002.fit"))).is_some());
    assert!(fs.content(Path::new(&format!(r"E:\{REC_SRC_DIR}\Light_003.fit"))).is_some());
}

// ---------------------------------------------------------------------------------------------------------------
// 8. R7: Siril-Präfixzählung und echte Prüfung der Lights-Ordner auf der Platte

fn setup_siril_world(put_lights_on_disk: bool) -> (TempDir, Library, FakeFs) {
    let tmp = TempDir::new().unwrap();
    let db_path = tmp.path().join("index.db");
    let lib = Library::open(&db_path).unwrap();
    let conn = Connection::open(&db_path).unwrap();
    conn.execute(
        "INSERT INTO root (id, path, role, volume_guid, online) VALUES (1, ?1, 'library', ?2, 1)",
        params![r"E:\ZzLib", VOL_E],
    )
    .unwrap();
    conn.execute("INSERT INTO project (id, name, kind) VALUES (1, 'M31', 'deepsky')", []).unwrap();
    conn.execute(
        "INSERT INTO location (id, project_id, root_id, folder, link_source) VALUES (1, 1, 1, 'M31', 'library')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO folder (location_id, rel_path, kind, file_count, size_bytes) VALUES (1, 'lights', 'lights', 3, 300)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO folder (location_id, rel_path, kind, file_count, size_bytes) VALUES (1, 'process', 'process', 10, 9000)",
        [],
    )
    .unwrap();
    conn.execute("INSERT INTO light_set (id, location_id, rel_path, state) VALUES (1, 1, 'lights', 'present')", [])
        .unwrap();
    for name in ["l1.fit", "L2.fit", "l3.FIT"] {
        conn.execute(
            "INSERT INTO light (light_set_id, file_name, size_bytes, modified_ms) VALUES (1, ?1, 100, 0)",
            params![name],
        )
        .unwrap();
    }

    let fs = FakeFs::new();
    fs.add_volume(VOL_E, "E:", 1 << 30);
    let lights_dir = Path::new(r"E:\ZzLib\M31\lights");
    fs.put_dir(lights_dir);
    if put_lights_on_disk {
        for name in ["l1.fit", "L2.fit", "l3.FIT"] {
            fs.put(&lights_dir.join(name), &[0u8; 100]);
        }
    }
    let process_dir = Path::new(r"E:\ZzLib\M31\process");
    for prefix in ["", "pp_", "r_pp_"] {
        for i in 1..=3 {
            fs.put(&process_dir.join(format!("{prefix}light_{i:05}.fit")), &[0u8; 1000]);
        }
        fs.put(&process_dir.join(format!("{prefix}light_.seq")), &[0u8; 10]);
    }
    let log = [
        r"'E:\ZzLib\M31\lights\l1.fit' -> 'E:\ZzLib\M31\process\light_00001.fit'",
        r"'E:\ZzLib\M31\lights\L2.fit' -> 'E:\ZzLib\M31\process\light_00002.fit'",
        r"'E:\ZzLib\M31\lights\l3.FIT' -> 'E:\ZzLib\M31\process\light_00003.fit'",
    ]
    .join("\n");
    fs.put(&process_dir.join("light_conversion.txt"), log.as_bytes());
    (tmp, lib, fs)
}

#[test]
fn r7_siril_rejects_excess_pp_light_or_empty_lights_dir_on_disk() {
    // (a) Mehr `pp_light_` (und `r_pp_light_`) als Zeilen in `light_conversion.txt` -> kein Angebot.
    let (_tmp, lib, fs) = setup_siril_world(true);
    let roots = allowed_roots(&lib).unwrap();
    let baseline: Vec<_> = cleanup_offers(&lib, &roots, &fs)
        .unwrap()
        .into_iter()
        .filter(|o| o.kind == CleanupKind::SirilIntermediates)
        .collect();
    assert_eq!(baseline.len(), 1, "Mit genau 3 Bildern je Präfix muss es ein Angebot geben");

    let extra_pp = Path::new(r"E:\ZzLib\M31\process\pp_light_00004.fit");
    fs.put(extra_pp, &[0u8; 1000]);
    let with_extra_pp: Vec<_> = cleanup_offers(&lib, &roots, &fs)
        .unwrap()
        .into_iter()
        .filter(|o| o.kind == CleanupKind::SirilIntermediates)
        .collect();
    assert!(with_extra_pp.is_empty(), "Mehr pp_light_ als Log-Zeilen darf kein Angebot ergeben");

    fs.remove_file(extra_pp).unwrap();
    fs.put(Path::new(r"E:\ZzLib\M31\process\r_pp_light_00004.fit"), &[0u8; 1000]);
    let with_extra_rpp: Vec<_> = cleanup_offers(&lib, &roots, &fs)
        .unwrap()
        .into_iter()
        .filter(|o| o.kind == CleanupKind::SirilIntermediates)
        .collect();
    assert!(with_extra_rpp.is_empty(), "Mehr r_pp_light_ als Log-Zeilen darf kein Angebot ergeben");

    // (b) Index meldet Lights, aber der Ordner auf der Platte ist leer -> kein Angebot.
    let (_tmp_empty, lib_empty, fs_empty) = setup_siril_world(false);
    let roots_empty = allowed_roots(&lib_empty).unwrap();
    let empty_disk: Vec<_> = cleanup_offers(&lib_empty, &roots_empty, &fs_empty)
        .unwrap()
        .into_iter()
        .filter(|o| o.kind == CleanupKind::SirilIntermediates)
        .collect();
    assert!(empty_disk.is_empty(), "Leerer Lights-Ordner auf der Platte darf kein Siril-Angebot ergeben");
}
