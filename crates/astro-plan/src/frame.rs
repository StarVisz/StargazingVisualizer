//! Lage des Horizonts am Himmel, für den Zeitregler.
//!
//! Die Oberfläche bekommt nur Richtungen, nie Breite oder Länge. Für andere Zeitpunkte dreht sie den Rahmen selbst um
//! die Erdachse, deshalb genügt ein Rahmen je Nacht.

use astro_night::{Equatorial, Site, julian_day, precess_from_j2000, sidereal_time};
use serde::Serialize;

/// Drehung des Himmels je Millisekunde in Grad (Sternzeit: 360,985 647 366 29° je Tag).
pub const SIDEREAL_DEG_PER_MS: f64 = 360.985_647_366_29 / 86_400_000.0;

/// Rechtshändiges System aus Einheitsvektoren in J2000: x zeigt nach RA 0° Dec 0°, y nach RA 90° Dec 0°, z zum Nordpol.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HorizonFrame {
    pub unix_ms: i64,
    /// Richtung des Ostpunkts am Horizont.
    pub east: [f64; 3],
    /// Richtung des Nordpunkts am Horizont.
    pub north: [f64; 3],
    /// Zenit.
    pub up: [f64; 3],
    /// Himmelspol des Datums. Um ihn dreht sich alles, `SIDEREAL_DEG_PER_MS` nach Osten (rechtshändig).
    pub axis: [f64; 3],
}

fn eq_to_vec(pos: Equatorial) -> [f64; 3] {
    let (sin_ra, cos_ra) = pos.ra.to_radians().sin_cos();
    let (sin_dec, cos_dec) = pos.dec.to_radians().sin_cos();
    [cos_dec * cos_ra, cos_dec * sin_ra, sin_dec]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn transpose_mul(cols: &[[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [dot(cols[0], v), dot(cols[1], v), dot(cols[2], v)]
}

/// Rahmen zu einem Zeitpunkt, mit Präzession und Nutation, ohne Refraktion.
pub fn horizon_frame(unix_ms: i64, site: Site) -> HorizonFrame {
    let jd_ut = julian_day(unix_ms);
    let lst_rad = (sidereal_time(jd_ut) + site.longitude).to_radians();
    let lat_rad = site.latitude.to_radians();

    let (sin_lst, cos_lst) = lst_rad.sin_cos();
    let (sin_lat, cos_lat) = lat_rad.sin_cos();

    // Einheitsvektoren im Äquatorsystem des Datums: Ost (RA = LST + 90°, Dec = 0°),
    // Nord (RA = LST + 180°, Dec = 90° − φ), Zenit (RA = LST, Dec = φ) und Himmelspol.
    let east_date = [-sin_lst, cos_lst, 0.0];
    let north_date = [-sin_lat * cos_lst, -sin_lat * sin_lst, cos_lat];
    let up_date = [cos_lat * cos_lst, cos_lat * sin_lst, sin_lat];
    let axis_date = [0.0, 0.0, 1.0];

    // Spalten der Drehmatrix J2000 → Datum; die Transponierte dreht zurück nach J2000.
    let cols = [
        eq_to_vec(precess_from_j2000(Equatorial { ra: 0.0, dec: 0.0 }, jd_ut)),
        eq_to_vec(precess_from_j2000(Equatorial { ra: 90.0, dec: 0.0 }, jd_ut)),
        eq_to_vec(precess_from_j2000(Equatorial { ra: 0.0, dec: 90.0 }, jd_ut)),
    ];

    HorizonFrame {
        unix_ms,
        east: transpose_mul(&cols, east_date),
        north: transpose_mul(&cols, north_date),
        up: transpose_mul(&cols, up_date),
        axis: transpose_mul(&cols, axis_date),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use astro_night::parse_utc;

    fn norm(v: [f64; 3]) -> f64 {
        dot(v, v).sqrt()
    }

    fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
        [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
    }

    fn angle_deg(a: [f64; 3], b: [f64; 3]) -> f64 {
        norm(cross(a, b)).atan2(dot(a, b)).to_degrees()
    }

    fn rotate(v: [f64; 3], axis: [f64; 3], angle_deg: f64) -> [f64; 3] {
        let (s, c) = angle_deg.to_radians().sin_cos();
        let kv = cross(axis, v);
        let d = dot(axis, v);
        [
            v[0] * c + kv[0] * s + axis[0] * d * (1.0 - c),
            v[1] * c + kv[1] * s + axis[1] * d * (1.0 - c),
            v[2] * c + kv[2] * s + axis[2] * d * (1.0 - c),
        ]
    }

    #[test]
    fn orthonormales_rechtssystem_und_drehung() {
        let site = Site::new(50.0, 10.0).unwrap();
        let t0 = parse_utc("2026-12-19T18:00:00Z").unwrap();
        let t1 = parse_utc("2026-12-20T02:00:00Z").unwrap();

        let f0 = horizon_frame(t0, site);
        assert_eq!(f0.unix_ms, t0);

        for v in [f0.east, f0.north, f0.up, f0.axis] {
            assert!((norm(v) - 1.0).abs() < 1e-12);
        }
        assert!(dot(f0.east, f0.north).abs() < 1e-12);
        assert!(dot(f0.east, f0.up).abs() < 1e-12);
        assert!(dot(f0.north, f0.up).abs() < 1e-12);

        let en = cross(f0.east, f0.north);
        assert!(angle_deg(en, f0.up) < 1e-10);

        // Drehung um 8 Stunden mit SIDEREAL_DEG_PER_MS um axis gegen frisch gerechneten Rahmen.
        let dt = (t1 - t0) as f64;
        let rot_deg = SIDEREAL_DEG_PER_MS * dt;
        let f1 = horizon_frame(t1, site);

        assert!(angle_deg(rotate(f0.east, f0.axis, rot_deg), f1.east) < 0.003);
        assert!(angle_deg(rotate(f0.north, f0.axis, rot_deg), f1.north) < 0.003);
        assert!(angle_deg(rotate(f0.up, f0.axis, rot_deg), f1.up) < 0.003);
    }
}
