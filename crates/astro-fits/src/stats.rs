//! Robuste Helligkeitswerte und Erkennung linearer Bilder.

const MAX_SAMPLES: usize = 500_000;
const MAD_TO_SIGMA: f64 = 1.4826;
const ZERO_THRESHOLD: f32 = 1e-6;

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ChannelStats {
    pub min: f32,
    pub max: f32,
    /// Median und MADN (1.4826 * Median der absoluten Abweichung) über alle endlichen Werte ungleich 0.
    /// Exakte Nullen sind leere Ränder vom Stacken. Gibt es nur Nullen, sind beide 0.
    pub median: f32,
    pub madn: f32,
    /// 95-%-Quantil über alle endlichen Werte, Nullen eingeschlossen.
    pub p95: f32,
    /// Anteil der endlichen Werte <= 1e-6 (schwarz abgeschnitten, 0..1).
    pub zero_fraction: f32,
}

impl ChannelStats {
    const ZERO: ChannelStats =
        ChannelStats { min: 0.0, max: 0.0, median: 0.0, madn: 0.0, p95: 0.0, zero_fraction: 0.0 };
}

/// Stichprobe: höchstens rund 500.000 Werte in gleichmäßigem, ungeradem Abstand, damit auch 170-MP-Bilder
/// in Millisekunden gehen. `min` und `max` dürfen aus der Stichprobe stammen. Leere Eingabe: alles 0.
pub fn channel_stats(values: &[f32]) -> ChannelStats {
    if values.is_empty() {
        return ChannelStats::ZERO;
    }

    // Ungerader Schritt verhindert Musterfehler bei geraden Bildbreiten oder Bayer-Rastern.
    let step = if values.len() <= MAX_SAMPLES { 1 } else { values.len().div_ceil(MAX_SAMPLES) | 1 };

    let estimated_len = values.len().div_ceil(step);
    let mut all_finite = Vec::with_capacity(estimated_len);
    let mut non_zero = Vec::with_capacity(estimated_len);
    let mut min = f32::INFINITY;
    let mut max = f32::NEG_INFINITY;
    let mut zero_count = 0usize;

    for &v in values.iter().step_by(step) {
        if !v.is_finite() {
            continue;
        }
        if v < min {
            min = v;
        }
        if v > max {
            max = v;
        }
        if v <= ZERO_THRESHOLD {
            zero_count += 1;
        }
        all_finite.push(v);
        if v != 0.0 {
            non_zero.push(v);
        }
    }

    if all_finite.is_empty() {
        return ChannelStats::ZERO;
    }

    let zero_fraction = zero_count as f32 / all_finite.len() as f32;
    let p95_idx = ((all_finite.len() - 1) as f64 * 0.95).round() as usize;
    let p95 = *all_finite.select_nth_unstable_by(p95_idx, f32::total_cmp).1;

    let (median, madn) = if non_zero.is_empty() {
        (0.0, 0.0)
    } else {
        let med = median_in_place(&mut non_zero);
        let med_f64 = f64::from(med);
        for v in &mut non_zero {
            let dev = (f64::from(*v) - med_f64).abs();
            *v = if dev.is_finite() { dev.min(f64::from(f32::MAX)) as f32 } else { f32::MAX };
        }
        let mad = median_in_place(&mut non_zero);
        let scaled = (MAD_TO_SIGMA * f64::from(mad)).min(f64::from(f32::MAX)) as f32;
        (normalize_zero(med), normalize_zero(scaled))
    };

    ChannelStats {
        min: normalize_zero(min),
        max: normalize_zero(max),
        median,
        madn,
        p95: normalize_zero(p95),
        zero_fraction,
    }
}

/// Ist das Bild noch linear (ungestretcht)?
///
/// Gestretcht, wenn bei mindestens einem Kanal gilt:
/// `median >= 0.025` oder `madn >= 0.006` oder (`zero_fraction >= 0.35` und `p95 >= 0.03`).
/// Sonst linear. Leere Liste: `false`.
pub fn looks_linear(channels: &[ChannelStats]) -> bool {
    if channels.is_empty() {
        return false;
    }
    !channels
        .iter()
        .any(|c| c.median >= 0.025 || c.madn >= 0.006 || (c.zero_fraction >= 0.35 && c.p95 >= 0.03))
}

fn median_in_place(values: &mut [f32]) -> f32 {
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

fn normalize_zero(v: f32) -> f32 {
    if v == 0.0 { 0.0 } else { v }
}
