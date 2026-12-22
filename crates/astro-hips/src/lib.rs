//! HiPS-Himmelskacheln (IVOA HiPS 1.0): Adressen prüfen und Kacheln lokal in einer SQLite-Datei speichern.
//!
//! Kennt weder Tauri noch das Netz. Wer lädt, entscheidet selbst, ob eine Kachel gespeichert werden darf: Nur
//! Kacheln vom Hauptserver eines HiPS mit `hips_status … clonableOnce` dürfen dauerhaft kopiert werden.

mod error;
mod path;
mod store;

pub use error::HipsError;
pub use path::{HipsPath, MAX_ORDER, TileFormat, all_tiles, tile_count};
pub use store::{MAX_ENTRY_BYTES, StoreUsage, TileStore};
