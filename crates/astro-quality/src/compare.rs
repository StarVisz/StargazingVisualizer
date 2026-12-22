//! Dieselben Sterne in zwei Aufnahmen wiederfinden, für die Sternlupe der Durchsicht: Sie zeigt eine auffällige und eine
//! typische Aufnahme derselben Reihe nebeneinander.

use crate::background;
use crate::stars;
use crate::{Plane, QualityConfig};
use std::f64::consts::{PI, TAU};

const MIN_MATCHES: usize = 5;
const MAX_ROTATION_RAD: f64 = 12.0 * PI / 180.0;
/// Etwas weiter als 12° bei der Paarsuche, weil ±1 px Positionsrauschen einzelne Paare leicht verdrehen kann;
/// nach der Verfeinerung gilt strikt ±12°.
const PAIR_MAX_ROTATION_RAD: f64 = 13.5 * PI / 180.0;
const PAIR_DIST_TOL: f64 = 2.0;
const MATCH_TOL: f64 = 6.0;
const TIGHT_TOL: f64 = 3.0;
const TIGHT_MIN_SEEDS: usize = 4;
const MAX_ANCHOR_STARS: usize = 80;
const REFINE_ITERATIONS: usize = 6;
/// Erwartete Fehlzuordnungen höchstens 0,002 (ln(0,002)), damit zufällige Sternfelder zuverlässig leer bleiben.
const FALSE_ALARM_LN_LIMIT: f64 = -6.214_608_098_422_191;

/// Mitte eines Sterns in Pixeln der Datei (Spalte, Zeile in Dateireihenfolge, ab 0) und sein Fluss über dem
/// Hintergrund.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StarSpot {
    pub x: f32,
    pub y: f32,
    pub flux: f32,
}

/// Bis zu `count` helle Sterne, hellste zuerst. Nicht dabei: gesättigte, solche näher als `config.border` am Rand und
/// Spuren (wie bei [`crate::measure`]). Eine Ebene ohne Sterne ergibt eine leere Liste.
pub fn bright_stars(plane: &Plane, config: &QualityConfig, count: usize) -> Vec<StarSpot> {
    if count == 0 {
        return Vec::new();
    }
    let Some(expected_len) = (plane.width as usize).checked_mul(plane.height as usize) else {
        return Vec::new();
    };
    if plane.width < 3 || plane.height < 3 || plane.data.len() != expected_len {
        return Vec::new();
    }

    let Some(bg) = background::estimate_background(plane, config.tile) else {
        return Vec::new();
    };
    if !bg.noise.is_finite()
        || bg.noise <= 0.0
        || !config.detection_sigma.is_finite()
        || config.detection_sigma <= 0.0
    {
        return Vec::new();
    }

    let mut candidates = stars::detect_candidates(plane, &bg, config).candidates;
    candidates.sort_unstable_by(|a, b| {
        b.flux
            .total_cmp(&a.flux)
            .then_with(|| a.cy.total_cmp(&b.cy))
            .then_with(|| a.cx.total_cmp(&b.cx))
    });
    candidates.truncate(count);

    candidates
        .iter()
        .map(|cand| {
            let (cx, cy) = stars::refine_centroid(plane, &bg, cand);
            StarSpot { x: cx as f32, y: cy as f32, flux: cand.flux }
        })
        .collect()
}

/// Ordnet Sterne zweier Aufnahmen desselben Himmelsausschnitts einander zu, Paare nach Fluss in `a` absteigend.
///
/// Zwischen den Aufnahmen liegen eine beliebige Verschiebung und eine kleine Drehung (das Seestar steht azimutal, das
/// Bildfeld dreht sich im Lauf der Nacht) bis ±12°, aber keine Änderung des Maßstabs und keine Spiegelung. Einzelne
/// Sterne fehlen auf einer Seite. Unscharfe Aufnahmen verschieben die Reihenfolge nach Helligkeit.
///
/// Ein Paar gilt, wenn der Stern nach der gefundenen Abbildung höchstens 6 Pixel neben seinem Partner liegt. Passen
/// weniger als 5 Paare zusammen, ist das Ergebnis leer: lieber keine Zuordnung als eine falsche.
pub fn match_stars(a: &[StarSpot], b: &[StarSpot]) -> Vec<(StarSpot, StarSpot)> {
    let valid_a: Vec<IndexedSpot> = a
        .iter()
        .enumerate()
        .filter(|(_, s)| s.x.is_finite() && s.y.is_finite())
        .map(|(orig_idx, &spot)| IndexedSpot { orig_idx, x: f64::from(spot.x), y: f64::from(spot.y), spot })
        .collect();
    let mut b_sorted: Vec<IndexedSpot> = b
        .iter()
        .enumerate()
        .filter(|(_, s)| s.x.is_finite() && s.y.is_finite())
        .map(|(orig_idx, &spot)| IndexedSpot { orig_idx, x: f64::from(spot.x), y: f64::from(spot.y), spot })
        .collect();

    if valid_a.len() < MIN_MATCHES || b_sorted.len() < MIN_MATCHES {
        return Vec::new();
    }

    b_sorted.sort_unstable_by(|u, v| {
        u.x.total_cmp(&v.x)
            .then_with(|| u.y.total_cmp(&v.y))
            .then_with(|| u.orig_idx.cmp(&v.orig_idx))
    });

    let bounds_a = field_bounds(&valid_a);
    let bounds_b = field_bounds(&b_sorted);
    if bounds_a.diag < 2.0 || bounds_b.diag < 2.0 {
        return Vec::new();
    }
    let area = bounds_a.area.max(bounds_b.area).max(1.0);

    let anchors_a = select_anchors(&valid_a);
    let anchors_b = select_anchors(&b_sorted);
    let min_pair_dist = (0.05 * bounds_a.diag.min(bounds_b.diag)).clamp(1.0, 25.0);
    let mut pairs_a = build_pairs(&valid_a, &anchors_a, min_pair_dist);
    let mut pairs_b = build_pairs(&b_sorted, &anchors_b, min_pair_dist);
    if (pairs_a.is_empty() || pairs_b.is_empty()) && min_pair_dist > 1.0 {
        pairs_a = build_pairs(&valid_a, &anchors_a, 1.0);
        pairs_b = build_pairs(&b_sorted, &anchors_b, 1.0);
    }
    if pairs_a.is_empty() || pairs_b.is_empty() {
        return Vec::new();
    }

    let (best_wide, best_tight) = search_hypotheses(&valid_a, &b_sorted, &pairs_a, &pairs_b);

    let mut best_refined: Option<RefinedMatch> = None;
    for candidate in [best_wide, best_tight].into_iter().flatten() {
        if let Some(refined) = refine_and_validate(&valid_a, &b_sorted, candidate.transform, area) {
            let better = match &best_refined {
                None => true,
                Some(prev) => {
                    refined.pairs.len() > prev.pairs.len()
                        || (refined.pairs.len() == prev.pairs.len() && refined.sum_d2 < prev.sum_d2)
                }
            };
            if better {
                best_refined = Some(refined);
            }
        }
    }

    let Some(best) = best_refined else {
        return Vec::new();
    };

    let mut result: Vec<(StarSpot, StarSpot)> =
        best.pairs.into_iter().map(|(ia, ib)| (valid_a[ia].spot, b_sorted[ib].spot)).collect();
    result.sort_unstable_by(|u, v| {
        v.0.flux
            .total_cmp(&u.0.flux)
            .then_with(|| u.0.y.total_cmp(&v.0.y))
            .then_with(|| u.0.x.total_cmp(&v.0.x))
    });
    result
}

#[derive(Clone, Copy)]
struct IndexedSpot {
    orig_idx: usize,
    x: f64,
    y: f64,
    spot: StarSpot,
}

#[derive(Clone, Copy)]
struct FieldBounds {
    diag: f64,
    area: f64,
}

#[derive(Clone, Copy)]
struct StarPair {
    i: usize,
    j: usize,
    dist: f64,
    angle: f64,
}

#[derive(Clone, Copy)]
struct RigidTransform {
    theta: f64,
    cos_t: f64,
    sin_t: f64,
    tx: f64,
    ty: f64,
}

impl RigidTransform {
    #[inline]
    fn apply(self, x: f64, y: f64) -> (f64, f64) {
        (self.cos_t * x - self.sin_t * y + self.tx, self.sin_t * x + self.cos_t * y + self.ty)
    }
}

#[derive(Clone, Copy)]
struct Hypothesis {
    count: usize,
    sum_d2: f64,
    transform: RigidTransform,
}

struct RefinedMatch {
    pairs: Vec<(usize, usize)>,
    sum_d2: f64,
}

#[derive(Clone, Copy)]
struct MatchEdge {
    idx_a: usize,
    idx_b: usize,
    dist2: f64,
}

fn field_bounds(spots: &[IndexedSpot]) -> FieldBounds {
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for s in spots {
        min_x = min_x.min(s.x);
        max_x = max_x.max(s.x);
        min_y = min_y.min(s.y);
        max_y = max_y.max(s.y);
    }
    let w = (max_x - min_x).max(0.0);
    let h = (max_y - min_y).max(0.0);
    let diag = w.hypot(h);
    // Falls Sterne fast auf einer Linie liegen, verhindert diag^2 * 0.1 eine verschwindende Fläche.
    let area = (w * h).max(diag * diag * 0.1).max(1.0);
    FieldBounds { diag, area }
}

fn select_anchors(spots: &[IndexedSpot]) -> Vec<usize> {
    if spots.len() <= MAX_ANCHOR_STARS {
        return (0..spots.len()).collect();
    }
    let mut indices: Vec<usize> = (0..spots.len()).collect();
    indices.sort_unstable_by(|&u, &v| {
        spots[v]
            .spot
            .flux
            .total_cmp(&spots[u].spot.flux)
            .then_with(|| spots[u].orig_idx.cmp(&spots[v].orig_idx))
    });
    indices.truncate(MAX_ANCHOR_STARS);
    indices.sort_unstable();
    indices
}

fn build_pairs(spots: &[IndexedSpot], anchors: &[usize], min_dist: f64) -> Vec<StarPair> {
    let n = anchors.len();
    let mut pairs = Vec::with_capacity(n.saturating_mul(n.saturating_sub(1)) / 2);
    for (a_pos, &i) in anchors.iter().enumerate() {
        let si = spots[i];
        for &j in &anchors[a_pos + 1..] {
            let sj = spots[j];
            let dx = sj.x - si.x;
            let dy = sj.y - si.y;
            let dist = dx.hypot(dy);
            if dist >= min_dist && dist.is_finite() {
                pairs.push(StarPair { i, j, dist, angle: dy.atan2(dx) });
            }
        }
    }
    pairs.sort_unstable_by(|u, v| {
        u.dist.total_cmp(&v.dist).then_with(|| u.i.cmp(&v.i)).then_with(|| u.j.cmp(&v.j))
    });
    pairs
}

fn search_hypotheses(
    a: &[IndexedSpot],
    b_sorted: &[IndexedSpot],
    pairs_a: &[StarPair],
    pairs_b: &[StarPair],
) -> (Option<Hypothesis>, Option<Hypothesis>) {
    let n_a = a.len();
    let mut used_wide = vec![0_u32; b_sorted.len()];
    let mut used_tight = vec![0_u32; b_sorted.len()];
    let mut stamp = 0_u32;
    let mut best_wide: Option<Hypothesis> = None;
    let mut best_tight: Option<Hypothesis> = None;
    let mut lo = 0_usize;

    let match_tol2 = MATCH_TOL * MATCH_TOL;
    let tight_tol2 = TIGHT_TOL * TIGHT_TOL;

    for pa in pairs_a {
        let min_d = pa.dist - PAIR_DIST_TOL;
        let max_d = pa.dist + PAIR_DIST_TOL;
        while lo < pairs_b.len() && pairs_b[lo].dist < min_d {
            lo += 1;
        }
        for pb in &pairs_b[lo..] {
            if pb.dist > max_d {
                break;
            }
            let dtheta1 = wrap_pi(pb.angle - pa.angle);
            let dtheta2 = wrap_pi(pb.angle + PI - pa.angle);
            let theta = if dtheta1.abs() <= PAIR_MAX_ROTATION_RAD {
                dtheta1
            } else if dtheta2.abs() <= PAIR_MAX_ROTATION_RAD {
                dtheta2
            } else {
                continue;
            };

            let transform = transform_from_pair(a[pa.i], a[pa.j], b_sorted[pb.i], b_sorted[pb.j], theta);

            stamp = stamp.wrapping_add(1);
            if stamp == 0 {
                used_wide.fill(0);
                used_tight.fill(0);
                stamp = 1;
            }

            let min_wide_needed = best_wide.map_or(MIN_MATCHES, |h| h.count);
            let min_tight_needed = best_tight.map_or(TIGHT_MIN_SEEDS, |h| h.count);
            let mut hits_wide = 0_usize;
            let mut sum_d2_wide = 0.0_f64;
            let mut hits_tight = 0_usize;
            let mut sum_d2_tight = 0.0_f64;

            for (idx_a, sa) in a.iter().enumerate() {
                let remaining = n_a - idx_a;
                if hits_wide + remaining < min_wide_needed && hits_tight + remaining < min_tight_needed {
                    break;
                }
                let (px, py) = transform.apply(sa.x, sa.y);
                let start = b_sorted.partition_point(|sb| sb.x < px - MATCH_TOL);
                let x_limit = px + MATCH_TOL;

                let mut best_j_wide: Option<usize> = None;
                let mut best_d2_wide = match_tol2;
                let mut best_j_tight: Option<usize> = None;
                let mut best_d2_tight = tight_tol2;

                for (j, sb) in b_sorted.iter().enumerate().skip(start) {
                    if sb.x > x_limit {
                        break;
                    }
                    let dy = sb.y - py;
                    if dy.abs() > MATCH_TOL {
                        continue;
                    }
                    let dx = sb.x - px;
                    let d2 = dx * dx + dy * dy;
                    if (d2 < best_d2_wide || (best_j_wide.is_none() && d2 <= best_d2_wide))
                        && used_wide[j] != stamp
                    {
                        best_d2_wide = d2;
                        best_j_wide = Some(j);
                    }
                    if (d2 < best_d2_tight || (best_j_tight.is_none() && d2 <= best_d2_tight))
                        && used_tight[j] != stamp
                    {
                        best_d2_tight = d2;
                        best_j_tight = Some(j);
                    }
                }

                if let Some(j) = best_j_wide {
                    used_wide[j] = stamp;
                    hits_wide += 1;
                    sum_d2_wide += best_d2_wide;
                }
                if let Some(j) = best_j_tight {
                    used_tight[j] = stamp;
                    hits_tight += 1;
                    sum_d2_tight += best_d2_tight;
                }
            }

            if hits_wide >= MIN_MATCHES && is_better_hypothesis(hits_wide, sum_d2_wide, best_wide) {
                best_wide = Some(Hypothesis { count: hits_wide, sum_d2: sum_d2_wide, transform });
            }
            if hits_tight >= TIGHT_MIN_SEEDS && is_better_hypothesis(hits_tight, sum_d2_tight, best_tight) {
                best_tight = Some(Hypothesis { count: hits_tight, sum_d2: sum_d2_tight, transform });
            }
        }
    }

    (best_wide, best_tight)
}

fn is_better_hypothesis(count: usize, sum_d2: f64, current: Option<Hypothesis>) -> bool {
    match current {
        None => true,
        Some(prev) => count > prev.count || (count == prev.count && sum_d2 < prev.sum_d2),
    }
}

fn transform_from_pair(
    a1: IndexedSpot,
    a2: IndexedSpot,
    b1: IndexedSpot,
    b2: IndexedSpot,
    theta: f64,
) -> RigidTransform {
    let cos_t = theta.cos();
    let sin_t = theta.sin();
    let mid_ax = 0.5 * (a1.x + a2.x);
    let mid_ay = 0.5 * (a1.y + a2.y);
    let mid_bx = 0.5 * (b1.x + b2.x);
    let mid_by = 0.5 * (b1.y + b2.y);
    let tx = mid_bx - (cos_t * mid_ax - sin_t * mid_ay);
    let ty = mid_by - (sin_t * mid_ax + cos_t * mid_ay);
    RigidTransform { theta, cos_t, sin_t, tx, ty }
}

fn refine_and_validate(
    a: &[IndexedSpot],
    b_sorted: &[IndexedSpot],
    initial: RigidTransform,
    area: f64,
) -> Option<RefinedMatch> {
    let mut current = initial;
    let mut pairs = assign_one_to_one(a, b_sorted, current, MATCH_TOL);
    let mut converged = false;

    for _ in 0..REFINE_ITERATIONS {
        if pairs.len() < TIGHT_MIN_SEEDS {
            return None;
        }
        let refined = fit_rigid(a, b_sorted, &pairs)?;
        let next_pairs = assign_one_to_one(a, b_sorted, refined, MATCH_TOL);
        let same = next_pairs == pairs;
        current = refined;
        pairs = next_pairs;
        if same {
            converged = true;
            break;
        }
    }

    if !converged {
        if pairs.len() < TIGHT_MIN_SEEDS {
            return None;
        }
        current = fit_rigid(a, b_sorted, &pairs)?;
        pairs = assign_one_to_one(a, b_sorted, current, MATCH_TOL);
    }

    if pairs.len() < MIN_MATCHES || current.theta.abs() > MAX_ROTATION_RAD + 1e-6 {
        return None;
    }

    let mut residuals = Vec::with_capacity(pairs.len());
    let mut sum_d2 = 0.0_f64;
    for &(ia, ib) in &pairs {
        let (px, py) = current.apply(a[ia].x, a[ia].y);
        let dx = b_sorted[ib].x - px;
        let dy = b_sorted[ib].y - py;
        let d2 = dx * dx + dy * dy;
        sum_d2 += d2;
        residuals.push(d2.sqrt());
    }
    residuals.sort_unstable_by(f64::total_cmp);

    if !is_statistically_significant(a.len(), b_sorted.len(), area, &residuals) {
        return None;
    }

    Some(RefinedMatch { pairs, sum_d2 })
}

fn assign_one_to_one(
    a: &[IndexedSpot],
    b_sorted: &[IndexedSpot],
    transform: RigidTransform,
    tol: f64,
) -> Vec<(usize, usize)> {
    let tol2 = tol * tol;
    let mut edges: Vec<MatchEdge> = Vec::with_capacity(a.len());

    for (idx_a, sa) in a.iter().enumerate() {
        let (px, py) = transform.apply(sa.x, sa.y);
        let start = b_sorted.partition_point(|sb| sb.x < px - tol);
        let x_limit = px + tol;
        for (idx_b, sb) in b_sorted.iter().enumerate().skip(start) {
            if sb.x > x_limit {
                break;
            }
            let dy = sb.y - py;
            if dy.abs() > tol {
                continue;
            }
            let dx = sb.x - px;
            let dist2 = dx * dx + dy * dy;
            if dist2 <= tol2 {
                edges.push(MatchEdge { idx_a, idx_b, dist2 });
            }
        }
    }

    edges.sort_unstable_by(|u, v| {
        u.dist2
            .total_cmp(&v.dist2)
            .then_with(|| u.idx_a.cmp(&v.idx_a))
            .then_with(|| u.idx_b.cmp(&v.idx_b))
    });

    let mut used_a = vec![false; a.len()];
    let mut used_b = vec![false; b_sorted.len()];
    let mut pairs = Vec::with_capacity(edges.len().min(a.len()).min(b_sorted.len()));
    for edge in edges {
        if !used_a[edge.idx_a] && !used_b[edge.idx_b] {
            used_a[edge.idx_a] = true;
            used_b[edge.idx_b] = true;
            pairs.push((edge.idx_a, edge.idx_b));
        }
    }
    pairs.sort_unstable();
    pairs
}

/// Starre 2D-Abbildung (Drehung ohne Spiegelung + Verschiebung) mit kleinsten Quadraten.
fn fit_rigid(a: &[IndexedSpot], b_sorted: &[IndexedSpot], pairs: &[(usize, usize)]) -> Option<RigidTransform> {
    let k = pairs.len() as f64;
    if pairs.len() < 2 {
        return None;
    }

    let mut mean_ax = 0.0_f64;
    let mut mean_ay = 0.0_f64;
    let mut mean_bx = 0.0_f64;
    let mut mean_by = 0.0_f64;
    for &(ia, ib) in pairs {
        mean_ax += a[ia].x;
        mean_ay += a[ia].y;
        mean_bx += b_sorted[ib].x;
        mean_by += b_sorted[ib].y;
    }
    mean_ax /= k;
    mean_ay /= k;
    mean_bx /= k;
    mean_by /= k;

    let mut c = 0.0_f64;
    let mut s = 0.0_f64;
    for &(ia, ib) in pairs {
        let px = a[ia].x - mean_ax;
        let py = a[ia].y - mean_ay;
        let qx = b_sorted[ib].x - mean_bx;
        let qy = b_sorted[ib].y - mean_by;
        c += px * qx + py * qy;
        s += px * qy - py * qx;
    }
    if !c.is_finite() || !s.is_finite() || c.hypot(s) < 1e-12 {
        return None;
    }

    let theta = s.atan2(c);
    let cos_t = theta.cos();
    let sin_t = theta.sin();
    let tx = mean_bx - (cos_t * mean_ax - sin_t * mean_ay);
    let ty = mean_by - (sin_t * mean_ax + cos_t * mean_ay);
    if !tx.is_finite() || !ty.is_finite() {
        return None;
    }
    Some(RigidTransform { theta, cos_t, sin_t, tx, ty })
}

/// Prüft, ob die gefundenen Paare deutlich unwahrscheinlicher sind als ein zufälliges Zusammentreffen zweier
/// unabhängiger Sternfelder in derselben Fläche.
fn is_statistically_significant(n_a: usize, n_b: usize, area: f64, sorted_residuals: &[f64]) -> bool {
    let k = sorted_residuals.len();
    if k < MIN_MATCHES || n_a < MIN_MATCHES || n_b < MIN_MATCHES {
        return false;
    }

    let sqrt_area = area.sqrt();
    let na_pairs = (n_a as f64) * ((n_a - 1) as f64);
    let nb_pairs = (n_b as f64) * ((n_b - 1) as f64);
    let mut ln_fact = 0.0_f64;
    for j in 2..=(MIN_MATCHES - 2) {
        ln_fact += (j as f64).ln();
    }

    for (idx, &res) in sorted_residuals.iter().enumerate().skip(MIN_MATCHES - 1) {
        let m = idx + 1;
        let extra = m - 2;
        if m > MIN_MATCHES {
            ln_fact += (extra as f64).ln();
        }
        let r = res.max(0.5);
        let pair_space = na_pairs * nb_pairs / ((m as f64) * ((m - 1) as f64));
        let pair_prob = (2.0 * MAX_ROTATION_RAD * 0.52 * 4.0 * r / sqrt_area).min(1.0);
        let p_hit = ((n_b as f64) * PI * r * r / area).min(1.0);
        let lambda = ((n_a - 2) as f64) * p_hit;

        let ln_tail = if lambda <= 0.0 {
            f64::NEG_INFINITY
        } else if lambda >= extra as f64 {
            0.0
        } else {
            ((extra as f64) * lambda.ln() - ln_fact - lambda).min(0.0)
        };

        let ln_expected_false = pair_space.ln() + pair_prob.ln() + ln_tail;
        if ln_expected_false <= FALSE_ALARM_LN_LIMIT {
            return true;
        }
    }
    false
}

#[inline]
fn wrap_pi(mut angle: f64) -> f64 {
    while angle > PI {
        angle -= TAU;
    }
    while angle < -PI {
        angle += TAU;
    }
    angle
}
