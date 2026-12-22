//! Orte nach Namen finden: ein grober Anfang für einen neuen Standort.
//!
//! Die Liste steckt im Programm (GeoNames, CC BY 4.0, gebaut mit `werkzeuge/orte-bauen.py`). So erfährt niemand, welchen Ort
//! jemand sucht, und die Suche geht auch ohne Internet.

use flate2::read::GzDecoder;
use std::io::Read;
use std::sync::OnceLock;

static PACKED: &[u8] = include_bytes!("../data/orte.txt.gz");
static ALL: OnceLock<Towns> = OnceLock::new();

/// Ein Ort. `id` gilt nur für diese Fassung der Liste, nicht dauerhaft speichern.
#[derive(Debug, Clone, PartialEq)]
pub struct Town {
    pub id: usize,
    pub name: String,
    pub country: String,
    /// Bundesland, Kanton oder Ähnliches, manchmal leer.
    pub region: String,
    pub latitude: f64,
    pub longitude: f64,
}

/// Orte zu einer Eingabe wie „Fulda“, „muenchen“ oder „Neustadt, Bayern“, die besten zuerst: genaue Treffer, dann
/// Anfänge, dann Wörter mittendrin. Darin kommen Deutschland, Österreich und die Schweiz zuerst und große Orte vor
/// kleinen. Unter zwei Buchstaben bleibt die Liste leer.
pub fn search(query: &str, limit: usize) -> Vec<Town> {
    all().search(query, limit)
}

pub fn town(id: usize) -> Option<Town> {
    all().town(id)
}

/// Der nächste Ort der Liste, für grobe Fragen wie „In welchem Land liegt das?“.
pub fn nearest(latitude: f64, longitude: f64) -> Option<Town> {
    all().nearest(latitude, longitude)
}

fn all() -> &'static Towns {
    ALL.get_or_init(|| {
        let mut text = String::new();
        // Die Datei steckt im Programm und ist durch einen Test geprüft.
        match GzDecoder::new(PACKED).read_to_string(&mut text) {
            Ok(_) => Towns::new(text),
            Err(error) => {
                eprintln!("Ortsliste nicht lesbar: {error}");
                Towns::new(String::new())
            }
        }
    })
}

/// Zeilen nach Einwohnern absteigend: Name, weitere Namen (`;`), Land, Region, Breite, Länge, durch Tabulatoren getrennt.
struct Towns {
    text: String,
    /// Anfang und Ende jeder Zeile in `text`.
    lines: Vec<(u32, u32)>,
    /// Breite und Länge je Zeile, erst beim ersten `nearest` gelesen.
    positions: OnceLock<Vec<(f32, f32)>>,
}

/// Besser zuerst, damit `min` den besten Treffer nimmt.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Match {
    Exact,
    Start,
    WordStart,
}

impl Towns {
    fn new(text: String) -> Towns {
        let mut lines = Vec::new();
        let mut start = 0;
        for line in text.split_inclusive('\n') {
            let end = start + line.trim_end().len();
            if let (Ok(from), Ok(to)) = (u32::try_from(start), u32::try_from(end)) {
                lines.push((from, to));
            }
            start += line.len();
        }
        Towns { text, lines, positions: OnceLock::new() }
    }

    fn line(&self, id: usize) -> Option<&str> {
        let &(start, end) = self.lines.get(id)?;
        self.text.get(start as usize..end as usize)
    }

    fn town(&self, id: usize) -> Option<Town> {
        let mut fields = self.line(id)?.split('\t');
        let (name, _, country, region) = (fields.next()?, fields.next()?, fields.next()?, fields.next()?);
        Some(Town {
            id,
            name: name.to_owned(),
            country: country.to_owned(),
            region: region.to_owned(),
            latitude: fields.next()?.parse().ok()?,
            longitude: fields.next()?.parse().ok()?,
        })
    }

    fn nearest(&self, latitude: f64, longitude: f64) -> Option<Town> {
        let positions = self.positions.get_or_init(|| {
            let position = |id| {
                let mut fields = self.line(id)?.rsplit('\t');
                let longitude = fields.next()?.parse().ok()?;
                Some((fields.next()?.parse().ok()?, longitude))
            };
            (0..self.lines.len()).map(|id| position(id).unwrap_or((f32::NAN, f32::NAN))).collect()
        });
        let shrink = latitude.to_radians().cos();
        let distance = |&(lat, lon): &(f32, f32)| {
            // Über die Datumsgrenze hinweg: 179° und -179° liegen 2° auseinander.
            let across = (f64::from(lon) - longitude + 540.0).rem_euclid(360.0) - 180.0;
            (f64::from(lat) - latitude).powi(2) + (across * shrink).powi(2)
        };
        let nearest = positions
            .iter()
            .enumerate()
            .map(|(id, position)| (distance(position), id))
            .filter(|(distance, _)| distance.is_finite())
            .min_by(|a, b| a.0.total_cmp(&b.0));
        self.town(nearest?.1)
    }

    fn search(&self, query: &str, limit: usize) -> Vec<Town> {
        let (name, area) = query.split_once(',').unwrap_or((query, ""));
        let (name, area) = (Folded::new(name), Folded::new(area));
        if name.long.chars().count() < 2 {
            return Vec::new();
        }
        let mut found: Vec<((u8, bool), usize)> = Vec::new();
        for id in 0..self.lines.len() {
            let Some(line) = self.line(id) else { continue };
            let mut fields = line.split('\t');
            let (Some(first), Some(others), Some(country), Some(region)) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            let best = std::iter::once((first, false))
                .chain(others.split(';').filter(|other| !other.is_empty()).map(|other| (other, true)))
                .filter_map(|(candidate, other)| Some(rank(name.matches(candidate)?, other)))
                .min();
            let Some(best) = best else { continue };
            if !area.long.is_empty() && area.matches(country).is_none() && area.matches(region).is_none() {
                continue;
            }
            // Die App ist deutsch, wer „Neustadt“ sucht, meint kaum Baia Mare in Rumänien.
            found.push(((best, !matches!(country, "Deutschland" | "Österreich" | "Schweiz")), id));
        }
        // Stabil: Innerhalb einer Stufe bleibt die Reihenfolge nach Einwohnern.
        found.sort_by_key(|&(quality, _)| quality);
        found.into_iter().take(limit).filter_map(|(_, id)| self.town(id)).collect()
    }
}

/// Kleinere Zahl zuerst. `other`: Treffer in einem weiteren Namen statt im angezeigten („Milano“ für Mailand).
fn rank(quality: Match, other: bool) -> u8 {
    match (quality, other) {
        (Match::Exact, false) => 0,
        (Match::Exact, true) | (Match::Start, false) => 1,
        (Match::Start, true) => 2,
        (Match::WordStart, false) => 3,
        (Match::WordStart, true) => 4,
    }
}

/// Eingabe in beiden Schreibweisen: „München“ findet man als `muenchen` und als `munchen`.
struct Folded {
    long: String,
    /// `None`: Wer den Umlaut selbst tippt, meint ihn auch so.
    short: Option<String>,
}

impl Folded {
    fn new(text: &str) -> Folded {
        let (long, short) = (fold(text, true), fold(text, false));
        Folded { short: (long == short).then_some(short), long }
    }

    fn matches(&self, candidate: &str) -> Option<Match> {
        let one = |long: bool, wanted: &str| {
            let text = fold(candidate, long);
            if text == wanted {
                Some(Match::Exact)
            } else if text.starts_with(wanted) {
                Some(Match::Start)
            } else {
                text.match_indices(wanted)
                    .any(|(at, _)| text[..at].ends_with(' '))
                    .then_some(Match::WordStart)
            }
        };
        let long = one(true, &self.long);
        match &self.short {
            // Ohne Sonderzeichen sind beide Schreibweisen gleich.
            Some(short) if !candidate.is_ascii() => long.into_iter().chain(one(false, short)).min(),
            _ => long,
        }
    }
}

/// Kleinbuchstaben ohne Akzente, alles andere als Buchstaben und Ziffern wird zu einem Leerzeichen.
fn fold(text: &str, long: bool) -> String {
    let mut out = String::with_capacity(text.len() + 4);
    for char in text.chars().flat_map(char::to_lowercase) {
        let plain = match char {
            'ä' | 'æ' if long => "ae",
            'ö' | 'ø' | 'œ' if long => "oe",
            'ü' if long => "ue",
            'ß' => "ss",
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' | 'æ' => "a",
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
            'ď' | 'đ' | 'ð' => "d",
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
            'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
            'ķ' => "k",
            'ĺ' | 'ļ' | 'ľ' | 'ł' => "l",
            'ñ' | 'ń' | 'ņ' | 'ň' => "n",
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' | 'œ' => "o",
            'ŕ' | 'ř' => "r",
            'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => "s",
            'ţ' | 'ť' | 'ț' => "t",
            'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
            'ý' | 'ÿ' => "y",
            'ź' | 'ż' | 'ž' => "z",
            // `İ` wird klein zu `i` mit losem Punkt.
            '\u{300}'..='\u{36f}' => "",
            other if other.is_alphanumeric() => {
                out.push(other);
                continue;
            }
            _ => {
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
                continue;
            }
        };
        out.push_str(plain);
    }
    out.truncate(out.trim_end().len());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(query: &str) -> Vec<String> {
        search(query, 5).into_iter().map(|town| format!("{}, {}, {}", town.name, town.region, town.country)).collect()
    }

    #[test]
    fn the_whole_list_is_readable() {
        let all = all();
        assert!(all.lines.len() > 100_000, "{}", all.lines.len());
        for id in 0..all.lines.len() {
            let town = all.town(id).unwrap_or_else(|| panic!("Zeile {id}: {:?}", all.line(id)));
            assert!(!town.name.is_empty() && !town.country.is_empty(), "{town:?}");
            assert!(town.latitude.abs() <= 90.0 && town.longitude.abs() <= 180.0, "{town:?}");
        }
    }

    #[test]
    fn umlauts_work_in_every_spelling() {
        for query in ["München", "muenchen", "munchen", "MÜNCHEN ", "Munich"] {
            assert_eq!(names(query)[0], "München, Bayern, Deutschland", "{query}");
        }
        assert_eq!(names("Mailand")[0], names("Milano")[0]);
        assert_eq!(names("san pedro de ata")[0], "San Pedro de Atacama, Antofagasta, Chile");
    }

    #[test]
    fn exact_names_win_over_big_towns_with_the_same_start() {
        let found = names("Essen");
        assert_eq!(found[0], "Essen, Nordrhein-Westfalen, Deutschland");
        assert!(search("Fulda", 1)[0].latitude > 50.0);
        assert!(names("Neustadt").iter().all(|name| name.starts_with("Neustadt")), "{:?}", names("Neustadt"));
        assert!(names("mü").iter().all(|name| name.starts_with("Mü")), "{:?}", names("mü"));
    }

    #[test]
    fn a_region_or_country_narrows_the_search() {
        for query in ["Neustadt, Bayern", "neustadt,bay"] {
            let found = search(query, 5);
            assert!(!found.is_empty() && found.iter().all(|town| town.region == "Bayern"), "{found:?}");
        }
        assert!(search("Neustadt, Österreich", 5).iter().all(|town| town.country == "Österreich"));
    }

    #[test]
    fn the_nearest_town_tells_the_country() {
        let country = |latitude, longitude| nearest(latitude, longitude).map(|town| town.country);
        assert_eq!(nearest(50.551, 9.676).map(|town| town.name).as_deref(), Some("Fulda"));
        assert_eq!(country(48.14, 11.58).as_deref(), Some("Deutschland"));
        assert_eq!(country(50.09, 14.42).as_deref(), Some("Tschechien"));
        assert_eq!(country(28.76, -17.88).as_deref(), Some("Spanien"));
        assert_eq!(nearest(f64::NAN, 0.0), None);
        // Fidschi liegt beiderseits der Datumsgrenze.
        assert_eq!(nearest(-17.0, 179.99), nearest(-17.0, -180.01));
    }

    #[test]
    fn short_or_unknown_input_finds_nothing() {
        for query in ["", " ", "a", ",", "Xyzzyburg", "50.1, 10.2"] {
            assert!(search(query, 5).is_empty(), "{query}");
        }
        assert_eq!(town(usize::MAX), None);
        let one = &search("Fulda", 1)[0];
        assert_eq!(town(one.id).as_ref(), Some(one));
    }
}
