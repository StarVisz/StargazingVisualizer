use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum IndexError {
    #[error("Datenbankfehler: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("Daten in der Datenbank sind beschädigt: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Nicht lesbar ({path}): {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("Die Datenbank stammt von einer neueren Version der App (Stand {found}, bekannt ist {known})")]
    NewerSchema { found: i64, known: i64 },
    /// Unter dem Pfad liegt nicht mehr die Datei, die der Index kennt.
    #[error("Die Datei hat sich seit dem letzten Einlesen geändert: {0}")]
    Stale(PathBuf),
    #[error("Nicht gefunden: {0}")]
    NotFound(String),
    #[error("Ungültige Eingabe: {0}")]
    Invalid(String),
}
