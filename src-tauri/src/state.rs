//! Gemeinsamer Zustand der App.

use crate::backup;
use crate::error::AppError;
use crate::previews::PreviewCache;
use crate::sky::SkyTiles;
use astro_index::Library;
use astro_index::model::ScanReport;
use astro_sky::Catalog;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, RwLock};
use std::time::SystemTime;

pub struct AppState {
    pub library: Arc<Library>,
    pub archive: crate::archive::ArchiveState,
    pub quality: crate::quality::QualityState,
    pub galaxies: crate::galaxies::GalaxyState,
    pub importing: crate::importing::ImportState,
    pub lights: crate::lights::LightCache,
    pub solving: crate::solving::SolvingState,
    pub previews: PreviewCache,
    pub sky: SkyTiles,
    pub cutouts: crate::cutouts::Cutouts,
    pub planning: crate::planning::PlanState,
    pub maps: crate::maps::MapState,
    /// `None`, solange die Kataloge noch nicht geladen sind. Wird nach dem Laden ohne Neustart ersetzt.
    catalog: RwLock<Option<Arc<Catalog>>>,
    pub catalog_download: DownloadState,
    pub scan: ScanState,
    /// Ordner der Kataloge, für Prüfläufe umlenkbar über `STARGAZING_KATALOGE`.
    catalogs: PathBuf,
}

#[derive(Default)]
pub struct DownloadState {
    pub running: AtomicBool,
    pub cancel: AtomicBool,
}

#[derive(Default)]
pub struct ScanState {
    pub running: AtomicBool,
    pub cancel: Arc<AtomicBool>,
    /// „Alles neu lesen“ kam dazwischen, das nächste Einlesen holt es nach.
    pub force_next: AtomicBool,
    pub last_report: Mutex<Option<ScanReport>>,
}

impl AppState {
    pub fn start() -> Result<AppState, AppError> {
        let data = data_folder()?;
        let library = Library::open(&data.join("index.db"))?;
        let catalogs = std::env::var_os("STARGAZING_KATALOGE").map_or_else(|| data.join("kataloge"), PathBuf::from);
        // Eine misslungene Sicherung darf den Start nicht verhindern.
        if let Err(error) = backup::daily_backup(&library, &data.join("sicherung"), SystemTime::now()) {
            eprintln!("Sicherung des Index misslungen: {error}");
        }
        // Aufträge, die beim letzten Beenden mitten in der Arbeit waren, zeigt der Bereich „Speicher“ als unterbrochen.
        // Ein unlesbares Auftragsbuch darf die Bibliothek nicht sperren, der Bereich „Speicher“ meldet es selbst.
        if let Err(error) = crate::archive::mark_interrupted(library.path()) {
            eprintln!("Auftragsbuch nicht lesbar: {error}");
        }
        let sky_limit = crate::sky::stored_limit(&library);
        crate::maps::remove_leftovers(&catalogs);
        Ok(AppState {
            library: Arc::new(library),
            archive: crate::archive::ArchiveState::default(),
            quality: crate::quality::QualityState::default(),
            galaxies: crate::galaxies::GalaxyState::default(),
            importing: crate::importing::ImportState::default(),
            lights: crate::lights::LightCache::default(),
            solving: crate::solving::SolvingState::default(),
            previews: PreviewCache::new(data.join("vorschau")),
            sky: SkyTiles::open(&data, sky_limit),
            cutouts: crate::cutouts::Cutouts::open(&data),
            planning: crate::planning::PlanState::default(),
            maps: crate::maps::MapState::default(),
            catalog: RwLock::new(Catalog::open(&catalogs).ok().map(Arc::new)),
            catalog_download: DownloadState::default(),
            scan: ScanState::default(),
            catalogs,
        })
    }
}

impl AppState {
    pub fn catalog(&self) -> Option<Arc<Catalog>> {
        self.catalog.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    pub fn set_catalog(&self, catalog: Arc<Catalog>) {
        *self.catalog.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(catalog);
    }

    pub fn catalog_folder(&self) -> PathBuf {
        self.catalogs.clone()
    }
}

/// `%LOCALAPPDATA%\StargazingVisualizer`, für Tests umlenkbar über `STARGAZING_DATA`.
fn data_folder() -> Result<PathBuf, AppError> {
    if let Some(folder) = std::env::var_os("STARGAZING_DATA") {
        return Ok(PathBuf::from(folder));
    }
    std::env::var_os("LOCALAPPDATA")
        .map(|base| PathBuf::from(base).join("StargazingVisualizer"))
        .ok_or_else(|| AppError::message("Der Windows-Ordner für App-Daten wurde nicht gefunden"))
}
