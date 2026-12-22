//! Galaxien mit Rotverschiebung für die Galaxien-Tafel.
//!
//! Quelle ist NED-LVS (NASA/IPAC Extragalactic Database, Local Volume Sample, Cook et al. 2023, DOI 10.26132/NED8):
//! eine FITS-Binärtabelle mit rund 2,1 Mio. Objekten bis etwa z = 0,2. NED schreibt: „The data are in the public
//! domain.“ Die App lädt die Datei einmal und wandelt sie dabei Stück für Stück in eine kompakte SQLite-Datei um
//! ([`NedLvsBuilder`]), ohne die 1,2 GB zwischenzuspeichern. Gelesen wird danach nur noch die SQLite-Datei
//! ([`GalaxyCatalog`]).
//!
//! ## Aufbau der SQLite-Datei (Fassung 1)
//!
//! - Tabelle `meta (format INTEGER, source TEXT, version TEXT, rows INTEGER, built_ms INTEGER)`: eine Zeile mit
//!   [`FORMAT_VERSION`], `source = 'NED-LVS'`, Quellstand (z. B. `2026-04-24`), übernommener Zeilenzahl und
//!   Bauzeitpunkt in Millisekunden seit der Unix-Epoche.
//! - Tabelle `galaxy`:
//!   - `zone INTEGER NOT NULL`: Deklinationsstreifen von 0,5° Breite (`0..=359`, `floor((dec + 90) * 2)`, 90° in 359).
//!   - `ra REAL NOT NULL`, `dec REAL NOT NULL`: exakte J2000-Koordinaten in Grad (`0 <= ra < 360`, `-90 <= dec <= 90`).
//!   - `name TEXT NOT NULL`: gekürzter NED-Vorzugsname.
//!   - `kind TEXT`: NED-Objekttyp (`NULL`, wenn leer oder nicht vorhanden).
//!   - `z`, `z_unc`, `dist_mpc`, `diam`, `diam_ba`, `diam_pa`, `mag_ks` (`INTEGER`, `NULL` bei fehlendem Wert):
//!     als skalierte Ganzzahlen gespeichert (SQLite nutzt dafür 0 bis 3 Bytes statt 8 Bytes je `REAL`, bei extremen
//!     Ausreißern jenseits ±2⁵³ unverändert als `REAL`): `z` und `z_unc` × 10⁶ (6 Nachkommastellen), `dist_mpc` und
//!     `mag_ks` × 10³, `diam` und `diam_pa` × 10², `diam_ba` × 10⁴.
//!   - `z_spec INTEGER`: `1` bei `z_tech = 'SPEC'`, `0` bei sonstiger Angabe, `NULL` ohne Angabe.
//! - Index `idx_galaxy_zone_ra ON galaxy (zone, ra)`, erst nach dem Einlesen aller Zeilen angelegt.

mod build;
mod catalog;
mod error;
mod fits_table;

pub use build::{BuildStats, NedLvsBuilder};
pub use catalog::{Galaxy, GalaxyCatalog};
pub use error::GalaxyError;

/// Fassung der SQLite-Datei. Ändert sich ihr Aufbau, wird sie erhöht; die App baut die Datei dann neu.
pub const FORMAT_VERSION: u32 = 1;

pub(crate) mod schema {
    use rusqlite::types::ValueRef;

    pub const SOURCE_NAME: &str = "NED-LVS";
    pub const ZONE_WIDTH_DEG: f64 = 0.5;
    pub const ZONE_COUNT: i32 = 360;

    pub const SCALE_Z: f64 = 1_000_000.0;
    pub const SCALE_Z_UNC: f64 = 1_000_000.0;
    pub const SCALE_DIST_MPC: f64 = 1_000.0;
    pub const SCALE_DIAM: f64 = 100.0;
    pub const SCALE_DIAM_BA: f64 = 10_000.0;
    pub const SCALE_DIAM_PA: f64 = 100.0;
    pub const SCALE_MAG_KS: f64 = 1_000.0;

    /// Größter ganzzahliger Wert, den `f64` exakt abbildet (2⁵³). Darüber weichen wir auf `REAL` aus.
    const MAX_EXACT_INT_F64: f64 = 9_007_199_254_740_992.0;

    /// Bringt eine endliche Rektaszension nach `[0, 360)`. Fängt auch `-0.0` und winzige negative Werte ab,
    /// die bei `rem_euclid` zu `360.0` gerundet werden.
    pub fn normalize_ra(ra: f64) -> f64 {
        let mut norm = ra.rem_euclid(360.0);
        if norm >= 360.0 || norm == 0.0 {
            norm = 0.0;
        }
        norm
    }

    /// 0,5°-Deklinationsstreifen in `0..=359`. `dec = 90.0` fällt in Streifen `359`.
    pub fn dec_to_zone(dec: f64) -> i32 {
        let raw = ((dec + 90.0) / ZONE_WIDTH_DEG).floor() as i32;
        raw.clamp(0, ZONE_COUNT - 1)
    }

    /// Untere und obere Deklinationsgrenze eines Streifens in Grad.
    pub fn zone_dec_bounds(zone: i32) -> (f64, f64) {
        let low = f64::from(zone) * ZONE_WIDTH_DEG - 90.0;
        let high = (low + ZONE_WIDTH_DEG).min(90.0);
        (low, high)
    }

    /// Speichert endliche Werte als skalierte Ganzzahl (kompakt in SQLite); fehlende oder nicht endliche Werte
    /// werden `NULL`.
    pub fn encode_scaled(value: Option<f64>, scale: f64) -> ValueRef<'static> {
        let Some(v) = value.filter(|v| v.is_finite()) else {
            return ValueRef::Null;
        };
        let scaled = (v * scale).round();
        if scaled.is_finite() && (-MAX_EXACT_INT_F64..=MAX_EXACT_INT_F64).contains(&scaled) {
            ValueRef::Integer(scaled as i64)
        } else {
            ValueRef::Real(v)
        }
    }

    /// Liest einen mit [`encode_scaled`] gespeicherten Wert zurück.
    pub fn decode_scaled(
        row: &rusqlite::Row<'_>,
        idx: usize,
        col_name: &str,
        scale: f64,
    ) -> rusqlite::Result<Option<f64>> {
        match row.get_ref(idx)? {
            ValueRef::Null => Ok(None),
            ValueRef::Integer(n) => Ok(Some((n as f64) / scale)),
            ValueRef::Real(x) => Ok(Some(x)),
            other => Err(rusqlite::Error::InvalidColumnType(idx, col_name.to_owned(), other.data_type())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::schema;
    use rusqlite::types::ValueRef;

    #[test]
    fn normalize_ra_stays_in_half_open_range() {
        assert_eq!(schema::normalize_ra(0.0), 0.0);
        assert_eq!(schema::normalize_ra(-0.0).to_bits(), 0.0_f64.to_bits());
        assert_eq!(schema::normalize_ra(360.0), 0.0);
        assert_eq!(schema::normalize_ra(720.5), 0.5);
        assert_eq!(schema::normalize_ra(-0.25), 359.75);
        assert_eq!(schema::normalize_ra(-1e-18), 0.0);
    }

    #[test]
    fn dec_to_zone_covers_poles_and_equator() {
        assert_eq!(schema::dec_to_zone(-90.0), 0);
        assert_eq!(schema::dec_to_zone(-89.5001), 0);
        assert_eq!(schema::dec_to_zone(-89.5), 1);
        assert_eq!(schema::dec_to_zone(0.0), 180);
        assert_eq!(schema::dec_to_zone(89.5), 359);
        assert_eq!(schema::dec_to_zone(90.0), 359);
        assert_eq!(schema::zone_dec_bounds(0), (-90.0, -89.5));
        assert_eq!(schema::zone_dec_bounds(180), (0.0, 0.5));
        assert_eq!(schema::zone_dec_bounds(359), (89.5, 90.0));
    }

    #[test]
    fn encode_scaled_handles_normal_nan_and_overflow() {
        assert_eq!(schema::encode_scaled(None, schema::SCALE_Z), ValueRef::Null);
        assert_eq!(schema::encode_scaled(Some(f64::NAN), schema::SCALE_Z), ValueRef::Null);
        assert_eq!(schema::encode_scaled(Some(f64::INFINITY), schema::SCALE_Z), ValueRef::Null);
        assert_eq!(schema::encode_scaled(Some(0.0729), schema::SCALE_Z), ValueRef::Integer(72_900));
        assert_eq!(schema::encode_scaled(Some(-0.001001), schema::SCALE_Z), ValueRef::Integer(-1_001));
        assert_eq!(schema::encode_scaled(Some(1e20), schema::SCALE_Z), ValueRef::Real(1e20));
    }
}
