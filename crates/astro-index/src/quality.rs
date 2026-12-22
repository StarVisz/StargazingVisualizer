//! Qualität der Einzelaufnahmen speichern und lesen (Tabelle `light_quality`, Stand 5).

use crate::db::{
    i64_to_u64, is_rejected_in_project, join_rel_path, load_project_rejected_lights, load_rejected_lights,
    parse_root_role,
};
use crate::model::{LightQuality, QualityCounts, QualityScope, QualityTarget, RootRole};
use crate::{IndexError, Library};
use astro_quality::{FrameQuality, Trail};
use rusqlite::{Connection, params};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Kennung einer Einzelaufnahme: Dateiname in Kleinbuchstaben und Größe.
type Identity = (String, i64);

/// Eine Kopie einer Einzelaufnahme mit allem, was Ziel, Erreichbarkeit und Messwerte brauchen.
struct LightCopy {
    id: i64,
    file_name: String,
    size: i64,
    path: PathBuf,
    role: RootRole,
    available: bool,
    rejected: bool,
    night: Option<String>,
    date_obs: Option<String>,
    filter: Option<String>,
    exposure_s: Option<f64>,
    gain: Option<f64>,
    camera: Option<String>,
}

struct TargetCandidate {
    project_id: i64,
    file_name: String,
    size_bytes: u64,
    path: PathBuf,
    role: RootRole,
    first_ms: i64,
}

impl Library {
    /// Einzelaufnahmen, die noch nicht mit Fassung `version` (oder neuer) gemessen sind und von denen gerade eine Kopie
    /// erreichbar ist. Aussortierte nie. Je Aufnahme eine Kopie, Bibliothek vor Archiv. Nach Projekt und Dateinamen
    /// sortiert, bei [`QualityScope::New`] die zuletzt aufgetauchten zuerst.
    pub fn quality_targets(&self, scope: QualityScope, version: u32) -> Result<Vec<QualityTarget>, IndexError> {
        let conn = self.lock();
        let min_version = i64::from(version);

        if let QualityScope::Project(project_id) = scope {
            let rejected = load_project_rejected_lights(&conn, project_id)?;
            let measured = measured_versions_for_project(&conn, project_id)?;
            let mut best: BTreeMap<(String, i64), LightCopy> = BTreeMap::new();
            for copy in light_copies(&conn, project_id)? {
                if !copy.available || copy.rejected {
                    continue;
                }
                let key = (copy.file_name.to_lowercase(), copy.size);
                if rejected.contains(&key) {
                    continue;
                }
                if measured.get(&key).is_some_and(|known| *known >= min_version) {
                    continue;
                }
                let better = match best.get(&key) {
                    None => true,
                    Some(current) => {
                        (copy.role != RootRole::Library, &copy.path)
                            < (current.role != RootRole::Library, &current.path)
                    }
                };
                if better {
                    best.insert(key, copy);
                }
            }
            return Ok(best
                .into_values()
                .map(|copy| QualityTarget {
                    project_id,
                    file_name: copy.file_name,
                    size_bytes: i64_to_u64(copy.size),
                    path: copy.path,
                })
                .collect());
        }

        let only_new = scope == QualityScope::New;
        let measured = load_all_measured_versions(&conn)?;
        let seen_new = if only_new { load_new_seen(&conn)? } else { HashMap::new() };
        if only_new && seen_new.is_empty() && !measured.values().any(|&v| v < min_version) {
            return Ok(Vec::new());
        }
        let rejected = load_rejected_lights(&conn)?;

        let mut best: HashMap<Identity, TargetCandidate> = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT l.project_id, li.file_name, li.size_bytes, r.path, l.folder, ls.rel_path, r.role
                 FROM light li
                 JOIN light_set ls ON ls.id = li.light_set_id
                 JOIN location l ON l.id = ls.location_id
                 JOIN root r ON r.id = l.root_id
                 WHERE r.online = 1 AND l.present = 1 AND ls.state = 'present'
                   AND ls.rejected = 0 AND li.error IS NULL",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let project_id: i64 = row.get(0)?;
                let file_name: String = row.get(1)?;
                let size: i64 = row.get(2)?;
                let key = (file_name.to_lowercase(), size);
                if is_rejected_in_project(&rejected, project_id, &key) {
                    continue;
                }
                let known_version = measured.get(&key).copied();
                if known_version.is_some_and(|v| v >= min_version) {
                    continue;
                }
                let first_ms = if only_new { seen_new.get(&key).copied().unwrap_or(0) } else { 0 };
                if only_new && known_version.is_none() && first_ms <= 0 {
                    continue;
                }

                let root: String = row.get(3)?;
                let folder: String = row.get(4)?;
                let rel_path: String = row.get(5)?;
                let role_str: String = row.get(6)?;
                let role = parse_root_role(&role_str)?;
                let path = join_rel_path(Path::new(&root), &folder, &rel_path).join(&file_name);
                let candidate = TargetCandidate {
                    project_id,
                    file_name,
                    size_bytes: i64_to_u64(size),
                    path,
                    role,
                    first_ms,
                };
                let better = match best.get(&key) {
                    None => true,
                    Some(current) => {
                        (candidate.project_id, candidate.role != RootRole::Library, &candidate.path)
                            < (current.project_id, current.role != RootRole::Library, &current.path)
                    }
                };
                if better {
                    best.insert(key, candidate);
                }
            }
        }

        let mut list: Vec<TargetCandidate> = best.into_values().collect();
        if only_new {
            list.sort_by(|a, b| {
                b.first_ms
                    .cmp(&a.first_ms)
                    .then_with(|| a.project_id.cmp(&b.project_id))
                    .then_with(|| a.file_name.to_lowercase().cmp(&b.file_name.to_lowercase()))
                    .then_with(|| a.file_name.cmp(&b.file_name))
                    .then_with(|| a.size_bytes.cmp(&b.size_bytes))
            });
        } else {
            list.sort_by(|a, b| {
                a.project_id
                    .cmp(&b.project_id)
                    .then_with(|| a.file_name.to_lowercase().cmp(&b.file_name.to_lowercase()))
                    .then_with(|| a.file_name.cmp(&b.file_name))
                    .then_with(|| a.size_bytes.cmp(&b.size_bytes))
            });
        }
        Ok(list
            .into_iter()
            .map(|item| QualityTarget {
                project_id: item.project_id,
                file_name: item.file_name,
                size_bytes: item.size_bytes,
                path: item.path,
            })
            .collect())
    }

    /// Wie viele Einzelaufnahmen gemessen sind (alle Projekte zusammen, jede Aufnahme einmal).
    pub fn quality_counts(&self, version: u32) -> Result<QualityCounts, IndexError> {
        let conn = self.lock();
        let rejected = load_rejected_lights(&conn)?;
        let measured = load_all_measured_versions(&conn)?;

        let mut seen: HashMap<Identity, bool> = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT l.project_id, li.file_name, li.size_bytes, r.online, l.present, ls.state
                 FROM light li
                 JOIN light_set ls ON ls.id = li.light_set_id
                 JOIN location l ON l.id = ls.location_id
                 JOIN root r ON r.id = l.root_id
                 WHERE ls.rejected = 0 AND li.error IS NULL",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let project_id: i64 = row.get(0)?;
                let file_name: String = row.get(1)?;
                let size_bytes: i64 = row.get(2)?;
                let key = (file_name.to_lowercase(), size_bytes);
                if is_rejected_in_project(&rejected, project_id, &key) {
                    continue;
                }
                let online: bool = row.get(3)?;
                let present: bool = row.get(4)?;
                let state: String = row.get(5)?;
                let available = online && present && state == "present";
                seen.entry(key)
                    .and_modify(|reachable| *reachable |= available)
                    .or_insert(available);
            }
        }

        let min_version = i64::from(version);
        let mut counts = QualityCounts::default();
        for (key, reachable) in seen {
            counts.total += 1;
            if measured.get(&key).is_some_and(|&v| v >= min_version) {
                counts.measured += 1;
            } else if reachable {
                counts.pending += 1;
            }
        }
        Ok(counts)
    }

    /// Merkt, dass der Nutzer Aufnahmen durchgesehen und behalten hat, oder nimmt das zurück (alle oder keine).
    pub fn set_kept(&self, lights: &[(String, u64)], kept: bool, now_ms: i64) -> Result<(), IndexError> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        {
            let mut insert =
                tx.prepare("INSERT OR REPLACE INTO light_kept (file_name, size_bytes, kept_ms) VALUES (?1, ?2, ?3)")?;
            let mut delete = tx.prepare("DELETE FROM light_kept WHERE file_name = ?1 AND size_bytes = ?2")?;
            for (file_name, size_bytes) in lights {
                let size = i64::try_from(*size_bytes).map_err(|_| IndexError::Invalid("Datei zu groß".into()))?;
                if kept {
                    insert.execute(params![file_name, size, now_ms])?;
                } else {
                    delete.execute(params![file_name, size])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Merkt das Ergebnis einer Messung. `Err` mit Meldung, wenn die Datei nicht messbar war.
    pub fn store_quality(
        &self,
        file_name: &str,
        size_bytes: u64,
        version: u32,
        measured_ms: i64,
        result: Result<&FrameQuality, &str>,
    ) -> Result<(), IndexError> {
        let size = i64::try_from(size_bytes).map_err(|_| IndexError::Invalid("Datei zu groß".into()))?;
        let conn = self.lock();
        match result {
            Ok(quality) => {
                let trails = serde_json::to_string(&quality.trails)?;
                conn.execute(
                    "INSERT OR REPLACE INTO light_quality (file_name, size_bytes, version, measured_ms, background,
                         noise, stars, saturated, fwhm, hfd, eccentricity, trails, pixel_scale, error)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, NULL)",
                    params![
                        file_name,
                        size,
                        version,
                        measured_ms,
                        finite(quality.background),
                        finite(quality.noise),
                        quality.stars,
                        quality.saturated,
                        quality.fwhm.and_then(finite),
                        quality.hfd.and_then(finite),
                        quality.eccentricity.and_then(finite),
                        trails,
                        quality.pixel_scale.and_then(finite),
                    ],
                )?;
            }
            Err(message) => {
                conn.execute(
                    "INSERT OR REPLACE INTO light_quality (file_name, size_bytes, version, measured_ms, error)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![file_name, size, version, measured_ms, message],
                )?;
            }
        }
        Ok(())
    }

    /// Alle Einzelaufnahmen eines Projekts (doppelte einmal) mit Messwerten der Fassung `version` oder neuer,
    /// nach Aufnahmezeit sortiert.
    pub fn project_quality(&self, project_id: i64, version: u32) -> Result<Vec<LightQuality>, IndexError> {
        struct AggregatedLight {
            best: LightCopy,
            /// Eine erreichbare Kopie liegt in `lights`.
            in_lights: bool,
            /// Eine erreichbare Kopie liegt in `aussortiert`.
            in_rejected: bool,
            rejected: bool,
        }

        let conn = self.lock();
        let mut lights: BTreeMap<(String, i64), AggregatedLight> = BTreeMap::new();
        for copy in light_copies(&conn, project_id)? {
            let key = (copy.file_name.to_lowercase(), copy.size);
            let rejected = copy.rejected;
            let (in_lights, in_rejected) = (copy.available && !rejected, copy.available && rejected);
            match lights.get_mut(&key) {
                Some(agg) => {
                    agg.in_lights |= in_lights;
                    agg.in_rejected |= in_rejected;
                    agg.rejected |= rejected;
                    if copy_rank(&copy) > copy_rank(&agg.best) {
                        agg.best = copy;
                    }
                }
                None => {
                    lights.insert(key, AggregatedLight { best: copy, in_lights, in_rejected, rejected });
                }
            }
        }
        let stored = stored_quality(&conn, project_id, version)?;
        let kept = kept_lights(&conn)?;
        let mut out: Vec<LightQuality> = lights
            .into_iter()
            .map(|(key, agg)| {
                let (quality, error) = match stored.get(&key) {
                    Some(Ok(quality)) => (Some(quality.clone()), None),
                    Some(Err(message)) => (None, Some(message.clone())),
                    None => (None, None),
                };
                let copy = agg.best;
                LightQuality {
                    light_id: copy.id,
                    size_bytes: i64_to_u64(copy.size),
                    rejected: agg.rejected,
                    kept: kept.contains(&key),
                    start_ms: copy.date_obs.as_deref().and_then(astro_night::parse_utc),
                    file_name: copy.file_name,
                    night: copy.night,
                    filter: copy.filter.unwrap_or_default().trim().to_string(),
                    exposure_s: copy.exposure_s.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(0.0),
                    gain: copy.gain.filter(|v| v.is_finite()),
                    camera: copy.camera,
                    // Zurücklegen lässt sich nur, was in `aussortiert` gerade erreichbar ist: Eine zweite Kopie in
                    // `lights` auf einem anderen Laufwerk hilft dabei nicht.
                    reachable: if agg.rejected { agg.in_rejected } else { agg.in_lights },
                    quality,
                    error,
                }
            })
            .collect();
        out.sort_by(|a, b| a.start_ms.cmp(&b.start_ms).then_with(|| a.file_name.cmp(&b.file_name)));
        Ok(out)
    }
}

/// Alle behaltenen Aufnahmen. Die Tabelle bleibt klein, sie wächst nur von Hand.
fn kept_lights(conn: &Connection) -> Result<HashSet<Identity>, IndexError> {
    let mut stmt = conn.prepare("SELECT file_name, size_bytes FROM light_kept")?;
    let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?.to_lowercase(), row.get::<_, i64>(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Rang einer Kopie für `LightQuality::light_id`: erreichbar vor nicht erreichbar, dann Bibliothek vor Archiv.
fn copy_rank(copy: &LightCopy) -> (bool, bool, Reverse<i64>) {
    (copy.available, copy.role == RootRole::Library, Reverse(copy.id))
}

/// Alle Kopien aller Einzelaufnahmen eines Projekts.
fn light_copies(conn: &Connection, project_id: i64) -> Result<Vec<LightCopy>, IndexError> {
    let mut stmt = conn.prepare(
        "SELECT li.id, li.file_name, li.size_bytes, r.path, l.folder, ls.rel_path, r.role, r.online, l.present,
                ls.state, ls.rejected, li.night, li.date_obs, li.filter, li.exposure_s, li.gain, li.camera
         FROM light li
         JOIN light_set ls ON ls.id = li.light_set_id
         JOIN location l ON l.id = ls.location_id
         JOIN root r ON r.id = l.root_id
         WHERE l.project_id = ?1 AND li.error IS NULL
         ORDER BY li.file_name, li.id",
    )?;
    let mut rows = stmt.query([project_id])?;
    let mut copies = Vec::new();
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let file_name: String = row.get(1)?;
        let root: String = row.get(3)?;
        let folder: String = row.get(4)?;
        let rel_path: String = row.get(5)?;
        let role: String = row.get(6)?;
        let online: bool = row.get(7)?;
        let present: bool = row.get(8)?;
        let state: String = row.get(9)?;
        let rejected: bool = row.get(10)?;
        copies.push(LightCopy {
            id,
            path: join_rel_path(Path::new(&root), &folder, &rel_path).join(&file_name),
            file_name,
            size: row.get(2)?,
            role: parse_root_role(&role)?,
            available: online && present && state == "present",
            rejected,
            night: row.get(11)?,
            date_obs: row.get(12)?,
            filter: row.get(13)?,
            exposure_s: row.get(14)?,
            gain: row.get(15)?,
            camera: row.get(16)?,
        });
    }
    Ok(copies)
}

/// Fassung der vorhandenen Messungen je Aufnahme des Projekts.
fn measured_versions_for_project(
    conn: &Connection,
    project_id: i64,
) -> Result<HashMap<Identity, i64>, IndexError> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT q.file_name, q.size_bytes, q.version
         FROM location l
         JOIN light_set ls ON ls.location_id = l.id
         JOIN light li ON li.light_set_id = ls.id
         JOIN light_quality q ON q.file_name = li.file_name AND q.size_bytes = li.size_bytes
         WHERE l.project_id = ?1",
    )?;
    let rows = stmt.query_map([project_id], |r| {
        Ok((r.get::<_, String>(0)?.to_lowercase(), r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))
    })?;
    let mut out = HashMap::new();
    for row in rows {
        let (name, size, version) = row?;
        out.insert((name, size), version);
    }
    Ok(out)
}

/// Fassung aller gespeicherten Messungen.
fn load_all_measured_versions(conn: &Connection) -> Result<HashMap<Identity, i64>, IndexError> {
    let mut stmt = conn.prepare("SELECT file_name, size_bytes, version FROM light_quality")?;
    let mut rows = stmt.query([])?;
    let mut out = HashMap::new();
    while let Some(row) = rows.next()? {
        let name: String = row.get(0)?;
        let size: i64 = row.get(1)?;
        let version: i64 = row.get(2)?;
        out.insert((name.to_lowercase(), size), version);
    }
    Ok(out)
}

/// Erstes Auftauchen aller nach dem Bestand hinzugekommenen Aufnahmen.
fn load_new_seen(conn: &Connection) -> Result<HashMap<Identity, i64>, IndexError> {
    let mut stmt = conn.prepare("SELECT file_name, size_bytes, first_ms FROM light_seen WHERE first_ms > 0")?;
    let mut rows = stmt.query([])?;
    let mut out = HashMap::new();
    while let Some(row) = rows.next()? {
        let name: String = row.get(0)?;
        let size: i64 = row.get(1)?;
        let first_ms: i64 = row.get(2)?;
        out.insert((name.to_lowercase(), size), first_ms);
    }
    Ok(out)
}

/// Gespeicherte Messungen der Fassung `version` oder neuer zu den Aufnahmen eines Projekts.
fn stored_quality(
    conn: &Connection,
    project_id: i64,
    version: u32,
) -> Result<HashMap<Identity, Result<FrameQuality, String>>, IndexError> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT q.file_name, q.size_bytes, q.background, q.noise, q.stars, q.saturated, q.fwhm, q.hfd,
                q.eccentricity, q.trails, q.pixel_scale, q.error
         FROM location l
         JOIN light_set ls ON ls.location_id = l.id
         JOIN light li ON li.light_set_id = ls.id
         JOIN light_quality q ON q.file_name = li.file_name AND q.size_bytes = li.size_bytes
         WHERE l.project_id = ?1 AND q.version >= ?2",
    )?;
    let mut rows = stmt.query(params![project_id, version])?;
    let mut out = HashMap::new();
    while let Some(row) = rows.next()? {
        let key = (row.get::<_, String>(0)?.to_lowercase(), row.get::<_, i64>(1)?);
        let error: Option<String> = row.get(11)?;
        let value = match error {
            Some(message) => Err(message),
            None => {
                let trails_json: String = row.get(9)?;
                let trails: Vec<Trail> = serde_json::from_str(&trails_json)?;
                Ok(FrameQuality {
                    background: row.get::<_, Option<f64>>(2)?.unwrap_or(f64::NAN) as f32,
                    noise: row.get::<_, Option<f64>>(3)?.unwrap_or(f64::NAN) as f32,
                    stars: row.get::<_, Option<u32>>(4)?.unwrap_or(0),
                    saturated: row.get::<_, Option<u32>>(5)?.unwrap_or(0),
                    fwhm: row.get::<_, Option<f64>>(6)?.map(|v| v as f32),
                    hfd: row.get::<_, Option<f64>>(7)?.map(|v| v as f32),
                    eccentricity: row.get::<_, Option<f64>>(8)?.map(|v| v as f32),
                    trails,
                    pixel_scale: row.get::<_, Option<f64>>(10)?.map(|v| v as f32),
                })
            }
        };
        out.insert(key, value);
    }
    Ok(out)
}

/// SQLite speichert kein NaN; nicht endliche Werte werden zu NULL.
fn finite(value: f32) -> Option<f64> {
    value.is_finite().then_some(f64::from(value))
}
