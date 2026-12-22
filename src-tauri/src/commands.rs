//! Befehle, die die Oberfläche aufruft.

use crate::error::AppError;
use crate::state::AppState;
use astro_index::ScanOptions;
use astro_index::model::{
    ProjectCard, ProjectDetail, ProjectStatus, RemovalImpact, RootConfig, RootStatus, ScanReport, Statistics,
    StorageOverview,
};
use astro_sky::ObjectSummary;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;

type Result<T> = std::result::Result<T, AppError>;

/// Projekt samt Objektdaten aus dem Katalog.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectView {
    #[serde(flatten)]
    card: ProjectCard,
    object: Option<ObjectSummary>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectDetailView {
    #[serde(flatten)]
    detail: ProjectDetail,
    object: Option<ObjectSummary>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanStatus {
    running: bool,
    last_report: Option<ScanReport>,
    catalog_ready: bool,
    catalog_loading: bool,
}

fn object_of(state: &AppState, card: &ProjectCard) -> Option<ObjectSummary> {
    state.catalog()?.resolve(card.object_code.as_deref()?)
}

#[tauri::command(async)]
pub fn list_projects(state: State<'_, AppState>) -> Result<Vec<ProjectView>> {
    let cards = state.library.projects()?;
    Ok(cards.into_iter().map(|card| ProjectView { object: object_of(&state, &card), card }).collect())
}

#[tauri::command(async)]
pub fn get_project(state: State<'_, AppState>, id: i64) -> Result<ProjectDetailView> {
    let detail = state.library.project(id)?;
    Ok(ProjectDetailView { object: object_of(&state, &detail.card), detail })
}

#[tauri::command(async)]
pub fn get_statistics(state: State<'_, AppState>) -> Result<Statistics> {
    Ok(state.library.statistics()?)
}

#[tauri::command(async)]
pub fn get_storage(state: State<'_, AppState>) -> Result<StorageOverview> {
    Ok(state.library.storage()?)
}

#[tauri::command(async)]
pub fn get_roots(state: State<'_, AppState>) -> Result<Vec<RootStatus>> {
    Ok(state.library.roots()?)
}

#[tauri::command(async)]
pub fn set_roots(app: AppHandle, state: State<'_, AppState>, roots: Vec<RootConfig>) -> Result<()> {
    // Anmelden wie ein Einlesen: Bis die Ordner gespeichert sind, beginnt dann weder eines noch ein Auftrag noch eine
    // Messung.
    if state.scan.running.swap(true, Ordering::SeqCst) {
        return Err(AppError::message("Bitte warte, bis das Einlesen fertig ist"));
    }
    let saved = save_roots(&state, &roots);
    state.scan.running.store(false, Ordering::SeqCst);
    if saved.is_err() {
        // Nach dem Speichern liest die Oberfläche neu ein, und die Messung geht weiter. Nach einem Fehler nicht.
        crate::quality::after_scan(&app);
    }
    saved
}

fn save_roots(state: &AppState, roots: &[RootConfig]) -> Result<()> {
    if state.archive.running.load(Ordering::SeqCst) {
        return Err(AppError::message("Bitte warte, bis der laufende Auftrag fertig ist"));
    }
    if !crate::quality::make_room(state) {
        return Err(AppError::message("Bitte warte, bis die Qualitätsmessung fertig ist"));
    }
    Ok(state.library.set_roots(roots)?)
}

/// Was aus der App verschwände, wenn nur noch `roots` eingerichtet wären. Ändert nichts.
#[tauri::command(async)]
pub fn removal_impact(state: State<'_, AppState>, roots: Vec<RootConfig>) -> Result<RemovalImpact> {
    Ok(state.library.removal_impact(&roots)?)
}

/// Ob das Einlesen begonnen hat. Die Oberfläche wartet nur bei `started` und `running` auf Meldungen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ScanStart {
    Started,
    /// Läuft schon, die Meldungen kommen von dort.
    Running,
    /// Ein Auftrag läuft. Danach liest die App ohnehin neu ein.
    Blocked,
}

/// Startet das Einlesen im Hintergrund. Meldet `scan-progress` und am Ende `scan-finished`.
#[tauri::command(async)]
pub fn start_scan(app: AppHandle, force: bool) -> Result<ScanStart> {
    Ok(begin_scan(&app, force))
}

/// Wie [`start_scan`]. Nie zugleich mit einem Auftrag. Eine Qualitätsmessung macht Platz und geht danach weiter. Kann ein
/// erzwungenes Einlesen gerade nicht beginnen, holt es das nächste nach.
pub fn begin_scan(app: &AppHandle, force: bool) -> ScanStart {
    let state = app.state::<AppState>();
    if force {
        state.scan.force_next.store(true, Ordering::SeqCst);
    }
    // Erst den eigenen Schalter setzen, dann die anderen prüfen (wie beim Archiv): So starten nie beide.
    if state.scan.running.swap(true, Ordering::SeqCst) {
        return ScanStart::Running;
    }
    if state.archive.running.load(Ordering::SeqCst) {
        state.scan.running.store(false, Ordering::SeqCst);
        return ScanStart::Blocked;
    }
    let force = state.scan.force_next.swap(false, Ordering::SeqCst);
    state.scan.cancel.store(false, Ordering::Release);
    let library = Arc::clone(&state.library);
    let cancel = Arc::clone(&state.scan.cancel);
    let app = app.clone();
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        if !crate::quality::make_room(&state) {
            if force && !cancel.load(Ordering::Acquire) {
                state.scan.force_next.store(true, Ordering::SeqCst);
            }
            state.scan.running.store(false, Ordering::SeqCst);
            let _ = app.emit("scan-failed", "Die Qualitätsmessung ließ sich nicht anhalten");
            return;
        }
        let reporter = app.clone();
        let options = ScanOptions { force, ..ScanOptions::default() };
        let progress = move |progress| {
            let _ = reporter.emit("scan-progress", progress);
        };
        // Auch nach einer Panik muss der Schalter zurück, sonst sperrt er Aufträge, Messung und jedes weitere Einlesen.
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| library.scan(&options, &progress, &cancel)));
        state.scan.running.store(false, Ordering::SeqCst);
        let _ = match result {
            Ok(Ok(report)) => {
                *state.scan.last_report.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) =
                    Some(report.clone());
                app.emit("scan-finished", report)
            }
            Ok(Err(error)) => app.emit("scan-failed", error.to_string()),
            Err(_) => app.emit("scan-failed", "Interner Fehler beim Einlesen"),
        };
        // Währenddessen kam „Alles neu lesen“ dazu. Messen und Lösen folgen dann nach diesem zweiten Durchgang.
        if state.scan.force_next.load(Ordering::SeqCst) && begin_scan(&app, false) == ScanStart::Started {
            return;
        }
        crate::solving::after_scan(&app);
        // Auch nach einem Fehler: Die Messung hat dafür Platz gemacht und bliebe sonst stehen.
        crate::quality::after_scan(&app);
    });
    ScanStart::Started
}

#[tauri::command]
pub fn cancel_scan(state: State<'_, AppState>) {
    state.scan.force_next.store(false, Ordering::SeqCst);
    state.scan.cancel.store(true, Ordering::Release);
}

#[tauri::command]
pub fn scan_status(state: State<'_, AppState>) -> ScanStatus {
    ScanStatus {
        running: state.scan.running.load(Ordering::Acquire),
        last_report: state.scan.last_report.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone(),
        catalog_ready: state.catalog().is_some() && crate::catalogs::complete(&state.catalog_folder()),
        catalog_loading: state.catalog_download.running.load(Ordering::Acquire),
    }
}

/// Lädt fehlende Kataloge im Hintergrund (Ereignisse `katalog-fortschritt`, `katalog-fertig`, `katalog-fehler`).
#[tauri::command]
pub fn download_catalogs(app: AppHandle) {
    crate::catalogs::start_download(&app);
}

#[tauri::command]
pub fn cancel_catalog_download(state: State<'_, AppState>) {
    state.catalog_download.cancel.store(true, Ordering::Release);
}

#[tauri::command(async)]
pub fn set_main_image(state: State<'_, AppState>, project_id: i64, image_id: Option<i64>) -> Result<()> {
    Ok(state.library.set_main_image(project_id, image_id)?)
}

#[tauri::command(async)]
pub fn set_title(state: State<'_, AppState>, project_id: i64, title: Option<String>) -> Result<()> {
    Ok(state.library.set_title(project_id, title.as_deref())?)
}

#[tauri::command(async)]
pub fn set_notes(state: State<'_, AppState>, project_id: i64, notes: String) -> Result<()> {
    Ok(state.library.set_notes(project_id, &notes)?)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusChange {
    project_id: i64,
    status: ProjectStatus,
}

/// Legt fest, welche Projekte offen und welche abgeschlossen sind (alle Änderungen oder keine).
#[tauri::command(async)]
pub fn set_status(state: State<'_, AppState>, changes: Vec<StatusChange>) -> Result<()> {
    let changes: Vec<(i64, ProjectStatus)> =
        changes.into_iter().map(|change| (change.project_id, change.status)).collect();
    Ok(state.library.set_status(&changes, crate::archive::now_ms())?)
}

#[tauri::command(async)]
pub fn link_location(state: State<'_, AppState>, location_id: i64, project_id: i64) -> Result<()> {
    Ok(state.library.link_location(location_id, project_id)?)
}

/// Öffnet einen Ordner des Projekts im Explorer.
#[tauri::command(async)]
pub fn reveal_project(app: AppHandle, state: State<'_, AppState>, id: i64, location_id: i64) -> Result<()> {
    let detail = state.library.project(id)?;
    let location = detail
        .locations
        .iter()
        .find(|location| location.id == location_id)
        .ok_or_else(|| AppError::message("Dieser Ordner gehört nicht zum Projekt"))?;
    if !location.available {
        return Err(AppError::message("Der Ordner ist gerade nicht erreichbar"));
    }
    app.opener()
        .open_path(location.path.to_string_lossy(), None::<&str>)
        .map_err(|error| AppError::message(format!("Explorer lässt sich nicht öffnen: {error}")))
}

#[tauri::command(async)]
pub fn reveal_image(app: AppHandle, state: State<'_, AppState>, image_id: i64) -> Result<()> {
    let path = existing_image(&state, image_id)?;
    app.opener()
        .reveal_item_in_dir(path)
        .map_err(|error| AppError::message(format!("Explorer lässt sich nicht öffnen: {error}")))
}

#[tauri::command(async)]
pub fn open_in_siril(state: State<'_, AppState>, image_id: i64) -> Result<()> {
    let path = existing_image(&state, image_id)?;
    let siril =
        PathBuf::from(std::env::var_os("ProgramFiles").unwrap_or_default()).join(r"Siril\bin\siril.exe");
    if !siril.is_file() {
        return Err(AppError::message("Siril wurde nicht unter „Programme“ gefunden"));
    }
    std::process::Command::new(siril)
        .arg(path)
        .spawn()
        .map(drop)
        .map_err(|error| AppError::message(format!("Siril startet nicht: {error}")))
}

fn existing_image(state: &AppState, image_id: i64) -> Result<PathBuf> {
    let path = state.library.image_path(image_id)?;
    if path.is_file() { Ok(path) } else { Err(AppError::message("Die Datei ist gerade nicht erreichbar")) }
}
