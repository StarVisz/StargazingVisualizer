//! Objektkatalog: Name, Art, Größe, Helligkeit und Entfernung zu einer Bezeichnung.
//!
//! Dünne Schicht über `seiza`. Nur dieses Modul kennt dessen Typen, damit ein Wechsel möglich bleibt.

use crate::names;
use seiza::catalog::ObjectDistances;
use seiza::objects::{ObjectCatalog, ObjectKind, SkyObject};
use seiza::star_ids::StarIdentifierCatalog;
use serde::Serialize;
use std::path::Path;

const LIGHT_YEARS_PER_PARSEC: f64 = 3.261_563_78;

#[derive(Debug, thiserror::Error)]
pub enum CatalogError {
    #[error("Objektkatalog nicht lesbar: {0}")]
    Read(#[from] std::io::Error),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectSummary {
    /// Stabile Kennung im Katalog, z. B. `openngc:NGC7000`.
    pub id: String,
    /// Geläufigste Bezeichnung, z. B. `NGC 7000`.
    pub code: String,
    /// Deutscher Name, sonst der englische Eigenname, sonst `None`.
    pub name: Option<String>,
    /// `galaxy`, `hii-region` … für Filter und Farben.
    pub kind: &'static str,
    /// `Galaxie`, `Emissionsnebel` …
    pub kind_label: &'static str,
    pub constellation: &'static str,
    pub ra: f64,
    pub dec: f64,
    pub magnitude: Option<f32>,
    /// Große und kleine Achse in Bogenminuten.
    pub size_arcmin: Option<(f32, f32)>,
    pub distance_ly: Option<f64>,
    /// Weitere Katalognummern.
    pub aliases: Vec<String>,
}

pub struct Catalog {
    pub(crate) objects: ObjectCatalog,
    distances: Option<ObjectDistances>,
    /// Namen heller Sterne, freiwillig.
    pub(crate) stars: Option<StarIdentifierCatalog>,
}

impl Catalog {
    /// Erwartet `objects.bin` im Ordner, `object-distances.bin` und `stars-lite-tycho2.ids.bin` sind freiwillig.
    pub fn open(folder: &Path) -> Result<Catalog, CatalogError> {
        let objects = ObjectCatalog::open(&folder.join("objects.bin"))?;
        // Die veröffentlichte Entfernungsdatei passt selten exakt zum Katalogstand, `ObjectDistances::open` lehnt
        // sie dann ab. Beide benutzen aber feste Kennungen wie `openngc:NGC7000`, deshalb genügt die Stichprobe.
        let distances = ObjectDistances::open_unpaired(&folder.join("object-distances.bin"))
            .ok()
            .filter(|distances| distances_are_plausible(&objects, distances));
        let stars = StarIdentifierCatalog::open(&folder.join("stars-lite-tycho2.ids.bin")).ok();
        Ok(Catalog { objects, distances, stars })
    }

    /// Objekt zu einer Bezeichnung wie `C 31`, `NGC 2237` oder `Regulus`.
    pub fn resolve(&self, code: &str) -> Option<ObjectSummary> {
        let found = self.objects.lookup_name(code.trim()).ok()?.into_iter().next()?;
        Some(self.summarize(&found.object))
    }

    pub(crate) fn summarize(&self, object: &SkyObject) -> ObjectSummary {
        let code = pretty_code(&object.name);
        let aliases: Vec<String> = object
            .metadata
            .aliases
            .iter()
            .map(|alias| pretty_code(alias))
            .filter(|alias| *alias != code && !alias.is_empty())
            .collect();
        let german =
            names::german_name_for(std::iter::once(code.as_str()).chain(aliases.iter().map(String::as_str)));
        // Bei Sternen steht als Eigenname oft nur die Bezeichnung selbst.
        let common = Some(object.common_name.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|name| !name.is_empty() && *name != code);
        ObjectSummary {
            id: object.metadata.id.clone(),
            name: german.map(str::to_owned).or(common),
            kind: object.kind.as_str(),
            kind_label: kind_label(object.kind),
            constellation: names::constellation_at_checked(object.ra, object.dec)
                .map_or("", |entry| entry.german),
            ra: object.ra,
            dec: object.dec,
            magnitude: object.mag,
            size_arcmin: object.major_arcmin.map(|major| (major, object.minor_arcmin.unwrap_or(major))),
            distance_ly: self
                .distances
                .as_ref()
                .and_then(|distances| distances.for_object(object))
                .map(|distance| distance.distance_pc * LIGHT_YEARS_PER_PARSEC),
            aliases,
            code,
        }
    }
}

/// Bekannte Entfernungen in Parsec: Andromedagalaxie, Plejaden, Nordamerikanebel.
fn distances_are_plausible(objects: &ObjectCatalog, distances: &ObjectDistances) -> bool {
    [("M 31", 700_000.0..850_000.0), ("M 45", 120.0..150.0), ("NGC 7000", 600.0..1_000.0)].iter().all(
        |(code, range)| {
            let found = objects.lookup_name(code).ok().and_then(|matches| matches.into_iter().next());
            found
                .and_then(|entry| distances.for_object(&entry.object).map(|distance| distance.distance_pc))
                .is_some_and(|distance| range.contains(&distance))
        },
    )
}

/// `C009` wird zu `C 9`, `NGC0224` zu `NGC 224`. Andere Bezeichnungen bleiben.
fn pretty_code(code: &str) -> String {
    let code = code.trim();
    for prefix in ["NGC", "IC", "M", "C", "B", "LDN", "LBN", "PGC", "UGC", "vdB", "Ced"] {
        if let Some(rest) = code.strip_prefix(prefix) {
            let digits = rest.trim_start();
            if digits.starts_with(|c: char| c.is_ascii_digit()) {
                let digits = digits.trim_start_matches('0');
                return format!("{prefix} {}", if digits.is_empty() { "0" } else { digits });
            }
        }
    }
    code.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn kind_label(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Galaxy => "Galaxie",
        ObjectKind::OpenCluster => "Offener Sternhaufen",
        ObjectKind::GlobularCluster => "Kugelsternhaufen",
        ObjectKind::Nebula => "Nebel",
        ObjectKind::PlanetaryNebula => "Planetarischer Nebel",
        ObjectKind::HiiRegion => "Emissionsnebel",
        ObjectKind::SupernovaRemnant => "Supernovaüberrest",
        ObjectKind::DarkNebula => "Dunkelwolke",
        ObjectKind::ClusterWithNebula => "Sternhaufen mit Nebel",
        ObjectKind::Star => "Stern",
        ObjectKind::DoubleStar => "Doppelstern",
        ObjectKind::Association => "Sternassoziation",
        ObjectKind::Transient => "Kurzzeitiges Ereignis",
        ObjectKind::Other => "Objekt",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_readable() {
        for (input, expected) in [
            ("C009", "C 9"),
            ("NGC0224", "NGC 224"),
            ("NGC 2237", "NGC 2237"),
            ("Sh2-155", "Sh2-155"),
            ("B033", "B 33"),
            ("Cr 399", "Cr 399"),
            ("57    Cyg", "57 Cyg"),
            ("NGC 5194", "NGC 5194"),
        ] {
            assert_eq!(pretty_code(input), expected);
        }
    }

    #[test]
    fn summarize_leaves_constellation_empty_for_invalid_coordinates() {
        use seiza::objects::ObjectMetadata;

        let catalog = Catalog { objects: ObjectCatalog::default(), distances: None, stars: None };
        let make = |ra: f64, dec: f64| SkyObject {
            kind: ObjectKind::Nebula,
            ra,
            dec,
            mag: None,
            major_arcmin: None,
            minor_arcmin: None,
            position_angle_deg: None,
            name: "NGC 7000".into(),
            common_name: String::new(),
            metadata: ObjectMetadata::default(),
        };

        assert_eq!(catalog.summarize(&make(314.75, 44.37)).constellation, "Schwan");
        for (ra, dec) in [
            (0.0, 95.0),
            (0.0, -120.0),
            (f64::NAN, 0.0),
            (0.0, f64::NAN),
            (f64::INFINITY, 0.0),
            (f64::NEG_INFINITY, 0.0),
            (0.0, f64::INFINITY),
            (0.0, f64::NEG_INFINITY),
        ] {
            assert_eq!(catalog.summarize(&make(ra, dec)).constellation, "", "({ra}, {dec})");
        }
    }
}
