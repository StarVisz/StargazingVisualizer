//! Daten für den Bildbetrachter: Kacheln über `pixel://`, Originaldateien von JPG und PNG, Stretch-Werte.
//!
//! Geöffnete Bilder werden nicht zwischengespeichert. Unter Windows sperrt eine eingeblendete Datei das Überschreiben,
//! und Siril soll ein Bild speichern können, während es hier offen ist. Öffnen kostet nur rund eine Millisekunde.

use crate::error::AppError;
use crate::previews::{answer, current_source, failure, is_fits, remember_stats, status_of, stored_stats};
use crate::state::AppState;
use astro_fits::{FitsImage, StretchParams, autostretch};
use astro_index::IndexError;
use astro_sky::{Field, FieldLimits};
use serde::Serialize;
use std::path::Path;
use tauri::http::{Request, Response, StatusCode, header};
use tauri::{Manager, Runtime, State, UriSchemeContext, UriSchemeResponder};

/// Was der Adressteil nach Bild-ID und Änderungszeit verlangt.
#[derive(Debug, PartialEq, Eq)]
enum PixelRequest {
    Tile { level: u32, x: u32, y: u32 },
    Original,
}

/// `pixel://localhost/<Bild-ID>/<Änderungszeit>/<Stufe>/<x>/<y>`: eine Kachel als Little-Endian-`f32`,
/// Kanäle hintereinander, Zeilen von oben nach unten (siehe `astro_fits::tile`). Maße stehen in `x-tile-*`.
///
/// `pixel://localhost/<Bild-ID>/<Änderungszeit>/original`: die unveränderte JPG- oder PNG-Datei.
///
/// Liegt dort inzwischen eine andere Fassung, kommt 409: Ihre Kacheln passten nicht zu denen davor.
pub fn handle_pixel<R: Runtime>(
    context: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let app = context.app_handle().clone();
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        let parts: Vec<&str> = request.uri().path().trim_matches('/').split('/').collect();
        let response = match parse_pixel(&parts) {
            Some((id, version, PixelRequest::Tile { level, x, y })) => {
                current_source(&state.library, id, version).and_then(|file| tile(&file.path, level, x, y))
            }
            Some((id, version, PixelRequest::Original)) => {
                current_source(&state.library, id, version).and_then(|file| original(&file.path))
            }
            None => Err(AppError::message("Ungültige Pixel-Adresse")),
        };
        responder.respond(response.unwrap_or_else(|error| failure(status_of(&error), &error.to_string())));
    });
}

fn parse_pixel<'a>(parts: &[&'a str]) -> Option<(i64, &'a str, PixelRequest)> {
    let (id, version, rest) = match parts {
        [id, version, rest @ ..] => (id.parse().ok()?, *version, rest),
        _ => return None,
    };
    if version.is_empty() || !version.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let request = match rest {
        ["original"] => PixelRequest::Original,
        [level, x, y] => PixelRequest::Tile { level: level.parse().ok()?, x: x.parse().ok()?, y: y.parse().ok()? },
        _ => return None,
    };
    Some((id, version, request))
}

fn tile(path: &Path, level: u32, x: u32, y: u32) -> Result<Response<Vec<u8>>, AppError> {
    if !is_fits(path) {
        return Err(AppError::message("Kacheln gibt es nur für FITS-Dateien"));
    }
    let image = FitsImage::open(path)?;
    let mut bytes = Vec::new();
    let info = image.read_tile_le(level, x, y, &mut bytes)?;
    let mut response = answer(StatusCode::OK, "application/octet-stream", "no-store", bytes);
    let headers = response.headers_mut();
    for (name, value) in [("x-tile-width", info.width), ("x-tile-height", info.height), ("x-tile-channels", info.channels)]
    {
        headers.insert(name, value.into());
    }
    headers.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        header::HeaderValue::from_static("x-tile-width, x-tile-height, x-tile-channels"),
    );
    Ok(response)
}

fn original(path: &Path) -> Result<Response<Vec<u8>>, AppError> {
    let mime = raster_mime(path).ok_or_else(|| AppError::message("Nur JPG und PNG werden direkt angezeigt"))?;
    let bytes = std::fs::read(path)
        .map_err(|error| AppError::message(format!("Bild nicht lesbar ({}): {error}", path.display())))?;
    Ok(answer(StatusCode::OK, mime, "no-store", bytes))
}

fn raster_mime(path: &Path) -> Option<&'static str> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    match extension.as_str() {
        "jpg" | "jpeg" => Some("image/jpeg"),
        "png" => Some("image/png"),
        _ => None,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StretchInfo {
    /// Ein gemeinsames Wertetripel für alle Kanäle.
    linked: StretchParams,
    /// Je Kanal eigene Werte, gleicht Farbstiche aus.
    unlinked: StretchParams,
    linear: bool,
}

/// Autostretch-Werte nach der Siril-Formel aus den gemerkten Helligkeitswerten. Fehlen sie oder sind sie veraltet,
/// werden sie jetzt aus einer Stichprobe berechnet und gemerkt. `None`, wenn dort nicht mehr die Fassung liegt, die der
/// Index kennt: Dann liest die Oberfläche neu ein.
#[tauri::command(async)]
pub fn image_stretch(state: State<'_, AppState>, image_id: i64) -> Result<Option<StretchInfo>, AppError> {
    let measure = || -> Result<_, AppError> {
        let file = state.library.current_image(image_id)?;
        remember_stats(&state.library, image_id, file.version, &FitsImage::open(&file.path)?)
    };
    let stats = match stored_stats(&state.library, image_id)? {
        Some(stats) => stats,
        None => match measure() {
            Err(AppError::Index(IndexError::Stale(_))) => return Ok(None),
            measured => measured?,
        },
    };
    Ok(Some(StretchInfo {
        linked: autostretch(&stats, true),
        unlinked: autostretch(&stats, false),
        linear: astro_fits::looks_linear(&stats),
    }))
}

/// Objekte, Umrisse und benannte Sterne im Bildfeld. `None` ohne Himmelskoordinaten oder ohne Katalog.
#[tauri::command(async)]
pub fn image_field(state: State<'_, AppState>, image_id: i64) -> Result<Option<Field>, AppError> {
    let (Some(wcs), Some(catalog)) = (state.library.image_wcs(image_id)?, state.catalog()) else {
        return Ok(None);
    };
    let field = catalog.field(&wcs, FieldLimits::default()).map_err(|error| AppError::message(error.to_string()))?;
    Ok(Some(field))
}

/// Objekte im sichtbaren Ausschnitt des Himmels: eine gedachte TAN-Aufnahme mit Norden oben, Mitte (`ra`, `dec`),
/// `fov` Grad Breite und `width` × `height` Bildschirmpunkten. Über 30° Bildfeld liefert sie nichts, dort stören Namen.
#[tauri::command(async)]
pub fn sky_field(
    state: State<'_, AppState>,
    ra: f64,
    dec: f64,
    fov: f64,
    width: u32,
    height: u32,
) -> Result<Option<Field>, AppError> {
    let valid = ra.is_finite() && dec.is_finite() && (-90.0..=90.0).contains(&dec) && fov.is_finite();
    if !valid || fov <= 0.0 || fov > 30.0 || width == 0 || height == 0 || width > 10_000 || height > 10_000 {
        return Ok(None);
    }
    let Some(catalog) = state.catalog() else {
        return Ok(None);
    };
    let scale = fov / f64::from(width);
    let wcs = astro_sky::Wcs {
        width,
        height,
        crval: [ra.rem_euclid(360.0), dec],
        crpix: [f64::from(width) / 2.0 + 0.5, f64::from(height) / 2.0 + 0.5],
        cd: [[-scale, 0.0], [0.0, scale]],
        sip: None,
        top_down: true,
    };
    let field = catalog.field(&wcs, FieldLimits::default()).map_err(|error| AppError::message(error.to_string()))?;
    Ok(Some(field))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_pixel_addresses_are_accepted() {
        assert_eq!(
            parse_pixel(&["7", "123", "2", "0", "1"]),
            Some((7, "123", PixelRequest::Tile { level: 2, x: 0, y: 1 }))
        );
        assert_eq!(parse_pixel(&["7", "123", "original"]), Some((7, "123", PixelRequest::Original)));
        for parts in [
            &["7", "123", "2", "0"][..],
            &["7", "", "original"],
            &["7", "12a", "original"],
            &["x", "123", "original"],
            &["7", "123", "-1", "0", "0"],
            &["7", "123", "2", "0", "1", "9"],
        ] {
            assert_eq!(parse_pixel(parts), None, "{parts:?}");
        }
    }
}
