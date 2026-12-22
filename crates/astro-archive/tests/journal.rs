use astro_archive::journal::JobTwin;
use astro_archive::{
    ArchiveError, FileStamp, FileState, Hash, JobKind, JobPlan, JobState, Journal, PlannedFile, PlannedTwin,
};
use astro_index::Library;
use rusqlite::Connection;
use tempfile::TempDir;

const SCHEMA_1: &str = include_str!("../../astro-index/src/schema.sql");
const MIGRATION_2: &str = include_str!("../../astro-index/src/migration_2.sql");
const VOL_E: &str = r"\\?\Volume{eeee}\";
const VOL_D: &str = r"\\?\Volume{dddd}\";

fn sample_stamp(size: u64, id: u128) -> FileStamp {
    FileStamp { size, modified: 10_000 + id as i64, changed: 20_000 + id as i64, file_id: id }
}

fn move_plan(files: Vec<PlannedFile>) -> JobPlan {
    let total_bytes: u64 = files.iter().map(|f| f.stamp.size).sum();
    JobPlan {
        kind: JobKind::Move,
        project_id: None,
        title: "Sichelnebel: lights archivieren".to_string(),
        source_volume: VOL_E.to_string(),
        source_dir: r"Astrofotos\Sichelnebel\lights".to_string(),
        target_volume: Some(VOL_D.to_string()),
        target_dir: Some(r"Rohdaten\Sichelnebel\lights".to_string()),
        write_manifest: true,
        files,
        total_bytes,
        copy_bytes: total_bytes,
        free_bytes: Some(1 << 30),
        existing: 0,
        problems: Vec::new(),
        notes: Vec::new(),
    }
}

fn open_fresh_index() -> (TempDir, std::path::PathBuf, Journal) {
    let tmp = TempDir::new().unwrap();
    let db_path = tmp.path().join("index.db");
    let lib = Library::open(&db_path).unwrap();
    drop(lib);
    let journal = Journal::open(&db_path).unwrap();
    (tmp, db_path, journal)
}

#[test]
fn rejects_schema_version_2() {
    let tmp = TempDir::new().unwrap();
    let db_path = tmp.path().join("stand2.db");
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(SCHEMA_1).unwrap();
    conn.execute_batch(MIGRATION_2).unwrap();
    conn.pragma_update(None, "user_version", 2i64).unwrap();
    drop(conn);

    let err = Journal::open(&db_path).err().expect("Stand 2 muss abgelehnt werden");
    assert!(matches!(err, ArchiveError::Invalid(_)));
}

#[test]
fn missing_file_returns_err_and_creates_nothing() {
    let tmp = TempDir::new().unwrap();
    let db_path = tmp.path().join("nicht-da.db");

    assert!(Journal::open(&db_path).is_err());
    assert!(!db_path.exists());
}

#[test]
fn rejects_plans_with_problems_empty_files_duplicates_or_overflow() {
    let (_tmp, _path, mut journal) = open_fresh_index();

    let mut with_problem = move_plan(vec![PlannedFile {
        rel_path: "a.fit".to_string(),
        stamp: sample_stamp(100, 1),
        twin: None,
    }]);
    with_problem.problems.push("Zu wenig Platz".to_string());
    assert!(matches!(journal.create_job(&with_problem, 1000), Err(ArchiveError::Invalid(_))));

    let empty = move_plan(Vec::new());
    assert!(matches!(journal.create_job(&empty, 1000), Err(ArchiveError::Invalid(_))));

    let dup_case = move_plan(vec![
        PlannedFile { rel_path: "a.fit".to_string(), stamp: sample_stamp(100, 1), twin: None },
        PlannedFile { rel_path: "A.FIT".to_string(), stamp: sample_stamp(100, 2), twin: None },
    ]);
    assert!(matches!(journal.create_job(&dup_case, 1000), Err(ArchiveError::Invalid(_))));

    let overflow = move_plan(vec![PlannedFile {
        rel_path: "riesig.fit".to_string(),
        stamp: sample_stamp(u64::MAX, 1),
        twin: None,
    }]);
    assert!(matches!(journal.create_job(&overflow, 1000), Err(ArchiveError::Invalid(_))));
}

#[test]
fn all_fields_survive_close_and_reopen() {
    let (_tmp, db_path, mut journal) = open_fresh_index();

    // Projektzeile anlegen, damit ein gesetztes project_id den Fremdschlüssel erfüllt.
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute("INSERT INTO project (id, name, kind) VALUES (42, 'Sichelnebel', 'deepsky')", [])
            .unwrap();
    }

    let mut m_plan = move_plan(vec![
        PlannedFile { rel_path: "Light_001.fit".to_string(), stamp: sample_stamp(1_000, 0x11), twin: None },
        PlannedFile { rel_path: "Light_002.fit".to_string(), stamp: sample_stamp(2_000, 0x22), twin: None },
        PlannedFile { rel_path: "Light_003.fit".to_string(), stamp: sample_stamp(3_000, 0x33), twin: None },
    ]);
    m_plan.project_id = Some(42);
    let move_id = journal.create_job(&m_plan, 1_000).unwrap();

    let h1 = Hash::of(b"eins");
    let h2 = Hash::of(b"zwei");
    let s1_read = FileStamp { size: 1_000, modified: 55_001, changed: 66_001, file_id: 0x11 };
    let s2_read = FileStamp { size: 2_000, modified: 55_002, changed: 66_002, file_id: 0x22 };
    let d1 = FileStamp { size: 1_000, modified: 55_001, changed: 77_001, file_id: 0xabcd_0001 };
    let d2 = FileStamp { size: 2_000, modified: 55_002, changed: 77_002, file_id: 0xabcd_0002 };
    journal.record_verified(move_id, 0, h1, s1_read, d1).unwrap();
    journal.record_same(move_id, 1, h2, s2_read, d2).unwrap();
    journal
        .set_file_state(move_id, 2, FileState::Kept, Some("Quelle geändert"))
        .unwrap();
    journal.add_dir(move_id, r"Rohdaten").unwrap();
    journal.add_dir(move_id, r"Rohdaten\Sichelnebel").unwrap();
    journal.add_dir(move_id, r"Rohdaten\Sichelnebel").unwrap(); // Doppeltes erlaubt
    journal.add_dir(move_id, r"Rohdaten\Sichelnebel\lights").unwrap();
    journal
        .set_state(move_id, JobState::Paused, Some("Platte voll"), 2_000)
        .unwrap();

    let r_plan = JobPlan {
        kind: JobKind::Recycle,
        project_id: None,
        title: "Zwischendateien aufräumen".to_string(),
        source_volume: VOL_E.to_string(),
        source_dir: String::new(),
        target_volume: None,
        target_dir: None,
        write_manifest: false,
        files: vec![PlannedFile {
            rel_path: r"Astro\process\lights.fit".to_string(),
            stamp: sample_stamp(12_880, 0x44),
            twin: Some(PlannedTwin {
                volume: VOL_D.to_string(),
                path: r"Archiv\lights_og.fit".to_string(),
                range: (2_880, 10_000),
                twin_range: (2_880, 10_000),
            }),
        }],
        total_bytes: 12_880,
        copy_bytes: 0,
        free_bytes: None,
        existing: 0,
        problems: Vec::new(),
        notes: Vec::new(),
    };
    let rec_id = journal.create_job(&r_plan, 3_000).unwrap();
    let src_now = FileStamp { size: 12_880, modified: 70_000, changed: 80_000, file_id: 0x44 };
    let twin_now = FileStamp { size: 12_880, modified: 71_000, changed: 81_000, file_id: 0x99 };
    journal.record_confirmed(rec_id, 0, src_now, twin_now).unwrap();

    // Schließen und neu öffnen.
    drop(journal);
    let journal = Journal::open(&db_path).unwrap();

    let m_job = journal.job(move_id).unwrap();
    assert_eq!(m_job.kind, JobKind::Move);
    assert_eq!(m_job.project_id, Some(42));
    assert_eq!(m_job.title, "Sichelnebel: lights archivieren");
    assert_eq!(m_job.source_volume, VOL_E);
    assert_eq!(m_job.source_dir, r"Astrofotos\Sichelnebel\lights");
    assert_eq!(m_job.target_volume.as_deref(), Some(VOL_D));
    assert_eq!(m_job.target_dir.as_deref(), Some(r"Rohdaten\Sichelnebel\lights"));
    assert!(m_job.write_manifest);
    assert_eq!(m_job.state, JobState::Paused);
    assert_eq!(m_job.message.as_deref(), Some("Platte voll"));
    assert_eq!(m_job.created_ms, 1_000);
    assert_eq!(m_job.updated_ms, 2_000);
    assert_eq!(m_job.finished_ms, None);

    let m_files = journal.files(move_id).unwrap();
    assert_eq!(m_files.len(), 3);
    assert_eq!(m_files[0].state, FileState::Verified);
    assert_eq!(m_files[0].hash, Some(h1));
    assert_eq!(m_files[0].stamp, s1_read);
    assert_eq!(m_files[0].dst_file_id, Some(0xabcd_0001));
    assert_eq!(m_files[1].state, FileState::Same);
    assert_eq!(m_files[1].hash, Some(h2));
    assert_eq!(m_files[1].dst_file_id, Some(0xabcd_0002));
    assert_eq!(m_files[0].dst_stamp, Some(d1));
    assert_eq!(m_files[1].dst_stamp, Some(d2));
    assert_eq!(m_files[2].dst_stamp, None);
    assert_eq!(m_files[2].state, FileState::Kept);
    assert_eq!(m_files[2].message.as_deref(), Some("Quelle geändert"));

    assert_eq!(
        journal.dirs(move_id).unwrap(),
        [
            r"Rohdaten".to_string(),
            r"Rohdaten\Sichelnebel".to_string(),
            r"Rohdaten\Sichelnebel\lights".to_string(),
        ]
    );

    let r_files = journal.files(rec_id).unwrap();
    assert_eq!(r_files.len(), 1);
    assert_eq!(r_files[0].state, FileState::Confirmed);
    assert_eq!(r_files[0].stamp, src_now);
    assert_eq!(
        r_files[0].twin,
        Some(JobTwin {
            volume: VOL_D.to_string(),
            path: r"Archiv\lights_og.fit".to_string(),
            range: (2_880, 10_000),
            twin_range: (2_880, 10_000),
            stamp: Some(twin_now),
        })
    );
}

#[test]
fn set_state_sets_finished_ms_and_checks_existence() {
    let (_tmp, _path, mut journal) = open_fresh_index();
    let plan = move_plan(vec![PlannedFile {
        rel_path: "a.fit".to_string(),
        stamp: sample_stamp(500, 1),
        twin: None,
    }]);
    let id1 = journal.create_job(&plan, 100).unwrap();
    let id2 = journal.create_job(&plan, 100).unwrap();

    journal.set_state(id1, JobState::Copying, None, 200).unwrap();
    let j1 = journal.job(id1).unwrap();
    assert_eq!(j1.updated_ms, 200);
    assert_eq!(j1.finished_ms, None);

    journal.set_state(id1, JobState::Done, Some("Fertig"), 300).unwrap();
    let j1 = journal.job(id1).unwrap();
    assert_eq!(j1.state, JobState::Done);
    assert_eq!(j1.updated_ms, 300);
    assert_eq!(j1.finished_ms, Some(300));
    assert_eq!(j1.message.as_deref(), Some("Fertig"));

    journal.set_state(id2, JobState::Cancelled, None, 400).unwrap();
    assert_eq!(journal.job(id2).unwrap().finished_ms, Some(400));

    assert!(matches!(journal.job(999), Err(ArchiveError::NotFound(999))));
    assert!(matches!(journal.files(999), Err(ArchiveError::NotFound(999))));
    assert!(matches!(journal.set_state(999, JobState::Done, None, 500), Err(ArchiveError::NotFound(999))));
    assert!(matches!(
        journal.set_file_state(999, 0, FileState::Deleted, None),
        Err(ArchiveError::NotFound(999))
    ));
    assert!(matches!(
        journal.set_file_state(id1, 99, FileState::Deleted, None),
        Err(ArchiveError::Invalid(_))
    ));
}

#[test]
fn mark_interrupted_pauses_only_active_states_and_keeps_cancelling() {
    let (_tmp, _path, mut journal) = open_fresh_index();
    let plan = move_plan(vec![PlannedFile {
        rel_path: "a.fit".to_string(),
        stamp: sample_stamp(100, 1),
        twin: None,
    }]);

    let mut ids = Vec::new();
    for &state in JobState::ALL {
        let id = journal.create_job(&plan, 100).unwrap();
        if state != JobState::Planned {
            journal.set_state(id, state, Some("vorher"), 150).unwrap();
        }
        ids.push((state, id));
    }

    let affected = journal.mark_interrupted(500).unwrap();
    let expected: Vec<i64> = ids
        .iter()
        .filter(|(s, _)| matches!(s, JobState::Comparing | JobState::Copying | JobState::Deleting | JobState::Moving))
        .map(|(_, id)| *id)
        .collect();
    assert_eq!(affected, expected);

    for (orig_state, id) in ids {
        let job = journal.job(id).unwrap();
        if matches!(orig_state, JobState::Comparing | JobState::Copying | JobState::Deleting | JobState::Moving) {
            assert_eq!(job.state, JobState::Paused);
            assert_eq!(job.message.as_deref(), Some("Unterbrochen, weil die App beendet wurde."));
            assert_eq!(job.updated_ms, 500);
        } else {
            assert_eq!(job.state, orig_state, "Zustand {orig_state:?} darf nicht geändert werden");
        }
    }
}

#[test]
fn summaries_counts_done_and_open_files_per_kind() {
    let (_tmp, _path, mut journal) = open_fresh_index();

    // 1. Move-Auftrag (ältester)
    let move_id = journal
        .create_job(
            &move_plan(vec![
                PlannedFile { rel_path: "a.fit".into(), stamp: sample_stamp(100, 1), twin: None },
                PlannedFile { rel_path: "b.fit".into(), stamp: sample_stamp(200, 2), twin: None },
                PlannedFile { rel_path: "c.fit".into(), stamp: sample_stamp(300, 3), twin: None },
                PlannedFile { rel_path: "d.fit".into(), stamp: sample_stamp(400, 4), twin: None },
            ]),
            1_000,
        )
        .unwrap();
    journal.set_file_state(move_id, 0, FileState::Deleted, None).unwrap();
    journal.set_file_state(move_id, 1, FileState::Verified, None).unwrap(); // Bei Move noch nicht fertig
    journal.set_file_state(move_id, 2, FileState::Kept, Some("geändert")).unwrap();
    journal.set_state(move_id, JobState::Paused, None, 1_100).unwrap();

    // 2. Copy-Auftrag
    let mut copy_plan = move_plan(vec![
        PlannedFile { rel_path: "a.fit".into(), stamp: sample_stamp(50, 10), twin: None },
        PlannedFile { rel_path: "b.fit".into(), stamp: sample_stamp(70, 11), twin: None },
        PlannedFile { rel_path: "c.fit".into(), stamp: sample_stamp(90, 12), twin: None },
    ]);
    copy_plan.kind = JobKind::Copy;
    copy_plan.write_manifest = false;
    let copy_id = journal.create_job(&copy_plan, 2_000).unwrap();
    journal.set_file_state(copy_id, 0, FileState::Verified, None).unwrap();
    journal.set_file_state(copy_id, 1, FileState::Same, None).unwrap();
    journal.set_file_state(copy_id, 2, FileState::Skipped, None).unwrap();
    journal.set_state(copy_id, JobState::Done, None, 2_100).unwrap();

    // 3. Recycle-Auftrag (neuester)
    let recycle_plan = JobPlan {
        kind: JobKind::Recycle,
        project_id: None,
        title: "Aufräumen".into(),
        source_volume: VOL_E.into(),
        source_dir: String::new(),
        target_volume: None,
        target_dir: None,
        write_manifest: false,
        files: vec![
            PlannedFile { rel_path: "x.fit".into(), stamp: sample_stamp(500, 20), twin: None },
            PlannedFile { rel_path: "y.fit".into(), stamp: sample_stamp(600, 21), twin: None },
        ],
        total_bytes: 1_100,
        copy_bytes: 0,
        free_bytes: None,
        existing: 0,
        problems: Vec::new(),
        notes: Vec::new(),
    };
    let rec_id = journal.create_job(&recycle_plan, 3_000).unwrap();
    journal.set_file_state(rec_id, 0, FileState::Recycled, None).unwrap();
    journal.set_file_state(rec_id, 1, FileState::Conflict, None).unwrap();

    let all = journal.summaries(false, 10).unwrap();
    assert_eq!(all.len(), 3);
    // Neueste zuerst: rec_id, copy_id, move_id
    assert_eq!(all[0].job.id, rec_id);
    assert_eq!(all[0].files, 2);
    assert_eq!(all[0].bytes, 1_100);
    assert_eq!(all[0].done_files, 1);
    assert_eq!(all[0].done_bytes, 500);
    assert_eq!(all[0].open_files, 1);
    assert!(all[0].deletion_started);

    assert_eq!(all[1].job.id, copy_id);
    assert_eq!(all[1].files, 3);
    assert_eq!(all[1].bytes, 210);
    assert_eq!(all[1].done_files, 2);
    assert_eq!(all[1].done_bytes, 120);
    assert_eq!(all[1].open_files, 1);
    assert!(!all[1].deletion_started);

    assert_eq!(all[2].job.id, move_id);
    assert_eq!(all[2].files, 4);
    assert_eq!(all[2].bytes, 1_000);
    assert_eq!(all[2].done_files, 1);
    assert_eq!(all[2].done_bytes, 100);
    assert_eq!(all[2].open_files, 1);
    assert!(all[2].deletion_started);

    // only_open blendet Done (copy_id) aus.
    let open = journal.summaries(true, 10).unwrap();
    let open_ids: Vec<i64> = open.iter().map(|s| s.job.id).collect();
    assert_eq!(open_ids, [rec_id, move_id]);

    // limit begrenzt das Ergebnis.
    assert_eq!(journal.summaries(false, 2).unwrap().len(), 2);
}

/// Absturz genau zwischen Absicht und Löschen: Fertig ist noch nichts, verwerfen geht trotzdem nicht mehr.
#[test]
fn summaries_report_started_deletion_before_the_first_file_is_gone() {
    let (_tmp, _path, mut journal) = open_fresh_index();
    let file = |name: &str, id| PlannedFile { rel_path: name.into(), stamp: sample_stamp(100, id), twin: None };
    let id = journal.create_job(&move_plan(vec![file("a.fit", 1), file("b.fit", 2)]), 1_000).unwrap();
    journal.set_file_state(id, 0, FileState::Verified, None).unwrap();
    journal.set_file_state(id, 1, FileState::Verified, None).unwrap();
    assert!(!journal.summaries(true, 10).unwrap()[0].deletion_started);

    journal.set_state(id, JobState::Deleting, None, 1_100).unwrap();
    journal.set_file_state(id, 0, FileState::Deleting, None).unwrap();
    journal.mark_interrupted(1_200).unwrap();

    let summary = &journal.summaries(true, 10).unwrap()[0];
    assert_eq!(summary.job.state, JobState::Paused);
    assert_eq!(summary.done_files, 0);
    assert!(summary.deletion_started);
}

#[test]
fn corrupt_database_values_return_corrupt_error() {
    let (_tmp, db_path, mut journal) = open_fresh_index();
    let id = journal
        .create_job(
            &move_plan(vec![PlannedFile {
                rel_path: "a.fit".into(),
                stamp: sample_stamp(100, 1),
                twin: None,
            }]),
            1_000,
        )
        .unwrap();
    drop(journal);

    let conn = Connection::open(&db_path).unwrap();
    conn.execute("UPDATE job_file SET hash = 'kein-hex' WHERE job_id = ?1 AND seq = 0", [id])
        .unwrap();
    drop(conn);

    let journal = Journal::open(&db_path).unwrap();
    assert!(matches!(journal.files(id), Err(ArchiveError::Corrupt(_))));
}
