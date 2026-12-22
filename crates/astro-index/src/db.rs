//! Datenbank öffnen, Einstellungen, einzelne Änderungen.

use crate::files::{FileVersion, SOLVE_GIVEN_UP, SOLVE_PENDING, system_time_to_ms};
use crate::model::{
    FolderKind, ImageRole, KnownLight, LightPlace, LinkSource, ProjectKind, ProjectStatus, RootConfig,
    RootRole, RootStatus, SolveTarget,
};
use crate::rules::{self, MainCandidate};
use crate::{IndexError, memory, merge};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

const SCHEMA_VERSION: i64 = 10;
/// Stand 1, so wie er beim Nutzer zuerst angelegt wurde. Nie ändern, neue Stände kommen als Migration dazu.
const SCHEMA_SQL: &str = include_str!("schema.sql");
/// Migration auf Stand `i + 2`. Stand 3 und 4 enthalten die Tabellen von `astro-archive`, Stand 5 die Qualität der
/// Einzelaufnahmen, Stand 6 Projektstatus und aussortierte Aufnahmen, Stand 7 gemerkte Angaben entfernter Ordner
/// und neu zu lösende Bilder, Stand 8 Planung (Standorte, Zielzeiten, Merkliste), Stand 9 selbst gesetzte Standorte,
/// Stand 10 angenommene Standorte je Projekt. Angewendete Stände bleiben unverändert.
const MIGRATIONS: [&str; 9] = [
    include_str!("migration_2.sql"),
    include_str!("migration_3.sql"),
    include_str!("migration_4.sql"),
    include_str!("migration_5.sql"),
    include_str!("migration_6.sql"),
    include_str!("migration_7.sql"),
    include_str!("migration_8.sql"),
    include_str!("migration_9.sql"),
    include_str!("migration_10.sql"),
];

/// Ein gemerkter Kurztext aus der deutschen Wikipedia.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct WikiEntry {
    pub title: String,
    pub extract: String,
    pub url: String,
}

/// Zugriff auf den Index. Kann aus mehreren Threads benutzt werden; der Scan öffnet eine eigene
/// Verbindung, damit Abfragen der Oberfläche währenddessen weiterlaufen.
pub struct Library {
    path: PathBuf,
    connection: Mutex<Connection>,
    /// Zuletzt gelesene Standorte samt Stand der Datenbank. Nur bei gesperrter `connection` anfassen.
    pub(crate) places: Mutex<Option<(DataStamp, Arc<crate::planning::PlaceData>)>>,
}

/// Stand der Datenbank aus Sicht einer Verbindung. Zwei gleiche Stempel derselben Verbindung heißen: Dazwischen hat
/// niemand etwas geschrieben. `data_version` zählt die Änderungen aller anderen Verbindungen (Scan, Archiv, andere
/// Programme), `total_changes` die eigenen Zeilen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DataStamp {
    others: i64,
    own: u64,
}

impl DataStamp {
    pub(crate) fn of(conn: &Connection) -> Result<DataStamp, IndexError> {
        let others = conn.pragma_query_value(None, "data_version", |row| row.get(0))?;
        Ok(DataStamp { others, own: conn.total_changes() })
    }
}

impl Library {
    /// Öffnet oder erstellt die Datenbank (WAL, Fremdschlüssel an, 5 s Wartezeit bei Sperren).
    /// `PRAGMA user_version` hält den Schemastand, `schema.sql` ist Stand 1.
    pub fn open(path: &Path) -> Result<Library, IndexError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|source| IndexError::Io { path: parent.to_path_buf(), source })?;
        }

        let mut conn = open_connection(path, true)?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version > SCHEMA_VERSION {
            return Err(IndexError::NewerSchema { found: version, known: SCHEMA_VERSION });
        }
        if version < 0 {
            return Err(IndexError::Invalid(format!("Ungültiger Schemastand: {version}")));
        }
        if version == 0 {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let current: i64 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
            if current > SCHEMA_VERSION {
                return Err(IndexError::NewerSchema { found: current, known: SCHEMA_VERSION });
            }
            if current == 0 {
                tx.execute_batch(SCHEMA_SQL)?;
                tx.pragma_update(None, "user_version", 1)?;
            }
            tx.commit()?;
        }

        let library =
            Library { path: path.to_path_buf(), connection: Mutex::new(conn), places: Mutex::new(None) };
        library.migrate(version == 0)?;
        Ok(library)
    }

    /// Bringt den Index Schritt für Schritt auf [`SCHEMA_VERSION`]. Vor der ersten Änderung an einem bestehenden
    /// Index entsteht daneben eine Kopie `index-vor-stand-<n>.db`.
    fn migrate(&self, fresh: bool) -> Result<(), IndexError> {
        loop {
            let version: i64 = self.lock().pragma_query_value(None, "user_version", |row| row.get(0))?;
            if version >= SCHEMA_VERSION {
                return Ok(());
            }
            let copy = self.path.with_file_name(format!("index-vor-stand-{}.db", version + 1));
            if !fresh && !copy.exists() {
                self.backup_to(&copy)?;
            }
            let step = usize::try_from(version - 1)
                .ok()
                .and_then(|index| MIGRATIONS.get(index))
                .ok_or_else(|| IndexError::Invalid(format!("Keine Migration von Stand {version}")))?;
            let mut conn = self.lock();
            // Baut ein Stand Tabellen um, löschte `DROP TABLE` mit eingeschalteten Fremdschlüsseln die abhängigen
            // Zeilen mit. Umschalten geht nur außerhalb einer Transaktion.
            conn.pragma_update(None, "foreign_keys", "OFF")?;
            let applied = apply_migration(&mut conn, step, version);
            conn.pragma_update(None, "foreign_keys", "ON")?;
            applied?;
        }
    }

    /// Gemerkter Wikipedia-Text zu einer Anfrage. Äußeres `None`: noch nie nachgesehen. Inneres `None`: Es gibt
    /// keinen passenden Artikel.
    pub fn wiki_cached(&self, query: &str) -> Result<Option<Option<WikiEntry>>, IndexError> {
        let conn = self.lock();
        let row: Option<(Option<String>, Option<String>, Option<String>)> = conn
            .query_row("SELECT title, extract, url FROM wiki_summary WHERE query = ?1", [query], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()?;
        Ok(row.map(|(title, extract, url)| match (title, extract, url) {
            (Some(title), Some(extract), Some(url)) => Some(WikiEntry { title, extract, url }),
            _ => None,
        }))
    }

    /// Merkt das Ergebnis einer Wikipedia-Anfrage, `None` für „kein Artikel“.
    pub fn wiki_store(&self, query: &str, entry: Option<&WikiEntry>, now_ms: i64) -> Result<(), IndexError> {
        self.lock().execute(
            "INSERT INTO wiki_summary (query, title, extract, url, fetched_ms) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (query) DO UPDATE SET title = ?2, extract = ?3, url = ?4, fetched_ms = ?5",
            params![
                query,
                entry.map(|e| e.title.as_str()),
                entry.map(|e| e.extract.as_str()),
                entry.map(|e| e.url.as_str()),
                now_ms
            ],
        )?;
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Weitere Verbindung mit denselben Einstellungen.
    pub(crate) fn connect(&self) -> Result<Connection, IndexError> {
        open_connection(&self.path, false)
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Connection> {
        self.connection.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Ersetzt die eingerichteten Ordner. Bekannte bleiben samt Inhalt erhalten, entfernte werden mit allen
    /// Einträgen aus dem Index gelöscht (nie von der Platte). Angaben des Nutzers zu wegfallenden Projekten merkt
    /// sich die App zuvor. Ordner dürfen nicht ineinander liegen.
    pub fn set_roots(&self, roots: &[RootConfig]) -> Result<(), IndexError> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;

        let diff = plan_root_changes(&tx, roots)?;

        if !diff.removed_ids.is_empty() {
            let now_ms = system_time_to_ms(Ok(SystemTime::now())).max(1);
            memory::remember(&tx, &diff.removed_ids, now_ms)?;

            let mut delete_root = tx.prepare("DELETE FROM root WHERE id = ?1")?;
            for id in &diff.removed_ids {
                delete_root.execute([*id])?;
            }
        }

        if !diff.path_updates.is_empty() {
            let mut update_root = tx.prepare("UPDATE root SET path = ?1 WHERE id = ?2")?;
            for (id, new_path) in diff.path_updates {
                update_root.execute(params![new_path, id])?;
            }
        }

        if !diff.added.is_empty() {
            let mut insert_root = tx.prepare("INSERT INTO root (path, role) VALUES (?1, ?2)")?;
            for (new_path, new_role) in diff.added {
                insert_root.execute(params![new_path, new_role.as_str()])?;
            }
        }

        tx.execute(
            "DELETE FROM project WHERE NOT EXISTS (SELECT 1 FROM location WHERE location.project_id = project.id)",
            [],
        )?;
        tx.execute(
            "UPDATE project SET main_image_pinned = 0 WHERE main_image_id IS NULL AND main_image_pinned != 0",
            [],
        )?;

        tx.commit()?;
        Ok(())
    }

    pub fn roots(&self) -> Result<Vec<RootStatus>, IndexError> {
        let conn = self.lock();
        let mut stmt = conn.prepare("SELECT id, path, role, online, volume_guid FROM root ORDER BY id")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, bool>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        })?;
        let mut result = Vec::new();
        for row in rows {
            let (id, path, role_str, online, volume_guid) = row?;
            result.push(RootStatus {
                id,
                path: PathBuf::from(path),
                role: parse_root_role(&role_str)?,
                online,
                volume_guid,
            });
        }
        Ok(result)
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>, IndexError> {
        let conn = self.lock();
        conn.query_row("SELECT value FROM setting WHERE key = ?1", [key], |row| row.get(0))
            .optional()
            .map_err(IndexError::from)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), IndexError> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO setting (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Legt das Hauptbild fest. `None` gibt die Wahl an die Automatik zurück und wendet sie sofort an.
    /// Das Bild muss zum Projekt gehören.
    pub fn set_main_image(&self, project_id: i64, image_id: Option<i64>) -> Result<(), IndexError> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;

        let project_name: String = tx
            .query_row("SELECT name FROM project WHERE id = ?1", [project_id], |row| row.get(0))
            .optional()?
            .ok_or_else(|| IndexError::NotFound(format!("Projekt {project_id}")))?;

        let (chosen_id, pinned) = match image_id {
            Some(img_id) => {
                let owner_project: Option<i64> = tx
                    .query_row(
                        "SELECT l.project_id
                         FROM image i
                         JOIN location l ON l.id = i.location_id
                         WHERE i.id = ?1",
                        [img_id],
                        |row| row.get(0),
                    )
                    .optional()?;
                match owner_project {
                    None => return Err(IndexError::NotFound(format!("Bild {img_id}"))),
                    Some(pid) if pid != project_id => {
                        return Err(IndexError::Invalid(format!(
                            "Bild {img_id} gehört nicht zu Projekt {project_id}"
                        )));
                    }
                    Some(_) => (Some(img_id), true),
                }
            }
            None => (pick_main_image_for_project(&tx, project_id, &project_name)?, false),
        };

        let center = compute_project_center(&tx, project_id, chosen_id)?;
        tx.execute(
            "UPDATE project
             SET main_image_id = ?1, main_image_pinned = ?2, center_ra = ?3, center_dec = ?4
             WHERE id = ?5",
            params![chosen_id, pinned, center.map(|c| c.0), center.map(|c| c.1), project_id],
        )?;

        tx.commit()?;
        Ok(())
    }

    /// Ordnet einen Archivordner einem anderen Projekt zu und merkt sich das als Entscheidung des Nutzers.
    pub fn link_location(&self, location_id: i64, project_id: i64) -> Result<(), IndexError> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;

        let (old_project_id, link_source_str): (i64, String) = tx
            .query_row("SELECT project_id, link_source FROM location WHERE id = ?1", [location_id], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?
            .ok_or_else(|| IndexError::NotFound(format!("Ort {location_id}")))?;

        if parse_link_source(&link_source_str)? == LinkSource::Library {
            return Err(IndexError::Invalid(
                "Projektordner einer Bibliothek können nicht umgehängt werden".into(),
            ));
        }

        let target_exists: bool = tx
            .query_row("SELECT 1 FROM project WHERE id = ?1", [project_id], |_| Ok(true))
            .optional()?
            .unwrap_or(false);
        if !target_exists {
            return Err(IndexError::NotFound(format!("Projekt {project_id}")));
        }

        tx.execute(
            "UPDATE location SET project_id = ?1, link_source = 'user' WHERE id = ?2",
            params![project_id, location_id],
        )?;

        if old_project_id != project_id {
            let remaining: i64 = tx.query_row(
                "SELECT COUNT(*) FROM location WHERE project_id = ?1",
                [old_project_id],
                |row| row.get(0),
            )?;
            if remaining == 0 {
                merge::absorb_project(&tx, project_id, old_project_id)?;
            } else {
                crate::planning::follow_moved_location(&tx, location_id, old_project_id, project_id)?;
                finalize_project(&tx, old_project_id)?;
            }
        }
        finalize_project(&tx, project_id)?;

        tx.commit()?;
        Ok(())
    }

    /// Verknüpft einen Archivordner (direkter Unterordner einer Archivwurzel) mit einem Projekt, z. B. nachdem die
    /// App Einzelaufnahmen dorthin verschoben hat. Gehört der Ort schon diesem Projekt, wird die Zuordnung zur
    /// Entscheidung des Nutzers; gibt es ihn noch nicht, wird er angelegt. Gehört er einem **anderen** Projekt, bleibt
    /// alles, wie es ist, und es kommt `Invalid`: Umhängen entscheidet nur der Nutzer selbst (`link_location`), und
    /// nie verschwindet dabei still ein anderes Projekt samt Notizen.
    pub fn link_archive_folder(
        &self,
        project_id: i64,
        root_id: i64,
        folder: &str,
    ) -> Result<i64, IndexError> {
        let folder = folder.trim();
        if folder.is_empty() || folder.contains(['\\', '/']) {
            return Err(IndexError::Invalid(format!("Ungültiger Archivordner: '{folder}'")));
        }
        let mut conn = self.lock();
        let tx = conn.transaction()?;

        let project_exists: bool = tx
            .query_row("SELECT 1 FROM project WHERE id = ?1", [project_id], |_| Ok(true))
            .optional()?
            .unwrap_or(false);
        if !project_exists {
            return Err(IndexError::NotFound(format!("Projekt {project_id}")));
        }
        let role: String = tx
            .query_row("SELECT role FROM root WHERE id = ?1", [root_id], |row| row.get(0))
            .optional()?
            .ok_or_else(|| IndexError::NotFound(format!("Ordner {root_id}")))?;
        if parse_root_role(&role)? != RootRole::Archive {
            return Err(IndexError::Invalid("Nur Archivordner lassen sich so verknüpfen".into()));
        }

        let existing: Option<(i64, i64)> = tx
            .query_row(
                "SELECT id, project_id FROM location WHERE root_id = ?1 AND folder = ?2 COLLATE NOCASE",
                params![root_id, folder],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let location_id = match existing {
            Some((_, old_project_id)) if old_project_id != project_id => {
                let other: String = tx
                    .query_row(
                        "SELECT COALESCE(title, name) FROM project WHERE id = ?1",
                        [old_project_id],
                        |row| row.get(0),
                    )
                    .optional()?
                    .unwrap_or_default();
                return Err(IndexError::Invalid(format!(
                    "Der Archivordner „{folder}“ gehört zum Projekt „{other}“. Die Zuordnung bleibt, ändern lässt \
                     sie sich auf der Projektseite."
                )));
            }
            Some((location_id, _)) => {
                tx.execute(
                    "UPDATE location SET link_source = 'user', present = 1 WHERE id = ?1",
                    params![location_id],
                )?;
                location_id
            }
            None => {
                tx.execute(
                    "INSERT INTO location (project_id, root_id, folder, link_source, present)
                     VALUES (?1, ?2, ?3, 'user', 1)",
                    params![project_id, root_id, folder],
                )?;
                tx.last_insert_rowid()
            }
        };
        finalize_project(&tx, project_id)?;
        tx.commit()?;
        Ok(location_id)
    }

    /// Meldet einen Projektordner an, den die App gerade selbst in der Bibliothek angelegt hat (Zurückholen oder Import
    /// in ein Projekt, das nur im Archiv liegt). Ohne das hielte ihn das nächste Einlesen für ein neues Projekt.
    ///
    /// Kennt der Index den Ordner schon, oder hat das Projekt schon einen Ort in der Bibliothek, ändert sich nichts.
    /// Sonst bekommt das Projekt den Ort (`link_source = 'library'`) und heißt wie er. `NotFound` bei unbekanntem
    /// Projekt oder Ordner, `Invalid` bei einem leeren oder zusammengesetzten Namen und wenn `root_id` keine
    /// Bibliothek ist.
    pub fn link_library_folder(&self, project_id: i64, root_id: i64, folder: &str) -> Result<(), IndexError> {
        let folder = folder.trim();
        if folder.is_empty() || folder.contains(['\\', '/']) {
            return Err(IndexError::Invalid(format!("Ungültiger Projektordner: '{folder}'")));
        }
        let mut conn = self.lock();
        let tx = conn.transaction()?;

        let project_exists: bool = tx
            .query_row("SELECT 1 FROM project WHERE id = ?1", [project_id], |_| Ok(true))
            .optional()?
            .unwrap_or(false);
        if !project_exists {
            return Err(IndexError::NotFound(format!("Projekt {project_id}")));
        }
        let role: String = tx
            .query_row("SELECT role FROM root WHERE id = ?1", [root_id], |row| row.get(0))
            .optional()?
            .ok_or_else(|| IndexError::NotFound(format!("Ordner {root_id}")))?;
        if parse_root_role(&role)? != RootRole::Library {
            return Err(IndexError::Invalid("Nur Bibliotheksordner lassen sich so verknüpfen".into()));
        }

        let folder_known: bool = tx
            .query_row(
                "SELECT 1 FROM location WHERE root_id = ?1 AND folder = ?2 COLLATE NOCASE",
                params![root_id, folder],
                |_| Ok(true),
            )
            .optional()?
            .unwrap_or(false);
        let has_library: bool = tx
            .query_row(
                "SELECT 1 FROM location WHERE project_id = ?1 AND link_source = 'library' LIMIT 1",
                [project_id],
                |_| Ok(true),
            )
            .optional()?
            .unwrap_or(false);
        if folder_known || has_library {
            return Ok(());
        }

        tx.execute(
            "INSERT INTO location (project_id, root_id, folder, link_source, present)
             VALUES (?1, ?2, ?3, 'library', 1)",
            params![project_id, root_id, folder],
        )?;
        tx.execute("UPDATE project SET name = ?1 WHERE id = ?2", params![folder, project_id])?;
        finalize_project(&tx, project_id)?;
        tx.commit()?;
        Ok(())
    }

    /// Eigener Anzeigename. Leer oder `None` stellt den automatischen Namen wieder her.
    pub fn set_title(&self, project_id: i64, title: Option<&str>) -> Result<(), IndexError> {
        let title = title.map(str::trim).filter(|title| !title.is_empty());
        let changed =
            self.lock().execute("UPDATE project SET title = ?2 WHERE id = ?1", params![project_id, title])?;
        if changed == 0 { Err(IndexError::NotFound(format!("Projekt {project_id}"))) } else { Ok(()) }
    }

    /// Legt den Status mehrerer Projekte auf einmal fest (alle oder keines). Setzt `status_ms = now_ms` und vergisst
    /// `reopened_ms`. Unbekanntes Projekt: `NotFound`, dann ändert sich nichts.
    pub fn set_status(&self, changes: &[(i64, ProjectStatus)], now_ms: i64) -> Result<(), IndexError> {
        if changes.is_empty() {
            return Ok(());
        }
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "UPDATE project SET status = ?1, status_ms = ?2, reopened_ms = NULL WHERE id = ?3",
            )?;
            for &(project_id, status) in changes {
                let updated = stmt.execute(params![status.as_str(), now_ms, project_id])?;
                if updated == 0 {
                    return Err(IndexError::NotFound(format!("Projekt {project_id}")));
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Pfad einer Einzelaufnahme. `NotFound`, wenn die ID unbekannt ist. Prüft nicht, ob die Datei da ist.
    pub fn light_path(&self, light_id: i64) -> Result<PathBuf, IndexError> {
        let conn = self.lock();
        let row: Option<(String, String, String, String)> = conn
            .query_row(
                "SELECT r.path, l.folder, ls.rel_path, li.file_name
                 FROM light li
                 JOIN light_set ls ON ls.id = li.light_set_id
                 JOIN location l ON l.id = ls.location_id
                 JOIN root r ON r.id = l.root_id
                 WHERE li.id = ?1",
                [light_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((root_path, folder, rel_path, file_name)) = row else {
            return Err(IndexError::NotFound(format!("Einzelaufnahme {light_id}")));
        };
        Ok(join_rel_path(Path::new(&root_path), &folder, &rel_path).join(file_name))
    }

    /// Alle Einzelaufnahmen, die die App kennt oder je gekannt hat, nach Dateiname (klein geschrieben) und Größe. Für
    /// den Import: Was hier steht, ist nicht neu. Liegt eine Aufnahme an mehreren Orten, gilt der erste aus
    /// [`crate::model::LightPlace`] in der Reihenfolge der Aufzählung.
    pub fn known_lights(&self) -> Result<HashMap<(String, u64), KnownLight>, IndexError> {
        let conn = self.lock();
        let mut out: HashMap<(String, u64), KnownLight> = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT li.file_name, li.size_bytes, l.project_id, r.role, l.present, ls.state, ls.rejected
                 FROM light li
                 JOIN light_set ls ON ls.id = li.light_set_id
                 JOIN location l ON l.id = ls.location_id
                 JOIN root r ON r.id = l.root_id",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let file_name: String = row.get(0)?;
                let size_bytes: i64 = row.get(1)?;
                let project_id: i64 = row.get(2)?;
                let role_str: String = row.get(3)?;
                let present: bool = row.get(4)?;
                let state: String = row.get(5)?;
                let rejected: bool = row.get(6)?;

                let candidate = if !present || state != "present" {
                    KnownLight { place: LightPlace::Gone, project_id: None }
                } else if rejected {
                    KnownLight { place: LightPlace::Rejected, project_id: Some(project_id) }
                } else {
                    let place = match parse_root_role(&role_str)? {
                        RootRole::Library => LightPlace::Library,
                        RootRole::Archive => LightPlace::Archive,
                    };
                    KnownLight { place, project_id: Some(project_id) }
                };

                out.entry((file_name.to_lowercase(), i64_to_u64(size_bytes)))
                    .and_modify(|existing| {
                        if candidate.place < existing.place
                            || (candidate.place == existing.place
                                && candidate.project_id < existing.project_id)
                        {
                            *existing = candidate;
                        }
                    })
                    .or_insert(candidate);
            }
        }
        {
            let mut stmt = conn.prepare("SELECT file_name, size_bytes FROM light_seen")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let file_name: String = row.get(0)?;
                let size_bytes: i64 = row.get(1)?;
                out.entry((file_name.to_lowercase(), i64_to_u64(size_bytes)))
                    .or_insert(KnownLight { place: LightPlace::Gone, project_id: None });
            }
        }
        Ok(out)
    }

    pub fn set_notes(&self, project_id: i64, notes: &str) -> Result<(), IndexError> {
        let conn = self.lock();
        let updated =
            conn.execute("UPDATE project SET notes = ?1 WHERE id = ?2", params![notes, project_id])?;
        if updated == 0 {
            return Err(IndexError::NotFound(format!("Projekt {project_id}")));
        }
        Ok(())
    }

    /// Absoluter Pfad eines Bildes. `NotFound`, wenn die ID unbekannt ist. Prüft nicht, ob die Datei da ist.
    pub fn image_path(&self, image_id: i64) -> Result<PathBuf, IndexError> {
        let conn = self.lock();
        let row: Option<(String, String, String)> = conn
            .query_row(
                "SELECT r.path, l.folder, i.rel_path
                 FROM image i
                 JOIN location l ON l.id = i.location_id
                 JOIN root r ON r.id = l.root_id
                 WHERE i.id = ?1",
                [image_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((root_path, folder, rel_path)) = row else {
            return Err(IndexError::NotFound(format!("Bild {image_id}")));
        };
        Ok(join_rel_path(Path::new(&root_path), &folder, &rel_path))
    }

    /// Ergebnis der Vorschau-Erzeugung merken (`stats` als JSON). `version` ist die Fassung der Datei, aus der es stammt:
    /// Kennt der Index inzwischen eine andere, kommt `Stale` und nichts ändert sich.
    pub fn set_image_stats(
        &self,
        image_id: i64,
        version: FileVersion,
        is_linear: bool,
        stats_json: &str,
    ) -> Result<(), IndexError> {
        let conn = self.lock();
        let updated = conn.execute(
            "UPDATE image SET is_linear = ?1, stats = ?2 WHERE id = ?3 AND size_bytes = ?4 AND modified_ms = ?5",
            params![is_linear, stats_json, image_id, u64_to_i64(version.size_bytes), version.modified_ms],
        )?;
        if updated > 0 {
            return Ok(());
        }
        let rel_path: Option<String> = conn
            .query_row("SELECT rel_path FROM image WHERE id = ?1", [image_id], |r| r.get(0))
            .optional()?;
        Err(match rel_path {
            Some(rel_path) => IndexError::Stale(PathBuf::from(rel_path)),
            None => IndexError::NotFound(format!("Bild {image_id}")),
        })
    }

    /// Himmelskoordinaten eines Bildes, `None` ohne Lösung.
    pub fn image_wcs(&self, image_id: i64) -> Result<Option<astro_sky::Wcs>, IndexError> {
        let conn = self.lock();
        let json: Option<Option<String>> =
            conn.query_row("SELECT wcs FROM image WHERE id = ?1", [image_id], |r| r.get(0)).optional()?;
        match json.ok_or_else(|| IndexError::NotFound(format!("Bild {image_id}")))? {
            Some(text) => Ok(Some(serde_json::from_str(&text)?)),
            None => Ok(None),
        }
    }

    /// Lösung aus dem Plate Solving speichern (`wcs_source = 'solved'`). Der Scan überschreibt sie nicht, solange sich
    /// die Datei nicht ändert. Danach wird der Projektmittelpunkt neu bestimmt. `version` ist die gelöste Fassung der
    /// Datei: Kennt der Index inzwischen eine andere, kommt `Stale` und nichts ändert sich.
    pub fn set_solved_wcs(
        &self,
        image_id: i64,
        version: FileVersion,
        wcs: &astro_sky::Wcs,
    ) -> Result<(), IndexError> {
        let json = serde_json::to_string(wcs)?;
        let (center_ra, center_dec) = wcs.center();
        let (field_width, field_height) = wcs.field_deg();
        let mut conn = self.lock();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let row: Option<(i64, i64, i64, String)> = tx
            .query_row(
                "SELECT l.project_id, i.size_bytes, i.modified_ms, i.rel_path
                 FROM image i JOIN location l ON l.id = i.location_id WHERE i.id = ?1",
                [image_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((project_id, size_bytes, modified_ms, rel_path)) = row else {
            return Err(IndexError::NotFound(format!("Bild {image_id}")));
        };
        if (FileVersion { size_bytes: i64_to_u64(size_bytes), modified_ms }) != version {
            return Err(IndexError::Stale(PathBuf::from(rel_path)));
        }
        tx.execute(
            "UPDATE image SET wcs = ?1, wcs_source = 'solved', center_ra = ?2, center_dec = ?3, scale_arcsec = ?4,
                 north_angle = ?5, field_width = ?6, field_height = ?7, solve_pending = 0
             WHERE id = ?8",
            params![
                json,
                center_ra,
                center_dec,
                wcs.scale_arcsec(),
                wcs.north_angle_deg(),
                field_width,
                field_height,
                image_id
            ],
        )?;
        update_project_summary(&tx, project_id, false)?;
        tx.commit()?;
        Ok(())
    }

    /// Überschriebene Bilder, deren früher bestimmte Koordinaten nicht mehr gelten und die gerade erreichbar sind.
    pub fn images_to_solve(&self) -> Result<Vec<SolveTarget>, IndexError> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT i.id, l.project_id, i.rel_path
             FROM image i
             JOIN location l ON l.id = i.location_id
             JOIN root r ON r.id = l.root_id
             WHERE i.solve_pending = ?1 AND i.wcs IS NULL AND i.error IS NULL AND l.present = 1 AND r.online = 1
             ORDER BY i.id",
        )?;
        let rows = stmt.query_map([SOLVE_PENDING], |r| {
            Ok(SolveTarget { image_id: r.get(0)?, project_id: r.get(1)?, rel_path: r.get(2)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Die Fassung `version` eines überschriebenen Bildes ließ sich nicht lösen. Die App versucht es erst wieder, wenn
    /// sich die Datei ändert. `false`, wenn der Index schon eine neuere kennt: Die bleibt vorgemerkt.
    pub fn give_up_solving(&self, image_id: i64, version: FileVersion) -> Result<bool, IndexError> {
        let updated = self.lock().execute(
            "UPDATE image SET solve_pending = ?1
             WHERE id = ?2 AND solve_pending = ?3 AND size_bytes = ?4 AND modified_ms = ?5",
            params![
                SOLVE_GIVEN_UP,
                image_id,
                SOLVE_PENDING,
                u64_to_i64(version.size_bytes),
                version.modified_ms
            ],
        )?;
        Ok(updated > 0)
    }

    /// Gemerkte Helligkeitswerte als JSON, `None`, solange noch keine Vorschau berechnet wurde.
    pub fn image_stats(&self, image_id: i64) -> Result<Option<String>, IndexError> {
        let conn = self.lock();
        let stats: Option<Option<String>> =
            conn.query_row("SELECT stats FROM image WHERE id = ?1", [image_id], |r| r.get(0)).optional()?;
        stats.ok_or_else(|| IndexError::NotFound(format!("Bild {image_id}")))
    }

    /// Konsistente Sicherungskopie (SQLite `VACUUM INTO`) neben eine noch nicht vorhandene Datei. Sie entsteht unter
    /// anderem Namen (`….teil`): Bricht das Schreiben ab, gilt nie eine halbe Datei als Sicherung.
    pub fn backup_to(&self, target: &Path) -> Result<(), IndexError> {
        if target.as_os_str().is_empty() {
            return Err(IndexError::Invalid("Zielpfad für Sicherung ist leer".into()));
        }
        if target.exists() {
            return Err(IndexError::Invalid(format!(
                "Sicherungsziel existiert bereits: {}",
                target.display()
            )));
        }
        if let Some(parent) = target.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|source| IndexError::Io { path: parent.to_path_buf(), source })?;
        }
        let partial = target
            .to_str()
            .map(|target| format!("{target}.teil"))
            .ok_or_else(|| IndexError::Invalid("Zielpfad ist kein gültiges UTF-8".into()))?;
        let failed = |source| IndexError::Io { path: PathBuf::from(&partial), source };
        // Rest eines früheren Abbruchs. `VACUUM INTO` schreibt nur in eine neue Datei.
        if Path::new(&partial).exists() {
            std::fs::remove_file(&partial).map_err(failed)?;
        }
        let written = self
            .lock()
            .execute("VACUUM INTO ?1", [&partial])
            .map_err(IndexError::from)
            // SQLite wartet dabei nicht, bis alles auf der Platte steht.
            .and_then(|_| {
                let file = std::fs::File::options().write(true).open(&partial).map_err(failed)?;
                file.sync_all().map_err(failed)
            })
            .and_then(|()| rename_patiently(Path::new(&partial), target).map_err(failed));
        if written.is_err() {
            let _ = std::fs::remove_file(&partial);
        }
        written
    }
}

/// Benennt eine gerade geschriebene Datei um. Ein Virenscanner hält sie manchmal noch einen Moment offen.
fn rename_patiently(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match std::fs::rename(from, to) {
            Err(error) if tries < 20 && matches!(error.raw_os_error(), Some(5 | 32)) => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            result => return result,
        }
    }
}

/// Wendet einen Stand in einer Transaktion an. Entstehen dabei verwaiste Verweise, bleibt alles beim Alten.
fn apply_migration(conn: &mut Connection, step: &str, version: i64) -> Result<(), IndexError> {
    let orphans = |conn: &Connection| -> rusqlite::Result<i64> {
        conn.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| row.get(0))
    };
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current: i64 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if current == version {
        let before = orphans(&tx)?;
        tx.execute_batch(step)?;
        if orphans(&tx)? > before {
            return Err(IndexError::Invalid(format!(
                "Die Umstellung auf Stand {} hätte Daten verwaisen lassen und wurde nicht übernommen",
                version + 1
            )));
        }
        tx.pragma_update(None, "user_version", version + 1)?;
    }
    tx.commit()?;
    Ok(())
}

fn open_connection(path: &Path, force_wal: bool) -> Result<Connection, IndexError> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_millis(5000))?;
    if force_wal {
        conn.pragma_update(None, "journal_mode", "WAL")?;
    } else {
        let mode: String = conn.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            conn.pragma_update(None, "journal_mode", "WAL")?;
        }
    }
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    Ok(conn)
}

pub(crate) struct RootDiff {
    pub(crate) removed_ids: Vec<i64>,
    pub(crate) path_updates: Vec<(i64, String)>,
    pub(crate) added: Vec<(String, RootRole)>,
}

/// Vergleicht gewünschte mit bestehenden Wurzeln und prüft die Pfade. Wird von [`Library::set_roots`] und
/// [`Library::removal_impact`] gemeinsam genutzt, damit Vorschau und Ausführung nie auseinanderlaufen.
pub(crate) fn plan_root_changes(conn: &Connection, roots: &[RootConfig]) -> Result<RootDiff, IndexError> {
    let mut normalized: Vec<(String, Vec<String>, RootRole)> = Vec::with_capacity(roots.len());
    for root in roots {
        let (path_str, key_parts) = normalize_root_path(&root.path)?;
        for (existing_path, existing_parts, _) in &normalized {
            if paths_overlap(&key_parts, existing_parts) {
                return Err(IndexError::Invalid(format!(
                    "Ordner dürfen nicht gleich sein oder ineinander liegen: '{path_str}' und '{existing_path}'"
                )));
            }
        }
        normalized.push((path_str, key_parts, root.role));
    }

    let existing_rows: Vec<(i64, String, RootRole)> = {
        let mut stmt = conn.prepare("SELECT id, path, role FROM root ORDER BY id")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
        })?;
        let mut list = Vec::new();
        for row in rows {
            let (id, path, role_str) = row?;
            list.push((id, path, parse_root_role(&role_str)?));
        }
        list
    };

    let mut removed_ids: Vec<i64> = Vec::new();
    let mut matched_new_indices: HashSet<usize> = HashSet::new();
    let mut path_updates: Vec<(i64, String)> = Vec::new();

    for (existing_id, existing_path, existing_role) in &existing_rows {
        let existing_key = normalize_root_path(Path::new(existing_path))
            .map(|(_, parts)| parts)
            .unwrap_or_else(|_| vec![existing_path.to_lowercase()]);
        let mut kept = false;
        for (idx, (new_path, new_key, new_role)) in normalized.iter().enumerate() {
            if !matched_new_indices.contains(&idx) && *existing_role == *new_role && existing_key == *new_key
            {
                kept = true;
                matched_new_indices.insert(idx);
                if existing_path != new_path {
                    path_updates.push((*existing_id, new_path.clone()));
                }
                break;
            }
        }
        if !kept {
            removed_ids.push(*existing_id);
        }
    }

    let mut added: Vec<(String, RootRole)> = Vec::new();
    for (idx, (new_path, _, new_role)) in normalized.into_iter().enumerate() {
        if !matched_new_indices.contains(&idx) {
            added.push((new_path, new_role));
        }
    }

    Ok(RootDiff { removed_ids, path_updates, added })
}

fn normalize_root_path(path: &Path) -> Result<(String, Vec<String>), IndexError> {
    let raw =
        path.to_str().ok_or_else(|| IndexError::Invalid("Ordnerpfad ist kein gültiges UTF-8".into()))?;
    if raw.trim().is_empty() {
        return Err(IndexError::Invalid("Ordnerpfad darf nicht leer sein".into()));
    }

    // Verbatim-Präfix `\\?\C:\...` bei Laufwerksbuchstaben auf die übliche Form bringen.
    let cleaned = if let Some(rest) = raw.strip_prefix(r"\\?\")
        && rest.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && rest.as_bytes().get(1) == Some(&b':')
        && (rest.len() == 2 || matches!(rest.as_bytes().get(2), Some(b'\\' | b'/')))
    {
        rest
    } else {
        raw
    };

    let clean_path = Path::new(cleaned);
    if !clean_path.is_absolute() {
        return Err(IndexError::Invalid(format!("Ordnerpfad muss absolut sein: '{raw}'")));
    }

    let mut prefix: Option<String> = None;
    let mut has_root = false;
    let mut normals: Vec<String> = Vec::new();

    for component in clean_path.components() {
        match component {
            Component::Prefix(p) => {
                prefix = Some(p.as_os_str().to_string_lossy().replace('/', "\\"));
            }
            Component::RootDir => has_root = true,
            Component::CurDir => {}
            Component::ParentDir => {
                if normals.pop().is_none() {
                    return Err(IndexError::Invalid(format!("Ungültiger Ordnerpfad: '{raw}'")));
                }
            }
            Component::Normal(part) => {
                normals.push(part.to_string_lossy().into_owned());
            }
        }
    }

    let mut out = String::new();
    let mut key_parts = Vec::with_capacity(normals.len() + 2);
    if let Some(p) = prefix {
        out.push_str(&p);
        key_parts.push(p.to_lowercase());
        if has_root {
            out.push('\\');
            key_parts.push("/".into());
        }
        for (i, part) in normals.iter().enumerate() {
            if i > 0 {
                out.push('\\');
            }
            out.push_str(part);
            key_parts.push(part.to_lowercase());
        }
    } else {
        if has_root {
            out.push('/');
            key_parts.push("/".into());
        }
        for (i, part) in normals.iter().enumerate() {
            if i > 0 {
                out.push('/');
            }
            out.push_str(part);
            key_parts.push(part.to_lowercase());
        }
    }

    Ok((out, key_parts))
}

fn paths_overlap(a: &[String], b: &[String]) -> bool {
    let shorter = a.len().min(b.len());
    a[..shorter] == b[..shorter]
}

/// Wählt das Hauptbild eines Projekts nach denselben Regeln wie der Scan.
/// Bilder aus Bibliotheksordnern haben immer Vorrang; Archivbilder dienen nur als Ersatz.
pub(crate) fn pick_main_image_for_project(
    conn: &Connection,
    project_id: i64,
    project_name: &str,
) -> Result<Option<i64>, IndexError> {
    let mut stmt = conn.prepare(
        "SELECT i.id, i.rel_path, i.role, i.modified_ms, i.wcs IS NOT NULL, i.filter, r.role
         FROM image i
         JOIN location l ON l.id = i.location_id
         JOIN root r ON r.id = l.root_id
         WHERE l.project_id = ?1
           AND i.error IS NULL
           AND i.width IS NOT NULL
           AND i.height IS NOT NULL",
    )?;
    let rows = stmt.query_map([project_id], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, bool>(4)?,
            row.get::<_, Option<String>>(5)?,
            row.get::<_, String>(6)?,
        ))
    })?;
    let mut library_candidates = Vec::new();
    let mut archive_candidates = Vec::new();
    for item in rows {
        let (id, rel_path, role_str, modified_ms, has_wcs, filter, root_role_str) = item?;
        let candidate =
            MainCandidate { id, rel_path, role: parse_image_role(&role_str)?, modified_ms, has_wcs, filter };
        match parse_root_role(&root_role_str)? {
            RootRole::Library => library_candidates.push(candidate),
            RootRole::Archive => archive_candidates.push(candidate),
        }
    }
    Ok(rules::pick_main_image(project_name, &library_candidates)
        .or_else(|| rules::pick_main_image(project_name, &archive_candidates)))
}

/// Berechnet die abgeleiteten Felder eines Projekts vorläufig für die Archiv-Zuordnung.
pub(crate) fn refresh_project_match_summary(conn: &Connection, project_id: i64) -> Result<(), IndexError> {
    update_project_summary(conn, project_id, false)
}

/// Schließt ein Projekt ab: bereinigt doppelt vorhandene `missing`-Lights und aktualisiert alle abgeleiteten Felder.
pub(crate) fn finalize_project(conn: &Connection, project_id: i64) -> Result<(), IndexError> {
    update_project_summary(conn, project_id, true)
}

struct ProjectSnapshot {
    name: String,
    kind: String,
    object_code: Option<String>,
    center_ra: Option<f64>,
    center_dec: Option<f64>,
    main_image_id: Option<i64>,
    main_image_pinned: bool,
}

fn update_project_summary(
    conn: &Connection,
    project_id: i64,
    cleanup_missing: bool,
) -> Result<(), IndexError> {
    if cleanup_missing {
        cleanup_redundant_missing_light_sets(conn, project_id)?;
    }

    let snap: Option<ProjectSnapshot> = conn
        .query_row(
            "SELECT name, kind, object_code, center_ra, center_dec, main_image_id, main_image_pinned
             FROM project
             WHERE id = ?1",
            [project_id],
            |r| {
                Ok(ProjectSnapshot {
                    name: r.get(0)?,
                    kind: r.get(1)?,
                    object_code: r.get(2)?,
                    center_ra: r.get(3)?,
                    center_dec: r.get(4)?,
                    main_image_id: r.get(5)?,
                    main_image_pinned: r.get(6)?,
                })
            },
        )
        .optional()?;
    let Some(snap) = snap else {
        return Ok(());
    };

    let (main_image_id, main_image_pinned) = if snap.main_image_pinned
        && let Some(img_id) = snap.main_image_id
        && image_belongs_and_valid(conn, project_id, img_id)?
    {
        (Some(img_id), true)
    } else {
        (pick_main_image_for_project(conn, project_id, &snap.name)?, false)
    };

    let object_code = compute_project_object_code(conn, project_id)?;
    let center = compute_project_center(conn, project_id, main_image_id)?;

    let has_images: bool = conn.query_row(
        "SELECT EXISTS (
             SELECT 1 FROM image i
             JOIN location l ON l.id = i.location_id
             WHERE l.project_id = ?1
         )",
        [project_id],
        |r| r.get(0),
    )?;
    let has_lights: bool = conn.query_row(
        "SELECT EXISTS (
             SELECT 1 FROM light li
             JOIN light_set ls ON ls.id = li.light_set_id
             JOIN location l ON l.id = ls.location_id
             WHERE l.project_id = ?1
         )",
        [project_id],
        |r| r.get(0),
    )?;
    let kind = rules::project_kind(&snap.name, has_images, has_lights);
    let center_ra = center.map(|c| c.0);
    let center_dec = center.map(|c| c.1);

    let unchanged = snap.kind == kind.as_str()
        && snap.object_code == object_code
        && opt_f64_eq(snap.center_ra, center_ra)
        && opt_f64_eq(snap.center_dec, center_dec)
        && snap.main_image_id == main_image_id
        && snap.main_image_pinned == main_image_pinned;
    if unchanged {
        return Ok(());
    }

    conn.execute(
        "UPDATE project
         SET kind = ?1,
             object_code = ?2,
             center_ra = ?3,
             center_dec = ?4,
             main_image_id = ?5,
             main_image_pinned = ?6
         WHERE id = ?7",
        params![
            kind.as_str(),
            object_code,
            center_ra,
            center_dec,
            main_image_id,
            main_image_pinned,
            project_id
        ],
    )?;

    Ok(())
}

fn opt_f64_eq(a: Option<f64>, b: Option<f64>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => (x - y).abs() < 1e-12,
        _ => false,
    }
}

fn image_belongs_and_valid(conn: &Connection, project_id: i64, image_id: i64) -> Result<bool, IndexError> {
    let valid = conn
        .query_row(
            "SELECT 1
             FROM image i
             JOIN location l ON l.id = i.location_id
             WHERE i.id = ?1
               AND l.project_id = ?2
               AND i.error IS NULL
               AND i.width IS NOT NULL
               AND i.height IS NOT NULL",
            params![image_id, project_id],
            |_| Ok(true),
        )
        .optional()?
        .unwrap_or(false);
    Ok(valid)
}

fn cleanup_redundant_missing_light_sets(conn: &Connection, project_id: i64) -> Result<(), IndexError> {
    let missing_ids: Vec<i64> = {
        let mut stmt = conn.prepare(
            "SELECT ls.id
             FROM light_set ls
             JOIN location l ON l.id = ls.location_id
             WHERE l.project_id = ?1 AND ls.state = 'missing'",
        )?;
        stmt.query_map([project_id], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?
    };
    if missing_ids.is_empty() {
        return Ok(());
    }

    let mut present_files: HashSet<(String, i64)> = HashSet::new();
    {
        let mut stmt = conn.prepare(
            "SELECT li.file_name, li.size_bytes
             FROM light li
             JOIN light_set ls ON ls.id = li.light_set_id
             JOIN location l ON l.id = ls.location_id
             JOIN root r ON r.id = l.root_id
             WHERE l.project_id = ?1
               AND r.online = 1
               AND l.present = 1
               AND ls.state = 'present'",
        )?;
        let rows =
            stmt.query_map([project_id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)))?;
        for row in rows {
            let (name, size) = row?;
            present_files.insert((name.to_lowercase(), size));
        }
    }

    let mut files_stmt = conn.prepare("SELECT file_name, size_bytes FROM light WHERE light_set_id = ?1")?;
    let mut delete_stmt = conn.prepare("DELETE FROM light_set WHERE id = ?1")?;
    for ls_id in missing_ids {
        let files: Vec<(String, i64)> = files_stmt
            .query_map([ls_id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        if files.is_empty() {
            delete_stmt.execute([ls_id])?;
            continue;
        }
        let matched =
            files.iter().filter(|(name, size)| present_files.contains(&(name.to_lowercase(), *size))).count();
        if (matched as u128) * 100 >= (files.len() as u128) * 95 {
            delete_stmt.execute([ls_id])?;
        }
    }
    Ok(())
}

fn compute_project_object_code(conn: &Connection, project_id: i64) -> Result<Option<String>, IndexError> {
    let mut light_stmt = conn.prepare(
        "SELECT li.file_name, li.size_bytes, li.object_name
         FROM light li
         JOIN light_set ls ON ls.id = li.light_set_id
         JOIN location l ON l.id = ls.location_id
         WHERE l.project_id = ?1
           AND li.error IS NULL
           AND li.object_name IS NOT NULL",
    )?;
    let mut seen: HashSet<(String, i64)> = HashSet::new();
    let mut light_objects: Vec<String> = Vec::new();
    let rows = light_stmt.query_map([project_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, String>(2)?))
    })?;
    for row in rows {
        let (file_name, size_bytes, object_name) = row?;
        if seen.insert((file_name.to_lowercase(), size_bytes)) {
            light_objects.push(object_name);
        }
    }
    if let Some(code) = most_common_object(light_objects.iter().map(String::as_str)) {
        return Ok(Some(code));
    }

    let mut image_stmt = conn.prepare(
        "SELECT i.object_name
         FROM image i
         JOIN location l ON l.id = i.location_id
         WHERE l.project_id = ?1
           AND i.error IS NULL
           AND i.object_name IS NOT NULL",
    )?;
    let image_objects: Vec<String> = image_stmt
        .query_map([project_id], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(most_common_object(image_objects.iter().map(String::as_str)))
}

fn compute_project_center(
    conn: &Connection,
    project_id: i64,
    main_image_id: Option<i64>,
) -> Result<Option<(f64, f64)>, IndexError> {
    if let Some(img_id) = main_image_id {
        let main_center: Option<(Option<f64>, Option<f64>)> = conn
            .query_row("SELECT center_ra, center_dec FROM image WHERE id = ?1", [img_id], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        if let Some((Some(ra), Some(dec))) = main_center
            && ra.is_finite()
            && dec.is_finite()
            && dec.abs() <= 90.0
        {
            return Ok(Some((ra.rem_euclid(360.0), dec)));
        }
    }

    let mut stmt = conn.prepare(
        "SELECT li.file_name, li.size_bytes, li.ra, li.dec
         FROM light li
         JOIN light_set ls ON ls.id = li.light_set_id
         JOIN location l ON l.id = ls.location_id
         WHERE l.project_id = ?1
           AND li.error IS NULL
           AND li.ra IS NOT NULL
           AND li.dec IS NOT NULL",
    )?;
    let mut seen: HashSet<(String, i64)> = HashSet::new();
    let mut coords = Vec::new();
    let rows = stmt.query_map([project_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, f64>(2)?, row.get::<_, f64>(3)?))
    })?;
    for row in rows {
        let (file_name, size_bytes, ra, dec) = row?;
        if seen.insert((file_name.to_lowercase(), size_bytes)) {
            coords.push((ra, dec));
        }
    }
    Ok(mean_sky_position(&coords))
}

/// Häufigster OBJECT-Eintrag, nach normalisiertem Code gruppiert.
pub(crate) fn most_common_object<'a>(items: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let mut groups: HashMap<String, (usize, HashMap<String, usize>)> = HashMap::new();
    for raw in items {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let norm = rules::normalize_code(trimmed);
        let key = if norm.is_empty() { trimmed.to_lowercase() } else { norm };
        let entry = groups.entry(key).or_insert_with(|| (0, HashMap::new()));
        entry.0 += 1;
        *entry.1.entry(trimmed.to_owned()).or_insert(0) += 1;
    }
    let (_, (_, variants)) =
        groups.into_iter().max_by(|(ka, (ca, _)), (kb, (cb, _))| ca.cmp(cb).then_with(|| kb.cmp(ka)))?;
    variants
        .into_iter()
        .max_by(|(va, ca), (vb, cb)| ca.cmp(cb).then_with(|| vb.cmp(va)))
        .map(|(text, _)| text)
}

/// Mittelwert von Himmelspositionen (RA, Dec in Grad) über Einheitsvektoren.
pub(crate) fn mean_sky_position(coords: &[(f64, f64)]) -> Option<(f64, f64)> {
    let deg = std::f64::consts::PI / 180.0;
    let (mut sx, mut sy, mut sz) = (0.0f64, 0.0f64, 0.0f64);
    let mut count = 0usize;
    for &(ra, dec) in coords {
        if !ra.is_finite() || !dec.is_finite() || dec.abs() > 90.0 {
            continue;
        }
        let (sin_d, cos_d) = (dec * deg).sin_cos();
        let (sin_r, cos_r) = (ra * deg).sin_cos();
        sx += cos_d * cos_r;
        sy += cos_d * sin_r;
        sz += sin_d;
        count += 1;
    }
    if count == 0 {
        return None;
    }
    let r = (sx * sx + sy * sy + sz * sz).sqrt();
    if r < 1e-12 {
        return None;
    }
    let ra = sy.atan2(sx).to_degrees().rem_euclid(360.0);
    let dec = (sz / r).clamp(-1.0, 1.0).asin().to_degrees();
    Some((ra, dec))
}

pub(crate) fn u64_to_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

pub(crate) fn i64_to_u64(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

pub(crate) fn join_rel_path(root: &Path, folder: &str, rel_path: &str) -> PathBuf {
    let mut path = root.join(folder);
    for part in rel_path.split('/') {
        if !part.is_empty() {
            path.push(part);
        }
    }
    path
}

pub(crate) fn parse_root_role(text: &str) -> Result<RootRole, IndexError> {
    RootRole::parse(text).ok_or_else(|| IndexError::Invalid(format!("Unbekannte Wurzelrolle: '{text}'")))
}

pub(crate) fn parse_project_kind(text: &str) -> Result<ProjectKind, IndexError> {
    ProjectKind::parse(text).ok_or_else(|| IndexError::Invalid(format!("Unbekannte Projektart: '{text}'")))
}

pub(crate) fn parse_link_source(text: &str) -> Result<LinkSource, IndexError> {
    LinkSource::parse(text).ok_or_else(|| IndexError::Invalid(format!("Unbekannte Zuordnung: '{text}'")))
}

pub(crate) fn parse_image_role(text: &str) -> Result<ImageRole, IndexError> {
    ImageRole::parse(text).ok_or_else(|| IndexError::Invalid(format!("Unbekannte Bildrolle: '{text}'")))
}

pub(crate) fn parse_folder_kind(text: &str) -> Result<FolderKind, IndexError> {
    FolderKind::parse(text).ok_or_else(|| IndexError::Invalid(format!("Unbekannte Ordnerart: '{text}'")))
}

pub(crate) fn parse_project_status(text: &str) -> Result<ProjectStatus, IndexError> {
    ProjectStatus::parse(text)
        .ok_or_else(|| IndexError::Invalid(format!("Unbekannter Projektstatus: '{text}'")))
}

/// Aussortierte Aufnahmen je Projekt: `project_id -> {(file_name_lower, size_bytes)}`.
pub(crate) type RejectedByProject = HashMap<i64, HashSet<(String, i64)>>;

/// Lädt die Menge der aussortierten Aufnahmen aller Projekte.
pub(crate) fn load_rejected_lights(conn: &Connection) -> Result<RejectedByProject, IndexError> {
    let mut stmt = conn.prepare(
        // `CROSS JOIN` legt die Reihenfolge fest: erst die wenigen Ordner „aussortiert“, dann nur deren Aufnahmen. Von
        // sich aus liest SQLite hier alle Aufnahmen.
        "SELECT l.project_id, li.file_name, li.size_bytes
         FROM light_set ls
         CROSS JOIN light li ON li.light_set_id = ls.id
         JOIN location l ON l.id = ls.location_id
         WHERE ls.rejected != 0",
    )?;
    let mut rows = stmt.query([])?;
    let mut out: RejectedByProject = HashMap::new();
    while let Some(row) = rows.next()? {
        let project_id: i64 = row.get(0)?;
        let file_name: String = row.get(1)?;
        let size_bytes: i64 = row.get(2)?;
        out.entry(project_id).or_default().insert((file_name.to_lowercase(), size_bytes));
    }
    Ok(out)
}

/// Lädt die Menge der aussortierten Aufnahmen eines einzelnen Projekts.
pub(crate) fn load_project_rejected_lights(
    conn: &Connection,
    project_id: i64,
) -> Result<HashSet<(String, i64)>, IndexError> {
    let mut stmt = conn.prepare(
        "SELECT li.file_name, li.size_bytes
         FROM light li
         JOIN light_set ls ON ls.id = li.light_set_id
         JOIN location l ON l.id = ls.location_id
         WHERE l.project_id = ?1 AND ls.rejected != 0",
    )?;
    let mut rows = stmt.query([project_id])?;
    let mut out = HashSet::new();
    while let Some(row) = rows.next()? {
        let file_name: String = row.get(0)?;
        let size_bytes: i64 = row.get(1)?;
        out.insert((file_name.to_lowercase(), size_bytes));
    }
    Ok(out)
}

pub(crate) fn is_rejected_in_project(
    rejected: &RejectedByProject,
    project_id: i64,
    identity: &(String, i64),
) -> bool {
    rejected.get(&project_id).is_some_and(|set| set.contains(identity))
}
