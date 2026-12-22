//! Offline-Kartendateien im Format PMTiles v3 lesen (Vektorkacheln im Format MVT).
//!
//! Kennt weder Tauri noch das Netz und arbeitet ausschließlich lesend auf einer einzelnen Datei.

mod error;
mod format;
mod reader;
mod tile;

pub use error::MapError;
pub use reader::{MapFile, MapInfo};
pub use tile::{TileKey, parse_tile_path, tile_id};
