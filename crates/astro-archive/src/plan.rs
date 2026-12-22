//! Aufträge planen: Dateien auflisten, Ordner und Laufwerke prüfen, Platz und Papierkorb nachrechnen.
//! Planen liest nur, es ändert nichts auf der Platte.

mod select;

pub use select::{ImportRequest, SortRequest, plan_import, plan_sort};

use crate::ArchiveError;
use crate::fs::{EntryKind, FileStamp, Fs, FsError, FsErrorKind};
use crate::journal::JobKind;
use crate::manifest::is_own_file;
use astro_index::model::FolderKind;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Was am Ziel nach dem Kopieren mindestens frei bleiben muss.
pub const FREE_RESERVE: u64 = 2 << 30;

/// Eingerichteter Ordner aus dem Index (Tabelle `root`). Nur darin arbeitet die App (Regel 10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowedRoot {
    pub path: PathBuf,
    /// Kennung des Laufwerks, wie der Index sie kennt. Liefert `Fs::volume_of` für den Ordner eine andere, ist das
    /// ein anderes Laufwerk unter demselben Buchstaben: Dann ist der Ordner nicht erlaubt.
    pub volume: String,
    /// Archivordner (`true`) oder Bibliothek.
    pub archive: bool,
}

/// Einen Ordner samt Unterordnern archivieren (`Move`) oder zurückholen (`Copy`).
#[derive(Debug, Clone)]
pub struct TransferRequest {
    pub kind: JobKind,
    pub project_id: Option<i64>,
    /// Für Liste und Verlauf, z. B. „Sichelnebel: lights archivieren“.
    pub title: String,
    /// Muss existieren und echt innerhalb eines erlaubten Ordners liegen (nicht der Ordner selbst).
    pub source_dir: PathBuf,
    /// Muss echt innerhalb eines erlaubten Ordners liegen, darf noch fehlen.
    pub target_dir: PathBuf,
    pub roots: Vec<AllowedRoot>,
    /// Prüfsummenliste und Erklärung ins Ziel schreiben (Regel 7).
    pub write_manifest: bool,
    /// Nur diese Dateien, relativ zu `source_dir` mit Trennzeichen `\`, ohne Beachtung der Groß-/Kleinschreibung.
    /// `None`: der ganze Ordner. Nur bei `Copy` erlaubt: Archivieren löscht am Ende die Quelle und muss deshalb alles
    /// mitnehmen.
    pub only: Option<Vec<String>>,
}

/// Eine Datei, die in den Papierkorb soll, wahlweise erst nach Vergleich mit einem Zwilling.
#[derive(Debug, Clone)]
pub struct RecycleItem {
    pub path: PathBuf,
    pub twin: Option<RecycleTwin>,
}

/// Bereiche (Anfang, Länge in Bytes) müssen gleich sein. Ganze Dateien: `(0, Größe)`. FITS-Dateien mit
/// unterschiedlichem Kopf: nur der Datenteil.
#[derive(Debug, Clone)]
pub struct RecycleTwin {
    pub path: PathBuf,
    pub range: (u64, u64),
    pub twin_range: (u64, u64),
}

/// Dateien eines Laufwerks in den Papierkorb legen.
#[derive(Debug, Clone)]
pub struct RecycleRequest {
    pub project_id: Option<i64>,
    pub title: String,
    pub items: Vec<RecycleItem>,
    pub roots: Vec<AllowedRoot>,
}

/// Fertiger Plan. Mit leeren `problems` lässt er sich als Auftrag anlegen ([`crate::Journal::create_job`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobPlan {
    pub kind: JobKind,
    pub project_id: Option<i64>,
    pub title: String,
    pub source_volume: String,
    /// Relativ zum Laufwerk, ohne führenden Backslash. Beim Aufräumen leer.
    pub source_dir: String,
    pub target_volume: Option<String>,
    pub target_dir: Option<String>,
    pub write_manifest: bool,
    /// Sortiert nach `rel_path` ohne Beachtung der Groß-/Kleinschreibung.
    pub files: Vec<PlannedFile>,
    pub total_bytes: u64,
    /// Was wirklich kopiert werden muss: ohne Dateien, deren Name am Ziel schon existiert.
    pub copy_bytes: u64,
    /// Freier Platz am Ziel beim Planen, `None` beim Aufräumen.
    pub free_bytes: Option<u64>,
    /// Gleichnamige Dateien am Ziel. Ob sie gleich sind, zeigt erst der Vergleich beim Ausführen.
    pub existing: u32,
    /// Gründe, warum der Auftrag so nicht starten darf, deutsch und für den Nutzer verständlich.
    pub problems: Vec<String>,
    /// Hinweise, die den Start nicht verhindern, z. B. übersprungene Verknüpfungen.
    pub notes: Vec<String>,
}

impl JobPlan {
    pub fn is_ready(&self) -> bool {
        self.problems.is_empty() && !self.files.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedFile {
    /// Relativ zu `source_dir` (beim Aufräumen zum Laufwerk), Trennzeichen `\`.
    pub rel_path: String,
    pub stamp: FileStamp,
    pub twin: Option<PlannedTwin>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedTwin {
    pub volume: String,
    /// Relativ zum Laufwerk.
    pub path: String,
    pub range: (u64, u64),
    pub twin_range: (u64, u64),
}

/// Plant Archivieren oder Zurückholen eines Ordners. Probleme (Platz, Ordner, Laufwerke) stehen im Plan, `Err` nur
/// bei unerwarteten Lesefehlern.
///
/// Geprüft wird:
/// - `kind` ist `Move` oder `Copy`.
/// - Quelle und Ziel liegen echt innerhalb je eines erlaubten Ordners, und `Fs::volume_of` liefert dort die Kennung
///   aus [`AllowedRoot::volume`]. Für ein noch fehlendes Ziel zählt der nächste vorhandene übergeordnete Ordner.
/// - Quelle und Ziel sind verschieden und liegen nicht ineinander.
/// - Die Quelle enthält Dateien. Unterordner werden mitgenommen, `EntryKind::Other` übersprungen (Hinweis in
///   `notes`). Eigene Dateien früherer Aufträge ([`crate::manifest::is_own_file`]) bleiben, wo sie sind.
/// - Bei `only: Some(…)` (nur `Copy`) bleiben nur die genannten Dateien; fehlende stehen in `notes`, fehlen alle oder
///   ist die Liste leer, ist das ein Problem.
/// - Gleichnamige Einträge am Ziel: Dateien zählen in `existing`, ein Ordner mit dem Namen einer Datei ist ein Problem.
/// - `copy_bytes + FREE_RESERVE` passt in den freien Platz am Ziel.
pub fn plan_transfer(fs: &dyn Fs, request: &TransferRequest) -> Result<JobPlan, ArchiveError> {
    match request.kind {
        JobKind::Move | JobKind::Copy => {}
        JobKind::Recycle | JobKind::Sort | JobKind::Import => {
            return Err(ArchiveError::Invalid(
                "plan_transfer plant nur Archivieren und Zurückholen.".to_string(),
            ));
        }
    }
    if request.kind == JobKind::Move && request.only.is_some() {
        return Err(ArchiveError::Invalid(
            "Beim Archivieren muss der ganze Ordner mitgenommen werden; eine Dateiauswahl ist nur beim Zurückholen erlaubt."
                .to_string(),
        ));
    }

    let mut problems = Vec::new();
    let mut notes = Vec::new();
    let mut root_index = RootIndex::new(&request.roots);

    let source_parsed = ParsedPath::parse_absolute(&request.source_dir);
    if source_parsed.is_none() {
        problems.push(format!(
            "Ungültiger Pfad für die Quelle: „{}“.",
            request.source_dir.display(),
        ));
    }

    let target_parsed = ParsedPath::parse_absolute(&request.target_dir);
    if target_parsed.is_none() {
        problems.push(format!(
            "Ungültiger Pfad für das Ziel: „{}“.",
            request.target_dir.display(),
        ));
    }

    let mut resolved_source: Option<ResolvedSource> = None;
    let mut files = Vec::new();
    let mut total_bytes = 0u64;

    if let Some(ref src) = source_parsed {
        match root_index.find(src) {
            RootMatch::Outside => {
                problems.push("Die Quelle liegt außerhalb der eingerichteten Ordner.".to_string());
            }
            RootMatch::Equal => {
                problems.push(
                    "Die Quelle darf nicht selbst ein eingerichteter Ordner sein, sondern muss ein Unterordner darin sein."
                        .to_string(),
                );
            }
            RootMatch::Inside(root_idx) => {
                if let Some(root_vol) = root_index.verify(fs, root_idx, &mut problems)?
                    && let Some(src_vol) = probe_source_dir(fs, src, &root_vol, &mut problems)?
                    && let Some(rel_dir) = relative_to_volume(fs, &src_vol, src, &mut problems)
                {
                    let walked = collect_source_files(fs, src, &mut problems, &mut notes)?;
                    files = walked.files;
                    total_bytes = walked.total_bytes;
                    if walked.complete {
                        if let Some(only) = &request.only {
                            filter_only(&mut files, &mut total_bytes, only, &mut problems, &mut notes);
                        } else if files.is_empty() {
                            problems.push(format!(
                                "Der Quellordner „{}“ ist leer und enthält keine Dateien.",
                                src.display_string(),
                            ));
                        }
                    }
                    resolved_source = Some(ResolvedSource { volume: src_vol, rel_dir });
                }
            }
        }
    }

    let mut resolved_target: Option<ResolvedTarget> = None;
    if let Some(ref dst) = target_parsed {
        match root_index.find(dst) {
            RootMatch::Outside => {
                problems.push("Das Ziel liegt außerhalb der eingerichteten Ordner.".to_string());
            }
            RootMatch::Equal => {
                problems.push(
                    "Das Ziel darf nicht selbst ein eingerichteter Ordner sein, sondern muss ein Unterordner darin sein."
                        .to_string(),
                );
            }
            RootMatch::Inside(root_idx) => {
                if let Some(root_vol) = root_index.verify(fs, root_idx, &mut problems)?
                    && let Some(info) = probe_target_dir(fs, dst, &root_vol, &mut problems)?
                    && let Some(rel_dir) = relative_to_volume(fs, &info.volume, dst, &mut problems)
                {
                    resolved_target = Some(ResolvedTarget {
                        volume: info.volume,
                        rel_dir,
                        existing_path: info.existing_path,
                        exists: info.exists,
                    });
                }
            }
        }
    }

    if resolved_source.is_some()
        && let Some(ref src) = source_parsed
    {
        check_no_links(fs, src, &mut problems)?;
    }
    if resolved_target.is_some()
        && let Some(ref dst) = target_parsed
    {
        check_no_links(fs, dst, &mut problems)?;
    }
    if let (Some(src), Some(dst), Some(target)) = (&source_parsed, &target_parsed, &resolved_target)
        && resolved_source.is_some()
        && target.exists
        && fs.same_file(&src.to_path_buf(), &dst.to_path_buf())?
    {
        problems.push("Quelle und Ziel sind derselbe Ordner (über eine Verknüpfung).".to_string());
    }

    let relation = check_overlap(
        source_parsed.as_ref(),
        target_parsed.as_ref(),
        resolved_source.as_ref(),
        resolved_target.as_ref(),
        &mut problems,
    );

    let (existing, copy_bytes) = if let (Some(dst), Some(target)) = (&target_parsed, &resolved_target)
        && target.exists
        && relation == PathRelation::Disjoint
    {
        check_target_entries(fs, dst, &files, &mut problems)?
    } else {
        (0, total_bytes)
    };

    let free_bytes = if let Some(ref target) = resolved_target {
        check_free_space(fs, &target.existing_path, copy_bytes, &mut problems)?
    } else {
        None
    };

    let (source_volume, source_dir) = match resolved_source {
        Some(src) => (src.volume, src.rel_dir),
        None => (String::new(), String::new()),
    };
    let (target_volume, target_dir) = match resolved_target {
        Some(dst) => (Some(dst.volume), Some(dst.rel_dir)),
        None => (None, None),
    };

    Ok(JobPlan {
        kind: request.kind,
        project_id: request.project_id,
        title: request.title.clone(),
        source_volume,
        source_dir,
        target_volume,
        target_dir,
        write_manifest: request.write_manifest,
        files,
        total_bytes,
        copy_bytes,
        free_bytes,
        existing,
        problems,
        notes,
    })
}

/// Plant das Aufräumen (Regeln 8 und 9).
///
/// Geprüft wird:
/// - Jede Datei existiert, liegt echt innerhalb eines erlaubten Ordners, alle auf demselben Laufwerk.
/// - Zwillinge existieren, liegen in erlaubten Ordnern, sind nicht die Datei selbst und stehen selbst **nicht** in
///   der Liste. Sonst könnten zwei gleiche Dateien sich gegenseitig bestätigen und beide verschwinden.
/// - Bereiche liegen innerhalb der jeweiligen Datei und sind gleich lang.
/// - Dateien aus einem Ordner `lights` haben immer einen Zwilling.
/// - Papierkorb: nicht abgeschaltet, keine Datei und nicht die Summe größer als seine Obergrenze. Passt die Summe nicht
///   mehr in den freien Teil, steht in `notes`, dass Windows dafür ältere Einträge endgültig löscht.
pub fn plan_recycle(fs: &dyn Fs, request: &RecycleRequest) -> Result<JobPlan, ArchiveError> {
    let mut problems = Vec::new();
    let mut notes = Vec::new();

    if request.items.is_empty() {
        problems.push("Die Liste der Dateien zum Aufräumen ist leer.".to_string());
        return Ok(JobPlan {
            kind: JobKind::Recycle,
            project_id: request.project_id,
            title: request.title.clone(),
            source_volume: String::new(),
            source_dir: String::new(),
            target_volume: None,
            target_dir: None,
            write_manifest: false,
            files: Vec::new(),
            total_bytes: 0,
            copy_bytes: 0,
            free_bytes: None,
            existing: 0,
            problems,
            notes,
        });
    }

    let mut root_index = RootIndex::new(&request.roots);
    let parsed_items: Vec<Option<ParsedPath>> = request
        .items
        .iter()
        .map(|item| ParsedPath::parse_absolute(&item.path))
        .collect();
    let all_item_keys: HashSet<String> = parsed_items.iter().flatten().map(ParsedPath::key).collect();

    let mut seen_item_keys: HashSet<String> = HashSet::new();
    let mut item_ids: HashMap<(String, u128), usize> = HashMap::new();
    let mut link_cache = LinkCache::default();
    let mut source_volume: Option<String> = None;
    let mut multi_volume_reported = false;
    let mut files: Vec<PlannedFile> = Vec::new();
    let mut total_bytes = 0u64;
    let mut prepared: Vec<PreparedRecycleItem> = Vec::with_capacity(request.items.len());

    for (idx, (item, parsed)) in request.items.iter().zip(parsed_items).enumerate() {
        let Some(item_parsed) = parsed else {
            problems.push(format!("Ungültiger Pfad für die Datei: „{}“.", item.path.display()));
            prepared.push(PreparedRecycleItem { parsed: None, resolved: None, file_index: None });
            continue;
        };

        if !seen_item_keys.insert(item_parsed.key()) {
            problems.push(format!(
                "Der Pfad „{}“ steht mehrfach in der Aufräumliste.",
                item_parsed.display_string(),
            ));
            prepared.push(PreparedRecycleItem {
                parsed: Some(item_parsed),
                resolved: None,
                file_index: None,
            });
            continue;
        }

        // Aussortiertes darf der Nutzer wegwerfen. Alle anderen Einzelaufnahmen nur, wenn es sie nachweislich noch gibt.
        if item.twin.is_none()
            && item_parsed.parent().is_some_and(|folder| select::folder_kind(&folder) == FolderKind::Lights)
        {
            problems.push(format!(
                "„{}“ ist eine Einzelaufnahme ohne geprüfte zweite Kopie und geht nicht in den Papierkorb.",
                item_parsed.display_string(),
            ));
        }
        let resolved = resolve_recycle_file(fs, &item_parsed, &mut root_index, &mut problems)?;
        let mut file_index = None;
        if let Some(ref info) = resolved {
            link_cache.check(fs, &item_parsed, &mut problems)?;
            item_ids.insert((normalize_volume_key(&info.volume), info.stamp.file_id), idx);
            let same_volume = match &source_volume {
                None => {
                    source_volume = Some(info.volume.clone());
                    true
                }
                Some(first) => eq_volume(first, &info.volume),
            };
            if same_volume {
                total_bytes = total_bytes.checked_add(info.stamp.size).ok_or_else(|| {
                    ArchiveError::Invalid(
                        "Die Gesamtgröße der Dateien überschreitet den darstellbaren Bereich.".to_string(),
                    )
                })?;
                file_index = Some(files.len());
                files.push(PlannedFile {
                    rel_path: info.rel_path.clone(),
                    stamp: info.stamp,
                    twin: None,
                });
            } else if !multi_volume_reported {
                multi_volume_reported = true;
                problems.push("Alle Dateien zum Aufräumen müssen auf demselben Laufwerk liegen.".to_string());
            }
        }
        prepared.push(PreparedRecycleItem { parsed: Some(item_parsed), resolved, file_index });
    }

    let mut twin_checker = RecycleTwinChecker {
        fs,
        all_item_keys: &all_item_keys,
        item_ids: &item_ids,
        root_index: &mut root_index,
        link_cache: &mut link_cache,
    };
    for (idx, (item, prep)) in request.items.iter().zip(&prepared).enumerate() {
        let Some(ref twin) = item.twin else {
            continue;
        };
        if let Some(planned_twin) = twin_checker.check(idx, &item.path, prep, twin, &mut problems)?
            && let Some(file_idx) = prep.file_index
        {
            files[file_idx].twin = Some(planned_twin);
        }
    }

    if u32::try_from(files.len()).is_err() {
        return Err(ArchiveError::Invalid("Zu viele Dateien im Auftrag.".to_string()));
    }
    files.sort_by(|a, b| cmp_nocase(&a.rel_path, &b.rel_path));

    if let Some(ref vol) = source_volume
        && !files.is_empty()
    {
        check_recycle_bin(fs, vol, &files, total_bytes, &mut problems, &mut notes)?;
    }

    Ok(JobPlan {
        kind: JobKind::Recycle,
        project_id: request.project_id,
        title: request.title.clone(),
        source_volume: source_volume.unwrap_or_default(),
        source_dir: String::new(),
        target_volume: None,
        target_dir: None,
        write_manifest: false,
        files,
        total_bytes,
        copy_bytes: 0,
        free_bytes: None,
        existing: 0,
        problems,
        notes,
    })
}

#[derive(Debug, Clone)]
struct ParsedPath {
    drive: char,
    segments: Vec<String>,
}

impl ParsedPath {
    /// Prüft auf einen absoluten Windows-Pfad mit Laufwerksbuchstaben (`E:\…`, `/` erlaubt).
    /// `std::path::Path::components` entfernt `.` stillschweigend, daher wird der Rohtext zerlegt.
    fn parse_absolute(path: &Path) -> Option<ParsedPath> {
        let text = path.to_str()?;
        if text.contains('\0') {
            return None;
        }
        let bytes = text.as_bytes();
        if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
            return None;
        }
        if bytes[2] != b'\\' && bytes[2] != b'/' {
            return None;
        }
        let drive = char::from(bytes[0]).to_ascii_uppercase();
        let mut segments = Vec::new();
        for seg in text[3..].split(['\\', '/']) {
            if seg.is_empty() {
                continue;
            }
            // Windows entfernt Punkt und Leerzeichen am Ende eines Namens still: `lights.` wäre `lights`.
            if seg == "." || seg == ".." || seg.ends_with('.') || seg.ends_with(' ') {
                return None;
            }
            segments.push(seg.to_string());
        }
        Some(ParsedPath { drive, segments })
    }

    fn parse_mount(path: &Path) -> Option<ParsedPath> {
        if let Some(parsed) = ParsedPath::parse_absolute(path) {
            return Some(parsed);
        }
        let text = path.to_str()?;
        let bytes = text.as_bytes();
        if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            let drive = char::from(bytes[0]).to_ascii_uppercase();
            return Some(ParsedPath { drive, segments: Vec::new() });
        }
        None
    }

    fn display_string(&self) -> String {
        if self.segments.is_empty() {
            format!("{}:\\", self.drive)
        } else {
            format!("{}:\\{}", self.drive, self.segments.join("\\"))
        }
    }

    fn to_path_buf(&self) -> PathBuf {
        PathBuf::from(self.display_string())
    }

    fn key(&self) -> String {
        self.display_string().to_lowercase()
    }

    fn parent(&self) -> Option<ParsedPath> {
        if self.segments.is_empty() {
            return None;
        }
        Some(ParsedPath {
            drive: self.drive,
            segments: self.segments[..self.segments.len() - 1].to_vec(),
        })
    }

    fn join(&self, name: &str) -> ParsedPath {
        let mut segments = self.segments.clone();
        segments.push(name.to_string());
        ParsedPath { drive: self.drive, segments }
    }

    fn is_same(&self, other: &ParsedPath) -> bool {
        self.drive == other.drive
            && self.segments.len() == other.segments.len()
            && self.segments.iter().zip(&other.segments).all(|(a, b)| eq_nocase(a, b))
    }

    fn is_strictly_inside(&self, ancestor: &ParsedPath) -> bool {
        self.drive == ancestor.drive
            && self.segments.len() > ancestor.segments.len()
            && ancestor.segments.iter().zip(&self.segments).all(|(a, b)| eq_nocase(a, b))
    }

    fn relative_to(&self, base: &ParsedPath) -> Option<String> {
        if self.drive != base.drive || self.segments.len() < base.segments.len() {
            return None;
        }
        if !base.segments.iter().zip(&self.segments).all(|(a, b)| eq_nocase(a, b)) {
            return None;
        }
        Some(self.segments[base.segments.len()..].join("\\"))
    }
}

struct ParsedRoot<'a> {
    root: &'a AllowedRoot,
    parsed: ParsedPath,
}

enum RootMatch {
    Inside(usize),
    Equal,
    Outside,
}

#[derive(Clone)]
enum RootState {
    Verified(String),
    Failed,
}

struct RootIndex<'a> {
    roots: Vec<ParsedRoot<'a>>,
    states: Vec<Option<RootState>>,
}

impl<'a> RootIndex<'a> {
    fn new(roots: &'a [AllowedRoot]) -> RootIndex<'a> {
        let parsed: Vec<ParsedRoot<'a>> = roots
            .iter()
            .filter_map(|root| {
                ParsedPath::parse_absolute(&root.path).map(|parsed| ParsedRoot { root, parsed })
            })
            .collect();
        let states = vec![None; parsed.len()];
        RootIndex { roots: parsed, states }
    }

    fn find(&self, path: &ParsedPath) -> RootMatch {
        let mut best_inside: Option<(usize, usize)> = None;
        let mut equal = false;
        for (idx, entry) in self.roots.iter().enumerate() {
            if path.is_strictly_inside(&entry.parsed) {
                let depth = entry.parsed.segments.len();
                if best_inside.is_none_or(|(_, best_depth)| depth > best_depth) {
                    best_inside = Some((idx, depth));
                }
            } else if path.is_same(&entry.parsed) {
                equal = true;
            }
        }
        if let Some((idx, _)) = best_inside {
            RootMatch::Inside(idx)
        } else if equal {
            RootMatch::Equal
        } else {
            RootMatch::Outside
        }
    }

    fn verify(
        &mut self,
        fs: &dyn Fs,
        idx: usize,
        problems: &mut Vec<String>,
    ) -> Result<Option<String>, ArchiveError> {
        if let Some(state) = &self.states[idx] {
            return Ok(match state {
                RootState::Verified(vol) => Some(vol.clone()),
                RootState::Failed => None,
            });
        }

        let entry = &self.roots[idx];
        let result = match find_nearest_existing(fs, &entry.parsed)? {
            ProbeStep::Unreachable => {
                problems.push(format!(
                    "Das Laufwerk für „{}“ ist nicht erreichbar.",
                    entry.root.path.display(),
                ));
                None
            }
            ProbeStep::Found { path: existing_path, kind: EntryKind::Dir, .. } => {
                match fs.volume_of(&existing_path.to_path_buf()) {
                    Ok(vol) if eq_volume(&vol, &entry.root.volume) => Some(vol),
                    Ok(_) => {
                        problems.push(format!(
                            "Unter dem Buchstaben von „{}“ steckt ein anderes Laufwerk als eingerichtet.",
                            entry.root.path.display(),
                        ));
                        None
                    }
                    Err(err) if matches!(err.kind, FsErrorKind::DeviceGone | FsErrorKind::NotFound) => {
                        problems.push(format!(
                            "Das Laufwerk für „{}“ ist nicht erreichbar.",
                            entry.root.path.display(),
                        ));
                        None
                    }
                    Err(err) => return Err(err.into()),
                }
            }
            ProbeStep::Found { path: blocking, is_exact: true, .. } => {
                problems.push(format!(
                    "Der eingerichtete Ordner „{}“ ist kein Ordner.",
                    blocking.display_string(),
                ));
                None
            }
            ProbeStep::Found { path: blocking, is_exact: false, .. } => {
                problems.push(format!(
                    "Der eingerichtete Ordner „{}“ liegt unter „{}“, das kein Ordner ist.",
                    entry.root.path.display(),
                    blocking.display_string(),
                ));
                None
            }
        };

        self.states[idx] = Some(match &result {
            Some(vol) => RootState::Verified(vol.clone()),
            None => RootState::Failed,
        });
        Ok(result)
    }
}

enum ProbeStep {
    Found { path: ParsedPath, kind: EntryKind, is_exact: bool },
    Unreachable,
}

fn find_nearest_existing(fs: &dyn Fs, target: &ParsedPath) -> Result<ProbeStep, ArchiveError> {
    let mut current = target.clone();
    let mut is_exact = true;
    loop {
        match fs.probe(&current.to_path_buf()) {
            Ok(Some(kind)) => return Ok(ProbeStep::Found { path: current, kind, is_exact }),
            Ok(None) | Err(FsError { kind: FsErrorKind::NotFound, .. }) => match current.parent() {
                Some(parent) => {
                    current = parent;
                    is_exact = false;
                }
                None => return Ok(ProbeStep::Unreachable),
            },
            Err(err) if err.kind == FsErrorKind::DeviceGone => return Ok(ProbeStep::Unreachable),
            Err(err) => return Err(err.into()),
        }
    }
}

fn relative_to_volume(
    fs: &dyn Fs,
    volume: &str,
    path: &ParsedPath,
    problems: &mut Vec<String>,
) -> Option<String> {
    let Some(mount) = fs.mount_of(volume) else {
        problems.push(format!(
            "Das Laufwerk für „{}“ ist nicht mehr erreichbar.",
            path.display_string(),
        ));
        return None;
    };
    if let Some(mount_parsed) = ParsedPath::parse_mount(&mount)
        && let Some(rel) = path.relative_to(&mount_parsed)
    {
        return Some(rel);
    }
    // Nicht raten: Ein falscher relativer Pfad würde später woanders arbeiten (Regel 10).
    problems.push(format!(
        "„{}“ liegt nicht unter dem Einhängepunkt {} seines Laufwerks. So eingehängte Laufwerke unterstützt die App \
         nicht.",
        path.display_string(),
        mount.display(),
    ));
    None
}

#[derive(Default)]
struct LinkCache {
    clean: HashSet<String>,
    links: HashSet<String>,
}

impl LinkCache {
    /// Keine Verknüpfung (Junction, symbolischer Link) auf dem Weg vom Laufwerk bis zu `path`, soweit er existiert.
    /// Über eine Verknüpfung könnten Quelle, Ziel oder Zwilling dieselben Dateien sein (Befund R1 / F1).
    fn check(&mut self, fs: &dyn Fs, path: &ParsedPath, problems: &mut Vec<String>) -> Result<(), ArchiveError> {
        for len in 1..=path.segments.len() {
            let prefix = ParsedPath { drive: path.drive, segments: path.segments[..len].to_vec() };
            let key = prefix.key();
            if self.clean.contains(&key) {
                continue;
            }
            if self.links.contains(&key) {
                return Ok(());
            }
            match fs.probe(&prefix.to_path_buf()) {
                Ok(Some(EntryKind::Other)) => {
                    self.links.insert(key);
                    problems.push(format!(
                        "„{}“ ist eine Verknüpfung. Über Verknüpfungen arbeitet die App nicht.",
                        prefix.display_string(),
                    ));
                    return Ok(());
                }
                Ok(Some(_)) => {
                    self.clean.insert(key);
                }
                Ok(None) | Err(FsError { kind: FsErrorKind::NotFound | FsErrorKind::DeviceGone, .. }) => {
                    return Ok(());
                }
                Err(err) => return Err(err.into()),
            }
        }
        Ok(())
    }
}

fn check_no_links(fs: &dyn Fs, path: &ParsedPath, problems: &mut Vec<String>) -> Result<(), ArchiveError> {
    LinkCache::default().check(fs, path, problems)
}

struct ResolvedSource {
    volume: String,
    rel_dir: String,
}

struct TargetDirInfo {
    volume: String,
    existing_path: ParsedPath,
    exists: bool,
}

struct ResolvedTarget {
    volume: String,
    rel_dir: String,
    existing_path: ParsedPath,
    exists: bool,
}

fn probe_source_dir(
    fs: &dyn Fs,
    src: &ParsedPath,
    root_vol: &str,
    problems: &mut Vec<String>,
) -> Result<Option<String>, ArchiveError> {
    let src_path = src.to_path_buf();
    let label = src.display_string();
    match fs.probe(&src_path) {
        Ok(Some(EntryKind::Dir)) => {}
        Ok(None) | Err(FsError { kind: FsErrorKind::NotFound, .. }) => {
            if fs.mount_of(root_vol).is_none() {
                problems.push(format!("Das Laufwerk für die Quelle „{label}“ ist nicht erreichbar."));
            } else {
                problems.push(format!("Der Quellordner „{label}“ existiert nicht."));
            }
            return Ok(None);
        }
        Ok(Some(EntryKind::File(_))) => {
            problems.push(format!("Die Quelle „{label}“ ist eine Datei und kein Ordner."));
            return Ok(None);
        }
        Ok(Some(EntryKind::Other)) => {
            problems.push(format!("Die Quelle „{label}“ ist kein normaler Ordner."));
            return Ok(None);
        }
        Err(err) if err.kind == FsErrorKind::DeviceGone => {
            problems.push(format!("Das Laufwerk für die Quelle „{label}“ ist nicht erreichbar."));
            return Ok(None);
        }
        Err(err) => return Err(err.into()),
    }

    match fs.volume_of(&src_path) {
        Ok(vol) if eq_volume(&vol, root_vol) => Ok(Some(vol)),
        Ok(_) => {
            problems.push(
                "Die Quelle liegt auf einem anderen Laufwerk als der eingerichtete Ordner.".to_string(),
            );
            Ok(None)
        }
        Err(err) if matches!(err.kind, FsErrorKind::DeviceGone | FsErrorKind::NotFound) => {
            problems.push(format!("Das Laufwerk für die Quelle „{label}“ ist nicht erreichbar."));
            Ok(None)
        }
        Err(err) => Err(err.into()),
    }
}

fn probe_target_dir(
    fs: &dyn Fs,
    dst: &ParsedPath,
    root_vol: &str,
    problems: &mut Vec<String>,
) -> Result<Option<TargetDirInfo>, ArchiveError> {
    match find_nearest_existing(fs, dst)? {
        ProbeStep::Unreachable => {
            problems.push(format!(
                "Das Laufwerk für das Ziel „{}“ ist nicht erreichbar.",
                dst.display_string(),
            ));
            Ok(None)
        }
        ProbeStep::Found { path: existing_path, kind: EntryKind::Dir, is_exact } => {
            match fs.volume_of(&existing_path.to_path_buf()) {
                Ok(vol) if eq_volume(&vol, root_vol) => {
                    Ok(Some(TargetDirInfo { volume: vol, existing_path, exists: is_exact }))
                }
                Ok(_) => {
                    problems.push(
                        "Das Ziel liegt auf einem anderen Laufwerk als der eingerichtete Ordner.".to_string(),
                    );
                    Ok(None)
                }
                Err(err) if matches!(err.kind, FsErrorKind::DeviceGone | FsErrorKind::NotFound) => {
                    problems.push(format!(
                        "Das Laufwerk für das Ziel „{}“ ist nicht erreichbar.",
                        dst.display_string(),
                    ));
                    Ok(None)
                }
                Err(err) => Err(err.into()),
            }
        }
        ProbeStep::Found { path: blocking, is_exact: true, .. } => {
            problems.push(format!("Das Ziel „{}“ ist kein Ordner.", blocking.display_string()));
            Ok(None)
        }
        ProbeStep::Found { path: blocking, is_exact: false, .. } => {
            problems.push(format!(
                "Über dem Ziel liegt unter „{}“ eine Datei oder Verknüpfung statt eines Ordners.",
                blocking.display_string(),
            ));
            Ok(None)
        }
    }
}

struct WalkResult {
    files: Vec<PlannedFile>,
    total_bytes: u64,
    complete: bool,
}

fn collect_source_files(
    fs: &dyn Fs,
    source_root: &ParsedPath,
    problems: &mut Vec<String>,
    notes: &mut Vec<String>,
) -> Result<WalkResult, ArchiveError> {
    let mut files = Vec::new();
    let mut total_bytes = 0u64;
    let mut stack = vec![(source_root.clone(), String::new())];

    while let Some((dir, rel_prefix)) = stack.pop() {
        let entries = match fs.list_dir(&dir.to_path_buf()) {
            Ok(entries) => entries,
            Err(err) if matches!(err.kind, FsErrorKind::DeviceGone | FsErrorKind::NotFound) => {
                problems.push(format!(
                    "Das Laufwerk für „{}“ ist nicht mehr erreichbar.",
                    dir.display_string(),
                ));
                return Ok(WalkResult { files, total_bytes, complete: false });
            }
            Err(err) => return Err(err.into()),
        };

        let mut subdirs = Vec::new();
        for entry in entries {
            if entry.name.is_empty()
                || entry.name == "."
                || entry.name == ".."
                || entry.name.contains(['\\', '/'])
            {
                continue;
            }
            let rel_path = if rel_prefix.is_empty() {
                entry.name.clone()
            } else {
                format!("{rel_prefix}\\{}", entry.name)
            };
            match entry.kind {
                EntryKind::File(stamp) => {
                    if is_own_file(&entry.name) {
                        continue;
                    }
                    total_bytes = total_bytes.checked_add(stamp.size).ok_or_else(|| {
                        ArchiveError::Invalid(
                            "Die Gesamtgröße der Dateien überschreitet den darstellbaren Bereich.".to_string(),
                        )
                    })?;
                    files.push(PlannedFile { rel_path, stamp, twin: None });
                }
                EntryKind::Dir => {
                    subdirs.push((dir.join(&entry.name), rel_path));
                }
                EntryKind::Other => {
                    notes.push(format!("Übersprungen (Verknüpfung oder Sondertyp): {rel_path}"));
                }
            }
        }
        for sub in subdirs.into_iter().rev() {
            stack.push(sub);
        }
    }

    if u32::try_from(files.len()).is_err() {
        return Err(ArchiveError::Invalid("Zu viele Dateien im Auftrag.".to_string()));
    }
    files.sort_by(|a, b| cmp_nocase(&a.rel_path, &b.rel_path));
    Ok(WalkResult { files, total_bytes, complete: true })
}

fn filter_only(
    files: &mut Vec<PlannedFile>,
    total_bytes: &mut u64,
    only: &[String],
    problems: &mut Vec<String>,
    notes: &mut Vec<String>,
) {
    if only.is_empty() {
        files.clear();
        *total_bytes = 0;
        problems.push("Die Liste der ausgewählten Dateien ist leer.".to_string());
        return;
    }

    let mut wanted: HashMap<String, bool> = only.iter().map(|path| (path.to_lowercase(), false)).collect();
    let mut kept_bytes = 0u64;
    files.retain(|file| {
        if let Some(found) = wanted.get_mut(&file.rel_path.to_lowercase()) {
            *found = true;
            kept_bytes = kept_bytes.saturating_add(file.stamp.size);
            true
        } else {
            false
        }
    });
    *total_bytes = kept_bytes;

    let missing = wanted.values().filter(|&&found| !found).count();
    if files.is_empty() {
        problems.push("Keine der ausgewählten Dateien liegt mehr im Quellordner.".to_string());
    } else if missing > 0 {
        notes.push(match missing {
            1 => "1 ausgewählte Datei fehlt inzwischen im Quellordner und wird ausgelassen.".to_string(),
            n => format!("{n} ausgewählte Dateien fehlen inzwischen im Quellordner und werden ausgelassen."),
        });
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PathRelation {
    Disjoint,
    Same,
    FirstInsideSecond,
    SecondInsideFirst,
}

fn segments_relation<S: AsRef<str>>(a: &[S], b: &[S]) -> PathRelation {
    let common = a.len().min(b.len());
    if !a[..common].iter().zip(&b[..common]).all(|(x, y)| eq_nocase(x.as_ref(), y.as_ref())) {
        return PathRelation::Disjoint;
    }
    match a.len().cmp(&b.len()) {
        Ordering::Equal => PathRelation::Same,
        Ordering::Greater => PathRelation::FirstInsideSecond,
        Ordering::Less => PathRelation::SecondInsideFirst,
    }
}

fn split_rel(rel: &str) -> Vec<&str> {
    rel.split('\\').filter(|part| !part.is_empty()).collect()
}

fn check_overlap(
    source_parsed: Option<&ParsedPath>,
    target_parsed: Option<&ParsedPath>,
    resolved_source: Option<&ResolvedSource>,
    resolved_target: Option<&ResolvedTarget>,
    problems: &mut Vec<String>,
) -> PathRelation {
    let relation = if let (Some(src), Some(dst)) = (resolved_source, resolved_target) {
        if eq_volume(&src.volume, &dst.volume) {
            let src_segs = split_rel(&src.rel_dir);
            let dst_segs = split_rel(&dst.rel_dir);
            segments_relation(&src_segs, &dst_segs)
        } else {
            PathRelation::Disjoint
        }
    } else if let (Some(src), Some(dst)) = (source_parsed, target_parsed) {
        if src.drive == dst.drive {
            segments_relation(&src.segments, &dst.segments)
        } else {
            PathRelation::Disjoint
        }
    } else {
        PathRelation::Disjoint
    };

    match relation {
        PathRelation::Same => {
            problems.push("Quelle und Ziel sind gleich und dürfen nicht ineinander liegen.".to_string());
        }
        PathRelation::SecondInsideFirst => {
            problems.push(
                "Das Ziel liegt innerhalb der Quelle; Quelle und Ziel dürfen nicht ineinander liegen.".to_string(),
            );
        }
        PathRelation::FirstInsideSecond => {
            problems.push(
                "Die Quelle liegt innerhalb des Ziels; Quelle und Ziel dürfen nicht ineinander liegen.".to_string(),
            );
        }
        PathRelation::Disjoint => {}
    }

    relation
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TargetDirState {
    Exists,
    Missing,
    Blocked,
}

fn check_target_entries(
    fs: &dyn Fs,
    dst: &ParsedPath,
    files: &[PlannedFile],
    problems: &mut Vec<String>,
) -> Result<(u32, u64), ArchiveError> {
    let mut dir_cache: HashMap<String, TargetDirState> = HashMap::new();
    let mut existing = 0u32;
    let mut copy_bytes = 0u64;

    for file in files {
        let parts: Vec<&str> = file.rel_path.split('\\').collect();
        let Some((&file_name, parent_parts)) = parts.split_last() else {
            continue;
        };

        let mut cur_path = dst.clone();
        let mut cur_rel = String::new();
        let mut parent_state = TargetDirState::Exists;

        for &part in parent_parts {
            if !cur_rel.is_empty() {
                cur_rel.push('\\');
            }
            cur_rel.push_str(part);
            cur_path = cur_path.join(part);
            let cache_key = cur_rel.to_lowercase();
            if let Some(&cached) = dir_cache.get(&cache_key) {
                if cached != TargetDirState::Exists {
                    parent_state = cached;
                    break;
                }
                continue;
            }
            match fs.probe(&cur_path.to_path_buf()) {
                Ok(Some(EntryKind::Dir)) => {
                    dir_cache.insert(cache_key, TargetDirState::Exists);
                }
                Ok(None) | Err(FsError { kind: FsErrorKind::NotFound, .. }) => {
                    dir_cache.insert(cache_key, TargetDirState::Missing);
                    parent_state = TargetDirState::Missing;
                    break;
                }
                Ok(Some(EntryKind::File(_))) => {
                    dir_cache.insert(cache_key, TargetDirState::Blocked);
                    problems.push(format!(
                        "Am Ziel liegt unter „{cur_rel}“ bereits eine Datei statt eines Ordners.",
                    ));
                    parent_state = TargetDirState::Blocked;
                    break;
                }
                Ok(Some(EntryKind::Other)) => {
                    dir_cache.insert(cache_key, TargetDirState::Blocked);
                    problems.push(format!(
                        "Am Ziel liegt unter „{cur_rel}“ eine Verknüpfung statt eines Ordners.",
                    ));
                    parent_state = TargetDirState::Blocked;
                    break;
                }
                Err(err) if err.kind == FsErrorKind::DeviceGone => {
                    problems.push("Das Ziellaufwerk ist nicht mehr erreichbar.".to_string());
                    return Ok((existing, copy_bytes));
                }
                Err(err) => return Err(err.into()),
            }
        }

        if parent_state != TargetDirState::Exists {
            copy_bytes = copy_bytes.saturating_add(file.stamp.size);
            continue;
        }

        let target_file = cur_path.join(file_name);
        match fs.probe(&target_file.to_path_buf()) {
            Ok(None) | Err(FsError { kind: FsErrorKind::NotFound, .. }) => {
                copy_bytes = copy_bytes.saturating_add(file.stamp.size);
            }
            Ok(Some(EntryKind::File(_))) => {
                existing = existing.checked_add(1).ok_or_else(|| {
                    ArchiveError::Invalid("Zu viele Dateien im Auftrag.".to_string())
                })?;
            }
            Ok(Some(EntryKind::Dir)) => {
                copy_bytes = copy_bytes.saturating_add(file.stamp.size);
                problems.push(format!(
                    "Am Ziel liegt unter „{}“ bereits ein Ordner statt einer Datei.",
                    file.rel_path,
                ));
            }
            Ok(Some(EntryKind::Other)) => {
                copy_bytes = copy_bytes.saturating_add(file.stamp.size);
                problems.push(format!(
                    "Am Ziel liegt unter „{}“ eine Verknüpfung statt einer Datei.",
                    file.rel_path,
                ));
            }
            Err(err) if err.kind == FsErrorKind::DeviceGone => {
                problems.push("Das Ziellaufwerk ist nicht mehr erreichbar.".to_string());
                break;
            }
            Err(err) => return Err(err.into()),
        }
    }

    Ok((existing, copy_bytes))
}

fn check_free_space(
    fs: &dyn Fs,
    existing_target: &ParsedPath,
    copy_bytes: u64,
    problems: &mut Vec<String>,
) -> Result<Option<u64>, ArchiveError> {
    match fs.free_bytes(&existing_target.to_path_buf()) {
        Ok(free) => {
            let needed = u128::from(copy_bytes) + u128::from(FREE_RESERVE);
            if u128::from(free) < needed {
                problems.push(format!(
                    "Auf dem Ziellaufwerk ist nicht genug Platz frei: benötigt werden {} (einschließlich {} Reserve), frei sind {}.",
                    format_gb_u128(needed),
                    format_gb(FREE_RESERVE),
                    format_gb(free),
                ));
            }
            Ok(Some(free))
        }
        Err(err) if matches!(err.kind, FsErrorKind::DeviceGone | FsErrorKind::NotFound) => {
            problems.push(
                "Der freie Platz auf dem Ziellaufwerk konnte nicht geprüft werden, weil das Laufwerk nicht erreichbar ist."
                    .to_string(),
            );
            Ok(None)
        }
        Err(err) => Err(err.into()),
    }
}

struct ResolvedRecycleFile {
    volume: String,
    rel_path: String,
    stamp: FileStamp,
}

struct PreparedRecycleItem {
    parsed: Option<ParsedPath>,
    resolved: Option<ResolvedRecycleFile>,
    file_index: Option<usize>,
}

fn resolve_recycle_file(
    fs: &dyn Fs,
    item_parsed: &ParsedPath,
    root_index: &mut RootIndex<'_>,
    problems: &mut Vec<String>,
) -> Result<Option<ResolvedRecycleFile>, ArchiveError> {
    let label = item_parsed.display_string();
    let root_idx = match root_index.find(item_parsed) {
        RootMatch::Inside(idx) => idx,
        RootMatch::Equal => {
            problems.push(format!(
                "Der Pfad „{label}“ ist ein eingerichteter Ordner und keine Datei darin.",
            ));
            return Ok(None);
        }
        RootMatch::Outside => {
            problems.push(format!(
                "Die Datei „{label}“ liegt außerhalb der eingerichteten Ordner.",
            ));
            return Ok(None);
        }
    };

    let Some(root_vol) = root_index.verify(fs, root_idx, problems)? else {
        return Ok(None);
    };

    let path_buf = item_parsed.to_path_buf();
    let stamp = match fs.probe(&path_buf) {
        Ok(Some(EntryKind::File(stamp))) => stamp,
        Ok(None) | Err(FsError { kind: FsErrorKind::NotFound, .. }) => {
            if fs.mount_of(&root_vol).is_none() {
                problems.push(format!("Das Laufwerk für „{label}“ ist nicht erreichbar."));
            } else {
                problems.push(format!("Die Datei „{label}“ existiert nicht."));
            }
            return Ok(None);
        }
        Ok(Some(EntryKind::Dir)) => {
            problems.push(format!("„{label}“ ist ein Ordner und keine Datei."));
            return Ok(None);
        }
        Ok(Some(EntryKind::Other)) => {
            problems.push(format!(
                "„{label}“ ist eine Verknüpfung oder ein Sondertyp und kann nicht aufgeräumt werden.",
            ));
            return Ok(None);
        }
        Err(err) if err.kind == FsErrorKind::DeviceGone => {
            problems.push(format!("Das Laufwerk für „{label}“ ist nicht erreichbar."));
            return Ok(None);
        }
        Err(err) => return Err(err.into()),
    };

    let vol = match fs.volume_of(&path_buf) {
        Ok(vol) if eq_volume(&vol, &root_vol) => vol,
        Ok(_) => {
            problems.push(format!(
                "Die Datei „{label}“ liegt auf einem anderen Laufwerk als der eingerichtete Ordner.",
            ));
            return Ok(None);
        }
        Err(err) if matches!(err.kind, FsErrorKind::DeviceGone | FsErrorKind::NotFound) => {
            problems.push(format!("Das Laufwerk für „{label}“ ist nicht erreichbar."));
            return Ok(None);
        }
        Err(err) => return Err(err.into()),
    };

    let Some(rel_path) = relative_to_volume(fs, &vol, item_parsed, problems) else {
        return Ok(None);
    };

    Ok(Some(ResolvedRecycleFile { volume: vol, rel_path, stamp }))
}

struct RecycleTwinChecker<'a, 'b> {
    fs: &'a dyn Fs,
    all_item_keys: &'a HashSet<String>,
    item_ids: &'a HashMap<(String, u128), usize>,
    root_index: &'a mut RootIndex<'b>,
    link_cache: &'a mut LinkCache,
}

impl RecycleTwinChecker<'_, '_> {
    fn check(
        &mut self,
        idx: usize,
        item_path: &Path,
        prep: &PreparedRecycleItem,
        twin: &RecycleTwin,
        problems: &mut Vec<String>,
    ) -> Result<Option<PlannedTwin>, ArchiveError> {
        let item_label = prep
            .parsed
            .as_ref()
            .map_or_else(|| item_path.display().to_string(), ParsedPath::display_string);

        if twin.range.1 != twin.twin_range.1 {
            problems.push(format!(
                "Die zu vergleichenden Bereiche von „{item_label}“ und seinem Zwilling sind verschieden lang.",
            ));
        }

        if let Some(ref resolved_item) = prep.resolved
            && !range_fits(twin.range, resolved_item.stamp.size)
        {
            problems.push(format!(
                "Der zu vergleichende Bereich von „{item_label}“ ragt über das Dateiende hinaus.",
            ));
        }

        let Some(twin_parsed) = ParsedPath::parse_absolute(&twin.path) else {
            problems.push(format!(
                "Ungültiger Pfad für den Zwilling: „{}“.",
                twin.path.display(),
            ));
            return Ok(None);
        };

        let twin_label = twin_parsed.display_string();
        let mut self_or_listed = false;
        if let Some(ref item_parsed) = prep.parsed
            && twin_parsed.is_same(item_parsed)
        {
            problems.push(format!(
                "Der Zwilling von „{item_label}“ darf nicht dieselbe Datei sein.",
            ));
            self_or_listed = true;
        } else if self.all_item_keys.contains(&twin_parsed.key()) {
            problems.push(format!(
                "Der Zwilling „{twin_label}“ steht selbst in der Aufräumliste.",
            ));
            self_or_listed = true;
        }

        let root_idx = match self.root_index.find(&twin_parsed) {
            RootMatch::Inside(root_idx) => root_idx,
            RootMatch::Equal => {
                problems.push(format!(
                    "Der Zwilling „{twin_label}“ ist ein eingerichteter Ordner und keine Datei darin.",
                ));
                return Ok(None);
            }
            RootMatch::Outside => {
                problems.push(format!(
                    "Der Zwilling „{twin_label}“ liegt außerhalb der eingerichteten Ordner.",
                ));
                return Ok(None);
            }
        };

        let Some(root_vol) = self.root_index.verify(self.fs, root_idx, problems)? else {
            return Ok(None);
        };

        let twin_path_buf = twin_parsed.to_path_buf();
        let twin_stamp = match self.fs.probe(&twin_path_buf) {
            Ok(Some(EntryKind::File(stamp))) => stamp,
            Ok(None) | Err(FsError { kind: FsErrorKind::NotFound, .. }) => {
                if self.fs.mount_of(&root_vol).is_none() {
                    problems.push(format!(
                        "Das Laufwerk des Zwillings „{twin_label}“ ist nicht erreichbar.",
                    ));
                } else {
                    problems.push(format!("Der Zwilling „{twin_label}“ existiert nicht."));
                }
                return Ok(None);
            }
            Ok(Some(EntryKind::Dir)) => {
                problems.push(format!(
                    "Der Zwilling „{twin_label}“ ist ein Ordner und keine Datei.",
                ));
                return Ok(None);
            }
            Ok(Some(EntryKind::Other)) => {
                problems.push(format!("Der Zwilling „{twin_label}“ ist keine normale Datei."));
                return Ok(None);
            }
            Err(err) if err.kind == FsErrorKind::DeviceGone => {
                problems.push(format!(
                    "Das Laufwerk des Zwillings „{twin_label}“ ist nicht erreichbar.",
                ));
                return Ok(None);
            }
            Err(err) => return Err(err.into()),
        };

        let twin_vol = match self.fs.volume_of(&twin_path_buf) {
            Ok(vol) if eq_volume(&vol, &root_vol) => vol,
            Ok(_) => {
                problems.push(format!(
                    "Der Zwilling „{twin_label}“ liegt auf einem anderen Laufwerk als der eingerichtete Ordner.",
                ));
                return Ok(None);
            }
            Err(err) if matches!(err.kind, FsErrorKind::DeviceGone | FsErrorKind::NotFound) => {
                problems.push(format!(
                    "Das Laufwerk des Zwillings „{twin_label}“ ist nicht erreichbar.",
                ));
                return Ok(None);
            }
            Err(err) => return Err(err.into()),
        };

        self.link_cache.check(self.fs, &twin_parsed, problems)?;

        if !self_or_listed {
            let twin_id_key = (normalize_volume_key(&twin_vol), twin_stamp.file_id);
            let same_as_item = if let (Some(item_parsed), Some(resolved_item)) = (&prep.parsed, &prep.resolved) {
                if eq_volume(&resolved_item.volume, &twin_vol)
                    && resolved_item.stamp.file_id == twin_stamp.file_id
                {
                    true
                } else {
                    match self.fs.same_file(&item_parsed.to_path_buf(), &twin_path_buf) {
                        Ok(same) => same,
                        Err(err) if err.kind == FsErrorKind::DeviceGone => {
                            problems.push(format!(
                                "Das Laufwerk für „{item_label}“ oder seinen Zwilling ist nicht erreichbar.",
                            ));
                            return Ok(None);
                        }
                        Err(err) => return Err(err.into()),
                    }
                }
            } else {
                false
            };
            if same_as_item {
                problems.push(format!(
                    "Der Zwilling von „{item_label}“ darf nicht dieselbe Datei sein.",
                ));
            } else if let Some(&other_idx) = self.item_ids.get(&twin_id_key)
                && other_idx != idx
            {
                problems.push(format!(
                    "Der Zwilling „{twin_label}“ steht selbst in der Aufräumliste.",
                ));
            }
        }

        if !range_fits(twin.twin_range, twin_stamp.size) {
            problems.push(format!(
                "Der zu vergleichende Bereich des Zwillings „{twin_label}“ ragt über das Dateiende hinaus.",
            ));
        }

        let Some(twin_rel) = relative_to_volume(self.fs, &twin_vol, &twin_parsed, problems) else {
            return Ok(None);
        };

        Ok(Some(PlannedTwin {
            volume: twin_vol,
            path: twin_rel,
            range: twin.range,
            twin_range: twin.twin_range,
        }))
    }
}

fn check_recycle_bin(
    fs: &dyn Fs,
    volume: &str,
    files: &[PlannedFile],
    total_bytes: u64,
    problems: &mut Vec<String>,
    notes: &mut Vec<String>,
) -> Result<(), ArchiveError> {
    let bin = match fs.recycle_bin(volume) {
        Ok(bin) => bin,
        Err(err) if matches!(err.kind, FsErrorKind::DeviceGone | FsErrorKind::NotFound) => {
            problems.push("Der Papierkorb des Laufwerks ist nicht erreichbar.".to_string());
            return Ok(());
        }
        Err(err) => return Err(err.into()),
    };

    if bin.nuke_on_delete {
        problems.push(
            "Der Papierkorb dieses Laufwerks ist abgeschaltet; die App löscht Dateien nicht endgültig.".to_string(),
        );
        return Ok(());
    }

    let mut any_file_too_large = false;
    for file in files {
        if file.stamp.size > bin.max_bytes {
            any_file_too_large = true;
            problems.push(format!(
                "Die Datei „{}“ ({}) ist größer als der Papierkorb ({}); Windows würde sie endgültig löschen.",
                file.rel_path,
                format_gb(file.stamp.size),
                format_gb(bin.max_bytes),
            ));
        }
    }
    if any_file_too_large {
        return Ok(());
    }

    if total_bytes > bin.max_bytes {
        problems.push(format!(
            "Die ausgewählten Dateien ({}) sind zusammen größer als der Papierkorb ({}); Windows würde sie endgültig löschen.",
            format_gb(total_bytes),
            format_gb(bin.max_bytes),
        ));
    } else if u128::from(bin.used_bytes) + u128::from(total_bytes) > u128::from(bin.max_bytes) {
        notes.push(format!(
            "Im Papierkorb sind bereits {} von {} belegt; für diese {} löscht Windows ältere Einträge im Papierkorb endgültig.",
            format_gb(bin.used_bytes),
            format_gb(bin.max_bytes),
            format_gb(total_bytes),
        ));
    }

    Ok(())
}

fn eq_nocase(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        a.eq_ignore_ascii_case(b)
    } else {
        a.to_lowercase() == b.to_lowercase()
    }
}

fn cmp_nocase(a: &str, b: &str) -> Ordering {
    if a.is_ascii() && b.is_ascii() {
        a.as_bytes()
            .iter()
            .map(u8::to_ascii_lowercase)
            .cmp(b.as_bytes().iter().map(u8::to_ascii_lowercase))
            .then_with(|| a.cmp(b))
    } else {
        a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b))
    }
}

fn eq_volume(a: &str, b: &str) -> bool {
    a.trim_end_matches('\\').eq_ignore_ascii_case(b.trim_end_matches('\\'))
}

fn normalize_volume_key(volume: &str) -> String {
    volume.trim_end_matches('\\').to_ascii_lowercase()
}

fn format_gb(bytes: u64) -> String {
    format_gb_u128(u128::from(bytes))
}

fn format_gb_u128(bytes: u128) -> String {
    crate::gb_text(u64::try_from(bytes).unwrap_or(u64::MAX))
}

fn range_fits(range: (u64, u64), file_size: u64) -> bool {
    range.0.checked_add(range.1).is_some_and(|end| end <= file_size)
}
