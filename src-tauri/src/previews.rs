//! Vorschaubilder über das eigene Protokoll `vorschau://`.
//!
//! Vorschauen liegen dauerhaft auf der Platte, damit die Bibliothek auch ohne Laufwerk D: vollständig ist.

use crate::error::AppError;
use crate::state::AppState;
use astro_fits::{ChannelStats, FitsImage, PreviewOptions, PreviewStretch, autostretch, channel_stats, looks_linear};
use astro_index::{FileVersion, IndexError, IndexedFile, Library};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use tauri::http::{Request, Response, StatusCode, header};
use tauri::{Manager, Runtime, UriSchemeContext, UriSchemeResponder};

/// Erlaubte Kantenlängen. Feste Stufen halten den Zwischenspeicher klein.
const SIZES: [u32; 4] = [320, 720, 1600, 3200];
/// Einzelaufnahmen: klein für den Filmstreifen, groß für die Durchsicht (Farbbild halber Größe, nie vergrößert).
const LIGHT_SIZES: [u32; 2] = [160, 1920];
/// Himmelsvorschauen: klein für alle Fotos im Observatorium, voll für die ein bis drei nächsten. 8192 Pixel liegen
/// unter der Texturgrenze der Grafikkarte (16.384) und begrenzen den Grafikspeicher je Bild auf rund 270 MB.
pub const SKY_SIZES: [u32; 2] = [1024, 8192];
/// Breite der weichen Kante als Anteil der kürzeren Bildseite.
const SKY_FEATHER: f32 = 0.04;
/// Fassung der Himmelsvorschauen, steht im Dateinamen. Ändern sich Kante oder Format, erhöhen: Dann entstehen sie neu.
const SKY_STYLE: u32 = 1;
/// So viele Vorschauen entstehen gleichzeitig. Jede liest bis zu 2 GB.
const PARALLEL: usize = 3;

pub struct PreviewCache {
    folder: PathBuf,
    /// Verhindert, dass dasselbe Bild mehrfach gleichzeitig berechnet wird.
    in_progress: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    slots: (Mutex<usize>, Condvar),
}

impl PreviewCache {
    pub fn new(folder: PathBuf) -> PreviewCache {
        PreviewCache { folder, in_progress: Mutex::default(), slots: (Mutex::new(PARALLEL), Condvar::new()) }
    }

    fn load(&self, library: &Library, image_id: i64, version: &str, size: u32) -> Result<Vec<u8>, AppError> {
        let key = format!("{image_id}-{version}-{size}");
        let file = self.folder.join(format!("{key}.jpg"));
        if let Ok(bytes) = std::fs::read(&file) {
            return Ok(bytes);
        }
        let gate = Arc::clone(lock(&self.in_progress).entry(key.clone()).or_default());
        let guard = lock(&gate);
        let result = match std::fs::read(&file) {
            Ok(bytes) => Ok(bytes),
            Err(_) => self.create(library, image_id, version, size, &file),
        };
        drop(guard);
        lock(&self.in_progress).remove(&key);
        result
    }

    /// Bild für einen Export: gestreckt wie die Vorschauen (lineare Stacks mit Autostretch), längste Kante `size`,
    /// 0 = volle Auflösung. Wird nicht gespeichert.
    pub fn render_export(
        &self,
        library: &Library,
        image_id: i64,
        version: &str,
        size: u32,
    ) -> Result<Vec<u8>, AppError> {
        let _slot = self.wait_for_slot();
        let source = current_source(library, image_id, version)?.path;
        let rgb = if is_fits(&source) {
            let image = FitsImage::open(&source)?;
            let layout = image.layout();
            let full = layout.width.max(layout.height);
            let max_side = if size == 0 { full } else { size.min(full) };
            astro_fits::fits_preview(&image, PreviewOptions { max_side, stretch: PreviewStretch::IfLinear })?
        } else {
            let (width, height) = astro_fits::raster_size(&source)?;
            let full = width.max(height);
            astro_fits::raster_preview(&source, if size == 0 { full } else { size.min(full) })?
        };
        let bytes = astro_fits::encode_jpeg(&rgb, 95)?;
        current_source(library, image_id, version)?;
        Ok(bytes)
    }

    fn create(
        &self,
        library: &Library,
        image_id: i64,
        version: &str,
        size: u32,
        file: &Path,
    ) -> Result<Vec<u8>, AppError> {
        // Erst der Platz, dann die Prüfung: Beim Warten bleibt Zeit genug, die Datei zu überschreiben.
        let _slot = self.wait_for_slot();
        let IndexedFile { path: source, version: indexed } = current_source(library, image_id, version)?;
        let preview = if is_fits(&source) {
            let image = FitsImage::open(&source)?;
            remember_stats(library, image_id, indexed, &image)?;
            let options = PreviewOptions { max_side: size, stretch: PreviewStretch::IfLinear };
            astro_fits::fits_preview(&image, options)?
        } else {
            astro_fits::raster_preview(&source, size)?
        };
        let bytes = astro_fits::encode_jpeg(&preview, 88)?;
        // Währenddessen überschrieben? Unter dieser Adresse bliebe das Bild für immer im Zwischenspeicher.
        current_source(library, image_id, version)?;
        save(&self.folder, file, &bytes);
        Ok(bytes)
    }

    /// Himmelsvorschau als PNG mit weichen Kanten, genau in der Größe `astro_fits::preview_size(wcs, size)`, damit die
    /// skalierten Himmelskoordinaten passen.
    pub fn load_sky(&self, library: &Library, image_id: i64, version: &str, size: u32) -> Result<Vec<u8>, AppError> {
        let key = format!("{image_id}-{version}-himmel{SKY_STYLE}-{size}");
        let file = self.folder.join(format!("{key}.png"));
        if let Ok(bytes) = std::fs::read(&file) {
            return Ok(bytes);
        }
        let gate = Arc::clone(lock(&self.in_progress).entry(key.clone()).or_default());
        let guard = lock(&gate);
        let result = match std::fs::read(&file) {
            Ok(bytes) => Ok(bytes),
            Err(_) => self.create_sky(library, image_id, version, size, &file),
        };
        drop(guard);
        lock(&self.in_progress).remove(&key);
        result
    }

    /// Legt die Himmelsvorschau an, falls sie fehlt, ohne eine vorhandene zu lesen.
    pub fn ensure_sky(&self, library: &Library, image_id: i64, version: &str, size: u32) -> Result<(), AppError> {
        if self.folder.join(format!("{image_id}-{version}-himmel{SKY_STYLE}-{size}.png")).is_file() {
            return Ok(());
        }
        self.load_sky(library, image_id, version, size).map(drop)
    }

    fn create_sky(
        &self,
        library: &Library,
        image_id: i64,
        version: &str,
        size: u32,
        file: &Path,
    ) -> Result<Vec<u8>, AppError> {
        let IndexedFile { path: source, version: indexed } = current_source(library, image_id, version)?;
        let wcs = library
            .image_wcs(image_id)?
            .ok_or_else(|| AppError::message("Das Bild hat keine Himmelskoordinaten"))?;
        let (width, height) = astro_fits::preview_size(wcs.width, wcs.height, size);
        // Die kleine Stufe entsteht aus der schon vorhandenen Bibliotheksvorschau, das spart das Lesen der FITS-Datei.
        // Nicht bei linearen Stacks: Deren Bibliotheksvorschau ist mit Werten aus der Verkleinerung gestreckt und sähe
        // neben der vollen Stufe anders hell aus.
        let library_preview = self.folder.join(format!("{image_id}-{version}-1600.jpg"));
        let stats = if is_fits(&source) { stored_stats(library, image_id)? } else { None };
        let finished = !is_fits(&source) || stats.as_deref().is_some_and(|stats| !looks_linear(stats));
        let rgb = if size <= 1600 && finished && library_preview.is_file() {
            astro_fits::raster_preview(&library_preview, size)?
        } else {
            let _slot = self.wait_for_slot();
            if is_fits(&source) {
                let image = FitsImage::open(&source)?;
                let stats = match stats {
                    Some(stats) => stats,
                    None => remember_stats(library, image_id, indexed, &image)?,
                };
                // Stretch aus der Stichprobe der vollen Auflösung: beide Stufen gleich hell.
                let stretch = if looks_linear(&stats) {
                    PreviewStretch::Fixed(autostretch(&stats, false))
                } else {
                    PreviewStretch::None
                };
                astro_fits::fits_preview(&image, PreviewOptions { max_side: size, stretch })?
            } else {
                astro_fits::raster_preview(&source, size)?
            }
        };
        let rgb = astro_fits::resize_exact(rgb, width, height)?;
        let feather = (width.min(height) as f32 * SKY_FEATHER).round() as u32;
        let bytes = astro_fits::encode_png_soft_edges(&rgb, feather)?;
        // Koordinaten und Pixel müssen aus derselben Fassung stammen.
        current_source(library, image_id, version)?;
        save(&self.folder, file, &bytes);
        remove_older_sky(&self.folder, image_id, version);
        Ok(bytes)
    }

    fn wait_for_slot(&self) -> Slot<'_> {
        let mut free = lock(&self.slots.0);
        while *free == 0 {
            free = self.slots.1.wait(free).unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        *free -= 1;
        Slot(self)
    }
}

/// Eine fehlende Zwischenkopie ist kein Grund, das Bild nicht anzuzeigen. Jeder Schreibvorgang hat seine eigene
/// Zwischendatei, so kommen sich zwei gleichzeitige nie in die Quere.
fn save(folder: &Path, file: &Path, bytes: &[u8]) {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let partial = file.with_extension(format!("teil{}", NEXT.fetch_add(1, Ordering::Relaxed)));
    let saved = std::fs::create_dir_all(folder)
        .and_then(|()| std::fs::write(&partial, bytes))
        .and_then(|()| std::fs::rename(&partial, file));
    if let Err(error) = saved {
        let _ = std::fs::remove_file(&partial);
        eprintln!("Vorschau nicht gespeichert: {error}");
    }
}

/// Löscht Himmelsvorschauen desselben Bildes aus älteren Fassungen der Datei oder der Darstellung. Die volle Stufe
/// eines Mosaiks hat über 100 MB.
fn remove_older_sky(folder: &Path, image_id: i64, version: &str) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let older = entry.file_name().to_str().is_some_and(|name| is_older_sky(name, image_id, version));
        if older && let Err(error) = std::fs::remove_file(entry.path()) {
            eprintln!("Alte Himmelsvorschau nicht gelöscht: {error}");
        }
    }
}

/// Himmelsvorschau dieses Bildes, aber aus einer anderen Fassung der Datei oder der Darstellung?
fn is_older_sky(name: &str, image_id: i64, version: &str) -> bool {
    let Some((other_version, rest)) =
        name.strip_prefix(&format!("{image_id}-")).and_then(|rest| rest.split_once('-'))
    else {
        return false;
    };
    let current = other_version == version && rest.starts_with(&format!("himmel{SKY_STYLE}-"));
    !current && rest.starts_with("himmel") && rest.ends_with(".png")
}

/// Datei des Bildes, wenn dort noch die Fassung aus der Adresse liegt. Eine andere bliebe unter dieser Adresse für immer
/// im Zwischenspeicher, hier und in der Oberfläche.
pub(crate) fn current_source(library: &Library, image_id: i64, version: &str) -> Result<IndexedFile, AppError> {
    let file = library.current_image(image_id)?;
    if version.parse() == Ok(file.version.modified_ms) {
        Ok(file)
    } else {
        Err(IndexError::Stale(file.path).into())
    }
}

/// 409, wenn die Datei seit dem Einlesen eine andere ist: Dann liest die Oberfläche neu ein, statt es zu wiederholen.
pub(crate) fn status_of(error: &AppError) -> StatusCode {
    match error {
        AppError::Index(IndexError::Stale(_)) => StatusCode::CONFLICT,
        _ => StatusCode::NOT_FOUND,
    }
}

struct Slot<'a>(&'a PreviewCache);

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        *lock(&self.0.slots.0) += 1;
        self.0.slots.1.notify_one();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Fassung der gemerkten Helligkeitswerte. Bis Fassung 1 stammten sie aus einer gemittelten Verkleinerung, die das
/// Rauschen glättet: Der Autostretch fiel dann deutlich stärker aus als in Siril.
const STATS_VERSION: u32 = 2;

#[derive(serde::Serialize, serde::Deserialize)]
struct StoredStats {
    version: u32,
    channels: Vec<ChannelStats>,
}

/// Gemerkte Helligkeitswerte, `None` wenn keine da sind oder sie aus einer älteren Fassung stammen.
pub(crate) fn stored_stats(library: &Library, image_id: i64) -> Result<Option<Vec<ChannelStats>>, AppError> {
    let stored = library.image_stats(image_id)?;
    let parsed = stored.as_deref().and_then(|json| serde_json::from_str::<StoredStats>(json).ok());
    Ok(parsed.filter(|stats| stats.version == STATS_VERSION).map(|stats| stats.channels))
}

/// Helligkeitswerte aus einer Stichprobe von rund einer Million Pixeln je Kanal bestimmen und merken. `version` ist die
/// Fassung, als die `image` geöffnet wurde: Liest die App inzwischen eine neuere ein, kommt `Stale`.
pub(crate) fn remember_stats(
    library: &Library,
    image_id: i64,
    version: FileVersion,
    image: &FitsImage,
) -> Result<Vec<ChannelStats>, AppError> {
    let channels = image.layout().channels;
    let stats = (0..channels)
        .map(|index| image.channel_sample(index, 1_000_000).map(|values| channel_stats(&values)))
        .collect::<Result<Vec<_>, _>>()?;
    let stored = StoredStats { version: STATS_VERSION, channels: stats };
    let json = serde_json::to_string(&stored).map_err(|error| AppError::message(error.to_string()))?;
    library.set_image_stats(image_id, version, looks_linear(&stored.channels), &json)?;
    Ok(stored.channels)
}

pub(crate) fn is_fits(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| ["fit", "fits", "fts"].contains(&extension.to_ascii_lowercase().as_str()))
}

/// `vorschau://localhost/<Bild-ID>/<Änderungszeit>/<Kantenlänge>`: JPG für Bibliothek und Projektseite.
///
/// `vorschau://localhost/<Bild-ID>/<Änderungszeit>/himmel/<Kantenlänge>`: PNG mit weichen Kanten für das
/// Observatorium. Vorher `prepare_sky_image` aufrufen, dann kommt sie ohne Wartezeit.
///
/// `vorschau://localhost/licht/<ID>/<Fassung>/<ID der Vergleichsaufnahme>/<Kantenlänge>`: JPG einer Einzelaufnahme,
/// so hell gestreckt wie die Vergleichsaufnahme. Wird nicht gespeichert.
///
/// `vorschau://localhost/seestar/<Lesung>/<Nummer>`: kleines JPG vom angeschlossenen Seestar.
pub fn handle_preview<R: Runtime>(
    context: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let app = context.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let parts: Vec<&str> = request.uri().path().trim_matches('/').split('/').collect();
        if let Some(request) = parse_light(&parts) {
            responder.respond(light_response(&state, &request));
            return;
        }
        let response = match parse_preview(&parts) {
            Some(Preview { id, version, size, sky, export }) => {
                let (loaded, mime, cache) = if export {
                    (state.previews.render_export(&state.library, id, version, size), "image/jpeg", "no-store")
                } else if sky {
                    (state.previews.load_sky(&state.library, id, version, size), "image/png", IMMUTABLE)
                } else {
                    (state.previews.load(&state.library, id, version, size), "image/jpeg", IMMUTABLE)
                };
                match loaded {
                    Ok(bytes) => answer(StatusCode::OK, mime, cache, bytes),
                    Err(error) => failure(status_of(&error), &error.to_string()),
                }
            }
            None => failure(StatusCode::BAD_REQUEST, "Ungültige Vorschau-Adresse"),
        };
        responder.respond(response);
    });
}

const IMMUTABLE: &str = "public, max-age=31536000, immutable";

/// Bilder, die nicht zum Projekt gehören: Einzelaufnahmen und Vorschaubilder auf dem Seestar.
#[derive(Debug, PartialEq, Eq)]
enum LightRequest {
    Light { id: i64, reference: i64, size: u32 },
    Device { reading: u64, index: usize },
}

fn parse_light(parts: &[&str]) -> Option<LightRequest> {
    let number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    match parts {
        ["licht", id, version, reference, size] if number(version) => {
            let size: u32 = size.parse().ok().filter(|size| LIGHT_SIZES.contains(size))?;
            Some(LightRequest::Light { id: id.parse().ok()?, reference: reference.parse().ok()?, size })
        }
        ["seestar", reading, index] => {
            Some(LightRequest::Device { reading: reading.parse().ok()?, index: index.parse().ok()? })
        }
        _ => None,
    }
}

fn light_response(state: &AppState, request: &LightRequest) -> Response<Vec<u8>> {
    let loaded = match *request {
        LightRequest::Light { id, reference, size } => {
            state.lights.render(&state.library, id, reference, size).map(|bytes| (bytes, "private, max-age=3600"))
        }
        LightRequest::Device { reading, index } => crate::importing::preview_path(state, reading, index)
            .ok_or_else(|| AppError::message("Dieses Vorschaubild gibt es nicht mehr"))
            .and_then(|path| Ok(astro_fits::encode_jpeg(&astro_fits::raster_preview(&path, SIZES[0])?, 85)?))
            .map(|bytes| (bytes, "no-store")),
    };
    match loaded {
        Ok((bytes, cache)) => answer(StatusCode::OK, "image/jpeg", cache, bytes),
        Err(error) => failure(status_of(&error), &error.to_string()),
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Preview<'a> {
    id: i64,
    version: &'a str,
    size: u32,
    sky: bool,
    /// Für Exporte: beliebige Größe (0 = volle Auflösung), nicht zwischengespeichert.
    export: bool,
}

fn parse_preview<'a>(parts: &[&'a str]) -> Option<Preview<'a>> {
    let (id, version, size, sky, export) = match parts {
        [id, version, size] => (id, version, size, false, false),
        [id, version, "himmel", size] => (id, version, size, true, false),
        [id, version, "export", size] => (id, version, size, false, true),
        _ => return None,
    };
    let size: u32 = size.parse().ok()?;
    let allowed = if export {
        size <= MAX_EXPORT_SIDE
    } else if sky {
        SKY_SIZES.contains(&size)
    } else {
        SIZES.contains(&size)
    };
    let valid = allowed && !version.is_empty() && version.bytes().all(|b| b.is_ascii_digit());
    valid.then_some(Preview { id: id.parse().ok()?, version, size, sky, export })
}

/// Größte Kante eines Exports (Grenze für Bilder im Browser-Canvas).
const MAX_EXPORT_SIDE: u32 = 16_384;

pub(crate) fn answer(status: StatusCode, mime: &str, cache: &str, body: Vec<u8>) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, cache)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .body(body)
        .unwrap_or_default()
}

pub(crate) fn failure(status: StatusCode, message: &str) -> Response<Vec<u8>> {
    answer(status, "text/plain; charset=utf-8", "no-store", message.as_bytes().to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_older_sky_previews_of_the_same_image_count_as_old() {
        for name in ["7-99-himmel1-1024.png", "7-99-himmel1-8192.png", "7-100-himmel-1024.png", "7-100-himmel0-8192.png"] {
            assert!(is_older_sky(name, 7, "100"), "{name} ist veraltet");
        }
        for name in [
            "7-100-himmel1-1024.png",
            "7-100-himmel1-8192.png",
            "7-99-1600.jpg",
            "7-99-himmel1-1024.teil3",
            "8-99-himmel1-1024.png",
            "17-99-himmel1-1024.png",
            "index.db",
        ] {
            assert!(!is_older_sky(name, 7, "100"), "{name} bleibt");
        }
    }

    #[test]
    fn light_addresses_need_a_known_size_and_plain_numbers() {
        let light = LightRequest::Light { id: 12, reference: 7, size: 1920 };
        assert_eq!(parse_light(&["licht", "12", "1797000000000", "7", "1920"]), Some(light));
        assert_eq!(parse_light(&["seestar", "3", "0"]), Some(LightRequest::Device { reading: 3, index: 0 }));
        for parts in [
            &["licht", "12", "1797000000000", "7", "1600"][..],
            &["licht", "12", "", "7", "1920"],
            &["licht", "12", "..", "7", "1920"],
            &["licht", "x", "1", "7", "1920"],
            &["licht", "12", "1", "1920"],
            &["seestar", "3"],
            &["seestar", "-3", "0"],
            &["12", "1797000000000", "720"],
        ] {
            assert_eq!(parse_light(parts), None, "{parts:?}");
        }
    }

    #[test]
    fn only_known_preview_addresses_are_accepted() {
        assert_eq!(
            parse_preview(&["12", "1797000000000", "720"]),
            Some(Preview { id: 12, version: "1797000000000", size: 720, sky: false, export: false })
        );
        assert_eq!(
            parse_preview(&["12", "1797000000000", "export", "0"]),
            Some(Preview { id: 12, version: "1797000000000", size: 0, sky: false, export: true })
        );
        assert_eq!(
            parse_preview(&["12", "1797000000000", "export", "2400"]),
            Some(Preview { id: 12, version: "1797000000000", size: 2400, sky: false, export: true })
        );
        assert_eq!(
            parse_preview(&["12", "1797000000000", "himmel", "1024"]),
            Some(Preview { id: 12, version: "1797000000000", size: 1024, sky: true, export: false })
        );
        for parts in [
            &["12", "1797000000000", "721"][..],
            &["12", "..", "720"],
            &["12", "", "720"],
            &["x", "1", "720"],
            &["12", "1"],
            &["12", "1", "himmel", "720"],
            &["12", "1", "himmel", "1024", "x"],
            &["12", "1", "1024"],
            &["12", "1", "sky", "1024"],
            &["12", "1", "export", "16385"],
            &["12", "1", "export", "-1"],
        ] {
            assert_eq!(parse_preview(parts), None, "{parts:?}");
        }
    }
}
