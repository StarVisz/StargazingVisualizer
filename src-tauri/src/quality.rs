//! Qualität der Einzelaufnahmen messen: im Hintergrund, je Laufwerk eigene Leser (Festplatten nur einer),
//! jederzeit abbrechbar. Gemessen wird nur lesend, Ergebnisse stehen im Index (`light_quality`).
//!
//! Aufnahmen, die nach dem Bestand dazukommen, misst die App nach dem Einlesen von selbst. Jede Messung macht Platz,
//! sobald ein Auftrag oder das Einlesen die Laufwerke braucht, und geht nach dem nächsten Einlesen weiter.

use crate::error::AppError;
use crate::state::AppState;
use astro_index::model::{LightQuality, QualityCounts, QualityScope, QualityTarget};
use astro_quality::{QUALITY_VERSION, QualityConfig, QualityError};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager, State};

type Result<T> = std::result::Result<T, AppError>;

/// Leser je SSD. Jede Messung hält rund 150 MB, mehr Leser bringen auf dem Ryzen kaum Tempo.
const SSD_READERS: usize = 4;
const PROGRESS_EVERY: Duration = Duration::from_millis(250);
/// So lange darf das Anhalten dauern. Eine Aufnahme braucht rund 0,2 s, von einer aufwachenden Festplatte auch 10 s.
const ROOM_PATIENCE: Duration = Duration::from_secs(20);

#[derive(Default)]
pub struct QualityState {
    pub running: AtomicBool,
    cancel: Arc<AtomicBool>,
    /// Das Anhalten kam nicht vom Nutzer: Die Messung geht später von selbst weiter.
    making_room: AtomicBool,
    /// So viele warten gerade in `make_room`. Haben alle aufgegeben, bis die Messung endlich anhält, geht sie weiter.
    waiting: AtomicU32,
    /// Der Nutzer hat eine von selbst gestartete Messung abgebrochen. Bis zum nächsten Start der App misst sie dann
    /// nicht mehr von selbst.
    automatic_off: AtomicBool,
    /// Was nach dem nächsten Einlesen weitergeht.
    resume: Mutex<Option<Wish>>,
    progress: Mutex<Option<QualityProgress>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Wish {
    scope: QualityScope,
    automatic: bool,
}

impl Wish {
    fn project_id(self) -> Option<i64> {
        match self.scope {
            QualityScope::Project(id) => Some(id),
            QualityScope::New | QualityScope::All => None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QualityProgress {
    /// `None`: nicht nur ein Projekt.
    project_id: Option<i64>,
    automatic: bool,
    done: u32,
    total: u32,
    failed: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct QualityEnd {
    project_id: Option<i64>,
    automatic: bool,
    /// Projekte, zu denen gemessene Aufnahmen gehören.
    projects: Vec<i64>,
    measured: u32,
    failed: u32,
    cancelled: bool,
    /// Macht nur Platz und geht danach von selbst weiter.
    paused: bool,
    /// Erste Fehlermeldung, falls Dateien nicht lesbar waren.
    message: Option<String>,
}

/// Alle Einzelaufnahmen eines Projekts mit ihren Messwerten.
#[tauri::command(async)]
pub fn project_quality(state: State<'_, AppState>, project_id: i64) -> Result<Vec<LightQuality>> {
    Ok(state.library.project_quality(project_id, QUALITY_VERSION)?)
}

/// Merkt, dass der Nutzer Aufnahmen bei der Durchsicht behalten hat (`kept`), oder nimmt das zurück.
#[tauri::command(async)]
pub fn set_kept(state: State<'_, AppState>, lights: Vec<crate::archive::LightName>, kept: bool) -> Result<()> {
    let lights: Vec<(String, u64)> = lights.into_iter().map(crate::archive::LightName::into_key).collect();
    Ok(state.library.set_kept(&lights, kept, now_ms())?)
}

#[tauri::command(async)]
pub fn quality_counts(state: State<'_, AppState>) -> Result<QualityCounts> {
    Ok(state.library.quality_counts(QUALITY_VERSION)?)
}

/// Laufende Messung, falls es eine gibt.
#[tauri::command]
pub fn quality_status(state: State<'_, AppState>) -> Option<QualityProgress> {
    lock(&state.quality.progress).clone()
}

#[tauri::command]
pub fn quality_cancel(state: State<'_, AppState>) {
    if lock(&state.quality.progress).as_ref().is_some_and(|progress| progress.automatic) {
        state.quality.automatic_off.store(true, Ordering::Release);
    }
    *lock(&state.quality.resume) = None;
    state.quality.making_room.store(false, Ordering::Release);
    state.quality.cancel.store(true, Ordering::Release);
}

/// Startet die Messung aller noch nicht gemessenen, erreichbaren Einzelaufnahmen eines Projekts, ohne `project_id` die
/// aller Projekte. Meldet `qualitaet-fortschritt` und am Ende `qualitaet-ende`. Gibt die Zahl der Aufnahmen zurück, 0
/// heißt: nichts zu tun.
#[tauri::command(async)]
pub fn quality_start(app: AppHandle, state: State<'_, AppState>, project_id: Option<i64>) -> Result<u32> {
    let scope = project_id.map_or(QualityScope::All, QualityScope::Project);
    // Was der Nutzer ausdrücklich will, geht vor: Eine von selbst gestartete Messung kommt danach wieder dran.
    let interrupts = lock(&state.quality.progress).as_ref().is_some_and(|progress| progress.automatic);
    if interrupts && !make_room(&state) {
        return Err(AppError::message("Die laufende Messung ließ sich nicht anhalten, versuch es gleich noch einmal"));
    }
    let started = begin(&app, Wish { scope, automatic: false });
    if interrupts && !matches!(started, Ok(total) if total > 0) {
        after_scan(&app);
    }
    started
}

/// Nach jedem Einlesen, und wenn etwas Platz gebraucht, dann aber doch nicht eingelesen hat: eine unterbrochene Messung
/// fortsetzen, sonst neue Aufnahmen messen.
pub fn after_scan(app: &AppHandle) {
    let state = app.state::<AppState>();
    let waiting = lock(&state.quality.resume).take();
    let wish = waiting.unwrap_or(Wish { scope: QualityScope::New, automatic: true });
    if wish.automatic && state.quality.automatic_off.load(Ordering::Acquire) {
        return;
    }
    // Läuft gerade etwas anderes, merkt sich `make_room` die Messung oder das nächste Einlesen findet sie wieder.
    if begin(app, wish).is_err()
        && let Some(wish) = waiting
    {
        *lock(&state.quality.resume) = Some(wish);
    }
}

/// Hält eine laufende Messung an, damit ein Auftrag oder das Einlesen die Laufwerke für sich hat. `false`, wenn das zu
/// lange dauert.
pub fn make_room(state: &AppState) -> bool {
    let started = Instant::now();
    state.quality.waiting.fetch_add(1, Ordering::SeqCst);
    while state.quality.running.load(Ordering::SeqCst) && started.elapsed() <= ROOM_PATIENCE {
        if !state.quality.cancel.load(Ordering::Acquire) {
            state.quality.making_room.store(true, Ordering::Release);
            state.quality.cancel.store(true, Ordering::Release);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    // Erst abmelden, dann nachsehen: Hält die Messung genau jetzt an, gibt es entweder doch Platz, oder sie sieht, dass
    // niemand mehr wartet.
    state.quality.waiting.fetch_sub(1, Ordering::SeqCst);
    !state.quality.running.load(Ordering::SeqCst)
}

fn begin(app: &AppHandle, wish: Wish) -> Result<u32> {
    let state = app.state::<AppState>();
    // Erst den eigenen Schalter setzen, dann die anderen prüfen (wie beim Einlesen und beim Archiv).
    if state.quality.running.swap(true, Ordering::SeqCst) {
        return Err(AppError::message("Es läuft schon eine Messung"));
    }
    // Sofort zurücksetzen: Alles, was ab jetzt anhalten will, gilt schon dieser Messung.
    state.quality.cancel.store(false, Ordering::Release);
    state.quality.making_room.store(false, Ordering::Release);
    let release = |error: AppError| {
        state.quality.running.store(false, Ordering::SeqCst);
        Err(error)
    };
    if state.archive.running.load(Ordering::SeqCst) {
        return release(AppError::message("Bitte warte, bis der laufende Auftrag im Bereich Speicher fertig ist"));
    }
    if state.scan.running.load(Ordering::SeqCst) {
        return release(AppError::message("Bitte warte, bis das Einlesen fertig ist"));
    }
    let targets = match state.library.quality_targets(wish.scope, QUALITY_VERSION) {
        Ok(targets) => targets,
        Err(error) => return release(error.into()),
    };
    let total = u32::try_from(targets.len()).unwrap_or(u32::MAX);
    if total == 0 {
        state.quality.running.store(false, Ordering::SeqCst);
        return Ok(0);
    }
    let start = QualityProgress {
        project_id: wish.project_id(),
        automatic: wish.automatic,
        done: 0,
        total,
        failed: 0,
    };
    *lock(&state.quality.progress) = Some(start.clone());
    let _ = app.emit("qualitaet-fortschritt", start);
    let app = app.clone();
    std::thread::spawn(move || {
        // Auch nach einer Panik muss der Schalter zurück, sonst sperrt er Aufträge und Einlesen bis zum Neustart.
        let mut end = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| measure_all(&app, wish, targets)))
            .unwrap_or_else(|_| QualityEnd {
                project_id: wish.project_id(),
                automatic: wish.automatic,
                projects: Vec::new(),
                measured: 0,
                failed: 0,
                cancelled: true,
                paused: false,
                message: Some("Interner Fehler bei der Messung, sie wurde abgebrochen.".into()),
            });
        let state = app.state::<AppState>();
        end.paused = state.quality.making_room.swap(false, Ordering::AcqRel) && end.cancelled;
        let (completed, paused) = (!end.cancelled, end.paused);
        if paused {
            // Nur merken, was der Nutzer selbst wollte. Neue Aufnahmen findet das nächste Einlesen ohnehin.
            let mut resume = lock(&state.quality.resume);
            if !wish.automatic {
                *resume = Some(wish);
            }
        }
        *lock(&state.quality.progress) = None;
        state.quality.running.store(false, Ordering::SeqCst);
        let _ = app.emit("qualitaet-ende", end);
        // Für diese Messung musste vielleicht eine von selbst gestartete weichen. Die ist jetzt wieder dran. Und wer Platz
        // wollte, aber nicht mehr darauf wartet, stößt sie auch nicht wieder an.
        let abandoned = paused && state.quality.waiting.load(Ordering::SeqCst) == 0;
        if abandoned || (completed && !wish.automatic) {
            after_scan(&app);
        }
    });
    Ok(total)
}

struct Shared {
    wish: Wish,
    total: u32,
    done: AtomicU32,
    failed: AtomicU32,
    first_error: Mutex<Option<String>>,
    last_report: Mutex<Instant>,
    projects: Mutex<BTreeSet<i64>>,
}

fn measure_all(app: &AppHandle, wish: Wish, targets: Vec<QualityTarget>) -> QualityEnd {
    let state = app.state::<AppState>();
    let total = u32::try_from(targets.len()).unwrap_or(u32::MAX);
    let cancel = Arc::clone(&state.quality.cancel);
    let shared = Shared {
        wish,
        total,
        done: AtomicU32::new(0),
        failed: AtomicU32::new(0),
        first_error: Mutex::new(None),
        last_report: Mutex::new(Instant::now()),
        projects: Mutex::new(BTreeSet::new()),
    };
    let config = QualityConfig::default();

    // Je Laufwerk eine Warteschlange. Festplatten bekommen einen Leser, sonst lesen sich zwei Köpfe gegenseitig aus.
    let mut drives: BTreeMap<String, (bool, Vec<QualityTarget>)> = BTreeMap::new();
    let mut known: HashMap<PathBuf, (String, bool)> = HashMap::new();
    for target in targets {
        let folder = target.path.parent().map(Path::to_path_buf).unwrap_or_default();
        let (key, hdd) = known.entry(folder).or_insert_with_key(|folder| drive_of(folder)).clone();
        drives.entry(key).or_insert_with(|| (hdd, Vec::new())).1.push(target);
    }

    std::thread::scope(|scope| {
        for (hdd, list) in drives.into_values() {
            let queue = Arc::new(Mutex::new(VecDeque::from(list)));
            let readers = if hdd { 1 } else { SSD_READERS };
            for _ in 0..readers {
                let queue = Arc::clone(&queue);
                let (shared, config, cancel, library) = (&shared, &config, &cancel, &state.library);
                scope.spawn(move || {
                    loop {
                        if cancel.load(Ordering::Acquire) {
                            return;
                        }
                        let Some(target) = lock(&queue).pop_front() else {
                            return;
                        };
                        measure_one(library, &target, config, shared);
                        report(app, shared);
                    }
                });
            }
        }
    });

    let measured = shared.done.load(Ordering::Acquire);
    let failed = shared.failed.load(Ordering::Acquire);
    report_now(app, &shared);
    QualityEnd {
        project_id: wish.project_id(),
        automatic: wish.automatic,
        projects: lock(&shared.projects).iter().copied().collect(),
        measured: measured.saturating_sub(failed),
        failed,
        cancelled: cancel.load(Ordering::Acquire) && measured < total,
        paused: false,
        message: lock(&shared.first_error).clone(),
    }
}

fn measure_one(
    library: &astro_index::Library,
    target: &QualityTarget,
    config: &QualityConfig,
    shared: &Shared,
) {
    let result = astro_quality::measure_file(&target.path, config);
    let now = now_ms();
    let stored = match &result {
        Ok(quality) => {
            library.store_quality(&target.file_name, target.size_bytes, QUALITY_VERSION, now, Ok(quality))
        }
        // Nicht lesbar (Laufwerk weg, Datei gerade verschoben): nicht merken, beim nächsten Mal neu versuchen.
        Err(QualityError::Fits(astro_fits::FitsError::Io { .. })) => Ok(()),
        Err(error) => library.store_quality(
            &target.file_name,
            target.size_bytes,
            QUALITY_VERSION,
            now,
            Err(&error.to_string()),
        ),
    };
    let problem = match (&result, stored) {
        (_, Err(error)) => Some(format!("Messwert nicht gespeichert: {error}")),
        (Err(error), Ok(())) => Some(error.to_string()),
        (Ok(_), Ok(())) => None,
    };
    match problem {
        Some(problem) => {
            shared.failed.fetch_add(1, Ordering::AcqRel);
            lock(&shared.first_error).get_or_insert(problem);
        }
        None => {
            lock(&shared.projects).insert(target.project_id);
        }
    }
    shared.done.fetch_add(1, Ordering::AcqRel);
}

fn report(app: &AppHandle, shared: &Shared) {
    {
        let mut last = lock(&shared.last_report);
        if last.elapsed() < PROGRESS_EVERY {
            return;
        }
        *last = Instant::now();
    }
    report_now(app, shared);
}

fn report_now(app: &AppHandle, shared: &Shared) {
    let progress = QualityProgress {
        project_id: shared.wish.project_id(),
        automatic: shared.wish.automatic,
        done: shared.done.load(Ordering::Acquire),
        total: shared.total,
        failed: shared.failed.load(Ordering::Acquire),
    };
    *lock(&app.state::<AppState>().quality.progress) = Some(progress.clone());
    let _ = app.emit("qualitaet-fortschritt", progress);
}

/// Laufwerk eines Pfades als Schlüssel und ob es eine Festplatte ist. Unbekannt zählt als Festplatte.
pub fn drive_of(path: &Path) -> (String, bool) {
    match astro_index::volume::volume_of(path) {
        Some(volume) => (volume.guid, volume.is_hdd != Some(false)),
        None => (root_key(path), true),
    }
}

fn root_key(path: &Path) -> String {
    path.components()
        .next()
        .map_or_else(String::new, |part| part.as_os_str().to_string_lossy().to_uppercase())
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
