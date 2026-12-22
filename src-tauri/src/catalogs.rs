//! Objektkataloge laden, prüfen und ohne Neustart in Betrieb nehmen.
//!
//! Die Adressen enthalten die Prüfsumme, es kommt also immer genau der Stand, mit dem die App getestet wurde
//! (catalog-bundle-v4 vom 2026-12-11). Ohne Internet bleibt die App benutzbar, nur ohne Objektnamen.

use crate::error::AppError;
use crate::net;
use crate::state::AppState;
use astro_sky::Catalog;
use serde::Serialize;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

const BASE: &str = "https://downloads.seiza.fyi/data/v4/artifacts";

struct CatalogFile {
    name: &'static str,
    sha256: &'static str,
    size: u64,
}

const FILES: [CatalogFile; 4] = [
    CatalogFile {
        name: "objects.bin",
        sha256: "cf5a0f1ec6830ad2cd828d8657088df7abaf6a148e57495dbc690d1add6d09f7",
        size: 243_709_144,
    },
    CatalogFile {
        name: "object-distances.bin",
        sha256: "f70ebd2d325bf2d067e7eaaced4e44c96e94de130bfbc22415f1fcba82aea772",
        size: 9_673_035,
    },
    CatalogFile {
        name: "stars-lite-tycho2.bin",
        sha256: "9fdf3ce736cf6602ad676d3b50a673a25c0843358241c07ad617fcd05a6f1b1b",
        size: 25_473_888,
    },
    CatalogFile {
        name: "stars-lite-tycho2.ids.bin",
        sha256: "77e8b8c1cb9354d7f9427f79194297e22830548568876030ab5bada837279689",
        size: 100_435_815,
    },
];

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogProgress {
    pub done: u64,
    pub total: u64,
}

/// Dateien, die fehlen oder nicht die erwartete Größe haben. Die volle Prüfsumme wird nur beim Laden geprüft,
/// damit der Start schnell bleibt.
fn missing(folder: &Path) -> Vec<&'static CatalogFile> {
    FILES
        .iter()
        .filter(|file| std::fs::metadata(folder.join(file.name)).map(|meta| meta.len()).ok() != Some(file.size))
        .collect()
}

pub fn complete(folder: &Path) -> bool {
    missing(folder).is_empty()
}

/// Startet das Laden im Hintergrund, falls etwas fehlt und nicht schon geladen wird. Meldet `katalog-fortschritt`,
/// am Ende `katalog-fertig` oder `katalog-fehler` (deutscher Satz).
pub fn start_download(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.catalog_download.running.swap(true, Ordering::AcqRel) {
        return;
    }
    state.catalog_download.cancel.store(false, Ordering::Release);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let result = download(&app, &state).await;
        state.catalog_download.running.store(false, Ordering::Release);
        match result {
            Ok(()) => {
                let _ = app.emit("katalog-fertig", ());
            }
            Err(error) => {
                let _ = app.emit("katalog-fehler", error.to_string());
            }
        }
    });
}

async fn download(app: &AppHandle, state: &AppState) -> Result<(), AppError> {
    let folder = state.catalog_folder();
    std::fs::create_dir_all(&folder)
        .map_err(|error| AppError::message(format!("{} nicht anlegbar: {error}", folder.display())))?;
    let todo = missing(&folder);
    let total: u64 = todo.iter().map(|file| file.size).sum();
    let client = net::client()?;
    let mut finished = 0u64;
    let mut last_report = Instant::now() - Duration::from_secs(1);
    for file in todo {
        let url = format!("{BASE}/{}/{}", file.sha256, file.name);
        net::download_verified(
            &client,
            &url,
            &folder.join(file.name),
            file.sha256,
            &state.catalog_download.cancel,
            |done| {
                if last_report.elapsed() >= Duration::from_millis(200) {
                    last_report = Instant::now();
                    let _ = app.emit("katalog-fortschritt", CatalogProgress { done: finished + done, total });
                }
            },
        )
        .await?;
        finished += file.size;
    }
    let catalog = Catalog::open(&folder).map_err(|error| AppError::message(error.to_string()))?;
    state.set_catalog(Arc::new(catalog));
    Ok(())
}
