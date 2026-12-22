//! Prüfsummenliste und Erklärung im Archivordner (Regel 7). Das Archiv bleibt so auch ohne die App verständlich und
//! prüfbar: `b3sum --check _Pruefsummen-<Auftrag>.b3` im Ordner.

use crate::ArchiveError;
use crate::fs::Hash;
use crate::journal::JobId;
use std::fmt::Write as _;

/// Kennzeichen eines Auftrags in Dateinamen: Nummer und Anlegezeit (UTC), z. B. `7-20261212-143000`. Die Zeit macht
/// den Namen eindeutig, auch wenn nach dem Zurückspielen einer Sicherung eine Nummer ein zweites Mal vergeben wird.
pub fn job_tag(job: JobId, created_ms: i64) -> String {
    let seconds = i128::from(created_ms).div_euclid(1_000);
    let (year, month, day) = civil_from_days(seconds.div_euclid(86_400));
    let of_day = seconds.rem_euclid(86_400);
    let (hour, minute, second) = (of_day / 3_600, of_day % 3_600 / 60, of_day % 60);
    format!("{job}-{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}")
}

/// Name der Prüfsummenliste eines Auftrags, z. B. `_Pruefsummen-7-20261212-143000.b3`.
pub fn checksum_file_name(job: JobId, created_ms: i64) -> String {
    format!("_Pruefsummen-{}.b3", job_tag(job, created_ms))
}

/// Name der Erklärung eines Auftrags, z. B. `_Archiv-7-20261212-143000.txt`.
pub fn readme_file_name(job: JobId, created_ms: i64) -> String {
    format!("_Archiv-{}.txt", job_tag(job, created_ms))
}

/// `true` für Dateien, die die App selbst ins Archiv schreibt (`_Pruefsummen-<Kennzeichen>.b3`,
/// `_Archiv-<Kennzeichen>.txt`, auch in der älteren Form nur mit Nummer, ohne Beachtung der Groß-/Kleinschreibung).
/// Dazu die Zwischenstände beim Austauschen einer Liste (`….b3.neu`, `….b3.alt`, siehe `lists`). Sie werden nie
/// mitkopiert oder mitverschoben.
pub fn is_own_file(file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    let lower = [crate::lists::NEW_SUFFIX, crate::lists::OLD_SUFFIX]
        .iter()
        .find_map(|suffix| lower.strip_suffix(suffix).filter(|name| name.ends_with(".b3")))
        .unwrap_or(&lower);
    let tag = lower
        .strip_prefix("_pruefsummen-")
        .and_then(|rest| rest.strip_suffix(".b3"))
        .or_else(|| lower.strip_prefix("_archiv-").and_then(|rest| rest.strip_suffix(".txt")));
    let digits = |part: &str, len: Option<usize>| {
        !part.is_empty() && len.is_none_or(|len| part.len() == len) && part.bytes().all(|b| b.is_ascii_digit())
    };
    tag.is_some_and(|tag| match tag.split('-').collect::<Vec<_>>().as_slice() {
        [job] => digits(job, None),
        [job, date, time] => digits(job, None) && digits(date, Some(8)) && digits(time, Some(6)),
        _ => false,
    })
}

/// Liste im Format von `b3sum`: je Datei eine Zeile `<64 Hexzeichen><zwei Leerzeichen><Pfad>\n`, Pfad relativ
/// zum Ordner mit `/` als Trennzeichen, Reihenfolge wie übergeben. Enthält ein Pfad `\` oder einen Zeilenumbruch,
/// beginnt die Zeile mit `\`, und im Pfad stehen `\\` bzw. `\n` (wie bei `b3sum` und `md5sum`).
pub fn checksum_text(entries: &[(String, Hash)]) -> String {
    let mut out = String::new();
    for (path, hash) in entries {
        let needs_escape = path.contains(['\\', '\n', '\r']);
        if needs_escape {
            out.push('\\');
        }
        out.push_str(&hash.to_hex());
        out.push_str("  ");
        if needs_escape {
            for ch in path.chars() {
                match ch {
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    other => out.push(other),
                }
            }
        } else {
            out.push_str(path);
        }
        out.push('\n');
    }
    out
}

/// Liest eine Liste wie von [`checksum_text`] oder von `b3sum` erzeugt (auch mit `\r\n`). Leere Zeilen am Ende sind
/// erlaubt, jede andere fehlerhafte Zeile ergibt `Invalid` mit Zeilennummer.
pub fn parse_checksums(text: &str) -> Result<Vec<(String, Hash)>, ArchiveError> {
    let mut lines: Vec<&str> = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    while lines.last() == Some(&"") {
        lines.pop();
    }

    let mut entries = Vec::with_capacity(lines.len());
    for (index, line) in lines.into_iter().enumerate() {
        let line_no = index + 1;
        if line.is_empty() {
            return Err(ArchiveError::Invalid(format!(
                "Zeile {line_no}: unerwartete leere Zeile in der Prüfsummenliste"
            )));
        }
        let (escaped, rest) = match line.strip_prefix('\\') {
            Some(stripped) => (true, stripped),
            None => (false, line),
        };
        let Some(hash_str) = rest.get(..64) else {
            return Err(ArchiveError::Invalid(format!(
                "Zeile {line_no}: Prüfsumme hat nicht 64 Hexzeichen"
            )));
        };
        let Some(hash) = Hash::from_hex(hash_str) else {
            return Err(ArchiveError::Invalid(format!(
                "Zeile {line_no}: ungültige BLAKE3-Prüfsumme"
            )));
        };
        let Some(raw_path) = rest[64..].strip_prefix("  ") else {
            return Err(ArchiveError::Invalid(format!(
                "Zeile {line_no}: nach der Prüfsumme fehlen zwei Leerzeichen"
            )));
        };
        if raw_path.is_empty() {
            return Err(ArchiveError::Invalid(format!("Zeile {line_no}: Dateipfad fehlt")));
        }

        let path = if escaped {
            unescape_path(raw_path, line_no)?
        } else {
            raw_path.to_owned()
        };
        entries.push((path, hash));
    }
    Ok(entries)
}

fn unescape_path(raw: &str, line_no: usize) -> Result<String, ArchiveError> {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some(other) => {
                    return Err(ArchiveError::Invalid(format!(
                        "Zeile {line_no}: ungültige Escape-Folge '\\{other}'"
                    )));
                }
                None => {
                    return Err(ArchiveError::Invalid(format!(
                        "Zeile {line_no}: unvollständige Escape-Folge am Zeilenende"
                    )));
                }
            }
        } else {
            out.push(ch);
        }
    }
    Ok(out)
}

/// Angaben für die Erklärung.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadmeInfo {
    pub job: JobId,
    /// Anlegezeit des Auftrags (Teil der Dateinamen, siehe [`job_tag`]).
    pub created_ms: i64,
    /// Zeitpunkt in Millisekunden seit 1970, wird als UTC geschrieben (`12.12.2026, 14:30 UTC`).
    pub when_ms: i64,
    /// Woher die Dateien kamen, z. B. `E:\Astrofotos\Sichelnebel\lights`.
    pub source: String,
    pub files: u32,
    pub bytes: u64,
}

/// Deutsche Erklärung für Menschen: woher, wann, wie viele Dateien und Bytes (in GB mit zwei Nachkommastellen und
/// genau), dass jede Datei von dieser Platte zurückgelesen und mit BLAKE3 verglichen wurde, und wie man ohne die App
/// prüft. Zeilenende `\r\n`, damit der Windows-Editor sie sauber zeigt.
pub fn readme_text(info: &ReadmeInfo) -> String {
    let checksum_file = checksum_file_name(info.job, info.created_ms);
    let date = format_utc_datetime(info.when_ms);
    let gb = format_gb(info.bytes);
    let exact_bytes = format_grouped(info.bytes);

    let mut out = String::new();
    let _ = write!(
        out,
        "StargazingVisualizer – Archiv (Auftrag {})\r\n\
         \r\n\
         Erstellt am: {date}\r\n\
         Quelle:      {}\r\n\
         Dateien:     {}\r\n\
         Größe:       {gb} GB ({exact_bytes} Bytes)\r\n\
         \r\n\
         Jede Datei wurde nach dem Kopieren von dieser Platte zurückgelesen und mit BLAKE3 verglichen.\r\n\
         \r\n\
         Prüfung ohne die App (in diesem Ordner ausführen):\r\n\
         b3sum --check {checksum_file}\r\n",
        info.job, info.source, info.files,
    );
    out
}

/// Formatiert Millisekunden seit 1970-01-01 00:00 UTC als `TT.MM.JJJJ, HH:MM UTC`.
fn format_utc_datetime(when_ms: i64) -> String {
    let seconds = i128::from(when_ms).div_euclid(1_000);
    let days = seconds.div_euclid(86_400);
    let sec_of_day = seconds.rem_euclid(86_400) as u32;
    let hour = sec_of_day / 3_600;
    let minute = (sec_of_day % 3_600) / 60;
    let (year, month, day) = civil_from_days(days);
    format!("{day:02}.{month:02}.{year:04}, {hour:02}:{minute:02} UTC")
}

/// Wandelt Tage seit 1970-01-01 in `(Jahr, Monat, Tag)` des gregorianischen Kalenders um
/// (Algorithmus nach Howard Hinnant).
fn civil_from_days(days: i128) -> (i128, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = i128::from(yoe) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = if month <= 2 { y + 1 } else { y };
    (year, month, day)
}

/// 1 GB = 1024³ Bytes (wie im Windows-Explorer und in der Oberfläche), mit Komma und zwei Nachkommastellen.
pub(crate) fn format_gb(bytes: u64) -> String {
    let gb = bytes as f64 / (1u64 << 30) as f64;
    let raw = format!("{gb:.2}");
    match raw.split_once('.') {
        Some((whole, frac)) => {
            if let Ok(whole_num) = whole.parse::<u64>() {
                format!("{},{frac}", format_grouped(whole_num))
            } else {
                raw.replace('.', ",")
            }
        }
        None => raw,
    }
}

fn format_grouped(value: u64) -> String {
    let digits = value.to_string();
    let len = digits.len();
    let mut out = String::with_capacity(len + len / 3);
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (len - idx).is_multiple_of(3) {
            out.push('.');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_files_detected_case_insensitively() {
        assert!(is_own_file("_Pruefsummen-7.b3"));
        assert!(is_own_file("_archiv-12.TXT"));
        assert!(is_own_file("_PRUEFSUMMEN-0.B3"));
        assert!(is_own_file("_Archiv-999.txt"));
        assert!(is_own_file("_Pruefsummen-7-20261212-143000.b3"));
        assert!(is_own_file("_archiv-12-20261212-143000.TXT"));
        assert!(is_own_file("_Pruefsummen-7-20261212-143000.b3.neu"));
        assert!(is_own_file("_Pruefsummen-7-20261212-143000.b3.alt"));
        assert!(!is_own_file("_Archiv-7-20261212-143000.txt.neu"));
        assert!(!is_own_file("Light_1.fit.neu"));
        assert!(!is_own_file("_Pruefsummen-7-2026121-143000.b3"));
        assert!(!is_own_file("_Pruefsummen-7-20261212.b3"));
        assert!(!is_own_file("_Pruefsummen-7-20261212-1430x0.b3"));
        assert_eq!(job_tag(7, 1_797_085_800_000), "7-20261212-143000");
        assert_eq!(checksum_file_name(7, 1_797_085_800_000), "_Pruefsummen-7-20261212-143000.b3");
        assert_eq!(readme_file_name(7, 1_797_085_800_000), "_Archiv-7-20261212-143000.txt");

        assert!(!is_own_file("_Pruefsummen-.b3"));
        assert!(!is_own_file("_Pruefsummen-7.b3.part-3"));
        assert!(!is_own_file("Pruefsummen-7.b3"));
        assert!(!is_own_file("_Archiv-x.txt"));
        assert!(!is_own_file("_Archiv-.txt"));
        assert!(!is_own_file("_Archiv-7.b3"));
        assert!(!is_own_file("_Pruefsummen-7.txt"));
        assert!(!is_own_file("Light_001.fit"));
    }

    #[test]
    fn checksum_text_matches_b3sum_format_and_escapes() {
        let h1 = Hash::of(b"eins");
        let h2 = Hash::of(b"zwei");
        let entries = [
            ("Light_001.fit".to_string(), h1),
            ("sub/Light 2.fit".to_string(), h2),
        ];
        let expected = format!("{}  Light_001.fit\n{}  sub/Light 2.fit\n", h1.to_hex(), h2.to_hex());
        assert_eq!(checksum_text(&entries), expected);

        let escaped_entries = [
            (r"a\b".to_string(), h1),
            ("zeile1\nzeile2".to_string(), h2),
        ];
        let expected_escaped =
            format!("\\{}  a\\\\b\n\\{}  zeile1\\nzeile2\n", h1.to_hex(), h2.to_hex());
        assert_eq!(checksum_text(&escaped_entries), expected_escaped);
    }

    #[test]
    fn parse_checksums_roundtrip_and_variants() {
        let h1 = Hash::of(b"alpha");
        let h2 = Hash::of(b"beta");
        let h3 = Hash::of(b"gamma");
        let entries = [
            ("Light_001.fit".to_string(), h1),
            (r"ordner\mit\backslash.fit".to_string(), h2),
            ("mit\nzeilenumbruch.fit".to_string(), h3),
        ];
        let text = checksum_text(&entries);
        assert_eq!(parse_checksums(&text).unwrap(), entries);

        let crlf_upper = format!(
            "{}  Light_001.fit\r\n{}  sub/Light 2.fit\r\n\r\n",
            h1.to_hex().to_uppercase(),
            h2.to_hex().to_uppercase(),
        );
        assert_eq!(
            parse_checksums(&crlf_upper).unwrap(),
            [("Light_001.fit".to_string(), h1), ("sub/Light 2.fit".to_string(), h2)]
        );
        assert!(parse_checksums("").unwrap().is_empty());
        assert!(parse_checksums("\r\n\n").unwrap().is_empty());
    }

    #[test]
    fn parse_checksums_rejects_malformed_lines_with_line_number() {
        let h = Hash::of(b"daten").to_hex();

        let err_short = parse_checksums("abcd  Light.fit\n").unwrap_err();
        assert!(matches!(err_short, ArchiveError::Invalid(ref m) if m.contains("Zeile 1")));

        let err_one_space = parse_checksums(&format!("{h}  ok.fit\n{h} eins.fit\n")).unwrap_err();
        assert!(matches!(err_one_space, ArchiveError::Invalid(ref m) if m.contains("Zeile 2")));

        let err_empty_path = parse_checksums(&format!("{h}  \n")).unwrap_err();
        assert!(matches!(err_empty_path, ArchiveError::Invalid(ref m) if m.contains("Zeile 1")));

        let err_bad_escape = parse_checksums(&format!("\\{h}  a\\tb\n")).unwrap_err();
        assert!(matches!(err_bad_escape, ArchiveError::Invalid(ref m) if m.contains("Zeile 1")));

        let err_dangling = parse_checksums(&format!("\\{h}  abc\\\n")).unwrap_err();
        assert!(matches!(err_dangling, ArchiveError::Invalid(ref m) if m.contains("Zeile 1")));

        let err_mid_blank = parse_checksums(&format!("{h}  a.fit\n\n{h}  b.fit\n")).unwrap_err();
        assert!(matches!(err_mid_blank, ArchiveError::Invalid(ref m) if m.contains("Zeile 2")));

        let err_utf8 = parse_checksums("äöü  test.fit\n").unwrap_err();
        assert!(matches!(err_utf8, ArchiveError::Invalid(ref m) if m.contains("Zeile 1")));
    }

    #[test]
    fn readme_text_formats_date_size_and_crlf() {
        let info = ReadmeInfo {
            job: 7,
            created_ms: 1_797_085_800_000,
            when_ms: 1_797_085_800_000,
            source: r"E:\Astrofotos\Sichelnebel\lights".to_string(),
            files: 47,
            bytes: 1_610_612_736, // exakt 1,50 GB (1024^3)
        };
        let text = readme_text(&info);

        assert!(text.contains("Auftrag 7"));
        assert!(text.contains("12.12.2026, 14:30 UTC"));
        assert!(text.contains(r"E:\Astrofotos\Sichelnebel\lights"));
        assert!(text.contains("47"));
        assert!(text.contains("1,50 GB"));
        assert!(text.contains("1.610.612.736 Bytes"));
        assert!(text.contains("zurückgelesen") && text.contains("BLAKE3"));
        assert!(text.contains("b3sum --check _Pruefsummen-7-20261212-143000.b3"));

        // Nur \r\n, kein alleinstehendes \n.
        assert!(text.ends_with("\r\n"));
        assert!(!text.replace("\r\n", "").contains('\n'));
    }

    #[test]
    fn utc_date_handles_epoch_and_leap_day() {
        assert_eq!(format_utc_datetime(0), "01.01.1970, 00:00 UTC");
        // 2024-02-29 23:59:00 UTC = 19782 * 86400 + 23 * 3600 + 59 * 60 = 1_709_251_140 s
        assert_eq!(format_utc_datetime(1_709_251_140_000), "29.02.2024, 23:59 UTC");
        assert_eq!(format_grouped(0), "0");
        assert_eq!(format_grouped(999), "999");
        assert_eq!(format_grouped(1_000), "1.000");
        assert_eq!(format_grouped(1_234_567_890), "1.234.567.890");
    }
}
