use crate::fs::FsError;

#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error(transparent)]
    Fs(#[from] FsError),
    #[error("Datenbankfehler im Auftragsbuch: {0}")]
    Database(#[from] rusqlite::Error),
    /// Ungültige Anfrage oder ein Schritt, der im aktuellen Zustand des Auftrags nicht erlaubt ist.
    #[error("{0}")]
    Invalid(String),
    #[error("Auftrag {0} gibt es nicht")]
    NotFound(i64),
    /// Das Auftragsbuch enthält etwas, das diese Fassung nicht kennt.
    #[error("Auftragsbuch beschädigt: {0}")]
    Corrupt(String),
}
