//! Jahreskurve: Wann im Jahr lohnt sich ein Ziel?

use crate::SIDEREAL_DEG_PER_MS;
use crate::night::{
    SiteTrig, TargetTrig, civil_from_days, dark_window, days_from_civil, horizontal_from_trig,
    is_valid_target, parse_date_ymd,
};
use astro_night::{Equatorial, Site, julian_day, precess_from_j2000, sidereal_time, twilight};
use serde::Serialize;

const YEAR_STEP_MS: i64 = 10 * 60 * 1_000;
const YEAR_BISECT_MS: i64 = 30_000;
const MS_PER_HOUR: f64 = 3_600_000.0;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct YearNight {
    pub night: String,
    /// Nutzbare Zeit des Ziels, ohne Rücksicht auf den Mond.
    pub usable_ms: i64,
    /// Länge des dunklen Fensters. 0, wenn die Sonne nicht unter −12° sinkt.
    pub dark_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct YearCurve {
    pub nights: Vec<YearNight>,
    /// Mittlere nutzbare Stunden je Nacht, Januar bis Dezember. `None` für Monate ohne gerechnete Nacht.
    pub months: [Option<f64>; 12],
    /// Beste Monate (1 bis 12) in der Reihenfolge des Jahres: mindestens 80 % des besten Monats und mindestens eine
    /// Stunde je Nacht. Leer, wenn das Ziel nie eine Stunde nutzbar ist.
    pub best_months: Vec<u8>,
}

struct YearSample {
    unix_ms: i64,
    lst_deg: f64,
    sin_lst: f64,
    cos_lst: f64,
}

struct YearNightData {
    night: String,
    month_idx: usize,
    dark_ms: i64,
    mid_jd: f64,
    samples: Vec<YearSample>,
}

/// Viele Nächte eines Standorts, einmal gerechnet und dann für beliebig viele Ziele benutzt.
pub struct YearSky {
    site_trig: SiteTrig,
    nights: Vec<YearNightData>,
}

impl YearSky {
    /// `count` Nächte ab `first_night` im Abstand von `step_days` Tagen. `None` bei ungültigem Datum, `count == 0`,
    /// `count > 400` oder `step_days == 0`. 73 Nächte sollen im Release-Build unter 50 ms bleiben.
    pub fn new(first_night: &str, count: u32, step_days: u32, site: Site) -> Option<YearSky> {
        if count == 0 || count > 400 || step_days == 0 {
            return None;
        }
        let site = Site::new(site.latitude, site.longitude)?;
        let (start_y, start_m, start_d) = parse_date_ymd(first_night)?;
        let start_day = days_from_civil(start_y, start_m, start_d);
        let site_trig = SiteTrig::from_site(site);

        let mut nights = Vec::with_capacity(count as usize);
        for i in 0..count {
            let offset = i64::from(i).checked_mul(i64::from(step_days))?;
            let day = start_day.checked_add(offset)?;
            let (year, month, dom) = civil_from_days(day);
            if !(1000..=3000).contains(&year) {
                return None;
            }
            let night_str = format!("{year:04}-{month:02}-{dom:02}");
            let tw = twilight(&night_str, site)?;
            let month_idx = (month - 1) as usize;

            if let Some((_, from_ms, to_ms)) = dark_window(&tw) {
                let dark_ms = to_ms - from_ms;
                let mid_jd = julian_day(from_ms + dark_ms / 2);

                let mut samples = Vec::new();
                let mut t = from_ms;
                while t < to_ms {
                    let lst_deg = sidereal_time(julian_day(t)) + site.longitude;
                    let (sin_lst, cos_lst) = lst_deg.to_radians().sin_cos();
                    samples.push(YearSample { unix_ms: t, lst_deg, sin_lst, cos_lst });
                    t = t.saturating_add(YEAR_STEP_MS);
                }
                let lst_end = sidereal_time(julian_day(to_ms)) + site.longitude;
                let (sin_lst, cos_lst) = lst_end.to_radians().sin_cos();
                samples.push(YearSample { unix_ms: to_ms, lst_deg: lst_end, sin_lst, cos_lst });

                nights.push(YearNightData { night: night_str, month_idx, dark_ms, mid_jd, samples });
            } else {
                nights.push(YearNightData {
                    night: night_str,
                    month_idx,
                    dark_ms: 0,
                    mid_jd: 0.0,
                    samples: Vec::new(),
                });
            }
        }

        Some(YearSky { site_trig, nights })
    }

    fn bisect_year(
        &self,
        s0: &YearSample,
        t1: i64,
        rising: bool,
        trig: TargetTrig,
        usable: &impl Fn(f64, f64) -> bool,
    ) -> i64 {
        let mut lo = s0.unix_ms;
        let mut hi = t1;
        while hi - lo >= YEAR_BISECT_MS {
            let mid = lo + (hi - lo) / 2;
            let lst_deg = s0.lst_deg + (mid - s0.unix_ms) as f64 * SIDEREAL_DEG_PER_MS;
            let (sin_lst, cos_lst) = lst_deg.to_radians().sin_cos();
            let hor = horizontal_from_trig(trig, sin_lst, cos_lst, self.site_trig);
            let ok = usable(hor.azimuth, hor.altitude);
            if rising == ok {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        lo + (hi - lo) / 2
    }

    /// Wie [`crate::NightSky::evaluate`], für jede Nacht. Ein Ziel über 73 Nächte soll unter 5 ms bleiben.
    pub fn evaluate(&self, target: Equatorial, usable: impl Fn(f64, f64) -> bool) -> YearCurve {
        let valid = is_valid_target(target);
        let mut month_sum_ms = [0_i64; 12];
        let mut month_count = [0_u32; 12];
        let mut nights = Vec::with_capacity(self.nights.len());

        for n in &self.nights {
            let usable_ms = if !valid || n.samples.len() < 2 {
                0
            } else {
                let target_date = precess_from_j2000(target, n.mid_jd);
                let trig = TargetTrig::from_equatorial(target_date);
                let first = &n.samples[0];
                let hor0 = horizontal_from_trig(trig, first.sin_lst, first.cos_lst, self.site_trig);
                let mut prev = first;
                let mut prev_u = usable(hor0.azimuth, hor0.altitude);
                let mut sum_ms: i64 = 0;

                for s in &n.samples[1..] {
                    let hor = horizontal_from_trig(trig, s.sin_lst, s.cos_lst, self.site_trig);
                    let u = usable(hor.azimuth, hor.altitude);
                    match (prev_u, u) {
                        (true, true) => sum_ms += s.unix_ms - prev.unix_ms,
                        (false, true) => {
                            let cross = self.bisect_year(prev, s.unix_ms, true, trig, &usable);
                            sum_ms += s.unix_ms - cross;
                        }
                        (true, false) => {
                            let cross = self.bisect_year(prev, s.unix_ms, false, trig, &usable);
                            sum_ms += cross - prev.unix_ms;
                        }
                        (false, false) => {}
                    }
                    prev = s;
                    prev_u = u;
                }
                sum_ms.clamp(0, n.dark_ms)
            };

            month_sum_ms[n.month_idx] = month_sum_ms[n.month_idx].saturating_add(usable_ms);
            month_count[n.month_idx] += 1;
            nights.push(YearNight { night: n.night.clone(), usable_ms, dark_ms: n.dark_ms });
        }

        let mut months = [None; 12];
        for ((slot, &sum_ms), &cnt) in months.iter_mut().zip(&month_sum_ms).zip(&month_count) {
            if cnt > 0 {
                *slot = Some((sum_ms as f64) / (f64::from(cnt) * MS_PER_HOUR));
            }
        }

        let max_hours = months.iter().flatten().copied().fold(0.0_f64, f64::max);
        let best_months = if max_hours < 1.0 {
            Vec::new()
        } else {
            let threshold = (0.8 * max_hours).max(1.0);
            months
                .iter()
                .enumerate()
                .filter_map(|(idx, &opt)| match opt {
                    Some(hours) if hours >= threshold => Some((idx + 1) as u8),
                    _ => None,
                })
                .collect()
        };

        YearCurve { nights, months, best_months }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site_50_10() -> Site {
        Site::new(50.0, 10.0).unwrap()
    }

    #[test]
    fn new_validierung() {
        let site = site_50_10();
        assert!(YearSky::new("2027-01-01", 0, 5, site).is_none());
        assert!(YearSky::new("2027-01-01", 401, 5, site).is_none());
        assert!(YearSky::new("2027-01-01", 10, 0, site).is_none());
        assert!(YearSky::new("2027-02-30", 10, 5, site).is_none());
        assert!(YearSky::new("ungueltig", 10, 5, site).is_none());
        assert!(YearSky::new("2027-01-01", 10, 5, Site { latitude: f64::NAN, longitude: 10.0 }).is_none());
    }

    #[test]
    fn teiljahr_polartag_und_unsinnige_eingaben() {
        // Nur drei Nächte im Januar: Monate Februar bis Dezember bleiben None.
        let jan_only = YearSky::new("2027-01-01", 3, 5, site_50_10()).unwrap();
        let m42 = Equatorial { ra: 83.822_1, dec: -5.391_1 };
        let curve = jan_only.evaluate(m42, |_, alt| alt >= 20.0);
        assert_eq!(curve.nights.len(), 3);
        assert!(curve.months[0].unwrap() > 5.0);
        assert!(curve.months[1..].iter().all(Option::is_none));
        assert_eq!(curve.best_months, vec![1]);

        // NaN oder unerfüllbare Bedingung ergibt 0 nutzbare Zeit, dark_ms bleibt erhalten.
        let nan_curve = jan_only.evaluate(Equatorial { ra: f64::NAN, dec: 0.0 }, |_, alt| alt >= 20.0);
        assert!(nan_curve.nights.iter().all(|n| n.usable_ms == 0 && n.dark_ms > 0));
        assert!((nan_curve.months[0].unwrap() - 0.0).abs() < 1e-12);
        assert!(nan_curve.best_months.is_empty());

        let never_curve = jan_only.evaluate(m42, |_, _| false);
        assert!(never_curve.nights.iter().all(|n| n.usable_ms == 0));
        assert!(never_curve.best_months.is_empty());

        // Polartag im Juni bei 71° N: kein dunkles Fenster, zählt im Monatsmittel mit 0.
        let polar = Site::new(71.0, 10.0).unwrap();
        let polar_june = YearSky::new("2027-06-15", 3, 2, polar).unwrap();
        let m81 = Equatorial { ra: 148.888_2, dec: 69.065_3 };
        let p_curve = polar_june.evaluate(m81, |_, alt| alt >= 20.0);
        assert!(p_curve.nights.iter().all(|n| n.dark_ms == 0 && n.usable_ms == 0));
        assert!((p_curve.months[5].unwrap() - 0.0).abs() < 1e-12);
        assert!(p_curve.best_months.is_empty());
    }
}
