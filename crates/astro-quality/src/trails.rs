//! Spuren von Satelliten und Flugzeugen: lange, gerade, schmale Strukturen.

use crate::background::{BackgroundModel, clipped_median_and_sigma, median_in_place};
use crate::stars::StarFootprint;
use crate::{Plane, Trail};
use std::f32::consts::{FRAC_PI_2, PI};

const BIN: usize = 4;
const MIN_TRAIL_LENGTH_PX: f32 = 300.0;
const MIN_TRAIL_LENGTH_BIN: f32 = MIN_TRAIL_LENGTH_PX / BIN as f32;
const MAX_TRAIL_WIDTH_PX: f32 = 25.0;
const MAX_TRAIL_WIDTH_BIN: f32 = MAX_TRAIL_WIDTH_PX / BIN as f32;

/// Maskenschwelle auf der 4 × 4-gemittelten Ebene (P(Z > 2,3) ≈ 0,01072).
const MASK_SIGMA: f32 = 2.3;
const NOISE_TAIL_PROB: f32 = 0.010_72;
const MAX_MASK_PIXELS: usize = 60_000;

const N_THETA: usize = 360;
const HOUGH_MIN_BAND_VOTES: u32 = 25;
const HOUGH_MIN_Z: f32 = 5.5;
const MAX_CANDIDATES: usize = 24;
const MAX_TRAILS: usize = 16;

/// Parameter der kontinuierlichen Linienprüfung auf der 4 × 4-Ebene.
const BOXCAR_HALF: usize = 7;
const ACTIVE_MEAN_MIN: f32 = 0.70;
const MAX_GAP_BIN: usize = 16;
const MIN_PIECE_LEN_BIN: usize = 15;
const MIN_PIECE_MEAN_SNR: f32 = 0.85;
const STEP_CAP_SNR: f32 = 5.0;
const MIN_TOTAL_Z: f32 = 9.0;
const MIN_ACTIVE_STEPS: usize = 40;
const MIN_POS_FRACTION: f32 = 0.48;
const MIN_P60_SNR: f32 = 0.70;
const BORDER_SNAP_BIN: usize = 4;
const PROFILE_HALF_WIDTH: isize = 8;

/// Parameter der Vollauflösungs-Prüfung gegen Nebelkanten (Messungen an echten
/// Rosettennebel-Aufnahmen: echte Spuren Mitte 0,89–1,14 σ und Ring/Mitte −0,05 bis 0,09;
/// Nebelkanten Mitte 0,12–0,46 σ und Ring/Mitte 0,33–0,58).
const FULL_CENTER_HALF: isize = 2;
const FULL_RING_INNER: isize = 8;
const FULL_RING_OUTER: isize = 12;
const FULL_OUTER_INNER: isize = 22;
const FULL_OUTER_OUTER: isize = 40;
const FULL_PROFILE_HALF: isize = FULL_OUTER_OUTER;
const FULL_PROFILE_BINS: usize = (FULL_PROFILE_HALF * 2 + 1) as usize;
const FULL_OUTER_MID_D: f32 = 0.5 * (FULL_OUTER_INNER + FULL_OUTER_OUTER) as f32;
const FULL_RING_MID_D: f32 = 0.5 * (FULL_RING_INNER + FULL_RING_OUTER) as f32;

/// Jeweils oben und unten weggeschnittener Anteil (Schutz vor nicht ausgeblendeten Reststernen).
const FULL_TRIM_FRAC: f32 = 0.15;
/// Kleinerer Schnitt in Vierteln, damit unterbrochene Spuren (blinkende Flugzeuge) bestehen.
const QUARTER_TRIM_FRAC: f32 = 0.10;

/// Noch schwächere Spuren sieht man weder in der Aufnahme noch im Stack. Geprüft an 1.188 echten Aufnahmen: Bei 0,40
/// fehlte eine echte Spur (M 81, 0,39 σ), bei 0,34 kommt kein Fehlalarm dazu.
const MIN_FULL_CENTER_SIGMA: f32 = 0.34;
/// Trennt schmale Spuren (gemessen ≤ 0,09) von Nebelkanten (gemessen ≥ 0,33).
const MAX_RING_TO_CENTER: f32 = 0.25;
/// Schutz gegen scharfe Helligkeitsstufen, deren linke und rechte Ringseite sich im Mittel aufheben.
const MAX_SIDE_RING_TO_CENTER: f32 = 0.45;
/// Sehr helle Spuren (Flugzeuge, unscharfe Satelliten) werden statt über Ring/Mitte über 25 px FWHM geprüft.
const BRIGHT_TRAIL_SIGMA: f32 = 3.0;

/// Mindestens drei von vier gleich langen Abschnitten müssen die Spur über ihrem Ring zeigen.
const MIN_PASSING_QUARTERS: usize = 3;
/// Mindestabstand Mitte − Ring je Viertel (0,8-σ-Spur: ~0,59 σ; leerer Himmel: 0 ± 0,06 σ).
const MIN_QUARTER_EXCESS_SIGMA: f32 = 0.22;
const MIN_QUARTER_Z: f32 = 3.0;

/// Suchbereich für die Lageverfeinerung (4 × 4-Lage weicht bis etwa 2–4 px ab).
const REFINE_MAX_RHO_PX: i32 = 5;
const REFINE_MAX_END_SHIFT_PX: i32 = 5;
const REFINE_STRIP_HALF: isize = 15;
const REFINE_STRIP_BINS: usize = (REFINE_STRIP_HALF * 2 + 1) as usize;
const REFINE_MAX_SAMPLES: usize = 450;
const PROFILE_MAX_SAMPLES: usize = 800;

/// Kürzen überdehnter Kandidatinnen und Endpunktverfeinerung in voller Auflösung.
const SUBSEG_SMOOTH_HALF_PX: f32 = 25.0;
const SUBSEG_ACTIVE_SIGMA: f32 = 0.30;
const SUBSEG_EDGE_SIGMA: f32 = 0.22;
const SUBSEG_MAX_GAP_PX: f32 = 80.0;
const ENDPOINT_OUTWARD_PX: f32 = 32.0;
const ENDPOINT_INWARD_PX: f32 = 28.0;
const BORDER_SNAP_FULL_PX: f32 = 4.0;

struct BinnedGrid {
    bw: usize,
    bh: usize,
    cx: f32,
    cy: f32,
    sigma: f32,
    data: Vec<f32>,
}

impl BinnedGrid {
    #[inline]
    fn get(&self, x: isize, y: isize) -> Option<f32> {
        if !(0..self.bw as isize).contains(&x) || !(0..self.bh as isize).contains(&y) {
            return None;
        }
        let v = self.data[y as usize * self.bw + x as usize];
        v.is_finite().then_some(v)
    }
}

struct HoughSpace {
    cos_tab: [f32; N_THETA],
    sin_tab: [f32; N_THETA],
    r_max: usize,
    n_rho: usize,
    acc: Vec<u16>,
    suppressed: Vec<bool>,
}

impl HoughSpace {
    fn new(cx: f32, cy: f32, mask_pixels: &[(u32, u32)]) -> Self {
        let mut cos_tab = [0.0_f32; N_THETA];
        let mut sin_tab = [0.0_f32; N_THETA];
        for (t, (cos_slot, sin_slot)) in cos_tab.iter_mut().zip(&mut sin_tab).enumerate() {
            let angle = (t as f64) * std::f64::consts::PI / (N_THETA as f64);
            *cos_slot = angle.cos() as f32;
            *sin_slot = angle.sin() as f32;
        }

        let r_max = cx.hypot(cy).ceil() as usize + 1;
        let n_rho = 2 * r_max + 1;
        let mut acc = vec![0_u16; N_THETA * n_rho];

        for &(bx, by) in mask_pixels {
            let dx = bx as f32 - cx;
            let dy = by as f32 - cy;
            for (t, (&cos_t, &sin_t)) in cos_tab.iter().zip(&sin_tab).enumerate() {
                let rho = dx * cos_t + dy * sin_t;
                let ri = (rho.round() as isize + r_max as isize).clamp(0, n_rho as isize - 1) as usize;
                let cell = &mut acc[t * n_rho + ri];
                *cell = cell.saturating_add(1);
            }
        }

        let suppressed = vec![false; N_THETA * n_rho];
        Self { cos_tab, sin_tab, r_max, n_rho, acc, suppressed }
    }

    fn find_best_peak(&self, grid: &BinnedGrid, eff_noise_prob: f32) -> Option<(usize, usize)> {
        let max_x = (grid.bw - 1) as f32;
        let max_y = (grid.bh - 1) as f32;
        let mut best_z = HOUGH_MIN_Z;
        let mut best: Option<(usize, usize)> = None;

        for t in 0..N_THETA {
            let nx = self.cos_tab[t];
            let ny = self.sin_tab[t];
            let tx = -ny;
            let ty = nx;
            let row = &self.acc[t * self.n_rho..(t + 1) * self.n_rho];
            let sup = &self.suppressed[t * self.n_rho..(t + 1) * self.n_rho];

            for r in 1..self.n_rho - 1 {
                if sup[r] {
                    continue;
                }
                let votes = u32::from(row[r - 1]) + u32::from(row[r]) + u32::from(row[r + 1]);
                if votes < HOUGH_MIN_BAND_VOTES {
                    continue;
                }
                let rho = r as f32 - self.r_max as f32;
                let px = grid.cx + rho * nx;
                let py = grid.cy + rho * ny;
                let Some((s_min, s_max)) = clip_line_to_rect(px, py, tx, ty, max_x, max_y) else {
                    continue;
                };
                let chord_len = s_max - s_min;
                if chord_len < MIN_TRAIL_LENGTH_BIN {
                    continue;
                }
                let expected = (chord_len * 3.0 * eff_noise_prob).max(1.0);
                let z = (votes as f32 - expected) / expected.sqrt();
                if z > best_z {
                    best_z = z;
                    best = Some((t, r));
                }
            }
        }

        best
    }

    /// Unterdrückt die Umgebung eines Gipfels mit Berücksichtigung des Umbruchs bei θ = 0 / π
    /// (dort kehrt sich das Vorzeichen von ρ um).
    fn suppress_neighborhood(&mut self, best_t: usize, best_r: usize) {
        let two_rmax = (2 * self.r_max) as isize;
        let n_rho_i = self.n_rho as isize;
        for dt in -6_isize..=6 {
            let t_raw = best_t as isize + dt;
            let (tt, r_center) = if t_raw < 0 {
                ((t_raw + N_THETA as isize) as usize, two_rmax - best_r as isize)
            } else if t_raw >= N_THETA as isize {
                ((t_raw - N_THETA as isize) as usize, two_rmax - best_r as isize)
            } else {
                (t_raw as usize, best_r as isize)
            };
            let row = &mut self.suppressed[tt * self.n_rho..(tt + 1) * self.n_rho];
            for dr in -5_isize..=5 {
                let rr = r_center + dr;
                if (0..n_rho_i).contains(&rr) {
                    row[rr as usize] = true;
                }
            }
        }
    }

    fn subtract_pixel(&mut self, dx: f32, dy: f32) {
        let r_max_i = self.r_max as isize;
        let max_ri = self.n_rho as isize - 1;
        for (t, (&cos_t, &sin_t)) in self.cos_tab.iter().zip(&self.sin_tab).enumerate() {
            let rho = dx * cos_t + dy * sin_t;
            let ri = (rho.round() as isize + r_max_i).clamp(0, max_ri) as usize;
            let cell = &mut self.acc[t * self.n_rho + ri];
            *cell = cell.saturating_sub(1);
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct HoughLine {
    theta: f32,
    rho: f32,
}

impl HoughLine {
    fn normalized(mut theta: f32, mut rho: f32) -> Self {
        while theta < 0.0 {
            theta += PI;
            rho = -rho;
        }
        while theta >= PI {
            theta -= PI;
            rho = -rho;
        }
        Self { theta, rho }
    }

    #[inline]
    fn normal(self) -> (f32, f32) {
        (self.theta.cos(), self.theta.sin())
    }

    #[inline]
    fn tangent(self) -> (f32, f32) {
        (-self.theta.sin(), self.theta.cos())
    }
}

struct LineProfile {
    s_min: f32,
    snr: Vec<Option<f32>>,
}

struct Segment {
    s0: usize,
    s1: usize,
    /// Maske, welche Schritte innerhalb `s0..=s1` zu aktiven Teilstücken gehören.
    active_steps: Vec<bool>,
}

struct VerifiedTrail {
    trail: Trail,
    line: HoughLine,
    s_start: f32,
    s_end: f32,
    width_bin: f32,
}

pub(crate) fn detect_trails(plane: &Plane, bg: &BackgroundModel, footprints: &[StarFootprint]) -> Vec<Trail> {
    let w = plane.width as usize;
    let h = plane.height as usize;
    let bw = w / BIN;
    let bh = h / BIN;
    if bw < 8
        || bh < 8
        || (w as f32).hypot(h as f32) < MIN_TRAIL_LENGTH_PX
        || !bg.noise.is_finite()
        || bg.noise <= 0.0
    {
        return Vec::new();
    }

    let Some(mut grid) = build_binned_grid(plane, bg, footprints, bw, bh) else {
        return Vec::new();
    };

    let mask_thresh = MASK_SIGMA * grid.sigma;
    let mut mask_pixels: Vec<(u32, u32)> = Vec::new();
    for by in 0..bh {
        let row = &grid.data[by * bw..(by + 1) * bw];
        for (bx, &val) in row.iter().enumerate() {
            if val.is_finite() && val > mask_thresh {
                mask_pixels.push((bx as u32, by as u32));
            }
        }
    }

    if mask_pixels.len() < HOUGH_MIN_BAND_VOTES as usize {
        return Vec::new();
    }

    let mut eff_noise_prob = NOISE_TAIL_PROB;
    if mask_pixels.len() > MAX_MASK_PIXELS {
        let stride = mask_pixels.len().div_ceil(MAX_MASK_PIXELS);
        mask_pixels = mask_pixels.into_iter().step_by(stride).collect();
        eff_noise_prob /= stride as f32;
    }

    let mut hough = HoughSpace::new(grid.cx, grid.cy, &mask_pixels);
    let mut mask_active = vec![true; mask_pixels.len()];
    let mut verified: Vec<VerifiedTrail> = Vec::new();

    for _ in 0..MAX_CANDIDATES {
        if verified.len() >= MAX_TRAILS {
            break;
        }

        let Some((best_t, best_r)) = hough.find_best_peak(&grid, eff_noise_prob) else {
            break;
        };
        hough.suppress_neighborhood(best_t, best_r);

        let initial = HoughLine {
            theta: (best_t as f32) * PI / (N_THETA as f32),
            rho: best_r as f32 - hough.r_max as f32,
        };

        if let Some(found) = verify_and_refine(&grid, initial, plane.width, plane.height)
            && !is_duplicate_trail(&verified, &found, grid.cx, grid.cy)
            && let Some(confirmed) = verify_full_resolution(plane, bg, footprints, &grid, found)
            && !is_duplicate_trail(&verified, &confirmed, grid.cx, grid.cy)
        {
            erase_confirmed_trail(&mut grid, &mut hough, &mask_pixels, &mut mask_active, &confirmed);
            verified.push(confirmed);
        }
    }

    verified.into_iter().map(|v| v.trail).collect()
}

fn build_binned_grid(
    plane: &Plane,
    bg: &BackgroundModel,
    footprints: &[StarFootprint],
    bw: usize,
    bh: usize,
) -> Option<BinnedGrid> {
    let w = plane.width as usize;
    let h = plane.height as usize;

    let mut star_masked = vec![false; bw * bh];
    for fp in footprints {
        let r_limit = fp.pad + 2.5;
        let r_limit2 = r_limit * r_limit;
        let fx0 = (fp.min_x as f32 - r_limit).max(0.0);
        let fy0 = (fp.min_y as f32 - r_limit).max(0.0);
        let fx1 = (fp.max_x as f32 + r_limit).min((w - 1) as f32);
        let fy1 = (fp.max_y as f32 + r_limit).min((h - 1) as f32);

        let bx0 = (fx0.floor() as usize / BIN).min(bw - 1);
        let bx1 = (fx1.ceil() as usize / BIN).min(bw - 1);
        let by0 = (fy0.floor() as usize / BIN).min(bh - 1);
        let by1 = (fy1.ceil() as usize / BIN).min(bh - 1);

        let min_x = fp.min_x as f32;
        let max_x = fp.max_x as f32;
        let min_y = fp.min_y as f32;
        let max_y = fp.max_y as f32;

        for by in by0..=by1 {
            let py = (by * BIN) as f32 + 1.5;
            let dy = if py < min_y {
                min_y - py
            } else if py > max_y {
                py - max_y
            } else {
                0.0
            };
            let dy2 = dy * dy;
            if dy2 > r_limit2 {
                continue;
            }
            let row = &mut star_masked[by * bw..(by + 1) * bw];
            for (bx, slot) in row.iter_mut().enumerate().take(bx1 + 1).skip(bx0) {
                let px = (bx * BIN) as f32 + 1.5;
                let dx = if px < min_x {
                    min_x - px
                } else if px > max_x {
                    px - max_x
                } else {
                    0.0
                };
                if dx * dx + dy2 <= r_limit2 {
                    *slot = true;
                }
            }
        }
    }

    let mut data = vec![f32::NAN; bw * bh];
    let mut sums = vec![0.0_f32; bw];
    let mut counts = vec![0_u8; bw];
    let mut row_tiles = vec![0.0_f32; bg.nx];
    let x_interp = bg.x_interp();

    for by in 0..bh {
        sums.fill(0.0);
        counts.fill(0);
        let masked_row = &star_masked[by * bw..(by + 1) * bw];

        for dy in 0..BIN {
            let y = by * BIN + dy;
            bg.row_tiles(y, &mut row_tiles);
            let src = &plane.data[y * w..y * w + bw * BIN];
            let x_int = &x_interp[..bw * BIN];

            for (bx, (&masked, (sum_out, cnt_out))) in
                masked_row.iter().zip(sums.iter_mut().zip(counts.iter_mut())).enumerate()
            {
                if masked {
                    continue;
                }
                let base = bx * BIN;
                let mut s = 0.0_f32;
                let mut c = 0_u8;
                for dx in 0..BIN {
                    let val = src[base + dx];
                    if val.is_finite() {
                        let (ix0, ix1, wx) = x_int[base + dx];
                        let sky = row_tiles[ix0] + wx * (row_tiles[ix1] - row_tiles[ix0]);
                        let diff = val - sky;
                        if diff.is_finite() {
                            s += diff;
                            c += 1;
                        }
                    }
                }
                *sum_out += s;
                *cnt_out += c;
            }
        }

        let dst = &mut data[by * bw..(by + 1) * bw];
        for ((out, &sum), &cnt) in dst.iter_mut().zip(&sums).zip(&counts) {
            if cnt >= 8 {
                *out = sum / f32::from(cnt);
            }
        }
    }

    // Rauschen direkt auf der 4 × 4-Ebene messen: bei Bayer-Aufnahmen sind Nachbarpixel
    // korreliert, sodass das Rauschen dort etwas langsamer als 1/4 fällt.
    let step = if data.len() <= 32_768 { 1 } else { data.len().div_ceil(32_768) | 1 };
    let mut sample: Vec<f32> = data.iter().step_by(step).copied().filter(|v| v.is_finite()).collect();
    if sample.len() < 100 {
        return None;
    }

    let (med_bin, sigma_bin) = clipped_median_and_sigma(&mut sample);
    if !sigma_bin.is_finite() || sigma_bin <= 0.0 {
        return None;
    }

    if med_bin != 0.0 {
        for v in &mut data {
            if v.is_finite() {
                *v -= med_bin;
            }
        }
    }

    Some(BinnedGrid { bw, bh, cx: bw as f32 * 0.5, cy: bh as f32 * 0.5, sigma: sigma_bin, data })
}

fn verify_and_refine(
    grid: &BinnedGrid,
    initial: HoughLine,
    full_w: u32,
    full_h: u32,
) -> Option<VerifiedTrail> {
    let coarse = refine_line_coarse(grid, initial);
    let profile0 = sample_profile(grid, coarse)?;
    let seg0 = find_segment(&profile0.snr)?;

    let refined = refine_line_pca(grid, coarse, &seg0, profile0.s_min);
    let profile = sample_profile(grid, refined)?;
    let seg = find_segment(&profile.snr)?;

    if !check_segment_strength(&profile.snr, &seg) {
        return None;
    }

    let s_start = profile.s_min + seg.s0 as f32;
    let s_end = profile.s_min + seg.s1 as f32;
    if s_end - s_start < MIN_TRAIL_LENGTH_BIN {
        return None;
    }

    let width_bin = measure_width_bin(grid, refined, s_start, s_end)?;
    if width_bin > MAX_TRAIL_WIDTH_BIN {
        return None;
    }

    let trail = compute_full_endpoints(grid, refined, &profile, &seg, full_w, full_h)?;
    let full_len = (trail.x1 - trail.x0).hypot(trail.y1 - trail.y0);
    if full_len < MIN_TRAIL_LENGTH_PX {
        return None;
    }

    Some(VerifiedTrail { trail, line: refined, s_start, s_end, width_bin })
}

fn refine_line_coarse(grid: &BinnedGrid, initial: HoughLine) -> HoughLine {
    let dtheta_step = 0.2_f32.to_radians();
    let mut best = initial;
    let mut best_score = f32::NEG_INFINITY;

    for dt in -2_i32..=2 {
        let theta = initial.theta + dt as f32 * dtheta_step;
        for dr in -2_i32..=2 {
            let rho = initial.rho + dr as f32 * 0.5;
            let cand = HoughLine::normalized(theta, rho);
            if let Some(profile) = sample_profile(grid, cand) {
                let mut score = 0.0_f32;
                for v in profile.snr.into_iter().flatten() {
                    if v > 0.5 {
                        score += v.min(STEP_CAP_SNR);
                    }
                }
                if score > best_score {
                    best_score = score;
                    best = cand;
                }
            }
        }
    }
    best
}

fn sample_profile(grid: &BinnedGrid, line: HoughLine) -> Option<LineProfile> {
    let (nx, ny) = line.normal();
    let (tx, ty) = line.tangent();
    let px0 = grid.cx + line.rho * nx;
    let py0 = grid.cy + line.rho * ny;
    let (s_min, s_max) = clip_line_to_rect(px0, py0, tx, ty, (grid.bw - 1) as f32, (grid.bh - 1) as f32)?;
    let len = (s_max - s_min).floor() as usize + 1;
    if (len as f32) < MIN_TRAIL_LENGTH_BIN {
        return None;
    }

    let mut snr = Vec::with_capacity(len);
    for i in 0..len {
        let s = s_min + i as f32;
        let x = px0 + s * tx;
        let y = py0 + s * ty;

        let mut core_sum = 0.0_f32;
        let mut core_cnt = 0_u32;
        for d in [-1_isize, 0, 1] {
            let sx = (x + d as f32 * nx).round() as isize;
            let sy = (y + d as f32 * ny).round() as isize;
            if let Some(v) = grid.get(sx, sy) {
                core_sum += v;
                core_cnt += 1;
            }
        }
        if core_cnt == 0 {
            snr.push(None);
            continue;
        }

        let mut flank_sum = 0.0_f32;
        let mut flank_cnt = 0_u32;
        for d in [-6_isize, -5, 5, 6] {
            let sx = (x + d as f32 * nx).round() as isize;
            let sy = (y + d as f32 * ny).round() as isize;
            if let Some(v) = grid.get(sx, sy) {
                flank_sum += v;
                flank_cnt += 1;
            }
        }

        let k = core_cnt as f32;
        let flank_mean = if flank_cnt > 0 { flank_sum / flank_cnt as f32 } else { 0.0 };
        let diff = core_sum - k * flank_mean;
        let var_factor = k + if flank_cnt > 0 { (k * k) / flank_cnt as f32 } else { 0.0 };
        snr.push(Some(diff / (var_factor.sqrt() * grid.sigma)));
    }

    Some(LineProfile { s_min, snr })
}

fn find_segment(snr: &[Option<f32>]) -> Option<Segment> {
    let n = snr.len();
    if n < MIN_TRAIL_LENGTH_BIN as usize {
        return None;
    }

    let mut active = vec![false; n];
    for (i, slot) in active.iter_mut().enumerate() {
        let lo = i.saturating_sub(BOXCAR_HALF);
        let hi = (i + BOXCAR_HALF).min(n - 1);
        let mut sum = 0.0_f32;
        let mut cnt = 0_u32;
        for v in snr[lo..=hi].iter().flatten() {
            sum += v.min(STEP_CAP_SNR);
            cnt += 1;
        }
        if cnt >= 4 && sum / cnt as f32 >= ACTIVE_MEAN_MIN {
            *slot = true;
        }
    }

    // Kurze Lücken überbrücken (ausgeblendete helle Sterne oder kreuzende Spuren).
    let mut i = 0usize;
    while i < n {
        if active[i] {
            i += 1;
            continue;
        }
        let gap_start = i;
        while i < n && !active[i] {
            i += 1;
        }
        if gap_start > 0 && i < n && i - gap_start <= MAX_GAP_BIN {
            active[gap_start..i].fill(true);
        }
    }

    let mut pieces: Vec<(usize, usize)> = Vec::new();
    let mut idx = 0usize;
    while idx < n {
        if !active[idx] {
            idx += 1;
            continue;
        }
        let start = idx;
        while idx < n && active[idx] {
            idx += 1;
        }
        let end = idx - 1;
        if end - start + 1 < MIN_PIECE_LEN_BIN {
            continue;
        }
        let mut sum = 0.0_f32;
        let mut cnt = 0_u32;
        for v in snr[start..=end].iter().flatten() {
            sum += v.min(STEP_CAP_SNR);
            cnt += 1;
        }
        if cnt >= 10 && sum / cnt as f32 >= MIN_PIECE_MEAN_SNR {
            pieces.push((start, end));
        }
    }

    if pieces.is_empty() {
        return None;
    }

    let mut active_steps = vec![false; n];
    let mut total_piece_len = 0usize;
    for &(ps, pe) in &pieces {
        active_steps[ps..=pe].fill(true);
        total_piece_len += pe - ps + 1;
    }
    if total_piece_len < MIN_ACTIVE_STEPS {
        return None;
    }

    let mut s0 = pieces[0].0;
    let mut s1 = pieces[pieces.len() - 1].1;
    while s0 < s1 && local_mean_3(snr, s0) < 0.8 {
        s0 += 1;
    }
    while s1 > s0 && local_mean_3(snr, s1) < 0.8 {
        s1 -= 1;
    }
    if s0 <= BORDER_SNAP_BIN {
        s0 = 0;
    }
    if s1 + BORDER_SNAP_BIN + 1 >= n {
        s1 = n - 1;
    }

    if (s1 - s0) as f32 + 1.0 < MIN_TRAIL_LENGTH_BIN {
        return None;
    }

    Some(Segment { s0, s1, active_steps })
}

fn local_mean_3(snr: &[Option<f32>], idx: usize) -> f32 {
    let lo = idx.saturating_sub(1);
    let hi = (idx + 1).min(snr.len() - 1);
    let mut sum = 0.0_f32;
    let mut cnt = 0_u32;
    for v in snr[lo..=hi].iter().flatten() {
        sum += v.min(STEP_CAP_SNR);
        cnt += 1;
    }
    if cnt > 0 { sum / cnt as f32 } else { 0.0 }
}

fn check_segment_strength(snr: &[Option<f32>], seg: &Segment) -> bool {
    let mut values: Vec<f32> = Vec::with_capacity(seg.s1 - seg.s0 + 1);
    let mut capped_sum = 0.0_f32;
    let mut pos_count = 0usize;

    for (i, opt) in snr.iter().enumerate().take(seg.s1 + 1).skip(seg.s0) {
        if !seg.active_steps[i] {
            continue;
        }
        if let Some(v) = *opt {
            values.push(v);
            capped_sum += v.min(STEP_CAP_SNR);
            if v > 0.5 {
                pos_count += 1;
            }
        }
    }

    if values.len() < MIN_ACTIVE_STEPS {
        return false;
    }

    let total_z = capped_sum / (values.len() as f32).sqrt();
    let pos_frac = pos_count as f32 / values.len() as f32;
    let p60_idx = ((values.len() * 60) / 100).min(values.len() - 1);
    let p60 = *values.select_nth_unstable_by(p60_idx, f32::total_cmp).1;

    total_z >= MIN_TOTAL_Z && pos_frac >= MIN_POS_FRACTION && p60 >= MIN_P60_SNR
}

/// Verfeinert Winkel und Abstand per gewichteter Hauptkomponentenanalyse (PCA).
fn refine_line_pca(grid: &BinnedGrid, line: HoughLine, seg: &Segment, s_min: f32) -> HoughLine {
    let (nx, ny) = line.normal();
    let (tx, ty) = line.tangent();
    let px0 = grid.cx + line.rho * nx;
    let py0 = grid.cy + line.rho * ny;
    let cap_w = 5.0 * grid.sigma;
    let min_w = grid.sigma;

    let mut sum_w = 0.0_f64;
    let mut sum_x = 0.0_f64;
    let mut sum_y = 0.0_f64;
    let mut pts: Vec<(f64, f64, f64)> = Vec::new();

    for (i, active) in seg.active_steps.iter().enumerate().take(seg.s1 + 1).skip(seg.s0) {
        if !*active {
            continue;
        }
        let s = s_min + i as f32;
        let x = px0 + s * tx;
        let y = py0 + s * ty;

        let mut flank_sum = 0.0_f32;
        let mut flank_cnt = 0_u32;
        for d in [-6_isize, -5, 5, 6] {
            let sx = (x + d as f32 * nx).round() as isize;
            let sy = (y + d as f32 * ny).round() as isize;
            if let Some(v) = grid.get(sx, sy) {
                flank_sum += v;
                flank_cnt += 1;
            }
        }
        let flank = if flank_cnt > 0 { flank_sum / flank_cnt as f32 } else { 0.0 };

        for d in -2_isize..=2 {
            let sx = (x + d as f32 * nx).round() as isize;
            let sy = (y + d as f32 * ny).round() as isize;
            if let Some(v) = grid.get(sx, sy) {
                let net = v - flank;
                if net > min_w {
                    let wt = f64::from(net.min(cap_w));
                    let gx = sx as f64;
                    let gy = sy as f64;
                    sum_w += wt;
                    sum_x += wt * gx;
                    sum_y += wt * gy;
                    pts.push((gx, gy, wt));
                }
            }
        }
    }

    if pts.len() < 20 || sum_w <= 0.0 {
        return line;
    }

    let mx = sum_x / sum_w;
    let my = sum_y / sum_w;
    let mut sxx = 0.0_f64;
    let mut syy = 0.0_f64;
    let mut sxy = 0.0_f64;
    for &(gx, gy, wt) in &pts {
        let dx = gx - mx;
        let dy = gy - my;
        sxx += wt * dx * dx;
        syy += wt * dy * dy;
        sxy += wt * dx * dy;
    }

    let tangent_angle = 0.5 * (2.0 * sxy).atan2(sxx - syy);
    let mut new_theta = tangent_angle + std::f64::consts::FRAC_PI_2;
    while new_theta < 0.0 {
        new_theta += std::f64::consts::PI;
    }
    while new_theta >= std::f64::consts::PI {
        new_theta -= std::f64::consts::PI;
    }

    let new_theta_f = new_theta as f32;
    let diff = (new_theta_f - line.theta).abs();
    let dtheta = diff.min(PI - diff);
    if dtheta > 3.0_f32.to_radians() {
        return line;
    }

    let new_rho =
        ((mx - f64::from(grid.cx)) * new_theta.cos() + (my - f64::from(grid.cy)) * new_theta.sin()) as f32;
    HoughLine::normalized(new_theta_f, new_rho)
}

/// Misst die mittlere Querbreite (FWHM) in 4 × 4-Gitterpixeln über den Abschnitt `s_start..s_end`.
fn measure_width_bin(grid: &BinnedGrid, line: HoughLine, s_start: f32, s_end: f32) -> Option<f32> {
    let (nx, ny) = line.normal();
    let (tx, ty) = line.tangent();
    let px0 = grid.cx + line.rho * nx;
    let py0 = grid.cy + line.rho * ny;

    const BINS: usize = (PROFILE_HALF_WIDTH * 2 + 1) as usize;
    let mut sums = [0.0_f64; BINS];
    let mut counts = [0_u32; BINS];

    let steps = (s_end - s_start).floor() as usize + 1;
    for i in 0..steps {
        let s = s_start + i as f32;
        let x = px0 + s * tx;
        let y = py0 + s * ty;
        for (idx, d) in (-PROFILE_HALF_WIDTH..=PROFILE_HALF_WIDTH).enumerate() {
            let sx = (x + d as f32 * nx).round() as isize;
            let sy = (y + d as f32 * ny).round() as isize;
            if let Some(v) = grid.get(sx, sy) {
                sums[idx] += f64::from(v);
                counts[idx] += 1;
            }
        }
    }

    let mut prof = [None; BINS];
    for ((slot, &sum), &cnt) in prof.iter_mut().zip(&sums).zip(&counts) {
        if cnt >= 10 {
            *slot = Some((sum / f64::from(cnt)) as f32);
        }
    }

    let mut base_sum = 0.0_f32;
    let mut base_cnt = 0_u32;
    for idx in [0usize, 1, 2, BINS - 3, BINS - 2, BINS - 1] {
        if let Some(v) = prof[idx] {
            base_sum += v;
            base_cnt += 1;
        }
    }
    let base = if base_cnt > 0 { base_sum / base_cnt as f32 } else { 0.0 };

    let center = PROFILE_HALF_WIDTH as usize;
    let mut peak_idx = center;
    let mut peak_val = f32::NEG_INFINITY;
    for (idx, opt) in prof.iter().enumerate().take(center + 3).skip(center - 2) {
        if let Some(v) = *opt {
            let h = v - base;
            if h > peak_val {
                peak_val = h;
                peak_idx = idx;
            }
        }
    }
    if !peak_val.is_finite() || peak_val <= 0.3 * grid.sigma {
        return None;
    }
    let half = 0.5 * peak_val;

    let left_hw = half_width_side(&prof, peak_idx, base, half, -1);
    let right_hw = half_width_side(&prof, peak_idx, base, half, 1);

    match (left_hw, right_hw) {
        (Some(l), Some(r)) => Some(l + r),
        (Some(l), None) => Some(2.0 * l),
        (None, Some(r)) => Some(2.0 * r),
        (None, None) => None,
    }
}

fn half_width_side(prof: &[Option<f32>], peak_idx: usize, base: f32, half: f32, dir: isize) -> Option<f32> {
    let mut prev_h = prof[peak_idx]? - base;
    let prof_len = prof.len() as isize;
    let mut step = 1_isize;
    while step < PROFILE_HALF_WIDTH {
        let idx = peak_idx as isize + dir * step;
        if !(0..prof_len).contains(&idx) {
            return None;
        }
        let val = prof[idx as usize]?;
        let h = val - base;
        if h < half {
            let denom = prev_h - h;
            let frac = if denom > 1e-9 { ((prev_h - half) / denom).clamp(0.0, 1.0) } else { 0.5 };
            return Some((step - 1) as f32 + frac);
        }
        prev_h = h;
        step += 1;
    }
    Some(MAX_TRAIL_WIDTH_BIN + 1.0)
}

fn compute_full_endpoints(
    grid: &BinnedGrid,
    line: HoughLine,
    profile: &LineProfile,
    seg: &Segment,
    full_w: u32,
    full_h: u32,
) -> Option<Trail> {
    let (nx, ny) = line.normal();
    let (tx, ty) = line.tangent();
    let max_fx = (full_w - 1) as f32;
    let max_fy = (full_h - 1) as f32;

    let bin_px = grid.cx + line.rho * nx;
    let bin_py = grid.cy + line.rho * ny;
    let full_px = bin_px * BIN as f32 + 1.5;
    let full_py = bin_py * BIN as f32 + 1.5;

    let (full_s_min, full_s_max) = clip_line_to_rect(full_px, full_py, tx, ty, max_fx, max_fy)?;

    let s0_full = if seg.s0 == 0 {
        full_s_min
    } else {
        ((profile.s_min + seg.s0 as f32) * BIN as f32).clamp(full_s_min, full_s_max)
    };
    let s1_full = if seg.s1 + 1 >= profile.snr.len() {
        full_s_max
    } else {
        ((profile.s_min + seg.s1 as f32) * BIN as f32).clamp(full_s_min, full_s_max)
    };

    let x0 = (full_px + s0_full * tx).clamp(0.0, max_fx);
    let y0 = (full_py + s0_full * ty).clamp(0.0, max_fy);
    let x1 = (full_px + s1_full * tx).clamp(0.0, max_fx);
    let y1 = (full_py + s1_full * ty).clamp(0.0, max_fy);

    if x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite() {
        Some(Trail { x0, y0, x1, y1 })
    } else {
        None
    }
}

fn is_duplicate_trail(existing: &[VerifiedTrail], cand: &VerifiedTrail, cx: f32, cy: f32) -> bool {
    let mid_x = (0.5 * (cand.trail.x0 + cand.trail.x1) - 1.5) / BIN as f32;
    let mid_y = (0.5 * (cand.trail.y0 + cand.trail.y1) - 1.5) / BIN as f32;

    for prev in existing {
        let diff = (prev.line.theta - cand.line.theta).abs();
        let dtheta = diff.min(PI - diff);
        if dtheta > 6.0_f32.to_radians() {
            continue;
        }
        let (nx, ny) = prev.line.normal();
        let dist_bin = ((mid_x - cx) * nx + (mid_y - cy) * ny - prev.line.rho).abs();
        if dist_bin <= 5.0 {
            return true;
        }
    }
    false
}

fn erase_confirmed_trail(
    grid: &mut BinnedGrid,
    hough: &mut HoughSpace,
    mask_pixels: &[(u32, u32)],
    mask_active: &mut [bool],
    found: &VerifiedTrail,
) {
    let (nx, ny) = found.line.normal();
    let (tx, ty) = found.line.tangent();
    let clear_hw = (found.width_bin * 0.5 + 2.5).max(4.0);
    let s_lo = found.s_start - 4.0;
    let s_hi = found.s_end + 4.0;

    for (i, &(bx, by)) in mask_pixels.iter().enumerate() {
        if !mask_active[i] {
            continue;
        }
        let dx = bx as f32 - grid.cx;
        let dy = by as f32 - grid.cy;
        let perp = (dx * nx + dy * ny - found.line.rho).abs();
        let along = dx * tx + dy * ty;
        if perp <= clear_hw && (s_lo..=s_hi).contains(&along) {
            mask_active[i] = false;
            hough.subtract_pixel(dx, dy);
        }
    }

    let px0 = grid.cx + found.line.rho * nx;
    let py0 = grid.cy + found.line.rho * ny;
    let steps = (s_hi - s_lo).max(0.0).ceil() as usize + 1;
    let hw_i = clear_hw.ceil() as isize;
    let bw_i = grid.bw as isize;
    let bh_i = grid.bh as isize;
    for step in 0..steps {
        let s = s_lo + step as f32;
        let x = px0 + s * tx;
        let y = py0 + s * ty;
        for d in -hw_i..=hw_i {
            let sx = (x + d as f32 * nx).round() as isize;
            let sy = (y + d as f32 * ny).round() as isize;
            if (0..bw_i).contains(&sx) && (0..bh_i).contains(&sy) {
                grid.data[sy as usize * grid.bw + sx as usize] = f32::NAN;
            }
        }
    }
}

/// Schneidet die Gerade `P(s) = (px + s·tx, py + s·ty)` mit dem Rechteck `[0, max_x] × [0, max_y]`.
fn clip_line_to_rect(px: f32, py: f32, tx: f32, ty: f32, max_x: f32, max_y: f32) -> Option<(f32, f32)> {
    let mut s_min = f32::NEG_INFINITY;
    let mut s_max = f32::INFINITY;

    if tx.abs() < 1e-7 {
        if !(0.0..=max_x).contains(&px) {
            return None;
        }
    } else {
        let t0 = -px / tx;
        let t1 = (max_x - px) / tx;
        let (lo, hi) = if t0 < t1 { (t0, t1) } else { (t1, t0) };
        s_min = s_min.max(lo);
        s_max = s_max.min(hi);
    }

    if ty.abs() < 1e-7 {
        if !(0.0..=max_y).contains(&py) {
            return None;
        }
    } else {
        let t0 = -py / ty;
        let t1 = (max_y - py) / ty;
        let (lo, hi) = if t0 < t1 { (t0, t1) } else { (t1, t0) };
        s_min = s_min.max(lo);
        s_max = s_max.min(hi);
    }

    if s_min <= s_max && s_min.is_finite() && s_max.is_finite() { Some((s_min, s_max)) } else { None }
}

#[derive(Debug, Clone, Copy)]
struct FullLine {
    mx: f32,
    my: f32,
    tx: f32,
    ty: f32,
    nx: f32,
    ny: f32,
}

struct LocalStar {
    s_lo: f32,
    s_hi: f32,
    d_lo: f32,
    d_hi: f32,
    min_x: f32,
    max_x: f32,
    min_y: f32,
    max_y: f32,
    r2: f32,
}

struct FullContext<'a> {
    plane: &'a Plane,
    bg: &'a BackgroundModel,
    stars: &'a [LocalStar],
    sigma: f32,
}

impl FullContext<'_> {
    fn active_stars_at(&self, s: f32, out: &mut Vec<usize>) {
        out.clear();
        for (idx, star) in self.stars.iter().enumerate() {
            if (star.s_lo..=star.s_hi).contains(&s) {
                out.push(idx);
            }
        }
    }

    #[inline]
    fn residual(&self, line: FullLine, s: f32, d: f32, active_stars: &[usize]) -> Option<f32> {
        let x = line.mx + s * line.tx + d * line.nx;
        let y = line.my + s * line.ty + d * line.ny;
        let ix = x.round() as isize;
        let iy = y.round() as isize;
        let w = self.plane.width as isize;
        let h = self.plane.height as isize;
        if !(0..w).contains(&ix) || !(0..h).contains(&iy) {
            return None;
        }
        let fx = ix as f32;
        let fy = iy as f32;
        for &star_idx in active_stars {
            let st = &self.stars[star_idx];
            if !(st.d_lo..=st.d_hi).contains(&d) {
                continue;
            }
            let dx = if fx < st.min_x {
                st.min_x - fx
            } else if fx > st.max_x {
                fx - st.max_x
            } else {
                0.0
            };
            let dy = if fy < st.min_y {
                st.min_y - fy
            } else if fy > st.max_y {
                fy - st.max_y
            } else {
                0.0
            };
            if dx * dx + dy * dy <= st.r2 {
                return None;
            }
        }
        let ux = ix as usize;
        let uy = iy as usize;
        let raw = self.plane.data[uy * self.plane.width as usize + ux];
        if !raw.is_finite() {
            return None;
        }
        let res = raw - self.bg.at(ux, uy);
        res.is_finite().then_some(res)
    }
}

struct SampledStrip {
    s0: f32,
    s1: f32,
    n_samples: usize,
    /// Gespeichert nach Versatz `d_idx * n_samples + i`, damit Teilbereiche je Versatz zusammenliegen.
    rows: Vec<f32>,
}

impl SampledStrip {
    #[inline]
    fn offset_slice(&self, d: isize, i0: usize, i1: usize) -> &[f32] {
        let d_idx = (d + FULL_PROFILE_HALF) as usize;
        let base = d_idx * self.n_samples;
        &self.rows[base + i0..=base + i1]
    }

    #[inline]
    fn value_at(&self, d: isize, i: usize) -> f32 {
        let d_idx = (d + FULL_PROFILE_HALF) as usize;
        self.rows[d_idx * self.n_samples + i]
    }

    #[inline]
    fn s_at(&self, i: usize) -> f32 {
        if self.n_samples <= 1 {
            self.s0
        } else {
            self.s0 + (i as f32) * (self.s1 - self.s0) / ((self.n_samples - 1) as f32)
        }
    }

    #[inline]
    fn step_s(&self) -> f32 {
        if self.n_samples <= 1 { 1.0 } else { (self.s1 - self.s0) / ((self.n_samples - 1) as f32) }
    }
}

struct SpanMetrics {
    is_bright_wide: bool,
    fwhm_px: Option<f32>,
}

fn verify_full_resolution(
    plane: &Plane,
    bg: &BackgroundModel,
    footprints: &[StarFootprint],
    grid: &BinnedGrid,
    found: VerifiedTrail,
) -> Option<VerifiedTrail> {
    let sigma = bg.noise;
    if !sigma.is_finite() || sigma <= 0.0 {
        return None;
    }

    let max_fx = (plane.width - 1) as f32;
    let max_fy = (plane.height - 1) as f32;

    let dx = found.trail.x1 - found.trail.x0;
    let dy = found.trail.y1 - found.trail.y0;
    let init_len = dx.hypot(dy);
    if !init_len.is_finite() || init_len < MIN_TRAIL_LENGTH_PX {
        return None;
    }

    let tx0 = dx / init_len;
    let ty0 = dy / init_len;
    let init_line = FullLine {
        mx: 0.5 * (found.trail.x0 + found.trail.x1),
        my: 0.5 * (found.trail.y0 + found.trail.y1),
        tx: tx0,
        ty: ty0,
        nx: -ty0,
        ny: tx0,
    };
    let half_len = 0.5 * init_len;
    let start_at_border = is_near_border(found.trail.x0, found.trail.y0, max_fx, max_fy);
    let end_at_border = is_near_border(found.trail.x1, found.trail.y1, max_fx, max_fy);

    // Lage (Abstand und Winkel) in voller Auflösung auf den höchsten schmalen Gipfel ausrichten.
    let refine_stars =
        collect_local_stars(footprints, init_line, half_len + 4.0, REFINE_STRIP_HALF as f32 + 2.0);
    let refine_ctx = FullContext { plane, bg, stars: &refine_stars, sigma };
    let line = refine_line_full(&refine_ctx, init_line, -half_len, half_len);

    let (full_s_min, full_s_max) = clip_line_to_rect(line.mx, line.my, line.tx, line.ty, max_fx, max_fy)?;
    let s0_init = if start_at_border { full_s_min } else { (-half_len).clamp(full_s_min, full_s_max) };
    let s1_init = if end_at_border { full_s_max } else { half_len.clamp(full_s_min, full_s_max) };
    if s1_init - s0_init < MIN_TRAIL_LENGTH_PX - 20.0 {
        return None;
    }

    // Querprofil auf der verfeinerten Linie samt Sternmaske erheben.
    let max_s = s0_init.abs().max(s1_init.abs()) + ENDPOINT_OUTWARD_PX + 4.0;
    let profile_stars = collect_local_stars(footprints, line, max_s, FULL_PROFILE_HALF as f32 + 2.0);
    let ctx = FullContext { plane, bg, stars: &profile_stars, sigma };
    let strip = sample_full_strip(&ctx, line, s0_init, s1_init);
    if strip.n_samples < 16 {
        return None;
    }

    let mut scratch = Vec::with_capacity(strip.n_samples);
    let (s0_sel, s1_sel, metrics) =
        if let Some(m) = evaluate_span(&strip, 0, strip.n_samples - 1, sigma, &mut scratch) {
            (s0_init, s1_init, m)
        } else if s1_init - s0_init > MIN_TRAIL_LENGTH_PX + 20.0 {
            let (i0, i1, m) = find_subsegment(&strip, sigma, &mut scratch)?;
            (strip.s_at(i0), strip.s_at(i1), m)
        } else {
            return None;
        };

    let (s0_final, s1_final) =
        refine_endpoints_full(&ctx, line, (full_s_min, full_s_max), (s0_sel, s1_sel), metrics.is_bright_wide);
    if s1_final - s0_final < MIN_TRAIL_LENGTH_PX {
        return None;
    }

    let x0 = (line.mx + s0_final * line.tx).clamp(0.0, max_fx);
    let y0 = (line.my + s0_final * line.ty).clamp(0.0, max_fy);
    let x1 = (line.mx + s1_final * line.tx).clamp(0.0, max_fx);
    let y1 = (line.my + s1_final * line.ty).clamp(0.0, max_fy);
    if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
        return None;
    }
    if (x1 - x0).hypot(y1 - y0) < MIN_TRAIL_LENGTH_PX {
        return None;
    }

    let bx0 = (x0 - 1.5) / BIN as f32;
    let by0 = (y0 - 1.5) / BIN as f32;
    let bx1 = (x1 - 1.5) / BIN as f32;
    let by1 = (y1 - 1.5) / BIN as f32;
    let bmx = 0.5 * (bx0 + bx1);
    let bmy = 0.5 * (by0 + by1);
    let raw_theta = (by1 - by0).atan2(bx1 - bx0) - FRAC_PI_2;
    let raw_rho = (bmx - grid.cx) * raw_theta.cos() + (bmy - grid.cy) * raw_theta.sin();
    let refined_hough = HoughLine::normalized(raw_theta, raw_rho);
    let (ltx, lty) = refined_hough.tangent();
    let sa = (bx0 - grid.cx) * ltx + (by0 - grid.cy) * lty;
    let sb = (bx1 - grid.cx) * ltx + (by1 - grid.cy) * lty;
    let (s_start, s_end) = if sa <= sb { (sa, sb) } else { (sb, sa) };
    let width_bin = metrics.fwhm_px.map_or(found.width_bin, |w| (w / BIN as f32).max(1.0));

    Some(VerifiedTrail { trail: Trail { x0, y0, x1, y1 }, line: refined_hough, s_start, s_end, width_bin })
}

#[inline]
fn is_near_border(x: f32, y: f32, max_fx: f32, max_fy: f32) -> bool {
    x <= 1.5 || x >= max_fx - 1.5 || y <= 1.5 || y >= max_fy - 1.5
}

fn collect_local_stars(
    footprints: &[StarFootprint],
    line: FullLine,
    max_s: f32,
    max_d: f32,
) -> Vec<LocalStar> {
    let mut out = Vec::new();
    for fp in footprints {
        let min_x = fp.min_x as f32;
        let max_x = fp.max_x as f32;
        let min_y = fp.min_y as f32;
        let max_y = fp.max_y as f32;
        let r = fp.pad + 1.0;
        let cx = 0.5 * (min_x + max_x);
        let cy = 0.5 * (min_y + max_y);
        let hx = 0.5 * (max_x - min_x) + r + 1.0;
        let hy = 0.5 * (max_y - min_y) + r + 1.0;

        let rel_x = cx - line.mx;
        let rel_y = cy - line.my;
        let s_star = rel_x * line.tx + rel_y * line.ty;
        let hs = hx * line.tx.abs() + hy * line.ty.abs();
        if s_star.abs() > max_s + hs {
            continue;
        }
        let d_star = rel_x * line.nx + rel_y * line.ny;
        let hd = hx * line.nx.abs() + hy * line.ny.abs();
        if d_star.abs() > max_d + hd {
            continue;
        }
        out.push(LocalStar {
            s_lo: s_star - hs,
            s_hi: s_star + hs,
            d_lo: d_star - hd,
            d_hi: d_star + hd,
            min_x,
            max_x,
            min_y,
            max_y,
            r2: r * r,
        });
    }
    out
}

/// Sucht in kleinen Schritten nach Querversatz und Winkelkippung (Endpunktversatz `ds`)
/// mit dem höchsten schmalen Gipfel, ohne die Daten mehrmals aus dem Bild zu lesen.
fn refine_line_full(ctx: &FullContext<'_>, line: FullLine, s0: f32, s1: f32) -> FullLine {
    let span = s1 - s0;
    if span < 20.0 {
        return line;
    }
    let n_steps = ((span.floor() as usize) + 1).clamp(16, REFINE_MAX_SAMPLES);
    let mut strip = vec![f32::NAN; n_steps * REFINE_STRIP_BINS];
    let mut u_coords = Vec::with_capacity(n_steps);
    let mut active_stars = Vec::with_capacity(8);

    let lo_clamp = -4.0 * ctx.sigma;
    let hi_clamp = 6.0 * ctx.sigma;
    let denom = (n_steps - 1) as f32;

    for i in 0..n_steps {
        let frac = i as f32 / denom;
        let s = s0 + frac * span;
        u_coords.push(2.0 * frac - 1.0);
        ctx.active_stars_at(s, &mut active_stars);
        let row = &mut strip[i * REFINE_STRIP_BINS..(i + 1) * REFINE_STRIP_BINS];
        for (slot, d) in row.iter_mut().zip(-REFINE_STRIP_HALF..=REFINE_STRIP_HALF) {
            if let Some(v) = ctx.residual(line, s, d as f32, &active_stars) {
                *slot = v.clamp(lo_clamp, hi_clamp);
            }
        }
    }

    let mut best_dr = 0.0_f32;
    let mut best_ds = 0.0_f32;
    let mut best_score = score_refine_hypothesis(&strip, &u_coords, 0.0, 0.0, ctx.sigma)
        .unwrap_or(f32::NEG_INFINITY);

    for dr_i in -REFINE_MAX_RHO_PX..=REFINE_MAX_RHO_PX {
        let dr = dr_i as f32;
        for ds_i in -REFINE_MAX_END_SHIFT_PX..=REFINE_MAX_END_SHIFT_PX {
            let ds = ds_i as f32;
            if let Some(sc) = score_refine_hypothesis(&strip, &u_coords, dr, ds, ctx.sigma)
                && sc > best_score
            {
                best_score = sc;
                best_dr = dr;
                best_ds = ds;
            }
        }
    }

    let coarse_dr = best_dr;
    let coarse_ds = best_ds;
    for ddr in [-0.5_f32, 0.0, 0.5] {
        for dds in [-0.5_f32, 0.0, 0.5] {
            if ddr == 0.0 && dds == 0.0 {
                continue;
            }
            let dr = coarse_dr + ddr;
            let ds = coarse_ds + dds;
            if let Some(sc) = score_refine_hypothesis(&strip, &u_coords, dr, ds, ctx.sigma)
                && sc > best_score
            {
                best_score = sc;
                best_dr = dr;
                best_ds = ds;
            }
        }
    }

    if !best_score.is_finite() {
        return line;
    }

    let sx0 = line.mx + s0 * line.tx + (best_dr - best_ds) * line.nx;
    let sy0 = line.my + s0 * line.ty + (best_dr - best_ds) * line.ny;
    let sx1 = line.mx + s1 * line.tx + (best_dr + best_ds) * line.nx;
    let sy1 = line.my + s1 * line.ty + (best_dr + best_ds) * line.ny;
    let vx = sx1 - sx0;
    let vy = sy1 - sy0;
    let new_len = vx.hypot(vy);
    if !new_len.is_finite() || new_len <= 0.0 {
        return line;
    }
    let tx = vx / new_len;
    let ty = vy / new_len;
    FullLine { mx: 0.5 * (sx0 + sx1), my: 0.5 * (sy0 + sy1), tx, ty, nx: -ty, ny: tx }
}

fn score_refine_hypothesis(
    strip: &[f32],
    u_coords: &[f32],
    dr: f32,
    ds: f32,
    sigma: f32,
) -> Option<f32> {
    const KERNEL: [(isize, f32); 5] = [(-2, 0.25), (-1, 1.0), (0, 1.0), (1, 1.0), (2, 0.25)];
    let mut sum = 0.0_f64;
    let mut count = 0_u32;

    for (i, &u) in u_coords.iter().enumerate() {
        // Klemmen garantiert, dass `base + k` und `base + k + 1` in `0..REFINE_STRIP_BINS` bleiben.
        let d_f = (dr + u * ds).clamp(-11.5, 11.5);
        let d_floor = d_f.floor();
        let frac = d_f - d_floor;
        let base_idx = d_floor as isize + REFINE_STRIP_HALF;
        let row = &strip[i * REFINE_STRIP_BINS..(i + 1) * REFINE_STRIP_BINS];

        let mut val_sum = 0.0_f32;
        let mut w_sum = 0.0_f32;
        for (k, wt) in KERNEL {
            let idx0 = (base_idx + k) as usize;
            let v0 = row[idx0];
            let v1 = row[idx0 + 1];
            if v0.is_finite() && v1.is_finite() {
                val_sum += wt * (v0 + frac * (v1 - v0));
                w_sum += wt;
            } else if v0.is_finite() && frac < 0.5 {
                val_sum += wt * v0;
                w_sum += wt;
            } else if v1.is_finite() && frac >= 0.5 {
                val_sum += wt * v1;
                w_sum += wt;
            }
        }
        if w_sum >= 1.5 {
            sum += f64::from(val_sum / w_sum);
            count += 1;
        }
    }

    if count < 16 {
        return None;
    }
    // Winzige Strafe gegen zielloses Abdriften auf breiten, flachen Spitzen (z. B. 16-px-Flugzeugspur).
    let tie_break = 1e-3 * sigma * (dr * dr + ds * ds);
    Some((sum / f64::from(count)) as f32 - tie_break)
}

fn sample_full_strip(ctx: &FullContext<'_>, line: FullLine, s0: f32, s1: f32) -> SampledStrip {
    let span = (s1 - s0).max(0.0);
    let n_samples = ((span.floor() as usize) + 1).clamp(1, PROFILE_MAX_SAMPLES);
    let mut rows = vec![f32::NAN; FULL_PROFILE_BINS * n_samples];
    let mut active_stars = Vec::with_capacity(8);
    let denom = (n_samples.saturating_sub(1)).max(1) as f32;

    for i in 0..n_samples {
        let s = if n_samples <= 1 { s0 } else { s0 + (i as f32) * span / denom };
        ctx.active_stars_at(s, &mut active_stars);
        for d_idx in 0..FULL_PROFILE_BINS {
            let d = d_idx as isize - FULL_PROFILE_HALF;
            if let Some(v) = ctx.residual(line, s, d as f32, &active_stars) {
                rows[d_idx * n_samples + i] = v;
            }
        }
    }

    SampledStrip { s0, s1, n_samples, rows }
}

fn evaluate_span(
    strip: &SampledStrip,
    i0: usize,
    i1: usize,
    sigma: f32,
    scratch: &mut Vec<f32>,
) -> Option<SpanMetrics> {
    if i1 <= i0 || i1 >= strip.n_samples {
        return None;
    }
    let len = i1 - i0 + 1;
    if len < 16 {
        return None;
    }

    let mut prof = [None; FULL_PROFILE_BINS];
    for (d_idx, slot) in prof.iter_mut().enumerate() {
        let d = d_idx as isize - FULL_PROFILE_HALF;
        let slice = strip.offset_slice(d, i0, i1);
        *slot = collect_trimmed_mean(slice, FULL_TRIM_FRAC, 5, scratch);
    }

    let (base_0, slope) = estimate_outer_baseline(&prof);
    let center_raw = mean_profile_range(&prof, -FULL_CENTER_HALF, FULL_CENTER_HALF, 3)?;
    let center = center_raw - base_0;
    if !center.is_finite() || center < MIN_FULL_CENTER_SIGMA * sigma {
        return None;
    }

    let (is_bright_wide, fwhm_px) = if center > BRIGHT_TRAIL_SIGMA * sigma {
        let fwhm = measure_full_fwhm(&prof, base_0, slope, sigma)?;
        if fwhm > MAX_TRAIL_WIDTH_PX {
            return None;
        }
        (true, Some(fwhm))
    } else {
        let ring_l = mean_profile_range(&prof, -FULL_RING_OUTER, -FULL_RING_INNER, 3)
            .map(|v| v - (base_0 - slope * FULL_RING_MID_D));
        let ring_r = mean_profile_range(&prof, FULL_RING_INNER, FULL_RING_OUTER, 3)
            .map(|v| v - (base_0 + slope * FULL_RING_MID_D));
        let (ring_mean, ring_max_side) = match (ring_l, ring_r) {
            (Some(l), Some(r)) => (0.5 * (l + r), l.max(r)),
            (Some(l), None) => (l, l),
            (None, Some(r)) => (r, r),
            (None, None) => return None,
        };
        if ring_mean / center > MAX_RING_TO_CENTER || ring_max_side / center > MAX_SIDE_RING_TO_CENTER {
            return None;
        }
        (false, None)
    };

    // Viertelprüfung: mindestens drei von vier gleich langen Abschnitten müssen die Spur klar zeigen.
    let mut passing_quarters = 0usize;
    for q in 0..4 {
        let q0 = i0 + (q * len) / 4;
        let q1_excl = i0 + ((q + 1) * len) / 4;
        if q1_excl <= q0 {
            continue;
        }
        let q1 = q1_excl - 1;
        if quarter_passes(strip, q0, q1, sigma, is_bright_wide, scratch) {
            passing_quarters += 1;
        }
    }
    if passing_quarters < MIN_PASSING_QUARTERS {
        return None;
    }

    Some(SpanMetrics { is_bright_wide, fwhm_px })
}

fn quarter_passes(
    strip: &SampledStrip,
    q0: usize,
    q1: usize,
    sigma: f32,
    is_bright_wide: bool,
    scratch: &mut Vec<f32>,
) -> bool {
    let mut c_sum = 0.0_f64;
    let mut c_offsets = 0_u32;
    let mut n_c = 0usize;
    for d in -FULL_CENTER_HALF..=FULL_CENTER_HALF {
        if let Some((mean, cnt)) =
            collect_trimmed_mean_with_count(strip.offset_slice(d, q0, q1), QUARTER_TRIM_FRAC, 3, scratch)
        {
            c_sum += f64::from(mean);
            c_offsets += 1;
            n_c += cnt;
        }
    }
    if c_offsets < 3 || n_c < 10 {
        return false;
    }
    let q_center = (c_sum / f64::from(c_offsets)) as f32;

    let (q_surround, n_r) = if is_bright_wide {
        let (bl, nl) =
            outer_side_median_in_range(strip, q0, q1, -FULL_OUTER_OUTER, -FULL_OUTER_INNER, scratch);
        let (br, nr) =
            outer_side_median_in_range(strip, q0, q1, FULL_OUTER_INNER, FULL_OUTER_OUTER, scratch);
        match (bl, br) {
            (Some(l), Some(r)) => (0.5 * (l + r), nl + nr),
            (Some(l), None) => (l, nl),
            (None, Some(r)) => (r, nr),
            (None, None) => return false,
        }
    } else {
        let (rl, nl) = ring_side_mean_in_range(strip, q0, q1, -FULL_RING_OUTER, -FULL_RING_INNER, scratch);
        let (rr, nr) = ring_side_mean_in_range(strip, q0, q1, FULL_RING_INNER, FULL_RING_OUTER, scratch);
        match (rl, rr) {
            (Some(l), Some(r)) => (0.5 * (l + r), nl + nr),
            (Some(l), None) => (l, nl),
            (None, Some(r)) => (r, nr),
            (None, None) => return false,
        }
    };

    if n_r < 15 {
        return false;
    }
    let se_q = sigma * (1.0 / n_c as f32 + 1.0 / n_r as f32).sqrt();
    let min_diff = (MIN_QUARTER_EXCESS_SIGMA * sigma).max(MIN_QUARTER_Z * se_q);
    q_center - q_surround >= min_diff
}

fn ring_side_mean_in_range(
    strip: &SampledStrip,
    q0: usize,
    q1: usize,
    d_lo: isize,
    d_hi: isize,
    scratch: &mut Vec<f32>,
) -> (Option<f32>, usize) {
    let mut sum = 0.0_f64;
    let mut offsets = 0_u32;
    let mut total_cnt = 0usize;
    for d in d_lo..=d_hi {
        if let Some((mean, cnt)) =
            collect_trimmed_mean_with_count(strip.offset_slice(d, q0, q1), QUARTER_TRIM_FRAC, 3, scratch)
        {
            sum += f64::from(mean);
            offsets += 1;
            total_cnt += cnt;
        }
    }
    if offsets >= 3 { (Some((sum / f64::from(offsets)) as f32), total_cnt) } else { (None, 0) }
}

fn outer_side_median_in_range(
    strip: &SampledStrip,
    q0: usize,
    q1: usize,
    d_lo: isize,
    d_hi: isize,
    scratch: &mut Vec<f32>,
) -> (Option<f32>, usize) {
    let mut vals = Vec::with_capacity((d_hi - d_lo + 1) as usize);
    let mut total_cnt = 0usize;
    for d in d_lo..=d_hi {
        if let Some((mean, cnt)) =
            collect_trimmed_mean_with_count(strip.offset_slice(d, q0, q1), QUARTER_TRIM_FRAC, 3, scratch)
        {
            vals.push(mean);
            total_cnt += cnt;
        }
    }
    if vals.len() >= 5 { (Some(median_in_place(&mut vals)), total_cnt) } else { (None, 0) }
}

fn estimate_outer_baseline(prof: &[Option<f32>; FULL_PROFILE_BINS]) -> (f32, f32) {
    let base_l = median_profile_range(prof, -FULL_OUTER_OUTER, -FULL_OUTER_INNER, 5);
    let base_r = median_profile_range(prof, FULL_OUTER_INNER, FULL_OUTER_OUTER, 5);
    match (base_l, base_r) {
        (Some(bl), Some(br)) => (0.5 * (bl + br), (br - bl) / (2.0 * FULL_OUTER_MID_D)),
        (Some(bl), None) => (bl, 0.0),
        (None, Some(br)) => (br, 0.0),
        (None, None) => (0.0, 0.0),
    }
}

fn mean_profile_range(
    prof: &[Option<f32>; FULL_PROFILE_BINS],
    d_lo: isize,
    d_hi: isize,
    min_valid: u32,
) -> Option<f32> {
    let mut sum = 0.0_f64;
    let mut cnt = 0_u32;
    for d in d_lo..=d_hi {
        if let Some(v) = prof[(d + FULL_PROFILE_HALF) as usize] {
            sum += f64::from(v);
            cnt += 1;
        }
    }
    (cnt >= min_valid).then_some((sum / f64::from(cnt)) as f32)
}

fn median_profile_range(
    prof: &[Option<f32>; FULL_PROFILE_BINS],
    d_lo: isize,
    d_hi: isize,
    min_valid: usize,
) -> Option<f32> {
    let mut vals = Vec::with_capacity((d_hi - d_lo + 1) as usize);
    for d in d_lo..=d_hi {
        if let Some(v) = prof[(d + FULL_PROFILE_HALF) as usize] {
            vals.push(v);
        }
    }
    (vals.len() >= min_valid).then(|| median_in_place(&mut vals))
}

fn measure_full_fwhm(
    prof: &[Option<f32>; FULL_PROFILE_BINS],
    base_0: f32,
    slope: f32,
    sigma: f32,
) -> Option<f32> {
    let center = FULL_PROFILE_HALF as usize;
    let mut peak_idx = center;
    let mut peak_val = f32::NEG_INFINITY;
    for d in -4_isize..=4 {
        let idx = (d + FULL_PROFILE_HALF) as usize;
        if let Some(v) = prof[idx] {
            let h = v - (base_0 + slope * d as f32);
            if h > peak_val {
                peak_val = h;
                peak_idx = idx;
            }
        }
    }
    if !peak_val.is_finite() || peak_val < MIN_FULL_CENTER_SIGMA * sigma {
        return None;
    }
    let half = 0.5 * peak_val;
    let left_hw = half_width_full_side(prof, peak_idx, base_0, slope, half, -1);
    let right_hw = half_width_full_side(prof, peak_idx, base_0, slope, half, 1);
    match (left_hw, right_hw) {
        (Some(l), Some(r)) => Some(l + r),
        (Some(l), None) => Some(2.0 * l),
        (None, Some(r)) => Some(2.0 * r),
        (None, None) => None,
    }
}

fn half_width_full_side(
    prof: &[Option<f32>; FULL_PROFILE_BINS],
    peak_idx: usize,
    base_0: f32,
    slope: f32,
    half: f32,
    dir: isize,
) -> Option<f32> {
    let d_peak = peak_idx as isize - FULL_PROFILE_HALF;
    let mut prev_h = prof[peak_idx]? - (base_0 + slope * d_peak as f32);
    let max_steps = (MAX_TRAIL_WIDTH_PX.ceil() as isize) + 2;
    let len = FULL_PROFILE_BINS as isize;
    for step in 1..=max_steps {
        let idx = peak_idx as isize + dir * step;
        if !(0..len).contains(&idx) {
            return None;
        }
        let val = prof[idx as usize]?;
        let d = idx - FULL_PROFILE_HALF;
        let h = val - (base_0 + slope * d as f32);
        if h < half {
            let denom = prev_h - h;
            let frac = if denom > 1e-9 { ((prev_h - half) / denom).clamp(0.0, 1.0) } else { 0.5 };
            return Some((step - 1) as f32 + frac);
        }
        prev_h = h;
    }
    Some(MAX_TRAIL_WIDTH_PX + 1.0)
}

/// Sucht bei überdehnten Kandidatinnen nach dem stärksten echten Teilabschnitt (≥ 300 px)
/// und prüft ihn nochmals vollständig.
fn find_subsegment(
    strip: &SampledStrip,
    sigma: f32,
    scratch: &mut Vec<f32>,
) -> Option<(usize, usize, SpanMetrics)> {
    let n = strip.n_samples;
    let step_s = strip.step_s();
    if n < 16 || step_s <= 0.0 {
        return None;
    }

    // Prüfen, ob ein wesentlicher Teil sehr hell (> 3 σ) ist, damit breite helle Spuren
    // nicht ihren eigenen Ring treffen.
    scratch.clear();
    for i in 0..n {
        if let Some(c) = strip_range_mean(strip, i, -FULL_CENTER_HALF, FULL_CENTER_HALF, 2) {
            scratch.push(c);
        }
    }
    let use_outer = if scratch.len() >= 10 {
        let p90_idx = ((scratch.len() * 90) / 100).min(scratch.len() - 1);
        let p90 = *scratch.select_nth_unstable_by(p90_idx, f32::total_cmp).1;
        p90 > BRIGHT_TRAIL_SIGMA * sigma
    } else {
        false
    };

    let lo_cap = -3.0 * sigma;
    let hi_cap = 5.0 * sigma;
    let mut excess = vec![None; n];
    for (i, slot) in excess.iter_mut().enumerate() {
        let Some(c) = strip_range_mean(strip, i, -FULL_CENTER_HALF, FULL_CENTER_HALF, 2) else {
            continue;
        };
        let surround = if use_outer {
            strip_both_sides_mean(strip, i, FULL_OUTER_INNER, FULL_OUTER_OUTER, 4)
        } else {
            strip_both_sides_mean(strip, i, FULL_RING_INNER, FULL_RING_OUTER, 3)
        };
        if let Some(r) = surround {
            *slot = Some((c - r).clamp(lo_cap, hi_cap));
        }
    }

    let hw = (SUBSEG_SMOOTH_HALF_PX / step_s).round().max(1.0) as usize;
    let active_thresh = SUBSEG_ACTIVE_SIGMA * sigma;
    let mut active = vec![false; n];
    for (i, slot) in active.iter_mut().enumerate() {
        let lo = i.saturating_sub(hw);
        let hi = (i + hw).min(n - 1);
        let mut sum = 0.0_f32;
        let mut cnt = 0_u32;
        for v in excess[lo..=hi].iter().flatten() {
            sum += *v;
            cnt += 1;
        }
        if cnt >= 3 && sum / cnt as f32 >= active_thresh {
            *slot = true;
        }
    }

    // Kurze Lücken (Sterne, blinkende Flugzeuge) innerhalb des echten Abschnitts überbrücken.
    let max_gap = (SUBSEG_MAX_GAP_PX / step_s).ceil() as usize;
    let mut idx = 0usize;
    while idx < n {
        if active[idx] {
            idx += 1;
            continue;
        }
        let gap_start = idx;
        while idx < n && !active[idx] {
            idx += 1;
        }
        if gap_start > 0 && idx < n && idx - gap_start <= max_gap {
            active[gap_start..idx].fill(true);
        }
    }

    let mut best_run: Option<(usize, usize, f64)> = None;
    let mut i = 0usize;
    while i < n {
        if !active[i] {
            i += 1;
            continue;
        }
        let start = i;
        while i < n && active[i] {
            i += 1;
        }
        let end = i - 1;
        if (end - start) as f32 * step_s < MIN_TRAIL_LENGTH_PX - 20.0 {
            continue;
        }
        let score: f64 = excess[start..=end].iter().flatten().map(|&v| f64::from(v)).sum();
        if best_run.is_none_or(|(_, _, prev)| score > prev) {
            best_run = Some((start, end, score));
        }
    }

    let (mut i0, mut i1, _) = best_run?;
    let ew = (12.0 / step_s).round().max(1.0) as usize;
    let edge_thresh = SUBSEG_EDGE_SIGMA * sigma;
    while i0 < i1 && local_excess_mean(&excess[i0..=(i0 + ew).min(i1)]) < edge_thresh {
        i0 += 1;
    }
    while i1 > i0 && local_excess_mean(&excess[i1.saturating_sub(ew)..=i1]) < edge_thresh {
        i1 -= 1;
    }

    if (i1 - i0) as f32 * step_s < MIN_TRAIL_LENGTH_PX {
        return None;
    }

    let metrics = evaluate_span(strip, i0, i1, sigma, scratch)?;
    Some((i0, i1, metrics))
}

fn strip_range_mean(strip: &SampledStrip, i: usize, d_lo: isize, d_hi: isize, min_cnt: u32) -> Option<f32> {
    let mut sum = 0.0_f32;
    let mut cnt = 0_u32;
    for d in d_lo..=d_hi {
        let v = strip.value_at(d, i);
        if v.is_finite() {
            sum += v;
            cnt += 1;
        }
    }
    (cnt >= min_cnt).then_some(sum / cnt as f32)
}

fn strip_both_sides_mean(
    strip: &SampledStrip,
    i: usize,
    inner: isize,
    outer: isize,
    min_cnt: u32,
) -> Option<f32> {
    let mut sum = 0.0_f32;
    let mut cnt = 0_u32;
    for d in -outer..=-inner {
        let v = strip.value_at(d, i);
        if v.is_finite() {
            sum += v;
            cnt += 1;
        }
    }
    for d in inner..=outer {
        let v = strip.value_at(d, i);
        if v.is_finite() {
            sum += v;
            cnt += 1;
        }
    }
    (cnt >= min_cnt).then_some(sum / cnt as f32)
}

fn local_excess_mean(slice: &[Option<f32>]) -> f32 {
    let mut sum = 0.0_f32;
    let mut cnt = 0_u32;
    for v in slice.iter().flatten() {
        sum += *v;
        cnt += 1;
    }
    if cnt > 0 { sum / cnt as f32 } else { 0.0 }
}

/// Schärft beide Endpunkte in 1-Pixel-Schritten über einen Sprung-Schätzer auf dem
/// schmalen Kontrast `Mitte − Umgebung`.
fn refine_endpoints_full(
    ctx: &FullContext<'_>,
    line: FullLine,
    bounds: (f32, f32),
    range: (f32, f32),
    is_bright_wide: bool,
) -> (f32, f32) {
    let (full_s_min, full_s_max) = bounds;
    let (s0, s1) = range;
    let s_mid = 0.5 * (s0 + s1);
    let mut active_stars = Vec::with_capacity(8);

    let mut sample_step = |s: f32| -> Option<f32> {
        ctx.active_stars_at(s, &mut active_stars);
        let mut c_sum = 0.0_f32;
        let mut c_cnt = 0_u32;
        for d in -FULL_CENTER_HALF..=FULL_CENTER_HALF {
            if let Some(v) = ctx.residual(line, s, d as f32, &active_stars) {
                c_sum += v;
                c_cnt += 1;
            }
        }
        if c_cnt < 2 {
            return None;
        }
        let (inner, outer, min_r) = if is_bright_wide {
            (FULL_OUTER_INNER, FULL_OUTER_OUTER, 4_u32)
        } else {
            (FULL_RING_INNER, FULL_RING_OUTER, 3_u32)
        };
        let mut r_sum = 0.0_f32;
        let mut r_cnt = 0_u32;
        for d in -outer..=-inner {
            if let Some(v) = ctx.residual(line, s, d as f32, &active_stars) {
                r_sum += v;
                r_cnt += 1;
            }
        }
        for d in inner..=outer {
            if let Some(v) = ctx.residual(line, s, d as f32, &active_stars) {
                r_sum += v;
                r_cnt += 1;
            }
        }
        if r_cnt < min_r {
            return None;
        }
        let diff = c_sum / c_cnt as f32 - r_sum / r_cnt as f32;
        Some(diff.clamp(-3.0 * ctx.sigma, 5.0 * ctx.sigma))
    };

    let mut s0_out = s0;
    let lo0 = (s0 - ENDPOINT_OUTWARD_PX).max(full_s_min);
    let hi0 = (s0 + ENDPOINT_INWARD_PX).min(s_mid - 10.0);
    if hi0 > lo0 + 2.0 {
        let ref_lo = s0 + 12.0;
        let ref_hi = (s0 + 72.0).min(s1 - 12.0);
        if let Some(local_mu) = mean_step_excess(&mut sample_step, ref_lo, ref_hi) {
            let half_mu = 0.5 * local_mu.clamp(MIN_FULL_CENTER_SIGMA * ctx.sigma, 4.0 * ctx.sigma);
            let steps = (hi0 - lo0).floor() as usize;
            let mut prefix = 0.0_f32;
            let mut best_prefix = 0.0_f32;
            let mut best_s = lo0;
            let mut valid = 0_u32;
            for k in 0..=steps {
                let s = (lo0 + k as f32).min(hi0);
                if let Some(v) = sample_step(s) {
                    valid += 1;
                    prefix += v - half_mu;
                    if prefix < best_prefix {
                        best_prefix = prefix;
                        best_s = (s + 1.0).min(hi0);
                    }
                }
            }
            if valid >= 5 {
                s0_out = best_s;
            }
        }
    }

    let mut s1_out = s1;
    let lo1 = (s1 - ENDPOINT_INWARD_PX).max(s_mid + 10.0);
    let hi1 = (s1 + ENDPOINT_OUTWARD_PX).min(full_s_max);
    if hi1 > lo1 + 2.0 {
        let ref_lo = (s1 - 72.0).max(s0 + 12.0);
        let ref_hi = s1 - 12.0;
        if let Some(local_mu) = mean_step_excess(&mut sample_step, ref_lo, ref_hi) {
            let half_mu = 0.5 * local_mu.clamp(MIN_FULL_CENTER_SIGMA * ctx.sigma, 4.0 * ctx.sigma);
            let steps = (hi1 - lo1).floor() as usize;
            let mut prefix = 0.0_f32;
            let mut best_prefix = 0.0_f32;
            let mut best_s = lo1;
            let mut valid = 0_u32;
            for k in 0..=steps {
                let s = (lo1 + k as f32).min(hi1);
                if let Some(v) = sample_step(s) {
                    valid += 1;
                    prefix += v - half_mu;
                    if prefix > best_prefix {
                        best_prefix = prefix;
                        best_s = s;
                    }
                }
            }
            if valid >= 5 {
                s1_out = best_s;
            }
        }
    }

    if s0_out - full_s_min <= BORDER_SNAP_FULL_PX {
        s0_out = full_s_min;
    }
    if full_s_max - s1_out <= BORDER_SNAP_FULL_PX {
        s1_out = full_s_max;
    }
    (s0_out, s1_out)
}

fn mean_step_excess(sample: &mut impl FnMut(f32) -> Option<f32>, lo: f32, hi: f32) -> Option<f32> {
    if hi <= lo {
        return None;
    }
    let steps = (hi - lo).floor() as usize;
    let mut sum = 0.0_f64;
    let mut cnt = 0_u32;
    for k in 0..=steps {
        if let Some(v) = sample(lo + k as f32) {
            sum += f64::from(v);
            cnt += 1;
        }
    }
    (cnt >= 10).then_some((sum / f64::from(cnt)) as f32)
}

fn collect_trimmed_mean(
    slice: &[f32],
    trim_frac: f32,
    min_valid: usize,
    scratch: &mut Vec<f32>,
) -> Option<f32> {
    collect_trimmed_mean_with_count(slice, trim_frac, min_valid, scratch).map(|(m, _)| m)
}

fn collect_trimmed_mean_with_count(
    slice: &[f32],
    trim_frac: f32,
    min_valid: usize,
    scratch: &mut Vec<f32>,
) -> Option<(f32, usize)> {
    scratch.clear();
    scratch.extend(slice.iter().copied().filter(|v| v.is_finite()));
    let n = scratch.len();
    if n < min_valid {
        return None;
    }
    let mean = trimmed_mean_in_place(scratch, trim_frac)?;
    Some((mean, n))
}

fn trimmed_mean_in_place(vals: &mut [f32], trim_frac: f32) -> Option<f32> {
    let n = vals.len();
    if n == 0 {
        return None;
    }
    let k = ((n as f32) * trim_frac).floor() as usize;
    let kept: &[f32] = if k == 0 || 2 * k >= n {
        vals
    } else {
        let hi = n - k;
        vals.select_nth_unstable_by(hi - 1, f32::total_cmp);
        let lower = &mut vals[..hi];
        lower.select_nth_unstable_by(k, f32::total_cmp);
        &lower[k..hi]
    };
    let sum: f64 = kept.iter().map(|&v| f64::from(v)).sum();
    Some((sum / kept.len() as f64) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::background::estimate_background;

    fn noisy_plane(w: u32, h: u32, bg: f32, sigma: f32, seed: u64) -> Plane {
        let mut state = seed;
        let mut next_u = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            ((state >> 11) as f64 + 0.5) / ((1_u64 << 53) as f64)
        };
        let n = (w * h) as usize;
        let mut data = Vec::with_capacity(n);
        while data.len() < n {
            let u1 = next_u().max(1e-12);
            let u2 = next_u();
            let r = (-2.0 * u1.ln()).sqrt();
            let phi = 2.0 * std::f64::consts::PI * u2;
            data.push(bg + (r * phi.cos()) as f32 * sigma);
            if data.len() < n {
                data.push(bg + (r * phi.sin()) as f32 * sigma);
            }
        }
        Plane { width: w, height: h, data }
    }

    fn draw_trail(plane: &mut Plane, start: (f32, f32), end: (f32, f32), half_width: f32, amp: f32) {
        let w = plane.width as usize;
        let h = plane.height as usize;
        let dx = end.0 - start.0;
        let dy = end.1 - start.1;
        let len = dx.hypot(dy);
        let ux = dx / len;
        let uy = dy / len;
        for y in 0..h {
            let py = y as f32 - start.1;
            let row = &mut plane.data[y * w..(y + 1) * w];
            for (x, pixel) in row.iter_mut().enumerate() {
                let px = x as f32 - start.0;
                let along = px * ux + py * uy;
                if (0.0..=len).contains(&along) {
                    let perp = (px * uy - py * ux).abs();
                    if perp <= half_width {
                        *pixel += amp;
                    }
                }
            }
        }
    }

    #[test]
    fn clip_line_to_rect_matches_horizontal_and_diagonal() {
        let (s0, s1) = clip_line_to_rect(50.0, 20.0, 1.0, 0.0, 100.0, 80.0).expect("Treffer");
        assert!((s0 + 50.0).abs() < 1e-5);
        assert!((s1 - 50.0).abs() < 1e-5);
        assert!(clip_line_to_rect(50.0, 90.0, 1.0, 0.0, 100.0, 80.0).is_none());
    }

    #[test]
    fn detects_faint_trail_and_ignores_pure_noise() {
        let plain = noisy_plane(512, 512, 0.1, 0.002, 0x1111_2222_3333_4444);
        let bg = estimate_background(&plain, 64).expect("Hintergrund");
        assert!(detect_trails(&plain, &bg, &[]).is_empty());

        let mut with_trail = noisy_plane(512, 512, 0.1, 0.002, 0x1111_2222_3333_4444);
        draw_trail(&mut with_trail, (0.0, 100.0), (511.0, 410.0), 1.5, 1.5 * 0.002);
        let bg2 = estimate_background(&with_trail, 64).expect("Hintergrund");
        let trails = detect_trails(&with_trail, &bg2, &[]);
        assert_eq!(trails.len(), 1, "gefunden: {trails:?}");
    }

    #[test]
    fn rejects_wide_band_over_25_pixels() {
        let mut wide = noisy_plane(512, 512, 0.1, 0.002, 0x5555_6666_7777_8888);
        // 40 Pixel breites Band -> darf nicht als Satellitenspur zählen.
        draw_trail(&mut wide, (0.0, 256.0), (511.0, 256.0), 20.0, 6.0 * 0.002);
        let bg = estimate_background(&wide, 64).expect("Hintergrund");
        let trails = detect_trails(&wide, &bg, &[]);
        assert!(trails.is_empty(), "zu breites Band fälschlich erkannt: {trails:?}");
    }

    #[test]
    fn trimmed_mean_drops_outliers_and_matches_exact_values() {
        let mut vals = [-100.0_f32, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 999.0];
        // n = 10, 15 % -> k = 1: kleinster (-100) und größter (999) Wert fallen weg.
        let m = trimmed_mean_in_place(&mut vals, 0.15).expect("Mittelwert");
        assert!((m - 4.5).abs() < 1e-6, "m={m}");

        let mut odd = [100.0_f32, 10.0, 20.0, 30.0, -50.0];
        let m_odd = trimmed_mean_in_place(&mut odd, 0.20).expect("Mittelwert");
        assert!((m_odd - 20.0).abs() < 1e-6, "m_odd={m_odd}");

        let mut empty: [f32; 0] = [];
        assert!(trimmed_mean_in_place(&mut empty, 0.15).is_none());
    }

    #[test]
    fn detects_interrupted_blinking_airplane_trail() {
        let mut plane = noisy_plane(1024, 1024, 0.1, 0.002, 0x2222_3333_4444_5555);
        // Blinkendes Flugzeug: 65 px an, 45 px aus über 750 px.
        let mut s = 120.0_f32;
        while s < 860.0 {
            let s_end = (s + 65.0).min(880.0);
            let p0 = (100.0 + s * 0.8, 120.0 + s * 0.6);
            let p1 = (100.0 + s_end * 0.8, 120.0 + s_end * 0.6);
            draw_trail(&mut plane, p0, p1, 2.0, 2.2 * 0.002);
            s += 110.0;
        }
        let bg = estimate_background(&plane, 64).expect("Hintergrund");
        let trails = detect_trails(&plane, &bg, &[]);
        assert_eq!(trails.len(), 1, "blinkende Spur verloren: {trails:?}");
        let len = (trails[0].x1 - trails[0].x0).hypot(trails[0].y1 - trails[0].y0);
        assert!(len >= 550.0, "zu stark gekürzt: len={len}");
    }

    #[test]
    fn shortens_overextended_candidate_and_rejects_short_fragment() {
        let mut plane = noisy_plane(1024, 1024, 0.1, 0.002, 0x7777_8888_9999_aaaa);
        // Echte 380-px-Spur in der linken Hälfte; Kandidatin ist künstlich auf 820 px verlängert.
        draw_trail(&mut plane, (120.0, 500.0), (500.0, 500.0), 2.0, 1.2 * 0.002);
        let bg = estimate_background(&plane, 64).expect("Hintergrund");
        let grid = build_binned_grid(&plane, &bg, &[], 256, 256).expect("Gitter");

        let overextended = VerifiedTrail {
            trail: Trail { x0: 110.0, y0: 502.0, x1: 930.0, y1: 498.0 },
            line: HoughLine::normalized(FRAC_PI_2, 0.0),
            s_start: -100.0,
            s_end: 100.0,
            width_bin: 1.5,
        };
        let confirmed = verify_full_resolution(&plane, &bg, &[], &grid, overextended)
            .expect("echter 380-px-Teil muss erhalten bleiben");
        let (ax, bx) = if confirmed.trail.x0 <= confirmed.trail.x1 {
            (confirmed.trail.x0, confirmed.trail.x1)
        } else {
            (confirmed.trail.x1, confirmed.trail.x0)
        };
        assert!((ax - 120.0).abs() <= 15.0, "x0={ax}");
        assert!((bx - 500.0).abs() <= 15.0, "x1={bx}");
        assert!((confirmed.trail.y0 - 500.0).abs() <= 3.0, "y0={}", confirmed.trail.y0);
        assert!((confirmed.trail.y1 - 500.0).abs() <= 3.0, "y1={}", confirmed.trail.y1);

        // Nur 200 px echt (< 300 px) -> muss abgelehnt werden.
        let mut short_plane = noisy_plane(1024, 1024, 0.1, 0.002, 0x7777_8888_9999_bbbb);
        draw_trail(&mut short_plane, (120.0, 500.0), (320.0, 500.0), 2.0, 1.5 * 0.002);
        let bg2 = estimate_background(&short_plane, 64).expect("Hintergrund");
        let grid2 = build_binned_grid(&short_plane, &bg2, &[], 256, 256).expect("Gitter");
        let too_short = VerifiedTrail {
            trail: Trail { x0: 110.0, y0: 500.0, x1: 750.0, y1: 500.0 },
            line: HoughLine::normalized(FRAC_PI_2, 0.0),
            s_start: -100.0,
            s_end: 80.0,
            width_bin: 1.5,
        };
        assert!(verify_full_resolution(&short_plane, &bg2, &[], &grid2, too_short).is_none());
    }

    #[test]
    fn full_resolution_rejects_broad_nebula_ridge_and_accepts_shifted_narrow_trail() {
        let sigma = 24.0 / 65535.0;
        let bg_level = 1170.0 / 65535.0;
        let mut nebula = noisy_plane(1024, 1024, bg_level, sigma, 0x3333_4444_5555_6666);
        // Breiter Rücken (FWHM 28 px, 0,5 σ) über 450 px.
        let sigma_w = 28.0_f32 / 2.354_82;
        let inv2 = 0.5 / (sigma_w * sigma_w);
        for y in 420..=580 {
            let dy = y as f32 - 500.0;
            let val = 0.5 * sigma * (-dy * dy * inv2).exp();
            let row = &mut nebula.data[y * 1024..(y + 1) * 1024];
            for px in &mut row[250..=700] {
                *px += val;
            }
        }
        let bg_n = estimate_background(&nebula, 64).expect("Hintergrund");
        let grid_n = build_binned_grid(&nebula, &bg_n, &[], 256, 256).expect("Gitter");
        let cand_n = VerifiedTrail {
            trail: Trail { x0: 250.0, y0: 500.0, x1: 700.0, y1: 500.0 },
            line: HoughLine::normalized(FRAC_PI_2, 0.0),
            s_start: -60.0,
            s_end: 60.0,
            width_bin: 4.0,
        };
        assert!(verify_full_resolution(&nebula, &bg_n, &[], &grid_n, cand_n).is_none());

        // Schmale Spur (FWHM 4 px, 0,9 σ), Kandidatin 2,5 px verschoben und leicht verkippt.
        let mut narrow = noisy_plane(1024, 1024, bg_level, sigma, 0x3333_4444_5555_7777);
        let sigma_t = 4.0_f32 / 2.354_82;
        let inv2_t = 0.5 / (sigma_t * sigma_t);
        for y in 485..=515 {
            let dy = y as f32 - 500.0;
            let val = 0.9 * sigma * (-dy * dy * inv2_t).exp();
            let row = &mut narrow.data[y * 1024..(y + 1) * 1024];
            for px in &mut row[300..=660] {
                *px += val;
            }
        }
        let bg_t = estimate_background(&narrow, 64).expect("Hintergrund");
        let grid_t = build_binned_grid(&narrow, &bg_t, &[], 256, 256).expect("Gitter");
        let cand_t = VerifiedTrail {
            trail: Trail { x0: 300.0, y0: 503.0, x1: 660.0, y1: 498.0 },
            line: HoughLine::normalized(FRAC_PI_2, 0.0),
            s_start: -45.0,
            s_end: 45.0,
            width_bin: 1.5,
        };
        let ok = verify_full_resolution(&narrow, &bg_t, &[], &grid_t, cand_t)
            .expect("verschobene echte Spur muss gefunden werden");
        assert!((ok.trail.y0 - 500.0).abs() <= 2.0, "y0={}", ok.trail.y0);
        assert!((ok.trail.y1 - 500.0).abs() <= 2.0, "y1={}", ok.trail.y1);
    }
}
