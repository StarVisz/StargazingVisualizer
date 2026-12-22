//! Aufnahmezeitpunkt aus dem FITS-Kopf: DWARF schreibt Ortszeit am Ende der Belichtung, die App
//! speichert durchgehend UTC am Beginn der Belichtung (`JJJJ-MM-TTTHH:MM:SS.mmm`, ohne `Z`).

use astro_fits::Header;

const MS_PER_DAY: i64 = 86_400_000;
const MAX_EXPOSURE_S: f64 = 3_600.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TimeZone {
    Local,
    /// Versatz gegenüber UTC in Millisekunden (`+01:00` ist `+3_600_000`).
    FixedOffsetMs(i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DateTimeParts {
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
    millis: u32,
}

/// `DATE-OBS` als UTC am Beginn der Belichtung. Seestar und andere: unverändert wie im Kopf.
pub(crate) fn date_obs(header: &Header, exposure_s: Option<f64>) -> Option<String> {
    let raw = header.text("DATE-OBS")?;
    if !is_dwarf(header) {
        return Some(raw.to_owned());
    }
    Some(local_end_to_utc_start(raw, exposure_s, local_ms_to_utc_ms).unwrap_or_else(|| raw.to_owned()))
}

fn is_dwarf(header: &Header) -> bool {
    header.text("ORIGIN").is_some_and(|v| contains_ascii_ci(v, b"DWARF"))
        || header.text("TELESCOP").is_some_and(|v| starts_with_ascii_ci(v, b"DWARF"))
        || header.text("INSTRUME").is_some_and(|v| starts_with_ascii_ci(v, b"DWARF"))
}

fn contains_ascii_ci(haystack: &str, needle: &[u8]) -> bool {
    haystack.as_bytes().windows(needle.len()).any(|window| window.eq_ignore_ascii_case(needle))
}

fn starts_with_ascii_ci(text: &str, prefix: &[u8]) -> bool {
    text.as_bytes().get(..prefix.len()).is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

/// Grenze: In der doppelten Stunde bei der Umstellung auf Winterzeit nennt die Datei nicht, welche gemeint ist. Dann
/// gilt die Winterzeit, und Aufnahmen aus der ersten der beiden Stunden stehen eine Stunde zu spät da.
///
/// Rechnet eine Ortszeit am Ende der Belichtung in UTC am Beginn um. `to_utc` bekommt Ortszeit in ms seit 1970
/// (als wäre sie UTC) und liefert UTC in ms, damit Tests nicht von der Zeitzone des PCs abhängen.
fn local_end_to_utc_start(
    text: &str,
    exposure_s: Option<f64>,
    to_utc: impl Fn(i64) -> Option<i64>,
) -> Option<String> {
    let (wall_ms, tz) = parse_datetime(text)?;
    // Erst in UTC umrechnen und dann die Belichtung abziehen, damit eine Zeitumstellung während der
    // Belichtung keinen Sprung in der Ortszeit erzeugt.
    let utc_end_ms = match tz {
        TimeZone::Local => to_utc(wall_ms)?,
        TimeZone::FixedOffsetMs(offset_ms) => wall_ms.checked_sub(offset_ms)?,
    };
    let utc_start_ms = utc_end_ms.checked_sub(exposure_ms(exposure_s))?;
    format_utc_ms(utc_start_ms)
}

fn exposure_ms(exposure_s: Option<f64>) -> i64 {
    match exposure_s {
        Some(s) if s.is_finite() && (0.0..=MAX_EXPOSURE_S).contains(&s) => (s * 1_000.0).round() as i64,
        _ => 0,
    }
}

fn parse_datetime(text: &str) -> Option<(i64, TimeZone)> {
    let bytes = text.trim().as_bytes();
    if bytes.len() <= 10 {
        return None;
    }
    let (year, month, day) = parse_ymd(&bytes[..10])?;
    if !matches!(bytes[10], b'T' | b't' | b' ') {
        return None;
    }

    let rest = &bytes[11..];
    let (time_bytes, tz) =
        if let Some(without_z) = rest.strip_suffix(b"Z").or_else(|| rest.strip_suffix(b"z")) {
            (without_z, TimeZone::FixedOffsetMs(0))
        } else if let Some(sign_pos) = rest.iter().position(|&b| b == b'+' || b == b'-') {
            let offset_ms = parse_tz_offset(&rest[sign_pos..])?;
            (&rest[..sign_pos], TimeZone::FixedOffsetMs(offset_ms))
        } else {
            (rest, TimeZone::Local)
        };

    let (hour, minute, second, millis) = parse_hms(time_bytes)?;
    let wall_ms = compose_utc_ms(DateTimeParts {
        year: i32::try_from(year).ok()?,
        month,
        day,
        hour,
        minute,
        second,
        millis,
    })?;
    Some((wall_ms, tz))
}

fn parse_tz_offset(bytes: &[u8]) -> Option<i64> {
    let sign: i64 = match *bytes.first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let (hour_bytes, min_bytes) = match bytes.len() {
        6 if bytes[3] == b':' => (&bytes[1..3], &bytes[4..6]),
        5 => (&bytes[1..3], &bytes[3..5]),
        _ => return None,
    };
    let hours = parse_u32_digits(hour_bytes)?;
    let minutes = parse_u32_digits(min_bytes)?;
    if hours > 23 || minutes > 59 {
        return None;
    }
    let total_minutes = i64::from(hours).checked_mul(60)?.checked_add(i64::from(minutes))?;
    sign.checked_mul(total_minutes)?.checked_mul(60_000)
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
    if !(1..=max_day).contains(&day) {
        return None;
    }
    Some((year, month, day))
}

fn parse_hms(time: &[u8]) -> Option<(u32, u32, u32, u32)> {
    if time.len() < 5 || time[2] != b':' {
        return None;
    }
    let hour = parse_u32_digits(&time[0..2])?;
    let minute = parse_u32_digits(&time[3..5])?;
    if hour > 23 || minute > 59 {
        return None;
    }
    if time.len() == 5 {
        return Some((hour, minute, 0, 0));
    }

    let after_hm = time[5..].strip_prefix(b":")?;
    if after_hm.len() < 2 {
        return None;
    }
    let second = parse_u32_digits(&after_hm[..2])?;
    if second > 59 {
        return None;
    }

    let after_sec = &after_hm[2..];
    if after_sec.is_empty() {
        return Some((hour, minute, second, 0));
    }

    let frac = after_sec.strip_prefix(b".")?;
    if frac.is_empty() || !frac.iter().all(u8::is_ascii_digit) {
        return None;
    }
    // Auf Millisekunden abschneiden, wie in `astro_night::parse_utc`.
    let d0 = u32::from(frac[0] - b'0');
    let d1 = frac.get(1).map_or(0, |&b| u32::from(b - b'0'));
    let d2 = frac.get(2).map_or(0, |&b| u32::from(b - b'0'));
    Some((hour, minute, second, d0 * 100 + d1 * 10 + d2))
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

/// Datum `(Jahr, Monat, Tag)` aus Tagen seit 1970-01-01 (Algorithmus nach Hinnant).
fn civil_from_days(days: i64) -> Option<(i32, u32, u32)> {
    let z = days.checked_add(719_468)?;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe.checked_add(era.checked_mul(400)?)?;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y.checked_add(i64::from(m <= 2))?;
    let year = i32::try_from(year).ok()?;
    Some((year, m as u32, d as u32))
}

fn compose_utc_ms(parts: DateTimeParts) -> Option<i64> {
    let year = u32::try_from(parts.year).ok()?;
    let max_day = days_in_month(year, parts.month)?;
    if !(1..=max_day).contains(&parts.day)
        || parts.hour > 23
        || parts.minute > 59
        || parts.second > 59
        || parts.millis > 999
    {
        return None;
    }
    let days = days_from_civil(year, parts.month, parts.day);
    let tod_secs = i64::from(parts.hour) * 3_600 + i64::from(parts.minute) * 60 + i64::from(parts.second);
    let total_secs = days.checked_mul(86_400)?.checked_add(tod_secs)?;
    total_secs.checked_mul(1_000)?.checked_add(i64::from(parts.millis))
}

fn split_utc_ms(ms: i64) -> Option<DateTimeParts> {
    let days = ms.div_euclid(MS_PER_DAY);
    let tod_ms = ms.rem_euclid(MS_PER_DAY) as u32;
    let (year, month, day) = civil_from_days(days)?;
    let millis = tod_ms % 1_000;
    let tod_s = tod_ms / 1_000;
    let second = tod_s % 60;
    let tod_m = tod_s / 60;
    let minute = tod_m % 60;
    let hour = tod_m / 60;
    Some(DateTimeParts { year, month, day, hour, minute, second, millis })
}

fn format_utc_ms(ms: i64) -> Option<String> {
    let p = split_utc_ms(ms)?;
    if !(0..=9999).contains(&p.year) {
        return None;
    }
    Some(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}",
        p.year, p.month, p.day, p.hour, p.minute, p.second, p.millis
    ))
}

#[cfg(windows)]
fn local_ms_to_utc_ms(local_ms: i64) -> Option<i64> {
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::System::Time::TzSpecificLocalTimeToSystemTimeEx;

    let parts = split_utc_ms(local_ms)?;
    let year_u16 = u16::try_from(parts.year).ok()?;
    if year_u16 < 1601 {
        return None;
    }
    let local = SYSTEMTIME {
        wYear: year_u16,
        wMonth: parts.month as u16,
        wDayOfWeek: 0,
        wDay: parts.day as u16,
        wHour: parts.hour as u16,
        wMinute: parts.minute as u16,
        wSecond: parts.second as u16,
        wMilliseconds: parts.millis as u16,
    };
    let mut utc = SYSTEMTIME::default();
    // SAFETY: `local` und `utc` sind gültige `SYSTEMTIME`-Werte auf dem Stack; `None` wählt die
    // aktuelle Windows-Zeitzone samt Sommerzeitregel des Aufnahmedatums.
    unsafe {
        TzSpecificLocalTimeToSystemTimeEx(None, &raw const local, &raw mut utc).ok()?;
    }
    compose_utc_ms(DateTimeParts {
        year: i32::from(utc.wYear),
        month: u32::from(utc.wMonth),
        day: u32::from(utc.wDay),
        hour: u32::from(utc.wHour),
        minute: u32::from(utc.wMinute),
        second: u32::from(utc.wSecond),
        millis: u32::from(utc.wMilliseconds),
    })
}

#[cfg(not(windows))]
fn local_ms_to_utc_ms(local_ms: i64) -> Option<i64> {
    Some(local_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR_MS: i64 = 3_600_000;

    fn fixed_offset(offset_ms: i64) -> impl Fn(i64) -> Option<i64> {
        move |local_ms| local_ms.checked_sub(offset_ms)
    }

    fn make_header(text_cards: &[(&str, &str)]) -> Header {
        let mut bytes = Vec::with_capacity(2880);
        let push_card = |buf: &mut Vec<u8>, raw: &str| {
            let mut card = [b' '; 80];
            let src = raw.as_bytes();
            let len = src.len().min(80);
            card[..len].copy_from_slice(&src[..len]);
            buf.extend_from_slice(&card);
        };
        push_card(&mut bytes, "SIMPLE  =                    T");
        for (key, value) in text_cards {
            let escaped = value.replace('\'', "''");
            push_card(&mut bytes, &format!("{key:<8}= '{escaped:<8}'"));
        }
        push_card(&mut bytes, "END");
        let rem = bytes.len() % 2880;
        if rem != 0 {
            bytes.resize(bytes.len() + (2880 - rem), b' ');
        }
        Header::parse(&bytes).expect("gültiger Test-FITS-Kopf")
    }

    #[test]
    fn winter_and_summer_convert_to_utc_start() {
        let winter = local_end_to_utc_start("2026-01-15T22:04:20.123", Some(15.0), fixed_offset(HOUR_MS));
        assert_eq!(winter.as_deref(), Some("2026-01-15T21:04:05.123"));

        let summer = local_end_to_utc_start("2026-07-15T23:04:20.123", Some(15.0), fixed_offset(2 * HOUR_MS));
        assert_eq!(summer.as_deref(), Some("2026-07-15T21:04:05.123"));

        // Varianten ohne Nachkommastellen, mit Leerzeichen und mit mehr als 3 Nachkommastellen.
        assert_eq!(
            local_end_to_utc_start("2026-01-15T22:04:20", Some(15.0), fixed_offset(HOUR_MS)).as_deref(),
            Some("2026-01-15T21:04:05.000")
        );
        assert_eq!(
            local_end_to_utc_start(" 2026-01-15 22:04:20.5 ", Some(0.5), fixed_offset(HOUR_MS)).as_deref(),
            Some("2026-01-15T21:04:20.000")
        );
        assert_eq!(
            local_end_to_utc_start("2026-01-15T22:04:20.123999", None, fixed_offset(HOUR_MS)).as_deref(),
            Some("2026-01-15T21:04:20.123")
        );
        assert_eq!(
            local_end_to_utc_start("2026-01-15T22:04", Some(15.0), fixed_offset(HOUR_MS)).as_deref(),
            Some("2026-01-15T21:03:45.000")
        );
    }

    #[test]
    fn exposure_crosses_midnight_leap_day_and_new_year() {
        // Über Mitternacht in UTC.
        assert_eq!(
            local_end_to_utc_start("2026-03-10T01:00:05.250", Some(15.0), fixed_offset(HOUR_MS)).as_deref(),
            Some("2026-03-09T23:59:50.250")
        );
        // Über den 29. Februar im Schaltjahr.
        assert_eq!(
            local_end_to_utc_start("2024-03-01T01:00:05.000", Some(15.0), fixed_offset(HOUR_MS)).as_deref(),
            Some("2024-02-29T23:59:50.000")
        );
        // Über den Jahreswechsel rückwärts.
        assert_eq!(
            local_end_to_utc_start("2026-01-01T01:00:05.000", Some(15.0), fixed_offset(HOUR_MS)).as_deref(),
            Some("2025-12-31T23:59:50.000")
        );
        assert_eq!(
            local_end_to_utc_start("2026-01-01T00:00:05.500", Some(15.0), fixed_offset(0)).as_deref(),
            Some("2025-12-31T23:59:50.500")
        );
        // Negativer Versatz über den Jahreswechsel vorwärts, Belichtung 15 s zurück.
        assert_eq!(
            local_end_to_utc_start("2025-12-31T20:00:10.000", Some(15.0), fixed_offset(-5 * HOUR_MS))
                .as_deref(),
            Some("2026-01-01T00:59:55.000")
        );
    }

    #[test]
    fn without_exposure_and_invalid_exposures() {
        assert_eq!(
            local_end_to_utc_start("2026-01-15T22:04:05.123", None, fixed_offset(HOUR_MS)).as_deref(),
            Some("2026-01-15T21:04:05.123")
        );
        assert_eq!(
            local_end_to_utc_start("2026-01-15T22:04:05.123", Some(0.0), fixed_offset(HOUR_MS)).as_deref(),
            Some("2026-01-15T21:04:05.123")
        );
        assert_eq!(
            local_end_to_utc_start("2026-01-15T22:04:05.123", Some(3_600.0), fixed_offset(HOUR_MS))
                .as_deref(),
            Some("2026-01-15T20:04:05.123")
        );

        for absurd in [-15.0, -0.001, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 3_600.1, 1e12] {
            assert_eq!(
                local_end_to_utc_start("2026-01-15T22:04:05.123", Some(absurd), fixed_offset(HOUR_MS))
                    .as_deref(),
                Some("2026-01-15T21:04:05.123"),
                "unsinnige Belichtung {absurd:?} darf nicht abgezogen werden"
            );
        }
    }

    #[test]
    fn explicit_timezone_replaces_local_and_subtracts_exposure() {
        // `to_utc` liefert None: beweist, dass eine angegebene Zeitzone Vorrang hat.
        let never = |_: i64| None;

        assert_eq!(
            local_end_to_utc_start("2026-01-15T21:04:20.123Z", Some(15.0), never).as_deref(),
            Some("2026-01-15T21:04:05.123")
        );
        assert_eq!(
            local_end_to_utc_start("2026-01-15t21:04:20.123z", Some(15.0), never).as_deref(),
            Some("2026-01-15T21:04:05.123")
        );
        assert_eq!(
            local_end_to_utc_start("2026-01-15T22:04:20.123+01:00", Some(15.0), never).as_deref(),
            Some("2026-01-15T21:04:05.123")
        );
        assert_eq!(
            local_end_to_utc_start("2026-01-15T16:04:20.123-05:00", Some(15.0), never).as_deref(),
            Some("2026-01-15T21:04:05.123")
        );
        assert_eq!(
            local_end_to_utc_start("2026-01-15T23:30:15.000-05:00", Some(15.0), never).as_deref(),
            Some("2026-01-16T04:30:00.000")
        );
        assert_eq!(
            local_end_to_utc_start("2026-01-15T02:34:20.000+05:30", Some(15.0), never).as_deref(),
            Some("2026-01-14T21:04:05.000")
        );
        assert_eq!(
            local_end_to_utc_start("2026-01-15T21:04:20.000-03:30", Some(15.0), never).as_deref(),
            Some("2026-01-16T00:34:05.000")
        );
        assert_eq!(
            local_end_to_utc_start("2026-01-15T22:04:20.123+0100", Some(15.0), never).as_deref(),
            Some("2026-01-15T21:04:05.123")
        );
        assert_eq!(
            local_end_to_utc_start("2026-01-15T22:04:20.123+01:00", None, never).as_deref(),
            Some("2026-01-15T21:04:20.123")
        );
    }

    #[test]
    fn date_only_empty_invalid_and_failed_to_utc_return_none() {
        for bad in [
            "",
            "   ",
            "gestern",
            "2026-01-15",
            "2026-01-15Z",
            "2026-01-15+01:00",
            "2026-02-29T21:00:00",
            "2026-13-01T21:00:00",
            "2026-01-00T21:00:00",
            "2026-01-15T24:00:00",
            "2026-01-15T21:60:00",
            "2026-01-15T21:00:60",
            "2026-01-15T21:00:00.",
            "2026-01-15T21:00:00ZZ",
            "2026-01-15T21:00:00+01:00Z",
            "2026-01-15T21:00:00+24:00",
            "2026-01-15T21:00:00+01:60",
            "2026-01-15T21:00:00+1:00",
            "2026-01-15T21:00:00+01",
            "0999-12-31T23:59:59",
            "3001-01-01T00:00:00",
        ] {
            assert_eq!(
                local_end_to_utc_start(bad, Some(15.0), fixed_offset(HOUR_MS)),
                None,
                "erwartete None für {bad:?}"
            );
        }

        assert_eq!(local_end_to_utc_start("2026-01-15T22:04:20.123", Some(15.0), |_| None), None);
        assert_eq!(local_end_to_utc_start("2026-01-15T22:04:20.123", Some(15.0), |_| Some(i64::MIN)), None);
        assert_eq!(local_end_to_utc_start("2026-01-15T22:04:20.123", Some(15.0), |_| Some(i64::MAX)), None);
    }

    #[test]
    fn header_detection_and_fallbacks() {
        let seestar = make_header(&[
            ("CREATOR", "ZWO Seestar S30 Pro"),
            ("TELESCOP", "Seestar S30 Pro"),
            ("INSTRUME", "Seestar S30 Pro"),
            ("DATE-OBS", "2026-12-06T19:59:39.372914"),
        ]);
        assert!(!is_dwarf(&seestar));
        assert_eq!(date_obs(&seestar, Some(20.0)).as_deref(), Some("2026-12-06T19:59:39.372914"));

        // TELESCOP muss mit DWARF beginnen, ORIGIN darf es irgendwo enthalten.
        let not_prefix =
            make_header(&[("TELESCOP", "Mein DWARF Nachbau"), ("DATE-OBS", "2026-01-15T21:04:20.123Z")]);
        assert!(!is_dwarf(&not_prefix));
        assert_eq!(date_obs(&not_prefix, Some(15.0)).as_deref(), Some("2026-01-15T21:04:20.123Z"));

        let draco = make_header(&[
            ("ORIGIN", "  dwarflab  "),
            ("TELESCOP", "Draco"),
            ("INSTRUME", "OV50Q40"),
            ("DATE-OBS", "2026-01-15T21:04:20.123Z"),
        ]);
        assert!(is_dwarf(&draco));
        assert_eq!(date_obs(&draco, Some(15.0)).as_deref(), Some("2026-01-15T21:04:05.123"));

        let dwarf3 = make_header(&[("TELESCOP", "  dwarfiii "), ("DATE-OBS", "2026-01-15T21:04:20Z")]);
        assert!(is_dwarf(&dwarf3));
        assert_eq!(date_obs(&dwarf3, Some(15.0)).as_deref(), Some("2026-01-15T21:04:05.000"));

        let dwarf_mini = make_header(&[("INSTRUME", "DWARF mini"), ("DATE-OBS", "2026-01-15T21:04:20Z")]);
        assert!(is_dwarf(&dwarf_mini));
        assert_eq!(date_obs(&dwarf_mini, None).as_deref(), Some("2026-01-15T21:04:20.000"));

        // Stapel aus DWARF-Aufnahmen: Siril 1.4.4 übernimmt DATE-OBS der ersten Aufnahme unverändert (gemessen am
        // 2026-12-22) und rechnet nicht in UTC um. Es bleibt also Ortszeit, auch wenn PROGRAM gesetzt ist.
        let stack = make_header(&[
            ("PROGRAM", "Siril 1.4.4"),
            ("TELESCOP", "DWARFIII"),
            ("ORIGIN", "DWARFLAB"),
            ("DATE-OBS", "2026-07-10T23:00:15.500000"),
        ]);
        assert!(is_dwarf(&stack));

        // Nicht lesbares DATE-OBS bleibt beim DWARF unverändert stehen.
        let date_only = make_header(&[("ORIGIN", "DWARFLAB"), ("DATE-OBS", "2026-01-15")]);
        assert_eq!(date_obs(&date_only, Some(15.0)).as_deref(), Some("2026-01-15"));

        let missing = make_header(&[("ORIGIN", "DWARFLAB")]);
        assert_eq!(date_obs(&missing, Some(15.0)), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_local_to_utc_is_within_valid_timezone_range() {
        for sample in ["2026-01-15T22:04:20.123", "2026-07-15T22:04:20.456"] {
            let (wall_ms, tz) = parse_datetime(sample).expect("gültiges Beispiel");
            assert_eq!(tz, TimeZone::Local);
            let utc_ms = local_ms_to_utc_ms(wall_ms).expect("Windows-Zeitzone");
            let offset_ms = wall_ms - utc_ms;
            assert!(offset_ms.unsigned_abs() <= 14 * 3_600_000, "Versatz zu groß: {offset_ms}");
            assert!(
                offset_ms.unsigned_abs().is_multiple_of(15 * 60_000),
                "Versatz kein Vielfaches von 15 min: {offset_ms}"
            );
        }

        let too_old = compose_utc_ms(DateTimeParts {
            year: 1600,
            month: 1,
            day: 1,
            hour: 12,
            minute: 0,
            second: 0,
            millis: 0,
        })
        .expect("Datum 1600");
        assert_eq!(local_ms_to_utc_ms(too_old), None);
    }
}
