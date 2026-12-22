//! Stark vergrößerte Ausschnitte einer Rohaufnahme, um die Form einzelner Sterne zu beurteilen.

use crate::{ChannelStats, FitsError, FitsImage, Planar, Rgb8, RowOrder, channel_stats};

const MAX_CROPS: usize = 8;
const MAX_SIDE: u32 = 401;
const MAX_ZOOM: u32 = 16;
const BLACK_SIGMA: f64 = 1.5;
const WHITE_SIGMA: f64 = 46.0;
const GAMMA: f64 = 0.6;

/// Schwarz- und Weißpunkt je Farbkanal. Für zwei Aufnahmen, die verglichen werden, muss derselbe benutzt werden.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CropStretch {
    pub black: [f32; 3],
    pub white: [f32; 3],
}

/// Helligkeit für die Lupe: je Kanal Schwarz bei Median − 1,5 · MADN, Weiß bei Median + 46 · MADN, gemessen am
/// Farbbild halber Größe ([`FitsImage::debayer_half`]), ohne Farbmuster am Bild selbst. Anders als beim Autostretch
/// laufen helle Sterne nicht sofort aus, ihre Form bleibt sichtbar. MADN 0 oder kein gültiger Wert: 0 und 1.
pub fn crop_stretch(image: &FitsImage) -> Result<CropStretch, FitsError> {
    let (planar, _) = load_source_planar(image)?;
    match planar.channels {
        1 => {
            let (b, w) = channel_bounds(channel_stats(planar.channel(0)));
            Ok(CropStretch { black: [b; 3], white: [w; 3] })
        }
        3 => {
            let (br, wr) = channel_bounds(channel_stats(planar.channel(0)));
            let (bg, wg) = channel_bounds(channel_stats(planar.channel(1)));
            let (bb, wb) = channel_bounds(channel_stats(planar.channel(2)));
            Ok(CropStretch { black: [br, bg, bb], white: [wr, wg, wb] })
        }
        other => Err(FitsError::Unsupported(format!(
            "Nicht unterstützte Kanalzahl {other} (erwartet 1 oder 3)"
        ))),
    }
}

/// Quadratische Ausschnitte nebeneinander in einem Bild (ohne Abstand), erster links.
///
/// - `centers`: Mitten in Pixeln der Datei (Spalte, Zeile in Dateireihenfolge, ab 0).
/// - Geschnitten wird aus dem Farbbild halber Größe, bei Bildern ohne Farbmuster aus dem Bild selbst. `side` ist die
///   Kantenlänge dort, also zeigt ein Ausschnitt bei Rohaufnahmen `2 · side` Pixel der Datei. Ungerade, damit die Mitte
///   genau in einem Bildpunkt liegt; ein gerader Wert wird um 1 erhöht.
/// - Jeder Bildpunkt wird zu `zoom × zoom` gleichen Punkten, ohne Weichzeichnen.
/// - Ragt ein Ausschnitt über den Rand, bleibt der Rest schwarz; er wird nicht verschoben.
/// - Wert je Kanal: `((v − black) / (white − black))` auf 0..1 begrenzt, hoch 0,6, mal 255. NaN ist schwarz.
/// - Oben im Ergebnis ist, was auf dem Bildschirm oben ist (`RowOrder::BottomUp` wird gespiegelt wie bei
///   [`crate::fits_preview`]).
/// - Höchstens 8 Ausschnitte, `side` höchstens 401, `zoom` 1 bis 16, sonst `Unsupported`. Keine Mitten: `Unsupported`.
pub fn star_crops(
    image: &FitsImage,
    centers: &[(f32, f32)],
    side: u32,
    zoom: u32,
    stretch: &CropStretch,
) -> Result<Rgb8, FitsError> {
    if centers.is_empty() {
        return Err(FitsError::Unsupported("Mindestens eine Sternmitte erforderlich".into()));
    }
    if centers.len() > MAX_CROPS {
        return Err(FitsError::Unsupported(format!(
            "Höchstens {MAX_CROPS} Ausschnitte erlaubt, erhalten {}",
            centers.len()
        )));
    }
    if side == 0 || side > MAX_SIDE {
        return Err(FitsError::Unsupported(format!(
            "Kantenlänge muss zwischen 1 und {MAX_SIDE} liegen, war {side}"
        )));
    }
    if zoom == 0 || zoom > MAX_ZOOM {
        return Err(FitsError::Unsupported(format!(
            "Vergrößerung muss zwischen 1 und {MAX_ZOOM} liegen, war {zoom}"
        )));
    }

    let (planar, is_debayered) = load_source_planar(image)?;
    if planar.channels != 1 && planar.channels != 3 {
        return Err(FitsError::Unsupported(format!(
            "Nicht unterstützte Kanalzahl {} (erwartet 1 oder 3)",
            planar.channels
        )));
    }

    let odd_side = if side.is_multiple_of(2) { side + 1 } else { side };
    let crop_px = odd_side * zoom;
    let out_w = crop_px * (centers.len() as u32);
    let out_h = crop_px;
    let total_bytes = (out_w as usize)
        .checked_mul(out_h as usize)
        .and_then(|n| n.checked_mul(3))
        .ok_or_else(|| FitsError::Unsupported("Ausgabebild ist zu groß".into()))?;

    let mut pixels = vec![0_u8; total_bytes];
    let (r_plane, g_plane, b_plane) = if planar.channels == 3 {
        (planar.channel(0), planar.channel(1), planar.channel(2))
    } else {
        let gray = planar.channel(0);
        (gray, gray, gray)
    };

    let src_w = i64::from(planar.width);
    let src_h = i64::from(planar.height);
    let src_w_usize = planar.width as usize;
    let flip_y = planar.row_order == RowOrder::BottomUp;
    let half = i64::from(odd_side / 2);
    let zoom_usize = zoom as usize;
    let out_row_bytes = (out_w as usize) * 3;
    let crop_row_bytes = (crop_px as usize) * 3;

    for (crop_idx, &(raw_cx, raw_cy)) in centers.iter().enumerate() {
        let (Some(cx), Some(cy)) =
            (center_to_pixel(raw_cx, is_debayered), center_to_pixel(raw_cy, is_debayered))
        else {
            continue;
        };
        let x_base_bytes = crop_idx * crop_row_bytes;

        for ry in 0..odd_side {
            let src_y = if flip_y { cy + half - i64::from(ry) } else { cy + i64::from(ry) - half };
            if !(0..src_h).contains(&src_y) {
                continue;
            }
            let src_row_off = (src_y as usize) * src_w_usize;
            let dst_y0 = (ry as usize) * zoom_usize;
            let row0_start = dst_y0 * out_row_bytes + x_base_bytes;

            for rx in 0..odd_side {
                let src_x = cx + i64::from(rx) - half;
                if !(0..src_w).contains(&src_x) {
                    continue;
                }
                let src_idx = src_row_off + (src_x as usize);
                let rgb = [
                    map_channel(r_plane[src_idx], stretch.black[0], stretch.white[0]),
                    map_channel(g_plane[src_idx], stretch.black[1], stretch.white[1]),
                    map_channel(b_plane[src_idx], stretch.black[2], stretch.white[2]),
                ];
                let px_start = row0_start + (rx as usize) * zoom_usize * 3;
                for zx in 0..zoom_usize {
                    let off = px_start + zx * 3;
                    pixels[off..off + 3].copy_from_slice(&rgb);
                }
            }

            for zy in 1..zoom_usize {
                let rowz_start = (dst_y0 + zy) * out_row_bytes + x_base_bytes;
                pixels.copy_within(row0_start..row0_start + crop_row_bytes, rowz_start);
            }
        }
    }

    Ok(Rgb8 { width: out_w, height: out_h, pixels })
}

fn load_source_planar(image: &FitsImage) -> Result<(Planar, bool), FitsError> {
    if let Some(debayered) = image.debayer_half() {
        Ok((debayered?, true))
    } else {
        Ok((image.downsampled(1)?, false))
    }
}

fn channel_bounds(stats: ChannelStats) -> (f32, f32) {
    if !stats.median.is_finite() || !stats.madn.is_finite() || stats.madn <= 0.0 {
        return (0.0, 1.0);
    }
    let med = f64::from(stats.median);
    let madn = f64::from(stats.madn);
    let black = (med - BLACK_SIGMA * madn) as f32;
    let white = (med + WHITE_SIGMA * madn) as f32;
    if black.is_finite() && white.is_finite() && white > black { (black, white) } else { (0.0, 1.0) }
}

fn center_to_pixel(coord: f32, is_debayered: bool) -> Option<i64> {
    if !coord.is_finite() {
        return None;
    }
    let mapped = if is_debayered { (f64::from(coord) - 0.5) * 0.5 } else { f64::from(coord) };
    let rounded = mapped.round();
    if !(-1_000_000_000.0..=5_000_000_000.0).contains(&rounded) {
        return None;
    }
    Some(rounded as i64)
}

fn map_channel(v: f32, black: f32, white: f32) -> u8 {
    if !v.is_finite() || !black.is_finite() || !white.is_finite() {
        return 0;
    }
    let span = f64::from(white) - f64::from(black);
    if !span.is_finite() || span <= 0.0 {
        return if f64::from(v) <= f64::from(black) { 0 } else { 255 };
    }
    let norm = ((f64::from(v) - f64::from(black)) / span).clamp(0.0, 1.0);
    if norm <= 0.0 {
        return 0;
    }
    (norm.powf(GAMMA) * 255.0).round().clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    fn pad_card(raw: &[u8]) -> [u8; 80] {
        assert!(raw.len() <= 80, "FITS-Karte länger als 80 Bytes");
        let mut card = [b' '; 80];
        card[..raw.len()].copy_from_slice(raw);
        card
    }

    fn write_fits_bytes(path: &Path, cards: &[&[u8]], data: &[u8]) {
        let mut bytes = Vec::new();
        for card in cards {
            bytes.extend_from_slice(&pad_card(card));
        }
        bytes.extend_from_slice(&pad_card(b"END"));
        let padded_len = bytes.len().div_ceil(2880) * 2880;
        bytes.resize(padded_len, b' ');
        bytes.extend_from_slice(data);
        fs::write(path, bytes).expect("FITS-Testdatei schreiben");
    }

    fn write_u16_bzero_fits(path: &Path, width: u32, height: u32, pixels: &[u16], extra_cards: &[&[u8]]) {
        assert_eq!(pixels.len(), (width as usize) * (height as usize));
        let naxis1 = format!("NAXIS1  = {width:>20}");
        let naxis2 = format!("NAXIS2  = {height:>20}");
        let mut cards: Vec<&[u8]> = vec![
            b"SIMPLE  =                    T",
            b"BITPIX  =                   16",
            b"NAXIS   =                    2",
            naxis1.as_bytes(),
            naxis2.as_bytes(),
            b"BZERO   =                32768",
            b"BSCALE  =                    1",
        ];
        cards.extend_from_slice(extra_cards);

        let mut data = Vec::with_capacity(pixels.len() * 2);
        for &u in pixels {
            let stored = (u as i32 - 32768) as i16;
            data.extend_from_slice(&stored.to_be_bytes());
        }
        write_fits_bytes(path, &cards, &data);
    }

    fn write_f32_fits(path: &Path, width: u32, height: u32, pixels: &[f32], extra_cards: &[&[u8]]) {
        assert_eq!(pixels.len(), (width as usize) * (height as usize));
        let naxis1 = format!("NAXIS1  = {width:>20}");
        let naxis2 = format!("NAXIS2  = {height:>20}");
        let mut cards: Vec<&[u8]> = vec![
            b"SIMPLE  =                    T",
            b"BITPIX  =                  -32",
            b"NAXIS   =                    2",
            naxis1.as_bytes(),
            naxis2.as_bytes(),
        ];
        cards.extend_from_slice(extra_cards);

        let mut data = Vec::with_capacity(pixels.len() * 4);
        for &v in pixels {
            data.extend_from_slice(&v.to_be_bytes());
        }
        write_fits_bytes(path, &cards, &data);
    }

    fn pixel_at(img: &Rgb8, x: u32, y: u32) -> [u8; 3] {
        let off = ((y as usize) * (img.width as usize) + (x as usize)) * 3;
        [img.pixels[off], img.pixels[off + 1], img.pixels[off + 2]]
    }

    fn bayer_offsets(pattern: &str) -> [(usize, usize); 4] {
        // [R, G1, G2, B] innerhalb eines 2x2-Blocks.
        match pattern {
            "RGGB" => [(0, 0), (1, 0), (0, 1), (1, 1)],
            "GRBG" => [(1, 0), (0, 0), (1, 1), (0, 1)],
            "GBRG" => [(0, 1), (0, 0), (1, 1), (1, 0)],
            "BGGR" => [(1, 1), (1, 0), (0, 1), (0, 0)],
            other => panic!("unbekanntes Farbmuster {other}"),
        }
    }

    #[test]
    fn bayer_patterns_colors_positions_and_row_order_mirroring() {
        let dir = tempfile::tempdir().expect("Temp-Ordner");
        let stretch = CropStretch { black: [0.0; 3], white: [1.0; 3] };

        for pattern in ["RGGB", "GRBG", "GBRG", "BGGR"] {
            let [r_off, g1_off, g2_off, b_off] = bayer_offsets(pattern);
            let w = 16_usize;
            let h = 16_usize;
            let mut raw = vec![1000_u16; w * h];

            // Block (3, 2) -> reines Rot in der Mitte; Block (4, 2) -> reines Grün rechts daneben;
            // Block (3, 3) -> reines Blau eine Zeile höher in Dateireihenfolge (oben bei BottomUp, unten bei TopDown).
            raw[(2 * 2 + r_off.1) * w + (2 * 3 + r_off.0)] = 65535;
            raw[(2 * 2 + g1_off.1) * w + (2 * 4 + g1_off.0)] = 65535;
            raw[(2 * 2 + g2_off.1) * w + (2 * 4 + g2_off.0)] = 65535;
            raw[(2 * 3 + b_off.1) * w + (2 * 3 + b_off.0)] = 65535;

            let bayer_card = format!("BAYERPAT= '{pattern}'");
            for (top_down, name) in [(false, "bu"), (true, "td")] {
                let path = dir.path().join(format!("{pattern}_{name}.fit"));
                let mut cards: Vec<&[u8]> = vec![bayer_card.as_bytes()];
                if top_down {
                    cards.push(b"ROWORDER= 'TOP-DOWN'");
                }
                write_u16_bzero_fits(&path, w as u32, h as u32, &raw, &cards);

                let img = FitsImage::open(&path).expect("FITS öffnen");
                // Dateipixel (6, 4) und (7, 5) liegen beide in Block (3, 2), Mitte ist (6.5, 4.5).
                for center in [(6.5_f32, 4.5_f32), (6.0, 4.0), (7.0, 5.0)] {
                    let out = star_crops(&img, &[center], 5, 1, &stretch).expect("star_crops");
                    assert_eq!((out.width, out.height), (5, 5));

                    let mid = pixel_at(&out, 2, 2);
                    assert_eq!(mid[0], 255, "{pattern}/{name}: Mitte muss rot sein: {mid:?}");
                    assert!(mid[1] < 30 && mid[2] < 30, "{pattern}/{name}: {mid:?}");

                    let right = pixel_at(&out, 3, 2);
                    assert_eq!(right[1], 255, "{pattern}/{name}: rechts muss grün sein: {right:?}");
                    assert!(right[0] < 30 && right[2] < 30, "{pattern}/{name}: {right:?}");

                    let (blue_y, bg_y) = if top_down { (3, 1) } else { (1, 3) };
                    let blue = pixel_at(&out, 2, blue_y);
                    let bg = pixel_at(&out, 2, bg_y);
                    assert_eq!(blue[2], 255, "{pattern}/{name}: Blau an falscher Zeile: {blue:?}");
                    assert!(blue[0] < 30 && blue[1] < 30, "{pattern}/{name}: {blue:?}");
                    assert!(bg[0] < 30 && bg[1] < 30 && bg[2] < 30, "{pattern}/{name}: {bg:?}");
                }
            }
        }

        // Auch 16-Bit-Graustufen ohne BAYERPAT mit BottomUp und TopDown prüfen.
        let w = 12_usize;
        let h = 12_usize;
        let mut mono = vec![1000_u16; w * h];
        mono[4 * w + 5] = 65535;
        mono[5 * w + 5] = 40000;

        for (top_down, name) in [(false, "mono_bu"), (true, "mono_td")] {
            let path = dir.path().join(format!("{name}.fit"));
            let extra: &[&[u8]] = if top_down { &[b"ROWORDER= 'TOP-DOWN'"] } else { &[] };
            write_u16_bzero_fits(&path, w as u32, h as u32, &mono, extra);
            let img = FitsImage::open(&path).expect("Mono-FITS öffnen");
            let out = star_crops(&img, &[(5.0, 4.0)], 5, 1, &stretch).expect("Mono star_crops");

            assert_eq!(pixel_at(&out, 2, 2), [255, 255, 255]);
            let expected_marker = (((40000.0_f64 / 65535.0).powf(GAMMA)) * 255.0).round() as u8;
            let (marker_y, bg_y) = if top_down { (3, 1) } else { (1, 3) };
            assert_eq!(pixel_at(&out, 2, marker_y), [expected_marker; 3]);
            assert!(pixel_at(&out, 2, bg_y)[0] < 30);
        }
    }

    #[test]
    fn zoom_4_side_by_side_black_border_even_side_and_nan_pixel() {
        let dir = tempfile::tempdir().expect("Temp-Ordner");
        let w = 10_usize;
        let h = 10_usize;
        let mut mono = vec![10000_u16; w * h];
        mono[0] = 65535;
        mono[5 * w + 5] = 40000;

        let path = dir.path().join("zoom_layout.fit");
        write_u16_bzero_fits(&path, w as u32, h as u32, &mono, &[b"ROWORDER= 'TOP-DOWN'"]);
        let img = FitsImage::open(&path).expect("FITS öffnen");
        let stretch = CropStretch { black: [0.0; 3], white: [1.0; 3] };

        // Gerades side = 4 wird zu 5; mit zoom = 4 und 2 Ausschnitten -> 40 x 20.
        let out = star_crops(&img, &[(0.0, 0.0), (5.0, 5.0)], 4, 4, &stretch).expect("star_crops");
        assert_eq!((out.width, out.height), (40, 20));

        let expected_bg = (((10000.0_f64 / 65535.0).powf(GAMMA)) * 255.0).round() as u8;
        let expected_second = (((40000.0_f64 / 65535.0).powf(GAMMA)) * 255.0).round() as u8;

        // Erster Ausschnitt (links, x = 0..20) bei (0, 0): oben und links außerhalb des Bildes -> schwarz.
        for y in 0..8 {
            for x in 0..20 {
                assert_eq!(pixel_at(&out, x, y), [0, 0, 0], "oberer Rand ({x},{y}) nicht schwarz");
            }
        }
        for y in 8..20 {
            for x in 0..8 {
                assert_eq!(pixel_at(&out, x, y), [0, 0, 0], "linker Rand ({x},{y}) nicht schwarz");
            }
        }
        // Mitte des ersten Ausschnitts (rx=2, ry=2) -> 4x4 weiße Pixel bei x=8..12, y=8..12.
        for y in 8..12 {
            for x in 8..12 {
                assert_eq!(pixel_at(&out, x, y), [255, 255, 255], "4x4-Block ({x},{y})");
            }
        }
        // Rechter Nachbar (rx=3, ry=2) -> 4x4 identische Hintergrundpixel bei x=12..16, y=8..12.
        for y in 8..12 {
            for x in 12..16 {
                assert_eq!(pixel_at(&out, x, y), [expected_bg; 3], "Nachbarblock ({x},{y})");
            }
        }

        // Zweiter Ausschnitt (rechts, x = 20..40) bei (5, 5): komplett im Bild.
        for y in 8..12 {
            for x in 28..32 {
                assert_eq!(pixel_at(&out, x, y), [expected_second; 3], "zweiter Ausschnitt Mitte ({x},{y})");
            }
        }
        for y in 0..4 {
            for x in 20..24 {
                assert_eq!(pixel_at(&out, x, y), [expected_bg; 3], "zweiter Ausschnitt Ecke ({x},{y})");
            }
        }

        // NaN-Pixel im Bild wird schwarz.
        let nan_path = dir.path().join("nan_pixel.fit");
        let mut f32_px = vec![0.5_f32; 9];
        f32_px[4] = f32::NAN;
        write_f32_fits(&nan_path, 3, 3, &f32_px, &[b"ROWORDER= 'TOP-DOWN'"]);
        let nan_img = FitsImage::open(&nan_path).expect("Float-FITS öffnen");
        let nan_out = star_crops(&nan_img, &[(1.0, 1.0)], 3, 1, &stretch).expect("NaN star_crops");
        assert_eq!(pixel_at(&nan_out, 1, 1), [0, 0, 0]);
        let expected_half = (0.5_f64.powf(GAMMA) * 255.0).round() as u8;
        assert_eq!(pixel_at(&nan_out, 0, 0), [expected_half; 3]);
    }

    #[test]
    fn error_cases_and_nan_center() {
        let dir = tempfile::tempdir().expect("Temp-Ordner");
        let path = dir.path().join("errors.fit");
        write_u16_bzero_fits(&path, 8, 8, &[20000_u16; 64], &[b"BAYERPAT= 'GRBG'"]);
        let img = FitsImage::open(&path).expect("FITS öffnen");
        let stretch = CropStretch { black: [0.0; 3], white: [1.0; 3] };

        assert!(matches!(star_crops(&img, &[], 5, 1, &stretch), Err(FitsError::Unsupported(_))));

        let nine = [(2.0_f32, 2.0_f32); 9];
        assert!(matches!(star_crops(&img, &nine, 5, 1, &stretch), Err(FitsError::Unsupported(_))));

        assert!(matches!(star_crops(&img, &[(2.0, 2.0)], 5, 0, &stretch), Err(FitsError::Unsupported(_))));
        assert!(matches!(star_crops(&img, &[(2.0, 2.0)], 5, 17, &stretch), Err(FitsError::Unsupported(_))));
        assert!(matches!(star_crops(&img, &[(2.0, 2.0)], 0, 1, &stretch), Err(FitsError::Unsupported(_))));
        assert!(matches!(star_crops(&img, &[(2.0, 2.0)], 402, 1, &stretch), Err(FitsError::Unsupported(_))));
        assert!(matches!(star_crops(&img, &[(2.0, 2.0)], 403, 1, &stretch), Err(FitsError::Unsupported(_))));

        // NaN- und Inf-Mitten: schwarzer Ausschnitt, keine Panik.
        let nan_out =
            star_crops(&img, &[(f32::NAN, 2.0), (2.0, f32::NAN), (f32::INFINITY, 2.0)], 5, 2, &stretch)
                .expect("NaN-Mitten ohne Panik");
        assert_eq!((nan_out.width, nan_out.height), (30, 10));
        assert!(nan_out.pixels.iter().all(|&b| b == 0));
    }

    #[test]
    fn crop_stretch_known_median_madn_and_constant_images() {
        let dir = tempfile::tempdir().expect("Temp-Ordner");

        // 12x6 GRBG -> 6x3 = 18 RGB-Blöcke mit je 6x (m-d), 6x m, 6x (m+d): exakter Median m und MAD d.
        let w = 12_usize;
        let h = 6_usize;
        let mut raw = vec![0_u16; w * h];
        let channels = [(10_000_i32, 200_i32), (20_000_i32, 400_i32), (30_000_i32, 600_i32)];
        for oy in 0..3 {
            for ox in 0..6 {
                let idx = oy * 6 + ox;
                let sign = match idx % 3 {
                    0 => -1,
                    1 => 0,
                    _ => 1,
                };
                let r = (channels[0].0 + sign * channels[0].1) as u16;
                let g = (channels[1].0 + sign * channels[1].1) as u16;
                let b = (channels[2].0 + sign * channels[2].1) as u16;
                // GRBG: (0,0)=G, (1,0)=R, (0,1)=B, (1,1)=G
                raw[(2 * oy) * w + (2 * ox)] = g;
                raw[(2 * oy) * w + (2 * ox + 1)] = r;
                raw[(2 * oy + 1) * w + (2 * ox)] = b;
                raw[(2 * oy + 1) * w + (2 * ox + 1)] = g;
            }
        }
        let bayer_path = dir.path().join("stretch_grbg.fit");
        write_u16_bzero_fits(&bayer_path, w as u32, h as u32, &raw, &[b"BAYERPAT= 'GRBG'"]);
        let bayer_img = FitsImage::open(&bayer_path).expect("Bayer-FITS öffnen");
        let st = crop_stretch(&bayer_img).expect("crop_stretch Bayer");

        for (ch, &(med_u16, dev_u16)) in channels.iter().enumerate() {
            let med = f64::from(med_u16) / 65535.0;
            let madn = 1.4826 * (f64::from(dev_u16) / 65535.0);
            let exp_black = (med - BLACK_SIGMA * madn) as f32;
            let exp_white = (med + WHITE_SIGMA * madn) as f32;
            assert!(
                (st.black[ch] - exp_black).abs() < 1e-5,
                "Kanal {ch} black: erwartet {exp_black}, erhalten {}",
                st.black[ch]
            );
            assert!(
                (st.white[ch] - exp_white).abs() < 1e-5,
                "Kanal {ch} white: erwartet {exp_white}, erhalten {}",
                st.white[ch]
            );
        }

        // Graustufenbild ohne BAYERPAT mit bekanntem Median und MADN.
        let mut mono = [0_u16; 18];
        for (idx, px) in mono.iter_mut().enumerate() {
            let sign = match idx % 3 {
                0 => -1_i32,
                1 => 0,
                _ => 1,
            };
            *px = (15_000_i32 + sign * 300) as u16;
        }
        let mono_path = dir.path().join("stretch_mono.fit");
        write_u16_bzero_fits(&mono_path, 6, 3, &mono, &[]);
        let mono_img = FitsImage::open(&mono_path).expect("Mono-FITS öffnen");
        let mono_st = crop_stretch(&mono_img).expect("crop_stretch Mono");
        let exp_mono_med = 15_000.0_f64 / 65535.0;
        let exp_mono_madn = 1.4826 * (300.0_f64 / 65535.0);
        let exp_mono_black = (exp_mono_med - BLACK_SIGMA * exp_mono_madn) as f32;
        let exp_mono_white = (exp_mono_med + WHITE_SIGMA * exp_mono_madn) as f32;
        for ch in 0..3 {
            assert!((mono_st.black[ch] - exp_mono_black).abs() < 1e-5);
            assert!((mono_st.white[ch] - exp_mono_white).abs() < 1e-5);
        }

        // Konstantes Bild (ungleich 0 und gleich 0) sowie reines NaN-Bild ergeben 0 und 1.
        let const_path = dir.path().join("const.fit");
        write_u16_bzero_fits(&const_path, 8, 8, &[12_345_u16; 64], &[b"BAYERPAT= 'GRBG'"]);
        let const_img = FitsImage::open(&const_path).expect("konstantes FITS öffnen");
        assert_eq!(crop_stretch(&const_img).expect("konstant"), CropStretch { black: [0.0; 3], white: [1.0; 3] });

        let zero_path = dir.path().join("zero.fit");
        write_u16_bzero_fits(&zero_path, 8, 8, &[0_u16; 64], &[]);
        let zero_img = FitsImage::open(&zero_path).expect("Null-FITS öffnen");
        assert_eq!(crop_stretch(&zero_img).expect("Null"), CropStretch { black: [0.0; 3], white: [1.0; 3] });

        let nan_path = dir.path().join("all_nan.fit");
        write_f32_fits(&nan_path, 4, 4, &[f32::NAN; 16], &[]);
        let nan_img = FitsImage::open(&nan_path).expect("NaN-FITS öffnen");
        assert_eq!(crop_stretch(&nan_img).expect("NaN"), CropStretch { black: [0.0; 3], white: [1.0; 3] });
    }
}
