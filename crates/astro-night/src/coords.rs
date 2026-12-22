//! Koordinaten: Äquator, Horizont, Sternzeit, Präzession, Abstände, Luftmasse.

use crate::time::{DAYS_PER_CENTURY, J2000_JD, julian_centuries_tt};
use serde::{Deserialize, Serialize};

/// Position am Himmel in Grad.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Equatorial {
    /// Rektaszension 0 bis 360°.
    pub ra: f64,
    /// Deklination −90 bis 90°.
    pub dec: f64,
}

/// Position über dem Horizont eines Ortes in Grad.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Horizontal {
    /// Geometrische Höhe über dem mathematischen Horizont, −90 bis 90°, ohne Refraktion.
    pub altitude: f64,
    /// Azimut von Nord über Ost, 0 bis 360°.
    pub azimuth: f64,
}

/// Beobachtungsort. Nur Breite und Länge, die Höhe über dem Meer spielt für die Statistik keine Rolle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Site {
    /// −90 bis 90°, Nord positiv.
    pub latitude: f64,
    /// −180 bis 180°, Ost positiv (wie `SITELONG` im Kopf der Seestar-Aufnahmen).
    pub longitude: f64,
}

impl Site {
    /// `None` bei NaN, unendlichen Werten oder Werten außerhalb der Bereiche.
    pub fn new(latitude: f64, longitude: f64) -> Option<Site> {
        if latitude.is_finite()
            && longitude.is_finite()
            && (-90.0..=90.0).contains(&latitude)
            && (-180.0..=180.0).contains(&longitude)
        {
            Some(Site { latitude, longitude })
        } else {
            None
        }
    }
}

/// Nutation und Schiefe der Ekliptik in Grad zu einem Zeitpunkt.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Nutation {
    /// Nutation in ekliptikaler Länge Δψ in Grad.
    pub delta_psi_deg: f64,
    /// Mittlere Schiefe der Ekliptik ε₀ in Grad.
    pub mean_obliquity_deg: f64,
    /// Wahre Schiefe der Ekliptik ε = ε₀ + Δε in Grad.
    pub true_obliquity_deg: f64,
}

/// Normalisiert einen Winkel in Grad auf [0, 360). NaN bleibt NaN.
pub(crate) fn normalize_degrees(deg: f64) -> f64 {
    let r = deg.rem_euclid(360.0);
    if r >= 360.0 { 0.0 } else { r }
}

/// Mittlere Schiefe der Ekliptik ε₀ in Grad (Meeus Formel 22.2).
pub(crate) fn mean_obliquity_deg(t_tt: f64) -> f64 {
    let arcsec = ((0.001_813 * t_tt - 0.000_59) * t_tt - 46.815_0) * t_tt + 21.448;
    23.0 + 26.0 / 60.0 + arcsec / 3_600.0
}

/// Nutation nach Meeus Kapitel 22 (vier größte Terme aus Tafel 22.A) und Schiefe der Ekliptik.
pub(crate) fn nutation(t_tt: f64) -> Nutation {
    let omega = normalize_degrees(125.044_52 - 1_934.136_261 * t_tt).to_radians();
    let l_sun = normalize_degrees(280.466_5 + 36_000.769_8 * t_tt).to_radians();
    let l_moon = normalize_degrees(218.316_5 + 481_267.881_3 * t_tt).to_radians();

    let (sin_om, cos_om) = omega.sin_cos();
    let (sin_2om, cos_2om) = (2.0 * omega).sin_cos();
    let (sin_2ls, cos_2ls) = (2.0 * l_sun).sin_cos();
    let (sin_2lm, cos_2lm) = (2.0 * l_moon).sin_cos();

    let delta_psi_arcsec = (-17.199_6 - 0.017_42 * t_tt) * sin_om
        + (-1.318_7 - 0.000_16 * t_tt) * sin_2ls
        + (-0.227_4 - 0.000_02 * t_tt) * sin_2lm
        + (0.206_2 + 0.000_02 * t_tt) * sin_2om;

    let delta_eps_arcsec = (9.202_5 + 0.000_89 * t_tt) * cos_om
        + (0.573_6 - 0.000_31 * t_tt) * cos_2ls
        + (0.097_7 - 0.000_05 * t_tt) * cos_2lm
        + (-0.089_5 + 0.000_05 * t_tt) * cos_2om;

    let mean_obliquity_deg = mean_obliquity_deg(t_tt);
    let true_obliquity_deg = mean_obliquity_deg + delta_eps_arcsec / 3_600.0;

    Nutation { delta_psi_deg: delta_psi_arcsec / 3_600.0, mean_obliquity_deg, true_obliquity_deg }
}

/// Scheinbare Sternzeit von Greenwich in Grad (0 bis 360) bei bereits berechneter Nutation.
pub(crate) fn sidereal_time_with_nutation(jd_ut: f64, nut: &Nutation) -> f64 {
    let d = jd_ut - J2000_JD;
    let t = d / DAYS_PER_CENTURY;
    let gmst = 280.460_618_37 + 360.985_647_366_29 * d + t * t * (0.000_387_933 - t / 38_710_000.0);
    let eq_equinoxes = nut.delta_psi_deg * nut.true_obliquity_deg.to_radians().cos();
    normalize_degrees(gmst + eq_equinoxes)
}

/// Scheinbare Sternzeit von Greenwich in Grad (0 bis 360) zum Julianischen Datum (UT).
///
/// Mittlere Sternzeit nach Meeus Formel 12.4, dazu die Gleichung der Äquinoktien (Nutation in Länge mal Kosinus der
/// Schiefe, Kapitel 22). Beispiel 12.a: 1987-04-10 0h UT ergibt 197,692 23° (scheinbar).
pub fn sidereal_time(jd_ut: f64) -> f64 {
    let nut = nutation(julian_centuries_tt(jd_ut));
    sidereal_time_with_nutation(jd_ut, &nut)
}

/// Präzession (Meeus Kapitel 21) und Nutation (exakte Drehung) ab J2000 bei bereits berechneter Nutation.
pub(crate) fn precess_from_j2000_with_nutation(
    position: Equatorial,
    t_tt: f64,
    nut: &Nutation,
) -> Equatorial {
    // Strenge Präzessionswinkel ab J2000.0 in Radiant (Meeus Formel 21.2).
    let zeta = (((0.017_998 * t_tt + 0.301_88) * t_tt + 2_306.218_1) * t_tt / 3_600.0).to_radians();
    let z = (((0.018_203 * t_tt + 1.094_68) * t_tt + 2_306.218_1) * t_tt / 3_600.0).to_radians();
    let theta = (((-0.041_833 * t_tt - 0.426_65) * t_tt + 2_004.310_9) * t_tt / 3_600.0).to_radians();

    let (sin_d0, cos_d0) = position.dec.to_radians().sin_cos();
    let (sin_az, cos_az) = (position.ra.to_radians() + zeta).sin_cos();
    let (sin_th, cos_th) = theta.sin_cos();
    let (sin_z, cos_z) = z.sin_cos();

    // Formel 21.4 als Einheitsvektor auf mittlerem Äquator des Datums.
    let a = cos_d0 * sin_az;
    let b = cos_th * cos_d0 * cos_az - sin_th * sin_d0;
    let c = sin_th * cos_d0 * cos_az + cos_th * sin_d0;

    let x_m = b * cos_z - a * sin_z;
    let y_m = b * sin_z + a * cos_z;
    let z_m = c;

    // Nutation als exakte Drehung (Äquator -> mittlere Ekliptik -> +Δψ -> wahrer Äquator),
    // damit Deklinationen bei ±90° ohne tan-Singularität funktionieren.
    let (sin_e0, cos_e0) = nut.mean_obliquity_deg.to_radians().sin_cos();
    let (sin_e, cos_e) = nut.true_obliquity_deg.to_radians().sin_cos();
    let (sin_dp, cos_dp) = nut.delta_psi_deg.to_radians().sin_cos();

    let x_e = x_m;
    let y_e = y_m * cos_e0 + z_m * sin_e0;
    let z_e = -y_m * sin_e0 + z_m * cos_e0;

    let x_e2 = x_e * cos_dp - y_e * sin_dp;
    let y_e2 = x_e * sin_dp + y_e * cos_dp;

    let x_t = x_e2;
    let y_t = y_e2 * cos_e - z_e * sin_e;
    let z_t = y_e2 * sin_e + z_e * cos_e;

    Equatorial {
        ra: normalize_degrees(y_t.atan2(x_t).to_degrees()),
        dec: z_t.atan2(x_t.hypot(y_t)).to_degrees(),
    }
}

/// Rechnet J2000-Koordinaten (wie `RA`/`DEC` im FITS-Kopf) auf Äquator und Äquinoktium des Datums um.
///
/// Präzession mit den strengen Formeln aus Meeus Kapitel 21 (ζ, z, θ), danach Nutation (Kapitel 22, die vier
/// größten Terme genügen). Ohne Aberration, die höchstens 20″ ausmacht. Die Deklination darf ±90° erreichen.
pub fn precess_from_j2000(position: Equatorial, jd_ut: f64) -> Equatorial {
    let t_tt = julian_centuries_tt(jd_ut);
    let nut = nutation(t_tt);
    precess_from_j2000_with_nutation(position, t_tt, &nut)
}

/// Geometrische Höhe über dem Horizont in Grad bei bekannter scheinbarer Greenwich-Sternzeit.
pub(crate) fn altitude_with_gst(position: Equatorial, gst_deg: f64, site: Site) -> f64 {
    let hour_angle = (gst_deg + site.longitude - position.ra).to_radians();
    let (sin_lat, cos_lat) = site.latitude.to_radians().sin_cos();
    let (sin_dec, cos_dec) = position.dec.to_radians().sin_cos();
    let sin_alt = (sin_lat * sin_dec + cos_lat * cos_dec * hour_angle.cos()).clamp(-1.0, 1.0);
    sin_alt.asin().to_degrees()
}

fn horizontal_with_gst(position: Equatorial, gst_deg: f64, site: Site) -> Horizontal {
    let hour_angle = (gst_deg + site.longitude - position.ra).to_radians();
    let (sin_h, cos_h) = hour_angle.sin_cos();
    let (sin_lat, cos_lat) = site.latitude.to_radians().sin_cos();
    let (sin_dec, cos_dec) = position.dec.to_radians().sin_cos();

    // Meeus Formeln 13.5 und 13.6; Zähler und Nenner mit cos(δ) erweitert gegen tan-Singularität.
    let sin_alt = sin_lat * sin_dec + cos_lat * cos_dec * cos_h;
    let az_y = cos_dec * sin_h;
    let az_x = cos_dec * cos_h * sin_lat - sin_dec * cos_lat;

    let altitude = sin_alt.atan2(az_x.hypot(az_y)).to_degrees();
    // Meeus zählt Azimut von Süd über West; +180° ergibt Nord über Ost.
    let azimuth = normalize_degrees(az_y.atan2(az_x).to_degrees() + 180.0);

    Horizontal { altitude, azimuth }
}

/// Horizontkoordinaten einer Position des Datums (aus [`precess_from_j2000`], [`crate::sun_position`] oder
/// [`crate::moon_topocentric`]) zum Zeitpunkt `jd_ut` für einen Ort. Ohne Refraktion.
pub fn horizontal(position: Equatorial, jd_ut: f64, site: Site) -> Horizontal {
    let gst = sidereal_time(jd_ut);
    horizontal_with_gst(position, gst, site)
}

/// Winkelabstand zweier Positionen in Grad (0 bis 180). Auch für sehr kleine Abstände genau (Vektoren oder
/// Haversine, nicht der reine Arkuskosinus).
pub fn angular_separation(a: Equatorial, b: Equatorial) -> f64 {
    let da = (b.ra - a.ra).to_radians();
    let d1 = a.dec.to_radians();
    let d2 = b.dec.to_radians();

    let (sin_da, cos_da) = da.sin_cos();
    let sin_half_da = (0.5 * da).sin();
    let (sin_d1, cos_d1) = d1.sin_cos();
    let (sin_d2, cos_d2) = d2.sin_cos();

    // Vincenty-Kugelformel, mit 1 − cos(Δα) = 2 sin²(Δα/2) gegen Auslöschung bei kleinen Winkeln.
    let t1 = cos_d2 * sin_da;
    let t2 = (d2 - d1).sin() + 2.0 * sin_d1 * cos_d2 * sin_half_da * sin_half_da;
    let num = t1.hypot(t2);
    let den = sin_d1 * sin_d2 + cos_d1 * cos_d2 * cos_da;
    num.atan2(den).to_degrees()
}

/// Luftmasse nach Pickering (2002) zu einer Höhe in Grad: X = 1 / sin(h + 244 / (165 + 47 · h^1,1)), wobei die
/// Klammer in Grad gerechnet wird. 90° ergibt 1,0; 30° etwa 1,99. Unter 0° oder NaN: `None`.
pub fn airmass(altitude: f64) -> Option<f64> {
    if !altitude.is_finite() || altitude < 0.0 {
        return None;
    }
    let h = altitude.abs();
    let angle_deg = h + 244.0 / (165.0 + 47.0 * h.powf(1.1));
    Some(1.0 / angle_deg.to_radians().sin())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{julian_day, parse_utc};

    #[test]
    fn site_grenzen() {
        assert!(Site::new(50.0, 10.0).is_some());
        assert!(Site::new(-90.0, -180.0).is_some());
        assert!(Site::new(90.0, 180.0).is_some());
        assert!(Site::new(90.1, 0.0).is_none());
        assert!(Site::new(-90.1, 0.0).is_none());
        assert!(Site::new(0.0, 180.1).is_none());
        assert!(Site::new(0.0, -180.1).is_none());
        assert!(Site::new(f64::NAN, 10.0).is_none());
        assert!(Site::new(50.0, f64::INFINITY).is_none());
    }

    #[test]
    fn angular_separation_sonderfaelle() {
        let a = Equatorial { ra: 120.0, dec: 45.0 };
        let b = Equatorial { ra: 120.0, dec: 45.0 + 1.0 / 3_600.0 };
        assert!((angular_separation(a, b) - 1.0 / 3_600.0).abs() < 1e-9);

        // Zwei Punkte 1" in Rektaszension am Äquator auseinander.
        let eq1 = Equatorial { ra: 359.999_9, dec: 0.0 };
        let eq2 = Equatorial { ra: normalize_degrees(359.999_9 + 1.0 / 3_600.0), dec: 0.0 };
        assert!((angular_separation(eq1, eq2) - 1.0 / 3_600.0).abs() < 1e-9);

        // Gegenüberliegende Punkte: 180°.
        let opp1 = Equatorial { ra: 35.0, dec: 25.0 };
        let opp2 = Equatorial { ra: 215.0, dec: -25.0 };
        assert!((angular_separation(opp1, opp2) - 180.0).abs() < 1e-12);

        // Pole.
        let north = Equatorial { ra: 0.0, dec: 90.0 };
        let north_other_ra = Equatorial { ra: 123.4, dec: 90.0 };
        let south = Equatorial { ra: 45.0, dec: -90.0 };
        assert!(angular_separation(north, north_other_ra).abs() < 1e-12);
        assert!((angular_separation(north, south) - 180.0).abs() < 1e-12);
        assert!((angular_separation(north, Equatorial { ra: 77.0, dec: 0.0 }) - 90.0).abs() < 1e-12);
    }

    #[test]
    fn airmass_werte() {
        let zenith = airmass(90.0).unwrap();
        assert!((zenith - 1.0).abs() < 0.001);

        let mid = airmass(30.0).unwrap();
        assert!(mid > 1.98 && mid < 2.0, "30° ergab {mid}");

        let horizon = airmass(0.0).unwrap();
        assert!(horizon.is_finite() && horizon > 30.0);

        assert!(airmass(-1.0).is_none());
        assert!(airmass(-0.000_1).is_none());
        assert!(airmass(f64::NAN).is_none());
        assert!(airmass(f64::INFINITY).is_none());
    }

    #[test]
    fn precess_pole_ohne_nan() {
        let jd = julian_day(parse_utc("2026-12-06T21:00:00Z").unwrap());
        for dec in [90.0, -90.0] {
            let p = precess_from_j2000(Equatorial { ra: 0.0, dec }, jd);
            assert!(p.ra.is_finite() && p.dec.is_finite());
            assert!(p.dec.abs() <= 90.0);
        }
    }

    #[test]
    fn horizontal_himmelsrichtungen() {
        let site = Site::new(50.0, 10.0).unwrap();
        let jd = julian_day(parse_utc("2026-12-06T21:00:00Z").unwrap());
        let lst = normalize_degrees(sidereal_time(jd) + site.longitude);

        // Objekt im Meridian auf dem Himmelsäquator steht genau im Süden auf Höhe 90° − φ = 40°.
        let south = horizontal(Equatorial { ra: lst, dec: 0.0 }, jd, site);
        assert!((south.altitude - 40.0).abs() < 1e-9);
        assert!((south.azimuth - 180.0).abs() < 1e-9);

        // 6 Stunden östlich des Meridians auf dem Äquator: genau im Osten am Horizont.
        let east = horizontal(Equatorial { ra: normalize_degrees(lst + 90.0), dec: 0.0 }, jd, site);
        assert!(east.altitude.abs() < 1e-9);
        assert!((east.azimuth - 90.0).abs() < 1e-9);

        // Himmelsnordpol: genau im Norden auf Höhe φ = 50°.
        let pole = horizontal(Equatorial { ra: 0.0, dec: 90.0 }, jd, site);
        assert!((pole.altitude - 50.0).abs() < 1e-9);
        assert!(pole.azimuth < 1e-9 || (360.0 - pole.azimuth) < 1e-9);
    }
}
