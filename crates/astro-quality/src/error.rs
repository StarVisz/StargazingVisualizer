#[derive(Debug, thiserror::Error)]
pub enum QualityError {
    #[error(transparent)]
    Fits(#[from] astro_fits::FitsError),
    #[error("{0}")]
    Unsupported(String),
}
