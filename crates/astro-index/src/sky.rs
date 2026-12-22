//! Mond, Objekthöhe und Dämmerung zu den Einzelaufnahmen (`astro-night`). Der Aufnahmeort bleibt in diesem Modul:
//! Hinaus gehen nur Höhen, Mondwerte und Zeiten.

use crate::db::{i64_to_u64, load_project_rejected_lights};
use crate::model::{DarknessExposure, Exposure, NightChart, NightFrame, SessionSky, SkyStatistics};
use crate::queries::ExposureAcc;
use crate::{IndexError, Library};
use astro_night::{Darkness, Equatorial, Site, SkyAt};
use rusqlite::Connection;
use std::collections::{HashMap, HashSet};

const EARTH_RADIUS_KM: f64 = 6371.0;
const MAX_SITE_DISTANCE_KM: f64 = 300.0;

/// Berichtigt offensichtlich falsche Aufnahmeorte (mehr als 300 km vom maßgeblichen Ort derselben Nacht).
pub(crate) struct NightSites {
    sites: HashMap<i64, Site>,
    major_by_night: HashMap<String, i64>,
}

impl NightSites {
    pub(crate) fn load(conn: &Connection) -> Result<NightSites, IndexError> {
        let mut sites: HashMap<i64, Site> = HashMap::new();
        {
            let mut stmt = conn.prepare("SELECT id, latitude, longitude FROM site")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let id: i64 = row.get(0)?;
                let lat: f64 = row.get(1)?;
                let lon: f64 = row.get(2)?;
                if let Some(site) = Site::new(lat, lon) {
                    sites.insert(id, site);
                }
            }
        }
        if sites.len() <= 1 {
            return Ok(NightSites { sites, major_by_night: HashMap::new() });
        }

        let mut by_night: HashMap<String, HashMap<i64, HashSet<(String, i64)>>> = HashMap::new();
        let mut total_by_site: HashMap<i64, u32> = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT li.night, li.site_id, li.file_name, li.size_bytes
                 FROM light li
                 WHERE li.error IS NULL
                   AND li.site_id IS NOT NULL
                   AND li.site_assumed = 0
                   AND li.night IS NOT NULL
                   AND li.night != ''",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let night: String = row.get(0)?;
                let site_id: i64 = row.get(1)?;
                if !sites.contains_key(&site_id) {
                    continue;
                }
                let file_name: String = row.get(2)?;
                let size_bytes: i64 = row.get(3)?;
                let inserted = by_night
                    .entry(night)
                    .or_default()
                    .entry(site_id)
                    .or_default()
                    .insert((file_name.to_lowercase(), size_bytes));
                if inserted {
                    *total_by_site.entry(site_id).or_insert(0) += 1;
                }
            }
        }

        let mut major_by_night = HashMap::new();
        for (night, site_sets) in by_night {
            if site_sets.len() < 2 {
                continue;
            }
            if let Some((&major_id, _)) = site_sets.iter().max_by(|(id_a, set_a), (id_b, set_b)| {
                set_a
                    .len()
                    .cmp(&set_b.len())
                    .then_with(|| {
                        total_by_site
                            .get(id_a)
                            .copied()
                            .unwrap_or(0)
                            .cmp(&total_by_site.get(id_b).copied().unwrap_or(0))
                    })
                    .then_with(|| id_b.cmp(id_a))
            }) {
                major_by_night.insert(night, major_id);
            }
        }

        Ok(NightSites { sites, major_by_night })
    }

    /// Bekannter gültiger Ort zu einer `site.id`.
    pub(crate) fn site(&self, site_id: i64) -> Option<Site> {
        self.sites.get(&site_id).copied()
    }

    /// Liefert die (gegebenenfalls berichtigte) Ortskennung, den Ort und ob er ersetzt wurde.
    /// Angenommene Orte werden nie berichtigt.
    pub(crate) fn resolve_id(
        &self,
        night: Option<&str>,
        site_id: Option<i64>,
        site_assumed: bool,
    ) -> Option<(i64, Site, bool)> {
        let id = site_id?;
        let &actual = self.sites.get(&id)?;
        if site_assumed {
            return Some((id, actual, false));
        }
        let Some(night) = night.filter(|n| !n.is_empty()) else {
            return Some((id, actual, false));
        };
        let Some(&major_id) = self.major_by_night.get(night) else {
            return Some((id, actual, false));
        };
        if major_id == id {
            return Some((id, actual, false));
        }
        let Some(&major) = self.sites.get(&major_id) else {
            return Some((id, actual, false));
        };
        if site_distance_km(actual, major) > MAX_SITE_DISTANCE_KM {
            Some((major_id, major, true))
        } else {
            Some((id, actual, false))
        }
    }

    /// Liefert den (gegebenenfalls berichtigten) Ort einer Aufnahme und ob er ersetzt wurde.
    pub(crate) fn resolve(
        &self,
        night: Option<&str>,
        site_id: Option<i64>,
        site_assumed: bool,
    ) -> (Option<Site>, bool) {
        match self.resolve_id(night, site_id, site_assumed) {
            Some((_, site, corrected)) => (Some(site), corrected),
            None => (None, false),
        }
    }
}

/// Großkreis-Abstand zweier Orte in Kilometern (Erdradius 6371 km).
fn site_distance_km(a: Site, b: Site) -> f64 {
    let dlat = (b.latitude - a.latitude).to_radians();
    let dlon = (b.longitude - a.longitude).to_radians();
    let lat1 = a.latitude.to_radians();
    let lat2 = b.latitude.to_radians();
    let sin_dlat = (0.5 * dlat).sin();
    let sin_dlon = (0.5 * dlon).sin();
    let h = (sin_dlat * sin_dlat + lat1.cos() * lat2.cos() * sin_dlon * sin_dlon).clamp(0.0, 1.0);
    2.0 * EARTH_RADIUS_KM * h.sqrt().asin()
}

/// Himmel bei einer Aufnahme: Beginn der Belichtung (ms) und Werte. `None` ohne Zeitpunkt oder Koordinaten.
pub(crate) fn light_sky(
    date_obs: Option<&str>,
    ra: Option<f64>,
    dec: Option<f64>,
    site: Option<Site>,
) -> Option<(i64, SkyAt)> {
    let start_ms = astro_night::parse_utc(date_obs?)?;
    let (ra, dec) = (ra?, dec?);
    if !ra.is_finite() || !dec.is_finite() || !(-90.0..=90.0).contains(&dec) {
        return None;
    }
    Some((start_ms, astro_night::sky_at(Equatorial { ra: ra.rem_euclid(360.0), dec }, start_ms, site)))
}

/// Sammelt Mond und Höhe über die Aufnahmen einer Zeile der Projektseite.
#[derive(Default)]
pub(crate) struct SessionSkyAcc {
    count: u32,
    moon_sum: f64,
    separation_min: Option<f64>,
    with_site: u32,
    moon_up: u32,
    dark: u32,
    altitude_min: Option<f64>,
    altitude_max: Option<f64>,
    site_corrected: u32,
}

impl SessionSkyAcc {
    pub(crate) fn add(&mut self, sky: &SkyAt, site_corrected: bool) {
        self.count += 1;
        if site_corrected {
            self.site_corrected += 1;
        }
        self.moon_sum += sky.moon_illumination;
        self.separation_min =
            Some(self.separation_min.map_or(sky.moon_separation, |m| m.min(sky.moon_separation)));
        if let (Some(moon), Some(target), Some(sun)) =
            (sky.moon_altitude, sky.target_altitude, sky.sun_altitude)
        {
            self.with_site += 1;
            if moon > 0.0 {
                self.moon_up += 1;
            }
            if astro_night::darkness(sun) == Darkness::Dark {
                self.dark += 1;
            }
            self.altitude_min = Some(self.altitude_min.map_or(target, |m| m.min(target)));
            self.altitude_max = Some(self.altitude_max.map_or(target, |m| m.max(target)));
        }
    }

    pub(crate) fn finish(&self) -> Option<SessionSky> {
        if self.count == 0 {
            return None;
        }
        let share = |n: u32| (self.with_site > 0).then(|| f64::from(n) / f64::from(self.with_site));
        Some(SessionSky {
            moon_illumination: self.moon_sum / f64::from(self.count),
            moon_separation: self.separation_min.unwrap_or(f64::NAN),
            moon_up: share(self.moon_up),
            altitude_min: self.altitude_min,
            altitude_max: self.altitude_max,
            dark: share(self.dark),
            site_corrected: self.site_corrected,
        })
    }
}

/// Reihenfolge der Dunkelheitsstufen in der Statistik, dunkelste zuerst.
const DARKNESS_ORDER: [Darkness; 5] =
    [Darkness::Dark, Darkness::Astronomical, Darkness::Nautical, Darkness::Civil, Darkness::Day];

/// Sammelt Mondlicht und Dunkelheit über alle Aufnahmen für die Statistik.
#[derive(Default)]
pub(crate) struct SkyStatisticsAcc {
    moon_down: ExposureAcc,
    moon_up: [ExposureAcc; 4],
    darkness: [ExposureAcc; 5],
    unknown: ExposureAcc,
}

impl SkyStatisticsAcc {
    pub(crate) fn add(&mut self, sky: Option<&SkyAt>, filter: &str, seconds: f64) {
        let Some((sky, moon, sun)) = sky.and_then(|sky| Some((sky, sky.moon_altitude?, sky.sun_altitude?)))
        else {
            self.unknown.add(filter, seconds);
            return;
        };
        if moon > 0.0 {
            // Stufen: unter 25 %, unter 50 %, unter 75 %, ab 75 %.
            let step = ((sky.moon_illumination * 4.0).floor().max(0.0) as usize).min(3);
            self.moon_up[step].add(filter, seconds);
        } else {
            self.moon_down.add(filter, seconds);
        }
        let darkness = astro_night::darkness(sun);
        if let Some(index) = DARKNESS_ORDER.iter().position(|d| *d == darkness) {
            self.darkness[index].add(filter, seconds);
        }
    }

    pub(crate) fn finish(self) -> SkyStatistics {
        let darkness = DARKNESS_ORDER
            .iter()
            .zip(self.darkness)
            .map(|(darkness, acc)| DarknessExposure { darkness: *darkness, exposure: acc.finish() })
            .filter(|entry| entry.exposure.count > 0)
            .collect();
        SkyStatistics {
            moon_down: self.moon_down.finish(),
            moon_up: self.moon_up.into_iter().map(ExposureAcc::finish).collect::<Vec<Exposure>>(),
            darkness,
            unknown: self.unknown.finish(),
        }
    }
}

/// Beleuchteter Anteil des Mondes zu einem Zeitpunkt (ms seit 1970).
pub(crate) fn moon_at(unix_ms: i64) -> f64 {
    astro_night::moon_illumination(astro_night::julian_day(unix_ms)).0
}

/// Vor und nach den Aufnahmen bleibt in der Grafik so viel Rand, wenn keine Dämmerungszeiten bekannt sind.
const MARGIN_MS: i64 = 3_600_000;
const STEP_MS: i64 = 5 * 60_000;

struct NightLight {
    file_name: String,
    size_bytes: u64,
    start_ms: i64,
    seconds: f64,
    filter: String,
    ra: f64,
    dec: f64,
    site: Option<Site>,
}

impl Library {
    /// Grafik einer Aufnahmenacht. Leere Nacht oder unbekanntes Projekt: `NotFound`.
    pub fn night_chart(&self, project_id: i64, night: &str) -> Result<NightChart, IndexError> {
        let (lights, site_corrected) = self.night_lights(project_id, night)?;
        let Some(first) = lights.first() else {
            return Err(IndexError::NotFound(format!("Nacht {night} im Projekt {project_id}")));
        };

        // Objekt und Ort: Mittel der Koordinaten (RA über Vektoren wegen 0/360) und häufigster Ort.
        let (mut x, mut y, mut dec_sum) = (0.0_f64, 0.0_f64, 0.0_f64);
        for light in &lights {
            x += light.ra.to_radians().cos();
            y += light.ra.to_radians().sin();
            dec_sum += light.dec;
        }
        let target =
            Equatorial { ra: y.atan2(x).to_degrees().rem_euclid(360.0), dec: dec_sum / lights.len() as f64 };
        let site = most_common_site(&lights);

        let start = first.start_ms;
        let end =
            lights.iter().map(|l| l.start_ms + (l.seconds * 1000.0).round() as i64).max().unwrap_or(start);
        let middle = start + (end - start) / 2;
        let (moon_illumination, moon_waxing) =
            astro_night::moon_illumination(astro_night::julian_day(middle));

        let twilight = site.and_then(|site| astro_night::twilight(night, site));
        let from_ms = twilight.and_then(|t| t.sunset).map_or(start - MARGIN_MS, |sunset| sunset.min(start));
        let to_ms = twilight.and_then(|t| t.sunrise).map_or(end + MARGIN_MS, |sunrise| sunrise.max(end));
        let curve =
            site.map_or_else(Vec::new, |site| astro_night::curve(target, site, from_ms, to_ms, STEP_MS));

        let frames = lights
            .into_iter()
            .map(|light| NightFrame {
                file_name: light.file_name,
                size_bytes: light.size_bytes,
                start_ms: light.start_ms,
                seconds: light.seconds,
                filter: light.filter,
            })
            .collect();
        Ok(NightChart {
            night: night.to_string(),
            from_ms,
            to_ms,
            twilight,
            curve,
            frames,
            moon_illumination,
            moon_waxing,
            site_corrected,
        })
    }

    /// Aufnahmen eines Projekts in einer Nacht mit Zeitpunkt und Koordinaten, nach Zeit sortiert, doppelte einmal.
    fn night_lights(&self, project_id: i64, night: &str) -> Result<(Vec<NightLight>, u32), IndexError> {
        let conn = self.lock();
        let rejected = load_project_rejected_lights(&conn, project_id)?;
        let night_sites = NightSites::load(&conn)?;

        let mut stmt = conn.prepare(
            "SELECT li.file_name, li.size_bytes, li.date_obs, li.exposure_s, li.filter, li.ra, li.dec,
                    li.site_id, li.site_assumed
             FROM light li
             JOIN light_set ls ON ls.id = li.light_set_id
             JOIN location l ON l.id = ls.location_id
             WHERE l.project_id = ?1 AND li.night = ?2 AND ls.rejected = 0 AND li.error IS NULL",
        )?;
        let mut rows = stmt.query(rusqlite::params![project_id, night])?;
        let mut seen: HashSet<(String, i64)> = HashSet::new();
        let mut lights = Vec::new();
        let mut site_corrected: u32 = 0;
        while let Some(row) = rows.next()? {
            let file_name: String = row.get(0)?;
            let size: i64 = row.get(1)?;
            let identity = (file_name.to_lowercase(), size);
            if rejected.contains(&identity) || !seen.insert(identity) {
                continue;
            }
            let date_obs: Option<String> = row.get(2)?;
            let (Some(start_ms), Some(ra), Some(dec)) = (
                date_obs.as_deref().and_then(astro_night::parse_utc),
                row.get::<_, Option<f64>>(5)?,
                row.get::<_, Option<f64>>(6)?,
            ) else {
                continue;
            };
            if !ra.is_finite() || !dec.is_finite() {
                continue;
            }
            let site_id: Option<i64> = row.get(7)?;
            let site_assumed: bool = row.get(8)?;
            let (site, corrected) = night_sites.resolve(Some(night), site_id, site_assumed);
            if corrected {
                site_corrected += 1;
            }
            let seconds = row.get::<_, Option<f64>>(3)?.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(0.0);
            let filter = row.get::<_, Option<String>>(4)?.unwrap_or_default().trim().to_string();
            lights.push(NightLight {
                file_name,
                size_bytes: i64_to_u64(size),
                start_ms,
                seconds,
                filter,
                ra,
                dec: dec.clamp(-90.0, 90.0),
                site,
            });
        }
        lights.sort_by(|a, b| a.start_ms.cmp(&b.start_ms).then_with(|| a.file_name.cmp(&b.file_name)));
        Ok((lights, site_corrected))
    }
}

/// Häufigster Ort der Aufnahmen (gerundet gespeichert, also meist genau einer).
fn most_common_site(lights: &[NightLight]) -> Option<Site> {
    let mut counts: Vec<(Site, u32)> = Vec::new();
    for site in lights.iter().filter_map(|light| light.site) {
        match counts.iter_mut().find(|(known, _)| *known == site) {
            Some((_, count)) => *count += 1,
            None => counts.push((site, 1)),
        }
    }
    counts.into_iter().max_by_key(|(_, count)| *count).map(|(site, _)| site)
}
