//! Rangfolge: ein Wert je Ziel und Nacht, aus vier nachvollziehbaren Teilen.

use crate::{TargetClass, TargetNight};
use serde::{Deserialize, Serialize};

/// Filter des Seestar S30 Pro.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FilterChoice {
    /// Dualband (Hα und OIII), hält Mondlicht und Stadtlicht zum größten Teil ab.
    #[serde(rename = "LP")]
    Lp,
    /// Breitband, für Galaxien, Sternhaufen, Reflexions- und Dunkelnebel.
    #[serde(rename = "IRCUT")]
    IrCut,
}

#[derive(Debug, Clone, Copy)]
pub struct RatingInput<'a> {
    pub night: &'a TargetNight,
    /// Beleuchteter Anteil des Mondes, 0 bis 1.
    pub moon_illumination: f64,
    pub filter: FilterChoice,
    /// Große und kleine Achse des Ziels in Bogenminuten.
    pub size_arcmin: Option<(f64, f64)>,
    /// Bildfeld in Grad, Reihenfolge der Seiten egal.
    pub field_deg: (f64, f64),
    /// Wie viel das Ziel an sich hergibt, siehe [`appeal`].
    pub appeal: f64,
}

/// Alle Teile 0 bis 1, `total` 0 bis 100.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Rating {
    pub total: f64,
    pub time: f64,
    pub altitude: f64,
    pub moon: f64,
    pub size: f64,
    pub appeal: f64,
}

/// Wie dankbar ein Ziel für ein kleines Gerät unter Vorstadthimmel ist, unabhängig von der Nacht. Ohne diesen Teil stünden
/// riesige, kaum sichtbare Nebel ganz oben, nur weil sie lange hoch stehen.
pub fn appeal(class: TargetClass, kind: &str, magnitude: Option<f64>) -> f64 {
    match class {
        TargetClass::Bright => 1.0,
        TargetClass::Cluster => 0.9,
        // Andromeda, Dreiecksgalaxie und ähnlich helle brauchen viel Zeit, lohnen sich aber immer.
        TargetClass::Faint if kind == "galaxy" && magnitude.is_some_and(|value| value <= 9.0) => 0.95,
        TargetClass::Faint if kind == "open-cluster" => 0.95,
        TargetClass::Faint => 0.75,
    }
}

fn clamp01(value: f64, fallback: f64) -> f64 {
    if value.is_finite() { value.clamp(0.0, 1.0) } else { fallback }
}

fn size_score(size_arcmin: Option<(f64, f64)>, field_deg: (f64, f64)) -> f64 {
    let Some(fill) = size_arcmin.and_then(|s| field_fill(s, field_deg)) else {
        return 0.6;
    };
    if fill >= 1.0 {
        0.8
    } else if fill >= 0.2 {
        1.0
    } else if fill <= 0.02 {
        0.25
    } else {
        (0.25 + 0.75 * ((fill - 0.02) / (0.2 - 0.02))).clamp(0.0, 1.0)
    }
}

/// Wie viel vom Bildfeld das Ziel in der günstigeren Lage füllt: der größere der beiden Anteile „lange Achse zu langer
/// Seite“ und „kurze Achse zu kurzer Seite“. Über 1 passt es nicht in ein Bild und braucht ein Mosaik.
/// `None` bei Werten, die nicht endlich oder nicht größer als 0 sind.
pub fn field_fill(size_arcmin: (f64, f64), field_deg: (f64, f64)) -> Option<f64> {
    let (sa, sb) = size_arcmin;
    let (fa, fb) = field_deg;
    if !sa.is_finite()
        || !sb.is_finite()
        || !fa.is_finite()
        || !fb.is_finite()
        || sa <= 0.0
        || sb <= 0.0
        || fa <= 0.0
        || fb <= 0.0
    {
        return None;
    }
    let obj_long = sa.max(sb);
    let obj_short = sa.min(sb);
    let field_long = fa.max(fb) * 60.0;
    let field_short = fa.min(fb) * 60.0;
    if !field_long.is_finite() || !field_short.is_finite() {
        return None;
    }
    let fill = (obj_long / field_long).max(obj_short / field_short);
    if fill.is_finite() { Some(fill) } else { None }
}

/// Bewertung eines Ziels.
pub fn rate(input: RatingInput<'_>) -> Rating {
    let size = size_score(input.size_arcmin, input.field_deg);
    let appeal = clamp01(input.appeal, 1.0);
    if input.night.usable_ms <= 0 {
        return Rating { total: 0.0, time: 0.0, altitude: 0.0, moon: 1.0, size, appeal };
    }

    let hours = (input.night.usable_ms as f64) / 3_600_000.0;
    let time = clamp01(1.0 - (-hours / 3.0).exp(), 0.0);

    let sin20 = 20.0_f64.to_radians().sin();
    let alt_factor = match input.night.mean_altitude {
        Some(h) if h.is_finite() => {
            let sin_h = h.clamp(-90.0, 90.0).to_radians().sin();
            ((sin_h - sin20) / (1.0 - sin20)).clamp(0.0, 1.0)
        }
        _ => 0.0,
    };
    let altitude = (0.3 + 0.7 * alt_factor).clamp(0.0, 1.0);

    let moon_up = clamp01(input.night.moon_up, 0.0);
    let moon_illum = clamp01(input.moon_illumination, 0.0);
    let sep = match input.night.moon_separation {
        Some(d) if d.is_finite() => d.clamp(0.0, 180.0),
        _ => 180.0,
    };
    let filter_factor = match input.filter {
        FilterChoice::Lp => 0.45,
        FilterChoice::IrCut => 1.0,
    };
    let proximity = (180.0 - sep) / 180.0;
    let moon_penalty = moon_up * moon_illum * filter_factor * (0.35 + 0.65 * proximity * proximity);
    let moon = clamp01(1.0 - moon_penalty, 1.0);

    let raw_total = 100.0 * time.powf(0.45) * altitude.powf(0.2) * moon.powf(0.2) * size.powf(0.15) * appeal;
    let total = if raw_total.is_finite() { raw_total.clamp(0.0, 100.0) } else { 0.0 };

    Rating { total, time, altitude, moon, size, appeal }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_night(usable_ms: i64, mean_alt: Option<f64>, moon_sep: Option<f64>, moon_up: f64) -> TargetNight {
        TargetNight {
            usable_ms,
            spans: Vec::new(),
            best: None,
            mean_altitude: mean_alt,
            moon_separation: moon_sep,
            moon_up,
        }
    }

    #[test]
    fn field_fill_seiten_und_fehler() {
        let expected: f64 = 100.0 / (2.208 * 60.0);
        assert!((expected - 0.754_830_9).abs() < 1e-6);

        for (s, f) in [
            ((120.0, 100.0), (2.208, 3.925)),
            ((100.0, 120.0), (2.208, 3.925)),
            ((120.0, 100.0), (3.925, 2.208)),
            ((100.0, 120.0), (3.925, 2.208)),
        ] {
            let got = field_fill(s, f).unwrap();
            assert!((got - expected).abs() < 1e-12);
        }

        assert!(field_fill((0.0, 10.0), (2.0, 3.0)).is_none());
        assert!(field_fill((-1.0, 10.0), (2.0, 3.0)).is_none());
        assert!(field_fill((10.0, 10.0), (0.0, 3.0)).is_none());
        assert!(field_fill((f64::NAN, 10.0), (2.0, 3.0)).is_none());
        assert!(field_fill((10.0, 10.0), (2.0, f64::INFINITY)).is_none());
    }

    #[test]
    fn rate_nichts_nutzbar() {
        let night = sample_night(0, None, None, 0.0);
        let r = rate(RatingInput {
            night: &night,
            moon_illumination: 0.8,
            filter: FilterChoice::IrCut,
            size_arcmin: Some((30.0, 30.0)),
            field_deg: (1.0, 1.0),
            appeal: 1.0,
        });
        assert!(r.total.abs() < 1e-12);
        assert!(r.time.abs() < 1e-12);
        assert!(r.altitude.abs() < 1e-12);
        assert!((r.moon - 1.0).abs() < 1e-12);
        assert!((r.size - 1.0).abs() < 1e-12);
    }

    #[test]
    fn rate_vollmond_filter_und_zeit() {
        let night = sample_night(3 * 3_600_000, Some(50.0), Some(45.0), 1.0);
        let ir = rate(RatingInput {
            night: &night,
            moon_illumination: 1.0,
            filter: FilterChoice::IrCut,
            size_arcmin: Some((30.0, 30.0)),
            field_deg: (1.0, 1.0),
            appeal: 1.0,
        });
        let lp = rate(RatingInput {
            night: &night,
            moon_illumination: 1.0,
            filter: FilterChoice::Lp,
            size_arcmin: Some((30.0, 30.0)),
            field_deg: (1.0, 1.0),
            appeal: 1.0,
        });
        assert!(ir.moon < lp.moon);
        assert!(ir.total < lp.total);

        // Mehr nutzbare Zeit erhöht total streng monoton.
        let short = sample_night(3_600_000, Some(50.0), Some(90.0), 0.2);
        let medium = sample_night(3 * 3_600_000, Some(50.0), Some(90.0), 0.2);
        let long = sample_night(6 * 3_600_000, Some(50.0), Some(90.0), 0.2);
        let r1 = rate(RatingInput {
            night: &short,
            moon_illumination: 0.5,
            filter: FilterChoice::Lp,
            size_arcmin: None,
            field_deg: (2.0, 3.0),
            appeal: 1.0,
        });
        let r2 = rate(RatingInput {
            night: &medium,
            moon_illumination: 0.5,
            filter: FilterChoice::Lp,
            size_arcmin: None,
            field_deg: (2.0, 3.0),
            appeal: 1.0,
        });
        let r3 = rate(RatingInput {
            night: &long,
            moon_illumination: 0.5,
            filter: FilterChoice::Lp,
            size_arcmin: None,
            field_deg: (2.0, 3.0),
            appeal: 1.0,
        });
        assert!(r1.total < r2.total && r2.total < r3.total);
    }

    #[test]
    fn rate_size_knickstellen_und_nan() {
        let night = sample_night(2 * 3_600_000, Some(40.0), Some(120.0), 0.0);
        let with_size = |s: Option<(f64, f64)>| {
            rate(RatingInput {
                night: &night,
                moon_illumination: 0.0,
                filter: FilterChoice::IrCut,
                size_arcmin: s,
                field_deg: (1.0, 1.0), // 60' × 60'
                appeal: 1.0,
            })
            .size
        };

        assert!((with_size(None) - 0.6).abs() < 1e-12);
        assert!((with_size(Some((0.6, 0.6))) - 0.25).abs() < 1e-12); // f = 0,01
        assert!((with_size(Some((1.2, 1.2))) - 0.25).abs() < 1e-12); // f = 0,02
        assert!((with_size(Some((6.6, 6.6))) - 0.625).abs() < 1e-12); // f = 0,11 (Mitte)
        assert!((with_size(Some((12.0, 12.0))) - 1.0).abs() < 1e-12); // f = 0,2
        assert!((with_size(Some((59.4, 59.4))) - 1.0).abs() < 1e-12); // f = 0,99
        assert!((with_size(Some((60.0, 60.0))) - 0.8).abs() < 1e-12); // f = 1,0
        assert!((with_size(Some((120.0, 120.0))) - 0.8).abs() < 1e-12); // f = 2,0

        // Alle Werte bleiben endlich bei NaN-Eingaben.
        let nan_night = sample_night(2 * 3_600_000, Some(f64::NAN), Some(f64::NAN), f64::NAN);
        let r = rate(RatingInput {
            night: &nan_night,
            moon_illumination: f64::NAN,
            filter: FilterChoice::IrCut,
            size_arcmin: Some((f64::NAN, f64::INFINITY)),
            field_deg: (f64::NAN, -1.0),
            appeal: 1.0,
        });
        assert!(r.total.is_finite() && (0.0..=100.0).contains(&r.total));
        assert!(r.time.is_finite() && (0.0..=1.0).contains(&r.time));
        assert!(r.altitude.is_finite() && (0.0..=1.0).contains(&r.altitude));
        assert!(r.moon.is_finite() && (0.0..=1.0).contains(&r.moon));
        assert!(r.size.is_finite() && (0.0..=1.0).contains(&r.size));
    }

    #[test]
    fn helle_ziele_stehen_vor_kaum_sichtbaren() {
        assert!(appeal(TargetClass::Bright, "hii-region", None) > appeal(TargetClass::Faint, "planetary-nebula", None));
        assert!(appeal(TargetClass::Faint, "galaxy", Some(3.4)) > appeal(TargetClass::Faint, "galaxy", Some(10.5)));
        assert!(appeal(TargetClass::Faint, "galaxy", None) < appeal(TargetClass::Cluster, "globular-cluster", None));
    }

}
