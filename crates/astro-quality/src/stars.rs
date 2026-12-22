//! Sterne finden und vermessen: zusammenhängende Flächen über der Schwelle, Schwerpunkt, Halbwertsbreite,
//! Halbfluss-Durchmesser, Exzentrizität.

use crate::background::{BackgroundModel, median_in_place, normalize_zero};
use crate::{Plane, QualityConfig};

const MIN_MEASURED_STARS: usize = 5;
const MAX_WINDOW_RADIUS: f64 = 15.0;
/// 2 * sqrt(2 * ln(2)) — Umrechnung von Gauß-Standardabweichung zu FWHM.
const FWHM_FACTOR: f64 = 2.354_820_045_030_949_3;
/// Varianz eines 1 × 1-Pixelkastens (Sheppard-Korrektur für integrierte Unterabtastung).
const PIXEL_BOX_VARIANCE: f64 = 1.0 / 12.0;

/// Ab diesen Grenzwerten gilt eine Fläche als langgestreckte Spur (oder Spurenkreuz), nicht als Stern.
const TRAIL_MIN_DIAG: f64 = 25.0;
const TRAIL_MIN_AXIS_RATIO: f64 = 4.5;
const CROSSING_TRAIL_MIN_DIAG: f64 = 80.0;
const CROSSING_TRAIL_MAX_FILL: f64 = 0.20;

/// Ausdehnung eines erkannten kompakten Sterns zum Ausblenden bei der Spurensuche.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StarFootprint {
    pub(crate) min_x: u32,
    pub(crate) max_x: u32,
    pub(crate) min_y: u32,
    pub(crate) max_y: u32,
    pub(crate) pad: f32,
}

pub(crate) struct StarSummary {
    pub(crate) stars: u32,
    pub(crate) saturated: u32,
    pub(crate) fwhm: Option<f32>,
    pub(crate) hfd: Option<f32>,
    pub(crate) eccentricity: Option<f32>,
    pub(crate) footprints: Vec<StarFootprint>,
}

pub(crate) struct StarCandidate {
    pub(crate) cx: f32,
    pub(crate) cy: f32,
    pub(crate) flux: f32,
    pub(crate) sigma_maj_est: f32,
}

pub(crate) struct DetectedStars {
    pub(crate) stars: u32,
    pub(crate) saturated: u32,
    pub(crate) footprints: Vec<StarFootprint>,
    pub(crate) candidates: Vec<StarCandidate>,
}

pub(crate) fn detect_candidates(plane: &Plane, bg: &BackgroundModel, config: &QualityConfig) -> DetectedStars {
    let w = plane.width as usize;
    let h = plane.height as usize;
    let threshold = config.detection_sigma * bg.noise;
    if !threshold.is_finite() || threshold <= 0.0 {
        return DetectedStars { stars: 0, saturated: 0, footprints: Vec::new(), candidates: Vec::new() };
    }

    let mut mask = build_detection_mask(plane, bg, threshold);
    let min_area = config.min_area.max(1);
    let border = config.border as f32;
    let max_cx = (w as f32 - 1.0) - border;
    let max_cy = (h as f32 - 1.0) - border;
    let border_possible = border <= max_cx && border <= max_cy;

    let mut stars: u32 = 0;
    let mut saturated: u32 = 0;
    let mut footprints: Vec<StarFootprint> = Vec::new();
    let mut candidates: Vec<StarCandidate> = Vec::new();
    let mut stack: Vec<(u32, u32)> = Vec::with_capacity(256);

    for y in 0..h {
        let row_off = y * w;
        for x in 0..w {
            if mask[row_off + x] == 0 {
                continue;
            }
            mask[row_off + x] = 0;
            stack.clear();
            stack.push((x as u32, y as u32));

            let x_ref = x as f64;
            let y_ref = y as f64;
            let mut area: u32 = 0;
            let mut peak_raw = f32::NEG_INFINITY;
            let mut peak_net = 0.0_f32;
            let mut flux = 0.0_f64;
            let mut sum_dx = 0.0_f64;
            let mut sum_dy = 0.0_f64;
            let mut sum_dxx = 0.0_f64;
            let mut sum_dyy = 0.0_f64;
            let mut sum_dxy = 0.0_f64;
            let mut min_x = u32::MAX;
            let mut max_x = 0_u32;
            let mut min_y = u32::MAX;
            let mut max_y = 0_u32;

            while let Some((px_u, py_u)) = stack.pop() {
                let px = px_u as usize;
                let py = py_u as usize;
                let idx = py * w + px;
                let raw = plane.data[idx];
                let net = (raw - bg.at(px, py)).max(0.0);

                area = area.saturating_add(1);
                if raw > peak_raw {
                    peak_raw = raw;
                }
                if net > peak_net {
                    peak_net = net;
                }
                min_x = min_x.min(px_u);
                max_x = max_x.max(px_u);
                min_y = min_y.min(py_u);
                max_y = max_y.max(py_u);

                let w_net = f64::from(net);
                let dx = f64::from(px_u) - x_ref;
                let dy = f64::from(py_u) - y_ref;
                flux += w_net;
                sum_dx += w_net * dx;
                sum_dy += w_net * dy;
                sum_dxx += w_net * dx * dx;
                sum_dyy += w_net * dy * dy;
                sum_dxy += w_net * dx * dy;

                let ny_lo = py.saturating_sub(1);
                let ny_hi = (py + 1).min(h - 1);
                let nx_lo = px.saturating_sub(1);
                let nx_hi = (px + 1).min(w - 1);
                for ny in ny_lo..=ny_hi {
                    let n_row = ny * w;
                    for nx in nx_lo..=nx_hi {
                        if mask[n_row + nx] != 0 {
                            mask[n_row + nx] = 0;
                            stack.push((nx as u32, ny as u32));
                        }
                    }
                }
            }

            if area < min_area || !flux.is_finite() || flux <= 0.0 {
                continue;
            }

            let mx = sum_dx / flux;
            let my = sum_dy / flux;
            let cx = (x_ref + mx) as f32;
            let cy = (y_ref + my) as f32;
            let mxx = (sum_dxx / flux - mx * mx).max(0.0);
            let myy = (sum_dyy / flux - my * my).max(0.0);
            let mxy = sum_dxy / flux - mx * my;
            let (lam1_0, lam2_0) = eigenvalues_2x2(mxx, myy, mxy);

            let bbox_w = f64::from(max_x - min_x + 1);
            let bbox_h = f64::from(max_y - min_y + 1);
            let diag = bbox_w.hypot(bbox_h);
            let fill_ratio = f64::from(area) / (bbox_w * bbox_h);
            let axis_ratio = (lam1_0 / lam2_0.max(0.25)).sqrt();

            let is_trail_like = (diag >= TRAIL_MIN_DIAG && axis_ratio >= TRAIL_MIN_AXIS_RATIO)
                || (diag >= CROSSING_TRAIL_MIN_DIAG && fill_ratio < CROSSING_TRAIL_MAX_FILL);
            if is_trail_like {
                continue;
            }

            stars = stars.saturating_add(1);
            let is_saturated = peak_raw >= config.saturation;
            if is_saturated {
                saturated = saturated.saturating_add(1);
            }

            let r_equiv = (f64::from(area) / std::f64::consts::PI).sqrt() as f32;
            let pad = (0.35 * r_equiv + 3.0).clamp(3.0, 12.0);
            footprints.push(StarFootprint { min_x, max_x, min_y, max_y, pad });

            if !is_saturated
                && border_possible
                && (border..=max_cx).contains(&cx)
                && (border..=max_cy).contains(&cy)
            {
                let ratio = (f64::from(peak_net) / f64::from(threshold)).max(1.5);
                let u = ratio.ln();
                let trunc_factor = (1.0 - (u * (-u).exp()) / (1.0 - (-u).exp())).clamp(0.3, 1.0);
                let from_moment = (lam1_0 / trunc_factor).sqrt();
                let from_area = (f64::from(area) / (2.0 * std::f64::consts::PI * u)).sqrt();
                let sigma_maj_est = from_moment.max(from_area).clamp(0.7, 6.0) as f32;
                candidates.push(StarCandidate { cx, cy, flux: flux as f32, sigma_maj_est });
            }
        }
    }

    DetectedStars { stars, saturated, footprints, candidates }
}

pub(crate) fn detect_and_measure(plane: &Plane, bg: &BackgroundModel, config: &QualityConfig) -> StarSummary {
    let DetectedStars { stars, saturated, footprints, mut candidates } = detect_candidates(plane, bg, config);

    if candidates.len() < MIN_MEASURED_STARS || config.max_measured < MIN_MEASURED_STARS {
        return StarSummary { stars, saturated, fwhm: None, hfd: None, eccentricity: None, footprints };
    }

    if candidates.len() > config.max_measured {
        let keep = config.max_measured;
        candidates.select_nth_unstable_by(keep, |a, b| b.flux.total_cmp(&a.flux));
        candidates.truncate(keep);
    }

    let mut fwhms = Vec::with_capacity(candidates.len());
    let mut hfds = Vec::with_capacity(candidates.len());
    let mut eccs = Vec::with_capacity(candidates.len());

    for cand in &candidates {
        if let Some((fwhm, hfd, ecc)) = measure_star(plane, bg, cand) {
            fwhms.push(fwhm);
            hfds.push(hfd);
            eccs.push(ecc);
        }
    }

    if fwhms.len() < MIN_MEASURED_STARS {
        return StarSummary { stars, saturated, fwhm: None, hfd: None, eccentricity: None, footprints };
    }

    StarSummary {
        stars,
        saturated,
        fwhm: Some(normalize_zero(median_in_place(&mut fwhms))),
        hfd: Some(normalize_zero(median_in_place(&mut hfds))),
        eccentricity: Some(normalize_zero(median_in_place(&mut eccs))),
        footprints,
    }
}

fn build_detection_mask(plane: &Plane, bg: &BackgroundModel, threshold: f32) -> Vec<u8> {
    let w = plane.width as usize;
    let h = plane.height as usize;
    let mut mask = vec![0_u8; w * h];
    let mut row_tiles = vec![0.0_f32; bg.nx];
    let x_interp = bg.x_interp();

    for y in 0..h {
        bg.row_tiles(y, &mut row_tiles);
        let src = &plane.data[y * w..(y + 1) * w];
        let dst = &mut mask[y * w..(y + 1) * w];
        for ((&val, out), &(ix0, ix1, wx)) in src.iter().zip(dst.iter_mut()).zip(x_interp.iter()) {
            if val.is_finite() {
                let sky = row_tiles[ix0] + wx * (row_tiles[ix1] - row_tiles[ix0]);
                if val - sky > threshold {
                    *out = 1;
                }
            }
        }
    }
    mask
}

fn moment_window(sigma_maj_est: f32) -> (f64, f64, f64, f64) {
    let sigma_w = (2.0 * f64::from(sigma_maj_est)).clamp(1.6, 8.0);
    let sw2 = sigma_w * sigma_w;
    let inv_two_sw2 = 0.5 / sw2;
    let r_mom = (4.0 * f64::from(sigma_maj_est)).clamp(3.5, MAX_WINDOW_RADIUS);
    let r_mom2 = r_mom * r_mom;
    (sw2, inv_two_sw2, r_mom, r_mom2)
}

/// Verfeinert den Schwerpunkt eines Sterns mit isotropem Gaußgewicht.
pub(crate) fn refine_centroid(plane: &Plane, bg: &BackgroundModel, cand: &StarCandidate) -> (f64, f64) {
    let w = plane.width as usize;
    let h = plane.height as usize;
    let (_, inv_two_sw2, r_mom, r_mom2) = moment_window(cand.sigma_maj_est);

    let mut cx = f64::from(cand.cx);
    let mut cy = f64::from(cand.cy);

    let (x0, x1, y0, y1) = window_bounds(cx, cy, r_mom, w, h);
    let mut sum_w = 0.0_f64;
    let mut sum_dx = 0.0_f64;
    let mut sum_dy = 0.0_f64;
    for py in y0..=y1 {
        let dy = py as f64 - cy;
        let dy2 = dy * dy;
        let row = &plane.data[py * w..(py + 1) * w];
        for (px, &raw) in row.iter().enumerate().take(x1 + 1).skip(x0) {
            let dx = px as f64 - cx;
            let r2 = dx * dx + dy2;
            if r2 > r_mom2 || !raw.is_finite() {
                continue;
            }
            let net = f64::from(raw - bg.at(px, py));
            let wt = (-r2 * inv_two_sw2).exp() * net;
            sum_w += wt;
            sum_dx += wt * dx;
            sum_dy += wt * dy;
        }
    }
    if sum_w > 0.0 && sum_w.is_finite() {
        let shift_x = sum_dx / sum_w;
        let shift_y = sum_dy / sum_w;
        if shift_x.hypot(shift_y) <= 2.0 {
            cx += shift_x;
            cy += shift_y;
        }
    }

    (cx, cy)
}

/// Vermisst FWHM, HFD und Exzentrizität eines Sterns.
///
/// Abweichung vom einfachen Kasten-Ansatz: Statt negative Restwerte auf 0 zu kappen (was im
/// Außenbereich großer Fenster positives Rauschen anhäuft und FWHM stark aufbläht), bleiben
/// Vorzeichen im adaptiven Kreisfenster erhalten; für die Momente dämpft ein isotropes
/// Gaußgewicht (σ_w = 2 · σ_maj) die verrauschten Flügel und wird analytisch zurückgerechnet,
/// samt Sheppard-Korrektur (−1/12) für die Pixelintegration unterabgetasteter Sterne.
fn measure_star(plane: &Plane, bg: &BackgroundModel, cand: &StarCandidate) -> Option<(f32, f32, f32)> {
    let w = plane.width as usize;
    let h = plane.height as usize;

    let (sw2, inv_two_sw2, r_mom, r_mom2) = moment_window(cand.sigma_maj_est);
    let (cx, cy) = refine_centroid(plane, bg, cand);

    // Gaußgewichtete Momente zweiter Ordnung um den verfeinerten Schwerpunkt.
    let (lam1_pix, lam1, lam2) = {
        let (x0, x1, y0, y1) = window_bounds(cx, cy, r_mom, w, h);
        let mut sum_w = 0.0_f64;
        let mut sum_xx = 0.0_f64;
        let mut sum_yy = 0.0_f64;
        let mut sum_xy = 0.0_f64;
        for py in y0..=y1 {
            let dy = py as f64 - cy;
            let dy2 = dy * dy;
            let row = &plane.data[py * w..(py + 1) * w];
            for (px, &raw) in row.iter().enumerate().take(x1 + 1).skip(x0) {
                let dx = px as f64 - cx;
                let r2 = dx * dx + dy2;
                if r2 > r_mom2 || !raw.is_finite() {
                    continue;
                }
                let net = f64::from(raw - bg.at(px, py));
                let wt = (-r2 * inv_two_sw2).exp() * net;
                sum_w += wt;
                sum_xx += wt * dx * dx;
                sum_yy += wt * dy * dy;
                sum_xy += wt * dx * dy;
            }
        }
        if !sum_w.is_finite() || sum_w <= 0.0 {
            return None;
        }
        let mxx = sum_xx / sum_w;
        let myy = sum_yy / sum_w;
        let mxy = sum_xy / sum_w;
        let (t1, t2) = eigenvalues_2x2(mxx, myy, mxy);
        if !t1.is_finite() || t1 <= 0.0 || t1 >= 0.85 * sw2 {
            return None;
        }
        let t2_clamped = t2.clamp(0.0, t1);
        let l1_pix = t1 / (1.0 - t1 / sw2);
        let l2_pix = t2_clamped / (1.0 - t2_clamped / sw2);
        let l1 = (l1_pix - PIXEL_BOX_VARIANCE).max(0.0);
        let l2 = (l2_pix - PIXEL_BOX_VARIANCE).max(0.0);
        if l1 <= 0.0 {
            return None;
        }
        (l1_pix, l1, l2)
    };

    let fwhm = FWHM_FACTOR * ((lam1 + lam2) * 0.5).sqrt();
    let ecc = (1.0 - (lam2 / lam1).clamp(0.0, 1.0)).sqrt();

    // HFD = doppelter flussgewichteter mittlerer Abstand im Kreisfenster von 2,5 · σ_maj.
    // Bei diesem Radius entspricht 2 · HFR einem Gaußstern exakt seiner FWHM und bleibt rauscharm.
    let r_hfd = (2.5 * lam1_pix.sqrt()).clamp(2.3, MAX_WINDOW_RADIUS);
    let r_hfd2 = r_hfd * r_hfd;
    let (x0, x1, y0, y1) = window_bounds(cx, cy, r_hfd, w, h);
    let mut sum_f = 0.0_f64;
    let mut sum_rf = 0.0_f64;
    for py in y0..=y1 {
        let dy = py as f64 - cy;
        let dy2 = dy * dy;
        let row = &plane.data[py * w..(py + 1) * w];
        for (px, &raw) in row.iter().enumerate().take(x1 + 1).skip(x0) {
            let dx = px as f64 - cx;
            let r2 = dx * dx + dy2;
            if r2 > r_hfd2 || !raw.is_finite() {
                continue;
            }
            let net = f64::from(raw - bg.at(px, py));
            sum_f += net;
            sum_rf += r2.sqrt() * net;
        }
    }
    if !sum_f.is_finite() || sum_f <= 0.0 || !sum_rf.is_finite() || sum_rf <= 0.0 {
        return None;
    }
    let hfd = 2.0 * (sum_rf / sum_f);

    if fwhm.is_finite() && fwhm > 0.0 && hfd.is_finite() && hfd > 0.0 && ecc.is_finite() {
        Some((fwhm as f32, hfd as f32, ecc as f32))
    } else {
        None
    }
}

fn window_bounds(cx: f64, cy: f64, radius: f64, w: usize, h: usize) -> (usize, usize, usize, usize) {
    let x0 = (cx - radius).floor().max(0.0) as usize;
    let x1 = ((cx + radius).ceil().max(0.0) as usize).min(w - 1);
    let y0 = (cy - radius).floor().max(0.0) as usize;
    let y1 = ((cy + radius).ceil().max(0.0) as usize).min(h - 1);
    (x0, x1, y0, y1)
}

fn eigenvalues_2x2(mxx: f64, myy: f64, mxy: f64) -> (f64, f64) {
    let trace = mxx + myy;
    let disc = (mxx - myy).hypot(2.0 * mxy);
    (0.5 * (trace + disc), 0.5 * (trace - disc))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::background::estimate_background;

    struct TestStar {
        cx: f64,
        cy: f64,
        amp: f64,
        sx: f64,
        sy: f64,
        angle_rad: f64,
    }

    fn add_integrated_gaussian(data: &mut [f32], w: usize, h: usize, star: TestStar) {
        let cos_a = star.angle_rad.cos();
        let sin_a = star.angle_rad.sin();
        let r = (4.5 * star.sx.max(star.sy)).ceil() as isize;
        let ix0 = (star.cx.floor() as isize - r).max(0) as usize;
        let ix1 = (star.cx.ceil() as isize + r).min(w as isize - 1) as usize;
        let iy0 = (star.cy.floor() as isize - r).max(0) as usize;
        let iy1 = (star.cy.ceil() as isize + r).min(h as isize - 1) as usize;
        let inv2sx2 = 0.5 / (star.sx * star.sx);
        let inv2sy2 = 0.5 / (star.sy * star.sy);

        for py in iy0..=iy1 {
            let row = &mut data[py * w..(py + 1) * w];
            for (px, pixel) in row.iter_mut().enumerate().take(ix1 + 1).skip(ix0) {
                let mut sum = 0.0_f64;
                for sy_i in 0..5 {
                    let dy = (py as f64 - 0.4 + 0.2 * sy_i as f64) - star.cy;
                    for sx_i in 0..5 {
                        let dx = (px as f64 - 0.4 + 0.2 * sx_i as f64) - star.cx;
                        let u = dx * cos_a + dy * sin_a;
                        let v = -dx * sin_a + dy * cos_a;
                        sum += (-u * u * inv2sx2 - v * v * inv2sy2).exp();
                    }
                }
                *pixel += (star.amp * sum / 25.0) as f32;
            }
        }
    }

    #[test]
    fn eigenvalues_exact_for_rotated_ellipse() {
        let theta = 30.0_f64.to_radians();
        let l1 = 4.0_f64;
        let l2 = 1.0_f64;
        let c = theta.cos();
        let s = theta.sin();
        let mxx = l1 * c * c + l2 * s * s;
        let myy = l1 * s * s + l2 * c * c;
        let mxy = (l1 - l2) * c * s;
        let (e1, e2) = eigenvalues_2x2(mxx, myy, mxy);
        assert!((e1 - l1).abs() < 1e-12);
        assert!((e2 - l2).abs() < 1e-12);
    }

    #[test]
    fn measures_undersampled_round_stars_accurately() {
        let w = 256u32;
        let h = 256u32;
        let mut data = vec![0.1_f32; (w * h) as usize];
        // Winziges deterministisches Rauschen, damit die Rauschschwelle > 0 ist.
        let mut state: u64 = 0x1234_5678_9abc_def0;
        for px in &mut data {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let u = ((state >> 11) as f64 / ((1_u64 << 53) as f64)) - 0.5;
            *px += (u * 0.002) as f32;
        }

        let target_fwhm = 2.2_f64;
        let sigma = target_fwhm / FWHM_FACTOR;
        for gy in 0..4 {
            for gx in 0..4 {
                let cx = 40.0 + gx as f64 * 50.0 + (gx as f64) * 0.17;
                let cy = 40.0 + gy as f64 * 50.0 + (gy as f64) * 0.23;
                add_integrated_gaussian(
                    &mut data,
                    w as usize,
                    h as usize,
                    TestStar { cx, cy, amp: 0.25, sx: sigma, sy: sigma, angle_rad: 0.0 },
                );
            }
        }

        let plane = Plane { width: w, height: h, data };
        let bg = estimate_background(&plane, 64).expect("Hintergrund erwartet");
        let summary = detect_and_measure(&plane, &bg, &QualityConfig::default());

        assert_eq!(summary.stars, 16);
        assert_eq!(summary.saturated, 0);
        let fwhm = summary.fwhm.expect("FWHM erwartet");
        let hfd = summary.hfd.expect("HFD erwartet");
        let ecc = summary.eccentricity.expect("Exzentrizität erwartet");
        assert!((fwhm - 2.2).abs() < 0.15, "FWHM={fwhm}");
        assert!((hfd - 2.2).abs() < 0.20, "HFD={hfd}");
        assert!(ecc < 0.15, "ecc={ecc}");
    }

    #[test]
    fn excludes_long_narrow_line_from_star_count() {
        let w = 256u32;
        let h = 256u32;
        let mut data = vec![0.1_f32; (w * h) as usize];
        let mut state: u64 = 0xfeed_beef_cafe_babe;
        for px in &mut data {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let u = ((state >> 11) as f64 / ((1_u64 << 53) as f64)) - 0.5;
            *px += (u * 0.002) as f32;
        }
        // Lange schmale Linie (120 × 3 Pixel)
        for y in 126..=128 {
            for px in &mut data[y * w as usize + 40..y * w as usize + 160] {
                *px += 0.05;
            }
        }
        let plane = Plane { width: w, height: h, data };
        let bg = estimate_background(&plane, 64).expect("Hintergrund erwartet");
        let summary = detect_and_measure(&plane, &bg, &QualityConfig::default());
        assert_eq!(summary.stars, 0);
        assert!(summary.footprints.is_empty());
    }
}
