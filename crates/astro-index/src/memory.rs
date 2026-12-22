//! Angaben des Nutzers zu Projekten, deren Ordner aus der App entfernt wurden (Tabellen `project_memory` und
//! `link_memory`, Stand 7).

use crate::db::plan_root_changes;
use crate::files::{SOLVE_DONE, SOLVE_PENDING};
use crate::merge::{self, ProjectUserData, load_project_user_data, merge_notes, normalized_title};
use crate::model::{MergedProject, RemovalImpact, RootConfig};
use crate::{IndexError, Library};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{BTreeMap, HashSet};

/// Eine Zeile in `project_memory`.
#[derive(Debug, Default)]
struct Memory {
    /// `project.name`, bei Projekten der Bibliothek also ihr Ordner.
    folder: String,
    title: Option<String>,
    notes: String,
    /// `None`: Der Nutzer hat über den Status nie entschieden.
    status: Option<StatusChoice>,
    /// Bilder relativ zum Projektordner.
    main_image: Option<String>,
    solved: Vec<String>,
    /// Geänderte Zielzeiten in Sekunden je Filter (Großbuchstaben).
    goals: BTreeMap<String, u32>,
    /// Vom Nutzer gewählter Standort für Aufnahmen ohne Ortsangabe (`project_place.manual = 1`).
    place_site_id: Option<i64>,
}

#[derive(Debug)]
struct StatusChoice {
    status: String,
    chosen_ms: i64,
    reopened_ms: Option<i64>,
}

impl Memory {
    /// Titel, Notizen, Status, Zielzeiten oder gewählter Standort, also alles, was nicht an einem Bild hängt.
    fn has_choices(&self) -> bool {
        self.title.is_some()
            || !self.notes.is_empty()
            || self.status.is_some()
            || !self.goals.is_empty()
            || self.place_site_id.is_some()
    }

    fn is_empty(&self) -> bool {
        !self.has_choices() && self.main_image.is_none() && self.solved.is_empty()
    }

    /// Ergänzt, was eine ältere Zeile zum selben Ordner noch weiß. Eigene Angaben gehen vor, verschiedene Notizen
    /// stehen untereinander.
    fn complete_from(&mut self, old: Memory) {
        self.title = self.title.take().or(old.title);
        self.notes = merge_notes(&self.notes, &old.notes);
        self.status = self.status.take().or(old.status);
        self.main_image = self.main_image.take().or(old.main_image);
        self.solved.extend(old.solved);
        let mut seen = HashSet::new();
        self.solved.retain(|rel_path| seen.insert(rel_path.to_lowercase()));
        for (filter, seconds) in old.goals {
            self.goals.entry(filter).or_insert(seconds);
        }
        self.place_site_id = self.place_site_id.take().or(old.place_site_id);
    }
}

/// Merkt sich, was mit den Wurzeln `removed` verloren ginge. Läuft in der Transaktion von `set_roots`, bevor etwas
/// gelöscht wird.
///
/// - `project_memory`: Fällt der letzte Ordner eines Projekts weg, alles, was der Nutzer ihm gegeben hat. Bleibt das
///   Projekt mit einem anderen Ordner, nur das festgelegte Hauptbild und die gelösten Bilder aus den entfernten. Gibt
///   es die Zeile schon, gewinnen die neuen Angaben, wo welche da sind.
/// - `link_memory`: jeder Archivordner in `removed` mit `link_source = 'user'` und dem Namen seines Projekts.
pub(crate) fn remember(conn: &Connection, removed: &[i64], now_ms: i64) -> Result<(), IndexError> {
    let removed: HashSet<i64> = removed.iter().copied().collect();
    remember_links(conn, &removed)?;

    for (project_id, vanishes) in affected_projects(conn, &removed)? {
        let Some(data) = load_project_user_data(conn, project_id)? else {
            continue;
        };
        let mut memory = Memory {
            main_image: removed_main_image(conn, &data, &removed)?,
            solved: removed_solved_images(conn, project_id, &removed)?,
            ..Memory::default()
        };
        if vanishes {
            memory.title = normalized_title(data.title.as_deref()).map(str::to_owned);
            memory.notes = data.notes.trim().to_owned();
            memory.status = data.status_ms.map(|chosen_ms| StatusChoice {
                status: data.status,
                chosen_ms,
                reopened_ms: data.reopened_ms,
            });
            memory.goals = data.goals;
            memory.place_site_id = data.place.and_then(|(site_id, manual)| manual.then_some(site_id));
        }
        if memory.is_empty() {
            continue;
        }
        memory.folder = data.name;
        if let Some(old) = load_memories(conn, Some(&memory.folder))?.pop() {
            memory.complete_from(old);
        }

        let status = memory.status.as_ref();
        conn.execute(
            "INSERT OR REPLACE INTO project_memory
                 (folder, title, notes, status, status_ms, reopened_ms, main_image, solved, goals,
                  place_site_id, removed_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                memory.folder,
                memory.title,
                memory.notes,
                status.map_or("open", |choice| choice.status.as_str()),
                status.map(|choice| choice.chosen_ms),
                status.and_then(|choice| choice.reopened_ms),
                memory.main_image,
                serde_json::to_string(&memory.solved)?,
                serde_json::to_string(&memory.goals)?,
                memory.place_site_id,
                now_ms
            ],
        )?;
    }
    Ok(())
}

fn remember_links(conn: &Connection, removed: &HashSet<i64>) -> Result<(), IndexError> {
    let mut select = conn.prepare(
        "SELECT l.root_id, l.folder, p.name
         FROM location l
         JOIN root r ON r.id = l.root_id
         JOIN project p ON p.id = l.project_id
         WHERE r.role = 'archive' AND l.link_source = 'user'
         ORDER BY l.id",
    )?;
    let links: Vec<(i64, String, String)> =
        select.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;

    let mut insert =
        conn.prepare("INSERT OR REPLACE INTO link_memory (folder, project_folder) VALUES (?1, ?2)")?;
    for (_, folder, project_folder) in links.iter().filter(|(root_id, _, _)| removed.contains(root_id)) {
        insert.execute(params![folder, project_folder])?;
    }
    Ok(())
}

/// Projekte mit mindestens einem Ordner in `removed`, nach ID. `true`: Es ist ihr letzter, das Projekt verschwindet.
fn affected_projects(conn: &Connection, removed: &HashSet<i64>) -> Result<Vec<(i64, bool)>, IndexError> {
    // Je Projekt: Fällt ein Ordner weg, bleibt einer?
    let mut folders: BTreeMap<i64, (bool, bool)> = BTreeMap::new();
    let mut stmt = conn.prepare("SELECT project_id, root_id FROM location")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let root_id: i64 = row.get(1)?;
        let (goes, stays) = folders.entry(row.get(0)?).or_default();
        if removed.contains(&root_id) {
            *goes = true;
        } else {
            *stays = true;
        }
    }
    Ok(folders
        .into_iter()
        .filter(|(_, (goes, _))| *goes)
        .map(|(project_id, (_, stays))| (project_id, !stays))
        .collect())
}

/// Das festgelegte Hauptbild, wenn es in einer der Wurzeln `removed` liegt.
fn removed_main_image(
    conn: &Connection,
    data: &ProjectUserData,
    removed: &HashSet<i64>,
) -> Result<Option<String>, IndexError> {
    let Some(image_id) = data.main_image_id.filter(|_| data.main_image_pinned) else {
        return Ok(None);
    };
    let image: Option<(String, i64)> = conn
        .query_row(
            "SELECT i.rel_path, l.root_id FROM image i JOIN location l ON l.id = i.location_id WHERE i.id = ?1",
            [image_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(image.and_then(|(rel_path, root_id)| removed.contains(&root_id).then_some(rel_path)))
}

/// Bilder in den Wurzeln `removed`, deren Koordinaten die App bestimmt hat oder noch bestimmen will.
fn removed_solved_images(
    conn: &Connection,
    project_id: i64,
    removed: &HashSet<i64>,
) -> Result<Vec<String>, IndexError> {
    let mut stmt = conn.prepare(
        "SELECT i.rel_path, l.root_id
         FROM image i
         JOIN location l ON l.id = i.location_id
         WHERE l.project_id = ?1 AND (i.wcs_source IN ('solved', 'manual') OR i.solve_pending = ?2)
         ORDER BY i.rel_path",
    )?;
    let images: Vec<(String, i64)> = stmt
        .query_map([project_id, SOLVE_PENDING], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(images
        .into_iter()
        .filter_map(|(rel_path, root_id)| removed.contains(&root_id).then_some(rel_path))
        .collect())
}

/// Gemerkte Zeilen, die älteste zuerst. Mit `folder` nur die zu diesem Ordner.
fn load_memories(conn: &Connection, folder: Option<&str>) -> Result<Vec<Memory>, IndexError> {
    let mut stmt = conn.prepare(
        "SELECT folder, title, notes, status, status_ms, reopened_ms, main_image, solved, goals, place_site_id
         FROM project_memory
         WHERE ?1 IS NULL OR folder = ?1
         ORDER BY removed_ms, folder",
    )?;
    let mut rows = stmt.query([folder])?;
    let mut memories = Vec::new();
    while let Some(row) = rows.next()? {
        let chosen_ms: Option<i64> = row.get(4)?;
        let status = match chosen_ms {
            Some(chosen_ms) => {
                Some(StatusChoice { status: row.get(3)?, chosen_ms, reopened_ms: row.get(5)? })
            }
            None => None,
        };
        let solved: String = row.get(7)?;
        let goals_json: String = row.get(8)?;
        memories.push(Memory {
            folder: row.get(0)?,
            title: row.get(1)?,
            notes: row.get(2)?,
            status,
            main_image: row.get(6)?,
            solved: serde_json::from_str(&solved)?,
            goals: parse_memory_goals(&goals_json),
            place_site_id: row.get(9)?,
        });
    }
    Ok(memories)
}

/// Liest gemerkte Zielzeiten aus JSON. Kaputtes JSON bricht das Einlesen nicht ab, dann gelten keine Zielzeiten.
fn parse_memory_goals(json: &str) -> BTreeMap<String, u32> {
    let Ok(raw) = serde_json::from_str::<BTreeMap<String, u32>>(json) else {
        return BTreeMap::new();
    };
    raw.into_iter()
        .filter_map(|(filter, seconds)| {
            let key = filter.trim().to_uppercase();
            (!key.is_empty()).then_some((key, seconds))
        })
        .collect()
}

/// Gibt Gemerktes zurück, sobald der Ordner wieder da ist. Läuft am Ende eines vollständigen Einlesens, bevor die
/// Projekte abgeschlossen werden. Liefert Projekte, die dabei in einem anderen aufgegangen sind.
///
/// - `link_memory`: Gibt es den Archivordner und einen Ort der Bibliothek mit dem gemerkten Projektordner, gehört der
///   Archivordner wieder fest zu diesem Projekt (`link_source = 'user'`). Wird dadurch ein Projekt leer, geht es mit
///   [`crate::merge::absorb_project`] darin auf. Hat der Nutzer ihn inzwischen selbst zugeordnet, gilt das.
/// - `project_memory`: Zeile und Projekt gehören zusammen, wenn das Projekt und ein vorhandener Ort (`present`) von ihm
///   so heißen, Bibliothek vor Archiv. Der Ort allein genügt nicht: Ein gleichnamiger Archivordner kann zu einem
///   anderen Projekt gehören. Angaben, die das Projekt inzwischen selbst hat, bleiben, Fehlendes kommt dazu, verschiedene
///   Notizen stehen untereinander.
/// - Hauptbild und gelöste Bilder warten in ihrer Zeile, bis es die Datei im Projekt gibt: Die Bibliothek kann noch
///   fehlen oder der Ordner gerade nicht lesbar sein. Gelöste Bilder ohne Koordinaten bekommen dann `solve_pending`.
/// - Ist nichts mehr offen, verschwindet die Zeile. Zeilen ohne passenden Ordner bleiben stehen.
pub(crate) fn recall(conn: &Connection) -> Result<Vec<MergedProject>, IndexError> {
    let merged = recall_links(conn)?;
    recall_projects(conn)?;
    Ok(merged)
}

fn recall_links(conn: &Connection) -> Result<Vec<MergedProject>, IndexError> {
    let entries: Vec<(String, String)> = {
        let mut stmt = conn.prepare("SELECT folder, project_folder FROM link_memory ORDER BY folder")?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
    };

    let mut merged = Vec::new();
    for (arch_folder, project_folder) in entries {
        let target_pid: Option<i64> = conn
            .query_row(
                "SELECT l.project_id
                 FROM location l
                 JOIN root r ON r.id = l.root_id
                 WHERE r.role = 'library'
                   AND l.link_source = 'library'
                   AND l.present != 0
                   AND l.folder = ?1 COLLATE NOCASE
                 ORDER BY l.id
                 LIMIT 1",
                [&project_folder],
                |r| r.get(0),
            )
            .optional()?;
        let Some(target_pid) = target_pid else {
            continue;
        };

        let arch_locs: Vec<(i64, i64, bool)> = {
            let mut stmt = conn.prepare(
                "SELECT l.id, l.project_id, l.link_source = 'user'
                 FROM location l
                 JOIN root r ON r.id = l.root_id
                 WHERE r.role = 'archive'
                   AND l.present != 0
                   AND l.folder = ?1 COLLATE NOCASE
                 ORDER BY l.id",
            )?;
            stmt.query_map([&arch_folder], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<_>>()?
        };
        if arch_locs.is_empty() {
            continue;
        }

        for (loc_id, old_pid, _) in arch_locs.into_iter().filter(|&(_, _, chosen_by_user)| !chosen_by_user) {
            conn.execute(
                "UPDATE location SET project_id = ?1, link_source = 'user' WHERE id = ?2",
                params![target_pid, loc_id],
            )?;
            if old_pid == target_pid {
                continue;
            }
            let remaining: i64 =
                conn.query_row("SELECT COUNT(*) FROM location WHERE project_id = ?1", [old_pid], |r| {
                    r.get(0)
                })?;
            if remaining == 0 {
                merge::absorb_project(conn, target_pid, old_pid)?;
                merged.push(MergedProject { from: old_pid, into: target_pid });
            } else {
                crate::planning::follow_moved_location(conn, loc_id, old_pid, target_pid)?;
            }
        }

        conn.execute("DELETE FROM link_memory WHERE folder = ?1", [&arch_folder])?;
    }
    Ok(merged)
}

fn recall_projects(conn: &Connection) -> Result<(), IndexError> {
    for memory in load_memories(conn, None)? {
        let project_id: Option<i64> = conn
            .query_row(
                "SELECT l.project_id
                 FROM location l
                 JOIN root r ON r.id = l.root_id
                 JOIN project p ON p.id = l.project_id
                 WHERE l.present != 0
                   AND l.folder = ?1 COLLATE NOCASE
                   AND p.name = ?1 COLLATE NOCASE
                 ORDER BY CASE WHEN r.role = 'library' THEN 0 ELSE 1 END, l.id
                 LIMIT 1",
                [&memory.folder],
                |r| r.get(0),
            )
            .optional()?;
        let Some(project_id) = project_id else {
            continue;
        };
        let Some(data) = load_project_user_data(conn, project_id)? else {
            continue;
        };

        if memory.has_choices() {
            let title = normalized_title(data.title.as_deref()).or(memory.title.as_deref());
            let notes = merge_notes(&data.notes, &memory.notes);
            conn.execute(
                "UPDATE project SET title = ?1, notes = ?2 WHERE id = ?3",
                params![title, notes, project_id],
            )?;
        }
        if !data.has_status()
            && let Some(choice) = &memory.status
        {
            conn.execute(
                "UPDATE project SET status = ?1, status_ms = ?2, reopened_ms = ?3 WHERE id = ?4",
                params![choice.status, choice.chosen_ms, choice.reopened_ms, project_id],
            )?;
        }
        if !memory.goals.is_empty() {
            let mut insert_goal =
                conn.prepare("INSERT OR IGNORE INTO goal (project_id, filter, seconds) VALUES (?1, ?2, ?3)")?;
            for (filter, &seconds) in &memory.goals {
                insert_goal.execute(params![project_id, filter, seconds])?;
            }
        }
        if !data.has_manual_place()
            && let Some(site_id) = memory.place_site_id
            && site_exists(conn, site_id)?
        {
            let old_site = data.place.map(|(id, _)| id);
            conn.execute(
                "INSERT INTO project_place (project_id, site_id, manual) VALUES (?1, ?2, 1)
                 ON CONFLICT (project_id) DO UPDATE SET site_id = excluded.site_id, manual = 1",
                params![project_id, site_id],
            )?;
            crate::planning::apply_project_assumed_site(conn, project_id, site_id)?;
            if let Some(old_id) = old_site
                && old_id != site_id
            {
                crate::planning::delete_unused_site(conn, old_id)?;
            }
        }

        // Hat der Nutzer inzwischen ein anderes Bild festgelegt, gilt das.
        let mut waiting_image = memory.main_image.as_deref().filter(|_| !data.has_pinned_image());
        if let Some(rel_path) = waiting_image
            && let Some(image_id) = find_main_image(conn, project_id, rel_path)?
        {
            conn.execute(
                "UPDATE project SET main_image_id = ?1, main_image_pinned = 1 WHERE id = ?2",
                params![image_id, project_id],
            )?;
            waiting_image = None;
        }
        let mut waiting_solved: Vec<&str> = Vec::new();
        for rel_path in &memory.solved {
            if !mark_to_solve(conn, project_id, rel_path)? {
                waiting_solved.push(rel_path);
            }
        }

        if waiting_image.is_none() && waiting_solved.is_empty() {
            conn.execute("DELETE FROM project_memory WHERE folder = ?1", [&memory.folder])?;
        } else if memory.has_choices()
            || waiting_image.is_some() != memory.main_image.is_some()
            || waiting_solved.len() != memory.solved.len()
        {
            conn.execute(
                "UPDATE project_memory
                 SET title = NULL, notes = '', status = 'open', status_ms = NULL, reopened_ms = NULL,
                     goals = '{}', place_site_id = NULL, main_image = ?1, solved = ?2
                 WHERE folder = ?3",
                params![waiting_image, serde_json::to_string(&waiting_solved)?, memory.folder],
            )?;
        }
    }
    Ok(())
}

fn site_exists(conn: &Connection, site_id: i64) -> Result<bool, IndexError> {
    Ok(conn
        .query_row("SELECT 1 FROM site WHERE id = ?1", [site_id], |_| Ok(true))
        .optional()?
        .unwrap_or(false))
}

/// Ein lesbares Bild des Projekts mit diesem Pfad, Bibliothek vor Archiv.
fn find_main_image(conn: &Connection, project_id: i64, rel_path: &str) -> Result<Option<i64>, IndexError> {
    Ok(conn
        .query_row(
            "SELECT i.id
             FROM image i
             JOIN location l ON l.id = i.location_id
             JOIN root r ON r.id = l.root_id
             WHERE l.project_id = ?1
               AND i.rel_path = ?2 COLLATE NOCASE
               AND i.error IS NULL
               AND i.width IS NOT NULL
               AND i.height IS NOT NULL
             ORDER BY CASE WHEN r.role = 'library' THEN 0 ELSE 1 END, i.id
             LIMIT 1",
            params![project_id, rel_path],
            |r| r.get(0),
        )
        .optional()?)
}

/// Merkt ein Bild ohne Koordinaten zum Lösen vor. `false`, wenn das Projekt die Datei (noch) nicht hat.
fn mark_to_solve(conn: &Connection, project_id: i64, rel_path: &str) -> Result<bool, IndexError> {
    let known: bool = conn.query_row(
        "SELECT EXISTS (
             SELECT 1 FROM image i JOIN location l ON l.id = i.location_id
             WHERE l.project_id = ?1 AND i.rel_path = ?2 COLLATE NOCASE
         )",
        params![project_id, rel_path],
        |r| r.get(0),
    )?;
    if known {
        conn.execute(
            "UPDATE image SET solve_pending = ?1
             WHERE location_id IN (SELECT id FROM location WHERE project_id = ?2)
               AND rel_path = ?3 COLLATE NOCASE
               AND wcs IS NULL
               AND solve_pending = ?4",
            params![SOLVE_PENDING, project_id, rel_path, SOLVE_DONE],
        )?;
    }
    Ok(known)
}

impl Library {
    /// Was aus der App verschwände, wenn [`Library::set_roots`] mit `roots` käme. Ändert nichts.
    pub fn removal_impact(&self, roots: &[RootConfig]) -> Result<RemovalImpact, IndexError> {
        let conn = self.lock();
        let removed: HashSet<i64> = plan_root_changes(&conn, roots)?.removed_ids.into_iter().collect();

        let mut impact = RemovalImpact::default();
        for (project_id, vanishes) in affected_projects(&conn, &removed)? {
            let Some(data) = load_project_user_data(&conn, project_id)? else {
                continue;
            };
            impact.pinned_images += u32::from(removed_main_image(&conn, &data, &removed)?.is_some());
            if vanishes {
                impact.projects += 1;
                impact.titles += u32::from(data.has_title());
                impact.notes += u32::from(data.has_notes());
                impact.statuses += u32::from(data.has_status());
            }
        }

        let mut images = conn.prepare(
            "SELECT COUNT(*) FROM image i JOIN location l ON l.id = i.location_id WHERE l.root_id = ?1",
        )?;
        let mut lights = conn.prepare(
            "SELECT COUNT(*)
             FROM light li
             JOIN light_set ls ON ls.id = li.light_set_id
             JOIN location l ON l.id = ls.location_id
             WHERE l.root_id = ?1",
        )?;
        for root_id in removed {
            impact.images += images.query_row([root_id], |r| r.get::<_, u32>(0))?;
            impact.lights += lights.query_row([root_id], |r| r.get::<_, u32>(0))?;
        }
        Ok(impact)
    }
}
