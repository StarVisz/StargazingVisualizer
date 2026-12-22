//! Sternbildlinien für das Observatorium.
//!
//! Daten: „Constellation Lines“ von Marc van der Sluys über `seiza::constellations` (CC BY 4.0). Die Quellenangabe
//! [`CONSTELLATION_LINES_CREDIT`] muss in der App sichtbar sein.

use crate::names;
use crate::wcs::wrap_degrees;
use serde::Serialize;
use std::sync::OnceLock;

/// Quellenangabe, die die Lizenz der Liniendaten verlangt.
pub const CONSTELLATION_LINES_CREDIT: &str = seiza::constellations::ATTRIBUTION;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConstellationFigure {
    /// IAU-Abkürzung, z. B. `Cyg`.
    pub abbreviation: &'static str,
    /// Deutscher Name, z. B. `Schwan`.
    pub german: &'static str,
    /// Lateinischer Name, z. B. `Cygnus`.
    pub latin: &'static str,
    /// Linien als Paare von Himmelspositionen `[[ra, dec], [ra, dec]]` in Grad (ICRS), RA in 0..360.
    pub lines: Vec<[[f64; 2]; 2]>,
    /// Positionen `[ra, dec]` für den Namen: meist eine, bei der Schlange zwei (Kopf und Schwanz).
    pub labels: Vec<[f64; 2]>,
}

static FIGURES: OnceLock<Vec<ConstellationFigure>> = OnceLock::new();

/// Alle 88 Sternbilder in der Reihenfolge von [`crate::names::constellations`], einmal berechnet und danach aus
/// dem Speicher. Namen kommen aus `names`, Linien und Namenspositionen aus `seiza::constellations::figure`.
pub fn constellation_figures() -> &'static [ConstellationFigure] {
    FIGURES.get_or_init(build_figures).as_slice()
}

fn build_figures() -> Vec<ConstellationFigure> {
    names::constellations()
        .iter()
        .map(|entry| {
            let (lines, labels) = match seiza::constellations::figure(entry.abbreviation) {
                Some(figure) => {
                    let lines = figure
                        .segment_positions()
                        .filter(|&((ra1, dec1), (ra2, dec2))| {
                            is_valid_position(ra1, dec1) && is_valid_position(ra2, dec2)
                        })
                        .map(|((ra1, dec1), (ra2, dec2))| {
                            [[wrap_degrees(ra1), dec1], [wrap_degrees(ra2), dec2]]
                        })
                        .collect();
                    let labels = figure
                        .labels
                        .iter()
                        .copied()
                        .filter(|&(ra, dec)| is_valid_position(ra, dec))
                        .map(|(ra, dec)| [wrap_degrees(ra), dec])
                        .collect();
                    (lines, labels)
                }
                None => (Vec::new(), Vec::new()),
            };
            ConstellationFigure {
                abbreviation: entry.abbreviation,
                german: entry.german,
                latin: entry.latin,
                lines,
                labels,
            }
        })
        .collect()
}

fn is_valid_position(ra: f64, dec: f64) -> bool {
    ra.is_finite() && (-90.0..=90.0).contains(&dec)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wcs::separation_deg;

    #[test]
    fn all_88_figures_match_names_and_have_valid_coordinates() {
        let figures = constellation_figures();
        assert_eq!(figures.len(), 88);
        assert!(std::ptr::eq(figures.as_ptr(), constellation_figures().as_ptr()));
        assert!(!CONSTELLATION_LINES_CREDIT.is_empty());

        for (figure, expected) in figures.iter().zip(names::constellations()) {
            assert_eq!(figure.abbreviation, expected.abbreviation);
            assert_eq!(figure.german, expected.german);
            assert_eq!(figure.latin, expected.latin);
            assert!(!figure.lines.is_empty(), "{} hat keine Linien", figure.abbreviation);
            assert!(!figure.labels.is_empty(), "{} hat keine Namensposition", figure.abbreviation);

            for segment in &figure.lines {
                for &[ra, dec] in segment {
                    assert!(ra.is_finite() && dec.is_finite(), "{} nicht endlich", figure.abbreviation);
                    assert!((0.0..360.0).contains(&ra), "{} RA außerhalb 0..360: {ra}", figure.abbreviation);
                    assert!(
                        (-90.0..=90.0).contains(&dec),
                        "{} Dec außerhalb -90..90: {dec}",
                        figure.abbreviation
                    );
                }
            }
            for &[ra, dec] in &figure.labels {
                assert!(ra.is_finite() && dec.is_finite(), "{} Label nicht endlich", figure.abbreviation);
                assert!((0.0..360.0).contains(&ra), "{} Label-RA außerhalb 0..360: {ra}", figure.abbreviation);
                assert!(
                    (-90.0..=90.0).contains(&dec),
                    "{} Label-Dec außerhalb -90..90: {dec}",
                    figure.abbreviation
                );
            }
        }

        let serpens = figures
            .iter()
            .find(|figure| figure.abbreviation == "Ser")
            .expect("Schlange (Ser) fehlt");
        assert_eq!(serpens.labels.len(), 2);
    }

    #[test]
    fn cygnus_figure_reaches_deneb() {
        let cygnus = constellation_figures()
            .iter()
            .find(|figure| figure.abbreviation == "Cyg")
            .expect("Schwan (Cyg) fehlt");
        let deneb = (310.358, 45.280);
        let min_sep = cygnus
            .lines
            .iter()
            .flatten()
            .map(|&[ra, dec]| separation_deg((ra, dec), deneb))
            .fold(f64::INFINITY, f64::min);
        assert!(min_sep <= 0.1, "Nächster Linienendpunkt im Schwan ist {min_sep:.4}° von Deneb entfernt");
    }
}
