#[derive(Debug, thiserror::Error)]
pub enum GalaxyError {
    #[error("Galaxienkatalog: {0}")]
    Invalid(String),
    #[error("Galaxienkatalog unvollständig: {read} von {expected} Zeilen")]
    Incomplete { read: u64, expected: u64 },
    #[error("Galaxienkatalog hat Fassung {found}, erwartet {expected}")]
    FormatMismatch { found: u32, expected: u32 },
    #[error("Galaxienkatalog {path}: {source}")]
    Io { path: std::path::PathBuf, source: std::io::Error },
    #[error(transparent)]
    Database(#[from] rusqlite::Error),
}
