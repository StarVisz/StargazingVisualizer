//! Deutsche Namen für Deep-Sky-Objekte und die 88 IAU-Sternbilder.

use crate::wcs::wrap_degrees;
use std::collections::HashMap;
use std::sync::OnceLock;

const OBJECTS_CSV: &str = include_str!("../data/objekte_de.csv");
const CONSTELLATIONS_CSV: &str = include_str!("../data/sternbilder.csv");
const BOUNDARIES: &str = include_str!("../data/sternbildgrenzen.txt");

static OBJECT_NAMES: OnceLock<HashMap<String, &'static str>> = OnceLock::new();
static CONSTELLATIONS: OnceLock<Vec<Constellation>> = OnceLock::new();
static ZONES: OnceLock<Vec<Zone>> = OnceLock::new();

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Constellation {
    pub abbreviation: &'static str,
    pub latin: &'static str,
    pub german: &'static str,
    pub genitive: &'static str,
}

/// Deutscher Name zu einer Katalogbezeichnung, z. B. "NGC 7000" -> "Nordamerikanebel".
/// Schreibweise egal: "ngc7000", "NGC 07000" und "NGC 7000" sind gleich.
pub fn german_name(code: &str) -> Option<&'static str> {
    let key = normalize_code(code);
    if key.is_empty() {
        return None;
    }
    object_names().get(&key).copied()
}

/// Erster Treffer aus mehreren Bezeichnungen desselben Objekts.
pub fn german_name_for<'a>(codes: impl IntoIterator<Item = &'a str>) -> Option<&'static str> {
    codes.into_iter().find_map(german_name)
}

pub fn constellations() -> &'static [Constellation] {
    CONSTELLATIONS.get_or_init(parse_constellations).as_slice()
}

pub fn constellation(abbreviation: &str) -> Option<&'static Constellation> {
    let query = abbreviation.trim();
    constellations().iter().find(|entry| entry.abbreviation.eq_ignore_ascii_case(query))
}

/// Streifen gleicher Deklination, der zu einem Sternbild gehört (Äquinoktium 1875).
struct Zone {
    ra_from_h: f64,
    ra_to_h: f64,
    dec_from: f64,
    constellation: &'static Constellation,
}

/// Sternbild zu einer Position (J2000, Grad) nach Roman (1987).
pub fn constellation_at(ra_deg: f64, dec_deg: f64) -> &'static Constellation {
    let (ra, dec) = precess_to_1875(ra_deg, dec_deg);
    let hours = ra / 15.0;
    let zones = ZONES.get_or_init(parse_zones);
    zones
        .iter()
        .find(|zone| dec >= zone.dec_from && hours >= zone.ra_from_h && hours < zone.ra_to_h)
        // Die letzte Zeile deckt den Himmelssüdpol ab.
        .unwrap_or(&zones[zones.len() - 1])
        .constellation
}

/// Wie [`constellation_at`], liefert aber `None` bei nicht endlichen Koordinaten oder `|Dec| > 90°`.
pub fn constellation_at_checked(ra_deg: f64, dec_deg: f64) -> Option<&'static Constellation> {
    if !ra_deg.is_finite() || !(-90.0..=90.0).contains(&dec_deg) {
        return None;
    }
    Some(constellation_at(ra_deg, dec_deg))
}

fn parse_zones() -> Vec<Zone> {
    BOUNDARIES
        .lines()
        .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
        .map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let number = |index: usize| fields[index].parse().expect("Zahl in sternbildgrenzen.txt");
            Zone {
                ra_from_h: number(0),
                ra_to_h: number(1),
                dec_from: number(2),
                constellation: constellation(fields[3]).expect("Sternbild in sternbildgrenzen.txt"),
            }
        })
        .collect()
}

/// Präzession von J2000 nach B1875 (IAU 1976, Lieske).
fn precess_to_1875(ra_deg: f64, dec_deg: f64) -> (f64, f64) {
    const T: f64 = (2_405_889.258_55 - 2_451_545.0) / 36_525.0;
    let arcsec = |a: f64, b: f64, c: f64| (((c * T + b) * T + a) * T / 3600.0).to_radians();
    let zeta = arcsec(2306.2181, 0.30188, 0.017998);
    let z = arcsec(2306.2181, 1.09468, 0.018203);
    let theta = arcsec(2004.3109, -0.42665, -0.041833);
    let (sin_dec, cos_dec) = dec_deg.to_radians().sin_cos();
    let (sin_ra, cos_ra) = (ra_deg.to_radians() + zeta).sin_cos();
    let a = cos_dec * sin_ra;
    let b = theta.cos() * cos_dec * cos_ra - theta.sin() * sin_dec;
    let c = theta.sin() * cos_dec * cos_ra + theta.cos() * sin_dec;
    (wrap_degrees((a.atan2(b) + z).to_degrees()), c.atan2(a.hypot(b)).to_degrees())
}

fn object_names() -> &'static HashMap<String, &'static str> {
    OBJECT_NAMES.get_or_init(parse_object_names)
}

/// Alle deutschen Objektnamen als (Vergleichsform der Bezeichnung, deutscher Name), z. B. `("NGC7000",
/// "Nordamerikanebel")`. Reihenfolge beliebig. Die Vergleichsform versteht `Catalog::resolve`.
pub(crate) fn german_names() -> impl Iterator<Item = (&'static str, &'static str)> {
    object_names().iter().map(|(code, name)| (code.as_str(), *name))
}

fn parse_object_names() -> HashMap<String, &'static str> {
    let mut map = HashMap::new();
    for line in OBJECTS_CSV.lines().skip(1) {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((code, name)) = line.split_once(';') else {
            continue;
        };
        let key = normalize_code(code);
        let name = name.trim();
        if !key.is_empty() && !name.is_empty() {
            map.insert(key, name);
        }
    }
    map
}

fn parse_constellations() -> Vec<Constellation> {
    let mut list = Vec::with_capacity(88);
    for line in CONSTELLATIONS_CSV.lines().skip(1) {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split(';');
        let (Some(abbreviation), Some(latin), Some(german), Some(genitive), None) =
            (parts.next(), parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        list.push(Constellation {
            abbreviation: abbreviation.trim(),
            latin: latin.trim(),
            german: german.trim(),
            genitive: genitive.trim(),
        });
    }
    list
}

/// Vergleichsform einer Katalogbezeichnung: nur Buchstaben (groß) und Ziffern ohne führende Nullen
/// je Zahlengruppe; ein Bindestrich (oder Minuszeichen) zwischen zwei Zahlengruppen bleibt erhalten.
fn normalize_code(code: &str) -> String {
    let mut out = String::with_capacity(code.len());
    let mut pending_hyphen = false;
    let mut chars = code.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch.is_ascii_digit() {
            if pending_hyphen {
                out.push('-');
                pending_hyphen = false;
            }
            let mut non_zero_seen = ch != '0';
            if non_zero_seen {
                out.push(ch);
            }
            while let Some(next) = chars.next_if(char::is_ascii_digit) {
                if next != '0' {
                    non_zero_seen = true;
                }
                if non_zero_seen {
                    out.push(next);
                }
            }
            if !non_zero_seen {
                out.push('0');
            }
        } else if ch.is_alphabetic() {
            pending_hyphen = false;
            out.extend(ch.to_uppercase());
        } else if matches!(ch, '-' | '\u{2212}') {
            pending_hyphen = out.as_bytes().last().is_some_and(u8::is_ascii_digit);
        } else if !ch.is_whitespace() {
            pending_hyphen = false;
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn all_88_constellations_are_present_and_unique() {
        let list = constellations();
        assert_eq!(list.len(), 88);

        let mut seen = HashSet::new();
        for entry in list {
            assert_eq!(entry.abbreviation.len(), 3, "{entry:?}");
            assert!(entry.abbreviation.is_ascii(), "{entry:?}");
            assert!(!entry.latin.is_empty(), "{entry:?}");
            assert!(!entry.german.is_empty(), "{entry:?}");
            assert!(!entry.genitive.is_empty(), "{entry:?}");
            assert!(
                seen.insert(entry.abbreviation.to_ascii_lowercase()),
                "Doppelte Abkürzung: {}",
                entry.abbreviation
            );
        }

        let raw_lines = CONSTELLATIONS_CSV.lines().skip(1).filter(|line| !line.trim().is_empty()).count();
        assert_eq!(raw_lines, 88);

        assert_eq!(
            constellation("And"),
            Some(&Constellation {
                abbreviation: "And",
                latin: "Andromeda",
                german: "Andromeda",
                genitive: "Andromedae",
            })
        );
        assert_eq!(
            constellation("cas"),
            Some(&Constellation {
                abbreviation: "Cas",
                latin: "Cassiopeia",
                german: "Kassiopeia",
                genitive: "Cassiopeiae",
            })
        );
        assert_eq!(
            constellation(" CVN "),
            Some(&Constellation {
                abbreviation: "CVn",
                latin: "Canes Venatici",
                german: "Jagdhunde",
                genitive: "Canum Venaticorum",
            })
        );
        assert_eq!(constellation("Ser").map(|c| c.german), Some("Schlange"));
        assert_eq!(constellation("UMa").map(|c| c.genitive), Some("Ursae Majoris"));
        assert_eq!(constellation("Pup").map(|c| c.genitive), Some("Puppis"));
        assert_eq!(constellation("Ind").map(|c| c.german), Some("Indianer"));
        assert_eq!(constellation("XYZ"), None);
        assert_eq!(constellation(""), None);
    }

    #[test]
    fn objects_csv_has_at_least_220_unique_entries() {
        let mut seen_raw = HashSet::new();
        let mut seen_normalized = HashSet::new();
        let mut count = 0usize;

        for (index, raw_line) in OBJECTS_CSV.lines().skip(1).enumerate() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let parts: Vec<&str> = line.split(';').collect();
            assert_eq!(parts.len(), 2, "Zeile {} ungültig: {line:?}", index + 2);
            let (code, name) = (parts[0].trim(), parts[1].trim());
            assert!(!code.is_empty() && !name.is_empty(), "Zeile {} leer", index + 2);
            assert!(seen_raw.insert(code), "Doppelter Code: {code}");
            let normalized = normalize_code(code);
            assert!(
                seen_normalized.insert(normalized.clone()),
                "Kollision nach Normalisierung: {code} -> {normalized}"
            );
            count += 1;
        }

        assert!(count >= 220, "Nur {count} Einträge, erwartet >= 220");
        assert_eq!(object_names().len(), count);
    }

    #[test]
    fn mandatory_german_names_match() {
        let expected = [
            ("M 31", "Andromedagalaxie"),
            ("M 45", "Plejaden"),
            ("M 44", "Krippe (Praesepe)"),
            ("M 13", "Herkuleshaufen"),
            ("M 16", "Adlernebel"),
            ("M 42", "Orionnebel"),
            ("M 51", "Strudelgalaxie"),
            ("M 64", "Blackeye-Galaxie"),
            ("M 81", "Bodes Galaxie"),
            ("M 82", "Zigarrengalaxie"),
            ("NGC 7000", "Nordamerikanebel"),
            ("IC 5070", "Pelikannebel"),
            ("IC 1805", "Herznebel"),
            ("IC 1848", "Seelennebel"),
            ("IC 1396", "Elefantenrüsselnebel"),
            ("IC 1396A", "Elefantenrüsselnebel"),
            ("IC 443", "Quallennebel"),
            ("IC 405", "Flammensternnebel"),
            ("NGC 281", "Pacman-Nebel"),
            ("NGC 2237", "Rosettennebel"),
            ("NGC 6888", "Sichelnebel"),
            ("NGC 7380", "Zauberernebel"),
            ("NGC 7023", "Irisnebel"),
            ("NGC 6960", "Westlicher Cirrusnebel"),
            ("NGC 6992", "Östlicher Cirrusnebel"),
            ("NGC 2024", "Flammennebel"),
            ("B 33", "Pferdekopfnebel"),
            ("Sh2-155", "Höhlennebel"),
            ("NGC 4244", "Silbernadelgalaxie"),
            ("NGC 2419", "Intergalaktischer Wanderer"),
            ("IC 417", "Spinnennebel"),
        ];

        for (code, name) in expected {
            assert_eq!(german_name(code), Some(name), "Abweichung bei {code}");
        }
    }

    #[test]
    fn code_spelling_variants_are_normalized() {
        for variant in ["NGC 7000", "ngc7000", "NGC 07000", "  ngc-007000  "] {
            assert_eq!(german_name(variant), Some("Nordamerikanebel"), "{variant}");
        }
        for variant in ["M 31", "m31", "M0031", "m 031"] {
            assert_eq!(german_name(variant), Some("Andromedagalaxie"), "{variant}");
        }
        for variant in ["Sh2-155", "SH 2-155", "sh 02 - 0155", "SH2\u{2212}155"] {
            assert_eq!(german_name(variant), Some("Höhlennebel"), "{variant}");
        }
        for variant in ["IC 1396A", "ic1396a", "IC 01396 a"] {
            assert_eq!(german_name(variant), Some("Elefantenrüsselnebel"), "{variant}");
        }
        assert_eq!(german_name("M 1"), Some("Krabbennebel"));
        assert_eq!(german_name("M 1-92"), Some("Minkowskis Fußabdruck"));
        assert_eq!(german_name("ESO 137-001"), Some("Quallengalaxie"));
        assert_eq!(german_name("ESO 137-1"), Some("Quallengalaxie"));
        assert_eq!(german_name("b033"), Some("Pferdekopfnebel"));
        assert_eq!(german_name(""), None);
        assert_eq!(german_name("   ---   "), None);
        assert_eq!(german_name("NGC 999999"), None);

        assert_eq!(normalize_code("NGC 0"), "NGC0");
        assert_eq!(normalize_code("NGC 000"), "NGC0");
        assert_eq!(normalize_code("NGC-7000"), "NGC7000");
        assert_eq!(normalize_code("-12-"), "12");
    }

    #[test]
    fn german_name_for_returns_first_match() {
        assert_eq!(german_name_for(["C 9", "Sh2-155", "LBN 529"]), Some("Höhlennebel"));
        assert_eq!(german_name_for(["NGC 224", "M 31"]), Some("Andromedagalaxie"));
        assert_eq!(german_name_for(["M 31", "M 42"]), Some("Andromedagalaxie"));
        assert_eq!(german_name_for(["UNBEKANNT", "C 999"]), None);
        assert_eq!(german_name_for(std::iter::empty::<&str>()), None);
    }

    #[test]
    fn positions_fall_into_the_right_constellation() {
        for (object, ra, dec, expected) in [
            ("M 31", 10.6847, 41.2688, "And"),
            ("M 42", 83.8221, -5.3911, "Ori"),
            ("M 45", 56.75, 24.12, "Tau"),
            ("NGC 7000", 314.75, 44.37, "Cyg"),
            ("Polaris", 37.9546, 89.2641, "UMi"),
            ("M 13", 250.4235, 36.4613, "Her"),
            ("Sigma Octantis", 317.1954, -88.9565, "Oct"),
            ("IC 1805", 38.2, 61.45, "Cas"),
            ("NGC 4244", 184.3736, 37.8071, "CVn"),
            ("Himmelssüdpol", 0.0, -90.0, "Oct"),
            ("Frühlingspunkt", 0.0, 0.0, "Psc"),
        ] {
            assert_eq!(constellation_at(ra, dec).abbreviation, expected, "{object}");
        }
        assert_eq!(ZONES.get().map(Vec::len), Some(357));
    }

    #[test]
    fn constellation_at_checked_rejects_invalid_coordinates() {
        assert_eq!(constellation_at_checked(10.6847, 41.2688).map(|c| c.abbreviation), Some("And"));
        assert_eq!(constellation_at_checked(0.0, 90.0).map(|c| c.abbreviation), Some("UMi"));
        assert_eq!(constellation_at_checked(0.0, -90.0).map(|c| c.abbreviation), Some("Oct"));
        for (ra, dec) in [
            (0.0, 95.0),
            (0.0, -120.0),
            (f64::NAN, 0.0),
            (0.0, f64::NAN),
            (f64::NAN, f64::NAN),
            (f64::INFINITY, 0.0),
            (f64::NEG_INFINITY, 0.0),
            (0.0, f64::INFINITY),
            (0.0, f64::NEG_INFINITY),
            (f64::INFINITY, f64::NEG_INFINITY),
        ] {
            assert_eq!(constellation_at_checked(ra, dec), None, "({ra}, {dec})");
        }
    }
}
