use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum MapError {
    #[error("Kartendatei {path} nicht lesbar: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("Keine PMTiles-Kartendatei")]
    NotMapFile,
    #[error("PMTiles-Fassung {0} wird nicht unterstützt (erwartet wird Fassung 3)")]
    UnsupportedVersion(u8),
    #[error("Format der Kartendatei nicht unterstützt: {0}")]
    Unsupported(String),
    #[error("Kartendatei beschädigt: {0}")]
    Corrupt(String),
}
