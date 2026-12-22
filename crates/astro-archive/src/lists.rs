//! Prüfsummenlisten der App nachführen, wenn Aufnahmen zwischen zwei Ordnern umziehen (Regel 7).
//!
//! Nach dem Aussortieren im Archiv soll `b3sum --check` in beiden Ordnern weiter aufgehen. Die Einträge ziehen deshalb
//! mit den Dateien um, gelesen oder neu berechnet wird nichts. Ohne Listen (in der Bibliothek) passiert nichts.
//!
//! Zuerst bekommt der neue Ordner die Einträge, dann verliert sie der alte: Nach einem Absturz dazwischen stehen sie in
//! beiden, nie in keinem. Ein zweiter Lauf bringt alles in Ordnung.
//!
//! Ausgetauscht wird eine Liste in vier Schritten, damit jeder Zwischenstand eindeutig ist: neue Fassung als
//! `<Name>.neu` schreiben, alte nach `<Name>.alt`, neue unter den richtigen Namen, alte löschen. Nach einem Absturz gilt:
//! Liegt `.alt` ohne die Liste selbst da, war `.neu` fertig. Sonst könnte `.neu` halb sein und kommt weg, ihre Einträge
//! stehen dann noch an ihrem alten Platz.

use crate::fs::{EntryKind, Fs, FsError, FsErrorKind, Hash};
use crate::manifest::{checksum_text, is_own_file, parse_checksums};
use std::cmp::Reverse;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Endungen der beiden Zwischenstände beim Austauschen einer Liste.
pub(crate) const NEW_SUFFIX: &str = ".neu";
pub(crate) const OLD_SUFFIX: &str = ".alt";
const LIST_MAX: usize = 64 << 20;

struct List {
    path: PathBuf,
    entries: Vec<(String, Hash)>,
}

/// Verschiebt die Einträge der genannten Dateien (relativ zu ihrem Ordner) aus den Listen in `from` in eine Liste in
/// `to`. Dort nimmt die jüngste vorhandene sie auf, gibt es keine, entsteht `_Pruefsummen-<tag>.b3`.
pub(crate) fn move_entries(fs: &dyn Fs, from: &Path, to: &Path, files: &[String], tag: &str) -> Result<(), FsError> {
    let wanted: HashSet<String> = files.iter().map(|file| key(file)).collect();
    let mut from_lists = load(fs, from)?;
    // Steht eine Datei in mehreren Listen, gilt die jüngste.
    from_lists.sort_by_cached_key(|list| Reverse(age_key(&list.path)));
    let mut moving_keys = HashSet::new();
    let moving: Vec<(String, Hash)> = from_lists
        .iter()
        .flat_map(|list| &list.entries)
        .filter(|(path, _)| wanted.contains(&key(path)) && moving_keys.insert(key(path)))
        .cloned()
        .collect();
    if moving.is_empty() {
        return Ok(());
    }

    let (target_path, existing) = match load(fs, to)?.into_iter().max_by_key(|list| age_key(&list.path)) {
        Some(list) => (list.path, list.entries),
        None => (to.join(format!("_Pruefsummen-{tag}.b3")), Vec::new()),
    };
    // Ein alter Eintrag mit demselben Namen meint eine Datei, die es hier nicht mehr gibt: Jetzt liegt die umgezogene
    // da. Verdrängt wird aber nur, was auch wirklich kommt: Nach einem Absturz zwischen zwei Listen steht ein Teil der
    // Einträge schon hier und nicht mehr in `from` (unabhängige Prüfung 33, B1).
    let mut merged: Vec<(String, Hash)> =
        existing.iter().filter(|(path, _)| !moving_keys.contains(&key(path))).cloned().collect();
    merged.extend(moving);
    merged.sort_by_cached_key(|(path, _)| (path.to_lowercase(), path.clone()));
    if merged != existing {
        replace(fs, &target_path, &checksum_text(&merged))?;
    }

    for list in from_lists {
        let staying: Vec<(String, Hash)> =
            list.entries.iter().filter(|(path, _)| !wanted.contains(&key(path))).cloned().collect();
        if staying.is_empty() && !list.entries.is_empty() {
            fs.remove_file(&list.path)?;
        } else if staying.len() != list.entries.len() {
            replace(fs, &list.path, &checksum_text(&staying))?;
        }
    }
    Ok(())
}

fn key(path: &str) -> String {
    path.replace('\\', "/").to_lowercase()
}

/// Anlegezeit aus dem Namen (`…-20261212-143000.b3`), damit „jüngste“ nicht an der Auftragsnummer hängt.
fn age_key(path: &Path) -> (String, String) {
    let name = path.file_name().map(|name| name.to_string_lossy().to_lowercase()).unwrap_or_default();
    let stem = name.trim_end_matches(".b3");
    let time = stem.splitn(3, '-').nth(2).unwrap_or_default().to_string();
    (time, name)
}

/// Alle Listen der App in einem Ordner. Fehlt der Ordner, gibt es keine. Ein beim letzten Mal unterbrochener Austausch
/// wird dabei zu Ende gebracht oder zurückgenommen.
fn load(fs: &dyn Fs, dir: &Path) -> Result<Vec<List>, FsError> {
    let names: Vec<String> = match fs.list_dir(dir) {
        Ok(entries) => entries
            .into_iter()
            .filter(|entry| matches!(entry.kind, EntryKind::File(_)) && is_own_file(&entry.name))
            .map(|entry| entry.name)
            .collect(),
        Err(error) if error.kind == FsErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    // Ein Kopierprogramm kann die Schreibweise ändern (`.B3`), Windows ist sie egal.
    let ends_with = |name: &str, suffix: &str| name.to_ascii_lowercase().ends_with(suffix);
    let bases = |suffix: &str| -> Vec<String> {
        names.iter().filter(|name| ends_with(name, suffix)).map(|name| name[..name.len() - suffix.len()].to_owned()).collect()
    };
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let mut finished: Vec<String> = names.iter().filter(|name| ends_with(name, ".b3")).cloned().collect();
    let (mut new, old) = (bases(NEW_SUFFIX), bases(OLD_SUFFIX));
    for name in old {
        let aside = dir.join(format!("{name}{OLD_SUFFIX}"));
        if !finished.iter().any(|other| same(other, &name)) {
            let path = dir.join(&name);
            if new.iter().any(|other| same(other, &name)) {
                fs.rename_new(&dir.join(format!("{name}{NEW_SUFFIX}")), &path)?;
                new.retain(|other| !same(other, &name));
            } else {
                // Die neue ist verschwunden: lieber die alte behalten als keine.
                fs.rename_new(&aside, &path)?;
                finished.push(name);
                continue;
            }
            finished.push(name);
        }
        fs.remove_file(&aside)?;
    }
    for name in new {
        fs.remove_file(&dir.join(format!("{name}{NEW_SUFFIX}")))?;
    }

    let mut lists = Vec::new();
    for name in finished {
        let path = dir.join(name);
        let bytes = fs.read_head(&path, LIST_MAX)?;
        // Eine abgeschnittene Liste würde beim Zurückschreiben Einträge verlieren.
        let complete = if bytes.len() < LIST_MAX { Ok(bytes) } else { Err("zu groß".to_string()) };
        let entries = complete
            .and_then(|bytes| String::from_utf8(bytes).map_err(|_| "kein gültiger Text".to_string()))
            .and_then(|text| parse_checksums(&text).map_err(|error| error.to_string()))
            .map_err(|reason| FsError::new(FsErrorKind::Other, &path, format!("{}: {reason}", path.display())))?;
        lists.push(List { path, entries });
    }
    Ok(lists)
}

/// Legt eine Liste an oder tauscht sie aus (Schritte im Modulkopf). Misslingt ein Schritt, kommt die alte Liste zurück:
/// Ein Ordner im Archiv soll nie ohne Liste dastehen, nur weil ein Virenscanner die neue gerade festhält.
fn replace(fs: &dyn Fs, path: &Path, text: &str) -> Result<(), FsError> {
    let with_suffix = |suffix: &str| {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        PathBuf::from(name)
    };
    let (new, aside) = (with_suffix(NEW_SUFFIX), with_suffix(OLD_SUFFIX));
    fs.write_new(&new, text)?;
    let give_up = |error: FsError, had_old: bool| {
        if error.kind != FsErrorKind::Crashed {
            // Gelingt auch das nicht, bringt es der nächste Lauf in Ordnung (`load`).
            if !had_old || fs.rename_new(&aside, path).is_ok() {
                let _ = fs.remove_file(&new);
            }
        }
        Err(error)
    };
    let had_old = match fs.rename_new(path, &aside) {
        Ok(()) => true,
        Err(error) if error.kind == FsErrorKind::NotFound => false,
        Err(error) => return give_up(error, false),
    };
    if let Err(error) = fs.rename_new(&new, path) {
        return give_up(error, had_old);
    }
    if had_old { fs.remove_file(&aside) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{FakeFs, Fault};

    const LIGHTS: &str = r"D:\Archiv\Nebel\lights";
    const OUT: &str = r"D:\Archiv\Nebel\aussortiert";
    const TAG: &str = "9-20261216-190000";

    fn entry(name: &str) -> (String, Hash) {
        (name.to_string(), Hash::of(name.as_bytes()))
    }

    fn setup() -> FakeFs {
        let fs = FakeFs::new();
        fs.add_volume("v", "D:", 1 << 20);
        fs.put_dir(Path::new(LIGHTS));
        fs.put_dir(Path::new(OUT));
        let text = checksum_text(&[entry("Light_1.fit"), entry("Light_2.fit"), entry("Light_3.fit")]);
        fs.put(&Path::new(LIGHTS).join("_Pruefsummen-7-20261212-143000.b3"), text.as_bytes());
        fs
    }

    fn read(fs: &FakeFs, dir: &str, name: &str) -> Option<Vec<(String, Hash)>> {
        fs.content(&Path::new(dir).join(name))
            .map(|bytes| parse_checksums(&String::from_utf8(bytes).expect("Text")).expect("gültige Liste"))
    }

    fn names(fs: &FakeFs) -> Vec<String> {
        fs.file_paths().iter().map(|path| path.file_name().expect("Name").to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn entries_follow_their_files_and_come_back_into_the_original_list() {
        let fs = setup();
        let moved = vec!["light_2.FIT".to_string()];
        move_entries(&fs, Path::new(LIGHTS), Path::new(OUT), &moved, TAG).expect("hin");
        let original = "_Pruefsummen-7-20261212-143000.b3";
        let new = format!("_Pruefsummen-{TAG}.b3");
        assert_eq!(read(&fs, LIGHTS, original), Some(vec![entry("Light_1.fit"), entry("Light_3.fit")]));
        assert_eq!(read(&fs, OUT, &new), Some(vec![entry("Light_2.fit")]));

        move_entries(&fs, Path::new(OUT), Path::new(LIGHTS), &moved, "10-20261216-200000").expect("zurück");
        let all = vec![entry("Light_1.fit"), entry("Light_2.fit"), entry("Light_3.fit")];
        assert_eq!(read(&fs, LIGHTS, original), Some(all));
        assert_eq!(names(&fs), [original], "die leere Liste verschwindet, es entsteht keine zweite");
    }

    #[test]
    fn without_lists_or_matching_entries_nothing_is_written() {
        let fs = setup();
        move_entries(&fs, Path::new(LIGHTS), Path::new(OUT), &["Light_9.fit".into()], TAG).expect("nichts zu tun");
        move_entries(&fs, Path::new(r"D:\Archiv\fehlt"), Path::new(OUT), &["Light_1.fit".into()], TAG).expect("kein Ordner");
        assert_eq!(names(&fs).len(), 1);
    }

    #[test]
    fn a_damaged_list_is_reported_and_left_alone() {
        let fs = setup();
        let path = Path::new(LIGHTS).join("_Pruefsummen-8-20261213-100000.b3");
        fs.put(&path, b"von Hand ver\xc3\xa4ndert\n");
        let error = move_entries(&fs, Path::new(LIGHTS), Path::new(OUT), &["Light_1.fit".into()], TAG).unwrap_err();
        assert!(error.message.contains("_Pruefsummen-8"), "{error}");
        assert_eq!(names(&fs).len(), 2, "nichts angelegt, nichts entfernt");
    }

    /// Zweimal archiviert, also zwei Listen im selben Ordner.
    fn setup_two_lists() -> FakeFs {
        let fs = FakeFs::new();
        fs.add_volume("v", "D:", 1 << 20);
        fs.put_dir(Path::new(OUT));
        for (name, files) in [
            ("_Pruefsummen-1-20261212-100000.b3", ["Light_1.fit", "Light_2.fit"]),
            ("_Pruefsummen-2-20261213-100000.b3", ["Light_3.fit", "Light_4.fit"]),
        ] {
            fs.put(&Path::new(LIGHTS).join(name), checksum_text(&files.map(entry)).as_bytes());
        }
        fs
    }

    #[test]
    fn a_crash_between_two_lists_loses_no_checksum() {
        let moved = vec!["Light_1.fit".to_string(), "Light_3.fit".to_string()];
        let clean = setup_two_lists();
        move_entries(&clean, Path::new(LIGHTS), Path::new(OUT), &moved, TAG).expect("ohne Fehler");
        for op in 1..=clean.ops() {
            for fault in [Fault::CrashBefore(op), Fault::CrashAfter(op), Fault::CrashMidWrite(op)] {
                let fs = setup_two_lists();
                fs.inject(fault.clone());
                let _ = move_entries(&fs, Path::new(LIGHTS), Path::new(OUT), &moved, TAG);
                fs.clear_faults();
                move_entries(&fs, Path::new(LIGHTS), Path::new(OUT), &moved, TAG).expect("zweiter Lauf");
                let context = format!("{fault:?}");
                assert_eq!(
                    read(&fs, OUT, &format!("_Pruefsummen-{TAG}.b3")),
                    Some(vec![entry("Light_1.fit"), entry("Light_3.fit")]),
                    "{context}"
                );
                assert_eq!(read(&fs, LIGHTS, "_Pruefsummen-1-20261212-100000.b3"), Some(vec![entry("Light_2.fit")]), "{context}");
                assert_eq!(read(&fs, LIGHTS, "_Pruefsummen-2-20261213-100000.b3"), Some(vec![entry("Light_4.fit")]), "{context}");
                assert_eq!(names(&fs).len(), 3, "{context}: {:?}", names(&fs));
            }
        }
    }

    #[test]
    fn the_youngest_list_wins_when_a_file_is_listed_twice() {
        let fs = setup_two_lists();
        let newer = ("Light_1.fit".to_string(), Hash::of(b"neuer Inhalt"));
        fs.put(
            &Path::new(LIGHTS).join("_Pruefsummen-3-20261214-100000.b3"),
            checksum_text(std::slice::from_ref(&newer)).as_bytes(),
        );
        move_entries(&fs, Path::new(LIGHTS), Path::new(OUT), &["Light_1.fit".into()], TAG).expect("umziehen");
        assert_eq!(read(&fs, OUT, &format!("_Pruefsummen-{TAG}.b3")), Some(vec![newer]));
    }

    #[test]
    fn a_failed_exchange_puts_the_old_list_back() {
        let original = "_Pruefsummen-7-20261212-143000.b3";
        let clean = setup();
        move_entries(&clean, Path::new(LIGHTS), Path::new(OUT), &["Light_1.fit".into()], TAG).expect("ohne Fehler");
        for op in 1..=clean.ops() {
            let fs = setup();
            fs.inject(Fault::IoError(op));
            let result = move_entries(&fs, Path::new(LIGHTS), Path::new(OUT), &["Light_1.fit".into()], TAG);
            assert!(read(&fs, LIGHTS, original).is_some(), "Fehler bei {op}: {result:?}, {:?}", names(&fs));
        }
    }

    #[test]
    fn spelling_of_the_extension_does_not_matter() {
        let fs = FakeFs::new();
        fs.add_volume("v", "D:", 1 << 20);
        fs.put_dir(Path::new(OUT));
        let text = checksum_text(&[entry("Light_1.fit"), entry("Light_2.fit")]);
        fs.put(&Path::new(LIGHTS).join("_PRUEFSUMMEN-7-20261212-143000.B3"), text.as_bytes());
        move_entries(&fs, Path::new(LIGHTS), Path::new(OUT), &["Light_1.fit".into()], TAG).expect("umziehen");
        assert_eq!(read(&fs, LIGHTS, "_PRUEFSUMMEN-7-20261212-143000.B3"), Some(vec![entry("Light_2.fit")]));
    }

    #[test]
    fn a_crash_at_any_step_loses_no_checksum_and_the_next_run_finishes() {
        let moved = vec!["Light_1.fit".to_string(), "Light_3.fit".to_string()];
        let clean = setup();
        move_entries(&clean, Path::new(LIGHTS), Path::new(OUT), &moved, TAG).expect("ohne Fehler");
        let ops = clean.ops();
        for op in 1..=ops {
            for fault in [Fault::CrashBefore(op), Fault::CrashAfter(op), Fault::CrashMidWrite(op)] {
                let fs = setup();
                fs.inject(fault.clone());
                let _ = move_entries(&fs, Path::new(LIGHTS), Path::new(OUT), &moved, TAG);
                fs.clear_faults();
                move_entries(&fs, Path::new(LIGHTS), Path::new(OUT), &moved, TAG).expect("zweiter Lauf");
                let context = format!("{fault:?}");
                assert_eq!(
                    read(&fs, LIGHTS, "_Pruefsummen-7-20261212-143000.b3"),
                    Some(vec![entry("Light_2.fit")]),
                    "{context}"
                );
                assert_eq!(
                    read(&fs, OUT, &format!("_Pruefsummen-{TAG}.b3")),
                    Some(vec![entry("Light_1.fit"), entry("Light_3.fit")]),
                    "{context}"
                );
                assert_eq!(names(&fs).len(), 2, "{context}: {:?}", names(&fs));
            }
        }
    }
}
