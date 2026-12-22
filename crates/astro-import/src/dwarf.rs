//! Einzelaufnahmen auf einem DWARF-Teleskop (DWARF II microSD, DWARF 3, DWARF mini, Draco) auflisten. Nur lesend.

use crate::ImportError;
use crate::device::{DWARF_WORKS, DeviceContent, DeviceFolder, DeviceLight, FITS_BLOCK_BYTES};
use crate::names::{LightName, is_valid_local_time, strip_prefix_ascii_ci, strip_suffix_ascii_ci};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Obergrenze für `shotsInfo.json`, damit eine beschädigte Datei nicht den Speicher füllt.
const MAX_SHOTS_INFO_BYTES: u64 = 1 << 20;
const DEFAULT_FILTER: &str = "Astro";

/// Erkennt einen typischen DWARF-/Draco-Ordner direkt unter `Astronomy`.
pub(crate) fn is_dwarf_marker_dir(name: &str) -> bool {
    strip_prefix_ascii_ci(name, "dwarf_raw").is_some()
        || strip_prefix_ascii_ci(name, "dwarf_dark").is_some()
        || strip_prefix_ascii_ci(name, "draco_raw").is_some()
        || strip_prefix_ascii_ci(name, "draco_dark").is_some()
        || name.eq_ignore_ascii_case("cali_frame")
}

/// Prüft, ob unter `<root>\Astronomy` mindestens ein DWARF-/Draco-Ordner liegt. Verknüpfungen werden übergangen.
pub(crate) fn has_dwarf_astronomy(root: &Path) -> bool {
    let astro = root.join(DWARF_WORKS);
    let Ok(meta) = std::fs::symlink_metadata(&astro) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(&astro) else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry.file_type().is_ok_and(|ft| !ft.is_symlink() && ft.is_dir())
            && entry.file_name().to_str().is_some_and(is_dwarf_marker_dir)
    })
}

/// Liest alle DWARF-/Draco-Sitzungen unter `<root>\Astronomy`. Verknüpfungen, `WIDE`-Sitzungen sowie
/// Kalibrierungs- und Restack-Ordner werden ausgelassen.
pub(crate) fn read_dwarf(root: &Path, cancel: &AtomicBool) -> Result<DeviceContent, ImportError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(ImportError::Cancelled);
    }

    let astro_dir = root.join(DWARF_WORKS);
    let astro_entries = std::fs::read_dir(&astro_dir)
        .map_err(|source| ImportError::Device { path: astro_dir.clone(), source })?;

    let mut container_dirs: Vec<PathBuf> = Vec::new();
    let mut session_dirs: Vec<(String, PathBuf)> = Vec::new();
    let mut issues: Vec<String> = Vec::new();

    for entry_res in astro_entries {
        let entry = match entry_res {
            Ok(entry) => entry,
            Err(err) => {
                issues.push(format!("Eintrag in {} nicht lesbar: {err}", astro_dir.display()));
                continue;
            }
        };
        let file_type = match entry.file_type() {
            Ok(ft) => ft,
            Err(err) => {
                issues.push(format!("Eintrag {} nicht lesbar: {err}", entry.path().display()));
                continue;
            }
        };
        if file_type.is_symlink() || !file_type.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if is_raw_container_dir(&name) {
            container_dirs.push(entry.path());
        } else if is_raw_session_dir(&name) {
            session_dirs.push((name, entry.path()));
        }
    }

    container_dirs.sort_by(|a, b| {
        a.to_string_lossy()
            .to_lowercase()
            .cmp(&b.to_string_lossy().to_lowercase())
            .then_with(|| a.cmp(b))
    });

    for container in container_dirs {
        if cancel.load(Ordering::Relaxed) {
            return Err(ImportError::Cancelled);
        }
        let entries = match std::fs::read_dir(&container) {
            Ok(entries) => entries,
            Err(err) => {
                issues.push(format!("Ordner {} nicht lesbar: {err}", container.display()));
                continue;
            }
        };
        for entry_res in entries {
            let entry = match entry_res {
                Ok(entry) => entry,
                Err(err) => {
                    issues.push(format!("Eintrag in {} nicht lesbar: {err}", container.display()));
                    continue;
                }
            };
            let file_type = match entry.file_type() {
                Ok(ft) => ft,
                Err(err) => {
                    issues.push(format!("Eintrag {} nicht lesbar: {err}", entry.path().display()));
                    continue;
                }
            };
            if file_type.is_symlink() || !file_type.is_dir() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if is_raw_session_dir(&name) {
                session_dirs.push((name, entry.path()));
            }
        }
    }

    session_dirs.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()).then_with(|| a.1.cmp(&b.1)));

    let mut found: Vec<(SessionInfo, String, DeviceFolder)> = Vec::new();
    let mut failed = 0u32;

    for (dir_name, dir_path) in session_dirs {
        if cancel.load(Ordering::Relaxed) {
            return Err(ImportError::Cancelled);
        }
        let session = match parse_session_dir(&dir_name) {
            SessionDir::Wide => continue,
            SessionDir::Unreadable(msg) => {
                issues.push(msg);
                continue;
            }
            SessionDir::Session(info) => info,
        };

        let dir_entries = match std::fs::read_dir(&dir_path) {
            Ok(entries) => entries,
            Err(err) => {
                issues.push(format!("Ordner {} nicht lesbar: {err}", dir_path.display()));
                continue;
            }
        };

        let mut lights: Vec<DeviceLight> = Vec::new();
        let mut timestamp_lights: Vec<(String, u64, String)> = Vec::new();
        let mut shots_info_path: Option<PathBuf> = None;
        let mut stacked_preview: Option<PathBuf> = None;
        let mut thumb_preview: Option<PathBuf> = None;
        let mut saw_numbered = false;
        let mut unknown = 0u32;

        for entry_res in dir_entries {
            let entry = match entry_res {
                Ok(entry) => entry,
                Err(err) => {
                    issues.push(format!("Eintrag in {} nicht lesbar: {err}", dir_path.display()));
                    continue;
                }
            };
            let file_type = match entry.file_type() {
                Ok(ft) => ft,
                Err(err) => {
                    issues.push(format!("Eintrag {} nicht lesbar: {err}", entry.path().display()));
                    continue;
                }
            };
            if file_type.is_symlink() || !file_type.is_file() {
                continue;
            }
            let Some(file_name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };

            if file_name.eq_ignore_ascii_case("shotsinfo.json") {
                shots_info_path = Some(entry.path());
                continue;
            }
            if file_name.eq_ignore_ascii_case("stacked.jpg") {
                stacked_preview = Some(entry.path());
                continue;
            }
            if file_name.eq_ignore_ascii_case("stacked_thumbnail.jpg") {
                thumb_preview = Some(entry.path());
                continue;
            }

            match classify_light_file(&file_name, &session) {
                LightFile::Full(name) => {
                    if let Some(size_bytes) = checked_fits_size(&entry, &mut issues) {
                        lights.push(DeviceLight { file_name, size_bytes, name });
                    }
                }
                LightFile::Timestamp(local_time) => {
                    if let Some(size_bytes) = checked_fits_size(&entry, &mut issues) {
                        timestamp_lights.push((file_name, size_bytes, local_time));
                    }
                }
                LightFile::Numbered => {
                    saw_numbered = true;
                }
                LightFile::Failed => failed += 1,
                LightFile::Unknown => unknown += 1,
                LightFile::Ignore => {}
            }
        }

        if !timestamp_lights.is_empty() {
            let filter = shots_info_path
                .as_deref()
                .and_then(read_shots_info_filter)
                .unwrap_or_else(|| DEFAULT_FILTER.to_owned());
            for (file_name, size_bytes, local_time) in timestamp_lights {
                lights.push(DeviceLight {
                    file_name,
                    size_bytes,
                    name: LightName {
                        object: session.object.clone(),
                        mosaic: session.mosaic,
                        exposure_s: session.exposure_s,
                        filter: filter.clone(),
                        local_time,
                    },
                });
            }
        }

        if saw_numbered {
            issues.push(format!(
                "{dir_name}: Die Aufnahmen heißen nur 0000, 0001 … und lassen sich nicht eindeutig benennen. Bitte \
                 von Hand kopieren."
            ));
        }

        if unknown > 0 {
            let (files, stay) = if unknown == 1 {
                (String::from("1 FITS-Datei hat"), "bleibt")
            } else {
                (format!("{unknown} FITS-Dateien haben"), "bleiben")
            };
            issues.push(format!("{dir_name}: {files} einen unbekannten Namen und {stay} auf dem Gerät."));
        }

        if lights.is_empty() {
            continue;
        }

        lights.sort_by(|a, b| {
            a.file_name
                .to_lowercase()
                .cmp(&b.file_name.to_lowercase())
                .then_with(|| a.file_name.cmp(&b.file_name))
        });

        let preview = stacked_preview.or(thumb_preview);
        found.push((session, dir_name, DeviceFolder { path: dir_path, lights, preview }));
    }

    if failed > 0 {
        issues.push(if failed == 1 {
            "1 Aufnahme hat das Teleskop selbst verworfen (failed_). Sie bleibt dort.".into()
        } else {
            format!("{failed} Aufnahmen hat das Teleskop selbst verworfen (failed_). Sie bleiben dort.")
        });
    }

    found.sort_by(|a, b| {
        a.0.object
            .to_lowercase()
            .cmp(&b.0.object.to_lowercase())
            .then_with(|| a.0.object.cmp(&b.0.object))
            .then_with(|| a.0.local_time.cmp(&b.0.local_time))
            .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
            .then_with(|| a.2.path.cmp(&b.2.path))
    });

    let folders = found.into_iter().map(|(_, _, folder)| folder).collect();
    Ok(DeviceContent { folders, issues })
}

fn checked_fits_size(entry: &std::fs::DirEntry, issues: &mut Vec<String>) -> Option<u64> {
    let meta = match entry.metadata() {
        Ok(meta) => meta,
        Err(err) => {
            issues.push(format!("Dateigröße von {} nicht lesbar: {err}", entry.path().display()));
            return None;
        }
    };
    let size_bytes = meta.len();
    if size_bytes == 0 || !size_bytes.is_multiple_of(FITS_BLOCK_BYTES) {
        issues.push(format!(
            "Unvollständige FITS-Datei übersprungen ({size_bytes} Bytes): {}",
            entry.path().display()
        ));
        return None;
    }
    Some(size_bytes)
}

fn is_raw_container_dir(name: &str) -> bool {
    name.eq_ignore_ascii_case("dwarf_raw") || name.eq_ignore_ascii_case("draco_raw")
}

fn is_raw_session_dir(name: &str) -> bool {
    strip_prefix_ascii_ci(name, "dwarf_raw_").is_some() || strip_prefix_ascii_ci(name, "draco_raw_").is_some()
}

#[derive(Debug, Clone, PartialEq)]
struct SessionInfo {
    object: String,
    mosaic: bool,
    exposure_s: f64,
    local_time: String,
}

#[derive(Debug, Clone, PartialEq)]
enum SessionDir {
    Wide,
    Session(SessionInfo),
    Unreadable(String),
}

/// Zerlegt den Namen eines Sitzungsordners wie
/// `DWARF_RAW_TELE_M 31_EXP_30_GAIN_70_2025-10-24-22-41-19-941` oder
/// `Draco_RAW_TELE_C 20(1)_EXP_300_GAIN_130_2026-10-22-22-00-00-000`.
fn parse_session_dir(dir_name: &str) -> SessionDir {
    let Some(after_prefix) =
        strip_prefix_ascii_ci(dir_name, "dwarf_raw_").or_else(|| strip_prefix_ascii_ci(dir_name, "draco_raw_"))
    else {
        return SessionDir::Unreadable(format!("{dir_name}: Sitzungsname nicht lesbar, übersprungen."));
    };

    if strip_prefix_ascii_ci(after_prefix, "wide_").is_some() {
        return SessionDir::Wide;
    }
    let rest = strip_prefix_ascii_ci(after_prefix, "tele_").unwrap_or(after_prefix);

    let Some((before_ts, ts_str)) = rest.rsplit_once('_') else {
        return SessionDir::Unreadable(format!("{dir_name}: Sitzungsname nicht lesbar, übersprungen."));
    };
    let Some(local_time) = parse_dashed_timestamp(ts_str) else {
        return SessionDir::Unreadable(format!("{dir_name}: Sitzungsname nicht lesbar, übersprungen."));
    };

    let Some((before_gain_val, gain_str)) = before_ts.rsplit_once('_') else {
        return SessionDir::Unreadable(format!("{dir_name}: Sitzungsname nicht lesbar, übersprungen."));
    };
    if !is_valid_gain(gain_str) {
        return SessionDir::Unreadable(format!("{dir_name}: Sitzungsname nicht lesbar, übersprungen."));
    }
    let Some(before_gain) = strip_suffix_ascii_ci(before_gain_val, "_gain") else {
        return SessionDir::Unreadable(format!("{dir_name}: Sitzungsname nicht lesbar, übersprungen."));
    };

    let Some((raw_target, exp_str)) = rsplit_ascii_ci(before_gain, "_exp_") else {
        return SessionDir::Unreadable(format!("{dir_name}: Sitzungsname nicht lesbar, übersprungen."));
    };
    let Some(exposure_s) = parse_exposure(exp_str) else {
        return SessionDir::Unreadable(format!(
            "{dir_name}: Belichtungszeit „{exp_str}“ im Ordnernamen nicht lesbar, Sitzung übersprungen."
        ));
    };

    let (object, mosaic) = strip_mosaic_panel(raw_target);
    if object.is_empty() {
        return SessionDir::Unreadable(format!("{dir_name}: Zielname im Ordnernamen fehlt, Sitzung übersprungen."));
    }

    SessionDir::Session(SessionInfo { object: object.to_owned(), mosaic, exposure_s, local_time })
}

#[derive(Debug, Clone, PartialEq)]
enum LightFile {
    /// Vollständiger Name (Schreibweise 1, z. B. `M 31_15s60_Astro_20251218-224735207.fits`).
    Full(LightName),
    /// Nur Zeitstempel (Schreibweise 2, z. B. `2025-10-24-22-41-19-941.fits`); Ziel, Belichtung und Filter kommen
    /// aus Sitzung und `shotsInfo.json`.
    Timestamp(String),
    /// Laufende Nummer ohne Zeitstempel (Schreibweise 3, z. B. `0000.fits`, `M31_0001.fits`).
    Numbered,
    /// Vom Gerät selbst verworfen (`failed_…`).
    Failed,
    /// FITS-Datei mit unbekanntem Namen. Sie wird gemeldet: Wer danach das Gerät leert, verlöre sie sonst unbemerkt.
    Unknown,
    /// Stacks, Vorschaubilder und alles, was keine FITS-Datei ist.
    Ignore,
}

fn classify_light_file(file_name: &str, session: &SessionInfo) -> LightFile {
    if file_name.contains(['/', '\\']) {
        return LightFile::Ignore;
    }
    let Some((stem, ext)) = file_name.rsplit_once('.') else {
        return LightFile::Ignore;
    };
    if !ext.eq_ignore_ascii_case("fit") && !ext.eq_ignore_ascii_case("fits") {
        return LightFile::Ignore;
    }

    if strip_prefix_ascii_ci(stem, "failed_").is_some() {
        return LightFile::Failed;
    }
    if strip_prefix_ascii_ci(stem, "stacked").is_some()
        || strip_prefix_ascii_ci(stem, "staced").is_some()
        || strip_prefix_ascii_ci(stem, "img_reference").is_some()
    {
        return LightFile::Ignore;
    }

    if let Some(local_time) = parse_dashed_timestamp(stem) {
        return LightFile::Timestamp(local_time);
    }

    if let Some(name) = parse_full_light_stem(stem, session.mosaic) {
        return LightFile::Full(name);
    }

    if is_numbered_light(stem) {
        return LightFile::Numbered;
    }

    LightFile::Unknown
}

/// Zerlegt `<Ziel>_<Belichtung>s<Gain>_<Filter>_<JJJJMMTT-HHMMSSmmm>` von rechts, sodass Ziel und Filter selbst
/// Unterstriche und Leerzeichen enthalten dürfen.
fn parse_full_light_stem(stem: &str, session_mosaic: bool) -> Option<LightName> {
    let (before_time, time_str) = stem.rsplit_once('_')?;
    let local_time = parse_compact_timestamp(time_str)?;

    let underscores: Vec<usize> = before_time
        .bytes()
        .enumerate()
        .filter_map(|(index, byte)| (byte == b'_').then_some(index))
        .collect();
    if underscores.len() < 2 {
        return None;
    }

    for pair in underscores.windows(2).rev() {
        let (start, end) = (pair[0], pair[1]);
        let token = &before_time[start + 1..end];
        if let Some(exposure_s) = parse_exp_gain(token) {
            let raw_object = before_time[..start].trim();
            let filter = before_time[end + 1..].trim();
            if raw_object.is_empty() || filter.is_empty() {
                continue;
            }
            let (object, file_mosaic) = strip_mosaic_panel(raw_object);
            if object.is_empty() {
                continue;
            }
            return Some(LightName {
                object: object.to_owned(),
                mosaic: session_mosaic || file_mosaic,
                exposure_s,
                filter: filter.to_owned(),
                local_time,
            });
        }
    }

    None
}

fn is_numbered_light(stem: &str) -> bool {
    if stem.is_empty() {
        return false;
    }
    if stem.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    if let Some((prefix, num)) = stem.rsplit_once('_') {
        return !prefix.trim().is_empty() && !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit());
    }
    false
}

/// Schneidet eine Mosaik-Feldnummer am Ende ab, z. B. `C 20(1)` → `("C 20", true)`.
fn strip_mosaic_panel(target: &str) -> (&str, bool) {
    let trimmed = target.trim();
    if let Some(before_close) = trimmed.strip_suffix(')')
        && let Some((base, num)) = before_close.rsplit_once('(')
        && !num.is_empty()
        && num.bytes().all(|b| b.is_ascii_digit())
    {
        let base = base.trim();
        if !base.is_empty() {
            return (base, true);
        }
    }
    (trimmed, false)
}

fn parse_exp_gain(token: &str) -> Option<f64> {
    let pos = token.find(['s', 'S'])?;
    let exp_str = &token[..pos];
    let gain_str = &token[pos + 1..];
    if gain_str.is_empty() || !gain_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    parse_exposure(exp_str)
}

fn parse_positive_number(s: &str) -> Option<f64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let val: f64 = s.parse().ok()?;
    (val.is_finite() && val > 0.0).then_some(val)
}

fn is_valid_gain(s: &str) -> bool {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return false;
    }
    s.parse::<f64>().ok().is_some_and(|val| val.is_finite() && val >= 0.0)
}

/// Belichtungszeit als Zahl (`15`, `0.5`) oder Bruch (`1/200`, im Ordnernamen auch mit `-` oder `_` statt `/`).
fn parse_exposure(s: &str) -> Option<f64> {
    if let Some(val) = parse_positive_number(s) {
        return Some(val);
    }
    for sep in ['/', '-', '_'] {
        if let Some((num_str, den_str)) = s.split_once(sep)
            && !den_str.contains(sep)
        {
            let num = parse_positive_number(num_str)?;
            let den = parse_positive_number(den_str)?;
            let val = num / den;
            return (val.is_finite() && val > 0.0).then_some(val);
        }
    }
    None
}

/// `JJJJ-MM-TT-HH-MM-SS-mmm` (oder ohne `-mmm`) → `JJJJMMTT-HHMMSS`.
fn parse_dashed_timestamp(s: &str) -> Option<String> {
    let parts: Vec<&str> = s.split('-').collect();
    let (year, month, day, hour, min, sec) = match parts.as_slice() {
        [y, mo, d, h, mi, se, ms] if ms.len() == 3 && ms.bytes().all(|b| b.is_ascii_digit()) => {
            (*y, *mo, *d, *h, *mi, *se)
        }
        [y, mo, d, h, mi, se] => (*y, *mo, *d, *h, *mi, *se),
        _ => return None,
    };
    if year.len() != 4
        || month.len() != 2
        || day.len() != 2
        || hour.len() != 2
        || min.len() != 2
        || sec.len() != 2
    {
        return None;
    }
    let compact = format!("{year}{month}{day}-{hour}{min}{sec}");
    is_valid_local_time(&compact).then_some(compact)
}

/// `JJJJMMTT-HHMMSSmmm` (oder ohne `mmm`) → `JJJJMMTT-HHMMSS`.
fn parse_compact_timestamp(s: &str) -> Option<String> {
    if !s.is_ascii() {
        return None;
    }
    let head = match s.len() {
        18 if s.as_bytes()[15..18].iter().all(u8::is_ascii_digit) => &s[..15],
        15 => s,
        _ => return None,
    };
    is_valid_local_time(head).then(|| head.to_owned())
}

/// Sucht die letzte Stelle einer reinen ASCII-Folge ohne Beachtung der Groß-/Kleinschreibung.
fn rsplit_ascii_ci<'a>(s: &'a str, needle: &str) -> Option<(&'a str, &'a str)> {
    debug_assert!(needle.is_ascii());
    let bytes = s.as_bytes();
    let pat = needle.as_bytes();
    if bytes.len() < pat.len() {
        return None;
    }
    for index in (0..=bytes.len() - pat.len()).rev() {
        if bytes[index..index + pat.len()].eq_ignore_ascii_case(pat) {
            return Some((&s[..index], &s[index + pat.len()..]));
        }
    }
    None
}

fn read_shots_info_filter(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_SHOTS_INFO_BYTES {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(MAX_SHOTS_INFO_BYTES + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > MAX_SHOTS_INFO_BYTES {
        return None;
    }
    parse_shots_info_filter(&buf)
}

fn parse_shots_info_filter(bytes: &[u8]) -> Option<String> {
    let slice = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let value: serde_json::Value = serde_json::from_slice(slice).ok()?;
    let ir = value.get("ir")?.as_str()?.trim();
    (!ir.is_empty()).then(|| ir.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_session(object: &str, mosaic: bool, exposure_s: f64) -> SessionInfo {
        SessionInfo {
            object: object.into(),
            mosaic,
            exposure_s,
            local_time: "20251024-224119".into(),
        }
    }

    #[test]
    fn marker_dirs_match_dwarf_and_draco_only() {
        for ok in [
            "DWARF_RAW",
            "dwarf_raw_tele_m 31_exp_30_gain_70_2025-10-24-22-41-19-941",
            "DWARF_DARK",
            "DWARF_DARK_15",
            "Draco_RAW",
            "draco_raw_tele_c 20(1)_exp_300_gain_130_2026-10-22-22-00-00-000",
            "Draco_DARK",
            "CALI_FRAME",
            "cali_frame",
        ] {
            assert!(is_dwarf_marker_dir(ok), "hätte erkannt werden müssen: {ok:?}");
        }
        for bad in ["", "Fotos", "RESTACKED", "Restacked", "Solving_Failed", "StarTrails", "CALI_FRAME_ALT", "MyWorks"] {
            assert!(!is_dwarf_marker_dir(bad), "hätte abgelehnt werden müssen: {bad:?}");
        }
    }

    #[test]
    fn parse_session_dir_handles_dwarf_draco_mosaic_wide_and_errors() {
        assert_eq!(
            parse_session_dir("DWARF_RAW_TELE_M 31_EXP_30_GAIN_70_2025-10-24-22-41-19-941"),
            SessionDir::Session(SessionInfo {
                object: "M 31".into(),
                mosaic: false,
                exposure_s: 30.0,
                local_time: "20251024-224119".into(),
            })
        );
        // Ohne TELE_ (DWARF II / ältere Firmware).
        assert_eq!(
            parse_session_dir("DWARF_RAW_Sun_EXP_15_GAIN_30_2023-01-01-10-30-30-100"),
            SessionDir::Session(SessionInfo {
                object: "Sun".into(),
                mosaic: false,
                exposure_s: 15.0,
                local_time: "20230101-103030".into(),
            })
        );
        // Ziel mit Unterstrich und Leerzeichen.
        assert_eq!(
            parse_session_dir("DWARF_RAW_TELE_My_Target Name_EXP_0.5_GAIN_0_2025-10-24-22-41-19-941"),
            SessionDir::Session(SessionInfo {
                object: "My_Target Name".into(),
                mosaic: false,
                exposure_s: 0.5,
                local_time: "20251024-224119".into(),
            })
        );
        // Draco + Mosaikfeld C 20(1).
        assert_eq!(
            parse_session_dir("Draco_RAW_TELE_C 20(1)_EXP_300_GAIN_130_2026-10-22-22-00-00-000"),
            SessionDir::Session(SessionInfo {
                object: "C 20".into(),
                mosaic: true,
                exposure_s: 300.0,
                local_time: "20261022-220000".into(),
            })
        );
        // Bruch-Belichtung.
        assert_eq!(
            parse_session_dir("DWARF_RAW_TELE_Moon_EXP_1-200_GAIN_10_2025-10-24-22-41-19-941"),
            SessionDir::Session(SessionInfo {
                object: "Moon".into(),
                mosaic: false,
                exposure_s: 1.0 / 200.0,
                local_time: "20251024-224119".into(),
            })
        );
        assert_eq!(
            parse_session_dir("DWARF_RAW_TELE_Moon_EXP_1_200_GAIN_10_2025-10-24-22-41-19-941"),
            SessionDir::Session(SessionInfo {
                object: "Moon".into(),
                mosaic: false,
                exposure_s: 1.0 / 200.0,
                local_time: "20251024-224119".into(),
            })
        );
        // Weitwinkel wird still ausgelassen.
        assert_eq!(
            parse_session_dir("DWARF_RAW_WIDE_MilkyWay_EXP_15_GAIN_60_2025-08-01-23-00-00-000"),
            SessionDir::Wide
        );
        assert_eq!(
            parse_session_dir("Draco_RAW_WIDE_MilkyWay_EXP_15_GAIN_60_2026-10-22-22-00-00-000"),
            SessionDir::Wide
        );
        // Unlesbare Belichtung oder kaputter Sitzungsname wird gemeldet.
        for bad in [
            "DWARF_RAW_TELE_Sun_EXP_1div200_GAIN_10_2025-10-24-22-41-19-941",
            "DWARF_RAW_TELE_Sun_EXP_0_GAIN_10_2025-10-24-22-41-19-941",
            "DWARF_RAW_TELE_Sun_EXP_1-0_GAIN_10_2025-10-24-22-41-19-941",
            "DWARF_RAW_TELE__EXP_15_GAIN_60_2025-10-24-22-41-19-941",
            "DWARF_RAW_TELE_M 31_EXP_15_GAIN_60_2025-13-24-22-41-19-941",
            "DWARF_RAW_irgendwas",
        ] {
            assert!(
                matches!(parse_session_dir(bad), SessionDir::Unreadable(_)),
                "hätte als unlesbar gemeldet werden müssen: {bad:?}"
            );
        }
    }

    #[test]
    fn strip_mosaic_panel_trims_only_trailing_numeric_panels() {
        assert_eq!(strip_mosaic_panel("C 20(1)"), ("C 20", true));
        assert_eq!(strip_mosaic_panel("M 31 (12)"), ("M 31", true));
        assert_eq!(strip_mosaic_panel("Krippe (Praesepe)"), ("Krippe (Praesepe)", false));
        assert_eq!(strip_mosaic_panel("M 31()"), ("M 31()", false));
        assert_eq!(strip_mosaic_panel("(1)"), ("(1)", false));
    }

    #[test]
    fn classify_light_file_covers_all_three_formats_and_ignores_noise() {
        let session = dummy_session("M 31", false, 30.0);

        // Schreibweise 1 (echtes Beispiel DWARF II + Unterstriche in Ziel und Filter + Mosaik).
        assert_eq!(
            classify_light_file("M 31_15s60_Astro_20251218-224735207.fits", &session),
            LightFile::Full(LightName {
                object: "M 31".into(),
                mosaic: false,
                exposure_s: 15.0,
                filter: "Astro".into(),
                local_time: "20251218-224735".into(),
            })
        );
        assert_eq!(
            classify_light_file("My_Target Name_30.5s80_Duo_Band_20251218-224735207.FIT", &session),
            LightFile::Full(LightName {
                object: "My_Target Name".into(),
                mosaic: false,
                exposure_s: 30.5,
                filter: "Duo_Band".into(),
                local_time: "20251218-224735".into(),
            })
        );
        assert_eq!(
            classify_light_file("C 20(1)_300s130_Duo-Band_20261022-220000123.fits", &session),
            LightFile::Full(LightName {
                object: "C 20".into(),
                mosaic: true,
                exposure_s: 300.0,
                filter: "Duo-Band".into(),
                local_time: "20261022-220000".into(),
            })
        );
        // Mosaik vom Sitzungsordner vererbt sich auf Schreibweise 1.
        let mosaic_session = dummy_session("C 20", true, 300.0);
        assert_eq!(
            classify_light_file("C 20_300s130_HO_20261022-220000123.fits", &mosaic_session),
            LightFile::Full(LightName {
                object: "C 20".into(),
                mosaic: true,
                exposure_s: 300.0,
                filter: "HO".into(),
                local_time: "20261022-220000".into(),
            })
        );

        // Schreibweise 2 (reiner Zeitstempel).
        assert_eq!(
            classify_light_file("2025-10-24-22-41-19-941.fits", &session),
            LightFile::Timestamp("20251024-224119".into())
        );
        assert_eq!(
            classify_light_file("2025-10-24-22-41-19-941.FIT", &session),
            LightFile::Timestamp("20251024-224119".into())
        );

        // Schreibweise 3 (laufende Nummern).
        for numbered in ["0000.fits", "0001.fit", "M31_0001.fits", "M 31_0042.FITS"] {
            assert_eq!(
                classify_light_file(numbered, &session),
                LightFile::Numbered,
                "als laufende Nummer erwartet: {numbered}"
            );
        }

        for (kind, names) in [
            // Stacks und Beiwerk: ohne Meldung.
            (
                LightFile::Ignore,
                &[
                    "stacked.fits",
                    "stacked-16_M31_EXP_15_GAIN_60_2024-10-15-20-00-00.fits",
                    "staced.fits",
                    "img_reference.fits",
                    "img_reference_0.fits",
                    "stacked.jpg",
                    "shotsInfo.json",
                ][..],
            ),
            // Vom Gerät verworfen: eine Meldung für alle zusammen.
            (
                LightFile::Failed,
                &[
                    "failed_2025-10-24-22-41-19-941.fits",
                    "FAILED_0001.fits",
                    "Failed_M31_0001.fits",
                    "failed_M 31_15s60_Astro_20251218-224735207.fits",
                ][..],
            ),
            // Könnte eine Aufnahme sein, deshalb nie stillschweigend übergehen.
            (
                LightFile::Unknown,
                &[
                    "2025-13-24-22-41-19-941.fits",
                    "M 31_0s60_Astro_20251218-224735207.fits",
                    "M 31_15s60_Astro_20251318-224735207.fits",
                    "äöü.fits",
                ][..],
            ),
        ] {
            for name in names {
                assert_eq!(classify_light_file(name, &session), kind, "{name}");
            }
        }
    }

    #[test]
    fn parse_shots_info_filter_extracts_trimmed_ir_or_returns_none() {
        assert_eq!(
            parse_shots_info_filter(br#"{"exp":"30","gain":70,"ir":"  Duo-Band  "}"#),
            Some("Duo-Band".into())
        );
        assert_eq!(parse_shots_info_filter(br#"{"ir":"VIS"}"#), Some("VIS".into()));
        // Mit UTF-8-BOM.
        assert_eq!(parse_shots_info_filter("\u{feff}{\"ir\":\"Astro\"}".as_bytes()), Some("Astro".into()));
        assert_eq!(parse_shots_info_filter(br#"{"ir":"   "}"#), None);
        assert_eq!(parse_shots_info_filter(br#"{"ir":null}"#), None);
        assert_eq!(parse_shots_info_filter(br#"{"ir":1}"#), None);
        assert_eq!(parse_shots_info_filter(br#"{"exp":"30"}"#), None);
        assert_eq!(parse_shots_info_filter(br#"{kaputt"#), None);
    }

    #[test]
    fn parse_exposure_supports_numbers_and_fractions_and_rejects_bad_values() {
        assert_eq!(parse_exposure("15"), Some(15.0));
        assert_eq!(parse_exposure("0.5"), Some(0.5));
        assert_eq!(parse_exposure("1/200"), Some(0.005));
        assert_eq!(parse_exposure("1-200"), Some(0.005));
        assert_eq!(parse_exposure("1_200"), Some(0.005));
        for bad in ["", "0", "0.0", "-5", "1/0", "0/200", "1/2/3", "abc", "1div200", "NaN"] {
            assert_eq!(parse_exposure(bad), None, "hätte abgelehnt werden müssen: {bad:?}");
        }
    }
}
