//! Eine Nacht an einem Standort und was ein Ziel in ihr hergibt.

use crate::SIDEREAL_DEG_PER_MS;
use astro_night::{
    Equatorial, Horizontal, Site, Twilight, julian_day, moon_illumination, moon_position, moon_topocentric,
    precess_from_j2000, sidereal_time, twilight,
};
use serde::Serialize;

const MS_PER_DAY_I64: i64 = 86_400_000;
const NOON_MS: i64 = 12 * 3_600 * 1_000;
const SAMPLE_STEP_MS: i64 = 5 * 60 * 1_000;
const MAX_TRACK_POINTS: usize = 2_000;
/// Zeitgrenze (±10¹⁵ ms ≈ ±31.688 Jahre), ab der `track` und `moon_track` leer bleiben und Überläufe ausgeschlossen sind.
const MAX_TIME_MS: i64 = 1_000_000_000_000_000;

/// Wie dunkel die Nacht wird.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum NightKind {
    /// Die Sonne sinkt unter −18°. Geplant wird zwischen den beiden Durchgängen.
    Dark,
    /// Um die Sommersonnenwende: nicht unter −18°, aber unter −12°. Geplant wird zwischen den Durchgängen durch −12°.
    Twilight,
}

/// Zeitraum, `from_ms` kleiner als `to_ms`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Span {
    pub from_ms: i64,
    pub to_ms: i64,
}

/// Eine Nacht an einem Standort.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanNight {
    /// Datum des Abends, `JJJJ-MM-TT`.
    pub night: String,
    pub kind: NightKind,
    /// Dunkles Fenster, in dem geplant wird.
    pub from_ms: i64,
    pub to_ms: i64,
    pub twilight: Twilight,
    /// Beleuchteter Anteil des Mondes (0 bis 1) zur Mitte des dunklen Fensters.
    pub moon_illumination: f64,
    pub moon_waxing: bool,
    /// Zeiten innerhalb des dunklen Fensters, in denen der Mond über 0° steht (topozentrisch), aufsteigend.
    pub moon_up: Vec<Span>,
}

/// Höchster Stand innerhalb der nutzbaren Zeit.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BestMoment {
    pub unix_ms: i64,
    pub altitude: f64,
    pub azimuth: f64,
}

/// Was ein Ziel in einer Nacht hergibt. Nutzbar ist die Zeit im dunklen Fenster, in der die übergebene Bedingung gilt.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetNight {
    /// Summe der Zeiträume in `spans`.
    pub usable_ms: i64,
    /// Nutzbare Zeiträume, aufsteigend. Getrennt, wo die Bedingung dazwischen nicht gilt.
    pub spans: Vec<Span>,
    /// `None`, wenn nichts nutzbar ist. Das gilt auch für die beiden folgenden Felder.
    pub best: Option<BestMoment>,
    /// Zeitliches Mittel der Höhe über die nutzbare Zeit.
    pub mean_altitude: Option<f64>,
    /// Kleinster Abstand zum Mond (topozentrisch) während der nutzbaren Zeit, auch wenn der Mond unter dem Horizont steht.
    pub moon_separation: Option<f64>,
    /// Anteil der nutzbaren Zeit (0 bis 1), in dem der Mond über 0° steht. 0, wenn nichts nutzbar ist.
    pub moon_up: f64,
}

/// Punkt der Bahn eines Ziels durch die Nacht.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackPoint {
    pub unix_ms: i64,
    pub altitude: f64,
    pub azimuth: f64,
}

#[derive(Clone, Copy)]
pub(crate) struct TargetTrig {
    pub sin_ra: f64,
    pub cos_ra: f64,
    pub sin_dec: f64,
    pub cos_dec: f64,
}

impl TargetTrig {
    pub(crate) fn from_equatorial(pos: Equatorial) -> TargetTrig {
        let (sin_ra, cos_ra) = pos.ra.to_radians().sin_cos();
        let (sin_dec, cos_dec) = pos.dec.to_radians().sin_cos();
        TargetTrig { sin_ra, cos_ra, sin_dec, cos_dec }
    }

    fn unit_vec(self) -> [f64; 3] {
        [self.cos_dec * self.cos_ra, self.cos_dec * self.sin_ra, self.sin_dec]
    }
}

#[derive(Clone, Copy)]
pub(crate) struct SiteTrig {
    pub sin_lat: f64,
    pub cos_lat: f64,
}

impl SiteTrig {
    pub(crate) fn from_site(site: Site) -> SiteTrig {
        let (sin_lat, cos_lat) = site.latitude.to_radians().sin_cos();
        SiteTrig { sin_lat, cos_lat }
    }
}

pub(crate) fn is_valid_target(target: Equatorial) -> bool {
    target.ra.is_finite() && target.dec.is_finite() && (-90.0..=90.0).contains(&target.dec)
}

fn normalize_degrees(deg: f64) -> f64 {
    let r = deg.rem_euclid(360.0);
    if r >= 360.0 { 0.0 } else { r }
}

/// Höhe und Azimut (Nord über Ost) nach derselben Formel wie `astro_night::horizontal`,
/// aber mit vorberechneter lokaler Sternzeit.
pub(crate) fn horizontal_from_trig(
    target: TargetTrig,
    sin_lst: f64,
    cos_lst: f64,
    site: SiteTrig,
) -> Horizontal {
    // Stundenwinkel H = LST − RA.
    let sin_h = sin_lst * target.cos_ra - cos_lst * target.sin_ra;
    let cos_h = cos_lst * target.cos_ra + sin_lst * target.sin_ra;

    let sin_alt = site.sin_lat * target.sin_dec + site.cos_lat * target.cos_dec * cos_h;
    let az_y = target.cos_dec * sin_h;
    let az_x = target.cos_dec * cos_h * site.sin_lat - target.sin_dec * site.cos_lat;

    let altitude = sin_alt.atan2(az_x.hypot(az_y)).to_degrees();
    let azimuth = normalize_degrees(az_y.atan2(az_x).to_degrees() + 180.0);
    Horizontal { altitude, azimuth }
}

pub(crate) fn dark_window(tw: &Twilight) -> Option<(NightKind, i64, i64)> {
    match (tw.astronomical_dusk, tw.astronomical_dawn) {
        (Some(from), Some(to)) if from < to => Some((NightKind::Dark, from, to)),
        _ => match (tw.nautical_dusk, tw.nautical_dawn) {
            (Some(from), Some(to)) if from < to => Some((NightKind::Twilight, from, to)),
            _ => None,
        },
    }
}

fn parse_u32_digits(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() {
        return None;
    }
    let mut value: u32 = 0;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(u32::from(b - b'0'))?;
    }
    Some(value)
}

fn is_leap_year(year: u32) -> bool {
    (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400)
}

fn days_in_month(year: u32, month: u32) -> Option<u32> {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Some(31),
        4 | 6 | 9 | 11 => Some(30),
        2 => Some(if is_leap_year(year) { 29 } else { 28 }),
        _ => None,
    }
}

/// Parst ein reines Datum `JJJJ-MM-TT` (Jahre 1000 bis 3000).
pub(crate) fn parse_date_ymd(text: &str) -> Option<(u32, u32, u32)> {
    let bytes = text.trim().as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year = parse_u32_digits(&bytes[0..4])?;
    let month = parse_u32_digits(&bytes[5..7])?;
    let day = parse_u32_digits(&bytes[8..10])?;
    if !(1000..=3000).contains(&year) {
        return None;
    }
    let max_day = days_in_month(year, month)?;
    if day == 0 || day > max_day {
        return None;
    }
    Some((year, month, day))
}

/// Tage seit 1970-01-01 im proleptischen Gregorianischen Kalender (Algorithmus nach Hinnant).
pub(crate) fn days_from_civil(year: u32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Wandelt Tage seit 1970-01-01 zurück in `(Jahr, Monat, Tag)` (Algorithmus nach Hinnant).
pub(crate) fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch.saturating_add(719_468);
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}

/// Nacht, zu der ein Zeitpunkt gehört: Sie beginnt um 12 Uhr mittlerer Ortszeit, also um 12:00 UTC minus Länge · 240 s.
/// Um 2 Uhr morgens ist es damit noch die Nacht des Vortags.
pub fn night_of(unix_ms: i64, site: Site) -> String {
    let lon = if site.longitude.is_finite() { site.longitude.clamp(-180.0, 180.0) } else { 0.0 };
    let offset_ms = (lon * 240_000.0).round() as i64;
    let shifted = unix_ms.saturating_add(offset_ms).saturating_sub(NOON_MS);
    let days = shifted.div_euclid(MS_PER_DAY_I64);
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

fn vec_angle_deg(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cx = a[1] * b[2] - a[2] * b[1];
    let cy = a[2] * b[0] - a[0] * b[2];
    let cz = a[0] * b[1] - a[1] * b[0];
    let cross_norm = (cx * cx + cy * cy + cz * cz).sqrt();
    cross_norm.atan2(dot).to_degrees()
}

fn push_span(spans: &mut Vec<Span>, from_ms: i64, to_ms: i64) {
    if from_ms >= to_ms {
        return;
    }
    match spans.last_mut() {
        Some(last) if last.to_ms == from_ms => last.to_ms = to_ms,
        _ => spans.push(Span { from_ms, to_ms }),
    }
}

fn moon_up_spans(points: &[(i64, f64)]) -> Vec<Span> {
    let mut spans = Vec::new();
    for w in points.windows(2) {
        let (t0, a0) = w[0];
        let (t1, a1) = w[1];
        if t0 >= t1 || !a0.is_finite() || !a1.is_finite() {
            continue;
        }
        if a0 >= 0.0 && a1 >= 0.0 && (a0 > 0.0 || a1 > 0.0) {
            push_span(&mut spans, t0, t1);
        } else if a0 < 0.0 && a1 > 0.0 {
            let frac = (-a0) / (a1 - a0);
            let cross = t0 + (((t1 - t0) as f64) * frac).round() as i64;
            push_span(&mut spans, cross.clamp(t0, t1), t1);
        } else if a0 > 0.0 && a1 < 0.0 {
            let frac = a0 / (a0 - a1);
            let cross = t0 + (((t1 - t0) as f64) * frac).round() as i64;
            push_span(&mut spans, t0, cross.clamp(t0, t1));
        }
    }
    spans
}

fn overlap_fraction(usable: &[Span], moon_up: &[Span], usable_ms: i64) -> f64 {
    if usable_ms <= 0 || moon_up.is_empty() {
        return 0.0;
    }
    let mut overlap_ms: i64 = 0;
    for s in usable {
        for m in moon_up {
            let lo = s.from_ms.max(m.from_ms);
            let hi = s.to_ms.min(m.to_ms);
            if hi > lo {
                overlap_ms = overlap_ms.saturating_add(hi - lo);
            }
        }
    }
    (overlap_ms as f64 / usable_ms as f64).clamp(0.0, 1.0)
}

fn track_times(from_ms: i64, to_ms: i64, step_ms: i64) -> Option<Vec<i64>> {
    if from_ms > to_ms
        || step_ms <= 0
        || !(-MAX_TIME_MS..=MAX_TIME_MS).contains(&from_ms)
        || !(-MAX_TIME_MS..=MAX_TIME_MS).contains(&to_ms)
    {
        return None;
    }
    if from_ms == to_ms {
        return Some(vec![from_ms]);
    }
    let span = (to_ms - from_ms) as u64;
    // Alle Punkte liegen genau auf dem Raster, die Oberfläche rechnet ihre Zeiten aus `from_ms` und dem Abstand. Nur der
    // letzte liegt am Ende. Würden es zu viele, wächst der Abstand.
    let step = (step_ms as u64).max(span.div_ceil(MAX_TRACK_POINTS as u64 - 1));
    let mut times: Vec<i64> =
        (0..).map(|index: u64| index * step).take_while(|offset| *offset < span).map(|offset| from_ms + offset as i64).collect();
    times.push(to_ms);
    Some(times)
}

fn empty_target_night() -> TargetNight {
    TargetNight {
        usable_ms: 0,
        spans: Vec::new(),
        best: None,
        mean_altitude: None,
        moon_separation: None,
        moon_up: 0.0,
    }
}

struct NightSample {
    unix_ms: i64,
    gst_deg: f64,
    sin_lst: f64,
    cos_lst: f64,
    moon_vec: [f64; 3],
}

/// Sonne, Mond und Sternzeit einer Nacht, einmal gerechnet und dann für beliebig viele Ziele benutzt.
pub struct NightSky {
    night: PlanNight,
    site: Site,
    site_trig: SiteTrig,
    mid_jd: f64,
    samples: Vec<NightSample>,
}

impl NightSky {
    /// `None` bei ungültigem Datum, oder wenn die Sonne in dieser Nacht nicht unter −12° sinkt.
    pub fn new(night: &str, site: Site) -> Option<NightSky> {
        let site = Site::new(site.latitude, site.longitude)?;
        let tw = twilight(night, site)?;
        let (kind, from_ms, to_ms) = dark_window(&tw)?;

        let site_trig = SiteTrig::from_site(site);
        let mid_ms = from_ms + (to_ms - from_ms) / 2;
        let mid_jd = julian_day(mid_ms);
        let (moon_illum, moon_waxing) = moon_illumination(mid_jd);

        let mut times = Vec::new();
        let mut t = from_ms;
        while t < to_ms {
            times.push(t);
            t = t.saturating_add(SAMPLE_STEP_MS);
        }
        times.push(to_ms);

        let mut samples = Vec::with_capacity(times.len());
        let mut moon_alts = Vec::with_capacity(times.len());
        for unix_ms in times {
            let jd = julian_day(unix_ms);
            let gst_deg = sidereal_time(jd);
            let (sin_lst, cos_lst) = (gst_deg + site.longitude).to_radians().sin_cos();

            let moon_geo = moon_position(jd);
            let moon_topo = moon_topocentric(&moon_geo, jd, site);
            let moon_trig = TargetTrig::from_equatorial(moon_topo);
            let moon_alt = horizontal_from_trig(moon_trig, sin_lst, cos_lst, site_trig).altitude;

            samples.push(NightSample {
                unix_ms,
                gst_deg,
                sin_lst,
                cos_lst,
                moon_vec: moon_trig.unit_vec(),
            });
            moon_alts.push((unix_ms, moon_alt));
        }

        let moon_up = moon_up_spans(&moon_alts);
        let plan = PlanNight {
            night: night.trim().to_string(),
            kind,
            from_ms,
            to_ms,
            twilight: tw,
            moon_illumination: moon_illum,
            moon_waxing,
            moon_up,
        };

        Some(NightSky { night: plan, site, site_trig, mid_jd, samples })
    }

    pub fn night(&self) -> &PlanNight {
        &self.night
    }

    fn gst_at(&self, unix_ms: i64) -> f64 {
        let last = self.samples.len() - 1;
        let s = if unix_ms <= self.night.from_ms {
            &self.samples[0]
        } else if unix_ms >= self.night.to_ms {
            &self.samples[last]
        } else {
            let idx = (((unix_ms - self.night.from_ms) / SAMPLE_STEP_MS) as usize).min(last - 1);
            &self.samples[idx]
        };
        s.gst_deg + (unix_ms - s.unix_ms) as f64 * SIDEREAL_DEG_PER_MS
    }

    fn horizontal_at(&self, unix_ms: i64, trig: TargetTrig) -> Horizontal {
        let lst_deg = normalize_degrees(self.gst_at(unix_ms) + self.site.longitude);
        let (sin_lst, cos_lst) = lst_deg.to_radians().sin_cos();
        horizontal_from_trig(trig, sin_lst, cos_lst, self.site_trig)
    }

    fn moon_vec_at(&self, unix_ms: i64) -> [f64; 3] {
        let last = self.samples.len() - 1;
        if unix_ms <= self.night.from_ms {
            return self.samples[0].moon_vec;
        }
        if unix_ms >= self.night.to_ms {
            return self.samples[last].moon_vec;
        }
        let idx = (((unix_ms - self.night.from_ms) / SAMPLE_STEP_MS) as usize).min(last - 1);
        let s0 = &self.samples[idx];
        let s1 = &self.samples[idx + 1];
        let dt = (s1.unix_ms - s0.unix_ms) as f64;
        if dt <= 0.0 {
            return s0.moon_vec;
        }
        let frac = ((unix_ms - s0.unix_ms) as f64 / dt).clamp(0.0, 1.0);
        [
            s0.moon_vec[0] + (s1.moon_vec[0] - s0.moon_vec[0]) * frac,
            s0.moon_vec[1] + (s1.moon_vec[1] - s0.moon_vec[1]) * frac,
            s0.moon_vec[2] + (s1.moon_vec[2] - s0.moon_vec[2]) * frac,
        ]
    }

    fn bisect_usable(
        &self,
        bounds: (i64, i64),
        rising: bool,
        trig: TargetTrig,
        usable: &impl Fn(f64, f64) -> bool,
    ) -> i64 {
        let (mut lo, mut hi) = bounds;
        while hi - lo >= 2_000 {
            let mid = lo + (hi - lo) / 2;
            let hor = self.horizontal_at(mid, trig);
            let ok = usable(hor.azimuth, hor.altitude);
            if rising == ok {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        lo + (hi - lo) / 2
    }

    fn refine_best(&self, span: Span, peak_t: i64, trig: TargetTrig) -> BestMoment {
        let mut lo = peak_t.saturating_sub(SAMPLE_STEP_MS).max(span.from_ms);
        let mut hi = peak_t.saturating_add(SAMPLE_STEP_MS).min(span.to_ms);

        while hi - lo > 4_000 {
            let third = (hi - lo) / 3;
            let m1 = lo + third;
            let m2 = hi - third;
            if self.horizontal_at(m1, trig).altitude < self.horizontal_at(m2, trig).altitude {
                lo = m1;
            } else {
                hi = m2;
            }
        }

        let mid = lo + (hi - lo) / 2;
        let mut best_t = peak_t;
        let mut best_hor = self.horizontal_at(peak_t, trig);
        for t in [lo, mid, hi] {
            let hor = self.horizontal_at(t, trig);
            if hor.altitude > best_hor.altitude {
                best_t = t;
                best_hor = hor;
            }
        }
        BestMoment { unix_ms: best_t, altitude: best_hor.altitude, azimuth: best_hor.azimuth }
    }

    /// Nutzbar ist die Zeit im dunklen Fenster, in der `usable(Azimut, Höhe)` gilt.
    pub fn evaluate(&self, target: Equatorial, usable: impl Fn(f64, f64) -> bool) -> TargetNight {
        if !is_valid_target(target) {
            return empty_target_night();
        }

        let target_date = precess_from_j2000(target, self.mid_jd);
        let trig = TargetTrig::from_equatorial(target_date);
        let target_vec = trig.unit_vec();

        let mut sample_alt = Vec::with_capacity(self.samples.len());
        let mut spans = Vec::new();

        let first = &self.samples[0];
        let hor0 = horizontal_from_trig(trig, first.sin_lst, first.cos_lst, self.site_trig);
        let mut prev_t = first.unix_ms;
        let mut prev_u = usable(hor0.azimuth, hor0.altitude);
        sample_alt.push(hor0.altitude);

        for s in &self.samples[1..] {
            let hor = horizontal_from_trig(trig, s.sin_lst, s.cos_lst, self.site_trig);
            let u = usable(hor.azimuth, hor.altitude);
            sample_alt.push(hor.altitude);

            match (prev_u, u) {
                (true, true) => push_span(&mut spans, prev_t, s.unix_ms),
                (false, true) => {
                    let cross = self.bisect_usable((prev_t, s.unix_ms), true, trig, &usable);
                    push_span(&mut spans, cross, s.unix_ms);
                }
                (true, false) => {
                    let cross = self.bisect_usable((prev_t, s.unix_ms), false, trig, &usable);
                    push_span(&mut spans, prev_t, cross);
                }
                (false, false) => {}
            }

            prev_t = s.unix_ms;
            prev_u = u;
        }

        let usable_ms: i64 = spans.iter().map(|s| s.to_ms - s.from_ms).sum();
        if usable_ms <= 0 {
            return empty_target_night();
        }

        let last = self.samples.len() - 1;
        let mut alt_integral = 0.0;
        let mut min_moon_sep = f64::INFINITY;
        let mut best: Option<BestMoment> = None;

        for &span in &spans {
            let alt_from = if span.from_ms == self.night.from_ms {
                sample_alt[0]
            } else {
                self.horizontal_at(span.from_ms, trig).altitude
            };
            let alt_to = if span.to_ms == self.night.to_ms {
                sample_alt[last]
            } else {
                self.horizontal_at(span.to_ms, trig).altitude
            };

            let mut prev_t = span.from_ms;
            let mut prev_alt = alt_from;
            let mut peak_t = span.from_ms;
            let mut peak_alt = alt_from;

            min_moon_sep = min_moon_sep.min(vec_angle_deg(self.moon_vec_at(span.from_ms), target_vec));

            let mut k = ((span.from_ms - self.night.from_ms) / SAMPLE_STEP_MS) as usize + 1;
            while k < self.samples.len() && self.samples[k].unix_ms < span.to_ms {
                let t = self.samples[k].unix_ms;
                let alt = sample_alt[k];
                alt_integral += 0.5 * (prev_alt + alt) * (t - prev_t) as f64;
                prev_t = t;
                prev_alt = alt;
                if alt > peak_alt {
                    peak_alt = alt;
                    peak_t = t;
                }
                min_moon_sep = min_moon_sep.min(vec_angle_deg(self.samples[k].moon_vec, target_vec));
                k += 1;
            }

            alt_integral += 0.5 * (prev_alt + alt_to) * (span.to_ms - prev_t) as f64;
            if alt_to > peak_alt {
                peak_t = span.to_ms;
            }
            min_moon_sep = min_moon_sep.min(vec_angle_deg(self.moon_vec_at(span.to_ms), target_vec));

            let candidate = self.refine_best(span, peak_t, trig);
            match best {
                Some(current) if candidate.altitude <= current.altitude => {}
                _ => best = Some(candidate),
            }
        }

        let mean_altitude = Some(alt_integral / usable_ms as f64);
        let moon_separation = if min_moon_sep.is_finite() { Some(min_moon_sep) } else { None };
        let moon_up = overlap_fraction(&spans, &self.night.moon_up, usable_ms);

        TargetNight { usable_ms, spans, best, mean_altitude, moon_separation, moon_up }
    }

    /// Bahn des Ziels, auch außerhalb des dunklen Fensters: ein Punkt alle `step_ms` ab `from_ms`, der letzte genau
    /// bei `to_ms`, höchstens 2.000 Punkte (dann größerer Abstand). Leer bei unsinnigen Zeiten oder Zielen.
    pub fn track(&self, target: Equatorial, from_ms: i64, to_ms: i64, step_ms: i64) -> Vec<TrackPoint> {
        if !is_valid_target(target) {
            return Vec::new();
        }
        let Some(times) = track_times(from_ms, to_ms, step_ms) else {
            return Vec::new();
        };
        let target_date = precess_from_j2000(target, self.mid_jd);
        let trig = TargetTrig::from_equatorial(target_date);
        times
            .into_iter()
            .map(|unix_ms| {
                let hor = self.horizontal_at(unix_ms, trig);
                TrackPoint { unix_ms, altitude: hor.altitude, azimuth: hor.azimuth }
            })
            .collect()
    }

    /// Dasselbe für den Mond (topozentrisch, frisch gerechnet).
    pub fn moon_track(&self, from_ms: i64, to_ms: i64, step_ms: i64) -> Vec<TrackPoint> {
        let Some(times) = track_times(from_ms, to_ms, step_ms) else {
            return Vec::new();
        };
        times
            .into_iter()
            .map(|unix_ms| {
                let jd = julian_day(unix_ms);
                let gst = sidereal_time(jd);
                let moon_geo = moon_position(jd);
                let moon_topo = moon_topocentric(&moon_geo, jd, self.site);
                let moon_trig = TargetTrig::from_equatorial(moon_topo);
                let (sin_lst, cos_lst) = (gst + self.site.longitude).to_radians().sin_cos();
                let hor = horizontal_from_trig(moon_trig, sin_lst, cos_lst, self.site_trig);
                TrackPoint { unix_ms, altitude: hor.altitude, azimuth: hor.azimuth }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use astro_night::parse_utc;

    fn site_50_10() -> Site {
        Site::new(50.0, 10.0).unwrap()
    }

    #[test]
    fn night_of_wechsel_und_jahreswechsel() {
        let site = site_50_10();
        // Länge 10° Ost: 12:00 mittlere Ortszeit ist 11:20 UTC.
        assert_eq!(night_of(parse_utc("2026-12-20T02:00:00Z").unwrap(), site), "2026-12-19");
        assert_eq!(night_of(parse_utc("2026-12-20T11:19:00Z").unwrap(), site), "2026-12-19");
        assert_eq!(night_of(parse_utc("2026-12-20T11:21:00Z").unwrap(), site), "2026-12-20");

        // Jahreswechsel.
        assert_eq!(night_of(parse_utc("2027-01-01T02:00:00Z").unwrap(), site), "2026-12-31");
        assert_eq!(night_of(parse_utc("2027-01-01T11:19:00Z").unwrap(), site), "2026-12-31");
        assert_eq!(night_of(parse_utc("2027-01-01T11:21:00Z").unwrap(), site), "2027-01-01");
    }

    #[test]
    fn night_sky_polartag_und_ungueltiges_datum() {
        let polar = Site::new(71.0, 10.0).unwrap();
        assert!(NightSky::new("2026-06-21", polar).is_none());

        let site = site_50_10();
        assert!(NightSky::new("2026-02-30", site).is_none());
        assert!(NightSky::new("ungueltig", site).is_none());
        assert!(NightSky::new("", site).is_none());
    }

    #[test]
    fn evaluate_bedingung_teilt_bahn_und_unsinnige_eingaben() {
        let sky = NightSky::new("2026-12-19", site_50_10()).unwrap();
        let m42 = Equatorial { ra: 83.822_1, dec: -5.391_1 };

        // Sperre genau im Süden (170° bis 190° unter 45°) schneidet M 42 (max. ~34,6°) in der Mitte.
        let res = sky.evaluate(m42, |az, alt| alt >= if (170.0..=190.0).contains(&az) { 45.0 } else { 20.0 });
        assert_eq!(res.spans.len(), 2);
        assert!(res.spans[0].from_ms < res.spans[0].to_ms);
        assert!(res.spans[0].to_ms < res.spans[1].from_ms);
        assert!(res.spans[1].from_ms < res.spans[1].to_ms);
        let span_sum: i64 = res.spans.iter().map(|s| s.to_ms - s.from_ms).sum();
        assert_eq!(res.usable_ms, span_sum);
        assert!(res.best.is_some());
        assert!(res.mean_altitude.is_some());
        assert!(res.moon_separation.is_some());
        assert!((0.0..=1.0).contains(&res.moon_up));

        // Unerfüllbare Bedingung ergibt nichts.
        let never = sky.evaluate(m42, |_, _| false);
        assert_eq!(never.usable_ms, 0);
        assert!(never.spans.is_empty());
        assert!(never.best.is_none());
        assert!(never.mean_altitude.is_none());
        assert!(never.moon_separation.is_none());
        assert!(never.moon_up.abs() < 1e-12);

        // NaN und Deklination außerhalb ±90° ergeben nichts ohne Panik.
        for target in [
            Equatorial { ra: f64::NAN, dec: 10.0 },
            Equatorial { ra: 83.0, dec: f64::NAN },
            Equatorial { ra: 83.0, dec: 95.0 },
            Equatorial { ra: 83.0, dec: -95.0 },
        ] {
            let r = sky.evaluate(target, |_, alt| alt >= 20.0);
            assert_eq!(r.usable_ms, 0);
            assert!(r.spans.is_empty());
            assert!(r.best.is_none());
        }
    }

    #[test]
    fn track_und_moon_track_grenzen() {
        let sky = NightSky::new("2026-12-19", site_50_10()).unwrap();
        let m42 = Equatorial { ra: 83.822_1, dec: -5.391_1 };
        let from = sky.night().from_ms;
        let to = sky.night().to_ms;

        let pts = sky.track(m42, from, to, SAMPLE_STEP_MS);
        assert!(pts.len() >= 2);
        assert_eq!(pts.first().unwrap().unix_ms, from);
        assert_eq!(pts.last().unwrap().unix_ms, to);
        for w in pts.windows(2) {
            let dt = w[1].unix_ms - w[0].unix_ms;
            assert!(dt > 0 && dt <= SAMPLE_STEP_MS);
        }
        for (index, point) in pts[..pts.len() - 1].iter().enumerate() {
            assert_eq!(point.unix_ms, from + index as i64 * SAMPLE_STEP_MS, "Punkt {index} liegt neben dem Raster");
        }

        // Einzelpunkt.
        let single = sky.track(m42, from, from, 60_000);
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].unix_ms, from);
        let moon_single = sky.moon_track(from, from, 60_000);
        assert_eq!(moon_single.len(), 1);
        assert_eq!(moon_single[0].unix_ms, from);

        // Begrenzung auf 2.000 Punkte.
        let capped = sky.track(m42, from, from + 3_600_000, 1_000);
        assert_eq!(capped.len(), MAX_TRACK_POINTS);
        assert_eq!(capped.first().unwrap().unix_ms, from);
        assert_eq!(capped.last().unwrap().unix_ms, from + 3_600_000);
        assert!(capped.windows(2).all(|w| w[0].unix_ms < w[1].unix_ms));

        let moon_capped = sky.moon_track(from, from + 3_600_000, 1_000);
        assert_eq!(moon_capped.len(), MAX_TRACK_POINTS);
        assert_eq!(moon_capped.first().unwrap().unix_ms, from);
        assert_eq!(moon_capped.last().unwrap().unix_ms, from + 3_600_000);

        // Unsinnige Ziele und Zeiten ergeben leer.
        assert!(sky.track(Equatorial { ra: f64::NAN, dec: 0.0 }, from, to, 60_000).is_empty());
        assert!(sky.track(Equatorial { ra: 0.0, dec: 95.0 }, from, to, 60_000).is_empty());
        assert!(sky.track(m42, to, from, 60_000).is_empty());
        assert!(sky.track(m42, from, to, 0).is_empty());
        assert!(sky.track(m42, from, to, -1_000).is_empty());
        assert!(sky.track(m42, i64::MIN, i64::MAX, 1_000).is_empty());
        assert!(sky.moon_track(to, from, 60_000).is_empty());
        assert!(sky.moon_track(from, to, 0).is_empty());
        assert!(sky.moon_track(i64::MIN, i64::MAX, 1_000).is_empty());
    }
}
