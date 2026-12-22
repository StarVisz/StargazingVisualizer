use astro_archive::fake::{FakeFs, Fault};
use astro_archive::plan::{FREE_RESERVE, RecycleTwin, plan_recycle, plan_transfer};
use astro_archive::{
    AllowedRoot, ArchiveError, Fs, JobKind, PlannedTwin, RecycleBin, RecycleItem, RecycleRequest,
    TransferRequest,
};
use std::path::{Path, PathBuf};

const VOL_E: &str = r"\\?\Volume{eeee}\";
const VOL_D: &str = r"\\?\Volume{dddd}\";
const VOL_OTHER: &str = r"\\?\Volume{ffff}\";
const HUNDRED_GB: u64 = 100_000_000_000;

fn default_roots() -> Vec<AllowedRoot> {
    vec![
        AllowedRoot { path: PathBuf::from(r"E:\Astro"), volume: VOL_E.to_string(), archive: false },
        AllowedRoot { path: PathBuf::from(r"D:\Archiv"), volume: VOL_D.to_string(), archive: true },
    ]
}

fn setup_fs() -> FakeFs {
    let fs = FakeFs::new();
    fs.add_volume(VOL_E, "E:", HUNDRED_GB);
    fs.add_volume(VOL_D, "D:", HUNDRED_GB);
    fs.put_dir(Path::new(r"D:\Archiv"));
    let data = [0x42u8; 1000];
    fs.put(Path::new(r"E:\Astro\Sichel\lights\Light_002.fit"), &data);
    fs.put(Path::new(r"E:\Astro\Sichel\lights\light_001.fit"), &data);
    fs.put(Path::new(r"E:\Astro\Sichel\lights\Light_003.fit"), &data);
    fs
}

fn move_request(source: &str, target: &str) -> TransferRequest {
    TransferRequest {
        kind: JobKind::Move,
        project_id: Some(7),
        title: "Sichelnebel: lights archivieren".to_string(),
        source_dir: PathBuf::from(source),
        target_dir: PathBuf::from(target),
        roots: default_roots(),
        write_manifest: true,
        only: None,
    }
}

fn has_keyword(messages: &[String], keyword: &str) -> bool {
    messages.iter().any(|msg| msg.contains(keyword))
}

#[test]
fn transfer_move_missing_target_is_ready_and_sorted() {
    let fs = setup_fs();
    let req = move_request(r"E:\Astro\Sichel\lights", r"D:\Archiv\Sichel\lights");
    let plan = plan_transfer(&fs, &req).unwrap();

    assert!(plan.is_ready(), "unerwartete Probleme: {:?}", plan.problems);
    assert!(plan.problems.is_empty());
    assert!(plan.notes.is_empty());
    assert_eq!(plan.kind, JobKind::Move);
    assert_eq!(plan.project_id, Some(7));
    assert_eq!(plan.title, "Sichelnebel: lights archivieren");
    assert_eq!(plan.source_volume, VOL_E);
    assert_eq!(plan.source_dir, r"Astro\Sichel\lights");
    assert_eq!(plan.target_volume.as_deref(), Some(VOL_D));
    assert_eq!(plan.target_dir.as_deref(), Some(r"Archiv\Sichel\lights"));
    assert!(plan.write_manifest);
    assert_eq!(plan.total_bytes, 3000);
    assert_eq!(plan.copy_bytes, 3000);
    assert_eq!(plan.existing, 0);
    assert_eq!(plan.free_bytes, Some(fs.free_bytes(Path::new(r"D:\")).unwrap()));

    let names: Vec<&str> = plan.files.iter().map(|f| f.rel_path.as_str()).collect();
    assert_eq!(names, ["light_001.fit", "Light_002.fit", "Light_003.fit"]);
    assert_eq!(
        plan.files[0].stamp,
        fs.stamp_of(Path::new(r"E:\Astro\Sichel\lights\light_001.fit")).unwrap(),
    );
    assert_eq!(
        plan.files[1].stamp,
        fs.stamp_of(Path::new(r"E:\Astro\Sichel\lights\Light_002.fit")).unwrap(),
    );
    assert_eq!(
        plan.files[2].stamp,
        fs.stamp_of(Path::new(r"E:\Astro\Sichel\lights\Light_003.fit")).unwrap(),
    );
    assert!(plan.files.iter().all(|f| f.twin.is_none()));
}

#[test]
fn transfer_includes_subdirectories_with_backslash_rel_path() {
    let fs = setup_fs();
    fs.put(Path::new(r"E:\Astro\Sichel\lights\2026-12-01\a.fit"), &[1u8; 500]);

    let req = move_request(r"E:\Astro\Sichel\lights", r"D:\Archiv\Sichel\lights");
    let plan = plan_transfer(&fs, &req).unwrap();

    assert!(plan.is_ready(), "unerwartete Probleme: {:?}", plan.problems);
    assert_eq!(plan.total_bytes, 3500);
    assert_eq!(plan.copy_bytes, 3500);
    let names: Vec<&str> = plan.files.iter().map(|f| f.rel_path.as_str()).collect();
    assert_eq!(
        names,
        [r"2026-12-01\a.fit", "light_001.fit", "Light_002.fit", "Light_003.fit"],
    );
}

#[test]
fn transfer_existing_target_file_counted_and_target_dir_rejected() {
    let fs = setup_fs();
    fs.put(Path::new(r"D:\Archiv\Sichel\lights\Light_002.fit"), &[0x42u8; 1000]);

    let req = move_request(r"E:\Astro\Sichel\lights", r"D:\Archiv\Sichel\lights");
    let plan = plan_transfer(&fs, &req).unwrap();
    assert!(plan.is_ready(), "unerwartete Probleme: {:?}", plan.problems);
    assert_eq!(plan.existing, 1);
    assert_eq!(plan.total_bytes, 3000);
    assert_eq!(plan.copy_bytes, 2000);

    let fs_dir = setup_fs();
    fs_dir.put_dir(Path::new(r"D:\Archiv\Sichel\lights\Light_002.fit"));
    let plan_dir = plan_transfer(&fs_dir, &req).unwrap();
    assert!(!plan_dir.is_ready());
    assert!(has_keyword(&plan_dir.problems, "Ordner"), "{:?}", plan_dir.problems);
}

#[test]
fn transfer_rejects_outside_roots_equal_root_and_overlapping_paths() {
    let fs = setup_fs();
    fs.put(Path::new(r"E:\Andere\x\a.fit"), &[1u8; 100]);
    fs.put(Path::new(r"E:\AstroX\x\a.fit"), &[1u8; 100]);
    fs.put(Path::new(r"E:\Astro\Sichel\lights\sub\a.fit"), &[1u8; 100]);

    let src_outside = plan_transfer(&fs, &move_request(r"E:\Andere\x", r"D:\Archiv\Sichel\lights")).unwrap();
    assert!(!src_outside.is_ready());
    assert!(has_keyword(&src_outside.problems, "eingerichtet"), "{:?}", src_outside.problems);

    let prefix_trap = plan_transfer(&fs, &move_request(r"E:\AstroX\x", r"D:\Archiv\Sichel\lights")).unwrap();
    assert!(!prefix_trap.is_ready());
    assert!(has_keyword(&prefix_trap.problems, "eingerichtet"), "{:?}", prefix_trap.problems);

    let dst_outside = plan_transfer(&fs, &move_request(r"E:\Astro\Sichel\lights", r"D:\Fremd\x")).unwrap();
    assert!(!dst_outside.is_ready());
    assert!(has_keyword(&dst_outside.problems, "eingerichtet"), "{:?}", dst_outside.problems);

    let src_is_root = plan_transfer(&fs, &move_request(r"E:\Astro", r"D:\Archiv\Sichel\lights")).unwrap();
    assert!(!src_is_root.is_ready());
    assert!(has_keyword(&src_is_root.problems, "eingerichtet"), "{:?}", src_is_root.problems);

    let dst_in_src =
        plan_transfer(&fs, &move_request(r"E:\Astro\Sichel\lights", r"E:\Astro\Sichel\lights\neu")).unwrap();
    assert!(!dst_in_src.is_ready());
    assert!(has_keyword(&dst_in_src.problems, "ineinander"), "{:?}", dst_in_src.problems);

    let src_in_dst =
        plan_transfer(&fs, &move_request(r"E:\Astro\Sichel\lights\sub", r"E:\Astro\Sichel\lights")).unwrap();
    assert!(!src_in_dst.is_ready());
    assert!(has_keyword(&src_in_dst.problems, "ineinander"), "{:?}", src_in_dst.problems);

    let same_dir =
        plan_transfer(&fs, &move_request(r"E:\Astro\Sichel\lights", r"E:\Astro\Sichel\lights")).unwrap();
    assert!(!same_dir.is_ready());
    assert!(has_keyword(&same_dir.problems, "ineinander"), "{:?}", same_dir.problems);
}

#[test]
fn transfer_rejects_volume_mismatch_and_unplugged_drive_without_err() {
    let fs = setup_fs();
    let mut wrong_vol = move_request(r"E:\Astro\Sichel\lights", r"D:\Archiv\Sichel\lights");
    wrong_vol.roots[1].volume = VOL_OTHER.to_string();

    let plan_mismatch = plan_transfer(&fs, &wrong_vol).unwrap();
    assert!(!plan_mismatch.is_ready());
    assert!(has_keyword(&plan_mismatch.problems, "Laufwerk"), "{:?}", plan_mismatch.problems);

    fs.unplug(VOL_D);
    let plan_unplugged =
        plan_transfer(&fs, &move_request(r"E:\Astro\Sichel\lights", r"D:\Archiv\Sichel\lights")).unwrap();
    assert!(!plan_unplugged.is_ready());
    assert!(has_keyword(&plan_unplugged.problems, "Laufwerk"), "{:?}", plan_unplugged.problems);
}

#[test]
fn transfer_checks_free_space_boundary_with_reserve() {
    let fs = setup_fs();
    let req = move_request(r"E:\Astro\Sichel\lights", r"D:\Archiv\Sichel\lights");

    fs.set_capacity(VOL_D, FREE_RESERVE + 2999);
    let tight = plan_transfer(&fs, &req).unwrap();
    assert!(!tight.is_ready());
    assert!(has_keyword(&tight.problems, "Platz"), "{:?}", tight.problems);
    assert_eq!(tight.free_bytes, Some(FREE_RESERVE + 2999));

    fs.set_capacity(VOL_D, FREE_RESERVE + 3000);
    let exact = plan_transfer(&fs, &req).unwrap();
    assert!(exact.is_ready(), "unerwartete Probleme: {:?}", exact.problems);
    assert_eq!(exact.free_bytes, Some(FREE_RESERVE + 3000));
}

#[test]
fn transfer_handles_empty_and_missing_source_as_problems() {
    let fs = setup_fs();
    fs.put_dir(Path::new(r"E:\Astro\Leer\lights"));

    let empty = plan_transfer(&fs, &move_request(r"E:\Astro\Leer\lights", r"D:\Archiv\Leer\lights")).unwrap();
    assert!(!empty.is_ready());
    assert!(has_keyword(&empty.problems, "leer"), "{:?}", empty.problems);

    let missing =
        plan_transfer(&fs, &move_request(r"E:\Astro\Fehlt\lights", r"D:\Archiv\Fehlt\lights")).unwrap();
    assert!(!missing.is_ready());
    assert!(!missing.problems.is_empty());
    assert!(!has_keyword(&missing.problems, "leer"), "{:?}", missing.problems);
}

#[test]
fn transfer_skips_other_entries_with_note_and_own_files_silently() {
    let fs = setup_fs();
    fs.put_other(Path::new(r"E:\Astro\Sichel\lights\verknuepfung.lnk"));
    fs.put(Path::new(r"E:\Astro\Sichel\lights\_Pruefsummen-3.b3"), b"hash");
    fs.put(Path::new(r"E:\Astro\Sichel\lights\_Archiv-3.txt"), b"readme");

    let req = move_request(r"E:\Astro\Sichel\lights", r"D:\Archiv\Sichel\lights");
    let plan = plan_transfer(&fs, &req).unwrap();

    assert!(plan.is_ready(), "unerwartete Probleme: {:?}", plan.problems);
    assert_eq!(plan.files.len(), 3);
    assert_eq!(plan.total_bytes, 3000);
    assert!(plan.files.iter().all(|f| !f.rel_path.contains("verknuepfung")));
    assert!(plan.files.iter().all(|f| !f.rel_path.starts_with('_')));

    assert_eq!(plan.notes.len(), 1, "unerwartete Hinweise: {:?}", plan.notes);
    assert!(plan.notes[0].contains("verknuepfung.lnk"), "{:?}", plan.notes);
}

#[test]
fn transfer_rejects_recycle_kind_as_invalid_error() {
    let fs = setup_fs();
    let mut req = move_request(r"E:\Astro\Sichel\lights", r"D:\Archiv\Sichel\lights");
    req.kind = JobKind::Recycle;

    let err = plan_transfer(&fs, &req).unwrap_err();
    assert!(matches!(err, ArchiveError::Invalid(_)), "unerwarteter Fehler: {err:?}");
}

#[test]
fn transfer_copy_restore_from_archive_to_library_is_ready() {
    let fs = FakeFs::new();
    fs.add_volume(VOL_E, "E:", HUNDRED_GB);
    fs.add_volume(VOL_D, "D:", HUNDRED_GB);
    fs.put_dir(Path::new(r"E:\Astro"));
    let data = [0x11u8; 1000];
    fs.put(Path::new(r"D:\Archiv\Sichel\lights\Light_002.fit"), &data);
    fs.put(Path::new(r"D:\Archiv\Sichel\lights\light_001.fit"), &data);
    fs.put(Path::new(r"D:\Archiv\Sichel\lights\Light_003.fit"), &data);

    let req = TransferRequest {
        kind: JobKind::Copy,
        project_id: Some(7),
        title: "Sichelnebel: lights zurückholen".to_string(),
        source_dir: PathBuf::from(r"D:\Archiv\Sichel\lights"),
        target_dir: PathBuf::from(r"E:\Astro\Sichel\lights"),
        roots: default_roots(),
        write_manifest: false,
        only: None,
    };
    let plan = plan_transfer(&fs, &req).unwrap();

    assert!(plan.is_ready(), "unerwartete Probleme: {:?}", plan.problems);
    assert_eq!(plan.kind, JobKind::Copy);
    assert!(!plan.write_manifest);
    assert_eq!(plan.source_volume, VOL_D);
    assert_eq!(plan.source_dir, r"Archiv\Sichel\lights");
    assert_eq!(plan.target_volume.as_deref(), Some(VOL_E));
    assert_eq!(plan.target_dir.as_deref(), Some(r"Astro\Sichel\lights"));
    assert_eq!(plan.files.len(), 3);
    assert_eq!(plan.total_bytes, 3000);
    assert_eq!(plan.copy_bytes, 3000);
    assert_eq!(plan.free_bytes, Some(HUNDRED_GB));
}

fn setup_restore_fs() -> FakeFs {
    let fs = FakeFs::new();
    fs.add_volume(VOL_E, "E:", HUNDRED_GB);
    fs.add_volume(VOL_D, "D:", HUNDRED_GB);
    fs.put_dir(Path::new(r"E:\Astro"));
    let data = [0x11u8; 1000];
    fs.put(Path::new(r"D:\Archiv\Sichel\lights\Light_002.fit"), &data);
    fs.put(Path::new(r"D:\Archiv\Sichel\lights\light_001.fit"), &data);
    fs.put(Path::new(r"D:\Archiv\Sichel\lights\Light_003.fit"), &data);
    fs
}

fn copy_only_request(only: Option<Vec<String>>) -> TransferRequest {
    TransferRequest {
        kind: JobKind::Copy,
        project_id: Some(7),
        title: "Sichelnebel: lights zurückholen".to_string(),
        source_dir: PathBuf::from(r"D:\Archiv\Sichel\lights"),
        target_dir: PathBuf::from(r"E:\Astro\Sichel\lights"),
        roots: default_roots(),
        write_manifest: false,
        only,
    }
}

#[test]
fn transfer_copy_only_selects_case_insensitive_subset_and_subdirectories() {
    let fs = setup_restore_fs();
    fs.put(Path::new(r"D:\Archiv\Sichel\lights\2026-12-01\a.fit"), &[0x22u8; 500]);

    let req = copy_only_request(Some(vec![
        "LIGHT_001.FIT".to_string(),
        "light_001.fit".to_string(),
        r"2026-12-01\A.FIT".to_string(),
    ]));
    let plan = plan_transfer(&fs, &req).unwrap();

    assert!(plan.is_ready(), "unerwartete Probleme: {:?}", plan.problems);
    assert!(plan.notes.is_empty(), "unerwartete Hinweise: {:?}", plan.notes);
    let names: Vec<&str> = plan.files.iter().map(|f| f.rel_path.as_str()).collect();
    assert_eq!(names, [r"2026-12-01\a.fit", "light_001.fit"]);
    assert_eq!(plan.total_bytes, 1500);
    assert_eq!(plan.copy_bytes, 1500);
    assert_eq!(plan.existing, 0);
}

#[test]
fn transfer_copy_only_reports_missing_and_rejects_all_missing_or_empty() {
    let fs = setup_restore_fs();

    let one_missing = plan_transfer(
        &fs,
        &copy_only_request(Some(vec!["light_001.fit".to_string(), "fehlt.fit".to_string()])),
    )
    .unwrap();
    assert!(one_missing.is_ready(), "unerwartete Probleme: {:?}", one_missing.problems);
    assert_eq!(one_missing.files.len(), 1);
    assert_eq!(one_missing.total_bytes, 1000);
    assert_eq!(one_missing.copy_bytes, 1000);
    assert_eq!(one_missing.notes.len(), 1, "{:?}", one_missing.notes);
    assert!(one_missing.notes[0].contains("1 ausgewählte Datei fehlt"), "{:?}", one_missing.notes);

    let two_missing = plan_transfer(
        &fs,
        &copy_only_request(Some(vec![
            "LIGHT_002.FIT".to_string(),
            "fehlt_1.fit".to_string(),
            "fehlt_2.fit".to_string(),
        ])),
    )
    .unwrap();
    assert!(two_missing.is_ready(), "unerwartete Probleme: {:?}", two_missing.problems);
    assert_eq!(two_missing.files.len(), 1);
    assert_eq!(two_missing.notes.len(), 1, "{:?}", two_missing.notes);
    assert!(two_missing.notes[0].contains("2 ausgewählte Dateien fehlen"), "{:?}", two_missing.notes);

    let all_missing = plan_transfer(
        &fs,
        &copy_only_request(Some(vec!["fehlt_1.fit".to_string(), "fehlt_2.fit".to_string()])),
    )
    .unwrap();
    assert!(!all_missing.is_ready());
    assert!(all_missing.files.is_empty());
    assert_eq!(all_missing.total_bytes, 0);
    assert!(!all_missing.problems.is_empty());

    let empty = plan_transfer(&fs, &copy_only_request(Some(Vec::new()))).unwrap();
    assert!(!empty.is_ready());
    assert!(empty.files.is_empty());
    assert_eq!(empty.total_bytes, 0);
    assert!(!empty.problems.is_empty());
    assert!(empty.notes.is_empty(), "{:?}", empty.notes);
}

#[test]
fn transfer_move_rejects_only_as_invalid() {
    let fs = setup_fs();
    let mut with_file = move_request(r"E:\Astro\Sichel\lights", r"D:\Archiv\Sichel\lights");
    with_file.only = Some(vec!["light_001.fit".to_string()]);
    assert!(matches!(plan_transfer(&fs, &with_file), Err(ArchiveError::Invalid(_))));

    let mut with_empty = move_request(r"E:\Astro\Sichel\lights", r"D:\Archiv\Sichel\lights");
    with_empty.only = Some(Vec::new());
    assert!(matches!(plan_transfer(&fs, &with_empty), Err(ArchiveError::Invalid(_))));
}

#[test]
fn transfer_copy_only_ignores_unselected_existing_and_checks_subset_space() {
    let fs = setup_restore_fs();
    // Nicht in `only`: darf weder in `existing` zählen noch Platz beeinflussen.
    fs.put(Path::new(r"E:\Astro\Sichel\lights\Light_002.fit"), &[0x11u8; 1000]);

    // Auf E: liegen 1000 Bytes, bei Kapazität FREE_RESERVE + 2000 bleiben FREE_RESERVE + 1000 frei.
    fs.set_capacity(VOL_E, FREE_RESERVE + 2000);
    let subset = plan_transfer(&fs, &copy_only_request(Some(vec!["light_001.fit".to_string()]))).unwrap();
    assert!(subset.is_ready(), "unerwartete Probleme: {:?}", subset.problems);
    assert_eq!(subset.existing, 0);
    assert_eq!(subset.total_bytes, 1000);
    assert_eq!(subset.copy_bytes, 1000);

    // Ohne Auswahl bräuchte der Rest (2000 Bytes) mehr Platz als frei ist.
    let full = plan_transfer(&fs, &copy_only_request(None)).unwrap();
    assert!(!full.is_ready());
    assert_eq!(full.existing, 1);
    assert_eq!(full.copy_bytes, 2000);
    assert!(has_keyword(&full.problems, "Platz"), "{:?}", full.problems);

    // Ein Byte weniger reicht auch für die Teilmenge nicht.
    fs.set_capacity(VOL_E, FREE_RESERVE + 1999);
    let tight = plan_transfer(&fs, &copy_only_request(Some(vec!["light_001.fit".to_string()]))).unwrap();
    assert!(!tight.is_ready());
    assert!(has_keyword(&tight.problems, "Platz"), "{:?}", tight.problems);
}

fn setup_recycle_fs() -> FakeFs {
    let fs = FakeFs::new();
    fs.add_volume(VOL_E, "E:", HUNDRED_GB);
    fs.add_volume(VOL_D, "D:", HUNDRED_GB);
    let data = [0x33u8; 1000];
    for name in ["Light_002.fit", "light_001.fit", "Light_003.fit"] {
        fs.put(Path::new(&format!(r"E:\Astro\Sichel\process\{name}")), &data);
        fs.put(Path::new(&format!(r"D:\Archiv\Sichel\process\{name}")), &data);
    }
    fs
}

fn recycle_request(items: Vec<RecycleItem>) -> RecycleRequest {
    RecycleRequest {
        project_id: Some(7),
        title: "Sichelnebel: Zwischendateien aufräumen".to_string(),
        items,
        roots: default_roots(),
    }
}

fn valid_recycle_items() -> Vec<RecycleItem> {
    ["Light_002.fit", "light_001.fit", "Light_003.fit"]
        .into_iter()
        .map(|name| RecycleItem {
            path: PathBuf::from(format!(r"E:\Astro\Sichel\process\{name}")),
            twin: Some(RecycleTwin {
                path: PathBuf::from(format!(r"D:\Archiv\Sichel\process\{name}")),
                range: (0, 1000),
                twin_range: (0, 1000),
            }),
        })
        .collect()
}

#[test]
fn recycle_with_valid_twins_is_ready() {
    let fs = setup_recycle_fs();
    let plan = plan_recycle(&fs, &recycle_request(valid_recycle_items())).unwrap();

    assert!(plan.is_ready(), "unerwartete Probleme: {:?}", plan.problems);
    assert!(plan.problems.is_empty());
    assert!(plan.notes.is_empty());
    assert_eq!(plan.kind, JobKind::Recycle);
    assert_eq!(plan.source_volume, VOL_E);
    assert_eq!(plan.source_dir, "");
    assert_eq!(plan.target_volume, None);
    assert_eq!(plan.target_dir, None);
    assert!(!plan.write_manifest);
    assert_eq!(plan.total_bytes, 3000);
    assert_eq!(plan.copy_bytes, 0);
    assert_eq!(plan.free_bytes, None);
    assert_eq!(plan.existing, 0);

    let rels: Vec<&str> = plan.files.iter().map(|f| f.rel_path.as_str()).collect();
    assert_eq!(
        rels,
        [
            r"Astro\Sichel\process\light_001.fit",
            r"Astro\Sichel\process\Light_002.fit",
            r"Astro\Sichel\process\Light_003.fit",
        ],
    );
    assert_eq!(
        plan.files[0].twin,
        Some(PlannedTwin {
            volume: VOL_D.to_string(),
            path: r"Archiv\Sichel\process\light_001.fit".to_string(),
            range: (0, 1000),
            twin_range: (0, 1000),
        }),
    );
    assert_eq!(
        plan.files[0].stamp,
        fs.stamp_of(Path::new(r"E:\Astro\Sichel\process\light_001.fit")).unwrap(),
    );
}

#[test]
fn recycle_error_cases_each_produce_problem() {
    let fs = setup_recycle_fs();
    fs.put(Path::new(r"E:\Andere\fremd.fit"), &[1u8; 1000]);

    // 1. Zwilling steht selbst in der Liste
    let twin_in_list = plan_recycle(
        &fs,
        &recycle_request(vec![
            RecycleItem {
                path: PathBuf::from(r"E:\Astro\Sichel\process\light_001.fit"),
                twin: Some(RecycleTwin {
                    path: PathBuf::from(r"E:\Astro\Sichel\process\Light_002.fit"),
                    range: (0, 1000),
                    twin_range: (0, 1000),
                }),
            },
            RecycleItem {
                path: PathBuf::from(r"E:\Astro\Sichel\process\Light_002.fit"),
                twin: Some(RecycleTwin {
                    path: PathBuf::from(r"D:\Archiv\Sichel\process\Light_002.fit"),
                    range: (0, 1000),
                    twin_range: (0, 1000),
                }),
            },
        ]),
    )
    .unwrap();
    assert!(!twin_in_list.is_ready());
    assert!(has_keyword(&twin_in_list.problems, "Zwilling"), "{:?}", twin_in_list.problems);

    // 2. Zwilling gleich der Datei
    let twin_self = plan_recycle(
        &fs,
        &recycle_request(vec![RecycleItem {
            path: PathBuf::from(r"E:\Astro\Sichel\process\light_001.fit"),
            twin: Some(RecycleTwin {
                path: PathBuf::from(r"e:/astro/sichel/process/LIGHT_001.FIT"),
                range: (0, 1000),
                twin_range: (0, 1000),
            }),
        }]),
    )
    .unwrap();
    assert!(!twin_self.is_ready());
    assert_eq!(twin_self.problems.len(), 1, "{:?}", twin_self.problems);
    assert!(has_keyword(&twin_self.problems, "Zwilling"), "{:?}", twin_self.problems);

    // 3. Zwilling fehlt
    let twin_missing = plan_recycle(
        &fs,
        &recycle_request(vec![RecycleItem {
            path: PathBuf::from(r"E:\Astro\Sichel\process\light_001.fit"),
            twin: Some(RecycleTwin {
                path: PathBuf::from(r"D:\Archiv\Sichel\process\fehlt.fit"),
                range: (0, 1000),
                twin_range: (0, 1000),
            }),
        }]),
    )
    .unwrap();
    assert!(!twin_missing.is_ready());
    assert!(has_keyword(&twin_missing.problems, "Zwilling"), "{:?}", twin_missing.problems);

    // 4. Dateien auf zwei Laufwerken
    let two_volumes = plan_recycle(
        &fs,
        &recycle_request(vec![
            RecycleItem { path: PathBuf::from(r"E:\Astro\Sichel\process\light_001.fit"), twin: None },
            RecycleItem { path: PathBuf::from(r"D:\Archiv\Sichel\process\light_001.fit"), twin: None },
        ]),
    )
    .unwrap();
    assert!(!two_volumes.is_ready());
    assert!(has_keyword(&two_volumes.problems, "Laufwerk"), "{:?}", two_volumes.problems);

    // 5. Datei fehlt
    let file_missing = plan_recycle(
        &fs,
        &recycle_request(vec![RecycleItem {
            path: PathBuf::from(r"E:\Astro\Sichel\process\fehlt.fit"),
            twin: None,
        }]),
    )
    .unwrap();
    assert!(!file_missing.is_ready());
    assert!(!file_missing.problems.is_empty());

    // 6. Datei außerhalb der erlaubten Ordner
    let file_outside = plan_recycle(
        &fs,
        &recycle_request(vec![RecycleItem {
            path: PathBuf::from(r"E:\Andere\fremd.fit"),
            twin: None,
        }]),
    )
    .unwrap();
    assert!(!file_outside.is_ready());
    assert!(has_keyword(&file_outside.problems, "eingerichtet"), "{:?}", file_outside.problems);

    // 7. Bereich ragt über das Dateiende (Quelle und Zwilling einzeln geprüft)
    fs.put(Path::new(r"D:\Archiv\Sichel\process\gross.fit"), &[0u8; 2000]);
    let src_range_oob = plan_recycle(
        &fs,
        &recycle_request(vec![RecycleItem {
            path: PathBuf::from(r"E:\Astro\Sichel\process\light_001.fit"),
            twin: Some(RecycleTwin {
                path: PathBuf::from(r"D:\Archiv\Sichel\process\gross.fit"),
                range: (0, 1001),
                twin_range: (0, 1001),
            }),
        }]),
    )
    .unwrap();
    assert!(!src_range_oob.is_ready());
    assert!(has_keyword(&src_range_oob.problems, "Bereich"), "{:?}", src_range_oob.problems);

    fs.put(Path::new(r"E:\Astro\Sichel\process\gross.fit"), &[0u8; 2000]);
    let twin_range_oob = plan_recycle(
        &fs,
        &recycle_request(vec![RecycleItem {
            path: PathBuf::from(r"E:\Astro\Sichel\process\gross.fit"),
            twin: Some(RecycleTwin {
                path: PathBuf::from(r"D:\Archiv\Sichel\process\light_001.fit"),
                range: (0, 1001),
                twin_range: (0, 1001),
            }),
        }]),
    )
    .unwrap();
    assert!(!twin_range_oob.is_ready());
    assert!(has_keyword(&twin_range_oob.problems, "Bereich"), "{:?}", twin_range_oob.problems);

    // 8. Bereiche verschieden lang
    let range_mismatch = plan_recycle(
        &fs,
        &recycle_request(vec![RecycleItem {
            path: PathBuf::from(r"E:\Astro\Sichel\process\light_001.fit"),
            twin: Some(RecycleTwin {
                path: PathBuf::from(r"D:\Archiv\Sichel\process\light_001.fit"),
                range: (0, 500),
                twin_range: (0, 600),
            }),
        }]),
    )
    .unwrap();
    assert!(!range_mismatch.is_ready());
    assert!(has_keyword(&range_mismatch.problems, "Bereich"), "{:?}", range_mismatch.problems);
}

#[test]
fn recycle_checks_bin_disabled_limits_and_eviction_note() {
    let fs = setup_recycle_fs();
    let req = recycle_request(valid_recycle_items());

    // Papierkorb abgeschaltet
    fs.set_recycle_bin(VOL_E, RecycleBin { max_bytes: 10 << 30, used_bytes: 0, nuke_on_delete: true });
    let disabled = plan_recycle(&fs, &req).unwrap();
    assert!(!disabled.is_ready());
    assert!(has_keyword(&disabled.problems, "Papierkorb"), "{:?}", disabled.problems);

    // Eine Datei größer als max_bytes
    fs.set_recycle_bin(VOL_E, RecycleBin { max_bytes: 500, used_bytes: 0, nuke_on_delete: false });
    let single_too_big = plan_recycle(&fs, &req).unwrap();
    assert!(!single_too_big.is_ready());
    assert!(has_keyword(&single_too_big.problems, "Papierkorb"), "{:?}", single_too_big.problems);

    // Jede einzelne passt, aber die Summe ist größer als max_bytes
    fs.set_recycle_bin(VOL_E, RecycleBin { max_bytes: 2500, used_bytes: 0, nuke_on_delete: false });
    let total_too_big = plan_recycle(&fs, &req).unwrap();
    assert!(!total_too_big.is_ready());
    assert!(has_keyword(&total_too_big.problems, "Papierkorb"), "{:?}", total_too_big.problems);

    // Summe passt nur, wenn Windows ältere Einträge löscht -> bereit mit Hinweis und GB-Format
    fs.set_recycle_bin(
        VOL_E,
        RecycleBin { max_bytes: 18_570_000_000, used_bytes: 18_569_999_000, nuke_on_delete: false },
    );
    let evicts_old = plan_recycle(&fs, &req).unwrap();
    assert!(evicts_old.is_ready(), "unerwartete Probleme: {:?}", evicts_old.problems);
    assert!(evicts_old.problems.is_empty());
    assert!(has_keyword(&evicts_old.notes, "ältere"), "{:?}", evicts_old.notes);
    // 1 GB = 1024³ Bytes wie in der Oberfläche.
    assert!(has_keyword(&evicts_old.notes, "17,29 GB"), "{:?}", evicts_old.notes);
}

#[test]
fn multiple_problems_are_all_reported_together() {
    let fs = setup_fs();
    fs.set_capacity(VOL_D, 1_000_000_000);

    let plan = plan_transfer(&fs, &move_request(r"E:\Andere\x", r"D:\Archiv\Sichel\lights")).unwrap();
    assert!(!plan.is_ready());
    assert!(has_keyword(&plan.problems, "eingerichtet"), "{:?}", plan.problems);
    assert!(has_keyword(&plan.problems, "Platz"), "{:?}", plan.problems);
    assert!(plan.problems.len() >= 2, "{:?}", plan.problems);

    let fs_recycle = setup_recycle_fs();
    let rec = plan_recycle(
        &fs_recycle,
        &recycle_request(vec![RecycleItem {
            path: PathBuf::from(r"E:\Andere\fremd.fit"),
            twin: Some(RecycleTwin {
                path: PathBuf::from(r"D:\Archiv\Sichel\process\fehlt.fit"),
                range: (0, 1000),
                twin_range: (0, 1000),
            }),
        }]),
    )
    .unwrap();
    assert!(!rec.is_ready());
    assert!(has_keyword(&rec.problems, "eingerichtet"), "{:?}", rec.problems);
    assert!(has_keyword(&rec.problems, "Zwilling"), "{:?}", rec.problems);
}

#[test]
fn path_rules_allow_slashes_and_reject_dot_segments_and_io_errors_propagate() {
    let fs = setup_fs();
    let slash_req = move_request("e:/Astro/Sichel/lights/", "d:/Archiv/Sichel/lights/");
    let slash_plan = plan_transfer(&fs, &slash_req).unwrap();
    assert!(slash_plan.is_ready(), "unerwartete Probleme: {:?}", slash_plan.problems);
    assert_eq!(slash_plan.source_dir, r"Astro\Sichel\lights");
    assert_eq!(slash_plan.target_dir.as_deref(), Some(r"Archiv\Sichel\lights"));

    for bad in [r"E:\Astro\.\Sichel\lights", r"E:\Astro\Sichel\..\lights", r"Astro\Sichel\lights"] {
        let bad_plan = plan_transfer(&fs, &move_request(bad, r"D:\Archiv\Sichel\lights")).unwrap();
        assert!(!bad_plan.is_ready(), "Pfad hätte abgelehnt werden müssen: {bad}");
        assert!(has_keyword(&bad_plan.problems, "Pfad"), "{bad}: {:?}", bad_plan.problems);
    }

    let fs_err = setup_fs();
    fs_err.inject(Fault::IoError(1));
    let err = plan_transfer(&fs_err, &move_request(r"E:\Astro\Sichel\lights", r"D:\Archiv\Sichel\lights"))
        .unwrap_err();
    assert!(matches!(err, ArchiveError::Fs(_)), "unerwarteter Fehler: {err:?}");
}
