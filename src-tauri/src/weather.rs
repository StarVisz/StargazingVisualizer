//! Bewölkung für die Planung, von Open-Meteo (CC BY 4.0, nur nicht-kommerziell frei, Link zur Quelle ist Pflicht).
//!
//! Einzige Stelle der App, die etwas über den Standort ins Netz gibt: Breite und Länge, auf 0,1° gerundet, und nur,
//! wenn der Nutzer das Wetter eingeschaltet hat. Open-Meteo bewahrt Anfragen samt Koordinaten 90 Tage auf.

use crate::error::AppError;
use astro_night::Site;
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

const FORECAST_URL: &str = "https://api.open-meteo.com/v1/forecast";
/// Dieselbe Vorhersage in vielen Varianten (Ensemble): ICON des DWD mit 40 Varianten bis 7,5 Tage und ECMWF mit 51 bis
/// 15 Tage. Aus ihrer Streuung folgt, wie sicher klarer Himmel ist.
const ENSEMBLE_URL: &str = "https://ensemble-api.open-meteo.com/v1/ensemble";
const ENSEMBLE_MODELS: [&str; 2] = ["dwd_icon_seamless_eps", "ecmwf_ifs025_ensemble"];
const WEBSITE: &str = "https://open-meteo.com/";
const HOURLY_FIELDS: &str = "cloud_cover,cloud_cover_low,cloud_cover_mid,cloud_cover_high,temperature_2m,dew_point_2m,wind_speed_10m,precipitation_probability";
/// So lange gilt eine Vorhersage, bevor die App neu fragt.
const FRESH_MS: i64 = 60 * 60 * 1_000;
/// Ohne Ensemble-Werte gilt die Vorhersage nur so lange, damit ein kurzer Aussetzer nicht eine Stunde nachwirkt.
const PARTIAL_FRESH_MS: i64 = 10 * 60 * 1_000;
/// Obergrenze gegen fehlerhafte oder übergroße Antworten (8 Tage sind 192 Stunden).
const MAX_HOURS: usize = 1_000;
/// Bis zu dieser Bewölkung zählt ein Abschnitt als klar.
const CLEAR_CLOUD_MAX: f64 = 25.0;
/// Ab dieser Wahrscheinlichkeit für klaren Himmel gehört ein Zeitpunkt zu einem klaren Fenster.
const CLEAR_CHANCE_MIN: f64 = 0.4;
/// Kürzere klare Fenster lohnen den Aufbau nicht.
const MIN_CLEAR_MS: i64 = 60 * 60 * 1_000;
/// Kürzere Lücken trennen zwei Fenster nicht, denn die Vorhersage kennt nur volle Stunden.
const MAX_GAP_MS: i64 = 45 * 60 * 1_000;
/// Größter erlaubter Abstand zweier Zeitpunkte, zwischen denen geradlinig gerechnet wird.
const MAX_STEP_MS: i64 = 90 * 60 * 1_000;

/// Öffnet die Seite des Wetterdienstes im Browser. Seine Lizenz verlangt einen Verweis neben den Daten.
#[tauri::command]
pub fn open_weather_source(app: tauri::AppHandle) -> Result<(), AppError> {
    use tauri_plugin_opener::OpenerExt;
    app.opener().open_url(WEBSITE, None::<&str>).map_err(|error| AppError::message(error.to_string()))
}

/// Eine Stunde der Vorhersage. Fehlt ein Wert, ist er `None`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WeatherHour {
    pub unix_ms: i64,
    /// Bewölkung in Prozent: gesamt, tief (bis 3 km), mittel (3 bis 8 km), hoch (ab 8 km).
    pub clouds: Option<f64>,
    pub clouds_low: Option<f64>,
    pub clouds_mid: Option<f64>,
    pub clouds_high: Option<f64>,
    /// Grad Celsius.
    pub temperature: Option<f64>,
    pub dew_point: Option<f64>,
    /// Kilometer je Stunde in 10 m Höhe.
    pub wind: Option<f64>,
    /// Prozent.
    pub rain_probability: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Forecast {
    pub fetched_ms: i64,
    /// Aufsteigend, eine Stunde Abstand.
    pub hours: Vec<WeatherHour>,
    /// Wie wahrscheinlich es klar ist, aufsteigend. Leer, wenn sich nur die einfache Vorhersage laden ließ.
    pub chances: Vec<ChanceHour>,
}

/// Anteil der Vorhersage-Varianten mit höchstens [`CLEAR_CLOUD_MAX`] Bewölkung zu einem Zeitpunkt.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChanceHour {
    pub unix_ms: i64,
    /// 0 bis 1
    pub chance: f64,
}

/// Zusammenhängende Zeit, in der es wahrscheinlich klar ist.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClearSpan {
    pub from_ms: i64,
    pub to_ms: i64,
    /// Mittlere Wahrscheinlichkeit (0 bis 1). `None`: Die Zeit stammt aus der einfachen Vorhersage.
    pub chance: Option<f64>,
}

/// Bewölkung in einem dunklen Fenster.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NightClouds {
    /// Zeitlich gewichtetes Mittel der Gesamtbewölkung in Prozent.
    pub mean: f64,
    /// Zeit mit höchstens 25 % Bewölkung.
    pub clear_ms: i64,
}

/// Letzte Vorhersage, nur im Arbeitsspeicher. Der Schlüssel ist der gerundete Ort.
#[derive(Default)]
pub struct WeatherCache(Mutex<Option<(String, Forecast)>>);

impl WeatherCache {
    fn get(&self, key: &str, now_ms: i64) -> Option<Forecast> {
        let guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (cached_key, forecast) = guard.as_ref()?;
        (cached_key == key && is_fresh(forecast, now_ms)).then(|| forecast.clone())
    }

    fn store(&self, key: String, forecast: Forecast) {
        let mut guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        *guard = Some((key, forecast));
    }
}

/// Adresse der Anfrage. Enthält den Ort nur auf eine Nachkommastelle gerundet. Der Vortag gehört dazu: Die Vorhersage
/// beginnt um 0 Uhr UTC, und nachts um zwei fehlte sonst der Abend der laufenden Nacht und mit ihm jede Aussage zu ihr.
pub fn forecast_url(site: Site) -> String {
    let (lat, lon) = rounded_coords(site);
    format!(
        "{FORECAST_URL}?latitude={lat}&longitude={lon}&hourly={HOURLY_FIELDS}&forecast_days=8&past_days=1&timeformat=unixtime&timezone=GMT"
    )
}

/// Liest die Antwort von Open-Meteo. Fehlerantworten (`{"error":true,"reason":…}`) und unlesbare Antworten: `Err`
/// mit deutscher Meldung ohne Ort und ohne Adresse.
pub fn parse_forecast(body: &[u8], fetched_ms: i64) -> Result<Forecast, AppError> {
    let (hourly, times) = parse_hourly(body)?;

    let clouds = series(&hourly, "cloud_cover");
    let clouds_low = series(&hourly, "cloud_cover_low");
    let clouds_mid = series(&hourly, "cloud_cover_mid");
    let clouds_high = series(&hourly, "cloud_cover_high");
    let temperature = series(&hourly, "temperature_2m");
    let dew_point = series(&hourly, "dew_point_2m");
    let wind = series(&hourly, "wind_speed_10m");
    let rain_probability = series(&hourly, "precipitation_probability");

    let mut hours = Vec::with_capacity(times.len());
    for (index, unix_ms) in times.into_iter().enumerate() {
        hours.push(WeatherHour {
            unix_ms,
            clouds: percent_at(clouds, index),
            clouds_low: percent_at(clouds_low, index),
            clouds_mid: percent_at(clouds_mid, index),
            clouds_high: percent_at(clouds_high, index),
            temperature: value_at(temperature, index),
            dew_point: value_at(dew_point, index),
            wind: value_at(wind, index),
            rain_probability: percent_at(rain_probability, index),
        });
    }

    hours.sort_by_key(|hour| hour.unix_ms);
    hours.dedup_by_key(|hour| hour.unix_ms);

    Ok(Forecast { fetched_ms, hours, chances: Vec::new() })
}

/// Bewölkung zwischen zwei Zeitpunkten. `None`, wenn die Vorhersage das Fenster nicht vollständig abdeckt oder Werte
/// der Gesamtbewölkung darin fehlen.
pub fn night_clouds(forecast: &Forecast, from_ms: i64, to_ms: i64) -> Option<NightClouds> {
    if from_ms >= to_ms {
        return None;
    }
    let hours = &forecast.hours;
    if hours.len() < 2 || hours.first()?.unix_ms > from_ms || hours.last()?.unix_ms < to_ms {
        return None;
    }
    if hours.windows(2).any(|pair| pair[0].unix_ms >= pair[1].unix_ms) {
        return None;
    }

    let mut weighted_sum = 0.0;
    let mut clear_total = 0.0;

    for pair in hours.windows(2) {
        let t0 = pair[0].unix_ms;
        let t1 = pair[1].unix_ms;
        let a = t0.max(from_ms);
        let b = t1.min(to_ms);
        if a >= b {
            continue;
        }
        let y0 = pair[0].clouds.filter(|value| value.is_finite())?.clamp(0.0, 100.0);
        let y1 = pair[1].clouds.filter(|value| value.is_finite())?.clamp(0.0, 100.0);

        let seg_dt = (t1 as i128 - t0 as i128) as f64;
        let dt = (b as i128 - a as i128) as f64;
        let ya = if a == t0 {
            y0
        } else {
            y0 + (y1 - y0) * ((a as i128 - t0 as i128) as f64 / seg_dt)
        };
        let yb = if b == t1 {
            y1
        } else {
            y0 + (y1 - y0) * ((b as i128 - t0 as i128) as f64 / seg_dt)
        };

        weighted_sum += 0.5 * (ya + yb) * dt;
        clear_total += clear_duration(ya, yb, dt);
    }

    let window_ms = to_ms as i128 - from_ms as i128;
    let mean = (weighted_sum / window_ms as f64).clamp(0.0, 100.0);
    let clear_clamped = clear_total.round().clamp(0.0, window_ms as f64) as i128;
    let clear_ms = i64::try_from(clear_clamped).unwrap_or(i64::MAX);
    Some(NightClouds { mean, clear_ms })
}

/// Adresse der Ensemble-Anfrage. Enthält den Ort wie [`forecast_url`] nur auf eine Nachkommastelle gerundet.
pub fn ensemble_url(site: Site) -> String {
    let (lat, lon) = rounded_coords(site);
    let models = ENSEMBLE_MODELS.join(",");
    format!(
        "{ENSEMBLE_URL}?latitude={lat}&longitude={lon}&hourly=cloud_cover&forecast_days=8&past_days=1&timeformat=unixtime&timezone=GMT&models={models}"
    )
}

/// Liest die Antwort des Ensembles. Jede Reihe `cloud_cover…` ist eine Variante, die Endung nennt das Modell. Je Modell
/// zählt der Anteil klarer Varianten, der Wert der Stunde ist das Mittel der Modelle, die dort Werte haben.
pub fn parse_ensemble(body: &[u8]) -> Result<Vec<ChanceHour>, AppError> {
    let (hourly, times) = parse_hourly(body)?;

    let mut models: BTreeMap<&str, Vec<&[Value]>> = BTreeMap::new();
    for (key, value) in &hourly {
        let Some(model) = ensemble_model(key) else {
            continue;
        };
        let Some(values) = value.as_array() else {
            continue;
        };
        models.entry(model).or_default().push(values.as_slice());
    }
    if models.is_empty() {
        return Err(AppError::message("Wetterdaten enthalten keine Ensemble-Werte"));
    }

    let mut chances = Vec::with_capacity(times.len());
    for (index, unix_ms) in times.into_iter().enumerate() {
        let mut model_sum = 0.0;
        let mut model_count = 0usize;

        for members in models.values() {
            let needed = members.len().div_ceil(2);
            let mut valid = 0usize;
            let mut clear = 0usize;
            for member in members {
                if let Some(cloud) = value_at(Some(*member), index) {
                    valid += 1;
                    if cloud <= CLEAR_CLOUD_MAX {
                        clear += 1;
                    }
                }
            }
            if valid >= needed {
                model_sum += clear as f64 / valid as f64;
                model_count += 1;
            }
        }

        if model_count > 0 {
            let chance = (model_sum / model_count as f64).clamp(0.0, 1.0);
            chances.push(ChanceHour { unix_ms, chance });
        }
    }

    if chances.is_empty() {
        return Err(AppError::message("Wetterdaten enthalten keine Ensemble-Werte"));
    }

    chances.sort_by_key(|hour| hour.unix_ms);
    chances.dedup_by_key(|hour| hour.unix_ms);
    Ok(chances)
}

/// Klare Fenster zwischen zwei Zeitpunkten, aufsteigend. `None`, wenn die Vorhersage das Fenster nicht vollständig
/// abdeckt. Mit Ensemble nach [`CLEAR_CHANCE_MIN`], sonst nach [`CLEAR_CLOUD_MAX`] aus der einfachen Vorhersage.
pub fn clear_spans(forecast: &Forecast, from_ms: i64, to_ms: i64) -> Option<Vec<ClearSpan>> {
    if from_ms >= to_ms {
        return None;
    }
    if let Some(segments) = collect_segments(
        &forecast.chances,
        from_ms,
        to_ms,
        |hour| hour.unix_ms,
        |hour| hour.chance.is_finite().then(|| hour.chance.clamp(0.0, 1.0)),
    ) {
        return Some(build_clear_spans(&segments, from_ms, to_ms, CLEAR_CHANCE_MIN, true));
    }
    let segments = collect_segments(
        &forecast.hours,
        from_ms,
        to_ms,
        |hour| hour.unix_ms,
        |hour| hour.clouds.filter(|value| value.is_finite()).map(|value| value.clamp(0.0, 100.0)),
    )?;
    Some(build_clear_spans(&segments, from_ms, to_ms, CLEAR_CLOUD_MAX, false))
}

/// Vorhersage für einen Standort: `None`, wenn das Wetter ausgeschaltet ist, dann wird `fetch` nie aufgerufen.
/// Sonst aus dem Speicher, wenn sie frisch ist ([`FRESH_MS`] mit Ensemble, [`PARTIAL_FRESH_MS`] ohne) und zum selben
/// gerundeten Ort gehört, sonst über `fetch(adresse)` (erst einfache Vorhersage, dann Ensemble). Scheitert nur das
/// Ensemble, gilt die einfache Vorhersage trotzdem ohne Fehler. Nach einem Fehler der einfachen Vorhersage bleibt die
/// letzte Vorhersage im Speicher stehen, der Fehler geht trotzdem zurück.
pub async fn load<F, Fut>(
    enabled: bool,
    site: Site,
    cache: &WeatherCache,
    now_ms: i64,
    fetch: F,
) -> Result<Option<Forecast>, AppError>
where
    F: Fn(String) -> Fut,
    Fut: Future<Output = Result<Vec<u8>, AppError>>,
{
    if !enabled {
        return Ok(None);
    }
    let key = cache_key(site);
    if let Some(cached) = cache.get(&key, now_ms) {
        return Ok(Some(cached));
    }
    let body = fetch(forecast_url(site)).await?;
    let mut forecast = parse_forecast(&body, now_ms)?;
    if let Ok(chances) = fetch(ensemble_url(site)).await.and_then(|bytes| parse_ensemble(&bytes)) {
        forecast.chances = chances;
    }
    cache.store(key, forecast.clone());
    Ok(Some(forecast))
}

struct Segment {
    t0: i64,
    y0: f64,
    t1: i64,
    y1: f64,
}

fn parse_hourly(body: &[u8]) -> Result<(Map<String, Value>, Vec<i64>), AppError> {
    let root: Value = serde_json::from_slice(body)
        .map_err(|_| AppError::message("Wetterdaten von Open-Meteo sind nicht lesbar"))?;
    let Value::Object(mut obj) = root else {
        return Err(AppError::message("Wetterdaten von Open-Meteo sind nicht lesbar"));
    };
    if obj.get("error").and_then(Value::as_bool) == Some(true) {
        return Err(AppError::message("Open-Meteo hat die Anfrage abgelehnt"));
    }
    let Some(Value::Object(hourly)) = obj.remove("hourly") else {
        return Err(AppError::message("Wetterdaten enthalten keine stündlichen Werte"));
    };
    let Some(raw_times) = hourly.get("time").and_then(Value::as_array) else {
        return Err(AppError::message("Wetterdaten enthalten keine Zeitangaben"));
    };
    if raw_times.is_empty() {
        return Err(AppError::message("Wetterdaten enthalten keine Zeitangaben"));
    }
    if raw_times.len() > MAX_HOURS {
        return Err(AppError::message("Wetterdaten enthalten zu viele Stunden"));
    }
    let mut times = Vec::with_capacity(raw_times.len());
    for raw_time in raw_times {
        let Some(unix_ms) = raw_time.as_i64().and_then(|secs| secs.checked_mul(1_000)) else {
            return Err(AppError::message("Wetterdaten enthalten eine ungültige Zeitangabe"));
        };
        times.push(unix_ms);
    }
    Ok((hourly, times))
}

fn is_member_tag(part: &str) -> bool {
    part.strip_prefix("member")
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
}

fn ensemble_model(key: &str) -> Option<&str> {
    let rest = key.strip_prefix("cloud_cover")?;
    if rest.is_empty() {
        return Some("");
    }
    let rest = rest.strip_prefix('_')?;
    if rest.is_empty() {
        return None;
    }
    let (first, tail) = match rest.split_once('_') {
        Some((head, tail)) => (head, Some(tail)),
        None => (rest, None),
    };
    // `cloud_cover_low/mid/high` sind Wolkenschichten, keine Modellnamen.
    if matches!(first, "low" | "mid" | "high") {
        return None;
    }
    if is_member_tag(first) {
        return match tail {
            Some(model) if !model.is_empty() => Some(model),
            Some(_) => None,
            None => Some(""),
        };
    }
    Some(rest)
}

fn collect_segments<T>(
    points: &[T],
    from_ms: i64,
    to_ms: i64,
    time_of: impl Fn(&T) -> i64,
    value_of: impl Fn(&T) -> Option<f64>,
) -> Option<Vec<Segment>> {
    if points.len() < 2 || time_of(points.first()?) > from_ms || time_of(points.last()?) < to_ms {
        return None;
    }
    if points.windows(2).any(|pair| time_of(&pair[0]) >= time_of(&pair[1])) {
        return None;
    }
    let mut segments = Vec::new();
    for pair in points.windows(2) {
        let t0 = time_of(&pair[0]);
        let t1 = time_of(&pair[1]);
        if t1 <= from_ms || t0 >= to_ms {
            continue;
        }
        if i128::from(t1) - i128::from(t0) > i128::from(MAX_STEP_MS) {
            return None;
        }
        let y0 = value_of(&pair[0])?;
        let y1 = value_of(&pair[1])?;
        segments.push(Segment { t0, y0, t1, y1 });
    }
    (!segments.is_empty()).then_some(segments)
}

fn build_clear_spans(
    segments: &[Segment],
    from_ms: i64,
    to_ms: i64,
    threshold: f64,
    clear_above: bool,
) -> Vec<ClearSpan> {
    let mut merged: Vec<(i64, i64)> = Vec::new();
    for seg in segments {
        let a = seg.t0.max(from_ms);
        let b = seg.t1.min(to_ms);
        if a >= b {
            continue;
        }
        let Some((start, end)) = clear_part(seg, a, b, threshold, clear_above) else {
            continue;
        };
        match merged.last_mut() {
            Some((_, last_end)) if i128::from(start) - i128::from(*last_end) < i128::from(MAX_GAP_MS) => {
                *last_end = (*last_end).max(end);
            }
            _ => merged.push((start, end)),
        }
    }

    merged
        .into_iter()
        .filter(|&(start, end)| i128::from(end) - i128::from(start) >= i128::from(MIN_CLEAR_MS))
        .map(|(start, end)| ClearSpan {
            from_ms: start,
            to_ms: end,
            chance: clear_above.then(|| segment_mean(segments, start, end)),
        })
        .collect()
}

fn clear_part(seg: &Segment, a: i64, b: i64, threshold: f64, clear_above: bool) -> Option<(i64, i64)> {
    let ya = interpolate(seg, a);
    let yb = interpolate(seg, b);
    let clear_a = if clear_above { ya >= threshold } else { ya <= threshold };
    let clear_b = if clear_above { yb >= threshold } else { yb <= threshold };

    let (start, end) = match (clear_a, clear_b) {
        (true, true) => (a, b),
        (false, false) => return None,
        (true, false) => (a, crossing_ms(seg, a, b, threshold)),
        (false, true) => (crossing_ms(seg, a, b, threshold), b),
    };
    (start < end).then_some((start, end))
}

fn crossing_ms(seg: &Segment, a: i64, b: i64, threshold: f64) -> i64 {
    let seg_dt = (i128::from(seg.t1) - i128::from(seg.t0)) as f64;
    let frac = ((threshold - seg.y0) / (seg.y1 - seg.y0)).clamp(0.0, 1.0);
    let offset = (seg_dt * frac).round() as i128;
    (i128::from(seg.t0) + offset).clamp(i128::from(a), i128::from(b)) as i64
}

fn interpolate(seg: &Segment, t: i64) -> f64 {
    if t == seg.t0 {
        seg.y0
    } else if t == seg.t1 {
        seg.y1
    } else {
        let seg_dt = (i128::from(seg.t1) - i128::from(seg.t0)) as f64;
        seg.y0 + (seg.y1 - seg.y0) * ((i128::from(t) - i128::from(seg.t0)) as f64 / seg_dt)
    }
}

fn segment_mean(segments: &[Segment], span_from: i64, span_to: i64) -> f64 {
    let mut weighted_sum = 0.0;
    for seg in segments {
        let a = seg.t0.max(span_from);
        let b = seg.t1.min(span_to);
        if a >= b {
            continue;
        }
        let ya = interpolate(seg, a);
        let yb = interpolate(seg, b);
        let dt = (i128::from(b) - i128::from(a)) as f64;
        weighted_sum += 0.5 * (ya + yb) * dt;
    }
    let total_dt = (i128::from(span_to) - i128::from(span_from)) as f64;
    (weighted_sum / total_dt).clamp(0.0, 1.0)
}

/// Rundet auf 0,1° und schreibt genau eine Nachkommastelle, nie `-0.0`.
fn format_tenth(deg: f64) -> String {
    let tenths = (deg * 10.0).round() as i64;
    let sign = if tenths < 0 { "-" } else { "" };
    let abs = tenths.unsigned_abs();
    format!("{sign}{}.{}", abs / 10, abs % 10)
}

fn rounded_coords(site: Site) -> (String, String) {
    (format_tenth(site.latitude), format_tenth(site.longitude))
}

fn cache_key(site: Site) -> String {
    let (lat, lon) = rounded_coords(site);
    format!("{lat},{lon}")
}

fn is_fresh(forecast: &Forecast, now_ms: i64) -> bool {
    let limit = if forecast.chances.is_empty() { PARTIAL_FRESH_MS } else { FRESH_MS };
    now_ms.checked_sub(forecast.fetched_ms).is_some_and(|age| (0..limit).contains(&age))
}

fn series<'a>(hourly: &'a Map<String, Value>, key: &str) -> Option<&'a [Value]> {
    hourly.get(key).and_then(Value::as_array).map(Vec::as_slice)
}

fn value_at(values: Option<&[Value]>, index: usize) -> Option<f64> {
    values?.get(index)?.as_f64().filter(|value| value.is_finite())
}

fn percent_at(values: Option<&[Value]>, index: usize) -> Option<f64> {
    value_at(values, index).map(|value| value.clamp(0.0, 100.0))
}

/// Anteil von `dt`, in dem eine Gerade von `ya` nach `yb` höchstens [`CLEAR_CLOUD_MAX`] beträgt.
fn clear_duration(ya: f64, yb: f64, dt: f64) -> f64 {
    if ya <= CLEAR_CLOUD_MAX && yb <= CLEAR_CLOUD_MAX {
        dt
    } else if ya > CLEAR_CLOUD_MAX && yb > CLEAR_CLOUD_MAX {
        0.0
    } else if ya <= CLEAR_CLOUD_MAX {
        dt * ((CLEAR_CLOUD_MAX - ya) / (yb - ya)).clamp(0.0, 1.0)
    } else {
        dt * ((CLEAR_CLOUD_MAX - yb) / (ya - yb)).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const HOUR_MS: i64 = 60 * 60 * 1_000;
    const MIN_MS: i64 = 60 * 1_000;

    fn sample_body(cloud_a: f64, cloud_b: f64) -> Vec<u8> {
        json!({
            "latitude": 50.0,
            "longitude": 10.0,
            "utc_offset_seconds": 0,
            "timezone": "GMT",
            "hourly": {
                "time": [1_797_638_400, 1_797_642_000],
                "cloud_cover": [cloud_a, cloud_b]
            }
        })
        .to_string()
        .into_bytes()
    }

    fn make_hour(unix_ms: i64, clouds: Option<f64>) -> WeatherHour {
        WeatherHour {
            unix_ms,
            clouds,
            clouds_low: None,
            clouds_mid: None,
            clouds_high: None,
            temperature: None,
            dew_point: None,
            wind: None,
            rain_probability: None,
        }
    }

    fn make_chance(unix_ms: i64, chance: f64) -> ChanceHour {
        ChanceHour { unix_ms, chance }
    }

    fn forecast_with(hours: Vec<WeatherHour>, chances: Vec<ChanceHour>) -> Forecast {
        Forecast { fetched_ms: 0, hours, chances }
    }

    fn query_value<'a>(url: &'a str, key: &str) -> &'a str {
        let prefix = format!("{key}=");
        let (_, rest) = url.split_once(&prefix).expect("Parameter in Adresse");
        rest.split('&').next().unwrap_or(rest)
    }

    fn has_exact_one_decimal(value: &str) -> bool {
        if value == "-0.0" {
            return false;
        }
        let unsigned = value.strip_prefix('-').unwrap_or(value);
        let Some((whole, frac)) = unsigned.split_once('.') else {
            return false;
        };
        !whole.is_empty()
            && whole.bytes().all(|byte| byte.is_ascii_digit())
            && frac.len() == 1
            && frac.bytes().all(|byte| byte.is_ascii_digit())
    }

    #[test]
    fn forecast_url_rounds_to_one_decimal_without_leaking_exact_site() {
        let site = Site::new(50.0499, 9.9501).unwrap();
        let url = forecast_url(site);
        assert_eq!(
            url,
            "https://api.open-meteo.com/v1/forecast?latitude=50.0&longitude=10.0\
             &hourly=cloud_cover,cloud_cover_low,cloud_cover_mid,cloud_cover_high,\
             temperature_2m,dew_point_2m,wind_speed_10m,precipitation_probability\
             &forecast_days=8&past_days=1&timeformat=unixtime&timezone=GMT"
        );
        for leaked in ["50.04", "0499", "499", "9.95", "9501", "501"] {
            assert!(!url.contains(leaked), "genaue Ziffernfolge {leaked} in {url}");
        }

        let near_zero = forecast_url(Site::new(-0.04, 0.04).unwrap());
        assert_eq!(query_value(&near_zero, "latitude"), "0.0");
        assert_eq!(query_value(&near_zero, "longitude"), "0.0");
        assert!(!near_zero.contains("-0.0"));

        let neg_zero = forecast_url(Site::new(-0.0, -0.049).unwrap());
        assert_eq!(query_value(&neg_zero, "latitude"), "0.0");
        assert_eq!(query_value(&neg_zero, "longitude"), "0.0");
        assert!(!neg_zero.contains("-0.0"));

        let lat_bases = [-90.0, -50.0, -0.1, 0.0, 0.1, 50.0, 90.0];
        let lon_bases = [-180.0, -10.0, -0.1, 0.0, 0.1, 10.0, 180.0];
        let offsets = [-0.0499, -0.04, 0.0, 0.04, 0.0501];
        for lat_base in lat_bases {
            for lat_off in offsets {
                let lat = lat_base + lat_off;
                for lon_base in lon_bases {
                    for lon_off in offsets {
                        let lon = lon_base + lon_off;
                        let Some(point) = Site::new(lat, lon) else { continue };
                        let generated = forecast_url(point);
                        let lat_param = query_value(&generated, "latitude");
                        let lon_param = query_value(&generated, "longitude");
                        assert!(has_exact_one_decimal(lat_param), "latitude={lat_param}");
                        assert!(has_exact_one_decimal(lon_param), "longitude={lon_param}");
                        let parsed_lat: f64 = lat_param.parse().unwrap();
                        let parsed_lon: f64 = lon_param.parse().unwrap();
                        assert!((parsed_lat - lat).abs() <= 0.050_001);
                        assert!((parsed_lon - lon).abs() <= 0.050_001);
                    }
                }
            }
        }
    }

    #[test]
    fn disabled_weather_never_fetches_even_with_filled_cache() {
        let cache = WeatherCache::default();
        let site = Site::new(50.0, 10.0).unwrap();
        let calls = AtomicUsize::new(0);

        let initial = tauri::async_runtime::block_on(load(false, site, &cache, 10_000, |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            async { Ok(sample_body(10.0, 20.0)) }
        }))
        .unwrap();
        assert!(initial.is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        // Speicher füllen, dann wieder ausschalten.
        let loaded = tauri::async_runtime::block_on(load(true, site, &cache, 10_000, |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            async { Ok(sample_body(10.0, 20.0)) }
        }))
        .unwrap();
        assert!(loaded.is_some());
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        let disabled_fresh = tauri::async_runtime::block_on(load(false, site, &cache, 10_000, |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            async { Ok(sample_body(90.0, 90.0)) }
        }))
        .unwrap();
        assert!(disabled_fresh.is_none());

        let disabled_stale = tauri::async_runtime::block_on(load(
            false,
            Site::new(50.2, 10.2).unwrap(),
            &cache,
            10_000 + FRESH_MS + 1,
            |_| {
                calls.fetch_add(1, Ordering::SeqCst);
                async { Ok(sample_body(90.0, 90.0)) }
            },
        ))
        .unwrap();
        assert!(disabled_stale.is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn enabled_weather_caches_per_rounded_site_and_expires_after_one_hour() {
        let cache = WeatherCache::default();
        let site = Site::new(50.02, 10.03).unwrap();
        let same_rounded = Site::new(50.049, 9.951).unwrap();
        let other_rounded = Site::new(50.1, 10.0).unwrap();
        let calls = AtomicUsize::new(0);
        let urls = Mutex::new(Vec::new());

        let first = tauri::async_runtime::block_on(load(true, site, &cache, 1_000_000, |url| {
            calls.fetch_add(1, Ordering::SeqCst);
            urls.lock().unwrap().push(url);
            async { Ok(sample_body(15.0, 25.0)) }
        }))
        .unwrap()
        .unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(first.fetched_ms, 1_000_000);
        assert!(!first.chances.is_empty());
        assert_eq!(urls.lock().unwrap().as_slice(), [forecast_url(site), ensemble_url(site)].as_slice());

        // Innerhalb einer Stunde: kein neuer Abruf.
        let cached = tauri::async_runtime::block_on(load(true, site, &cache, 1_000_000 + FRESH_MS - 1, |url| {
            calls.fetch_add(1, Ordering::SeqCst);
            urls.lock().unwrap().push(url);
            async { Ok(sample_body(99.0, 99.0)) }
        }))
        .unwrap()
        .unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(cached, first);

        // Anderer genauer Ort mit gleicher Rundung: ebenfalls aus dem Speicher.
        let same = tauri::async_runtime::block_on(load(true, same_rounded, &cache, 1_000_000 + 30 * MIN_MS, |url| {
            calls.fetch_add(1, Ordering::SeqCst);
            urls.lock().unwrap().push(url);
            async { Ok(sample_body(99.0, 99.0)) }
        }))
        .unwrap()
        .unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(same, first);

        // Nach genau einer Stunde: erneuter Abruf.
        let refreshed = tauri::async_runtime::block_on(load(true, site, &cache, 1_000_000 + FRESH_MS, |url| {
            calls.fetch_add(1, Ordering::SeqCst);
            urls.lock().unwrap().push(url);
            async { Ok(sample_body(40.0, 50.0)) }
        }))
        .unwrap()
        .unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 4);
        assert_eq!(refreshed.fetched_ms, 1_000_000 + FRESH_MS);
        assert_eq!(refreshed.hours[0].clouds, Some(40.0));
        assert_eq!(&urls.lock().unwrap()[2..], [forecast_url(site), ensemble_url(site)].as_slice());

        // Anderer gerundeter Ort: sofort neuer Abruf mit neuer Adresse.
        let other = tauri::async_runtime::block_on(load(
            true,
            other_rounded,
            &cache,
            1_000_000 + FRESH_MS + 10_000,
            |url| {
                calls.fetch_add(1, Ordering::SeqCst);
                urls.lock().unwrap().push(url);
                async { Ok(sample_body(70.0, 80.0)) }
            },
        ))
        .unwrap()
        .unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 6);
        assert_eq!(other.hours[0].clouds, Some(70.0));
        assert_eq!(
            &urls.lock().unwrap()[4..],
            [forecast_url(other_rounded), ensemble_url(other_rounded)].as_slice()
        );

        // Vorhersage aus der Zukunft (Uhr zurückgestellt): gilt als veraltet.
        let clock_back = tauri::async_runtime::block_on(load(
            true,
            other_rounded,
            &cache,
            1_000_000 + FRESH_MS,
            |url| {
                calls.fetch_add(1, Ordering::SeqCst);
                urls.lock().unwrap().push(url);
                async { Ok(sample_body(5.0, 5.0)) }
            },
        ))
        .unwrap()
        .unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 8);
        assert_eq!(clock_back.hours[0].clouds, Some(5.0));
    }

    #[test]
    fn failed_fetch_keeps_previous_forecast_until_next_success() {
        let cache = WeatherCache::default();
        let site = Site::new(50.0, 10.0).unwrap();
        let other = Site::new(50.2, 10.0).unwrap();

        let first = tauri::async_runtime::block_on(load(true, site, &cache, 1_000, |_| async {
            Ok(sample_body(10.0, 20.0))
        }))
        .unwrap()
        .unwrap();

        // Fehler bei anderem Ort darf den gespeicherten Eintrag nicht löschen.
        let err_other = tauri::async_runtime::block_on(load(true, other, &cache, 2_000, |_| async {
            Err(AppError::message("Keine Verbindung"))
        }));
        assert!(err_other.is_err());

        let calls = AtomicUsize::new(0);
        let still_cached = tauri::async_runtime::block_on(load(true, site, &cache, 3_000, |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            async { Ok(sample_body(99.0, 99.0)) }
        }))
        .unwrap()
        .unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert_eq!(still_cached, first);

        // Fehler nach Ablauf: Fehler geht zurück, alter Stand bleibt im Speicher.
        let err_expired = tauri::async_runtime::block_on(load(true, site, &cache, 1_000 + FRESH_MS, |_| async {
            Err(AppError::message("Zeitüberschreitung"))
        }));
        assert!(err_expired.is_err());
        assert_eq!(cache.get(&cache_key(site), 4_000), Some(first.clone()));

        // Ungültige Antwort nach Ablauf: alter Stand bleibt ebenfalls erhalten.
        let err_parse = tauri::async_runtime::block_on(load(true, site, &cache, 1_000 + FRESH_MS + 1_000, |_| async {
            Ok(b"kein json".to_vec())
        }));
        assert!(err_parse.is_err());
        assert_eq!(cache.get(&cache_key(site), 4_000), Some(first));

        // Nächster Erfolg ersetzt den alten Stand.
        let second = tauri::async_runtime::block_on(load(true, site, &cache, 1_000 + FRESH_MS + 2_000, |_| async {
            Ok(sample_body(80.0, 90.0))
        }))
        .unwrap()
        .unwrap();
        assert_eq!(second.hours[0].clouds, Some(80.0));
        assert_eq!(second.fetched_ms, 1_000 + FRESH_MS + 2_000);

        let from_cache = tauri::async_runtime::block_on(load(
            true,
            site,
            &cache,
            1_000 + FRESH_MS + 3_000,
            |_| {
                calls.fetch_add(1, Ordering::SeqCst);
                async { Ok(sample_body(0.0, 0.0)) }
            },
        ))
        .unwrap()
        .unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert_eq!(from_cache, second);
    }

    #[test]
    fn poisoned_cache_recovers_without_panic() {
        let cache = WeatherCache::default();
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = cache.0.lock().unwrap();
            panic!("absichtliche Vergiftung");
        }))
        .is_err());
        assert!(cache.0.is_poisoned());

        let site = Site::new(50.0, 10.0).unwrap();
        let loaded = tauri::async_runtime::block_on(load(true, site, &cache, 5_000, |_| async {
            Ok(sample_body(12.0, 34.0))
        }))
        .unwrap()
        .unwrap();
        assert_eq!(loaded.hours[0].clouds, Some(12.0));

        let cached = tauri::async_runtime::block_on(load(true, site, &cache, 6_000, |_| async {
            Err(AppError::message("darf nicht geladen werden"))
        }))
        .unwrap()
        .unwrap();
        assert_eq!(cached, loaded);
    }

    #[test]
    fn parse_forecast_reads_example_and_handles_missing_and_clamped_values() {
        let example = br#"{"latitude":50.0,"longitude":10.0,"utc_offset_seconds":0,"timezone":"GMT",
            "hourly_units":{"time":"unixtime","cloud_cover":"%"},
            "hourly":{"time":[1797638400,1797642000],"cloud_cover":[100,35],"cloud_cover_low":[100,null],
                      "cloud_cover_mid":[0,10],"cloud_cover_high":[0,25],"temperature_2m":[2.1,1.8],
                      "dew_point_2m":[1.0,0.9],"wind_speed_10m":[7.2,6.5],"precipitation_probability":[3,0]}}"#;
        let forecast = parse_forecast(example, 42_000).unwrap();
        assert_eq!(forecast.fetched_ms, 42_000);
        assert_eq!(
            forecast.hours,
            vec![
                WeatherHour {
                    unix_ms: 1_797_638_400_000,
                    clouds: Some(100.0),
                    clouds_low: Some(100.0),
                    clouds_mid: Some(0.0),
                    clouds_high: Some(0.0),
                    temperature: Some(2.1),
                    dew_point: Some(1.0),
                    wind: Some(7.2),
                    rain_probability: Some(3.0),
                },
                WeatherHour {
                    unix_ms: 1_797_642_000_000,
                    clouds: Some(35.0),
                    clouds_low: None,
                    clouds_mid: Some(10.0),
                    clouds_high: Some(25.0),
                    temperature: Some(1.8),
                    dew_point: Some(0.9),
                    wind: Some(6.5),
                    rain_probability: Some(0.0),
                },
            ]
        );

        // Koordinaten aus der Antwort landen nicht in Forecast oder seiner Debug-Ausgabe.
        let with_coords = br#"{"latitude":50.3,"longitude":10.7,
            "hourly":{"time":[1797638400],"cloud_cover":[20]}}"#;
        let parsed = parse_forecast(with_coords, 1_000).unwrap();
        let debug = format!("{parsed:?}");
        assert!(!debug.contains("50.3") && !debug.contains("10.7"));

        // Fehlende Reihe, null, zu kurze Reihe und Begrenzung auf 0..100 %.
        let partial = br#"{"hourly":{
            "time":[1000, 4600, 8200],
            "cloud_cover":[-12, null, 135],
            "cloud_cover_mid":[40],
            "temperature_2m":[-8.5, 0.0],
            "wind_speed_10m":[120.5],
            "precipitation_probability":[150, -3, 50]
        }}"#;
        let partial = parse_forecast(partial, 99).unwrap();
        assert_eq!(partial.hours.len(), 3);
        assert_eq!(partial.hours[0].clouds, Some(0.0));
        assert_eq!(partial.hours[1].clouds, None);
        assert_eq!(partial.hours[2].clouds, Some(100.0));
        assert_eq!(partial.hours[0].clouds_low, None);
        assert_eq!(partial.hours[0].clouds_mid, Some(40.0));
        assert_eq!(partial.hours[1].clouds_mid, None);
        assert_eq!(partial.hours[2].clouds_mid, None);
        assert_eq!(partial.hours[0].temperature, Some(-8.5));
        assert_eq!(partial.hours[2].temperature, None);
        assert_eq!(partial.hours[0].wind, Some(120.5));
        assert_eq!(partial.hours[0].rain_probability, Some(100.0));
        assert_eq!(partial.hours[1].rain_probability, Some(0.0));
        assert_eq!(partial.hours[2].rain_probability, Some(50.0));
    }

    #[test]
    fn parse_forecast_sorts_deduplicates_and_rejects_bad_inputs() {
        // Verdrehte und doppelte Zeiten.
        let unsorted = br#"{"hourly":{
            "time":[1797645600, 1797638400, 1797642000, 1797638400, 1797645600],
            "cloud_cover":[80, 10, 40, 99, 77]
        }}"#;
        let sorted = parse_forecast(unsorted, 1).unwrap();
        let pairs: Vec<(i64, Option<f64>)> = sorted.hours.iter().map(|h| (h.unix_ms, h.clouds)).collect();
        assert_eq!(
            pairs,
            vec![
                (1_797_638_400_000, Some(10.0)),
                (1_797_642_000_000, Some(40.0)),
                (1_797_645_600_000, Some(80.0)),
            ]
        );

        // Leere Zeiten, fehlende Zeiten, ungültige Zeiten, kein JSON.
        assert!(parse_forecast(br#"{"hourly":{"time":[]}}"#, 0).is_err());
        assert!(parse_forecast(br#"{"hourly":{"cloud_cover":[10]}}"#, 0).is_err());
        assert!(parse_forecast(br#"{"hourly":{"time":[null]}}"#, 0).is_err());
        assert!(parse_forecast(br#"{"hourly":{"time":[9223372036854775807]}}"#, 0).is_err());
        assert!(parse_forecast(br#"{}"#, 0).is_err());
        let not_json_err = parse_forecast(b"<html>Fehler 50.0499</html>", 0).unwrap_err().to_string();
        assert!(!not_json_err.contains("50.0499"));

        // Fehlerantwort von Open-Meteo: weder reason noch Koordinaten übernehmen.
        let api_error = br#"{"error":true,"reason":"Latitude must be in range of -90 to 90. Given: 50.0499, 9.9501"}"#;
        let message = parse_forecast(api_error, 0).unwrap_err().to_string();
        assert_eq!(message, "Open-Meteo hat die Anfrage abgelehnt");
        for forbidden in ["reason", "Latitude", "50.0499", "9.9501", "90"] {
            assert!(!message.contains(forbidden), "Unerlaubter Inhalt {forbidden} in {message}");
        }

        // 1.000 Stunden erlaubt, 1.001 Stunden abgelehnt.
        let times_ok: Vec<i64> = (0..1_000).map(|i| 1_797_638_400 + i * 3_600).collect();
        let body_ok = json!({ "hourly": { "time": times_ok } }).to_string();
        assert_eq!(parse_forecast(body_ok.as_bytes(), 0).unwrap().hours.len(), 1_000);

        let times_too_many: Vec<i64> = (0..1_001).map(|i| 1_797_638_400 + i * 3_600).collect();
        let body_too_many = json!({ "hourly": { "time": times_too_many } }).to_string();
        assert!(parse_forecast(body_too_many.as_bytes(), 0).is_err());
    }

    #[test]
    fn night_clouds_integrates_linearly_and_checks_bounds_and_gaps() {
        let base = 1_797_638_400_000;

        // Gleichmäßig 0 %.
        let clear = forecast_with((0..=3).map(|h| make_hour(base + h * HOUR_MS, Some(0.0))).collect(), Vec::new());
        assert_eq!(
            night_clouds(&clear, base, base + 3 * HOUR_MS),
            Some(NightClouds { mean: 0.0, clear_ms: 3 * HOUR_MS })
        );

        // Gleichmäßig 100 %.
        let overcast =
            forecast_with((0..=3).map(|h| make_hour(base + h * HOUR_MS, Some(100.0))).collect(), Vec::new());
        assert_eq!(
            night_clouds(&overcast, base, base + 3 * HOUR_MS),
            Some(NightClouds { mean: 100.0, clear_ms: 0 })
        );

        // Genau 25 % zählt noch als klar.
        let threshold =
            forecast_with(vec![make_hour(base, Some(25.0)), make_hour(base + HOUR_MS, Some(25.0))], Vec::new());
        assert_eq!(
            night_clouds(&threshold, base, base + HOUR_MS),
            Some(NightClouds { mean: 25.0, clear_ms: HOUR_MS })
        );

        // Übergang von 0 % auf 100 % in einer Stunde: Mittel 50 %, klar 15 Minuten.
        let rising =
            forecast_with(vec![make_hour(base, Some(0.0)), make_hour(base + HOUR_MS, Some(100.0))], Vec::new());
        let res = night_clouds(&rising, base, base + HOUR_MS).unwrap();
        assert!((res.mean - 50.0).abs() < 1e-9);
        assert_eq!(res.clear_ms, 15 * MIN_MS);

        // Umgekehrter Übergang von 100 % auf 0 % in einer Stunde.
        let falling =
            forecast_with(vec![make_hour(base, Some(100.0)), make_hour(base + HOUR_MS, Some(0.0))], Vec::new());
        let res = night_clouds(&falling, base, base + HOUR_MS).unwrap();
        assert!((res.mean - 50.0).abs() < 1e-9);
        assert_eq!(res.clear_ms, 15 * MIN_MS);

        // Fenster mit krummen Grenzen über zwei Stunden: 0h=10 %, 1h=50 %, 2h=10 %.
        // Fenster [20 min, 100 min]: 25 % bei 22,5 min und 97,5 min -> 5 min klar, Mittel 110/3 %.
        let crooked = forecast_with(
            vec![
                make_hour(base, Some(10.0)),
                make_hour(base + HOUR_MS, Some(50.0)),
                make_hour(base + 2 * HOUR_MS, Some(10.0)),
            ],
            Vec::new(),
        );
        let res = night_clouds(&crooked, base + 20 * MIN_MS, base + 100 * MIN_MS).unwrap();
        assert!((res.mean - 110.0 / 3.0).abs() < 1e-9);
        assert_eq!(res.clear_ms, 5 * MIN_MS);

        // Fenster innerhalb einer einzigen Stunde mit krummen Grenzen: 0h=0 %, 1h=60 %, [10 min, 50 min].
        let single_seg =
            forecast_with(vec![make_hour(base, Some(0.0)), make_hour(base + HOUR_MS, Some(60.0))], Vec::new());
        let res = night_clouds(&single_seg, base + 10 * MIN_MS, base + 50 * MIN_MS).unwrap();
        assert!((res.mean - 30.0).abs() < 1e-9);
        assert_eq!(res.clear_ms, 15 * MIN_MS);

        // Fenster ragt hinaus, ist leer/umgedreht oder Vorhersage hat weniger als zwei Punkte.
        assert!(night_clouds(&crooked, base - 1, base + HOUR_MS).is_none());
        assert!(night_clouds(&crooked, base, base + 2 * HOUR_MS + 1).is_none());
        assert!(night_clouds(&crooked, base + HOUR_MS, base + HOUR_MS).is_none());
        assert!(night_clouds(&crooked, base + HOUR_MS, base).is_none());
        assert!(night_clouds(&forecast_with(vec![], Vec::new()), base, base + HOUR_MS).is_none());
        assert!(
            night_clouds(&forecast_with(vec![make_hour(base, Some(0.0))], Vec::new()), base, base + HOUR_MS).is_none()
        );

        // Lücke in der Vorhersage.
        let with_gap = forecast_with(
            vec![
                make_hour(base, Some(10.0)),
                make_hour(base + HOUR_MS, None),
                make_hour(base + 2 * HOUR_MS, Some(20.0)),
                make_hour(base + 3 * HOUR_MS, Some(20.0)),
            ],
            Vec::new(),
        );
        assert!(night_clouds(&with_gap, base, base + 2 * HOUR_MS).is_none());
        assert!(night_clouds(&with_gap, base + 10 * MIN_MS, base + HOUR_MS).is_none());
        assert!(night_clouds(&with_gap, base + HOUR_MS, base + 2 * HOUR_MS).is_none());
        // Liegt die Lücke außerhalb des Fensters, gilt die Berechnung.
        assert_eq!(
            night_clouds(&with_gap, base + 2 * HOUR_MS, base + 3 * HOUR_MS),
            Some(NightClouds { mean: 20.0, clear_ms: HOUR_MS })
        );

        // Nicht endlicher Wert zählt als fehlend.
        let non_finite =
            forecast_with(vec![make_hour(base, Some(f64::NAN)), make_hour(base + HOUR_MS, Some(10.0))], Vec::new());
        assert!(night_clouds(&non_finite, base, base + HOUR_MS).is_none());
    }

    #[test]
    fn ensemble_url_rounds_coordinates_and_lists_both_models() {
        let site = Site::new(50.1234, 10.4321).unwrap();
        let url = ensemble_url(site);
        assert_eq!(
            url,
            "https://ensemble-api.open-meteo.com/v1/ensemble?latitude=50.1&longitude=10.4\
             &hourly=cloud_cover&forecast_days=8&past_days=1&timeformat=unixtime&timezone=GMT\
             &models=dwd_icon_seamless_eps,ecmwf_ifs025_ensemble"
        );
        assert!(has_exact_one_decimal(query_value(&url, "latitude")));
        assert!(has_exact_one_decimal(query_value(&url, "longitude")));
        for leaked in ["50.12", "1234", "234", "10.43", "4321", "321"] {
            assert!(!url.contains(leaked), "genaue Ziffernfolge {leaked} in {url}");
        }
        let models = query_value(&url, "models");
        assert!(models.contains("dwd_icon_seamless_eps"));
        assert!(models.contains("ecmwf_ifs025_ensemble"));

        let near_zero = ensemble_url(Site::new(-0.04, 0.04).unwrap());
        assert_eq!(query_value(&near_zero, "latitude"), "0.0");
        assert_eq!(query_value(&near_zero, "longitude"), "0.0");
        assert!(!near_zero.contains("-0.0"));
    }

    #[test]
    fn parse_ensemble_averages_models_handles_nulls_filters_layers_and_rejects_bad_inputs() {
        let t0: i64 = 1_797_638_400;
        let t1 = t0 + 3_600;
        let t2 = t0 + 7_200;
        let t3 = t0 + 10_800;

        // Zwei Modelle mit ungleicher Variantenzahl (2 vs. 4), null am Ende von ICON, zu wenig Werte in Stunde 3
        // und ausgeschlossene Wolkenschichten.
        let two_models = json!({
            "hourly": {
                "time": [t0, t1, t2, t3],
                "cloud_cover_dwd_icon_seamless_eps": [10, 10, null, null],
                "cloud_cover_member01_dwd_icon_seamless_eps": [25, 80, null, null],
                "cloud_cover_ecmwf_ifs025_ensemble": [80, 0, 10, 10],
                "cloud_cover_member01_ecmwf_ifs025_ensemble": [90, 10, 20, null],
                "cloud_cover_member02_ecmwf_ifs025_ensemble": [100, 20, 80, null],
                "cloud_cover_member03_ecmwf_ifs025_ensemble": [30, 80, 90, null],
                "cloud_cover_low": [0, 0, 0, 0],
                "cloud_cover_mid_member01": [0, 0, 0, 0],
                "cloud_cover_high_dwd_icon_seamless_eps": [0, 0, 0, 0],
                "cloud_cover_low_member01_ecmwf_ifs025_ensemble": [0, 0, 0, 0]
            }
        })
        .to_string();
        let parsed = parse_ensemble(two_models.as_bytes()).unwrap();
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].unix_ms, t0 * 1_000);
        assert!((parsed[0].chance - 0.5).abs() < 1e-12);
        assert_eq!(parsed[1].unix_ms, t1 * 1_000);
        assert!((parsed[1].chance - 0.625).abs() < 1e-12);
        assert_eq!(parsed[2].unix_ms, t2 * 1_000);
        assert!((parsed[2].chance - 0.5).abs() < 1e-12);

        // Nur ein Modell ohne Endung.
        let single_model = json!({
            "hourly": {
                "time": [t0, t1],
                "cloud_cover": [10, 50],
                "cloud_cover_member01": [20, 10],
                "cloud_cover_member02": [30, 80],
                "cloud_cover_member03": [0, 90]
            }
        })
        .to_string();
        let single = parse_ensemble(single_model.as_bytes()).unwrap();
        assert_eq!(single.len(), 2);
        assert!((single[0].chance - 0.75).abs() < 1e-12);
        assert!((single[1].chance - 0.25).abs() < 1e-12);

        // Mindestens die Hälfte der Varianten muss vorhanden sein (2/4 zählt, 1/4 nicht).
        let half_boundary = json!({
            "hourly": {
                "time": [t0, t1, t2],
                "cloud_cover": [10, 10, 10],
                "cloud_cover_member01": [20, 80, null],
                "cloud_cover_member02": [null, null, null],
                "cloud_cover_member03": [null, null, null]
            }
        })
        .to_string();
        let half = parse_ensemble(half_boundary.as_bytes()).unwrap();
        assert_eq!(half.len(), 2);
        assert!((half[0].chance - 1.0).abs() < 1e-12);
        assert!((half[1].chance - 0.5).abs() < 1e-12);

        // Unsortierte und doppelte Zeiten: sortiert, erster Eintrag bleibt.
        let unsorted = json!({
            "hourly": {
                "time": [t2, t0, t1, t0, t2],
                "cloud_cover": [80, 10, 25, 90, 0],
                "cloud_cover_member01": [80, 10, 80, 90, 0]
            }
        })
        .to_string();
        let sorted = parse_ensemble(unsorted.as_bytes()).unwrap();
        assert_eq!(sorted.len(), 3);
        assert_eq!(sorted[0].unix_ms, t0 * 1_000);
        assert!((sorted[0].chance - 1.0).abs() < 1e-12);
        assert_eq!(sorted[1].unix_ms, t1 * 1_000);
        assert!((sorted[1].chance - 0.5).abs() < 1e-12);
        assert_eq!(sorted[2].unix_ms, t2 * 1_000);
        assert!((sorted[2].chance - 0.0).abs() < 1e-12);

        // Fehlerantwort: feste deutsche Meldung ohne Ort oder Grund.
        let api_error = br#"{"error":true,"reason":"Invalid coordinates 50.1234, 10.4321"}"#;
        let message = parse_ensemble(api_error).unwrap_err().to_string();
        assert_eq!(message, "Open-Meteo hat die Anfrage abgelehnt");
        assert!(!message.contains("50.1234") && !message.contains("10.4321"));

        // Leere Antworten, fehlende Reihen, nur Wolkenschichten, alles null, zu viele Stunden.
        assert!(parse_ensemble(b"").is_err());
        assert!(parse_ensemble(b"{}").is_err());
        assert!(parse_ensemble(br#"{"hourly":{"time":[]}}"#).is_err());
        assert!(parse_ensemble(br#"{"hourly":{"time":[1000]}}"#).is_err());
        assert!(
            parse_ensemble(br#"{"hourly":{"time":[1000],"cloud_cover_low":[0],"cloud_cover_mid":[0],"cloud_cover_high":[0]}}"#)
                .is_err()
        );
        assert!(parse_ensemble(br#"{"hourly":{"time":[1000,4600],"cloud_cover":[null,null]}}"#).is_err());
        assert!(parse_ensemble(br#"{"hourly":{"time":[1000],"cloud_cover":[]}}"#).is_err());

        let too_many_times: Vec<i64> = (0..1_001).map(|i| t0 + i * 3_600).collect();
        let too_many_clouds = vec![10; 1_001];
        let too_many = json!({ "hourly": { "time": too_many_times, "cloud_cover": too_many_clouds } }).to_string();
        assert!(parse_ensemble(too_many.as_bytes()).is_err());
    }

    #[test]
    fn clear_spans_finds_merges_filters_integrates_and_falls_back() {
        let base = 1_797_638_400_000;

        // Schnittpunkt genau in der Mitte zweier Stunden: 0h=0.0, 1h=0.8, 2h=0.8, 3h=0.0.
        // Schwelle 0.4 bei 30 min und 150 min -> [30 min, 150 min], Mittel = (0.6*30 + 0.8*60 + 0.6*30)/120 = 0.7.
        let midpoint = forecast_with(
            Vec::new(),
            vec![
                make_chance(base, 0.0),
                make_chance(base + HOUR_MS, 0.8),
                make_chance(base + 2 * HOUR_MS, 0.8),
                make_chance(base + 3 * HOUR_MS, 0.0),
            ],
        );
        let spans = clear_spans(&midpoint, base, base + 3 * HOUR_MS).unwrap();
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].from_ms, base + 30 * MIN_MS);
        assert_eq!(spans[0].to_ms, base + 150 * MIN_MS);
        assert!((spans[0].chance.unwrap() - 0.7).abs() < 1e-12);

        // Fenster an beiden Rändern abgeschnitten: [45 min, 135 min].
        // Mittel = (0.7*15 + 0.8*60 + 0.7*15) / 90 = 69/90 = 23/30.
        let clipped = clear_spans(&midpoint, base + 45 * MIN_MS, base + 135 * MIN_MS).unwrap();
        assert_eq!(clipped.len(), 1);
        assert_eq!(clipped[0].from_ms, base + 45 * MIN_MS);
        assert_eq!(clipped[0].to_ms, base + 135 * MIN_MS);
        assert!((clipped[0].chance.unwrap() - 23.0 / 30.0).abs() < 1e-12);

        // Lücke von 30 Minuten (1h45m bis 2h15m) wird verbunden, Mittel schließt die Lücke ein:
        // (0.7 + 0.5 + 0.5 + 0.7) / 4 = 0.6.
        let gap_30 = forecast_with(
            Vec::new(),
            vec![
                make_chance(base, 0.7),
                make_chance(base + HOUR_MS, 0.7),
                make_chance(base + 2 * HOUR_MS, 0.3),
                make_chance(base + 3 * HOUR_MS, 0.7),
                make_chance(base + 4 * HOUR_MS, 0.7),
            ],
        );
        let merged = clear_spans(&gap_30, base, base + 4 * HOUR_MS).unwrap();
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].from_ms, base);
        assert_eq!(merged[0].to_ms, base + 4 * HOUR_MS);
        assert!((merged[0].chance.unwrap() - 0.6).abs() < 1e-12);

        // Erst verbinden, dann nach Mindestdauer filtern: zwei 52-Minuten-Abschnitte mit 40-Minuten-Lücke.
        let merge_before_filter = forecast_with(
            Vec::new(),
            vec![
                make_chance(base, 0.0),
                make_chance(base + HOUR_MS, 0.5),
                make_chance(base + 2 * HOUR_MS, 0.35),
                make_chance(base + 3 * HOUR_MS, 0.5),
                make_chance(base + 4 * HOUR_MS, 0.0),
            ],
        );
        let merged_short = clear_spans(&merge_before_filter, base, base + 4 * HOUR_MS).unwrap();
        assert_eq!(merged_short.len(), 1);
        assert_eq!(merged_short[0].from_ms, base + 48 * MIN_MS);
        assert_eq!(merged_short[0].to_ms, base + 192 * MIN_MS);

        // Lücke von 60 Minuten (1h30m bis 2h30m) wird nicht verbunden.
        let gap_60 = forecast_with(
            Vec::new(),
            vec![
                make_chance(base, 0.8),
                make_chance(base + HOUR_MS, 0.8),
                make_chance(base + 2 * HOUR_MS, 0.0),
                make_chance(base + 3 * HOUR_MS, 0.8),
                make_chance(base + 4 * HOUR_MS, 0.8),
            ],
        );
        let split = clear_spans(&gap_60, base, base + 4 * HOUR_MS).unwrap();
        assert_eq!(split.len(), 2);
        assert_eq!(split[0].from_ms, base);
        assert_eq!(split[0].to_ms, base + 90 * MIN_MS);
        assert!((split[0].chance.unwrap() - 11.0 / 15.0).abs() < 1e-12);
        assert_eq!(split[1].from_ms, base + 150 * MIN_MS);
        assert_eq!(split[1].to_ms, base + 4 * HOUR_MS);
        assert!((split[1].chance.unwrap() - 11.0 / 15.0).abs() < 1e-12);

        // 50 Minuten fallen weg (35 min bis 85 min), 60 Minuten genau bleiben (30 min bis 90 min).
        let short_50 = forecast_with(
            Vec::new(),
            vec![
                make_chance(base, 0.05),
                make_chance(base + HOUR_MS, 0.65),
                make_chance(base + 2 * HOUR_MS, 0.05),
            ],
        );
        assert_eq!(clear_spans(&short_50, base, base + 2 * HOUR_MS), Some(Vec::new()));

        let exact_60 = forecast_with(
            Vec::new(),
            vec![
                make_chance(base, 0.10),
                make_chance(base + HOUR_MS, 0.70),
                make_chance(base + 2 * HOUR_MS, 0.10),
            ],
        );
        let kept_60 = clear_spans(&exact_60, base, base + 2 * HOUR_MS).unwrap();
        assert_eq!(kept_60.len(), 1);
        assert_eq!(kept_60[0].from_ms, base + 30 * MIN_MS);
        assert_eq!(kept_60[0].to_ms, base + 90 * MIN_MS);
        assert!((kept_60[0].chance.unwrap() - 0.55).abs() < 1e-12);

        // Ganze Nacht klar.
        let all_clear = forecast_with(
            Vec::new(),
            (0..=3).map(|h| make_chance(base + h * HOUR_MS, 0.9)).collect(),
        );
        let full = clear_spans(&all_clear, base, base + 3 * HOUR_MS).unwrap();
        assert_eq!(full.len(), 1);
        assert_eq!(full[0].from_ms, base);
        assert_eq!(full[0].to_ms, base + 3 * HOUR_MS);
        assert!((full[0].chance.unwrap() - 0.9).abs() < 1e-12);

        // Ganze Nacht bedeckt: leere Liste, nicht None.
        let all_overcast = forecast_with(
            Vec::new(),
            (0..=3).map(|h| make_chance(base + h * HOUR_MS, 0.1)).collect(),
        );
        assert_eq!(clear_spans(&all_overcast, base, base + 3 * HOUR_MS), Some(Vec::new()));

        // Nicht abgedeckt: None (leeres/umgedrehtes Fenster, Rand außerhalb, Abstand > 90 min, fehlende Bewölkung).
        assert!(clear_spans(&all_clear, base + HOUR_MS, base + HOUR_MS).is_none());
        assert!(clear_spans(&all_clear, base + HOUR_MS, base).is_none());
        assert!(clear_spans(&all_clear, base - 1, base + 2 * HOUR_MS).is_none());
        assert!(clear_spans(&all_clear, base, base + 3 * HOUR_MS + 1).is_none());
        assert!(clear_spans(&forecast_with(Vec::new(), Vec::new()), base, base + HOUR_MS).is_none());

        let wide_gap = forecast_with(
            Vec::new(),
            vec![
                make_chance(base, 0.9),
                make_chance(base + 91 * MIN_MS, 0.9),
                make_chance(base + 180 * MIN_MS, 0.9),
            ],
        );
        assert!(clear_spans(&wide_gap, base, base + 180 * MIN_MS).is_none());

        let missing_cloud = forecast_with(
            vec![
                make_hour(base, Some(0.0)),
                make_hour(base + HOUR_MS, None),
                make_hour(base + 2 * HOUR_MS, Some(0.0)),
            ],
            Vec::new(),
        );
        assert!(clear_spans(&missing_cloud, base, base + 2 * HOUR_MS).is_none());

        // Rückfall auf die einfache Vorhersage mit chance == None (leeres Ensemble oder Lücke > 90 min im Ensemble).
        let fallback_hours = vec![
            make_hour(base, Some(50.0)),
            make_hour(base + HOUR_MS, Some(0.0)),
            make_hour(base + 2 * HOUR_MS, Some(0.0)),
            make_hour(base + 3 * HOUR_MS, Some(50.0)),
        ];
        let fallback_empty = forecast_with(fallback_hours.clone(), Vec::new());
        assert_eq!(
            clear_spans(&fallback_empty, base, base + 3 * HOUR_MS),
            Some(vec![ClearSpan { from_ms: base + 30 * MIN_MS, to_ms: base + 150 * MIN_MS, chance: None }])
        );

        let fallback_gapped_chances = forecast_with(
            fallback_hours,
            vec![make_chance(base, 0.9), make_chance(base + 2 * HOUR_MS, 0.9), make_chance(base + 3 * HOUR_MS, 0.9)],
        );
        assert_eq!(
            clear_spans(&fallback_gapped_chances, base, base + 3 * HOUR_MS),
            Some(vec![ClearSpan { from_ms: base + 30 * MIN_MS, to_ms: base + 150 * MIN_MS, chance: None }])
        );
    }

    #[test]
    fn load_handles_ensemble_success_failure_and_forecast_failure() {
        let site = Site::new(50.0, 10.0).unwrap();

        // Ausgeschaltet: null Anfragen.
        let cache = WeatherCache::default();
        let calls = AtomicUsize::new(0);
        let disabled = tauri::async_runtime::block_on(load(false, site, &cache, 1_000, |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            async { Ok(sample_body(10.0, 20.0)) }
        }))
        .unwrap();
        assert!(disabled.is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        // Eingeschaltet: erst Vorhersage, dann Ensemble -> zwei Anfragen, Chancen gefüllt.
        let urls = Mutex::new(Vec::new());
        let ok = tauri::async_runtime::block_on(load(true, site, &cache, 1_000, |url| {
            calls.fetch_add(1, Ordering::SeqCst);
            urls.lock().unwrap().push(url);
            async { Ok(sample_body(10.0, 80.0)) }
        }))
        .unwrap()
        .unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(urls.lock().unwrap().as_slice(), [forecast_url(site), ensemble_url(site)].as_slice());
        assert_eq!(ok.chances.len(), 2);
        assert!((ok.chances[0].chance - 1.0).abs() < 1e-12);
        assert!((ok.chances[1].chance - 0.0).abs() < 1e-12);

        // Ensemble scheitert: Vorhersage gilt trotzdem ohne Fehler, nach 9 min noch frisch, nach 11 min neuer Abruf.
        let partial_cache = WeatherCache::default();
        let partial_calls = AtomicUsize::new(0);
        let t_start = 100_000;
        let partial = tauri::async_runtime::block_on(load(true, site, &partial_cache, t_start, |url| {
            partial_calls.fetch_add(1, Ordering::SeqCst);
            let response = if url.contains("ensemble") {
                Err(AppError::message("Ensemble nicht erreichbar"))
            } else {
                Ok(sample_body(10.0, 20.0))
            };
            async move { response }
        }))
        .unwrap()
        .unwrap();
        assert_eq!(partial_calls.load(Ordering::SeqCst), 2);
        assert!(partial.chances.is_empty());
        assert_eq!(partial.hours[0].clouds, Some(10.0));

        let still_partial =
            tauri::async_runtime::block_on(load(true, site, &partial_cache, t_start + 9 * MIN_MS, |_| {
                partial_calls.fetch_add(1, Ordering::SeqCst);
                async { Ok(sample_body(90.0, 90.0)) }
            }))
            .unwrap()
            .unwrap();
        assert_eq!(partial_calls.load(Ordering::SeqCst), 2);
        assert_eq!(still_partial, partial);

        let retried = tauri::async_runtime::block_on(load(true, site, &partial_cache, t_start + 11 * MIN_MS, |_| {
            partial_calls.fetch_add(1, Ordering::SeqCst);
            async { Ok(sample_body(15.0, 25.0)) }
        }))
        .unwrap()
        .unwrap();
        assert_eq!(partial_calls.load(Ordering::SeqCst), 4);
        assert_eq!(retried.chances.len(), 2);

        // Mit gefülltem Ensemble bleibt der Speicher wieder eine Stunde lang frisch.
        let cached_full =
            tauri::async_runtime::block_on(load(true, site, &partial_cache, t_start + 41 * MIN_MS, |_| {
                partial_calls.fetch_add(1, Ordering::SeqCst);
                async { Ok(sample_body(90.0, 90.0)) }
            }))
            .unwrap()
            .unwrap();
        assert_eq!(partial_calls.load(Ordering::SeqCst), 4);
        assert_eq!(cached_full, retried);

        // Unlesbare Ensemble-Antwort liefert ebenfalls die einfache Vorhersage ohne Fehler.
        let bad_ens_cache = WeatherCache::default();
        let bad_ens = tauri::async_runtime::block_on(load(true, site, &bad_ens_cache, t_start, |url| {
            let response: Result<Vec<u8>, AppError> = if url.contains("ensemble") {
                Ok(br#"{"error":true,"reason":"kaputt"}"#.to_vec())
            } else {
                Ok(sample_body(12.0, 24.0))
            };
            async move { response }
        }))
        .unwrap()
        .unwrap();
        assert!(bad_ens.chances.is_empty());
        assert_eq!(bad_ens.hours[0].clouds, Some(12.0));

        // Einfache Vorhersage scheitert: nur eine Anfrage, Ensemble wird nicht gefragt, Fehler geht zurück.
        let fail_cache = WeatherCache::default();
        let fail_calls = AtomicUsize::new(0);
        let fail_urls = Mutex::new(Vec::new());
        let failed = tauri::async_runtime::block_on(load(true, site, &fail_cache, t_start, |url| {
            fail_calls.fetch_add(1, Ordering::SeqCst);
            fail_urls.lock().unwrap().push(url);
            async { Err(AppError::message("Keine Verbindung")) }
        }));
        assert!(failed.is_err());
        assert_eq!(fail_calls.load(Ordering::SeqCst), 1);
        assert_eq!(fail_urls.lock().unwrap().as_slice(), [forecast_url(site)].as_slice());
    }
}
