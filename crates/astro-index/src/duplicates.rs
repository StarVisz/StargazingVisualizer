//! Doppelt gespeicherte Dateien: Einzelaufnahmen nach Name und Größe, Bilder als Kandidaten für einen
//! Inhaltsvergleich (gleich große Dateien).

use crate::db::{i64_to_u64, is_rejected_in_project, join_rel_path, load_rejected_lights, parse_root_role};
use crate::model::{DuplicateFolder, DuplicateLights, ImageFile, RootRole};
use crate::{IndexError, Library};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

impl Library {
    /// Ordnergruppen mit denselben Einzelaufnahmen (Name ohne Groß-/Kleinschreibung und Größe), größte zuerst.
    /// Gezählt werden nur vorhandene Ordner; ein Laufwerk darf offline sein.
    pub fn duplicate_lights(&self) -> Result<Vec<DuplicateLights>, IndexError> {
        struct Folder {
            project_id: i64,
            path: PathBuf,
            role: RootRole,
            available: bool,
            files: u32,
        }
        let conn = self.lock();
        let rejected = load_rejected_lights(&conn)?;
        let mut folders: HashMap<i64, Folder> = HashMap::new();
        let mut owners: HashMap<(String, i64), Vec<i64>> = HashMap::new();
        let mut stmt = conn.prepare(
            "SELECT ls.id, l.project_id, r.path, l.folder, ls.rel_path, r.role, r.online, li.file_name,
                    li.size_bytes
             FROM light li
             JOIN light_set ls ON ls.id = li.light_set_id
             JOIN location l ON l.id = ls.location_id
             JOIN root r ON r.id = l.root_id
             WHERE l.present = 1 AND ls.state = 'present' AND ls.rejected = 0",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let set_id: i64 = row.get(0)?;
            let project_id: i64 = row.get(1)?;
            let name: String = row.get(7)?;
            let size: i64 = row.get(8)?;
            let identity = (name.to_lowercase(), size);
            if is_rejected_in_project(&rejected, project_id, &identity) {
                continue;
            }
            let folder = match folders.entry(set_id) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let root: String = row.get(2)?;
                    let folder: String = row.get(3)?;
                    let rel_path: String = row.get(4)?;
                    let role: String = row.get(5)?;
                    entry.insert(Folder {
                        project_id,
                        path: join_rel_path(Path::new(&root), &folder, &rel_path),
                        role: parse_root_role(&role)?,
                        available: row.get(6)?,
                        files: 0,
                    })
                }
            };
            folder.files += 1;
            let sets = owners.entry(identity).or_default();
            if !sets.contains(&set_id) {
                sets.push(set_id);
            }
        }

        let mut groups: BTreeMap<Vec<i64>, (u32, u64, u64)> = BTreeMap::new();
        for ((_, size), mut sets) in owners {
            if sets.len() < 2 {
                continue;
            }
            sets.sort_unstable();
            let size = i64_to_u64(size);
            let extra = size.saturating_mul(sets.len() as u64 - 1);
            let entry = groups.entry(sets).or_insert((0, 0, 0));
            entry.0 += 1;
            entry.1 = entry.1.saturating_add(size);
            entry.2 = entry.2.saturating_add(extra);
        }

        let mut out: Vec<DuplicateLights> = groups
            .into_iter()
            .map(|(sets, (files, bytes, extra_bytes))| {
                let mut members: Vec<DuplicateFolder> = sets
                    .iter()
                    .filter_map(|id| {
                        folders.get(id).map(|folder| DuplicateFolder {
                            project_id: folder.project_id,
                            light_set_id: *id,
                            path: folder.path.clone(),
                            role: folder.role,
                            available: folder.available,
                            files: folder.files,
                        })
                    })
                    .collect();
                members.sort_by(|a, b| {
                    (a.role != RootRole::Library)
                        .cmp(&(b.role != RootRole::Library))
                        .then_with(|| a.path.cmp(&b.path))
                });
                DuplicateLights { folders: members, files, bytes, extra_bytes }
            })
            .collect();
        out.sort_by(|a, b| b.extra_bytes.cmp(&a.extra_bytes).then_with(|| a.files.cmp(&b.files)));
        Ok(out)
    }

    /// Bilder in erreichbaren Ordnern, deren Größe mindestens eine andere Bilddatei teilt (Kandidaten für einen
    /// Inhaltsvergleich). Nach Größe absteigend.
    pub fn same_size_images(&self) -> Result<Vec<ImageFile>, IndexError> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT i.id, l.project_id, r.path, l.folder, i.rel_path, i.size_bytes, i.role
             FROM image i
             JOIN location l ON l.id = i.location_id
             JOIN root r ON r.id = l.root_id
             WHERE r.online = 1 AND l.present = 1 AND i.size_bytes > 0
               AND i.size_bytes IN (
                   SELECT i2.size_bytes FROM image i2
                   JOIN location l2 ON l2.id = i2.location_id
                   JOIN root r2 ON r2.id = l2.root_id
                   WHERE r2.online = 1 AND l2.present = 1
                   GROUP BY i2.size_bytes HAVING COUNT(*) > 1)
             ORDER BY i.size_bytes DESC, i.id",
        )?;
        let mut rows = stmt.query([])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let root: String = row.get(2)?;
            let folder: String = row.get(3)?;
            let rel_path: String = row.get(4)?;
            out.push(ImageFile {
                image_id: row.get(0)?,
                project_id: row.get(1)?,
                path: join_rel_path(Path::new(&root), &folder, &rel_path),
                size_bytes: i64_to_u64(row.get(5)?),
                role: row.get(6)?,
            });
        }
        Ok(out)
    }
}
