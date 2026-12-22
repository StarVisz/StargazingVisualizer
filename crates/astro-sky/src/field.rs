//! Alles, was in einem Bildfeld liegt: Objekte mit Umrissen und benannte Sterne.
//!
//! Liefert nur Himmelskoordinaten. Die Umrechnung in Bildpunkte macht die Oberfläche, damit dieselben
//! Daten im Viewer und im Observatorium funktionieren.

use crate::catalog::{Catalog, CatalogError, ObjectSummary};
use crate::names;
use crate::wcs::{Wcs, separation_deg, wrap_degrees};
use seiza::objects::{
    GeometryData, ObjectGeometry, ObjectKind, ObjectQuery, ObjectQueryError, ObjectSort, SkyRegion,
};
use seiza::star_ids::{StarNameCatalog, StarNameKind};
use serde::Serialize;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::io;

/// Vergrößerung des Abfragebereichs um 3 %, damit Objekte direkt am Bildrand nicht fehlen.
const FIELD_MARGIN: f64 = 1.03;
const MAX_OUTLINE_POINTS: usize = 2_000;
const OBJECT_MERGE_DEG: f64 = 1.0 / 60.0;
const STAR_SUPPRESS_DEG: f64 = 1.0 / 60.0;
const STAR_MERGE_DEG: f64 = 2.0 / 3600.0;

/// Obergrenzen für eine Abfrage.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FieldLimits {
    /// Höchstens so viele Objekte, die wichtigsten zuerst.
    pub max_objects: usize,
    /// Höchstens so viele Sterne, die wichtigsten zuerst.
    pub max_stars: usize,
}

impl Default for FieldLimits {
    fn default() -> Self {
        FieldLimits { max_objects: 400, max_stars: 300 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldObject {
    #[serde(flatten)]
    pub summary: ObjectSummary,
    /// Feste Wichtigkeit für die Beschriftung, größer ist wichtiger.
    pub base_score: f32,
    /// Lage der großen Achse in Grad, von Norden über Osten gezählt. `None`, wenn unbekannt.
    pub position_angle: Option<f32>,
    /// Umrisse als geschlossene Linienzüge in (RA, Dec) Grad. Leer, wenn der Katalog keine kennt.
    pub outlines: Vec<Vec<[f64; 2]>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldStar {
    /// Beste Anzeige: Eigenname, sonst Bayer, sonst Flamsteed, sonst HR, sonst HD, sonst die erste Bezeichnung.
    pub name: String,
    /// Alle Bezeichnungen dieses Sterns ohne `name`, in derselben Rangfolge, ohne Doppelte.
    pub designations: Vec<String>,
    /// Bezeichnungen, ausgeschrieben wie die Titel der deutschen Wikipedia, z. B. „Gamma Cygni“ (siehe [`latin_names`]).
    pub latin_names: Vec<String>,
    /// Deutscher Name des Sternbilds an dieser Stelle.
    pub constellation: String,
    pub ra: f64,
    pub dec: f64,
    pub magnitude: Option<f32>,
    /// Feste Wichtigkeit wie bei [`FieldObject::base_score`].
    pub base_score: f32,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Field {
    /// Nach `base_score` absteigend.
    pub objects: Vec<FieldObject>,
    /// Nach `base_score` absteigend.
    pub stars: Vec<FieldStar>,
}

impl Catalog {
    /// Objekte und benannte Sterne im Bildfeld von `wcs`, auch große Objekte, deren Mitte außerhalb liegt,
    /// die aber ins Bild hineinreichen.
    ///
    /// Ohne Sternverzeichnis (`stars-lite-tycho2.ids.bin` fehlt) bleibt `stars` leer, das ist kein Fehler.
    /// Ziel: unter 50 ms für ein Bild von 2° × 4°.
    pub fn field(&self, wcs: &Wcs, limits: FieldLimits) -> Result<Field, CatalogError> {
        if wcs.width == 0 || wcs.height == 0 || (limits.max_objects == 0 && limits.max_stars == 0) {
            return Ok(Field::default());
        }

        let stars = if limits.max_stars > 0 {
            self.query_field_stars(wcs, limits.max_stars)?
        } else {
            Vec::new()
        };

        let objects = if limits.max_objects > 0 {
            self.query_field_objects(wcs, &stars, limits.max_objects)?
        } else {
            Vec::new()
        };

        Ok(Field { objects, stars })
    }

    fn query_field_stars(&self, wcs: &Wcs, max_stars: usize) -> Result<Vec<FieldStar>, CatalogError> {
        let Some(star_catalog) = &self.stars else {
            return Ok(Vec::new());
        };
        let center = wcs.center();
        let radius_deg = (half_diagonal_deg(wcs, center) * FIELD_MARGIN).min(180.0);
        let raw_matches = star_catalog.names_in_cone(center, radius_deg, None, None)?;
        let entries: Vec<RawStarEntry<'_>> = raw_matches
            .iter()
            .map(|star| RawStarEntry {
                designation: star.designation,
                stable_id: star.stable_id,
                catalog: star.catalog,
                kind: star.kind,
                ra: star.ra,
                dec: star.dec,
                mag: star.mag,
            })
            .collect();
        let mut stars = build_field_stars(&entries);
        stars.retain(|star| wcs.contains(star.ra, star.dec));
        stars.truncate(max_stars);
        Ok(stars)
    }

    fn query_field_objects(
        &self,
        wcs: &Wcs,
        stars: &[FieldStar],
        max_objects: usize,
    ) -> Result<Vec<FieldObject>, CatalogError> {
        let region = SkyRegion::Polygon { vertices: query_polygon(wcs) };
        let query = ObjectQuery {
            include_extent_overlaps: true,
            sort: ObjectSort::Prominence,
            ..ObjectQuery::default()
        };
        let hits = self.objects.query_region(&region, &query).map_err(query_error_to_catalog)?;

        let mut candidates = Vec::with_capacity(hits.len());
        for hit in hits {
            if matches!(hit.object.kind, ObjectKind::Star | ObjectKind::DoubleStar)
                && has_nearby_star(hit.object.ra, hit.object.dec, stars)
            {
                continue;
            }
            let summary = self.summarize(&hit.object);
            let has_german_name = names::german_name_for(
                std::iter::once(summary.code.as_str()).chain(summary.aliases.iter().map(String::as_str)),
            )
            .is_some();
            let has_english_name = !has_german_name && summary.name.is_some();
            let base_score = object_base_score(
                std::iter::once(summary.code.as_str()).chain(summary.aliases.iter().map(String::as_str)),
                summary.kind,
                summary.magnitude,
                summary.size_arcmin.map(|(major, _)| major),
                has_german_name,
                has_english_name,
            );
            candidates.push(FieldObject {
                summary,
                base_score,
                position_angle: hit.object.position_angle_deg,
                outlines: Vec::new(),
            });
        }

        candidates.sort_by(|a, b| {
            b.base_score
                .total_cmp(&a.base_score)
                .then_with(|| b.summary.size_arcmin.is_some().cmp(&a.summary.size_arcmin.is_some()))
                .then_with(|| b.summary.aliases.len().cmp(&a.summary.aliases.len()))
                .then_with(|| a.summary.code.cmp(&b.summary.code))
                .then_with(|| a.summary.id.cmp(&b.summary.id))
        });

        let mut objects = deduplicate_objects(candidates);
        objects.truncate(max_objects);

        // Umrisse erst nach dem Kürzen laden, damit der Mmap-Katalog nur die benötigten Details liest.
        for object in &mut objects {
            if !object.summary.id.is_empty() {
                let geometries = self.objects.geometries(&object.summary.id)?;
                object.outlines = extract_outlines(geometries);
            }
        }

        Ok(objects)
    }
}

fn query_error_to_catalog(error: ObjectQueryError) -> CatalogError {
    let kind = match error {
        ObjectQueryError::Catalog(_) => io::ErrorKind::InvalidData,
        _ => io::ErrorKind::InvalidInput,
    };
    CatalogError::Read(io::Error::new(kind, error))
}

/// Vier um 3 % von der Bildmitte weg vergrößerte Bildecken in einheitlichem Himmelssinn.
fn query_polygon(wcs: &Wcs) -> Vec<(f64, f64)> {
    let (w, h) = (f64::from(wcs.width), f64::from(wcs.height));
    let (cx, cy) = (w / 2.0, h / 2.0);
    let (dx, dy) = (cx * FIELD_MARGIN, cy * FIELD_MARGIN);
    let mut vertices = vec![
        wcs.image_to_sky(cx - dx, cy - dy),
        wcs.image_to_sky(cx + dx, cy - dy),
        wcs.image_to_sky(cx + dx, cy + dy),
        wcs.image_to_sky(cx - dx, cy + dy),
    ];
    // Am Himmel haben normale Bilder positiven Umlaufsinn (Ost→West→Süd→Ost); gespiegelte kehren ihn um.
    if wcs.mirrored() {
        vertices.reverse();
    }
    vertices
}

fn half_diagonal_deg(wcs: &Wcs, center: (f64, f64)) -> f64 {
    let (w, h) = (f64::from(wcs.width), f64::from(wcs.height));
    [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)]
        .into_iter()
        .map(|(x, y)| separation_deg(center, wcs.image_to_sky(x, y)))
        .fold(0.0_f64, f64::max)
}

fn has_nearby_star(ra: f64, dec: f64, stars: &[FieldStar]) -> bool {
    stars.iter().any(|star| {
        (star.dec - dec).abs() <= STAR_SUPPRESS_DEG
            && separation_deg((ra, dec), (star.ra, star.dec)) <= STAR_SUPPRESS_DEG
    })
}

/// Fasst doppelte Treffer unter 1′ Abstand mit gemeinsamer Bezeichnung zusammen.
/// Erwartet `candidates` bereits absteigend nach `base_score` sortiert.
fn deduplicate_objects(candidates: Vec<FieldObject>) -> Vec<FieldObject> {
    let mut kept: Vec<FieldObject> = Vec::with_capacity(candidates.len());
    let mut kept_keys: Vec<HashSet<String>> = Vec::with_capacity(candidates.len());
    let mut by_key: HashMap<String, Vec<usize>> = HashMap::new();

    for candidate in candidates {
        let cand_keys: Vec<String> = std::iter::once(candidate.summary.code.as_str())
            .chain(candidate.summary.aliases.iter().map(String::as_str))
            .map(normalize_designation)
            .filter(|key| !key.is_empty())
            .collect();

        let match_idx = cand_keys
            .iter()
            .filter_map(|key| by_key.get(key))
            .flatten()
            .copied()
            .filter(|&idx| {
                let winner = &kept[idx].summary;
                (winner.dec - candidate.summary.dec).abs() < OBJECT_MERGE_DEG
                    && separation_deg((winner.ra, winner.dec), (candidate.summary.ra, candidate.summary.dec))
                        < OBJECT_MERGE_DEG
            })
            .min();

        if let Some(idx) = match_idx {
            let winner = &mut kept[idx].summary;
            let winner_keys = &mut kept_keys[idx];
            for designation in std::iter::once(candidate.summary.code).chain(candidate.summary.aliases) {
                let key = normalize_designation(&designation);
                if !key.is_empty() && winner_keys.insert(key.clone()) {
                    winner.aliases.push(designation);
                    by_key.entry(key).or_default().push(idx);
                }
            }
        } else {
            let idx = kept.len();
            let mut key_set = HashSet::with_capacity(cand_keys.len());
            for key in cand_keys {
                if key_set.insert(key.clone()) {
                    by_key.entry(key).or_default().push(idx);
                }
            }
            kept.push(candidate);
            kept_keys.push(key_set);
        }
    }

    kept
}

/// Übernimmt nur echte Kontur-Linienzüge (`GeometryData::OutlineSet`), keine Ellipsen oder Punkte.
fn extract_outlines(geometries: Vec<ObjectGeometry>) -> Vec<Vec<[f64; 2]>> {
    let mut outlines = Vec::new();
    for geometry in geometries {
        let GeometryData::OutlineSet { contours, .. } = geometry.data else {
            continue;
        };
        for contour in contours {
            if let Some(ring) = normalize_outline(contour.vertices) {
                outlines.push(ring);
            }
        }
    }
    outlines
}

fn normalize_outline(vertices: Vec<(f64, f64)>) -> Option<Vec<[f64; 2]>> {
    let mut points: Vec<[f64; 2]> = vertices
        .into_iter()
        .filter(|&(ra, dec)| ra.is_finite() && dec.is_finite() && (-90.0..=90.0).contains(&dec))
        .map(|(ra, dec)| [wrap_degrees(ra), dec])
        .collect();

    // Bereits geschlossene Ringe vor dem Ausdünnen öffnen, damit die Punktdichte gleichmäßig bleibt.
    while points.len() >= 2 && points.last().is_some_and(|&last| same_point(points[0], last)) {
        points.pop();
    }
    if points.len() < 3 {
        return None;
    }

    let max_open = MAX_OUTLINE_POINTS - 1;
    if points.len() > max_open {
        let len = points.len();
        points = (0..max_open)
            .map(|i| {
                let idx = (i as u128 * len as u128 / max_open as u128) as usize;
                points[idx]
            })
            .collect();
    }

    let first = points[0];
    points.push(first);
    Some(points)
}

fn same_point(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-12 && (a[1] - b[1]).abs() < 1e-12
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ObjectCatalogTier {
    Messier,
    Caldwell,
    Ngc,
    Ic,
    Sh2,
    Barnard,
    Snr,
    AbellPn,
    Arp,
    Vdb,
    Lbn,
    Ced,
    Gum,
    Rcw,
    Ugc,
    Ldn,
    Pgc,
}

impl ObjectCatalogTier {
    fn weight(self) -> f32 {
        match self {
            Self::Messier => 100.0,
            Self::Caldwell => 85.0,
            Self::Ngc => 70.0,
            Self::Ic | Self::Sh2 | Self::Barnard | Self::Snr => 62.0,
            Self::AbellPn | Self::Arp => 56.0,
            Self::Vdb | Self::Lbn | Self::Ced | Self::Gum | Self::Rcw => 48.0,
            Self::Ugc => 40.0,
            Self::Ldn => 36.0,
            Self::Pgc => 25.0,
        }
    }
}

/// Feste Wichtigkeit eines Deep-Sky-Objekts nach `B = W_cat + W_name + W_mag + W_size`.
fn object_base_score<'a>(
    designations: impl IntoIterator<Item = &'a str>,
    kind: &str,
    magnitude: Option<f32>,
    major_arcmin: Option<f32>,
    has_german_name: bool,
    has_english_name: bool,
) -> f32 {
    let mut best_cat: Option<f32> = None;
    let mut has_nebula_bonus_cat = false;
    let mut has_ldn = false;

    for code in designations {
        if let Some(tier) = classify_object_catalog(code, kind) {
            best_cat = Some(best_cat.map_or(tier.weight(), |current| current.max(tier.weight())));
            match tier {
                ObjectCatalogTier::Sh2
                | ObjectCatalogTier::Barnard
                | ObjectCatalogTier::Snr
                | ObjectCatalogTier::Lbn => has_nebula_bonus_cat = true,
                ObjectCatalogTier::Ldn => has_ldn = true,
                _ => {}
            }
        }
    }
    if kind == "supernova-remnant" {
        best_cat = Some(best_cat.map_or(62.0, |current| current.max(62.0)));
        has_nebula_bonus_cat = true;
    }

    let w_cat = best_cat.unwrap_or(30.0);
    let w_name = if has_german_name {
        18.0
    } else if has_english_name {
        8.0
    } else {
        0.0
    };
    let w_mag = match magnitude.filter(|m| m.is_finite()) {
        Some(m) => magnitude_score(m),
        None if has_nebula_bonus_cat
            || matches!(kind, "hii-region" | "planetary-nebula" | "supernova-remnant") =>
        {
            6.0
        }
        None if has_ldn => 0.0,
        None => -4.0,
    };
    let w_size = match major_arcmin.filter(|s| s.is_finite() && *s > 0.0) {
        Some(major) => (6.0 * major.max(0.2).log10()).clamp(-4.0, 18.0),
        None => 0.0,
    };
    w_cat + w_name + w_mag + w_size
}

fn magnitude_score(mag: f32) -> f32 {
    (22.0 - 1.5 * mag).clamp(-10.0, 22.0)
}

fn classify_object_catalog(code: &str, kind: &str) -> Option<ObjectCatalogTier> {
    let s = code.trim();
    if s.is_empty() {
        return None;
    }

    if let Some(rest) = strip_ascii_prefix(s, "Messier").or_else(|| strip_ascii_prefix(s, "M"))
        && is_bounded_catalog_number(rest, 110, false)
    {
        return Some(ObjectCatalogTier::Messier);
    }
    if let Some(rest) = strip_ascii_prefix(s, "Caldwell").or_else(|| strip_ascii_prefix(s, "C"))
        && is_bounded_catalog_number(rest, 109, false)
    {
        return Some(ObjectCatalogTier::Caldwell);
    }
    if let Some(rest) = strip_ascii_prefix(s, "NGC")
        && has_catalog_number(rest)
    {
        return Some(ObjectCatalogTier::Ngc);
    }
    if let Some(rest) = strip_ascii_prefix(s, "IC")
        && has_catalog_number(rest)
    {
        return Some(ObjectCatalogTier::Ic);
    }
    if let Some(rest) = strip_ascii_prefix(s, "Sharpless")
        .or_else(|| strip_ascii_prefix(s, "Sh2"))
        .or_else(|| strip_ascii_prefix(s, "Sh 2"))
        && has_catalog_number(rest)
    {
        return Some(ObjectCatalogTier::Sh2);
    }
    if let Some(rest) = strip_ascii_prefix(s, "Barnard").or_else(|| strip_ascii_prefix(s, "B"))
        && is_bounded_catalog_number(rest, 400, true)
    {
        return Some(ObjectCatalogTier::Barnard);
    }
    if let Some(rest) = strip_ascii_prefix(s, "SNR")
        && has_snr_suffix(rest)
    {
        return Some(ObjectCatalogTier::Snr);
    }
    if let Some(rest) = strip_ascii_prefix(s, "Abell") {
        let trimmed = rest.trim_start();
        let after_dash = trimmed.strip_prefix(['-', '\u{2212}']).map_or(trimmed, str::trim_start);
        if let Some(pn_rest) = strip_ascii_prefix(after_dash, "PN")
            && has_catalog_number(pn_rest)
        {
            return Some(ObjectCatalogTier::AbellPn);
        }
        if kind == "planetary-nebula" && has_catalog_number(rest) {
            return Some(ObjectCatalogTier::AbellPn);
        }
    }
    if kind == "planetary-nebula"
        && let Some(rest) = strip_ascii_prefix(s, "A")
        && is_bounded_catalog_number(rest, 86, false)
    {
        return Some(ObjectCatalogTier::AbellPn);
    }
    if let Some(rest) = strip_ascii_prefix(s, "Arp")
        && has_catalog_number(rest)
    {
        return Some(ObjectCatalogTier::Arp);
    }
    if let Some(rest) = strip_ascii_prefix(s, "vdB")
        && has_catalog_number(rest)
    {
        return Some(ObjectCatalogTier::Vdb);
    }
    if let Some(rest) = strip_ascii_prefix(s, "LBN")
        && has_catalog_number(rest)
    {
        return Some(ObjectCatalogTier::Lbn);
    }
    if let Some(rest) = strip_ascii_prefix(s, "Ced")
        && has_catalog_number(rest)
    {
        return Some(ObjectCatalogTier::Ced);
    }
    if let Some(rest) = strip_ascii_prefix(s, "Gum")
        && has_catalog_number(rest)
    {
        return Some(ObjectCatalogTier::Gum);
    }
    if let Some(rest) = strip_ascii_prefix(s, "RCW")
        && has_catalog_number(rest)
    {
        return Some(ObjectCatalogTier::Rcw);
    }
    if let Some(rest) = strip_ascii_prefix(s, "UGC")
        && has_catalog_number(rest)
    {
        return Some(ObjectCatalogTier::Ugc);
    }
    if let Some(rest) = strip_ascii_prefix(s, "LDN")
        && has_catalog_number(rest)
    {
        return Some(ObjectCatalogTier::Ldn);
    }
    if let Some(rest) = strip_ascii_prefix(s, "PGC")
        && has_catalog_number(rest)
    {
        return Some(ObjectCatalogTier::Pgc);
    }
    None
}

fn strip_ascii_prefix<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then(|| &s[prefix.len()..])
}

fn has_catalog_number(rest: &str) -> bool {
    let trimmed = rest.trim_start();
    let after_dash = trimmed.strip_prefix(['-', '\u{2212}']).map_or(trimmed, str::trim_start);
    after_dash.starts_with(|c: char| c.is_ascii_digit())
}

fn has_snr_suffix(rest: &str) -> bool {
    let Some(first) = rest.chars().next() else {
        return false;
    };
    (first.is_whitespace() || matches!(first, '-' | '\u{2212}') || first.is_ascii_digit())
        && !rest.trim().is_empty()
}

/// Prüft eine reine Katalognummer `1..=max`, damit z. B. `M 1-92` (Minkowski) nicht als Messier zählt.
fn is_bounded_catalog_number(rest: &str, max: u32, allow_letter_suffix: bool) -> bool {
    let trimmed = rest.trim_start();
    let body = trimmed.strip_prefix(['-', '\u{2212}']).map_or(trimmed, str::trim_start);
    let digit_len = body.bytes().take_while(u8::is_ascii_digit).count();
    if digit_len == 0 {
        return false;
    }
    let suffix = &body[digit_len..];
    let suffix_ok = if suffix.is_empty() {
        true
    } else if allow_letter_suffix {
        suffix.len() == 1 && suffix.as_bytes()[0].is_ascii_alphabetic()
    } else {
        false
    };
    if !suffix_ok {
        return false;
    }
    body[..digit_len].parse::<u32>().ok().is_some_and(|n| (1..=max).contains(&n))
}

/// Vergleichsform einer Bezeichnung (Großbuchstaben und Ziffern ohne führende Nullen).
fn normalize_designation(code: &str) -> String {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum StarRank {
    Proper = 0,
    Bayer = 1,
    Flamsteed = 2,
    /// Klassische Veränderliche wie `AE Aur`, bekannter als ihre HR-Nummer.
    Variable = 3,
    Hr = 4,
    Hd = 5,
    /// Durchnummerierte Veränderliche wie `V419 Aur`.
    NumberedVariable = 6,
    Other = 7,
}

#[derive(Debug, Clone, Copy)]
struct RawStarEntry<'a> {
    designation: &'a str,
    stable_id: &'a str,
    catalog: StarNameCatalog,
    kind: StarNameKind,
    ra: f64,
    dec: f64,
    mag: Option<f32>,
}

struct StarDesignationEntry {
    rank: StarRank,
    catalog: StarNameCatalog,
    label: String,
    ra: f64,
    dec: f64,
    mag: Option<f32>,
}

struct StarGroup {
    entries: Vec<StarDesignationEntry>,
    anchor_ra: f64,
    anchor_dec: f64,
    best_rank: StarRank,
    best_catalog: StarNameCatalog,
    best_mag: Option<f32>,
}

fn star_base_score(rank: StarRank, magnitude: Option<f32>) -> f32 {
    let mag = magnitude.filter(|m| m.is_finite());
    let w_cat = match rank {
        StarRank::Proper if mag.is_some_and(|m| m < 2.5) => 95.0,
        StarRank::Proper => 60.0,
        StarRank::Bayer => 38.0,
        StarRank::Flamsteed => 30.0,
        StarRank::Variable => 25.0,
        StarRank::Hr | StarRank::Hd => 15.0,
        StarRank::NumberedVariable => 12.0,
        StarRank::Other => 10.0,
    };
    let w_mag = mag.map_or(-4.0, magnitude_score);
    w_cat + w_mag
}

fn build_field_stars(entries: &[RawStarEntry<'_>]) -> Vec<FieldStar> {
    let mut by_id: HashMap<&str, usize> = HashMap::new();
    let mut raw_groups: Vec<Vec<StarDesignationEntry>> = Vec::new();

    for entry in entries {
        if !entry.ra.is_finite() || !entry.dec.is_finite() || !(-90.0..=90.0).contains(&entry.dec) {
            continue;
        }
        let Some((rank, label)) = classify_star_designation(entry.designation, entry.kind) else {
            continue;
        };
        let item = StarDesignationEntry {
            rank,
            catalog: entry.catalog,
            label,
            ra: wrap_degrees(entry.ra),
            dec: entry.dec,
            mag: entry.mag.filter(|m| m.is_finite()),
        };
        if entry.stable_id.is_empty() {
            raw_groups.push(vec![item]);
        } else {
            let group_idx = *by_id.entry(entry.stable_id).or_insert_with(|| {
                let idx = raw_groups.len();
                raw_groups.push(Vec::new());
                idx
            });
            raw_groups[group_idx].push(item);
        }
    }

    let mut groups: Vec<StarGroup> = raw_groups
        .into_iter()
        .map(|mut group_entries| {
            sort_star_entries(&mut group_entries);
            let best = &group_entries[0];
            let best_mag = pick_star_magnitude(&group_entries);
            StarGroup {
                anchor_ra: best.ra,
                anchor_dec: best.dec,
                best_rank: best.rank,
                best_catalog: best.catalog,
                best_mag,
                entries: group_entries,
            }
        })
        .collect();

    // Besser benannte Sterne zuerst, damit sie beim Zusammenfassen über die Position Anker bleiben.
    groups.sort_by(|a, b| {
        a.best_rank
            .cmp(&b.best_rank)
            .then_with(|| a.best_catalog.cmp(&b.best_catalog))
            .then_with(|| compare_mag(a.best_mag, b.best_mag))
            .then_with(|| a.entries[0].label.cmp(&b.entries[0].label))
    });

    // Verschiedene Kataloge vergeben je eigene stable_ids für denselben Stern (IAU, BSC, GCVS, WDS),
    // daher zusätzlich alles unter 2″ Abstand zusammenführen.
    let mut merged: Vec<StarGroup> = Vec::with_capacity(groups.len());
    for group in groups {
        let existing = merged.iter_mut().find(|kept| {
            (kept.anchor_dec - group.anchor_dec).abs() < STAR_MERGE_DEG
                && separation_deg((kept.anchor_ra, kept.anchor_dec), (group.anchor_ra, group.anchor_dec))
                    < STAR_MERGE_DEG
        });
        if let Some(kept) = existing {
            kept.entries.extend(group.entries);
        } else {
            merged.push(group);
        }
    }

    let mut stars: Vec<FieldStar> = merged
        .into_iter()
        .map(|mut group| {
            sort_star_entries(&mut group.entries);
            let magnitude = pick_star_magnitude(&group.entries);
            let best_rank = group.entries[0].rank;
            let mut seen: HashSet<String> = HashSet::new();
            let mut ordered: Vec<String> = Vec::new();
            for entry in group.entries {
                if seen.insert(entry.label.to_lowercase()) {
                    ordered.push(entry.label);
                }
            }
            let mut iter = ordered.into_iter();
            let name = iter.next().unwrap_or_default();
            let designations: Vec<String> = iter.collect();
            let latin_names = latin_names(std::iter::once(&name).chain(&designations).map(String::as_str));
            let constellation = names::constellation_at_checked(group.anchor_ra, group.anchor_dec)
                .map_or("", |entry| entry.german)
                .to_owned();
            let base_score = star_base_score(best_rank, magnitude);
            FieldStar {
                name,
                designations,
                latin_names,
                constellation,
                ra: group.anchor_ra,
                dec: group.anchor_dec,
                magnitude,
                base_score,
            }
        })
        .collect();

    stars.sort_by(|a, b| {
        b.base_score
            .total_cmp(&a.base_score)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.ra.total_cmp(&b.ra))
            .then_with(|| a.dec.total_cmp(&b.dec))
    });
    stars
}

/// Schreibt Bayer-, Flamsteed- und Veränderlichen-Namen aus: „γ Cyg“ wird „Gamma Cygni“, „π3 Ori“ wird „Pi3 Orionis“.
/// So heißen die Artikel der deutschen Wikipedia, Eigennamen wie „Atlas“ oder „Maia“ führen dort oft woandershin.
///
/// Übernimmt die Rangfolge der `labels`. Namen mit Index stehen am Ende noch einmal ohne ihn („Epsilon Lyrae“), weil
/// sich ein Paar oft einen Artikel teilt. Alles andere (HR, WDS, „khi Cyg“) fällt weg.
fn latin_names<'a>(labels: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut titles: Vec<String> = Vec::new();
    let mut without_index: Vec<String> = Vec::new();
    for label in labels {
        let tokens: Vec<&str> = label.split_whitespace().collect();
        let (head, con) = match tokens.as_slice() {
            [head, con] => (*head, *con),
            [head, con, component] if is_component_label(component) => (*head, *con),
            _ => continue,
        };
        // „Beta Bootis“ gibt es dort, „Beta Boötis“ nicht.
        let Some(genitive) = names::constellation(con).map(|entry| entry.genitive.replace('ö', "o")) else {
            continue;
        };
        let mut chars = head.chars();
        if let Some(letter) = chars.next().and_then(german_letter) {
            let index = chars.as_str();
            if !index.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            titles.push(format!("{letter}{index} {genitive}"));
            if !index.is_empty() {
                without_index.push(format!("{letter} {genitive}"));
            }
        } else if parse_flamsteed_number(head).is_some() || format_variable(&[head, con]).is_some() {
            titles.push(format!("{head} {genitive}"));
        }
    }
    titles.append(&mut without_index);
    let mut seen = HashSet::new();
    titles.retain(|title| seen.insert(title.clone()));
    titles
}

/// Griechischer Buchstabe in der Schreibweise der deutschen Wikipedia.
fn german_letter(greek: char) -> Option<&'static str> {
    let name = match greek {
        'α' => "Alpha",
        'β' => "Beta",
        'γ' => "Gamma",
        'δ' => "Delta",
        'ε' => "Epsilon",
        'ζ' => "Zeta",
        'η' => "Eta",
        'θ' => "Theta",
        'ι' => "Iota",
        'κ' => "Kappa",
        'λ' => "Lambda",
        'μ' => "My",
        'ν' => "Ny",
        'ξ' => "Xi",
        'ο' => "Omikron",
        'π' => "Pi",
        'ρ' => "Rho",
        'σ' => "Sigma",
        'τ' => "Tau",
        'υ' => "Ypsilon",
        'φ' => "Phi",
        'χ' => "Chi",
        'ψ' => "Psi",
        'ω' => "Omega",
        _ => return None,
    };
    Some(name)
}

fn sort_star_entries(entries: &mut [StarDesignationEntry]) {
    entries.sort_by(|a, b| {
        a.rank
            .cmp(&b.rank)
            .then_with(|| a.catalog.cmp(&b.catalog))
            .then_with(|| compare_mag(a.mag, b.mag))
            .then_with(|| a.label.cmp(&b.label))
    });
}

fn pick_star_magnitude(entries: &[StarDesignationEntry]) -> Option<f32> {
    entries
        .iter()
        .filter_map(|entry| entry.mag.map(|mag| (entry.catalog, entry.rank, mag)))
        .min_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.total_cmp(&b.2)))
        .map(|(_, _, mag)| mag)
}

fn compare_mag(a: Option<f32>, b: Option<f32>) -> Ordering {
    a.unwrap_or(f32::INFINITY).total_cmp(&b.unwrap_or(f32::INFINITY))
}

fn classify_star_designation(designation: &str, kind: StarNameKind) -> Option<(StarRank, String)> {
    let tokens: Vec<&str> = designation.split_whitespace().collect();
    if tokens.is_empty() {
        return None;
    }
    if kind == StarNameKind::ProperName {
        return Some((StarRank::Proper, tokens.join(" ")));
    }
    if let Some(bayer) = format_bayer(&tokens) {
        return Some((StarRank::Bayer, bayer));
    }
    if let Some(flamsteed) = format_flamsteed(&tokens) {
        return Some((StarRank::Flamsteed, flamsteed));
    }
    if let Some(hr) = format_catalog_number_prefix(&tokens, "HR") {
        return Some((StarRank::Hr, hr));
    }
    if let Some(hd) = format_catalog_number_prefix(&tokens, "HD") {
        return Some((StarRank::Hd, hd));
    }
    // Der Bright Star Catalogue führt seine HR-Nummer ohne Vorsilbe.
    if let [number] = tokens.as_slice()
        && number.bytes().all(|b| b.is_ascii_digit())
    {
        let digits = number.trim_start_matches('0');
        return Some((StarRank::Hr, format!("HR {}", if digits.is_empty() { "0" } else { digits })));
    }
    if kind == StarNameKind::VariableStar
        && let Some(variable) = format_variable(&tokens)
    {
        return Some(variable);
    }
    Some((StarRank::Other, tokens.join(" ")))
}

/// `AE Aur` bleibt, `V0419 Aur` wird zu `V419 Aur`.
fn format_variable(tokens: &[&str]) -> Option<(StarRank, String)> {
    let [name, con] = tokens else { return None };
    let constellation = names::constellation(con)?.abbreviation;
    if let Some(number) = name.strip_prefix('V')
        && !number.is_empty()
        && number.bytes().all(|b| b.is_ascii_digit())
    {
        let digits = number.trim_start_matches('0');
        return Some((StarRank::NumberedVariable, format!("V{digits} {constellation}")));
    }
    let letters = name.len() <= 2 && name.bytes().all(|b| b.is_ascii_uppercase());
    letters.then(|| (StarRank::Variable, format!("{name} {constellation}")))
}

fn format_bayer(tokens: &[&str]) -> Option<String> {
    match tokens {
        [head, con] => {
            let (greek, num) = parse_bayer_letter(head)?;
            let constellation = names::constellation(con)?;
            Some(format_bayer_parts(greek, num, constellation.abbreviation, None))
        }
        [head, mid, last] => {
            if let Some(constellation) = names::constellation(last) {
                let (greek, None) = parse_bayer_letter(head)? else {
                    return None;
                };
                let num = parse_small_bayer_index(mid)?;
                Some(format_bayer_parts(greek, Some(num), constellation.abbreviation, None))
            } else if is_component_label(last) {
                let (greek, num) = parse_bayer_letter(head)?;
                let constellation = names::constellation(mid)?;
                Some(format_bayer_parts(greek, num, constellation.abbreviation, Some(last)))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn format_bayer_parts(greek: char, num: Option<u32>, constellation: &str, comp: Option<&str>) -> String {
    match (num, comp) {
        (Some(n), Some(c)) => format!("{greek}{n} {constellation} {c}"),
        (Some(n), None) => format!("{greek}{n} {constellation}"),
        (None, Some(c)) => format!("{greek} {constellation} {c}"),
        (None, None) => format!("{greek} {constellation}"),
    }
}

fn parse_bayer_letter(token: &str) -> Option<(char, Option<u32>)> {
    let mut split_at = token.len();
    for (idx, ch) in token.char_indices().rev() {
        if superscript_to_ascii_digit(ch).is_some() {
            split_at = idx;
        } else {
            break;
        }
    }
    let letters_raw = &token[..split_at];
    let digits_raw = &token[split_at..];

    let number = if digits_raw.is_empty() {
        None
    } else {
        let ascii: String = digits_raw.chars().filter_map(superscript_to_ascii_digit).collect();
        let value: u32 = ascii.parse().ok()?;
        if value == 0 || value > 99 {
            return None;
        }
        Some(value)
    };

    let had_dot = letters_raw.ends_with('.');
    let letters = letters_raw.strip_suffix('.').unwrap_or(letters_raw);
    if letters.is_empty() {
        return None;
    }
    // GCVS-Veränderliche wie "MU Cep" oder "NU Cyg" sind zweibuchstabige Großbuchstaben,
    // während Bayer-Sterne in Katalogen als "mu." / "mu" / "Mu" stehen.
    if !had_dot && number.is_none() && (letters == "MU" || letters == "NU") {
        return None;
    }
    let greek = greek_letter(letters)?;
    Some((greek, number))
}

fn superscript_to_ascii_digit(ch: char) -> Option<char> {
    match ch {
        '0'..='9' => Some(ch),
        '⁰' => Some('0'),
        '¹' => Some('1'),
        '²' => Some('2'),
        '³' => Some('3'),
        '⁴' => Some('4'),
        '⁵' => Some('5'),
        '⁶' => Some('6'),
        '⁷' => Some('7'),
        '⁸' => Some('8'),
        '⁹' => Some('9'),
        _ => None,
    }
}

fn greek_letter(token: &str) -> Option<char> {
    let mut chars = token.chars();
    if let (Some(ch), None) = (chars.next(), chars.next())
        && ('\u{03B1}'..='\u{03C9}').contains(&ch)
        && ch != 'ς'
    {
        return Some(ch);
    }
    if !token.is_ascii() {
        return None;
    }
    let lower = token.to_ascii_lowercase();
    let ch = match lower.as_str() {
        "alf" | "alp" | "alpha" => 'α',
        "bet" | "beta" => 'β',
        "gam" | "gamma" => 'γ',
        "del" | "delta" => 'δ',
        "eps" | "epsilon" => 'ε',
        "zet" | "zeta" => 'ζ',
        "eta" => 'η',
        "tet" | "the" | "theta" => 'θ',
        "iot" | "iota" => 'ι',
        "kap" | "kappa" => 'κ',
        "lam" | "lambda" => 'λ',
        "mu" => 'μ',
        "nu" => 'ν',
        "ksi" | "xi" => 'ξ',
        "omi" | "omicron" => 'ο',
        "pi" => 'π',
        "rho" => 'ρ',
        "sig" | "sigma" => 'σ',
        "tau" => 'τ',
        "ups" | "upsilon" => 'υ',
        "phi" => 'φ',
        "chi" => 'χ',
        "psi" => 'ψ',
        "ome" | "omega" => 'ω',
        _ => return None,
    };
    Some(ch)
}

fn parse_small_bayer_index(s: &str) -> Option<u32> {
    if s.is_empty() || s.len() > 2 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let value: u32 = s.parse().ok()?;
    (1..=99).contains(&value).then_some(value)
}

fn format_flamsteed(tokens: &[&str]) -> Option<String> {
    match tokens {
        [num, con] => {
            let number = parse_flamsteed_number(num)?;
            let constellation = names::constellation(con)?;
            Some(format!("{number} {}", constellation.abbreviation))
        }
        [num, con, comp] if is_component_label(comp) => {
            let number = parse_flamsteed_number(num)?;
            let constellation = names::constellation(con)?;
            Some(format!("{number} {} {comp}", constellation.abbreviation))
        }
        _ => None,
    }
}

fn parse_flamsteed_number(s: &str) -> Option<u32> {
    if s.is_empty() || s.len() > 3 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let value: u32 = s.parse().ok()?;
    (value > 0).then_some(value)
}

fn format_catalog_number_prefix(tokens: &[&str], prefix: &str) -> Option<String> {
    match tokens {
        [head, num] if head.eq_ignore_ascii_case(prefix) => {
            let number = parse_positive_digits(num)?;
            Some(format!("{prefix} {number}"))
        }
        [head, num, comp] if head.eq_ignore_ascii_case(prefix) && is_component_label(comp) => {
            let number = parse_positive_digits(num)?;
            Some(format!("{prefix} {number} {comp}"))
        }
        [single] => {
            let rest = strip_ascii_prefix(single, prefix)?;
            let number = parse_positive_digits(rest)?;
            Some(format!("{prefix} {number}"))
        }
        _ => None,
    }
}

fn parse_positive_digits(s: &str) -> Option<&str> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let trimmed = s.trim_start_matches('0');
    (!trimmed.is_empty()).then_some(trimmed)
}

fn is_component_label(s: &str) -> bool {
    matches!(s.len(), 1..=2) && s.bytes().all(|b| b.is_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wcs::Sip;
    use seiza::objects::{GeometryQuality, GeometryRole, ObjectCatalog, ObjectContour};

    fn wcs_with_sip() -> Wcs {
        Wcs {
            width: 2160,
            height: 3840,
            crval: [79.1318535649741, 34.3421623014597],
            crpix: [1080.5, 1920.5],
            cd: [
                [-0.0010218145158314312, -1.6831586996218317e-05],
                [-1.6872143977958598e-05, 0.0010219733485641118],
            ],
            sip: Some(Sip {
                a: vec![
                    (0, 2, 2.23791634562263e-09),
                    (0, 3, -8.84122346392651e-13),
                    (1, 1, -1.77881210679155e-08),
                    (1, 2, -2.1509889315009e-10),
                    (2, 0, -3.05513794639359e-10),
                    (2, 1, -5.2462698493962e-12),
                    (3, 0, -2.6773712334297e-10),
                ],
                b: vec![
                    (0, 2, 1.71840557575117e-08),
                    (0, 3, -2.43768004645794e-10),
                    (1, 1, 1.05144596934814e-08),
                    (1, 2, 9.48760288909045e-12),
                    (2, 0, 7.30547310654356e-09),
                    (2, 1, -2.03986304676415e-10),
                    (3, 0, -2.01222046036168e-11),
                ],
            }),
            top_down: false,
        }
    }

    fn to_unit_vec((ra, dec): (f64, f64)) -> [f64; 3] {
        let (sin_ra, cos_ra) = ra.to_radians().sin_cos();
        let (sin_dec, cos_dec) = dec.to_radians().sin_cos();
        [cos_dec * cos_ra, cos_dec * sin_ra, sin_dec]
    }

    fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
        [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
    }

    fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    #[test]
    fn base_score_ranks_catalogs_and_matches_hand_calculation() {
        // Von Hand: M 31 = 100 (Messier) + 18 (deutsch) + (22 - 1.5*4.0 = 16) + 6*log10(100) (= 12) = 146.0
        let m31 = object_base_score(["M 31", "NGC 224", "PGC 2557"], "galaxy", Some(4.0), Some(100.0), true, true);
        assert!((m31 - 146.0).abs() < 1e-4, "M 31 erwartet 146.0, war {m31}");

        // NGC 7000: 70 + 18 + 16 + 6*log10(120) ≈ 116.475
        let ngc7000 = object_base_score(["NGC 7000"], "hii-region", Some(4.0), Some(120.0), true, false);
        // Sh2-155 ohne Helligkeit: 62 + 18 + 6 + 6*log10(50) ≈ 96.194
        let sh2_155 = object_base_score(["Sh2-155"], "hii-region", None, Some(50.0), true, false);
        // LDN 1234 ohne Helligkeit und Namen: 36 + 0 + 0 + 6*log10(50) ≈ 46.194
        let ldn1234 = object_base_score(["LDN 1234"], "dark-nebula", None, Some(50.0), false, false);

        assert!(m31 > ngc7000, "{m31} > {ngc7000}");
        assert!(ngc7000 > sh2_155, "{ngc7000} > {sh2_155}");
        assert!(sh2_155 > ldn1234, "{sh2_155} > {ldn1234}");

        // Gleich große Sh2- und LDN-Region ohne Namen und Helligkeit: Sh2 (62 + 6) > LDN (36 + 0).
        let sh2_plain = object_base_score(["Sh2-101"], "hii-region", None, Some(20.0), false, false);
        let ldn_plain = object_base_score(["LDN 935"], "dark-nebula", None, Some(20.0), false, false);
        assert!((sh2_plain - ldn_plain - 32.0).abs() < 1e-4, "{sh2_plain} vs {ldn_plain}");

        // PGC mit unbekanntem Alias darf nicht auf "sonst 30" springen: 25 + 0 + (22 - 24 = -2) + 0 = 23.0.
        let pgc = object_base_score(["PGC 2557", "MCG+07-02-016"], "galaxy", Some(16.0), Some(1.0), false, false);
        assert!((pgc - 23.0).abs() < 1e-4, "{pgc}");

        // M 1-92 ist Minkowski, kein Messier: 30 + 18 + 6 + 0 = 54.0.
        let minkowski = object_base_score(["M 1-92"], "planetary-nebula", None, Some(1.0), true, false);
        assert!((minkowski - 54.0).abs() < 1e-4, "{minkowski}");

        // Abell-PN (56) vs. Abell-Galaxienhaufen (30), englischer Name (+8) und Grenzen für mag/size.
        let abell_pn = object_base_score(["Abell 21"], "planetary-nebula", None, None, false, true);
        assert!((abell_pn - (56.0 + 8.0 + 6.0)).abs() < 1e-4, "{abell_pn}");
        let abell_cluster = object_base_score(["Abell 426"], "other", None, None, false, false);
        assert!((abell_cluster - (30.0 - 4.0)).abs() < 1e-4, "{abell_cluster}");

        // Grenzen: W_mag in -10..22, W_size in -4..18.
        let extreme_bright = object_base_score(["C 9"], "hii-region", Some(-5.0), Some(2000.0), false, false);
        assert!((extreme_bright - (85.0 + 22.0 + 18.0)).abs() < 1e-4, "{extreme_bright}");
        let extreme_faint = object_base_score(["UGC 454"], "galaxy", Some(30.0), Some(0.05), false, false);
        assert!((extreme_faint - (40.0 - 10.0 - 4.0)).abs() < 1e-4, "{extreme_faint}");

        // Stern-Punkte: Deneb (1.25 < 2.5 => 95 + 20.125 = 115.125), schwächerer Eigenname, Bayer, Flamsteed, HR, Rest.
        assert!((star_base_score(StarRank::Proper, Some(1.25)) - 115.125).abs() < 1e-4);
        assert!((star_base_score(StarRank::Proper, Some(3.0)) - 77.5).abs() < 1e-4);
        assert!((star_base_score(StarRank::Bayer, Some(4.0)) - 54.0).abs() < 1e-4);
        assert!((star_base_score(StarRank::Flamsteed, Some(4.0)) - 46.0).abs() < 1e-4);
        assert!((star_base_score(StarRank::Hr, Some(6.0)) - 28.0).abs() < 1e-4);
        assert!((star_base_score(StarRank::Hd, Some(6.0)) - 28.0).abs() < 1e-4);
        assert!((star_base_score(StarRank::Other, None) - 6.0).abs() < 1e-4);
    }

    #[test]
    fn star_names_are_formatted_ranked_and_deduplicated() {
        assert_eq!(
            classify_star_designation("alf   Cyg", StarNameKind::BayerFlamsteed),
            Some((StarRank::Bayer, "α Cyg".into()))
        );
        assert_eq!(
            classify_star_designation("Alp Lyr", StarNameKind::BayerFlamsteed),
            Some((StarRank::Bayer, "α Lyr".into()))
        );
        assert_eq!(
            classify_star_designation("pi.03 Ori", StarNameKind::BayerFlamsteed),
            Some((StarRank::Bayer, "π3 Ori".into()))
        );
        assert_eq!(
            classify_star_designation("tet01 Ori C", StarNameKind::BayerFlamsteed),
            Some((StarRank::Bayer, "θ1 Ori C".into()))
        );
        assert_eq!(
            classify_star_designation("mu. Cyg", StarNameKind::VariableStar),
            Some((StarRank::Bayer, "μ Cyg".into()))
        );
        assert_eq!(
            classify_star_designation("MU Cyg", StarNameKind::VariableStar),
            Some((StarRank::Variable, "MU Cyg".into()))
        );
        assert_eq!(
            classify_star_designation("V0419 Aur", StarNameKind::VariableStar),
            Some((StarRank::NumberedVariable, "V419 Aur".into()))
        );
        assert_eq!(classify_star_designation("1909", StarNameKind::BayerFlamsteed), Some((StarRank::Hr, "HR 1909".into())));
        assert_eq!(
            classify_star_designation("ADS 3843", StarNameKind::DoubleStar),
            Some((StarRank::Other, "ADS 3843".into()))
        );
        assert_eq!(
            classify_star_designation("57    Cyg", StarNameKind::BayerFlamsteed),
            Some((StarRank::Flamsteed, "57 Cyg".into()))
        );
        assert_eq!(
            classify_star_designation("HR07924", StarNameKind::BayerFlamsteed),
            Some((StarRank::Hr, "HR 7924".into()))
        );
        assert_eq!(
            classify_star_designation("HD  197345", StarNameKind::BayerFlamsteed),
            Some((StarRank::Hd, "HD 197345".into()))
        );

        let raw = vec![
            RawStarEntry {
                designation: "WDS 20414+4517",
                stable_id: "wds:20414+4517",
                catalog: StarNameCatalog::WashingtonDoubleStar,
                kind: StarNameKind::DoubleStar,
                ra: 310.3580,
                dec: 45.2803,
                mag: None,
            },
            RawStarEntry {
                designation: "HD 197345",
                stable_id: "bsc:HR7924",
                catalog: StarNameCatalog::BrightStarCatalog,
                kind: StarNameKind::BayerFlamsteed,
                ra: 310.35798,
                dec: 45.28034,
                mag: Some(1.25),
            },
            RawStarEntry {
                designation: "alf   Cyg",
                stable_id: "gcvs:ALF-CYG",
                catalog: StarNameCatalog::GeneralCatalogOfVariableStars,
                kind: StarNameKind::VariableStar,
                ra: 310.35801,
                dec: 45.28035,
                mag: Some(1.21),
            },
            RawStarEntry {
                designation: "50   Cyg",
                stable_id: "bsc:HR7924",
                catalog: StarNameCatalog::BrightStarCatalog,
                kind: StarNameKind::BayerFlamsteed,
                ra: 310.35798,
                dec: 45.28034,
                mag: Some(1.25),
            },
            RawStarEntry {
                designation: "Alp Cyg",
                stable_id: "bsc:HR7924",
                catalog: StarNameCatalog::BrightStarCatalog,
                kind: StarNameKind::BayerFlamsteed,
                ra: 310.35798,
                dec: 45.28034,
                mag: Some(1.25),
            },
            RawStarEntry {
                designation: "HR 7924",
                stable_id: "bsc:HR7924",
                catalog: StarNameCatalog::BrightStarCatalog,
                kind: StarNameKind::BayerFlamsteed,
                ra: 310.35798,
                dec: 45.28034,
                mag: Some(1.25),
            },
            RawStarEntry {
                designation: "Deneb",
                stable_id: "iau-csn:Deneb",
                catalog: StarNameCatalog::IauCatalogOfStarNames,
                kind: StarNameKind::ProperName,
                ra: 310.35798,
                dec: 45.28034,
                mag: Some(1.25),
            },
            // Zweiter Stern ohne stable_id, 0.5° entfernt, nur Flamsteed + HD + Doppelter ohne ID.
            RawStarEntry {
                designation: "HD 199081",
                stable_id: "",
                catalog: StarNameCatalog::BrightStarCatalog,
                kind: StarNameKind::BayerFlamsteed,
                ra: 313.3110,
                dec: 44.3870,
                mag: Some(4.77),
            },
            RawStarEntry {
                designation: "57    Cyg",
                stable_id: "",
                catalog: StarNameCatalog::BrightStarCatalog,
                kind: StarNameKind::BayerFlamsteed,
                ra: 313.3111,
                dec: 44.3871,
                mag: Some(4.77),
            },
        ];

        let stars = build_field_stars(&raw);
        assert_eq!(stars.len(), 2);
        assert_eq!(stars[0].name, "Deneb");
        assert_eq!(
            stars[0].designations,
            vec!["α Cyg", "50 Cyg", "HR 7924", "HD 197345", "WDS 20414+4517"]
        );
        assert_eq!(stars[0].latin_names, vec!["Alpha Cygni", "50 Cygni"]);
        assert_eq!(stars[0].constellation, "Schwan");
        assert!(stars[0].magnitude.is_some_and(|m| (m - 1.25).abs() < 1e-6));
        assert!((stars[0].base_score - 115.125).abs() < 1e-4);

        assert_eq!(stars[1].name, "57 Cyg");
        assert_eq!(stars[1].designations, vec!["HD 199081"]);
    }

    #[test]
    fn latin_names_follow_german_wikipedia_titles() {
        for (label, expected) in [
            ("α Lyr", "Alpha Lyrae"),
            ("γ Cyg", "Gamma Cygni"),
            ("μ Cep", "My Cephei"),
            ("ν And", "Ny Andromedae"),
            ("ο Cet", "Omikron Ceti"),
            ("υ And", "Ypsilon Andromedae"),
            ("β Boo", "Beta Bootis"),
            ("27 Tau", "27 Tauri"),
            ("GK Per", "GK Persei"),
            ("V404 Cyg", "V404 Cygni"),
            ("RR Lyr", "RR Lyrae"),
        ] {
            assert_eq!(latin_names([label]), [expected], "{label}");
        }
        // Mit Index zuletzt noch einmal ohne ihn, der Buchstabe einer Komponente fällt weg.
        assert_eq!(latin_names(["π3 Ori"]), ["Pi3 Orionis", "Pi Orionis"]);
        assert_eq!(latin_names(["α2 CVn"]), ["Alpha2 Canum Venaticorum", "Alpha Canum Venaticorum"]);
        assert_eq!(latin_names(["ε1 Lyr", "4 Lyr", "HR 7051"]), ["Epsilon1 Lyrae", "4 Lyrae", "Epsilon Lyrae"]);
        assert_eq!(
            latin_names(["θ1 Ori C", "θ1 Ori", "41 Ori C"]),
            ["Theta1 Orionis", "41 Orionis", "Theta Orionis"]
        );
        // Reste ohne lateinische Form ergeben nichts, auch nicht neben einem brauchbaren Namen.
        assert_eq!(latin_names(["χ Cyg", "khi Cyg", "HD 187796"]), ["Chi Cygni"]);
        for label in ["Xihe", "Proxima Centauri", "khi Cyg", "b Per", "HR 7924", "HD 197345 A", "ADS 3843", "WDS 20414+4517"] {
            assert!(latin_names([label]).is_empty(), "{label}");
        }
        assert!(latin_names([]).is_empty());
    }

    #[test]
    fn query_polygon_keeps_winding_for_normal_and_mirrored_wcs_and_expands_by_3_percent() {
        let normal = wcs_with_sip();
        assert!(!normal.mirrored());
        let mirrored = Wcs {
            cd: [[-normal.cd[0][0], normal.cd[0][1]], [-normal.cd[1][0], normal.cd[1][1]]],
            ..normal.clone()
        };
        assert!(mirrored.mirrored());
        let top_down_mirrored = Wcs { top_down: true, ..normal.clone() };
        assert!(top_down_mirrored.mirrored());

        for wcs in [&normal, &mirrored, &top_down_mirrored] {
            let vertices = query_polygon(wcs);
            assert_eq!(vertices.len(), 4);
            let center_vec = to_unit_vec(wcs.center());
            let unit_verts: Vec<[f64; 3]> = vertices.iter().copied().map(to_unit_vec).collect();
            for i in 0..4 {
                let edge = cross(unit_verts[i], unit_verts[(i + 1) % 4]);
                assert!(
                    dot(edge, center_vec) > 0.0,
                    "Kante {i} hat falsche Umlaufrichtung (mirrored={})",
                    wcs.mirrored()
                );
            }
            // seiza muss das Polygon als konvex akzeptieren.
            let catalog = ObjectCatalog::default();
            assert!(
                catalog
                    .query_region(&SkyRegion::Polygon { vertices }, &ObjectQuery::default())
                    .is_ok()
            );
        }

        // 3-%-Vergrößerung prüfen: Abstand jeder Ecke zur Bildmitte wächst um Faktor ~1.03.
        let center = normal.center();
        let expanded = query_polygon(&normal);
        let (w, h) = (f64::from(normal.width), f64::from(normal.height));
        let raw_corners = [
            normal.image_to_sky(0.0, 0.0),
            normal.image_to_sky(w, 0.0),
            normal.image_to_sky(w, h),
            normal.image_to_sky(0.0, h),
        ];
        for (raw, exp) in raw_corners.iter().zip(&expanded) {
            let ratio = separation_deg(center, *exp) / separation_deg(center, *raw);
            assert!((ratio - 1.03).abs() < 0.005, "Vergrößerungsfaktor {ratio} statt ~1.03");
        }
    }

    #[test]
    fn outlines_keep_only_contours_wrap_ra_close_rings_and_thin_large_polygons() {
        let ellipse = ObjectGeometry {
            id: "test#ellipse".into(),
            source_record_id: "test".into(),
            role: GeometryRole::CatalogExtent,
            quality: GeometryQuality::Catalog,
            method: String::new(),
            evidence: String::new(),
            data: GeometryData::Ellipse {
                center_ra_deg: 10.0,
                center_dec_deg: 20.0,
                major_arcmin: 30.0,
                minor_arcmin: Some(15.0),
                position_angle_deg: Some(45.0),
            },
        };
        let point = ObjectGeometry {
            id: "test#point".into(),
            source_record_id: "test".into(),
            role: GeometryRole::CatalogExtent,
            quality: GeometryQuality::Catalog,
            method: String::new(),
            evidence: String::new(),
            data: GeometryData::Point { ra_deg: 10.0, dec_deg: 20.0 },
        };
        let small = ObjectGeometry {
            id: "test#outline-small".into(),
            source_record_id: "test".into(),
            role: GeometryRole::BrightnessLevel,
            quality: GeometryQuality::Catalog,
            method: String::new(),
            evidence: String::new(),
            data: GeometryData::OutlineSet {
                level: Some("1".into()),
                contours: vec![ObjectContour {
                    closed: true,
                    vertices: vec![(-0.5, 10.0), (0.5, 10.0), (360.0, 11.0)],
                }],
            },
        };
        let huge_vertices: Vec<(f64, f64)> = (0_u32..5_000)
            .map(|i| {
                let angle = f64::from(i) / 5_000.0 * std::f64::consts::TAU;
                (10.0 + angle.cos(), 20.0 + angle.sin())
            })
            .collect();
        let huge = ObjectGeometry {
            id: "test#outline-huge".into(),
            source_record_id: "test".into(),
            role: GeometryRole::BrightnessLevel,
            quality: GeometryQuality::Catalog,
            method: String::new(),
            evidence: String::new(),
            data: GeometryData::OutlineSet {
                level: Some("2".into()),
                contours: vec![ObjectContour { closed: true, vertices: huge_vertices }],
            },
        };

        let outlines = extract_outlines(vec![ellipse, point, small, huge]);
        assert_eq!(outlines.len(), 2);
        assert_eq!(outlines[0].len(), 4);
        assert_eq!(outlines[0].first(), outlines[0].last());
        assert!((outlines[0][0][0] - 359.5).abs() < 1e-12);
        assert!((outlines[0][2][0] - 0.0).abs() < 1e-12);

        assert_eq!(outlines[1].len(), MAX_OUTLINE_POINTS);
        assert_eq!(outlines[1].first(), outlines[1].last());
    }

    #[test]
    fn object_deduplication_merges_aliases_under_one_arcmin() {
        let make = |id: &str, code: &str, aliases: &[&str], ra: f64, dec: f64, score: f32| FieldObject {
            summary: ObjectSummary {
                id: id.into(),
                code: code.into(),
                name: None,
                kind: "hii-region",
                kind_label: "Emissionsnebel",
                constellation: "Schwan",
                ra,
                dec,
                magnitude: None,
                size_arcmin: None,
                distance_ly: None,
                aliases: aliases.iter().map(|s| (*s).into()).collect(),
            },
            base_score: score,
            position_angle: None,
            outlines: Vec::new(),
        };

        let merged = deduplicate_objects(vec![
            make("a", "NGC 6523", &["M 8"], 270.9, -24.38, 120.0),
            make("b", "Sh2-25", &["NGC 6523", "LBN 25"], 270.905, -24.38, 80.0),
            make("c", "NGC 6523", &[], 271.5, -24.38, 70.0),
        ]);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].summary.id, "a");
        assert_eq!(merged[0].summary.aliases, vec!["M 8", "Sh2-25", "LBN 25"]);
        assert_eq!(merged[1].summary.id, "c");
    }
}
