//! Observatorium: Himmelsdaten und Fotohimmel über `himmel://`, Fotos mit Himmelskoordinaten, Suche, Sternbildlinien.
//!
//! - `http://himmel.localhost/daten/<datei>`: Milchstraße (NASA) und Sternkatalog (Gaia DR4, Hipparcos) aus dem
//!   Katalogordner. Gebaut werden sie von `werkzeuge/himmel-bauen.py`, sonst lädt die App sie als fertiges Paket.
//! - `http://himmel.localhost/dss/<HiPS-Pfad>`: DSS2-Kacheln aus dem eigenen Speicher (`himmel.db`), fehlende lädt die
//!   App nach. Dauerhaft gespeichert wird nur, was vom Hauptserver in Straßburg kommt: Dort ist das HiPS
//!   `clonableOnce`. Der Spiegel der ESA ist `unclonable` und hilft nur beim Anzeigen, wenn Straßburg nicht antwortet.
//!
//! Die WebView bekommt alles mit `no-store`, damit es nur einen Speicher gibt.

use crate::error::AppError;
use crate::net;
use crate::previews::{SKY_SIZES, answer, failure};
use crate::state::AppState;
use astro_hips::{HipsError, HipsPath, TileFormat, TileStore};
use astro_index::Library;
use astro_index::model::ProjectKind;
use astro_sky::{CONSTELLATION_LINES_CREDIT, ConstellationFigure, SearchHit, Wcs};
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::http::{Request, StatusCode};
use tauri::{AppHandle, Emitter, Manager, Runtime, State, UriSchemeContext, UriSchemeResponder};
use tokio::sync::Semaphore;

/// Eine der beiden Dateien, die der Himmel immer braucht.
struct DataFile {
    name: &'static str,
    mime: &'static str,
    size: u64,
    sha256: &'static str,
}

/// Fertiges Paket im Release des Projekts. Die Prüfsumme gilt nur beim Laden: Selbst gebaute Dateien können sich in
/// Kleinigkeiten unterscheiden (Fassung des JPEG-Kodierers) und sind trotzdem gültig.
const DATA_BASE: &str = "https://github.com/StarVisz/StargazingVisualizer/releases/download/himmel-1";
static DATA_FILES: [DataFile; 2] = [
    DataFile {
        name: "milchstrasse-8k.jpg",
        mime: "image/jpeg",
        size: 11_738_297,
        sha256: "0043e59b836ba3cb7865bafa221150e6db42000d117d1c19ad8471b17c9220e8",
    },
    DataFile {
        name: "sterne.bin",
        mime: "application/octet-stream",
        size: 23_380_924,
        sha256: "916344c2d1e27eae3f59a36946605b87d9f2e2f9e866d8f2579fab700327a975",
    },
];

struct Source {
    base: &'static str,
    /// Pausen gelten je Server.
    host: &'static str,
    /// Nur Kopien vom Hauptserver dürfen bleiben (`hips_status` in `properties`).
    may_store: bool,
}

const DSS: &str = "dss";
static DSS_SOURCES: [Source; 2] = [
    Source { base: "https://alasky.cds.unistra.fr/DSS/DSSColor", host: "alasky.cds.unistra.fr", may_store: true },
    Source { base: "https://skies.esac.esa.int/DSSColor", host: "skies.esac.esa.int", may_store: false },
];

/// Frühere Himmelsquelle ohne freie Lizenz. Was davon noch im Speicher liegt, löscht die App beim Start.
const RETIRED_SURVEY: &str = "mellinger";

const GIB: u64 = 1024 * 1024 * 1024;
/// Erlaubte Obergrenzen für besuchte DSS2-Gegenden, aufsteigend.
const STORE_LIMIT_CHOICES: [u64; 4] = [GIB, 2 * GIB, 5 * GIB, 10 * GIB];
/// Voreingestellte Obergrenze für besuchte DSS2-Gegenden, rund 50.000 Kacheln.
const DEFAULT_STORE_LIMIT: u64 = 2 * GIB;
const STORE_LIMIT_SETTING: &str = "himmel-speicher";
const STORE_UNAVAILABLE: &str = "Der Himmelsspeicher lässt sich gerade nicht öffnen.";
/// Gleichzeitige Anfragen an die Server
const PARALLEL_REQUESTS: usize = 8;
/// Antwortet ein Server nicht, wird er so lange übersprungen.
const PAUSE: Duration = Duration::from_secs(30);

pub struct SkyTiles {
    store: Option<Arc<TileStore>>,
    client: Option<reqwest::Client>,
    permits: Semaphore,
    paused: Mutex<HashMap<&'static str, Instant>>,
    /// Hält die Einstellung im Index und `store.limit()` bei gleichzeitigen Änderungen im Takt.
    limit_lock: Mutex<()>,
    /// Zuletzt antwortete kein Server. Erst eine Antwort setzt das zurück, die Pausen bestimmen nur den nächsten Versuch.
    unreachable: AtomicBool,
    /// Prüfläufe mit `STARGAZING_OFFLINE`: nie ins Netz.
    never_online: bool,
    downloading: AtomicBool,
}

/// Eine Kachel aus dem Netz und ob sie bleiben darf.
struct Fetched {
    bytes: Vec<u8>,
    may_store: bool,
}

impl SkyTiles {
    pub fn open(data: &Path, limit_bytes: u64) -> SkyTiles {
        let limit = validate_store_limit(limit_bytes).unwrap_or(DEFAULT_STORE_LIMIT);
        let path = data.join("himmel.db");
        let store = match TileStore::open(&path, limit) {
            Ok(store) => Some(store),
            // Nur ein Zwischenspeicher: Stammt er aus einer anderen Fassung, wird er neu angelegt.
            Err(HipsError::Version(_)) => {
                for suffix in ["", "-wal", "-shm"] {
                    let mut name = path.clone().into_os_string();
                    name.push(suffix);
                    let _ = std::fs::remove_file(name);
                }
                TileStore::open(&path, limit)
                    .inspect_err(|error| eprintln!("Kachelspeicher nicht nutzbar, Himmel nur online: {error}"))
                    .ok()
            }
            Err(error) => {
                eprintln!("Kachelspeicher nicht nutzbar, Himmel nur online: {error}");
                None
            }
        };
        let store = store.map(Arc::new);
        if let Some(store) = store.clone() {
            std::thread::spawn(move || remove_retired(&store));
        }
        SkyTiles {
            store,
            client: net::quick_client().inspect_err(|error| eprintln!("{error}")).ok(),
            permits: Semaphore::new(PARALLEL_REQUESTS),
            paused: Mutex::default(),
            limit_lock: Mutex::default(),
            unreachable: AtomicBool::new(false),
            never_online: net::is_offline_env(),
            downloading: AtomicBool::new(false),
        }
    }

    fn require_store(&self) -> Result<&TileStore, AppError> {
        self.store.as_deref().ok_or_else(|| AppError::message(STORE_UNAVAILABLE))
    }

    async fn tile(&self, path: HipsPath) -> Option<Vec<u8>> {
        if let Some(bytes) = self.stored(path).await {
            return Some(bytes);
        }
        let fetched = self.fetch(path).await?;
        if fetched.may_store {
            self.keep(path, fetched.bytes.clone());
        }
        Some(fetched.bytes)
    }

    /// Liest aus dem Speicher, außerhalb der Async-Threads: Eine laufende Verdrängung kann die Sperre halten.
    async fn stored(&self, path: HipsPath) -> Option<Vec<u8>> {
        let store = self.store.clone()?;
        match tauri::async_runtime::spawn_blocking(move || store.get(DSS, &path)).await {
            Ok(Ok(found)) => found,
            Ok(Err(error)) => {
                eprintln!("Kachelspeicher nicht lesbar: {error}");
                None
            }
            Err(error) => {
                eprintln!("Kachelspeicher nicht lesbar: {error}");
                None
            }
        }
    }

    /// Lädt aus dem Netz, `None` ohne Verbindung oder wenn es die Kachel nicht gibt. Speichert nichts.
    async fn fetch(&self, path: HipsPath) -> Option<Fetched> {
        let client = self.client.as_ref().filter(|_| !self.never_online)?;
        let _permit = self.permits.acquire().await.ok()?;
        for source in &DSS_SOURCES {
            if self.is_paused(source.host) {
                continue;
            }
            let url = format!("{}/{}", source.base, path.to_path());
            let problem = match client.get(&url).send().await {
                Ok(response) if response.status() == reqwest::StatusCode::NOT_FOUND => {
                    self.unreachable.store(false, Ordering::Release);
                    return None;
                }
                Ok(response) if response.status().is_success() => match response.bytes().await {
                    Ok(bytes) if looks_valid(&path, &bytes) => {
                        self.unreachable.store(false, Ordering::Release);
                        return Some(Fetched { bytes: bytes.to_vec(), may_store: source.may_store });
                    }
                    Ok(_) => "unerwarteter Inhalt".to_owned(),
                    Err(error) => error.to_string(),
                },
                Ok(response) => format!("Fehler {}", response.status().as_u16()),
                Err(error) => net::offline(error).to_string(),
            };
            eprintln!("Himmelskachel {url}: {problem}. {} wird {} s übersprungen.", source.host, PAUSE.as_secs());
            self.pause(source.host);
        }
        if DSS_SOURCES.iter().all(|source| self.is_paused(source.host)) {
            self.unreachable.store(true, Ordering::Release);
        }
        None
    }

    fn keep(&self, path: HipsPath, bytes: Vec<u8>) {
        let Some(store) = self.store.clone() else { return };
        tauri::async_runtime::spawn_blocking(move || {
            if let Err(error) = store.put(DSS, &path, &bytes, false) {
                eprintln!("Himmelskachel nicht gespeichert: {error}");
            }
        });
    }

    fn is_paused(&self, host: &'static str) -> bool {
        let paused = self.paused.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        paused.get(host).is_some_and(|until| Instant::now() < *until)
    }

    fn pause(&self, host: &'static str) {
        let mut paused = self.paused.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        paused.insert(host, Instant::now() + PAUSE);
    }

    /// Kein Server erreichbar: Neue Gegenden bleiben leer.
    fn offline(&self) -> bool {
        self.never_online || self.client.is_none() || self.unreachable.load(Ordering::Acquire)
    }
}

/// Läuft neben dem Start her. Misslingt es, versucht es der nächste Start erneut.
fn remove_retired(store: &TileStore) {
    if let Err(error) = store.remove_survey(RETIRED_SURVEY).and_then(|_| store.compact()) {
        eprintln!("Alte Himmelskacheln nicht entfernt: {error}");
    }
}

fn looks_valid(path: &HipsPath, bytes: &[u8]) -> bool {
    match path {
        HipsPath::Properties => std::str::from_utf8(bytes).is_ok_and(|text| text.contains("hips_")),
        HipsPath::Moc => bytes.starts_with(b"SIMPLE  ="),
        HipsPath::Allsky { format, .. } | HipsPath::Tile { format, .. } => match format {
            TileFormat::Jpeg => bytes.starts_with(&[0xFF, 0xD8, 0xFF]),
            TileFormat::Png => bytes.starts_with(b"\x89PNG"),
        },
    }
}

fn parse(path: &str) -> Option<HipsPath> {
    HipsPath::parse(path.strip_prefix('/')?.strip_prefix(DSS)?.strip_prefix('/')?)
}

/// Grobe Prüfung, damit eine abgebrochene oder fremde Datei nicht als vorhanden zählt.
fn usable(folder: &Path, file: &DataFile) -> bool {
    let start = std::fs::File::open(folder.join(file.name)).and_then(|mut open| {
        let mut start = [0u8; 8];
        std::io::Read::read_exact(&mut open, &mut start)?;
        Ok(start)
    });
    start.is_ok_and(|start| if file.mime == "image/jpeg" { start.starts_with(&[0xFF, 0xD8, 0xFF]) } else { &start == b"STERNE01" })
}

fn missing_data(folder: &Path) -> Vec<&'static DataFile> {
    DATA_FILES.iter().filter(|file| !usable(folder, file)).collect()
}

/// Entspricht die Datei Byte für Byte dem Release? Liest sie ganz.
fn intact(folder: &Path, file: &DataFile) -> bool {
    std::fs::read(folder.join(file.name)).is_ok_and(|bytes| net::sha256(&bytes) == file.sha256)
}

fn damaged_data(folder: &Path) -> Vec<&'static DataFile> {
    DATA_FILES.iter().filter(|file| !intact(folder, file)).collect()
}

/// Kleinere Fassungen der Milchstraße für PCs, auf denen sich das große Bild nicht öffnen lässt.
const REDUCED_WIDTHS: [u32; 2] = [4096, 2048];

fn reduced_width(query: Option<&str>) -> Option<u32> {
    let width = query?.strip_prefix("breite=")?.parse().ok()?;
    REDUCED_WIDTHS.contains(&width).then_some(width)
}

/// Der JPG-Leser nimmt auch beschädigte Dateien an und liefert dann Streifen. Lieber gar kein Bild: Dann lädt die App neu.
fn reduced(folder: &Path, file: &DataFile, width: u32) -> Result<Vec<u8>, AppError> {
    if !intact(folder, file) {
        return Err(AppError::message(format!("{} ist beschädigt", file.name)));
    }
    Ok(astro_fits::encode_jpeg(&astro_fits::raster_preview(&folder.join(file.name), width)?, 92)?)
}

/// `http://himmel.localhost/dss/<HiPS-Pfad>`, `…/daten/<datei>[?breite=<Pixel>]` und `…/ziel/[<Teleskop>/]<RA>_<Dec>.jpg`
pub fn handle_sky<R: Runtime>(
    context: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let app = context.app_handle().clone();
    let path = request.uri().path().to_owned();
    let width = reduced_width(request.uri().query());
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let response = if let Some(rest) = path.strip_prefix("/ziel/") {
            match crate::cutouts::CutoutKey::parse(rest) {
                Some(key) => match state.cutouts.image(key).await {
                    Some(bytes) => answer(StatusCode::OK, "image/jpeg", "no-store", bytes),
                    None => failure(StatusCode::NOT_FOUND, "Zielbild nicht gespeichert und gerade nicht ladbar"),
                },
                None => {
                    eprintln!("Ungültige Zielbild-Adresse: {path}");
                    failure(StatusCode::BAD_REQUEST, "Ungültige Zielbild-Adresse")
                }
            }
        } else if let Some(name) = path.strip_prefix("/daten/") {
            match DATA_FILES.iter().find(|file| file.name == name) {
                Some(file) => {
                    let folder = state.catalog_folder();
                    let source = folder.join(file.name);
                    let missing = !source.is_file();
                    let read = tauri::async_runtime::spawn_blocking(move || match width {
                        Some(width) if file.mime == "image/jpeg" => reduced(&folder, file, width),
                        _ => std::fs::read(source).map_err(|error| AppError::message(error.to_string())),
                    });
                    match read.await {
                        Ok(Ok(bytes)) => answer(StatusCode::OK, file.mime, "no-store", bytes),
                        _ if missing => failure(StatusCode::NOT_FOUND, "Himmelsdaten noch nicht vorhanden"),
                        Ok(Err(error)) => failure(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
                        Err(error) => failure(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
                    }
                }
                None => failure(StatusCode::BAD_REQUEST, "Ungültige Himmelsadresse"),
            }
        } else {
            match parse(&path) {
                Some(hips) => match state.sky.tile(hips).await {
                    Some(bytes) => answer(StatusCode::OK, hips.mime(), "no-store", bytes),
                    None => failure(StatusCode::NOT_FOUND, "Kachel nicht gespeichert und gerade nicht ladbar"),
                },
                None => {
                    eprintln!("Unbekannte Himmelsadresse: {path}");
                    failure(StatusCode::BAD_REQUEST, "Ungültige Himmelsadresse")
                }
            }
        };
        responder.respond(response);
    });
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    done: u64,
    total: u64,
}

async fn download_data(app: &AppHandle, check: bool) -> Result<(), AppError> {
    let state = app.state::<AppState>();
    let folder = state.catalog_folder();
    std::fs::create_dir_all(&folder)
        .map_err(|error| AppError::message(format!("{} nicht anlegbar: {error}", folder.display())))?;
    let todo = if check {
        let folder = folder.clone();
        tauri::async_runtime::spawn_blocking(move || damaged_data(&folder))
            .await
            .map_err(|error| AppError::message(error.to_string()))?
    } else {
        missing_data(&folder)
    };
    let total: u64 = todo.iter().map(|file| file.size).sum();
    let client = net::client()?;
    let never = AtomicBool::new(false);
    let mut finished = 0u64;
    let mut last_report = Instant::now() - Duration::from_secs(1);
    for file in todo {
        let url = format!("{DATA_BASE}/{}", file.name);
        net::download_verified(&client, &url, &folder.join(file.name), file.sha256, &never, |done| {
            if last_report.elapsed() >= Duration::from_millis(200) {
                last_report = Instant::now();
                let _ = app.emit("himmel-fortschritt", Progress { done: finished + done, total });
            }
        })
        .await?;
        finished += file.size;
    }
    Ok(())
}

/// Maße einer Himmelsvorschau.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkyLevel {
    size: u32,
    width: u32,
    height: u32,
}

/// Ein Foto im Observatorium: das Hauptbild eines Projekts mit Himmelskoordinaten.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkyPhoto {
    project_id: i64,
    image_id: i64,
    /// Teil der Vorschau-Adresse, ändert sich mit der Datei.
    version: String,
    /// Zeilen von unten gezählt, in voller Bildgröße.
    wcs: Wcs,
    /// Maße der Himmelsvorschauen, kleinste zuerst.
    levels: Vec<SkyLevel>,
}

#[tauri::command(async)]
pub fn sky_photos(state: State<'_, AppState>) -> Result<Vec<SkyPhoto>, AppError> {
    let mut photos = Vec::new();
    for card in state.library.projects()? {
        if card.kind == ProjectKind::SolarSystem {
            continue;
        }
        let Some(main) = card.main_image else { continue };
        let Some(wcs) = state.library.image_wcs(main.id)? else { continue };
        let levels = SKY_SIZES
            .iter()
            .map(|&size| {
                let (width, height) = astro_fits::preview_size(wcs.width, wcs.height, size);
                SkyLevel { size, width, height }
            })
            .collect();
        photos.push(SkyPhoto {
            project_id: card.id,
            image_id: main.id,
            version: main.modified_ms.to_string(),
            wcs: wcs.bottom_up(),
            levels,
        });
    }
    Ok(photos)
}

/// Legt eine Himmelsvorschau an, falls sie fehlt. Danach lädt die Oberfläche sie ohne Wartezeit.
#[tauri::command(async)]
pub fn prepare_sky_image(state: State<'_, AppState>, image_id: i64, version: String, size: u32) -> Result<(), AppError> {
    if !SKY_SIZES.contains(&size) || version.is_empty() || !version.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(AppError::message("Ungültige Himmelsvorschau"));
    }
    state.previews.ensure_sky(&state.library, image_id, &version, size)
}

/// Liest die gespeicherte Speichergrenze aus dem Index. Fehlende, unlesbare oder ungültige Werte gelten als
/// Voreinstellung.
pub(crate) fn stored_limit(library: &Library) -> u64 {
    let stored = library
        .setting(STORE_LIMIT_SETTING)
        .inspect_err(|error| eprintln!("Grenze des Himmelsspeichers nicht lesbar: {error}"))
        .ok()
        .flatten();
    parse_store_limit(stored.as_deref())
}

fn parse_store_limit(stored: Option<&str>) -> u64 {
    let Some(text) = stored else {
        return DEFAULT_STORE_LIMIT;
    };
    if text.is_empty()
        || (text.len() > 1 && text.starts_with('0'))
        || !text.bytes().all(|byte| byte.is_ascii_digit())
    {
        return DEFAULT_STORE_LIMIT;
    }
    text.parse::<u64>()
        .ok()
        .filter(|limit| STORE_LIMIT_CHOICES.contains(limit))
        .unwrap_or(DEFAULT_STORE_LIMIT)
}

fn validate_store_limit(limit_bytes: u64) -> Result<u64, AppError> {
    if STORE_LIMIT_CHOICES.contains(&limit_bytes) {
        Ok(limit_bytes)
    } else {
        Err(AppError::message("Für den Himmelsspeicher sind nur 1, 2, 5 oder 10 GiB erlaubt."))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkyStore {
    /// Belegt von besuchten Gegenden, in Bytes.
    pub used_bytes: u64,
    pub tiles: u64,
    pub limit_bytes: u64,
    /// Erlaubte Obergrenzen, aufsteigend.
    pub choices: Vec<u64>,
    /// Zuletzt antwortete kein Server oder die App läuft ohne Netz.
    pub offline: bool,
}

fn store_snapshot(store: &TileStore, offline: bool) -> Result<SkyStore, AppError> {
    let (tiles, used_bytes) = store.unpinned_usage().map_err(|error| AppError::message(error.to_string()))?;
    Ok(SkyStore {
        used_bytes,
        tiles,
        limit_bytes: store.limit(),
        choices: STORE_LIMIT_CHOICES.to_vec(),
        offline,
    })
}

fn update_store_limit(
    store: &TileStore,
    limit_lock: &Mutex<()>,
    limit_bytes: u64,
    persist: impl FnOnce(u64) -> Result<(), AppError>,
) -> Result<(), AppError> {
    validate_store_limit(limit_bytes)?;
    let shrunk = {
        let _guard = limit_lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let previous = store.limit();
        persist(limit_bytes)?;
        store.set_limit(limit_bytes);
        limit_bytes < previous
    };
    if shrunk {
        store.evict().map_err(|error| AppError::message(error.to_string()))?;
        store.compact().map_err(|error| AppError::message(error.to_string()))?;
    }
    Ok(())
}

fn clear_store(store: &TileStore) -> Result<(), AppError> {
    store.remove_survey(DSS).map_err(|error| AppError::message(error.to_string()))?;
    store.compact().map_err(|error| AppError::message(error.to_string()))?;
    Ok(())
}

#[tauri::command(async)]
pub fn sky_store(state: State<'_, AppState>) -> Result<SkyStore, AppError> {
    let store = state.sky.require_store()?;
    store_snapshot(store, state.sky.offline())
}

#[tauri::command(async)]
pub fn sky_store_limit(state: State<'_, AppState>, limit_bytes: u64) -> Result<SkyStore, AppError> {
    validate_store_limit(limit_bytes)?;
    let store = state.sky.require_store()?;
    update_store_limit(store, &state.sky.limit_lock, limit_bytes, |value| {
        Ok(state.library.set_setting(STORE_LIMIT_SETTING, &value.to_string())?)
    })?;
    store_snapshot(store, state.sky.offline())
}

#[tauri::command(async)]
pub fn sky_store_clear(state: State<'_, AppState>) -> Result<SkyStore, AppError> {
    let store = state.sky.require_store()?;
    clear_store(store)?;
    store_snapshot(store, state.sky.offline())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkyStatus {
    /// Milchstraße und Sternkatalog liegen im Katalogordner.
    data_ready: bool,
    downloading: bool,
    /// Gespeicherte DSS2-Gegenden
    stored_bytes: u64,
    limit_bytes: u64,
    /// Kein Server erreichbar: Neue Gegenden zeigen nur Milchstraße und Sterne.
    offline: bool,
}

#[tauri::command(async)]
pub fn sky_status(state: State<'_, AppState>) -> Result<SkyStatus, AppError> {
    let sky = &state.sky;
    let (stored_bytes, limit_bytes) = match &sky.store {
        Some(store) => (
            store.unpinned_usage().map_err(|error| AppError::message(error.to_string()))?.1,
            store.limit(),
        ),
        None => (0, 0),
    };
    Ok(SkyStatus {
        data_ready: missing_data(&state.catalog_folder()).is_empty(),
        downloading: sky.downloading.load(Ordering::Acquire),
        stored_bytes,
        limit_bytes,
        offline: sky.offline(),
    })
}

/// Lädt Milchstraße und Sternkatalog im Hintergrund, falls sie fehlen. Meldet `himmel-fortschritt`, am Ende
/// `himmel-fertig` oder `himmel-fehler` (deutscher Satz). Mit `check` rechnet sie vorhandene Dateien nach und lädt
/// beschädigte neu. `false`: Die App geht nie ins Netz und lädt nichts.
#[tauri::command]
pub fn download_sky_data(app: AppHandle, check: bool) -> bool {
    let state = app.state::<AppState>();
    let sky = &state.sky;
    if sky.never_online {
        return false;
    }
    if sky.downloading.swap(true, Ordering::AcqRel) {
        return true;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let result = download_data(&app, check).await;
        app.state::<AppState>().sky.downloading.store(false, Ordering::Release);
        let _ = match result {
            Ok(()) => app.emit("himmel-fertig", ()),
            Err(error) => app.emit("himmel-fehler", error.to_string()),
        };
    });
    true
}

/// Objekte, Sterne und Sternbilder zu einer Eingabe. Ohne Objektkatalog nur Sternbilder.
#[tauri::command(async)]
pub fn sky_search(state: State<'_, AppState>, query: String, limit: usize) -> Vec<SearchHit> {
    let limit = limit.min(50);
    match state.catalog() {
        Some(catalog) => catalog.search(&query, limit),
        None => astro_sky::search_constellations(&query, limit),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Figures {
    figures: &'static [ConstellationFigure],
    /// Quellenangabe, die die Lizenz der Liniendaten verlangt.
    credit: &'static str,
}

#[tauri::command]
pub fn constellation_figures() -> Figures {
    Figures { figures: astro_sky::constellation_figures(), credit: CONSTELLATION_LINES_CREDIT }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_two_reduced_widths_are_served() {
        assert_eq!(reduced_width(Some("breite=4096")), Some(4096));
        for query in [None, Some(""), Some("breite=8192"), Some("breite=0"), Some("breite=99999"), Some("breite=x")] {
            assert_eq!(reduced_width(query), None, "{query:?}");
        }
    }

    #[test]
    fn only_known_sky_addresses_are_accepted() {
        assert_eq!(
            parse("/dss/Norder5/Dir0/Npix123.jpg"),
            Some(HipsPath::Tile { order: 5, npix: 123, format: TileFormat::Jpeg })
        );
        for path in ["/dss", "/dss/", "/mellinger/properties", "dss/properties", "/dss/../properties", "/dssx/properties", ""] {
            assert!(parse(path).is_none(), "{path}");
        }
    }

    #[test]
    fn only_the_main_server_may_be_copied() {
        // Straßburg meldet `clonableOnce`, der Spiegel der ESA `unclonable` (properties vom 2026-12-12).
        for source in &DSS_SOURCES {
            assert_eq!(source.may_store, source.base.starts_with("https://alasky.cds.unistra.fr/"), "{}", source.base);
        }
    }

    #[test]
    fn half_or_foreign_data_files_count_as_missing() {
        let folder = std::env::temp_dir().join("stargazing-gibt-es-nicht");
        assert_eq!(missing_data(&folder).len(), DATA_FILES.len());
        for file in &DATA_FILES {
            assert!(file.size > 1_000_000 && file.sha256.len() == 64, "{}", file.name);
        }
    }

    #[test]
    fn broken_downloads_are_not_kept() {
        let tile = HipsPath::Tile { order: 3, npix: 1, format: TileFormat::Jpeg };
        assert!(looks_valid(&tile, &[0xFF, 0xD8, 0xFF, 0xE0]));
        assert!(!looks_valid(&tile, b"<html>Service unavailable</html>"));
        assert!(looks_valid(&HipsPath::Properties, b"creator_did = ivo://CDS/P/DSS2/color\nhips_order = 9\n"));
        assert!(!looks_valid(&HipsPath::Properties, b"<html></html>"));
        assert!(looks_valid(&HipsPath::Moc, b"SIMPLE  =                    T"));
        assert!(!looks_valid(&HipsPath::Moc, b"<html></html>"));
    }

    #[test]
    fn store_limit_accepts_only_configured_choices() {
        assert_eq!(STORE_LIMIT_CHOICES, [GIB, 2 * GIB, 5 * GIB, 10 * GIB]);
        for allowed in STORE_LIMIT_CHOICES {
            assert_eq!(validate_store_limit(allowed).expect("erlaubte Grenze"), allowed);
        }
        for forbidden in [0, 1, 1_000_000_000, GIB - 1, GIB + 1, 3 * GIB, 4 * GIB, 20 * GIB, u64::MAX] {
            assert!(validate_store_limit(forbidden).is_err(), "verbotene Grenze akzeptiert: {forbidden}");
        }
    }

    #[test]
    fn stored_limit_falls_back_to_default_for_missing_or_invalid_values() {
        for allowed in STORE_LIMIT_CHOICES {
            let text = allowed.to_string();
            assert_eq!(parse_store_limit(Some(&text)), allowed);
        }
        assert_eq!(parse_store_limit(None), DEFAULT_STORE_LIMIT);
        for invalid in [
            "",
            " ",
            "2 GB",
            "abc",
            "0",
            "-1",
            "+1073741824",
            "01073741824",
            " 1073741824",
            "1073741824 ",
            "1000000000",
            "3221225472",
            "99999999999999999999999999",
        ] {
            assert_eq!(parse_store_limit(Some(invalid)), DEFAULT_STORE_LIMIT, "Wert: {invalid:?}");
        }
    }

    #[test]
    fn store_snapshot_limit_and_clear_work_on_in_memory_store() {
        let store = TileStore::in_memory(DEFAULT_STORE_LIMIT).expect("Speicher im RAM");
        let lock = Mutex::default();
        let tile_a = HipsPath::Tile { order: 2, npix: 0, format: TileFormat::Jpeg };
        let tile_b = HipsPath::Tile { order: 2, npix: 1, format: TileFormat::Jpeg };

        // Geschützte Einträge zählen nicht gegen die Obergrenze und überleben das Leeren von DSS.
        store.put_at(RETIRED_SURVEY, &HipsPath::Properties, &[1u8; 500], true, 1).expect("geschützt");
        store.put_at(DSS, &tile_a, &[2u8; 200], false, 2).expect("dss a");
        store.put_at(DSS, &tile_b, &[3u8; 300], false, 3).expect("dss b");

        let before = store_snapshot(&store, false).expect("snapshot");
        assert_eq!(
            before,
            SkyStore {
                used_bytes: 500,
                tiles: 2,
                limit_bytes: 2 * GIB,
                choices: vec![GIB, 2 * GIB, 5 * GIB, 10 * GIB],
                offline: false,
            }
        );

        let mut persisted = Vec::new();
        assert!(update_store_limit(&store, &lock, 3 * GIB, |value| {
            persisted.push(value);
            Ok(())
        })
        .is_err());
        assert!(persisted.is_empty());
        assert_eq!(store.limit(), 2 * GIB);

        // Verkleinern ruft `evict` und `compact` (im RAM `Ok(false)`, kein Fehler).
        update_store_limit(&store, &lock, GIB, |value| {
            persisted.push(value);
            Ok(())
        })
        .expect("verkleinern");
        assert_eq!(persisted, vec![GIB]);
        assert_eq!(store.limit(), GIB);

        update_store_limit(&store, &lock, 5 * GIB, |value| {
            persisted.push(value);
            Ok(())
        })
        .expect("vergrößern");
        assert_eq!(persisted, vec![GIB, 5 * GIB]);
        assert_eq!(store.limit(), 5 * GIB);

        clear_store(&store).expect("leeren");
        let after = store_snapshot(&store, true).expect("snapshot nach leeren");
        assert_eq!(
            after,
            SkyStore {
                used_bytes: 0,
                tiles: 0,
                limit_bytes: 5 * GIB,
                choices: vec![GIB, 2 * GIB, 5 * GIB, 10 * GIB],
                offline: true,
            }
        );
        assert!(store.contains(RETIRED_SURVEY, &HipsPath::Properties).expect("andere Quelle bleibt"));
    }

    #[test]
    fn unavailable_store_returns_expected_message() {
        let sky = SkyTiles {
            store: None,
            client: None,
            permits: Semaphore::new(PARALLEL_REQUESTS),
            paused: Mutex::default(),
            limit_lock: Mutex::default(),
            unreachable: AtomicBool::new(false),
            never_online: true,
            downloading: AtomicBool::new(false),
        };
        let error = sky.require_store().err().expect("erwartet Fehler");
        assert_eq!(error.to_string(), "Der Himmelsspeicher lässt sich gerade nicht öffnen.");
    }
}
