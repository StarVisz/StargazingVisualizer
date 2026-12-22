//! Zeitpunkte: Text aus dem FITS-Kopf und Julianisches Datum.

/// Unterschied TT − UT in Sekunden. Für 2015 bis 2035 genügt ein fester Wert, der Fehler bleibt unter 3 s.
pub(crate) const DELTA_T_SECONDS: f64 = 69.2;

/// Julianisches Datum von 1970-01-01T00:00:00Z.
pub(crate) const UNIX_EPOCH_JD: f64 = 2_440_587.5;

/// Julianisches Datum von J2000.0 (2000-01-01T12:00:00 TT).
pub(crate) const J2000_JD: f64 = 2_451_545.0;

pub(crate) const DAYS_PER_CENTURY: f64 = 36_525.0;
pub(crate) const SECONDS_PER_DAY: f64 = 86_400.0;
pub(crate) const MS_PER_DAY: f64 = 86_400_000.0;
pub(crate) const MS_PER_DAY_I64: i64 = 86_400_000;

/// Zeitpunkt aus einem `DATE-OBS` (immer UTC) in ms seit 1970.
///
/// Erlaubt sind `2026-12-06T19:59:39.372914` (beliebig viele Nachkommastellen, auf ms abgeschnitten), dasselbe mit
/// `Z` am Ende, ohne Sekundenbruchteil, ohne Sekunden (`2026-12-06T19:59`), mit Leerzeichen statt `T` und ein reines
/// Datum `2026-12-06` (dann 0 Uhr). Führende und folgende Leerzeichen werden ignoriert.
///
/// `None` bei allem anderen: leerer Text, Monat 13, 30. Februar, Stunde 24, Zeitzonen wie `+01:00`, Jahre vor 1000
/// oder nach 3000.
pub fn parse_utc(text: &str) -> Option<i64> {
    let bytes = text.trim().as_bytes();
    if bytes.len() < 10 {
        return None;
    }
    let (year, month, day) = parse_ymd(&bytes[..10])?;
    let days = days_from_civil(year, month, day);

    if bytes.len() == 10 {
        return Some(days * MS_PER_DAY_I64);
    }

    let sep = bytes[10];
    if sep != b'T' && sep != b' ' {
        return None;
    }

    let rest = &bytes[11..];
    let time = rest.strip_suffix(b"Z").unwrap_or(rest);
    if time.len() < 5 || time[2] != b':' {
        return None;
    }

    let hour = parse_u32_digits(&time[0..2])?;
    let minute = parse_u32_digits(&time[3..5])?;
    if hour > 23 || minute > 59 {
        return None;
    }

    let (second, millis) = if time.len() == 5 {
        (0, 0)
    } else {
        let after_hm = time[5..].strip_prefix(b":")?;
        if after_hm.len() < 2 {
            return None;
        }
        let sec = parse_u32_digits(&after_hm[..2])?;
        if sec > 59 {
            return None;
        }
        let after_sec = &after_hm[2..];
        if after_sec.is_empty() {
            (sec, 0)
        } else {
            let frac = after_sec.strip_prefix(b".")?;
            if frac.is_empty() || !frac.iter().all(u8::is_ascii_digit) {
                return None;
            }
            // Auf Millisekunden abschneiden, nicht runden.
            let d0 = u32::from(frac[0] - b'0');
            let d1 = frac.get(1).map_or(0, |&b| u32::from(b - b'0'));
            let d2 = frac.get(2).map_or(0, |&b| u32::from(b - b'0'));
            (sec, d0 * 100 + d1 * 10 + d2)
        }
    };

    let total_secs = days * 86_400 + i64::from(hour) * 3_600 + i64::from(minute) * 60 + i64::from(second);
    Some(total_secs * 1_000 + i64::from(millis))
}

/// Parst ein reines Datum `JJJJ-MM-TT` (ohne Uhrzeit) als 00:00 UTC in ms seit 1970.
pub(crate) fn parse_date_midnight_ms(text: &str) -> Option<i64> {
    let (year, month, day) = parse_ymd(text.trim().as_bytes())?;
    Some(days_from_civil(year, month, day) * MS_PER_DAY_I64)
}

/// Julianisches Datum (UT) zu einem Zeitpunkt in ms seit 1970. `julian_day(0)` ist 2.440.587,5.
pub fn julian_day(unix_ms: i64) -> f64 {
    UNIX_EPOCH_JD + (unix_ms as f64) / MS_PER_DAY
}

/// Julianische Jahrhunderte seit J2000.0 in Terrestrischer Zeit (TT = UT + ΔT).
pub(crate) fn julian_centuries_tt(jd_ut: f64) -> f64 {
    let jd_tt = jd_ut + DELTA_T_SECONDS / SECONDS_PER_DAY;
    (jd_tt - J2000_JD) / DAYS_PER_CENTURY
}

fn parse_u32_digits(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() {
        return None;
    }
    let mut value: u32 = 0;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(u32::from(b - b'0'))?;
    }
    Some(value)
}

fn is_leap_year(year: u32) -> bool {
    (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400)
}

fn days_in_month(year: u32, month: u32) -> Option<u32> {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Some(31),
        4 | 6 | 9 | 11 => Some(30),
        2 => Some(if is_leap_year(year) { 29 } else { 28 }),
        _ => None,
    }
}

fn parse_ymd(bytes: &[u8]) -> Option<(u32, u32, u32)> {
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year = parse_u32_digits(&bytes[0..4])?;
    let month = parse_u32_digits(&bytes[5..7])?;
    let day = parse_u32_digits(&bytes[8..10])?;
    if !(1000..=3000).contains(&year) {
        return None;
    }
    let max_day = days_in_month(year, month)?;
    if day == 0 || day > max_day {
        return None;
    }
    Some((year, month, day))
}

/// Tage seit 1970-01-01 im proleptischen Gregorianischen Kalender (Algorithmus nach Hinnant).
fn days_from_civil(year: u32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_utc_erlaubte_formen() {
        assert_eq!(parse_utc("2026-12-06T19:59:39.372914"), Some(1_796_587_179_372));
        assert_eq!(parse_utc("2026-12-06T19:59:39.372914Z"), Some(1_796_587_179_372));
        assert_eq!(parse_utc("  2026-12-06 19:59:39.372  "), Some(1_796_587_179_372));
        assert_eq!(parse_utc("2026-12-06T19:59:39"), Some(1_796_587_179_000));
        assert_eq!(parse_utc("2026-12-06T19:59:39Z"), Some(1_796_587_179_000));
        assert_eq!(parse_utc("2026-12-06T19:59"), Some(1_796_587_140_000));
        assert_eq!(parse_utc("2026-12-06 19:59Z"), Some(1_796_587_140_000));
        assert_eq!(parse_utc("2026-12-06"), Some(1_796_515_200_000));
        assert_eq!(parse_utc("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_utc("1970-01-01T00:00:00.5"), Some(500));
        assert_eq!(parse_utc("1970-01-01T00:00:00.05"), Some(50));
        assert_eq!(parse_utc("1970-01-01T00:00:00.999999"), Some(999));
        assert_eq!(parse_utc("1969-12-31"), Some(-86_400_000));
        assert!(parse_utc("2024-02-29").is_some());
        assert!(parse_utc("2000-02-29").is_some());
        assert!(parse_utc("1000-01-01").is_some());
        assert!(parse_utc("3000-12-31T23:59:59.999Z").is_some());
    }

    #[test]
    fn parse_utc_ungueltige_eingaben() {
        for bad in [
            "",
            "   ",
            "gestern",
            "2026-13-01",
            "2026-00-01",
            "2026-01-00",
            "2026-02-29",
            "2026-02-30",
            "1900-02-29",
            "2026-12-06T24:00:00",
            "2026-12-06T19:60:00",
            "2026-12-06T19:59:60",
            "2026-12-06T19:59:39+01:00",
            "2026-12-06T19:59:39.123+01:00",
            "2026-12-06T19:59:39.",
            "2026-12-06T19:59:39ZZ",
            "2026-12-06Z",
            "0999-12-31",
            "3001-01-01",
            "2026-12-06T19:59.5",
        ] {
            assert_eq!(parse_utc(bad), None, "erwartete None fuer {bad:?}");
        }
    }

    #[test]
    fn parse_date_midnight_nur_datum() {
        assert_eq!(parse_date_midnight_ms("2026-12-06"), Some(1_796_515_200_000));
        assert_eq!(parse_date_midnight_ms("2026-12-06T00:00:00Z"), None);
        assert_eq!(parse_date_midnight_ms("2026-02-29"), None);
    }

    #[test]
    fn julian_day_referenzen() {
        assert!((julian_day(0) - 2_440_587.5).abs() < 1e-12);
        let j2000_ms = parse_utc("2000-01-01T12:00:00Z").unwrap();
        assert!((julian_day(j2000_ms) - 2_451_545.0).abs() < 1e-12);
    }
}
