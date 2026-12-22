//! Dateinamen des Seestar lesen und Ordnernamen für neue Projekte bilden. Reine Textfunktionen.

const MAX_FOLDER_NAME_LEN: usize = 80;
const FALLBACK_FOLDER_NAME: &str = "Projekt";

/// Bestandteile eines Dateinamens wie `Light_NGC 2237_20.0s_LP_20261206-042844.fit` oder
/// `Light_mosaic_NGC 6960_20.0s_LP_20260907-233015.fit`.
#[derive(Debug, Clone, PartialEq)]
pub struct LightName {
    /// Wie im Namen, z. B. `NGC 2237`, `SH2-155`, `Regulus`. Kann selbst `_` enthalten.
    pub object: String,
    pub mosaic: bool,
    pub exposure_s: f64,
    /// `LP`, `IRCUT` …
    pub filter: String,
    /// Aufnahmebeginn in Ortszeit, `JJJJMMTT-HHMMSS`.
    pub local_time: String,
}

/// Zerlegt den Namen einer Einzelaufnahme. `None` für alles andere: Stacks (`Stacked_…`, `DSO_Stacked_…`), Bilder
/// (`.jpg`, `_thn.jpg`), Videos, ungültige Zeitangaben (Monat 13, Stunde 25), Belichtung ≤ 0. Groß- und
/// Kleinschreibung von `Light`, `mosaic`, `s` und `.fit`/`.fits` ist egal.
pub fn parse_light_name(file_name: &str) -> Option<LightName> {
    if file_name.contains(['/', '\\']) {
        return None;
    }
    let (stem, ext) = file_name.rsplit_once('.')?;
    if !ext.eq_ignore_ascii_case("fit") && !ext.eq_ignore_ascii_case("fits") {
        return None;
    }

    let rest = strip_prefix_ascii_ci(stem, "light_")?;
    let (mosaic, rest) = match strip_prefix_ascii_ci(rest, "mosaic_") {
        Some(after) => (true, after),
        None => (false, rest),
    };

    // Von rechts zerlegen, weil der Objektname selbst Unterstriche enthalten darf.
    let (rest, local_time) = rest.rsplit_once('_')?;
    parse_local_time(local_time)?;

    let (rest, filter) = rest.rsplit_once('_')?;
    let filter = filter.trim();
    if filter.is_empty() {
        return None;
    }

    let (object, exposure_part) = rest.rsplit_once('_')?;
    let object = object.trim();
    if object.is_empty() {
        return None;
    }

    let exp_num = exposure_part.strip_suffix(['s', 'S'])?;
    if exp_num.is_empty() || !exp_num.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let exposure_s: f64 = exp_num.parse().ok()?;
    if !exposure_s.is_finite() || exposure_s <= 0.0 {
        return None;
    }

    Some(LightName {
        object: object.to_owned(),
        mosaic,
        exposure_s,
        filter: filter.to_owned(),
        local_time: local_time.to_owned(),
    })
}

/// Datum des Abends zu einer Ortszeit aus dem Dateinamen: Vor 12 Uhr mittags gehört eine Aufnahme zur Nacht des
/// Vortags. `20261206-042844` wird zu `2026-12-05`, `20261231-235959` bleibt `2026-12-31`.
pub fn evening_of(local_time: &str) -> Option<String> {
    let (mut year, mut month, mut day, hour, _, _) = parse_local_time(local_time)?;
    if hour < 12 {
        if day > 1 {
            day -= 1;
        } else if month > 1 {
            month -= 1;
            day = days_in_month(year, month);
        } else if year > 1 {
            year -= 1;
            month = 12;
            day = 31;
        } else {
            return None;
        }
    }
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

/// Ordnername für ein neues Projekt: deutscher Name plus Nummer, wie der Nutzer seine Ordner schreibt.
///
/// - Umlaute werden ausgeschrieben (ä → ae, Ö → Oe, ß → ss), weil Zusatzprogramme von Siril damit nicht immer
///   zurechtkommen. Andere Buchstaben mit Akzent verlieren ihn (é → e). Was dann noch nicht ASCII ist, entfällt.
/// - Wörter werden zusammengeschrieben, jedes beginnt groß. Ein Bindestrich im Namen bleibt.
/// - Leerzeichen in der Nummer entfallen, Zeichen, die Windows in Namen verbietet, entfallen überall.
/// - Ohne Namen oder wenn Name und Nummer gleich sind, bleibt nur die Nummer.
/// - `filter` ist nur gesetzt, wenn er in den Namen soll: Dualband-Filter (`LP`, `Duo-Band`, `Dual-Band`, `HO`,
///   `SO`, `SHO`) → `_Dualband`, Breitband-Filter (`IRCUT`, `IR-Cut`, `Astro`, `VIS`) → `_Breitband`, anderes
///   bereinigt.
///
/// | Name | Nummer | Mosaik | Filter | Ergebnis |
/// |---|---|---|---|---|
/// | `Rosettennebel` | `NGC 2244` | nein | – | `Rosettennebel_NGC2244` |
/// | `Höhlennebel` | `Sh2-155` | nein | `IRCUT` | `Hoehlennebel_Sh2-155_Breitband` |
/// | `Geist der Kassiopeia` | `IC 63` | nein | – | `GeistDerKassiopeia_IC63` |
/// | `Östlicher Cirrusnebel` | `NGC 6992` | ja | – | `OestlicherCirrusnebel_NGC6992_Mosaik` |
/// | `Pacman-Nebel` | `NGC 281` | nein | `LP` | `Pacman-Nebel_NGC281_Dualband` |
/// | `Krippe (Praesepe)` | `M 44` | nein | – | `KrippePraesepe_M44` |
/// | – | `M 100` | nein | – | `M100` |
/// | `Regulus` | `Regulus` | nein | – | `Regulus` |
pub fn folder_name(name: Option<&str>, code: &str, mosaic: bool, filter: Option<&str>) -> String {
    let cleaned_name = name.map(clean_name).unwrap_or_default();
    let cleaned_code = clean_code(code);

    let mut suffix = String::new();
    if mosaic {
        suffix.push_str("_Mosaik");
    }
    if let Some(raw_filter) = filter {
        let trimmed = raw_filter.trim();
        let normalized: String = trimmed
            .chars()
            .filter(|c| !matches!(c, '-' | '_' | ' ' | '\t'))
            .map(|c| c.to_ascii_uppercase())
            .collect();
        match normalized.as_str() {
            "LP" | "DUOBAND" | "DUALBAND" | "HO" | "SO" | "SHO" => suffix.push_str("_Dualband"),
            "IRCUT" | "ASTRO" | "VIS" => suffix.push_str("_Breitband"),
            _ => {
                let cleaned_filter = clean_code(trimmed);
                if !cleaned_filter.is_empty() {
                    // Lange fremde Filternamen begrenzen, damit Platz für den Objektnamen bleibt.
                    let limit = 24.min(cleaned_filter.len());
                    let short_filter = cleaned_filter[..limit].trim_end_matches(['_', '-']);
                    if !short_filter.is_empty() {
                        suffix.push('_');
                        suffix.push_str(short_filter);
                    }
                }
            }
        }
    }

    let max_base = MAX_FOLDER_NAME_LEN.saturating_sub(suffix.len());
    let base = match (cleaned_name.is_empty(), cleaned_code.is_empty()) {
        (true, true) => String::from(FALLBACK_FOLDER_NAME),
        (true, false) => truncate_ascii(&cleaned_code, max_base),
        (false, true) => truncate_ascii(&cleaned_name, max_base),
        (false, false) => {
            if cleaned_name.eq_ignore_ascii_case(&cleaned_code) {
                truncate_ascii(&cleaned_code, max_base)
            } else if cleaned_name.len() + 1 + cleaned_code.len() <= max_base {
                format!("{cleaned_name}_{cleaned_code}")
            } else if cleaned_code.len() + 2 <= max_base {
                // Bei sehr langem Namen zuerst ihn kürzen, damit die Katalognummer erhalten bleibt.
                let name_budget = max_base - 1 - cleaned_code.len();
                let short_name = cleaned_name[..name_budget].trim_end_matches(['_', '-']);
                if short_name.is_empty() {
                    cleaned_code
                } else {
                    format!("{short_name}_{cleaned_code}")
                }
            } else {
                truncate_ascii(&format!("{cleaned_name}_{cleaned_code}"), max_base)
            }
        }
    };

    let mut result = format!("{base}{suffix}");
    if check_folder_name(&result).is_err() {
        // Z. B. Windows-reservierter Name (`CON`, `NUL`) oder von der App übergangener Name (`Overlays`, `presets`).
        result = format!("{FALLBACK_FOLDER_NAME}_{result}");
    }
    result
}

/// Prüft einen vom Nutzer geänderten Ordnernamen. `Err` mit deutscher Begründung bei: leer, länger als 80 Zeichen,
/// verbotene Zeichen (`< > : " / \ | ? *` und Steuerzeichen), Punkt oder Leerzeichen am Anfang oder Ende, von Windows
/// reservierte Namen (`CON`, `NUL`, `COM1` …, auch mit Endung) und den von der App übergangenen Namen `Overlays` und
/// `presets`. Umlaute und Leerzeichen sind erlaubt, der Nutzer darf das so wollen.
pub fn check_folder_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err(String::from("Der Ordnername darf nicht leer sein."));
    }
    if name.chars().count() > MAX_FOLDER_NAME_LEN {
        return Err(format!("Der Ordnername darf höchstens {MAX_FOLDER_NAME_LEN} Zeichen lang sein."));
    }
    if let Some(bad) =
        name.chars().find(|&c| matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control())
    {
        if bad.is_control() {
            return Err(String::from("Der Ordnername darf keine Steuerzeichen enthalten."));
        }
        return Err(format!("Der Ordnername darf das Zeichen „{bad}“ nicht enthalten."));
    }
    if name.starts_with('.')
        || name.ends_with('.')
        || name.chars().next().is_some_and(char::is_whitespace)
        || name.chars().last().is_some_and(char::is_whitespace)
    {
        return Err(String::from(
            "Der Ordnername darf nicht mit einem Punkt oder Leerzeichen beginnen oder enden.",
        ));
    }
    let stem = name.split('.').next().unwrap_or("").trim_end();
    if is_windows_reserved(stem) {
        return Err(format!("„{name}“ ist unter Windows ein reservierter Name."));
    }
    if name.eq_ignore_ascii_case("Overlays") || name.eq_ignore_ascii_case("presets") {
        return Err(format!("Der Name „{name}“ wird von der App übergangen und ist nicht erlaubt."));
    }
    Ok(())
}

pub(crate) fn strip_prefix_ascii_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then(|| &s[prefix.len()..])
}

pub(crate) fn strip_suffix_ascii_ci<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    let start = s.len().checked_sub(suffix.len())?;
    let tail = s.get(start..)?;
    tail.eq_ignore_ascii_case(suffix).then(|| &s[..start])
}

pub(crate) fn is_valid_local_time(s: &str) -> bool {
    parse_local_time(s).is_some()
}

fn parse_local_time(s: &str) -> Option<(u32, u32, u32, u32, u32, u32)> {
    let bytes = s.as_bytes();
    if bytes.len() != 15 || bytes[8] != b'-' {
        return None;
    }
    let year = parse_digits(&bytes[0..4])?;
    let month = parse_digits(&bytes[4..6])?;
    let day = parse_digits(&bytes[6..8])?;
    let hour = parse_digits(&bytes[9..11])?;
    let minute = parse_digits(&bytes[11..13])?;
    let second = parse_digits(&bytes[13..15])?;

    if year == 0
        || !(1..=12).contains(&month)
        || day == 0
        || day > days_in_month(year, month)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    Some((year, month, day, hour, minute, second))
}

fn parse_digits(bytes: &[u8]) -> Option<u32> {
    let mut val = 0u32;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        val = val * 10 + u32::from(b - b'0');
    }
    Some(val)
}

fn is_leap_year(year: u32) -> bool {
    (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400)
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

fn is_windows_reserved(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn truncate_ascii(text: &str, max_len: usize) -> String {
    let cut = max_len.min(text.len());
    let trimmed = text[..cut].trim_end_matches(['_', '-']);
    if trimmed.is_empty() { String::from(FALLBACK_FOLDER_NAME) } else { trimmed.to_owned() }
}

fn clean_name(raw: &str) -> String {
    let ascii = transliterate_ascii(raw);
    let mut out = String::new();
    let mut new_word = true;
    let mut pending_hyphen = false;
    for ch in ascii.chars() {
        if ch.is_ascii_alphanumeric() {
            if pending_hyphen && !out.is_empty() {
                out.push('-');
            }
            pending_hyphen = false;
            if new_word {
                out.push(ch.to_ascii_uppercase());
                new_word = false;
            } else {
                out.push(ch);
            }
        } else if ch == '-' {
            if !out.is_empty() {
                pending_hyphen = true;
            }
            new_word = true;
        } else {
            new_word = true;
        }
    }
    out
}

fn clean_code(raw: &str) -> String {
    let ascii = transliterate_ascii(raw);
    let mut out = String::new();
    let mut pending_sep: Option<char> = None;
    for ch in ascii.chars() {
        if ch.is_ascii_alphanumeric() {
            if let Some(sep) = pending_sep.take()
                && !out.is_empty()
            {
                out.push(sep);
            }
            out.push(ch);
        } else if (ch == '-' || ch == '_') && !out.is_empty() {
            pending_sep = Some(ch);
        }
    }
    out
}

fn transliterate_ascii(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        // Zerlegte Umlaute (NFD: Basisbuchstabe + kombinierendes Trema).
        if chars.peek() == Some(&'\u{0308}') {
            let umlaut = match ch {
                'a' => Some("ae"),
                'o' => Some("oe"),
                'u' => Some("ue"),
                'A' => Some("Ae"),
                'O' => Some("Oe"),
                'U' => Some("Ue"),
                _ => None,
            };
            if let Some(rep) = umlaut {
                chars.next();
                out.push_str(rep);
                continue;
            }
        }
        match ch {
            'ä' => out.push_str("ae"),
            'ö' => out.push_str("oe"),
            'ü' => out.push_str("ue"),
            'Ä' => out.push_str("Ae"),
            'Ö' => out.push_str("Oe"),
            'Ü' => out.push_str("Ue"),
            'ß' => out.push_str("ss"),
            'ẞ' => out.push_str("SS"),
            'À' | 'Á' | 'Â' | 'Ã' | 'Å' | 'Ā' | 'Ă' | 'Ą' => out.push('A'),
            'à' | 'á' | 'â' | 'ã' | 'å' | 'ā' | 'ă' | 'ą' => out.push('a'),
            'Æ' => out.push_str("Ae"),
            'æ' => out.push_str("ae"),
            'Ç' | 'Ć' | 'Ĉ' | 'Ċ' | 'Č' => out.push('C'),
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => out.push('c'),
            'Ď' | 'Đ' => out.push('D'),
            'ď' | 'đ' => out.push('d'),
            'È' | 'É' | 'Ê' | 'Ë' | 'Ē' | 'Ĕ' | 'Ė' | 'Ę' | 'Ě' => out.push('E'),
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => out.push('e'),
            'Ĝ' | 'Ğ' | 'Ġ' | 'Ģ' => out.push('G'),
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => out.push('g'),
            'Ĥ' | 'Ħ' => out.push('H'),
            'ĥ' | 'ħ' => out.push('h'),
            'Ì' | 'Í' | 'Î' | 'Ï' | 'Ĩ' | 'Ī' | 'Ĭ' | 'Į' | 'İ' => out.push('I'),
            'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => out.push('i'),
            'Ĵ' => out.push('J'),
            'ĵ' => out.push('j'),
            'Ķ' => out.push('K'),
            'ķ' => out.push('k'),
            'Ĺ' | 'Ļ' | 'Ľ' | 'Ŀ' | 'Ł' => out.push('L'),
            'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => out.push('l'),
            'Ñ' | 'Ń' | 'Ņ' | 'Ň' => out.push('N'),
            'ñ' | 'ń' | 'ņ' | 'ň' => out.push('n'),
            'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ø' | 'Ō' | 'Ŏ' | 'Ő' => out.push('O'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ø' | 'ō' | 'ŏ' | 'ő' => out.push('o'),
            'Œ' => out.push_str("Oe"),
            'œ' => out.push_str("oe"),
            'Ŕ' | 'Ŗ' | 'Ř' => out.push('R'),
            'ŕ' | 'ŗ' | 'ř' => out.push('r'),
            'Ś' | 'Ŝ' | 'Ş' | 'Š' => out.push('S'),
            'ś' | 'ŝ' | 'ş' | 'š' => out.push('s'),
            'Ţ' | 'Ť' | 'Ŧ' => out.push('T'),
            'ţ' | 'ť' | 'ŧ' => out.push('t'),
            'Ù' | 'Ú' | 'Û' | 'Ũ' | 'Ū' | 'Ŭ' | 'Ů' | 'Ű' | 'Ų' => out.push('U'),
            'ù' | 'ú' | 'û' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => out.push('u'),
            'Ŵ' => out.push('W'),
            'ŵ' => out.push('w'),
            'Ý' | 'Ŷ' | 'Ÿ' => out.push('Y'),
            'ý' | 'ÿ' | 'ŷ' => out.push('y'),
            'Ź' | 'Ż' | 'Ž' => out.push('Z'),
            'ź' | 'ż' | 'ž' => out.push('z'),
            '–' | '—' | '‐' | '‑' => out.push('-'),
            c if c.is_ascii() => out.push(c),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_light_name_accepts_valid_examples() {
        assert_eq!(
            parse_light_name("Light_NGC 2237_20.0s_LP_20261206-042844.fit"),
            Some(LightName {
                object: "NGC 2237".into(),
                mosaic: false,
                exposure_s: 20.0,
                filter: "LP".into(),
                local_time: "20261206-042844".into(),
            })
        );
        assert_eq!(
            parse_light_name("Light_mosaic_NGC 6960_20.0s_LP_20260907-233015.fit"),
            Some(LightName {
                object: "NGC 6960".into(),
                mosaic: true,
                exposure_s: 20.0,
                filter: "LP".into(),
                local_time: "20260907-233015".into(),
            })
        );
        assert_eq!(
            parse_light_name("Light_C 9_20.0s_LP_20261206-191545.fit"),
            Some(LightName {
                object: "C 9".into(),
                mosaic: false,
                exposure_s: 20.0,
                filter: "LP".into(),
                local_time: "20261206-191545".into(),
            })
        );
        assert_eq!(
            parse_light_name("Light_My_Target_10.0s_IRCUT_20260101-000000.fit"),
            Some(LightName {
                object: "My_Target".into(),
                mosaic: false,
                exposure_s: 10.0,
                filter: "IRCUT".into(),
                local_time: "20260101-000000".into(),
            })
        );
        assert_eq!(
            parse_light_name("LIGHT_MOSAIC_SH2-155_30S_IRCUT_20261205-215501.FIT"),
            Some(LightName {
                object: "SH2-155".into(),
                mosaic: true,
                exposure_s: 30.0,
                filter: "IRCUT".into(),
                local_time: "20261205-215501".into(),
            })
        );
        assert_eq!(
            parse_light_name("LIGHT_C 9_20.0S_LP_20261206-191545.FITS"),
            Some(LightName {
                object: "C 9".into(),
                mosaic: false,
                exposure_s: 20.0,
                filter: "LP".into(),
                local_time: "20261206-191545".into(),
            })
        );
    }

    #[test]
    fn parse_light_name_rejects_non_lights_and_invalid_fields() {
        let invalid = [
            "Stacked_674_C 9_20.0s_LP_20261207-012933.fit",
            "DSO_Stacked_674_C 9_20.0s_LP_20261207-012933.fit",
            "Light_C 9_20.0s_LP_20261206-191545_thn.jpg",
            "Light_C 9_20.0s_LP_20261206-191545.jpg",
            "2026-08-12-192001-Solar-timelapse.mp4",
            "Light_C 9_0.0s_LP_20261206-191545.fit",
            "Light_C 9_-5.0s_LP_20261206-191545.fit",
            "Light_C 9_NaNs_LP_20261206-191545.fit",
            "Light_C 9_20.0s_LP_20261306-191545.fit",
            "Light_C 9_20.0s_LP_20260229-191545.fit",
            "Light_C 9_20.0s_LP_20261206-240000.fit",
            "Light_C 9_20.0s_LP_20261206-251545.fit",
            "Light_C 9_20.0s_LP_20261206-196000.fit",
            "Light_C 9_20.0s_20261206-191545.fit",
            "Light_C 9_20.0s__20261206-191545.fit",
            "Light__20.0s_LP_20261206-191545.fit",
            "Light_mosaic_20.0s_LP_20261206-191545.fit",
            "äöü.fit",
        ];
        for name in invalid {
            assert_eq!(parse_light_name(name), None, "hätte abgelehnt werden müssen: {name}");
        }
    }

    #[test]
    fn evening_of_handles_noon_month_year_and_leap_year() {
        assert_eq!(evening_of("20261206-042844").as_deref(), Some("2026-12-05"));
        assert_eq!(evening_of("20261231-235959").as_deref(), Some("2026-12-31"));
        assert_eq!(evening_of("20261206-115959").as_deref(), Some("2026-12-05"));
        assert_eq!(evening_of("20261206-120000").as_deref(), Some("2026-12-06"));
        // Monatswechsel
        assert_eq!(evening_of("20260501-010000").as_deref(), Some("2026-04-30"));
        assert_eq!(evening_of("20260401-000000").as_deref(), Some("2026-03-31"));
        // Jahreswechsel
        assert_eq!(evening_of("20270101-023000").as_deref(), Some("2026-12-31"));
        // Schaltjahr und Nicht-Schaltjahr
        assert_eq!(evening_of("20240301-030000").as_deref(), Some("2024-02-29"));
        assert_eq!(evening_of("20250301-030000").as_deref(), Some("2025-02-28"));
        assert_eq!(evening_of("20000301-030000").as_deref(), Some("2000-02-29"));
        assert_eq!(evening_of("21000301-030000").as_deref(), Some("2100-02-28"));
        assert_eq!(evening_of("20240229-040000").as_deref(), Some("2024-02-28"));
        assert_eq!(evening_of("20240229-220000").as_deref(), Some("2024-02-29"));
        // Ungültige Angaben
        assert_eq!(evening_of("20250229-040000"), None);
        assert_eq!(evening_of("20261301-220000"), None);
        assert_eq!(evening_of("20261201-240000"), None);
    }

    #[test]
    fn folder_name_matches_documented_examples() {
        assert_eq!(folder_name(Some("Rosettennebel"), "NGC 2244", false, None), "Rosettennebel_NGC2244");
        assert_eq!(
            folder_name(Some("Höhlennebel"), "Sh2-155", false, Some("IRCUT")),
            "Hoehlennebel_Sh2-155_Breitband"
        );
        assert_eq!(folder_name(Some("Geist der Kassiopeia"), "IC 63", false, None), "GeistDerKassiopeia_IC63");
        assert_eq!(
            folder_name(Some("Östlicher Cirrusnebel"), "NGC 6992", true, None),
            "OestlicherCirrusnebel_NGC6992_Mosaik"
        );
        assert_eq!(
            folder_name(Some("Pacman-Nebel"), "NGC 281", false, Some("LP")),
            "Pacman-Nebel_NGC281_Dualband"
        );
        assert_eq!(folder_name(Some("Krippe (Praesepe)"), "M 44", false, None), "KrippePraesepe_M44");
        assert_eq!(folder_name(None, "M 100", false, None), "M100");
        assert_eq!(folder_name(Some("Regulus"), "Regulus", false, None), "Regulus");
        assert_eq!(folder_name(Some("Großer Orionnebel"), "M 42", false, None), "GrosserOrionnebel_M42");
        assert_eq!(folder_name(Some("Étoile"), "HD 1", false, Some("Ha/OIII")), "Etoile_HD1_HaOIII");
    }

    #[test]
    fn folder_name_maps_seestar_and_dwarf_filter_names() {
        for dual in ["LP", "lp", "Duo-Band", "duo-band", "Dual-Band", "DUO BAND", "HO", "SO", "SHO"] {
            assert_eq!(
                folder_name(Some("Andromedagalaxie"), "M 31", false, Some(dual)),
                "Andromedagalaxie_M31_Dualband",
                "Dualband erwartet für {dual:?}"
            );
        }
        for broad in ["IRCUT", "IR-Cut", "IR Cut", "Astro", "astro", "VIS", " vis "] {
            assert_eq!(
                folder_name(Some("Andromedagalaxie"), "M 31", false, Some(broad)),
                "Andromedagalaxie_M31_Breitband",
                "Breitband erwartet für {broad:?}"
            );
        }
        assert_eq!(folder_name(None, "M 31", false, Some("UHC")), "M31_UHC");
    }

    #[test]
    fn check_folder_name_rejects_every_invalid_category() {
        assert!(check_folder_name("Höhlennebel Sh2-155").is_ok());
        assert!(check_folder_name(&"ö".repeat(80)).is_ok());

        // Leer
        assert!(check_folder_name("").is_err());
        // Länger als 80 Zeichen
        assert!(check_folder_name(&"a".repeat(81)).is_err());
        // Verbotene Zeichen und Steuerzeichen
        for ch in ['<', '>', ':', '"', '/', '\\', '|', '?', '*', '\0', '\n', '\t'] {
            let bad = format!("M31{ch}Test");
            assert!(check_folder_name(&bad).is_err(), "Zeichen {ch:?} hätte abgelehnt werden müssen");
        }
        // Punkt oder Leerzeichen am Anfang oder Ende
        for edge in [".M31", "M31.", " M31", "M31 ", ".", "..", "   "] {
            assert!(check_folder_name(edge).is_err(), "Randfall {edge:?} hätte abgelehnt werden müssen");
        }
        // Windows-reservierte Namen, auch mit Endung
        for reserved in ["CON", "prn", "Aux", "nul", "COM1", "com9", "LPT1", "lpt9", "CON.txt", "nul.a.b"] {
            assert!(
                check_folder_name(reserved).is_err(),
                "reservierter Name {reserved:?} hätte abgelehnt werden müssen"
            );
        }
        // Von der App übergangene Ordner
        for skipped in ["Overlays", "overlays", "OVERLAYS", "presets", "Presets"] {
            assert!(
                check_folder_name(skipped).is_err(),
                "übergangener Name {skipped:?} hätte abgelehnt werden müssen"
            );
        }
    }

    #[test]
    fn folder_name_always_passes_check_folder_name() {
        let long_200 = "ä".repeat(200);
        let long_code = "X".repeat(200);
        let long_filter = "F".repeat(200);
        let cases: [(Option<&str>, &str, bool, Option<&str>); 21] = [
            (None, "", false, None),
            (Some("🌌✨🔭"), "!!!", false, None),
            (Some("---"), "???***", false, None),
            (Some("   "), "///:::", false, None),
            (None, "✨", true, None),
            (Some("CON"), "CON", false, None),
            (None, "NUL", false, None),
            (None, "COM1", false, None),
            (None, "Overlays", false, None),
            (None, "presets", false, None),
            (Some(long_200.as_str()), "NGC 2244", true, Some("LP")),
            (None, long_code.as_str(), true, Some("IRCUT")),
            (Some(long_200.as_str()), long_code.as_str(), true, Some(long_filter.as_str())),
            (Some("Café Étoile"), "C/2025 A6", false, Some("UV/IR")),
            (Some("...Punkt..."), "...123...", false, None),
            (Some("Ho\u{0308}hlennebel"), "Sh2-155", false, Some("IRCUT")),
            (Some("A <B> :C \"D\" /E\\ |F| ?G*"), "M 31", false, None),
            (Some("Łódź & Žižkov"), "IC 1805", true, Some("Ha")),
            (Some("ß"), "β", false, None),
            (Some("Pacman-Nebel"), "My_Target", true, Some("LP")),
            (Some("日本語"), "Ελληνικά", false, None),
        ];

        for (name, code, mosaic, filter) in cases {
            let built = folder_name(name, code, mosaic, filter);
            assert!(
                check_folder_name(&built).is_ok(),
                "folder_name({name:?}, {code:?}, {mosaic}, {filter:?}) = {built:?} fiel durch check_folder_name"
            );
        }

        // Ohne brauchbaren Text entsteht genau `Projekt`.
        assert_eq!(folder_name(None, "", false, None), "Projekt");
        assert_eq!(folder_name(Some("🌌✨"), "???///", false, None), "Projekt");
        assert_eq!(folder_name(Some("---"), "___", false, None), "Projekt");
    }
}
