//! Lesende Abfragen für die Oberfläche.

use crate::db::{
    i64_to_u64, is_rejected_in_project, join_rel_path, load_project_rejected_lights, load_rejected_lights,
    parse_folder_kind, parse_image_role, parse_link_source, parse_project_kind, parse_project_status,
    parse_root_role,
};
use crate::model::{
    Exposure, FilterExposure, FolderRow, ImageRef, ImageRole, ImageRow, LightSetFiles, LightsState, LocationRow,
    PeriodRow, ProjectCard, ProjectDetail, ProjectKind, ProjectStatus, RootRole, SessionRow, Statistics,
    StorageOverview, StorageProject, VolumeRow,
};
use crate::sky::{NightSites, SessionSkyAcc, SkyStatisticsAcc, light_sky, moon_at};
use crate::{IndexError, Library, volume};
use astro_night::{Site, parse_utc};
use rayon::prelude::*;
use rusqlite::{Connection, OptionalExtension};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

impl Library {
    /// Alle Projekte, nach Name sortiert (ohne Beachtung der Groß-/Kleinschreibung).
    pub fn projects(&self) -> Result<Vec<ProjectCard>, IndexError> {
        let conn = self.lock();

        // 1. Projektstammdaten und Hauptbild in einer Abfrage laden.
        let mut raw_projects: Vec<RawProjectRow> = {
            let mut stmt = conn.prepare(
                "SELECT
                     p.id, p.name, p.kind, p.object_code, p.center_ra, p.center_dec,
                     p.main_image_id, p.main_image_pinned,
                     mi.width, mi.height, mi.modified_ms, p.title, mi.role,
                     p.status, p.status_ms, p.reopened_ms
                 FROM project p
                 LEFT JOIN image mi ON mi.id = p.main_image_id",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(ProjectListRow {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    title: r.get(11)?,
                    mi_role: r.get(12)?,
                    kind_str: r.get(2)?,
                    object_code: r.get(3)?,
                    center_ra: r.get(4)?,
                    center_dec: r.get(5)?,
                    main_image_id: r.get(6)?,
                    main_image_pinned: r.get(7)?,
                    mi_w: r.get(8)?,
                    mi_h: r.get(9)?,
                    mi_mod: r.get(10)?,
                    status_str: r.get(13)?,
                    status_ms: r.get(14)?,
                    reopened_ms: r.get(15)?,
                })
            })?;
            let mut list = Vec::new();
            for item in rows {
                let row = item?;
                let main_role = row.mi_role.as_deref().and_then(ImageRole::parse);
                let main_image = match (row.main_image_id, main_role, row.mi_w, row.mi_h, row.mi_mod) {
                    (Some(mid), Some(role), Some(width), Some(height), Some(modified_ms)) => {
                        Some(ImageRef { id: mid, role, width, height, modified_ms })
                    }
                    _ => None,
                };
                list.push(RawProjectRow {
                    id: row.id,
                    name: row.name,
                    title: row.title,
                    kind: parse_project_kind(&row.kind_str)?,
                    object_code: row.object_code,
                    center: row.center_ra.zip(row.center_dec),
                    main_image,
                    main_image_pinned: row.main_image_pinned,
                    status: parse_project_status(&row.status_str)?,
                    status_ms: row.status_ms,
                    reopened_ms: row.reopened_ms,
                });
            }
            list
        };

        if raw_projects.is_empty() {
            return Ok(Vec::new());
        }

        // 2. Speicherbedarf je Projekt und Wurzelrolle (Bibliothek / Archiv).
        let mut sizes: HashMap<i64, (u64, u64)> = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT l.project_id, r.role, COALESCE(SUM(f.size_bytes), 0)
                 FROM location l
                 JOIN root r ON r.id = l.root_id
                 LEFT JOIN folder f ON f.location_id = l.id
                 GROUP BY l.project_id, r.role",
            )?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)))?;
            for item in rows {
                let (project_id, role_str, bytes) = item?;
                let entry = sizes.entry(project_id).or_insert((0, 0));
                match parse_root_role(&role_str)? {
                    RootRole::Library => entry.0 = entry.0.saturating_add(i64_to_u64(bytes)),
                    RootRole::Archive => entry.1 = entry.1.saturating_add(i64_to_u64(bytes)),
                }
            }
        }

        // 3. Bildanzahl und jüngste Bildänderung je Projekt.
        let mut image_stats: HashMap<i64, (u32, Option<i64>, Option<i64>)> = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT
                     l.project_id,
                     COUNT(i.id),
                     MAX(CASE WHEN i.role = 'final' THEN i.modified_ms END),
                     MAX(i.modified_ms)
                 FROM image i
                 JOIN location l ON l.id = i.location_id
                 GROUP BY l.project_id",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, u32>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                ))
            })?;
            for item in rows {
                let (project_id, count, max_final, max_any) = item?;
                image_stats.insert(project_id, (count, max_final, max_any));
            }
        }

        // 4. Alle gültigen Einzelaufnahmen in einem Durchlauf sammeln und je Projekt deduplizieren.
        let rejected = load_rejected_lights(&conn)?;
        let mut light_acc: HashMap<i64, ProjectLightsAcc> = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT
                     l.project_id,
                     r.role,
                     r.online,
                     l.present,
                     ls.state,
                     li.file_name,
                     li.size_bytes,
                     li.modified_ms,
                     li.filter,
                     li.exposure_s,
                     li.night,
                     ls.rejected
                 FROM light li
                 JOIN light_set ls ON ls.id = li.light_set_id
                 JOIN location l ON l.id = ls.location_id
                 JOIN root r ON r.id = l.root_id
                 WHERE li.error IS NULL",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let project_id: i64 = row.get(0)?;
                let role_str: String = row.get(1)?;
                let online: bool = row.get(2)?;
                let present: bool = row.get(3)?;
                let ls_state: String = row.get(4)?;
                let file_name: String = row.get(5)?;
                let size_bytes: i64 = row.get(6)?;
                let modified_ms: i64 = row.get(7)?;
                let filter: Option<String> = row.get(8)?;
                let exposure_s: Option<f64> = row.get(9)?;
                let night: Option<String> = row.get(10)?;
                let ls_rejected: bool = row.get(11)?;

                let identity = (file_name.to_lowercase(), size_bytes);
                let acc = light_acc.entry(project_id).or_default();
                if ls_rejected {
                    if acc.seen_rejected.insert(identity) {
                        let secs = exposure_s.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(0.0);
                        acc.rejected.add(filter.as_deref().unwrap_or(""), secs);
                    }
                    continue;
                }
                if is_rejected_in_project(&rejected, project_id, &identity) {
                    continue;
                }

                let role = parse_root_role(&role_str)?;
                acc.state.observe(role, online, present, &ls_state);
                acc.max_modified_ms = Some(match acc.max_modified_ms {
                    Some(prev) => prev.max(modified_ms),
                    None => modified_ms,
                });

                if acc.seen.insert(identity) {
                    let secs = exposure_s.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(0.0);
                    acc.exposure.add(filter.as_deref().unwrap_or(""), secs);
                    if let Some(n) = night
                        && !n.is_empty()
                    {
                        acc.nights.insert(n);
                    }
                }
            }
        }

        raw_projects.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.id.cmp(&b.id))
        });

        let mut cards = Vec::with_capacity(raw_projects.len());
        for proj in raw_projects {
            let (library_bytes, archive_bytes) = sizes.get(&proj.id).copied().unwrap_or((0, 0));
            let (image_count, max_final_ms, max_any_img_ms) =
                image_stats.get(&proj.id).copied().unwrap_or((0, None, None));
            let lights_data = light_acc.remove(&proj.id).unwrap_or_default();

            let changed_ms = max_final_ms.or(max_any_img_ms).or(lights_data.max_modified_ms).unwrap_or(0);
            let first_night = lights_data.nights.first().cloned();
            let last_night = lights_data.nights.last().cloned();
            let nights = lights_data.nights.len() as u32;

            cards.push(ProjectCard {
                id: proj.id,
                name: proj.name,
                title: proj.title,
                kind: proj.kind,
                object_code: proj.object_code,
                center: proj.center,
                main_image: proj.main_image,
                main_image_pinned: proj.main_image_pinned,
                image_count,
                exposure: lights_data.exposure.finish(),
                nights,
                first_night,
                last_night,
                lights: lights_data.state.finish(),
                library_bytes,
                archive_bytes,
                changed_ms,
                status: proj.status,
                status_ms: proj.status_ms,
                reopened_ms: proj.reopened_ms,
                rejected: lights_data.rejected.finish(),
            });
        }

        Ok(cards)
    }

    pub fn project(&self, id: i64) -> Result<ProjectDetail, IndexError> {
        let conn = self.lock();

        let header: Option<ProjectHeaderRow> = conn
            .query_row(
                "SELECT
                     p.name, p.kind, p.object_code, p.center_ra, p.center_dec,
                     p.main_image_id, p.main_image_pinned, p.notes,
                     mi.width, mi.height, mi.modified_ms, p.title, mi.role,
                     p.status, p.status_ms, p.reopened_ms
                 FROM project p
                 LEFT JOIN image mi ON mi.id = p.main_image_id
                 WHERE p.id = ?1",
                [id],
                |r| {
                    Ok(ProjectHeaderRow {
                        name: r.get(0)?,
                        title: r.get(11)?,
                        mi_role: r.get(12)?,
                        kind_str: r.get(1)?,
                        object_code: r.get(2)?,
                        center_ra: r.get(3)?,
                        center_dec: r.get(4)?,
                        main_image_id: r.get(5)?,
                        main_image_pinned: r.get(6)?,
                        notes: r.get(7)?,
                        mi_w: r.get(8)?,
                        mi_h: r.get(9)?,
                        mi_mod: r.get(10)?,
                        status_str: r.get(13)?,
                        status_ms: r.get(14)?,
                        reopened_ms: r.get(15)?,
                    })
                },
            )
            .optional()?;

        let Some(header) = header else {
            return Err(IndexError::NotFound(format!("Projekt {id}")));
        };

        let kind = parse_project_kind(&header.kind_str)?;
        let status = parse_project_status(&header.status_str)?;
        let main_role = header.mi_role.as_deref().and_then(ImageRole::parse);
        let main_image = match (header.main_image_id, main_role, header.mi_w, header.mi_h, header.mi_mod) {
            (Some(mid), Some(role), Some(width), Some(height), Some(modified_ms)) => {
                Some(ImageRef { id: mid, role, width, height, modified_ms })
            }
            _ => None,
        };

        // Orte und Unterordner laden.
        let locations = load_project_locations(&conn, id)?;
        let mut library_bytes: u64 = 0;
        let mut archive_bytes: u64 = 0;
        for loc in &locations {
            match loc.role {
                RootRole::Library => library_bytes = library_bytes.saturating_add(loc.size_bytes),
                RootRole::Archive => archive_bytes = archive_bytes.saturating_add(loc.size_bytes),
            }
        }

        // Bilder laden.
        let images = load_project_images(&conn, id)?;

        let mut max_final_ms: Option<i64> = None;
        let mut max_any_img_ms: Option<i64> = None;
        for img in &images {
            max_any_img_ms = Some(max_any_img_ms.map_or(img.modified_ms, |m| m.max(img.modified_ms)));
            if img.role == ImageRole::Final {
                max_final_ms = Some(max_final_ms.map_or(img.modified_ms, |m| m.max(img.modified_ms)));
            }
        }

        // Einzelaufnahmen laden, deduplizieren und in Sitzungen gruppieren.
        let rejected = load_project_rejected_lights(&conn, id)?;
        let night_sites = NightSites::load(&conn)?;
        let mut lights_data = ProjectLightsAcc::default();
        let mut session_map: HashMap<SessionKey, SessionAcc> = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT
                     r.role,
                     r.online,
                     l.present,
                     ls.state,
                     li.file_name,
                     li.size_bytes,
                     li.modified_ms,
                     li.filter,
                     li.exposure_s,
                     li.gain,
                     li.sensor_temp_c,
                     li.date_obs,
                     li.night,
                     li.camera,
                     li.ra,
                     li.dec,
                     ls.rejected,
                     li.site_id,
                     li.site_assumed
                 FROM light li
                 JOIN light_set ls ON ls.id = li.light_set_id
                 JOIN location l ON l.id = ls.location_id
                 JOIN root r ON r.id = l.root_id
                 WHERE l.project_id = ?1 AND li.error IS NULL",
            )?;
            let mut rows = stmt.query([id])?;
            while let Some(row) = rows.next()? {
                let role_str: String = row.get(0)?;
                let online: bool = row.get(1)?;
                let present: bool = row.get(2)?;
                let ls_state: String = row.get(3)?;
                let file_name: String = row.get(4)?;
                let size_bytes: i64 = row.get(5)?;
                let modified_ms: i64 = row.get(6)?;
                let filter: Option<String> = row.get(7)?;
                let exposure_s: Option<f64> = row.get(8)?;
                let gain: Option<f64> = row.get(9)?;
                let sensor_temp_c: Option<f64> = row.get(10)?;
                let date_obs: Option<String> = row.get(11)?;
                let night: Option<String> = row.get(12)?;
                let camera: Option<String> = row.get(13)?;
                let ra: Option<f64> = row.get(14)?;
                let dec: Option<f64> = row.get(15)?;
                let ls_rejected: bool = row.get(16)?;
                let site_id: Option<i64> = row.get(17)?;
                let site_assumed: bool = row.get(18)?;

                let identity = (file_name.to_lowercase(), size_bytes);
                if ls_rejected {
                    if lights_data.seen_rejected.insert(identity) {
                        let secs = exposure_s.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(0.0);
                        lights_data.rejected.add(filter.as_deref().unwrap_or(""), secs);
                    }
                    continue;
                }
                if rejected.contains(&identity) {
                    continue;
                }

                let role = parse_root_role(&role_str)?;
                lights_data.state.observe(role, online, present, &ls_state);
                lights_data.max_modified_ms =
                    Some(lights_data.max_modified_ms.map_or(modified_ms, |prev| prev.max(modified_ms)));

                if lights_data.seen.insert(identity) {
                    let secs = exposure_s.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(0.0);
                    let filter_clean = filter.as_deref().unwrap_or("").trim().to_owned();
                    lights_data.exposure.add(&filter_clean, secs);
                    if let Some(ref n) = night
                        && !n.is_empty()
                    {
                        lights_data.nights.insert(n.clone());
                    }

                    let (site, site_corrected) = night_sites.resolve(night.as_deref(), site_id, site_assumed);
                    let gain_clean = gain.filter(|v| v.is_finite());
                    let key = SessionKey {
                        night: night.unwrap_or_default(),
                        filter: filter_clean,
                        exposure_us: (secs * 1_000_000.0).round() as i64,
                        gain_c: gain_clean.map(|g| (g * 100.0).round() as i64),
                        camera,
                    };
                    let entry = session_map.entry(key).or_insert_with(|| SessionAcc {
                        exposure_s: secs,
                        gain: gain_clean,
                        count: 0,
                        seconds: 0.0,
                        temp_min_c: None,
                        temp_max_c: None,
                        first: None,
                        last: None,
                        sky: SessionSkyAcc::default(),
                    });
                    entry.count += 1;
                    entry.seconds += secs;
                    if let Some((_, sky)) = light_sky(date_obs.as_deref(), ra, dec, site) {
                        entry.sky.add(&sky, site_corrected);
                    }
                    if let Some(temp) = sensor_temp_c.filter(|v| v.is_finite()) {
                        entry.temp_min_c = Some(entry.temp_min_c.map_or(temp, |m| m.min(temp)));
                        entry.temp_max_c = Some(entry.temp_max_c.map_or(temp, |m| m.max(temp)));
                    }
                    if let Some(obs) = date_obs
                        && !obs.is_empty()
                    {
                        match &mut entry.first {
                            Some(cur) if obs < *cur => *cur = obs.clone(),
                            None => entry.first = Some(obs.clone()),
                            _ => {}
                        }
                        match &mut entry.last {
                            Some(cur) if obs > *cur => *cur = obs,
                            None => entry.last = Some(obs),
                            _ => {}
                        }
                    }
                }
            }
        }

        let mut sessions: Vec<SessionRow> = session_map
            .into_iter()
            .map(|(k, acc)| SessionRow {
                night: k.night,
                filter: k.filter,
                exposure_s: acc.exposure_s,
                gain: acc.gain,
                camera: k.camera,
                count: acc.count,
                seconds: acc.seconds,
                temp_min_c: acc.temp_min_c,
                temp_max_c: acc.temp_max_c,
                sky: acc.sky.finish(),
                first: acc.first,
                last: acc.last,
            })
            .collect();
        sessions.sort_by(|a, b| {
            b.night
                .cmp(&a.night)
                .then_with(|| b.seconds.total_cmp(&a.seconds))
                .then_with(|| a.filter.cmp(&b.filter))
                .then_with(|| a.exposure_s.total_cmp(&b.exposure_s))
        });

        let changed_ms = max_final_ms.or(max_any_img_ms).or(lights_data.max_modified_ms).unwrap_or(0);
        let first_night = lights_data.nights.first().cloned();
        let last_night = lights_data.nights.last().cloned();
        let nights = lights_data.nights.len() as u32;

        let card = ProjectCard {
            id,
            name: header.name,
            title: header.title,
            kind,
            object_code: header.object_code,
            center: header.center_ra.zip(header.center_dec),
            main_image,
            main_image_pinned: header.main_image_pinned,
            image_count: images.len() as u32,
            exposure: lights_data.exposure.finish(),
            nights,
            first_night,
            last_night,
            lights: lights_data.state.finish(),
            library_bytes,
            archive_bytes,
            changed_ms,
            status,
            status_ms: header.status_ms,
            reopened_ms: header.reopened_ms,
            rejected: lights_data.rejected.finish(),
        };

        Ok(ProjectDetail { card, notes: header.notes, images, sessions, locations })
    }

    /// Nur die Bilder eines Projekts, wie in [`Library::project`]. Ohne die Einzelaufnahmen, die dort das meiste kosten.
    pub fn project_images(&self, id: i64) -> Result<Vec<ImageRow>, IndexError> {
        load_project_images(&self.lock(), id)
    }

    /// Nur die Ordner eines Projekts, wie in [`Library::project`].
    pub fn project_locations(&self, id: i64) -> Result<Vec<LocationRow>, IndexError> {
        load_project_locations(&self.lock(), id)
    }

    pub fn statistics(&self) -> Result<Statistics, IndexError> {
        let conn = self.lock();
        let rejected = load_rejected_lights(&conn)?;
        let night_sites = NightSites::load(&conn)?;

        let mut total_exposure = ExposureAcc::default();
        let mut camera_acc: HashMap<String, (f64, u32)> = HashMap::new();
        let mut projects_with_lights: HashSet<i64> = HashSet::new();
        let mut seen_global: HashSet<(String, i64)> = HashSet::new();
        let mut present_copies: HashMap<(String, i64), u32> = HashMap::new();
        let mut by_night_map: BTreeMap<String, PeriodAcc> = BTreeMap::new();
        let mut by_month_map: BTreeMap<(i32, u32), PeriodAcc> = BTreeMap::new();
        let mut sky_acc = SkyStatisticsAcc::default();
        // Jede Aufnahme einmal, in der Reihenfolge der Abfrage.
        let mut frames: Vec<StatisticsFrame> = Vec::new();

        {
            let mut stmt = conn.prepare(
                "SELECT
                     p.id,
                     p.name,
                     l.present,
                     ls.state,
                     li.file_name,
                     li.size_bytes,
                     li.filter,
                     li.exposure_s,
                     li.night,
                     li.camera,
                     li.date_obs,
                     li.ra,
                     li.dec,
                     li.site_id,
                     li.site_assumed
                 FROM light li
                 JOIN light_set ls ON ls.id = li.light_set_id
                 JOIN location l ON l.id = ls.location_id
                 JOIN project p ON p.id = l.project_id
                 WHERE li.error IS NULL AND ls.rejected = 0",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let project_id: i64 = row.get(0)?;
                let project_name: String = row.get(1)?;
                let loc_present: bool = row.get(2)?;
                let ls_state: String = row.get(3)?;
                let file_name: String = row.get(4)?;
                let size_bytes: i64 = row.get(5)?;
                let filter: Option<String> = row.get(6)?;
                let exposure_s: Option<f64> = row.get(7)?;
                let night: Option<String> = row.get(8)?;
                let camera: Option<String> = row.get(9)?;
                let date_obs: Option<String> = row.get(10)?;
                let ra: Option<f64> = row.get(11)?;
                let dec: Option<f64> = row.get(12)?;
                let site_id: Option<i64> = row.get(13)?;
                let site_assumed: bool = row.get(14)?;

                let identity = (file_name.to_lowercase(), size_bytes);
                if is_rejected_in_project(&rejected, project_id, &identity) {
                    continue;
                }

                projects_with_lights.insert(project_id);

                if loc_present && ls_state == "present" {
                    *present_copies.entry(identity.clone()).or_insert(0) += 1;
                }

                if seen_global.insert(identity) {
                    let (site, _) = night_sites.resolve(night.as_deref(), site_id, site_assumed);
                    frames.push(StatisticsFrame {
                        project_name,
                        filter: filter.unwrap_or_default(),
                        seconds: exposure_s.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(0.0),
                        night,
                        camera,
                        date_obs,
                        ra,
                        dec,
                        site,
                    });
                }
            }
        }
        drop(conn);

        // Sonne und Mond je Aufnahme kosten hier die meiste Zeit. Summiert wird danach der Reihe nach, damit jede
        // Rundung gleich bleibt.
        let skies: Vec<_> = frames
            .par_iter()
            .map(|frame| light_sky(frame.date_obs.as_deref(), frame.ra, frame.dec, frame.site))
            .collect();
        for (frame, sky) in frames.into_iter().zip(skies) {
            let (filter, secs) = (frame.filter.as_str(), frame.seconds);
            total_exposure.add(filter, secs);

            let cam_key = frame.camera.as_deref().unwrap_or("").trim().to_owned();
            let cam_entry = camera_acc.entry(cam_key).or_insert((0.0, 0));
            cam_entry.0 += secs;
            cam_entry.1 += 1;

            sky_acc.add(sky.as_ref().map(|(_, sky)| sky), filter, secs);
            let start_ms = sky.map(|(start, _)| start).or_else(|| frame.date_obs.as_deref().and_then(parse_utc));

            if let Some(n) = frame.night
                && !n.is_empty()
            {
                if let Some(ym) = parse_year_month(&n) {
                    let m_entry = by_month_map.entry(ym).or_default();
                    m_entry.exposure.add(filter, secs);
                    m_entry.projects.insert(frame.project_name.clone());
                }
                let n_entry = by_night_map.entry(n).or_default();
                n_entry.exposure.add(filter, secs);
                n_entry.projects.insert(frame.project_name);
                if let Some(start) = start_ms {
                    n_entry.time_sum += start as f64;
                    n_entry.time_count += 1;
                }
            }
        }

        let mut duplicate_files: u32 = 0;
        let mut duplicate_bytes: u64 = 0;
        for ((_, size_bytes), copies) in present_copies {
            if copies > 1 {
                let extra = copies - 1;
                duplicate_files = duplicate_files.saturating_add(extra);
                duplicate_bytes =
                    duplicate_bytes.saturating_add(u64::from(extra).saturating_mul(i64_to_u64(size_bytes)));
            }
        }

        let mut cameras: Vec<FilterExposure> = camera_acc
            .into_iter()
            .map(|(filter, (seconds, count))| FilterExposure { filter, seconds, count })
            .collect();
        cameras.sort_by(|a, b| b.seconds.total_cmp(&a.seconds).then_with(|| a.filter.cmp(&b.filter)));

        let by_night: Vec<PeriodRow> = by_night_map
            .into_iter()
            .map(|(period, acc)| PeriodRow {
                period,
                moon: (acc.time_count > 0).then(|| moon_at((acc.time_sum / f64::from(acc.time_count)) as i64)),
                exposure: acc.exposure.finish(),
                projects: acc.projects.into_iter().collect(),
            })
            .collect();

        let months = build_gapless_months(by_month_map);

        Ok(Statistics {
            exposure: total_exposure.finish(),
            nights: by_night.len() as u32,
            projects_with_lights: projects_with_lights.len() as u32,
            cameras,
            months,
            by_night,
            duplicate_files,
            duplicate_bytes,
            sky: sky_acc.finish(),
        })
    }

    pub fn storage(&self) -> Result<StorageOverview, IndexError> {
        let conn = self.lock();

        // 1. Laufwerke über volume::volume_of zusammenfassen (nur erreichbare).
        let mut volumes_by_guid: HashMap<String, VolumeRow> = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT r.path, r.volume_guid, COALESCE(SUM(f.size_bytes), 0)
                 FROM root r
                 LEFT JOIN location l ON l.root_id = r.id
                 LEFT JOIN folder f ON f.location_id = l.id
                 GROUP BY r.id
                 ORDER BY r.id",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, i64>(2)?))
            })?;
            for item in rows {
                let (path_str, saved_guid, root_bytes) = item?;
                let path = Path::new(&path_str);
                if std::fs::read_dir(path).is_err() {
                    continue;
                }
                let Some(vol) = volume::volume_of(path) else {
                    continue;
                };
                if let Some(ref expected) = saved_guid
                    && !vol.guid.eq_ignore_ascii_case(expected)
                {
                    continue;
                }
                let bytes = i64_to_u64(root_bytes);
                let guid_key = vol.guid.to_lowercase();
                let entry = volumes_by_guid.entry(guid_key).or_insert_with(|| VolumeRow {
                    letter: format_volume_letter(&vol.mount),
                    label: vol.label,
                    total_bytes: vol.total_bytes,
                    free_bytes: vol.free_bytes,
                    is_hdd: vol.is_hdd,
                    astro_bytes: 0,
                });
                entry.astro_bytes = entry.astro_bytes.saturating_add(bytes);
            }
        }
        let mut volumes: Vec<VolumeRow> = volumes_by_guid.into_values().collect();
        volumes.sort_by_key(|a| a.letter.to_lowercase());

        // 2. Projekte, Orte, Ordner und Licht-Status in Sammelabfragen laden.
        let projects_raw: Vec<(i64, String)> = {
            let mut stmt = conn.prepare("SELECT id, name FROM project")?;
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
        };

        let mut folders_by_loc: HashMap<i64, Vec<FolderRow>> = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT location_id, rel_path, kind, file_count, size_bytes
                 FROM folder
                 ORDER BY rel_path",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, u32>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })?;
            for item in rows {
                let (loc_id, rel_path, kind_str, file_count, size_bytes) = item?;
                folders_by_loc.entry(loc_id).or_default().push(FolderRow {
                    rel_path,
                    kind: parse_folder_kind(&kind_str)?,
                    file_count,
                    size_bytes: i64_to_u64(size_bytes),
                });
            }
        }

        let mut locations_by_project: HashMap<i64, Vec<LocationRow>> = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT l.id, l.project_id, r.path, l.folder, r.role, l.link_source, l.present, r.online
                 FROM location l
                 JOIN root r ON r.id = l.root_id
                 ORDER BY CASE r.role WHEN 'library' THEN 0 ELSE 1 END, l.id",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(RawLocationRow {
                    id: r.get(0)?,
                    project_id: r.get(1)?,
                    root_path: r.get(2)?,
                    folder: r.get(3)?,
                    role_str: r.get(4)?,
                    link_str: r.get(5)?,
                    present: r.get(6)?,
                    online: r.get(7)?,
                })
            })?;
            for item in rows {
                let row = item?;
                let folders = folders_by_loc.remove(&row.id).unwrap_or_default();
                let size_bytes: u64 = folders.iter().fold(0u64, |acc, f| acc.saturating_add(f.size_bytes));
                locations_by_project.entry(row.project_id).or_default().push(LocationRow {
                    id: row.id,
                    path: PathBuf::from(row.root_path).join(row.folder),
                    role: parse_root_role(&row.role_str)?,
                    link_source: parse_link_source(&row.link_str)?,
                    available: row.online && row.present,
                    online: row.online,
                    size_bytes,
                    folders,
                });
            }
        }

        let rejected = load_rejected_lights(&conn)?;
        let mut lights_by_project: HashMap<i64, LightsStateAcc> = HashMap::new();
        if rejected.is_empty() {
            let mut stmt = conn.prepare(
                "SELECT l.project_id, r.role, r.online, l.present, ls.state
                 FROM light_set ls
                 JOIN location l ON l.id = ls.location_id
                 JOIN root r ON r.id = l.root_id
                 WHERE ls.rejected = 0
                   AND EXISTS (
                       SELECT 1 FROM light li WHERE li.light_set_id = ls.id AND li.error IS NULL
                   )",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, bool>(2)?,
                    r.get::<_, bool>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })?;
            for item in rows {
                let (project_id, role_str, online, present, ls_state) = item?;
                lights_by_project.entry(project_id).or_default().observe(
                    parse_root_role(&role_str)?,
                    online,
                    present,
                    &ls_state,
                );
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT l.project_id, r.role, r.online, l.present, ls.state, li.file_name, li.size_bytes
                 FROM light li
                 JOIN light_set ls ON ls.id = li.light_set_id
                 JOIN location l ON l.id = ls.location_id
                 JOIN root r ON r.id = l.root_id
                 WHERE ls.rejected = 0 AND li.error IS NULL",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let project_id: i64 = row.get(0)?;
                if let Some(rej) = rejected.get(&project_id) {
                    let file_name: String = row.get(5)?;
                    let size_bytes: i64 = row.get(6)?;
                    if rej.contains(&(file_name.to_lowercase(), size_bytes)) {
                        continue;
                    }
                }
                let role_str: String = row.get(1)?;
                let online: bool = row.get(2)?;
                let present: bool = row.get(3)?;
                let ls_state: String = row.get(4)?;
                lights_by_project.entry(project_id).or_default().observe(
                    parse_root_role(&role_str)?,
                    online,
                    present,
                    &ls_state,
                );
            }
        }

        let mut projects: Vec<StorageProject> = Vec::with_capacity(projects_raw.len());
        for (id, name) in projects_raw {
            let locations = locations_by_project.remove(&id).unwrap_or_default();
            let size_bytes = locations.iter().fold(0u64, |acc, loc| acc.saturating_add(loc.size_bytes));
            let lights = lights_by_project.remove(&id).unwrap_or_default().finish();
            projects.push(StorageProject { id, name, lights, locations, size_bytes });
        }

        projects.sort_by(|a, b| {
            b.size_bytes
                .cmp(&a.size_bytes)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        });

        Ok(StorageOverview { volumes, projects })
    }

    /// Alle Ordner mit Einzelaufnahmen samt Dateinamen und Größen, nach Projekt sortiert.
    pub fn light_set_files(&self) -> Result<Vec<LightSetFiles>, IndexError> {
        let conn = self.lock();
        let mut sets: Vec<LightSetFiles> = Vec::new();
        let mut index_by_id: HashMap<i64, usize> = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT ls.id, l.project_id, l.id, r.path, l.folder, ls.rel_path, r.id, r.role, r.online,
                        l.present, ls.state, ls.rejected
                 FROM light_set ls
                 JOIN location l ON l.id = ls.location_id
                 JOIN root r ON r.id = l.root_id
                 ORDER BY l.project_id, ls.id",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(RawLightSetRow {
                    id: r.get(0)?,
                    project_id: r.get(1)?,
                    location_id: r.get(2)?,
                    root_path: r.get(3)?,
                    folder: r.get(4)?,
                    rel_path: r.get(5)?,
                    root_id: r.get(6)?,
                    role_str: r.get(7)?,
                    online: r.get(8)?,
                    present: r.get(9)?,
                    state: r.get(10)?,
                    rejected: r.get(11)?,
                })
            })?;
            for row in rows {
                let row = row?;
                index_by_id.insert(row.id, sets.len());
                sets.push(LightSetFiles {
                    light_set_id: row.id,
                    project_id: row.project_id,
                    location_id: row.location_id,
                    path: join_rel_path(Path::new(&row.root_path), &row.folder, &row.rel_path),
                    location_path: PathBuf::from(&row.root_path).join(&row.folder),
                    rel_path: row.rel_path,
                    root_id: row.root_id,
                    root_role: parse_root_role(&row.role_str)?,
                    available: row.online && row.present && row.state == "present",
                    rejected: row.rejected,
                    files: Vec::new(),
                });
            }
        }
        let mut stmt =
            conn.prepare("SELECT light_set_id, file_name, size_bytes FROM light ORDER BY light_set_id, file_name")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)))?;
        for row in rows {
            let (set_id, name, size) = row?;
            if let Some(&index) = index_by_id.get(&set_id) {
                sets[index].files.push((name, i64_to_u64(size)));
            }
        }
        Ok(sets)
    }
}

struct RawLightSetRow {
    id: i64,
    project_id: i64,
    location_id: i64,
    root_path: String,
    folder: String,
    rel_path: String,
    root_id: i64,
    role_str: String,
    online: bool,
    present: bool,
    state: String,
    rejected: bool,
}

struct ProjectListRow {
    id: i64,
    name: String,
    title: Option<String>,
    mi_role: Option<String>,
    kind_str: String,
    object_code: Option<String>,
    center_ra: Option<f64>,
    center_dec: Option<f64>,
    main_image_id: Option<i64>,
    main_image_pinned: bool,
    mi_w: Option<u32>,
    mi_h: Option<u32>,
    mi_mod: Option<i64>,
    status_str: String,
    status_ms: Option<i64>,
    reopened_ms: Option<i64>,
}

struct RawLocationRow {
    id: i64,
    project_id: i64,
    root_path: String,
    folder: String,
    role_str: String,
    link_str: String,
    present: bool,
    online: bool,
}

struct ProjectHeaderRow {
    name: String,
    title: Option<String>,
    mi_role: Option<String>,
    kind_str: String,
    object_code: Option<String>,
    center_ra: Option<f64>,
    center_dec: Option<f64>,
    main_image_id: Option<i64>,
    main_image_pinned: bool,
    notes: String,
    mi_w: Option<u32>,
    mi_h: Option<u32>,
    mi_mod: Option<i64>,
    status_str: String,
    status_ms: Option<i64>,
    reopened_ms: Option<i64>,
}

struct RawImageRow {
    id: i64,
    rel_path: String,
    role_str: String,
    size_bytes: i64,
    modified_ms: i64,
    width: Option<u32>,
    height: Option<u32>,
    filter: Option<String>,
    stack_count: Option<u32>,
    date_obs: Option<String>,
    program: Option<String>,
    wcs_json: Option<String>,
    wcs_source: Option<String>,
    scale_arcsec: Option<f64>,
    north_angle: Option<f64>,
    field_w: Option<f64>,
    field_h: Option<f64>,
    history_json: String,
    is_linear: Option<bool>,
    error: Option<String>,
}

struct RawProjectRow {
    id: i64,
    name: String,
    title: Option<String>,
    kind: ProjectKind,
    object_code: Option<String>,
    center: Option<(f64, f64)>,
    main_image: Option<ImageRef>,
    main_image_pinned: bool,
    status: ProjectStatus,
    status_ms: Option<i64>,
    reopened_ms: Option<i64>,
}

#[derive(Default)]
pub(crate) struct ExposureAcc {
    seconds: f64,
    count: u32,
    by_filter: HashMap<String, (f64, u32)>,
}

impl ExposureAcc {
    pub(crate) fn add(&mut self, filter: &str, seconds: f64) {
        self.seconds += seconds;
        self.count += 1;
        let key = filter.trim().to_owned();
        let entry = self.by_filter.entry(key).or_insert((0.0, 0));
        entry.0 += seconds;
        entry.1 += 1;
    }

    pub(crate) fn finish(self) -> Exposure {
        let mut by_filter: Vec<FilterExposure> = self
            .by_filter
            .into_iter()
            .map(|(filter, (seconds, count))| FilterExposure { filter, seconds, count })
            .collect();
        by_filter.sort_by(|a, b| b.seconds.total_cmp(&a.seconds).then_with(|| a.filter.cmp(&b.filter)));
        Exposure { seconds: self.seconds, count: self.count, by_filter }
    }
}

#[derive(Default)]
struct LightsStateAcc {
    local_avail: bool,
    archive_avail: bool,
    local_offline: bool,
    archive_offline: bool,
    missing: bool,
}

impl LightsStateAcc {
    fn observe(&mut self, role: RootRole, online: bool, present: bool, ls_state: &str) {
        if !online {
            match role {
                RootRole::Library => self.local_offline = true,
                RootRole::Archive => self.archive_offline = true,
            }
        } else if present && ls_state == "present" {
            match role {
                RootRole::Library => self.local_avail = true,
                RootRole::Archive => self.archive_avail = true,
            }
        } else {
            self.missing = true;
        }
    }

    fn finish(self) -> LightsState {
        if self.local_avail && (self.archive_avail || self.archive_offline) {
            LightsState::Both
        } else if self.local_avail {
            LightsState::Local
        } else if self.archive_avail {
            LightsState::Archived
        } else if self.archive_offline || self.local_offline {
            LightsState::Offline
        } else if self.missing {
            LightsState::Missing
        } else {
            LightsState::None
        }
    }
}

#[derive(Default)]
struct ProjectLightsAcc {
    seen: HashSet<(String, i64)>,
    exposure: ExposureAcc,
    seen_rejected: HashSet<(String, i64)>,
    rejected: ExposureAcc,
    nights: BTreeSet<String>,
    state: LightsStateAcc,
    max_modified_ms: Option<i64>,
}

#[derive(Hash, PartialEq, Eq)]
struct SessionKey {
    night: String,
    filter: String,
    exposure_us: i64,
    gain_c: Option<i64>,
    camera: Option<String>,
}

struct SessionAcc {
    exposure_s: f64,
    gain: Option<f64>,
    count: u32,
    seconds: f64,
    temp_min_c: Option<f64>,
    temp_max_c: Option<f64>,
    first: Option<String>,
    last: Option<String>,
    sky: SessionSkyAcc,
}

struct StatisticsFrame {
    project_name: String,
    filter: String,
    seconds: f64,
    night: Option<String>,
    camera: Option<String>,
    date_obs: Option<String>,
    ra: Option<f64>,
    dec: Option<f64>,
    site: Option<Site>,
}

#[derive(Default)]
struct PeriodAcc {
    exposure: ExposureAcc,
    projects: BTreeSet<String>,
    /// Summe und Zahl der Aufnahmezeitpunkte (ms), für den Mond zur mittleren Zeit.
    time_sum: f64,
    time_count: u32,
}

/// Bilder eines Projekts, wichtigste Rolle zuerst, darin die neuesten.
fn load_project_images(conn: &Connection, project_id: i64) -> Result<Vec<ImageRow>, IndexError> {
    let mut stmt = conn.prepare(
        "SELECT
             i.id, i.rel_path, i.role, i.size_bytes, i.modified_ms,
             i.width, i.height, i.filter, i.stack_count, i.date_obs, i.program,
             i.wcs, i.wcs_source, i.scale_arcsec, i.north_angle,
             i.field_width, i.field_height, i.history, i.is_linear, i.error
         FROM image i
         JOIN location l ON l.id = i.location_id
         WHERE l.project_id = ?1",
    )?;
    let rows = stmt.query_map([project_id], |r| {
        Ok(RawImageRow {
            id: r.get(0)?,
            rel_path: r.get(1)?,
            role_str: r.get(2)?,
            size_bytes: r.get(3)?,
            modified_ms: r.get(4)?,
            width: r.get(5)?,
            height: r.get(6)?,
            filter: r.get(7)?,
            stack_count: r.get(8)?,
            date_obs: r.get(9)?,
            program: r.get(10)?,
            wcs_json: r.get(11)?,
            wcs_source: r.get(12)?,
            scale_arcsec: r.get(13)?,
            north_angle: r.get(14)?,
            field_w: r.get(15)?,
            field_h: r.get(16)?,
            history_json: r.get(17)?,
            is_linear: r.get(18)?,
            error: r.get(19)?,
        })
    })?;
    let mut out = Vec::new();
    for item in rows {
        let raw = item?;
        let wcs = match raw.wcs_json {
            Some(text) => Some(serde_json::from_str::<astro_sky::Wcs>(&text)?),
            None => None,
        };
        let history: Vec<String> = serde_json::from_str(&raw.history_json)?;
        out.push(ImageRow {
            id: raw.id,
            rel_path: raw.rel_path,
            role: parse_image_role(&raw.role_str)?,
            size_bytes: i64_to_u64(raw.size_bytes),
            modified_ms: raw.modified_ms,
            width: raw.width,
            height: raw.height,
            filter: raw.filter,
            stack_count: raw.stack_count,
            date_obs: raw.date_obs,
            program: raw.program,
            wcs,
            wcs_source: raw.wcs_source,
            scale_arcsec: raw.scale_arcsec,
            north_angle: raw.north_angle,
            field: raw.field_w.zip(raw.field_h),
            history,
            is_linear: raw.is_linear,
            error: raw.error,
        });
    }

    out.sort_by(|a, b| {
        image_role_order(a.role)
            .cmp(&image_role_order(b.role))
            .then_with(|| b.modified_ms.cmp(&a.modified_ms))
            .then_with(|| a.rel_path.to_lowercase().cmp(&b.rel_path.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(out)
}

fn load_project_locations(conn: &Connection, project_id: i64) -> Result<Vec<LocationRow>, IndexError> {
    let mut folders_by_loc: HashMap<i64, Vec<FolderRow>> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT f.location_id, f.rel_path, f.kind, f.file_count, f.size_bytes
             FROM folder f
             JOIN location l ON l.id = f.location_id
             WHERE l.project_id = ?1
             ORDER BY f.rel_path",
        )?;
        let rows = stmt.query_map([project_id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, u32>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })?;
        for item in rows {
            let (loc_id, rel_path, kind_str, file_count, size_bytes) = item?;
            folders_by_loc.entry(loc_id).or_default().push(FolderRow {
                rel_path,
                kind: parse_folder_kind(&kind_str)?,
                file_count,
                size_bytes: i64_to_u64(size_bytes),
            });
        }
    }

    let mut stmt = conn.prepare(
        "SELECT l.id, r.path, l.folder, r.role, l.link_source, l.present, r.online
         FROM location l
         JOIN root r ON r.id = l.root_id
         WHERE l.project_id = ?1
         ORDER BY CASE r.role WHEN 'library' THEN 0 ELSE 1 END, l.id",
    )?;
    let rows = stmt.query_map([project_id], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, bool>(5)?,
            r.get::<_, bool>(6)?,
        ))
    })?;

    let mut out = Vec::new();
    for item in rows {
        let (loc_id, root_path, folder, role_str, link_str, present, online) = item?;
        let folders = folders_by_loc.remove(&loc_id).unwrap_or_default();
        let size_bytes = folders.iter().fold(0u64, |acc, f| acc.saturating_add(f.size_bytes));
        out.push(LocationRow {
            id: loc_id,
            path: PathBuf::from(root_path).join(folder),
            role: parse_root_role(&role_str)?,
            link_source: parse_link_source(&link_str)?,
            available: online && present,
            online,
            size_bytes,
            folders,
        });
    }
    Ok(out)
}

fn image_role_order(role: ImageRole) -> u8 {
    match role {
        ImageRole::Final => 0,
        ImageRole::Stack => 1,
        ImageRole::MasterStack => 2,
        ImageRole::Derived => 3,
        ImageRole::Starless => 4,
        ImageRole::Starmask => 5,
        ImageRole::Channel => 6,
        ImageRole::Intermediate => 7,
        ImageRole::Sequence => 8,
    }
}

fn parse_year_month(night: &str) -> Option<(i32, u32)> {
    let mut parts = night.split('-');
    let year: i32 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    if (1900..=2200).contains(&year) && (1..=12).contains(&month) { Some((year, month)) } else { None }
}

fn build_gapless_months(mut map: BTreeMap<(i32, u32), PeriodAcc>) -> Vec<PeriodRow> {
    let (Some(&(first_y, first_m)), Some(&(last_y, last_m))) = (map.keys().next(), map.keys().next_back())
    else {
        return Vec::new();
    };

    let mut result = Vec::new();
    let (mut y, mut m) = (first_y, first_m);
    while (y, m) <= (last_y, last_m) {
        let period = format!("{y:04}-{m:02}");
        if let Some(acc) = map.remove(&(y, m)) {
            result.push(PeriodRow {
                period,
                exposure: acc.exposure.finish(),
                projects: acc.projects.into_iter().collect(),
                moon: None,
            });
        } else {
            result.push(PeriodRow { period, exposure: Exposure::default(), projects: Vec::new(), moon: None });
        }
        if m == 12 {
            y += 1;
            m = 1;
        } else {
            m += 1;
        }
    }
    result
}

fn format_volume_letter(mount: &Path) -> String {
    let raw = mount.to_string_lossy();
    let trimmed = raw.trim_end_matches(['\\', '/']);
    if trimmed.is_empty() { raw.into_owned() } else { trimmed.to_owned() }
}
