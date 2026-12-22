//! Regeln ohne Datei- und Datenbankzugriff: Rollen, Hauptbild, Nächte, Zuordnung von Archiven.

use crate::model::{FolderKind, ImageRole, ProjectKind};
use std::collections::BTreeMap;

const INTERMEDIATE_PREFIXES: &[&str] = &[
    "result",
    "r_",
    "pp_",
    "cropped_",
    "stack_",
    "kombi_",
    "veralux",
    "ergebnis",
    "sirilfinish",
    "nebel_stretch",
];

const DERIVED_CONTAINS: &[&str] =
    &["print", "wallpaper", "discord", "compressed", "horizontal", "overlay", " - kopie"];

const DERIVED_SUFFIXES: &[&str] = &["anno", "_test", "_table", "comp"];

const SOLAR_KEYWORDS: &[&str] = &[
    "moon",
    "mond",
    "sun",
    "sonne",
    "solar",
    "lunar",
    "eclipse",
    "finsternis",
    "merkur",
    "mercury",
    "venus",
    "mars",
    "jupiter",
    "saturn",
    "uranus",
    "neptun",
    "komet",
    "comet",
];

const FILLER_WORDS: &[&str] =
    &["nebula", "nebel", "galaxy", "galaxie", "cluster", "haufen", "mosaik", "mosaic"];

/// Rolle eines Bildes aus seinem Pfad (relativ zum Projektordner, mit `/`) und dem FILTER-Eintrag.
pub fn classify_image(rel_path: &str, filter: Option<&str>) -> ImageRole {
    let segments: Vec<&str> = rel_path.split(['/', '\\']).filter(|s| !s.is_empty() && *s != ".").collect();
    let Some((&file_name, parent_slices)) = segments.split_last() else {
        return ImageRole::Final;
    };

    let parents: Vec<String> = parent_slices.iter().map(|s| s.to_lowercase()).collect();
    let (raw_stem, _) = split_stem_ext(file_name);
    let stem = raw_stem.to_lowercase();

    if parents.iter().any(|p| p == "dbxtract_output") {
        return ImageRole::Channel;
    }

    if parents.iter().any(|p| p == "process") {
        if parents.last().is_some_and(|p| p == "process") && stem == "lights" {
            return ImageRole::MasterStack;
        }
        return ImageRole::Intermediate;
    }

    if stem.starts_with("starless") {
        return ImageRole::Starless;
    }
    if stem.starts_with("starmask") {
        return ImageRole::Starmask;
    }

    if stem.ends_with("_og") {
        return ImageRole::Stack;
    }

    if stem.starts_with("s2_synt")
        || stem.starts_with("dbxtract_")
        || stem.starts_with("comp_dbxtract")
        || stem.ends_with("_r")
        || stem.ends_with("_g")
        || stem.ends_with("_b")
    {
        return ImageRole::Channel;
    }

    if INTERMEDIATE_PREFIXES.iter().any(|prefix| stem.starts_with(prefix))
        || stem.ends_with("_align")
        || stem == "lp"
        || stem == "rgb"
        || ends_with_underscore_five_digits(&stem)
    {
        return ImageRole::Intermediate;
    }

    if stem.starts_with("annotated")
        || DERIVED_CONTAINS.iter().any(|part| stem.contains(part))
        || DERIVED_SUFFIXES.iter().any(|suffix| stem.ends_with(suffix))
    {
        return ImageRole::Derived;
    }

    if let Some(filter_value) = filter {
        let filter_lower = filter_value.trim().to_lowercase();
        if filter_lower.ends_with("starless") {
            return ImageRole::Starless;
        }
        if filter_lower.ends_with("starmask") {
            return ImageRole::Starmask;
        }
    }

    ImageRole::Final
}

/// Art eines Unterordners. Entscheidend ist der letzte Ordnername, `''` ist [`FolderKind::Root`].
/// Liegt ein unbekannter Ordner unter einem bekannten (`old/process`), gilt sein eigener Name zuerst,
/// sonst erbt er die Art des nächsten bekannten Elternordners.
pub fn classify_folder(rel_path: &str) -> FolderKind {
    let segments: Vec<&str> = rel_path.split(['/', '\\']).filter(|s| !s.is_empty() && *s != ".").collect();
    if segments.is_empty() {
        return FolderKind::Root;
    }

    for segment in segments.iter().rev() {
        if let Some(kind) = folder_kind_of_segment(segment) {
            return kind;
        }
    }
    FolderKind::Other
}

/// Mond, Sonne, Planeten, Finsternisse und Kometen anhand des Ordnernamens, sonst Deep-Sky.
/// `Other`, wenn der Ordner weder Bilder noch Einzelaufnahmen enthält.
pub fn project_kind(folder_name: &str, has_images: bool, has_lights: bool) -> ProjectKind {
    if !has_images && !has_lights {
        return ProjectKind::Other;
    }

    let lower = folder_name.to_lowercase();
    // M 63 (Sonnenblumengalaxie) enthält „sun“/„sonne“, ist aber Deep-Sky.
    let cleaned = lower.replace("sunflower", "").replace("sonnenblume", "");
    if SOLAR_KEYWORDS.iter().any(|word| cleaned.contains(word)) {
        ProjectKind::SolarSystem
    } else {
        ProjectKind::DeepSky
    }
}

#[derive(Debug, Clone)]
pub struct MainCandidate {
    pub id: i64,
    /// Relativ zum Projektordner, mit `/`.
    pub rel_path: String,
    pub role: ImageRole,
    pub modified_ms: i64,
    pub has_wcs: bool,
    pub filter: Option<String>,
}

struct ScoredCandidate {
    id: i64,
    score: f64,
    modified_ms: i64,
}

/// Wählt das Hauptbild. Ohne fertiges Bild dient der jüngste Stack als Platzhalter, sonst der Original-Stack.
/// Gibt es auch den nicht: `None`.
pub fn pick_main_image(project_name: &str, candidates: &[MainCandidate]) -> Option<i64> {
    let mut scored = Vec::with_capacity(candidates.len());

    for candidate in candidates {
        match candidate.role {
            ImageRole::Final | ImageRole::Derived | ImageRole::Sequence => {}
            ImageRole::Stack
            | ImageRole::MasterStack
            | ImageRole::Starless
            | ImageRole::Starmask
            | ImageRole::Channel
            | ImageRole::Intermediate => continue,
        }

        let segments: Vec<&str> =
            candidate.rel_path.split(['/', '\\']).filter(|s| !s.is_empty() && *s != ".").collect();
        let (file_name, parent_slices): (&str, &[&str]) = match segments.split_last() {
            Some((&name, parents)) => (name, parents),
            None => ("", &[]),
        };

        let (raw_stem, raw_ext) = split_stem_ext(file_name);
        let stem = raw_stem.to_lowercase();
        let ext = raw_ext.to_lowercase();

        let mut score = 0.0_f64;

        if stem == "final" || stem.starts_with("final_") {
            score += 1000.0;
        }
        if matches!(ext.as_str(), "fit" | "fits" | "fts") {
            score += 200.0;
        }
        if candidate.has_wcs {
            score += 30.0;
        }
        if candidate.filter.as_deref().is_some_and(|f| f.trim().eq_ignore_ascii_case("mixed")) {
            score += 20.0;
        }

        score += name_similarity(&stem, project_name) * 60.0;

        if !parent_slices.is_empty() {
            score -= 300.0;
            if parent_slices.iter().any(|p| p.eq_ignore_ascii_case("old") || p.eq_ignore_ascii_case("alt")) {
                score -= 50.0;
            }
        }

        if candidate.role == ImageRole::Derived || stem.contains("_old") || stem.contains("test") {
            score -= 250.0;
        }
        if candidate.role == ImageRole::Sequence {
            score -= 400.0;
        }

        scored.push(ScoredCandidate { id: candidate.id, score, modified_ms: candidate.modified_ms });
    }

    let best_score = scored.iter().map(|entry| entry.score).fold(f64::NEG_INFINITY, f64::max);
    if !best_score.is_finite() {
        return [ImageRole::Stack, ImageRole::MasterStack].into_iter().find_map(|role| {
            candidates
                .iter()
                .filter(|candidate| candidate.role == role)
                .max_by(|a, b| a.modified_ms.cmp(&b.modified_ms).then_with(|| b.id.cmp(&a.id)))
                .map(|candidate| candidate.id)
        });
    }

    scored
        .iter()
        .filter(|entry| best_score - entry.score <= 15.0 + 1e-9)
        .max_by(|a, b| a.modified_ms.cmp(&b.modified_ms).then_with(|| b.id.cmp(&a.id)))
        .map(|entry| entry.id)
}

/// Ähnlichkeit zweier Ordnernamen von 0 bis 1, unabhängig von Groß-/Kleinschreibung, Trennzeichen,
/// Datumsangaben und Füllwörtern wie `Nebula`, `Nebel`, `Galaxy`, `Cluster`.
pub fn name_similarity(a: &str, b: &str) -> f64 {
    let norm_a = normalize_name(a);
    let norm_b = normalize_name(b);
    let total = norm_a.len() + norm_b.len();
    if total == 0 {
        return 0.0;
    }
    (2 * lcs_len(&norm_a, &norm_b)) as f64 / total as f64
}

/// Aufnahmenacht zu einem UTC-Zeitpunkt (`2026-12-06T03:20:29.350717`, auch mit Leerzeichen oder ohne Sekunden):
/// Datum des Abends als `JJJJ-MM-TT`. Gerechnet wird von Mittag zu Mittag in mittlerer Ortszeit
/// (UTC + Längengrad / 15 h). Ohne Längengrad gilt 10° Ost. Reines Datum oder ungültiger Text: `None`.
pub fn night_of(date_obs: &str, longitude_deg: Option<f64>) -> Option<String> {
    const MS_PER_DAY: i64 = 86_400_000;
    let lon = longitude_deg.unwrap_or(10.0);
    if !lon.is_finite() || !(-180.0..=180.0).contains(&lon) {
        return None;
    }

    let trimmed = date_obs.trim();
    if trimmed.len() <= 10 || !trimmed.is_ascii() {
        return None;
    }
    let utc_ms = if trimmed.as_bytes().contains(&b't') || trimmed.as_bytes().contains(&b'z') {
        astro_night::parse_utc(&trimmed.to_ascii_uppercase())?
    } else {
        astro_night::parse_utc(trimmed)?
    };

    let utc_days = utc_ms.div_euclid(MS_PER_DAY);
    let utc_tod_ms = utc_ms.rem_euclid(MS_PER_DAY) as f64;
    // Mittlere Ortszeit (Längengrad / 15 h = Längengrad * 240 s), verschoben um -12 h für Mittag-zu-Mittag.
    let shifted_ms = utc_tod_ms + lon * 240_000.0 - 43_200_000.0;
    let day_shift = (shifted_ms / (MS_PER_DAY as f64)).floor() as i64;
    let (ny, nm, nd) = civil_from_days(utc_days + day_shift);
    if ny < 0 {
        return None;
    }
    Some(format!("{ny:04}-{nm:02}-{nd:02}"))
}

/// Vergleichsform einer Katalogbezeichnung: `NGC 2237`, `ngc2237` und `NGC 02237` werden gleich.
pub fn normalize_code(code: &str) -> String {
    enum Part {
        Letter(char),
        Number(String),
        Dash,
    }

    let chars: Vec<char> = code.chars().collect();
    let mut parts: Vec<Part> = Vec::new();
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        if ch.is_alphabetic() {
            for upper in ch.to_uppercase() {
                parts.push(Part::Letter(upper));
            }
            i += 1;
        } else if ch.is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let raw: String = chars[start..i].iter().collect();
            let trimmed = raw.trim_start_matches('0');
            let number = if trimmed.is_empty() { String::from("0") } else { trimmed.to_string() };
            parts.push(Part::Number(number));
        } else if ch == '-' {
            if !matches!(parts.last(), Some(Part::Dash)) {
                parts.push(Part::Dash);
            }
            i += 1;
        } else {
            i += 1;
        }
    }

    let mut out = String::new();
    for (idx, part) in parts.iter().enumerate() {
        match part {
            Part::Letter(ch) => out.push(*ch),
            Part::Number(num) => out.push_str(num),
            Part::Dash => {
                let between_numbers = idx > 0
                    && matches!(parts[idx - 1], Part::Number(_))
                    && matches!(parts.get(idx + 1), Some(Part::Number(_)));
                if between_numbers {
                    out.push('-');
                }
            }
        }
    }
    out
}

#[derive(Debug, Clone)]
pub struct MatchInfo {
    pub folder: String,
    pub object_code: Option<String>,
    pub center: Option<(f64, f64)>,
}

/// Ordnet einen Archivordner einem Projekt zu. Ergebnis: Index in `projects`.
pub fn match_archive(archive: &MatchInfo, projects: &[MatchInfo]) -> Option<usize> {
    let archive_name = folder_basename(&archive.folder);
    let archive_code = archive.object_code.as_deref().map(normalize_code).filter(|s| !s.is_empty());

    let mut best: Option<(usize, f64)> = None;

    for (idx, project) in projects.iter().enumerate() {
        let distance = archive.center.zip(project.center).map(|(a, b)| astro_sky::separation_deg(a, b));
        if distance.is_some_and(|d| d > 5.0) {
            continue;
        }

        let near = distance.is_some_and(|d| d <= 1.5);
        let project_code = project.object_code.as_deref().map(normalize_code).filter(|s| !s.is_empty());
        let same = archive_code.is_some() && archive_code == project_code;

        let sim = name_similarity(archive_name, folder_basename(&project.folder));
        if !(sim >= 0.85 || same || (near && sim >= 0.4)) {
            continue;
        }

        let score = sim + if same { 0.6 } else { 0.0 } + if near { 0.3 } else { 0.0 };
        match best {
            Some((_, best_score)) if score <= best_score + 1e-12 => {}
            _ => best = Some((idx, score)),
        }
    }

    best.map(|(idx, _)| idx)
}

/// Erkennt lange Bildserien: mindestens 30 Dateien mit gleichem Textanfang und fortlaufender Nummer
/// (`Sonne_01016.fit`). Liefert je Serie die Indizes ihrer Dateien.
pub fn find_sequences(file_names: &[String]) -> Vec<Vec<usize>> {
    let mut groups: BTreeMap<(String, String), Vec<(String, usize)>> = BTreeMap::new();

    for (idx, file_name) in file_names.iter().enumerate() {
        let Some((stem, ext)) = file_name.rsplit_once('.') else {
            continue;
        };
        if stem.is_empty() || ext.is_empty() || ext.contains(['/', '\\']) {
            continue;
        }

        let bytes = stem.as_bytes();
        let mut digit_start = bytes.len();
        while digit_start > 0 && bytes[digit_start - 1].is_ascii_digit() {
            digit_start -= 1;
        }
        let digit_count = bytes.len() - digit_start;
        if digit_start == 0 || digit_count < 3 {
            continue;
        }

        let prefix = stem[..digit_start].to_lowercase();
        let ext_lower = ext.to_lowercase();
        // Führende Nullen entfernen, damit beliebig lange Zahlen ohne Überlauf numerisch sortierbar sind.
        let num_key = stem[digit_start..].trim_start_matches('0').to_string();

        groups.entry((prefix, ext_lower)).or_default().push((num_key, idx));
    }

    let mut sequences = Vec::new();
    for mut entries in groups.into_values() {
        if entries.len() < 30 {
            continue;
        }
        entries.sort_by(|a, b| {
            a.0.len().cmp(&b.0.len()).then_with(|| a.0.cmp(&b.0)).then_with(|| a.1.cmp(&b.1))
        });
        sequences.push(entries.into_iter().map(|(_, idx)| idx).collect());
    }
    sequences
}

fn split_stem_ext(file_name: &str) -> (&str, &str) {
    match file_name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, ext),
        _ => (file_name, ""),
    }
}

fn ends_with_underscore_five_digits(stem: &str) -> bool {
    let bytes = stem.as_bytes();
    bytes.len() >= 6
        && bytes[bytes.len() - 6] == b'_'
        && bytes[bytes.len() - 5..].iter().all(u8::is_ascii_digit)
}

fn folder_kind_of_segment(segment: &str) -> Option<FolderKind> {
    match segment.to_lowercase().as_str() {
        "lights" | "light" => Some(FolderKind::Lights),
        "aussortiert" => Some(FolderKind::Rejected),
        "process" => Some(FolderKind::Process),
        "old" | "alt" => Some(FolderKind::Old),
        "dbxtract_output" | "cache" | "logs" => Some(FolderKind::Output),
        "darks" | "flats" | "biases" | "dark" | "flat" | "bias" => Some(FolderKind::Calibration),
        _ => None,
    }
}

fn folder_basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or(path)
}

fn normalize_name(name: &str) -> Vec<char> {
    let lower = name.to_lowercase();
    let without_dates = strip_dates(&lower);

    let mut without_fillers = without_dates.clone();
    for word in FILLER_WORDS {
        without_fillers = without_fillers.replace(word, "");
    }

    let cleaned: Vec<char> = without_fillers.chars().filter(|c| c.is_alphanumeric()).collect();
    if cleaned.is_empty() { without_dates.chars().filter(|c| c.is_alphanumeric()).collect() } else { cleaned }
}

fn strip_dates(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        if is_date_at(&chars, i) {
            out.push(' ');
            i += 10;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

fn is_date_at(chars: &[char], i: usize) -> bool {
    if i + 10 > chars.len() {
        return false;
    }
    if i > 0 && chars[i - 1].is_ascii_digit() {
        return false;
    }
    if i + 10 < chars.len() && chars[i + 10].is_ascii_digit() {
        return false;
    }
    let sep = chars[i + 4];
    if (sep != '_' && sep != '-') || chars[i + 7] != sep {
        return false;
    }
    let digit_offsets = [0, 1, 2, 3, 5, 6, 8, 9];
    if !digit_offsets.iter().all(|&offset| chars[i + offset].is_ascii_digit()) {
        return false;
    }
    let month = (chars[i + 5] as u32 - '0' as u32) * 10 + (chars[i + 6] as u32 - '0' as u32);
    let day = (chars[i + 8] as u32 - '0' as u32) * 10 + (chars[i + 9] as u32 - '0' as u32);
    (1..=12).contains(&month) && (1..=31).contains(&day)
}

fn lcs_len(a: &[char], b: &[char]) -> usize {
    if a.is_empty() || b.is_empty() {
        return 0;
    }
    let (long, short) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    let mut prev = vec![0usize; short.len() + 1];
    let mut curr = vec![0usize; short.len() + 1];

    for &ca in long {
        curr[0] = 0;
        for (j, &cb) in short.iter().enumerate() {
            curr[j + 1] = if ca == cb { prev[j] + 1 } else { prev[j + 1].max(curr[j]) };
        }
        std::mem::swap(&mut prev, &mut curr);
    }

    prev[short.len()]
}

/// Datum `(Jahr, Monat, Tag)` aus Tagen seit 1970-01-01 nach Howard Hinnant (proleptisch-gregorianisch).
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + i64::from(m <= 2);
    (year as i32, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(
        id: i64,
        rel_path: &str,
        role: ImageRole,
        modified_ms: i64,
        has_wcs: bool,
        filter: Option<&str>,
    ) -> MainCandidate {
        MainCandidate {
            id,
            rel_path: rel_path.to_string(),
            role,
            modified_ms,
            has_wcs,
            filter: filter.map(str::to_string),
        }
    }

    fn info(folder: &str, object_code: Option<&str>, center: Option<(f64, f64)>) -> MatchInfo {
        MatchInfo { folder: folder.to_string(), object_code: object_code.map(str::to_string), center }
    }

    #[test]
    fn classify_image_covers_all_table_cases() {
        let cases: &[(&str, Option<&str>, ImageRole)] = &[
            ("Andromeda_2026_10_08.fit", Some("mixed"), ImageRole::Final),
            ("ElefantenRüsselNebel.fit", Some("mixed"), ImageRole::Final),
            ("C31.fit", Some("mixed"), ImageRole::Final),
            ("57Z Zielbild.fit", None, ImageRole::Final),
            ("final_Herznebel.fit", None, ImageRole::Final),
            ("old/WizardNebula.fit", Some("mixed"), ImageRole::Final),
            (
                "M_31_1129x10sec_2026-08-02_drizzle-2-0x_2026-10-08_1327_og.fit",
                Some("IRCUT"),
                ImageRole::Stack,
            ),
            ("process/lights.fit", Some("IRCUT"), ImageRole::MasterStack),
            ("old/process/lights.fit", Some("LP"), ImageRole::MasterStack),
            ("process/r_pp_light_00120.fit", None, ImageRole::Intermediate),
            (
                "starless_starless_M_100_426x20sec_2026-04-21_drizzle-1-0x_2026-04-25_2357_og.fit",
                None,
                ImageRole::Starless,
            ),
            (
                "starmask_starless_M_100_426x20sec_2026-04-21_drizzle-1-0x_2026-04-25_2357_og.fit",
                None,
                ImageRole::Starmask,
            ),
            (
                "starless_NGC_281_362x20sec_2026-10-29_drizzle-2-0x_2026-11-07_1841_og_result_HSO_Classic.fit",
                None,
                ImageRole::Starless,
            ),
            ("S2_synt.fit", None, ImageRole::Channel),
            ("dbxtract_output/dbxtract_HA.fit", None, ImageRole::Channel),
            ("LP_R.fit", Some("mixed_R"), ImageRole::Channel),
            ("LP_align.fit", Some("mixed"), ImageRole::Intermediate),
            ("LP.fit", Some("mixed"), ImageRole::Intermediate),
            ("RGB.fit", Some("mixed"), ImageRole::Intermediate),
            ("cropped_r_cave_00001.fit", Some("LP"), ImageRole::Intermediate),
            ("cave_00002.fit", Some("LP"), ImageRole::Intermediate),
            ("Stack_1.fit", Some("LP"), ImageRole::Intermediate),
            ("VeraLux_StarComposer_result.fit", Some("IRCUT_Starless"), ImageRole::Intermediate),
            ("Ergebnis von Pixel Math.fit", Some("mixed"), ImageRole::Intermediate),
            ("Annotated_Andromeda_2026_10_08.jpg", None, ImageRole::Derived),
            ("PelicanNebulaAnno.png", None, ImageRole::Derived),
            ("Plejaden_2026_12_08_Compressed.jpg", None, ImageRole::Derived),
            ("M13_Print.jpg", None, ImageRole::Derived),
            ("FlameNebulaWallpaper.png", None, ImageRole::Derived),
            ("NorthAmericaNebula_2026_09_30 - Kopie.jpg", None, ImageRole::Derived),
        ];

        for &(path, filter, expected) in cases {
            assert_eq!(classify_image(path, filter), expected, "Pfad={path:?}, Filter={filter:?}");
        }
    }

    #[test]
    fn classify_image_handles_filter_fallback_and_digit_boundaries() {
        assert_eq!(classify_image("M31_clean.fit", Some("IRCUT_Starless")), ImageRole::Starless);
        assert_eq!(classify_image("M31_stars.fit", Some("LP_Starmask")), ImageRole::Starmask);
        assert_eq!(classify_image("M31_0001.fit", None), ImageRole::Final);
        assert_eq!(classify_image("M31_000001.fit", None), ImageRole::Final);
        assert_eq!(classify_image("M31_00001.fit", None), ImageRole::Intermediate);
        assert_eq!(classify_image("comp_dbxtract_OIII.fit", None), ImageRole::Channel);
        assert_eq!(classify_image("M31_comp.jpg", None), ImageRole::Derived);
        assert_eq!(classify_image("M31_test.jpg", None), ImageRole::Derived);
        assert_eq!(classify_image("M31_table.png", None), ImageRole::Derived);
        assert_eq!(classify_image("M31_Discord.jpg", None), ImageRole::Derived);
        assert_eq!(classify_image("M31_Horizontal.png", None), ImageRole::Derived);
        assert_eq!(classify_image("M31_Overlay.png", None), ImageRole::Derived);
        assert_eq!(classify_image("SirilFinish_M31.fit", None), ImageRole::Intermediate);
        assert_eq!(classify_image("Nebel_Stretch_1.fit", None), ImageRole::Intermediate);
        assert_eq!(classify_image("Kombi_M31.fit", None), ImageRole::Intermediate);
        assert_eq!(classify_image("PROCESS/LIGHTS.FIT", None), ImageRole::MasterStack);
    }

    #[test]
    fn classify_folder_inherits_from_nearest_known_parent() {
        assert_eq!(classify_folder(""), FolderKind::Root);
        assert_eq!(classify_folder("2026-12-06/lights"), FolderKind::Lights);
        assert_eq!(classify_folder("old/process"), FolderKind::Process);
        assert_eq!(classify_folder("old/dbxtract_output"), FolderKind::Output);
        assert_eq!(classify_folder("old/sonst"), FolderKind::Old);
        assert_eq!(classify_folder("NewEdit"), FolderKind::Other);
        assert_eq!(classify_folder("process/cache"), FolderKind::Output);
        assert_eq!(classify_folder("ALT/Unterordner"), FolderKind::Old);
        assert_eq!(classify_folder("Darks/2026-10"), FolderKind::Calibration);
        assert_eq!(classify_folder("lights/2026-10-08"), FolderKind::Lights);
        assert_eq!(classify_folder("aussortiert"), FolderKind::Rejected);
        assert_eq!(classify_folder("AUSSORTIERT"), FolderKind::Rejected);
        assert_eq!(classify_folder("lights/aussortiert"), FolderKind::Rejected);
        assert_eq!(classify_folder("2026-12-06/lights/Aussortiert"), FolderKind::Rejected);
        assert_eq!(classify_folder("aussortiert/2026-12-06"), FolderKind::Rejected);
    }

    #[test]
    fn project_kind_distinguishes_solar_system_deepsky_and_other() {
        assert_eq!(project_kind("Moon", true, false), ProjectKind::SolarSystem);
        assert_eq!(project_kind("Vollmond", true, false), ProjectKind::SolarSystem);
        assert_eq!(project_kind("Sonne_2026", true, true), ProjectKind::SolarSystem);
        assert_eq!(project_kind("Jupiter", true, false), ProjectKind::SolarSystem);
        assert_eq!(project_kind("Komet_C2025", true, true), ProjectKind::SolarSystem);
        assert_eq!(project_kind("SolarEclipseVideo", true, false), ProjectKind::SolarSystem);
        assert_eq!(project_kind("solareclipsevideo", true, false), ProjectKind::SolarSystem);

        assert_eq!(project_kind("Regulus", true, true), ProjectKind::DeepSky);
        assert_eq!(project_kind("Pollux", true, true), ProjectKind::DeepSky);
        assert_eq!(project_kind("Sunflower", true, true), ProjectKind::DeepSky);
        assert_eq!(project_kind("SunflowerGalaxy", true, true), ProjectKind::DeepSky);
        assert_eq!(project_kind("SonnenblumenGalaxie", true, true), ProjectKind::DeepSky);
        assert_eq!(project_kind("Sonnenblumen_M63", true, true), ProjectKind::DeepSky);

        assert_eq!(project_kind("Andromeda", false, false), ProjectKind::Other);
        assert_eq!(project_kind("Overlays", false, false), ProjectKind::Other);
        assert_eq!(project_kind("Andromeda", false, true), ProjectKind::DeepSky);
    }

    #[test]
    fn pick_main_image_meets_all_required_scenarios() {
        // Heartnebula: jüngeres FITS gewinnt gegen älteres FITS und noch jüngeres JPG.
        let heart = vec![
            candidate(1, "HeartNebula_2026_10_31.fit", ImageRole::Final, 100, true, Some("mixed")),
            candidate(2, "HeartNebula_2026_11_06.fit", ImageRole::Final, 200, true, Some("mixed")),
            candidate(3, "HeartNebula.jpg", ImageRole::Final, 300, false, None),
        ];
        assert_eq!(pick_main_image("Heartnebula", &heart), Some(2));

        // Reihenfolge darf das Ergebnis nicht ändern.
        let heart_rev: Vec<MainCandidate> = heart.iter().rev().cloned().collect();
        assert_eq!(pick_main_image("Heartnebula", &heart_rev), Some(2));

        // EagleNebula: Namensähnlichkeit schlägt PillarsOfCreation.
        let eagle = vec![
            candidate(10, "PillarsOfCreation.fit", ImageRole::Final, 500, true, Some("mixed")),
            candidate(11, "EagleNebula.fit", ImageRole::Final, 100, true, Some("mixed")),
        ];
        assert_eq!(pick_main_image("EagleNebula", &eagle), Some(11));

        // NorthamericanNebula nur mit JPGs.
        let na = vec![
            candidate(20, "NordAmeikaNebula.jpg", ImageRole::Final, 200, false, None),
            candidate(21, "NorthAmericaNebula_2026_09_30 - Kopie.jpg", ImageRole::Derived, 300, false, None),
            candidate(22, "NorthAmericaNebula_2026_09_30.jpg", ImageRole::Final, 100, false, None),
        ];
        assert_eq!(pick_main_image("NorthamericanNebula", &na), Some(22));

        // FlamingStarNebula nur mit Dateien in old/.
        let flaming = vec![
            candidate(30, "old/FlamingStarNebula.fit", ImageRole::Final, 100, true, Some("mixed")),
            candidate(31, "old/result.fit", ImageRole::Intermediate, 200, true, None),
        ];
        assert_eq!(pick_main_image("FlamingStarNebula", &flaming), Some(30));

        // Ohne fertiges Bild: jüngster Stack, sonst der Original-Stack, aber nie eine Sternmaske.
        let mut unfinished = vec![
            candidate(40, "M_31_2026-10-08_og.fit", ImageRole::Stack, 100, true, Some("IRCUT")),
            candidate(41, "process/lights.fit", ImageRole::MasterStack, 300, true, Some("IRCUT")),
            candidate(42, "starmask_M_31.fit", ImageRole::Starmask, 400, true, None),
        ];
        assert_eq!(pick_main_image("Andromeda", &unfinished), Some(40));
        unfinished.remove(0);
        assert_eq!(pick_main_image("Andromeda", &unfinished), Some(41));
        unfinished.remove(0);
        assert_eq!(pick_main_image("Andromeda", &unfinished), None);

        // final_x.jpg schlägt jedes FITS ohne final_.
        let with_final = vec![
            candidate(50, "Andromeda.fit", ImageRole::Final, 999, true, Some("mixed")),
            candidate(51, "final_x.jpg", ImageRole::Final, 1, false, None),
        ];
        assert_eq!(pick_main_image("Andromeda", &with_final), Some(51));

        // Gleichstand innerhalb von 15 Punkten und gleichem Zeitstempel: kleinere ID gewinnt.
        let tie = vec![
            candidate(9, "M31.fit", ImageRole::Final, 500, false, None),
            candidate(4, "M31.fit", ImageRole::Final, 500, false, None),
        ];
        assert_eq!(pick_main_image("M31", &tie), Some(4));
    }

    #[test]
    fn name_similarity_handles_dates_fillers_and_umlauts() {
        assert!(name_similarity("LeoTriplet", "LeoTriplet_M65") >= 0.8);
        assert!(name_similarity("Beehive_Cluster", "BeehiveCluster_M44") >= 0.8);
        assert!((name_similarity("NorthAmericanNebula", "NorthamericanNebula") - 1.0).abs() < 1e-12);
        assert!(
            name_similarity("FlamingStarnebula", "FlamingStarNebula")
                > name_similarity("FlamingStarnebula", "FlamingStarNebula_C31")
        );
        assert!(name_similarity("M31", "Andromeda") < 0.5);
        assert!((name_similarity("ElefantenRüsselNebel", "elefantenrüssel_2026_10_08") - 1.0).abs() < 1e-12);
        assert!((name_similarity("Nebula", "nebula") - 1.0).abs() < 1e-12);
        assert!(name_similarity("", "").abs() < 1e-12);
    }

    #[test]
    fn normalize_code_preserves_inter_digit_dashes() {
        assert_eq!(normalize_code("Sh2-155"), "SH2-155");
        assert_eq!(normalize_code("SH 2-155"), "SH2-155");
        assert_eq!(normalize_code("SH 21-55"), "SH21-55");
        assert_ne!(normalize_code("Sh2-155"), normalize_code("SH21-55"));
        assert_eq!(normalize_code("NGC 02237"), "NGC2237");
        assert_eq!(normalize_code("C009"), "C9");
        assert_eq!(normalize_code("M 31"), "M31");
        assert_eq!(normalize_code("M-31"), "M31");
        assert_eq!(normalize_code("Sh02-0155"), "SH2-155");
        assert_eq!(normalize_code("IC 000"), "IC0");
    }

    #[test]
    fn match_archive_covers_required_cases_and_distance_guard() {
        let projects = vec![
            info("Andromeda", Some("M 31"), Some((10.68, 41.27))),
            info("FlamingStarNebula", Some("IC 405"), Some((79.13, 34.34))),
            info("FlamingStarNebula_C31", Some("C 31"), Some((79.13, 34.34))),
            info("LeoTriplet_M65", Some("M 65"), Some((169.73, 13.09))),
            info("Moon", None, None),
        ];

        assert_eq!(match_archive(&info(r"D:\Astrofotos\M31", Some("M 31"), None), &projects), Some(0));
        assert_eq!(match_archive(&info("FlamingStarnebula", Some("IC 405"), None), &projects), Some(1));
        assert_eq!(match_archive(&info("LeoTriplet", Some("M 65"), None), &projects), Some(3));
        assert_eq!(match_archive(&info("Moon", None, None), &projects), Some(4));
        assert_eq!(match_archive(&info("UnbekanntesObjekt", None, None), &projects), None);

        // Abstand > 5° schließt das Projekt aus, auch bei identischem Namen und Code.
        assert_eq!(match_archive(&info("Andromeda", Some("M 31"), Some((20.0, 41.27))), &projects), None);

        // Abstand <= 1,5° mit Ähnlichkeit >= 0,4 reicht zur Zuordnung.
        let near_projects = vec![info("OrionCore", None, Some((83.82, -5.39)))];
        assert_eq!(match_archive(&info("Orion", None, Some((84.0, -5.5))), &near_projects), Some(0));

        // Bei Gleichstand gewinnt der kleinere Index.
        let tied = vec![info("Moon", None, None), info("Moon", None, None)];
        assert_eq!(match_archive(&info("Moon", None, None), &tied), Some(0));
    }

    #[test]
    fn night_of_handles_boundaries_leap_years_and_invalid_inputs() {
        assert_eq!(night_of("2026-12-06T03:20:29.350717", Some(10.0)).as_deref(), Some("2026-12-05"));
        assert_eq!(night_of("2026-12-05T20:00:00", None).as_deref(), Some("2026-12-05"));
        assert_eq!(night_of("2027-01-01T02:00:00", None).as_deref(), Some("2026-12-31"));
        assert_eq!(night_of("2026-06-10T11:00:00", Some(10.0)).as_deref(), Some("2026-06-09"));
        assert_eq!(night_of("2026-06-10T11:30:00", Some(10.0)).as_deref(), Some("2026-06-10"));
        assert_eq!(night_of("2028-03-01T01:00:00", None).as_deref(), Some("2028-02-29"));
        assert_eq!(night_of("2026-12-06T03:20:29.5Z", Some(10.0)).as_deref(), Some("2026-12-05"));

        assert_eq!(night_of("2026-12-06", Some(10.0)), None);
        assert_eq!(night_of("2026-02-29T01:00:00", None), None);
        assert_eq!(night_of("2026-12-06T25:00:00", None), None);
        assert_eq!(night_of("2026-12-06T03:20:29.", None), None);
        assert_eq!(night_of("ungueltig", None), None);
        assert_eq!(night_of("2026-12-06T03:20:29", Some(f64::NAN)), None);
    }

    #[test]
    fn find_sequences_groups_sorts_and_filters_short_runs() {
        let mut names = Vec::new();
        // 30 Dateien mit Lücke (Nr. 15 fehlt), rückwärts eingefügt und gemischte Groß-/Kleinschreibung.
        for n in (1..=31).rev() {
            if n == 15 {
                continue;
            }
            let prefix = if n % 2 == 0 { "Sonne_" } else { "sonne_" };
            names.push(format!("{prefix}{n:05}.fit"));
        }
        // Zu kurze Gruppe (29 Dateien) mit anderer Endung.
        for n in 1..=29 {
            names.push(format!("Sonne_{n:05}.jpg"));
        }
        // Nur zwei Ziffern: zählt nicht.
        for n in 1..=35 {
            names.push(format!("Kurz_{n:02}.fit"));
        }

        let seqs = find_sequences(&names);
        assert_eq!(seqs.len(), 1);
        assert_eq!(seqs[0].len(), 30);
        // Die kleinste Nummer (00001) stand an Index 29, die größte (00031) an Index 0.
        assert_eq!(seqs[0][0], 29);
        assert_eq!(seqs[0][29], 0);
    }
}
