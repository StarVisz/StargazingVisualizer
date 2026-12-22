//! Position der Sonne.

use crate::Equatorial;
use crate::coords::{mean_obliquity_deg, normalize_degrees};
use crate::time::julian_centuries_tt;

/// Scheinbare Sonnenposition samt ekliptikaler Länge und Entfernung (Meeus Kapitel 25).
#[derive(Debug, Clone, Copy)]
pub(crate) struct SunApparent {
    pub equatorial: Equatorial,
    pub apparent_lon_deg: f64,
    pub distance_au: f64,
}

/// Berechnet scheinbare Sonnenkoordinaten und Entfernung zu `t_tt` (Jahrhunderte TT ab J2000.0).
pub(crate) fn sun_apparent(t_tt: f64) -> SunApparent {
    // Geometrische mittlere Länge L₀ und mittlere Anomalie M (Formeln 25.2 und 25.3).
    let l0 = normalize_degrees(280.466_46 + t_tt * (36_000.769_83 + 0.000_303_2 * t_tt));
    let m = normalize_degrees(357.529_11 + t_tt * (35_999.050_29 - 0.000_153_7 * t_tt));
    // Exzentrizität der Erdbahn (Formel 25.4).
    let e = 0.016_708_634 - t_tt * (0.000_042_037 + 0.000_000_126_7 * t_tt);

    // Mittelpunktsgleichung C.
    let m_rad = m.to_radians();
    let c = (1.914_602 - t_tt * (0.004_817 + 0.000_014 * t_tt)) * m_rad.sin()
        + (0.019_993 - 0.000_101 * t_tt) * (2.0 * m_rad).sin()
        + 0.000_289 * (3.0 * m_rad).sin();

    let true_lon = l0 + c;
    let true_anom = m + c;

    // Entfernung Erde–Sonne in AE (Formel 25.5).
    let distance_au = (1.000_001_018 * (1.0 - e * e)) / (1.0 + e * true_anom.to_radians().cos());

    // Scheinbare Länge λ mit Nutation und Aberration sowie korrigierte Schiefe ε (Formel 25.8).
    let omega = normalize_degrees(125.04 - 1_934.136 * t_tt).to_radians();
    let (sin_om, cos_om) = omega.sin_cos();
    let apparent_lon_deg = normalize_degrees(true_lon - 0.005_69 - 0.004_78 * sin_om);
    let eps = mean_obliquity_deg(t_tt) + 0.002_56 * cos_om;

    // Umrechnung in äquatoriale Koordinaten (Formeln 25.6 und 25.7).
    let (sin_lam, cos_lam) = apparent_lon_deg.to_radians().sin_cos();
    let (sin_eps, cos_eps) = eps.to_radians().sin_cos();
    let ra = normalize_degrees((cos_eps * sin_lam).atan2(cos_lam).to_degrees());
    let dec = (sin_eps * sin_lam).clamp(-1.0, 1.0).asin().to_degrees();

    SunApparent { equatorial: Equatorial { ra, dec }, apparent_lon_deg, distance_au }
}

/// Scheinbare geozentrische Position der Sonne (Äquator und Äquinoktium des Datums) zum Julianischen Datum (UT).
///
/// Meeus Kapitel 25, Verfahren mit geringerer Genauigkeit (etwa 0,01°), einschließlich Nutation und Aberration wie
/// dort beschrieben. Intern wird mit TT = UT + 69,2 s gerechnet.
/// Beispiel 25.a: 1992-10-13 0h TD ergibt RA 198,380 83°, Dec −7,785 07°.
pub fn sun_position(jd_ut: f64) -> Equatorial {
    sun_apparent(julian_centuries_tt(jd_ut)).equatorial
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::{DELTA_T_SECONDS, SECONDS_PER_DAY};
    use crate::{julian_day, parse_utc};

    #[test]
    fn meeus_beispiel_25a() {
        // 1992-10-13 0h TD → ΔT abziehen für Aufruf in UT.
        let jd_td = julian_day(parse_utc("1992-10-13T00:00:00Z").unwrap());
        let jd_ut = jd_td - DELTA_T_SECONDS / SECONDS_PER_DAY;
        let sun = sun_apparent(julian_centuries_tt(jd_ut));
        assert!((sun.equatorial.ra - 198.380_83).abs() < 0.005);
        assert!((sun.equatorial.dec - (-7.785_07)).abs() < 0.005);
        assert!((sun.distance_au - 0.997_66).abs() < 0.001);
    }

    #[test]
    fn sonnenwenden_und_nan() {
        let summer = sun_position(julian_day(parse_utc("2026-06-21T08:24:00Z").unwrap()));
        assert!((summer.dec - 23.436).abs() < 0.05);

        let winter = sun_position(julian_day(parse_utc("2026-12-21T20:50:00Z").unwrap()));
        assert!((winter.dec - (-23.436)).abs() < 0.05);

        let nan_pos = sun_position(f64::NAN);
        assert!(nan_pos.ra.is_nan() && nan_pos.dec.is_nan());
    }
}
