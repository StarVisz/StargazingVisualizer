//! Himmelshintergrund und Rauschen aus Feldern (Median und MAD, Sterne werden weggeschnitten).

use crate::Plane;

const MAD_TO_SIGMA: f64 = 1.4826;
const CLIP_KAPPA: f64 = 3.0;
const CLIP_ROUNDS: usize = 3;
const DEFAULT_TILE: u32 = 64;
const MIN_TILE: u32 = 4;
const TARGET_TILE_SAMPLES: usize = 512;

/// Geglättetes Hintergrundmodell über dem Feldraster samt globalem Hintergrund und Rauschen.
pub(crate) struct BackgroundModel {
    pub(crate) background: f32,
    pub(crate) noise: f32,
    pub(crate) nx: usize,
    grid: Vec<f32>,
    x_interp: Vec<(usize, usize, f32)>,
    y_interp: Vec<(usize, usize, f32)>,
}

impl BackgroundModel {
    /// Bilinear interpolierter Hintergrund an Pixel `(x, y)`.
    #[inline]
    pub(crate) fn at(&self, x: usize, y: usize) -> f32 {
        let (tx0, tx1, wx) = self.x_interp[x];
        let (ty0, ty1, wy) = self.y_interp[y];
        let r0 = ty0 * self.nx;
        let r1 = ty1 * self.nx;
        let top = self.grid[r0 + tx0] + wx * (self.grid[r0 + tx1] - self.grid[r0 + tx0]);
        let bot = self.grid[r1 + tx0] + wx * (self.grid[r1 + tx1] - self.grid[r1 + tx0]);
        top + wy * (bot - top)
    }

    /// Interpoliert die Feldspalten einmal vertikal für Zeile `y`, damit die innere x-Schleife
    /// nur noch eine lineare Interpolation pro Pixel braucht.
    #[inline]
    pub(crate) fn row_tiles(&self, y: usize, out: &mut [f32]) {
        let (ty0, ty1, wy) = self.y_interp[y];
        let r0 = &self.grid[ty0 * self.nx..(ty0 + 1) * self.nx];
        let r1 = &self.grid[ty1 * self.nx..(ty1 + 1) * self.nx];
        for ((dst, &v0), &v1) in out.iter_mut().zip(r0).zip(r1) {
            *dst = v0 + wy * (v1 - v0);
        }
    }

    #[inline]
    pub(crate) fn x_interp(&self) -> &[(usize, usize, f32)] {
        &self.x_interp
    }
}

/// Schätzt Hintergrund und Rauschen einer Ebene. Liefert `None`, wenn kein einziges Feld
/// mindestens zur Hälfte aus endlichen Werten besteht.
pub(crate) fn estimate_background(plane: &Plane, tile_size: u32) -> Option<BackgroundModel> {
    let w = plane.width as usize;
    let h = plane.height as usize;
    if w == 0 || h == 0 || plane.data.len() != w.saturating_mul(h) {
        return None;
    }

    let tile = if tile_size == 0 { DEFAULT_TILE } else { tile_size.max(MIN_TILE) };
    let nx = (((w as u64 + u64::from(tile) / 2) / u64::from(tile)).max(1) as usize).min(w);
    let ny = (((h as u64 + u64::from(tile) / 2) / u64::from(tile)).max(1) as usize).min(h);

    let x_bounds = partition_axis(w, nx);
    let y_bounds = partition_axis(h, ny);
    let x_centers: Vec<f32> = x_bounds.iter().map(|&(a, b)| 0.5 * (a + b - 1) as f32).collect();
    let y_centers: Vec<f32> = y_bounds.iter().map(|&(a, b)| 0.5 * (a + b - 1) as f32).collect();

    let mut raw_bg: Vec<Option<f32>> = vec![None; nx * ny];
    let mut valid_bgs: Vec<f32> = Vec::with_capacity(nx * ny);
    let mut buf: Vec<f32> = Vec::with_capacity(TARGET_TILE_SAMPLES * 2);

    // Durchgang 1: Feldmediane mit Kappa-Sigma-Abschneiden.
    for (ty, &(y0, y1)) in y_bounds.iter().enumerate() {
        for (tx, &(x0, x1)) in x_bounds.iter().enumerate() {
            let (step, x_off, y_off) = tile_sampling(x1 - x0, y1 - y0);
            buf.clear();
            let mut total_sampled = 0usize;

            let mut y = y0 + y_off;
            while y < y1 {
                let row = &plane.data[y * w..(y + 1) * w];
                let mut x = x0 + x_off;
                while x < x1 {
                    total_sampled += 1;
                    let v = row[x];
                    if v.is_finite() {
                        buf.push(v);
                    }
                    x += step;
                }
                y += step;
            }

            if buf.is_empty() || buf.len() * 2 < total_sampled {
                continue;
            }

            let (med, _) = clipped_median_and_sigma(&mut buf);
            raw_bg[ty * nx + tx] = Some(med);
            valid_bgs.push(med);
        }
    }

    if valid_bgs.is_empty() {
        return None;
    }

    let global_bg = normalize_zero(median_in_place(&mut valid_bgs));
    let grid = smooth_grid_median_3x3(&raw_bg, nx, ny, global_bg);
    let x_interp = build_interp(w, &x_centers);
    let y_interp = build_interp(h, &y_centers);

    let mut model = BackgroundModel { background: global_bg, noise: 0.0, nx, grid, x_interp, y_interp };

    // Durchgang 2: Feld-Rauschen auf den hintergrundbereinigten Restwerten, damit starke
    // Gradienten (Mond, Stadtlicht) innerhalb eines Feldes das Rauschen nicht aufblähen.
    let mut valid_sigmas: Vec<f32> = Vec::with_capacity(valid_bgs.len());
    let mut row_tiles = vec![0.0_f32; nx];

    for (ty, &(y0, y1)) in y_bounds.iter().enumerate() {
        for (tx, &(x0, x1)) in x_bounds.iter().enumerate() {
            if raw_bg[ty * nx + tx].is_none() {
                continue;
            }
            let (step, x_off, y_off) = tile_sampling(x1 - x0, y1 - y0);
            buf.clear();

            let mut y = y0 + y_off;
            while y < y1 {
                model.row_tiles(y, &mut row_tiles);
                let row = &plane.data[y * w..(y + 1) * w];
                let mut x = x0 + x_off;
                while x < x1 {
                    let v = row[x];
                    if v.is_finite() {
                        let (ix0, ix1, wx) = model.x_interp[x];
                        let bg = row_tiles[ix0] + wx * (row_tiles[ix1] - row_tiles[ix0]);
                        let res = v - bg;
                        if res.is_finite() {
                            buf.push(res);
                        }
                    }
                    x += step;
                }
                y += step;
            }

            if !buf.is_empty() {
                let (_, sigma) = clipped_median_and_sigma(&mut buf);
                valid_sigmas.push(sigma);
            }
        }
    }

    model.noise =
        if valid_sigmas.is_empty() { 0.0 } else { normalize_zero(median_in_place(&mut valid_sigmas)) };

    Some(model)
}

fn partition_axis(len: usize, count: usize) -> Vec<(usize, usize)> {
    let mut bounds = Vec::with_capacity(count);
    for i in 0..count {
        let start = (i as u64 * len as u64 / count as u64) as usize;
        let end = ((i as u64 + 1) * len as u64 / count as u64) as usize;
        bounds.push((start, end));
    }
    bounds
}

/// Zentrierte Stichprobe mit ungeradem Schritt (verhindert Musterfehler im Bayer-Raster und hält
/// auch riesige Felder schnell).
fn tile_sampling(tile_w: usize, tile_h: usize) -> (usize, usize, usize) {
    let area = tile_w.saturating_mul(tile_h);
    let step = if area <= TARGET_TILE_SAMPLES {
        1
    } else {
        let s = ((area as f64 / TARGET_TILE_SAMPLES as f64).sqrt().round() as usize).max(1);
        s | 1
    };
    let span_x = ((tile_w - 1) / step) * step;
    let span_y = ((tile_h - 1) / step) * step;
    let x_off = (tile_w - 1 - span_x) / 2;
    let y_off = (tile_h - 1 - span_y) / 2;
    (step, x_off, y_off)
}

/// 3 × 3-Median über das Feldraster. Am Rand wird der Randwert wiederholt, damit lineare
/// Gradienten nicht nach innen verschoben und einzelne Ausreißer trotzdem geglättet werden.
fn smooth_grid_median_3x3(raw: &[Option<f32>], nx: usize, ny: usize, fallback: f32) -> Vec<f32> {
    let mut out = vec![fallback; nx * ny];
    let mut neigh = [0.0_f32; 9];

    for ty in 0..ny {
        for tx in 0..nx {
            let mut count = 0usize;
            for dy in [-1_isize, 0, 1] {
                let sy = (ty as isize + dy).clamp(0, ny as isize - 1) as usize;
                for dx in [-1_isize, 0, 1] {
                    let sx = (tx as isize + dx).clamp(0, nx as isize - 1) as usize;
                    if let Some(val) = raw[sy * nx + sx] {
                        neigh[count] = val;
                        count += 1;
                    }
                }
            }
            if count > 0 {
                out[ty * nx + tx] = median_in_place(&mut neigh[..count]);
            }
        }
    }
    out
}

/// Vorberechnete Interpolationsgewichte für eine Achse. Außerhalb der äußersten Feldmitten wird
/// linear über die halbe Feldbreite fortgeführt, damit Gradienten am Bildrand keinen Sockel bilden.
fn build_interp(len: usize, centers: &[f32]) -> Vec<(usize, usize, f32)> {
    let n = centers.len();
    let mut interp = Vec::with_capacity(len);
    if n <= 1 {
        interp.resize(len, (0, 0, 0.0));
        return interp;
    }

    let mut k = 0usize;
    for i in 0..len {
        let pos = i as f32;
        while k + 2 < n && pos >= centers[k + 1] {
            k += 1;
        }
        let span = centers[k + 1] - centers[k];
        let w = if span > 0.0 { (pos - centers[k]) / span } else { 0.0 };
        interp.push((k, k + 1, w));
    }
    interp
}

/// Sortiert `buf` einmal und führt drei Runden 3σ-Abschneiden per Binärsuche aus.
pub(crate) fn clipped_median_and_sigma(buf: &mut [f32]) -> (f32, f32) {
    if buf.is_empty() {
        return (0.0, 0.0);
    }
    buf.sort_unstable_by(f32::total_cmp);
    let mut slice: &[f32] = buf;

    for _ in 0..CLIP_ROUNDS {
        let (med, mad) = sorted_median_and_mad(slice);
        let sigma = MAD_TO_SIGMA * mad;
        if !sigma.is_finite() || sigma <= 0.0 {
            return (normalize_zero(med as f32), 0.0);
        }
        let lo_val = med - CLIP_KAPPA * sigma;
        let hi_val = med + CLIP_KAPPA * sigma;
        let lo = slice.partition_point(|&v| f64::from(v) < lo_val);
        let hi = slice.partition_point(|&v| f64::from(v) <= hi_val);
        if lo >= hi || (lo == 0 && hi == slice.len()) {
            break;
        }
        slice = &slice[lo..hi];
    }

    let (med, mad) = sorted_median_and_mad(slice);
    let sigma = (MAD_TO_SIGMA * mad).min(f64::from(f32::MAX));
    (normalize_zero(med as f32), normalize_zero(sigma as f32))
}

/// Exakter Median und MAD einer aufsteigend sortierten, nichtleeren Scheibe ohne Zusatzspeicher.
fn sorted_median_and_mad(s: &[f32]) -> (f64, f64) {
    let n = s.len();
    if n == 1 {
        return (f64::from(s[0]), 0.0);
    }
    let mid = n / 2;
    if n & 1 == 1 {
        let med = f64::from(s[mid]);
        let mut l_rem = mid;
        let mut ri = mid + 1;
        let mut last = 0.0_f64;
        for _ in 0..mid {
            let dl = if l_rem > 0 { med - f64::from(s[l_rem - 1]) } else { f64::INFINITY };
            let dr = if ri < n { f64::from(s[ri]) - med } else { f64::INFINITY };
            if dl <= dr {
                last = dl;
                l_rem -= 1;
            } else {
                last = dr;
                ri += 1;
            }
        }
        (med, last)
    } else {
        let med = 0.5 * (f64::from(s[mid - 1]) + f64::from(s[mid]));
        let mut l_rem = mid;
        let mut ri = mid;
        let mut prev = 0.0_f64;
        let mut curr = 0.0_f64;
        for _ in 0..=mid {
            prev = curr;
            let dl = if l_rem > 0 { med - f64::from(s[l_rem - 1]) } else { f64::INFINITY };
            let dr = if ri < n { f64::from(s[ri]) - med } else { f64::INFINITY };
            if dl <= dr {
                curr = dl;
                l_rem -= 1;
            } else {
                curr = dr;
                ri += 1;
            }
        }
        (med, 0.5 * (prev + curr))
    }
}

pub(crate) fn median_in_place(values: &mut [f32]) -> f32 {
    let n = values.len();
    if n == 0 {
        return 0.0;
    }
    let mid = n / 2;
    if n & 1 == 1 {
        *values.select_nth_unstable_by(mid, f32::total_cmp).1
    } else {
        let (left, upper_ref, _) = values.select_nth_unstable_by(mid, f32::total_cmp);
        let upper = *upper_ref;
        let lower = left.iter().copied().max_by(f32::total_cmp).unwrap_or(upper);
        ((f64::from(lower) + f64::from(upper)) * 0.5) as f32
    }
}

#[inline]
pub(crate) fn normalize_zero(v: f32) -> f32 {
    if v == 0.0 { 0.0 } else { v }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorted_mad_matches_direct_calculation() {
        let odd = [1.0_f32, 2.0, 10.0, 11.0, 20.0];
        let (med, mad) = sorted_median_and_mad(&odd);
        assert!((med - 10.0).abs() < 1e-9);
        assert!((mad - 8.0).abs() < 1e-9);

        let even = [1.0_f32, 2.0, 4.0, 10.0];
        let (med, mad) = sorted_median_and_mad(&even);
        assert!((med - 3.0).abs() < 1e-9);
        assert!((mad - 1.5).abs() < 1e-9);

        let pair = [2.0_f32, 6.0];
        let (med, mad) = sorted_median_and_mad(&pair);
        assert!((med - 4.0).abs() < 1e-9);
        assert!((mad - 2.0).abs() < 1e-9);
    }

    #[test]
    fn linear_gradient_reproduced_including_borders() {
        let w = 256u32;
        let h = 128u32;
        let mut data = vec![0.0_f32; (w * h) as usize];
        for y in 0..h as usize {
            for x in 0..w as usize {
                data[y * w as usize + x] = 0.05 + 0.20 * (x as f32 / (w - 1) as f32);
            }
        }
        let plane = Plane { width: w, height: h, data };
        let model = estimate_background(&plane, 32).expect("gültiges Modell erwartet");
        assert!((model.background - 0.15).abs() < 0.005);
        assert!(model.noise < 1e-4);
        assert!((model.at(0, 64) - 0.05).abs() < 0.002);
        assert!((model.at(w as usize - 1, 64) - 0.25).abs() < 0.002);
    }

    #[test]
    fn mostly_nan_tiles_ignored_and_all_nan_returns_none() {
        let all_nan = Plane { width: 16, height: 16, data: vec![f32::NAN; 256] };
        assert!(estimate_background(&all_nan, 8).is_none());

        // Linke Hälfte gültig (0.2), rechte Hälfte NaN.
        let mut data = vec![0.2_f32; 32 * 16];
        for y in 0..16 {
            data[y * 32 + 16..y * 32 + 32].fill(f32::NAN);
        }
        let half = Plane { width: 32, height: 16, data };
        let model = estimate_background(&half, 16).expect("linke Felder gültig");
        assert!((model.background - 0.2).abs() < 1e-5);
        assert!(model.at(24, 8).is_finite());
    }

    #[test]
    fn kappa_sigma_rejects_bright_outliers() {
        let mut values = vec![0.10_f32; 100];
        for (i, v) in values.iter_mut().enumerate().take(90) {
            *v = 0.10 + ((i as f32 % 5.0) - 2.0) * 0.001;
        }
        // 10 helle Sternpixel
        for v in values.iter_mut().skip(90) {
            *v = 0.9;
        }
        let (med, sigma) = clipped_median_and_sigma(&mut values);
        assert!((med - 0.10).abs() < 0.001);
        assert!(sigma < 0.003);
    }
}
