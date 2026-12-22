use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum HipsError {
    #[error("Kachelspeicher: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("Kachelspeicher {path} nicht anlegbar: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    /// Die Datei stammt von einer anderen Fassung der App. Der Speicher ist nur ein Zwischenspeicher, der
    /// Aufrufer darf ihn dann löschen und neu anlegen.
    #[error("Kachelspeicher hat Fassung {0}, diese App kennt nur Fassung 1")]
    Version(i64),
    #[error("Ungültige Kennung der Himmelsquelle: „{0}“")]
    Survey(String),
    #[error("Leere Kachel wird nicht gespeichert")]
    Empty,
    #[error("Kachel mit {0} Bytes ist zu groß zum Speichern")]
    TooLarge(usize),
}
