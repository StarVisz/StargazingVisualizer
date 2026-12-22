use serde::{Serialize, Serializer};

/// Fehler, die in der Oberfläche als deutscher Satz erscheinen.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error(transparent)]
    Index(#[from] astro_index::IndexError),
    #[error(transparent)]
    Fits(#[from] astro_fits::FitsError),
    #[error("{0}")]
    Message(String),
}

impl AppError {
    pub fn message(text: impl Into<String>) -> AppError {
        AppError::Message(text.into())
    }
}

impl Serialize for AppError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}
