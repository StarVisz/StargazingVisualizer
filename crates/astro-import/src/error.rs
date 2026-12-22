use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("{0}")]
    Index(#[from] astro_index::IndexError),
    #[error("Das Teleskop ist nicht lesbar ({path}): {source}")]
    Device { path: PathBuf, source: std::io::Error },
    #[error("Das Lesen wurde abgebrochen")]
    Cancelled,
    #[error("{0}")]
    Invalid(String),
}
