use astro_archive::fake::{FakeFs, Fault};
use astro_archive::manifest::{checksum_file_name, parse_checksums, readme_file_name};
use astro_archive::run::{discard_job, part_name, run_job, skip_conflicts};
use astro_archive::{
    ArchiveError, FileState, Fs, FsErrorKind, Hash, JobId, JobKind, JobPlan, JobState, Journal, PlannedFile,
    PlannedTwin, RecycleBin,
};
use astro_index::Library;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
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
    // 0-Byte-Markierungen in der Wurzel lassen die Invariante erkennen, unter welchem Buchstaben E/D hängen.
    fs.put(Path::new(r"E:\_vol_e"), b"");
    fs.put(Path::new(r"D:\_vol_d"), b"");
    fs
}

fn setup_transfer(count: usize, kind: JobKind, write_manifest: bool) -> (FakeFs, Vec<(String, Vec<u8>)>, JobPlan) {
    let fs = make_base_fs();
    let mut files = Vec::with_capacity(count);
    let mut planned = Vec::with_capacity(count);
    let mut total_bytes = 0u64;

    for i in 1..=count {
        let name = format!("Light_{i:03}.fit");
        let data = sample_data(i, FILE_SIZE);
        let src_path = PathBuf::from(format!(r"E:\{SRC_DIR}\{name}"));
        fs.put(&src_path, &data);
        let stamp = fs.stamp_of(&src_path).unwrap();
        total_bytes += stamp.size;
        planned.push(PlannedFile { rel_path: name.clone(), stamp, twin: None });
        files.push((name, data));
    }

    let plan = JobPlan {
        kind,
        project_id: None,
        title: "Sichelnebel: lights archivieren".to_string(),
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
        let src_drive = ['E', 'G']
            .into_iter()
            .find(|d| view.content(Path::new(&format!("{d}:\\_vol_e"))).is_some());
        let dst_drive = ['D', 'F', 'H']
            .into_iter()
            .find(|d| view.content(Path::new(&format!("{d}:\\_vol_d"))).is_some());
        let (Some(src_d), Some(dst_d)) = (src_drive, dst_drive) else {
            return Ok(());
        };
        for (name, bytes) in &expected {
            let src_path = PathBuf::from(format!("{src_d}:\\{SRC_DIR}\\{name}"));
            let dst_path = PathBuf::from(format!("{dst_d}:\\{DST_DIR}\\{name}"));
            let at_src = view.content(&src_path) == Some(bytes.as_slice());
            let at_dst = view.content(&dst_path) == Some(bytes.as_slice());
            if !at_src && !at_dst {
                return Err(format!(
                    "Datei {name} fehlt mit ursprünglichem Inhalt sowohl an Quelle ({src_d}:) als auch am Ziel ({dst_d}:)"
                ));
            }
        }
        Ok(())
    });
}

fn assert_cleanly_moved(
    fs: &FakeFs,
    journal: &Journal,
    id: JobId,
    src_drive: char,
    dst_drive: char,
    files: &[(String, Vec<u8>)],
) {
    assert!(fs.violations().is_empty(), "Invarianten-Verletzungen: {:?}", fs.violations());

    for (name, orig) in files {
        let dst_path = PathBuf::from(format!("{dst_drive}:\\{DST_DIR}\\{name}"));
        assert_eq!(
            fs.content(&dst_path).as_deref(),
            Some(orig.as_slice()),
            "Ziel {name} fehlt oder weicht ab"
        );
        let src_path = PathBuf::from(format!("{src_drive}:\\{SRC_DIR}\\{name}"));
        assert_eq!(fs.content(&src_path), None, "Quelle {name} existiert noch");
    }

    let dirs = fs.dir_paths();
    let src_lights = format!("{src_drive}:\\{SRC_DIR}");
    let src_parent = format!("{src_drive}:\\Astro\\Sichel");
    assert!(
        !dirs.iter().any(|d| d.to_string_lossy().eq_ignore_ascii_case(&src_lights)),
        "Quellordner {src_lights} sollte entfernt sein"
    );
    assert!(
        dirs.iter().any(|d| d.to_string_lossy().eq_ignore_ascii_case(&src_parent)),
        "Übergeordneter Ordner {src_parent} muss bleiben"
    );

    let all_files = fs.file_paths();
    assert!(
        all_files.iter().all(|p| !p.to_string_lossy().contains(".part-")),
        "Übrig gebliebene .part-Dateien: {all_files:?}"
    );

    let dst_prefix = format!("{dst_drive}:\\{DST_DIR}\\").to_ascii_lowercase();
    let mut dst_names: Vec<String> = all_files
        .iter()
        .filter_map(|p| {
            let text = p.to_string_lossy();
            let lower = text.to_ascii_lowercase();
            lower.starts_with(&dst_prefix).then(|| text[dst_prefix.len()..].to_string())
        })
        .collect();
    dst_names.sort();

    // Alle Szenarien legen ihre Aufträge mit `NOW` an.
    let checksum_name = checksum_file_name(id, NOW);
    let readme_name = readme_file_name(id, NOW);
    let mut expected_names: Vec<String> = files.iter().map(|(n, _)| n.clone()).collect();
    expected_names.push(checksum_name.clone());
    expected_names.push(readme_name.clone());
    expected_names.sort();
    assert_eq!(dst_names, expected_names);

    let manifest_path = PathBuf::from(format!("{dst_drive}:\\{DST_DIR}\\{checksum_name}"));
    let manifest_text = String::from_utf8(fs.content(&manifest_path).expect("Prüfsummenliste fehlt")).unwrap();
    let parsed = parse_checksums(&manifest_text).expect("Prüfsummenliste ungültig");
    assert_eq!(parsed.len(), files.len());
    for (name, orig) in files {
        let expected_hash = Hash::of(orig);
        assert!(
            parsed.iter().any(|(p, h)| p == name && *h == expected_hash),
            "Prüfsumme für {name} fehlt oder falsch"
        );
    }

    let readme_path = PathBuf::from(format!("{dst_drive}:\\{DST_DIR}\\{readme_name}"));
    let readme_text = String::from_utf8(fs.content(&readme_path).expect("Erklärung fehlt")).unwrap();
    assert!(readme_text.contains(&checksum_name));

    let db_files = journal.files(id).unwrap();
    assert_eq!(db_files.len(), files.len());
    assert!(db_files.iter().all(|f| f.state == FileState::Deleted));
}

fn measure_clean_move_ops() -> (u64, Vec<&'static str>, Vec<PathBuf>) {
    let (_tmp, db_path) = new_db();
    let (fs, _files, plan) = setup_transfer(3, JobKind::Move, true);
    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();
    assert_eq!(state, JobState::Done);
    (fs.ops(), fs.op_names(), fs.op_paths())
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

fn restart_journal(db_path: &Path, fs: &FakeFs) -> Journal {
    fs.clear_faults();
    let mut journal = Journal::open(db_path).unwrap();
    let _ = journal.mark_interrupted(NOW + 1_000).unwrap();
    journal
}

fn assert_crashed(err: ArchiveError) {
    assert!(
        matches!(err, ArchiveError::Fs(ref e) if e.kind == FsErrorKind::Crashed),
        "Crashed erwartet, erhalten: {err:?}"
    );
}

fn setup_recycle(count: usize, header_diff_bytes: usize) -> (FakeFs, Vec<(String, Vec<u8>)>, JobPlan) {
    let fs = make_base_fs();
    let mut files = Vec::with_capacity(count);
    let mut planned = Vec::with_capacity(count);
    let mut total_bytes = 0u64;

    for i in 1..=count {
        let name = format!("Light_{i:03}.fit");
        let rel_src = format!(r"{REC_SRC_DIR}\{name}");
        let rel_twin = format!(r"{REC_TWIN_DIR}\{name}");
        let payload = sample_data(i, FILE_SIZE);

        let (src_bytes, twin_bytes) = if header_diff_bytes > 0 {
            let mut s = vec![0x11u8; header_diff_bytes];
            s.extend_from_slice(&payload);
            let mut t = vec![0x22u8; header_diff_bytes];
            t.extend_from_slice(&payload);
            (s, t)
        } else {
            (payload.clone(), payload)
        };

        let src_path = PathBuf::from(format!(r"E:\{rel_src}"));
        let twin_path = PathBuf::from(format!(r"D:\{rel_twin}"));
        fs.put(&src_path, &src_bytes);
        fs.put(&twin_path, &twin_bytes);

        let stamp = fs.stamp_of(&src_path).unwrap();
        total_bytes += stamp.size;
        let offset = header_diff_bytes as u64;
        let len = FILE_SIZE as u64;
        planned.push(PlannedFile {
            rel_path: rel_src,
            stamp,
            twin: Some(PlannedTwin {
                volume: VOL_D.to_string(),
                path: rel_twin,
                range: (offset, len),
                twin_range: (offset, len),
            }),
        });
        files.push((name, src_bytes));
    }

    let plan = JobPlan {
        kind: JobKind::Recycle,
        project_id: None,
        title: "Doppelte lights aufräumen".to_string(),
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
    (fs, files, plan)
}

#[test]
fn scenario_01_move_without_errors() {
    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    attach_transfer_invariant(&fs, &files);

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();

    assert_eq!(state, JobState::Done);
    assert_eq!(journal.job(id).unwrap().state, JobState::Done);
    assert_cleanly_moved(&fs, &journal, id, 'E', 'D', &files);
}

#[test]
fn scenario_02_copy_without_manifest() {
    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Copy, false);
    attach_transfer_invariant(&fs, &files);

    let orig_stamps: Vec<_> = files
        .iter()
        .map(|(n, _)| fs.stamp_of(&PathBuf::from(format!(r"E:\{SRC_DIR}\{n}"))).unwrap())
        .collect();

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();

    assert_eq!(state, JobState::Done);
    assert!(fs.violations().is_empty());

    for ((name, orig), orig_stamp) in files.iter().zip(orig_stamps) {
        let src_path = PathBuf::from(format!(r"E:\{SRC_DIR}\{name}"));
        let dst_path = PathBuf::from(format!(r"D:\{DST_DIR}\{name}"));
        assert_eq!(fs.content(&src_path).as_deref(), Some(orig.as_slice()));
        assert_eq!(fs.stamp_of(&src_path), Some(orig_stamp));
        assert_eq!(fs.content(&dst_path).as_deref(), Some(orig.as_slice()));
    }

    // Keine eigenen Dateien (_Pruefsummen- / _Archiv-) am Ziel.
    let dst_prefix = format!(r"d:\{DST_DIR}\").to_ascii_lowercase();
    let dst_files: Vec<_> = fs
        .file_paths()
        .into_iter()
        .filter(|p| p.to_string_lossy().to_ascii_lowercase().starts_with(&dst_prefix))
        .collect();
    assert_eq!(dst_files.len(), files.len());

    let db_files = journal.files(id).unwrap();
    assert!(db_files.iter().all(|f| f.state == FileState::Verified));
}

#[test]
fn scenario_03_crash_before_and_after_every_operation() {
    let (n_ops, _, _) = measure_clean_move_ops();
    assert!(n_ops > 0);
    let (_tmp, db_path) = new_db();

    for n in 1..=n_ops {
        for fault in [Fault::CrashBefore(n), Fault::CrashAfter(n)] {
            let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
            attach_transfer_invariant(&fs, &files);
            fs.inject(fault.clone());

            let mut journal = Journal::open(&db_path).unwrap();
            let id = journal.create_job(&plan, NOW).unwrap();
            let cancel = AtomicBool::new(false);

            let err = match run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}) {
                Err(err) => err,
                Ok(state) => panic!("Absturz erwartet bei {fault:?}, erhalten: {state:?}"),
            };
            assert_crashed(err);

            drop(journal);
            let mut journal = restart_journal(&db_path, &fs);
            let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();
            assert_eq!(state, JobState::Done, "Wiederanlauf fehlgeschlagen nach {fault:?}");
            assert_cleanly_moved(&fs, &journal, id, 'E', 'D', &files);
        }
    }
}

#[test]
fn scenario_04_crash_mid_write_on_every_copy_and_write() {
    let (_, op_names, _) = measure_clean_move_ops();
    let write_ops: Vec<u64> = op_names
        .iter()
        .enumerate()
        .filter(|(_, name)| matches!(**name, "copy_new" | "write_new"))
        .map(|(i, _)| i as u64 + 1)
        .collect();
    assert!(write_ops.len() >= 5, "Mindestens 3 copy_new und 2 write_new erwartet: {write_ops:?}");

    let (_tmp, db_path) = new_db();
    for op in write_ops {
        let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
        attach_transfer_invariant(&fs, &files);
        fs.inject(Fault::CrashMidWrite(op));

        let mut journal = Journal::open(&db_path).unwrap();
        let id = journal.create_job(&plan, NOW).unwrap();
        let cancel = AtomicBool::new(false);

        let err = match run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}) {
            Err(err) => err,
            Ok(state) => panic!("CrashMidWrite({op}) erwartet, erhalten: {state:?}"),
        };
        assert_crashed(err);

        drop(journal);
        let mut journal = restart_journal(&db_path, &fs);
        let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();
        assert_eq!(state, JobState::Done, "Wiederanlauf nach CrashMidWrite({op}) fehlgeschlagen");
        assert_cleanly_moved(&fs, &journal, id, 'E', 'D', &files);
    }
}

#[test]
fn scenario_05_two_crashes() {
    let (n_ops, _, _) = measure_clean_move_ops();
    let (_tmp, db_path) = new_db();

    for n in (1..=n_ops).step_by(3) {
        // Zuerst die Länge des zweiten Laufs nach CrashBefore(n) messen.
        let second_run_ops = {
            let (probe_fs, _files, plan) = setup_transfer(3, JobKind::Move, true);
            probe_fs.inject(Fault::CrashBefore(n));
            let mut journal = Journal::open(&db_path).unwrap();
            let id = journal.create_job(&plan, NOW).unwrap();
            let cancel = AtomicBool::new(false);
            assert_crashed(run_job(&probe_fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap_err());
            let before = probe_fs.ops();
            drop(journal);
            let mut journal = restart_journal(&db_path, &probe_fs);
            let state = run_job(&probe_fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();
            assert_eq!(state, JobState::Done);
            probe_fs.ops() - before
        };

        let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
        attach_transfer_invariant(&fs, &files);
        fs.inject(Fault::CrashBefore(n));

        let mut journal = Journal::open(&db_path).unwrap();
        let id = journal.create_job(&plan, NOW).unwrap();
        let cancel = AtomicBool::new(false);

        assert_crashed(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap_err());
        let after_first = fs.ops();
        drop(journal);

        let mut journal = restart_journal(&db_path, &fs);
        let mid = (second_run_ops / 2).max(1);
        fs.inject(Fault::CrashBefore(after_first + mid));
        assert_crashed(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap_err());
        drop(journal);

        let mut journal = restart_journal(&db_path, &fs);
        let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();
        assert_eq!(state, JobState::Done, "Dritter Lauf fehlgeschlagen bei n={n}, mid={mid}");
        assert_cleanly_moved(&fs, &journal, id, 'E', 'D', &files);
    }
}

#[test]
fn scenario_06_disk_full_on_second_copy_then_resume() {
    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    fs.set_capacity(VOL_D, (FILE_SIZE + FILE_SIZE / 2) as u64);
    attach_transfer_invariant(&fs, &files);

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);

    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();
    assert_eq!(state, JobState::Paused);
    let msg = journal.job(id).unwrap().message.unwrap_or_default();
    assert!(msg.to_lowercase().contains("voll"), "Meldung sollte 'voll' enthalten: {msg}");
    assert!(fs.file_paths().iter().all(|p| !p.to_string_lossy().contains(".part-")));
    for (name, orig) in &files {
        assert_eq!(fs.content(&PathBuf::from(format!(r"E:\{SRC_DIR}\{name}"))).as_deref(), Some(orig.as_slice()));
    }

    fs.set_capacity(VOL_D, 1 << 30);
    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();
    assert_eq!(state, JobState::Done);
    assert_cleanly_moved(&fs, &journal, id, 'E', 'D', &files);
}

#[test]
fn scenario_07_unplug_d_during_copy_then_replug_as_f() {
    let (_, op_names, _) = measure_clean_move_ops();
    let second_copy = nth_op(&op_names, "copy_new", 1);

    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    attach_transfer_invariant(&fs, &files);
    fs.inject(Fault::UnplugBefore(second_copy, VOL_D.to_string()));

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);

    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();
    assert_eq!(state, JobState::Paused);
    let msg = journal.job(id).unwrap().message.unwrap_or_default();
    assert!(
        msg.to_lowercase().contains("laufwerk") || msg.contains(VOL_D),
        "Meldung sollte fehlendes Laufwerk nennen: {msg}"
    );
    for (name, orig) in &files {
        assert_eq!(fs.content(&PathBuf::from(format!(r"E:\{SRC_DIR}\{name}"))).as_deref(), Some(orig.as_slice()));
    }

    fs.clear_faults();
    fs.plug(VOL_D, "F:");
    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();
    assert_eq!(state, JobState::Done);
    assert_cleanly_moved(&fs, &journal, id, 'E', 'F', &files);
}

#[test]
fn scenario_08_unplug_d_during_delete_then_replug() {
    let (_, op_names, op_paths) = measure_clean_move_ops();
    let second_src_remove = op_names
        .iter()
        .zip(&op_paths)
        .enumerate()
        .filter(|(_, (name, path))| **name == "remove_if_unchanged" && path.to_string_lossy().starts_with("E:"))
        .nth(1)
        .map(|(i, _)| i as u64 + 1)
        .expect("Zweites remove_file an Quelle nicht gefunden");

    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    attach_transfer_invariant(&fs, &files);
    fs.inject(Fault::UnplugBefore(second_src_remove, VOL_D.to_string()));

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);

    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();
    assert_eq!(state, JobState::Paused);

    fs.clear_faults();
    fs.plug(VOL_D, "D:");
    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();
    assert_eq!(state, JobState::Done);
    assert_cleanly_moved(&fs, &journal, id, 'E', 'D', &files);
}

#[test]
fn scenario_09_unplug_e_during_copy_then_replug_as_g() {
    let (_, op_names, _) = measure_clean_move_ops();
    let second_copy = nth_op(&op_names, "copy_new", 1);

    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    attach_transfer_invariant(&fs, &files);
    fs.inject(Fault::UnplugBefore(second_copy, VOL_E.to_string()));

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);

    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();
    assert_eq!(state, JobState::Paused);

    fs.clear_faults();
    fs.plug(VOL_E, "G:");
    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();
    assert_eq!(state, JobState::Done);
    assert_cleanly_moved(&fs, &journal, id, 'G', 'D', &files);
}

#[test]
fn scenario_10_corrupt_write_recovers_once_and_pauses_twice() {
    let (_, op_names, _) = measure_clean_move_ops();
    let second_copy = nth_op(&op_names, "copy_new", 1);

    // Einmaliger Bitkipper: Wiederholung heilt es -> Done.
    let (_tmp, db_path) = new_db();
    let (fs_once, files, plan) = setup_transfer(3, JobKind::Move, true);
    attach_transfer_invariant(&fs_once, &files);
    fs_once.inject(Fault::CorruptWrite(second_copy));

    let mut journal = Journal::open(&db_path).unwrap();
    let id_once = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);

    let state = run_job(&fs_once, &mut journal, id_once, &cancel, &now, &mut |_| {}).unwrap();
    assert_eq!(state, JobState::Done);
    assert_cleanly_moved(&fs_once, &journal, id_once, 'E', 'D', &files);

    // Aus dem erfolgreichen Wiederholungs-Lauf die genaue Nummer des zweiten Versuchs derselben Datei ablesen.
    let retry_copy = nth_op(&fs_once.op_names(), "copy_new", 2);

    // Zweimal hintereinander korrupt bei derselben Datei -> Paused.
    let (fs_twice, files2, plan2) = setup_transfer(3, JobKind::Move, true);
    attach_transfer_invariant(&fs_twice, &files2);
    fs_twice.inject(Fault::CorruptWrite(second_copy));
    fs_twice.inject(Fault::CorruptWrite(retry_copy));

    let id_twice = journal.create_job(&plan2, NOW).unwrap();
    let state = run_job(&fs_twice, &mut journal, id_twice, &cancel, &now, &mut |_| {}).unwrap();
    assert_eq!(state, JobState::Paused);
    let msg = journal.job(id_twice).unwrap().message.unwrap_or_default();
    assert!(msg.to_lowercase().contains("prüfsumme"), "Meldung sollte 'Prüfsumme' enthalten: {msg}");
    assert!(fs_twice.file_paths().iter().all(|p| !p.to_string_lossy().contains(".part-")));
    for (name, orig) in &files2 {
        assert_eq!(
            fs_twice.content(&PathBuf::from(format!(r"E:\{SRC_DIR}\{name}"))).as_deref(),
            Some(orig.as_slice())
        );
    }
    assert!(fs_twice.violations().is_empty());
}

#[test]
fn scenario_11_modify_source_before_delete_keeps_it() {
    let (_, op_names, op_paths) = measure_clean_move_ops();
    let first_rm = op_names
        .iter()
        .zip(&op_paths)
        .enumerate()
        .find(|(_, (name, path))| **name == "remove_if_unchanged" && path.to_string_lossy().starts_with("E:"))
        .map(|(i, _)| i as u64 + 1)
        .expect("Erstes remove_file nicht gefunden");

    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    let src2 = PathBuf::from(format!(r"E:\{SRC_DIR}\Light_002.fit"));
    fs.inject(Fault::ModifyBefore(first_rm, src2.clone()));

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();

    assert_eq!(state, JobState::Done);
    let job = journal.job(id).unwrap();
    assert!(
        job.message.as_deref().is_some_and(|m| m.contains('1')),
        "Auftragsmeldung sollte 1 Datei nennen: {:?}",
        job.message
    );

    let db_files = journal.files(id).unwrap();
    assert_eq!(db_files[0].state, FileState::Deleted);
    assert_eq!(db_files[1].state, FileState::Kept);
    assert!(
        db_files[1].message.as_deref().is_some_and(|m| m.to_lowercase().contains("geändert")),
        "Dateimeldung sollte 'geändert' enthalten: {:?}",
        db_files[1].message
    );
    assert_eq!(db_files[2].state, FileState::Deleted);

    let mut expected_modified = files[1].1.clone();
    if let Some(last) = expected_modified.last_mut() {
        *last ^= 0xff;
    }
    assert_eq!(fs.content(&src2).as_deref(), Some(expected_modified.as_slice()));
    assert_eq!(
        fs.content(&PathBuf::from(format!(r"D:\{DST_DIR}\Light_002.fit"))).as_deref(),
        Some(files[1].1.as_slice())
    );
    assert!(fs.dir_paths().iter().any(|d| d.to_string_lossy().eq_ignore_ascii_case(&format!(r"E:\{SRC_DIR}"))));
}

#[test]
fn scenario_12_touch_source_before_delete_keeps_it() {
    let (_, op_names, op_paths) = measure_clean_move_ops();
    let first_rm = op_names
        .iter()
        .zip(&op_paths)
        .enumerate()
        .find(|(_, (name, path))| **name == "remove_if_unchanged" && path.to_string_lossy().starts_with("E:"))
        .map(|(i, _)| i as u64 + 1)
        .expect("Erstes remove_file nicht gefunden");

    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    attach_transfer_invariant(&fs, &files);
    let src2 = PathBuf::from(format!(r"E:\{SRC_DIR}\Light_002.fit"));
    fs.inject(Fault::TouchBefore(first_rm, src2.clone()));

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();

    assert_eq!(state, JobState::Done);
    let db_files = journal.files(id).unwrap();
    assert_eq!(db_files[0].state, FileState::Deleted);
    assert_eq!(db_files[1].state, FileState::Kept);
    assert_eq!(db_files[2].state, FileState::Deleted);
    assert_eq!(fs.content(&src2).as_deref(), Some(files[1].1.as_slice()));
    assert!(fs.dir_paths().iter().any(|d| d.to_string_lossy().eq_ignore_ascii_case(&format!(r"E:\{SRC_DIR}"))));
    assert!(fs.violations().is_empty());
}

#[test]
fn scenario_13_locked_source_is_kept() {
    let (_, op_names, op_paths) = measure_clean_move_ops();
    let first_rm = op_names
        .iter()
        .zip(&op_paths)
        .enumerate()
        .find(|(_, (name, path))| **name == "remove_if_unchanged" && path.to_string_lossy().starts_with("E:"))
        .map(|(i, _)| i as u64 + 1)
        .expect("Erstes remove_file nicht gefunden");

    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    attach_transfer_invariant(&fs, &files);
    let src2 = PathBuf::from(format!(r"E:\{SRC_DIR}\Light_002.fit"));
    fs.inject(Fault::LockBefore(first_rm, src2.clone()));

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();

    assert_eq!(state, JobState::Done);
    let db_files = journal.files(id).unwrap();
    assert_eq!(db_files[0].state, FileState::Deleted);
    assert_eq!(db_files[1].state, FileState::Kept);
    assert!(
        db_files[1].message.as_deref().is_some_and(|m| m.to_lowercase().contains("benutzung")),
        "Dateimeldung sollte 'Benutzung' enthalten: {:?}",
        db_files[1].message
    );
    assert_eq!(db_files[2].state, FileState::Deleted);
    assert_eq!(fs.content(&src2).as_deref(), Some(files[1].1.as_slice()));
    assert!(fs.violations().is_empty());
}

#[test]
fn scenario_14_target_removed_before_delete_pauses_and_keeps_source() {
    let (_, op_names, op_paths) = measure_clean_move_ops();
    let first_rm = op_names
        .iter()
        .zip(&op_paths)
        .enumerate()
        .find(|(_, (name, path))| **name == "remove_if_unchanged" && path.to_string_lossy().starts_with("E:"))
        .map(|(i, _)| i as u64 + 1)
        .expect("Erstes remove_file nicht gefunden");

    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    let dst2 = PathBuf::from(format!(r"D:\{DST_DIR}\Light_002.fit"));
    let src2 = PathBuf::from(format!(r"E:\{SRC_DIR}\Light_002.fit"));
    fs.inject(Fault::RemoveBefore(first_rm, dst2));

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();

    assert_eq!(state, JobState::Paused);
    let msg = journal.job(id).unwrap().message.unwrap_or_default();
    assert!(
        msg.to_lowercase().contains("kopie am ziel"),
        "Meldung sollte 'Kopie am Ziel' enthalten: {msg}"
    );
    assert_eq!(fs.content(&src2).as_deref(), Some(files[1].1.as_slice()));
    let db_files = journal.files(id).unwrap();
    assert_ne!(db_files[1].state, FileState::Deleted);
}

#[test]
fn scenario_15_target_replaced_with_foreign_file_pauses() {
    let (_, op_names, op_paths) = measure_clean_move_ops();
    let first_rm = op_names
        .iter()
        .zip(&op_paths)
        .enumerate()
        .find(|(_, (name, path))| **name == "remove_if_unchanged" && path.to_string_lossy().starts_with("E:"))
        .map(|(i, _)| i as u64 + 1)
        .expect("Erstes remove_file nicht gefunden");

    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    let dst2 = PathBuf::from(format!(r"D:\{DST_DIR}\Light_002.fit"));
    let src2 = PathBuf::from(format!(r"E:\{SRC_DIR}\Light_002.fit"));
    // Gleiche Größe wie das Original, damit die Prüfung auf dst_file_id greift.
    fs.inject(Fault::RemoveBefore(first_rm, dst2.clone()));
    fs.inject(Fault::CreateBefore(first_rm, dst2, vec![0xEE; FILE_SIZE]));

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();

    assert_eq!(state, JobState::Paused);
    let msg = journal.job(id).unwrap().message.unwrap_or_default();
    assert!(
        msg.to_lowercase().contains("kopie am ziel"),
        "Meldung sollte 'Kopie am Ziel' enthalten: {msg}"
    );
    assert_eq!(fs.content(&src2).as_deref(), Some(files[1].1.as_slice()));
    assert_ne!(journal.files(id).unwrap()[1].state, FileState::Deleted);
}

#[test]
fn scenario_16_existing_identical_target_file_is_same_and_not_copied() {
    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    let dst2 = PathBuf::from(format!(r"D:\{DST_DIR}\Light_002.fit"));
    fs.put(&dst2, &files[1].1);
    let orig_dst2_id = fs.stamp_of(&dst2).unwrap().file_id;
    attach_transfer_invariant(&fs, &files);

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();

    assert_eq!(state, JobState::Done);
    let copy_paths: Vec<PathBuf> = fs
        .op_names()
        .into_iter()
        .zip(fs.op_paths())
        .filter(|(name, _)| *name == "copy_new")
        .map(|(_, path)| path)
        .collect();
    assert_eq!(copy_paths.len(), 2, "Gleiche Datei darf nicht kopiert werden: {copy_paths:?}");
    assert!(copy_paths.iter().all(|p| !p.to_string_lossy().contains("Light_002.fit")));
    assert_eq!(fs.stamp_of(&dst2).unwrap().file_id, orig_dst2_id);
    assert_eq!(journal.files(id).unwrap()[1].dst_file_id, Some(orig_dst2_id));
    assert_cleanly_moved(&fs, &journal, id, 'E', 'D', &files);

    // Bei Copy bleibt der Zustand Same bis zum Ende erhalten.
    let (fs_copy, files_copy, plan_copy) = setup_transfer(3, JobKind::Copy, false);
    fs_copy.put(&dst2, &files_copy[1].1);
    let orig_copy_id = fs_copy.stamp_of(&dst2).unwrap().file_id;
    let copy_id = journal.create_job(&plan_copy, NOW).unwrap();
    assert_eq!(run_job(&fs_copy, &mut journal, copy_id, &cancel, &now, &mut |_| {}).unwrap(), JobState::Done);
    let copy_files = journal.files(copy_id).unwrap();
    assert_eq!(copy_files[0].state, FileState::Verified);
    assert_eq!(copy_files[1].state, FileState::Same);
    assert_eq!(copy_files[1].dst_file_id, Some(orig_copy_id));
    assert_eq!(copy_files[2].state, FileState::Verified);
}

#[test]
fn scenario_17_conflict_stops_before_copy_then_skip_conflicts_continues() {
    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    let dst2 = PathBuf::from(format!(r"D:\{DST_DIR}\Light_002.fit"));
    let foreign = b"fremde datei am ziel".to_vec();
    fs.put(&dst2, &foreign);
    attach_transfer_invariant(&fs, &files);

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);

    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();
    assert_eq!(state, JobState::Conflict);
    assert!(fs.op_names().iter().all(|name| *name != "copy_new"), "Bei Konflikt darf nichts kopiert werden");
    assert_eq!(journal.files(id).unwrap()[1].state, FileState::Conflict);
    for (name, orig) in &files {
        assert_eq!(fs.content(&PathBuf::from(format!(r"E:\{SRC_DIR}\{name}"))).as_deref(), Some(orig.as_slice()));
    }

    skip_conflicts(&mut journal, id, NOW + 500).unwrap();
    assert_eq!(journal.job(id).unwrap().state, JobState::Paused);
    assert_eq!(journal.files(id).unwrap()[1].state, FileState::Skipped);

    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();
    assert_eq!(state, JobState::Done);
    assert_eq!(fs.content(&dst2).as_deref(), Some(foreign.as_slice()));
    assert_eq!(
        fs.content(&PathBuf::from(format!(r"E:\{SRC_DIR}\Light_002.fit"))).as_deref(),
        Some(files[1].1.as_slice())
    );
    assert_eq!(fs.content(&PathBuf::from(format!(r"E:\{SRC_DIR}\Light_001.fit"))), None);
    assert_eq!(fs.content(&PathBuf::from(format!(r"E:\{SRC_DIR}\Light_003.fit"))), None);
    assert_eq!(
        fs.content(&PathBuf::from(format!(r"D:\{DST_DIR}\Light_001.fit"))).as_deref(),
        Some(files[0].1.as_slice())
    );
    assert_eq!(
        fs.content(&PathBuf::from(format!(r"D:\{DST_DIR}\Light_003.fit"))).as_deref(),
        Some(files[2].1.as_slice())
    );
    assert!(fs.dir_paths().iter().any(|d| d.to_string_lossy().eq_ignore_ascii_case(&format!(r"E:\{SRC_DIR}"))));

    let db_files = journal.files(id).unwrap();
    assert_eq!(db_files[0].state, FileState::Deleted);
    assert_eq!(db_files[1].state, FileState::Skipped);
    assert_eq!(db_files[2].state, FileState::Deleted);
    assert!(fs.violations().is_empty());
}

#[test]
fn scenario_18_cancel_during_copy_cleans_up_own_files_and_dirs() {
    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    // D:\Archiv existiert vorher schon und muss beim Abbrechen bleiben.
    fs.put_dir(Path::new(r"D:\Archiv"));
    attach_transfer_invariant(&fs, &files);

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);

    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |p| {
        if p.state == JobState::Copying && p.files_done >= 1 {
            cancel.store(true, Ordering::SeqCst);
        }
    })
    .unwrap();

    assert_eq!(state, JobState::Cancelled);
    let dirs = fs.dir_paths();
    assert!(dirs.iter().any(|d| d.to_string_lossy().eq_ignore_ascii_case(r"D:\Archiv")));
    assert!(!dirs.iter().any(|d| d.to_string_lossy().eq_ignore_ascii_case(r"D:\Archiv\Sichel")));
    assert!(!dirs.iter().any(|d| d.to_string_lossy().eq_ignore_ascii_case(&format!(r"D:\{DST_DIR}"))));

    assert!(fs.file_paths().iter().all(|p| !p.to_string_lossy().to_ascii_lowercase().starts_with(r"d:\archiv")));
    for (name, orig) in &files {
        assert_eq!(fs.content(&PathBuf::from(format!(r"E:\{SRC_DIR}\{name}"))).as_deref(), Some(orig.as_slice()));
    }
    let db_files = journal.files(id).unwrap();
    assert!(db_files.iter().any(|f| f.state == FileState::Removed));
    assert!(db_files.iter().all(|f| f.state != FileState::Deleted));
    assert!(fs.violations().is_empty());
}

#[test]
fn scenario_19_cancel_during_delete_keeps_all_target_copies() {
    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    attach_transfer_invariant(&fs, &files);

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);

    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |p| {
        if p.state == JobState::Deleting && p.files_done >= 1 {
            cancel.store(true, Ordering::SeqCst);
        }
    })
    .unwrap();

    assert_eq!(state, JobState::Cancelled);
    let db_files = journal.files(id).unwrap();
    let deleted_count = db_files.iter().filter(|f| f.state == FileState::Deleted).count();
    assert!((1..files.len()).contains(&deleted_count), "Erwartet 1..3 gelöscht, war {deleted_count}");

    let msg = journal.job(id).unwrap().message.unwrap_or_default();
    assert!(
        msg.to_lowercase().contains("gelöscht") && msg.contains(&deleted_count.to_string()),
        "Meldung sollte gelöschte Quellen nennen: {msg}"
    );
    for (name, orig) in &files {
        assert_eq!(
            fs.content(&PathBuf::from(format!(r"D:\{DST_DIR}\{name}"))).as_deref(),
            Some(orig.as_slice())
        );
    }
    assert!(fs.violations().is_empty());
}

#[test]
fn scenario_20_discard_job_after_disk_full_pause() {
    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    fs.set_capacity(VOL_D, (FILE_SIZE + FILE_SIZE / 2) as u64);
    attach_transfer_invariant(&fs, &files);

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);

    assert_eq!(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap(), JobState::Paused);
    let state = discard_job(&fs, &mut journal, id, &now).unwrap();

    assert_eq!(state, JobState::Cancelled);
    assert_eq!(journal.job(id).unwrap().state, JobState::Cancelled);
    assert!(fs.file_paths().iter().all(|p| !p.to_string_lossy().to_ascii_lowercase().starts_with(r"d:\archiv")));
    assert!(fs.dir_paths().iter().all(|d| !d.to_string_lossy().to_ascii_lowercase().starts_with(r"d:\archiv")));
    for (name, orig) in &files {
        assert_eq!(fs.content(&PathBuf::from(format!(r"E:\{SRC_DIR}\{name}"))).as_deref(), Some(orig.as_slice()));
    }
    let db_files = journal.files(id).unwrap();
    assert_eq!(db_files[0].state, FileState::Removed);
    assert_eq!(db_files[1].state, FileState::Pending);
    assert_eq!(db_files[2].state, FileState::Pending);
    assert!(fs.violations().is_empty());
}

#[test]
fn scenario_21_discard_job_rejected_after_delete_started() {
    let (_, op_names, op_paths) = measure_clean_move_ops();
    let second_src_remove = op_names
        .iter()
        .zip(&op_paths)
        .enumerate()
        .filter(|(_, (name, path))| **name == "remove_if_unchanged" && path.to_string_lossy().starts_with("E:"))
        .nth(1)
        .map(|(i, _)| i as u64 + 1)
        .expect("Zweites remove_file an Quelle nicht gefunden");

    let (_tmp, db_path) = new_db();
    let (fs, _files, plan) = setup_transfer(3, JobKind::Move, true);
    fs.inject(Fault::UnplugBefore(second_src_remove, VOL_D.to_string()));

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    assert_eq!(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap(), JobState::Paused);

    fs.clear_faults();
    fs.plug(VOL_D, "D:");

    let paths_before = fs.file_paths();
    let job_before = journal.job(id).unwrap();
    let files_before = journal.files(id).unwrap();

    let err = discard_job(&fs, &mut journal, id, &now).unwrap_err();
    assert!(matches!(err, ArchiveError::Invalid(_)), "Invalid erwartet, erhalten: {err:?}");
    assert_eq!(fs.file_paths(), paths_before);
    assert_eq!(journal.job(id).unwrap(), job_before);
    assert_eq!(journal.files(id).unwrap(), files_before);
}

#[test]
fn scenario_22_crash_during_discard_resumes_cancelling() {
    // Zuerst die Operationsnummer des ersten Löschens einer eigenen Kopie am Ziel messen.
    let (_tmp, db_path) = new_db();
    let rm_copy_op = {
        let (probe_fs, _files, plan) = setup_transfer(3, JobKind::Move, true);
        probe_fs.set_capacity(VOL_D, (FILE_SIZE + FILE_SIZE / 2) as u64);
        let mut journal = Journal::open(&db_path).unwrap();
        let id = journal.create_job(&plan, NOW).unwrap();
        let cancel = AtomicBool::new(false);
        assert_eq!(run_job(&probe_fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap(), JobState::Paused);
        let before_discard = probe_fs.ops() as usize;
        assert_eq!(discard_job(&probe_fs, &mut journal, id, &now).unwrap(), JobState::Cancelled);
        probe_fs
            .op_names()
            .into_iter()
            .zip(probe_fs.op_paths())
            .enumerate()
            .skip(before_discard)
            .find(|(_, (name, path))| {
                *name == "remove_if_unchanged"
                    && path.to_string_lossy().to_ascii_lowercase().starts_with(r"d:\")
                    && !path.to_string_lossy().contains(".part-")
            })
            .map(|(i, _)| i as u64 + 1)
            .expect("remove_if_unchanged der eigenen Kopie nicht gefunden")
    };

    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    fs.set_capacity(VOL_D, (FILE_SIZE + FILE_SIZE / 2) as u64);
    attach_transfer_invariant(&fs, &files);

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    assert_eq!(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap(), JobState::Paused);

    fs.inject(Fault::CrashBefore(rm_copy_op));
    assert_crashed(discard_job(&fs, &mut journal, id, &now).unwrap_err());
    assert_eq!(journal.job(id).unwrap().state, JobState::Cancelling);

    drop(journal);
    fs.clear_faults();
    let mut journal = Journal::open(&db_path).unwrap();
    let interrupted = journal.mark_interrupted(NOW + 1_000).unwrap();
    assert!(!interrupted.contains(&id), "mark_interrupted muss Cancelling belassen");
    assert_eq!(journal.job(id).unwrap().state, JobState::Cancelling);

    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();
    assert_eq!(state, JobState::Cancelled);
    assert!(fs.file_paths().iter().all(|p| !p.to_string_lossy().to_ascii_lowercase().starts_with(r"d:\archiv")));
    assert!(fs.dir_paths().iter().all(|d| !d.to_string_lossy().to_ascii_lowercase().starts_with(r"d:\archiv")));
    for (name, orig) in &files {
        assert_eq!(fs.content(&PathBuf::from(format!(r"E:\{SRC_DIR}\{name}"))).as_deref(), Some(orig.as_slice()));
    }
    assert_eq!(journal.files(id).unwrap()[0].state, FileState::Removed);
    assert!(fs.violations().is_empty());
}

#[test]
fn scenario_23_foreign_part_file_pauses_without_touching_it() {
    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    attach_transfer_invariant(&fs, &files);

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let foreign_part = PathBuf::from(format!(r"D:\{DST_DIR}\{}", part_name("Light_001.fit", id, NOW)));
    let foreign_bytes = b"fremde zwischendatei".to_vec();
    fs.put(&foreign_part, &foreign_bytes);

    let cancel = AtomicBool::new(false);
    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();

    assert_eq!(state, JobState::Paused);
    assert_eq!(fs.content(&foreign_part).as_deref(), Some(foreign_bytes.as_slice()));
    for (name, orig) in &files {
        assert_eq!(fs.content(&PathBuf::from(format!(r"E:\{SRC_DIR}\{name}"))).as_deref(), Some(orig.as_slice()));
    }
    assert!(fs.violations().is_empty());
}

#[test]
fn scenario_24_recycle_three_files_with_matching_twins() {
    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_recycle(3, 0);
    let twin_stamps: Vec<_> = files
        .iter()
        .map(|(n, _)| fs.stamp_of(&PathBuf::from(format!(r"D:\{REC_TWIN_DIR}\{n}"))).unwrap())
        .collect();

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();

    assert_eq!(state, JobState::Done);
    let db_files = journal.files(id).unwrap();
    assert!(db_files.iter().all(|f| f.state == FileState::Recycled));

    let recycled = fs.recycled();
    assert_eq!(recycled.len(), 3);
    for (((name, orig), (rec_path, rec_data)), twin_stamp) in
        files.iter().zip(recycled).zip(twin_stamps)
    {
        assert_eq!(rec_path, PathBuf::from(format!(r"E:\{REC_SRC_DIR}\{name}")));
        assert_eq!(rec_data, *orig);
        assert_eq!(fs.content(&PathBuf::from(format!(r"E:\{REC_SRC_DIR}\{name}"))), None);
        let twin_path = PathBuf::from(format!(r"D:\{REC_TWIN_DIR}\{name}"));
        assert_eq!(fs.content(&twin_path).as_deref(), Some(orig.as_slice()));
        assert_eq!(fs.stamp_of(&twin_path), Some(twin_stamp));
    }
}

#[test]
fn scenario_25_recycle_keeps_file_when_twin_differs_in_one_byte() {
    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_recycle(3, 0);
    let mut altered = files[1].1.clone();
    altered[100] ^= 0x01;
    fs.put(&PathBuf::from(format!(r"D:\{REC_TWIN_DIR}\Light_002.fit")), &altered);

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();

    assert_eq!(state, JobState::Done);
    let db_files = journal.files(id).unwrap();
    assert_eq!(db_files[0].state, FileState::Recycled);
    assert_eq!(db_files[1].state, FileState::Kept);
    assert_eq!(db_files[2].state, FileState::Recycled);

    assert_eq!(
        fs.content(&PathBuf::from(format!(r"E:\{REC_SRC_DIR}\Light_002.fit"))).as_deref(),
        Some(files[1].1.as_slice())
    );
    let recycled = fs.recycled();
    assert_eq!(recycled.len(), 2);
    assert!(recycled.iter().all(|(p, _)| !p.to_string_lossy().contains("Light_002.fit")));
}

#[test]
fn scenario_26_recycle_keeps_file_when_twin_modified_after_compare() {
    let (_tmp, db_path) = new_db();
    let first_recycle = {
        let (probe_fs, _files, plan) = setup_recycle(3, 0);
        let mut journal = Journal::open(&db_path).unwrap();
        let id = journal.create_job(&plan, NOW).unwrap();
        let cancel = AtomicBool::new(false);
        assert_eq!(run_job(&probe_fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap(), JobState::Done);
        nth_op(&probe_fs.op_names(), "recycle", 0)
    };

    let (fs, files, plan) = setup_recycle(3, 0);
    fs.inject(Fault::ModifyBefore(
        first_recycle,
        PathBuf::from(format!(r"D:\{REC_TWIN_DIR}\Light_002.fit")),
    ));

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();

    assert_eq!(state, JobState::Done);
    let db_files = journal.files(id).unwrap();
    assert_eq!(db_files[0].state, FileState::Recycled);
    assert_eq!(db_files[1].state, FileState::Kept);
    assert_eq!(db_files[2].state, FileState::Recycled);
    assert_eq!(
        fs.content(&PathBuf::from(format!(r"E:\{REC_SRC_DIR}\Light_002.fit"))).as_deref(),
        Some(files[1].1.as_slice())
    );
    assert!(fs.recycled().iter().all(|(p, _)| !p.to_string_lossy().contains("Light_002.fit")));
}

#[test]
fn scenario_27_recycle_destroys_ends_job_immediately() {
    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_recycle(3, 0);
    fs.inject(Fault::RecycleDestroys);

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();

    // Beendet, nicht nur angehalten: Fortsetzen könnte jede weitere Datei kosten (Befund H5).
    assert_eq!(state, JobState::Cancelled);
    assert_eq!(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap(), JobState::Cancelled);
    let msg = journal.job(id).unwrap().message.unwrap_or_default();
    assert!(
        msg.to_lowercase().contains("endgültig"),
        "Meldung sollte 'endgültig' enthalten: {msg}"
    );
    assert!(fs.recycled().is_empty());
    // Übrige Dateien unberührt.
    for (name, orig) in &files[1..] {
        assert_eq!(
            fs.content(&PathBuf::from(format!(r"E:\{REC_SRC_DIR}\{name}"))).as_deref(),
            Some(orig.as_slice())
        );
    }
    let db_files = journal.files(id).unwrap();
    assert_eq!(db_files[1].state, FileState::Confirmed);
    assert_eq!(db_files[2].state, FileState::Confirmed);
}

#[test]
fn scenario_28_recycle_pauses_when_bin_shrunk_below_total() {
    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_recycle(3, 0);
    fs.set_recycle_bin(
        VOL_E,
        RecycleBin { max_bytes: (2 * FILE_SIZE) as u64, used_bytes: 0, nuke_on_delete: false },
    );

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();

    assert_eq!(state, JobState::Paused);
    assert!(fs.recycled().is_empty());
    for (name, orig) in &files {
        assert_eq!(
            fs.content(&PathBuf::from(format!(r"E:\{REC_SRC_DIR}\{name}"))).as_deref(),
            Some(orig.as_slice())
        );
    }
}

#[test]
fn scenario_29_recycle_with_fits_data_range_comparison() {
    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_recycle(3, 2_880);

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();

    assert_eq!(state, JobState::Done);
    assert!(journal.files(id).unwrap().iter().all(|f| f.state == FileState::Recycled));
    let recycled = fs.recycled();
    assert_eq!(recycled.len(), 3);
    for ((name, orig), (rec_path, rec_data)) in files.iter().zip(recycled) {
        assert_eq!(rec_path, PathBuf::from(format!(r"E:\{REC_SRC_DIR}\{name}")));
        assert_eq!(rec_data, *orig);
    }
}

#[test]
fn scenario_30_restart_under_different_drive_letters() {
    let (_, op_names, _) = measure_clean_move_ops();
    let second_copy = nth_op(&op_names, "copy_new", 1);

    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    attach_transfer_invariant(&fs, &files);
    fs.inject(Fault::CrashBefore(second_copy));

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);

    assert_crashed(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap_err());
    drop(journal);

    fs.clear_faults();
    fs.unplug(VOL_E);
    fs.unplug(VOL_D);
    fs.plug(VOL_E, "G:");
    fs.plug(VOL_D, "H:");

    let mut journal = Journal::open(&db_path).unwrap();
    let _ = journal.mark_interrupted(NOW + 1_000).unwrap();
    let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();

    assert_eq!(state, JobState::Done);
    assert_cleanly_moved(&fs, &journal, id, 'G', 'H', &files);
}

// ---- Befunde der unabhängigen Prüfung ----

fn first_source_delete(names: &[&'static str], paths: &[PathBuf], nth: usize) -> u64 {
    names
        .iter()
        .zip(paths)
        .enumerate()
        .filter(|(_, (name, path))| **name == "remove_if_unchanged" && path.to_string_lossy().starts_with("E:"))
        .nth(nth)
        .map(|(i, _)| i as u64 + 1)
        .expect("Löschen einer Quelle nicht gefunden")
}

fn src_path(name: &str) -> PathBuf {
    PathBuf::from(format!(r"E:\{SRC_DIR}\{name}"))
}

fn dst_path(name: &str) -> PathBuf {
    PathBuf::from(format!(r"D:\{DST_DIR}\{name}"))
}

#[test]
fn scenario_31_discard_keeps_copies_whose_source_is_gone() {
    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    fs.set_capacity(VOL_D, (FILE_SIZE + FILE_SIZE / 2) as u64);
    attach_transfer_invariant(&fs, &files);

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    assert_eq!(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap(), JobState::Paused);
    assert_eq!(journal.files(id).unwrap()[0].state, FileState::Verified);

    // Ein anderer Auftrag oder der Nutzer löscht die Quelle, deren geprüfte Kopie schon am Ziel liegt.
    fs.remove_file(&src_path("Light_001.fit")).unwrap();

    assert_eq!(discard_job(&fs, &mut journal, id, &now).unwrap(), JobState::Cancelled);
    let db_files = journal.files(id).unwrap();
    assert_eq!(db_files[0].state, FileState::Kept);
    assert!(db_files[0].message.as_deref().unwrap_or_default().contains("Quelle fehlt"));
    assert_eq!(fs.content(&dst_path("Light_001.fit")).as_deref(), Some(files[0].1.as_slice()));
    assert!(fs.violations().is_empty(), "{:?}", fs.violations());
}

#[test]
fn scenario_32_open_job_blocks_second_job_on_same_folder() {
    let (_tmp, db_path) = new_db();
    let (_fs, _files, plan) = setup_transfer(2, JobKind::Move, true);
    let mut journal = Journal::open(&db_path).unwrap();
    let first = journal.create_job(&plan, NOW).unwrap();

    assert_eq!(journal.open_job_overlapping(&plan, &[]).unwrap().map(|job| job.id), Some(first));
    let mut restore = plan.clone();
    restore.kind = JobKind::Copy;
    restore.source_volume = VOL_D.to_string();
    restore.source_dir = DST_DIR.to_string();
    restore.target_volume = Some(VOL_E.to_string());
    restore.target_dir = Some(SRC_DIR.to_string());
    assert!(journal.open_job_overlapping(&restore, &[]).unwrap().is_some(), "Umgekehrte Richtung betrifft dieselben Ordner");
    let mut inner = plan.clone();
    inner.source_dir = format!(r"{SRC_DIR}\unter");
    assert!(journal.open_job_overlapping(&inner, &[]).unwrap().is_some(), "Ordner darin zählt auch");
    let mut other = plan.clone();
    other.source_dir = r"Astro\Anderer\lights".to_string();
    other.target_dir = Some(r"Archiv\Anderer\lights".to_string());
    assert!(journal.open_job_overlapping(&other, &[]).unwrap().is_none());
    let mut other_drive = plan.clone();
    other_drive.target_volume = Some(r"\\?\Volume{ffff}\".to_string());
    other_drive.source_volume = r"\\?\Volume{ffff}\".to_string();
    assert!(journal.open_job_overlapping(&other_drive, &[]).unwrap().is_none());

    journal.set_state(first, JobState::Done, None, NOW).unwrap();
    assert!(journal.open_job_overlapping(&plan, &[]).unwrap().is_none(), "Fertige Aufträge sperren nichts");
}

#[test]
fn scenario_33_same_file_under_two_paths_is_never_a_copy() {
    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    // Wie über eine Verknüpfung: Am Ziel „liegt“ dieselbe Datei wie an der Quelle.
    fs.put(&dst_path("Light_001.fit"), &files[0].1);
    fs.declare_same_file(&src_path("Light_001.fit"), &dst_path("Light_001.fit"));

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    assert_eq!(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap(), JobState::Paused);
    let message = journal.job(id).unwrap().message.unwrap_or_default();
    assert!(message.contains("dieselbe Datei"), "{message}");
    assert!(!fs.op_names().contains(&"remove_if_unchanged"), "Es darf keine Quelle gelöscht werden");
    for (name, data) in &files {
        assert_eq!(fs.content(&src_path(name)).as_deref(), Some(data.as_slice()));
    }
}

#[test]
fn scenario_34_copy_changed_after_check_keeps_source() {
    let (_, names, paths) = measure_clean_move_ops();
    let first_delete = first_source_delete(&names, &paths, 0);
    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    attach_transfer_invariant(&fs, &files);
    // Die geprüfte Kopie von Light_002 wird bei gleicher Größe und Datei-ID verändert.
    fs.inject(Fault::ModifyBefore(first_delete, dst_path("Light_002.fit")));

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    assert_eq!(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap(), JobState::Paused);
    let message = journal.job(id).unwrap().message.unwrap_or_default();
    assert!(message.contains("Kopie am Ziel"), "{message}");
    assert_eq!(fs.content(&src_path("Light_002.fit")).as_deref(), Some(files[1].1.as_slice()));

    // Fortsetzen: Die veränderte Kopie gilt als Konflikt, die Quelle bleibt weiter.
    assert_eq!(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap(), JobState::Conflict);
    assert_eq!(fs.content(&src_path("Light_002.fit")).as_deref(), Some(files[1].1.as_slice()));
    assert!(fs.violations().is_empty(), "{:?}", fs.violations());
}

#[test]
fn scenario_35_copy_only_touched_is_read_again_and_accepted() {
    let (_, names, paths) = measure_clean_move_ops();
    let first_delete = first_source_delete(&names, &paths, 0);
    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    attach_transfer_invariant(&fs, &files);
    fs.inject(Fault::TouchBefore(first_delete, dst_path("Light_002.fit")));

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    assert_eq!(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap(), JobState::Done);
    assert_cleanly_moved(&fs, &journal, id, 'E', 'D', &files);
}

#[test]
fn scenario_36_source_changed_at_the_moment_of_deleting_stays() {
    let (_, names, paths) = measure_clean_move_ops();
    let second_delete = first_source_delete(&names, &paths, 1);
    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    // Direkt vor dem Löschen, nach dem Vergleich des Stempels: Prüfen und Löschen müssen eins sein (Befund H3).
    fs.inject(Fault::ModifyBefore(second_delete, src_path("Light_002.fit")));

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    assert_eq!(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap(), JobState::Done);
    let db_files = journal.files(id).unwrap();
    assert_eq!(db_files[1].state, FileState::Kept);
    assert!(db_files[1].message.as_deref().unwrap_or_default().contains("geändert"));
    let changed = fs.content(&src_path("Light_002.fit")).expect("Geänderte Quelle muss bleiben");
    assert_ne!(changed, files[1].1);
    assert_eq!(fs.content(&dst_path("Light_002.fit")).as_deref(), Some(files[1].1.as_slice()));
}

#[test]
fn scenario_37_cancel_in_resumed_job_after_deletions_ends_cancelled() {
    let (_, names, paths) = measure_clean_move_ops();
    let first_delete = first_source_delete(&names, &paths, 0);
    let (_tmp, db_path) = new_db();
    let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
    attach_transfer_invariant(&fs, &files);
    fs.inject(Fault::ModifyBefore(first_delete, dst_path("Light_002.fit")));

    let mut journal = Journal::open(&db_path).unwrap();
    let id = journal.create_job(&plan, NOW).unwrap();
    let cancel = AtomicBool::new(false);
    assert_eq!(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap(), JobState::Paused);
    assert_eq!(journal.files(id).unwrap()[0].state, FileState::Deleted);

    cancel.store(true, Ordering::Relaxed);
    assert_eq!(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap(), JobState::Cancelled);
    assert_eq!(fs.content(&dst_path("Light_001.fit")).as_deref(), Some(files[0].1.as_slice()));
    assert!(fs.violations().is_empty(), "{:?}", fs.violations());
}

#[test]
fn scenario_38_restore_survives_a_crash_at_every_operation() {
    let clean_ops = {
        let (_tmp, db_path) = new_db();
        let (fs, _files, plan) = setup_transfer(3, JobKind::Copy, false);
        let mut journal = Journal::open(&db_path).unwrap();
        let id = journal.create_job(&plan, NOW).unwrap();
        assert_eq!(run_job(&fs, &mut journal, id, &AtomicBool::new(false), &now, &mut |_| {}).unwrap(), JobState::Done);
        fs.ops()
    };
    let (_tmp, db_path) = new_db();
    for n in 1..=clean_ops {
        for fault in [Fault::CrashBefore(n), Fault::CrashAfter(n)] {
            let (fs, files, plan) = setup_transfer(3, JobKind::Copy, false);
            fs.inject(fault.clone());
            let mut journal = Journal::open(&db_path).unwrap();
            let id = journal.create_job(&plan, NOW).unwrap();
            let cancel = AtomicBool::new(false);
            assert_crashed(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap_err());
            drop(journal);
            let mut journal = restart_journal(&db_path, &fs);
            let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();
            assert_eq!(state, JobState::Done, "Zurückholen nach {fault:?}");
            for (name, data) in &files {
                assert_eq!(fs.content(&src_path(name)).as_deref(), Some(data.as_slice()), "Quelle {name} nach {fault:?}");
                assert_eq!(fs.content(&dst_path(name)).as_deref(), Some(data.as_slice()), "Kopie {name} nach {fault:?}");
            }
            let leftovers: Vec<PathBuf> = fs
                .file_paths()
                .into_iter()
                .filter(|path| path.to_string_lossy().contains(".part-") || path.to_string_lossy().contains("\\_"))
                .filter(|path| !path.to_string_lossy().contains("_vol_"))
                .collect();
            assert!(leftovers.is_empty(), "Reste nach {fault:?}: {leftovers:?}");
        }
    }
}

#[test]
fn scenario_39_recycle_survives_a_crash_at_every_operation() {
    let clean_ops = {
        let (_tmp, db_path) = new_db();
        let (fs, _files, plan) = setup_recycle(3, 0);
        let mut journal = Journal::open(&db_path).unwrap();
        let id = journal.create_job(&plan, NOW).unwrap();
        assert_eq!(run_job(&fs, &mut journal, id, &AtomicBool::new(false), &now, &mut |_| {}).unwrap(), JobState::Done);
        fs.ops()
    };
    let (_tmp, db_path) = new_db();
    for n in 1..=clean_ops {
        for fault in [Fault::CrashBefore(n), Fault::CrashAfter(n)] {
            let (fs, files, plan) = setup_recycle(3, 0);
            fs.inject(fault.clone());
            let mut journal = Journal::open(&db_path).unwrap();
            let id = journal.create_job(&plan, NOW).unwrap();
            let cancel = AtomicBool::new(false);
            assert_crashed(run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap_err());
            drop(journal);
            let mut journal = restart_journal(&db_path, &fs);
            let state = run_job(&fs, &mut journal, id, &cancel, &now, &mut |_| {}).unwrap();
            assert_eq!(state, JobState::Done, "Aufräumen nach {fault:?}");
            let recycled = fs.recycled();
            for (name, data) in &files {
                let original = PathBuf::from(format!(r"E:\{REC_SRC_DIR}\{name}"));
                assert_eq!(fs.content(&original), None, "{name} liegt noch da nach {fault:?}");
                assert!(
                    recycled.iter().any(|(path, bytes)| path.ends_with(name) && bytes == data),
                    "{name} fehlt im Papierkorb nach {fault:?}"
                );
                let twin = PathBuf::from(format!(r"D:\{REC_TWIN_DIR}\{name}"));
                assert_eq!(fs.content(&twin).as_deref(), Some(data.as_slice()), "Zwilling {name} nach {fault:?}");
            }
        }
    }
}

#[test]
fn scenario_40_discard_survives_a_crash_at_every_operation() {
    // Ausgangslage: zwei Dateien geprüft am Ziel, dann ist D: voll.
    let paused = |db_path: &Path| {
        let (fs, files, plan) = setup_transfer(3, JobKind::Move, true);
        fs.set_capacity(VOL_D, (2 * FILE_SIZE + FILE_SIZE / 2) as u64);
        attach_transfer_invariant(&fs, &files);
        let mut journal = Journal::open(db_path).unwrap();
        let id = journal.create_job(&plan, NOW).unwrap();
        assert_eq!(run_job(&fs, &mut journal, id, &AtomicBool::new(false), &now, &mut |_| {}).unwrap(), JobState::Paused);
        (fs, files, journal, id)
    };
    let discard_ops = {
        let (_tmp, db_path) = new_db();
        let (fs, _files, mut journal, id) = paused(&db_path);
        let before = fs.ops();
        assert_eq!(discard_job(&fs, &mut journal, id, &now).unwrap(), JobState::Cancelled);
        fs.ops() - before
    };
    let (_tmp, db_path) = new_db();
    for n in 1..=discard_ops {
        for crash_after in [false, true] {
            let (fs, files, mut journal, id) = paused(&db_path);
            let op = fs.ops() + n;
            fs.inject(if crash_after { Fault::CrashAfter(op) } else { Fault::CrashBefore(op) });
            assert_crashed(discard_job(&fs, &mut journal, id, &now).unwrap_err());
            drop(journal);
            let mut journal = restart_journal(&db_path, &fs);
            let state = run_job(&fs, &mut journal, id, &AtomicBool::new(false), &now, &mut |_| {}).unwrap();
            assert_eq!(state, JobState::Cancelled, "Verwerfen nach Absturz bei {n} ({crash_after})");
            for (name, data) in &files {
                assert_eq!(fs.content(&src_path(name)).as_deref(), Some(data.as_slice()));
                assert_eq!(fs.content(&dst_path(name)), None, "Kopie {name} blieb nach {n} ({crash_after})");
            }
            assert!(fs.file_paths().iter().all(|path| !path.to_string_lossy().contains(".part-")));
            assert!(fs.violations().is_empty(), "{:?}", fs.violations());
        }
    }
}
