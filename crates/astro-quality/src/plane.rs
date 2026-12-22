//! Messebene aus einer FITS-Aufnahme.

use crate::QualityError;
use astro_fits::{BayerPattern, FitsImage};

/// Graustufenbild für die Messung. Zeilen in Dateireihenfolge, Werte als Anteil des Vollausschlags wie bei
/// [`FitsImage::channel`]. NaN ist erlaubt und wird bei der Messung übergangen.
#[derive(Debug, Clone, PartialEq)]
pub struct Plane {
    pub width: u32,
    pub height: u32,
    /// `width * height` Werte, zeilenweise.
    pub data: Vec<f32>,
}

/// Messebene einer Aufnahme in voller Auflösung.
///
/// - Rohaufnahme einer Farbkamera ([`FitsImage::bayer_pattern`] ist `Some`): die Grünebene. An grünen Pixeln der
///   gemessene Wert, an roten und blauen der Mittelwert der vorhandenen grünen Nachbarn links, rechts, oben und unten
///   (am Rand zwei oder drei, NaN-Nachbarn zählen nicht). Keine 2 × 2-Blöcke: Sterne des Seestar sind nur 2 bis 3
///   Pixel breit, halbe Auflösung würde die Schärfe verfälschen.
/// - Ein Kanal ohne `BAYERPAT`: unverändert.
/// - Drei Kanäle: Mittelwert der drei Kanäle je Pixel.
pub fn luminance_plane(image: &FitsImage) -> Result<Plane, QualityError> {
    let layout = image.layout();
    let width = layout.width;
    let height = layout.height;

    if let Some(pattern) = image.bayer_pattern() {
        let mut data = image.channel(0)?;
        interpolate_bayer_green(&mut data, width as usize, height as usize, pattern);
        return Ok(Plane { width, height, data });
    }

    match layout.channels {
        1 => {
            let data = image.channel(0)?;
            Ok(Plane { width, height, data })
        }
        3 => {
            let mut data = image.channel(0)?;
            let g = image.channel(1)?;
            let b = image.channel(2)?;
            average_rgb_channels(&mut data, &g, &b);
            Ok(Plane { width, height, data })
        }
        other => Err(QualityError::Unsupported(format!(
            "Nicht unterstützte Kanalzahl {other} (erwartet 1 oder 3)"
        ))),
    }
}

fn interpolate_bayer_green(raw: &mut [f32], width: usize, height: usize, pattern: BayerPattern) {
    if width == 0 || height == 0 || raw.len() < width.saturating_mul(height) {
        return;
    }

    // Rote und blaue Pixel lesen nur ihre vier orthogonalen grünen Nachbarn; grüne Pixel bleiben
    // unverändert. Dadurch ist die Interpolation direkt im Puffer exakt und spart eine Kopie.
    for y in 0..height {
        let first_x = usize::from(pattern.is_green(0, y as u32));
        let interior_row = y > 0 && y + 1 < height;
        if interior_row {
            let mut x = first_x;
            if x == 0 {
                raw[y * width] = border_green_mean(raw, width, height, 0, y);
                x = 2;
            }
            while x + 1 < width {
                let idx = y * width + x;
                let a = raw[idx - 1];
                let b = raw[idx + 1];
                let c = raw[idx - width];
                let d = raw[idx + width];
                let sum = f64::from(a) + f64::from(b) + f64::from(c) + f64::from(d);
                raw[idx] = if !sum.is_nan() { (sum * 0.25) as f32 } else { mean_non_nan(&[a, b, c, d]) };
                x += 2;
            }
            if x == width - 1 {
                raw[y * width + x] = border_green_mean(raw, width, height, x, y);
            }
        } else {
            let mut x = first_x;
            while x < width {
                raw[y * width + x] = border_green_mean(raw, width, height, x, y);
                x += 2;
            }
        }
    }
}

fn border_green_mean(raw: &[f32], width: usize, height: usize, x: usize, y: usize) -> f32 {
    let idx = y * width + x;
    let mut sum = 0.0_f64;
    let mut count = 0_u32;
    if x > 0 {
        let v = raw[idx - 1];
        if !v.is_nan() {
            sum += f64::from(v);
            count += 1;
        }
    }
    if x + 1 < width {
        let v = raw[idx + 1];
        if !v.is_nan() {
            sum += f64::from(v);
            count += 1;
        }
    }
    if y > 0 {
        let v = raw[idx - width];
        if !v.is_nan() {
            sum += f64::from(v);
            count += 1;
        }
    }
    if y + 1 < height {
        let v = raw[idx + width];
        if !v.is_nan() {
            sum += f64::from(v);
            count += 1;
        }
    }
    if count > 0 { (sum / f64::from(count)) as f32 } else { f32::NAN }
}

fn mean_non_nan(values: &[f32]) -> f32 {
    let mut sum = 0.0_f64;
    let mut count = 0_u32;
    for &v in values {
        if !v.is_nan() {
            sum += f64::from(v);
            count += 1;
        }
    }
    if count > 0 { (sum / f64::from(count)) as f32 } else { f32::NAN }
}

fn average_rgb_channels(r: &mut [f32], g: &[f32], b: &[f32]) {
    for ((rv, &gv), &bv) in r.iter_mut().zip(g).zip(b) {
        let sum = f64::from(*rv) + f64::from(gv) + f64::from(bv);
        *rv = if !sum.is_nan() { (sum / 3.0) as f32 } else { mean_non_nan(&[*rv, gv, bv]) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bayer_grbg_preserves_green_and_interpolates_rb() {
        // 4 × 4 GRBG: Grün auf (x + y) gerade, R/B auf (x + y) ungerade.
        let mut buf = [
            10.0, 99.0, 20.0, 99.0, // y = 0: G R G R
            99.0, 30.0, 99.0, 40.0, // y = 1: B G B G
            50.0, 99.0, 60.0, 99.0, // y = 2: G R G R
            99.0, 70.0, 99.0, 80.0, // y = 3: B G B G
        ];
        interpolate_bayer_green(&mut buf, 4, 4, BayerPattern::Grbg);

        // Grüne Stellen unverändert
        assert!((buf[0] - 10.0).abs() < 1e-6);
        assert!((buf[2] - 20.0).abs() < 1e-6);
        assert!((buf[5] - 30.0).abs() < 1e-6);
        assert!((buf[15] - 80.0).abs() < 1e-6);

        // Oberer Rand (1, 0): Nachbarn (0,0)=10, (2,0)=20, (1,1)=30 -> 20
        assert!((buf[1] - 20.0).abs() < 1e-6);
        // Ecke rechts oben (3, 0): Nachbarn (2,0)=20, (3,1)=40 -> 30
        assert!((buf[3] - 30.0).abs() < 1e-6);
        // Innen (2, 1): Nachbarn (1,1)=30, (3,1)=40, (2,0)=20, (2,2)=60 -> 37.5
        assert!((buf[6] - 37.5).abs() < 1e-6);
        // Ecke links unten (0, 3): Nachbarn (1,3)=70, (0,2)=50 -> 60
        assert!((buf[12] - 60.0).abs() < 1e-6);
    }

    #[test]
    fn bayer_rggb_ignores_nan_neighbors() {
        // 3 × 3 RGGB: Grün auf (x + y) ungerade.
        let mut buf = [99.0, f32::NAN, 99.0, 10.0, 99.0, 30.0, 99.0, 50.0, 99.0];
        interpolate_bayer_green(&mut buf, 3, 3, BayerPattern::Rggb);

        // Mitte (1, 1): Nachbarn oben=NaN, links=10, rechts=30, unten=50 -> 30
        assert!((buf[4] - 30.0).abs() < 1e-6);
        // Ecke (0, 0): Nachbarn rechts=NaN, unten=10 -> 10
        assert!((buf[0] - 10.0).abs() < 1e-6);
        // Ecke (2, 0): Nachbarn links=NaN, unten=30 -> 30
        assert!((buf[2] - 30.0).abs() < 1e-6);
        // Grüne NaN-Stelle bleibt NaN
        assert!(buf[1].is_nan());
    }

    #[test]
    fn bayer_1x1_non_green_becomes_nan() {
        let mut buf = [0.5_f32];
        interpolate_bayer_green(&mut buf, 1, 1, BayerPattern::Rggb);
        assert!(buf[0].is_nan());

        let mut green = [0.5_f32];
        interpolate_bayer_green(&mut green, 1, 1, BayerPattern::Grbg);
        assert!((green[0] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn rgb_average_handles_values_and_nan() {
        let mut r = [0.3_f32, f32::NAN, f32::NAN];
        let g = [0.6_f32, 0.2, f32::NAN];
        let b = [0.9_f32, 0.8, f32::NAN];
        average_rgb_channels(&mut r, &g, &b);

        assert!((r[0] - 0.6).abs() < 1e-6);
        assert!((r[1] - 0.5).abs() < 1e-6);
        assert!(r[2].is_nan());
    }
}
