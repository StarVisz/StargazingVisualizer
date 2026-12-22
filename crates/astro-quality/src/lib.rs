//! Qualität von Einzelaufnahmen: Himmelshintergrund, Rauschen, Sterne (Zahl, Schärfe, Rundheit) und Spuren von
//! Satelliten oder Flugzeugen. Liest Bilder nur, schreibt nie hinein.
//!
//! Ablauf: [`luminance_plane`] macht aus einer FITS-Aufnahme eine Messebene, [`measure`] misst sie. [`measure_file`]
//! macht beides. Die App misst viele Aufnahmen parallel, eine einzelne Messung bleibt deshalb einfädig.

mod background;
mod compare;
mod error;
mod plane;
mod stars;
mod trails;

pub use compare::{StarSpot, bright_stars, match_stars};
pub use error::QualityError;
pub use plane::{Plane, luminance_plane};

use serde::{Deserialize, Serialize};
use std::path::Path;

/// Fassung der Messung. Ändert sich das Verfahren so, dass alte Werte nicht mehr vergleichbar sind, wird sie erhöht;
/// die App misst dann neu. Fassung 2 (2026-12-16): Nebelkanten gelten nicht mehr als Spuren.
pub const QUALITY_VERSION: u32 = 2;

/// Bogensekunden je Millimeter Brennweite bei 1 µm Pixelgröße (`180 · 3600 / (π · 1000)`).
const ARCSEC_PER_UM_MM: f64 = 206.264_806_247_096_36;

/// Einstellungen der Messung. Die Vorgaben passen zu Rohaufnahmen des Seestar S30 Pro (2160 × 3840, 16 Bit, Bayer).
#[derive(Debug, Clone, PartialEq)]
pub struct QualityConfig {
    /// Ein Pixel gehört zu einem Stern, wenn es so viele Rauschbreiten über dem Hintergrund liegt.
    pub detection_sigma: f32,
    /// Kantenlänge der Felder, aus denen der Hintergrund geschätzt wird, in Pixeln der Messebene.
    pub tile: u32,
    /// Kleinere zusammenhängende Flächen sind heiße Pixel oder Rauschen, keine Sterne.
    pub min_area: u32,
    /// Ab diesem Anteil des Vollausschlags gilt ein Stern als gesättigt und zählt nicht für Schärfe und Rundheit.
    pub saturation: f32,
    /// Sterne, deren Mitte näher als so viele Pixel am Rand liegt, werden nicht vermessen.
    pub border: u32,
    /// Höchstens so viele Sterne (die hellsten ungesättigten) werden für Schärfe und Rundheit vermessen.
    pub max_measured: usize,
}

impl Default for QualityConfig {
    fn default() -> Self {
        QualityConfig {
            detection_sigma: 5.0,
            tile: 64,
            min_area: 5,
            saturation: 0.95,
            border: 16,
            max_measured: 1500,
        }
    }
}

/// Ergebnis für eine Aufnahme. Helligkeiten als Anteil des Vollausschlags (16 Bit: ADU / 65535), Längen in Pixeln
/// der Datei.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameQuality {
    /// Median des Himmelshintergrunds.
    pub background: f32,
    /// Rauschen des Hintergrunds, 1,4826 · MAD.
    pub noise: f32,
    /// Erkannte Sterne einschließlich gesättigter, ohne Spuren.
    pub stars: u32,
    /// Davon gesättigt.
    pub saturated: u32,
    /// Median der Halbwertsbreite. `None` bei weniger als 5 vermessenen Sternen.
    pub fwhm: Option<f32>,
    /// Median des Halbfluss-Durchmessers (HFD). `None` bei weniger als 5 vermessenen Sternen.
    pub hfd: Option<f32>,
    /// Median der Exzentrizität, 0 = rund, 1 = Strich. `None` bei weniger als 5 vermessenen Sternen.
    pub eccentricity: Option<f32>,
    /// Gefundene Spuren von Satelliten oder Flugzeugen.
    pub trails: Vec<Trail>,
    /// Bogensekunden je Pixel aus `FOCALLEN` und `XPIXSZ` (mal `XBINNING`), falls im Kopf. Nur [`measure_file`]
    /// füllt das aus.
    pub pixel_scale: Option<f32>,
}

impl FrameQuality {
    fn empty() -> Self {
        Self {
            background: 0.0,
            noise: 0.0,
            stars: 0,
            saturated: 0,
            fwhm: None,
            hfd: None,
            eccentricity: None,
            trails: Vec::new(),
            pixel_scale: None,
        }
    }
}

/// Eine Spur als Strecke in Pixeln der Datei (Spalte, Zeile in Dateireihenfolge, ab 0).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Trail {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

/// Misst eine Messebene. Leere, zu kleine (unter 3 × 3) oder nur aus NaN bestehende Ebenen ergeben ein Ergebnis mit
/// 0 Sternen, `None` für Schärfe und Rundheit und Hintergrund und Rauschen 0, nie eine Panik.
pub fn measure(plane: &Plane, config: &QualityConfig) -> FrameQuality {
    let Some(expected_len) = (plane.width as usize).checked_mul(plane.height as usize) else {
        return FrameQuality::empty();
    };
    if plane.width < 3 || plane.height < 3 || plane.data.len() != expected_len {
        return FrameQuality::empty();
    }

    let Some(bg) = background::estimate_background(plane, config.tile) else {
        return FrameQuality::empty();
    };

    if !bg.noise.is_finite()
        || bg.noise <= 0.0
        || !config.detection_sigma.is_finite()
        || config.detection_sigma <= 0.0
    {
        return FrameQuality {
            background: bg.background,
            noise: if bg.noise.is_finite() && bg.noise > 0.0 { bg.noise } else { 0.0 },
            stars: 0,
            saturated: 0,
            fwhm: None,
            hfd: None,
            eccentricity: None,
            trails: Vec::new(),
            pixel_scale: None,
        };
    }

    let star_summary = stars::detect_and_measure(plane, &bg, config);
    let trails = trails::detect_trails(plane, &bg, &star_summary.footprints);

    FrameQuality {
        background: bg.background,
        noise: bg.noise,
        stars: star_summary.stars,
        saturated: star_summary.saturated,
        fwhm: star_summary.fwhm,
        hfd: star_summary.hfd,
        eccentricity: star_summary.eccentricity,
        trails,
        pixel_scale: None,
    }
}

/// Öffnet die Datei nur lesend, bildet die Messebene und misst sie. Füllt zusätzlich `pixel_scale`.
pub fn measure_file(path: &Path, config: &QualityConfig) -> Result<FrameQuality, QualityError> {
    let image = astro_fits::FitsImage::open(path)?;
    let plane = luminance_plane(&image)?;
    let mut quality = measure(&plane, config);
    quality.pixel_scale = pixel_scale_from_header(image.header());
    Ok(quality)
}

fn pixel_scale_from_header(header: &astro_fits::Header) -> Option<f32> {
    let xpixsz = header.float("XPIXSZ")?;
    let focallen = header.float("FOCALLEN")?;
    let xbinning = header.float("XBINNING").unwrap_or(1.0);
    if xpixsz <= 0.0 || focallen <= 0.0 || xbinning <= 0.0 {
        return None;
    }
    let scale = ARCSEC_PER_UM_MM * xpixsz * xbinning / focallen;
    (scale.is_finite() && scale > 0.0).then_some(scale as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fits_header_from_cards(cards: &[&str]) -> astro_fits::Header {
        let mut bytes = Vec::new();
        for card in cards {
            let mut buf = [b' '; 80];
            let src = card.as_bytes();
            let len = src.len().min(80);
            buf[..len].copy_from_slice(&src[..len]);
            bytes.extend_from_slice(&buf);
        }
        let mut end = [b' '; 80];
        end[..3].copy_from_slice(b"END");
        bytes.extend_from_slice(&end);
        let rem = bytes.len() % 2880;
        if rem != 0 {
            bytes.resize(bytes.len() + (2880 - rem), b' ');
        }
        astro_fits::Header::parse(&bytes).expect("gültiger FITS-Kopf")
    }

    #[test]
    fn pixel_scale_seestar_and_binning() {
        let h1 = fits_header_from_cards(&[
            "SIMPLE  =                    T",
            "XPIXSZ  =                  2.9",
            "FOCALLEN=                 160.",
        ]);
        let scale1 = pixel_scale_from_header(&h1).expect("Maßstab erwartet");
        assert!((scale1 - 3.7385).abs() < 0.001, "scale={scale1}");

        let h2 = fits_header_from_cards(&[
            "SIMPLE  =                    T",
            "XPIXSZ  =                  2.9",
            "XBINNING=                    2",
            "FOCALLEN=                 160.",
        ]);
        let scale2 = pixel_scale_from_header(&h2).expect("Maßstab mit Binning erwartet");
        assert!((scale2 - 2.0 * scale1).abs() < 0.002, "scale2={scale2}");

        let bad = fits_header_from_cards(&[
            "SIMPLE  =                    T",
            "XPIXSZ  =                  2.9",
            "FOCALLEN=                   0.",
        ]);
        assert!(pixel_scale_from_header(&bad).is_none());
    }

    #[test]
    fn measure_handles_degenerate_planes_and_configs() {
        let cfg = QualityConfig::default();

        for plane in [
            Plane { width: 0, height: 0, data: Vec::new() },
            Plane { width: 1, height: 1, data: vec![0.5] },
            Plane { width: 2, height: 2, data: vec![0.5; 4] },
            Plane { width: 10, height: 10, data: vec![0.5; 5] },
            Plane { width: 16, height: 16, data: vec![f32::NAN; 256] },
            Plane { width: 16, height: 16, data: vec![f32::INFINITY; 256] },
        ] {
            let q = measure(&plane, &cfg);
            assert_eq!(q.stars, 0);
            assert_eq!(q.background.to_bits(), 0.0_f32.to_bits());
            assert_eq!(q.noise.to_bits(), 0.0_f32.to_bits());
            assert!(q.fwhm.is_none());
            assert!(q.trails.is_empty());
        }

        let ones = Plane { width: 32, height: 32, data: vec![1.0; 1024] };
        let q_ones = measure(&ones, &cfg);
        assert_eq!(q_ones.stars, 0);
        assert!((q_ones.background - 1.0).abs() < 1e-6);
        assert_eq!(q_ones.noise.to_bits(), 0.0_f32.to_bits());

        let bad_cfg = QualityConfig {
            detection_sigma: -2.0,
            tile: 0,
            min_area: 0,
            border: 9999,
            max_measured: 0,
            ..QualityConfig::default()
        };
        let zeros = Plane { width: 32, height: 32, data: vec![0.0; 1024] };
        let q_bad = measure(&zeros, &bad_cfg);
        assert_eq!(q_bad.stars, 0);
    }
}
