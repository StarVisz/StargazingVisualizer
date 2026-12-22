//! Autostretch wie in Siril und PixInsight (Midtones Transfer Function).

use crate::ChannelStats;

const SHADOW_CLIPPING: f32 = 2.8;
const TARGET_BACKGROUND: f32 = 0.25;

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StretchParams {
    /// Je Kanal R, G, B. Bei Graustufen stehen in allen drei Feldern dieselben Werte.
    pub shadows: [f32; 3],
    pub midtones: [f32; 3],
    pub highlights: [f32; 3],
}

impl StretchParams {
    /// Lässt das Bild unverändert: `shadows = 0`, `midtones = 0.5`, `highlights = 1`.
    pub const IDENTITY: StretchParams =
        StretchParams { shadows: [0.0; 3], midtones: [0.5; 3], highlights: [1.0; 3] };

    /// Auf `(value - shadows) / (highlights - shadows)` begrenzt auf 0..1, dann [`mtf`].
    pub fn apply(&self, channel: usize, value: f32) -> f32 {
        if value.is_nan() {
            return 0.0;
        }
        let idx = channel.min(2);
        let s = f64::from(self.shadows[idx]);
        let h = f64::from(self.highlights[idx]);
        let m = self.midtones[idx];
        let span = h - s;

        if !span.is_finite() || span <= 0.0 {
            return if f64::from(value) <= s { 0.0 } else { 1.0 };
        }

        let norm = ((f64::from(value) - s) / span).clamp(0.0, 1.0) as f32;
        mtf(norm, m)
    }
}

/// `x <= 0` ergibt 0, `x >= 1` ergibt 1, sonst `((m - 1) * x) / ((2m - 1) * x - m)`. Nie NaN.
pub fn mtf(x: f32, midtones: f32) -> f32 {
    if x.is_nan() || x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    if !midtones.is_finite() {
        return x;
    }
    if midtones <= 0.0 {
        return 1.0;
    }
    if midtones >= 1.0 {
        return 0.0;
    }

    let x64 = f64::from(x);
    let m64 = f64::from(midtones);
    let denom = (2.0 * m64 - 1.0) * x64 - m64;
    if denom == 0.0 {
        return 0.0;
    }
    let result = ((m64 - 1.0) * x64) / denom;
    if result.is_finite() { (result as f32).clamp(0.0, 1.0) } else { 0.0 }
}

/// Siril-Formel mit Schattenfaktor -2.8 und Zielhintergrund 0.25:
///
/// - normales Bild (Median <= 0.5): `shadows = clamp(median - 2.8 * madn, 0, 1)`, `highlights = 1`,
///   `midtones = mtf(median - shadows, 0.25)`
/// - sehr helles Bild: `highlights = clamp(median + 2.8 * madn, 0, 1)`, `shadows = 0`,
///   `midtones = 1 - mtf(highlights - median, 0.25)`
/// - `madn == 0` oder Median 0: `IDENTITY` für diesen Kanal
///
/// `linked = true` mittelt Median und MADN über alle Kanäle und nutzt ein gemeinsames Wertetripel.
/// Erwartet 1 oder 3 Kanäle, sonst `IDENTITY`.
pub fn autostretch(channels: &[ChannelStats], linked: bool) -> StretchParams {
    match channels {
        [ch] => {
            let (s, m, h) = stretch_single(ch.median, ch.madn);
            StretchParams { shadows: [s; 3], midtones: [m; 3], highlights: [h; 3] }
        }
        [r, g, b] => {
            if linked {
                let median = ((f64::from(r.median) + f64::from(g.median) + f64::from(b.median)) / 3.0) as f32;
                let madn = ((f64::from(r.madn) + f64::from(g.madn) + f64::from(b.madn)) / 3.0) as f32;
                let (s, m, h) = stretch_single(median, madn);
                StretchParams { shadows: [s; 3], midtones: [m; 3], highlights: [h; 3] }
            } else {
                let (sr, mr, hr) = stretch_single(r.median, r.madn);
                let (sg, mg, hg) = stretch_single(g.median, g.madn);
                let (sb, mb, hb) = stretch_single(b.median, b.madn);
                StretchParams { shadows: [sr, sg, sb], midtones: [mr, mg, mb], highlights: [hr, hg, hb] }
            }
        }
        _ => StretchParams::IDENTITY,
    }
}

fn stretch_single(median: f32, madn: f32) -> (f32, f32, f32) {
    if !median.is_finite() || !madn.is_finite() || madn <= 0.0 || median <= 0.0 {
        return (0.0, 0.5, 1.0);
    }

    if median <= 0.5 {
        let shadows = (median - SHADOW_CLIPPING * madn).clamp(0.0, 1.0);
        let midtones = mtf(median - shadows, TARGET_BACKGROUND);
        (shadows, midtones, 1.0)
    } else {
        let highlights = (median + SHADOW_CLIPPING * madn).clamp(0.0, 1.0);
        let midtones = 1.0 - mtf(highlights - median, TARGET_BACKGROUND);
        (0.0, midtones, highlights)
    }
}
