//! Zwei Projekte zusammenlegen, ohne dass Angaben des Nutzers verloren gehen.

use crate::IndexError;
use crate::model::MergedProject;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeMap;

/// Gespeicherte Angaben des Nutzers zu einem Projekt.
#[derive(Debug, Clone)]
pub(crate) struct ProjectUserData {
    pub(crate) name: String,
    pub(crate) title: Option<String>,
    pub(crate) notes: String,
    pub(crate) main_image_id: Option<i64>,
    pub(crate) main_image_pinned: bool,
    pub(crate) status: String,
    pub(crate) status_ms: Option<i64>,
    pub(crate) reopened_ms: Option<i64>,
    pub(crate) goals: BTreeMap<String, u32>,
    /// Angenommener Standort des Projekts: `(site_id, vom Nutzer gewählt)`.
    pub(crate) place: Option<(i64, bool)>,
}

impl ProjectUserData {
    pub(crate) fn has_title(&self) -> bool {
        normalized_title(self.title.as_deref()).is_some()
    }

    pub(crate) fn has_notes(&self) -> bool {
        !self.notes.trim().is_empty()
    }

    pub(crate) fn has_pinned_image(&self) -> bool {
        self.main_image_pinned && self.main_image_id.is_some()
    }

    pub(crate) fn has_status(&self) -> bool {
        self.status_ms.is_some()
    }

    pub(crate) fn has_goals(&self) -> bool {
        !self.goals.is_empty()
    }

    pub(crate) fn has_manual_place(&self) -> bool {
        self.place.is_some_and(|(_, manual)| manual)
    }

    pub(crate) fn has_any(&self) -> bool {
        self.has_title()
            || self.has_notes()
            || self.has_pinned_image()
            || self.has_status()
            || self.has_goals()
            || self.has_manual_place()
    }
}

pub(crate) fn normalized_title(title: Option<&str>) -> Option<&str> {
    title.map(str::trim).filter(|t| !t.is_empty())
}

/// Führt zwei Notiztexte ohne Leerraum am Rand zusammen. Steht der eine schon wörtlich im anderen,
/// bleibt der längere; sonst stehen sie mit einer Leerzeile dazwischen untereinander, `primary` zuerst.
pub(crate) fn merge_notes(primary: &str, secondary: &str) -> String {
    let a = primary.trim();
    let b = secondary.trim();
    match (a.is_empty(), b.is_empty()) {
        (true, true) => String::new(),
        (false, true) => a.to_owned(),
        (true, false) => b.to_owned(),
        (false, false) => {
            if a.contains(b) {
                a.to_owned()
            } else if b.contains(a) {
                b.to_owned()
            } else {
                format!("{a}\n\n{b}")
            }
        }
    }
}

pub(crate) fn load_project_user_data(
    conn: &Connection,
    project_id: i64,
) -> Result<Option<ProjectUserData>, IndexError> {
    let data = conn
        .query_row(
            "SELECT name, title, notes, main_image_id, main_image_pinned, status, status_ms, reopened_ms
             FROM project
             WHERE id = ?1",
            [project_id],
            |row| {
                Ok(ProjectUserData {
                    name: row.get(0)?,
                    title: row.get(1)?,
                    notes: row.get(2)?,
                    main_image_id: row.get(3)?,
                    main_image_pinned: row.get(4)?,
                    status: row.get(5)?,
                    status_ms: row.get(6)?,
                    reopened_ms: row.get(7)?,
                    goals: BTreeMap::new(),
                    place: None,
                })
            },
        )
        .optional()?;
    let Some(mut data) = data else {
        return Ok(None);
    };
    data.goals = load_project_goals(conn, project_id)?;
    data.place = conn
        .query_row("SELECT site_id, manual FROM project_place WHERE project_id = ?1", [project_id], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, bool>(1)?))
        })
        .optional()?;
    Ok(Some(data))
}

fn load_project_goals(conn: &Connection, project_id: i64) -> Result<BTreeMap<String, u32>, IndexError> {
    let mut stmt = conn.prepare("SELECT filter, seconds FROM goal WHERE project_id = ?1")?;
    let mut rows = stmt.query([project_id])?;
    let mut goals = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let filter: String = row.get(0)?;
        let seconds: i64 = row.get(1)?;
        let filter = filter.trim().to_uppercase();
        if !filter.is_empty()
            && let Ok(secs) = u32::try_from(seconds)
        {
            goals.insert(filter, secs);
        }
    }
    Ok(goals)
}

/// Ob der Nutzer diesem Projekt etwas gegeben hat: eigener Name, Notiz, festgelegtes Hauptbild, eine Entscheidung
/// über den Status (`status_ms` gesetzt) oder eine geänderte Zielzeit.
pub(crate) fn has_user_data(conn: &Connection, project_id: i64) -> Result<bool, IndexError> {
    Ok(load_project_user_data(conn, project_id)?.is_some_and(|data| data.has_any()))
}

/// Übernimmt `drop` in `keep` und löscht `drop`. Läuft in der Transaktion des Aufrufers.
///
/// - Ordner (`location`) und Aufträge (`job.project_id`) gehören danach `keep`.
/// - Name des Nutzers, Hauptbild und Status: Hat `keep` dazu eine Angabe, gilt sie, sonst die von `drop`. Der Status
///   gilt als angegeben, wenn `status_ms` gesetzt ist, und wandert immer zusammen mit `status_ms` und `reopened_ms`.
/// - Zielzeiten (`goal`): wandern von `drop` an `keep`, je Filter gewinnt `keep`.
/// - Notizen: Haben beide welche und sind sie verschieden, stehen sie mit einer Leerzeile dazwischen untereinander, die
///   von `keep` zuerst.
/// - `project.name` von `keep` bleibt. Abgeleitete Felder (Objekt, Mitte, Art) bestimmt der Aufrufer neu
///   ([`crate::db::finalize_project`]).
pub(crate) fn absorb_project(conn: &Connection, keep: i64, drop: i64) -> Result<(), IndexError> {
    if keep == drop {
        return Ok(());
    }
    let keep_row =
        load_project_user_data(conn, keep)?.ok_or_else(|| IndexError::NotFound(format!("Projekt {keep}")))?;
    let drop_row =
        load_project_user_data(conn, drop)?.ok_or_else(|| IndexError::NotFound(format!("Projekt {drop}")))?;

    let title =
        normalized_title(keep_row.title.as_deref()).or_else(|| normalized_title(drop_row.title.as_deref()));
    let notes = merge_notes(&keep_row.notes, &drop_row.notes);
    let (main_image_id, main_image_pinned) = if keep_row.has_pinned_image() {
        (keep_row.main_image_id, true)
    } else if drop_row.has_pinned_image() {
        (drop_row.main_image_id, true)
    } else {
        (keep_row.main_image_id, false)
    };
    let (status, status_ms, reopened_ms) = if keep_row.has_status() {
        (keep_row.status.as_str(), keep_row.status_ms, keep_row.reopened_ms)
    } else if drop_row.has_status() {
        (drop_row.status.as_str(), drop_row.status_ms, drop_row.reopened_ms)
    } else {
        (keep_row.status.as_str(), None, keep_row.reopened_ms)
    };
    let chosen_place = if keep_row.has_manual_place() {
        keep_row.place
    } else if drop_row.has_manual_place() {
        drop_row.place
    } else {
        keep_row.place.or(drop_row.place)
    };

    // Vor DELETE umhängen: location und goal haben ON DELETE CASCADE, job.project_id ON DELETE SET NULL.
    conn.execute("UPDATE location SET project_id = ?1 WHERE project_id = ?2", params![keep, drop])?;
    conn.execute("UPDATE job SET project_id = ?1 WHERE project_id = ?2", params![keep, drop])?;
    if !drop_row.goals.is_empty() {
        let mut insert_goal =
            conn.prepare("INSERT OR IGNORE INTO goal (project_id, filter, seconds) VALUES (?1, ?2, ?3)")?;
        for (filter, &seconds) in &drop_row.goals {
            insert_goal.execute(params![keep, filter, seconds])?;
        }
    }
    conn.execute(
        "UPDATE project
         SET title = ?1,
             notes = ?2,
             main_image_id = ?3,
             main_image_pinned = ?4,
             status = ?5,
             status_ms = ?6,
             reopened_ms = ?7
         WHERE id = ?8",
        params![title, notes, main_image_id, main_image_pinned, status, status_ms, reopened_ms, keep],
    )?;
    conn.execute("DELETE FROM project WHERE id = ?1", [drop])?;
    if let Some((site_id, manual)) = chosen_place {
        conn.execute(
            "INSERT INTO project_place (project_id, site_id, manual) VALUES (?1, ?2, ?3)
             ON CONFLICT (project_id) DO UPDATE SET site_id = excluded.site_id, manual = excluded.manual",
            params![keep, site_id, manual],
        )?;
        crate::planning::apply_project_assumed_site(conn, keep, site_id)?;
        for old_id in [keep_row.place.map(|(s, _)| s), drop_row.place.map(|(s, _)| s)].into_iter().flatten() {
            if old_id != site_id {
                crate::planning::delete_unused_site(conn, old_id)?;
            }
        }
    }
    Ok(())
}

/// Ein reines Archivprojekt hat seinen Bibliotheksordner bekommen: aus beiden wird eines.
///
/// Hat das Bibliotheksprojekt eigene Angaben, bleibt es und übernimmt das Archivprojekt. Sonst bleibt das Archivprojekt
/// mit seiner ID, denn Aufträge, offene Ansichten und Angaben hängen daran. In beiden Fällen heißt das Ergebnis
/// (`project.name`) wie der Ordner in der Bibliothek.
pub(crate) fn merge_matched(
    conn: &Connection,
    library: i64,
    archive: i64,
) -> Result<MergedProject, IndexError> {
    let library_name = library_folder_name(conn, library)?;
    let merged = if has_user_data(conn, library)? {
        MergedProject { from: archive, into: library }
    } else {
        MergedProject { from: library, into: archive }
    };
    absorb_project(conn, merged.into, merged.from)?;
    conn.execute("UPDATE project SET name = ?1 WHERE id = ?2", params![library_name, merged.into])?;
    Ok(merged)
}

/// Hat der Nutzer einem Projekt einen Archivordner zugeordnet und fiel danach die Bibliothek weg, behält es den Namen
/// seines Projektordners. Taucht der wieder auf, etwa auf einem neuen Laufwerk, gehört beides wieder zusammen. Objekt
/// und Entfernung zählen dabei nicht: Den Regeln hätte der Nutzer den Archivordner gar nicht zuordnen müssen.
pub(crate) fn reunite_linked(conn: &Connection) -> Result<Vec<MergedProject>, IndexError> {
    let mut find = conn.prepare(
        "SELECT lib.project_id, p.id
         FROM project p
         JOIN location lib ON lib.folder = p.name COLLATE NOCASE
         WHERE lib.link_source = 'library'
           AND lib.present != 0
           AND EXISTS (SELECT 1 FROM location l WHERE l.project_id = p.id AND l.link_source = 'user')
           AND NOT EXISTS (SELECT 1 FROM location l WHERE l.project_id = p.id AND l.link_source = 'library')
         ORDER BY p.id, lib.id
         LIMIT 1",
    )?;
    let mut merged = Vec::new();
    // Einzeln suchen, denn jedes Zusammenlegen ändert, welche Projekte es noch gibt.
    while let Some((library, archive)) =
        find.query_row([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))).optional()?
    {
        merged.push(merge_matched(conn, library, archive)?);
    }
    Ok(merged)
}

fn library_folder_name(conn: &Connection, project_id: i64) -> Result<String, IndexError> {
    let project_name: String = conn
        .query_row("SELECT name FROM project WHERE id = ?1", [project_id], |r| r.get(0))
        .optional()?
        .ok_or_else(|| IndexError::NotFound(format!("Projekt {project_id}")))?;
    let folder: Option<String> = conn
        .query_row(
            "SELECT folder FROM location WHERE project_id = ?1 AND link_source = 'library' ORDER BY id LIMIT 1",
            [project_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(folder.unwrap_or(project_name))
}
