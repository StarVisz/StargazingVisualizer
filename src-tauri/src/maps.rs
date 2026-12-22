//! Karten der Standorte. Jedes Paket liegt als eine Datei auf der Platte (OpenStreetMap, ODbL 1.0) und braucht danach kein
//! Netz. Welche es gibt, steht in `karten.json`.
//!
//! - `http://karte.localhost/<z>/<x>/<y>.mvt`: Kachel aus der genauesten Karte, die sie hat. Fehlt sie überall, kommt 404,
//!   dann vergrößert MapLibre die nächstgröbere Kachel (`sparse` in `src/lib/karte/stil.ts`). Nie eine Anfrage ins Netz: Wer sich eine Karte Kachel für Kachel
//!   von einem Server holt, verrät ihm, wo er wohnt.
//! - [`place_positions`] ist die einzige Stelle, an der die Oberfläche genaue Orte bekommt, und nur für diese Ansicht.

use crate::error::AppError;
use crate::net;
use crate::state::AppState;
use astro_index::model::PlacePosition;
use astro_map::{MapFile, MapInfo, TileKey, parse_tile_path};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};
use tauri::http::{Request, Response, StatusCode};
use tauri::{AppHandle, Emitter, Manager, Runtime, State, UriSchemeContext, UriSchemeResponder};

type Result<T> = std::result::Result<T, AppError>;

const RELEASES: &str = "https://github.com/StarVisz/StargazingVisualizer/releases/download";

/// Ein Kartenpaket zum Herunterladen, gebaut mit `werkzeuge/karte-bauen.ps1`.
#[derive(Deserialize)]
struct Package {
    /// Teil des Dateinamens, bleibt für immer gleich: Sonst fände die App schon geladene Karten nicht wieder.
    id: String,
    name: String,
    detail: String,
    /// `West,Süd,Ost,Nord` in Grad, so nimmt es auch `werkzeuge/karte-bauen.ps1`.
    bbox: String,
    /// Länder, für die das Paket gedacht ist, so geschrieben wie in `astro-places`. Die Rechtecke überlappen: München liegt
    /// auch in dem der Alpen.
    countries: Vec<String>,
    /// Kennung des GitHub-Release. Geänderte Dateien brauchen ein neues.
    release: String,
    /// Größe und Prüfsumme. Ohne sie lässt sich das Paket nicht laden, eine selbst gebaute Datei gilt trotzdem.
    bytes: Option<u64>,
    sha256: Option<String>,
}

static PACKAGES: LazyLock<Vec<Package>> = LazyLock::new(|| {
    // Fest eingebaut und durch einen Test geprüft.
    serde_json::from_str(include_str!("../karten.json")).unwrap_or_else(|error| {
        eprintln!("karten.json nicht lesbar: {error}");
        Vec::new()
    })
});

impl Package {
    fn file_name(&self) -> String {
        format!("karte-{}.pmtiles", self.id)
    }

    /// Im Katalogordner, neben den Himmelsdaten.
    fn path(&self, state: &AppState) -> PathBuf {
        state.catalog_folder().join(self.file_name())
    }

    fn bounds(&self) -> [f64; 4] {
        let mut parts = self.bbox.split(',').map(|part| part.trim().parse().unwrap_or(f64::NAN));
        [(); 4].map(|()| parts.next().unwrap_or(f64::NAN))
    }

    fn covers(&self, latitude: f64, longitude: f64) -> bool {
        let [west, south, east, north] = self.bounds();
        (west..=east).contains(&longitude) && (south..=north).contains(&latitude)
    }

    fn area(&self) -> f64 {
        let [west, south, east, north] = self.bounds();
        (east - west) * (north - south)
    }

    fn url(&self) -> String {
        format!("{RELEASES}/{}/{}", self.release, self.file_name())
    }
}

fn package(id: &str) -> Result<&'static Package> {
    PACKAGES
        .iter()
        .find(|package| package.id == id)
        .ok_or_else(|| AppError::message("Dieses Kartenpaket gibt es nicht"))
}

/// Öffnet die Seite von OpenStreetMap zu Urhebern und Lizenz. Der Hinweis an der Karte verweist darauf (ODbL, 4.3).
#[tauri::command]
pub fn open_map_source(app: AppHandle) -> Result<()> {
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_url("https://www.openstreetmap.org/copyright", None::<&str>)
        .map_err(|error| AppError::message(error.to_string()))
}

/// Das Paket für diese Stelle: das kleinste, das für ihr Land gedacht ist und sie enthält.
fn package_for(latitude: f64, longitude: f64) -> Option<&'static Package> {
    let country = astro_places::nearest(latitude, longitude)?.country;
    PACKAGES
        .iter()
        .filter(|package| package.countries.contains(&country) && package.covers(latitude, longitude))
        .min_by(|a, b| a.area().total_cmp(&b.area()))
}

/// Geöffnete Karten, die genaueste zuerst, dazu der Grund, wenn sich eine Datei nicht öffnen lässt.
struct Opened {
    maps: Vec<(&'static str, Arc<MapFile>)>,
    problems: Vec<(&'static str, String)>,
}

#[derive(Default)]
struct Downloads {
    current: Option<&'static Package>,
    waiting: VecDeque<&'static Package>,
}

#[derive(Default)]
pub struct MapState {
    downloads: Mutex<Downloads>,
    cancel: AtomicBool,
    /// `None`: seit der letzten Änderung noch nicht nachgesehen.
    opened: RwLock<Option<Arc<Opened>>>,
}

impl MapState {
    fn downloads(&self) -> MutexGuard<'_, Downloads> {
        self.downloads.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn forget(&self) {
        *self.opened.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MapStatus {
    /// Alle vorhandenen Karten zusammen. `None`: Es liegt keine auf der Platte.
    info: Option<MapInfo>,
    packages: Vec<PackageStatus>,
}

#[derive(Serialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase")]
enum PackageState {
    Missing,
    Waiting,
    Loading,
    Ready,
    /// Die Datei ist da, lässt sich aber nicht lesen.
    Broken,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PackageStatus {
    id: &'static str,
    name: &'static str,
    detail: &'static str,
    state: PackageState,
    /// Größe auf der Platte oder des Downloads. `None`: Zum Herunterladen gibt es das Paket noch nicht.
    bytes: Option<u64>,
    /// Stand der Daten, wenn die Karte da ist.
    data_date: Option<String>,
    problem: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct MapProgress {
    id: &'static str,
    done: u64,
    total: u64,
}

/// Alle Karten auf der Platte, beim ersten Zugriff geöffnet.
fn open(state: &AppState) -> Arc<Opened> {
    if let Some(opened) = &*state.maps.opened.read().unwrap_or_else(|poisoned| poisoned.into_inner()) {
        return Arc::clone(opened);
    }
    // Die Sperre bleibt, bis fertig geöffnet ist: Sonst merkte sich ein langsamer Aufruf den Stand vor `forget`.
    let mut slot = state.maps.opened.write().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(opened) = &*slot {
        return Arc::clone(opened);
    }
    let mut opened = Opened { maps: Vec::new(), problems: Vec::new() };
    for package in PACKAGES.iter() {
        let path = package.path(state);
        if !path.is_file() {
            continue;
        }
        match MapFile::open(&path) {
            Ok(file) => opened.maps.push((&package.id, Arc::new(file))),
            Err(error) => opened.problems.push((&package.id, error.to_string())),
        }
    }
    opened.maps.sort_by_key(|(_, file)| std::cmp::Reverse(file.info().max_zoom));
    let opened = Arc::new(opened);
    *slot = Some(Arc::clone(&opened));
    opened
}

/// Was die Oberfläche als eine einzige Karte sieht.
fn combined<'a>(maps: impl Iterator<Item = &'a MapInfo>) -> Option<MapInfo> {
    maps.cloned().reduce(|all, one| MapInfo {
        min_zoom: all.min_zoom.min(one.min_zoom),
        max_zoom: all.max_zoom.max(one.max_zoom),
        bounds: [
            all.bounds[0].min(one.bounds[0]),
            all.bounds[1].min(one.bounds[1]),
            all.bounds[2].max(one.bounds[2]),
            all.bounds[3].max(one.bounds[3]),
        ],
        bytes: all.bytes + one.bytes,
        data_date: None,
    })
}

#[tauri::command(async)]
pub fn map_status(state: State<'_, AppState>) -> MapStatus {
    let opened = open(&state);
    let downloads = state.maps.downloads();
    let packages = PACKAGES
        .iter()
        .map(|package| {
            let file = opened.maps.iter().find(|(id, _)| *id == package.id).map(|(_, file)| file.info());
            let problem = opened.problems.iter().find(|(id, _)| *id == package.id).map(|(_, text)| text.clone());
            let state = if downloads.current.is_some_and(|current| current.id == package.id) {
                PackageState::Loading
            } else if downloads.waiting.iter().any(|waiting| waiting.id == package.id) {
                PackageState::Waiting
            } else if file.is_some() {
                PackageState::Ready
            } else if problem.is_some() {
                PackageState::Broken
            } else {
                PackageState::Missing
            };
            PackageStatus {
                id: &package.id,
                name: &package.name,
                detail: &package.detail,
                state,
                bytes: file.map(|info| info.bytes).or_else(|| package.sha256.as_ref().and(package.bytes)),
                data_date: file.and_then(|info| info.data_date.clone()),
                problem,
            }
        })
        .collect();
    MapStatus { info: combined(opened.maps.iter().map(|(_, file)| file.info())), packages }
}

/// Lädt ein Kartenpaket, mehrere nacheinander. Gesendet wird nichts über den Nutzer: Es sind für alle dieselben Dateien.
/// Meldet `karte-fortschritt`, nach jedem Paket `karte-fertig` oder `karte-fehler` (deutscher Satz).
#[tauri::command]
pub fn map_download(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<()> {
    let package = package(&id)?;
    let mut downloads = state.maps.downloads();
    let known = downloads.current.iter().chain(&downloads.waiting).any(|one| one.id == package.id);
    if known {
        return Ok(());
    }
    downloads.waiting.push_back(package);
    // Läuft schon ein Paket, holt derselbe Hintergrundlauf danach auch dieses.
    if downloads.current.is_none() {
        downloads.current = downloads.waiting.pop_front();
        state.maps.cancel.store(false, Ordering::Release);
        drop(downloads);
        tauri::async_runtime::spawn(work(app));
    }
    Ok(())
}

/// Räumt beim Start angefangene Downloads weg, die ein Absturz oder das Schließen der App übrig ließ (bis 1,8 GB).
/// Jüngere bleiben: An ihnen könnte eine zweite Fassung der App gerade schreiben.
pub fn remove_leftovers(folder: &Path) {
    const OLD: Duration = Duration::from_secs(24 * 3600);
    for package in PACKAGES.iter() {
        let partial = folder.join(package.file_name()).with_extension("teil");
        let old = std::fs::metadata(&partial)
            .and_then(|meta| meta.modified())
            .is_ok_and(|changed| changed.elapsed().is_ok_and(|age| age > OLD));
        if old && let Err(error) = std::fs::remove_file(&partial) {
            eprintln!("{} nicht löschbar: {error}", partial.display());
        }
    }
}

async fn work(app: AppHandle) {
    let state = app.state::<AppState>();
    loop {
        let Some(package) = state.maps.downloads().current else { return };
        let result = download(&app, &state, package).await;
        let cancelled = {
            let mut downloads = state.maps.downloads();
            downloads.current = downloads.waiting.pop_front();
            state.maps.cancel.swap(false, Ordering::AcqRel)
        };
        state.maps.forget();
        let _ = match result {
            // Wer selbst abbricht, braucht keine Fehlermeldung.
            Err(error) if !cancelled => app.emit("karte-fehler", format!("{}: {error}", package.name)),
            _ => app.emit("karte-fertig", &package.id),
        };
    }
}

/// Bricht das laufende Paket ab oder nimmt ein wartendes aus der Reihe.
#[tauri::command]
pub fn map_cancel(state: State<'_, AppState>, id: String) {
    let mut downloads = state.maps.downloads();
    downloads.waiting.retain(|package| package.id != id);
    if downloads.current.is_some_and(|package| package.id == id) {
        state.maps.cancel.store(true, Ordering::Release);
    }
}

/// Löscht ein geladenes Kartenpaket von der Platte. Standorte bleiben.
#[tauri::command(async)]
pub fn map_remove(state: State<'_, AppState>, id: String) -> Result<()> {
    let package = package(&id)?;
    if state.maps.downloads().current.is_some_and(|current| current.id == package.id) {
        return Err(AppError::message("Diese Karte wird gerade geladen"));
    }
    let path = package.path(&state);
    let removed = std::fs::remove_file(&path);
    state.maps.forget();
    match removed {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(AppError::message(format!("{} nicht löschbar: {error}", path.display())))
        }
        _ => Ok(()),
    }
}

async fn download(app: &AppHandle, state: &AppState, package: &'static Package) -> Result<()> {
    let (Some(total), Some(sha256)) = (package.bytes, &package.sha256) else {
        return Err(AppError::message("Zum Herunterladen gibt es diese Karte noch nicht"));
    };
    let folder = state.catalog_folder();
    std::fs::create_dir_all(&folder)
        .map_err(|error| AppError::message(format!("{} nicht anlegbar: {error}", folder.display())))?;
    let client = net::client()?;
    let mut last = Instant::now() - Duration::from_secs(1);
    net::download_verified(&client, &package.url(), &package.path(state), sha256, &state.maps.cancel, |done| {
        if last.elapsed() >= Duration::from_millis(250) {
            last = Instant::now();
            let _ = app.emit("karte-fortschritt", MapProgress { id: &package.id, done, total });
        }
    })
    .await
}

/// Kachel aus der genauesten Karte, die sie hat. Eine beschädigte Datei verdeckt die anderen nicht.
fn tile(opened: &Opened, key: TileKey) -> Option<Vec<u8>> {
    opened.maps.iter().find_map(|(id, file)| {
        file.tile(key).unwrap_or_else(|error| {
            // Ohne die Kachelnummer: Sie verriete, wohin der Nutzer gerade schaut.
            eprintln!("Kachel der Karte „{id}“ nicht lesbar: {error}");
            None
        })
    })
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
            Some(key) => match tile(&open(&state), key) {
                Some(bytes) => (StatusCode::OK, bytes),
                None => (StatusCode::NOT_FOUND, Vec::new()),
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

#[derive(Serialize)]
pub struct PlaceOnMap {
    #[serde(flatten)]
    position: PlacePosition,
    /// Kartenpaket, das diese Gegend am genauesten zeigt
    package: Option<&'static str>,
}

/// Genaue Orte der Standorte. **Nur für die Kartenansicht.** Nichts davon darf in Exporte, Protokolle oder ins Netz.
#[tauri::command(async)]
pub fn place_positions(state: State<'_, AppState>) -> Result<Vec<PlaceOnMap>> {
    let on_map = |position: PlacePosition| PlaceOnMap {
        package: package_for(position.latitude, position.longitude).map(|package| package.id.as_str()),
        position,
    };
    Ok(state.library.place_positions()?.into_iter().map(on_map).collect())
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

/// Ein Ort aus der eingebauten Liste, ohne Koordinaten: Die braucht die Oberfläche nicht.
#[derive(Serialize)]
pub struct TownHit {
    id: usize,
    name: String,
    country: String,
    region: String,
}

/// Orte zu einer Eingabe, ohne Netz (`astro-places`).
#[tauri::command(async)]
pub fn search_towns(query: String) -> Vec<TownHit> {
    let short = |town: astro_places::Town| TownHit { id: town.id, name: town.name, country: town.country, region: town.region };
    astro_places::search(&query, 8).into_iter().map(short).collect()
}

/// Setzt einen eigenen Standort in die Mitte eines Orts und gibt seine Kennung zurück. Er heißt zunächst wie der Ort.
#[tauri::command(async)]
pub fn add_town(state: State<'_, AppState>, town: usize) -> Result<i64> {
    let town = astro_places::town(town).ok_or_else(|| AppError::message("Diesen Ort gibt es in der Liste nicht"))?;
    Ok(state.library.add_place(town.latitude, town.longitude, Some(&town.name))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_package_is_complete_and_fits_into_a_release() {
        assert!(!PACKAGES.is_empty());
        for package in PACKAGES.iter() {
            let id = &package.id;
            assert_eq!(PACKAGES.iter().filter(|other| other.id == *id).count(), 1, "{id} doppelt");
            assert!(id.bytes().all(|byte| byte.is_ascii_lowercase()), "{id}");
            assert!(package.bytes.is_some_and(|bytes| bytes < 2 << 30), "{id}: GitHub nimmt nur Dateien unter 2 GiB");
            assert!(package.sha256.as_ref().is_some_and(|sum| sum.len() == 64), "{id}: Prüfsumme");
            let [west, south, east, north] = package.bounds();
            assert!(west < east && south < north, "{id}: {:?}", package.bounds());
        }
        // Diese Karte liegt schon bei Nutzern, ihr Name darf sich nicht ändern.
        let first = package("deutschland").expect("Deutschland");
        assert_eq!(first.file_name(), "karte-deutschland.pmtiles");
        assert!(first.url().ends_with("/karte-1/karte-deutschland.pmtiles"));
        assert!(package("../index").is_err());
    }

    #[test]
    fn every_place_gets_the_map_of_its_country() {
        let id = |latitude, longitude| package_for(latitude, longitude).map(|package| package.id.as_str());
        for (latitude, longitude, wanted) in [
            (48.14, 11.58, "deutschland"),
            (50.94, 6.96, "deutschland"),
            (50.09, 14.42, "osten"),
            (48.21, 16.37, "alpen"),
            (45.46, 9.19, "italien"),
            (50.85, 4.35, "benelux"),
            (48.57, 7.75, "frankreich"),
            (28.66, -17.92, "kanaren"),
            (40.42, -3.70, "iberien"),
            (41.33, 19.82, "suedosten"),
            (56.95, 24.11, "norden"),
            (-22.56, 17.08, "namibia"),
        ] {
            assert_eq!(id(latitude, longitude), Some(wanted), "{latitude} {longitude}");
        }
        // Alaska, Australien
        assert_eq!(id(61.2, -149.9), None);
        assert_eq!(id(-33.9, 151.2), None);
    }

    #[test]
    fn several_maps_look_like_one() {
        let info = |max_zoom, bounds| MapInfo { min_zoom: 0, max_zoom, bounds, bytes: 5, data_date: Some("2026".into()) };
        assert_eq!(combined([].iter()), None);
        let all = combined([info(7, [-180.0, -85.0, 180.0, 85.0]), info(13, [5.0, 47.0, 15.0, 55.0])].iter());
        assert_eq!(all, Some(MapInfo { data_date: None, bytes: 10, ..info(13, [-180.0, -85.0, 180.0, 85.0]) }));
    }
}
