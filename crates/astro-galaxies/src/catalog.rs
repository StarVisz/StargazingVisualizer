//! Lesen der fertigen SQLite-Datei.

use crate::{GalaxyError, schema};
use rusqlite::{CachedStatement, Connection, OpenFlags, Rows, params};
use serde::Serialize;
use std::path::Path;
use std::sync::Mutex;

const MAX_CONE_RADIUS_DEG: f64 = 20.0;
const BOUND_EPS_DEG: f64 = 1e-9;
const READ_CACHE_KIB: i64 = -16_384;

const CONE_RANGE_SQL: &str = "\
SELECT ra, dec, name, kind, z, z_unc, z_spec, dist_mpc, diam, diam_ba, diam_pa, mag_ks
FROM galaxy
WHERE zone = ?1 AND ra >= ?2 AND ra <= ?3";

const CONE_ZONE_SQL: &str = "\
SELECT ra, dec, name, kind, z, z_unc, z_spec, dist_mpc, diam, diam_ba, diam_pa, mag_ks
FROM galaxy
WHERE zone = ?1";

/// Ein Objekt aus NED-LVS. Fehlende Werte sind `None`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Galaxy {
    /// NED-Vorzugsname, z. B. `MESSIER 110`, `2MASX J00372055+4238419`, `WISEA J003839.38+413812.0`.
    pub name: String,
    /// J2000, Grad.
    pub ra: f64,
    pub dec: f64,
    /// NED-Objekttyp, z. B. `G`, `QSO`, `GPair`.
    pub kind: String,
    /// Rotverschiebung und ihr Fehler.
    pub z: Option<f64>,
    pub z_unc: Option<f64>,
    /// `true` bei spektroskopischem z (`z_tech = 'SPEC'`), `false` bei photometrischem oder anderem, `None` ohne Angabe.
    pub z_spectroscopic: Option<bool>,
    pub distance_mpc: Option<f64>,
    /// Große Achse in Bogensekunden, Achsenverhältnis b/a, Lagewinkel (Grad, Nord über Ost).
    pub diameter_arcsec: Option<f64>,
    pub axis_ratio: Option<f64>,
    pub position_angle: Option<f64>,
    /// 2MASS Ks in mag (Vega), zum Sortieren nach Helligkeit.
    pub mag_ks: Option<f64>,
}

/// Geöffnete Galaxien-Datei, nur lesend.
pub struct GalaxyCatalog {
    conn: Mutex<Connection>,
    source_version: String,
    rows: u64,
}

impl GalaxyCatalog {
    /// Öffnet nur lesend. Andere Fassung als [`crate::FORMAT_VERSION`]: [`GalaxyError::FormatMismatch`].
    pub fn open(path: &Path) -> Result<GalaxyCatalog, GalaxyError> {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(path, flags)?;
        conn.pragma_update(None, "query_only", 1i64)?;
        conn.pragma_update(None, "cache_size", READ_CACHE_KIB)?;

        let (format_i64, source, source_version, rows_i64): (i64, String, String, i64) = {
            let mut stmt = conn.prepare("SELECT format, source, version, rows FROM meta")?;
            let mut meta_rows = stmt.query([])?;
            let Some(row) = meta_rows.next()? else {
                return Err(GalaxyError::Invalid("Tabelle meta ist leer".into()));
            };
            let entry = (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?);
            if meta_rows.next()?.is_some() {
                return Err(GalaxyError::Invalid("Tabelle meta enthält mehrere Zeilen".into()));
            }
            entry
        };

        let found = u32::try_from(format_i64)
            .map_err(|_| GalaxyError::Invalid(format!("Ungültige Fassung: {format_i64}")))?;
        if found != crate::FORMAT_VERSION {
            return Err(GalaxyError::FormatMismatch { found, expected: crate::FORMAT_VERSION });
        }
        if source != schema::SOURCE_NAME {
            return Err(GalaxyError::Invalid(format!("Unbekannte Katalogquelle: '{source}'")));
        }
        let rows = u64::try_from(rows_i64)
            .map_err(|_| GalaxyError::Invalid(format!("Ungültige Zeilenzahl: {rows_i64}")))?;

        // Abfragen vorwärmen und damit zugleich das Vorhandensein der Tabelle `galaxy` prüfen.
        let _ = conn.prepare_cached(CONE_RANGE_SQL)?;
        let _ = conn.prepare_cached(CONE_ZONE_SQL)?;

        Ok(GalaxyCatalog { conn: Mutex::new(conn), source_version, rows })
    }

    /// Stand der Quelle, z. B. `2026-04-24`.
    pub fn source_version(&self) -> &str {
        &self.source_version
    }

    /// Zahl der Objekte.
    pub fn len(&self) -> u64 {
        self.rows
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Alle Objekte höchstens `radius_deg` (0 < r ≤ 20) von (`ra`, `dec`) entfernt, nach Abstand sortiert, nächstes
    /// zuerst. Richtig auch über RA 0/360 und in Polnähe. Ungültige Eingaben: `Invalid`.
    pub fn cone(&self, ra: f64, dec: f64, radius_deg: f64) -> Result<Vec<Galaxy>, GalaxyError> {
        if !ra.is_finite() {
            return Err(GalaxyError::Invalid("RA muss endlich sein".into()));
        }
        if !dec.is_finite() || !(-90.0..=90.0).contains(&dec) {
            return Err(GalaxyError::Invalid("Dec muss zwischen -90 und 90 Grad liegen".into()));
        }
        if !radius_deg.is_finite() || radius_deg <= 0.0 || radius_deg > MAX_CONE_RADIUS_DEG {
            return Err(GalaxyError::Invalid(format!(
                "Suchradius muss größer als 0 und höchstens {MAX_CONE_RADIUS_DEG} Grad sein"
            )));
        }

        let center_ra = schema::normalize_ra(ra);
        let dec_min = (dec - radius_deg - BOUND_EPS_DEG).max(-90.0);
        let dec_max = (dec + radius_deg + BOUND_EPS_DEG).min(90.0);
        let zone_min = schema::dec_to_zone(dec_min);
        let zone_max = schema::dec_to_zone(dec_max);

        let conn = self.conn.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut range_stmt: Option<CachedStatement<'_>> = None;
        let mut zone_stmt: Option<CachedStatement<'_>> = None;
        let mut hits: Vec<(f64, Galaxy)> = Vec::new();

        for zone in zone_min..=zone_max {
            match zone_ra_filter(zone, center_ra, dec, radius_deg) {
                ZoneFilter::Skip => {}
                ZoneFilter::FullZone => {
                    if zone_stmt.is_none() {
                        zone_stmt = Some(conn.prepare_cached(CONE_ZONE_SQL)?);
                    }
                    if let Some(stmt) = zone_stmt.as_mut() {
                        let mut rows = stmt.query([zone])?;
                        collect_matching_rows(&mut rows, center_ra, dec, radius_deg, &mut hits)?;
                    }
                }
                ZoneFilter::OneRange(lo, hi) => {
                    if range_stmt.is_none() {
                        range_stmt = Some(conn.prepare_cached(CONE_RANGE_SQL)?);
                    }
                    if let Some(stmt) = range_stmt.as_mut() {
                        let mut rows = stmt.query(params![zone, lo, hi])?;
                        collect_matching_rows(&mut rows, center_ra, dec, radius_deg, &mut hits)?;
                    }
                }
                ZoneFilter::TwoRanges((lo1, hi1), (lo2, hi2)) => {
                    if range_stmt.is_none() {
                        range_stmt = Some(conn.prepare_cached(CONE_RANGE_SQL)?);
                    }
                    if let Some(stmt) = range_stmt.as_mut() {
                        let mut rows1 = stmt.query(params![zone, lo1, hi1])?;
                        collect_matching_rows(&mut rows1, center_ra, dec, radius_deg, &mut hits)?;
                        drop(rows1);
                        let mut rows2 = stmt.query(params![zone, lo2, hi2])?;
                        collect_matching_rows(&mut rows2, center_ra, dec, radius_deg, &mut hits)?;
                    }
                }
            }
        }

        hits.sort_by(|(da, ga), (db, gb)| {
            da.total_cmp(db)
                .then_with(|| ga.name.cmp(&gb.name))
                .then_with(|| ga.ra.total_cmp(&gb.ra))
                .then_with(|| ga.dec.total_cmp(&gb.dec))
        });
        Ok(hits.into_iter().map(|(_, galaxy)| galaxy).collect())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ZoneFilter {
    Skip,
    FullZone,
    OneRange(f64, f64),
    TwoRanges((f64, f64), (f64, f64)),
}

/// Berechnet aus der sphärischen Haversine-Identität das kleinste garantierte RA-Fenster für eine 0,5°-Zone,
/// damit auch bei hohen Deklinationen und r bis 20° kein Objekt am Rand verloren geht.
fn zone_ra_filter(zone: i32, center_ra: f64, center_dec: f64, radius_deg: f64) -> ZoneFilter {
    let (strip_min, strip_max) = schema::zone_dec_bounds(zone);
    let min_ddec = if center_dec < strip_min {
        strip_min - center_dec
    } else if center_dec > strip_max {
        center_dec - strip_max
    } else {
        0.0
    };
    if min_ddec > radius_deg + BOUND_EPS_DEG {
        return ZoneFilter::Skip;
    }

    let sin_half_r = (0.5 * radius_deg.to_radians()).sin();
    let sin_half_ddec = (0.5 * min_ddec.to_radians()).sin();
    let rhs = (sin_half_r * sin_half_r - sin_half_ddec * sin_half_ddec).max(0.0);

    let cos_strip_min = strip_min.to_radians().cos().min(strip_max.to_radians().cos()).max(0.0);
    let denom = center_dec.to_radians().cos().max(0.0) * cos_strip_min;
    if denom <= 1e-12 || rhs >= denom {
        return ZoneFilter::FullZone;
    }

    let sin_half_dra = (rhs / denom).sqrt();
    if sin_half_dra >= 1.0 {
        return ZoneFilter::FullZone;
    }
    let delta_ra = (2.0 * sin_half_dra.asin()).to_degrees() + BOUND_EPS_DEG;
    if delta_ra >= 179.999 {
        return ZoneFilter::FullZone;
    }

    let lo = center_ra - delta_ra;
    let hi = center_ra + delta_ra;
    if lo < 0.0 {
        ZoneFilter::TwoRanges((0.0, hi), (lo + 360.0, 360.0))
    } else if hi >= 360.0 {
        ZoneFilter::TwoRanges((lo, 360.0), (0.0, hi - 360.0))
    } else {
        ZoneFilter::OneRange(lo, hi)
    }
}

fn collect_matching_rows(
    rows: &mut Rows<'_>,
    center_ra: f64,
    center_dec: f64,
    radius_deg: f64,
    hits: &mut Vec<(f64, Galaxy)>,
) -> Result<(), GalaxyError> {
    while let Some(row) = rows.next()? {
        let ra: f64 = row.get(0)?;
        let dec: f64 = row.get(1)?;
        let dist = angular_distance_deg(center_ra, center_dec, ra, dec);
        if dist > radius_deg {
            continue;
        }
        let name: String = row.get(2)?;
        let kind: String = row.get::<_, Option<String>>(3)?.unwrap_or_default();
        let z = schema::decode_scaled(row, 4, "z", schema::SCALE_Z)?;
        let z_unc = schema::decode_scaled(row, 5, "z_unc", schema::SCALE_Z_UNC)?;
        let z_spectroscopic: Option<bool> = row.get(6)?;
        let distance_mpc = schema::decode_scaled(row, 7, "dist_mpc", schema::SCALE_DIST_MPC)?;
        let diameter_arcsec = schema::decode_scaled(row, 8, "diam", schema::SCALE_DIAM)?;
        let axis_ratio = schema::decode_scaled(row, 9, "diam_ba", schema::SCALE_DIAM_BA)?;
        let position_angle = schema::decode_scaled(row, 10, "diam_pa", schema::SCALE_DIAM_PA)?;
        let mag_ks = schema::decode_scaled(row, 11, "mag_ks", schema::SCALE_MAG_KS)?;
        hits.push((
            dist,
            Galaxy {
                name,
                ra,
                dec,
                kind,
                z,
                z_unc,
                z_spectroscopic,
                distance_mpc,
                diameter_arcsec,
                axis_ratio,
                position_angle,
                mag_ks,
            },
        ));
    }
    Ok(())
}

/// Winkelabstand zweier Himmelspositionen in Grad (Haversine).
fn angular_distance_deg(ra1_deg: f64, dec1_deg: f64, ra2_deg: f64, dec2_deg: f64) -> f64 {
    let dec1 = dec1_deg.to_radians();
    let dec2 = dec2_deg.to_radians();
    let ddec = (dec2_deg - dec1_deg).to_radians();
    let mut dra_deg = (ra2_deg - ra1_deg).rem_euclid(360.0);
    if dra_deg > 180.0 {
        dra_deg -= 360.0;
    }
    let dra = dra_deg.to_radians();
    let sin_ddec = (0.5 * ddec).sin();
    let sin_dra = (0.5 * dra).sin();
    let a = (sin_ddec * sin_ddec + dec1.cos() * dec2.cos() * sin_dra * sin_dra).clamp(0.0, 1.0);
    (2.0 * a.sqrt().asin()).to_degrees()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn catalog_is_send_and_sync() {
        assert_send_sync::<GalaxyCatalog>();
    }

    #[test]
    fn haversine_matches_known_spherical_distances() {
        assert_eq!(angular_distance_deg(10.0, 41.0, 10.0, 41.0), 0.0);
        assert!((angular_distance_deg(359.9, 0.0, 0.1, 0.0) - 0.2).abs() < 1e-12);
        assert!((angular_distance_deg(45.0, 89.5, 225.0, 89.5) - 1.0).abs() < 1e-12);
        assert!((angular_distance_deg(10.0, -89.5, 190.0, -89.5) - 1.0).abs() < 1e-12);
        assert!((angular_distance_deg(0.0, 0.0, 180.0, 0.0) - 180.0).abs() < 1e-12);
    }

    #[test]
    fn zone_ra_filter_never_misses_points_inside_cone() {
        let centers = [
            (0.0, 0.0),
            (359.9, 10.0),
            (0.1, -15.0),
            (10.68, 41.27),
            (120.0, 68.0),
            (45.0, 89.5),
            (200.0, -89.5),
            (0.0, 90.0),
        ];
        for (c_ra, c_dec) in centers {
            for radius in [0.5, 3.0, 20.0] {
                let dec_min = (c_dec - radius - BOUND_EPS_DEG).max(-90.0);
                let dec_max = (c_dec + radius + BOUND_EPS_DEG).min(90.0);
                let z_min = schema::dec_to_zone(dec_min);
                let z_max = schema::dec_to_zone(dec_max);

                for dec_step in -180..=180 {
                    let p_dec = f64::from(dec_step) * 0.5;
                    for ra_step in 0..72 {
                        let p_ra = f64::from(ra_step) * 5.0;
                        let dist = angular_distance_deg(c_ra, c_dec, p_ra, p_dec);
                        if dist > radius {
                            continue;
                        }
                        let zone = schema::dec_to_zone(p_dec);
                        assert!(
                            (z_min..=z_max).contains(&zone),
                            "Zone {zone} fehlt für ({p_ra}, {p_dec}) um ({c_ra}, {c_dec}) r={radius}"
                        );
                        let filter = zone_ra_filter(zone, c_ra, c_dec, radius);
                        let matched = match filter {
                            ZoneFilter::Skip => false,
                            ZoneFilter::FullZone => true,
                            ZoneFilter::OneRange(lo, hi) => (lo..=hi).contains(&p_ra),
                            ZoneFilter::TwoRanges((lo1, hi1), (lo2, hi2)) => {
                                (lo1..=hi1).contains(&p_ra) || (lo2..=hi2).contains(&p_ra)
                            }
                        };
                        assert!(
                            matched,
                            "Filter {filter:?} verfehlt ({p_ra}, {p_dec}) bei ({c_ra}, {c_dec}) r={radius} (d={dist})"
                        );
                    }
                }
            }
        }
    }
}
