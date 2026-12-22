//! Synthetische Tests für `astro-quality`: Hintergrund, Rauschen, Sterne, Schärfe, Rundheit,
//! Gradienten, Satellitenspuren, Randfälle und FITS-Lesepfad.

use astro_fits::FitsImage;
use astro_quality::{Plane, QualityConfig, Trail, luminance_plane, measure, measure_file};
use std::f64::consts::PI;
use std::fs::File;
use std::io::Write;
use std::time::Instant;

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

    /// Standardnormalverteilter Wert via Box-Muller.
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

fn gradient_background(w: u32, h: u32, left: f32, right: f32, sigma: f32, rng: &mut XorShift64) -> Plane {
    let wu = w as usize;
    let hu = h as usize;
    let mut data = Vec::with_capacity(wu * hu);
    let denom = (w - 1) as f32;
    for _ in 0..hu {
        for x in 0..wu {
            let sky = left + (right - left) * (x as f32 / denom);
            data.push(sky + (rng.next_gaussian() as f32) * sigma);
        }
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

fn endpoint_error(trail: Trail, a: (f32, f32), b: (f32, f32)) -> f32 {
    let d_direct = (trail.x0 - a.0).hypot(trail.y0 - a.1).max((trail.x1 - b.0).hypot(trail.y1 - b.1));
    let d_flipped = (trail.x0 - b.0).hypot(trail.y0 - b.1).max((trail.x1 - a.0).hypot(trail.y1 - a.1));
    d_direct.min(d_flipped)
}

fn write_fits_u16(path: &std::path::Path, cards: &[&str], pixels: &[u16]) {
    let mut header = Vec::new();
    for card in cards {
        let mut buf = [b' '; 80];
        let bytes = card.as_bytes();
        let len = bytes.len().min(80);
        buf[..len].copy_from_slice(&bytes[..len]);
        header.extend_from_slice(&buf);
    }
    let mut end = [b' '; 80];
    end[..3].copy_from_slice(b"END");
    header.extend_from_slice(&end);
    let h_rem = header.len() % 2880;
    if h_rem != 0 {
        header.resize(header.len() + (2880 - h_rem), b' ');
    }

    let mut data = Vec::with_capacity(pixels.len() * 2 + 2880);
    for &u in pixels {
        let encoded = (u ^ 0x8000).to_be_bytes();
        data.extend_from_slice(&encoded);
    }
    let d_rem = data.len() % 2880;
    if d_rem != 0 {
        data.resize(data.len() + (2880 - d_rem), 0);
    }

    let mut file = File::create(path).expect("FITS-Testdatei anlegen");
    file.write_all(&header).expect("FITS-Kopf schreiben");
    file.write_all(&data).expect("FITS-Daten schreiben");
}

#[test]
fn pure_background_and_noise() {
    let mut rng = XorShift64::new(0x1001_0001_0001_0001);
    let plane = noisy_background(WIDTH, HEIGHT, BG_LEVEL, NOISE_SIGMA, &mut rng);
    let q = measure(&plane, &QualityConfig::default());

    assert!((q.background - BG_LEVEL).abs() <= 0.0005, "bg={}", q.background);
    assert!((q.noise - NOISE_SIGMA).abs() <= NOISE_SIGMA * 0.10, "noise={}", q.noise);
    assert_eq!(q.stars, 0);
    assert_eq!(q.saturated, 0);
    assert!(q.fwhm.is_none());
    assert!(q.hfd.is_none());
    assert!(q.eccentricity.is_none());
    assert!(q.trails.is_empty(), "unerwartete Spuren: {:?}", q.trails);
}

#[test]
fn round_stars_fwhm_3_0() {
    let mut rng = XorShift64::new(0x2002_0002_0002_0002);
    let mut plane = noisy_background(WIDTH, HEIGHT, BG_LEVEL, NOISE_SIGMA, &mut rng);
    let positions = place_non_overlapping(300, WIDTH, HEIGHT, 20.0, 22.0, &[], &mut rng);
    let sigma = 3.0 / FWHM_FACTOR;
    for (cx, cy) in positions {
        let amp = rng.next_range(20.0, 300.0) * f64::from(NOISE_SIGMA);
        add_star(
            &mut plane,
            SyntheticStar { cx, cy, amp, sx: sigma, sy: sigma, angle_rad: 0.0, clamp_max: None },
        );
    }

    let q = measure(&plane, &QualityConfig::default());
    assert!((285..=315).contains(&q.stars), "stars={}", q.stars);
    assert_eq!(q.saturated, 0);
    let fwhm = q.fwhm.expect("FWHM erwartet");
    let hfd = q.hfd.expect("HFD erwartet");
    let ecc = q.eccentricity.expect("Exzentrizität erwartet");
    assert!((fwhm - 3.0).abs() <= 0.3, "fwhm={fwhm}");
    assert!((hfd - 3.0).abs() <= 0.3, "hfd={hfd}");
    assert!(ecc < 0.25, "ecc={ecc}");
    assert!(q.trails.is_empty(), "Spuren={:?}", q.trails);
}

#[test]
fn round_stars_fwhm_2_2_and_4_5() {
    for (seed, target_fwhm, min_dist) in
        [(0x3003_0003_0003_0003_u64, 2.2_f64, 20.0_f64), (0x4004_0004_0004_0004_u64, 4.5_f64, 28.0_f64)]
    {
        let mut rng = XorShift64::new(seed);
        let mut plane = noisy_background(WIDTH, HEIGHT, BG_LEVEL, NOISE_SIGMA, &mut rng);
        let positions = place_non_overlapping(300, WIDTH, HEIGHT, 20.0, min_dist, &[], &mut rng);
        let sigma = target_fwhm / FWHM_FACTOR;
        for (cx, cy) in positions {
            let amp = rng.next_range(20.0, 300.0) * f64::from(NOISE_SIGMA);
            add_star(
                &mut plane,
                SyntheticStar { cx, cy, amp, sx: sigma, sy: sigma, angle_rad: 0.0, clamp_max: None },
            );
        }

        let q = measure(&plane, &QualityConfig::default());
        assert!((285..=315).contains(&q.stars), "FWHM={target_fwhm}, stars={}", q.stars);
        let tol = (target_fwhm * 0.10) as f32;
        let fwhm = q.fwhm.expect("FWHM erwartet");
        let hfd = q.hfd.expect("HFD erwartet");
        let ecc = q.eccentricity.expect("Exzentrizität erwartet");
        assert!((fwhm - target_fwhm as f32).abs() <= tol, "target={target_fwhm}, fwhm={fwhm}");
        assert!((hfd - target_fwhm as f32).abs() <= tol, "target={target_fwhm}, hfd={hfd}");
        assert!(ecc < 0.25, "target={target_fwhm}, ecc={ecc}");
    }
}

#[test]
fn elliptical_stars_30_degrees() {
    let mut rng = XorShift64::new(0x5005_0005_0005_0005);
    let mut plane = noisy_background(WIDTH, HEIGHT, BG_LEVEL, NOISE_SIGMA, &mut rng);
    let positions = place_non_overlapping(300, WIDTH, HEIGHT, 24.0, 28.0, &[], &mut rng);
    let sy = 1.1_f64;
    let sx = 2.0 * sy;
    let angle = 30.0_f64.to_radians();

    for (cx, cy) in positions {
        let amp = rng.next_range(20.0, 300.0) * f64::from(NOISE_SIGMA);
        add_star(&mut plane, SyntheticStar { cx, cy, amp, sx, sy, angle_rad: angle, clamp_max: None });
    }

    let q = measure(&plane, &QualityConfig::default());
    assert!((285..=315).contains(&q.stars), "stars={}", q.stars);
    let ecc = q.eccentricity.expect("Exzentrizität erwartet");
    assert!((ecc - 0.866).abs() <= 0.08, "ecc={ecc}");
}

#[test]
fn saturated_stars_counted_and_excluded_from_fwhm() {
    let mut rng = XorShift64::new(0x6006_0006_0006_0006);
    let mut plane = noisy_background(WIDTH, HEIGHT, BG_LEVEL, NOISE_SIGMA, &mut rng);
    let positions = place_non_overlapping(300, WIDTH, HEIGHT, 20.0, 24.0, &[], &mut rng);
    let sigma = 3.0 / FWHM_FACTOR;

    for (i, (cx, cy)) in positions.into_iter().enumerate() {
        let (amp, clamp_max) = if i < 30 {
            (1.3, Some(1.0_f32))
        } else {
            (rng.next_range(20.0, 300.0) * f64::from(NOISE_SIGMA), None)
        };
        add_star(&mut plane, SyntheticStar { cx, cy, amp, sx: sigma, sy: sigma, angle_rad: 0.0, clamp_max });
    }

    let q = measure(&plane, &QualityConfig::default());
    assert!((285..=315).contains(&q.stars), "stars={}", q.stars);
    assert!((28..=32).contains(&q.saturated), "saturated={}", q.saturated);
    let fwhm = q.fwhm.expect("FWHM erwartet");
    assert!((fwhm - 3.0).abs() <= 0.3, "fwhm={fwhm}");
}

#[test]
fn strong_gradient_preserves_star_count() {
    let mut rng_pos = XorShift64::new(0x7007_0007_0007_0007);
    let positions = place_non_overlapping(300, WIDTH, HEIGHT, 20.0, 22.0, &[], &mut rng_pos);
    let amps: Vec<f64> = (0..300).map(|_| rng_pos.next_range(20.0, 300.0) * f64::from(NOISE_SIGMA)).collect();
    let sigma = 3.0 / FWHM_FACTOR;

    let mut rng_flat = XorShift64::new(0x7107_0007_0007_0007);
    let mut flat = noisy_background(WIDTH, HEIGHT, BG_LEVEL, NOISE_SIGMA, &mut rng_flat);
    let mut rng_grad = XorShift64::new(0x7107_0007_0007_0007);
    let mut grad = gradient_background(WIDTH, HEIGHT, 0.05, 0.25, NOISE_SIGMA, &mut rng_grad);

    for (&(cx, cy), &amp) in positions.iter().zip(&amps) {
        let star = SyntheticStar { cx, cy, amp, sx: sigma, sy: sigma, angle_rad: 0.0, clamp_max: None };
        add_star(&mut flat, star);
        add_star(&mut grad, star);
    }

    let cfg = QualityConfig::default();
    let q_flat = measure(&flat, &cfg);
    let q_grad = measure(&grad, &cfg);

    assert!((q_grad.background - 0.15).abs() <= 0.01, "bg={}", q_grad.background);
    let max_diff = (q_flat.stars as f32 * 0.05).ceil() as u32;
    assert!(q_grad.stars.abs_diff(q_flat.stars) <= max_diff, "flat={}, grad={}", q_flat.stars, q_grad.stars);
}

#[test]
fn single_bright_trail_6_sigma() {
    let mut rng = XorShift64::new(0x8008_0008_0008_0008);
    let mut plane = noisy_background(WIDTH, HEIGHT, BG_LEVEL, NOISE_SIGMA, &mut rng);
    let start = (0.0_f32, 260.0_f32);
    let end = ((WIDTH - 1) as f32, 1540.0_f32);
    add_trail(&mut plane, start, end, 3.0, 6.0 * NOISE_SIGMA);

    let q = measure(&plane, &QualityConfig::default());
    assert_eq!(q.trails.len(), 1, "Spuren={:?}", q.trails);
    let err = endpoint_error(q.trails[0], start, end);
    assert!(err <= 20.0, "Endpunktfehler={err}, Spur={:?}", q.trails[0]);
}

#[test]
fn single_faint_trail_1_5_sigma() {
    let mut rng = XorShift64::new(0x8108_0008_0008_0008);
    let mut plane = noisy_background(WIDTH, HEIGHT, BG_LEVEL, NOISE_SIGMA, &mut rng);
    let start = (0.0_f32, 260.0_f32);
    let end = ((WIDTH - 1) as f32, 1540.0_f32);
    add_trail(&mut plane, start, end, 3.0, 1.5 * NOISE_SIGMA);

    let q = measure(&plane, &QualityConfig::default());
    assert_eq!(q.trails.len(), 1, "Spuren={:?}", q.trails);
}

#[test]
fn two_crossing_trails() {
    let mut rng = XorShift64::new(0x8208_0008_0008_0008);
    let mut plane = noisy_background(WIDTH, HEIGHT, BG_LEVEL, NOISE_SIGMA, &mut rng);
    add_trail(&mut plane, (0.0, 260.0), ((WIDTH - 1) as f32, 1540.0), 3.0, 6.0 * NOISE_SIGMA);
    add_trail(&mut plane, (0.0, 1480.0), ((WIDTH - 1) as f32, 320.0), 3.0, 4.0 * NOISE_SIGMA);

    let q = measure(&plane, &QualityConfig::default());
    assert_eq!(q.trails.len(), 2, "Spuren={:?}", q.trails);
}

#[test]
fn bright_halo_stars_produce_no_false_trails() {
    let mut rng = XorShift64::new(0x9009_0009_0009_0009);
    let mut plane = noisy_background(WIDTH, HEIGHT, BG_LEVEL, NOISE_SIGMA, &mut rng);

    let halos = place_non_overlapping(40, WIDTH, HEIGHT, 30.0, 50.0, &[], &mut rng);
    let halo_sigma = 12.0 / FWHM_FACTOR;
    let mut exclusion: Vec<(f64, f64, f64)> = Vec::with_capacity(40);
    for &(cx, cy) in &halos {
        add_star(
            &mut plane,
            SyntheticStar {
                cx,
                cy,
                amp: 1.5,
                sx: halo_sigma,
                sy: halo_sigma,
                angle_rad: 0.0,
                clamp_max: Some(0.99),
            },
        );
        exclusion.push((cx, cy, 40.0));
    }

    let normals = place_non_overlapping(300, WIDTH, HEIGHT, 20.0, 22.0, &exclusion, &mut rng);
    let sigma = 3.0 / FWHM_FACTOR;
    for (cx, cy) in normals {
        let amp = rng.next_range(20.0, 300.0) * f64::from(NOISE_SIGMA);
        add_star(
            &mut plane,
            SyntheticStar { cx, cy, amp, sx: sigma, sy: sigma, angle_rad: 0.0, clamp_max: None },
        );
    }

    let q = measure(&plane, &QualityConfig::default());
    assert!(q.trails.is_empty(), "Fehlspuren durch Höfe: {:?}", q.trails);
    assert!(q.saturated >= 35, "gesättigte Hofsterne={}", q.saturated);
}

#[test]
fn edge_cases_never_panic_and_report_zero_stars() {
    let cfg = QualityConfig::default();
    let cases = [
        Plane { width: 0, height: 0, data: Vec::new() },
        Plane { width: 1, height: 1, data: vec![0.2] },
        Plane { width: 2, height: 2, data: vec![0.2; 4] },
        Plane { width: 64, height: 64, data: vec![f32::NAN; 64 * 64] },
        Plane { width: 64, height: 64, data: vec![0.0; 64 * 64] },
        Plane { width: 64, height: 64, data: vec![1.0; 64 * 64] },
        Plane { width: 64, height: 64, data: vec![f32::INFINITY; 64 * 64] },
    ];
    for plane in &cases {
        let q = measure(plane, &cfg);
        assert_eq!(q.stars, 0);
        assert!(q.trails.is_empty());
    }

    let mut rng = XorShift64::new(0xaaaa_bbbb_cccc_dddd);
    let noisy = noisy_background(128, 128, BG_LEVEL, NOISE_SIGMA, &mut rng);
    let q_zero_tile = measure(&noisy, &QualityConfig { tile: 0, ..QualityConfig::default() });
    assert_eq!(q_zero_tile.stars, 0);

    let q_huge_tile = measure(&noisy, &QualityConfig { tile: 10_000, ..QualityConfig::default() });
    assert_eq!(q_huge_tile.stars, 0);

    let q_neg_sigma = measure(&noisy, &QualityConfig { detection_sigma: 0.0, ..QualityConfig::default() });
    assert_eq!(q_neg_sigma.stars, 0);
}

#[test]
#[ignore]
fn benchmark_full_seestar_frame_1500_stars() {
    let w = 2160u32;
    let h = 3840u32;
    let mut rng = XorShift64::new(0xbeef_1234_5678_90ab);
    let mut plane = noisy_background(w, h, BG_LEVEL, NOISE_SIGMA, &mut rng);
    let positions = place_non_overlapping(1500, w, h, 20.0, 22.0, &[], &mut rng);
    let sigma = 3.0 / FWHM_FACTOR;
    for (cx, cy) in positions {
        let amp = rng.next_range(20.0, 300.0) * f64::from(NOISE_SIGMA);
        add_star(
            &mut plane,
            SyntheticStar { cx, cy, amp, sx: sigma, sy: sigma, angle_rad: 0.0, clamp_max: None },
        );
    }

    let started = Instant::now();
    let q = measure(&plane, &QualityConfig::default());
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    println!(
        "2160x3840 mit 1500 Sternen: {elapsed_ms:.1} ms (Sterne={}, FWHM={:?}, HFD={:?}, Spuren={})",
        q.stars,
        q.fwhm,
        q.hfd,
        q.trails.len()
    );
    assert!((1425..=1575).contains(&q.stars), "stars={}", q.stars);
}

#[test]
fn fits_bayer_grbg_and_pixel_scale() {
    let dir = tempfile::tempdir().expect("Temp-Ordner");
    let path = dir.path().join("seestar_synth.fit");
    let w = 64usize;
    let h = 48usize;
    let mut raw = vec![0_u16; w * h];
    for y in 0..h {
        for x in 0..w {
            // Grün auf (x + y) gerade bekommt eindeutige Musterwerte, R/B deutlich abweichende Werte,
            // damit ein Fehler in der Bayer-Interpolation sofort auffällt.
            raw[y * w + x] = if (x + y) & 1 == 0 { (1000 + y * 50 + x * 7) as u16 } else { 55_000 };
        }
    }

    write_fits_u16(
        &path,
        &[
            "SIMPLE  =                    T",
            "BITPIX  =                   16",
            "NAXIS   =                    2",
            "NAXIS1  =                   64",
            "NAXIS2  =                   48",
            "BZERO   =                32768",
            "BAYERPAT= 'GRBG    '",
            "XPIXSZ  =                  2.9",
            "FOCALLEN=                 160.",
        ],
        &raw,
    );

    let image = FitsImage::open(&path).expect("FITS öffnen");
    let plane = luminance_plane(&image).expect("Messebene bilden");
    assert_eq!(plane.width, 64);
    assert_eq!(plane.height, 48);

    for y in 0..h {
        for x in 0..w {
            let actual = plane.data[y * w + x];
            if (x + y) & 1 == 0 {
                let expected = f32::from(raw[y * w + x]) / 65535.0;
                assert!((actual - expected).abs() < 1e-7, "Grün ({x},{y}): {actual} != {expected}");
            } else {
                let mut sum = 0.0_f64;
                let mut cnt = 0_u32;
                if x > 0 {
                    sum += f64::from(raw[y * w + x - 1]) / 65535.0;
                    cnt += 1;
                }
                if x + 1 < w {
                    sum += f64::from(raw[y * w + x + 1]) / 65535.0;
                    cnt += 1;
                }
                if y > 0 {
                    sum += f64::from(raw[(y - 1) * w + x]) / 65535.0;
                    cnt += 1;
                }
                if y + 1 < h {
                    sum += f64::from(raw[(y + 1) * w + x]) / 65535.0;
                    cnt += 1;
                }
                let expected = (sum / f64::from(cnt)) as f32;
                assert!((actual - expected).abs() < 1e-6, "R/B ({x},{y}): {actual} != {expected}");
            }
        }
    }

    let q = measure_file(&path, &QualityConfig::default()).expect("measure_file");
    let scale = q.pixel_scale.expect("pixel_scale erwartet");
    assert!((scale - 3.738).abs() <= 0.001, "pixel_scale={scale}");
}

#[test]
fn fits_three_channels_averages_rgb() {
    let dir = tempfile::tempdir().expect("Temp-Ordner");
    let path = dir.path().join("rgb_synth.fit");
    let w = 32usize;
    let h = 24usize;
    let n = w * h;
    let mut pixels = vec![0_u16; n * 3];
    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            pixels[idx] = (1000 + idx * 3) as u16;
            pixels[n + idx] = (10_000 + idx * 5) as u16;
            pixels[2 * n + idx] = (30_000 + idx * 7) as u16;
        }
    }

    write_fits_u16(
        &path,
        &[
            "SIMPLE  =                    T",
            "BITPIX  =                   16",
            "NAXIS   =                    3",
            "NAXIS1  =                   32",
            "NAXIS2  =                   24",
            "NAXIS3  =                    3",
            "BZERO   =                32768",
        ],
        &pixels,
    );

    let image = FitsImage::open(&path).expect("3-Kanal-FITS öffnen");
    let plane = luminance_plane(&image).expect("3-Kanal-Messebene");
    assert_eq!(plane.width, 32);
    assert_eq!(plane.height, 24);
    for idx in 0..n {
        let r = f64::from(pixels[idx]) / 65535.0;
        let g = f64::from(pixels[n + idx]) / 65535.0;
        let b = f64::from(pixels[2 * n + idx]) / 65535.0;
        let expected = ((r + g + b) / 3.0) as f32;
        assert!((plane.data[idx] - expected).abs() < 1e-6, "Pixel {idx}: {} != {expected}", plane.data[idx]);
    }
}
