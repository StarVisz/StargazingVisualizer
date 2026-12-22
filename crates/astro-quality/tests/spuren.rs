//! Synthetische Tests für die Spurenerkennung in voller Auflösung (`astro-quality`):
//! schmale Spuren bei 0,8–1,0 σ, Nebelkanten, Helligkeitsstufen, Rosettennebel-Ring,
//! breite helle Flugzeugspuren und enge parallele Spuren.

use astro_quality::{Plane, QualityConfig, Trail, measure};
use std::f64::consts::PI;
use std::time::Instant;

const WIDTH: u32 = 2160;
const HEIGHT: u32 = 3840;
const FULL_SCALE: f32 = 65_535.0;
const SKY_LEVEL: f32 = 1170.0 / FULL_SCALE;
const NOISE_SIGMA: f32 = 24.0 / FULL_SCALE;
const STAR_COUNT: usize = 400;
const FWHM_FACTOR: f64 = 2.354_820_045_030_949_3;

struct XorShift64 {
    state: u64,
    spare: Option<f64>,
}

impl XorShift64 {
    fn new(seed: u64) -> Self {
        Self { state: seed.max(1), spare: None }
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.state = x;
        x
    }

    fn next_unit(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64 + 0.5) / ((1_u64 << 53) as f64)
    }

    fn next_range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.next_unit()
    }

    fn next_gaussian(&mut self) -> f64 {
        if let Some(v) = self.spare.take() {
            return v;
        }
        let u1 = self.next_unit().max(1e-12);
        let u2 = self.next_unit();
        let r = (-2.0 * u1.ln()).sqrt();
        let phi = 2.0 * PI * u2;
        self.spare = Some(r * phi.sin());
        r * phi.cos()
    }
}

fn make_starry_frame(seed: u64) -> Plane {
    let mut rng = XorShift64::new(seed);
    let n = (WIDTH as usize) * (HEIGHT as usize);
    let mut data = Vec::with_capacity(n);
    for _ in 0..n {
        data.push(SKY_LEVEL + (rng.next_gaussian() as f32) * NOISE_SIGMA);
    }
    let mut plane = Plane { width: WIDTH, height: HEIGHT, data };

    let positions = place_non_overlapping(STAR_COUNT, WIDTH, HEIGHT, 24.0, 22.0, &mut rng);
    let log_lo = 15.0_f64.ln();
    let log_hi = 1500.0_f64.ln();
    for (cx, cy) in positions {
        let fwhm = rng.next_range(2.5, 3.2);
        let sigma = fwhm / FWHM_FACTOR;
        let amp = rng.next_range(log_lo, log_hi).exp() * f64::from(NOISE_SIGMA);
        add_star(&mut plane, cx, cy, amp, sigma);
    }
    plane
}

fn place_non_overlapping(
    count: usize,
    w: u32,
    h: u32,
    margin: f64,
    min_dist: f64,
    rng: &mut XorShift64,
) -> Vec<(f64, f64)> {
    let mut placed: Vec<(f64, f64)> = Vec::with_capacity(count);
    let min_dist2 = min_dist * min_dist;
    let max_x = f64::from(w - 1) - margin;
    let max_y = f64::from(h - 1) - margin;

    let mut attempts = 0usize;
    while placed.len() < count && attempts < count * 500 {
        attempts += 1;
        let x = rng.next_range(margin, max_x);
        let y = rng.next_range(margin, max_y);
        let far_enough = placed.iter().all(|&(px, py)| {
            let dx = x - px;
            let dy = y - py;
            dx * dx + dy * dy >= min_dist2
        });
        if far_enough {
            placed.push((x, y));
        }
    }
    assert_eq!(placed.len(), count, "konnte nicht alle {count} Sterne platzieren");
    placed
}

fn add_star(plane: &mut Plane, cx: f64, cy: f64, amp: f64, sigma: f64) {
    let w = plane.width as usize;
    let h = plane.height as usize;
    let r = (4.5 * sigma).ceil() as isize;
    let ix0 = (cx.floor() as isize - r).max(0) as usize;
    let ix1 = (cx.ceil() as isize + r).min(w as isize - 1) as usize;
    let iy0 = (cy.floor() as isize - r).max(0) as usize;
    let iy1 = (cy.ceil() as isize + r).min(h as isize - 1) as usize;
    let inv2s2 = 0.5 / (sigma * sigma);

    for py in iy0..=iy1 {
        let row = &mut plane.data[py * w..(py + 1) * w];
        for (px, pixel) in row.iter_mut().enumerate().take(ix1 + 1).skip(ix0) {
            let mut sum = 0.0_f64;
            for sy_i in 0..5 {
                let dy = (py as f64 - 0.4 + 0.2 * sy_i as f64) - cy;
                let dy2 = dy * dy;
                for sx_i in 0..5 {
                    let dx = (px as f64 - 0.4 + 0.2 * sx_i as f64) - cx;
                    sum += (-(dx * dx + dy2) * inv2s2).exp();
                }
            }
            *pixel = (*pixel + (amp * sum / 25.0) as f32).min(1.0);
        }
    }
}

fn add_gaussian_trail(plane: &mut Plane, start: (f32, f32), end: (f32, f32), fwhm_px: f32, amp: f32) {
    let w = plane.width as usize;
    let h = plane.height as usize;
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    let len = dx.hypot(dy);
    let ux = dx / len;
    let uy = dy / len;
    let sigma = fwhm_px / (FWHM_FACTOR as f32);
    let inv2s2 = 0.5 / (sigma * sigma);
    let max_perp = (4.0 * sigma).ceil();

    let x_lo = (start.0.min(end.0) - max_perp).floor().max(0.0) as usize;
    let x_hi = ((start.0.max(end.0) + max_perp).ceil().max(0.0) as usize).min(w - 1);
    let y_lo = (start.1.min(end.1) - max_perp).floor().max(0.0) as usize;
    let y_hi = ((start.1.max(end.1) + max_perp).ceil().max(0.0) as usize).min(h - 1);

    for y in y_lo..=y_hi {
        let py = y as f32 - start.1;
        let row = &mut plane.data[y * w..(y + 1) * w];
        for (x, pixel) in row.iter_mut().enumerate().take(x_hi + 1).skip(x_lo) {
            let px = x as f32 - start.0;
            let along = px * ux + py * uy;
            if (0.0..=len).contains(&along) {
                let perp = (px * uy - py * ux).abs();
                if perp <= max_perp {
                    *pixel += amp * (-perp * perp * inv2s2).exp();
                }
            }
        }
    }
}

fn add_curved_nebula_ridge(
    plane: &mut Plane,
    mid: (f32, f32),
    center_angle_rad: f32,
    radius: f32,
    arc_len: f32,
    fwhm_px: f32,
    amp: f32,
) {
    let w = plane.width as usize;
    let h = plane.height as usize;
    let cx = mid.0 - radius * center_angle_rad.cos();
    let cy = mid.1 - radius * center_angle_rad.sin();
    let half_arc = 0.5 * arc_len;
    let sigma = fwhm_px / (FWHM_FACTOR as f32);
    let inv2s2 = 0.5 / (sigma * sigma);
    let pad = (4.0 * sigma).ceil();
    let half_span = half_arc + pad + 40.0;

    let x_lo = (mid.0 - half_span).floor().max(0.0) as usize;
    let x_hi = ((mid.0 + half_span).ceil().max(0.0) as usize).min(w - 1);
    let y_lo = (mid.1 - half_span).floor().max(0.0) as usize;
    let y_hi = ((mid.1 + half_span).ceil().max(0.0) as usize).min(h - 1);

    for y in y_lo..=y_hi {
        let dy = y as f32 - cy;
        let row = &mut plane.data[y * w..(y + 1) * w];
        for (x, pixel) in row.iter_mut().enumerate().take(x_hi + 1).skip(x_lo) {
            let dx = x as f32 - cx;
            let r = dx.hypot(dy);
            let d_rad = r - radius;
            if d_rad.abs() > pad {
                continue;
            }
            let mut dphi = dy.atan2(dx) - center_angle_rad;
            while dphi > std::f32::consts::PI {
                dphi -= 2.0 * std::f32::consts::PI;
            }
            while dphi < -std::f32::consts::PI {
                dphi += 2.0 * std::f32::consts::PI;
            }
            let s_arc = dphi * radius;
            let d_end = (s_arc.abs() - half_arc).max(0.0);
            if d_end > pad {
                continue;
            }
            let dist2 = d_rad * d_rad + d_end * d_end;
            *pixel += amp * (-dist2 * inv2s2).exp();
        }
    }
}

fn add_flat_nebula_plateau(plane: &mut Plane, center: (f32, f32), radius: f32, edge_width: f32, amp: f32) {
    let w = plane.width as usize;
    let h = plane.height as usize;
    let outer = radius + 0.5 * edge_width;
    let inner = radius - 0.5 * edge_width;
    let x_lo = (center.0 - outer).floor().max(0.0) as usize;
    let x_hi = ((center.0 + outer).ceil().max(0.0) as usize).min(w - 1);
    let y_lo = (center.1 - outer).floor().max(0.0) as usize;
    let y_hi = ((center.1 + outer).ceil().max(0.0) as usize).min(h - 1);

    for y in y_lo..=y_hi {
        let dy = y as f32 - center.1;
        let row = &mut plane.data[y * w..(y + 1) * w];
        for (x, pixel) in row.iter_mut().enumerate().take(x_hi + 1).skip(x_lo) {
            let r = (x as f32 - center.0).hypot(dy);
            if r <= inner {
                *pixel += amp;
            } else if r < outer {
                *pixel += amp * (1.0 - smoothstep(inner, outer, r));
            }
        }
    }
}

fn add_step(plane: &mut Plane, anchor: (f32, f32), normal_deg: f32, transition_px: f32, step_amp: f32) {
    let w = plane.width as usize;
    let h = plane.height as usize;
    let rad = normal_deg.to_radians();
    let nx = rad.cos();
    let ny = rad.sin();
    let half_t = 0.5 * transition_px;

    for y in 0..h {
        let dy = y as f32 - anchor.1;
        let row = &mut plane.data[y * w..(y + 1) * w];
        for (x, pixel) in row.iter_mut().enumerate() {
            let signed = (x as f32 - anchor.0) * nx + dy * ny;
            *pixel += step_amp * smoothstep(-half_t, half_t, signed);
        }
    }
}

/// Ringförmiger Nebel nach Art des Rosettennebels: dunkleres Zentrum, heller Ring bis
/// `peak_adu`, weicher Übergang über 25 Pixel innen wie außen.
fn add_rosette_nebula(plane: &mut Plane, center: (f32, f32), peak_adu: f32) {
    let w = plane.width as usize;
    let h = plane.height as usize;
    let r_in = 260.0_f32;
    let r_out = 680.0_f32;
    let half_edge = 12.5_f32;
    let cavity = 4.0 / FULL_SCALE;
    let peak = peak_adu / FULL_SCALE;

    let max_r = r_out + half_edge + 1.0;
    let x_lo = (center.0 - max_r).floor().max(0.0) as usize;
    let x_hi = ((center.0 + max_r).ceil().max(0.0) as usize).min(w - 1);
    let y_lo = (center.1 - max_r).floor().max(0.0) as usize;
    let y_hi = ((center.1 + max_r).ceil().max(0.0) as usize).min(h - 1);

    for y in y_lo..=y_hi {
        let dy = y as f32 - center.1;
        let row = &mut plane.data[y * w..(y + 1) * w];
        for (x, pixel) in row.iter_mut().enumerate().take(x_hi + 1).skip(x_lo) {
            let dx = x as f32 - center.0;
            let r = dx.hypot(dy);
            if r >= r_out + half_edge {
                continue;
            }
            let inner_rise = smoothstep(r_in - half_edge, r_in + half_edge, r);
            let outer_fall = 1.0 - smoothstep(r_out - half_edge, r_out + half_edge, r);
            let phi = dy.atan2(dx);
            let modulation = 0.85 + 0.15 * (3.0 * phi).cos();
            let base = cavity + (peak - cavity) * inner_rise;
            *pixel += outer_fall * base * modulation;
        }
    }
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn full_frame_segment(angle_deg: f32) -> ((f32, f32), (f32, f32)) {
    let cx = 0.5 * (WIDTH - 1) as f32;
    let cy = 0.5 * (HEIGHT - 1) as f32;
    let rad = angle_deg.to_radians();
    let ux = rad.cos();
    let uy = rad.sin();
    let max_x = (WIDTH - 1) as f32;
    let max_y = (HEIGHT - 1) as f32;

    let mut s_min = f32::NEG_INFINITY;
    let mut s_max = f32::INFINITY;
    if ux.abs() > 1e-7 {
        let t0 = -cx / ux;
        let t1 = (max_x - cx) / ux;
        let (lo, hi) = if t0 < t1 { (t0, t1) } else { (t1, t0) };
        s_min = s_min.max(lo);
        s_max = s_max.min(hi);
    }
    if uy.abs() > 1e-7 {
        let t0 = -cy / uy;
        let t1 = (max_y - cy) / uy;
        let (lo, hi) = if t0 < t1 { (t0, t1) } else { (t1, t0) };
        s_min = s_min.max(lo);
        s_max = s_max.min(hi);
    }
    ((cx + s_min * ux, cy + s_min * uy), (cx + s_max * ux, cy + s_max * uy))
}

fn centered_segment(angle_deg: f32, length_px: f32) -> ((f32, f32), (f32, f32)) {
    let cx = 0.5 * (WIDTH - 1) as f32;
    let cy = 0.5 * (HEIGHT - 1) as f32;
    let rad = angle_deg.to_radians();
    let half = 0.5 * length_px;
    let dx = half * rad.cos();
    let dy = half * rad.sin();
    ((cx - dx, cy - dy), (cx + dx, cy + dy))
}

fn endpoint_error(trail: Trail, a: (f32, f32), b: (f32, f32)) -> f32 {
    let d_direct = (trail.x0 - a.0).hypot(trail.y0 - a.1).max((trail.x1 - b.0).hypot(trail.y1 - b.1));
    let d_flipped = (trail.x0 - b.0).hypot(trail.y0 - b.1).max((trail.x1 - a.0).hypot(trail.y1 - a.1));
    d_direct.min(d_flipped)
}

#[test]
fn narrow_trails_short_and_full_frame_across_angles_and_brightnesses() {
    let cfg = QualityConfig::default();
    let mut seed = 0x1010_2020_3030_4040_u64;

    for amp_sigma in [1.0_f32, 0.8_f32] {
        for angle_deg in [5.0_f32, 40.0_f32, 88.0_f32] {
            for full_frame in [false, true] {
                seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
                let mut plane = make_starry_frame(seed);
                let (start, end) =
                    if full_frame { full_frame_segment(angle_deg) } else { centered_segment(angle_deg, 360.0) };
                add_gaussian_trail(&mut plane, start, end, 4.0, amp_sigma * NOISE_SIGMA);

                let q = measure(&plane, &cfg);
                assert_eq!(
                    q.trails.len(),
                    1,
                    "amp={amp_sigma}σ, winkel={angle_deg}°, voll={full_frame}: Spuren={:?}",
                    q.trails
                );
                let err = endpoint_error(q.trails[0], start, end);
                assert!(
                    err <= 15.0,
                    "amp={amp_sigma}σ, winkel={angle_deg}°, voll={full_frame}: Endpunktfehler={err:.1} px, Spur={:?}, soll={start:?}..{end:?}",
                    q.trails[0]
                );
            }
        }
    }
}

#[test]
fn curved_nebula_ridge_rejected_alone_and_with_flat_nebula() {
    let cfg = QualityConfig::default();
    let mid = (1080.0_f32, 1920.0_f32);

    for seed_idx in 0_u64..5 {
        for with_flat in [false, true] {
            let seed = 0x2020_0001_u64.wrapping_add(seed_idx * 0x1000_0037 + u64::from(with_flat) * 0x5555);
            let mut plane = make_starry_frame(seed);
            if with_flat {
                add_flat_nebula_plateau(&mut plane, mid, 700.0, 80.0, 25.0 / FULL_SCALE);
            }
            let angle = 0.35 + 0.12 * seed_idx as f32;
            add_curved_nebula_ridge(&mut plane, mid, angle, 1500.0, 450.0, 28.0, 0.5 * NOISE_SIGMA);

            let q = measure(&plane, &cfg);
            assert!(
                q.trails.is_empty(),
                "seed={seed_idx}, flacher_nebel={with_flat}: Nebelkante fälschlich gemeldet: {:?}",
                q.trails
            );
        }
    }
}

#[test]
fn brightness_step_produces_no_trail() {
    let cfg = QualityConfig::default();
    let step_amp = 12.0 / FULL_SCALE;

    for (idx, normal_deg) in [28.0_f32, 0.0_f32].into_iter().enumerate() {
        let mut plane = make_starry_frame(0x3030_0001_u64 + idx as u64 * 0x7777);
        add_step(&mut plane, (1080.0, 1920.0), normal_deg, 20.0, step_amp);

        let q = measure(&plane, &cfg);
        assert!(q.trails.is_empty(), "Stufe (Winkel={normal_deg}°) fälschlich erkannt: {:?}", q.trails);
    }
}

#[test]
fn rosette_ring_nebula_ten_seeds_produce_no_false_trails() {
    let cfg = QualityConfig::default();
    let center = (1080.0_f32, 1920.0_f32);

    for seed_idx in 0_u64..10 {
        let seed = 0x4040_0001_u64.wrapping_add(seed_idx * 0x9e37_79b9);
        let mut plane = make_starry_frame(seed);
        add_rosette_nebula(&mut plane, center, 15.0);

        let q = measure(&plane, &cfg);
        assert!(
            q.trails.is_empty(),
            "Rosettennebel seed={seed_idx}: Fehlalarm {:?}",
            q.trails
        );
    }
}

#[test]
fn real_trail_crossing_rosette_nebula_is_detected_uniquely() {
    let cfg = QualityConfig::default();
    let mut plane = make_starry_frame(0x5050_1234_5678_9abc);
    add_rosette_nebula(&mut plane, (1080.0, 1920.0), 15.0);

    let start = (260.0_f32, 1140.0_f32);
    let end = (1900.0_f32, 2700.0_f32);
    add_gaussian_trail(&mut plane, start, end, 4.0, 1.0 * NOISE_SIGMA);

    let q = measure(&plane, &cfg);
    assert_eq!(q.trails.len(), 1, "genau eine Spur erwartet, erhalten: {:?}", q.trails);
    let err = endpoint_error(q.trails[0], start, end);
    assert!(err <= 15.0, "Endpunktfehler={err:.1} px, Spur={:?}", q.trails[0]);
}

#[test]
fn wide_bright_trail_16px_5sigma_is_detected() {
    let cfg = QualityConfig::default();
    let mut plane = make_starry_frame(0x6060_1234_5678_9abc);
    let start = (240.0_f32, 960.0_f32);
    let end = (1920.0_f32, 2880.0_f32);
    add_gaussian_trail(&mut plane, start, end, 16.0, 5.0 * NOISE_SIGMA);

    let q = measure(&plane, &cfg);
    assert_eq!(q.trails.len(), 1, "breite helle Spur erwartet, erhalten: {:?}", q.trails);
    let trail = q.trails[0];
    // Ein so breites, helles Band gilt stellenweise selbst als Stern. Längs fehlt deshalb etwas, quer muss es stimmen.
    let err = endpoint_error(trail, start, end);
    assert!(err <= 60.0, "Endpunktfehler={err:.1} px, Spur={trail:?}");
    let (dx, dy) = (end.0 - start.0, end.1 - start.1);
    for (x, y) in [(trail.x0, trail.y0), (trail.x1, trail.y1)] {
        let off = ((x - start.0) * dy - (y - start.1) * dx).abs() / dx.hypot(dy);
        assert!(off <= 8.0, "{off:.1} px neben der Mitte, mehr als die halbe Breite: {trail:?}");
    }
}

#[test]
fn two_close_parallel_trails_30px_apart_both_detected() {
    let cfg = QualityConfig::default();
    let mut plane = make_starry_frame(0x7070_1234_5678_9abc);

    let angle = 35.0_f32.to_radians();
    let ux = angle.cos();
    let uy = angle.sin();
    let nx = -uy;
    let ny = ux;
    let half_len = 700.0_f32;
    let cx = 1080.0_f32;
    let cy = 1920.0_f32;

    let a0 = (cx - 15.0 * nx - half_len * ux, cy - 15.0 * ny - half_len * uy);
    let a1 = (cx - 15.0 * nx + half_len * ux, cy - 15.0 * ny + half_len * uy);
    let b0 = (cx + 15.0 * nx - half_len * ux, cy + 15.0 * ny - half_len * uy);
    let b1 = (cx + 15.0 * nx + half_len * ux, cy + 15.0 * ny + half_len * uy);

    add_gaussian_trail(&mut plane, a0, a1, 4.0, 1.2 * NOISE_SIGMA);
    add_gaussian_trail(&mut plane, b0, b1, 4.0, 1.2 * NOISE_SIGMA);

    let q = measure(&plane, &cfg);
    assert_eq!(q.trails.len(), 2, "beide parallelen Spuren erwartet: {:?}", q.trails);

    let err_ab = endpoint_error(q.trails[0], a0, a1).max(endpoint_error(q.trails[1], b0, b1));
    let err_ba = endpoint_error(q.trails[0], b0, b1).max(endpoint_error(q.trails[1], a0, a1));
    let best_err = err_ab.min(err_ba);
    assert!(best_err <= 15.0, "Endpunktfehler={best_err:.1} px, Spuren={:?}", q.trails);
}

#[test]
#[ignore]
fn benchmark_measure_with_and_without_nebula() {
    let cfg = QualityConfig::default();

    let mut plain = make_starry_frame(0x8080_1111_2222_3333);
    add_gaussian_trail(&mut plain, (260.0, 1140.0), (1900.0, 2700.0), 4.0, 1.0 * NOISE_SIGMA);
    let t0 = Instant::now();
    let q_plain = measure(&plain, &cfg);
    let plain_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let mut nebula_only = make_starry_frame(0x8080_1111_2222_4444);
    add_rosette_nebula(&mut nebula_only, (1080.0, 1920.0), 15.0);
    let t1 = Instant::now();
    let q_nebula_only = measure(&nebula_only, &cfg);
    let nebula_only_ms = t1.elapsed().as_secs_f64() * 1000.0;

    let mut nebula_and_trail = make_starry_frame(0x8080_1111_2222_5555);
    add_rosette_nebula(&mut nebula_and_trail, (1080.0, 1920.0), 15.0);
    add_gaussian_trail(&mut nebula_and_trail, (260.0, 1140.0), (1900.0, 2700.0), 4.0, 1.0 * NOISE_SIGMA);
    let t2 = Instant::now();
    let q_nebula_trail = measure(&nebula_and_trail, &cfg);
    let nebula_trail_ms = t2.elapsed().as_secs_f64() * 1000.0;

    println!(
        "2160x3840 (400 Sterne): ohne Nebel + Spur = {plain_ms:.1} ms (Spuren={}), \
         nur Rosettennebel = {nebula_only_ms:.1} ms (Spuren={}), \
         Rosettennebel + Spur = {nebula_trail_ms:.1} ms (Spuren={})",
        q_plain.trails.len(),
        q_nebula_only.trails.len(),
        q_nebula_trail.trails.len(),
    );
    assert_eq!(q_plain.trails.len(), 1);
    assert!(q_nebula_only.trails.is_empty());
    assert_eq!(q_nebula_trail.trails.len(), 1);
}
