//! Teleskope des Nutzers: welche er hat und welches gerade gilt. Die Vorlagen selbst stehen in `astro_plan::SCOPES`.

use crate::error::AppError;
use crate::state::AppState;
use astro_index::Library;
use astro_plan::{SCOPES, Scope, default_scope, scope};
use serde::{Deserialize, Serialize};
use tauri::State;

type Result<T> = std::result::Result<T, AppError>;

const SCOPES_SETTING: &str = "teleskope";

#[derive(Debug, Serialize, Deserialize)]
struct Stored {
    own: Vec<String>,
    active: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopeView {
    pub all: &'static [Scope],
    /// Kennungen der eigenen Geräte in der Reihenfolge der Vorlagen, nie leer.
    pub own: Vec<&'static str>,
    pub active: &'static str,
    /// `false`: Der Nutzer hat noch nichts gewählt, es gilt die Vorgabe.
    pub chosen: bool,
}

fn read(library: &Library) -> Result<Option<(Vec<&'static Scope>, &'static Scope)>> {
    let Some(text) = library.setting(SCOPES_SETTING)? else { return Ok(None) };
    // Unlesbares oder eine Vorlage, die es nicht mehr gibt, darf die Planung nicht sperren.
    let Ok(stored) = serde_json::from_str::<Stored>(&text) else { return Ok(None) };
    Ok(pick(&stored.own, &stored.active))
}

/// Bekannte Geräte in fester Reihenfolge. Das aktive gehört immer dazu. `None`, wenn keines bekannt ist.
fn pick(own: &[String], active: &str) -> Option<(Vec<&'static Scope>, &'static Scope)> {
    let known: Vec<&'static Scope> =
        SCOPES.iter().filter(|one| one.id == active || own.iter().any(|id| id == one.id)).collect();
    let first = *known.first()?;
    Some((known, scope(active).unwrap_or(first)))
}

/// Das Teleskop, mit dem gerade geplant wird.
pub fn active(library: &Library) -> Result<&'static Scope> {
    Ok(read(library)?.map_or_else(default_scope, |(_, active)| active))
}

fn view(library: &Library) -> Result<ScopeView> {
    let stored = read(library)?;
    let chosen = stored.is_some();
    let (own, active) = stored.unwrap_or_else(|| (vec![default_scope()], default_scope()));
    Ok(ScopeView { all: &SCOPES, own: own.iter().map(|one| one.id).collect(), active: active.id, chosen })
}

#[tauri::command(async)]
pub fn scopes(state: State<'_, AppState>) -> Result<ScopeView> {
    view(&state.library)
}

#[tauri::command(async)]
pub fn set_scopes(state: State<'_, AppState>, own: Vec<String>, active: String) -> Result<ScopeView> {
    let (own, active) = pick(&own, &active).ok_or_else(|| AppError::message("Wähle mindestens ein Teleskop"))?;
    let stored = Stored { own: own.iter().map(|one| one.id.to_owned()).collect(), active: active.id.to_owned() };
    let text = serde_json::to_string(&stored).map_err(|error| AppError::message(error.to_string()))?;
    state.library.set_setting(SCOPES_SETTING, &text)?;
    view(&state.library)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(own: &[&str], active: &str) -> Option<(Vec<&'static str>, &'static str)> {
        let own: Vec<String> = own.iter().map(|&id| id.to_owned()).collect();
        pick(&own, active).map(|(own, active)| (own.iter().map(|one| one.id).collect(), active.id))
    }

    #[test]
    fn active_scope_always_belongs_to_the_own_ones() {
        assert_eq!(ids(&["s50"], "dwarf3"), Some((vec!["s50", "dwarf3"], "dwarf3")));
        assert_eq!(ids(&["dwarf2", "s30pro"], "s30pro"), Some((vec!["s30pro", "dwarf2"], "s30pro")));
    }

    #[test]
    fn unknown_ids_are_dropped_and_nothing_known_is_none() {
        assert_eq!(ids(&["s50", "s999"], "s999"), Some((vec!["s50"], "s50")));
        assert_eq!(ids(&["s999"], ""), None);
        assert_eq!(ids(&[], ""), None);
    }
}
