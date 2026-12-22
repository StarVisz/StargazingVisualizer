//! Karte der Standorte. Sie liegt als eine Datei auf der Platte (OpenStreetMap, ODbL 1.0) und braucht danach kein Netz.
//!
//! - `http://karte.localhost/<z>/<x>/<y>.mvt`: Kachel aus dieser Datei. Fehlt sie, kommt 204, nie eine Anfrage ins Netz:
//!   Wer sich eine Karte Kachel für Kachel von einem Server holt, verrät ihm, wo er wohnt.
//! - [`place_positions`] ist die einzige Stelle, an der die Oberfläche genaue Orte bekommt, und nur für diese Ansicht.

use crate::error::AppError;
use crate::net;
use crate::state::AppState;
use astro_index::model::PlacePosition;
use astro_map::{MapFile, MapInfo, parse_tile_path};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tauri::http::{Request, Response, StatusCode};
use tauri::{AppHandle, Emitter, Manager, Runtime, State, UriSchemeContext, UriSchemeResponder};

type Result<T> = std::result::Result<T, AppError>;

/// Im Katalogordner, neben den Himmelsdaten.
const FILE: &str = "karte-deutschland.pmtiles";

struct Release {
    url: &'static str,
    bytes: u64,
    sha256: &'static str,
}

/// Fertige Karte zum Herunterladen. Gebaut mit
/// `werkzeuge/karte-bauen.ps1`. Wer eine neue Karte hochlädt, ändert hier Kennung, Größe und Prüfsumme.
const RELEASE: Option<Release> = Some(Release {
    url: "https://github.com/StarVisz/StargazingVisualizer/releases/download/karte-1/karte-deutschland.pmtiles",
    bytes: 1_829_015_366,
    sha256: "05c17aee054c877c19e29ac7b6039c50dcde9bcde6564d306db2a7f455d0af39",
});

/// Öffnet die Seite von OpenStreetMap zu Urhebern und Lizenz. Der Hinweis an der Karte verweist darauf (ODbL, 4.3).
#[tauri::command]
pub fn open_map_source(app: AppHandle) -> Result<()> {
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_url("https://www.openstreetmap.org/copyright", None::<&str>)
        .map_err(|error| AppError::message(error.to_string()))
}

#[derive(Default)]
pub struct MapState {
    running: AtomicBool,
    cancel: AtomicBool,
    file: RwLock<Option<Arc<MapFile>>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MapStatus {
    /// `None`: keine Karte auf der Platte.
    info: Option<MapInfo>,
    /// Größe des Downloads. `None`: Es gibt gerade keinen.
    download_bytes: Option<u64>,
    loading: bool,
    /// Warum eine vorhandene Datei nicht nutzbar ist.
    problem: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct MapProgress {
    done: u64,
    total: u64,
}

fn path(state: &AppState) -> PathBuf {
    state.catalog_folder().join(FILE)
}

/// Geöffnete Karte, beim ersten Zugriff geöffnet. `Ok(None)`: Es gibt keine.
fn open(state: &AppState) -> Result<Option<Arc<MapFile>>> {
    if let Some(open) = state.maps.file.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone() {
        return Ok(Some(open));
    }
    let path = path(state);
    if !path.is_file() {
        return Ok(None);
    }
    let opened = Arc::new(MapFile::open(&path).map_err(|error| AppError::message(error.to_string()))?);
    *state.maps.file.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Arc::clone(&opened));
    Ok(Some(opened))
}

#[tauri::command(async)]
pub fn map_status(state: State<'_, AppState>) -> MapStatus {
    let (info, problem) = match open(&state) {
        Ok(file) => (file.map(|file| file.info().clone()), None),
        Err(error) => (None, Some(error.to_string())),
    };
    MapStatus {
        info,
        download_bytes: RELEASE.map(|release| release.bytes),
        loading: state.maps.running.load(Ordering::Acquire),
        problem,
    }
}

/// Lädt die Karte einmal. Gesendet wird nichts über den Nutzer: Es ist für alle dieselbe Datei. Meldet
/// `karte-fortschritt`, am Ende `karte-fertig` oder `karte-fehler`.
#[tauri::command]
pub fn map_download(app: AppHandle, state: State<'_, AppState>) {
    if state.maps.running.swap(true, Ordering::AcqRel) {
        return;
    }
    state.maps.cancel.store(false, Ordering::Release);
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let result = download(&app, &state).await;
        state.maps.running.store(false, Ordering::Release);
        let _ = match result {
            Ok(()) => app.emit("karte-fertig", ()),
            Err(error) => app.emit("karte-fehler", error.to_string()),
        };
    });
}

#[tauri::command]
pub fn map_cancel(state: State<'_, AppState>) {
    state.maps.cancel.store(true, Ordering::Release);
}

async fn download(app: &AppHandle, state: &AppState) -> Result<()> {
    let release = RELEASE.ok_or_else(|| AppError::message("Die Karte gibt es noch nicht zum Herunterladen"))?;
    let folder = state.catalog_folder();
    std::fs::create_dir_all(&folder)
        .map_err(|error| AppError::message(format!("{} nicht anlegbar: {error}", folder.display())))?;
    let client = net::client()?;
    let mut last = Instant::now() - Duration::from_secs(1);
    net::download_verified(&client, release.url, &path(state), release.sha256, &state.maps.cancel, |done| {
        if last.elapsed() >= Duration::from_millis(250) {
            last = Instant::now();
            let _ = app.emit("karte-fortschritt", MapProgress { done, total: release.bytes });
        }
    })
    .await?;
    *state.maps.file.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    open(state).map(|_| ())
}

pub fn handle_map<R: Runtime>(
    context: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let app = context.app_handle().clone();
    let path = request.uri().path().trim_start_matches('/').to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let (status, bytes) = match parse_tile_path(&path) {
            None => (StatusCode::BAD_REQUEST, Vec::new()),
            Some(key) => match open(&state).map(|file| file.map(|file| file.tile(key))) {
                Ok(Some(Ok(Some(bytes)))) => (StatusCode::OK, bytes),
                Ok(Some(Ok(None)) | None) => (StatusCode::NO_CONTENT, Vec::new()),
                Ok(Some(Err(error))) => {
                    // Ohne die Kachelnummer: Sie verriete, wohin der Nutzer gerade schaut.
                    eprintln!("Kartenkachel nicht lesbar: {error}");
                    (StatusCode::INTERNAL_SERVER_ERROR, Vec::new())
                }
                Err(error) => {
                    eprintln!("Karte nicht lesbar: {error}");
                    (StatusCode::INTERNAL_SERVER_ERROR, Vec::new())
                }
            },
        };
        let response = Response::builder()
            .status(status)
            .header("Content-Type", "application/vnd.mapbox-vector-tile")
            .header("Access-Control-Allow-Origin", "*")
            .header("Cache-Control", "no-store")
            .body(bytes)
            .unwrap_or_default();
        responder.respond(response);
    });
}

/// Genaue Orte der Standorte. **Nur für die Kartenansicht.** Nichts davon darf in Exporte, Protokolle oder ins Netz.
#[tauri::command(async)]
pub fn place_positions(state: State<'_, AppState>) -> Result<Vec<PlacePosition>> {
    Ok(state.library.place_positions()?)
}

/// Setzt einen eigenen Standort und gibt seine Kennung zurück.
#[tauri::command(async)]
pub fn add_place(state: State<'_, AppState>, latitude: f64, longitude: f64, name: Option<String>) -> Result<i64> {
    Ok(state.library.add_place(latitude, longitude, name.as_deref())?)
}

/// Verschiebt einen selbst gesetzten Standort. Die Kennung ändert sich dabei.
#[tauri::command(async)]
pub fn move_place(state: State<'_, AppState>, place: i64, latitude: f64, longitude: f64) -> Result<i64> {
    Ok(state.library.move_place(place, latitude, longitude)?)
}

#[tauri::command(async)]
pub fn remove_place(state: State<'_, AppState>, place: i64) -> Result<()> {
    Ok(state.library.remove_place(place)?)
}
