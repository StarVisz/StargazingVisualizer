use astro_archive::fake::{FakeFs, Fault};
use astro_archive::{EntryKind, Fs, FsErrorKind, Hash, RecycleBin, RecycleOutcome};
use std::path::{Path, PathBuf};

const VOL_E: &str = r"\\?\Volume{eeee}\";
const VOL_D: &str = r"\\?\Volume{dddd}\";

fn new_fs() -> FakeFs {
    let fs = FakeFs::new();
    fs.add_volume(VOL_E, "E:", 1 << 30);
    fs.add_volume(VOL_D, "D:", 1 << 30);
    fs
}

#[test]
fn case_insensitivity_preserves_original_names_and_rejects_bad_paths() {
    let fs = new_fs();
    fs.create_dir(Path::new(r"E:\Astrofotos")).unwrap();
    fs.write_new(Path::new(r"e:\astrofotos\Light_002.FIT"), "zwei").unwrap();
    fs.write_new(Path::new("E:/ASTROfotos/alpha.fit"), "eins").unwrap();
    fs.put_other(Path::new(r"E:\Astrofotos\Link_01"));

    assert_eq!(fs.content(Path::new(r"e:\astrofotos\light_002.fit")), Some(b"zwei".to_vec()));
    assert!(matches!(fs.probe(Path::new("e:/astrofotos/ALPHA.FIT")).unwrap(), Some(EntryKind::File(_))));
    assert_eq!(fs.probe(Path::new(r"E:\astrofotos\link_01")).unwrap(), Some(EntryKind::Other));

    let listed = fs.list_dir(Path::new(r"e:\astrofotos")).unwrap();
    let names: Vec<&str> = listed.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["alpha.fit", "Light_002.FIT", "Link_01"]);
    assert_eq!(listed[2].kind, EntryKind::Other);

    assert_eq!(
        fs.file_paths(),
        [PathBuf::from(r"E:\Astrofotos\Light_002.FIT"), PathBuf::from(r"E:\Astrofotos\alpha.fit")]
    );
    assert_eq!(fs.dir_paths(), [PathBuf::from(r"E:\Astrofotos")]);

    for bad in ["relativ.fit", r"E:relativ.fit", r"E:\a\..\b.fit", r"E:\a\\b.fit", r"E:\\a"] {
        let err = fs.probe(Path::new(bad)).unwrap_err();
        assert_eq!(err.kind, FsErrorKind::Other, "Pfad {bad} muss Other ergeben");
    }
    assert_eq!(fs.probe(Path::new(r"Z:\fehlt.fit")).unwrap_err().kind, FsErrorKind::DeviceGone);
    assert_eq!(fs.volume_of(Path::new(r"E:\fehlt.fit")).unwrap_err().kind, FsErrorKind::NotFound);
    assert_eq!(fs.volume_of(Path::new(r"E:\Astrofotos")).unwrap(), VOL_E);
}

#[test]
fn already_exists_leaves_existing_entries_untouched() {
    let fs = new_fs();
    fs.put(Path::new(r"E:\src\a.fit"), b"quelle");
    fs.put(Path::new(r"D:\dst\a.fit"), b"alt");
    fs.put(Path::new(r"D:\dst\tmp.part"), b"neu");

    assert_eq!(
        fs.create_dir(Path::new(r"D:\DST")).unwrap_err().kind,
        FsErrorKind::AlreadyExists
    );
    assert_eq!(
        fs.write_new(Path::new(r"D:\dst\A.FIT"), "ueberschreiben").unwrap_err().kind,
        FsErrorKind::AlreadyExists
    );
    assert_eq!(
        fs.copy_new(Path::new(r"E:\src\a.fit"), Path::new(r"D:\dst\A.FIT"), &mut |_| true)
            .unwrap_err()
            .kind,
        FsErrorKind::AlreadyExists
    );
    assert_eq!(
        fs.rename_new(Path::new(r"D:\dst\tmp.part"), Path::new(r"D:\dst\A.FIT"))
            .unwrap_err()
            .kind,
        FsErrorKind::AlreadyExists
    );

    assert_eq!(fs.content(Path::new(r"D:\dst\a.fit")), Some(b"alt".to_vec()));
    assert_eq!(fs.content(Path::new(r"D:\dst\tmp.part")), Some(b"neu".to_vec()));

    // Verschiedene Laufwerke beim Umbenennen sind ein Fehler.
    assert_eq!(
        fs.rename_new(Path::new(r"E:\src\a.fit"), Path::new(r"D:\dst\b.fit"))
            .unwrap_err()
            .kind,
        FsErrorKind::Other
    );

    // Umbenennen behält file_id und erhöht changed.
    let before = fs.stamp_of(Path::new(r"D:\dst\tmp.part")).unwrap();
    fs.rename_new(Path::new(r"D:\dst\tmp.part"), Path::new(r"D:\dst\final.fit")).unwrap();
    let after = fs.stamp_of(Path::new(r"D:\dst\final.fit")).unwrap();
    assert_eq!(after.file_id, before.file_id);
    assert_eq!(after.modified, before.modified);
    assert!(after.changed > before.changed);

    // Nicht leerer Ordner und Wurzel können nicht gelöscht werden.
    assert_eq!(fs.remove_empty_dir(Path::new(r"D:\dst")).unwrap_err().kind, FsErrorKind::NotEmpty);
    assert_eq!(fs.remove_empty_dir(Path::new(r"D:\")).unwrap_err().kind, FsErrorKind::AccessDenied);
}

#[test]
fn disk_full_leaves_partial_file_for_copy_and_write() {
    let fs = FakeFs::new();
    fs.add_volume(VOL_E, "E:", 1 << 20);
    fs.add_volume(VOL_D, "D:", 100);
    fs.put(Path::new(r"E:\a.fit"), &[0xAB; 250]);

    let err = fs.copy_new(Path::new(r"E:\a.fit"), Path::new(r"D:\a.fit"), &mut |_| true).unwrap_err();
    assert_eq!(err.kind, FsErrorKind::DiskFull);
    assert_eq!(fs.content(Path::new(r"D:\a.fit")), Some(vec![0xAB; 100]));
    assert_eq!(fs.free_bytes(Path::new(r"D:\")).unwrap(), 0);

    fs.set_capacity(VOL_D, 105);
    assert_eq!(fs.free_bytes(Path::new(r"D:\")).unwrap(), 5);
    let err = fs.write_new(Path::new(r"D:\info.txt"), "1234567890").unwrap_err();
    assert_eq!(err.kind, FsErrorKind::DiskFull);
    assert_eq!(fs.content(Path::new(r"D:\info.txt")), Some(b"12345".to_vec()));
    assert_eq!(fs.free_bytes(Path::new(r"D:\")).unwrap(), 0);
}

#[test]
fn copy_and_hash_tick_chunks_cancel_and_bounds() {
    let fs = new_fs();
    let data = vec![0x42u8; 200 * 1024]; // 3 * 64 KiB + 8 KiB
    fs.put(Path::new(r"E:\big.fit"), &data);

    let mut copy_ticks = Vec::new();
    let (hash, src_stamp) = fs
        .copy_new(Path::new(r"E:\big.fit"), Path::new(r"D:\big.fit"), &mut |n| {
            copy_ticks.push(n);
            true
        })
        .unwrap();
    assert_eq!(copy_ticks, [65_536, 65_536, 65_536, 8_192]);
    assert_eq!(hash, Hash::of(&data));
    let dst_stamp = fs.stamp_of(Path::new(r"D:\big.fit")).unwrap();
    assert_eq!(dst_stamp.modified, src_stamp.modified);
    assert!(dst_stamp.changed > src_stamp.changed);
    assert_ne!(dst_stamp.file_id, src_stamp.file_id);

    // Abbruch beim Kopieren lässt halbe Datei liegen.
    let mut calls = 0;
    let err = fs
        .copy_new(Path::new(r"E:\big.fit"), Path::new(r"D:\cancelled.fit"), &mut |_| {
            calls += 1;
            calls < 2
        })
        .unwrap_err();
    assert_eq!(err.kind, FsErrorKind::Cancelled);
    assert_eq!(fs.content(Path::new(r"D:\cancelled.fit")).unwrap().len(), 131_072);

    // hash_uncached mit Teilbereich und Bereichsfehler.
    let mut hash_ticks = Vec::new();
    let (sub_hash, _) = fs
        .hash_uncached(Path::new(r"D:\big.fit"), 1024, Some(70_000), &mut |n| {
            hash_ticks.push(n);
            true
        })
        .unwrap();
    assert_eq!(hash_ticks, [65_536, 4_464]);
    assert_eq!(sub_hash, Hash::of(&data[1024..71_024]));

    assert_eq!(
        fs.hash_uncached(Path::new(r"D:\big.fit"), 200 * 1024, Some(1), &mut |_| true)
            .unwrap_err()
            .kind,
        FsErrorKind::Other
    );
}

#[test]
fn unplug_and_replug_under_different_letter() {
    let fs = new_fs();
    fs.put(Path::new(r"D:\Archiv\a.fit"), b"daten");
    assert_eq!(fs.mount_of(VOL_D), Some(PathBuf::from(r"D:\")));

    fs.unplug(VOL_D);
    assert_eq!(fs.mount_of(VOL_D), None);
    assert_eq!(fs.probe(Path::new(r"D:\Archiv\a.fit")).unwrap_err().kind, FsErrorKind::DeviceGone);
    assert_eq!(fs.recycle_bin(VOL_D).unwrap_err().kind, FsErrorKind::DeviceGone);
    // FakeFs::content liest auch von abgezogenem Laufwerk über den letzten Buchstaben.
    assert_eq!(fs.content(Path::new(r"D:\Archiv\a.fit")), Some(b"daten".to_vec()));
    assert!(fs.file_paths().is_empty());

    fs.plug(VOL_D, "F:");
    assert_eq!(fs.mount_of(VOL_D), Some(PathBuf::from(r"F:\")));
    assert_eq!(fs.probe(Path::new(r"D:\Archiv\a.fit")).unwrap_err().kind, FsErrorKind::DeviceGone);
    assert!(matches!(fs.probe(Path::new(r"F:\Archiv\a.fit")).unwrap(), Some(EntryKind::File(_))));
    assert_eq!(fs.content(Path::new(r"F:\Archiv\a.fit")), Some(b"daten".to_vec()));
}

#[test]
fn faults_crash_before_after_and_mid_write() {
    // CrashBefore
    let fs = new_fs();
    fs.put(Path::new(r"E:\a.fit"), b"abcdef");
    fs.inject(Fault::CrashBefore(1));
    assert_eq!(
        fs.copy_new(Path::new(r"E:\a.fit"), Path::new(r"D:\a.fit"), &mut |_| true)
            .unwrap_err()
            .kind,
        FsErrorKind::Crashed
    );
    assert_eq!(fs.content(Path::new(r"D:\a.fit")), None);
    // Folgende Operationen liefern ebenfalls Crashed und werden protokolliert.
    assert_eq!(fs.probe(Path::new(r"E:\a.fit")).unwrap_err().kind, FsErrorKind::Crashed);
    assert_eq!(fs.op_names(), ["copy_new", "probe"]);
    fs.clear_faults();
    assert!(fs.probe(Path::new(r"E:\a.fit")).unwrap().is_some());

    // CrashAfter
    let fs = new_fs();
    fs.put(Path::new(r"E:\a.fit"), b"abcdef");
    fs.inject(Fault::CrashAfter(1));
    assert_eq!(
        fs.copy_new(Path::new(r"E:\a.fit"), Path::new(r"D:\a.fit"), &mut |_| true)
            .unwrap_err()
            .kind,
        FsErrorKind::Crashed
    );
    assert_eq!(fs.content(Path::new(r"D:\a.fit")), Some(b"abcdef".to_vec()));
    assert_eq!(fs.probe(Path::new(r"D:\a.fit")).unwrap_err().kind, FsErrorKind::Crashed);

    // CrashMidWrite auf copy_new und write_new
    let fs = new_fs();
    fs.put(Path::new(r"E:\a.fit"), b"0123456789");
    fs.inject(Fault::CrashMidWrite(1));
    assert_eq!(
        fs.copy_new(Path::new(r"E:\a.fit"), Path::new(r"D:\a.fit"), &mut |_| true)
            .unwrap_err()
            .kind,
        FsErrorKind::Crashed
    );
    assert_eq!(fs.content(Path::new(r"D:\a.fit")), Some(b"01234".to_vec()));

    fs.clear_faults();
    let next_op = fs.ops() + 1;
    fs.inject(Fault::CrashMidWrite(next_op));
    assert_eq!(
        fs.write_new(Path::new(r"D:\info.txt"), "abcdefgh").unwrap_err().kind,
        FsErrorKind::Crashed
    );
    assert_eq!(fs.content(Path::new(r"D:\info.txt")), Some(b"abcd".to_vec()));
}

#[test]
fn faults_unplug_io_corrupt_modify_touch_lock_remove_create_and_recycle_destroys() {
    // UnplugBefore
    let fs = new_fs();
    fs.put(Path::new(r"D:\a.fit"), b"1");
    fs.inject(Fault::UnplugBefore(1, VOL_D.to_string()));
    assert_eq!(fs.probe(Path::new(r"D:\a.fit")).unwrap_err().kind, FsErrorKind::DeviceGone);
    fs.clear_faults();
    // Abgezogenes Laufwerk bleibt auch nach clear_faults abgezogen.
    assert_eq!(fs.mount_of(VOL_D), None);

    // IoError
    let fs = new_fs();
    fs.put(Path::new(r"E:\a.fit"), b"daten");
    fs.inject(Fault::IoError(1));
    assert_eq!(fs.remove_file(Path::new(r"E:\a.fit")).unwrap_err().kind, FsErrorKind::Other);
    assert_eq!(fs.content(Path::new(r"E:\a.fit")), Some(b"daten".to_vec()));
    fs.remove_file(Path::new(r"E:\a.fit")).unwrap();

    // CorruptWrite
    let fs = new_fs();
    let orig = vec![0x10u8; 100];
    fs.put(Path::new(r"E:\a.fit"), &orig);
    fs.inject(Fault::CorruptWrite(1));
    let (returned_hash, _) = fs
        .copy_new(Path::new(r"E:\a.fit"), Path::new(r"D:\a.fit"), &mut |_| true)
        .unwrap();
    assert_eq!(returned_hash, Hash::of(&orig));
    let dst_bytes = fs.content(Path::new(r"D:\a.fit")).unwrap();
    assert_ne!(dst_bytes, orig);
    assert_eq!(dst_bytes[50], orig[50] ^ 0x01);

    // ModifyBefore und TouchBefore
    let fs = new_fs();
    fs.put(Path::new(r"E:\a.fit"), b"hallo");
    let s0 = fs.stamp_of(Path::new(r"E:\a.fit")).unwrap();
    fs.inject(Fault::ModifyBefore(1, PathBuf::from(r"E:\a.fit")));
    let _ = fs.probe(Path::new(r"E:\a.fit")).unwrap();
    let s1 = fs.stamp_of(Path::new(r"E:\a.fit")).unwrap();
    assert_eq!(fs.content(Path::new(r"E:\a.fit")), Some(vec![b'h', b'a', b'l', b'l', b'o' ^ 0xff]));
    assert!(s1.modified > s0.modified && s1.changed > s0.changed);

    fs.inject(Fault::TouchBefore(2, PathBuf::from(r"E:\a.fit")));
    let _ = fs.probe(Path::new(r"E:\a.fit")).unwrap();
    let s2 = fs.stamp_of(Path::new(r"E:\a.fit")).unwrap();
    assert_eq!(s2.modified, s1.modified);
    assert!(s2.changed > s1.changed);

    // LockBefore blockiert remove_file, recycle, copy_new, hash_uncached bis clear_faults.
    let fs = new_fs();
    fs.put(Path::new(r"E:\a.fit"), b"offen");
    fs.inject(Fault::LockBefore(1, PathBuf::from(r"E:\a.fit")));
    assert_eq!(fs.remove_file(Path::new(r"E:\a.fit")).unwrap_err().kind, FsErrorKind::InUse);
    assert_eq!(fs.recycle(Path::new(r"E:\a.fit")).unwrap_err().kind, FsErrorKind::InUse);
    assert_eq!(
        fs.copy_new(Path::new(r"E:\a.fit"), Path::new(r"D:\a.fit"), &mut |_| true)
            .unwrap_err()
            .kind,
        FsErrorKind::InUse
    );
    assert_eq!(
        fs.hash_uncached(Path::new(r"E:\a.fit"), 0, None, &mut |_| true)
            .unwrap_err()
            .kind,
        FsErrorKind::InUse
    );
    fs.clear_faults();
    fs.remove_file(Path::new(r"E:\a.fit")).unwrap();

    // RemoveBefore + CreateBefore an derselben Operationsnummer
    let fs = new_fs();
    fs.put(Path::new(r"D:\a.fit"), b"alt");
    let old_id = fs.stamp_of(Path::new(r"D:\a.fit")).unwrap().file_id;
    fs.inject(Fault::RemoveBefore(1, PathBuf::from(r"D:\a.fit")));
    fs.inject(Fault::CreateBefore(1, PathBuf::from(r"D:\a.fit"), b"neu".to_vec()));
    let Some(EntryKind::File(new_stamp)) = fs.probe(Path::new(r"D:\a.fit")).unwrap() else {
        panic!("Datei erwartet");
    };
    assert_ne!(new_stamp.file_id, old_id);
    assert_eq!(fs.content(Path::new(r"D:\a.fit")), Some(b"neu".to_vec()));

    // RecycleDestroys
    let fs = new_fs();
    fs.put(Path::new(r"E:\weg.fit"), b"x");
    fs.inject(Fault::RecycleDestroys);
    assert_eq!(fs.recycle(Path::new(r"E:\weg.fit")).unwrap(), RecycleOutcome::Destroyed);
    assert_eq!(fs.content(Path::new(r"E:\weg.fit")), None);
    assert!(fs.recycled().is_empty());
}

#[test]
fn operation_counting_and_invariant_checks() {
    let fs = new_fs();
    fs.put(Path::new(r"E:\a.fit"), b"wert");
    // mount_of zählt nicht als Operation.
    assert!(fs.mount_of(VOL_E).is_some());
    assert_eq!(fs.ops(), 0);

    fs.set_invariant(|view| {
        if view.content(Path::new(r"E:\a.fit")) == Some(b"wert".as_slice())
            || view.content(Path::new(r"D:\a.fit")) == Some(b"wert".as_slice())
        {
            Ok(())
        } else {
            Err("a.fit fehlt".to_string())
        }
    });

    // Kopieren erfüllt die Invariante; Entfernen ohne Kopie verletzt sie.
    let _ = fs.probe(Path::new(r"E:\a.fit")).unwrap(); // Op 1
    fs.remove_file(Path::new(r"E:\a.fit")).unwrap(); // Op 2 -> Verletzung
    assert_eq!(fs.ops(), 2);
    assert_eq!(fs.op_names(), ["probe", "remove_file"]);
    assert_eq!(fs.op_paths(), [PathBuf::from(r"E:\a.fit"), PathBuf::from(r"E:\a.fit")]);
    let violations = fs.violations();
    assert_eq!(violations.len(), 1);
    assert!(violations[0].contains('2') && violations[0].contains("a.fit fehlt"));
}

#[test]
fn recycle_bin_keeps_evicts_oldest_rejects_oversized_and_nuke() {
    let fs = new_fs();
    fs.set_recycle_bin(VOL_E, RecycleBin { max_bytes: 100, used_bytes: 0, nuke_on_delete: false });
    fs.put(Path::new(r"E:\a.fit"), &[1u8; 40]);
    fs.put(Path::new(r"E:\b.fit"), &[2u8; 40]);
    fs.put(Path::new(r"E:\c.fit"), &[3u8; 40]);
    fs.put(Path::new(r"E:\riesig.fit"), &[4u8; 101]);

    assert_eq!(fs.recycle(Path::new(r"E:\a.fit")).unwrap(), RecycleOutcome::InBin);
    assert_eq!(fs.recycle(Path::new(r"E:\b.fit")).unwrap(), RecycleOutcome::InBin);
    assert_eq!(fs.recycle_bin(VOL_E).unwrap().used_bytes, 80);

    // c.fit sprengt 100 Bytes: a.fit (ältester Eintrag) fällt endgültig heraus.
    assert_eq!(fs.recycle(Path::new(r"E:\c.fit")).unwrap(), RecycleOutcome::InBin);
    assert_eq!(fs.recycle_bin(VOL_E).unwrap().used_bytes, 80);
    let in_bin = fs.recycled();
    assert_eq!(in_bin.len(), 2);
    assert_eq!(in_bin[0].0, PathBuf::from(r"E:\b.fit"));
    assert_eq!(in_bin[1].0, PathBuf::from(r"E:\c.fit"));

    // Größer als Obergrenze -> Destroyed.
    assert_eq!(fs.recycle(Path::new(r"E:\riesig.fit")).unwrap(), RecycleOutcome::Destroyed);
    assert_eq!(fs.content(Path::new(r"E:\riesig.fit")), None);
    assert_eq!(fs.recycled().len(), 2);

    // Abgeschalteter Papierkorb -> Destroyed.
    fs.set_recycle_bin(VOL_E, RecycleBin { max_bytes: 1000, used_bytes: 80, nuke_on_delete: true });
    fs.put(Path::new(r"E:\sofort.fit"), &[5u8; 10]);
    assert_eq!(fs.recycle(Path::new(r"E:\sofort.fit")).unwrap(), RecycleOutcome::Destroyed);
    assert_eq!(fs.content(Path::new(r"E:\sofort.fit")), None);
    assert_eq!(fs.recycled().len(), 2);
}
