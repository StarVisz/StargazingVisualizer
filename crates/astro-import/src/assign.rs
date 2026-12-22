//! Aufnahmen vom Gerät mit dem Index vergleichen und Zielordner vorschlagen.

use crate::ImportError;
use crate::device::{DeviceContent, DeviceLight};
use crate::names::{check_folder_name, evening_of, folder_name};
use astro_index::Library;
use astro_index::model::{LightPlace, LightSetFiles, LocationRow, ProjectCard, RootRole};
use astro_index::rules;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

const MAX_FOLDER_NAME_LEN: usize = 80;

/// Objektnamen aus dem Katalog, getrennt, damit Tests keinen echten Katalog brauchen.
pub trait ObjectNames {
    /// Objekt zu einer Bezeichnung wie `C 9`, `SH2-155` oder `Regulus`.
    fn resolve(&self, code: &str) -> Option<ResolvedObject>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedObject {
    /// Stabile Kennung. Zwei Bezeichnungen mit derselben Kennung meinen dasselbe Objekt (`C 9` und `Sh2-155`).
    pub id: String,
    /// Geläufigste Bezeichnung, z. B. `Sh2-155`.
    pub code: String,
    /// Deutscher Name, falls bekannt.
    pub name: Option<String>,
}

impl ObjectNames for astro_sky::Catalog {
    fn resolve(&self, code: &str) -> Option<ResolvedObject> {
        astro_sky::Catalog::resolve(self, code)
            .map(|object| ResolvedObject { id: object.id, code: object.code, name: object.name })
    }
}

/// Ohne geladenen Katalog: Es zählen nur die Bezeichnungen aus den Dateinamen.
pub struct NoNames;

impl ObjectNames for NoNames {
    fn resolve(&self, _code: &str) -> Option<ResolvedObject> {
        None
    }
}

/// Aufnahmen eines Geräteordners mit demselben Filter.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportGroup {
    /// Fest für denselben Inhalt: `<Ordnername klein geschrieben>|<Filter klein geschrieben>`.
    pub key: String,
    /// Z. B. `F:\MyWorks\NGC 2237_sub`.
    pub source_dir: PathBuf,
    /// Deutscher Name aus dem Katalog, sonst die Bezeichnung aus dem Dateinamen.
    pub name: String,
    /// Geläufigste Bezeichnung laut Katalog, sonst die aus dem Dateinamen.
    pub code: String,
    pub mosaic: bool,
    /// Wie im Dateinamen: `LP`, `IRCUT`.
    pub filter: String,
    /// Neue Aufnahmen, also solche, die der Index nicht kennt. Die Dateinamen braucht nur der Plan.
    #[serde(skip)]
    pub new_files: Vec<String>,
    pub new_count: u32,
    pub new_bytes: u64,
    pub new_seconds: f64,
    /// Verschiedene Einzelbelichtungen der neuen Aufnahmen in Sekunden, aufsteigend.
    pub exposures: Vec<f64>,
    /// Nächte der neuen Aufnahmen als Datum des Abends, aufsteigend.
    pub nights: Vec<String>,
    /// Schon in Bibliothek, Archiv oder unter den aussortierten.
    pub known_count: u32,
    /// Früher schon einmal da, inzwischen gelöscht. Kommt nur mit, wenn der Nutzer es ausdrücklich will.
    #[serde(skip)]
    pub gone_files: Vec<String>,
    pub gone_count: u32,
    pub gone_bytes: u64,
    #[serde(skip)]
    pub preview: Option<PathBuf>,
    pub target: ImportTarget,
}

/// Aufnahmen eines Archivordners, die in der Bibliothek fehlen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchivedFiles {
    pub light_set_id: i64,
    /// Dateinamen in diesem Ordner.
    pub files: Vec<String>,
}

/// Wohin kopiert wird.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ImportTarget {
    Project {
        project_id: i64,
        /// Ordnername des Projekts.
        folder: String,
        lights_dir: PathBuf,
        /// Nicht aussortierte Aufnahmen dieses Projekts, die nur im Archiv liegen und deren Laufwerk da ist: Zahl,
        /// Bytes und ihre Dateien je Archivordner, zum gemeinsamen Stacken zurückholbar.
        archived_count: u32,
        archived_bytes: u64,
        #[serde(skip)]
        archived: Vec<ArchivedFiles>,
    },
    NewFolder {
        folder: String,
        lights_dir: PathBuf,
        /// Das Objekt gibt es schon mit anderem Filter, oder es kommt gerade mit beiden neu dazu. Deshalb der eigene
        /// Ordner mit dem Filter im Namen.
        other_filter: bool,
    },
}

/// Vergleicht den Inhalt des Geräts mit dem Index.
/// Sortiert: zuerst Gruppen mit neuen Aufnahmen (jüngste Nacht zuerst, dann Name), danach der Rest nach Name.
pub fn suggest(
    library: &Library,
    names: &dyn ObjectNames,
    content: &DeviceContent,
) -> Result<Vec<ImportGroup>, ImportError> {
    if content.folders.is_empty() {
        return Ok(Vec::new());
    }

    let projects = library.projects()?;
    let storage = library.storage()?;
    let light_sets = library.light_set_files()?;
    let known = library.known_lights()?;
    let lib_roots = reachable_library_roots(library)?;
    let first_lib_root = lib_roots.first().map(PathBuf::as_path);

    let mut locations_by_project: HashMap<i64, Vec<LocationRow>> =
        storage.projects.into_iter().map(|project| (project.id, project.locations)).collect();
    let mut sets_by_project: HashMap<i64, Vec<&LightSetFiles>> = HashMap::new();
    for ls in &light_sets {
        sets_by_project.entry(ls.project_id).or_default().push(ls);
    }

    let mut used_folder_names = collect_used_folder_names(&projects, &lib_roots);
    for locations in locations_by_project.values() {
        for loc in locations.iter().filter(|loc| loc.role == RootRole::Library) {
            if let Some(name) = loc.path.file_name() {
                used_folder_names.insert(name.to_string_lossy().to_lowercase());
            }
        }
    }

    let project_infos: Vec<ProjectInfo<'_>> = projects
        .into_iter()
        .map(|card| {
            let locations = locations_by_project.remove(&card.id).unwrap_or_default();
            let sets = sets_by_project.remove(&card.id).unwrap_or_default();
            let has_library_location = locations.iter().any(|loc| loc.role == RootRole::Library);
            let is_mosaic = is_project_mosaic(&sets);
            let dominant_filter = card
                .exposure
                .by_filter
                .first()
                .map(|entry| entry.filter.trim().to_owned())
                .filter(|filter| !filter.is_empty());
            let resolved = card.object_code.as_deref().and_then(|code| names.resolve(code));
            ProjectInfo {
                card,
                locations,
                light_sets: sets,
                has_library_location,
                is_mosaic,
                dominant_filter,
                resolved,
            }
        })
        .collect();

    let mut pending_groups: Vec<PendingGroup> = Vec::new();

    for folder in &content.folders {
        if folder.lights.is_empty() {
            continue;
        }
        let dir_name = folder
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| folder.path.to_string_lossy().into_owned());

        let mut by_filter: BTreeMap<String, Vec<&DeviceLight>> = BTreeMap::new();
        for light in &folder.lights {
            by_filter.entry(light.name.filter.to_lowercase()).or_default().push(light);
        }

        for (filter_lower, mut group_lights) in by_filter {
            group_lights.sort_by(|a, b| {
                a.file_name
                    .to_lowercase()
                    .cmp(&b.file_name.to_lowercase())
                    .then_with(|| a.file_name.cmp(&b.file_name))
            });

            let Some(first_light) = group_lights.first() else {
                continue;
            };
            let filter = first_light.name.filter.clone();
            let mosaic_count = group_lights.iter().filter(|light| light.name.mosaic).count();
            let mosaic = mosaic_count * 2 > group_lights.len();
            let raw_code = most_common_object(&group_lights);
            let resolved = names.resolve(&raw_code);

            let catalog_name = resolved
                .as_ref()
                .and_then(|obj| obj.name.as_deref())
                .map(str::trim)
                .filter(|name| !name.is_empty());
            let catalog_code = resolved
                .as_ref()
                .map(|obj| obj.code.trim())
                .filter(|code| !code.is_empty());

            let name = catalog_name.unwrap_or(&raw_code).to_owned();
            let code = catalog_code.unwrap_or(&raw_code).to_owned();

            let mut new_files: Vec<String> = Vec::new();
            let mut new_count: u32 = 0;
            let mut new_bytes: u64 = 0;
            let mut new_seconds: f64 = 0.0;
            let mut exposures: Vec<f64> = Vec::new();
            let mut nights_set: BTreeSet<String> = BTreeSet::new();
            let mut known_count: u32 = 0;
            let mut gone_files: Vec<String> = Vec::new();
            let mut gone_count: u32 = 0;
            let mut gone_bytes: u64 = 0;

            for light in &group_lights {
                let lookup_key = (light.file_name.to_lowercase(), light.size_bytes);
                match known.get(&lookup_key).map(|entry| entry.place) {
                    Some(LightPlace::Library | LightPlace::Archive | LightPlace::Rejected) => {
                        known_count = known_count.saturating_add(1);
                    }
                    Some(LightPlace::Gone) => {
                        gone_files.push(light.file_name.clone());
                        gone_count = gone_count.saturating_add(1);
                        gone_bytes = gone_bytes.saturating_add(light.size_bytes);
                    }
                    None => {
                        new_files.push(light.file_name.clone());
                        new_count = new_count.saturating_add(1);
                        new_bytes = new_bytes.saturating_add(light.size_bytes);
                        new_seconds += light.name.exposure_s;
                        exposures.push(light.name.exposure_s);
                        if let Some(night) = evening_of(&light.name.local_time) {
                            nights_set.insert(night);
                        }
                    }
                }
            }

            exposures.sort_by(f64::total_cmp);
            exposures.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
            let nights: Vec<String> = nights_set.into_iter().collect();
            let key = format!("{}|{filter_lower}", dir_name.to_lowercase());
            let identity = GroupIdentity {
                object: object_identity(&raw_code, resolved.as_ref()),
                mosaic,
                filter_lower,
            };

            pending_groups.push(PendingGroup {
                key,
                source_dir: folder.path.clone(),
                name,
                code,
                raw_code,
                resolved,
                mosaic,
                filter,
                new_files,
                new_count,
                new_bytes,
                new_seconds,
                exposures,
                nights,
                known_count,
                gone_files,
                gone_count,
                gone_bytes,
                preview: folder.preview.clone(),
                identity,
            });
        }
    }

    // Zuerst in die endgültige Reihenfolge bringen, damit bei Namenskollisionen neue Gruppen Vorrang behalten.
    pending_groups.sort_by(|a, b| {
        (b.new_count > 0)
            .cmp(&(a.new_count > 0))
            .then_with(|| b.nights.last().cmp(&a.nights.last()))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.filter.to_lowercase().cmp(&b.filter.to_lowercase()))
            .then_with(|| a.key.cmp(&b.key))
    });

    // Kommt ein Objekt mit zwei Filtern zugleich neu dazu, braucht jeder seinen Ordner, und der Name soll sagen, welcher.
    let mut new_filters: HashMap<(ObjectIdentity, bool), BTreeSet<String>> = HashMap::new();
    for pending in pending_groups.iter().filter(|pending| pending.new_count > 0) {
        let GroupIdentity { object, mosaic, filter_lower } = pending.identity.clone();
        new_filters.entry((object, mosaic)).or_default().insert(filter_lower);
    }

    let mut assigned_new_folders: HashMap<GroupIdentity, (String, PathBuf)> = HashMap::new();
    let mut groups: Vec<ImportGroup> = Vec::with_capacity(pending_groups.len());

    for pending in pending_groups {
        let mut exact_matches: Vec<&ProjectInfo<'_>> = Vec::new();
        let mut other_filter = new_filters
            .get(&(pending.identity.object.clone(), pending.mosaic))
            .is_some_and(|filters| filters.iter().any(|filter| *filter != pending.identity.filter_lower));

        for project in &project_infos {
            if project.card.exposure.count == 0 || project.is_mosaic != pending.mosaic {
                continue;
            }
            let Some(proj_code) = project.card.object_code.as_deref() else {
                continue;
            };
            if !same_object(&pending.raw_code, pending.resolved.as_ref(), proj_code, project.resolved.as_ref()) {
                continue;
            }
            if let Some(proj_filter) = project.dominant_filter.as_deref() {
                if proj_filter.eq_ignore_ascii_case(&pending.filter) {
                    exact_matches.push(project);
                } else {
                    other_filter = true;
                }
            }
        }

        let target = if let Some(best) = exact_matches.into_iter().min_by(|a, b| {
            b.card
                .last_night
                .cmp(&a.card.last_night)
                .then_with(|| b.has_library_location.cmp(&a.has_library_location))
                .then_with(|| a.card.id.cmp(&b.card.id))
        }) {
            build_project_target(
                best.card.id,
                &best.card.name,
                &best.locations,
                &best.light_sets,
                first_lib_root,
            )?
        } else {
            let (folder, lights_dir) = if let Some((folder, lights_dir)) = assigned_new_folders.get(&pending.identity)
            {
                (folder.clone(), lights_dir.clone())
            } else {
                let lib_root = first_lib_root.ok_or_else(|| {
                    ImportError::Invalid(String::from("Kein Bibliotheksordner ist gerade erreichbar."))
                })?;
                let catalog_name = pending
                    .resolved
                    .as_ref()
                    .and_then(|obj| obj.name.as_deref())
                    .map(str::trim)
                    .filter(|name| !name.is_empty());
                let filter_for_name = other_filter.then_some(pending.filter.as_str());
                let base_name = folder_name(catalog_name, &pending.code, pending.mosaic, filter_for_name);
                let unique = pick_unique_folder_name(&base_name, &used_folder_names);
                let lights_dir = lib_root.join(&unique).join("lights");
                used_folder_names.insert(unique.to_lowercase());
                assigned_new_folders.insert(pending.identity.clone(), (unique.clone(), lights_dir.clone()));
                (unique, lights_dir)
            };
            ImportTarget::NewFolder { folder, lights_dir, other_filter }
        };

        groups.push(ImportGroup {
            key: pending.key,
            source_dir: pending.source_dir,
            name: pending.name,
            code: pending.code,
            mosaic: pending.mosaic,
            filter: pending.filter,
            new_files: pending.new_files,
            new_count: pending.new_count,
            new_bytes: pending.new_bytes,
            new_seconds: pending.new_seconds,
            exposures: pending.exposures,
            nights: pending.nights,
            known_count: pending.known_count,
            gone_files: pending.gone_files,
            gone_count: pending.gone_count,
            gone_bytes: pending.gone_bytes,
            preview: pending.preview,
            target,
        });
    }

    Ok(groups)
}

/// Ziel für ein vom Nutzer gewähltes Projekt. Unbekannte ID: `Index(NotFound)`.
pub fn target_for_project(library: &Library, project_id: i64) -> Result<ImportTarget, ImportError> {
    let detail = library.project(project_id)?;
    let all_sets = library.light_set_files()?;
    let project_sets: Vec<&LightSetFiles> = all_sets.iter().filter(|ls| ls.project_id == project_id).collect();
    let lib_roots = reachable_library_roots(library)?;
    build_project_target(
        project_id,
        &detail.card.name,
        &detail.locations,
        &project_sets,
        lib_roots.first().map(PathBuf::as_path),
    )
}

/// Ziel für einen vom Nutzer benannten neuen Ordner. `Invalid` mit deutscher Begründung bei ungültigem Namen
/// ([`crate::check_folder_name`]), wenn es in einem Bibliotheksordner schon einen Ordner oder ein Projekt dieses Namens
/// gibt, oder wenn kein Bibliotheksordner erreichbar ist.
pub fn target_for_folder(library: &Library, folder: &str) -> Result<ImportTarget, ImportError> {
    new_folder_target(library, |used| {
        if used.contains(&folder.to_lowercase()) {
            return Err(ImportError::Invalid(format!(
                "Einen Ordner oder ein Projekt mit dem Namen „{folder}“ gibt es schon."
            )));
        }
        Ok(folder.to_owned())
    })
}

/// Wie [`target_for_folder`], hängt bei einem vergebenen Namen aber `_2`, `_3` … an und kürzt ihn dafür, wenn nötig.
pub fn target_for_free_folder(library: &Library, base: &str) -> Result<ImportTarget, ImportError> {
    new_folder_target(library, |used| Ok(pick_unique_folder_name(base, used)))
}

fn new_folder_target(
    library: &Library,
    pick: impl FnOnce(&HashSet<String>) -> Result<String, ImportError>,
) -> Result<ImportTarget, ImportError> {
    let lib_roots = reachable_library_roots(library)?;
    let Some(first_lib_root) = lib_roots.first() else {
        return Err(ImportError::Invalid(String::from("Kein Bibliotheksordner ist gerade erreichbar.")));
    };
    let folder = pick(&collect_used_folder_names(&library.projects()?, &lib_roots))?;
    check_folder_name(&folder).map_err(ImportError::Invalid)?;
    let lights_dir = first_lib_root.join(&folder).join("lights");
    Ok(ImportTarget::NewFolder { folder, lights_dir, other_filter: false })
}

struct ProjectInfo<'a> {
    card: ProjectCard,
    locations: Vec<LocationRow>,
    light_sets: Vec<&'a LightSetFiles>,
    has_library_location: bool,
    is_mosaic: bool,
    dominant_filter: Option<String>,
    resolved: Option<ResolvedObject>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum ObjectIdentity {
    Catalog(String),
    Code(String),
    Raw(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct GroupIdentity {
    object: ObjectIdentity,
    mosaic: bool,
    filter_lower: String,
}

struct PendingGroup {
    key: String,
    source_dir: PathBuf,
    name: String,
    code: String,
    raw_code: String,
    resolved: Option<ResolvedObject>,
    mosaic: bool,
    filter: String,
    new_files: Vec<String>,
    new_count: u32,
    new_bytes: u64,
    new_seconds: f64,
    exposures: Vec<f64>,
    nights: Vec<String>,
    known_count: u32,
    gone_files: Vec<String>,
    gone_count: u32,
    gone_bytes: u64,
    preview: Option<PathBuf>,
    identity: GroupIdentity,
}

fn build_project_target(
    project_id: i64,
    project_name: &str,
    locations: &[LocationRow],
    project_light_sets: &[&LightSetFiles],
    first_lib_root: Option<&Path>,
) -> Result<ImportTarget, ImportError> {
    let lib_location = locations
        .iter()
        .filter(|loc| loc.role == RootRole::Library)
        .min_by(|a, b| b.available.cmp(&a.available).then_with(|| a.id.cmp(&b.id)));

    let (folder, lights_dir) = if let Some(lib_loc) = lib_location {
        let folder = folder_name_of_location(lib_loc, project_name);
        let best_lights = project_light_sets
            .iter()
            .filter(|ls| ls.location_id == lib_loc.id && !ls.rejected && ls.available && !ls.files.is_empty())
            .max_by(|a, b| a.files.len().cmp(&b.files.len()).then_with(|| b.light_set_id.cmp(&a.light_set_id)));
        let lights_dir = match best_lights {
            Some(ls) => ls.path.clone(),
            None => lib_loc.path.join("lights"),
        };
        (folder, lights_dir)
    } else {
        let arch_location = locations
            .iter()
            .filter(|loc| loc.role == RootRole::Archive)
            .min_by(|a, b| b.available.cmp(&a.available).then_with(|| a.id.cmp(&b.id)));
        let folder = match arch_location {
            Some(arch_loc) => folder_name_of_location(arch_loc, project_name),
            None => project_name.to_owned(),
        };
        let lib_root = first_lib_root.ok_or_else(|| {
            ImportError::Invalid(String::from("Kein Bibliotheksordner ist gerade erreichbar."))
        })?;
        let lights_dir = lib_root.join(&folder).join("lights");
        (folder, lights_dir)
    };

    // Vorhandene Bibliotheks-Kopien und alles, was der Nutzer im Projekt aussortiert hat (auch auf fehlenden Laufwerken).
    let mut skip: HashSet<(String, u64)> = HashSet::new();
    for ls in project_light_sets
        .iter()
        .filter(|ls| ls.rejected || (ls.root_role == RootRole::Library && ls.available))
    {
        for (name, size) in &ls.files {
            skip.insert((name.to_lowercase(), *size));
        }
    }

    let mut archived_seen: HashSet<(String, u64)> = HashSet::new();
    let mut archived_count: u32 = 0;
    let mut archived_bytes: u64 = 0;
    let mut archived: Vec<ArchivedFiles> = Vec::new();

    for ls in project_light_sets
        .iter()
        .filter(|ls| ls.root_role == RootRole::Archive && !ls.rejected && ls.available)
    {
        let mut files: Vec<String> = Vec::new();
        for (name, size) in &ls.files {
            let key = (name.to_lowercase(), *size);
            if skip.contains(&key) {
                continue;
            }
            if archived_seen.insert(key) {
                archived_count = archived_count.saturating_add(1);
                archived_bytes = archived_bytes.saturating_add(*size);
                files.push(name.clone());
            }
        }
        if !files.is_empty() {
            archived.push(ArchivedFiles { light_set_id: ls.light_set_id, files });
        }
    }

    Ok(ImportTarget::Project {
        project_id,
        folder,
        lights_dir,
        archived_count,
        archived_bytes,
        archived,
    })
}

fn reachable_library_roots(library: &Library) -> Result<Vec<PathBuf>, ImportError> {
    let roots = library.roots()?;
    Ok(roots
        .into_iter()
        .filter(|root| root.role == RootRole::Library && root.online && std::fs::read_dir(&root.path).is_ok())
        .map(|root| root.path)
        .collect())
}

fn collect_used_folder_names(projects: &[ProjectCard], lib_roots: &[PathBuf]) -> HashSet<String> {
    let mut used: HashSet<String> = projects.iter().map(|project| project.name.to_lowercase()).collect();
    for root in lib_roots {
        if let Ok(entries) = std::fs::read_dir(root) {
            for entry in entries.flatten() {
                used.insert(entry.file_name().to_string_lossy().to_lowercase());
            }
        }
    }
    used
}

fn folder_name_of_location(loc: &LocationRow, fallback: &str) -> String {
    loc.path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| fallback.to_owned())
}

fn is_project_mosaic(light_sets: &[&LightSetFiles]) -> bool {
    let mut unique: HashSet<(String, u64)> = HashSet::new();
    let mut total = 0usize;
    let mut mosaic = 0usize;
    for ls in light_sets.iter().filter(|ls| !ls.rejected) {
        for (name, size) in &ls.files {
            let lower = name.to_lowercase();
            if unique.insert((lower.clone(), *size)) {
                total += 1;
                if lower.starts_with("light_mosaic_") {
                    mosaic += 1;
                }
            }
        }
    }
    mosaic * 2 > total
}

fn same_object(
    a_code: &str,
    a_resolved: Option<&ResolvedObject>,
    b_code: &str,
    b_resolved: Option<&ResolvedObject>,
) -> bool {
    match (a_resolved, b_resolved) {
        (Some(a), Some(b)) => a.id == b.id,
        _ => {
            let norm_a = rules::normalize_code(a_code);
            let norm_b = rules::normalize_code(b_code);
            !norm_a.is_empty() && norm_a == norm_b
        }
    }
}

fn object_identity(raw_code: &str, resolved: Option<&ResolvedObject>) -> ObjectIdentity {
    if let Some(obj) = resolved {
        ObjectIdentity::Catalog(obj.id.clone())
    } else {
        let norm = rules::normalize_code(raw_code);
        if norm.is_empty() {
            ObjectIdentity::Raw(raw_code.to_lowercase())
        } else {
            ObjectIdentity::Code(norm)
        }
    }
}

fn most_common_object(lights: &[&DeviceLight]) -> String {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for light in lights {
        *counts.entry(light.name.object.as_str()).or_insert(0) += 1;
    }
    counts
        .into_iter()
        .max_by(|(name_a, count_a), (name_b, count_b)| count_a.cmp(count_b).then_with(|| name_b.cmp(name_a)))
        .map(|(name, _)| name.to_owned())
        .unwrap_or_default()
}

fn pick_unique_folder_name(base: &str, used: &HashSet<String>) -> String {
    if !used.contains(&base.to_lowercase()) {
        return base.to_owned();
    }
    for n in 2u32.. {
        let suffix = format!("_{n}");
        let max_base = MAX_FOLDER_NAME_LEN.saturating_sub(suffix.len());
        let trimmed_raw: String = base.chars().take(max_base).collect();
        let trimmed = trimmed_raw.trim_end_matches(['_', '-']);
        let prefix = if trimmed.is_empty() { "Projekt" } else { trimmed };
        let candidate = format!("{prefix}{suffix}");
        if !used.contains(&candidate.to_lowercase()) {
            return candidate;
        }
    }
    unreachable!("u32-Bereich erschöpft")
}
