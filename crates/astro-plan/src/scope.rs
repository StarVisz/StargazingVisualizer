//! Vorlagen für Teleskope: Bildfeld, Filter und wie ihre Aufnahmen auf den PC kommen.
//!
//! Das Bildfeld ist aus den Herstellerangaben zu Brennweite,
//! Pixelgröße und Pixelzahl gerechnet, beim S30 Pro an eigenen Bildern gemessen.

use crate::FilterChoice;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Maker {
    Zwo,
    Dwarflab,
}

/// Wie sich das Gerät am PC meldet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Connection {
    /// Laufwerk mit Buchstaben über das USB-Kabel.
    Drive,
    /// Kein Laufwerk (MTP). Die App liest die Speicherkarte im Kartenleser.
    Card,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Scope {
    /// Bleibt für immer gleich, steht in Einstellungen, Merkliste und Dateinamen. Nur Kleinbuchstaben und Ziffern.
    pub id: &'static str,
    pub maker: Maker,
    pub name: &'static str,
    /// Bildfeld in Grad, Breite × Höhe, so wie das Bild steht, wenn das Gerät ohne Polausrichtung läuft.
    pub field_deg: (f64, f64),
    /// Hat einen Dualband-Filter eingebaut.
    pub dual_band: bool,
    pub connection: Connection,
    /// Die App, in die eigene Ziele eingetragen werden.
    pub app: &'static str,
    /// Holen wurde an einem echten Gerät geprüft.
    pub tested: bool,
}

const SEESTAR_APP: &str = "Seestar-App";
const DWARFLAB_APP: &str = "DWARFLAB-App";

const fn seestar(id: &'static str, name: &'static str, field_deg: (f64, f64), tested: bool) -> Scope {
    Scope { id, maker: Maker::Zwo, name, field_deg, dual_band: true, connection: Connection::Drive, app: SEESTAR_APP, tested }
}

const fn dwarf(id: &'static str, name: &'static str, field_deg: (f64, f64)) -> Scope {
    Scope {
        id,
        maker: Maker::Dwarflab,
        name,
        field_deg,
        dual_band: true,
        connection: Connection::Drive,
        app: DWARFLAB_APP,
        tested: false,
    }
}

/// Ohne Angabe gilt dieses: Bis Dezember 2026 kannte die App kein anderes, alle alten Ausschnitte gehören dazu.
pub const DEFAULT_SCOPE: &str = "s30pro";

pub const SCOPES: [Scope; 9] = [
    seestar("s30pro", "Seestar S30 Pro", (2.208, 3.925), true),
    seestar("s30plus", "Seestar S30 Plus", (1.495, 2.658), false),
    seestar("s30", "Seestar S30", (1.196, 2.127), false),
    seestar("s50pro", "Seestar S50 Pro", (1.380, 2.454), false),
    seestar("s50", "Seestar S50", (0.718, 1.276), false),
    // Ohne Dualband-Filter, und am USB-Kabel nur als MTP-Gerät.
    Scope { dual_band: false, connection: Connection::Card, ..dwarf("dwarf2", "DWARF II", (3.190, 1.795)) },
    dwarf("dwarf3", "DWARF 3", (2.933, 1.650)),
    dwarf("dwarfmini", "DWARF mini", (2.127, 1.196)),
    dwarf("draco", "DWARF Draco", (1.652, 1.239)),
];

/// Vorlage zu einer Kennung.
pub fn scope(id: &str) -> Option<&'static Scope> {
    SCOPES.iter().find(|scope| scope.id == id)
}

/// Die Vorlage, die ohne Angabe gilt.
pub fn default_scope() -> &'static Scope {
    &SCOPES[0]
}

impl Scope {
    /// Filter, der für ein Ziel an diesem Gerät infrage kommt: Ohne eingebauten Dualband-Filter bleibt nur Breitband.
    pub fn filter_for(&self, wanted: FilterChoice) -> FilterChoice {
        if self.dual_band { wanted } else { FilterChoice::IrCut }
    }
}

impl FilterChoice {
    /// Ordnet einen Filternamen aus Dateikopf oder Dateinamen ein: `LP` beim Seestar, `Duo-Band`, `Dual-Band`, `HO`
    /// und `SHO` beim DWARF lassen nur schmale Linien durch, alles andere (`IRCUT`, `Astro`, `VIS`, leer) ist Breitband.
    pub fn from_name(name: &str) -> FilterChoice {
        let plain: String = name.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).collect();
        match plain.as_str() {
            "LP" | "DUOBAND" | "DUALBAND" | "HO" | "SO" | "SHO" => FilterChoice::Lp,
            _ => FilterChoice::IrCut,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Seite eines Bildfelds in Grad aus Pixelzahl, Pixelgröße (µm) und Brennweite (mm).
    fn side(pixels: f64, pixel_um: f64, focal_mm: f64) -> f64 {
        2.0 * (pixels * pixel_um / 1000.0 / (2.0 * focal_mm)).atan().to_degrees()
    }

    #[test]
    fn fields_follow_from_the_optics() {
        for (id, pixels, pixel_um, focal_mm) in [
            ("s30plus", (1440.0, 2560.0), 2.9, 160.0),
            ("s30", (1080.0, 1920.0), 2.9, 150.0),
            ("s50pro", (2160.0, 3840.0), 2.9, 260.0),
            ("s50", (1080.0, 1920.0), 2.9, 250.0),
            ("dwarf2", (3840.0, 2160.0), 1.45, 100.0),
            ("dwarf3", (3840.0, 2160.0), 2.0, 150.0),
            ("dwarfmini", (1920.0, 1080.0), 2.9, 150.0),
            ("draco", (4096.0, 3072.0), 2.394, 340.0),
        ] {
            let (width, height) = scope(id).expect("Vorlage").field_deg;
            assert!((width - side(pixels.0, pixel_um, focal_mm)).abs() < 0.002, "{id} Breite {width}");
            assert!((height - side(pixels.1, pixel_um, focal_mm)).abs() < 0.002, "{id} Höhe {height}");
        }
    }

    #[test]
    fn ids_are_unique_and_safe_for_file_names() {
        for (index, one) in SCOPES.iter().enumerate() {
            assert!(one.id.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit()), "{}", one.id);
            assert!(SCOPES[index + 1..].iter().all(|other| other.id != one.id), "{} doppelt", one.id);
        }
        assert_eq!(default_scope().id, DEFAULT_SCOPE);
        assert!(scope("unbekannt").is_none());
    }

    #[test]
    fn filters_of_both_makers_are_sorted_into_two_kinds() {
        for name in ["LP", "lp", "Duo-Band", "Dual-Band", "DUO BAND", "HO", "SHO"] {
            assert_eq!(FilterChoice::from_name(name), FilterChoice::Lp, "{name}");
        }
        for name in ["IRCUT", "IR-Cut", "Astro", "VIS", "", "ASTRO   "] {
            assert_eq!(FilterChoice::from_name(name), FilterChoice::IrCut, "{name}");
        }
    }

    #[test]
    fn without_a_dual_band_filter_only_broadband_remains() {
        assert_eq!(scope("dwarf2").expect("Vorlage").filter_for(FilterChoice::Lp), FilterChoice::IrCut);
        assert_eq!(scope("s50").expect("Vorlage").filter_for(FilterChoice::Lp), FilterChoice::Lp);
    }
}
