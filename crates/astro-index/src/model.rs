//! Datentypen, die Oberfläche und Index teilen. Serialisiert wird in camelCase.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Erzeugt eine Aufzählung mit festem Text je Wert (Datenbank und JSON benutzen denselben).
macro_rules! text_enum {
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name { $($(#[$vmeta])* #[serde(rename = $text)] $variant),+ }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self { $($name::$variant => $text),+ }
            }

            pub fn parse(text: &str) -> Option<$name> {
                Self::ALL.iter().copied().find(|value| value.as_str() == text)
            }
        }
    };
}

text_enum! {
    RootRole {
        /// Jeder direkte Unterordner ist ein Projekt.
        Library => "library",
        /// Ordner mit ausgelagerten Rohdaten, die zu Projekten gehören.
        Archive => "archive",
    }
}

text_enum! {
    ProjectKind { DeepSky => "deepsky", SolarSystem => "solarsystem", Other => "other" }
}

text_enum! {
    /// Stand eines Projekts. Abgeschlossen wird nur von Hand, neue Aufnahmen öffnen es wieder.
    ProjectStatus { Open => "open", Done => "done" }
}

text_enum! {
    LinkSource { Library => "library", Auto => "auto", User => "user" }
}

text_enum! {
    /// Aufgabe eines Bildes innerhalb des Projekts.
    ImageRole {
        /// Fertiges Bild.
        Final => "final",
        /// Gestacktes Ergebnis des Vorverarbeitungs-Skripts (`…_og.fit`).
        Stack => "stack",
        /// `process\lights.fit`: oft der einzige unbeschnittene Original-Stack.
        MasterStack => "masterstack",
        Starless => "starless",
        Starmask => "starmask",
        /// Einzelner Farb- oder Linienkanal (`LP_R`, `dbxtract_HA`, `S2_synt`).
        Channel => "channel",
        /// Zwischenstand der Bearbeitung (`result`, `r_…`, `cropped_…`, `pp_…`).
        Intermediate => "intermediate",
        /// Ableitung eines fertigen Bildes: Druck, Wallpaper, Discord, beschriftet, komprimiert.
        Derived => "derived",
        /// Stellvertreter einer langen Bildserie (z. B. 1.005 Sonnenbilder).
        Sequence => "sequence",
    }
}

text_enum! {
    FolderKind {
        Root => "root",
        Lights => "lights",
        Process => "process",
        /// Frühere Fassungen (`old`, `alt`).
        Old => "old",
        /// Ausgaben von Skripten (`dbxtract_output`) und Zwischenspeicher (`cache`).
        Output => "output",
        /// `darks`, `flats`, `biases`.
        Calibration => "calibration",
        /// `aussortiert` neben `lights`: Einzelaufnahmen, die nirgends mitzählen.
        Rejected => "rejected",
        Other => "other",
    }
}

text_enum! {
    /// Wo die Einzelaufnahmen eines Projekts liegen.
    LightsState {
        None => "none",
        /// Nur im Projektordner.
        Local => "local",
        /// Nur im Archiv, Laufwerk erreichbar.
        Archived => "archived",
        /// Im Projektordner und im Archiv.
        Both => "both",
        /// Nur im Archiv, Laufwerk nicht erreichbar.
        Offline => "offline",
        /// Ordner verschwunden, obwohl das Laufwerk da ist. Die Statistik bleibt erhalten.
        Missing => "missing",
    }
}

text_enum! {
    ScanPhase { Listing => "listing", Images => "images", Lights => "lights", Finishing => "finishing" }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RootConfig {
    pub path: PathBuf,
    pub role: RootRole,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RootStatus {
    pub id: i64,
    pub path: PathBuf,
    pub role: RootRole,
    pub online: bool,
    /// Kennung des Laufwerks (`\\?\Volume{…}\`), sobald der Ordner einmal erreichbar war.
    pub volume_guid: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterExposure {
    /// Wie im Dateikopf: `LP`, `IRCUT`, `Astro`. Ohne Angabe: leer.
    pub filter: String,
    pub seconds: f64,
    pub count: u32,
}

/// Doppelt vorhandene Aufnahmen (gleicher Dateiname und gleiche Größe) zählen immer nur einmal.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Exposure {
    pub seconds: f64,
    pub count: u32,
    /// Längste Belichtung zuerst.
    pub by_filter: Vec<FilterExposure>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageRef {
    pub id: i64,
    /// `Stack` oder `MasterStack`, wenn es noch kein fertiges Bild gibt.
    pub role: ImageRole,
    pub width: u32,
    pub height: u32,
    /// Ändert sich mit der Datei, damit Vorschaubilder neu geladen werden.
    pub modified_ms: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectCard {
    pub id: i64,
    /// Ordnername.
    pub name: String,
    /// Vom Nutzer vergebener Anzeigename.
    pub title: Option<String>,
    pub kind: ProjectKind,
    pub object_code: Option<String>,
    /// RA und Dec der Bildmitte, ersatzweise der Einzelaufnahmen.
    pub center: Option<(f64, f64)>,
    pub main_image: Option<ImageRef>,
    pub main_image_pinned: bool,
    pub image_count: u32,
    pub exposure: Exposure,
    pub nights: u32,
    pub first_night: Option<String>,
    pub last_night: Option<String>,
    pub lights: LightsState,
    /// Größe im Projektordner und in Archivordnern.
    pub library_bytes: u64,
    pub archive_bytes: u64,
    /// Jüngste Änderung an einem fertigen Bild, sonst an irgendeiner Datei.
    pub changed_ms: i64,
    pub status: ProjectStatus,
    /// Letzte Entscheidung des Nutzers über den Status in ms seit 1970, `None`: noch nie entschieden.
    pub status_ms: Option<i64>,
    /// Neue Aufnahmen haben das abgeschlossene Projekt wieder geöffnet (ms seit 1970).
    pub reopened_ms: Option<i64>,
    /// Aussortierte Aufnahmen. Sie stecken in keiner anderen Zahl dieser Karte.
    pub rejected: Exposure,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageRow {
    pub id: i64,
    /// Relativ zum Projektordner, mit `/`.
    pub rel_path: String,
    pub role: ImageRole,
    pub size_bytes: u64,
    pub modified_ms: i64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub filter: Option<String>,
    pub stack_count: Option<u32>,
    pub date_obs: Option<String>,
    pub program: Option<String>,
    pub wcs: Option<astro_sky::Wcs>,
    pub wcs_source: Option<String>,
    pub scale_arcsec: Option<f64>,
    pub north_angle: Option<f64>,
    pub field: Option<(f64, f64)>,
    pub history: Vec<String>,
    pub is_linear: Option<bool>,
    pub error: Option<String>,
}

/// Welche Aufnahmen [`crate::Library::light_summaries`] zusammenzählt.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LightQuery {
    /// Projekte, deren Aufnahmen zusammen zählen. Leer: alle.
    pub projects: Vec<i64>,
    /// Erste und letzte Nacht (`JJJJ-MM-TT`), beide eingeschlossen. `None`: offen.
    pub from: Option<String>,
    pub to: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LightSummary {
    pub seconds: f64,
    pub count: u32,
    /// Verschiedene Aufnahmenächte.
    pub nights: u32,
    pub first_night: Option<String>,
    pub last_night: Option<String>,
}

/// Eine Aufnahmenacht, je Filter, Einzelbelichtung und Gain eine Zeile.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRow {
    pub night: String,
    pub filter: String,
    pub exposure_s: f64,
    pub gain: Option<f64>,
    pub camera: Option<String>,
    pub count: u32,
    pub seconds: f64,
    pub temp_min_c: Option<f64>,
    pub temp_max_c: Option<f64>,
    /// Erste und letzte Aufnahme (UTC, ISO 8601).
    pub first: Option<String>,
    pub last: Option<String>,
    /// Mond, Höhe und Dunkelheit. `None`, wenn keiner Aufnahme Zeitpunkt und Koordinaten bekannt sind.
    pub sky: Option<SessionSky>,
}

/// Mond, Objekthöhe und Dunkelheit über die Aufnahmen einer Zeile, gerechnet mit `astro-night`. Ohne Aufnahmeort
/// (DWARF II) fehlen Höhen und Dunkelheit, der Mondabstand gilt dann vom Erdmittelpunkt aus.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSky {
    /// Mittlerer beleuchteter Anteil des Mondes, 0 bis 1.
    pub moon_illumination: f64,
    /// Kleinster Winkelabstand zwischen Mond und Objekt in Grad.
    pub moon_separation: f64,
    /// Anteil der Aufnahmen, bei denen der Mond über dem Horizont stand, 0 bis 1.
    pub moon_up: Option<f64>,
    /// Niedrigste und höchste Höhe des Objekts in Grad.
    pub altitude_min: Option<f64>,
    pub altitude_max: Option<f64>,
    /// Anteil der Aufnahmen in echter Nacht (Sonne unter −18°), 0 bis 1.
    pub dark: Option<f64>,
    /// Aufnahmen mit offensichtlich falschem Ort im Dateikopf. Gerechnet ist mit dem Ort der übrigen Aufnahmen dieser
    /// Nacht.
    pub site_corrected: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderRow {
    pub rel_path: String,
    pub kind: FolderKind,
    pub file_count: u32,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocationRow {
    pub id: i64,
    pub path: PathBuf,
    pub role: RootRole,
    pub link_source: LinkSource,
    /// Laufwerk erreichbar und Ordner vorhanden.
    pub available: bool,
    pub online: bool,
    pub size_bytes: u64,
    pub folders: Vec<FolderRow>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectDetail {
    pub card: ProjectCard,
    pub notes: String,
    /// Fertige Bilder zuerst, darin neueste zuerst.
    pub images: Vec<ImageRow>,
    /// Neueste Nacht zuerst.
    pub sessions: Vec<SessionRow>,
    pub locations: Vec<LocationRow>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PeriodRow {
    /// `JJJJ-MM` oder `JJJJ-MM-TT`.
    pub period: String,
    pub exposure: Exposure,
    /// Namen der beteiligten Projekte.
    pub projects: Vec<String>,
    /// Nur bei Nächten: beleuchteter Anteil des Mondes zur mittleren Aufnahmezeit, 0 bis 1.
    pub moon: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Statistics {
    pub exposure: Exposure,
    pub nights: u32,
    pub projects_with_lights: u32,
    pub cameras: Vec<FilterExposure>,
    /// Lückenlos vom ersten bis zum letzten Monat.
    pub months: Vec<PeriodRow>,
    /// Nur Nächte mit Aufnahmen, älteste zuerst.
    pub by_night: Vec<PeriodRow>,
    /// Mehrfach vorhandene Aufnahmen: überzählige Dateien und deren Größe.
    pub duplicate_files: u32,
    pub duplicate_bytes: u64,
    pub sky: SkyStatistics,
}

/// Unter welchem Himmel belichtet wurde: Mondlicht und Dunkelheit, je Filter. Doppelte Aufnahmen zählen einmal.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkyStatistics {
    /// Mond unter dem Horizont.
    pub moon_down: Exposure,
    /// Mond über dem Horizont, nach beleuchtetem Anteil: unter 25 %, 25 bis unter 50 %, 50 bis unter 75 %, ab 75 %.
    pub moon_up: Vec<Exposure>,
    /// Nach Sonnenhöhe, dunkelste Stufe zuerst. Stufen ohne Belichtung fehlen.
    pub darkness: Vec<DarknessExposure>,
    /// Ohne Aufnahmeort, Zeitpunkt oder Koordinaten, also nicht eingeordnet.
    pub unknown: Exposure,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DarknessExposure {
    pub darkness: astro_night::Darkness,
    pub exposure: Exposure,
}

/// Grafik einer Aufnahmenacht eines Projekts: Höhen, Dämmerung und Aufnahmen. Enthält keinen Aufnahmeort.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NightChart {
    pub night: String,
    /// Dargestellter Zeitraum in ms seit 1970.
    pub from_ms: i64,
    pub to_ms: i64,
    /// Ohne Aufnahmeort `None`, `curve` ist dann leer.
    pub twilight: Option<astro_night::Twilight>,
    pub curve: Vec<astro_night::CurvePoint>,
    /// Aufnahmen der Nacht nach Zeit, doppelte nur einmal.
    pub frames: Vec<NightFrame>,
    /// Mond zur mittleren Aufnahmezeit.
    pub moon_illumination: f64,
    pub moon_waxing: bool,
    /// Wie [`SessionSky::site_corrected`], über alle Aufnahmen der Grafik.
    pub site_corrected: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NightFrame {
    pub file_name: String,
    /// Mit dem Namen zusammen die Kennung der Aufnahme.
    pub size_bytes: u64,
    /// Beginn der Belichtung in ms seit 1970.
    pub start_ms: i64,
    pub seconds: f64,
    pub filter: String,
}

/// Welche Einzelaufnahmen gemessen werden sollen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QualityScope {
    /// Alle noch nicht gemessenen eines Projekts.
    Project(i64),
    /// Was die App von selbst misst: noch nicht gemessene Aufnahmen, die nach dem Bestand dazukamen
    /// (`light_seen.first_ms > 0`), und alle, deren Messung von einer älteren Fassung stammt.
    New,
    /// Alle noch nicht gemessenen.
    All,
}

/// Wie viele Einzelaufnahmen gemessen sind, doppelte und aussortierte nicht mitgezählt.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QualityCounts {
    pub total: u32,
    /// Mit dieser oder einer neueren Fassung gemessen, auch wenn die Datei nicht lesbar war.
    pub measured: u32,
    /// Ungemessen und gerade erreichbar.
    pub pending: u32,
}

/// Eine Einzelaufnahme, deren Qualität sich messen lässt: eine erreichbare Kopie, Bibliothek vor Archiv.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QualityTarget {
    pub project_id: i64,
    pub file_name: String,
    pub size_bytes: u64,
    pub path: PathBuf,
}

/// Messwerte einer Einzelaufnahme für die Projektseite.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LightQuality {
    /// Kopie, die sich am besten lesen lässt: erreichbar vor nicht erreichbar, dann Bibliothek vor Archiv.
    pub light_id: i64,
    pub file_name: String,
    pub size_bytes: u64,
    pub night: Option<String>,
    /// Beginn der Belichtung in ms seit 1970.
    pub start_ms: Option<i64>,
    pub filter: String,
    pub exposure_s: f64,
    pub gain: Option<f64>,
    pub camera: Option<String>,
    /// Eine Kopie ist gerade erreichbar, bei aussortierten eine in `aussortiert`.
    pub reachable: bool,
    /// `None`: noch nicht oder mit einer älteren Fassung gemessen.
    pub quality: Option<astro_quality::FrameQuality>,
    /// Die Datei ließ sich nicht messen.
    pub error: Option<String>,
    /// Liegt in `aussortiert` (mindestens eine Kopie).
    pub rejected: bool,
    /// Vom Nutzer durchgesehen und behalten.
    pub kept: bool,
}

/// Bild, dessen Koordinaten die App neu bestimmen soll, weil seine Datei überschrieben wurde.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SolveTarget {
    pub image_id: i64,
    pub project_id: i64,
    /// Relativ zum Projektordner.
    pub rel_path: String,
}

/// Was aus der App verschwindet, wenn der Nutzer Ordner aus den Einstellungen entfernt. Dateien bleiben immer liegen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemovalImpact {
    /// Projekte, deren letzter Ordner wegfällt.
    pub projects: u32,
    /// Davon mit Angaben des Nutzers, die sich die App merkt.
    pub titles: u32,
    pub notes: u32,
    pub statuses: u32,
    /// Festgelegte Hauptbilder in den entfernten Ordnern, auch in Projekten, die bleiben. Auch sie merkt sich die App.
    pub pinned_images: u32,
    /// Bilder und Einzelaufnahmen in den entfernten Ordnern, auch in Projekten, die bleiben.
    pub images: u32,
    pub lights: u32,
}

/// Wo eine bekannte Einzelaufnahme liegt, in absteigendem Rang.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LightPlace {
    /// In einem lights-Ordner der Bibliothek.
    Library,
    /// In einem lights-Ordner eines Archivs, auch wenn das Laufwerk gerade fehlt.
    Archive,
    Rejected,
    /// War einmal da, ist aber aus allen Ordnern verschwunden.
    Gone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KnownLight {
    pub place: LightPlace,
    /// `None` bei [`LightPlace::Gone`].
    pub project_id: Option<i64>,
}

/// Einzelaufnahmen, die in mehreren Ordnern liegen (gleicher Name, gleiche Größe).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateLights {
    /// Bibliothek zuerst.
    pub folders: Vec<DuplicateFolder>,
    /// Gemeinsame Dateien, einfach gezählt.
    pub files: u32,
    pub bytes: u64,
    /// Platz, den die überzähligen Kopien belegen.
    pub extra_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateFolder {
    pub project_id: i64,
    pub light_set_id: i64,
    pub path: PathBuf,
    pub role: RootRole,
    /// Laufwerk erreichbar und Ordner vorhanden.
    pub available: bool,
    /// Alle Einzelaufnahmen in diesem Ordner, auch nicht doppelte.
    pub files: u32,
}

/// Eine Bilddatei für den Inhaltsvergleich.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageFile {
    pub image_id: i64,
    pub project_id: i64,
    pub path: PathBuf,
    pub size_bytes: u64,
    /// Rolle im Projekt wie in [`ImageRole`], als Text.
    pub role: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeRow {
    pub letter: String,
    pub label: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
    /// `Some(true)` bei mechanischen Festplatten.
    pub is_hdd: Option<bool>,
    /// Belegung durch die eingerichteten Ordner.
    pub astro_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageProject {
    pub id: i64,
    pub name: String,
    pub lights: LightsState,
    pub locations: Vec<LocationRow>,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageOverview {
    pub volumes: Vec<VolumeRow>,
    /// Größte zuerst.
    pub projects: Vec<StorageProject>,
}

/// Einzelaufnahmen eines Ordners samt Dateinamen, für Archivieren und Aufräumen.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LightSetFiles {
    pub light_set_id: i64,
    pub project_id: i64,
    pub location_id: i64,
    /// Absoluter Pfad des Ordners mit den Einzelaufnahmen.
    pub path: PathBuf,
    /// Projekt- oder Archivordner, zu dem er gehört.
    pub location_path: PathBuf,
    /// Relativ zum Projekt- oder Archivordner, mit `/`. Leer: der Ordner selbst.
    pub rel_path: String,
    pub root_id: i64,
    pub root_role: RootRole,
    /// Laufwerk erreichbar, Ordner vorhanden und nicht als fehlend markiert.
    pub available: bool,
    /// Ordner `aussortiert`.
    pub rejected: bool,
    /// Dateiname und Größe, nach Namen sortiert.
    pub files: Vec<(String, u64)>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgress {
    pub phase: ScanPhase,
    /// Ordner, der gerade gelesen wird.
    pub current: String,
    pub done: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanIssue {
    pub path: PathBuf,
    pub message: String,
}

/// Zwei Projekte sind eines geworden: `from` gibt es nicht mehr.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergedProject {
    pub from: i64,
    pub into: i64,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanReport {
    pub projects: u32,
    pub images: u32,
    pub lights: u32,
    /// Tatsächlich gelesene Dateiköpfe. 0, wenn sich nichts geändert hat.
    pub headers_read: u32,
    /// Einzelaufnahmen, die bei diesem Einlesen zum ersten Mal auftauchten (ohne den Bestand neuer Ordner).
    pub new_lights: u32,
    /// Abgeschlossene Projekte, die neue Aufnahmen wieder geöffnet haben.
    pub reopened: Vec<i64>,
    /// Zusammengelegte Projekte in der Reihenfolge, in der es geschah. Eine offene Seite folgt damit zum verbliebenen.
    pub merged: Vec<MergedProject>,
    pub issues: Vec<ScanIssue>,
    /// Ordner, die sich nicht vollständig lesen ließen. Was der Index darunter kennt, bleibt unverändert.
    pub unread: Vec<PathBuf>,
    pub offline_roots: Vec<PathBuf>,
    pub cancelled: bool,
    pub duration_ms: u64,
}

/// Standort auf einer Karte. Enthält den Ort selbst nicht, nur Abstände.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceCard {
    /// `site.id` des Aufnahmeorts, der den Standort bildet.
    pub id: i64,
    pub name: Option<String>,
    pub roof: bool,
    /// Ab Nord über Ost.
    pub directions: [astro_plan::DirectionChoice; astro_plan::DIRECTIONS],
    pub is_default: bool,
    /// Vom Nutzer selbst auf der Karte gesetzt (lässt sich verschieben und löschen).
    pub manual: bool,
    pub nights: u32,
    pub frames: u32,
    pub first_night: Option<String>,
    pub last_night: Option<String>,
    /// Abstand zum voreingestellten Standort.
    pub distance_km: f64,
}

/// Standort, den die App für Aufnahmen ohne Ortsangabe annimmt.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssumedPlace {
    /// Standort wie in `PlaceCard::id`. `None`: Es gibt noch keinen Standort.
    pub place: Option<i64>,
    /// Aufnahmen dieses Projekts ohne eigene Ortsangabe, jede einmal gezählt. Aussortierte zählen nicht.
    pub frames: u32,
    /// Vom Nutzer gewählt statt angenommen
    pub manual: bool,
}

/// Genauer Ort eines Standorts. **Nur für die Kartenansicht**, sonst verlässt der Ort das Crate nie.
#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlacePosition {
    pub id: i64,
    pub latitude: f64,
    pub longitude: f64,
}

impl std::fmt::Debug for PlacePosition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlacePosition").field("id", &self.id).finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceSettings {
    pub name: Option<String>,
    pub roof: bool,
    pub directions: [astro_plan::DirectionChoice; astro_plan::DIRECTIONS],
}

/// Wohin an einem Standort schon fotografiert wurde.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlaceSky {
    /// Je Aufnahme eine Richtung.
    pub sights: Vec<astro_plan::Sight>,
    /// Zusammenhängende Aufnahmereihen, auf höchstens 24 Punkte ausgedünnt, für die Grafik.
    pub tracks: Vec<Vec<astro_plan::Sight>>,
}

/// Bildausschnitt, Felder wie `FramePlan` in `src/lib/planung/rahmen.ts`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FramePlan {
    /// RA und Dec in Grad (J2000).
    pub center: (f64, f64),
    pub rotation: f64,
    pub columns: u8,
    pub rows: u8,
    pub overlap: f64,
    /// Kennung des Teleskops, für das der Ausschnitt geplant ist. Fehlt bei älteren Einträgen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
}

/// Eintrag der Merkliste.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Wish {
    pub id: i64,
    pub object_id: Option<String>,
    pub title: String,
    pub code: Option<String>,
    pub ra: f64,
    pub dec: f64,
    pub note: String,
    pub frame: Option<FramePlan>,
    pub added_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewWish {
    pub object_id: Option<String>,
    pub title: String,
    pub code: Option<String>,
    pub ra: f64,
    pub dec: f64,
    pub note: Option<String>,
    pub frame: Option<FramePlan>,
}
