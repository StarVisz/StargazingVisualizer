//! Was sich archivieren, zurückholen und aufräumen lässt. Liest den Index und über [`Fs`] (nur lesend) die
//! Ordner.

use crate::ArchiveError;
use crate::fs::{EntryKind, Fs};
use crate::plan::{AllowedRoot, RecycleItem, RecycleRequest, RecycleTwin, SortRequest};
use astro_fits::Header;
use astro_index::model::{FolderKind, ImageRole, LightSetFiles, RootRole, StorageProject};
use astro_index::{IndexError, Library};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

const CONVERSION_LOG: &str = "light_conversion.txt";
const CONVERSION_LOG_MAX: usize = 4 << 20;
const FITS_HEAD_MAX: usize = 1 << 20;
/// Ordner neben `lights`, in den aussortierte Aufnahmen kommen.
pub const REJECTED_DIR: &str = "aussortiert";

/// Erlaubte Ordner aus dem Index (Regel 10). Ordner ohne bekannte Laufwerkskennung (noch nie erreichbar gewesen)
/// fehlen in der Liste.
pub fn allowed_roots(library: &Library) -> Result<Vec<AllowedRoot>, ArchiveError> {
    let roots = library.roots().map_err(index_error)?;
    let mut allowed = Vec::with_capacity(roots.len());
    for root in roots {
        let Some(volume) = root.volume_guid.filter(|guid| !guid.trim().is_empty()) else {
            continue;
        };
        allowed.push(AllowedRoot { path: root.path, volume, archive: root.role == RootRole::Archive });
    }
    Ok(allowed)
}

/// Aussortierte Aufnahmen neben einem lights-Ordner. Beim Archivieren entscheidet der Nutzer: mitnehmen oder Papierkorb.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RejectedPart {
    pub light_set_id: i64,
    pub source: PathBuf,
    /// Wohin sie mitgehen: `aussortiert` neben dem Ziel der lights.
    pub target: PathBuf,
    pub files: u32,
    pub bytes: u64,
}

/// Ein Ordner mit Einzelaufnahmen in der Bibliothek, der sich archivieren lässt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveOffer {
    pub project_id: i64,
    pub light_set_id: i64,
    /// Z. B. `E:\Astrofotos\Sichelnebel\lights`.
    pub source: PathBuf,
    /// Vorschlag: der gleichnamige Ordner eines Archivordners, den das Projekt schon hat, sonst
    /// `<erster Archivordner>\<Ordnername des Projekts>\<rel_path>`, z. B. `D:\Rohdaten\Sichelnebel\lights`.
    pub target: PathBuf,
    pub files: u32,
    pub bytes: u64,
    /// Dateien, deren Name und Größe am vorgeschlagenen Ziel laut Index schon liegen.
    pub existing_at_target: u32,
    pub rejected: Option<RejectedPart>,
    /// Es geht nur noch um einen übrig gebliebenen Ordner `aussortiert`: Die lights daneben sind schon weg. `source` und
    /// `target` meinen dann ihn, `rejected` ist leer.
    pub only_rejected: bool,
}

/// Ein Ordner mit Einzelaufnahmen im Archiv, der sich in den Projektordner zurückholen lässt (Kopie, das Archiv
/// bleibt).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreOffer {
    pub project_id: i64,
    pub light_set_id: i64,
    /// Z. B. `D:\Rohdaten\Sichelnebel\lights`.
    pub source: PathBuf,
    /// Projektordner in der Bibliothek plus `rel_path`, z. B. `E:\Astrofotos\Sichelnebel\lights`.
    pub target: PathBuf,
    pub files: u32,
    pub bytes: u64,
    /// Dateien, deren Name und Größe am Ziel laut Index schon liegen.
    pub existing_at_target: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CleanupKind {
    /// Siril-Zwischendateien in einem `process`-Ordner.
    SirilIntermediates,
    /// `process\lights.fit`, dessen Pixel einer `…_og.fit` gleichen (wird vor dem Löschen verglichen).
    DuplicateStack,
    /// Einzelaufnahmen, die vollständig auch in einem anderen Archivordner liegen.
    DuplicateLights,
}

/// Etwas, das sich in den Papierkorb legen lässt.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupOffer {
    /// Fest für denselben Inhalt: `<Art>:<Pfad in Kleinbuchstaben>`, damit die Oberfläche eine Auswahl wiederfindet.
    pub key: String,
    pub kind: CleanupKind,
    pub project_id: i64,
    /// Deutsche Überschrift, z. B. „Siril-Zwischendateien in D:\Astrofotos\M31\process“.
    pub title: String,
    /// Deutsche Erklärung, z. B. „120 light_, 120 pp_light_, 120 r_pp_light_, lassen sich aus den 120 lights neu
    /// erzeugen“ oder „Pixel gleich mit Andromeda_og.fit, wird vor dem Löschen verglichen“.
    pub detail: String,
    pub files: u32,
    pub bytes: u64,
    /// Fertige Anfrage für [`crate::plan::plan_recycle`].
    #[serde(skip)]
    pub request: RecycleRequest,
}

/// Lights-Ordner in Bibliotheksordnern, die erreichbar sind und Dateien enthalten. Ein Angebot je Ordner, dazu eines je
/// Ordner `aussortiert`, neben dem es keine lights mehr gibt.
pub fn archive_offers(library: &Library, roots: &[AllowedRoot]) -> Result<Vec<ArchiveOffer>, ArchiveError> {
    let Some(first_archive) = roots.iter().find(|root| root.archive) else {
        return Ok(Vec::new());
    };
    let sets = library.light_set_files().map_err(index_error)?;
    let mut offers = Vec::new();
    for source in &sets {
        if source.root_role != RootRole::Library || !source.available || source.files.is_empty() {
            continue;
        }
        // Aussortiertes hängt am Angebot der lights daneben. Nur ohne sie steht es für sich.
        if source.rejected && sets.iter().any(|other| is_neighbour(other, source) && !other.rejected) {
            continue;
        }
        let archived = |fits: &dyn Fn(&LightSetFiles) -> bool| {
            sets.iter()
                .filter(|set| set.project_id == source.project_id && set.root_role == RootRole::Archive && fits(set))
                .min_by_key(|set| (!set.available, set.light_set_id))
        };
        let same_place = archived(&|set| set.rejected == source.rejected && same_text(&set.rel_path, &source.rel_path));
        // Der Archivordner kann anders heißen als der Projektordner: Aussortiertes gehört neben die lights von dort.
        let beside_lights = archived(&|set| {
            source.rejected
                && !set.rejected
                && !set.rel_path.is_empty()
                && same_text(parent_rel(&set.rel_path), parent_rel(&source.rel_path))
        })
        .and_then(|set| set.path.parent());
        let (target, existing_at_target) = if let Some(target_set) = same_place {
            (target_set.path.clone(), count_present(&source.files, target_set))
        } else if let Some(folder) = beside_lights {
            (folder.join(REJECTED_DIR), 0)
        } else if let Some(folder_name) = source.location_path.file_name() {
            (join_rel(&first_archive.path.join(folder_name), &source.rel_path), 0)
        } else {
            continue;
        };
        let rejected = if source.rejected { None } else { rejected_beside(&sets, source, &target) };
        offers.push(ArchiveOffer {
            project_id: source.project_id,
            light_set_id: source.light_set_id,
            source: source.path.clone(),
            target,
            files: count_u32(source.files.len()),
            bytes: total_bytes(&source.files),
            existing_at_target,
            rejected,
            only_rejected: source.rejected,
        });
    }
    Ok(offers)
}

/// Beide Ordner gehören zum selben Ort und liegen nebeneinander, sind erreichbar und nicht leer.
fn is_neighbour(a: &LightSetFiles, b: &LightSetFiles) -> bool {
    a.location_id == b.location_id
        && a.light_set_id != b.light_set_id
        && a.available
        && !a.files.is_empty()
        && same_text(parent_rel(&a.rel_path), parent_rel(&b.rel_path))
}

fn parent_rel(rel_path: &str) -> &str {
    rel_path.rfind('/').map_or("", |index| &rel_path[..index])
}

/// Der Ordner `aussortiert` neben `lights`, falls etwas darin liegt. `target` ist das Ziel der lights.
fn rejected_beside(sets: &[LightSetFiles], lights: &LightSetFiles, target: &Path) -> Option<RejectedPart> {
    let set = sets.iter().find(|set| set.rejected && is_neighbour(set, lights))?;
    Some(RejectedPart {
        light_set_id: set.light_set_id,
        source: set.path.clone(),
        target: target.parent()?.join(REJECTED_DIR),
        files: count_u32(set.files.len()),
        bytes: total_bytes(&set.files),
    })
}

/// Aufträge, um Aufnahmen eines Projekts auszusortieren (`out`) oder zurückzulegen. `lights` nennt sie mit Dateiname
/// und Größe. Je Ordner, in dem eine erreichbare Kopie liegt, entsteht einer: Liegt eine Aufnahme auf E: und D:, wird
/// sie an beiden Stellen verschoben (Entscheidung des Nutzers vom 2026-12-16).
///
/// Ziel beim Aussortieren ist `aussortiert` neben dem Ordner, beim Zurücklegen der lights-Ordner daneben, gibt es keinen
/// mehr, `lights`.
pub fn sort_requests(
    library: &Library,
    roots: &[AllowedRoot],
    project_id: i64,
    lights: &[(String, u64)],
    out: bool,
    title: &str,
) -> Result<Vec<SortRequest>, ArchiveError> {
    let wanted: HashSet<(String, u64)> = lights.iter().map(|(name, size)| file_key(name, *size)).collect();
    let sets = library.light_set_files().map_err(index_error)?;
    let mut requests = Vec::new();
    for set in &sets {
        if set.project_id != project_id || !set.available || set.rejected == out {
            continue;
        }
        let files: Vec<String> = set
            .files
            .iter()
            .filter(|(name, size)| wanted.contains(&file_key(name, *size)))
            .map(|(name, _)| name.clone())
            .collect();
        let Some(parent) = set.path.parent().filter(|_| !files.is_empty()) else {
            continue;
        };
        let target_dir = if out {
            parent.join(REJECTED_DIR)
        } else {
            sets.iter()
                .find(|other| !other.rejected && is_neighbour(other, set))
                .map_or_else(|| parent.join("lights"), |other| other.path.clone())
        };
        requests.push(SortRequest {
            project_id: Some(project_id),
            title: title.to_string(),
            source_dir: set.path.clone(),
            target_dir,
            files,
            roots: roots.to_vec(),
        });
    }
    Ok(requests)
}

/// Lights-Ordner in Archivordnern, deren Projekt einen Projektordner in der Bibliothek hat. Kein Angebot, wenn dort
/// schon alle Dateien (Name und Größe) liegen.
pub fn restore_offers(library: &Library, roots: &[AllowedRoot]) -> Result<Vec<RestoreOffer>, ArchiveError> {
    // Das Ziel ergibt sich aus dem Projektordner im Index. Ob es in einem erlaubten Ordner liegt, prüft
    // `plan_transfer` beim Planen.
    let _ = roots;
    let sets = library.light_set_files().map_err(index_error)?;
    let mut library_locations: HashMap<i64, Option<(i64, PathBuf)>> = HashMap::new();
    let mut offers = Vec::new();
    for source in &sets {
        if source.root_role != RootRole::Archive || !source.available || source.files.is_empty() || source.rejected {
            continue;
        }
        let cached = library_locations.get(&source.project_id).cloned();
        let location = match cached {
            Some(found) => found,
            None => {
                let found = library
                    .project_locations(source.project_id)
                    .map_err(index_error)?
                    .iter()
                    .find(|location| location.role == RootRole::Library)
                    .map(|location| (location.id, location.path.clone()));
                library_locations.insert(source.project_id, found.clone());
                found
            }
        };
        let Some((location_id, location_path)) = location else {
            continue;
        };

        let mut already_complete = false;
        let mut existing_at_target = 0u32;
        for existing in sets.iter().filter(|candidate| {
            candidate.project_id == source.project_id
                && candidate.root_role == RootRole::Library
                && candidate.available
                && !candidate.rejected
                && same_text(&candidate.rel_path, &source.rel_path)
        }) {
            let present = count_present(&source.files, existing);
            if present as usize >= source.files.len() {
                already_complete = true;
            }
            if existing.location_id == location_id {
                existing_at_target = present;
            }
        }
        if already_complete {
            continue;
        }

        offers.push(RestoreOffer {
            project_id: source.project_id,
            light_set_id: source.light_set_id,
            source: source.path.clone(),
            target: join_rel(&location_path, &source.rel_path),
            files: count_u32(source.files.len()),
            bytes: total_bytes(&source.files),
            existing_at_target,
        });
    }
    Ok(offers)
}

/// Alles, was sich aufräumen lässt, nach Bytes absteigend.
pub fn cleanup_offers(
    library: &Library,
    roots: &[AllowedRoot],
    fs: &dyn Fs,
) -> Result<Vec<CleanupOffer>, ArchiveError> {
    let sets = library.light_set_files().map_err(index_error)?;
    let projects = library.storage().map_err(index_error)?.projects;
    let mut offers = Vec::new();
    siril_offers(&projects, roots, fs, &sets, &mut offers);
    stack_offers(library, &projects, roots, fs, &mut offers)?;
    lights_offers(library, roots, &sets, &mut offers)?;
    offers.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.key.cmp(&b.key)));
    Ok(offers)
}

fn index_error(error: IndexError) -> ArchiveError {
    ArchiveError::Invalid(error.to_string())
}

fn same_text(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn file_key(name: &str, size: u64) -> (String, u64) {
    (name.to_lowercase(), size)
}

fn file_keys(set: &LightSetFiles) -> HashSet<(String, u64)> {
    set.files.iter().map(|(name, size)| file_key(name, *size)).collect()
}

/// Wie viele der Dateien (Name und Größe) im Ordner `set` liegen.
fn count_present(files: &[(String, u64)], set: &LightSetFiles) -> u32 {
    let keys = file_keys(set);
    count_u32(files.iter().filter(|(name, size)| keys.contains(&file_key(name, *size))).count())
}

fn total_bytes(files: &[(String, u64)]) -> u64 {
    files.iter().fold(0u64, |acc, (_, size)| acc.saturating_add(*size))
}

fn count_u32(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// Hängt einen relativen Pfad (`/` oder `\` als Trenner) an.
fn join_rel(base: &Path, rel_path: &str) -> PathBuf {
    let mut path = base.to_path_buf();
    for part in rel_path.split(['/', '\\']) {
        if !part.is_empty() {
            path.push(part);
        }
    }
    path
}

fn path_key(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\").to_lowercase()
}

/// Zahl mit Tausenderpunkt, z. B. `1.134`.
fn format_count(value: u64) -> String {
    let digits = value.to_string();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push('.');
        }
        text.push(digit);
    }
    text
}

fn plural(count: u64, one: &str, many: &str) -> String {
    if count == 1 { format!("1 {one}") } else { format!("{} {many}", format_count(count)) }
}

/// „a, b und c“.
fn join_german(parts: &[String]) -> String {
    match parts.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} und {last}", rest.join(", ")),
    }
}

fn recycle_request(project_id: i64, title: &str, items: Vec<RecycleItem>, roots: &[AllowedRoot]) -> RecycleRequest {
    RecycleRequest { project_id: Some(project_id), title: title.to_string(), items, roots: roots.to_vec() }
}

// ---------------------------------------------------------------------------------------------------------------
// Siril-Zwischendateien

struct ProjectLights<'a> {
    sets: Vec<&'a LightSetFiles>,
    indexed: HashSet<String>,
    on_disk: Option<HashSet<String>>,
}

impl<'a> ProjectLights<'a> {
    fn new(sets: &'a [LightSetFiles], project_id: i64) -> Self {
        let sets: Vec<&'a LightSetFiles> =
            sets.iter().filter(|set| set.project_id == project_id && set.available).collect();
        let indexed =
            sets.iter().flat_map(|set| set.files.iter().map(|(name, _)| name.to_lowercase())).collect();
        Self { sets, indexed, on_disk: None }
    }

    fn contains_all_indexed(&self, names: &[String]) -> bool {
        names.iter().all(|name| self.indexed.contains(name))
    }

    /// Liest die erreichbaren Lights-Ordner erst bei Bedarf und je Projekt nur einmal über `fs.list_dir`.
    fn contains_all_on_disk(&mut self, fs: &dyn Fs, names: &[String]) -> bool {
        let on_disk = self.on_disk.get_or_insert_with(|| {
            let mut present = HashSet::new();
            for set in &self.sets {
                let Ok(entries) = fs.list_dir(&set.path) else {
                    continue;
                };
                for entry in entries {
                    if matches!(entry.kind, EntryKind::File(_)) {
                        present.insert(entry.name.to_lowercase());
                    }
                }
            }
            present
        });
        names.iter().all(|name| on_disk.contains(name))
    }
}

fn siril_offers(
    projects: &[StorageProject],
    roots: &[AllowedRoot],
    fs: &dyn Fs,
    sets: &[LightSetFiles],
    offers: &mut Vec<CleanupOffer>,
) {
    for project in projects {
        let mut lights = ProjectLights::new(sets, project.id);
        for location in &project.locations {
            if !location.available {
                continue;
            }
            for folder in &location.folders {
                if folder.kind != FolderKind::Process {
                    continue;
                }
                let dir = join_rel(&location.path, &folder.rel_path);
                if let Some(offer) = siril_offer(fs, roots, project.id, &dir, &mut lights) {
                    offers.push(offer);
                }
            }
        }
    }
}

/// Angebot für einen `process`-Ordner. `None`, wenn etwas nicht lesbar ist oder das Protokoll nicht belegt, dass
/// Siril alles aus vorhandenen lights neu erzeugen kann.
fn siril_offer(
    fs: &dyn Fs,
    roots: &[AllowedRoot],
    project_id: i64,
    dir: &Path,
    lights: &mut ProjectLights<'_>,
) -> Option<CleanupOffer> {
    let entries = fs.list_dir(dir).ok()?;

    let mut items = Vec::new();
    let mut bytes = 0u64;
    let mut prefix_counts: BTreeMap<String, u64> = BTreeMap::new();
    let mut sequences = 0u64;
    let mut log_path: Option<PathBuf> = None;
    let mut cache_dir: Option<PathBuf> = None;

    for entry in &entries {
        match entry.kind {
            EntryKind::File(stamp) => {
                let lower = entry.name.to_lowercase();
                let path = dir.join(&entry.name);
                if lower == CONVERSION_LOG {
                    log_path = Some(path.clone());
                } else if let Some(prefix) = siril_image_prefix(&lower) {
                    *prefix_counts.entry(prefix.to_string()).or_insert(0) += 1;
                } else if is_siril_sequence(&lower) {
                    sequences += 1;
                } else {
                    continue;
                }
                bytes = bytes.saturating_add(stamp.size);
                items.push(RecycleItem { path, twin: None });
            }
            EntryKind::Dir if entry.name.eq_ignore_ascii_case("cache") => {
                cache_dir = Some(dir.join(&entry.name));
            }
            _ => {}
        }
    }

    let log_path = log_path?;
    let lines = conversion_originals(fs, &log_path)?;
    if lines.is_empty() || !lights.contains_all_indexed(&lines) {
        return None;
    }
    if prefix_counts.values().any(|&count| count > lines.len() as u64) {
        return None;
    }
    if !lights.contains_all_on_disk(fs, &lines) {
        return None;
    }

    let mut cache_files = 0u64;
    if let Some(cache) = cache_dir {
        let cache_entries = fs.list_dir(&cache).ok()?;
        for entry in &cache_entries {
            if let EntryKind::File(stamp) = entry.kind {
                cache_files += 1;
                bytes = bytes.saturating_add(stamp.size);
                items.push(RecycleItem { path: cache.join(&entry.name), twin: None });
            }
        }
    }

    // Nur das Protokoll allein lohnt kein Angebot.
    if items.len() <= 1 {
        return None;
    }

    let mut parts = Vec::new();
    for prefix in ["light_", "pp_light_", "r_pp_light_"] {
        if let Some(count) = prefix_counts.remove(prefix) {
            parts.push(format!("{} {prefix}", format_count(count)));
        }
    }
    for (prefix, count) in &prefix_counts {
        parts.push(format!("{} {prefix}", format_count(*count)));
    }
    if sequences > 0 {
        parts.push(plural(sequences, "Sequenzdatei", "Sequenzdateien"));
    }
    if cache_files > 0 {
        parts.push(format!("{} im Ordner cache", plural(cache_files, "Datei", "Dateien")));
    }
    let detail = format!(
        "{}. Siril erzeugt sie aus den {} lights neu.",
        join_german(&parts),
        format_count(lines.len() as u64),
    );
    let title = format!("Siril-Zwischendateien in {}", dir.display());
    let files = count_u32(items.len());
    Some(CleanupOffer {
        key: format!("siril:{}", path_key(dir)),
        kind: CleanupKind::SirilIntermediates,
        project_id,
        request: recycle_request(project_id, &title, items, roots),
        title,
        detail,
        files,
        bytes,
    })
}

/// Liest `light_conversion.txt` und liefert je Zeile den Dateinamen des Originals in Kleinbuchstaben. `None`, wenn
/// die Datei fehlt, zu groß ist oder eine Zeile nicht die Form `'<Pfad>' -> '<Pfad>'` hat.
fn conversion_originals(fs: &dyn Fs, log_path: &Path) -> Option<Vec<String>> {
    let bytes = fs.read_head(log_path, CONVERSION_LOG_MAX).ok()?;
    // Abgeschnitten: Die letzten Zeilen fehlen, dann lässt sich nichts belegen.
    if bytes.len() >= CONVERSION_LOG_MAX {
        return None;
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut names = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (from, _to) = parse_conversion_line(line)?;
        let name = match from.rfind(['\\', '/']) {
            Some(index) => &from[index + 1..],
            None => from,
        };
        if name.is_empty() {
            return None;
        }
        names.push(name.to_lowercase());
    }
    Some(names)
}

fn parse_conversion_line(line: &str) -> Option<(&str, &str)> {
    let inner = line.strip_prefix('\'')?.strip_suffix('\'')?;
    let (from, to) = inner.split_once("' -> '")?;
    if from.is_empty() || to.is_empty() {
        return None;
    }
    Some((from, to))
}

/// Vorsilbe samt `light_` eines Siril-Einzelbildes (`^([a-z0-9]+_)*light_[0-9]+\.(fit|fits|fts)$`), z. B.
/// `pp_light_` für `pp_light_00001.fit`. `name` ist schon klein geschrieben.
fn siril_image_prefix(name: &str) -> Option<&str> {
    let (stem, extension) = name.rsplit_once('.')?;
    if !matches!(extension, "fit" | "fits" | "fts") {
        return None;
    }
    let head_len = stem.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if head_len == stem.len() {
        return None;
    }
    siril_prefix(&stem[..head_len])
}

/// Sequenzdatei `^([a-z0-9]+_)*light_\.seq$`. `name` ist schon klein geschrieben.
fn is_siril_sequence(name: &str) -> bool {
    name.strip_suffix(".seq").is_some_and(|stem| siril_prefix(stem).is_some())
}

/// Prüft `([a-z0-9]+_)*light_` und gibt den Text unverändert zurück.
fn siril_prefix(head: &str) -> Option<&str> {
    let before = head.strip_suffix("light_")?;
    if !before.is_empty() {
        let groups = before.strip_suffix('_')?;
        let valid = groups
            .split('_')
            .all(|group| !group.is_empty() && group.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()));
        if !valid {
            return None;
        }
    }
    Some(head)
}

// ---------------------------------------------------------------------------------------------------------------
// Doppelter Original-Stack

/// Maße und Lage des Datenteils einer FITS-Datei.
struct StackHead {
    path: PathBuf,
    size: u64,
    data_offset: u64,
    data_len: u64,
    /// BITPIX, NAXIS, NAXIS1, NAXIS2, NAXIS3.
    dims: (i64, i64, i64, i64, i64),
}

fn stack_offers(
    library: &Library,
    projects: &[StorageProject],
    roots: &[AllowedRoot],
    fs: &dyn Fs,
    offers: &mut Vec<CleanupOffer>,
) -> Result<(), ArchiveError> {
    for project in projects {
        let images = library.project_images(project.id).map_err(index_error)?;
        let masters: Vec<i64> = images
            .iter()
            .filter(|image| image.role == ImageRole::MasterStack)
            .map(|image| image.id)
            .collect();
        if masters.is_empty() {
            continue;
        }
        let mut stack_paths = Vec::new();
        for image in images.iter().filter(|image| image.role == ImageRole::Stack) {
            stack_paths.push(library.image_path(image.id).map_err(index_error)?);
        }
        if stack_paths.is_empty() {
            continue;
        }
        stack_paths.sort_by_cached_key(|path| path_key(path));
        let stacks: Vec<StackHead> =
            stack_paths.into_iter().filter_map(|path| read_stack_head(fs, path)).collect();

        for master_id in masters {
            let master_path = library.image_path(master_id).map_err(index_error)?;
            let Some(master) = read_stack_head(fs, master_path) else {
                continue;
            };
            let master_key = path_key(&master.path);
            let Some(twin) =
                stacks.iter().find(|stack| stack.dims == master.dims && path_key(&stack.path) != master_key)
            else {
                continue;
            };
            let twin_name = twin
                .path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| twin.path.display().to_string());
            let title = format!("Original-Stack {}", master.path.display());
            let items = vec![RecycleItem {
                path: master.path.clone(),
                twin: Some(RecycleTwin {
                    path: twin.path.clone(),
                    range: (master.data_offset, master.data_len),
                    twin_range: (twin.data_offset, twin.data_len),
                }),
            }];
            offers.push(CleanupOffer {
                key: format!("stack:{master_key}"),
                kind: CleanupKind::DuplicateStack,
                project_id: project.id,
                request: recycle_request(project.id, &title, items, roots),
                title,
                detail: format!(
                    "Liegt mit gleichen Pixeln auch in {twin_name}. Vor dem Löschen wird Pixel für Pixel verglichen."
                ),
                files: 1,
                bytes: master.size,
            });
        }
    }
    Ok(())
}

/// Liest den Kopf. `None` bei Lesefehlern, kaputtem Kopf, unbekannten Maßen oder wenn der Datenteil nicht in die
/// Datei passt.
fn read_stack_head(fs: &dyn Fs, path: PathBuf) -> Option<StackHead> {
    let bytes = fs.read_head(&path, FITS_HEAD_MAX).ok()?;
    let header = Header::parse(&bytes).ok()?;
    let bitpix = header.integer("BITPIX")?;
    if !matches!(bitpix, 8 | 16 | 32 | 64 | -32 | -64) {
        return None;
    }
    let naxis = header.integer("NAXIS")?;
    // Weitere Achsen gingen nicht in die Länge ein, dann würde nur ein Teil der Pixel verglichen.
    if !(2..=3).contains(&naxis) {
        return None;
    }
    let naxis1 = header.integer("NAXIS1")?;
    let naxis2 = header.integer("NAXIS2")?;
    let naxis3 = header.integer("NAXIS3").unwrap_or(1);
    let data_len = (bitpix.unsigned_abs() / 8)
        .checked_mul(u64::try_from(naxis1).ok().filter(|n| *n > 0)?)?
        .checked_mul(u64::try_from(naxis2).ok().filter(|n| *n > 0)?)?
        .checked_mul(u64::try_from(naxis3).ok().filter(|n| *n > 0)?)?;
    let Ok(Some(EntryKind::File(stamp))) = fs.probe(&path) else {
        return None;
    };
    let data_offset = header.data_offset();
    if data_offset.checked_add(data_len)? > stamp.size {
        return None;
    }
    Some(StackHead { path, size: stamp.size, data_offset, data_len, dims: (bitpix, naxis, naxis1, naxis2, naxis3) })
}

// ---------------------------------------------------------------------------------------------------------------
// Doppelte lights-Ordner in Archivordnern

struct LightsCandidate<'a> {
    set: &'a LightSetFiles,
    /// Stelle der Wurzel in `roots`, unbekannte zuletzt.
    root_position: usize,
    keys: HashSet<(String, u64)>,
    path_key: String,
}

fn lights_offers(
    library: &Library,
    roots: &[AllowedRoot],
    sets: &[LightSetFiles],
    offers: &mut Vec<CleanupOffer>,
) -> Result<(), ArchiveError> {
    let root_paths: HashMap<i64, String> = library
        .roots()
        .map_err(index_error)?
        .into_iter()
        .map(|root| (root.id, path_key(&root.path)))
        .collect();
    let allowed_keys: Vec<String> = roots.iter().map(|root| path_key(&root.path)).collect();

    let candidates: Vec<LightsCandidate<'_>> = sets
        .iter()
        .filter(|set| set.root_role == RootRole::Archive && set.available && !set.files.is_empty() && !set.rejected)
        .map(|set| LightsCandidate {
            set,
            root_position: root_paths
                .get(&set.root_id)
                .and_then(|key| allowed_keys.iter().position(|allowed| allowed == key))
                .unwrap_or(usize::MAX),
            keys: file_keys(set),
            path_key: path_key(&set.path),
        })
        .collect();

    for a in &candidates {
        let mut best: Option<&LightsCandidate<'_>> = None;
        for b in &candidates {
            if b.set.light_set_id == a.set.light_set_id
                || b.set.project_id != a.set.project_id
                || b.path_key == a.path_key
                || !a.keys.is_subset(&b.keys)
            {
                continue;
            }
            // Gleiche Ordner: Nur der spätere wird angeboten, sonst bestätigten sie sich gegenseitig.
            if b.keys.is_subset(&a.keys)
                && (a.root_position, a.set.light_set_id) < (b.root_position, b.set.light_set_id)
            {
                continue;
            }
            let better = match best {
                None => true,
                Some(current) => {
                    (std::cmp::Reverse(b.set.files.len()), b.root_position, b.set.light_set_id)
                        < (std::cmp::Reverse(current.set.files.len()), current.root_position, current.set.light_set_id)
                }
            };
            if better {
                best = Some(b);
            }
        }
        let Some(twin) = best else {
            continue;
        };
        if let Some(offer) = lights_offer(a.set, twin.set, &a.path_key, roots) {
            offers.push(offer);
        }
    }
    Ok(())
}

fn lights_offer(
    source: &LightSetFiles,
    twin: &LightSetFiles,
    source_key: &str,
    roots: &[AllowedRoot],
) -> Option<CleanupOffer> {
    let twin_names: HashMap<(String, u64), &str> =
        twin.files.iter().map(|(name, size)| (file_key(name, *size), name.as_str())).collect();
    let mut items = Vec::with_capacity(source.files.len());
    for (name, size) in &source.files {
        let twin_name = twin_names.get(&file_key(name, *size))?;
        items.push(RecycleItem {
            path: source.path.join(name),
            twin: Some(RecycleTwin {
                path: twin.path.join(twin_name),
                range: (0, *size),
                twin_range: (0, *size),
            }),
        });
    }
    let files = count_u32(items.len());
    let title = format!("Doppelte lights: {}", source.path.display());
    let detail = format!(
        "Alle {} Dateien liegen gleich auch in {} ({} Dateien). Vor dem Löschen wird jede Datei verglichen.",
        format_count(source.files.len() as u64),
        twin.path.display(),
        format_count(twin.files.len() as u64),
    );
    Some(CleanupOffer {
        key: format!("lights:{source_key}"),
        kind: CleanupKind::DuplicateLights,
        project_id: source.project_id,
        request: recycle_request(source.project_id, &title, items, roots),
        title,
        detail,
        files,
        bytes: total_bytes(&source.files),
    })
}
