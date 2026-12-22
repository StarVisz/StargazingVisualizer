//! Ordner einlesen und den Index abgleichen.

use crate::db::{
    finalize_project, is_rejected_in_project, join_rel_path, load_project_rejected_lights,
    load_rejected_lights, mean_sky_position, most_common_object, parse_image_role, parse_link_source,
    parse_root_role, refresh_project_match_summary, u64_to_i64,
};
use crate::files::{SOLVE_DONE, SOLVE_PENDING, system_time_to_ms};
use crate::model::{
    FolderKind, ImageRole, LinkSource, MergedProject, RootRole, ScanIssue, ScanPhase, ScanProgress,
    ScanReport,
};
use crate::rules::{self, MatchInfo};
use crate::{IndexError, Library, memory, merge, volume};
use astro_fits::{Header, Layout, raster_size};
use astro_sky::Wcs;
use rayon::prelude::*;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

const MAX_WALK_DEPTH: u32 = 6;

#[derive(Debug, Clone)]
pub struct ScanOptions {
    /// Ordner in der Bibliothek, die keine Projekte sind (ohne Beachtung der Groß-/Kleinschreibung).
    pub excluded: Vec<String>,
    /// Auch unveränderte Dateien neu lesen.
    pub force: bool,
}

impl Default for ScanOptions {
    fn default() -> Self {
        ScanOptions { excluded: vec!["Overlays".into(), "presets".into()], force: false }
    }
}

impl Library {
    /// Gleicht den Index mit den eingerichteten Ordnern ab. Liest nur, ändert nie etwas auf der Platte.
    /// `progress` wird höchstens alle 50 ms aufgerufen, dazu einmal je Phase am Anfang und am Ende.
    pub fn scan(
        &self,
        options: &ScanOptions,
        progress: &(dyn Fn(ScanProgress) + Sync),
        cancel: &AtomicBool,
    ) -> Result<ScanReport, IndexError> {
        let started = Instant::now();
        let scan_started_ms = system_time_to_ms(Ok(SystemTime::now())).max(1);
        let mut conn = self.connect()?;
        let mut report = ScanReport::default();
        let headers_read = AtomicU32::new(0);
        let reporter = ProgressReporter::new(progress);

        if is_cancelled(cancel) {
            return finish_scan(&conn, started, &headers_read, report, true);
        }

        // 1. Erreichbarkeit prüfen und Online-Wurzeln sammeln.
        let online_roots = check_roots(&mut conn, &mut report, cancel)?;
        if is_cancelled(cancel) {
            return finish_scan(&conn, started, &headers_read, report, true);
        }

        // 2. Direkte Unterordner und Dateibaum bis Tiefe 6 auflisten.
        reporter.phase_start(ScanPhase::Listing, online_roots.len() as u64);
        let mut library_locations: Vec<ScannedLocation> = Vec::new();
        let mut archive_locations: Vec<ScannedLocation> = Vec::new();
        let mut listed_meta: HashMap<i64, RootListingMeta> = HashMap::new();
        let mut unread_paths: BTreeSet<PathBuf> = BTreeSet::new();
        let mut listed_roots: u64 = 0;

        for root in &online_roots {
            if is_cancelled(cancel) {
                report.unread = unread_paths.into_iter().collect();
                return finish_scan(&conn, started, &headers_read, report, true);
            }
            let listed = list_root_locations(root, options, &mut report.issues, cancel);
            for path in listed.unread_paths {
                unread_paths.insert(path);
            }
            for loc in &listed.locations {
                for rel in &loc.unread {
                    unread_paths.insert(join_rel_path(&loc.root_path, &loc.folder, rel));
                }
            }
            listed_meta.insert(
                root.id,
                RootListingMeta { complete: listed.complete, skipped_folders: listed.skipped_folders },
            );
            match root.role {
                RootRole::Library => library_locations.extend(listed.locations),
                RootRole::Archive => archive_locations.extend(listed.locations),
            }
            listed_roots += 1;
            reporter.tick(
                ScanPhase::Listing,
                &root.path.to_string_lossy(),
                listed_roots,
                online_roots.len() as u64,
            );
        }
        report.unread = unread_paths.into_iter().collect();
        reporter.phase_end(ScanPhase::Listing, listed_roots, online_roots.len() as u64);
        if is_cancelled(cancel) {
            return finish_scan(&conn, started, &headers_read, report, true);
        }

        // 3. Projekte und Umbenennungen in Bibliotheks-Wurzeln abgleichen.
        let mut changed_projects: HashSet<i64> = HashSet::new();
        let resolved_library = reconcile_library_locations(
            &mut conn,
            &online_roots,
            &listed_meta,
            library_locations,
            &mut changed_projects,
            cancel,
        )?;
        if is_cancelled(cancel) {
            return finish_scan(&conn, started, &headers_read, report, true);
        }

        // 4. Bilder in Bibliotheks-Orten einlesen.
        let total_images: u64 = resolved_library.iter().map(|loc| count_location_images(&loc.scanned)).sum();
        reporter.phase_start(ScanPhase::Images, total_images);
        let done_images = AtomicU64::new(0);

        for loc in &resolved_library {
            if is_cancelled(cancel) {
                return finish_scan(&conn, started, &headers_read, report, true);
            }
            let ctx = ImageScanCtx {
                phase: ScanPhase::Images,
                options,
                reporter: &reporter,
                cancel,
                headers_read: &headers_read,
                done: &done_images,
                total: total_images,
                issues: &mut report.issues,
            };
            if scan_location_images(&mut conn, loc.location_id, &loc.scanned, true, ctx)? {
                changed_projects.insert(loc.project_id);
            }
        }
        reporter.phase_end(ScanPhase::Images, done_images.load(Ordering::Relaxed), total_images);
        if is_cancelled(cancel) {
            return finish_scan(&conn, started, &headers_read, report, true);
        }

        // 5. & 6. Einzelaufnahmen in Bibliothek und Archiv einlesen, Archive zuordnen und Archivbilder erfassen.

        let total_lights: u64 =
            resolved_library.iter().map(|loc| count_location_lights(&loc.scanned)).sum::<u64>()
                + archive_locations.iter().map(count_location_lights).sum::<u64>()
                + archive_locations.iter().map(count_location_images).sum::<u64>();
        reporter.phase_start(ScanPhase::Lights, total_lights);
        let done_lights = AtomicU64::new(0);
        let mut site_cache: HashMap<(i32, i32), i64> = HashMap::new();
        let has_archives = !archive_locations.is_empty();

        for loc in &resolved_library {
            if is_cancelled(cancel) {
                return finish_scan(&conn, started, &headers_read, report, true);
            }
            let ctx = LightScanCtx {
                options,
                reporter: &reporter,
                cancel,
                headers_read: &headers_read,
                done_lights: &done_lights,
                total_lights,
                scan_started_ms,
                site_cache: &mut site_cache,
                new_lights: &mut report.new_lights,
                issues: &mut report.issues,
            };
            let need_match_summary = has_archives
                && (changed_projects.contains(&loc.project_id)
                    || project_lacks_summary(&conn, loc.project_id)?);
            scan_library_lights(&mut conn, loc, need_match_summary, ctx)?;
        }
        if is_cancelled(cancel) {
            return finish_scan(&conn, started, &headers_read, report, true);
        }

        // Fehlende Archivordner auf erreichbaren Archiv-Wurzeln als fehlend markieren.
        mark_missing_archive_locations(&mut conn, &online_roots, &listed_meta, &archive_locations)?;

        {
            let tx = conn.transaction()?;
            let reunited = merge::reunite_linked(&tx)?;
            for merged in &reunited {
                refresh_project_match_summary(&tx, merged.into)?;
            }
            tx.commit()?;
            report.merged.extend(reunited);
        }

        for archive in &archive_locations {
            if is_cancelled(cancel) {
                return finish_scan(&conn, started, &headers_read, report, true);
            }
            let ctx = LightScanCtx {
                options,
                reporter: &reporter,
                cancel,
                headers_read: &headers_read,
                done_lights: &done_lights,
                total_lights,
                scan_started_ms,
                site_cache: &mut site_cache,
                new_lights: &mut report.new_lights,
                issues: &mut report.issues,
            };
            report.merged.extend(scan_archive_location(&mut conn, archive, ctx)?);
        }
        reporter.phase_end(ScanPhase::Lights, done_lights.load(Ordering::Relaxed), total_lights);
        if is_cancelled(cancel) {
            return finish_scan(&conn, started, &headers_read, report, true);
        }

        // Gemerkte Angaben aus früher entfernten Wurzeln zurückgeben, sobald der Ordner wieder da ist.
        {
            let tx = conn.transaction()?;
            let recalled = memory::recall(&tx)?;
            tx.commit()?;
            report.merged.extend(recalled);
        }

        // 7. Abschluss je Projekt (nur Projekte mit mindestens einem erreichbaren Ort).
        let online_projects = load_online_projects(&conn)?;
        let total_projects = online_projects.len() as u64;
        reporter.phase_start(ScanPhase::Finishing, total_projects);
        let mut done_projects: u64 = 0;

        for (project_id, project_name) in online_projects {
            if is_cancelled(cancel) {
                return finish_scan(&conn, started, &headers_read, report, true);
            }
            let tx = conn.transaction()?;
            finalize_project(&tx, project_id)?;
            tx.commit()?;
            done_projects += 1;
            reporter.tick(ScanPhase::Finishing, &project_name, done_projects, total_projects);
        }
        reporter.phase_end(ScanPhase::Finishing, done_projects, total_projects);
        if is_cancelled(cancel) {
            return finish_scan(&conn, started, &headers_read, report, true);
        }

        // Vollständiger Scan: neue Wurzeln als eingelesen markieren, fehlende Orte annehmen und abgeschlossene
        // Projekte prüfen.
        let tx = conn.transaction()?;
        {
            let mut mark_scanned =
                tx.prepare("UPDATE root SET scanned_ms = ?1 WHERE id = ?2 AND scanned_ms IS NULL")?;
            for root in &online_roots {
                if root.is_initial {
                    mark_scanned.execute(params![scan_started_ms, root.id])?;
                }
            }
        }
        crate::planning::assign_assumed_places(&tx)?;
        report.reopened = reopen_done_projects(&tx, scan_started_ms)?;
        tx.commit()?;

        finish_scan(&conn, started, &headers_read, report, false)
    }
}

fn finish_scan(
    conn: &Connection,
    started: Instant,
    headers_read: &AtomicU32,
    mut report: ScanReport,
    cancelled: bool,
) -> Result<ScanReport, IndexError> {
    report.projects = conn.query_row("SELECT COUNT(*) FROM project", [], |r| r.get(0))?;
    report.images = conn.query_row("SELECT COUNT(*) FROM image", [], |r| r.get(0))?;
    report.lights = conn.query_row("SELECT COUNT(*) FROM light", [], |r| r.get(0))?;
    report.headers_read = headers_read.load(Ordering::Relaxed);
    report.cancelled = cancelled;
    report.duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    Ok(report)
}

fn is_cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Relaxed)
}

struct ProgressReporter<'a> {
    callback: &'a (dyn Fn(ScanProgress) + Sync),
    last_emit: Mutex<Instant>,
}

impl<'a> ProgressReporter<'a> {
    fn new(callback: &'a (dyn Fn(ScanProgress) + Sync)) -> Self {
        ProgressReporter { callback, last_emit: Mutex::new(Instant::now()) }
    }

    fn phase_start(&self, phase: ScanPhase, total: u64) {
        let mut guard = self.last_emit.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Instant::now();
        drop(guard);
        (self.callback)(ScanProgress { phase, current: String::new(), done: 0, total });
    }

    fn tick(&self, phase: ScanPhase, current: &str, done: u64, total: u64) {
        let now = Instant::now();
        let mut guard = self.last_emit.lock().unwrap_or_else(|e| e.into_inner());
        if now.duration_since(*guard) < Duration::from_millis(50) {
            return;
        }
        *guard = now;
        drop(guard);
        (self.callback)(ScanProgress { phase, current: current.to_owned(), done, total });
    }

    fn phase_end(&self, phase: ScanPhase, done: u64, total: u64) {
        let mut guard = self.last_emit.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Instant::now();
        drop(guard);
        (self.callback)(ScanProgress { phase, current: String::new(), done, total });
    }
}

#[derive(Debug, Clone)]
struct OnlineRoot {
    id: i64,
    path: PathBuf,
    role: RootRole,
    is_hdd: Option<bool>,
    is_initial: bool,
}

#[derive(Debug, Clone)]
struct ScannedFile {
    file_name: String,
    rel_path: String,
    size_bytes: u64,
    modified_ms: i64,
}

#[derive(Debug, Clone)]
struct ScannedDir {
    rel_path: String,
    kind: FolderKind,
    file_count: u32,
    size_bytes: u64,
    files: Vec<ScannedFile>,
}

#[derive(Debug, Clone)]
struct ScannedLocation {
    root_id: i64,
    root_path: PathBuf,
    is_hdd: Option<bool>,
    is_initial: bool,
    folder: String,
    dirs: Vec<ScannedDir>,
    /// Unterordner (relativ wie `ScannedDir::rel_path`, leer = der Ordner selbst), die sich nicht vollständig lesen
    /// ließen.
    unread: Vec<String>,
}

#[derive(Debug, Clone)]
struct RootListingMeta {
    complete: bool,
    skipped_folders: HashSet<String>,
}

struct ListedRoot {
    locations: Vec<ScannedLocation>,
    complete: bool,
    skipped_folders: HashSet<String>,
    unread_paths: Vec<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArchiveMatch {
    Library(i64),
    ArchiveOnly(i64),
}

impl ArchiveMatch {
    fn project_id(self) -> i64 {
        match self {
            ArchiveMatch::Library(id) | ArchiveMatch::ArchiveOnly(id) => id,
        }
    }
}

struct ResolvedLibraryLocation {
    location_id: i64,
    project_id: i64,
    scanned: ScannedLocation,
}

struct ImageScanCtx<'a> {
    phase: ScanPhase,
    options: &'a ScanOptions,
    reporter: &'a ProgressReporter<'a>,
    cancel: &'a AtomicBool,
    headers_read: &'a AtomicU32,
    done: &'a AtomicU64,
    total: u64,
    issues: &'a mut Vec<ScanIssue>,
}

struct LightScanCtx<'a> {
    options: &'a ScanOptions,
    reporter: &'a ProgressReporter<'a>,
    cancel: &'a AtomicBool,
    headers_read: &'a AtomicU32,
    done_lights: &'a AtomicU64,
    total_lights: u64,
    scan_started_ms: i64,
    site_cache: &'a mut HashMap<(i32, i32), i64>,
    new_lights: &'a mut u32,
    issues: &'a mut Vec<ScanIssue>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ImageKind {
    Fits,
    Raster,
}

fn check_roots(
    conn: &mut Connection,
    report: &mut ScanReport,
    cancel: &AtomicBool,
) -> Result<Vec<OnlineRoot>, IndexError> {
    let db_roots: Vec<(i64, String, RootRole, Option<String>, bool, bool)> = {
        let mut stmt = conn.prepare(
            "SELECT id, path, role, volume_guid, online, scanned_ms IS NULL FROM root ORDER BY id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, bool>(4)?,
                row.get::<_, bool>(5)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, path, role_str, guid, was_online, is_initial) = row?;
            out.push((id, path, parse_root_role(&role_str)?, guid, was_online, is_initial));
        }
        out
    };

    let mut online = Vec::new();
    let tx = conn.transaction()?;
    {
        let mut set_offline = tx.prepare("UPDATE root SET online = 0 WHERE id = ?1")?;
        let mut set_online = tx.prepare("UPDATE root SET online = 1 WHERE id = ?1")?;
        let mut set_online_guid = tx.prepare("UPDATE root SET online = 1, volume_guid = ?1 WHERE id = ?2")?;

        for (id, path_str, role, saved_guid, was_online, is_initial) in db_roots {
            if is_cancelled(cancel) {
                return Ok(Vec::new());
            }
            let path = PathBuf::from(&path_str);
            let readable = std::fs::read_dir(&path).is_ok();
            let vol = if readable { volume::volume_of(&path) } else { None };
            let is_online = if !readable {
                false
            } else if let Some(ref expected) = saved_guid {
                vol.as_ref().is_some_and(|v| v.guid.eq_ignore_ascii_case(expected))
            } else {
                true
            };

            if is_online {
                if saved_guid.is_none()
                    && let Some(ref info) = vol
                {
                    set_online_guid.execute(params![info.guid, id])?;
                } else if !was_online {
                    set_online.execute([id])?;
                }
                online.push(OnlineRoot { id, path, role, is_hdd: vol.and_then(|v| v.is_hdd), is_initial });
            } else {
                if was_online {
                    set_offline.execute([id])?;
                }
                report.offline_roots.push(path);
            }
        }
    }
    tx.commit()?;
    Ok(online)
}

/// Liegt ein relativer Pfad (Datei oder Ordner, mit `/`) in oder unter einem unvollständig gelesenen Ordner?
fn is_path_unread(rel_path: &str, unread: &[String]) -> bool {
    if unread.is_empty() {
        return false;
    }
    let path_lower = rel_path.to_lowercase();
    unread.iter().any(|dir| {
        if dir.is_empty() {
            return true;
        }
        let dir_lower = dir.to_lowercase();
        path_lower == dir_lower
            || path_lower.strip_prefix(&dir_lower).is_some_and(|rest| rest.starts_with('/'))
    })
}

fn list_root_locations(
    root: &OnlineRoot,
    options: &ScanOptions,
    issues: &mut Vec<ScanIssue>,
    cancel: &AtomicBool,
) -> ListedRoot {
    let mut out = ListedRoot {
        locations: Vec::new(),
        complete: true,
        skipped_folders: HashSet::new(),
        unread_paths: Vec::new(),
    };
    let entries = match std::fs::read_dir(&root.path) {
        Ok(rd) => rd,
        Err(err) => {
            issues
                .push(ScanIssue { path: root.path.clone(), message: format!("Ordner nicht lesbar: {err}") });
            out.complete = false;
            out.unread_paths.push(root.path.clone());
            return out;
        }
    };

    let excluded_lower: HashSet<String> = options.excluded.iter().map(|name| name.to_lowercase()).collect();

    let mut top_folders: Vec<(String, PathBuf)> = Vec::new();
    for entry_res in entries {
        if is_cancelled(cancel) {
            out.complete = false;
            out.locations.clear();
            return out;
        }
        let entry = match entry_res {
            Ok(e) => e,
            Err(err) => {
                issues.push(ScanIssue {
                    path: root.path.clone(),
                    message: format!("Eintrag nicht lesbar: {err}"),
                });
                out.complete = false;
                out.unread_paths.push(root.path.clone());
                continue;
            }
        };
        let ft = match entry.file_type() {
            Ok(ft) => ft,
            Err(err) => {
                issues
                    .push(ScanIssue { path: entry.path(), message: format!("Dateityp nicht lesbar: {err}") });
                if let Some(name) = entry.file_name().to_str() {
                    out.skipped_folders.insert(name.to_lowercase());
                } else {
                    out.complete = false;
                }
                out.unread_paths.push(root.path.clone());
                continue;
            }
        };
        if ft.is_symlink() || !ft.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            issues
                .push(ScanIssue {
                    path: entry.path(), message: "Ordnername ist kein gültiges UTF-8".into()
                });
            continue;
        };
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(err) => {
                issues.push(ScanIssue {
                    path: entry.path(),
                    message: format!("Metadaten nicht lesbar: {err}"),
                });
                out.skipped_folders.insert(name.to_lowercase());
                out.unread_paths.push(root.path.clone());
                continue;
            }
        };
        if is_reparse_point(&meta) || is_hidden_dir(&name, &meta) {
            continue;
        }
        if excluded_lower.contains(&name.to_lowercase()) {
            continue;
        }
        top_folders.push((name, entry.path()));
    }

    top_folders.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()).then_with(|| a.0.cmp(&b.0)));

    out.locations = Vec::with_capacity(top_folders.len());
    for (folder_name, abs_dir) in top_folders {
        if is_cancelled(cancel) {
            out.complete = false;
            out.locations.clear();
            return out;
        }
        let mut dirs = Vec::new();
        let mut unread = Vec::new();
        walk_dir(&abs_dir, "", 0, &mut dirs, &mut unread, issues, cancel);
        out.locations.push(ScannedLocation {
            root_id: root.id,
            root_path: root.path.clone(),
            is_hdd: root.is_hdd,
            is_initial: root.is_initial,
            folder: folder_name,
            dirs,
            unread,
        });
    }
    out
}

fn walk_dir(
    abs_dir: &Path,
    rel_path: &str,
    depth: u32,
    out: &mut Vec<ScannedDir>,
    unread: &mut Vec<String>,
    issues: &mut Vec<ScanIssue>,
    cancel: &AtomicBool,
) {
    if is_cancelled(cancel) {
        return;
    }
    let entries = match std::fs::read_dir(abs_dir) {
        Ok(rd) => rd,
        Err(err) => {
            issues.push(ScanIssue {
                path: abs_dir.to_path_buf(),
                message: format!("Ordner nicht lesbar: {err}"),
            });
            unread.push(rel_path.to_owned());
            return;
        }
    };

    let mut incomplete = false;
    let mut file_count: u32 = 0;
    let mut size_bytes: u64 = 0;
    let mut files: Vec<ScannedFile> = Vec::new();
    let mut subdirs: Vec<(String, PathBuf)> = Vec::new();

    for entry_res in entries {
        if is_cancelled(cancel) {
            return;
        }
        let entry = match entry_res {
            Ok(e) => e,
            Err(err) => {
                issues.push(ScanIssue {
                    path: abs_dir.to_path_buf(),
                    message: format!("Eintrag nicht lesbar: {err}"),
                });
                incomplete = true;
                continue;
            }
        };
        let ft = match entry.file_type() {
            Ok(ft) => ft,
            Err(err) => {
                issues
                    .push(ScanIssue { path: entry.path(), message: format!("Dateityp nicht lesbar: {err}") });
                incomplete = true;
                continue;
            }
        };
        if ft.is_symlink() {
            continue;
        }
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(err) => {
                issues.push(ScanIssue {
                    path: entry.path(),
                    message: format!("Metadaten nicht lesbar: {err}"),
                });
                incomplete = true;
                continue;
            }
        };
        if is_reparse_point(&meta) {
            continue;
        }

        if ft.is_dir() {
            if depth < MAX_WALK_DEPTH {
                let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                    issues.push(ScanIssue {
                        path: entry.path(),
                        message: "Ordnername ist kein gültiges UTF-8".into(),
                    });
                    continue;
                };
                let child_rel = if rel_path.is_empty() { name } else { format!("{rel_path}/{name}") };
                subdirs.push((child_rel, entry.path()));
            }
        } else if ft.is_file() {
            let size = meta.len();
            let modified_ms = system_time_to_ms(meta.modified());
            file_count = file_count.saturating_add(1);
            size_bytes = size_bytes.saturating_add(size);

            let Some(file_name) = entry.file_name().to_str().map(str::to_owned) else {
                issues.push(ScanIssue {
                    path: entry.path(),
                    message: "Dateiname ist kein gültiges UTF-8".into(),
                });
                continue;
            };
            let child_rel =
                if rel_path.is_empty() { file_name.clone() } else { format!("{rel_path}/{file_name}") };
            files.push(ScannedFile { file_name, rel_path: child_rel, size_bytes: size, modified_ms });
        }
    }

    if incomplete {
        unread.push(rel_path.to_owned());
    }

    files.sort_by(|a, b| {
        a.file_name
            .to_lowercase()
            .cmp(&b.file_name.to_lowercase())
            .then_with(|| a.file_name.cmp(&b.file_name))
    });
    out.push(ScannedDir {
        rel_path: rel_path.to_owned(),
        kind: rules::classify_folder(rel_path),
        file_count,
        size_bytes,
        files,
    });

    subdirs.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()).then_with(|| a.0.cmp(&b.0)));
    for (child_rel, child_abs) in subdirs {
        if is_cancelled(cancel) {
            return;
        }
        walk_dir(&child_abs, &child_rel, depth + 1, out, unread, issues, cancel);
    }
}

fn reconcile_library_locations(
    conn: &mut Connection,
    online_roots: &[OnlineRoot],
    listed_meta: &HashMap<i64, RootListingMeta>,
    scanned_all: Vec<ScannedLocation>,
    changed_projects: &mut HashSet<i64>,
    cancel: &AtomicBool,
) -> Result<Vec<ResolvedLibraryLocation>, IndexError> {
    let mut by_root: HashMap<i64, Vec<ScannedLocation>> = HashMap::new();
    for loc in scanned_all {
        by_root.entry(loc.root_id).or_default().push(loc);
    }

    let mut resolved = Vec::new();
    for root in online_roots.iter().filter(|r| r.role == RootRole::Library) {
        if is_cancelled(cancel) {
            return Ok(Vec::new());
        }
        let scanned_for_root = by_root.remove(&root.id).unwrap_or_default();
        let root_meta = listed_meta.get(&root.id);
        let root_complete = root_meta.is_some_and(|m| m.complete);
        let skipped_folders = root_meta.map(|m| &m.skipped_folders);

        // Bestehende Orte dieser Wurzel laden.
        let existing: Vec<(i64, i64, String, bool)> = {
            let mut stmt = conn.prepare(
                "SELECT id, project_id, folder, present FROM location WHERE root_id = ?1 ORDER BY id",
            )?;
            stmt.query_map([root.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<rusqlite::Result<_>>()?
        };

        let mut existing_by_lower: HashMap<String, (i64, i64, String, bool)> = HashMap::new();
        for item in existing {
            existing_by_lower.insert(item.2.to_lowercase(), item);
        }

        let mut exact_matches: Vec<(i64, i64, String, bool, ScannedLocation)> = Vec::new();
        let mut unmatched_new: Vec<ScannedLocation> = Vec::new();

        for loc in scanned_for_root {
            if let Some((loc_id, project_id, old_folder, was_present)) =
                existing_by_lower.remove(&loc.folder.to_lowercase())
            {
                exact_matches.push((loc_id, project_id, old_folder, was_present, loc));
            } else {
                unmatched_new.push(loc);
            }
        }

        // Übersprungene bekannte Ordner bleiben unverändert; übersprungene unbekannte könnten Umbenennungen sein.
        let mut has_skipped_unknown = false;
        if let Some(skipped) = skipped_folders {
            for name_lower in skipped {
                if existing_by_lower.remove(name_lower).is_none() {
                    has_skipped_unknown = true;
                }
            }
        }

        let mut missing_existing: Vec<(i64, i64, String, bool)> = existing_by_lower.into_values().collect();
        missing_existing.sort_by_key(|(loc_id, _, _, _)| *loc_id);

        // Umbenennungen zwischen fehlenden bekannten Ordnern und neuen Ordnern suchen (>= 80 %). Fehlt ein Teil der
        // Liste, könnte der neue Ordner auch eine Kopie neben dem bekannten sein.
        let mut rename_pairs: Vec<(usize, usize, f64)> = Vec::new();
        if root_complete && !missing_existing.is_empty() && !unmatched_new.is_empty() {
            let existing_fps: Vec<HashMap<(String, i64), usize>> = missing_existing
                .iter()
                .map(|(loc_id, _, _, _)| load_location_fingerprint(conn, *loc_id))
                .collect::<Result<_, _>>()?;
            let new_fps: Vec<HashMap<(String, i64), usize>> =
                unmatched_new.iter().map(scanned_location_fingerprint).collect();

            for (mi, e_fp) in existing_fps.iter().enumerate() {
                for (ni, n_fp) in new_fps.iter().enumerate() {
                    if let Some(score) = fingerprint_overlap(e_fp, n_fp) {
                        rename_pairs.push((mi, ni, score));
                    }
                }
            }
            rename_pairs
                .sort_by(|a, b| b.2.total_cmp(&a.2).then_with(|| a.0.cmp(&b.0)).then_with(|| a.1.cmp(&b.1)));
        }

        let mut matched_missing: HashSet<usize> = HashSet::new();
        let mut matched_new: HashSet<usize> = HashSet::new();
        let mut renames: Vec<(i64, i64, usize)> = Vec::new();
        for (mi, ni, _) in rename_pairs {
            if !matched_missing.contains(&mi) && !matched_new.contains(&ni) {
                matched_missing.insert(mi);
                matched_new.insert(ni);
                let (loc_id, project_id, _, _) = missing_existing[mi];
                renames.push((loc_id, project_id, ni));
            }
        }

        let has_unmatched_missing = (0..missing_existing.len()).any(|mi| !matched_missing.contains(&mi));

        // Datenbank für diese Wurzel aktualisieren.
        let tx = conn.transaction()?;

        for (loc_id, project_id, old_folder, was_present, loc) in exact_matches {
            if !was_present || old_folder != loc.folder {
                tx.execute(
                    "UPDATE location SET folder = ?1, present = 1 WHERE id = ?2",
                    params![loc.folder, loc_id],
                )?;
                changed_projects.insert(project_id);
            }
            resolved.push(ResolvedLibraryLocation { location_id: loc_id, project_id, scanned: loc });
        }

        let mut new_slots: Vec<Option<ScannedLocation>> = unmatched_new.into_iter().map(Some).collect();

        for (loc_id, project_id, ni) in renames {
            if let Some(loc) = new_slots[ni].take() {
                tx.execute(
                    "UPDATE location SET folder = ?1, present = 1 WHERE id = ?2",
                    params![loc.folder, loc_id],
                )?;
                tx.execute("UPDATE project SET name = ?1 WHERE id = ?2", params![loc.folder, project_id])?;
                changed_projects.insert(project_id);
                resolved.push(ResolvedLibraryLocation { location_id: loc_id, project_id, scanned: loc });
            }
        }

        // Unvollständige neue Ordner (oder neue Ordner bei unvollständiger Wurzel) zurückstellen, wenn ein
        // bekannter Ort gerade nicht gesehen wurde: Sie könnten dessen Umbenennung sein.
        let mut deferred_new = false;
        let mut ready_new: Vec<ScannedLocation> = Vec::new();
        for slot in new_slots {
            let Some(loc) = slot else { continue };
            if has_unmatched_missing && (!root_complete || !loc.unread.is_empty()) {
                deferred_new = true;
            } else {
                ready_new.push(loc);
            }
        }

        if root_complete && !deferred_new && !has_skipped_unknown {
            for (mi, (loc_id, project_id, _, was_present)) in missing_existing.iter().enumerate() {
                if !matched_missing.contains(&mi) && *was_present {
                    tx.execute("UPDATE location SET present = 0 WHERE id = ?1", [*loc_id])?;
                    tx.execute("DELETE FROM light_set WHERE location_id = ?1 AND rejected != 0", [*loc_id])?;
                    tx.execute(
                        "UPDATE light_set SET state = 'missing' WHERE location_id = ?1 AND rejected = 0",
                        [*loc_id],
                    )?;
                    changed_projects.insert(*project_id);
                }
            }
        }

        for loc in ready_new {
            tx.execute("INSERT INTO project (name, kind) VALUES (?1, 'other')", [&loc.folder])?;
            let project_id = tx.last_insert_rowid();
            tx.execute(
                "INSERT INTO location (project_id, root_id, folder, link_source, present)
                 VALUES (?1, ?2, ?3, 'library', 1)",
                params![project_id, root.id, loc.folder],
            )?;
            let location_id = tx.last_insert_rowid();
            changed_projects.insert(project_id);
            resolved.push(ResolvedLibraryLocation { location_id, project_id, scanned: loc });
        }

        tx.commit()?;
    }

    Ok(resolved)
}

fn load_location_fingerprint(
    conn: &Connection,
    location_id: i64,
) -> Result<HashMap<(String, i64), usize>, IndexError> {
    let mut fp: HashMap<(String, i64), usize> = HashMap::new();
    {
        let mut stmt = conn.prepare("SELECT rel_path, size_bytes FROM image WHERE location_id = ?1")?;
        let rows = stmt.query_map([location_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        for row in rows {
            let (rel_path, size_bytes) = row?;
            let file_name = rel_path.rsplit('/').next().unwrap_or(&rel_path);
            *fp.entry((file_name.to_lowercase(), size_bytes)).or_insert(0) += 1;
        }
    }
    {
        let mut stmt = conn.prepare(
            "SELECT li.file_name, li.size_bytes
             FROM light li
             JOIN light_set ls ON ls.id = li.light_set_id
             WHERE ls.location_id = ?1",
        )?;
        let rows = stmt.query_map([location_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        for row in rows {
            let (file_name, size_bytes) = row?;
            *fp.entry((file_name.to_lowercase(), size_bytes)).or_insert(0) += 1;
        }
    }
    Ok(fp)
}

fn scanned_location_fingerprint(loc: &ScannedLocation) -> HashMap<(String, i64), usize> {
    let mut fp: HashMap<(String, i64), usize> = HashMap::new();
    for dir in &loc.dirs {
        if is_light_folder(dir.kind) {
            for file in &dir.files {
                if is_fits_file(&file.file_name) {
                    *fp.entry((file.file_name.to_lowercase(), u64_to_i64(file.size_bytes))).or_insert(0) += 1;
                }
            }
        } else {
            for (file, _, _) in select_dir_images(dir) {
                *fp.entry((file.file_name.to_lowercase(), u64_to_i64(file.size_bytes))).or_insert(0) += 1;
            }
        }
    }
    fp
}

/// Liefert den Überlappungsgrad (0.8..=1.0), wenn mindestens 80 % der Dateien übereinstimmen.
fn fingerprint_overlap(a: &HashMap<(String, i64), usize>, b: &HashMap<(String, i64), usize>) -> Option<f64> {
    let total_a: usize = a.values().sum();
    let total_b: usize = b.values().sum();
    let max_total = total_a.max(total_b);
    if max_total == 0 {
        return None;
    }
    let mut matched: usize = 0;
    for (key, &count_a) in a {
        if let Some(&count_b) = b.get(key) {
            matched += count_a.min(count_b);
        }
    }
    if (matched as u128) * 100 >= (max_total as u128) * 80 {
        Some(matched as f64 / max_total as f64)
    } else {
        None
    }
}

fn select_dir_images(dir: &ScannedDir) -> Vec<(&ScannedFile, ImageKind, bool)> {
    let candidates: Vec<(&ScannedFile, ImageKind)> =
        dir.files.iter().filter_map(|f| image_kind_of(&f.file_name).map(|k| (f, k))).collect();
    if candidates.is_empty() {
        return Vec::new();
    }
    let names: Vec<String> = candidates.iter().map(|(f, _)| f.file_name.clone()).collect();
    let sequences = rules::find_sequences(&names);
    if sequences.is_empty() {
        return candidates.into_iter().map(|(f, k)| (f, k, false)).collect();
    }

    let mut in_seq = vec![false; candidates.len()];
    let mut reps: HashSet<usize> = HashSet::new();
    for seq in sequences {
        if seq.is_empty() {
            continue;
        }
        let mid = seq[seq.len() / 2];
        for idx in seq {
            if idx < in_seq.len() {
                in_seq[idx] = true;
            }
        }
        if mid < candidates.len() {
            reps.insert(mid);
        }
    }

    let mut selected = Vec::new();
    for (idx, (file, kind)) in candidates.into_iter().enumerate() {
        if !in_seq[idx] {
            selected.push((file, kind, false));
        } else if reps.contains(&idx) {
            selected.push((file, kind, true));
        }
    }
    selected
}

fn is_light_folder(kind: FolderKind) -> bool {
    matches!(kind, FolderKind::Lights | FolderKind::Rejected)
}

fn count_location_images(loc: &ScannedLocation) -> u64 {
    loc.dirs.iter().filter(|d| !is_light_folder(d.kind)).map(|d| select_dir_images(d).len() as u64).sum()
}

fn count_location_lights(loc: &ScannedLocation) -> u64 {
    loc.dirs
        .iter()
        .filter(|d| is_light_folder(d.kind))
        .map(|d| d.files.iter().filter(|f| is_fits_file(&f.file_name)).count() as u64)
        .sum()
}

struct ExistingImageRow {
    id: i64,
    role: ImageRole,
    size_bytes: i64,
    modified_ms: i64,
    width: Option<u32>,
    height: Option<u32>,
    channels: Option<u32>,
    object_name: Option<String>,
    filter: Option<String>,
    stack_count: Option<u32>,
    live_time_s: Option<f64>,
    date_obs: Option<String>,
    program: Option<String>,
    camera: Option<String>,
    wcs: Option<String>,
    wcs_source: Option<String>,
    center_ra: Option<f64>,
    center_dec: Option<f64>,
    scale_arcsec: Option<f64>,
    north_angle: Option<f64>,
    field_width: Option<f64>,
    field_height: Option<f64>,
    history: String,
    is_linear: Option<bool>,
    stats: Option<String>,
    error: Option<String>,
    solve_pending: i64,
}

struct ImageRecord {
    existing_id: Option<i64>,
    dir_rel: String,
    file_name: String,
    rel_path: String,
    kind: ImageKind,
    role: ImageRole,
    size_bytes: i64,
    modified_ms: i64,
    width: Option<u32>,
    height: Option<u32>,
    channels: Option<u32>,
    object_name: Option<String>,
    filter: Option<String>,
    stack_count: Option<u32>,
    live_time_s: Option<f64>,
    date_obs: Option<String>,
    program: Option<String>,
    camera: Option<String>,
    wcs: Option<String>,
    wcs_source: Option<String>,
    center_ra: Option<f64>,
    center_dec: Option<f64>,
    scale_arcsec: Option<f64>,
    north_angle: Option<f64>,
    field_width: Option<f64>,
    field_height: Option<f64>,
    history: String,
    is_linear: Option<bool>,
    stats: Option<String>,
    error: Option<String>,
    solve_pending: i64,
    dirty: bool,
}

fn scan_location_images(
    conn: &mut Connection,
    location_id: i64,
    scanned: &ScannedLocation,
    sync_location_folders: bool,
    ctx: ImageScanCtx<'_>,
) -> Result<bool, IndexError> {
    let mut existing = load_existing_images(conn, location_id)?;
    let mut records: Vec<ImageRecord> = Vec::new();
    let mut seen_paths: HashSet<String> = HashSet::new();

    for dir in &scanned.dirs {
        if is_light_folder(dir.kind) {
            continue;
        }
        let dir_unread = is_path_unread(&dir.rel_path, &scanned.unread);
        for (file, kind, is_sequence) in select_dir_images(dir) {
            if is_cancelled(ctx.cancel) {
                return Ok(false);
            }
            seen_paths.insert(file.rel_path.clone());
            let size_i64 = u64_to_i64(file.size_bytes);
            let prev = existing.remove(&file.rel_path);

            match prev {
                Some(prev)
                    if !ctx.options.force
                        && prev.error.is_none()
                        && prev.size_bytes == size_i64
                        && prev.modified_ms == file.modified_ms =>
                {
                    let mut role = prev.role;
                    let mut dirty = false;
                    if !dir_unread {
                        if is_sequence && role != ImageRole::Sequence {
                            role = ImageRole::Sequence;
                            dirty = true;
                        } else if !is_sequence && role == ImageRole::Sequence {
                            role = rules::classify_image(&file.rel_path, prev.filter.as_deref());
                            dirty = true;
                        }
                    }
                    records.push(ImageRecord {
                        existing_id: Some(prev.id),
                        dir_rel: dir.rel_path.clone(),
                        file_name: file.file_name.clone(),
                        rel_path: file.rel_path.clone(),
                        kind,
                        role,
                        size_bytes: prev.size_bytes,
                        modified_ms: prev.modified_ms,
                        width: prev.width,
                        height: prev.height,
                        channels: prev.channels,
                        object_name: prev.object_name,
                        filter: prev.filter,
                        stack_count: prev.stack_count,
                        live_time_s: prev.live_time_s,
                        date_obs: prev.date_obs,
                        program: prev.program,
                        camera: prev.camera,
                        wcs: prev.wcs,
                        wcs_source: prev.wcs_source,
                        center_ra: prev.center_ra,
                        center_dec: prev.center_dec,
                        scale_arcsec: prev.scale_arcsec,
                        north_angle: prev.north_angle,
                        field_width: prev.field_width,
                        field_height: prev.field_height,
                        history: prev.history,
                        is_linear: prev.is_linear,
                        stats: prev.stats,
                        error: prev.error,
                        solve_pending: prev.solve_pending,
                        dirty,
                    });
                }
                prev => {
                    let abs_path = join_rel_path(&scanned.root_path, &scanned.folder, &file.rel_path);
                    ctx.headers_read.fetch_add(1, Ordering::Relaxed);
                    let effective_sequence = if dir_unread {
                        prev.as_ref().map_or(is_sequence, |p| p.role == ImageRole::Sequence)
                    } else {
                        is_sequence
                    };
                    let rec = read_image_record(
                        &abs_path,
                        &dir.rel_path,
                        file,
                        kind,
                        effective_sequence,
                        prev,
                        ctx.issues,
                    );
                    records.push(rec);
                }
            }

            let done = ctx.done.fetch_add(1, Ordering::Relaxed) + 1;
            ctx.reporter.tick(ctx.phase, &scanned.folder, done, ctx.total);
        }
    }

    if is_cancelled(ctx.cancel) {
        return Ok(false);
    }

    apply_sibling_wcs(&mut records, &scanned.unread);

    let deleted_ids: Vec<i64> = existing
        .into_iter()
        .filter(|(rel, _)| !seen_paths.contains(rel) && !is_path_unread(rel, &scanned.unread))
        .map(|(_, row)| row.id)
        .collect();
    let images_changed = !deleted_ids.is_empty() || records.iter().any(|r| r.dirty);

    if !images_changed && !sync_location_folders {
        return Ok(false);
    }

    let tx = conn.transaction()?;
    let folders_changed = if sync_location_folders {
        sync_folders(&tx, location_id, &scanned.dirs, &scanned.unread)?
    } else {
        false
    };

    if !deleted_ids.is_empty() {
        let mut del_stmt = tx.prepare("DELETE FROM image WHERE id = ?1")?;
        for id in deleted_ids {
            del_stmt.execute([id])?;
        }
    }

    if records.iter().any(|r| r.dirty) {
        let mut insert_stmt = tx.prepare(
            "INSERT INTO image (
                 location_id, rel_path, role, size_bytes, modified_ms,
                 width, height, channels, object_name, filter,
                 stack_count, live_time_s, date_obs, program, camera,
                 wcs, wcs_source, center_ra, center_dec, scale_arcsec,
                 north_angle, field_width, field_height, history,
                 is_linear, stats, error, solve_pending
             ) VALUES (
                 ?1, ?2, ?3, ?4, ?5,
                 ?6, ?7, ?8, ?9, ?10,
                 ?11, ?12, ?13, ?14, ?15,
                 ?16, ?17, ?18, ?19, ?20,
                 ?21, ?22, ?23, ?24,
                 ?25, ?26, ?27, ?28
             )",
        )?;
        let mut update_stmt = tx.prepare(
            "UPDATE image SET
                 role = ?1, size_bytes = ?2, modified_ms = ?3,
                 width = ?4, height = ?5, channels = ?6, object_name = ?7, filter = ?8,
                 stack_count = ?9, live_time_s = ?10, date_obs = ?11, program = ?12, camera = ?13,
                 wcs = ?14, wcs_source = ?15, center_ra = ?16, center_dec = ?17, scale_arcsec = ?18,
                 north_angle = ?19, field_width = ?20, field_height = ?21, history = ?22,
                 is_linear = ?23, stats = ?24, error = ?25, solve_pending = ?26
             WHERE id = ?27",
        )?;

        for rec in &records {
            if !rec.dirty {
                continue;
            }
            if let Some(id) = rec.existing_id {
                update_stmt.execute(params![
                    rec.role.as_str(),
                    rec.size_bytes,
                    rec.modified_ms,
                    rec.width,
                    rec.height,
                    rec.channels,
                    rec.object_name,
                    rec.filter,
                    rec.stack_count,
                    rec.live_time_s,
                    rec.date_obs,
                    rec.program,
                    rec.camera,
                    rec.wcs,
                    rec.wcs_source,
                    rec.center_ra,
                    rec.center_dec,
                    rec.scale_arcsec,
                    rec.north_angle,
                    rec.field_width,
                    rec.field_height,
                    rec.history,
                    rec.is_linear,
                    rec.stats,
                    rec.error,
                    rec.solve_pending,
                    id,
                ])?;
            } else {
                insert_stmt.execute(params![
                    location_id,
                    rec.rel_path,
                    rec.role.as_str(),
                    rec.size_bytes,
                    rec.modified_ms,
                    rec.width,
                    rec.height,
                    rec.channels,
                    rec.object_name,
                    rec.filter,
                    rec.stack_count,
                    rec.live_time_s,
                    rec.date_obs,
                    rec.program,
                    rec.camera,
                    rec.wcs,
                    rec.wcs_source,
                    rec.center_ra,
                    rec.center_dec,
                    rec.scale_arcsec,
                    rec.north_angle,
                    rec.field_width,
                    rec.field_height,
                    rec.history,
                    rec.is_linear,
                    rec.stats,
                    rec.error,
                    rec.solve_pending,
                ])?;
            }
        }
    }

    tx.commit()?;
    Ok(images_changed || folders_changed)
}

fn load_existing_images(
    conn: &Connection,
    location_id: i64,
) -> Result<HashMap<String, ExistingImageRow>, IndexError> {
    let mut stmt = conn.prepare(
        "SELECT
             id, rel_path, role, size_bytes, modified_ms,
             width, height, channels, object_name, filter,
             stack_count, live_time_s, date_obs, program, camera,
             wcs, wcs_source, center_ra, center_dec, scale_arcsec,
             north_angle, field_width, field_height, history,
             is_linear, stats, error, solve_pending
         FROM image
         WHERE location_id = ?1",
    )?;
    let rows = stmt.query_map([location_id], |r| {
        Ok((
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            ExistingImageRow {
                id: r.get(0)?,
                role: ImageRole::Final,
                size_bytes: r.get(3)?,
                modified_ms: r.get(4)?,
                width: r.get(5)?,
                height: r.get(6)?,
                channels: r.get(7)?,
                object_name: r.get(8)?,
                filter: r.get(9)?,
                stack_count: r.get(10)?,
                live_time_s: r.get(11)?,
                date_obs: r.get(12)?,
                program: r.get(13)?,
                camera: r.get(14)?,
                wcs: r.get(15)?,
                wcs_source: r.get(16)?,
                center_ra: r.get(17)?,
                center_dec: r.get(18)?,
                scale_arcsec: r.get(19)?,
                north_angle: r.get(20)?,
                field_width: r.get(21)?,
                field_height: r.get(22)?,
                history: r.get(23)?,
                is_linear: r.get(24)?,
                stats: r.get(25)?,
                error: r.get(26)?,
                solve_pending: r.get(27)?,
            },
        ))
    })?;

    let mut map = HashMap::new();
    for item in rows {
        let (rel_path, role_str, mut row) = item?;
        row.role = parse_image_role(&role_str)?;
        map.insert(rel_path, row);
    }
    Ok(map)
}

fn read_image_record(
    abs_path: &Path,
    dir_rel: &str,
    file: &ScannedFile,
    kind: ImageKind,
    is_sequence: bool,
    prev: Option<ExistingImageRow>,
    issues: &mut Vec<ScanIssue>,
) -> ImageRecord {
    let size_i64 = u64_to_i64(file.size_bytes);
    let same_file =
        prev.as_ref().is_some_and(|p| p.size_bytes == size_i64 && p.modified_ms == file.modified_ms);
    let had_solved_or_manual =
        prev.as_ref().is_some_and(|p| matches!(p.wcs_source.as_deref(), Some("solved" | "manual")));
    let prev_pending = prev.as_ref().map_or(SOLVE_DONE, |p| p.solve_pending);
    let keep_wcs = same_file && had_solved_or_manual;

    let mut rec = ImageRecord {
        existing_id: prev.as_ref().map(|p| p.id),
        dir_rel: dir_rel.to_owned(),
        file_name: file.file_name.clone(),
        rel_path: file.rel_path.clone(),
        kind,
        role: if is_sequence { ImageRole::Sequence } else { rules::classify_image(&file.rel_path, None) },
        size_bytes: size_i64,
        modified_ms: file.modified_ms,
        width: None,
        height: None,
        channels: None,
        object_name: None,
        filter: None,
        stack_count: None,
        live_time_s: None,
        date_obs: None,
        program: None,
        camera: None,
        wcs: None,
        wcs_source: None,
        center_ra: None,
        center_dec: None,
        scale_arcsec: None,
        north_angle: None,
        field_width: None,
        field_height: None,
        history: "[]".into(),
        is_linear: if same_file { prev.as_ref().and_then(|p| p.is_linear) } else { None },
        stats: if same_file { prev.as_ref().and_then(|p| p.stats.clone()) } else { None },
        error: None,
        solve_pending: SOLVE_DONE,
        dirty: true,
    };

    if keep_wcs && let Some(ref p) = prev {
        rec.wcs = p.wcs.clone();
        rec.wcs_source = p.wcs_source.clone();
        rec.center_ra = p.center_ra;
        rec.center_dec = p.center_dec;
        rec.scale_arcsec = p.scale_arcsec;
        rec.north_angle = p.north_angle;
        rec.field_width = p.field_width;
        rec.field_height = p.field_height;
    }

    match kind {
        ImageKind::Fits => match Header::read_from_path(abs_path) {
            Err(err) => {
                let message = err.to_string();
                issues.push(ScanIssue { path: abs_path.to_path_buf(), message: message.clone() });
                rec.error = Some(message);
            }
            Ok(header) => {
                rec.object_name = header.text("OBJECT").map(str::to_owned);
                rec.filter = header.text("FILTER").map(str::to_owned);
                rec.stack_count = header.integer("STACKCNT").and_then(|v| u32::try_from(v).ok());
                rec.live_time_s = header.float("LIVETIME");
                // Auch Stapel aus DWARF-Aufnahmen: Siril übernimmt den Zeitstempel der ersten unverändert, also Ortszeit.
                rec.date_obs = crate::capture_time::date_obs(&header, None);
                rec.program = header.text("PROGRAM").map(str::to_owned);
                rec.camera = extract_camera(&header);
                rec.history = serde_json::to_string(&header.history()).unwrap_or_else(|_| "[]".into());
                rec.role = if is_sequence {
                    ImageRole::Sequence
                } else {
                    rules::classify_image(&file.rel_path, rec.filter.as_deref())
                };

                match Layout::from_header(&header) {
                    Err(err) => {
                        let message = err.to_string();
                        issues.push(ScanIssue { path: abs_path.to_path_buf(), message: message.clone() });
                        rec.error = Some(message);
                    }
                    Ok(layout) => {
                        rec.width = Some(layout.width);
                        rec.height = Some(layout.height);
                        rec.channels = Some(layout.channels);
                        if !keep_wcs && let Some(wcs) = Wcs::from_header(&header, &layout) {
                            apply_wcs_to_record(&mut rec, &wcs, "header");
                        }
                    }
                }
            }
        },
        ImageKind::Raster => match raster_size(abs_path) {
            Err(err) => {
                let message = err.to_string();
                issues.push(ScanIssue { path: abs_path.to_path_buf(), message: message.clone() });
                rec.error = Some(message);
            }
            Ok((width, height)) => {
                rec.width = Some(width);
                rec.height = Some(height);
            }
        },
    }

    // Eine neue Fassung versucht die App auch dann wieder zu lösen, wenn sie die vorige aufgegeben hat.
    rec.solve_pending = if rec.wcs.is_some() {
        SOLVE_DONE
    } else if same_file {
        prev_pending
    } else if had_solved_or_manual || prev_pending != SOLVE_DONE {
        SOLVE_PENDING
    } else {
        SOLVE_DONE
    };

    if same_file
        && let Some(ref p) = prev
        && p.error.is_some()
        && p.error == rec.error
        && p.role == rec.role
        && p.solve_pending == rec.solve_pending
    {
        rec.dirty = false;
    }

    rec
}

fn apply_wcs_to_record(rec: &mut ImageRecord, wcs: &Wcs, source: &str) {
    let Ok(json) = serde_json::to_string(wcs) else {
        return;
    };
    let (center_ra, center_dec) = wcs.center();
    let (field_width, field_height) = wcs.field_deg();
    rec.wcs = Some(json);
    rec.wcs_source = Some(source.to_owned());
    rec.center_ra = Some(center_ra);
    rec.center_dec = Some(center_dec);
    rec.scale_arcsec = Some(wcs.scale_arcsec());
    rec.north_angle = Some(wcs.north_angle_deg());
    rec.field_width = Some(field_width);
    rec.field_height = Some(field_height);
}

struct FitsWcsSource {
    dir_rel: String,
    rel_path: String,
    stem: String,
    role: ImageRole,
    width: u32,
    height: u32,
    wcs: String,
    center_ra: Option<f64>,
    center_dec: Option<f64>,
    scale_arcsec: Option<f64>,
    north_angle: Option<f64>,
    field_width: Option<f64>,
    field_height: Option<f64>,
}

fn apply_sibling_wcs(records: &mut [ImageRecord], unread: &[String]) {
    let fits_sources: Vec<FitsWcsSource> = records
        .iter()
        .filter(|r| r.kind == ImageKind::Fits && r.error.is_none())
        .filter_map(|r| {
            let (width, height, wcs) = (r.width?, r.height?, r.wcs.as_ref()?);
            Some(FitsWcsSource {
                dir_rel: r.dir_rel.clone(),
                rel_path: r.rel_path.clone(),
                stem: file_stem_str(&r.file_name).to_owned(),
                role: r.role,
                width,
                height,
                wcs: wcs.clone(),
                center_ra: r.center_ra,
                center_dec: r.center_dec,
                scale_arcsec: r.scale_arcsec,
                north_angle: r.north_angle,
                field_width: r.field_width,
                field_height: r.field_height,
            })
        })
        .collect();

    for rec in records.iter_mut() {
        if rec.kind != ImageKind::Raster {
            continue;
        }
        if matches!(rec.wcs_source.as_deref(), Some("solved" | "manual")) {
            continue;
        }

        let best = if rec.error.is_none()
            && let (Some(width), Some(height)) = (rec.width, rec.height)
        {
            let raster_stem = file_stem_str(&rec.file_name);
            fits_sources
                .iter()
                .filter(|s| s.dir_rel == rec.dir_rel && s.width == width && s.height == height)
                .max_by(|a, b| {
                    sibling_role_rank(a.role)
                        .cmp(&sibling_role_rank(b.role))
                        .then_with(|| {
                            rules::name_similarity(&a.stem, raster_stem)
                                .total_cmp(&rules::name_similarity(&b.stem, raster_stem))
                        })
                        .then_with(|| b.rel_path.cmp(&a.rel_path))
                })
        } else {
            None
        };

        if let Some(src) = best {
            if rec.wcs_source.as_deref() != Some("sibling")
                || rec.wcs.as_deref() != Some(src.wcs.as_str())
                || rec.solve_pending != SOLVE_DONE
            {
                rec.wcs = Some(src.wcs.clone());
                rec.wcs_source = Some("sibling".into());
                rec.center_ra = src.center_ra;
                rec.center_dec = src.center_dec;
                rec.scale_arcsec = src.scale_arcsec;
                rec.north_angle = src.north_angle;
                rec.field_width = src.field_width;
                rec.field_height = src.field_height;
                rec.solve_pending = SOLVE_DONE;
                rec.dirty = true;
            }
        } else if rec.wcs_source.as_deref() == Some("sibling") && !is_path_unread(&rec.dir_rel, unread) {
            rec.wcs = None;
            rec.wcs_source = None;
            rec.center_ra = None;
            rec.center_dec = None;
            rec.scale_arcsec = None;
            rec.north_angle = None;
            rec.field_width = None;
            rec.field_height = None;
            rec.dirty = true;
        }
    }
}

fn sibling_role_rank(role: ImageRole) -> u8 {
    match role {
        ImageRole::Final => 2,
        ImageRole::Stack => 1,
        _ => 0,
    }
}

fn sync_folders(
    conn: &Connection,
    location_id: i64,
    dirs: &[ScannedDir],
    unread: &[String],
) -> Result<bool, IndexError> {
    let mut existing: HashMap<String, (String, u32, i64)> = HashMap::new();
    {
        let mut stmt =
            conn.prepare("SELECT rel_path, kind, file_count, size_bytes FROM folder WHERE location_id = ?1")?;
        let rows = stmt.query_map([location_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, u32>(2)?, r.get::<_, i64>(3)?))
        })?;
        for row in rows {
            let (rel_path, kind, count, size) = row?;
            existing.insert(rel_path, (kind, count, size));
        }
    }

    let mut changed = false;
    let mut upsert = conn.prepare(
        "INSERT INTO folder (location_id, rel_path, kind, file_count, size_bytes)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(location_id, rel_path) DO UPDATE SET
             kind = excluded.kind,
             file_count = excluded.file_count,
             size_bytes = excluded.size_bytes",
    )?;

    for dir in dirs {
        let kind_str = dir.kind.as_str();
        let size_i64 = u64_to_i64(dir.size_bytes);
        let prev = existing.remove(&dir.rel_path);
        if is_path_unread(&dir.rel_path, unread) && prev.is_some() {
            continue;
        }
        let unchanged = prev.is_some_and(|(k, c, s)| k == kind_str && c == dir.file_count && s == size_i64);
        if !unchanged {
            upsert.execute(params![location_id, dir.rel_path, kind_str, dir.file_count, size_i64])?;
            changed = true;
        }
    }

    let to_delete: Vec<String> =
        existing.into_keys().filter(|rel_path| !is_path_unread(rel_path, unread)).collect();
    if !to_delete.is_empty() {
        let mut delete = conn.prepare("DELETE FROM folder WHERE location_id = ?1 AND rel_path = ?2")?;
        for rel_path in to_delete {
            delete.execute(params![location_id, rel_path])?;
        }
        changed = true;
    }
    Ok(changed)
}

struct ExistingLightSet {
    id: i64,
    state: String,
    rejected: bool,
    lights: HashMap<String, ExistingLight>,
}

struct ExistingLight {
    id: i64,
    size_bytes: i64,
    modified_ms: i64,
    object_name: Option<String>,
    ra: Option<f64>,
    dec: Option<f64>,
    date_obs: Option<String>,
    night: Option<String>,
    error: Option<String>,
}

struct LightReadJob {
    light_set_rel: String,
    file: ScannedFile,
    abs_path: PathBuf,
    /// Vorheriger Fehler, wenn Größe und Änderungszeit der Datei unverändert geblieben sind.
    prev_same_error: Option<String>,
}

struct LightReadResult {
    light_set_rel: String,
    file: ScannedFile,
    abs_path: PathBuf,
    parsed: Result<ParsedLightMeta, String>,
    unchanged_error: bool,
}

struct ParsedLightMeta {
    object_name: Option<String>,
    filter: Option<String>,
    exposure_s: Option<f64>,
    gain: Option<f64>,
    sensor_temp_c: Option<f64>,
    focus_pos: Option<i64>,
    date_obs: Option<String>,
    night: Option<String>,
    ra: Option<f64>,
    dec: Option<f64>,
    camera: Option<String>,
    site: Option<(f64, f64)>,
}

struct PlannedLightSync {
    present_sets: HashMap<String, bool>,
    missing_set_ids: Vec<i64>,
    deleted_set_ids: Vec<i64>,
    deleted_light_ids: Vec<i64>,
    jobs: Vec<LightReadJob>,
    unchanged_count: u64,
    unchanged_objects: Vec<String>,
    unchanged_coords: Vec<(f64, f64)>,
}

fn load_existing_light_sets(
    conn: &Connection,
    location_id: i64,
) -> Result<HashMap<String, ExistingLightSet>, IndexError> {
    let mut by_id: HashMap<i64, String> = HashMap::new();
    let mut sets: HashMap<String, ExistingLightSet> = HashMap::new();

    {
        let mut stmt =
            conn.prepare("SELECT id, rel_path, state, rejected FROM light_set WHERE location_id = ?1")?;
        let rows = stmt.query_map([location_id], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, bool>(3)?))
        })?;
        for row in rows {
            let (id, rel_path, state, rejected) = row?;
            by_id.insert(id, rel_path.clone());
            sets.insert(rel_path, ExistingLightSet { id, state, rejected, lights: HashMap::new() });
        }
    }

    if !sets.is_empty() {
        let mut stmt = conn.prepare(
            "SELECT li.light_set_id, li.id, li.file_name, li.size_bytes, li.modified_ms,
                    li.object_name, li.ra, li.dec, li.date_obs, li.night, li.error
             FROM light li
             JOIN light_set ls ON ls.id = li.light_set_id
             WHERE ls.location_id = ?1",
        )?;
        let rows = stmt.query_map([location_id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(2)?,
                ExistingLight {
                    id: r.get(1)?,
                    size_bytes: r.get(3)?,
                    modified_ms: r.get(4)?,
                    object_name: r.get(5)?,
                    ra: r.get(6)?,
                    dec: r.get(7)?,
                    date_obs: r.get(8)?,
                    night: r.get(9)?,
                    error: r.get(10)?,
                },
            ))
        })?;
        for row in rows {
            let (ls_id, file_name, existing) = row?;
            if let Some(rel_path) = by_id.get(&ls_id)
                && let Some(set) = sets.get_mut(rel_path)
            {
                set.lights.insert(file_name, existing);
            }
        }
    }

    Ok(sets)
}

fn plan_light_sync(
    scanned: &ScannedLocation,
    existing_sets: &mut HashMap<String, ExistingLightSet>,
    force: bool,
) -> PlannedLightSync {
    let mut present_sets: HashMap<String, bool> = HashMap::new();
    let mut missing_set_ids: Vec<i64> = Vec::new();
    let mut deleted_set_ids: Vec<i64> = Vec::new();
    let mut deleted_light_ids: Vec<i64> = Vec::new();
    let mut jobs: Vec<LightReadJob> = Vec::new();
    let mut unchanged_count: u64 = 0;
    let mut unchanged_objects: Vec<String> = Vec::new();
    let mut unchanged_coords: Vec<(f64, f64)> = Vec::new();

    for dir in &scanned.dirs {
        if !is_light_folder(dir.kind) {
            continue;
        }
        let dir_unread = is_path_unread(&dir.rel_path, &scanned.unread);
        let fits_files: Vec<&ScannedFile> = dir.files.iter().filter(|f| is_fits_file(&f.file_name)).collect();
        if fits_files.is_empty() {
            // Leerer Ordner: bei lights gilt er wie fehlend, bei aussortiert wird das light_set gelöscht.
            continue;
        }
        present_sets.insert(dir.rel_path.clone(), dir.kind == FolderKind::Rejected);

        let mut prev_lights = existing_sets
            .get_mut(&dir.rel_path)
            .map(|set| std::mem::take(&mut set.lights))
            .unwrap_or_default();

        for file in fits_files {
            let size_i64 = u64_to_i64(file.size_bytes);
            let prev = prev_lights.remove(&file.file_name);
            let mut prev_same_error = None;
            if let Some(prev) = prev {
                let same_file = prev.size_bytes == size_i64 && prev.modified_ms == file.modified_ms;
                let missing_parsable_night = prev.night.as_deref().is_none_or(str::is_empty)
                    && prev.date_obs.as_deref().is_some_and(|d| rules::night_of(d, None).is_some());
                if !force && same_file && prev.error.is_none() && !missing_parsable_night {
                    unchanged_count += 1;
                    if let Some(obj) = prev.object_name {
                        unchanged_objects.push(obj);
                    }
                    if let (Some(ra), Some(dec)) = (prev.ra, prev.dec) {
                        unchanged_coords.push((ra, dec));
                    }
                    continue;
                }
                if same_file {
                    prev_same_error = prev.error;
                }
            }
            let abs_path = join_rel_path(&scanned.root_path, &scanned.folder, &file.rel_path);
            jobs.push(LightReadJob {
                light_set_rel: dir.rel_path.clone(),
                file: file.clone(),
                abs_path,
                prev_same_error,
            });
        }

        // Einzeln entfernte Dateien nur löschen, wenn der Ordner vollständig gelesen wurde.
        for remaining in prev_lights.into_values() {
            if dir_unread {
                if remaining.error.is_none() {
                    if let Some(obj) = remaining.object_name {
                        unchanged_objects.push(obj);
                    }
                    if let (Some(ra), Some(dec)) = (remaining.ra, remaining.dec) {
                        unchanged_coords.push((ra, dec));
                    }
                }
            } else {
                deleted_light_ids.push(remaining.id);
            }
        }
    }

    for (rel_path, set) in existing_sets.iter() {
        if !present_sets.contains_key(rel_path) {
            if is_path_unread(rel_path, &scanned.unread) {
                for light in set.lights.values() {
                    if light.error.is_none() {
                        if let Some(ref obj) = light.object_name {
                            unchanged_objects.push(obj.clone());
                        }
                        if let (Some(ra), Some(dec)) = (light.ra, light.dec) {
                            unchanged_coords.push((ra, dec));
                        }
                    }
                }
                continue;
            }
            if set.rejected {
                deleted_set_ids.push(set.id);
            } else if set.state != "missing" {
                missing_set_ids.push(set.id);
            }
        }
    }

    PlannedLightSync {
        present_sets,
        missing_set_ids,
        deleted_set_ids,
        deleted_light_ids,
        jobs,
        unchanged_count,
        unchanged_objects,
        unchanged_coords,
    }
}

fn read_lights_parallel(
    jobs: &[LightReadJob],
    folder_label: &str,
    is_hdd: Option<bool>,
    ctx: &LightScanCtx<'_>,
) -> Vec<LightReadResult> {
    if jobs.is_empty() {
        return Vec::new();
    }
    let cancel = ctx.cancel;
    let headers_read = ctx.headers_read;
    let done_lights = ctx.done_lights;
    let reporter = ctx.reporter;
    let total_lights = ctx.total_lights;

    let read = |job: &LightReadJob| {
        if is_cancelled(cancel) {
            return None;
        }
        headers_read.fetch_add(1, Ordering::Relaxed);
        let result = read_single_light(job);
        let done = done_lights.fetch_add(1, Ordering::Relaxed) + 1;
        reporter.tick(ScanPhase::Lights, folder_label, done, total_lights);
        Some(result)
    };

    // Auf Festplatten kostet jeder weitere Leser Kopfbewegung. Gemessen: zwei sind langsamer als einer.
    if is_hdd == Some(true) {
        jobs.iter().filter_map(read).collect()
    } else {
        jobs.par_iter().filter_map(read).collect()
    }
}

fn read_single_light(job: &LightReadJob) -> LightReadResult {
    let parsed = match Header::read_from_path(&job.abs_path) {
        Err(err) => Err(err.to_string()),
        Ok(header) => {
            let object_name = header.text("OBJECT").map(str::to_owned);
            let filter = header.text("FILTER").map(str::to_owned);
            let exposure_s = header.float("EXPTIME").or_else(|| header.float("EXPOSURE"));
            let gain = header.float("GAIN");
            let sensor_temp_c = header.float("CCD-TEMP");
            let focus_pos = header.integer("FOCUSPOS");
            let date_obs = crate::capture_time::date_obs(&header, exposure_s);
            let sitelong = header.float("SITELONG");
            let sitelat = header.float("SITELAT");
            // Ein unsinniger Längengrad zählt wie keiner. Sonst fehlte die Nacht, und die Datei würde jedes Mal neu gelesen.
            let longitude = sitelong.filter(|lon| (-180.0..=180.0).contains(lon));
            let night = date_obs.as_deref().and_then(|d| rules::night_of(d, longitude));

            let (ra, dec) = extract_light_coords(&header);

            let camera = extract_camera(&header);
            let site = match (sitelat, sitelong) {
                (Some(lat), Some(lon))
                    if lat.is_finite() && lon.is_finite() && lat.abs() <= 90.0 && lon.abs() <= 180.0 =>
                {
                    Some((lat, lon))
                }
                _ => None,
            };

            Ok(ParsedLightMeta {
                object_name,
                filter,
                exposure_s,
                gain,
                sensor_temp_c,
                focus_pos,
                date_obs,
                night,
                ra,
                dec,
                camera,
                site,
            })
        }
    };

    let unchanged_error = match (&parsed, &job.prev_same_error) {
        (Err(msg), Some(prev_msg)) => msg == prev_msg,
        _ => false,
    };

    LightReadResult {
        light_set_rel: job.light_set_rel.clone(),
        file: job.file.clone(),
        abs_path: job.abs_path.clone(),
        parsed,
        unchanged_error,
    }
}

fn extract_light_coords(header: &Header) -> (Option<f64>, Option<f64>) {
    let valid = |ra: f64, dec: f64| -> (Option<f64>, Option<f64>) {
        if ra.is_finite() && dec.is_finite() && dec.abs() <= 90.0 {
            let wrapped = ra.rem_euclid(360.0);
            (Some(if wrapped >= 360.0 { 0.0 } else { wrapped }), Some(dec))
        } else {
            (None, None)
        }
    };

    if let (Some(ra), Some(dec)) = (header.float("RA"), header.float("DEC"))
        && ra.is_finite()
        && dec.is_finite()
        && dec.abs() <= 90.0
    {
        return valid(ra, dec);
    }

    let (Some(v1), Some(v2)) = (header.float("CRVAL1"), header.float("CRVAL2")) else {
        return (None, None);
    };
    let starts_with_ci =
        |s: &str, prefix: &str| s.get(..prefix.len()).is_some_and(|head| head.eq_ignore_ascii_case(prefix));
    let swapped = matches!(
        (header.text("CTYPE1"), header.text("CTYPE2")),
        (Some(c1), Some(c2)) if starts_with_ci(c1, "DEC") && starts_with_ci(c2, "RA")
    );
    let (ra, dec) = if swapped { (v2, v1) } else { (v1, v2) };
    valid(ra, dec)
}

fn scan_library_lights(
    conn: &mut Connection,
    loc: &ResolvedLibraryLocation,
    need_match_summary: bool,
    ctx: LightScanCtx<'_>,
) -> Result<(), IndexError> {
    let mut existing_sets = load_existing_light_sets(conn, loc.location_id)?;
    let plan = plan_light_sync(&loc.scanned, &mut existing_sets, ctx.options.force);

    if plan.unchanged_count > 0 {
        let done = ctx.done_lights.fetch_add(plan.unchanged_count, Ordering::Relaxed) + plan.unchanged_count;
        ctx.reporter.tick(ScanPhase::Lights, &loc.scanned.folder, done, ctx.total_lights);
    }

    let results = read_lights_parallel(&plan.jobs, &loc.scanned.folder, loc.scanned.is_hdd, &ctx);
    if is_cancelled(ctx.cancel) {
        return Ok(());
    }

    record_light_issues(&results, ctx.issues);

    let has_write_results = results.iter().any(|r| !r.unchanged_error);
    let lights_changed = !plan.missing_set_ids.is_empty()
        || !plan.deleted_set_ids.is_empty()
        || !plan.deleted_light_ids.is_empty()
        || has_write_results
        || plan.present_sets.iter().any(|(rel, &rejected)| {
            existing_sets.get(rel).is_none_or(|s| s.state != "present" || s.rejected != rejected)
        });

    if !lights_changed && !need_match_summary {
        return Ok(());
    }

    let first_ms = if loc.scanned.is_initial { 0 } else { ctx.scan_started_ms };
    let mut local_sites: HashMap<(i32, i32), i64> = HashMap::new();
    let tx = conn.transaction()?;
    let added_new = if lights_changed {
        let mut sites = SiteWriteCache { global: ctx.site_cache, local: &mut local_sites };
        write_light_changes(
            &tx,
            LightWriteTarget { location_id: loc.location_id, first_ms },
            &existing_sets,
            &plan,
            &results,
            &mut sites,
        )?
    } else {
        0
    };
    if lights_changed || need_match_summary {
        // Vorläufige Zusammenfassung setzen, damit die folgende Archiv-Zuordnung OBJECT und Mitte kennt.
        refresh_project_match_summary(&tx, loc.project_id)?;
    }
    tx.commit()?;

    *ctx.new_lights += added_new;
    ctx.site_cache.extend(local_sites);
    Ok(())
}

fn mark_missing_archive_locations(
    conn: &mut Connection,
    online_roots: &[OnlineRoot],
    listed_meta: &HashMap<i64, RootListingMeta>,
    scanned_archives: &[ScannedLocation],
) -> Result<(), IndexError> {
    let mut seen_by_root: HashMap<i64, HashSet<String>> = HashMap::new();
    for loc in scanned_archives {
        seen_by_root.entry(loc.root_id).or_default().insert(loc.folder.to_lowercase());
    }

    let tx = conn.transaction()?;
    for root in online_roots.iter().filter(|r| r.role == RootRole::Archive) {
        let Some(meta) = listed_meta.get(&root.id) else {
            continue;
        };
        if !meta.complete {
            continue;
        }
        let seen = seen_by_root.get(&root.id);
        let existing: Vec<(i64, String)> = {
            let mut stmt =
                tx.prepare("SELECT id, folder FROM location WHERE root_id = ?1 AND present != 0")?;
            stmt.query_map([root.id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
        };
        for (loc_id, folder) in existing {
            let folder_lower = folder.to_lowercase();
            let present_now = seen.is_some_and(|set| set.contains(&folder_lower));
            let skipped = meta.skipped_folders.contains(&folder_lower);
            if !present_now && !skipped {
                tx.execute("UPDATE location SET present = 0 WHERE id = ?1", [loc_id])?;
                tx.execute("DELETE FROM light_set WHERE location_id = ?1 AND rejected != 0", [loc_id])?;
                tx.execute(
                    "UPDATE light_set SET state = 'missing' WHERE location_id = ?1 AND rejected = 0",
                    [loc_id],
                )?;
                tx.execute("DELETE FROM image WHERE location_id = ?1", [loc_id])?;
            }
        }
    }
    tx.commit()?;
    Ok(())
}

fn project_lacks_summary(conn: &Connection, project_id: i64) -> Result<bool, IndexError> {
    let lacks = conn
        .query_row(
            "SELECT object_code IS NULL AND center_ra IS NULL FROM project WHERE id = ?1",
            [project_id],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(false);
    Ok(lacks)
}

fn scan_archive_location(
    conn: &mut Connection,
    archive: &ScannedLocation,
    ctx: LightScanCtx<'_>,
) -> Result<Option<MergedProject>, IndexError> {
    let existing_loc: Option<(i64, i64, String, bool, LinkSource)> = conn
        .query_row(
            "SELECT id, project_id, folder, present, link_source
             FROM location
             WHERE root_id = ?1 AND folder = ?2 COLLATE NOCASE",
            params![archive.root_id, archive.folder],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, bool>(3)?,
                    r.get::<_, String>(4)?,
                ))
            },
        )
        .optional()?
        .map(|(id, pid, folder, present, src)| {
            Ok::<_, IndexError>((id, pid, folder, present, parse_link_source(&src)?))
        })
        .transpose()?;

    let mut existing_sets = match &existing_loc {
        Some((loc_id, _, _, _, _)) => load_existing_light_sets(conn, *loc_id)?,
        None => HashMap::new(),
    };

    let plan = plan_light_sync(archive, &mut existing_sets, ctx.options.force);
    if plan.unchanged_count > 0 {
        let done = ctx.done_lights.fetch_add(plan.unchanged_count, Ordering::Relaxed) + plan.unchanged_count;
        ctx.reporter.tick(ScanPhase::Lights, &archive.folder, done, ctx.total_lights);
    }

    let results = read_lights_parallel(&plan.jobs, &archive.folder, archive.is_hdd, &ctx);
    if is_cancelled(ctx.cancel) {
        return Ok(None);
    }

    record_light_issues(&results, ctx.issues);

    // OBJECT und mittlere Position des Archivordners aus unveränderten und neu gelesenen Lights bilden.
    let mut all_objects: Vec<&str> = plan.unchanged_objects.iter().map(String::as_str).collect();
    let mut all_coords: Vec<(f64, f64)> = plan.unchanged_coords.clone();
    for res in &results {
        if let Ok(meta) = &res.parsed {
            if let Some(ref obj) = meta.object_name {
                all_objects.push(obj.as_str());
            }
            if let (Some(ra), Some(dec)) = (meta.ra, meta.dec) {
                all_coords.push((ra, dec));
            }
        }
    }

    let archive_info = MatchInfo {
        folder: archive.folder.clone(),
        object_code: most_common_object(all_objects),
        center: mean_sky_position(&all_coords),
    };

    let has_write_results = results.iter().any(|r| !r.unchanged_error);
    let lights_changed = !plan.missing_set_ids.is_empty()
        || !plan.deleted_set_ids.is_empty()
        || !plan.deleted_light_ids.is_empty()
        || has_write_results
        || plan.present_sets.iter().any(|(rel, &rejected)| {
            existing_sets.get(rel).is_none_or(|s| s.state != "present" || s.rejected != rejected)
        });

    let first_ms = if archive.is_initial { 0 } else { ctx.scan_started_ms };
    let mut local_sites: HashMap<(i32, i32), i64> = HashMap::new();
    let mut merged: Option<MergedProject> = None;
    let tx = conn.transaction()?;

    let (location_id, added_new) = match existing_loc {
        Some((loc_id, old_project_id, old_folder, was_present, link_source)) => {
            // Ordner und Aufnahmen zuerst aktualisieren, damit der Filtervergleich aktuelle Daten sieht.
            let _ = sync_folders(&tx, loc_id, &archive.dirs, &archive.unread)?;
            let added_new = if lights_changed {
                let mut sites = SiteWriteCache { global: ctx.site_cache, local: &mut local_sites };
                write_light_changes(
                    &tx,
                    LightWriteTarget { location_id: loc_id, first_ms },
                    &existing_sets,
                    &plan,
                    &results,
                    &mut sites,
                )?
            } else {
                0
            };

            let solo = is_solo_archive_project(&tx, old_project_id, loc_id)?;
            if solo {
                let matched = match_archive_project(&tx, &archive_info, Some(old_project_id))?;
                match matched {
                    Some(ArchiveMatch::Library(lib_pid))
                        if !filters_conflict(&tx, lib_pid, old_project_id)? =>
                    {
                        let pair = merge::merge_matched(&tx, lib_pid, old_project_id)?;
                        if !was_present || old_folder != archive.folder {
                            tx.execute(
                                "UPDATE location SET folder = ?1, present = 1 WHERE id = ?2",
                                params![archive.folder, loc_id],
                            )?;
                        }
                        refresh_project_match_summary(&tx, pair.into)?;
                        merged = Some(pair);
                    }
                    // Solange die Bibliothek fehlt, sind das die Projekte des Nutzers, oft mehrere desselben Objekts.
                    // Hat er diesem schon etwas gegeben, bleibt es deshalb für sich.
                    Some(ArchiveMatch::ArchiveOnly(other_pid))
                        if link_source != LinkSource::User
                            && !merge::has_user_data(&tx, old_project_id)?
                            && !filters_conflict(&tx, other_pid, old_project_id)? =>
                    {
                        merge::absorb_project(&tx, other_pid, old_project_id)?;
                        if !was_present || old_folder != archive.folder || link_source != LinkSource::Auto {
                            tx.execute(
                                "UPDATE location SET folder = ?1, present = 1, link_source = 'auto' WHERE id = ?2",
                                params![archive.folder, loc_id],
                            )?;
                        }
                        refresh_project_match_summary(&tx, other_pid)?;
                        merged = Some(MergedProject { from: old_project_id, into: other_pid });
                    }
                    _ => {
                        if link_source != LinkSource::User && old_folder != archive.folder {
                            tx.execute(
                                "UPDATE project SET name = ?1 WHERE id = ?2",
                                params![archive.folder, old_project_id],
                            )?;
                        }
                        if !was_present || old_folder != archive.folder {
                            tx.execute(
                                "UPDATE location SET folder = ?1, present = 1 WHERE id = ?2",
                                params![archive.folder, loc_id],
                            )?;
                        }
                    }
                }
            } else if link_source == LinkSource::User {
                if !was_present || old_folder != archive.folder {
                    tx.execute(
                        "UPDATE location SET folder = ?1, present = 1 WHERE id = ?2",
                        params![archive.folder, loc_id],
                    )?;
                }
            } else {
                // Das bisherige Projekt hat noch andere Orte und bleibt auch dann, wenn dieser Ordner es verlässt.
                let matched_pid =
                    match_archive_project(&tx, &archive_info, None)?.map(ArchiveMatch::project_id);
                let target_pid = match matched_pid {
                    Some(pid) => pid,
                    None => {
                        tx.execute(
                            "INSERT INTO project (name, kind) VALUES (?1, 'other')",
                            [&archive.folder],
                        )?;
                        tx.last_insert_rowid()
                    }
                };

                if !was_present
                    || old_folder != archive.folder
                    || target_pid != old_project_id
                    || link_source != LinkSource::Auto
                {
                    tx.execute(
                        "UPDATE location
                         SET folder = ?1, present = 1, project_id = ?2, link_source = 'auto'
                         WHERE id = ?3",
                        params![archive.folder, target_pid, loc_id],
                    )?;
                }
                if target_pid != old_project_id {
                    crate::planning::follow_moved_location(&tx, loc_id, old_project_id, target_pid)?;
                }
            }
            (loc_id, added_new)
        }
        None => {
            let target_pid = match match_archive_project(&tx, &archive_info, None)? {
                Some(m) => m.project_id(),
                None => {
                    tx.execute("INSERT INTO project (name, kind) VALUES (?1, 'other')", [&archive.folder])?;
                    tx.last_insert_rowid()
                }
            };
            tx.execute(
                "INSERT INTO location (project_id, root_id, folder, link_source, present)
                 VALUES (?1, ?2, ?3, 'auto', 1)",
                params![target_pid, archive.root_id, archive.folder],
            )?;
            let loc_id = tx.last_insert_rowid();
            let _ = sync_folders(&tx, loc_id, &archive.dirs, &archive.unread)?;
            let added_new = if lights_changed {
                let mut sites = SiteWriteCache { global: ctx.site_cache, local: &mut local_sites };
                write_light_changes(
                    &tx,
                    LightWriteTarget { location_id: loc_id, first_ms },
                    &existing_sets,
                    &plan,
                    &results,
                    &mut sites,
                )?
            } else {
                0
            };
            (loc_id, added_new)
        }
    };
    tx.commit()?;

    *ctx.new_lights += added_new;
    ctx.site_cache.extend(local_sites);

    if is_cancelled(ctx.cancel) {
        return Ok(merged);
    }
    let img_ctx = ImageScanCtx {
        phase: ScanPhase::Lights,
        options: ctx.options,
        reporter: ctx.reporter,
        cancel: ctx.cancel,
        headers_read: ctx.headers_read,
        done: ctx.done_lights,
        total: ctx.total_lights,
        issues: ctx.issues,
    };
    let _ = scan_location_images(conn, location_id, archive, false, img_ctx)?;
    Ok(merged)
}

fn is_solo_archive_project(conn: &Connection, project_id: i64, location_id: i64) -> Result<bool, IndexError> {
    let other_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM location WHERE project_id = ?1 AND id != ?2",
        params![project_id, location_id],
        |r| r.get(0),
    )?;
    Ok(other_count == 0)
}

/// Häufigster nicht-leerer Filter (getrimmt, klein geschrieben) der nicht aussortierten, gültigen Einzelaufnahmen
/// eines Projekts. Doppelte Aufnahmen zählen einmal.
fn most_common_project_filter(conn: &Connection, project_id: i64) -> Result<Option<String>, IndexError> {
    let rejected = load_project_rejected_lights(conn, project_id)?;
    let mut stmt = conn.prepare(
        "SELECT li.file_name, li.size_bytes, li.filter
         FROM light li
         JOIN light_set ls ON ls.id = li.light_set_id
         JOIN location l ON l.id = ls.location_id
         WHERE l.project_id = ?1
           AND ls.rejected = 0
           AND li.error IS NULL
           AND li.filter IS NOT NULL",
    )?;
    let mut seen: HashSet<(String, i64)> = HashSet::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut rows = stmt.query([project_id])?;
    while let Some(row) = rows.next()? {
        let file_name: String = row.get(0)?;
        let size_bytes: i64 = row.get(1)?;
        let filter: String = row.get(2)?;
        let identity = (file_name.to_lowercase(), size_bytes);
        if rejected.contains(&identity) || !seen.insert(identity) {
            continue;
        }
        let trimmed = filter.trim();
        if trimmed.is_empty() {
            continue;
        }
        *counts.entry(trimmed.to_lowercase()).or_insert(0) += 1;
    }
    Ok(counts
        .into_iter()
        .max_by(|(ka, ca), (kb, cb)| ca.cmp(cb).then_with(|| kb.cmp(ka)))
        .map(|(filter, _)| filter))
}

fn filters_conflict(conn: &Connection, project_a: i64, project_b: i64) -> Result<bool, IndexError> {
    let Some(filter_a) = most_common_project_filter(conn, project_a)? else {
        return Ok(false);
    };
    let Some(filter_b) = most_common_project_filter(conn, project_b)? else {
        return Ok(false);
    };
    Ok(filter_a != filter_b)
}

fn match_archive_project(
    conn: &Connection,
    archive_info: &MatchInfo,
    exclude_project_id: Option<i64>,
) -> Result<Option<ArchiveMatch>, IndexError> {
    // Zuerst gegen Projekte mit Bibliotheksordner prüfen.
    let mut lib_ids: Vec<i64> = Vec::new();
    let mut lib_infos: Vec<MatchInfo> = Vec::new();
    let mut seen_ids: HashSet<i64> = HashSet::new();
    {
        let mut stmt = conn.prepare(
            "SELECT p.id, l.folder, p.object_code, p.center_ra, p.center_dec
             FROM project p
             JOIN location l ON l.project_id = p.id
             WHERE l.link_source = 'library'
             ORDER BY p.id, l.id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<f64>>(3)?,
                r.get::<_, Option<f64>>(4)?,
            ))
        })?;
        for row in rows {
            let (pid, folder, object_code, ra, dec) = row?;
            if seen_ids.insert(pid) {
                lib_ids.push(pid);
                lib_infos.push(MatchInfo { folder, object_code, center: ra.zip(dec) });
            }
        }
    }

    if let Some(idx) = rules::match_archive(archive_info, &lib_infos) {
        return Ok(Some(ArchiveMatch::Library(lib_ids[idx])));
    }

    // Danach gegen andere reine Archivprojekte prüfen (z. B. zwei Archivwurzeln ohne Bibliothek).
    let mut arch_ids: Vec<i64> = Vec::new();
    let mut arch_infos: Vec<MatchInfo> = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT p.id, p.name, p.object_code, p.center_ra, p.center_dec
             FROM project p
             WHERE NOT EXISTS (
                 SELECT 1 FROM location l WHERE l.project_id = p.id AND l.link_source = 'library'
             )
             ORDER BY p.id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<f64>>(3)?,
                r.get::<_, Option<f64>>(4)?,
            ))
        })?;
        for row in rows {
            let (pid, name, object_code, ra, dec) = row?;
            if exclude_project_id == Some(pid) {
                continue;
            }
            arch_ids.push(pid);
            arch_infos.push(MatchInfo { folder: name, object_code, center: ra.zip(dec) });
        }
    }

    if let Some(idx) = rules::match_archive(archive_info, &arch_infos) {
        return Ok(Some(ArchiveMatch::ArchiveOnly(arch_ids[idx])));
    }
    Ok(None)
}

struct LightWriteTarget {
    location_id: i64,
    first_ms: i64,
}

struct SiteWriteCache<'a> {
    global: &'a HashMap<(i32, i32), i64>,
    local: &'a mut HashMap<(i32, i32), i64>,
}

fn write_light_changes(
    tx: &Connection,
    target: LightWriteTarget,
    existing_sets: &HashMap<String, ExistingLightSet>,
    plan: &PlannedLightSync,
    results: &[LightReadResult],
    sites: &mut SiteWriteCache<'_>,
) -> Result<u32, IndexError> {
    if !plan.deleted_set_ids.is_empty() {
        let mut delete_set = tx.prepare("DELETE FROM light_set WHERE id = ?1")?;
        for ls_id in &plan.deleted_set_ids {
            delete_set.execute([*ls_id])?;
        }
    }

    if !plan.missing_set_ids.is_empty() {
        let mut mark_missing = tx.prepare("UPDATE light_set SET state = 'missing' WHERE id = ?1")?;
        for ls_id in &plan.missing_set_ids {
            mark_missing.execute([*ls_id])?;
        }
    }

    if !plan.deleted_light_ids.is_empty() {
        let mut del_light = tx.prepare("DELETE FROM light WHERE id = ?1")?;
        for light_id in &plan.deleted_light_ids {
            del_light.execute([*light_id])?;
        }
    }

    let mut set_ids: HashMap<String, i64> = HashMap::new();
    {
        let mut mark_present =
            tx.prepare("UPDATE light_set SET state = 'present', rejected = ?1 WHERE id = ?2")?;
        let mut insert_set = tx.prepare(
            "INSERT INTO light_set (location_id, rel_path, state, rejected) VALUES (?1, ?2, 'present', ?3)",
        )?;

        for (rel_path, &rejected) in &plan.present_sets {
            if let Some(existing) = existing_sets.get(rel_path) {
                if existing.state != "present" || existing.rejected != rejected {
                    mark_present.execute(params![rejected, existing.id])?;
                }
                set_ids.insert(rel_path.clone(), existing.id);
            } else {
                insert_set.execute(params![target.location_id, rel_path, rejected])?;
                set_ids.insert(rel_path.clone(), tx.last_insert_rowid());
            }
        }
    }

    let mut new_lights: u32 = 0;
    if results.iter().any(|r| !r.unchanged_error) {
        let mut upsert_light = tx.prepare(
            "INSERT INTO light (
                 light_set_id, file_name, size_bytes, modified_ms,
                 object_name, filter, exposure_s, gain, sensor_temp_c,
                 focus_pos, date_obs, night, ra, dec, camera, site_id, site_assumed, error
             ) VALUES (
                 ?1, ?2, ?3, ?4,
                 ?5, ?6, ?7, ?8, ?9,
                 ?10, ?11, ?12, ?13, ?14, ?15, ?16, 0, ?17
             )
             ON CONFLICT(light_set_id, file_name) DO UPDATE SET
                 size_bytes = excluded.size_bytes,
                 modified_ms = excluded.modified_ms,
                 object_name = excluded.object_name,
                 filter = excluded.filter,
                 exposure_s = excluded.exposure_s,
                 gain = excluded.gain,
                 sensor_temp_c = excluded.sensor_temp_c,
                 focus_pos = excluded.focus_pos,
                 date_obs = excluded.date_obs,
                 night = excluded.night,
                 ra = excluded.ra,
                 dec = excluded.dec,
                 camera = excluded.camera,
                 -- Ein angenommener Ort bleibt, solange die Datei keinen eigenen nennt. Sonst stünden die Aufnahmen
                 -- nach einem abgebrochenen Einlesen ohne Ort da. Rechts vom Gleich gelten die alten Werte.
                 site_id = CASE
                     WHEN excluded.site_id IS NULL AND excluded.error IS NULL AND light.site_assumed != 0
                     THEN light.site_id ELSE excluded.site_id END,
                 site_assumed = CASE
                     WHEN excluded.site_id IS NULL AND excluded.error IS NULL AND light.site_assumed != 0
                     THEN 1 ELSE 0 END,
                 error = excluded.error",
        )?;
        let mut insert_seen = tx.prepare(
            "INSERT OR IGNORE INTO light_seen (file_name, size_bytes, first_ms) VALUES (?1, ?2, ?3)",
        )?;

        for res in results {
            if res.unchanged_error {
                continue;
            }
            let Some(&ls_id) = set_ids.get(&res.light_set_rel) else {
                continue;
            };
            let size_i64 = u64_to_i64(res.file.size_bytes);
            match &res.parsed {
                Ok(meta) => {
                    let site_id = match meta.site {
                        Some((lat, lon)) => Some(resolve_site_id(tx, sites, lat, lon)?),
                        None => None,
                    };
                    upsert_light.execute(params![
                        ls_id,
                        res.file.file_name,
                        size_i64,
                        res.file.modified_ms,
                        meta.object_name,
                        meta.filter,
                        meta.exposure_s,
                        meta.gain,
                        meta.sensor_temp_c,
                        meta.focus_pos,
                        meta.date_obs,
                        meta.night,
                        meta.ra,
                        meta.dec,
                        meta.camera,
                        site_id,
                        Option::<&str>::None,
                    ])?;
                }
                Err(message) => {
                    upsert_light.execute(params![
                        ls_id,
                        res.file.file_name,
                        size_i64,
                        res.file.modified_ms,
                        Option::<&str>::None,
                        Option::<&str>::None,
                        Option::<f64>::None,
                        Option::<f64>::None,
                        Option::<f64>::None,
                        Option::<i64>::None,
                        Option::<&str>::None,
                        Option::<&str>::None,
                        Option::<f64>::None,
                        Option::<f64>::None,
                        Option::<&str>::None,
                        Option::<i64>::None,
                        Some(message.as_str()),
                    ])?;
                }
            }
            let inserted = insert_seen.execute(params![res.file.file_name, size_i64, target.first_ms])?;
            if inserted > 0 && target.first_ms > 0 {
                new_lights += 1;
            }
        }
    }

    Ok(new_lights)
}

fn reopen_done_projects(tx: &Connection, scan_started_ms: i64) -> Result<Vec<i64>, IndexError> {
    let done_projects: HashMap<i64, i64> = {
        let mut stmt = tx.prepare("SELECT id, status_ms FROM project WHERE status = 'done'")?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?.unwrap_or(0).max(0))))?;
        let mut map = HashMap::new();
        for row in rows {
            let (id, threshold) = row?;
            map.insert(id, threshold);
        }
        map
    };
    let Some(&min_threshold) = done_projects.values().min() else {
        return Ok(Vec::new());
    };

    let newer_seen: HashMap<(String, i64), i64> = {
        let mut stmt =
            tx.prepare("SELECT file_name, size_bytes, first_ms FROM light_seen WHERE first_ms > ?1")?;
        let mut rows = stmt.query([min_threshold])?;
        let mut map = HashMap::new();
        while let Some(row) = rows.next()? {
            let name: String = row.get(0)?;
            let size: i64 = row.get(1)?;
            let first_ms: i64 = row.get(2)?;
            map.insert((name.to_lowercase(), size), first_ms);
        }
        map
    };
    if newer_seen.is_empty() {
        return Ok(Vec::new());
    }

    let rejected = load_rejected_lights(tx)?;
    let mut to_reopen: BTreeSet<i64> = BTreeSet::new();
    {
        let mut stmt = tx.prepare(
            "SELECT p.id, li.file_name, li.size_bytes
             FROM project p
             JOIN location l ON l.project_id = p.id
             JOIN light_set ls ON ls.location_id = l.id
             JOIN light li ON li.light_set_id = ls.id
             WHERE p.status = 'done' AND ls.rejected = 0",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let project_id: i64 = row.get(0)?;
            if to_reopen.contains(&project_id) {
                continue;
            }
            let Some(&threshold) = done_projects.get(&project_id) else {
                continue;
            };
            let file_name: String = row.get(1)?;
            let size_bytes: i64 = row.get(2)?;
            let key = (file_name.to_lowercase(), size_bytes);
            if newer_seen.get(&key).is_some_and(|&first_ms| first_ms > threshold)
                && !is_rejected_in_project(&rejected, project_id, &key)
            {
                to_reopen.insert(project_id);
            }
        }
    }

    if !to_reopen.is_empty() {
        let mut update = tx.prepare("UPDATE project SET status = 'open', reopened_ms = ?1 WHERE id = ?2")?;
        for &project_id in &to_reopen {
            update.execute(params![scan_started_ms, project_id])?;
        }
    }

    Ok(to_reopen.into_iter().collect())
}

fn resolve_site_id(
    tx: &Connection,
    sites: &mut SiteWriteCache<'_>,
    lat: f64,
    lon: f64,
) -> Result<i64, IndexError> {
    let lat_c = (lat * 100.0).round() as i32;
    let lon_c = (lon * 100.0).round() as i32;
    let key = (lat_c, lon_c);

    if let Some(&id) = sites.global.get(&key).or_else(|| sites.local.get(&key)) {
        return Ok(id);
    }

    let lat_r = f64::from(lat_c) / 100.0;
    let lon_r = f64::from(lon_c) / 100.0;
    tx.execute("INSERT OR IGNORE INTO site (latitude, longitude) VALUES (?1, ?2)", params![lat_r, lon_r])?;
    let id: i64 = tx.query_row(
        "SELECT id FROM site WHERE latitude = ?1 AND longitude = ?2",
        params![lat_r, lon_r],
        |r| r.get(0),
    )?;
    sites.local.insert(key, id);
    Ok(id)
}

fn record_light_issues(results: &[LightReadResult], issues: &mut Vec<ScanIssue>) {
    for res in results {
        if let Err(ref message) = res.parsed {
            issues.push(ScanIssue { path: res.abs_path.clone(), message: message.clone() });
        }
    }
}

fn load_online_projects(conn: &Connection) -> Result<Vec<(i64, String)>, IndexError> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT p.id, p.name
         FROM project p
         JOIN location l ON l.project_id = p.id
         JOIN root r ON r.id = l.root_id
         WHERE r.online = 1
         ORDER BY p.id",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect::<rusqlite::Result<_>>().map_err(IndexError::from)
}

fn extract_camera(header: &Header) -> Option<String> {
    if let Some(creator) = header.text("CREATOR") {
        let stripped =
            if creator.len() >= 4 && creator.is_char_boundary(4) && creator[..4].eq_ignore_ascii_case("zwo ")
            {
                &creator[4..]
            } else {
                creator
            };
        let trimmed = stripped.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    if let Some(instrume) = header.text("INSTRUME") {
        let trimmed = instrume.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    if let Some(telescop) = header.text("TELESCOP") {
        // Hinter dem ersten '_' steht bei manchen Teleskopen eine Seriennummer.
        let before_underscore = telescop.split('_').next().unwrap_or(telescop).trim();
        if !before_underscore.is_empty() {
            return Some(before_underscore.to_owned());
        }
    }
    None
}

fn image_kind_of(file_name: &str) -> Option<ImageKind> {
    let ext = Path::new(file_name).extension()?.to_str()?;
    if ext.eq_ignore_ascii_case("fit") || ext.eq_ignore_ascii_case("fits") || ext.eq_ignore_ascii_case("fts")
    {
        Some(ImageKind::Fits)
    } else if ext.eq_ignore_ascii_case("jpg")
        || ext.eq_ignore_ascii_case("jpeg")
        || ext.eq_ignore_ascii_case("png")
        || ext.eq_ignore_ascii_case("tif")
        || ext.eq_ignore_ascii_case("tiff")
    {
        Some(ImageKind::Raster)
    } else {
        None
    }
}

fn is_fits_file(file_name: &str) -> bool {
    image_kind_of(file_name) == Some(ImageKind::Fits)
}

fn file_stem_str(file_name: &str) -> &str {
    Path::new(file_name).file_stem().and_then(|s| s.to_str()).unwrap_or(file_name)
}

fn is_reparse_point(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        false
    }
}

fn is_hidden_dir(name: &str, meta: &std::fs::Metadata) -> bool {
    if name.starts_with('.') {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_HIDDEN: u32 = 0x0002;
        (meta.file_attributes() & FILE_ATTRIBUTE_HIDDEN) != 0
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        false
    }
}
