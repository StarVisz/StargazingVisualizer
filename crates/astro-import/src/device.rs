//! Angeschlossene Teleskope (Seestar, DWARF) finden und ihre Einzelaufnahmen auflisten. Nur lesend.

use crate::ImportError;
use crate::names::{
    LightName, is_valid_local_time, parse_light_name, strip_prefix_ascii_ci, strip_suffix_ascii_ci,
};
use astro_index::volume::VolumeInfo;
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Ordner mit den Aufnahmen auf dem Seestar.
pub const WORKS: &str = "MyWorks";
/// Ordner mit den Aufnahmen auf dem DWARF.
pub const DWARF_WORKS: &str = "Astronomy";

pub(crate) const FITS_BLOCK_BYTES: u64 = 2880;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DeviceKind {
    Seestar,
    Dwarf,
}

impl DeviceKind {
    /// Ordner in der Wurzel, in dem alle Aufnahmen liegen: `MyWorks` oder `Astronomy`.
    pub fn works(self) -> &'static str {
        match self {
            DeviceKind::Seestar => WORKS,
            DeviceKind::Dwarf => DWARF_WORKS,
        }
    }

    /// Wie das Gerät in Meldungen heißt: `Seestar`, `DWARF`.
    pub fn name(self) -> &'static str {
        match self {
            DeviceKind::Seestar => "Seestar",
            DeviceKind::Dwarf => "DWARF",
        }
    }
}

/// Ein angeschlossenes Teleskop. Windows gibt USB-Geräten bei jedem Anschließen eine neue Laufwerkskennung, erkannt
/// wird ein Seestar am Datenträgernamen und [`WORKS`], ein DWARF an [`DWARF_WORKS`] samt typischem Unterordner.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub kind: DeviceKind,
    /// Wurzel des Laufwerks, z. B. `F:\`.
    pub root: PathBuf,
    pub label: String,
    /// Kennung für diese eine Verbindung.
    pub volume: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

/// Eine FITS-Einzelaufnahme auf dem Gerät.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceLight {
    pub file_name: String,
    pub size_bytes: u64,
    pub name: LightName,
}

/// Ein Ordner `MyWorks\<Objekt>_sub` mit mindestens einer FITS-Einzelaufnahme.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceFolder {
    pub path: PathBuf,
    /// Nach Dateiname sortiert.
    pub lights: Vec<DeviceLight>,
    /// Ein JPG vom Gerät als Vorschaubild: das jüngste `Stacked_….jpg` (nicht `_thn`) im Ordner `<Objekt>` daneben,
    /// sonst das jüngste `Light_….jpg` (nicht `_thn`) in diesem Ordner. Jüngstes nach der Zeit im Namen.
    pub preview: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeviceContent {
    /// Nach Ordnername sortiert, ohne Beachtung der Groß-/Kleinschreibung.
    pub folders: Vec<DeviceFolder>,
    /// Was übersprungen wurde und warum, deutsch, für den Nutzer (z. B. unvollständige Dateien, unlesbare Ordner).
    pub issues: Vec<String>,
}

/// Angeschlossene Geräte über [`astro_index::volume::volumes`]:
/// - Seestar: Datenträgername `Seestar` (Groß-/Kleinschreibung egal, auch mit Zusatz wie `Seestar S30`) und Ordner
///   [`WORKS`] in der Wurzel.
/// - DWARF: Ordner [`DWARF_WORKS`] in der Wurzel mit mindestens einem typischen Unterordner (`DWARF_RAW…`,
///   `DWARF_DARK…`, `Draco_RAW…`, `Draco_DARK…` oder `CALI_FRAME`). Der Datenträgername zählt nicht.
pub fn find_devices() -> Vec<Device> {
    detect_devices(astro_index::volume::volumes(), |root, kind| match kind {
        DeviceKind::Seestar => std::fs::metadata(root.join(WORKS)).is_ok_and(|meta| meta.is_dir()),
        DeviceKind::Dwarf => crate::dwarf::has_dwarf_astronomy(root),
    })
}

/// Liest die Einzelaufnahmen des Geräts (`MyWorks` beim Seestar, `Astronomy` beim DWARF). FITS-Dateien werden nicht
/// geöffnet, nur aufgelistet (beim DWARF zusätzlich `shotsInfo.json` bis 1 MB für den Filter).
///
/// - Fehlt der Aufnahmeordner oder ist er unlesbar: `ImportError::Device`.
/// - `cancel` wird vor jedem Ordner geprüft: `ImportError::Cancelled`.
pub fn read_device(device: &Device, cancel: &AtomicBool) -> Result<DeviceContent, ImportError> {
    match device.kind {
        DeviceKind::Seestar => read_seestar(&device.root, cancel),
        DeviceKind::Dwarf => crate::dwarf::read_dwarf(&device.root, cancel),
    }
}

/// Liest die Einzelaufnahmen unter `<root>\MyWorks` eines Seestar. Dateien werden nicht geöffnet, nur aufgelistet.
fn read_seestar(root: &Path, cancel: &AtomicBool) -> Result<DeviceContent, ImportError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(ImportError::Cancelled);
    }

    let works_dir = root.join(WORKS);
    let works_entries = std::fs::read_dir(&works_dir)
        .map_err(|source| ImportError::Device { path: works_dir.clone(), source })?;

    let mut all_dirs: HashMap<String, PathBuf> = HashMap::new();
    let mut sub_dirs: Vec<(String, PathBuf)> = Vec::new();
    let mut issues: Vec<String> = Vec::new();

    for entry_res in works_entries {
        let entry = match entry_res {
            Ok(entry) => entry,
            Err(err) => {
                issues.push(format!("Eintrag in {} nicht lesbar: {err}", works_dir.display()));
                continue;
            }
        };
        let file_type = match entry.file_type() {
            Ok(ft) => ft,
            Err(err) => {
                issues.push(format!("Eintrag {} nicht lesbar: {err}", entry.path().display()));
                continue;
            }
        };
        if file_type.is_symlink() || !file_type.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let path = entry.path();
        all_dirs.insert(name.to_lowercase(), path.clone());
        if strip_suffix_ascii_ci(&name, "_sub").is_some() {
            sub_dirs.push((name, path));
        }
    }

    sub_dirs.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()).then_with(|| a.0.cmp(&b.0)));

    let mut folders: Vec<DeviceFolder> = Vec::new();

    for (dir_name, dir_path) in sub_dirs {
        if cancel.load(Ordering::Relaxed) {
            return Err(ImportError::Cancelled);
        }

        let dir_entries = match std::fs::read_dir(&dir_path) {
            Ok(entries) => entries,
            Err(err) => {
                issues.push(format!("Ordner {} nicht lesbar: {err}", dir_path.display()));
                continue;
            }
        };

        let mut lights: Vec<DeviceLight> = Vec::new();
        let mut light_preview: Option<PreviewCandidate> = None;

        for entry_res in dir_entries {
            let entry = match entry_res {
                Ok(entry) => entry,
                Err(err) => {
                    issues.push(format!("Eintrag in {} nicht lesbar: {err}", dir_path.display()));
                    continue;
                }
            };
            let file_type = match entry.file_type() {
                Ok(ft) => ft,
                Err(err) => {
                    issues.push(format!("Eintrag {} nicht lesbar: {err}", entry.path().display()));
                    continue;
                }
            };
            if file_type.is_symlink() || !file_type.is_file() {
                continue;
            }
            let Some(file_name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };

            if let Some(parsed) = parse_light_name(&file_name) {
                let meta = match entry.metadata() {
                    Ok(meta) => meta,
                    Err(err) => {
                        issues.push(format!("Dateigröße von {} nicht lesbar: {err}", entry.path().display()));
                        continue;
                    }
                };
                let size_bytes = meta.len();
                if size_bytes == 0 || !size_bytes.is_multiple_of(FITS_BLOCK_BYTES) {
                    issues.push(format!(
                        "Unvollständige FITS-Datei übersprungen ({size_bytes} Bytes): {}",
                        entry.path().display()
                    ));
                    continue;
                }
                lights.push(DeviceLight { file_name, size_bytes, name: parsed });
            } else if let Some(cand) = preview_candidate(&file_name, entry.path(), &["light_"]) {
                update_newest_preview(&mut light_preview, cand);
            }
        }

        if lights.is_empty() {
            continue;
        }

        lights.sort_by(|a, b| {
            a.file_name
                .to_lowercase()
                .cmp(&b.file_name.to_lowercase())
                .then_with(|| a.file_name.cmp(&b.file_name))
        });

        let sibling_preview = strip_suffix_ascii_ci(&dir_name, "_sub")
            .filter(|base| !base.is_empty())
            .and_then(|base| all_dirs.get(&base.to_lowercase()))
            .and_then(|sibling_dir| find_stacked_preview(sibling_dir.as_path()));

        let preview = sibling_preview.or(light_preview).map(|cand| cand.path);
        folders.push(DeviceFolder { path: dir_path, lights, preview });
    }

    Ok(DeviceContent { folders, issues })
}

fn is_seestar_label(label: &str) -> bool {
    let trimmed = label.trim();
    let Some(rest) = strip_prefix_ascii_ci(trimmed, "seestar") else {
        return false;
    };
    rest.is_empty() || !rest.starts_with(|ch: char| ch.is_ascii_alphabetic())
}

fn detect_devices(volumes: Vec<VolumeInfo>, has_kind: impl Fn(&Path, DeviceKind) -> bool) -> Vec<Device> {
    volumes
        .into_iter()
        .filter_map(|vol| {
            let kind = if is_seestar_label(&vol.label) && has_kind(&vol.mount, DeviceKind::Seestar) {
                DeviceKind::Seestar
            } else if has_kind(&vol.mount, DeviceKind::Dwarf) {
                DeviceKind::Dwarf
            } else {
                return None;
            };
            Some(Device {
                kind,
                root: vol.mount,
                label: vol.label,
                volume: vol.guid,
                total_bytes: vol.total_bytes,
                free_bytes: vol.free_bytes,
            })
        })
        .collect()
}

struct PreviewCandidate {
    timestamp: Option<String>,
    file_name: String,
    path: PathBuf,
}

fn preview_candidate(file_name: &str, path: PathBuf, prefixes: &[&str]) -> Option<PreviewCandidate> {
    let (stem, ext) = file_name.rsplit_once('.')?;
    if !ext.eq_ignore_ascii_case("jpg") && !ext.eq_ignore_ascii_case("jpeg") {
        return None;
    }
    if strip_suffix_ascii_ci(stem, "_thn").is_some() {
        return None;
    }
    if !prefixes.iter().any(|prefix| strip_prefix_ascii_ci(stem, prefix).is_some()) {
        return None;
    }
    let timestamp = stem.rsplit('_').next().filter(|part| is_valid_local_time(part)).map(str::to_owned);
    Some(PreviewCandidate { timestamp, file_name: file_name.to_owned(), path })
}

fn update_newest_preview(slot: &mut Option<PreviewCandidate>, cand: PreviewCandidate) {
    let replace = match slot {
        None => true,
        Some(prev) => cand
            .timestamp
            .cmp(&prev.timestamp)
            .then_with(|| cand.file_name.to_lowercase().cmp(&prev.file_name.to_lowercase()))
            .then_with(|| cand.file_name.cmp(&prev.file_name))
            .is_gt(),
    };
    if replace {
        *slot = Some(cand);
    }
}

fn find_stacked_preview(sibling_dir: &Path) -> Option<PreviewCandidate> {
    let entries = std::fs::read_dir(sibling_dir).ok()?;
    let mut best: Option<PreviewCandidate> = None;
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() || !ft.is_file() {
            continue;
        }
        let Some(file_name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if let Some(cand) = preview_candidate(&file_name, entry.path(), &["stacked_", "dso_stacked_"]) {
            update_newest_preview(&mut best, cand);
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_volume(mount: &str, label: &str, guid: &str) -> VolumeInfo {
        VolumeInfo {
            guid: guid.into(),
            mount: PathBuf::from(mount),
            label: label.into(),
            total_bytes: 110_000_000_000,
            free_bytes: 50_000_000_000,
            is_hdd: Some(false),
        }
    }

    #[test]
    fn seestar_label_matching_covers_variants_and_rejects_others() {
        for ok in ["Seestar", "seestar", "SEESTAR", "Seestar S30", "Seestar S30 Pro", "Seestar_S50", " Seestar "] {
            assert!(is_seestar_label(ok), "Label hätte erkannt werden müssen: {ok:?}");
        }
        for bad in ["", "Windows", "Astrofotos", "MySeestar", "SeestarBackup"] {
            assert!(!is_seestar_label(bad), "Label hätte abgelehnt werden müssen: {bad:?}");
        }
    }

    #[test]
    fn device_kind_works_and_name() {
        assert_eq!(DeviceKind::Seestar.works(), "MyWorks");
        assert_eq!(DeviceKind::Seestar.name(), "Seestar");
        assert_eq!(DeviceKind::Dwarf.works(), "Astronomy");
        assert_eq!(DeviceKind::Dwarf.name(), "DWARF");
    }

    #[test]
    fn detect_devices_requires_seestar_label_and_works_dir() {
        let vols = vec![
            fake_volume("C:\\", "Windows", "guid-c"),
            fake_volume("E:\\", "Astrofotos", "guid-e"),
            fake_volume("F:\\", "Seestar", "guid-f"),
            fake_volume("G:\\", "Seestar S30", "guid-g"),
            fake_volume("H:\\", "Seestar", "guid-h"),
        ];
        let found = detect_devices(vols, |root, kind| {
            kind == DeviceKind::Seestar
                && (root == Path::new("E:\\") || root == Path::new("F:\\") || root == Path::new("G:\\"))
        });
        assert_eq!(found.len(), 2);
        assert_eq!(
            found[0],
            Device {
                kind: DeviceKind::Seestar,
                root: PathBuf::from("F:\\"),
                label: "Seestar".into(),
                volume: "guid-f".into(),
                total_bytes: 110_000_000_000,
                free_bytes: 50_000_000_000,
            }
        );
        assert_eq!(found[1].kind, DeviceKind::Seestar);
        assert_eq!(found[1].root, PathBuf::from("G:\\"));
        assert_eq!(found[1].label, "Seestar S30");
    }

    #[test]
    fn detect_devices_finds_dwarf_regardless_of_label() {
        let vols = vec![
            fake_volume("C:\\", "Windows", "guid-c"),
            fake_volume("F:\\", "", "guid-f"),
            fake_volume("G:\\", "SD-Karte", "guid-g"),
            fake_volume("H:\\", "Seestar", "guid-h"),
        ];
        let found = detect_devices(vols, |root, kind| match kind {
            DeviceKind::Seestar => root == Path::new("H:\\"),
            DeviceKind::Dwarf => root == Path::new("F:\\") || root == Path::new("G:\\"),
        });
        assert_eq!(found.len(), 3);
        assert_eq!(found[0].kind, DeviceKind::Dwarf);
        assert_eq!(found[0].root, PathBuf::from("F:\\"));
        assert_eq!(found[1].kind, DeviceKind::Dwarf);
        assert_eq!(found[1].root, PathBuf::from("G:\\"));
        assert_eq!(found[2].kind, DeviceKind::Seestar);
        assert_eq!(found[2].root, PathBuf::from("H:\\"));
    }

    #[test]
    fn has_dwarf_astronomy_requires_marker_folder() {
        let tmp = tempfile::TempDir::new().expect("TempDir");
        assert!(!crate::dwarf::has_dwarf_astronomy(tmp.path()));

        // Nur ein Ordner Astronomy ohne DWARF-Ordner ist kein Gerät.
        let astro = tmp.path().join("Astronomy");
        std::fs::create_dir_all(astro.join("Fotos")).expect("Fotos");
        std::fs::create_dir_all(astro.join("RESTACKED")).expect("RESTACKED");
        std::fs::write(astro.join("CALI_FRAME"), b"datei").expect("Datei");
        assert!(!crate::dwarf::has_dwarf_astronomy(tmp.path()));

        // Mit einem DWARF-/Draco-Ordner oder CALI_FRAME als Ordner wird es erkannt.
        for marker in [
            "DWARF_RAW_TELE_M 31_EXP_30_GAIN_70_2025-10-24-22-41-19-941",
            "DWARF_DARK",
            "Draco_RAW",
            "Draco_DARK",
            "CALI_FRAME",
        ] {
            let drive = tempfile::TempDir::new().expect("TempDir");
            std::fs::create_dir_all(drive.path().join("Astronomy").join(marker)).expect("Marker");
            assert!(crate::dwarf::has_dwarf_astronomy(drive.path()), "Marker {marker} nicht erkannt");
        }
    }

    #[test]
    fn preview_candidate_orders_by_timestamp_and_skips_thumbnails() {
        let mut best = None;
        let older_higher_stack = preview_candidate(
            "Stacked_900_C 9_20.0s_LP_20261206-220000.jpg",
            PathBuf::from("older.jpg"),
            &["stacked_", "dso_stacked_"],
        )
        .expect("gültige Vorschau");
        let newer_lower_stack = preview_candidate(
            "Stacked_100_C 9_20.0s_LP_20261207-012933.jpg",
            PathBuf::from("newer.jpg"),
            &["stacked_", "dso_stacked_"],
        )
        .expect("gültige Vorschau");
        update_newest_preview(&mut best, older_higher_stack);
        update_newest_preview(&mut best, newer_lower_stack);
        assert_eq!(best.map(|c| c.path), Some(PathBuf::from("newer.jpg")));

        assert!(
            preview_candidate(
                "Stacked_674_C 9_20.0s_LP_20261207-012933_thn.jpg",
                PathBuf::from("thn.jpg"),
                &["stacked_", "dso_stacked_"],
            )
            .is_none()
        );
        assert!(
            preview_candidate(
                "Stacked_674_C 9_20.0s_LP_20261207-012933.fit",
                PathBuf::from("fit.fit"),
                &["stacked_", "dso_stacked_"],
            )
            .is_none()
        );
    }
}
