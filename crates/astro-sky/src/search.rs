//! Suche für das Observatorium: springt zu Deep-Sky-Objekten, benannten Sternen und Sternbildern.
//!
//! Eigene Fotos sucht die Oberfläche selbst, sie hat die Projektliste schon.

use crate::catalog::ObjectSummary;
use crate::wcs::{separation_deg, wrap_degrees};
use crate::{Catalog, figures, names};
use seiza::star_ids::{NamedStar, StarNameKind};
use serde::Serialize;
use std::cmp::Ordering;
use std::collections::HashSet;
use std::sync::OnceLock;

const MIN_CONTAINS_CHARS: usize = 3;
const CONSTELLATION_MIN_FOV_DEG: f64 = 20.0;
const CONSTELLATION_MAX_FOV_DEG: f64 = 90.0;
const OBJECT_MIN_FOV_DEG: f64 = 0.5;
const OBJECT_MAX_FOV_DEG: f64 = 30.0;
const OBJECT_DEFAULT_FOV_DEG: f64 = 1.0;
const STAR_FOV_DEG: f64 = 3.0;
const STAR_SUPPRESS_DEG: f64 = 1.0 / 60.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HitKind {
    /// Deep-Sky-Objekt aus dem Katalog.
    Object,
    /// Benannter Stern.
    Star,
    /// Eines der 88 Sternbilder.
    Constellation,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub kind: HitKind,
    /// Erste Zeile, z. B. „Pelikannebel“, „Vega“, „Schwan“.
    pub label: String,
    /// Zweite Zeile, z. B. „IC 5070 · Emissionsnebel · Schwan“, „Stern · 0,0 mag · Leier“, „Sternbild · Cygnus“.
    pub detail: String,
    /// Ziel in Grad (ICRS), RA in 0..360.
    pub ra: f64,
    pub dec: f64,
    /// Bildfeld in Grad, in dem das Ziel gut zu sehen ist.
    pub fov_deg: f64,
    /// Katalogkennung wie `openngc:IC5070` bei Objekten, sonst `None`.
    pub object_id: Option<String>,
}

impl Catalog {
    /// Bis zu `limit` Treffer zu einer Eingabe wie „Pelikan“, „ngc 7000“, „M31“, „Vega“ oder „Schwan“, beste zuerst,
    /// ohne Doppelte. Leere Eingabe oder `limit == 0`: leere Liste. Fehler der Kataloge führen zu weniger Treffern,
    /// nie zu Panik. Muss mit den echten Katalogen unter 50 ms bleiben.
    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchHit> {
        let trimmed = query.trim();
        if trimmed.is_empty() || limit == 0 {
            return Vec::new();
        }
        let query_norm = normalize_text(trimmed);
        let allow_contains = query_norm.chars().count() >= MIN_CONTAINS_CHARS;
        let mut candidates: Vec<Candidate> = Vec::new();

        // Stufe 0: genaue Bezeichnung im Objektkatalog.
        if let Ok(matches) = self.objects.lookup_name(trimmed) {
            for matched in matches {
                if let Some(candidate) = object_candidate(0, self.summarize(&matched.object)) {
                    candidates.push(candidate);
                }
            }
        }

        // Stufen 1, 2 und 4: deutsche Objektnamen (aufgelöst über Catalog::resolve) und Sternbilder.
        if !query_norm.is_empty() {
            for entry in german_objects() {
                let tier = if entry.name_norm == query_norm {
                    Some(1)
                } else if entry.name_norm.starts_with(&query_norm) {
                    Some(2)
                } else if allow_contains && entry.name_norm.contains(&query_norm) {
                    Some(4)
                } else {
                    None
                };
                if let Some(tier) = tier
                    && let Some(summary) = self.resolve(entry.code)
                    && let Some(candidate) = object_candidate(tier, summary)
                {
                    candidates.push(candidate);
                }
            }

            for entry in constellation_index() {
                let tier = match entry.match_rank(&query_norm, allow_contains) {
                    Some(0) => Some(1),
                    Some(1) => Some(2),
                    Some(2) => Some(4),
                    _ => None,
                };
                if let Some(tier) = tier {
                    candidates.push(constellation_candidate(tier, entry));
                }
            }
        }

        // Stufe 1: genauer Stern-Eigenname.
        if let Some(stars) = &self.stars
            && let Ok(matches) = stars.lookup_name(trimmed)
        {
            for star in &matches {
                if let Some(candidate) = star_candidate(1, star) {
                    candidates.push(candidate);
                }
            }
        }

        // Stufe 3: Präfixsuche von seiza für Objekte und Stern-Eigennamen.
        let object_prefix_limit = limit.saturating_mul(3);
        if let Ok(matches) = self.objects.search_names(trimmed, object_prefix_limit) {
            for matched in matches {
                if let Some(candidate) = object_candidate(3, self.summarize(&matched.object)) {
                    candidates.push(candidate);
                }
            }
        }
        if let Some(stars) = &self.stars {
            // Das Sternverzeichnis mischt Eigennamen mit Bayer-, GCVS- und WDS-Einträgen, daher mehr vorlesen.
            let star_prefix_limit = limit.saturating_mul(32).clamp(512, 4_096);
            if let Ok(matches) = stars.search_names(trimmed, star_prefix_limit) {
                for star in &matches {
                    if let Some(candidate) = star_candidate(3, star) {
                        candidates.push(candidate);
                    }
                }
            }
        }

        // Enthält objects.bin denselben Stern wie das Sternverzeichnis (z. B. Vega), gewinnt der Sterntreffer.
        let star_anchors: Vec<(String, f64, f64)> = candidates
            .iter()
            .filter(|candidate| candidate.hit.kind == HitKind::Star)
            .map(|candidate| (normalize_text(&candidate.hit.label), candidate.hit.ra, candidate.hit.dec))
            .collect();
        if !star_anchors.is_empty() {
            candidates.retain(|candidate| {
                if !candidate.is_star_object {
                    return true;
                }
                let label_norm = normalize_text(&candidate.hit.label);
                !star_anchors.iter().any(|(star_name, star_ra, star_dec)| {
                    *star_name == label_norm
                        || ((star_dec - candidate.hit.dec).abs() <= STAR_SUPPRESS_DEG
                            && separation_deg((*star_ra, *star_dec), (candidate.hit.ra, candidate.hit.dec))
                                <= STAR_SUPPRESS_DEG)
                })
            });
        }

        candidates.sort_by(compare_candidates);

        let mut seen: HashSet<DedupKey> = HashSet::with_capacity(candidates.len());
        let mut hits: Vec<SearchHit> = Vec::with_capacity(limit.min(candidates.len()));
        for candidate in candidates {
            if seen.insert(candidate.dedup_key) {
                hits.push(candidate.hit);
                if hits.len() == limit {
                    break;
                }
            }
        }
        hits
    }
}

/// Nur Sternbilder, geht ohne Katalogdateien: deutscher oder lateinischer Name oder IAU-Abkürzung, Groß- und
/// Kleinschreibung egal, Umlaute auch als ae/oe/ue. Ziel ist die erste Namensposition der Sternbildfigur.
pub fn search_constellations(query: &str, limit: usize) -> Vec<SearchHit> {
    if limit == 0 {
        return Vec::new();
    }
    let query_norm = normalize_text(query);
    if query_norm.is_empty() {
        return Vec::new();
    }
    let allow_contains = query_norm.chars().count() >= MIN_CONTAINS_CHARS;
    let mut matches: Vec<(u8, &ConstellationEntry)> = constellation_index()
        .iter()
        .filter_map(|entry| entry.match_rank(&query_norm, allow_contains).map(|rank| (rank, entry)))
        .collect();
    matches.sort_by(|(rank_a, a), (rank_b, b)| {
        rank_a
            .cmp(rank_b)
            .then_with(|| a.german_sort.cmp(&b.german_sort))
            .then_with(|| a.german.cmp(b.german))
    });
    matches.truncate(limit);
    matches.into_iter().map(|(_, entry)| entry.to_hit()).collect()
}

struct ConstellationEntry {
    abbreviation: &'static str,
    german: &'static str,
    latin: &'static str,
    german_norm: String,
    latin_norm: String,
    abbr_norm: String,
    german_sort: String,
    ra: f64,
    dec: f64,
    fov_deg: f64,
}

impl ConstellationEntry {
    fn match_rank(&self, query_norm: &str, allow_contains: bool) -> Option<u8> {
        if self.german_norm == query_norm
            || self.latin_norm == query_norm
            || self.abbr_norm == query_norm
        {
            Some(0)
        } else if self.german_norm.starts_with(query_norm)
            || self.latin_norm.starts_with(query_norm)
            || self.abbr_norm.starts_with(query_norm)
        {
            Some(1)
        } else if allow_contains
            && (self.german_norm.contains(query_norm) || self.latin_norm.contains(query_norm))
        {
            Some(2)
        } else {
            None
        }
    }

    fn to_hit(&self) -> SearchHit {
        SearchHit {
            kind: HitKind::Constellation,
            label: self.german.to_owned(),
            detail: format!("Sternbild · {}", self.latin),
            ra: self.ra,
            dec: self.dec,
            fov_deg: self.fov_deg,
            object_id: None,
        }
    }
}

struct GermanObjectEntry {
    code: &'static str,
    name_norm: String,
}

static CONSTELLATION_INDEX: OnceLock<Vec<ConstellationEntry>> = OnceLock::new();
static GERMAN_OBJECTS: OnceLock<Vec<GermanObjectEntry>> = OnceLock::new();

fn constellation_index() -> &'static [ConstellationEntry] {
    CONSTELLATION_INDEX.get_or_init(build_constellation_index).as_slice()
}

fn build_constellation_index() -> Vec<ConstellationEntry> {
    figures::constellation_figures()
        .iter()
        .filter_map(|figure| {
            let &[ra, dec] = figure.labels.first()?;
            let max_sep = figure
                .lines
                .iter()
                .flatten()
                .map(|&[p_ra, p_dec]| separation_deg((ra, dec), (p_ra, p_dec)))
                .filter(|distance| distance.is_finite())
                .fold(0.0_f64, f64::max);
            let fov_deg = (max_sep * 2.0).clamp(CONSTELLATION_MIN_FOV_DEG, CONSTELLATION_MAX_FOV_DEG);
            Some(ConstellationEntry {
                abbreviation: figure.abbreviation,
                german: figure.german,
                latin: figure.latin,
                german_norm: normalize_text(figure.german),
                latin_norm: normalize_text(figure.latin),
                abbr_norm: normalize_text(figure.abbreviation),
                german_sort: german_sort_key(figure.german),
                ra,
                dec,
                fov_deg,
            })
        })
        .collect()
}

fn german_objects() -> &'static [GermanObjectEntry] {
    GERMAN_OBJECTS.get_or_init(build_german_objects).as_slice()
}

fn build_german_objects() -> Vec<GermanObjectEntry> {
    let mut entries: Vec<GermanObjectEntry> = names::german_names()
        .map(|(code, name)| GermanObjectEntry { code, name_norm: normalize_text(name) })
        .filter(|entry| !entry.name_norm.is_empty())
        .collect();
    entries.sort_by(|a, b| a.name_norm.cmp(&b.name_norm).then_with(|| a.code.cmp(b.code)));
    entries
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum DedupKey {
    ObjectId(String),
    ObjectCode(String),
    Star(String),
    Constellation(&'static str),
}

struct Candidate {
    tier: u8,
    is_messier: bool,
    has_german_name: bool,
    magnitude: Option<f32>,
    sort_label: String,
    is_star_object: bool,
    star_catalog_rank: u8,
    dedup_key: DedupKey,
    hit: SearchHit,
}

fn compare_candidates(a: &Candidate, b: &Candidate) -> Ordering {
    a.tier
        .cmp(&b.tier)
        .then_with(|| b.is_messier.cmp(&a.is_messier))
        .then_with(|| b.has_german_name.cmp(&a.has_german_name))
        .then_with(|| {
            a.magnitude
                .unwrap_or(f32::INFINITY)
                .total_cmp(&b.magnitude.unwrap_or(f32::INFINITY))
        })
        .then_with(|| a.sort_label.cmp(&b.sort_label))
        .then_with(|| a.hit.label.cmp(&b.hit.label))
        .then_with(|| a.star_catalog_rank.cmp(&b.star_catalog_rank))
        .then_with(|| a.hit.detail.cmp(&b.hit.detail))
        .then_with(|| a.hit.object_id.cmp(&b.hit.object_id))
}

fn object_candidate(tier: u8, summary: ObjectSummary) -> Option<Candidate> {
    if !summary.ra.is_finite() || !(-90.0..=90.0).contains(&summary.dec) {
        return None;
    }
    let is_messier = std::iter::once(summary.code.as_str())
        .chain(summary.aliases.iter().map(String::as_str))
        .any(is_messier_code);
    let has_german_name = names::german_name_for(
        std::iter::once(summary.code.as_str()).chain(summary.aliases.iter().map(String::as_str)),
    )
    .is_some();
    let (label, label_is_code) = match summary.name {
        Some(name) if !name.is_empty() => {
            let same = name == summary.code;
            (name, same)
        }
        _ => (summary.code.clone(), true),
    };
    let mut detail_parts: Vec<&str> = Vec::with_capacity(3);
    if !label_is_code && !summary.code.is_empty() {
        detail_parts.push(&summary.code);
    }
    if !summary.kind_label.is_empty() {
        detail_parts.push(summary.kind_label);
    }
    if !summary.constellation.is_empty() {
        detail_parts.push(summary.constellation);
    }
    let detail = detail_parts.join(" · ");
    let fov_deg = object_fov_deg(summary.size_arcmin.map(|(major, _)| major));
    let magnitude = summary.magnitude.filter(|mag| mag.is_finite());
    let is_star_object = matches!(summary.kind, "star" | "double-star");
    let dedup_key = if !summary.id.is_empty() {
        DedupKey::ObjectId(summary.id.clone())
    } else {
        DedupKey::ObjectCode(normalize_text(&summary.code))
    };
    let object_id = (!summary.id.is_empty()).then_some(summary.id);
    let sort_label = german_sort_key(&label);

    Some(Candidate {
        tier,
        is_messier,
        has_german_name,
        magnitude,
        sort_label,
        is_star_object,
        star_catalog_rank: u8::MAX,
        dedup_key,
        hit: SearchHit {
            kind: HitKind::Object,
            label,
            detail,
            ra: wrap_degrees(summary.ra),
            dec: summary.dec,
            fov_deg,
            object_id,
        },
    })
}

fn star_candidate(tier: u8, star: &NamedStar<'_>) -> Option<Candidate> {
    if !star.ra.is_finite() || !(-90.0..=90.0).contains(&star.dec) {
        return None;
    }
    let label = proper_star_name(star)?;
    let ra = wrap_degrees(star.ra);
    let dec = star.dec;
    let magnitude = star.mag.filter(|mag| mag.is_finite());
    let constellation = names::constellation_at_checked(ra, dec).map(|entry| entry.german);
    let detail = format_star_detail(magnitude, constellation);
    let dedup_key = DedupKey::Star(normalize_text(&label));
    let sort_label = german_sort_key(&label);

    Some(Candidate {
        tier,
        is_messier: false,
        has_german_name: false,
        magnitude,
        sort_label,
        is_star_object: false,
        star_catalog_rank: star.catalog as u8,
        dedup_key,
        hit: SearchHit {
            kind: HitKind::Star,
            label,
            detail,
            ra,
            dec,
            fov_deg: STAR_FOV_DEG,
            object_id: None,
        },
    })
}

fn constellation_candidate(tier: u8, entry: &ConstellationEntry) -> Candidate {
    Candidate {
        tier,
        is_messier: false,
        has_german_name: false,
        magnitude: None,
        sort_label: entry.german_sort.clone(),
        is_star_object: false,
        star_catalog_rank: u8::MAX,
        dedup_key: DedupKey::Constellation(entry.abbreviation),
        hit: entry.to_hit(),
    }
}

fn proper_star_name(star: &NamedStar<'_>) -> Option<String> {
    if star.kind != StarNameKind::ProperName {
        return None;
    }
    let tokens: Vec<&str> = star.designation.split_whitespace().collect();
    if tokens.is_empty() {
        return None;
    }
    Some(tokens.join(" "))
}

fn object_fov_deg(major_arcmin: Option<f32>) -> f64 {
    match major_arcmin.map(f64::from).filter(|major| major.is_finite() && *major > 0.0) {
        Some(major) => (major / 60.0 * 3.0).clamp(OBJECT_MIN_FOV_DEG, OBJECT_MAX_FOV_DEG),
        None => OBJECT_DEFAULT_FOV_DEG,
    }
}

fn format_star_detail(magnitude: Option<f32>, constellation: Option<&str>) -> String {
    let mut out = String::from("Stern");
    if let Some(mag) = magnitude {
        out.push_str(" · ");
        out.push_str(&format_magnitude(mag));
    }
    if let Some(name) = constellation
        && !name.is_empty()
    {
        out.push_str(" · ");
        out.push_str(name);
    }
    out
}

fn format_magnitude(mag: f32) -> String {
    // Erst auf Zehntel runden, damit Werte wie -0,04 als „0,0“ und nicht „−0,0“ erscheinen.
    let tenths = (f64::from(mag) * 10.0).round();
    if tenths == 0.0 {
        return String::from("0,0 mag");
    }
    let value = format!("{:.1}", tenths.abs() / 10.0).replace('.', ",");
    if tenths < 0.0 {
        format!("\u{2212}{value} mag")
    } else {
        format!("{value} mag")
    }
}

fn is_messier_code(code: &str) -> bool {
    let s = code.trim();
    let Some(rest) = strip_ascii_prefix(s, "Messier").or_else(|| strip_ascii_prefix(s, "M")) else {
        return false;
    };
    let trimmed = rest.trim_start();
    let body = trimmed.strip_prefix(['-', '\u{2212}']).map_or(trimmed, str::trim_start);
    if body.is_empty() || !body.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    body.parse::<u32>().ok().is_some_and(|n| (1..=110).contains(&n))
}

fn strip_ascii_prefix<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then(|| &s[prefix.len()..])
}

fn normalize_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_whitespace()
            || matches!(ch, '-' | '\u{2212}' | '\u{2013}' | '.' | '\'' | '\u{2019}' | '\u{2018}')
        {
            continue;
        }
        push_german_lower(&mut out, ch);
    }
    out
}

fn german_sort_key(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        push_german_lower(&mut out, ch);
    }
    out
}

fn push_german_lower(out: &mut String, ch: char) {
    match ch {
        'ä' | 'Ä' => out.push_str("ae"),
        'ö' | 'Ö' => out.push_str("oe"),
        'ü' | 'Ü' => out.push_str("ue"),
        'ß' | 'ẞ' => out.push_str("ss"),
        _ => out.extend(ch.to_lowercase()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seiza::objects::{ObjectCatalog, ObjectKind, ObjectMetadata, SkyObject};
    use seiza::star_ids::{StarIdentifierCatalogBuilder, StarNameCatalog};
    use tempfile::TempDir;

    struct TestCatalog {
        // Katalog vor dem Temp-Ordner freigeben, damit Windows die gemappten Dateien löschen kann.
        catalog: Catalog,
        _dir: TempDir,
    }

    fn build_test_catalog(
        objects: Vec<SkyObject>,
        stars: Option<StarIdentifierCatalogBuilder>,
    ) -> TestCatalog {
        let dir = tempfile::tempdir().expect("Temp-Ordner anlegen");
        ObjectCatalog::new(objects)
            .write_to(&dir.path().join("objects.bin"))
            .expect("Test-Objektkatalog schreiben");
        if let Some(builder) = stars {
            builder
                .write_to(&dir.path().join("stars-lite-tycho2.ids.bin"))
                .expect("Test-Sternkatalog schreiben");
        }
        let catalog = Catalog::open(dir.path()).expect("Test-Katalog öffnen");
        TestCatalog { catalog, _dir: dir }
    }

    fn sample_objects() -> Vec<SkyObject> {
        vec![
            SkyObject {
                kind: ObjectKind::HiiRegion,
                ra: 312.75,
                dec: 44.37,
                mag: Some(8.0),
                major_arcmin: Some(60.0),
                minor_arcmin: Some(50.0),
                position_angle_deg: None,
                name: "IC 5070".into(),
                common_name: "Pelican Nebula".into(),
                metadata: ObjectMetadata {
                    id: "openngc:IC5070".into(),
                    ..ObjectMetadata::default()
                },
            },
            SkyObject {
                kind: ObjectKind::HiiRegion,
                ra: 314.75,
                dec: 44.37,
                mag: Some(4.0),
                major_arcmin: Some(120.0),
                minor_arcmin: Some(100.0),
                position_angle_deg: None,
                name: "NGC 7000".into(),
                common_name: "North America Nebula".into(),
                metadata: ObjectMetadata {
                    id: "openngc:NGC7000".into(),
                    ..ObjectMetadata::default()
                },
            },
            SkyObject {
                kind: ObjectKind::Galaxy,
                ra: 10.6847,
                dec: 41.2688,
                mag: Some(3.44),
                major_arcmin: Some(178.0),
                minor_arcmin: Some(70.0),
                position_angle_deg: Some(35.0),
                name: "M 31".into(),
                common_name: "Andromeda Galaxy".into(),
                metadata: ObjectMetadata {
                    id: "openngc:NGC224".into(),
                    aliases: vec!["NGC 224".into()],
                    ..ObjectMetadata::default()
                },
            },
            SkyObject {
                kind: ObjectKind::HiiRegion,
                ra: 324.75,
                dec: 57.50,
                mag: None,
                major_arcmin: Some(900.0),
                minor_arcmin: None,
                position_angle_deg: None,
                name: "IC 1396".into(),
                common_name: String::new(),
                metadata: ObjectMetadata {
                    id: "openngc:IC1396".into(),
                    aliases: vec!["IC 1396A".into()],
                    ..ObjectMetadata::default()
                },
            },
            SkyObject {
                kind: ObjectKind::Galaxy,
                ra: 339.267,
                dec: 34.416,
                mag: Some(9.5),
                major_arcmin: Some(2.0),
                minor_arcmin: Some(1.0),
                position_angle_deg: None,
                name: "NGC 7331".into(),
                common_name: String::new(),
                metadata: ObjectMetadata {
                    id: "openngc:NGC7331".into(),
                    ..ObjectMetadata::default()
                },
            },
            SkyObject {
                kind: ObjectKind::PlanetaryNebula,
                ra: 283.396,
                dec: 33.029,
                mag: None,
                major_arcmin: None,
                minor_arcmin: None,
                position_angle_deg: None,
                name: "NGC 6720".into(),
                common_name: String::new(),
                metadata: ObjectMetadata {
                    id: "openngc:NGC6720".into(),
                    ..ObjectMetadata::default()
                },
            },
        ]
    }

    #[test]
    fn constellation_search_covers_german_latin_abbreviation_and_umlauts() {
        for query in ["Schwan", "schwan", "Cygnus", "CYG"] {
            let hits = search_constellations(query, 5);
            assert!(!hits.is_empty(), "{query}");
            assert_eq!(hits[0].kind, HitKind::Constellation, "{query}");
            assert_eq!(hits[0].label, "Schwan", "{query}");
            assert_eq!(hits[0].detail, "Sternbild · Cygnus", "{query}");
            assert_eq!(hits[0].object_id, None, "{query}");
            assert!((20.0..=90.0).contains(&hits[0].fov_deg), "{query}: {}", hits[0].fov_deg);
            assert!((0.0..360.0).contains(&hits[0].ra));
            assert!((-90.0..=90.0).contains(&hits[0].dec));
        }

        for query in ["Großer Bär", "grosser baer", "GrosserBaer"] {
            let hits = search_constellations(query, 5);
            assert!(!hits.is_empty(), "{query}");
            assert_eq!(hits[0].label, "Großer Bär", "{query}");
            assert_eq!(hits[0].detail, "Sternbild · Ursa Major", "{query}");
        }

        let ori = search_constellations("Ori", 5);
        assert!(!ori.is_empty());
        assert_eq!(ori[0].label, "Orion");
        assert_eq!(ori[0].detail, "Sternbild · Orion");

        let baer = search_constellations("baer", 10);
        let labels: Vec<&str> = baer.iter().map(|hit| hit.label.as_str()).collect();
        assert!(labels.contains(&"Großer Bär"), "{labels:?}");
        assert!(labels.contains(&"Kleiner Bär"), "{labels:?}");
        // „Bärenhüter“ beginnt mit „baer“ und steht deshalb vor den enthält-Treffern.
        assert_eq!(labels[0], "Bärenhüter");

        // Enthält greift erst ab 3 Zeichen.
        let short = search_constellations("ae", 20);
        assert!(short.is_empty(), "2 Zeichen dürfen keinen enthält-Treffer liefern: {short:?}");

        assert!(search_constellations("", 5).is_empty());
        assert!(search_constellations("   ", 5).is_empty());
        assert!(search_constellations("Schwan", 0).is_empty());
        assert_eq!(search_constellations("baer", 2).len(), 2);
    }

    #[test]
    fn catalog_search_ranks_deduplicates_and_formats_objects() {
        let env = build_test_catalog(sample_objects(), None);
        let catalog = &env.catalog;

        let pelikan = catalog.search("pelikan", 10);
        assert!(!pelikan.is_empty());
        assert_eq!(pelikan[0].kind, HitKind::Object);
        assert_eq!(pelikan[0].label, "Pelikannebel");
        assert_eq!(pelikan[0].detail, "IC 5070 · Emissionsnebel · Schwan");
        assert_eq!(pelikan[0].object_id.as_deref(), Some("openngc:IC5070"));
        assert!((pelikan[0].fov_deg - 3.0).abs() < 1e-9);

        for query in ["NGC 7000", "ngc7000"] {
            let hits = catalog.search(query, 10);
            assert!(!hits.is_empty(), "{query}");
            assert_eq!(hits[0].object_id.as_deref(), Some("openngc:NGC7000"), "{query}");
            assert_eq!(hits[0].label, "Nordamerikanebel", "{query}");
            assert!((hits[0].fov_deg - 6.0).abs() < 1e-9, "{query}: {}", hits[0].fov_deg);
        }

        let m31 = catalog.search("m31", 10);
        assert!(!m31.is_empty());
        assert_eq!(m31[0].label, "Andromedagalaxie");
        assert_eq!(m31[0].object_id.as_deref(), Some("openngc:NGC224"));
        assert!((m31[0].fov_deg - (178.0 / 60.0 * 3.0)).abs() < 1e-6);

        let ngc224 = catalog.search("NGC 224", 10);
        assert!(!ngc224.is_empty());
        assert_eq!(ngc224[0].object_id.as_deref(), Some("openngc:NGC224"));
        assert_eq!(ngc224[0].label, "Andromedagalaxie");

        let andromeda = catalog.search("Andromeda", 10);
        assert!(andromeda.len() >= 2, "{andromeda:?}");
        let top_two: Vec<(HitKind, &str)> =
            andromeda[..2].iter().map(|hit| (hit.kind, hit.label.as_str())).collect();
        assert!(top_two.contains(&(HitKind::Constellation, "Andromeda")), "{top_two:?}");
        assert!(top_two.contains(&(HitKind::Object, "Andromedagalaxie")), "{top_two:?}");

        // IC 1396 hat Alias IC 1396A (beide in objekte_de.csv), darf trotzdem nur einmal erscheinen.
        let nebel = catalog.search("nebel", 20);
        assert_eq!(nebel.len(), 3, "{nebel:?}");
        let mut seen_ids = HashSet::new();
        for hit in &nebel {
            if let Some(id) = &hit.object_id {
                assert!(seen_ids.insert(id.as_str()), "Doppeltes Objekt bei nebel: {id}");
            }
        }
        // Heller zuerst, unbekannte Helligkeit zuletzt.
        assert_eq!(nebel[0].label, "Nordamerikanebel");
        assert_eq!(nebel[1].label, "Pelikannebel");
        assert_eq!(nebel[2].label, "Elefantenrüsselnebel");

        // Objekt ohne deutschen oder englischen Namen: Bezeichnung als label, nicht im detail wiederholt.
        let unnamed = catalog.search("NGC 7331", 5);
        assert_eq!(unnamed.len(), 1);
        assert_eq!(unnamed[0].label, "NGC 7331");
        assert_eq!(unnamed[0].detail, "Galaxie · Pegasus");
        // 2′ -> 0,1°, begrenzt auf 0,5°.
        assert!((unnamed[0].fov_deg - 0.5).abs() < 1e-9);

        // Große Ausdehnung (900′ -> 45°) wird auf 30° begrenzt.
        let huge = catalog.search("IC 1396", 5);
        assert_eq!(huge[0].object_id.as_deref(), Some("openngc:IC1396"));
        assert!((huge[0].fov_deg - 30.0).abs() < 1e-9);

        // Unbekannte Größe ergibt 1°.
        let sizeless = catalog.search("NGC 6720", 5);
        assert_eq!(sizeless[0].object_id.as_deref(), Some("openngc:NGC6720"));
        assert!((sizeless[0].fov_deg - 1.0).abs() < 1e-9);

        assert_eq!(catalog.search("nebel", 2).len(), 2);
        assert!(catalog.search("Vega", 5).is_empty());
        assert!(catalog.search("", 10).is_empty());
        assert!(catalog.search("   ", 10).is_empty());
        assert!(catalog.search("m31", 0).is_empty());
    }

    #[test]
    fn catalog_search_handles_stars_magnitude_formatting_and_star_object_dedup() {
        let mut objects = sample_objects();
        // Simuliert den Stern-Eintrag in objects.bin neben dem Sternverzeichnis.
        objects.push(SkyObject {
            kind: ObjectKind::Star,
            ra: 279.2347,
            dec: 38.7837,
            mag: Some(0.03),
            major_arcmin: None,
            minor_arcmin: None,
            position_angle_deg: None,
            name: "Vega".into(),
            common_name: "Vega".into(),
            metadata: ObjectMetadata {
                id: "curated:Vega".into(),
                ..ObjectMetadata::default()
            },
        });

        let mut stars = StarIdentifierCatalogBuilder::new(2025.5, "test");
        stars
            .add_name(
                StarNameCatalog::IauCatalogOfStarNames,
                StarNameKind::ProperName,
                "Vega",
                "iau-csn:Vega",
                "",
                279.2347,
                38.7837,
                Some(0.03),
            )
            .unwrap();
        stars
            .add_name(
                StarNameCatalog::BrightStarCatalog,
                StarNameKind::BayerFlamsteed,
                "Alp Lyr",
                "bsc:HR7001",
                "",
                279.2347,
                38.7837,
                Some(0.03),
            )
            .unwrap();
        stars
            .add_name(
                StarNameCatalog::IauCatalogOfStarNames,
                StarNameKind::ProperName,
                "Sirius",
                "iau-csn:Sirius",
                "",
                101.287,
                -16.716,
                Some(-1.46),
            )
            .unwrap();
        stars
            .add_name(
                StarNameCatalog::IauCatalogOfStarNames,
                StarNameKind::ProperName,
                "Aladfar",
                "iau-csn:Aladfar",
                "",
                288.439,
                39.146,
                None,
            )
            .unwrap();

        let env = build_test_catalog(objects, Some(stars));
        let catalog = &env.catalog;

        let vega = catalog.search("Vega", 10);
        assert_eq!(vega.len(), 1, "Doppelter Stern-Eintrag aus objects.bin darf nicht bleiben: {vega:?}");
        assert_eq!(vega[0].kind, HitKind::Star);
        assert_eq!(vega[0].label, "Vega");
        assert_eq!(vega[0].detail, "Stern · 0,0 mag · Leier");
        assert!((vega[0].fov_deg - 3.0).abs() < 1e-9);
        assert_eq!(vega[0].object_id, None);

        let sirius = catalog.search("Sirius", 5);
        assert_eq!(sirius[0].kind, HitKind::Star);
        assert_eq!(sirius[0].detail, "Stern · \u{2212}1,5 mag · Großer Hund");

        let sir_prefix = catalog.search("Sir", 5);
        assert_eq!(sir_prefix[0].kind, HitKind::Star);
        assert_eq!(sir_prefix[0].label, "Sirius");

        let aladfar = catalog.search("Aladfar", 5);
        assert_eq!(aladfar[0].kind, HitKind::Star);
        assert_eq!(aladfar[0].detail, "Stern · Leier");

        // Bayer-Bezeichnungen sind keine Eigennamen und werden nicht als Sterntreffer geliefert.
        assert!(catalog.search("Alp Lyr", 5).iter().all(|hit| hit.kind != HitKind::Star));

        // -0,04 rundet auf 0,0 ohne negatives Vorzeichen.
        assert_eq!(format_magnitude(-0.04), "0,0 mag");
        assert_eq!(format_magnitude(-0.05), "\u{2212}0,1 mag");
    }
}
