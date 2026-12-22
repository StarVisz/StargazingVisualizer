//! Aufnahmen zusammenzählen: über mehrere Ordner eines Objekts und für einen Zeitraum, jede Aufnahme nur einmal.

use crate::db::{is_rejected_in_project, load_rejected_lights};
use crate::model::{LightQuery, LightSummary};
use crate::{IndexError, Library};
use std::collections::{BTreeSet, HashMap, HashSet};

impl Library {
    /// Eine Summe je Anfrage, in derselben Reihenfolge.
    ///
    /// Gezählt wird wie in [`Library::statistics`]: ohne unlesbare und ohne aussortierte Aufnahmen (auch nicht, wenn
    /// eine Kopie davon noch in `lights` liegt), und jede Aufnahme (Dateiname ohne Groß-/Kleinschreibung, Größe) nur
    /// einmal, auch wenn sie in mehreren der angefragten Ordner liegt. Fehlende oder unsinnige Belichtungszeiten zählen
    /// als Aufnahme mit 0 s. Aufnahmen ohne Nacht zählen nur in Anfragen ohne `from` und `to`.
    pub fn light_summaries(&self, queries: &[LightQuery]) -> Result<Vec<LightSummary>, IndexError> {
        if queries.is_empty() {
            return Ok(Vec::new());
        }

        let mut all_project_queries: Vec<usize> = Vec::new();
        let mut by_project: HashMap<i64, Vec<usize>> = HashMap::new();

        for (idx, query) in queries.iter().enumerate() {
            if let Some(from) = query.from.as_deref() {
                validate_date(from)?;
            }
            if let Some(to) = query.to.as_deref() {
                validate_date(to)?;
            }
            if matches!((query.from.as_deref(), query.to.as_deref()), (Some(from), Some(to)) if from > to) {
                continue;
            }
            if query.projects.is_empty() {
                all_project_queries.push(idx);
            } else {
                for &project_id in &query.projects {
                    let list = by_project.entry(project_id).or_default();
                    if list.last() != Some(&idx) {
                        list.push(idx);
                    }
                }
            }
        }

        if all_project_queries.is_empty() && by_project.is_empty() {
            return Ok(vec![LightSummary::default(); queries.len()]);
        }

        let conn = self.lock();
        let rejected = load_rejected_lights(&conn)?;

        let mut accs = Vec::with_capacity(queries.len());
        accs.resize_with(queries.len(), SummaryAcc::default);
        // Jede eindeutige Aufnahme bekommt einmalig eine Nummer, damit die Anfragen nur Zahlen statt Texte speichern.
        let mut interner: HashMap<(String, i64), usize> = HashMap::new();

        {
            let mut stmt = conn.prepare(
                "SELECT l.project_id, li.file_name, li.size_bytes, li.exposure_s, li.night
                 FROM light li
                 JOIN light_set ls ON ls.id = li.light_set_id
                 JOIN location l ON l.id = ls.location_id
                 WHERE li.error IS NULL AND ls.rejected = 0",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let project_id: i64 = row.get(0)?;
                let specific: &[usize] = by_project.get(&project_id).map_or(&[], Vec::as_slice);
                if all_project_queries.is_empty() && specific.is_empty() {
                    continue;
                }

                let night_raw: Option<String> = row.get(4)?;
                let night = night_raw.as_deref().filter(|n| !n.is_empty());

                let matches_any = all_project_queries
                    .iter()
                    .chain(specific)
                    .any(|&idx| night_matches(night, queries[idx].from.as_deref(), queries[idx].to.as_deref()));
                if !matches_any {
                    continue;
                }

                let file_name: String = row.get(1)?;
                let size_bytes: i64 = row.get(2)?;
                let identity = (file_name.to_lowercase(), size_bytes);
                if is_rejected_in_project(&rejected, project_id, &identity) {
                    continue;
                }

                let exposure_s: Option<f64> = row.get(3)?;
                let secs = exposure_s.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(0.0);

                let next_id = interner.len();
                let light_id = *interner.entry(identity).or_insert(next_id);

                for &idx in all_project_queries.iter().chain(specific) {
                    let query = &queries[idx];
                    if !night_matches(night, query.from.as_deref(), query.to.as_deref()) {
                        continue;
                    }
                    let acc = &mut accs[idx];
                    if acc.seen.insert(light_id) {
                        acc.seconds += secs;
                        acc.count = acc.count.saturating_add(1);
                        if let Some(n) = night
                            && !acc.nights.contains(n)
                        {
                            acc.nights.insert(n.to_owned());
                        }
                    }
                }
            }
        }

        Ok(accs
            .into_iter()
            .map(|acc| LightSummary {
                seconds: acc.seconds,
                count: acc.count,
                nights: u32::try_from(acc.nights.len()).unwrap_or(u32::MAX),
                first_night: acc.nights.first().cloned(),
                last_night: acc.nights.last().cloned(),
            })
            .collect())
    }
}

#[derive(Default)]
struct SummaryAcc {
    seen: HashSet<usize>,
    seconds: f64,
    count: u32,
    nights: BTreeSet<String>,
}

fn validate_date(value: &str) -> Result<(), IndexError> {
    if is_iso_date(value) {
        Ok(())
    } else {
        Err(IndexError::Invalid(format!(
            "Ungültiges Datum „{value}“, erwartet wird JJJJ-MM-TT"
        )))
    }
}

fn is_iso_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    if [0, 1, 2, 3, 5, 6, 8, 9].iter().any(|&i| !bytes[i].is_ascii_digit()) {
        return false;
    }
    let month = (bytes[5] - b'0') * 10 + (bytes[6] - b'0');
    let day = (bytes[8] - b'0') * 10 + (bytes[9] - b'0');
    (1..=12).contains(&month) && (1..=31).contains(&day)
}

fn night_matches(night: Option<&str>, from: Option<&str>, to: Option<&str>) -> bool {
    if from.is_none() && to.is_none() {
        return true;
    }
    let Some(night) = night else {
        return false;
    };
    from.is_none_or(|f| night >= f) && to.is_none_or(|t| night <= t)
}
