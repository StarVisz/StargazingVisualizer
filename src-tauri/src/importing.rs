//! Import vom Teleskop (Seestar, DWARF) über USB oder Speicherkarte: Gerät finden, Aufnahmen mit dem Index
//! vergleichen, Ziele vorschlagen, Auftrag planen. Auf dem Gerät wird nur gelesen. Kopiert und geprüft wird in der
//! Auftragsreihe (`archive.rs`).

use crate::archive::{self, PlanView, Planned, archive_error, keep_plan, rate};
use crate::error::AppError;
use crate::state::AppState;
use astro_archive::JobKind;
use astro_archive::plan::{self, ImportRequest};
use astro_archive::win::WinFs;
use astro_import::{Device, DeviceKind, ImportGroup, ImportTarget, NoNames, ObjectNames};
use astro_index::model::RootRole;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use tauri::State;

type Result<T> = std::result::Result<T, AppError>;

/// Gemessen am Gerät des Nutzers (2026-12-16): 38 MB/s über USB.
const SEESTAR_BYTES_PER_S: f64 = 38e6;

#[derive(Default)]
pub struct ImportState {
    /// Schalter des letzten Lesens. Jedes hat einen eigenen: Mit einem gemeinsamen höbe ein neues Lesen den Abbruch des
    /// vorigen auf, und dessen veraltetes Ergebnis könnte als letztes ankommen.
    cancel: Mutex<Arc<AtomicBool>>,
    last: Mutex<Option<Reading>>,
}

/// Was beim letzten Lesen auf dem Gerät lag.
struct Reading {
    number: u64,
    device: Device,
    groups: Vec<ImportGroup>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GroupView {
    #[serde(flatten)]
    group: ImportGroup,
    has_preview: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LibraryDrive {
    letter: String,
    free_bytes: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportView {
    device: Device,
    /// Steigt mit jedem Lesen, Teil der Adresse der Vorschaubilder.
    reading: u64,
    groups: Vec<GroupView>,
    issues: Vec<String>,
    library: Option<LibraryDrive>,
}

/// Angeschlossene Geräte. Für Prüfläufe mit umgelenktem Datenordner steht `STARGAZING_SEESTAR` für ein Gerät: ein
/// Ordner mit `Astronomy` (DWARF) oder `MyWorks` (Seestar), der auf einem anderen Laufwerk liegen muss als die
/// Bibliothek.
pub fn devices() -> Vec<Device> {
    let stand_in = std::env::var_os("STARGAZING_SEESTAR").filter(|_| std::env::var_os("STARGAZING_DATA").is_some());
    let Some(root) = stand_in.map(PathBuf::from) else {
        return astro_import::find_devices();
    };
    let Some(volume) = astro_index::volume::volume_of(&root) else {
        return Vec::new();
    };
    let kind = if root.join(DeviceKind::Dwarf.works()).is_dir() {
        DeviceKind::Dwarf
    } else if root.join(DeviceKind::Seestar.works()).is_dir() {
        DeviceKind::Seestar
    } else {
        return Vec::new();
    };
    vec![Device {
        kind,
        root,
        label: format!("{} (Prüflauf)", kind.name()),
        volume: volume.guid,
        total_bytes: volume.total_bytes,
        free_bytes: volume.free_bytes,
    }]
}

/// Fragt nur die Laufwerke ab, liest keine Aufnahmen.
#[tauri::command(async)]
pub fn seestar_devices() -> Vec<Device> {
    devices()
}

/// Liest, welche Aufnahmen auf dem Gerät neu sind, und schlägt Ordner vor.
#[tauri::command(async)]
pub fn seestar_read(state: State<'_, AppState>) -> Result<ImportView> {
    let devices = devices();
    let device = match devices.as_slice() {
        [device] => device.clone(),
        [] => return Err(AppError::message("Kein Teleskop gefunden")),
        _ => return Err(AppError::message("Mehrere Teleskope sind angeschlossen. Lass nur eines dran")),
    };
    let cancel = Arc::new(AtomicBool::new(false));
    std::mem::replace(&mut *lock(&state.importing.cancel), Arc::clone(&cancel)).store(true, Ordering::Release);
    let content = astro_import::read_device(&device, &cancel).map_err(import_error)?;
    let catalog = state.catalog();
    let names: &dyn ObjectNames = match catalog.as_deref() {
        Some(catalog) => catalog,
        None => &NoNames,
    };
    let groups = astro_import::suggest(&state.library, names, &content).map_err(import_error)?;
    let mut last = lock(&state.importing.last);
    if cancel.load(Ordering::Acquire) {
        return Err(import_error(astro_import::ImportError::Cancelled));
    }
    let reading = last.as_ref().map_or(1, |last| last.number + 1);
    *last = Some(Reading { number: reading, device: device.clone(), groups: groups.clone() });
    drop(last);
    Ok(ImportView {
        device,
        reading,
        groups: groups.into_iter().map(|group| GroupView { has_preview: group.preview.is_some(), group }).collect(),
        issues: content.issues,
        library: library_drive(&state)?,
    })
}

#[tauri::command]
pub fn seestar_cancel(state: State<'_, AppState>) {
    lock(&state.importing.cancel).store(true, Ordering::Release);
}

/// Laufwerk des ersten erreichbaren Bibliotheksordners, dorthin kommen neue Projektordner.
fn library_drive(state: &AppState) -> Result<Option<LibraryDrive>> {
    let roots = state.library.roots()?;
    Ok(roots.iter().filter(|root| root.role == RootRole::Library && root.online).find_map(|root| {
        let volume = astro_index::volume::volume_of(&root.path)?;
        Some(LibraryDrive {
            letter: volume.mount.to_string_lossy().trim_end_matches('\\').to_string(),
            free_bytes: volume.free_bytes,
        })
    }))
}

fn import_error(error: astro_import::ImportError) -> AppError {
    AppError::message(error.to_string())
}

/// Vorhandenes Projekt oder Name eines neuen Ordners.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", untagged)]
pub enum TargetChoice {
    #[serde(rename_all = "camelCase")]
    Project { project_id: i64 },
    Folder { folder: String },
}

fn resolve_target(state: &AppState, choice: &TargetChoice) -> Result<ImportTarget> {
    match choice {
        TargetChoice::Project { project_id } => astro_import::target_for_project(&state.library, *project_id),
        TargetChoice::Folder { folder } => astro_import::target_for_folder(&state.library, folder),
    }
    .map_err(import_error)
}

/// Prüft ein vom Nutzer gewähltes Ziel und nennt seinen Ordner.
#[tauri::command(async)]
pub fn import_target(state: State<'_, AppState>, target: TargetChoice) -> Result<ImportTarget> {
    resolve_target(&state, &target)
}

/// Freier Ordnername für eine Gruppe, für die es eigentlich schon ein Projekt gibt.
#[tauri::command(async)]
pub fn import_new_folder(state: State<'_, AppState>, key: String) -> Result<ImportTarget> {
    let base = {
        let last = lock(&state.importing.last);
        let group = last
            .as_ref()
            .and_then(|reading| reading.groups.iter().find(|group| group.key == key))
            .ok_or_else(|| AppError::message("Die Liste ist nicht mehr aktuell, bitte lies das Teleskop neu ein"))?;
        let name = (group.name != group.code).then_some(group.name.as_str());
        astro_import::folder_name(name, &group.code, group.mosaic, Some(&group.filter))
    };
    astro_import::target_for_free_folder(&state.library, &base).map_err(import_error)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportChoice {
    key: String,
    target: TargetChoice,
    /// Früher gelöschte Aufnahmen mitnehmen.
    gone: bool,
    /// Ältere Aufnahmen des Projekts aus dem Archiv dazuholen.
    restore: bool,
}

/// Plant das Holen der gewählten Gruppen, je Gruppe ein Auftrag, dazu je Archivordner einer zum Dazuholen.
#[tauri::command(async)]
pub fn plan_import(state: State<'_, AppState>, choices: Vec<ImportChoice>) -> Result<PlanView> {
    let (device, groups) = match lock(&state.importing.last).as_ref() {
        Some(reading) => (reading.device.clone(), reading.groups.clone()),
        None => return Err(AppError::message("Lies zuerst das Teleskop ein")),
    };
    let connected = devices().iter().any(|found| found.volume == device.volume);
    if !connected {
        return Err(AppError::message("Das Teleskop wurde inzwischen getrennt. Schließ es an und lies es neu ein"));
    }
    let roots = archive::roots(&state)?;
    let light_sets = state.library.light_set_files()?;
    let mut jobs: Vec<Planned> = Vec::new();
    let mut restored: Vec<i64> = Vec::new();
    let mut restore_jobs: Vec<Planned> = Vec::new();
    for choice in &choices {
        let group = groups
            .iter()
            .find(|group| group.key == choice.key)
            .ok_or_else(|| AppError::message("Die Liste ist nicht mehr aktuell, bitte lies das Teleskop neu ein"))?;
        let target = resolve_target(&state, &choice.target)?;
        let (project_id, lights_dir) = match &target {
            ImportTarget::Project { project_id, lights_dir, .. } => (Some(*project_id), lights_dir.clone()),
            ImportTarget::NewFolder { lights_dir, .. } => (None, lights_dir.clone()),
        };
        let mut files = group.new_files.clone();
        if choice.gone {
            files.extend(group.gone_files.iter().cloned());
        }
        if files.is_empty() {
            return Err(AppError::message(format!("Für „{}“ gibt es nichts zu holen", group.name)));
        }
        let count = if files.len() == 1 { "1 Aufnahme".to_string() } else { format!("{} Aufnahmen", files.len()) };
        let device_name = device.kind.name();
        let request = ImportRequest {
            project_id,
            title: format!("{}: {count} vom {device_name}", group.name),
            device_root: device.root.clone(),
            device_volume: device.volume.clone(),
            works: device.kind.works().to_string(),
            device_name: device_name.to_string(),
            source_dir: group.source_dir.clone(),
            files,
            target_dir: lights_dir.clone(),
            roots: roots.clone(),
        };
        let plan = plan::plan_import(&WinFs::new(), &request).map_err(archive_error)?;
        let target_rate = rate(&lights_dir);
        let compare = plan.total_bytes.saturating_sub(plan.copy_bytes) as f64;
        let seconds = plan.copy_bytes as f64 * (1.0 / SEESTAR_BYTES_PER_S.min(target_rate) + 1.0 / target_rate)
            + compare * (1.0 / SEESTAR_BYTES_PER_S + 1.0 / target_rate);
        jobs.push(Planned {
            plan,
            undo_of: None,
            source: group.source_dir.clone(),
            target: Some(lights_dir.clone()),
            seconds,
        });
        if let (true, ImportTarget::Project { project_id, archived, .. }) = (choice.restore, &target) {
            let name = archive::project_name(&state, *project_id);
            for part in archived {
                // Zwei Gruppen können dasselbe Projekt füllen, geholt wird sein Archiv nur einmal.
                if restored.contains(&part.light_set_id) {
                    continue;
                }
                let Some(set) = light_sets.iter().find(|set| set.light_set_id == part.light_set_id) else {
                    continue;
                };
                restored.push(part.light_set_id);
                let title = format!("{name}: ältere Aufnahmen aus dem Archiv dazuholen");
                let (source, target) = (set.path.clone(), lights_dir.clone());
                restore_jobs.push(archive::plan_transfer(
                    &roots,
                    JobKind::Copy,
                    *project_id,
                    source,
                    target,
                    title,
                    Some(part.files.clone()),
                )?);
            }
        }
    }
    if jobs.is_empty() {
        return Err(AppError::message("Nichts zum Holen gewählt"));
    }
    jobs.append(&mut restore_jobs);
    keep_plan(&state, jobs)
}

/// Vorschaubild einer Gruppe vom Gerät. Der Pfad stammt aus dem letzten Lesen, nie aus der Adresse.
pub fn preview_path(state: &AppState, reading: u64, index: usize) -> Option<PathBuf> {
    let last = lock(&state.importing.last);
    let last = last.as_ref().filter(|last| last.number == reading)?;
    last.groups.get(index)?.preview.as_deref().map(Path::to_path_buf)
}
