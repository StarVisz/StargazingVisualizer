//! Planung (Stand 10): Standorte (aus den Aufnahmeorten oder selbst gesetzt), angenommene Orte je Projekt,
//! Zielzeiten je Projekt, Merkliste.
//!
//! Der Aufnahmeort verlässt das Crate nur über [`Library::place_site`] (Rechnen, Wetter) und
//! [`Library::place_positions`] (Kartenansicht). In Fehlermeldungen, `PlaceCard`, `AssumedPlace` und `PlaceSky`
//! steht er nie.

use crate::db::{DataStamp, is_rejected_in_project, load_project_rejected_lights, load_rejected_lights};
use crate::model::{
    AssumedPlace, FramePlan, NewWish, PlaceCard, PlacePosition, PlaceSettings, PlaceSky, Wish,
};
use crate::sky::NightSites;
use crate::{IndexError, Library};
use astro_night::{
    Equatorial, Site, angular_separation, horizontal, julian_day, parse_utc, precess_from_j2000,
};
use astro_plan::{DIRECTIONS, DirectionChoice, Sight, Sighting};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

/// Orte bis zu diesem Abstand gehören zu einem Standort. Der Index rundet Orte auf 0,01°, das sind rund 1,1 km in der
/// Breite und 0,7 km in der Länge.
pub const PLACE_RADIUS_KM: f64 = 1.0;
/// Einstellung: Kennung des voreingestellten Standorts.
pub const DEFAULT_PLACE_SETTING: &str = "standort";
/// Erlaubte Zielzeiten in Sekunden: 10 Minuten bis 100 Stunden.
pub const GOAL_RANGE: std::ops::RangeInclusive<u32> = 600..=360_000;

/// Mindestabstand zwischen zwei Standorten in Kilometern (50 m).
const MIN_PLACE_DISTANCE_KM: f64 = 0.05;
const MAX_PLACE_NAME_CHARS: usize = 60;
const MAX_GOAL_FILTER_CHARS: usize = 20;
const MAX_WISH_TITLE_CHARS: usize = 120;
const MAX_FRAME_SCOPE_CHARS: usize = 20;
const MAX_TRACK_GAP_MS: i64 = 20 * 60 * 1_000;
const MAX_TRACK_JUMP_DEG: f64 = 2.0;
const MIN_TRACK_FRAMES: usize = 5;
const MAX_TRACK_POINTS: usize = 24;
const MS_PER_DAY: i64 = 86_400_000;
const HALF_DAY_MS: i64 = 43_200_000;

struct StoredPlace {
    name: Option<String>,
    roof: bool,
    directions: [DirectionChoice; DIRECTIONS],
    manual: bool,
}

struct SiteAcc {
    frames: u32,
    nights: BTreeSet<String>,
}

struct SiteCandidate {
    site_id: i64,
    site: Site,
    frames: u32,
    pinned: bool,
    nights: BTreeSet<String>,
}

struct ResolvedPlace {
    id: i64,
    site: Site,
    members: Vec<i64>,
    frames: u32,
    nights: BTreeSet<String>,
}

/// Was [`Library::places`] und [`Library::place_sky`] aus dem Index brauchen.
pub(crate) struct PlaceData {
    /// Der voreingestellte zuerst.
    groups: Vec<ResolvedPlace>,
    stored: HashMap<i64, StoredPlace>,
    lights: Vec<RawSkyLight>,
}

struct RawSkyLight {
    site_id: i64,
    mid_ms: i64,
    eq: Equatorial,
}

struct SkyPoint {
    mid_ms: i64,
    eq: Equatorial,
    sight: Sight,
}

impl Library {
    /// Standorte, der voreingestellte zuerst, dann nach Aufnahmen absteigend.
    pub fn places(&self) -> Result<Vec<PlaceCard>, IndexError> {
        let data = self.place_data()?;
        let (groups, stored) = (&data.groups, &data.stored);
        let Some(default_site) = groups.first().map(|g| g.site) else {
            return Ok(Vec::new());
        };

        let cards = groups
            .iter()
            .enumerate()
            .map(|(idx, group)| {
                let is_default = idx == 0;
                let distance_km =
                    if is_default { 0.0 } else { astro_plan::distance_km(default_site, group.site) };
                let saved = stored.get(&group.id);
                let first_night = group.nights.first().cloned();
                let last_night = group.nights.last().cloned();
                let nights = u32::try_from(group.nights.len()).unwrap_or(u32::MAX);
                PlaceCard {
                    id: group.id,
                    name: saved.and_then(|s| s.name.clone()),
                    roof: saved.is_some_and(|s| s.roof),
                    directions: saved.map_or([DirectionChoice::Learned; DIRECTIONS], |s| s.directions),
                    is_default,
                    manual: saved.is_some_and(|s| s.manual),
                    nights,
                    frames: group.frames,
                    first_night,
                    last_night,
                    distance_km,
                }
            })
            .collect();
        Ok(cards)
    }

    /// Genauer Ort jedes Standorts in derselben Reihenfolge wie [`Library::places`]. Nur für die Kartenansicht.
    pub fn place_positions(&self) -> Result<Vec<PlacePosition>, IndexError> {
        Ok(self
            .place_data()?
            .groups
            .iter()
            .map(|g| PlacePosition { id: g.id, latitude: g.site.latitude, longitude: g.site.longitude })
            .collect())
    }

    /// Legt einen selbst gesetzten Standort an und gibt seine Kennung zurück.
    pub fn add_place(&self, latitude: f64, longitude: f64, name: Option<&str>) -> Result<i64, IndexError> {
        let site = normalize_place_coords(latitude, longitude)?;
        let name = validate_place_name(name)?;
        let directions_json = serde_json::to_string(&[DirectionChoice::Learned; DIRECTIONS])?;

        let mut conn = self.lock();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (groups, _) = resolve_places(&tx)?;
        if groups.iter().any(|g| astro_plan::distance_km(g.site, site) < MIN_PLACE_DISTANCE_KM) {
            return Err(IndexError::Invalid("Hier gibt es schon einen Standort".into()));
        }
        let site_id = ensure_site(&tx, site)?;
        if has_place_row(&tx, site_id)? {
            return Err(IndexError::Invalid("Hier gibt es schon einen Standort".into()));
        }
        tx.execute(
            "INSERT INTO place (site_id, name, roof, directions, manual) VALUES (?1, ?2, 0, ?3, 1)",
            params![site_id, name, directions_json],
        )?;
        assign_assumed_places(&tx)?;
        tx.commit()?;
        Ok(site_id)
    }

    /// Verschiebt einen selbst gesetzten Standort an einen neuen Ort und gibt die neue Kennung zurück.
    pub fn move_place(&self, place: i64, latitude: f64, longitude: f64) -> Result<i64, IndexError> {
        let target_site = normalize_place_coords(latitude, longitude)?;

        let mut conn = self.lock();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (groups, stored) = resolve_ordered_places(&tx)?;
        let Some(current) = groups.iter().find(|g| g.id == place) else {
            return Err(IndexError::NotFound(format!("Standort {place}")));
        };
        if !stored.get(&place).is_some_and(|s| s.manual) {
            return Err(IndexError::Invalid(
                "Dieser Standort kommt aus deinen Aufnahmen und lässt sich nicht verschieben".into(),
            ));
        }
        if current.site == target_site {
            return Ok(place);
        }
        if groups
            .iter()
            .any(|g| g.id != place && astro_plan::distance_km(g.site, target_site) < MIN_PLACE_DISTANCE_KM)
        {
            return Err(IndexError::Invalid("Hier gibt es schon einen Standort".into()));
        }
        let new_id = ensure_site(&tx, target_site)?;
        if new_id == place {
            return Ok(place);
        }
        if has_place_row(&tx, new_id)? {
            return Err(IndexError::Invalid("Hier gibt es schon einen Standort".into()));
        }

        let (name, roof, directions): (Option<String>, bool, String) =
            tx.query_row("SELECT name, roof, directions FROM place WHERE site_id = ?1", [place], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?;
        tx.execute(
            "INSERT INTO place (site_id, name, roof, directions, manual) VALUES (?1, ?2, ?3, ?4, 1)",
            params![new_id, name, roof, directions],
        )?;
        tx.execute("DELETE FROM place WHERE site_id = ?1", [place])?;
        tx.execute("UPDATE project_place SET site_id = ?1 WHERE site_id = ?2", params![new_id, place])?;
        tx.execute(
            "UPDATE light SET site_id = ?1 WHERE site_id = ?2 AND site_assumed != 0",
            params![new_id, place],
        )?;
        tx.execute(
            "UPDATE project_memory SET place_site_id = ?1 WHERE place_site_id = ?2",
            params![new_id, place],
        )?;
        // Ohne eigene Wahl steht der voreingestellte nur durch seine Kennung vorn, und die ändert sich hier.
        let was_first = groups.len() > 1 && groups.first().is_some_and(|g| g.id == place);
        if was_first || saved_default_place(&tx)? == Some(place) {
            tx.execute(
                "INSERT INTO setting (key, value) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                params![DEFAULT_PLACE_SETTING, new_id.to_string()],
            )?;
        }
        delete_unused_site(&tx, place)?;
        refresh_assumed_nights(&tx)?;
        tx.commit()?;
        Ok(new_id)
    }

    /// Löscht einen selbst gesetzten Standort.
    pub fn remove_place(&self, place: i64) -> Result<(), IndexError> {
        let mut conn = self.lock();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (groups, stored) = resolve_places(&tx)?;
        if !groups.iter().any(|g| g.id == place) {
            return Err(IndexError::NotFound(format!("Standort {place}")));
        }
        if !stored.get(&place).is_some_and(|s| s.manual) {
            return Err(IndexError::Invalid(
                "Dieser Standort kommt aus deinen Aufnahmen und lässt sich nicht löschen".into(),
            ));
        }
        tx.execute("DELETE FROM place WHERE site_id = ?1", [place])?;
        if saved_default_place(&tx)? == Some(place) {
            tx.execute("DELETE FROM setting WHERE key = ?1", [DEFAULT_PLACE_SETTING])?;
        }
        tx.execute("DELETE FROM project_place WHERE site_id = ?1", [place])?;
        tx.execute(
            "UPDATE light SET site_id = NULL, site_assumed = 0 WHERE site_id = ?1 AND site_assumed != 0",
            [place],
        )?;
        let cleared_memory =
            tx.execute("UPDATE project_memory SET place_site_id = NULL WHERE place_site_id = ?1", [place])?;
        if cleared_memory > 0 {
            tx.execute(
                "DELETE FROM project_memory
                 WHERE place_site_id IS NULL
                   AND title IS NULL
                   AND TRIM(notes) = ''
                   AND status_ms IS NULL
                   AND main_image IS NULL
                   AND solved = '[]'
                   AND goals = '{}'",
                [],
            )?;
        }
        delete_unused_site(&tx, place)?;
        assign_assumed_places(&tx)?;
        tx.commit()?;
        Ok(())
    }

    /// Ort zum Rechnen. Unbekannter Standort: `NotFound`.
    pub fn place_site(&self, place: i64) -> Result<Site, IndexError> {
        self.place_data()?
            .groups
            .iter()
            .find(|g| g.id == place)
            .map(|g| g.site)
            .ok_or_else(|| IndexError::NotFound(format!("Standort {place}")))
    }

    /// Richtungen aller Aufnahmen an diesem Standort und ihre Bahnen. Unbekannter Standort: `NotFound`.
    pub fn place_sky(&self, place: i64) -> Result<PlaceSky, IndexError> {
        let data = self.place_data()?;
        let Some(group) = data.groups.iter().find(|g| g.id == place) else {
            return Err(IndexError::NotFound(format!("Standort {place}")));
        };
        let members: HashSet<i64> = group.members.iter().copied().collect();
        Ok(compute_place_sky(group.site, &members, &data.lights))
    }

    /// Standorte und Aufnahmen aus einem Durchgang. Eine Ansicht fragt sie mehrfach und gleichzeitig ab, deshalb bleibt
    /// der letzte Stand gemerkt, bis sich in der Datenbank irgendetwas ändert.
    fn place_data(&self) -> Result<Arc<PlaceData>, IndexError> {
        let conn = self.lock();
        // Vor dem Lesen: Schreibt der Scan mittendrin, passt der Stempel beim nächsten Mal nicht mehr.
        let stamp = DataStamp::of(&conn)?;
        let mut cached = self.places.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((known, data)) = cached.as_ref()
            && *known == stamp
        {
            return Ok(Arc::clone(data));
        }
        let mut lights = Vec::new();
        let (groups, stored) = order_places(&conn, read_places(&conn, Some(&mut lights))?)?;
        let data = Arc::new(PlaceData { groups, stored, lights });
        *cached = Some((stamp, Arc::clone(&data)));
        Ok(data)
    }

    /// Speichert Name, Dach und Richtungen. Ein leerer Name zählt als keiner.
    pub fn set_place(&self, place: i64, settings: &PlaceSettings) -> Result<(), IndexError> {
        let name = validate_place_name(settings.name.as_deref())?;
        let directions_json = serde_json::to_string(&settings.directions)?;

        let conn = self.lock();
        let (groups, _) = resolve_places(&conn)?;
        if !groups.iter().any(|g| g.id == place) {
            return Err(IndexError::NotFound(format!("Standort {place}")));
        }
        conn.execute(
            "INSERT INTO place (site_id, name, roof, directions)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (site_id) DO UPDATE SET
                 name = excluded.name,
                 roof = excluded.roof,
                 directions = excluded.directions",
            params![place, name, settings.roof, directions_json],
        )?;
        Ok(())
    }

    pub fn set_default_place(&self, place: i64) -> Result<(), IndexError> {
        let conn = self.lock();
        let (groups, _) = resolve_places(&conn)?;
        if !groups.iter().any(|g| g.id == place) {
            return Err(IndexError::NotFound(format!("Standort {place}")));
        }
        conn.execute(
            "INSERT INTO setting (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![DEFAULT_PLACE_SETTING, place.to_string()],
        )?;
        Ok(())
    }

    /// `None`, wenn alle Aufnahmen des Projekts ihren Ort selbst nennen.
    pub fn assumed_place(&self, project: i64) -> Result<Option<AssumedPlace>, IndexError> {
        let conn = self.lock();
        let exists: bool = conn
            .query_row("SELECT 1 FROM project WHERE id = ?1", [project], |_| Ok(true))
            .optional()?
            .unwrap_or(false);
        if !exists {
            return Err(IndexError::NotFound(format!("Projekt {project}")));
        }

        let rejected = load_project_rejected_lights(&conn, project)?;
        let mut seen: HashSet<(String, i64)> = HashSet::new();
        let mut light_site_id: Option<i64> = None;
        {
            let mut stmt = conn.prepare(
                "SELECT li.file_name, li.size_bytes, li.site_id
                 FROM light li
                 JOIN light_set ls ON ls.id = li.light_set_id
                 JOIN location l ON l.id = ls.location_id
                 WHERE l.project_id = ?1
                   AND li.error IS NULL
                   AND ls.rejected = 0
                   AND (li.site_id IS NULL OR li.site_assumed != 0)",
            )?;
            let mut rows = stmt.query([project])?;
            while let Some(row) = rows.next()? {
                let file_name: String = row.get(0)?;
                let size_bytes: i64 = row.get(1)?;
                let identity = (file_name.to_lowercase(), size_bytes);
                if rejected.contains(&identity) {
                    continue;
                }
                if light_site_id.is_none() {
                    light_site_id = row.get(2)?;
                }
                seen.insert(identity);
            }
        }
        let frames = u32::try_from(seen.len()).unwrap_or(u32::MAX);
        if frames == 0 {
            return Ok(None);
        }

        let stored_pp: Option<(i64, bool)> = conn
            .query_row("SELECT site_id, manual FROM project_place WHERE project_id = ?1", [project], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        let raw_site_id = stored_pp.map(|(site_id, _)| site_id).or(light_site_id);
        let place = match raw_site_id {
            Some(site_id) => {
                let (groups, _) = resolve_places(&conn)?;
                group_id_for_site(&groups, site_id)
            }
            None => None,
        };
        let manual = place.is_some() && stored_pp.is_some_and(|(_, manual)| manual);
        Ok(Some(AssumedPlace { place, frames, manual }))
    }

    /// Wählt den Standort für die Aufnahmen ohne Ortsangabe. Unbekanntes Projekt oder unbekannter Standort: `NotFound`.
    pub fn set_assumed_place(&self, project: i64, place: i64) -> Result<(), IndexError> {
        let mut conn = self.lock();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let project_exists: bool = tx
            .query_row("SELECT 1 FROM project WHERE id = ?1", [project], |_| Ok(true))
            .optional()?
            .unwrap_or(false);
        if !project_exists {
            return Err(IndexError::NotFound(format!("Projekt {project}")));
        }
        let (groups, _) = resolve_places(&tx)?;
        if !groups.iter().any(|g| g.id == place) {
            return Err(IndexError::NotFound(format!("Standort {place}")));
        }

        let old_site: Option<i64> = tx
            .query_row("SELECT site_id FROM project_place WHERE project_id = ?1", [project], |r| r.get(0))
            .optional()?;
        tx.execute(
            "INSERT INTO project_place (project_id, site_id, manual) VALUES (?1, ?2, 1)
             ON CONFLICT (project_id) DO UPDATE SET site_id = excluded.site_id, manual = 1",
            params![project, place],
        )?;
        apply_project_assumed_site(&tx, project, place)?;
        if let Some(old_id) = old_site
            && old_id != place
        {
            delete_unused_site(&tx, old_id)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Geänderte Zielzeiten in Sekunden je Projekt und Filter, Filter in Großbuchstaben.
    pub fn goals(&self) -> Result<HashMap<i64, BTreeMap<String, u32>>, IndexError> {
        let conn = self.lock();
        let mut stmt = conn.prepare("SELECT project_id, filter, seconds FROM goal")?;
        let mut rows = stmt.query([])?;
        let mut out: HashMap<i64, BTreeMap<String, u32>> = HashMap::new();
        while let Some(row) = rows.next()? {
            let project_id: i64 = row.get(0)?;
            let filter: String = row.get(1)?;
            let seconds: i64 = row.get(2)?;
            let filter = filter.trim().to_uppercase();
            if !filter.is_empty()
                && let Ok(secs) = u32::try_from(seconds)
            {
                out.entry(project_id).or_default().insert(filter, secs);
            }
        }
        Ok(out)
    }

    /// Setzt eine Zielzeit, `None` kehrt zum Vorschlag zurück. Außerhalb von [`GOAL_RANGE`]: `Invalid`.
    pub fn set_goal(&self, project_id: i64, filter: &str, seconds: Option<u32>) -> Result<(), IndexError> {
        let filter = filter.trim().to_uppercase();
        if filter.is_empty() || filter.chars().count() > MAX_GOAL_FILTER_CHARS {
            return Err(IndexError::Invalid(format!(
                "Filter muss zwischen 1 und {MAX_GOAL_FILTER_CHARS} Zeichen lang sein"
            )));
        }
        if let Some(secs) = seconds
            && !GOAL_RANGE.contains(&secs)
        {
            return Err(IndexError::Invalid(
                "Die Zielzeit liegt zwischen 10 Minuten und 100 Stunden".to_owned(),
            ));
        }

        let conn = self.lock();
        let exists: bool = conn
            .query_row("SELECT 1 FROM project WHERE id = ?1", [project_id], |_| Ok(true))
            .optional()?
            .unwrap_or(false);
        if !exists {
            return Err(IndexError::NotFound(format!("Projekt {project_id}")));
        }

        match seconds {
            Some(secs) => {
                conn.execute(
                    "INSERT OR REPLACE INTO goal (project_id, filter, seconds) VALUES (?1, ?2, ?3)",
                    params![project_id, filter, secs],
                )?;
            }
            None => {
                conn.execute(
                    "DELETE FROM goal WHERE project_id = ?1 AND filter = ?2",
                    params![project_id, filter],
                )?;
            }
        }
        Ok(())
    }

    /// Merkliste, neueste zuerst.
    pub fn wishes(&self) -> Result<Vec<Wish>, IndexError> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id, object_id, title, code, ra, dec, note, frame, added_ms
             FROM wish
             ORDER BY added_ms DESC, id DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            let frame_json: Option<String> = row.get(7)?;
            let frame = frame_json
                .as_deref()
                .and_then(|json| serde_json::from_str::<FramePlan>(json).ok())
                .filter(|plan| validate_frame(plan).is_ok());
            Ok(Wish {
                id: row.get(0)?,
                object_id: row.get(1)?,
                title: row.get(2)?,
                code: row.get(3)?,
                ra: row.get(4)?,
                dec: row.get(5)?,
                note: row.get(6)?,
                frame,
                added_ms: row.get(8)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Merkt ein Ziel und gibt seine Kennung zurück. Steht das Katalogobjekt schon auf der Liste, wird der Eintrag
    /// aktualisiert: `frame` und `note` nur, wenn sie angegeben sind, `added_ms` bleibt.
    pub fn save_wish(&self, wish: &NewWish, now_ms: i64) -> Result<i64, IndexError> {
        let title = validate_wish_title(&wish.title)?;
        validate_coords(wish.ra, wish.dec)?;
        if let Some(ref frame) = wish.frame {
            validate_frame(frame)?;
        }
        let object_id = wish.object_id.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let code = wish.code.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let frame_json = wish.frame.as_ref().map(serde_json::to_string).transpose()?;

        let mut conn = self.lock();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id = if let Some(object_id) = object_id {
            let existing_id: Option<i64> = tx
                .query_row("SELECT id FROM wish WHERE object_id = ?1", [object_id], |r| r.get(0))
                .optional()?;
            if let Some(existing_id) = existing_id {
                tx.execute(
                    "UPDATE wish
                     SET title = ?1,
                         code = COALESCE(?2, code),
                         ra = ?3,
                         dec = ?4,
                         note = COALESCE(?5, note),
                         frame = COALESCE(?6, frame)
                     WHERE id = ?7",
                    params![
                        title,
                        code,
                        wish.ra,
                        wish.dec,
                        wish.note.as_deref(),
                        frame_json.as_deref(),
                        existing_id
                    ],
                )?;
                existing_id
            } else {
                tx.execute(
                    "INSERT INTO wish (object_id, title, code, ra, dec, note, frame, added_ms)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        object_id,
                        title,
                        code,
                        wish.ra,
                        wish.dec,
                        wish.note.as_deref().unwrap_or(""),
                        frame_json.as_deref(),
                        now_ms
                    ],
                )?;
                tx.last_insert_rowid()
            }
        } else {
            tx.execute(
                "INSERT INTO wish (object_id, title, code, ra, dec, note, frame, added_ms)
                 VALUES (NULL, ?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    title,
                    code,
                    wish.ra,
                    wish.dec,
                    wish.note.as_deref().unwrap_or(""),
                    frame_json.as_deref(),
                    now_ms
                ],
            )?;
            tx.last_insert_rowid()
        };
        tx.commit()?;
        Ok(id)
    }

    /// Ändert Notiz und Ausschnitt eines Eintrags. Unbekannte Kennung: `NotFound`.
    pub fn update_wish(&self, wish: &Wish) -> Result<(), IndexError> {
        let title = validate_wish_title(&wish.title)?;
        validate_coords(wish.ra, wish.dec)?;
        if let Some(ref frame) = wish.frame {
            validate_frame(frame)?;
        }
        let frame_json = wish.frame.as_ref().map(serde_json::to_string).transpose()?;

        let mut conn = self.lock();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing_object_id: Option<Option<String>> =
            tx.query_row("SELECT object_id FROM wish WHERE id = ?1", [wish.id], |r| r.get(0)).optional()?;
        let Some(existing_object_id) = existing_object_id else {
            return Err(IndexError::NotFound(format!("Merkliste {}", wish.id)));
        };

        if existing_object_id.is_none() {
            tx.execute(
                "UPDATE wish SET title = ?1, note = ?2, frame = ?3, ra = ?4, dec = ?5 WHERE id = ?6",
                params![title, wish.note, frame_json.as_deref(), wish.ra, wish.dec, wish.id],
            )?;
        } else {
            tx.execute(
                "UPDATE wish SET title = ?1, note = ?2, frame = ?3 WHERE id = ?4",
                params![title, wish.note, frame_json.as_deref(), wish.id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Entfernt einen Eintrag. Gibt es ihn nicht mehr, ist das kein Fehler.
    pub fn remove_wish(&self, id: i64) -> Result<(), IndexError> {
        self.lock().execute("DELETE FROM wish WHERE id = ?1", [id])?;
        Ok(())
    }
}

fn load_stored_places(conn: &Connection) -> Result<HashMap<i64, StoredPlace>, IndexError> {
    let mut stmt = conn.prepare("SELECT site_id, name, roof, directions, manual FROM place")?;
    let mut rows = stmt.query([])?;
    let mut out = HashMap::new();
    while let Some(row) = rows.next()? {
        let site_id: i64 = row.get(0)?;
        let raw_name: Option<String> = row.get(1)?;
        let roof: bool = row.get(2)?;
        let dir_json: String = row.get(3)?;
        let manual: bool = row.get(4)?;
        let name = raw_name.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
        let directions = serde_json::from_str::<[DirectionChoice; DIRECTIONS]>(&dir_json)
            .unwrap_or([DirectionChoice::Learned; DIRECTIONS]);
        out.insert(site_id, StoredPlace { name, roof, directions, manual });
    }
    Ok(out)
}

fn saved_default_place(conn: &Connection) -> Result<Option<i64>, IndexError> {
    Ok(conn
        .query_row("SELECT value FROM setting WHERE key = ?1", [DEFAULT_PLACE_SETTING], |r| {
            r.get::<_, String>(0)
        })
        .optional()?
        .and_then(|value| value.trim().parse::<i64>().ok()))
}

fn resolve_ordered_places(conn: &Connection) -> Result<Places, IndexError> {
    order_places(conn, resolve_places(conn)?)
}

type Places = (Vec<ResolvedPlace>, HashMap<i64, StoredPlace>);

/// Holt den voreingestellten Standort nach vorn.
fn order_places(conn: &Connection, (mut groups, stored): Places) -> Result<Places, IndexError> {
    if groups.is_empty() {
        return Ok((groups, stored));
    }
    let default_idx = saved_default_place(conn)?
        .and_then(|saved_id| {
            groups
                .iter()
                .position(|g| g.id == saved_id)
                .or_else(|| groups.iter().position(|g| g.members.contains(&saved_id)))
        })
        .unwrap_or(0);
    if default_idx > 0 {
        groups[..=default_idx].rotate_right(1);
    }
    Ok((groups, stored))
}

fn ensure_site(conn: &Connection, site: Site) -> Result<i64, IndexError> {
    conn.execute(
        "INSERT OR IGNORE INTO site (latitude, longitude) VALUES (?1, ?2)",
        params![site.latitude, site.longitude],
    )?;
    Ok(conn.query_row(
        "SELECT id FROM site WHERE latitude = ?1 AND longitude = ?2",
        params![site.latitude, site.longitude],
        |r| r.get(0),
    )?)
}

fn has_place_row(conn: &Connection, site_id: i64) -> Result<bool, IndexError> {
    Ok(conn
        .query_row("SELECT 1 FROM place WHERE site_id = ?1", [site_id], |_| Ok(true))
        .optional()?
        .unwrap_or(false))
}

pub(crate) fn delete_unused_site(conn: &Connection, site_id: i64) -> Result<(), IndexError> {
    conn.execute(
        "DELETE FROM site
         WHERE id = ?1
           AND NOT EXISTS (SELECT 1 FROM light WHERE site_id = ?1)
           AND NOT EXISTS (SELECT 1 FROM place WHERE site_id = ?1)
           AND NOT EXISTS (SELECT 1 FROM project_place WHERE site_id = ?1)
           AND NOT EXISTS (SELECT 1 FROM project_memory WHERE place_site_id = ?1)",
        [site_id],
    )?;
    Ok(())
}

/// Ein Ordner hat das Projekt gewechselt, das alte behält andere Ordner. Seine Aufnahmen ohne eigenen Ort bekommen den
/// Standort des neuen Projekts. Hat das noch keinen, bringt der Ordner seinen mit, samt der Wahl des Nutzers.
pub(crate) fn follow_moved_location(
    conn: &Connection,
    location_id: i64,
    from: i64,
    to: i64,
) -> Result<(), IndexError> {
    conn.execute(
        "INSERT OR IGNORE INTO project_place (project_id, site_id, manual)
         SELECT ?2, li.site_id,
                COALESCE((SELECT manual FROM project_place WHERE project_id = ?3 AND site_id = li.site_id), 0)
         FROM light li
         JOIN light_set ls ON ls.id = li.light_set_id
         WHERE ls.location_id = ?1 AND ls.rejected = 0 AND li.error IS NULL
           AND li.site_id IS NOT NULL AND li.site_assumed != 0
         LIMIT 1",
        params![location_id, to, from],
    )?;
    let site: Option<i64> = conn
        .query_row("SELECT site_id FROM project_place WHERE project_id = ?1", [to], |r| r.get(0))
        .optional()?;
    if let Some(site) = site {
        apply_project_assumed_site(conn, to, site)?;
    }
    Ok(())
}

/// Rechnet die Nacht der Aufnahmen mit angenommenem Ort nach dessen Längengrad. Beim Einlesen ist der Ort noch nicht
/// bekannt, dann gilt 10° Ost, und fern von Europa fiele die Grenze zwischen zwei Nächten mitten in die Aufnahmen.
fn refresh_assumed_nights(conn: &Connection) -> Result<(), IndexError> {
    let changed: Vec<(i64, String)> = {
        let mut stmt = conn.prepare(
            "SELECT li.id, li.date_obs, li.night, s.longitude
             FROM light li
             JOIN site s ON s.id = li.site_id
             WHERE li.site_assumed != 0 AND li.date_obs IS NOT NULL",
        )?;
        let mut rows = stmt.query([])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let date_obs: String = row.get(1)?;
            let before: Option<String> = row.get(2)?;
            if let Some(night) = crate::rules::night_of(&date_obs, Some(row.get(3)?))
                && before.as_deref() != Some(night.as_str())
            {
                out.push((row.get(0)?, night));
            }
        }
        out
    };
    let mut update = conn.prepare("UPDATE light SET night = ?1 WHERE id = ?2")?;
    for (id, night) in changed {
        update.execute(params![night, id])?;
    }
    Ok(())
}

/// Gibt allen lesbaren Aufnahmen ohne Ort den Standort ihres Projekts. Projekte ohne gemerkten Standort bekommen den
/// voreingestellten. Ohne Standort passiert nichts.
pub(crate) fn assign_assumed_places(conn: &Connection) -> Result<(), IndexError> {
    fill_missing_places(conn)?;
    refresh_assumed_nights(conn)
}

fn fill_missing_places(conn: &Connection) -> Result<(), IndexError> {
    let has_unassigned: bool = conn.query_row(
        "SELECT EXISTS (
             SELECT 1
             FROM light li
             JOIN light_set ls ON ls.id = li.light_set_id
             WHERE li.error IS NULL AND ls.rejected = 0 AND li.site_id IS NULL
         )",
        [],
        |r| r.get(0),
    )?;
    if !has_unassigned {
        return Ok(());
    }

    let rejected = load_rejected_lights(conn)?;
    let mut unassigned: Vec<(i64, i64)> = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT li.id, l.project_id, li.file_name, li.size_bytes
             FROM light li
             JOIN light_set ls ON ls.id = li.light_set_id
             JOIN location l ON l.id = ls.location_id
             WHERE li.error IS NULL AND ls.rejected = 0 AND li.site_id IS NULL",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let light_id: i64 = row.get(0)?;
            let project_id: i64 = row.get(1)?;
            if !rejected.is_empty() {
                let file_name: String = row.get(2)?;
                let size_bytes: i64 = row.get(3)?;
                if is_rejected_in_project(&rejected, project_id, &(file_name.to_lowercase(), size_bytes)) {
                    continue;
                }
            }
            unassigned.push((light_id, project_id));
        }
    }
    if unassigned.is_empty() {
        return Ok(());
    }

    let mut project_sites: HashMap<i64, i64> = HashMap::new();
    {
        let mut stmt = conn.prepare("SELECT project_id, site_id FROM project_place")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            project_sites.insert(row.get(0)?, row.get(1)?);
        }
    }

    let need_default = unassigned.iter().any(|(_, project_id)| !project_sites.contains_key(project_id));
    let default_site = if need_default {
        let (groups, _) = resolve_ordered_places(conn)?;
        groups.first().map(|g| g.id)
    } else {
        None
    };
    if default_site.is_none() && project_sites.is_empty() {
        return Ok(());
    }

    let mut insert_pp =
        conn.prepare("INSERT OR IGNORE INTO project_place (project_id, site_id, manual) VALUES (?1, ?2, 0)")?;
    let mut update_light = conn.prepare("UPDATE light SET site_id = ?1, site_assumed = 1 WHERE id = ?2")?;
    for (light_id, project_id) in unassigned {
        let site_id = match project_sites.get(&project_id).copied() {
            Some(id) => id,
            None => {
                let Some(def_id) = default_site else {
                    continue;
                };
                insert_pp.execute(params![project_id, def_id])?;
                project_sites.insert(project_id, def_id);
                def_id
            }
        };
        update_light.execute(params![site_id, light_id])?;
    }
    Ok(())
}

/// Setzt den angenommenen Standort aller lesbaren, nicht aussortierten Aufnahmen ohne eigenen Ort in `project_id`.
pub(crate) fn apply_project_assumed_site(
    conn: &Connection,
    project_id: i64,
    site_id: i64,
) -> Result<(), IndexError> {
    set_project_site(conn, project_id, site_id)?;
    refresh_assumed_nights(conn)
}

fn set_project_site(conn: &Connection, project_id: i64, site_id: i64) -> Result<(), IndexError> {
    let rejected = load_project_rejected_lights(conn, project_id)?;
    if rejected.is_empty() {
        conn.execute(
            "UPDATE light
             SET site_id = ?1, site_assumed = 1
             WHERE light_set_id IN (
                 SELECT ls.id
                 FROM light_set ls
                 JOIN location l ON l.id = ls.location_id
                 WHERE l.project_id = ?2 AND ls.rejected = 0
             )
               AND error IS NULL
               AND (site_id IS NULL OR site_assumed != 0)",
            params![site_id, project_id],
        )?;
        return Ok(());
    }

    let targets: Vec<(i64, bool)> = {
        let mut stmt = conn.prepare(
            "SELECT li.id, li.file_name, li.size_bytes, li.site_assumed
             FROM light li
             JOIN light_set ls ON ls.id = li.light_set_id
             JOIN location l ON l.id = ls.location_id
             WHERE l.project_id = ?1
               AND ls.rejected = 0
               AND li.error IS NULL
               AND (li.site_id IS NULL OR li.site_assumed != 0)",
        )?;
        let mut rows = stmt.query([project_id])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let light_id: i64 = row.get(0)?;
            let file_name: String = row.get(1)?;
            let size_bytes: i64 = row.get(2)?;
            let was_assumed: bool = row.get(3)?;
            let is_rej = rejected.contains(&(file_name.to_lowercase(), size_bytes));
            if !is_rej {
                out.push((light_id, true));
            } else if was_assumed {
                out.push((light_id, false));
            }
        }
        out
    };
    if targets.is_empty() {
        return Ok(());
    }
    let mut set_stmt = conn.prepare("UPDATE light SET site_id = ?1, site_assumed = 1 WHERE id = ?2")?;
    let mut clear_stmt = conn.prepare("UPDATE light SET site_id = NULL, site_assumed = 0 WHERE id = ?1")?;
    for (light_id, assign) in targets {
        if assign {
            set_stmt.execute(params![site_id, light_id])?;
        } else {
            clear_stmt.execute([light_id])?;
        }
    }
    Ok(())
}

fn group_id_for_site(groups: &[ResolvedPlace], site_id: i64) -> Option<i64> {
    groups.iter().find(|g| g.id == site_id || g.members.contains(&site_id)).map(|g| g.id)
}

fn validate_place_name(raw: Option<&str>) -> Result<Option<&str>, IndexError> {
    let name = raw.map(str::trim).filter(|s| !s.is_empty());
    if name.is_some_and(|n| n.chars().count() > MAX_PLACE_NAME_CHARS) {
        return Err(IndexError::Invalid(format!(
            "Standortname darf höchstens {MAX_PLACE_NAME_CHARS} Zeichen lang sein"
        )));
    }
    Ok(name)
}

fn normalize_place_coords(latitude: f64, longitude: f64) -> Result<Site, IndexError> {
    if !latitude.is_finite()
        || !longitude.is_finite()
        || !(-90.0..=90.0).contains(&latitude)
        || !(-180.0..=180.0).contains(&longitude)
    {
        return Err(IndexError::Invalid("Diese Stelle liegt nicht auf der Karte".into()));
    }
    let lat = round_four(latitude);
    let mut lon = round_four(longitude);
    if lon == -180.0 {
        lon = 180.0;
    }
    Site::new(lat, lon).ok_or_else(|| IndexError::Invalid("Diese Stelle liegt nicht auf der Karte".into()))
}

fn round_four(deg: f64) -> f64 {
    let rounded = (deg * 10_000.0).round() / 10_000.0;
    if rounded == 0.0 { 0.0 } else { rounded }
}

fn resolve_places(conn: &Connection) -> Result<Places, IndexError> {
    read_places(conn, None)
}

/// Ermittelt die Standorte. Mit `sky` sammelt derselbe Durchgang auch, wohin jede Aufnahme zeigte.
fn read_places(conn: &Connection, mut sky: Option<&mut Vec<RawSkyLight>>) -> Result<Places, IndexError> {
    let stored = load_stored_places(conn)?;
    let night_sites = NightSites::load(conn)?;
    let rejected = load_rejected_lights(conn)?;

    let mut acc: HashMap<i64, SiteAcc> = HashMap::new();
    let mut seen: HashSet<(String, i64)> = HashSet::new();
    {
        let mut stmt = conn.prepare(
            "SELECT l.project_id, li.file_name, li.size_bytes, li.night, li.site_id, li.site_assumed,
                    li.date_obs, li.exposure_s, li.ra, li.dec
             FROM light li
             JOIN light_set ls ON ls.id = li.light_set_id
             JOIN location l ON l.id = ls.location_id
             WHERE li.error IS NULL AND ls.rejected = 0 AND li.site_id IS NOT NULL",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let project_id: i64 = row.get(0)?;
            let file_name: String = row.get(1)?;
            let size_bytes: i64 = row.get(2)?;
            let identity = (file_name.to_lowercase(), size_bytes);
            if is_rejected_in_project(&rejected, project_id, &identity) || !seen.insert(identity) {
                continue;
            }
            let night: Option<String> = row.get(3)?;
            let site_id: i64 = row.get(4)?;
            let site_assumed: bool = row.get(5)?;
            let Some((resolved_id, _, _)) =
                night_sites.resolve_id(night.as_deref(), Some(site_id), site_assumed)
            else {
                continue;
            };
            let entry =
                acc.entry(resolved_id).or_insert_with(|| SiteAcc { frames: 0, nights: BTreeSet::new() });
            entry.frames = entry.frames.saturating_add(1);
            if let Some(n) = night
                && !n.is_empty()
            {
                entry.nights.insert(n);
            }

            let Some(sky) = sky.as_deref_mut() else {
                continue;
            };
            let date_obs: Option<String> = row.get(6)?;
            let exposure_s: Option<f64> = row.get(7)?;
            let ra: Option<f64> = row.get(8)?;
            let dec: Option<f64> = row.get(9)?;
            if let (Some(start_ms), Some(ra), Some(dec)) = (date_obs.as_deref().and_then(parse_utc), ra, dec)
                && ra.is_finite()
                && dec.is_finite()
                && (-90.0..=90.0).contains(&dec)
            {
                let half_ms = exposure_s
                    .filter(|v| v.is_finite() && *v > 0.0 && *v <= 1_000_000.0)
                    .map_or(0, |s| (s * 500.0).round() as i64);
                let mid_ms = start_ms.saturating_add(half_ms);
                sky.push(RawSkyLight {
                    site_id: resolved_id,
                    mid_ms,
                    eq: Equatorial { ra: normalize_ra(ra), dec },
                });
            }
        }
    }

    let candidates = build_candidates(acc, &stored, &night_sites);
    Ok((group_candidates(candidates), stored))
}

fn build_candidates(
    mut acc: HashMap<i64, SiteAcc>,
    stored: &HashMap<i64, StoredPlace>,
    night_sites: &NightSites,
) -> Vec<SiteCandidate> {
    for &site_id in stored.keys() {
        acc.entry(site_id).or_insert_with(|| SiteAcc { frames: 0, nights: BTreeSet::new() });
    }
    acc.into_iter()
        .filter_map(|(site_id, data)| {
            let pinned = stored.contains_key(&site_id);
            if data.frames == 0 && !pinned {
                return None;
            }
            let site = night_sites.site(site_id)?;
            Some(SiteCandidate { site_id, site, frames: data.frames, pinned, nights: data.nights })
        })
        .collect()
}

fn group_candidates(mut candidates: Vec<SiteCandidate>) -> Vec<ResolvedPlace> {
    candidates.sort_by_key(|c| c.site_id);
    let sightings: Vec<Sighting> =
        candidates.iter().map(|c| Sighting { site: c.site, frames: c.frames, pinned: c.pinned }).collect();
    let grouped = astro_plan::places(&sightings, PLACE_RADIUS_KM);

    let mut out = Vec::with_capacity(grouped.len());
    for place in grouped {
        let Some(&first_idx) = place.members.first() else {
            continue;
        };
        let seed_idx = place
            .members
            .iter()
            .copied()
            .find(|&idx| candidates[idx].site == place.site)
            .unwrap_or(first_idx);
        let id = candidates[seed_idx].site_id;
        let members: Vec<i64> = place.members.iter().map(|&idx| candidates[idx].site_id).collect();
        let mut nights = BTreeSet::new();
        for &idx in &place.members {
            nights.extend(candidates[idx].nights.iter().cloned());
        }
        out.push(ResolvedPlace { id, site: place.site, members, frames: place.frames, nights });
    }
    out
}

fn compute_place_sky(place_site: Site, members: &HashSet<i64>, raw_lights: &[RawSkyLight]) -> PlaceSky {
    let mut precession_by_day: HashMap<i64, [[f64; 3]; 3]> = HashMap::new();
    let mut points: Vec<SkyPoint> = Vec::new();

    for light in raw_lights {
        if !members.contains(&light.site_id) {
            continue;
        }
        // Präzession und Nutation ändern sich innerhalb eines Tages um weniger als 0,0003°; eine Drehmatrix je Tag
        // spart tausende Präzessionsrechnungen ohne Genauigkeitsverlust.
        let day = light.mid_ms.div_euclid(MS_PER_DAY);
        let matrix = precession_by_day.entry(day).or_insert_with(|| {
            let jd_day = julian_day(day.saturating_mul(MS_PER_DAY).saturating_add(HALF_DAY_MS));
            precession_matrix(jd_day)
        });
        let target_date = apply_precession(matrix, light.eq);
        let hor = horizontal(target_date, julian_day(light.mid_ms), place_site);
        if hor.altitude.is_finite() && hor.azimuth.is_finite() && hor.altitude > 0.0 {
            points.push(SkyPoint {
                mid_ms: light.mid_ms,
                eq: light.eq,
                sight: Sight { azimuth: hor.azimuth, altitude: hor.altitude },
            });
        }
    }

    points.sort_by(|a, b| {
        a.mid_ms
            .cmp(&b.mid_ms)
            .then_with(|| a.eq.ra.total_cmp(&b.eq.ra))
            .then_with(|| a.eq.dec.total_cmp(&b.eq.dec))
    });

    let sights: Vec<Sight> = points.iter().map(|p| p.sight).collect();
    let tracks = build_tracks(&points);
    PlaceSky { sights, tracks }
}

fn build_tracks(points: &[SkyPoint]) -> Vec<Vec<Sight>> {
    let mut tracks = Vec::new();
    let mut start = 0usize;
    while start < points.len() {
        let mut end = start + 1;
        while end < points.len() {
            let prev = &points[end - 1];
            let curr = &points[end];
            let gap = curr.mid_ms.saturating_sub(prev.mid_ms);
            if gap > MAX_TRACK_GAP_MS || angular_separation(prev.eq, curr.eq) > MAX_TRACK_JUMP_DEG {
                break;
            }
            end += 1;
        }
        let slice = &points[start..end];
        if slice.len() >= MIN_TRACK_FRAMES {
            tracks.push(thin_track(slice));
        }
        start = end;
    }
    tracks
}

fn thin_track(slice: &[SkyPoint]) -> Vec<Sight> {
    let n = slice.len();
    if n <= MAX_TRACK_POINTS {
        return slice.iter().map(|p| p.sight).collect();
    }
    let steps = MAX_TRACK_POINTS - 1;
    let at = |i: usize| (i * (n - 1) + steps / 2) / steps;
    (0..MAX_TRACK_POINTS)
        .map(|i| {
            if i == 0 || i == steps {
                return slice[at(i)].sight;
            }
            // Mitteln statt auswählen: Bei einem Mosaik springt das Ziel von Aufnahme zu Aufnahme, die Bahn wäre sonst gezackt.
            mean_sight(&slice[at(i - 1) + 1..at(i + 1)])
        })
        .collect()
}

/// Mittlere Richtung, über Vektoren gerechnet, damit sie auch über Nord hinweg stimmt.
fn mean_sight(points: &[SkyPoint]) -> Sight {
    let (mut x, mut y, mut z) = (0.0_f64, 0.0_f64, 0.0_f64);
    for point in points {
        let (sin_az, cos_az) = point.sight.azimuth.to_radians().sin_cos();
        let (sin_alt, cos_alt) = point.sight.altitude.to_radians().sin_cos();
        x += cos_alt * cos_az;
        y += cos_alt * sin_az;
        z += sin_alt;
    }
    Sight { azimuth: y.atan2(x).to_degrees().rem_euclid(360.0), altitude: z.atan2(x.hypot(y)).to_degrees() }
}

fn normalize_ra(deg: f64) -> f64 {
    let r = deg.rem_euclid(360.0);
    if r >= 360.0 { 0.0 } else { r }
}

fn eq_to_vec(pos: Equatorial) -> [f64; 3] {
    let (sin_ra, cos_ra) = pos.ra.to_radians().sin_cos();
    let (sin_dec, cos_dec) = pos.dec.to_radians().sin_cos();
    [cos_dec * cos_ra, cos_dec * sin_ra, sin_dec]
}

fn precession_matrix(jd_ut: f64) -> [[f64; 3]; 3] {
    [
        eq_to_vec(precess_from_j2000(Equatorial { ra: 0.0, dec: 0.0 }, jd_ut)),
        eq_to_vec(precess_from_j2000(Equatorial { ra: 90.0, dec: 0.0 }, jd_ut)),
        eq_to_vec(precess_from_j2000(Equatorial { ra: 0.0, dec: 90.0 }, jd_ut)),
    ]
}

fn apply_precession(cols: &[[f64; 3]; 3], pos: Equatorial) -> Equatorial {
    let v = eq_to_vec(pos);
    let x = cols[0][0] * v[0] + cols[1][0] * v[1] + cols[2][0] * v[2];
    let y = cols[0][1] * v[0] + cols[1][1] * v[1] + cols[2][1] * v[2];
    let z = cols[0][2] * v[0] + cols[1][2] * v[1] + cols[2][2] * v[2];
    Equatorial { ra: normalize_ra(y.atan2(x).to_degrees()), dec: z.atan2(x.hypot(y)).to_degrees() }
}

fn validate_wish_title(raw: &str) -> Result<&str, IndexError> {
    let title = raw.trim();
    if title.is_empty() || title.chars().count() > MAX_WISH_TITLE_CHARS {
        return Err(IndexError::Invalid(format!(
            "Titel muss zwischen 1 und {MAX_WISH_TITLE_CHARS} Zeichen lang sein"
        )));
    }
    Ok(title)
}

fn validate_coords(ra: f64, dec: f64) -> Result<(), IndexError> {
    if !ra.is_finite() || !(0.0..360.0).contains(&ra) {
        return Err(IndexError::Invalid("RA muss endlich und zwischen 0° und unter 360° liegen".into()));
    }
    if !dec.is_finite() || !(-90.0..=90.0).contains(&dec) {
        return Err(IndexError::Invalid("Dec muss endlich und zwischen −90° und 90° liegen".into()));
    }
    Ok(())
}

fn validate_frame(frame: &FramePlan) -> Result<(), IndexError> {
    validate_coords(frame.center.0, frame.center.1)?;
    if !frame.rotation.is_finite() {
        return Err(IndexError::Invalid("Drehung des Ausschnitts muss endlich sein".into()));
    }
    if !(1..=10).contains(&frame.columns) || !(1..=10).contains(&frame.rows) {
        return Err(IndexError::Invalid("Mosaik muss zwischen 1 und 10 Felder je Richtung haben".into()));
    }
    if !frame.overlap.is_finite() || !(0.0..=0.5).contains(&frame.overlap) {
        return Err(IndexError::Invalid("Überlappung muss zwischen 0 und 0,5 liegen".into()));
    }
    if let Some(scope) = frame.scope.as_deref()
        && (scope.is_empty()
            || scope.len() > MAX_FRAME_SCOPE_CHARS
            || !scope.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit()))
    {
        return Err(IndexError::Invalid(format!(
            "Teleskopkennung muss zwischen 1 und {MAX_FRAME_SCOPE_CHARS} Kleinbuchstaben oder Ziffern haben"
        )));
    }
    Ok(())
}
