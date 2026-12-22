//! Plate Solving: Hinweis aus dem Projekt ableiten, erst seiza, dann Siril, Lösung speichern. Auf Knopfdruck, und von
//! selbst für Bilder, deren gelöste Fassung überschrieben wurde.

use crate::error::AppError;
use crate::state::AppState;
use astro_index::model::SolveTarget;
use astro_index::{IndexError, IndexedFile, Library};
use astro_sky::solve::{SolveError, solve_with_seiza, solve_with_siril};
use astro_sky::{SolveHint, SolveMethod, Wcs};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};

/// Maßstäbe des Seestar S30 Pro: mit und ohne Drizzle.
const DEFAULT_SCALES: [f64; 2] = [1.84, 3.68];
const SIRIL_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Default)]
pub struct SolvingState {
    /// Überschriebene Bilder werden gerade neu gelöst.
    running: AtomicBool,
    /// Seit dem letzten Blick auf die Liste ist wieder ein Einlesen fertig geworden.
    wanted: AtomicBool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SolveReport {
    method: SolveMethod,
    seconds: f64,
    stars: Option<usize>,
    scale_arcsec: f64,
    center: (f64, f64),
}

/// Bestimmt die Himmelskoordinaten eines Bildes und speichert sie als `solved`.
#[tauri::command(async)]
pub fn solve_image(state: State<'_, AppState>, image_id: i64, project_id: i64) -> Result<SolveReport, AppError> {
    let file = state.library.current_image(image_id)?;
    let hint = hint(&state, image_id, project_id)?;
    let cancel = AtomicBool::new(false);
    let solved = match solve_with_seiza(&file.path, &state.catalog_folder(), &hint, &cancel) {
        Ok(solved) => solved,
        Err(seiza_error) => {
            let Some(siril) = siril_cli() else {
                return Err(AppError::message(format!("Plate Solving fehlgeschlagen: {seiza_error}")));
            };
            let work = std::env::temp_dir().join(format!("stargazing-loesen-{}-{image_id}", std::process::id()));
            let _ = std::fs::remove_dir_all(&work);
            let result =
                solve_with_siril(&file.path, &siril, siril_config().as_deref(), &hint, &work, SIRIL_TIMEOUT);
            let _ = std::fs::remove_dir_all(&work);
            result.map_err(|siril_error| {
                AppError::message(format!(
                    "Plate Solving fehlgeschlagen. seiza: {seiza_error}. Siril: {siril_error}"
                ))
            })?
        }
    };
    store(&state.library, image_id, &file, &solved.wcs)?;
    Ok(SolveReport {
        method: solved.method,
        seconds: solved.duration.as_secs_f64(),
        stars: solved.matched_stars,
        scale_arcsec: solved.wcs.scale_arcsec(),
        center: solved.wcs.center(),
    })
}

/// Speichert die Lösung, wenn dort noch die gelöste Fassung liegt. Wurde sie inzwischen überschrieben, gehören die
/// Koordinaten vielleicht schon zur nächsten.
fn store(library: &Library, image_id: i64, file: &IndexedFile, wcs: &Wcs) -> Result<(), IndexError> {
    if library.current_image(image_id)?.version != file.version {
        return Err(IndexError::Stale(file.path.clone()));
    }
    library.set_solved_wcs(image_id, file.version, wcs)
}

/// Ungefähre Himmelsposition aus dem Objekt des Projekts und mögliche Maßstäbe aus seinen gelösten Bildern.
fn hint(state: &AppState, image_id: i64, project_id: i64) -> Result<SolveHint, AppError> {
    let detail = state.library.project(project_id)?;
    let image = detail
        .images
        .iter()
        .find(|image| image.id == image_id)
        .ok_or_else(|| AppError::message("Das Bild gehört nicht zu diesem Projekt"))?;

    let object = detail.card.object_code.as_deref().and_then(|code| state.catalog()?.resolve(code));
    let center = object.map(|object| (object.ra, object.dec)).or(detail.card.center).ok_or_else(|| {
        AppError::message("Für dieses Bild ist keine ungefähre Himmelsposition bekannt (kein Objekt im Projekt)")
    })?;

    // Gleicher Bildausschnitt wie ein gelöstes Bild des Projekts, nur anders verkleinert: Maßstab umrechnen.
    let mut scales: Vec<f64> = Vec::new();
    if let Some(width) = image.width {
        for other in detail.images.iter().filter(|other| other.wcs.is_some()) {
            if let (Some(scale), Some(other_width)) = (other.scale_arcsec, other.width) {
                scales.push(scale * f64::from(other_width) / f64::from(width));
            }
        }
    }
    scales.extend(DEFAULT_SCALES);
    let mut distinct: Vec<f64> = Vec::new();
    for scale in scales.into_iter().filter(|scale| scale.is_finite() && *scale > 0.1) {
        if !distinct.iter().any(|known| (known / scale - 1.0).abs() < 0.03) {
            distinct.push(scale);
        }
    }
    Ok(SolveHint { center, radius_deg: 2.0, scales_arcsec: distinct })
}

/// Dateinamen überschriebener Bilder, die neue Koordinaten haben oder keine mehr bekommen.
#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SolvedAgain {
    solved: Vec<String>,
    failed: Vec<String>,
}

/// Nach jedem Einlesen: löst im Hintergrund Bilder neu, deren gelöste Fassung überschrieben wurde. Nur mit seiza, Siril
/// bräuchte ungefragt mehrere Sekunden je Bild. Meldet `koordinaten-neu`, wenn sich etwas geändert hat. Ohne Katalog und
/// während eines Auftrags bleiben die Bilder vorgemerkt, das nächste Einlesen versucht es wieder.
pub fn after_scan(app: &AppHandle) {
    let state = app.state::<AppState>();
    state.solving.wanted.store(true, Ordering::SeqCst);
    if state.catalog().is_none() || state.solving.running.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        loop {
            while state.solving.wanted.swap(false, Ordering::SeqCst) {
                let done = solve_overwritten(&state);
                if !done.solved.is_empty() || !done.failed.is_empty() {
                    let _ = app.emit("koordinaten-neu", done);
                }
            }
            state.solving.running.store(false, Ordering::SeqCst);
            // Wurde genau jetzt ein Einlesen fertig, hat es noch `running` gesehen und sich auf diese Schleife verlassen.
            if !state.solving.wanted.load(Ordering::SeqCst) || state.solving.running.swap(true, Ordering::SeqCst) {
                return;
            }
        }
    });
}

fn solve_overwritten(state: &AppState) -> SolvedAgain {
    let mut done = SolvedAgain::default();
    let targets = state.library.images_to_solve().unwrap_or_else(|error| {
        eprintln!("Überschriebene Bilder nicht lesbar: {error}");
        Vec::new()
    });
    for target in &targets {
        if state.archive.running.load(Ordering::SeqCst) {
            break;
        }
        // Gerade nicht erreichbar oder schon wieder überschrieben: bleibt vorgemerkt.
        let Ok(file) = state.library.current_image(target.image_id) else {
            continue;
        };
        // Nach einer Panik gilt das Bild als nicht lösbar, sonst käme sie bei jedem Einlesen wieder.
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| solve_again(state, target, &file)))
            .unwrap_or(Outcome::Unsolvable);
        let name = target.rel_path.rsplit('/').next().unwrap_or(&target.rel_path).to_owned();
        match outcome {
            Outcome::Solved => done.solved.push(name),
            Outcome::Unsolvable => match state.library.give_up_solving(target.image_id, file.version) {
                Ok(true) => done.failed.push(name),
                Ok(false) => {}
                Err(error) => eprintln!("Vormerkung nicht gelöscht: {error}"),
            },
            Outcome::Later => {}
        }
    }
    done
}

enum Outcome {
    Solved,
    /// Auch ein neuer Versuch mit dieser Fassung ginge schief.
    Unsolvable,
    /// Datei, Katalog oder Index gerade nicht lesbar, oder die Datei ist schon wieder eine andere: bleibt vorgemerkt.
    Later,
}

fn solve_again(state: &AppState, target: &SolveTarget, file: &IndexedFile) -> Outcome {
    let later = |error: &dyn std::fmt::Display| {
        eprintln!("Überschriebenes Bild noch nicht gelöst ({}): {error}", file.path.display());
        Outcome::Later
    };
    let hint = match hint(state, target.image_id, target.project_id) {
        Ok(hint) => hint,
        Err(error @ AppError::Index(_)) => return later(&error),
        Err(_) => return Outcome::Unsolvable,
    };
    match solve_with_seiza(&file.path, &state.catalog_folder(), &hint, &AtomicBool::new(false)) {
        Ok(solved) => match store(&state.library, target.image_id, file, &solved.wcs) {
            Ok(()) => Outcome::Solved,
            Err(error) => later(&error),
        },
        Err(SolveError::NotSolved(_)) => Outcome::Unsolvable,
        // Lässt sie sich öffnen, sind ihre Daten kaputt. Sonst ist sie nur gerade gesperrt oder weg.
        Err(SolveError::Read(_)) if std::fs::File::open(&file.path).is_ok() => Outcome::Unsolvable,
        Err(error) => later(&error),
    }
}

fn siril_cli() -> Option<PathBuf> {
    let program_files = std::env::var_os("ProgramFiles").map_or_else(|| PathBuf::from(r"C:\Program Files"), PathBuf::from);
    let path = program_files.join("Siril").join("bin").join("siril-cli.exe");
    path.is_file().then_some(path)
}

/// Neueste Konfiguration von Siril (`config.<Version>.ini`). Sie wird nur kopiert, nie verändert.
fn siril_config() -> Option<PathBuf> {
    let folder = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("siril");
    let mut configs: Vec<PathBuf> = std::fs::read_dir(folder)
        .ok()?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("config") && name.ends_with(".ini"))
        })
        .collect();
    configs.sort();
    configs.pop()
}
