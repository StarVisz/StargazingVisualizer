//! Galaxienkatalog NED-LVS: einmal laden (die FITS-Datei geht beim Laden direkt in die SQLite-Datei, ohne die 1,2 GB
//! zu speichern) und je Bild abfragen. Gemeinfrei laut NED („The data are in the public domain.“), Zitat: Cook et al.
//! 2023, DOI 10.26132/NED8.

use crate::error::AppError;
use crate::net;
use crate::state::AppState;
use astro_galaxies::{Galaxy, GalaxyCatalog, NedLvsBuilder};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};

type Result<T> = std::result::Result<T, AppError>;

const URL: &str = "https://ned.ipac.caltech.edu/NED::LVS/fits/Current/";
/// Steht statt eines Datums im Katalog, wenn der Server den Stand nicht verrät.
const UNKNOWN_VERSION: &str = "unbekannt";
const FILE: &str = "galaxien.db";

#[derive(Default)]
pub struct GalaxyState {
    running: AtomicBool,
    cancel: AtomicBool,
    catalog: RwLock<Option<Arc<GalaxyCatalog>>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GalaxyStatus {
    ready: bool,
    version: Option<String>,
    count: u64,
    loading: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct GalaxyProgress {
    done: u64,
    total: u64,
}

fn file(state: &AppState) -> PathBuf {
    state.catalog_folder().join(FILE)
}

/// Geöffneter Katalog, beim ersten Zugriff geöffnet. Fehlt die Datei oder hat sie eine andere Fassung: `None`.
fn catalog(state: &AppState) -> Option<Arc<GalaxyCatalog>> {
    if let Some(open) = state.galaxies.catalog.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    {
        return Some(open);
    }
    let opened = Arc::new(GalaxyCatalog::open(&file(state)).ok()?);
    *state.galaxies.catalog.write().unwrap_or_else(|poisoned| poisoned.into_inner()) =
        Some(Arc::clone(&opened));
    Some(opened)
}

#[tauri::command(async)]
pub fn galaxy_status(state: State<'_, AppState>) -> GalaxyStatus {
    let loading = state.galaxies.running.load(Ordering::Acquire);
    match catalog(&state) {
        Some(open) => GalaxyStatus {
            ready: true,
            version: Some(open.source_version().to_string()),
            count: open.len(),
            loading,
        },
        None => GalaxyStatus { ready: false, version: None, count: 0, loading },
    }
}

/// Lädt NED-LVS und baut daraus die Galaxien-Datei. Meldet `galaxien-fortschritt`, am Ende `galaxien-fertig` oder
/// `galaxien-fehler`. Läuft schon ein Laden, passiert nichts.
#[tauri::command]
pub fn download_galaxies(app: AppHandle, state: State<'_, AppState>) {
    if state.galaxies.running.swap(true, Ordering::AcqRel) {
        return;
    }
    state.galaxies.cancel.store(false, Ordering::Release);
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let result = download(&app, &state).await;
        state.galaxies.running.store(false, Ordering::Release);
        let _ = match result {
            Ok(()) => app.emit("galaxien-fertig", ()),
            Err(error) => app.emit("galaxien-fehler", error.to_string()),
        };
    });
}

#[tauri::command]
pub fn cancel_galaxy_download(state: State<'_, AppState>) {
    state.galaxies.cancel.store(true, Ordering::Release);
}

/// Stand der Antwort als `JJJJ-MM-TT`. Unter `URL` liegt immer die neueste Fassung, ihr Datum steht nur im Dateinamen
/// (`NEDLVS_20261216.fits`): in `Content-Disposition`, sonst in der Adresse nach einer Weiterleitung.
fn source_version(disposition: Option<&str>, address: &str) -> Option<String> {
    disposition.and_then(date_in_file_name).or_else(|| date_in_file_name(address))
}

fn date_in_file_name(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    lower.match_indices("nedlvs_").find_map(|(at, prefix)| {
        let rest = &lower[at + prefix.len()..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits != 8 {
            return None;
        }
        let (year, month, day) = (&rest[..4], &rest[4..6], &rest[6..8]);
        let plausible =
            year.starts_with("20") && ("01"..="12").contains(&month) && ("01"..="31").contains(&day);
        plausible.then(|| format!("{year}-{month}-{day}"))
    })
}

async fn download(app: &AppHandle, state: &AppState) -> Result<()> {
    let folder = state.catalog_folder();
    std::fs::create_dir_all(&folder)
        .map_err(|error| AppError::message(format!("{} nicht anlegbar: {error}", folder.display())))?;
    let target = file(state);
    let client = net::client()?;
    let mut response =
        client.get(URL).send().await.and_then(|r| r.error_for_status()).map_err(net::offline)?;
    let total = response.content_length().unwrap_or(0);
    let disposition =
        response.headers().get(reqwest::header::CONTENT_DISPOSITION).and_then(|value| value.to_str().ok());
    let version = source_version(disposition, response.url().as_str());
    let mut builder =
        NedLvsBuilder::new(&target, version.as_deref().unwrap_or(UNKNOWN_VERSION)).map_err(galaxy_error)?;
    let mut done = 0u64;
    let mut last = Instant::now() - Duration::from_secs(1);
    loop {
        if state.galaxies.cancel.load(Ordering::Acquire) {
            builder.abort();
            return Err(AppError::message("Laden abgebrochen"));
        }
        let chunk = match response.chunk().await {
            Ok(Some(chunk)) => chunk,
            Ok(None) => break,
            Err(error) => {
                builder.abort();
                return Err(net::offline(error));
            }
        };
        if let Err(error) = builder.push(&chunk) {
            builder.abort();
            return Err(galaxy_error(error));
        }
        done += chunk.len() as u64;
        if last.elapsed() >= Duration::from_millis(250) {
            last = Instant::now();
            let _ = app.emit("galaxien-fortschritt", GalaxyProgress { done, total });
        }
    }
    // Den alten Katalog loslassen, bevor die neue Datei ihn ersetzt.
    *state.galaxies.catalog.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    builder.finish().map_err(galaxy_error)?;
    Ok(())
}

/// Galaxien im Bildfeld eines Fotos, nächste zur Bildmitte zuerst.
#[tauri::command(async)]
pub fn image_galaxies(state: State<'_, AppState>, image_id: i64) -> Result<Vec<Galaxy>> {
    let wcs = state
        .library
        .image_wcs(image_id)?
        .ok_or_else(|| AppError::message("Das Bild hat keine Himmelskoordinaten"))?;
    let open =
        catalog(&state).ok_or_else(|| AppError::message("Der Galaxienkatalog ist noch nicht geladen"))?;
    let (ra, dec) = wcs.center();
    let (width, height) = wcs.field_deg();
    let radius = (0.5 * width.hypot(height) * 1.02).clamp(0.01, 20.0);
    let found = open.cone(ra, dec, radius).map_err(galaxy_error)?;
    Ok(found.into_iter().filter(|galaxy| wcs.contains(galaxy.ra, galaxy.dec)).collect())
}

fn galaxy_error(error: astro_galaxies::GalaxyError) -> AppError {
    AppError::message(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_comes_from_the_file_name() {
        // So antwortet der Server am 19.12.2026.
        let header = Some("attachment; filename=NEDLVS_20261216.fits");
        assert_eq!(source_version(header, URL).as_deref(), Some("2026-12-16"));
        let quoted = Some("attachment; filename=\"nedlvs_20260424.fits\"");
        assert_eq!(source_version(quoted, URL).as_deref(), Some("2026-04-24"));
        let redirected = "https://ned.ipac.caltech.edu/data/NEDLVS_20270105.fits?download=1";
        assert_eq!(source_version(None, redirected).as_deref(), Some("2027-01-05"));
        assert_eq!(source_version(Some("inline"), redirected).as_deref(), Some("2027-01-05"));
        assert_eq!(source_version(header, redirected).as_deref(), Some("2026-12-16"));
    }

    #[test]
    fn unclear_names_give_no_version() {
        for name in [
            "attachment; filename=NEDLVS_Current.fits",
            "attachment; filename=NEDLVS_2026.fits",
            "attachment; filename=NEDLVS_20261316.fits",
            "attachment; filename=NEDLVS_20261200.fits",
            "attachment; filename=NEDLVS_202612161.fits",
            "attachment; filename=catalog_20261216.fits",
            "",
        ] {
            assert_eq!(source_version(Some(name), URL), None, "{name}");
        }
        assert_eq!(source_version(None, URL), None);
    }
}
