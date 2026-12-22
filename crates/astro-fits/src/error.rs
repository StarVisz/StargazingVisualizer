use std::path::PathBuf;

/// Meldungen sind deutsch, weil sie in der App erscheinen.
#[derive(Debug, thiserror::Error)]
pub enum FitsError {
    #[error("Datei nicht lesbar ({path}): {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("Keine FITS-Datei: SIMPLE fehlt am Anfang")]
    NotFits,
    #[error("FITS-Kopf unvollständig: END fehlt")]
    MissingEnd,
    #[error("FITS-Kopf: Pflichtangabe {0} fehlt oder ist ungültig")]
    InvalidKeyword(&'static str),
    #[error("Bildformat wird nicht unterstützt: {0}")]
    Unsupported(String),
    #[error("Datei ist kürzer als im Kopf angegeben: {expected} Bytes erwartet, {found} vorhanden")]
    Truncated { expected: u64, found: u64 },
    #[error("Bild nicht lesbar: {0}")]
    Raster(String),
}
