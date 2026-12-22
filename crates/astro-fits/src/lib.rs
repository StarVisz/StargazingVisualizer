//! FITS-Dateien lesen, Helligkeitswerte berechnen, Autostretch, Vorschaubilder.
//!
//! Gelesen wird nur die erste HDU. Das deckt alles ab, was Siril, das ZWO Seestar und
//! DWARF-Teleskope schreiben. Dateien werden ausschließlich lesend geöffnet.

mod error;
pub mod header;
pub mod image;
pub mod lupe;
pub mod preview;
pub mod stats;
pub mod stretch;
pub mod tile;

pub use error::FitsError;
pub use header::{Card, Header, Value};
pub use image::{BayerPattern, FitsImage, Layout, Planar, RowOrder};
pub use lupe::{CropStretch, crop_stretch, star_crops};
pub use preview::{
    PreviewOptions, PreviewStretch, Rgb8, encode_jpeg, encode_png_soft_edges, fits_preview, preview_size,
    raster_preview, raster_size, read_orientation, resize_exact,
};
pub use stats::{ChannelStats, channel_stats, looks_linear};
pub use stretch::{StretchParams, autostretch, mtf};
pub use tile::{MAX_LEVEL, TILE_SIZE, TileInfo, level_size, overview_level, tile_grid};
