//! Aufträge für einzeln ausgewählte Dateien planen: Aussortieren ([`plan_sort`]) und Import vom Teleskop
//! ([`plan_import`]). Wie beim übrigen Planen wird nur gelesen.

use super::{
    AllowedRoot, JobPlan, ParsedPath, PlannedFile, RootIndex, RootMatch, check_free_space, check_no_links,
    check_target_entries, eq_volume, probe_source_dir, probe_target_dir, relative_to_volume,
};
use crate::ArchiveError;
use crate::fs::{EntryKind, Fs, FsError, FsErrorKind};
use crate::journal::JobKind;
use crate::manifest::is_own_file;
use astro_index::model::FolderKind;
use astro_index::rules::classify_folder;
use std::collections::HashSet;
use std::path::PathBuf;

/// Einzelaufnahmen zwischen einem `lights`-Ordner und `aussortiert` daneben verschieben.
#[derive(Debug, Clone)]
pub struct SortRequest {
    pub project_id: Option<i64>,
    /// Für Liste und Verlauf, z. B. „Rosettennebel: 12 Aufnahmen aussortieren“.
    pub title: String,
    pub source_dir: PathBuf,
    /// Muss im selben Ordner liegen wie `source_dir`, darf noch fehlen.
    pub target_dir: PathBuf,
    /// Dateinamen in `source_dir`, ohne Unterordner.
    pub files: Vec<String>,
    pub roots: Vec<AllowedRoot>,
}

/// Erlaubte Aufnahmeordner in der Wurzel eines Geräts.
const ALLOWED_WORKS: [&str; 2] = ["MyWorks", "Astronomy"];

/// Einzelaufnahmen von einem Teleskop (Seestar, DWARF) in einen `lights`-Ordner der Bibliothek kopieren.
#[derive(Debug, Clone)]
pub struct ImportRequest {
    pub project_id: Option<i64>,
    /// Z. B. „Geist der Kassiopeia: 5 Aufnahmen vom Seestar“.
    pub title: String,
    /// Wurzel des Geräts und seine Kennung für diese Verbindung.
    pub device_root: PathBuf,
    pub device_volume: String,
    /// Aufnahmeordner in der Wurzel des Geräts: nur `MyWorks` oder `Astronomy`.
    pub works: String,
    /// Wie das Gerät in Meldungen heißt, z. B. `Seestar` oder `DWARF`.
    pub device_name: String,
    /// Z. B. `F:\MyWorks\IC 63_sub` oder `F:\Astronomy\DWARF_RAW_TELE_M 31_…`.
    pub source_dir: PathBuf,
    /// Dateinamen in `source_dir`, ohne Unterordner.
    pub files: Vec<String>,
    /// Z. B. `E:\Astrofotos\GeistDerKassiopeia_IC63\lights`, darf noch fehlen.
    pub target_dir: PathBuf,
    pub roots: Vec<AllowedRoot>,
}

/// Plant das Verschieben zwischen `lights` und `aussortiert`, in beide Richtungen. Probleme stehen im Plan, `Err` nur
/// bei unerwarteten Lesefehlern.
///
/// Geprüft wird:
/// - Genau einer der beiden Ordner ist ein `aussortiert`-Ordner, der andere ein `lights`-Ordner, und beide liegen
///   nebeneinander im selben Projekt- oder Archivordner. Weiter weg verschiebt ein solcher Auftrag nie etwas.
/// - Beide liegen echt innerhalb desselben erlaubten Ordners auf dem eingerichteten Laufwerk, ohne Verknüpfung im Pfad.
/// - Jede Datei existiert an der Quelle. Fehlende werden ausgelassen und genannt.
/// - Liegt am Ziel schon eine Datei mit demselben Namen, bleibt die Quelle liegen (Hinweis, kein Problem).
pub fn plan_sort(fs: &dyn Fs, request: &SortRequest) -> Result<JobPlan, ArchiveError> {
    let mut plan = empty_plan(JobKind::Sort, request.project_id, &request.title);
    let (Some(source), Some(target)) =
        (ParsedPath::parse_absolute(&request.source_dir), ParsedPath::parse_absolute(&request.target_dir))
    else {
        plan.problems.push("Ungültiger Pfad für Quelle oder Ziel.".into());
        return Ok(plan);
    };
    if !are_sort_partners(&source, &target) {
        plan.problems.push(format!(
            "Verschoben wird nur zwischen einem Ordner lights und aussortiert direkt nebeneinander, auch nicht in \
             Unterordnern davon: „{}“ nach „{}“ geht nicht.",
            source.display_string(),
            target.display_string(),
        ));
        return Ok(plan);
    }

    let mut roots = RootIndex::new(&request.roots);
    let (RootMatch::Inside(source_root), RootMatch::Inside(target_root)) = (roots.find(&source), roots.find(&target))
    else {
        plan.problems.push("Die Aufnahmen liegen außerhalb der eingerichteten Ordner.".into());
        return Ok(plan);
    };
    if source_root != target_root {
        plan.problems.push("Quelle und Ziel liegen in verschiedenen eingerichteten Ordnern.".into());
        return Ok(plan);
    }
    let Some(root_volume) = roots.verify(fs, source_root, &mut plan.problems)? else {
        return Ok(plan);
    };
    let Some(volume) = probe_source_dir(fs, &source, &root_volume, &mut plan.problems)? else {
        return Ok(plan);
    };
    let Some(target_info) = probe_target_dir(fs, &target, &root_volume, &mut plan.problems)? else {
        return Ok(plan);
    };
    check_no_links(fs, &source, &mut plan.problems)?;
    check_no_links(fs, &target, &mut plan.problems)?;
    let (Some(source_rel), Some(target_rel)) = (
        relative_to_volume(fs, &volume, &source, &mut plan.problems),
        relative_to_volume(fs, &target_info.volume, &target, &mut plan.problems),
    ) else {
        return Ok(plan);
    };
    plan.source_volume = volume;
    plan.source_dir = source_rel;
    plan.target_volume = Some(target_info.volume);
    plan.target_dir = Some(target_rel);

    pick_files(fs, &source, &request.files, "an der Quelle", &mut plan)?;
    let target_volume = plan.target_volume.clone().unwrap_or_default();
    if target_info.exists && !plan.files.is_empty() {
        let mut blocked = Vec::new();
        let (existing, _) = check_target_entries(fs, &target, &plan.files, &mut blocked)?;
        plan.existing = existing;
        // Ein Ordner mit dem Namen einer Aufnahme hält nur diese eine auf, das meldet der Auftrag selbst.
        plan.notes.extend(blocked);
        if existing > 0 {
            plan.notes.push(format!(
                "{} am Ziel schon unter demselben Namen. Dort bleibt alles, und die Aufnahme an der Quelle auch.",
                if existing == 1 { "1 Aufnahme liegt".into() } else { format!("{existing} Aufnahmen liegen") },
            ));
        }
        // Dass das Laufwerk inzwischen fehlt, darf nicht unter den Hinweisen stehen, sonst gälte der Plan als startbar.
        if fs.mount_of(&target_volume).is_none() {
            plan.problems.push(format!("Das Laufwerk für „{}“ ist nicht mehr erreichbar.", target.display_string()));
        }
    }
    Ok(plan)
}

/// Plant das Holen ausgewählter Einzelaufnahmen von einem Teleskop. Probleme stehen im Plan, `Err` nur bei
/// unerwarteten Lesefehlern.
///
/// Geprüft wird:
/// - `works` ist ausschließlich `MyWorks` oder `Astronomy`, die Quelle liegt echt darunter auf dem Gerät, und das
///   Laufwerk trägt noch die Kennung dieser Verbindung. Das Gerät ist kein Laufwerk mit einem eingerichteten Ordner.
/// - Das Ziel ist ein `lights`-Ordner echt innerhalb eines **Bibliotheksordners**, ohne Verknüpfung im Pfad.
/// - Jede Datei existiert auf dem Gerät. Fehlende werden ausgelassen und genannt.
/// - Der Platz reicht (wie beim Archivieren mit Reserve).
pub fn plan_import(fs: &dyn Fs, request: &ImportRequest) -> Result<JobPlan, ArchiveError> {
    let mut plan = empty_plan(JobKind::Import, request.project_id, &request.title);
    let device_name = request.device_name.trim();
    let device_name = if device_name.is_empty() { "Teleskop" } else { device_name };
    let (Some(device), Some(source), Some(target)) = (
        ParsedPath::parse_absolute(&request.device_root),
        ParsedPath::parse_absolute(&request.source_dir),
        ParsedPath::parse_absolute(&request.target_dir),
    ) else {
        plan.problems.push("Ungültiger Pfad für Quelle oder Ziel.".into());
        return Ok(plan);
    };
    if !ALLOWED_WORKS.contains(&request.works.as_str()) {
        plan.problems.push(format!(
            "Unerlaubter Aufnahmeordner „{}“: erlaubt sind nur MyWorks und Astronomy.",
            request.works,
        ));
        return Ok(plan);
    }
    if !source.is_strictly_inside(&device.join(&request.works)) {
        plan.problems.push(format!("Die Aufnahmen liegen nicht im Ordner {} des {device_name}.", request.works));
        return Ok(plan);
    }
    if request.roots.iter().any(|root| eq_volume(&root.volume, &request.device_volume)) {
        plan.problems.push(format!("Das gewählte Laufwerk enthält eingerichtete Ordner und ist kein {device_name}."));
        return Ok(plan);
    }
    let Some(volume) = probe_source_dir(fs, &source, &request.device_volume, &mut plan.problems)? else {
        return Ok(plan);
    };
    check_no_links(fs, &source, &mut plan.problems)?;

    let mut roots = RootIndex::new(&request.roots);
    let target_root = match roots.find(&target) {
        RootMatch::Inside(index) if !request.roots_is_archive(&roots, index) => index,
        RootMatch::Inside(_) => {
            plan.problems.push(format!("Vom {device_name} holt die App immer in die Bibliothek, nie ins Archiv."));
            return Ok(plan);
        }
        RootMatch::Equal | RootMatch::Outside => {
            plan.problems.push("Das Ziel liegt nicht in einem eingerichteten Bibliotheksordner.".into());
            return Ok(plan);
        }
    };
    let inside_project = roots.depth_below(target_root, &target) >= 2;
    if !inside_project || folder_kind(&target) != FolderKind::Lights {
        plan.problems.push("Einzelaufnahmen kommen nur in einen Ordner lights innerhalb eines Projektordners.".into());
        return Ok(plan);
    }
    let Some(root_volume) = roots.verify(fs, target_root, &mut plan.problems)? else {
        return Ok(plan);
    };
    let Some(target_info) = probe_target_dir(fs, &target, &root_volume, &mut plan.problems)? else {
        return Ok(plan);
    };
    check_no_links(fs, &target, &mut plan.problems)?;
    let (Some(source_rel), Some(target_rel)) = (
        relative_to_volume(fs, &volume, &source, &mut plan.problems),
        relative_to_volume(fs, &target_info.volume, &target, &mut plan.problems),
    ) else {
        return Ok(plan);
    };
    plan.source_volume = volume;
    plan.source_dir = source_rel;
    plan.target_volume = Some(target_info.volume);
    plan.target_dir = Some(target_rel);

    let place = format!("auf dem {device_name}");
    pick_files(fs, &source, &request.files, &place, &mut plan)?;
    plan.copy_bytes = plan.total_bytes;
    if target_info.exists && !plan.files.is_empty() {
        let (existing, copy_bytes) = check_target_entries(fs, &target, &plan.files, &mut plan.problems)?;
        plan.existing = existing;
        plan.copy_bytes = copy_bytes;
    }
    plan.free_bytes = check_free_space(fs, &target_info.existing_path, plan.copy_bytes, &mut plan.problems)?;
    Ok(plan)
}

impl ImportRequest {
    fn roots_is_archive(&self, roots: &RootIndex<'_>, index: usize) -> bool {
        roots.roots[index].root.archive
    }
}

impl RootIndex<'_> {
    /// Wie viele Ordnerebenen `path` unter dem erlaubten Ordner liegt.
    fn depth_below(&self, index: usize, path: &ParsedPath) -> usize {
        path.segments.len().saturating_sub(self.roots[index].parsed.segments.len())
    }
}

fn empty_plan(kind: JobKind, project_id: Option<i64>, title: &str) -> JobPlan {
    JobPlan {
        kind,
        project_id,
        title: title.to_string(),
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
        problems: Vec::new(),
        notes: Vec::new(),
    }
}

/// Art eines Ordners allein nach seinem eigenen Namen.
pub(super) fn folder_kind(path: &ParsedPath) -> FolderKind {
    path.segments.last().map_or(FolderKind::Root, |name| classify_folder(name))
}

/// `lights` und `aussortiert` nebeneinander, in einer der beiden Richtungen.
fn are_sort_partners(source: &ParsedPath, target: &ParsedPath) -> bool {
    let kinds = (folder_kind(source), folder_kind(target));
    // Unterhalb von `lights` oder `aussortiert` gibt es kein Nebeneinander: Sonst entstünde etwa `lights\\lights`.
    let same_parent = match (source.parent(), target.parent()) {
        (Some(a), Some(b)) => {
            a.is_same(&b) && !matches!(folder_kind(&a), FolderKind::Lights | FolderKind::Rejected)
        }
        _ => false,
    };
    same_parent && matches!(kinds, (FolderKind::Lights, FolderKind::Rejected) | (FolderKind::Rejected, FolderKind::Lights))
}

/// Nimmt die genannten Dateien mit ihrem Stempel in den Plan auf.
fn pick_files(
    fs: &dyn Fs,
    dir: &ParsedPath,
    names: &[String],
    place: &str,
    plan: &mut JobPlan,
) -> Result<(), ArchiveError> {
    let mut seen = HashSet::with_capacity(names.len());
    let mut missing = 0u32;
    for name in names {
        // Nur einfache Dateinamen: Über einen Pfad darin käme ein Auftrag an fremde Ordner, und mit Punkt oder Leerzeichen
        // am Ende meint Windows eine andere Datei. Die Listen der App ziehen von selbst mit um.
        let odd = name.contains(['\\', '/', ':', '\0']) || name.ends_with(['.', ' ']);
        if name.is_empty() || odd || is_own_file(name) {
            plan.problems.push(format!("„{name}“ ist kein gültiger Dateiname."));
            continue;
        }
        if !seen.insert(name.to_lowercase()) {
            continue;
        }
        match fs.probe(&dir.join(name).to_path_buf()) {
            Ok(Some(EntryKind::File(stamp))) => {
                plan.total_bytes = plan.total_bytes.saturating_add(stamp.size);
                plan.files.push(PlannedFile { rel_path: name.clone(), stamp, twin: None });
            }
            Ok(_) | Err(FsError { kind: FsErrorKind::NotFound, .. }) => missing += 1,
            Err(error) if error.kind == FsErrorKind::DeviceGone => {
                plan.problems.push(format!("Das Laufwerk für „{}“ ist nicht mehr erreichbar.", dir.display_string()));
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        }
    }
    plan.files.sort_by(|a, b| super::cmp_nocase(&a.rel_path, &b.rel_path));
    if missing > 0 && fs.mount_of(&plan.source_volume).is_none() {
        plan.problems.push(format!("Das Laufwerk für „{}“ ist nicht mehr erreichbar.", dir.display_string()));
        return Ok(());
    }
    if missing > 0 {
        plan.notes.push(match missing {
            1 => format!("1 Aufnahme gibt es {place} nicht mehr, sie wird ausgelassen."),
            n => format!("{n} Aufnahmen gibt es {place} nicht mehr, sie werden ausgelassen."),
        });
    }
    if plan.files.is_empty() && plan.problems.is_empty() {
        plan.problems.push(format!("Keine der gewählten Aufnahmen liegt noch {place}."));
    }
    Ok(())
}
