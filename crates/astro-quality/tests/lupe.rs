//! Synthetische Tests für die Sternlupe in `astro-quality` (`bright_stars`, `match_stars`).

use astro_quality::{Plane, QualityConfig, StarSpot, bright_stars, match_stars};
use std::collections::HashSet;
use std::f64::consts::PI;

const WIDTH: u32 = 1080;
const HEIGHT: u32 = 1920;
const BG_LEVEL: f32 = 0.1;
const NOISE_SIGMA: f32 = 0.002;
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

    fn shuffle<T>(&mut self, slice: &mut [T]) {
        for i in (1..slice.len()).rev() {
            let j = (self.next_u64() as usize) % (i + 1);
            slice.swap(i, j);
        }
    }
}

#[derive(Clone, Copy)]
struct SyntheticStar {
    cx: f64,
    cy: f64,
    amp: f64,
    sx: f64,
    sy: f64,
    angle_rad: f64,
    clamp_max: Option<f32>,
}

fn noisy_background(w: u32, h: u32, bg: f32, sigma: f32, rng: &mut XorShift64) -> Plane {
    let n = (w as usize) * (h as usize);
    let mut data = Vec::with_capacity(n);
    for _ in 0..n {
        data.push(bg + (rng.next_gaussian() as f32) * sigma);
    }
    Plane { width: w, height: h, data }
}

/// Fügt eine über 5 × 5 Unterpixel integrierte 2D-Gaußfunktion hinzu.
fn add_star(plane: &mut Plane, star: SyntheticStar) {
    let w = plane.width as usize;
    let h = plane.height as usize;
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
        let row = &mut plane.data[py * w..(py + 1) * w];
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
            let updated = *pixel + (star.amp * sum / 25.0) as f32;
            *pixel = match star.clamp_max {
                Some(cap) => updated.min(cap),
                None => updated,
            };
        }
    }
}

fn place_non_overlapping(
    count: usize,
    w: u32,
    h: u32,
    margin: f64,
    min_dist: f64,
    existing: &[(f64, f64, f64)],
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
        let far_existing = existing.iter().all(|&(ex, ey, er)| {
            let dx = x - ex;
            let dy = y - ey;
            dx * dx + dy * dy >= er * er
        });
        if !far_existing {
            continue;
        }
        let far_placed = placed.iter().all(|&(px, py)| {
            let dx = x - px;
            let dy = y - py;
            dx * dx + dy * dy >= min_dist2
        });
        if far_placed {
            placed.push((x, y));
        }
    }
    assert_eq!(placed.len(), count, "konnte nicht alle {count} nicht überlappenden Positionen finden");
    placed
}

fn add_trail(plane: &mut Plane, start: (f32, f32), end: (f32, f32), width_px: f32, amp: f32) {
    let w = plane.width as usize;
    let h = plane.height as usize;
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    let len = dx.hypot(dy);
    let ux = dx / len;
    let uy = dy / len;
    let half_w = width_px * 0.5;

    for y in 0..h {
        let py = y as f32 - start.1;
        let row = &mut plane.data[y * w..(y + 1) * w];
        for (x, pixel) in row.iter_mut().enumerate() {
            let px = x as f32 - start.0;
            let along = px * ux + py * uy;
            if (0.0..=len).contains(&along) {
                let perp = (px * uy - py * ux).abs();
                if perp <= half_w {
                    *pixel += amp;
                }
            }
        }
    }
}

fn transform_point(x: f64, y: f64, pivot: (f64, f64), angle_deg: f64, shift: (f64, f64)) -> (f64, f64) {
    let rad = angle_deg.to_radians();
    let cos_a = rad.cos();
    let sin_a = rad.sin();
    let dx = x - pivot.0;
    let dy = y - pivot.1;
    let rx = pivot.0 + cos_a * dx - sin_a * dy + shift.0;
    let ry = pivot.1 + sin_a * dx + cos_a * dy + shift.1;
    (rx, ry)
}

fn find_id_by_spot(labeled: &[(usize, StarSpot)], target: StarSpot) -> usize {
    labeled
        .iter()
        .find(|(_, spot)| *spot == target)
        .map(|(id, _)| *id)
        .expect("zurückgegebener Stern muss aus der Eingabe stammen")
}

#[test]
fn bright_stars_returns_top_20_in_order_and_excludes_saturated_border_trails_and_empty() {
    let mut rng = XorShift64::new(0x1111_2222_3333_4444);
    let mut plane = noisy_background(WIDTH, HEIGHT, BG_LEVEL, NOISE_SIGMA, &mut rng);
    let sigma = 3.0 / FWHM_FACTOR;

    // 4 sehr helle Sterne näher als border = 16 am Rand.
    let border_stars = [(8.0, 400.0), (1072.0, 600.0), (500.0, 8.0), (600.0, 1912.0)];
    // 3 gesättigte Sterne im Bildinneren.
    let saturated_stars = [(200.0, 200.0), (880.0, 300.0), (540.0, 1600.0)];

    let mut exclusion: Vec<(f64, f64, f64)> = Vec::new();
    for &(x, y) in &border_stars {
        exclusion.push((x, y, 40.0));
    }
    for &(x, y) in &saturated_stars {
        exclusion.push((x, y, 40.0));
    }
    // Sperrzone entlang der waagerechten Spur bei y = 960.
    let mut tx = 120.0;
    while tx <= 960.0 {
        exclusion.push((tx, 960.0, 40.0));
        tx += 30.0;
    }

    let positions = place_non_overlapping(60, WIDTH, HEIGHT, 30.0, 32.0, &exclusion, &mut rng);

    for (i, &(cx, cy)) in positions.iter().enumerate() {
        let amp = 0.06 + (i as f64) * 0.012;
        add_star(
            &mut plane,
            SyntheticStar { cx, cy, amp, sx: sigma, sy: sigma, angle_rad: 0.0, clamp_max: None },
        );
    }
    for &(cx, cy) in &border_stars {
        add_star(
            &mut plane,
            SyntheticStar { cx, cy, amp: 0.80, sx: sigma, sy: sigma, angle_rad: 0.0, clamp_max: None },
        );
    }
    for &(cx, cy) in &saturated_stars {
        add_star(
            &mut plane,
            SyntheticStar { cx, cy, amp: 1.4, sx: sigma, sy: sigma, angle_rad: 0.0, clamp_max: Some(1.0) },
        );
    }
    add_trail(&mut plane, (120.0, 960.0), (960.0, 960.0), 3.0, 0.15);

    let cfg = QualityConfig::default();
    let found = bright_stars(&plane, &cfg, 20);
    assert_eq!(found.len(), 20);

    for (rank, spot) in found.iter().enumerate() {
        let (exp_x, exp_y) = positions[59 - rank];
        let err = (f64::from(spot.x) - exp_x).hypot(f64::from(spot.y) - exp_y);
        assert!(
            err <= 0.2,
            "Rang {rank}: erwartet ({exp_x:.2}, {exp_y:.2}), erhalten ({:.2}, {:.2}), Fehler {err:.3}",
            spot.x,
            spot.y
        );
        if rank > 0 {
            assert!(found[rank - 1].flux >= spot.flux, "Reihenfolge nicht absteigend bei Rang {rank}");
        }
    }

    assert!(bright_stars(&plane, &cfg, 0).is_empty());

    // Leere, entartete und rein verrauschte Ebenen ergeben eine leere Liste.
    for empty_plane in [
        Plane { width: 0, height: 0, data: Vec::new() },
        Plane { width: 2, height: 2, data: vec![0.1; 4] },
        Plane { width: 16, height: 16, data: vec![0.1; 10] },
        Plane { width: 32, height: 32, data: vec![f32::NAN; 1024] },
        Plane { width: 32, height: 32, data: vec![0.1; 1024] },
    ] {
        assert!(bright_stars(&empty_plane, &cfg, 20).is_empty());
    }

    let mut noise_rng = XorShift64::new(0x5555_6666_7777_8888);
    let noisy = noisy_background(256, 256, BG_LEVEL, NOISE_SIGMA, &mut noise_rng);
    assert!(bright_stars(&noisy, &cfg, 20).is_empty());
}

#[test]
fn match_stars_handles_shift_and_rotations_0_3_minus_11_deg() {
    let mut rng = XorShift64::new(0x2222_3333_4444_5555);
    let positions = place_non_overlapping(55, 2160, 3840, 220.0, 35.0, &[], &mut rng);

    let a_labeled: Vec<(usize, StarSpot)> = positions
        .iter()
        .enumerate()
        .map(|(id, &(x, y))| (id, StarSpot { x: x as f32, y: y as f32, flux: 10.0 + (id as f32) * 2.5 }))
        .collect();
    let a: Vec<StarSpot> = a_labeled.iter().map(|(_, s)| *s).collect();

    let pivot = (1080.0, 1920.0);
    let shift = (130.0, -85.0);

    for angle_deg in [0.0_f64, 3.0, -11.0] {
        let mut b_labeled: Vec<(usize, StarSpot)> = a_labeled
            .iter()
            .map(|&(id, s)| {
                let (bx, by) = transform_point(f64::from(s.x), f64::from(s.y), pivot, angle_deg, shift);
                (id, StarSpot { x: bx as f32, y: by as f32, flux: s.flux })
            })
            .collect();
        rng.shuffle(&mut b_labeled);
        let b: Vec<StarSpot> = b_labeled.iter().map(|(_, s)| *s).collect();

        let matched = match_stars(&a, &b);
        assert!(
            matched.len() * 10 >= a.len() * 9,
            "Drehung {angle_deg}°: nur {} von {} Sternen gefunden",
            matched.len(),
            a.len()
        );

        let mut seen_a = HashSet::new();
        let mut seen_b = HashSet::new();
        for (i, &(sa, sb)) in matched.iter().enumerate() {
            let id_a = find_id_by_spot(&a_labeled, sa);
            let id_b = find_id_by_spot(&b_labeled, sb);
            assert_eq!(id_a, id_b, "Drehung {angle_deg}°: falsches Paar {id_a} -> {id_b}");
            assert!(seen_a.insert(id_a), "doppelter Stern in a");
            assert!(seen_b.insert(id_b), "doppelter Stern in b");
            if i > 0 {
                assert!(matched[i - 1].0.flux >= sa.flux, "Ausgabe nicht nach Fluss in a sortiert");
            }
        }
    }
}

#[test]
fn match_stars_survives_30_percent_missing_position_and_flux_jitter() {
    let mut rng = XorShift64::new(0x3333_4444_5555_6666);
    let positions = place_non_overlapping(60, 2160, 3840, 220.0, 35.0, &[], &mut rng);

    let mut drop_a: Vec<usize> = (0..60).collect();
    rng.shuffle(&mut drop_a);
    let removed_a: HashSet<usize> = drop_a.into_iter().take(18).collect();

    let mut drop_b: Vec<usize> = (0..60).collect();
    rng.shuffle(&mut drop_b);
    let removed_b: HashSet<usize> = drop_b.into_iter().take(18).collect();

    let common_count = (0..60).filter(|id| !removed_a.contains(id) && !removed_b.contains(id)).count();
    assert!(common_count >= 20, "zu wenige gemeinsame Sterne: {common_count}");

    let pivot = (1080.0, 1920.0);
    let shift = (130.0, -85.0);

    for angle_deg in [4.0_f64, -8.5] {
        let mut a_labeled = Vec::new();
        let mut b_labeled = Vec::new();
        for (id, &(x, y)) in positions.iter().enumerate() {
            let base_flux = 5.0 + rng.next_range(0.0, 145.0);
            if !removed_a.contains(&id) {
                a_labeled.push((id, StarSpot { x: x as f32, y: y as f32, flux: base_flux as f32 }));
            }
            if !removed_b.contains(&id) {
                let (tx, ty) = transform_point(x, y, pivot, angle_deg, shift);
                let bx = tx + rng.next_range(-1.0, 1.0);
                let by = ty + rng.next_range(-1.0, 1.0);
                let flux_b = base_flux * rng.next_range(0.6, 1.4);
                b_labeled.push((id, StarSpot { x: bx as f32, y: by as f32, flux: flux_b as f32 }));
            }
        }
        rng.shuffle(&mut b_labeled);

        let a: Vec<StarSpot> = a_labeled.iter().map(|(_, s)| *s).collect();
        let b: Vec<StarSpot> = b_labeled.iter().map(|(_, s)| *s).collect();

        let matched = match_stars(&a, &b);
        assert!(
            matched.len() * 10 >= common_count * 8,
            "Drehung {angle_deg}°: nur {} von {common_count} gemeinsamen Sternen gefunden",
            matched.len()
        );

        let mut seen_a = HashSet::new();
        let mut seen_b = HashSet::new();
        for (i, &(sa, sb)) in matched.iter().enumerate() {
            let id_a = find_id_by_spot(&a_labeled, sa);
            let id_b = find_id_by_spot(&b_labeled, sb);
            assert_eq!(id_a, id_b, "Drehung {angle_deg}°: falsches Paar {id_a} -> {id_b}");
            assert!(seen_a.insert(id_a), "doppelter Stern in a");
            assert!(seen_b.insert(id_b), "doppelter Stern in b");
            if i > 0 {
                assert!(matched[i - 1].0.flux >= sa.flux, "Ausgabe nicht nach Fluss in a sortiert");
            }
        }
    }
}

#[test]
fn match_stars_rejects_unrelated_fields_and_degenerate_inputs() {
    for seed_idx in 0..20_u64 {
        let mut rng_a = XorShift64::new(0x9000_0001_u64.wrapping_add(seed_idx * 97));
        let mut rng_b = XorShift64::new(0xA000_0007_u64.wrapping_add(seed_idx * 131));
        let (w, h) = if seed_idx.is_multiple_of(2) { (2160_u32, 3840_u32) } else { (WIDTH, HEIGHT) };

        let pos_a = place_non_overlapping(55, w, h, 20.0, 22.0, &[], &mut rng_a);
        let pos_b = place_non_overlapping(55, w, h, 20.0, 22.0, &[], &mut rng_b);
        let a: Vec<StarSpot> = pos_a
            .into_iter()
            .enumerate()
            .map(|(i, (x, y))| StarSpot { x: x as f32, y: y as f32, flux: (i + 1) as f32 })
            .collect();
        let b: Vec<StarSpot> = pos_b
            .into_iter()
            .enumerate()
            .map(|(i, (x, y))| StarSpot { x: x as f32, y: y as f32, flux: (i + 1) as f32 })
            .collect();

        let matched = match_stars(&a, &b);
        assert!(
            matched.is_empty(),
            "Startwert {seed_idx} ({w}x{h}): {} Fehlzuordnungen in unabhängigen Feldern",
            matched.len()
        );
    }

    // Leere Listen und weniger als 5 Sterne.
    let four_a = [
        StarSpot { x: 100.0, y: 100.0, flux: 10.0 },
        StarSpot { x: 400.0, y: 150.0, flux: 9.0 },
        StarSpot { x: 250.0, y: 500.0, flux: 8.0 },
        StarSpot { x: 700.0, y: 650.0, flux: 7.0 },
    ];
    let four_b: Vec<StarSpot> =
        four_a.iter().map(|s| StarSpot { x: s.x + 50.0, y: s.y - 30.0, flux: s.flux }).collect();
    assert!(match_stars(&[], &[]).is_empty());
    assert!(match_stars(&four_a, &[]).is_empty());
    assert!(match_stars(&[], &four_b).is_empty());
    assert!(match_stars(&four_a, &four_b).is_empty());

    // Alle Sterne an derselben Stelle.
    let same_a = [StarSpot { x: 500.0, y: 500.0, flux: 10.0 }; 20];
    let same_b = [StarSpot { x: 630.0, y: 415.0, flux: 10.0 }; 20];
    assert!(match_stars(&same_a, &same_b).is_empty());

    // NaN- und Inf-Koordinaten.
    let nan_stars = [
        StarSpot { x: f32::NAN, y: 100.0, flux: 10.0 },
        StarSpot { x: 200.0, y: f32::NAN, flux: 9.0 },
        StarSpot { x: f32::INFINITY, y: 300.0, flux: 8.0 },
        StarSpot { x: 400.0, y: f32::NEG_INFINITY, flux: 7.0 },
        StarSpot { x: f32::NAN, y: f32::NAN, flux: 6.0 },
        StarSpot { x: 500.0, y: 500.0, flux: 5.0 },
    ];
    assert!(match_stars(&nan_stars, &nan_stars).is_empty());
}

#[test]
fn match_stars_rejects_25_degree_rotation() {
    let mut rng = XorShift64::new(0x4444_5555_6666_7777);
    let positions = place_non_overlapping(55, 2160, 3840, 220.0, 35.0, &[], &mut rng);
    let a: Vec<StarSpot> = positions
        .iter()
        .enumerate()
        .map(|(i, &(x, y))| StarSpot { x: x as f32, y: y as f32, flux: 10.0 + i as f32 })
        .collect();

    let pivot = (1080.0, 1920.0);
    let shift = (130.0, -85.0);
    for angle_deg in [25.0_f64, -25.0] {
        let b: Vec<StarSpot> = a
            .iter()
            .map(|s| {
                let (bx, by) = transform_point(f64::from(s.x), f64::from(s.y), pivot, angle_deg, shift);
                StarSpot { x: bx as f32, y: by as f32, flux: s.flux }
            })
            .collect();
        let matched = match_stars(&a, &b);
        assert!(matched.is_empty(), "Drehung {angle_deg}° hätte leer sein müssen, gab {} Paare", matched.len());
    }
}
