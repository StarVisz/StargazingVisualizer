//! Neue Einzelaufnahmen auf einem Teleskop (Seestar, DWARF) finden und Projekten zuordnen („Vom Teleskop holen“).
//!
//! Dieses Crate liest nur: den Ordner `MyWorks` (Seestar) bzw. `Astronomy` (DWARF) auf dem Gerät und den Index.
//! Kopiert wird ausschließlich über `astro-archive`. Auf dem Gerät wird nie etwas geändert oder gelöscht.
//!
//! Ablauf: [`find_devices`] findet das angeschlossene Gerät, [`read_device`] listet seine Einzelaufnahmen auf,
//! [`suggest`] vergleicht sie mit dem Index und schlägt je Objekt und Filter ein Ziel vor.

pub mod assign;
pub mod device;
mod dwarf;
mod error;
pub mod names;

pub use assign::{
    ArchivedFiles, ImportGroup, ImportTarget, NoNames, ObjectNames, ResolvedObject, suggest, target_for_folder,
    target_for_free_folder, target_for_project,
};
pub use device::{Device, DeviceContent, DeviceFolder, DeviceKind, DeviceLight, find_devices, read_device};
pub use error::ImportError;
pub use names::{LightName, check_folder_name, evening_of, folder_name, parse_light_name};
