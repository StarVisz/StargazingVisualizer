//! Aufträge, die Dateien bewegen: Archivieren, Zurückholen, Aufräumen, Aussortieren und der Import vom Seestar. Hier
//! stehen Pläne, die Auftragsreihe in einem eigenen Thread, Fortschritt und das Nachführen des Index.
//!
//! Aufträge laufen immer nacheinander und nie zusammen mit dem Einlesen, denn D: ist eine Festplatte und verträgt nur
//! einen Leser. Nach der ganzen Reihe liest die App die Ordner einmal neu ein.

use crate::error::AppError;
use crate::state::AppState;
use astro_archive::candidates::{self, ArchiveOffer, CleanupOffer, RestoreOffer};
use astro_archive::fs::Fs;
use astro_archive::plan::{self, AllowedRoot, FREE_RESERVE, JobPlan, RecycleItem, RecycleRequest, TransferRequest};
use astro_archive::run::{self, Progress};
use astro_archive::awake::StayAwake;
use astro_archive::win::WinFs;
use astro_archive::{FileState, Job, JobFile, JobId, JobKind, JobState, JobSummary, Journal, gb_text};
use astro_index::model::RootRole;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager, State};

type Result<T> = std::result::Result<T, AppError>;

/// Grobe Lese- und Schreibraten für die Schätzung der Dauer. Festplatte gemessen beim ersten echten Lauf
/// (Sichelnebel, 2026-12-12): 0,78 GB kopieren und zurücklesen in 20,7 s, also gut 75 MB/s je Durchgang.
const HDD_BYTES_PER_S: f64 = 75e6;
const SSD_BYTES_PER_S: f64 = 900e6;
/// So lange wartet ein neuer Auftrag auf ein gerade laufendes Einlesen. Ohne Änderungen ist es in 0,1 s fertig.
const SCAN_PATIENCE: Duration = Duration::from_secs(3);

#[derive(Default)]
pub struct ArchiveState {
    pub running: AtomicBool,
    cancel: Arc<AtomicBool>,
    /// Pläne, die der Nutzer gesehen, aber noch nicht gestartet hat.
    plans: Mutex<HashMap<u64, Vec<Planned>>>,
    next_plan: AtomicU64,
    /// Zuletzt ermittelte Aufräum-Angebote, damit „planen“ sie nicht neu suchen muss.
    cleanup: Mutex<Vec<CleanupOffer>>,
    /// Letzter Fortschritt, damit eine neu geöffnete Ansicht ihn sofort zeigt.
    progress: Mutex<Option<QueueProgress>>,
}

/// Ein geplanter Auftrag samt dem, was die Oberfläche dazu zeigt.
pub struct Planned {
    pub plan: JobPlan,
    pub undo_of: Option<JobId>,
    pub source: PathBuf,
    pub target: Option<PathBuf>,
    pub seconds: f64,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| i64::try_from(time.as_millis()).unwrap_or(0))
}

/// Beim Start: Aufträge, die mitten in der Arbeit waren, als „unterbrochen“ markieren.
pub fn mark_interrupted(index: &Path) -> std::result::Result<Vec<JobId>, astro_archive::ArchiveError> {
    Journal::open(index)?.mark_interrupted(now_ms())
}

fn journal(state: &AppState) -> Result<Journal> {
    Journal::open(state.library.path()).map_err(archive_error)
}

pub fn archive_error(error: astro_archive::ArchiveError) -> AppError {
    AppError::message(error.to_string())
}

pub fn roots(state: &AppState) -> Result<Vec<AllowedRoot>> {
    candidates::allowed_roots(&state.library).map_err(archive_error)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Offers {
    archive: Vec<ArchiveOffer>,
    restore: Vec<RestoreOffer>,
}

/// Was sich archivieren und zurückholen lässt (nur aus dem Index, schnell).
#[tauri::command(async)]
pub fn archive_offers(state: State<'_, AppState>) -> Result<Offers> {
    let roots = roots(&state)?;
    Ok(Offers {
        archive: candidates::archive_offers(&state.library, &roots).map_err(archive_error)?,
        restore: candidates::restore_offers(&state.library, &roots).map_err(archive_error)?,
    })
}

/// Was sich aufräumen lässt. Liest `process`-Ordner und FITS-Köpfe, dauert deshalb einige Sekunden.
#[tauri::command(async)]
pub fn cleanup_offers(state: State<'_, AppState>) -> Result<Vec<CleanupOffer>> {
    if state.archive.running.load(Ordering::Acquire) {
        return Err(AppError::message("Während ein Auftrag läuft, sucht die App nichts zum Aufräumen"));
    }
    let offers = candidates::cleanup_offers(&state.library, &roots(&state)?, &WinFs::new()).map_err(archive_error)?;
    lock(&state.archive.cleanup).clone_from(&offers);
    Ok(offers)
}

/// Ein Auftrag eines Plans.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PlanPart {
    kind: JobKind,
    project_id: Option<i64>,
    title: String,
    source: String,
    target: Option<String>,
    files: u32,
    total_bytes: u64,
    copy_bytes: u64,
    free_bytes: Option<u64>,
    existing: u32,
    problems: Vec<String>,
    notes: Vec<String>,
    /// Geschätzte Dauer in Sekunden.
    seconds: u64,
}

/// Ein Plan, wie ihn die Oberfläche vor dem Start zeigt: ein oder mehrere Aufträge, die nacheinander laufen.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanView {
    token: u64,
    parts: Vec<PlanPart>,
    /// Was den Plan als Ganzes betrifft.
    problems: Vec<String>,
    files: u32,
    total_bytes: u64,
    seconds: u64,
}

pub fn rate(path: &Path) -> f64 {
    let existing = path.ancestors().find(|part| part.exists()).unwrap_or(path);
    match astro_index::volume::volume_of(existing).and_then(|volume| volume.is_hdd) {
        Some(false) => SSD_BYTES_PER_S,
        _ => HDD_BYTES_PER_S,
    }
}

/// Gibt es für dieselben Ordner noch einen offenen Auftrag, darf kein zweiter starten (unabhängige Prüfung, F1).
/// `queued`: Aufträge derselben Reihe, sie laufen nacheinander.
fn open_job_problem(book: &Journal, plan: &JobPlan, queued: &[JobId]) -> Result<Option<String>> {
    let job = book.open_job_overlapping(plan, queued).map_err(archive_error)?;
    Ok(job.map(|job| {
        format!(
            "Für diese Ordner gibt es noch einen offenen Auftrag: „{}“. Setze ihn unter „Speicher“ fort oder verwirf \
             ihn, bevor ein neuer startet.",
            job.title
        )
    }))
}

/// Merkt die Aufträge als einen Plan und liefert, was der Dialog zeigt.
pub fn keep_plan(state: &AppState, mut jobs: Vec<Planned>) -> Result<PlanView> {
    let book = journal(state)?;
    for job in &mut jobs {
        match open_job_problem(&book, &job.plan, &[]) {
            Ok(Some(problem)) => job.plan.problems.push(problem),
            Ok(None) => {}
            Err(error) => job.plan.problems.push(error.to_string()),
        }
    }
    let token = state.archive.next_plan.fetch_add(1, Ordering::AcqRel) + 1;
    let parts: Vec<PlanPart> = jobs
        .iter()
        .map(|job| PlanPart {
            kind: job.plan.kind,
            project_id: job.plan.project_id,
            title: job.plan.title.clone(),
            source: job.source.display().to_string(),
            target: job.target.as_ref().map(|path| path.display().to_string()),
            files: count_u32(job.plan.files.len()),
            total_bytes: job.plan.total_bytes,
            copy_bytes: job.plan.copy_bytes,
            free_bytes: job.plan.free_bytes,
            existing: job.plan.existing,
            problems: job.plan.problems.clone(),
            notes: job.plan.notes.clone(),
            seconds: job.seconds.max(1.0).round() as u64,
        })
        .collect();
    let view = PlanView {
        token,
        problems: shared_space_problems(&jobs),
        files: parts.iter().map(|part| part.files).sum(),
        total_bytes: parts.iter().map(|part| part.total_bytes).sum(),
        seconds: jobs.iter().map(|job| job.seconds).sum::<f64>().max(1.0).round() as u64,
        parts,
    };
    let mut plans = lock(&state.archive.plans);
    plans.clear();
    plans.insert(token, jobs);
    Ok(view)
}

/// Jeder Auftrag prüft seinen Platz für sich. Zusammen können sie trotzdem zu viel sein.
fn shared_space_problems(jobs: &[Planned]) -> Vec<String> {
    let mut volumes: Vec<(&str, u64, u64, usize)> = Vec::new();
    for job in jobs {
        let (Some(volume), Some(free)) = (job.plan.target_volume.as_deref(), job.plan.free_bytes) else {
            continue;
        };
        match volumes.iter_mut().find(|entry| entry.0.eq_ignore_ascii_case(volume)) {
            Some(entry) => {
                entry.1 = entry.1.saturating_add(job.plan.copy_bytes);
                entry.2 = entry.2.min(free);
                entry.3 += 1;
            }
            None => volumes.push((volume, job.plan.copy_bytes, free, 1)),
        }
    }
    volumes
        .into_iter()
        .filter(|(_, wanted, free, count)| *count > 1 && wanted.saturating_add(FREE_RESERVE) > *free)
        .map(|(volume, wanted, free, _)| {
            let letter = WinFs::new().mount_of(volume).map_or_else(
                || "dem Ziellaufwerk".to_string(),
                |mount| mount.to_string_lossy().trim_end_matches('\\').to_string(),
            );
            format!(
                "Alle zusammen brauchen {} auf {letter}, frei sind {}. Nimm weniger auf einmal.",
                gb_text(wanted),
                gb_text(free)
            )
        })
        .collect()
}

fn count_u32(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// Name wie in der Oberfläche: eigener Anzeigename, sonst Objektname aus dem Katalog, sonst Ordnername.
pub fn project_name(state: &AppState, project_id: i64) -> String {
    let Ok(detail) = state.library.project(project_id) else {
        return String::new();
    };
    let card = detail.card;
    card.title
        .clone()
        .or_else(|| {
            state.catalog().and_then(|catalog| catalog.resolve(card.object_code.as_deref()?)).and_then(|object| object.name)
        })
        .unwrap_or(card.name)
}

/// Plant das Kopieren oder Verschieben eines ganzen Ordners oder ausgewählter Dateien daraus (`only`).
pub fn plan_transfer(
    roots: &[AllowedRoot],
    kind: JobKind,
    project_id: i64,
    source: PathBuf,
    target: PathBuf,
    title: String,
    only: Option<Vec<String>>,
) -> Result<Planned> {
    let request = TransferRequest {
        kind,
        project_id: Some(project_id),
        title,
        source_dir: source.clone(),
        target_dir: target.clone(),
        roots: roots.to_vec(),
        write_manifest: kind == JobKind::Move,
        only,
    };
    let plan = plan::plan_transfer(&WinFs::new(), &request).map_err(archive_error)?;
    let (source_rate, target_rate) = (rate(&source), rate(&target));
    let copy = plan.copy_bytes as f64;
    let compare = plan.total_bytes.saturating_sub(plan.copy_bytes) as f64;
    let seconds = copy / source_rate.min(target_rate) + copy / target_rate + compare / source_rate + compare / target_rate;
    Ok(Planned { plan, undo_of: None, source, target: Some(target), seconds })
}

fn plan_recycle(
    roots: Vec<AllowedRoot>,
    project_id: Option<i64>,
    title: String,
    items: Vec<RecycleItem>,
) -> Result<Planned> {
    let request = RecycleRequest { project_id, title, items, roots };
    let plan = plan::plan_recycle(&WinFs::new(), &request).map_err(archive_error)?;
    let source = request.items.first().map(|item| item.path.clone()).unwrap_or_default();
    let compare: f64 = request
        .items
        .iter()
        .filter_map(|item| item.twin.as_ref())
        .map(|twin| twin.range.1 as f64 / rate(&source) + twin.twin_range.1 as f64 / rate(&twin.path))
        .sum();
    let shown = source.parent().map(Path::to_path_buf).unwrap_or(source);
    let seconds = compare + 0.05 * request.items.len() as f64;
    Ok(Planned { plan, undo_of: None, source: shown, target: None, seconds })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveChoice {
    light_set_id: i64,
    /// Anderes Ziel als vorgeschlagen.
    target: Option<PathBuf>,
    rejected: RejectedChoice,
}

/// Was mit aussortierten Aufnahmen beim Archivieren passiert.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum RejectedChoice {
    Take,
    Recycle,
}

/// Plant das Archivieren eines oder mehrerer lights-Ordner.
#[tauri::command(async)]
pub fn plan_archive(state: State<'_, AppState>, items: Vec<ArchiveChoice>) -> Result<PlanView> {
    let roots = roots(&state)?;
    let offers = candidates::archive_offers(&state.library, &roots).map_err(archive_error)?;
    let mut jobs = Vec::new();
    for item in items {
        let offer = offers
            .iter()
            .find(|offer| offer.light_set_id == item.light_set_id)
            .ok_or_else(|| AppError::message("Dieser Ordner lässt sich gerade nicht archivieren"))?;
        let name = project_name(&state, offer.project_id);
        let target = item.target.unwrap_or_else(|| offer.target.clone());
        if offer.only_rejected {
            jobs.push(plan_rejected(&state, &roots, offer.project_id, &name, offer.light_set_id, target, item.rejected)?);
            continue;
        }
        let title = format!("{name}: Einzelaufnahmen archivieren");
        let beside = target.parent().map(|parent| parent.join(candidates::REJECTED_DIR));
        jobs.push(plan_transfer(&roots, JobKind::Move, offer.project_id, offer.source.clone(), target, title, None)?);
        if let Some(part) = &offer.rejected {
            let target = beside.unwrap_or_else(|| part.target.clone());
            jobs.push(plan_rejected(&state, &roots, offer.project_id, &name, part.light_set_id, target, item.rejected)?);
        }
    }
    if jobs.is_empty() {
        return Err(AppError::message("Nichts zum Archivieren gewählt"));
    }
    keep_plan(&state, jobs)
}

fn plan_rejected(
    state: &AppState,
    roots: &[AllowedRoot],
    project_id: i64,
    name: &str,
    light_set_id: i64,
    target: PathBuf,
    choice: RejectedChoice,
) -> Result<Planned> {
    let set = state
        .library
        .light_set_files()?
        .into_iter()
        .find(|set| set.light_set_id == light_set_id && set.rejected)
        .ok_or_else(|| AppError::message("Der Ordner mit den aussortierten Aufnahmen ist nicht mehr da"))?;
    match choice {
        RejectedChoice::Take => {
            let title = format!("{name}: Aussortierte mit ins Archiv");
            plan_transfer(roots, JobKind::Move, project_id, set.path, target, title, None)
        }
        RejectedChoice::Recycle => {
            let items =
                set.files.iter().map(|(file, _)| RecycleItem { path: set.path.join(file), twin: None }).collect();
            let title = format!("{name}: Aussortierte in den Papierkorb");
            plan_recycle(roots.to_vec(), Some(project_id), title, items)
        }
    }
}

/// Plant das Zurückholen eines Lights-Ordners aus dem Archiv (Kopie, das Archiv bleibt).
#[tauri::command(async)]
pub fn plan_restore(state: State<'_, AppState>, light_set_id: i64) -> Result<PlanView> {
    let roots = roots(&state)?;
    let offer = candidates::restore_offers(&state.library, &roots)
        .map_err(archive_error)?
        .into_iter()
        .find(|offer| offer.light_set_id == light_set_id)
        .ok_or_else(|| AppError::message("Dieser Ordner lässt sich gerade nicht zurückholen"))?;
    let title = format!("{}: Einzelaufnahmen zurückholen", project_name(&state, offer.project_id));
    let job = plan_transfer(&roots, JobKind::Copy, offer.project_id, offer.source, offer.target, title, None)?;
    keep_plan(&state, vec![job])
}

/// Plant das Aufräumen der gewählten Angebote. Alle müssen auf demselben Laufwerk liegen.
#[tauri::command(async)]
pub fn plan_cleanup(state: State<'_, AppState>, keys: Vec<String>) -> Result<PlanView> {
    let offers = lock(&state.archive.cleanup).clone();
    let chosen: Vec<&CleanupOffer> = offers.iter().filter(|offer| keys.contains(&offer.key)).collect();
    let Some(first) = chosen.first() else {
        return Err(AppError::message("Nichts zum Aufräumen gewählt"));
    };
    let project_id = if chosen.iter().all(|offer| offer.project_id == first.project_id) {
        Some(first.project_id)
    } else {
        None
    };
    let title = if chosen.len() == 1 {
        first.title.clone()
    } else {
        format!("Aufräumen: {} Posten", chosen.len())
    };
    let items = chosen.iter().flat_map(|offer| offer.request.items.iter().cloned()).collect();
    // Erlaubte Ordner frisch aus dem Index: Seit dem Suchen können Ordner in den Einstellungen entfernt worden sein.
    keep_plan(&state, vec![plan_recycle(roots(&state)?, project_id, title, items)?])
}

/// Eine Einzelaufnahme, wie der Index sie kennt.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LightName {
    file_name: String,
    size_bytes: u64,
}

impl LightName {
    pub fn into_key(self) -> (String, u64) {
        (self.file_name, self.size_bytes)
    }
}

/// Plant das Aussortieren (`out`) oder Zurücklegen einzelner Aufnahmen eines Projekts: je Ordner, in dem eine
/// erreichbare Kopie liegt, ein Auftrag.
#[tauri::command(async)]
pub fn plan_sort(state: State<'_, AppState>, project_id: i64, lights: Vec<LightName>, out: bool) -> Result<PlanView> {
    let lights: Vec<(String, u64)> = lights.into_iter().map(LightName::into_key).collect();
    let jobs = sort_jobs(&state, project_id, &lights, out)?;
    keep_plan(&state, jobs)
}

fn sort_jobs(state: &AppState, project_id: i64, lights: &[(String, u64)], out: bool) -> Result<Vec<Planned>> {
    let count = if lights.len() == 1 { "1 Aufnahme".to_string() } else { format!("{} Aufnahmen", lights.len()) };
    let title = format!(
        "{}: {count} {}",
        project_name(state, project_id),
        if out { "aussortieren" } else { "zurücklegen" }
    );
    let requests = candidates::sort_requests(&state.library, &roots(state)?, project_id, lights, out, &title)
        .map_err(archive_error)?;
    if requests.is_empty() {
        return Err(AppError::message("Keine dieser Aufnahmen ist gerade erreichbar"));
    }
    requests
        .into_iter()
        .map(|request| {
            let plan = plan::plan_sort(&WinFs::new(), &request).map_err(archive_error)?;
            let seconds = 0.02 * plan.files.len() as f64;
            Ok(Planned { plan, undo_of: None, source: request.source_dir, target: Some(request.target_dir), seconds })
        })
        .collect()
}

/// Macht ein Aussortieren oder Zurücklegen rückgängig und startet sofort, denn es wird nur zurückbenannt. Lagen die
/// Aufnahmen auf mehreren Laufwerken, waren das mehrere Aufträge desselben Zeitpunkts: Dann alle.
#[tauri::command(async)]
pub fn undo_job(app: AppHandle, state: State<'_, AppState>, id: JobId) -> Result<Vec<JobId>> {
    let book = journal(&state)?;
    let first = book.job(id).map_err(archive_error)?;
    let summaries = book.summaries(false, 1000).map_err(archive_error)?;
    let together: Vec<&Job> = summaries
        .iter()
        .filter(|entry| {
            entry.job.kind == JobKind::Sort
                && entry.job.state == JobState::Done
                && entry.job.created_ms == first.created_ms
                && entry.undone_by.is_none()
                && entry.done_files > 0
        })
        .map(|entry| &entry.job)
        .collect();
    if !together.iter().any(|job| job.id == id) {
        return Err(AppError::message("Dieser Auftrag lässt sich nicht rückgängig machen"));
    }
    let roots = roots(&state)?;
    let fs = WinFs::new();
    let mut jobs = Vec::new();
    for job in together {
        let files: Vec<String> = book
            .files(job.id)
            .map_err(archive_error)?
            .into_iter()
            .filter(|file| file.state == FileState::Moved)
            .map(|file| file.rel_path)
            .collect();
        let (Some(mount), Some(target)) = (fs.mount_of(&job.source_volume), job.target_dir.as_deref()) else {
            return Err(AppError::message(format!("Das Laufwerk für „{}“ ist nicht erreichbar", job.title)));
        };
        let name = job.title.split(": ").next().unwrap_or_default();
        let request = plan::SortRequest {
            project_id: job.project_id,
            title: format!("{name}: {} wieder rückgängig", if sorted_out(target) { "Aussortieren" } else { "Zurücklegen" }),
            source_dir: below(&mount, target),
            target_dir: below(&mount, &job.source_dir),
            files,
            roots: roots.clone(),
        };
        let plan = plan::plan_sort(&fs, &request).map_err(archive_error)?;
        if !plan.is_ready() {
            return Err(AppError::message(plan.problems.join(" ")));
        }
        let (source, target) = (request.source_dir, Some(request.target_dir));
        jobs.push(Planned { plan, undo_of: Some(job.id), source, target, seconds: 1.0 });
    }
    claim(&state)?;
    launch(app, &state, jobs)
}

/// Ob ein Auftrag mit diesem Ziel aussortiert hat. Sonst hat er zurückgelegt.
fn sorted_out(target_dir: &str) -> bool {
    target_dir.rsplit(['\\', '/']).next().is_some_and(|name| name.eq_ignore_ascii_case(candidates::REJECTED_DIR))
}

/// Pfad relativ zum Laufwerk unter seinem Einhängepunkt.
fn below(mount: &Path, rel: &str) -> PathBuf {
    rel.split(['\\', '/']).filter(|part| !part.is_empty()).fold(mount.to_path_buf(), |path, part| path.join(part))
}

/// Startet die Aufträge eines Plans nacheinander im Hintergrund. Meldet `archiv-fortschritt`, nach jedem Auftrag
/// `archiv-auftrag` und am Ende der Reihe `archiv-ende`.
#[tauri::command(async)]
pub fn start_job(app: AppHandle, state: State<'_, AppState>, token: u64) -> Result<Vec<JobId>> {
    // Erst anmelden, dann den Plan nehmen: Scheitert das Anmelden, bleibt der Plan gültig.
    claim(&state)?;
    let Some(jobs) = lock(&state.archive.plans).remove(&token) else {
        give_up(&app, &state);
        return Err(AppError::message("Der Plan ist nicht mehr aktuell, bitte neu planen"));
    };
    launch(app, &state, jobs)
}

/// Legt die Aufträge an und startet die Reihe. Der Schalter `running` ist schon gesetzt und wird bei Fehlern gelöst.
fn launch(app: AppHandle, state: &AppState, jobs: Vec<Planned>) -> Result<Vec<JobId>> {
    let created = create_jobs(state, &jobs);
    match created {
        Ok(ids) => {
            spawn(app, state, ids.clone(), Mode::Run);
            Ok(ids)
        }
        Err(error) => {
            give_up(&app, state);
            Err(error)
        }
    }
}

/// Legt alle Aufträge mit demselben Zeitpunkt an, daran erkennt „Rückgängig“ später, was zusammengehört. Scheitert
/// einer, werden die schon angelegten verworfen: Auf der Platte ist noch nichts passiert.
fn create_jobs(state: &AppState, jobs: &[Planned]) -> Result<Vec<JobId>> {
    let mut problems: Vec<String> = shared_space_problems(jobs);
    problems.extend(jobs.iter().flat_map(|job| job.plan.problems.iter().cloned()));
    if !problems.is_empty() {
        return Err(AppError::message(problems.join(" ")));
    }
    let mut book = journal(state)?;
    let now = now_ms();
    let mut ids = Vec::with_capacity(jobs.len());
    for job in jobs {
        let added = open_job_problem(&book, &job.plan, &ids).and_then(|problem| match problem {
            Some(problem) => Err(AppError::message(problem)),
            None => match job.undo_of {
                Some(undone) => book.create_undo_job(&job.plan, undone, now),
                None => book.create_job(&job.plan, now),
            }
            .map_err(archive_error),
        });
        match added {
            Ok(id) => ids.push(id),
            Err(error) => {
                for id in ids {
                    book.set_state(id, JobState::Cancelled, Some("Nicht gestartet."), now).map_err(archive_error)?;
                }
                return Err(error);
            }
        }
    }
    Ok(ids)
}

/// Setzt pausierte, unterbrochene oder noch nicht begonnene Aufträge nacheinander fort.
#[tauri::command(async)]
pub fn resume_jobs(app: AppHandle, state: State<'_, AppState>, ids: Vec<JobId>) -> Result<()> {
    claim(&state)?;
    let ready = journal(&state).and_then(|mut book| {
        for id in &ids {
            rebind_import(&mut book, *id)?;
        }
        Ok(())
    });
    if let Err(error) = ready {
        give_up(&app, &state);
        return Err(error);
    }
    spawn(app, &state, ids, Mode::Run);
    Ok(())
}

/// Windows gibt einem Teleskop bei jedem Anschließen eine neue Kennung, ein unterbrochener Import muss sie übernehmen.
/// Infrage kommt nur ein Gerät mit demselben Aufnahmeordner: Ein DWARF setzt keinen Import vom Seestar fort.
fn rebind_import(book: &mut Journal, id: JobId) -> Result<()> {
    let job = book.job(id).map_err(archive_error)?;
    if job.kind != JobKind::Import
        || job.state == JobState::Cancelling
        || WinFs::new().mount_of(&job.source_volume).is_some()
    {
        return Ok(());
    }
    let works = first_folder(&job.source_dir);
    let mut devices = crate::importing::devices();
    devices.retain(|device| device.kind.works().eq_ignore_ascii_case(works));
    match devices.as_slice() {
        [device] => book.rebind_source(id, &device.volume).map_err(archive_error),
        [] => Err(AppError::message("Schließe das Teleskop per USB an und setze den Auftrag dann fort")),
        _ => Err(AppError::message("Mehrere Teleskope sind angeschlossen. Lass nur das dran, von dem der Auftrag holt")),
    }
}

/// Oberster Ordner eines Pfads relativ zum Laufwerk, `MyWorks` bei `MyWorks\IC 63_sub`.
fn first_folder(source_dir: &str) -> &str {
    source_dir.split(['\\', '/']).find(|part| !part.is_empty()).unwrap_or("")
}

/// Verwirft Aufträge, die noch nichts gelöscht haben: entfernt ihre Kopien am Ziel oder legt Aussortiertes zurück.
#[tauri::command(async)]
pub fn discard_jobs(app: AppHandle, state: State<'_, AppState>, ids: Vec<JobId>) -> Result<()> {
    claim(&state)?;
    spawn(app, &state, ids, Mode::Discard);
    Ok(())
}

/// Konflikte auslassen und weitermachen.
#[tauri::command(async)]
pub fn skip_conflicts(app: AppHandle, state: State<'_, AppState>, id: JobId) -> Result<()> {
    claim(&state)?;
    if let Err(error) = journal(&state).and_then(|mut book| run::skip_conflicts(&mut book, id, now_ms()).map_err(archive_error)) {
        give_up(&app, &state);
        return Err(error);
    }
    spawn(app, &state, vec![id], Mode::Run);
    Ok(())
}

#[tauri::command]
pub fn cancel_job(state: State<'_, AppState>) {
    state.archive.cancel.store(true, Ordering::Release);
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobsView {
    /// Nicht abgeschlossene Aufträge, neueste zuerst.
    open: Vec<JobSummary>,
    /// Die letzten abgeschlossenen.
    history: Vec<JobSummary>,
    running: bool,
    progress: Option<QueueProgress>,
}

#[tauri::command(async)]
pub fn job_list(state: State<'_, AppState>) -> Result<JobsView> {
    let book = journal(&state)?;
    // Offene Aufträge immer alle, auch sehr alte: Sie sperren ihre Ordner, also muss man sie sehen.
    let open = book.summaries(true, 1000).map_err(archive_error)?;
    let history: Vec<JobSummary> = book
        .summaries(false, 100)
        .map_err(archive_error)?
        .into_iter()
        .filter(|summary| matches!(summary.job.state, JobState::Done | JobState::Cancelled))
        .collect();
    Ok(JobsView {
        open,
        history,
        running: state.archive.running.load(Ordering::Acquire),
        progress: lock(&state.archive.progress).clone(),
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobFileView {
    rel_path: String,
    size: u64,
    state: FileState,
    message: Option<String>,
}

/// Dateien eines Auftrags, auffällige (mit Meldung) zuerst.
#[tauri::command(async)]
pub fn job_files(state: State<'_, AppState>, id: JobId) -> Result<Vec<JobFileView>> {
    let mut files: Vec<JobFileView> = journal(&state)?
        .files(id)
        .map_err(archive_error)?
        .into_iter()
        .map(|file| JobFileView { rel_path: file.rel_path, size: file.stamp.size, state: file.state, message: file.message })
        .collect();
    files.sort_by_key(|file| file.message.is_none());
    Ok(files)
}

/// Meldet eine Auftragsreihe als laufend an. Nie zusammen mit dem Einlesen: erst den eigenen Schalter setzen, dann den
/// anderen prüfen (wie `commands::begin_scan`). Eine Qualitätsmessung macht Platz und läuft danach weiter.
fn claim(state: &AppState) -> Result<()> {
    if state.archive.running.swap(true, Ordering::SeqCst) {
        return Err(AppError::message("Es läuft schon ein Auftrag"));
    }
    let started = Instant::now();
    while state.scan.running.load(Ordering::SeqCst) {
        if started.elapsed() > SCAN_PATIENCE {
            release(state);
            return Err(AppError::message("Bitte warte, bis das Einlesen fertig ist"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if !crate::quality::make_room(state) {
        release(state);
        return Err(AppError::message("Die Qualitätsmessung ließ sich nicht anhalten, versuch es gleich noch einmal"));
    }
    state.archive.cancel.store(false, Ordering::Release);
    Ok(())
}

fn release(state: &AppState) {
    state.archive.running.store(false, Ordering::SeqCst);
}

/// Meldet eine Reihe wieder ab, die doch nicht startet. Nach einer echten Reihe liest die App neu ein, hier nur, wenn der
/// Nutzer es inzwischen verlangt hat. Sonst muss eine Messung, die schon Platz gemacht hat, von hier aus weitergehen.
fn give_up(app: &AppHandle, state: &AppState) {
    release(state);
    let wanted = state.scan.force_next.load(Ordering::SeqCst);
    if wanted && crate::commands::begin_scan(app, false) == crate::commands::ScanStart::Started {
        return;
    }
    crate::quality::after_scan(app);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Run,
    Discard,
}

/// Fortschritt des laufenden Auftrags und seine Stelle in der Reihe.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueProgress {
    #[serde(flatten)]
    progress: Progress,
    kind: JobKind,
    title: String,
    /// Der wievielte Auftrag, ab 1.
    position: u32,
    queued: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct JobEnd {
    id: JobId,
    title: String,
    kind: Option<JobKind>,
    project_id: Option<i64>,
    state: Option<JobState>,
    /// Dateien in `Skipped` oder `Kept` (ausgelassen oder liegen geblieben).
    left: u32,
    message: Option<String>,
    error: Option<String>,
    /// Der Auftrag ist fertig, aber der Index ließ sich nicht nachführen.
    warning: Option<String>,
}

impl JobEnd {
    /// Nach einem fertigen Auftrag geht es weiter, auch wenn er auf eine Entscheidung wartet oder wegen eines anderen
    /// nicht starten durfte. Hat er angehalten (Laufwerk weg, Platte voll), träfe das die nächsten meist auch.
    fn lets_next_run(&self) -> bool {
        self.error.is_none()
            && matches!(
                self.state,
                Some(JobState::Done | JobState::Conflict | JobState::Cancelled | JobState::Planned)
            )
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct QueueEnd {
    results: Vec<JobEnd>,
    /// Aufträge, die nicht mehr begonnen wurden, weil einer angehalten hat.
    waiting: u32,
}

fn spawn(app: AppHandle, state: &AppState, ids: Vec<JobId>, mode: Mode) {
    let index = state.library.path().to_path_buf();
    let cancel = Arc::clone(&state.archive.cancel);
    std::thread::spawn(move || {
        let _awake = StayAwake::new();
        let queued = count_u32(ids.len());
        let mut results: Vec<JobEnd> = Vec::with_capacity(ids.len());
        let mut waiting = 0;
        for (at, id) in ids.iter().enumerate() {
            let end = run_one(&app, &index, *id, mode, &cancel, (count_u32(at + 1), queued));
            let (cancelled, go_on) = (cancel.load(Ordering::Acquire), end.lets_next_run());
            let _ = app.emit("archiv-auftrag", &end);
            results.push(end);
            let rest = &ids[at + 1..];
            if mode == Mode::Run && cancelled {
                cancel_rest(&index, rest);
                break;
            }
            if !go_on {
                waiting = count_u32(rest.len());
                break;
            }
        }
        let state = app.state::<AppState>();
        *lock(&state.archive.progress) = None;
        release(&state);
        let _ = app.emit("archiv-ende", QueueEnd { results, waiting });
        let _ = crate::commands::begin_scan(&app, false);
    });
}

fn run_one(
    app: &AppHandle,
    index: &Path,
    id: JobId,
    mode: Mode,
    cancel: &AtomicBool,
    place: (u32, u32),
) -> JobEnd {
    // Auch nach einer Panik muss der Schalter zurück, sonst sperrt er Einlesen und neue Aufträge bis zum Neustart.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(app, index, id, mode, cancel, place)))
        .unwrap_or_else(|_| Err("Interner Fehler im Auftrag. Er ist angehalten und lässt sich fortsetzen.".into()));
    let (job, left) = match Journal::open(index) {
        Ok(book) => {
            let job = book.job(id).ok();
            let left = book.files(id).ok().map_or(0, |files| left_files(&files));
            (job, left)
        }
        Err(_) => (None, 0),
    };
    let warning = match (&result, &job) {
        (Ok(state), Some(job)) if should_link_target(job.kind, *state) => link_target(&app.state::<AppState>(), job)
            .err()
            .map(|error| format!("Der Ordner wurde nicht mit dem Projekt verknüpft: {error}")),
        _ => None,
    };
    let (state, error) = match result {
        Ok(state) => (Some(state), None),
        Err(error) => (None, Some(error)),
    };
    let (title, kind, project_id, message) = match job {
        Some(job) => (job.title, Some(job.kind), job.project_id, job.message),
        None => (String::new(), None, None, None),
    };
    JobEnd { id, title, kind, project_id, state, left, message, error, warning }
}

/// Dateien eines Auftrags, die ausgelassen wurden oder liegen geblieben sind (`Skipped` oder `Kept`).
fn left_files(files: &[JobFile]) -> u32 {
    count_u32(files.iter().filter(|file| matches!(file.state, FileState::Skipped | FileState::Kept)).count())
}

/// Ob nach diesem Endzustand der Zielordner mit dem Projekt verknüpft wird. Beim Zurückholen und beim Import
/// bleiben geprüfte Aufnahmen auch nach Abbruch, Pause oder Konflikt liegen; beim Archivieren nur nach `Done`.
fn should_link_target(kind: JobKind, state: JobState) -> bool {
    match kind {
        JobKind::Move => state == JobState::Done,
        JobKind::Copy | JobKind::Import => matches!(
            state,
            JobState::Done | JobState::Paused | JobState::Conflict | JobState::Cancelled | JobState::Cancelling
        ),
        JobKind::Recycle | JobKind::Sort => false,
    }
}

fn work(
    app: &AppHandle,
    index: &Path,
    id: JobId,
    mode: Mode,
    cancel: &AtomicBool,
    (position, queued): (u32, u32),
) -> std::result::Result<JobState, String> {
    let text = |error: astro_archive::ArchiveError| error.to_string();
    let fs = WinFs::new();
    let mut book = Journal::open(index).map_err(text)?;
    let now = now_ms;
    let job = book.job(id).map_err(text)?;
    let mut last = Instant::now().checked_sub(Duration::from_secs(1)).unwrap_or_else(Instant::now);
    let mut last_key = (JobState::Planned, u32::MAX);
    let mut report = |progress: &Progress| {
        let key = (progress.state, progress.files_done);
        // Umbenennen schafft Tausende Dateien je Sekunde: Dann reicht ein Zwischenstand alle 50 ms.
        let pause = Duration::from_millis(if key == last_key { 200 } else { 50 });
        if last.elapsed() < pause && key.0 == last_key.0 {
            return;
        }
        last = Instant::now();
        last_key = key;
        let progress =
            QueueProgress { progress: progress.clone(), kind: job.kind, title: job.title.clone(), position, queued };
        *lock(&app.state::<AppState>().archive.progress) = Some(progress.clone());
        let _ = app.emit("archiv-fortschritt", progress);
    };
    match mode {
        Mode::Run => {
            // In einer Reihe kann ein früherer Auftrag offen geblieben sein, der dieselben Ordner betrifft.
            if job.state == JobState::Planned
                && let Some(other) = book.started_job_overlapping(id).map_err(text)?
            {
                let message = format!("Wartet, bis „{}“ abgeschlossen ist. Beide betreffen dieselben Ordner.", other.title);
                book.set_state(id, JobState::Planned, Some(&message), now()).map_err(text)?;
                return Ok(JobState::Planned);
            }
            run::run_job(&fs, &mut book, id, cancel, &now, &mut report).map_err(text)
        }
        Mode::Discard if job.state == JobState::Planned => {
            let message = "Verworfen, bevor etwas passiert ist.";
            book.set_state(id, JobState::Cancelled, Some(message), now()).map_err(text)?;
            Ok(JobState::Cancelled)
        }
        Mode::Discard => {
            report(&Progress::cancelling(id));
            run::discard_job(&fs, &mut book, id, &now).map_err(text)
        }
    }
}

/// Nach „Abbrechen“ bleibt der Rest der Reihe unangetastet und verschwindet aus den offenen Aufträgen.
fn cancel_rest(index: &Path, ids: &[JobId]) {
    let cancelled = Journal::open(index).and_then(|mut book| {
        for id in ids {
            if book.job(*id)?.state == JobState::Planned {
                book.set_state(*id, JobState::Cancelled, Some("Nicht gestartet, weil du abgebrochen hast."), now_ms())?;
            }
        }
        Ok(())
    });
    if let Err(error) = cancelled {
        eprintln!("Restliche Aufträge nicht verworfen: {error}");
    }
}

/// Liegt das Ziel eines Auftrags in einem eingerichteten Ordner (Archiv oder Bibliothek) und existiert dort jetzt,
/// wird der Projektordner mit dem Projekt verknüpft, damit das Einlesen ihn nicht für ein anderes oder neues Projekt
/// hält.
fn link_target(state: &AppState, job: &Job) -> std::result::Result<(), String> {
    let (Some(project_id), Some(volume), Some(dir)) = (job.project_id, &job.target_volume, &job.target_dir) else {
        return Ok(());
    };
    let Some(mount) = WinFs::new().mount_of(volume) else {
        return Ok(());
    };
    let target = below(&mount, dir);
    if !target.is_dir() {
        return Ok(());
    }
    let target_text = target.to_string_lossy().to_lowercase();
    for root in state.library.roots().map_err(|error| error.to_string())? {
        let root_text = root.path.to_string_lossy().trim_end_matches('\\').to_lowercase();
        let Some(rest) = target_text.strip_prefix(&format!("{root_text}\\")) else {
            continue;
        };
        let depth = rest.split('\\').filter(|part| !part.is_empty()).count();
        if depth == 0 {
            continue;
        }
        let Some(folder) = target.iter().rev().nth(depth - 1) else {
            continue;
        };
        let folder = folder.to_string_lossy();
        match root.role {
            RootRole::Archive => {
                state
                    .library
                    .link_archive_folder(project_id, root.id, &folder)
                    .map_err(|error| error.to_string())?;
            }
            RootRole::Library => {
                state
                    .library
                    .link_library_folder(project_id, root.id, &folder)
                    .map_err(|error| error.to_string())?;
            }
        }
        return Ok(());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(volume: &str, copy_bytes: u64, free: u64) -> Planned {
        let plan = JobPlan {
            kind: JobKind::Move,
            project_id: None,
            title: String::new(),
            source_volume: "E".into(),
            source_dir: String::new(),
            target_volume: Some(volume.into()),
            target_dir: Some(String::new()),
            write_manifest: false,
            files: Vec::new(),
            total_bytes: copy_bytes,
            copy_bytes,
            free_bytes: Some(free),
            existing: 0,
            problems: Vec::new(),
            notes: Vec::new(),
        };
        Planned { plan, undo_of: None, source: PathBuf::new(), target: None, seconds: 1.0 }
    }

    #[test]
    fn undo_titles_tell_sorting_out_from_putting_back() {
        assert_eq!(first_folder(r"MyWorks\IC 63_sub"), "MyWorks");
        assert_eq!(first_folder(r"\Astronomy\DWARF_RAW\DWARF_RAW_TELE_M 31"), "Astronomy");
        assert_eq!(first_folder(""), "");
        assert!(sorted_out(r"Astrofotos\Orion\aussortiert"));
        assert!(sorted_out("Astrofotos/Orion/Aussortiert"));
        assert!(!sorted_out(r"Astrofotos\Orion\lights"));
        assert!(!sorted_out(r"aussortiert\lights"));
    }

    #[test]
    fn several_jobs_must_fit_on_the_target_together() {
        let gb = 1u64 << 30;
        assert!(shared_space_problems(&[job("D", 40 * gb, 100 * gb), job("d", 50 * gb, 100 * gb)]).is_empty());
        let problems = shared_space_problems(&[job("D", 60 * gb, 100 * gb), job("d", 50 * gb, 100 * gb)]);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("110,00 GB") && problems[0].contains("100,00 GB"), "{problems:?}");
        // Verschiedene Laufwerke zählen getrennt, und einer allein hat seinen Platz schon beim Planen geprüft.
        assert!(shared_space_problems(&[job("D", 60 * gb, 100 * gb), job("E", 50 * gb, 100 * gb)]).is_empty());
        assert!(shared_space_problems(&[job("D", 110 * gb, 100 * gb)]).is_empty());
    }

    fn job_file(seq: u32, state: FileState) -> JobFile {
        JobFile {
            seq,
            rel_path: format!("light_{seq}.fit"),
            stamp: astro_archive::FileStamp { size: 100, modified: 0, changed: 0, file_id: u128::from(seq) },
            hash: None,
            dst_file_id: None,
            dst_stamp: None,
            twin: None,
            state,
            message: None,
        }
    }

    #[test]
    fn left_files_counts_only_skipped_and_kept() {
        assert_eq!(left_files(&[]), 0);

        let all: Vec<JobFile> =
            FileState::ALL.iter().enumerate().map(|(i, &state)| job_file(i as u32, state)).collect();
        assert_eq!(left_files(&all), 2);

        let none_left = [
            job_file(0, FileState::Verified),
            job_file(1, FileState::Same),
            job_file(2, FileState::Conflict),
            job_file(3, FileState::Deleted),
            job_file(4, FileState::Moved),
        ];
        assert_eq!(left_files(&none_left), 0);

        let mixed = [
            job_file(0, FileState::Skipped),
            job_file(1, FileState::Kept),
            job_file(2, FileState::Verified),
            job_file(3, FileState::Skipped),
            job_file(4, FileState::Kept),
        ];
        assert_eq!(left_files(&mixed), 4);
    }

    #[test]
    fn link_decision_matches_job_kind_and_end_state() {
        for &state in JobState::ALL {
            assert_eq!(should_link_target(JobKind::Move, state), state == JobState::Done, "Move/{state:?}");
            assert!(!should_link_target(JobKind::Sort, state), "Sort/{state:?}");
            assert!(!should_link_target(JobKind::Recycle, state), "Recycle/{state:?}");

            let expected_copy = matches!(
                state,
                JobState::Done | JobState::Paused | JobState::Conflict | JobState::Cancelled | JobState::Cancelling
            );
            assert_eq!(should_link_target(JobKind::Copy, state), expected_copy, "Copy/{state:?}");
            assert_eq!(should_link_target(JobKind::Import, state), expected_copy, "Import/{state:?}");
        }
    }
}
