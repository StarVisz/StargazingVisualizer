//! Was die Nacht-Statistik braucht: Himmel bei einer Einzelaufnahme, Dämmerungszeiten, Höhenkurven.

use crate::coords::{
    altitude_with_gst, angular_separation, nutation, precess_from_j2000_with_nutation,
    sidereal_time_with_nutation,
};
use crate::moon::{moon_illumination_from, moon_state, moon_topocentric_with_gst};
use crate::sun::sun_apparent;
use crate::time::{julian_centuries_tt, julian_day, parse_date_midnight_ms};
use crate::{Equatorial, Site};
use serde::Serialize;

const SUN_HORIZON_DEG: f64 = -0.833;
const CIVIL_TWILIGHT_DEG: f64 = -6.0;
const NAUTICAL_TWILIGHT_DEG: f64 = -12.0;
const ASTRONOMICAL_TWILIGHT_DEG: f64 = -18.0;

const MAX_CURVE_POINTS: usize = 2_000;
/// Zeitgrenze (±10¹⁵ ms ≈ ±31.688 Jahre), ab der `curve` leer bleibt und Überläufe ausgeschlossen sind.
const MAX_TIME_MS: i64 = 1_000_000_000_000_000;

/// Himmel zum Zeitpunkt einer Einzelaufnahme.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkyAt {
    /// Beleuchteter Anteil des Mondes, 0 bis 1.
    pub moon_illumination: f64,
    pub moon_waxing: bool,
    /// Winkelabstand Mond–Objekt in Grad. Mit Ort topozentrisch, ohne Ort geozentrisch.
    pub moon_separation: f64,
    /// Geometrische Höhen in Grad, nur mit Ort. Der Mond topozentrisch.
    pub moon_altitude: Option<f64>,
    pub target_altitude: Option<f64>,
    pub sun_altitude: Option<f64>,
}

/// Himmel bei einer Aufnahme. `target` in J2000 wie `RA`/`DEC` im FITS-Kopf, `unix_ms` in ms seit 1970 (UTC).
///
/// Rechnet Sonne, Mond und Präzession je Aufruf genau einmal. Muss im Release-Build unter 20 µs bleiben, weil die
/// Statistik ihn für rund 20.000 Aufnahmen aufruft.
pub fn sky_at(target: Equatorial, unix_ms: i64, site: Option<Site>) -> SkyAt {
    let jd_ut = julian_day(unix_ms);
    let t_tt = julian_centuries_tt(jd_ut);
    let nut = nutation(t_tt);

    let sun = sun_apparent(t_tt);
    let moon = moon_state(t_tt, &nut);
    let (moon_illumination, moon_waxing) = moon_illumination_from(&sun, &moon);
    let target_date = precess_from_j2000_with_nutation(target, t_tt, &nut);

    if let Some(site) = site {
        let gst = sidereal_time_with_nutation(jd_ut, &nut);
        let moon_topo = moon_topocentric_with_gst(&moon.position, gst, site);
        SkyAt {
            moon_illumination,
            moon_waxing,
            moon_separation: angular_separation(moon_topo, target_date),
            moon_altitude: Some(altitude_with_gst(moon_topo, gst, site)),
            target_altitude: Some(altitude_with_gst(target_date, gst, site)),
            sun_altitude: Some(altitude_with_gst(sun.equatorial, gst, site)),
        }
    } else {
        SkyAt {
            moon_illumination,
            moon_waxing,
            moon_separation: angular_separation(moon.position.equatorial, target_date),
            moon_altitude: None,
            target_altitude: None,
            sun_altitude: None,
        }
    }
}

/// Wie dunkel es ist, nach der Höhe der Sonnenmitte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Darkness {
    /// Ab −0,833°.
    Day,
    /// −6° bis unter −0,833°.
    Civil,
    /// −12° bis unter −6°.
    Nautical,
    /// −18° bis unter −12°.
    Astronomical,
    /// Unter −18°: echte Nacht.
    Dark,
}

/// Einordnung nach der Sonnenhöhe in Grad. Grenzwerte gehören zur helleren Stufe (genau −18° ist `Astronomical`).
/// NaN zählt als `Day`.
pub fn darkness(sun_altitude: f64) -> Darkness {
    if sun_altitude.is_nan() || sun_altitude >= SUN_HORIZON_DEG {
        Darkness::Day
    } else if sun_altitude >= CIVIL_TWILIGHT_DEG {
        Darkness::Civil
    } else if sun_altitude >= NAUTICAL_TWILIGHT_DEG {
        Darkness::Nautical
    } else if sun_altitude >= ASTRONOMICAL_TWILIGHT_DEG {
        Darkness::Astronomical
    } else {
        Darkness::Dark
    }
}

/// Zeitpunkte einer Nacht in ms seit 1970. `None`, wenn das Ereignis in dieser Nacht nicht eintritt, zum Beispiel
/// keine astronomische Dunkelheit um die Sommersonnenwende in Mitteleuropa.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Twilight {
    /// Abends, Sonne sinkt durch −0,833°, −6°, −12°, −18°.
    pub sunset: Option<i64>,
    pub civil_dusk: Option<i64>,
    pub nautical_dusk: Option<i64>,
    pub astronomical_dusk: Option<i64>,
    /// Morgens, Sonne steigt durch −18°, −12°, −6°, −0,833°.
    pub astronomical_dawn: Option<i64>,
    pub nautical_dawn: Option<i64>,
    pub civil_dawn: Option<i64>,
    pub sunrise: Option<i64>,
}

fn sun_altitude_at(unix_ms: i64, site: Site) -> f64 {
    let jd_ut = julian_day(unix_ms);
    let t_tt = julian_centuries_tt(jd_ut);
    let nut = nutation(t_tt);
    let sun = sun_apparent(t_tt);
    let gst = sidereal_time_with_nutation(jd_ut, &nut);
    altitude_with_gst(sun.equatorial, gst, site)
}

fn bisect_crossing(mut lo: i64, mut hi: i64, threshold: f64, descending: bool, site: Site) -> i64 {
    while hi - lo >= 1_000 {
        let mid = lo + (hi - lo) / 2;
        let diff = sun_altitude_at(mid, site) - threshold;
        let mid_on_left = if descending { diff >= 0.0 } else { diff <= 0.0 };
        if mid_on_left {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo + (hi - lo) / 2
}

/// Dämmerung der Nacht, die am Abend des Datums `night` beginnt (`JJJJ-MM-TT`, wie `light.night` im Index).
///
/// Gesucht wird 24 Stunden lang ab 12 Uhr mittlerer Ortszeit dieses Tages, also ab 12:00 UTC minus Länge · 240 s.
/// Abendereignisse sind Durchgänge nach unten, Morgenereignisse nach oben; gibt es mehrere, gilt der erste.
/// Genauigkeit der Zeiten: besser als 1 Minute. Ungültiges Datum: `None`.
pub fn twilight(night: &str, site: Site) -> Option<Twilight> {
    let site = Site::new(site.latitude, site.longitude)?;
    let midnight_ms = parse_date_midnight_ms(night)?;

    // 12:00 mittlerer Ortszeit = 12:00 UTC minus Länge · 240 s (Ost positiv).
    let noon_utc_ms = midnight_ms + 12 * 3_600 * 1_000;
    let offset_ms = (site.longitude * 240_000.0).round() as i64;
    let start_ms = noon_utc_ms - offset_ms;

    const STEP_MS: i64 = 10 * 60 * 1_000;
    const STEPS: i64 = 144;

    let mut result = Twilight::default();
    let mut prev_ms = start_ms;
    let mut prev_alt = sun_altitude_at(prev_ms, site);

    for step in 1..=STEPS {
        let curr_ms = start_ms + step * STEP_MS;
        let curr_alt = sun_altitude_at(curr_ms, site);

        let checks = [
            (SUN_HORIZON_DEG, &mut result.sunset, &mut result.sunrise),
            (CIVIL_TWILIGHT_DEG, &mut result.civil_dusk, &mut result.civil_dawn),
            (NAUTICAL_TWILIGHT_DEG, &mut result.nautical_dusk, &mut result.nautical_dawn),
            (ASTRONOMICAL_TWILIGHT_DEG, &mut result.astronomical_dusk, &mut result.astronomical_dawn),
        ];

        for (threshold, dusk, dawn) in checks {
            let d0 = prev_alt - threshold;
            let d1 = curr_alt - threshold;
            if dusk.is_none() && d0 >= 0.0 && d1 < 0.0 {
                *dusk = Some(bisect_crossing(prev_ms, curr_ms, threshold, true, site));
            }
            if dawn.is_none() && d0 <= 0.0 && d1 > 0.0 {
                *dawn = Some(bisect_crossing(prev_ms, curr_ms, threshold, false, site));
            }
        }

        prev_ms = curr_ms;
        prev_alt = curr_alt;
    }

    Some(result)
}

/// Ein Punkt einer Höhenkurve.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CurvePoint {
    pub unix_ms: i64,
    pub sun_altitude: f64,
    /// Topozentrisch.
    pub moon_altitude: f64,
    pub target_altitude: f64,
}

fn curve_point_at(target: Equatorial, site: Site, unix_ms: i64) -> CurvePoint {
    let jd_ut = julian_day(unix_ms);
    let t_tt = julian_centuries_tt(jd_ut);
    let nut = nutation(t_tt);
    let gst = sidereal_time_with_nutation(jd_ut, &nut);

    let sun = sun_apparent(t_tt);
    let moon = moon_state(t_tt, &nut);
    let moon_topo = moon_topocentric_with_gst(&moon.position, gst, site);
    let target_date = precess_from_j2000_with_nutation(target, t_tt, &nut);

    CurvePoint {
        unix_ms,
        sun_altitude: altitude_with_gst(sun.equatorial, gst, site),
        moon_altitude: altitude_with_gst(moon_topo, gst, site),
        target_altitude: altitude_with_gst(target_date, gst, site),
    }
}

/// Höhen von Sonne, Mond und Objekt (`target` in J2000) von `from_ms` bis einschließlich `to_ms` im Abstand
/// `step_ms`. Ergäbe das mehr als 2.000 Punkte, wird der Abstand so vergrößert, dass es 2.000 sind. Der letzte Punkt
/// liegt immer genau auf `to_ms`. Leere Liste bei `from_ms > to_ms` oder `step_ms <= 0`.
pub fn curve(target: Equatorial, site: Site, from_ms: i64, to_ms: i64, step_ms: i64) -> Vec<CurvePoint> {
    if from_ms > to_ms
        || step_ms <= 0
        || !(-MAX_TIME_MS..=MAX_TIME_MS).contains(&from_ms)
        || !(-MAX_TIME_MS..=MAX_TIME_MS).contains(&to_ms)
    {
        return Vec::new();
    }

    if from_ms == to_ms {
        return vec![curve_point_at(target, site, from_ms)];
    }

    let span = (to_ms - from_ms) as u64;
    let step = step_ms as u64;
    let intervals = span.div_ceil(step);
    let count = intervals.saturating_add(1).min(MAX_CURVE_POINTS as u64) as usize;

    let denom = (count - 1) as i128;
    let span_i128 = i128::from(to_ms - from_ms);
    let mut points = Vec::with_capacity(count);
    for i in 0..count {
        let unix_ms =
            if i == count - 1 { to_ms } else { from_ms + ((span_i128 * (i as i128)) / denom) as i64 };
        points.push(curve_point_at(target, site, unix_ms));
    }
    points
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_utc;

    #[test]
    fn darkness_grenzen() {
        assert_eq!(darkness(f64::NAN), Darkness::Day);
        assert_eq!(darkness(10.0), Darkness::Day);
        assert_eq!(darkness(-0.832), Darkness::Day);
        assert_eq!(darkness(-0.833), Darkness::Day);
        assert_eq!(darkness(-0.834), Darkness::Civil);

        assert_eq!(darkness(-5.999), Darkness::Civil);
        assert_eq!(darkness(-6.0), Darkness::Civil);
        assert_eq!(darkness(-6.001), Darkness::Nautical);

        assert_eq!(darkness(-11.999), Darkness::Nautical);
        assert_eq!(darkness(-12.0), Darkness::Nautical);
        assert_eq!(darkness(-12.001), Darkness::Astronomical);

        assert_eq!(darkness(-17.999), Darkness::Astronomical);
        assert_eq!(darkness(-18.0), Darkness::Astronomical);
        assert_eq!(darkness(-18.001), Darkness::Dark);
        assert_eq!(darkness(-60.0), Darkness::Dark);
    }

    #[test]
    fn curve_verhalten_und_grenzen() {
        let target = Equatorial { ra: 344.500_005, dec: 62.787_778 };
        let site = Site::new(50.0, 10.0).unwrap();
        let from = parse_utc("2026-12-06T18:00:00Z").unwrap();
        let to = parse_utc("2026-12-06T20:00:00Z").unwrap();

        // 2 Stunden in 10-Minuten-Schritten -> 13 Punkte.
        let pts = curve(target, site, from, to, 10 * 60 * 1_000);
        assert_eq!(pts.len(), 13);
        assert_eq!(pts.first().unwrap().unix_ms, from);
        assert_eq!(pts.last().unwrap().unix_ms, to);

        // Nicht glatt teilbares Intervall: letzter Punkt genau auf to_ms.
        let uneven = curve(target, site, from, from + 1_000, 400);
        assert_eq!(uneven.len(), 4);
        assert_eq!(uneven.first().unwrap().unix_ms, from);
        assert_eq!(uneven.last().unwrap().unix_ms, from + 1_000);

        // Einzelpunkt.
        let single = curve(target, site, from, from, 60_000);
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].unix_ms, from);

        // Begrenzung auf 2.000 Punkte.
        let capped = curve(target, site, from, to, 1_000);
        assert_eq!(capped.len(), 2_000);
        assert_eq!(capped.first().unwrap().unix_ms, from);
        assert_eq!(capped.last().unwrap().unix_ms, to);
        assert!(capped.windows(2).all(|w| w[0].unix_ms < w[1].unix_ms));

        // Falsche Reihenfolge, ungültiger Schritt, riesige Zeiten -> leer.
        assert!(curve(target, site, to, from, 60_000).is_empty());
        assert!(curve(target, site, from, to, 0).is_empty());
        assert!(curve(target, site, from, to, -1_000).is_empty());
        assert!(curve(target, site, i64::MIN, i64::MAX, 1_000).is_empty());
        assert!(curve(target, site, 2_000_000_000_000_000, 2_000_000_000_001_000, 100).is_empty());
    }

    #[test]
    fn twilight_polartag_und_ungueltig() {
        let polar = Site::new(71.0, 10.0).unwrap();
        let tw = twilight("2026-06-21", polar).unwrap();
        assert_eq!(tw, Twilight::default());

        let site = Site::new(50.0, 10.0).unwrap();
        assert!(twilight("", site).is_none());
        assert!(twilight("2026-02-30", site).is_none());
        assert!(twilight("2026-12-06T12:00:00Z", site).is_none());
        assert!(twilight("2026-12-06", Site { latitude: f64::NAN, longitude: 10.0 }).is_none());
    }

    #[test]
    fn sky_at_ohne_ort_keine_hoehen() {
        let target = Equatorial { ra: 344.500_005, dec: 62.787_778 };
        let t = parse_utc("2026-12-06T21:00:00Z").unwrap();
        let sky = sky_at(target, t, None);
        assert!(sky.moon_altitude.is_none());
        assert!(sky.target_altitude.is_none());
        assert!(sky.sun_altitude.is_none());
        assert!((0.0..=1.0).contains(&sky.moon_illumination));
        assert!((0.0..=180.0).contains(&sky.moon_separation));
    }
}
