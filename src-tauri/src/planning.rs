//! Befehle des Bereichs „Planung“: Standorte, was heute geht, offene Projekte, Jahreskurve, Merkliste, Wetter.
//!
//! Die Oberfläche bekommt nie Breite oder Länge eines Standorts, nur Höhen, Zeiten und Richtungen.

use crate::error::AppError;
use crate::net;
use crate::state::AppState;
use crate::weather::{self, ClearSpan, Forecast, NightClouds, WeatherCache};
use astro_index::Library;
use astro_index::model::{
    AssumedPlace, Exposure, NewWish, PlaceCard, PlaceSettings, PlaceSky, ProjectKind, ProjectStatus, Wish,
};
use astro_index::planning::GOAL_RANGE;
use astro_index::rules::normalize_code;
use astro_night::{Equatorial, Site, julian_day, sun_position};
use astro_plan::{
    DIRECTIONS, DirectionChoice, FilterChoice, HorizonFrame, NightSky, PlanNight, Rating, RatingInput,
    SECTOR_DEG, SECTORS, Scope, SeenSector, Sight, SkyWindow, TargetClass, TargetNight, YearCurve, YearSky, Zone,
    appeal, field_fill, horizon_frame, night_of, rate,
};
use astro_sky::{ObjectSummary, PlanTarget, Wcs, separation_deg};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use tauri::State;

type Result<T> = std::result::Result<T, AppError>;

/// Darunter plant die App nie, dort stört der Dunst zu sehr.
pub const MIN_ALTITUDE_DEG: f64 = 20.0;
/// Ziele mit weniger nutzbarer Zeit stehen nicht in der Liste.
pub const MIN_USABLE_MS: i64 = 30 * 60 * 1_000;
/// Abstand der Punkte in den Höhenkurven.
pub const CURVE_STEP_MS: i64 = 10 * 60 * 1_000;
/// Einstellung: `1`, wenn der Nutzer das Wetter eingeschaltet hat.
pub const WEATHER_SETTING: &str = "wetter";

const HOUR_MS: i64 = 60 * 60 * 1_000;
const MS_PER_DAY: i64 = 86_400_000;
const MAX_OFFSET_DAYS: u64 = 400;
const MAX_OFFSET_MS: u64 = MAX_OFFSET_DAYS * (MS_PER_DAY as u64);
const MAX_WEATHER_BYTES: usize = 2 * 1024 * 1024;
const YEAR_NIGHTS: u32 = 73;
const YEAR_STEP_DAYS: u32 = 5;
const WEATHER_NIGHTS: i64 = 7;
const MAX_DARK_SEARCH_NIGHTS: i64 = 200;
/// Einstellung: eigene Vorgaben für die Zielzeit je Objektart als JSON.
const GOALS_SETTING: &str = "zielzeiten";
const MATCH_SEPARATION_DEG: f64 = 0.1;

const MISSING_PLACE_MESSAGE: &str = "Für die Planung fehlt ein Standort. Er kommt aus deinen Aufnahmen, sobald die App welche mit Ortsangabe kennt.";
const NOT_DARK_MESSAGE: &str = "In dieser Nacht wird es an diesem Standort nicht dunkel.";

#[derive(Default)]
pub struct PlanState {
    pub weather: WeatherCache,
}

/// Was über eine der acht Himmelsrichtungen bekannt ist.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectionState {
    pub choice: DirectionChoice,
    /// Tiefste sicher freie Höhe aus den Aufnahmen. `None`: Dorthin ging noch nie eine.
    pub seen_from: Option<f64>,
    pub frames: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceDetail {
    pub card: PlaceCard,
    /// 36 Abschnitte zu 10° ab Nord über Ost.
    pub sectors: Vec<Option<SeenSector>>,
    /// Acht Richtungen ab Nord über Ost.
    pub directions: Vec<DirectionState>,
    pub tracks: Vec<Vec<Sight>>,
    pub min_altitude: f64,
}

/// Ein Ziel in der Liste „Heute“.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TonightTarget {
    pub object: astro_sky::ObjectSummary,
    pub filter: FilterChoice,
    pub class: TargetClass,
    /// Eigene Projekte zu diesem Objekt, leer bei neuen Zielen.
    pub projects: Vec<i64>,
    /// Projekt, auf dessen Hauptbild das Ziel nebenbei mit drauf ist. Nur bei Zielen ohne eigenes Projekt.
    pub inside: Option<i64>,
    /// Zeit im sicher freien Teil des Himmels.
    pub sure: TargetNight,
    /// Zusätzliche Zeit in Richtungen, in die noch nie fotografiert wurde.
    pub new: TargetNight,
    /// `true`, wenn `sure` mindestens [`MIN_USABLE_MS`] hat. Sonst gilt die Bewertung für `sure` und `new` zusammen.
    pub certain: bool,
    pub rating: Rating,
    /// Anteil am Bildfeld, über 1 braucht es ein Mosaik.
    pub fill: Option<f64>,
    /// Höhe in Grad (auf 0,1 gerundet) zu jedem Zeitpunkt des Rasters in [`Tonight`].
    pub altitudes: Vec<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tonight {
    pub place: PlaceCard,
    pub night: PlanNight,
    /// Laufende oder nächste Nacht nach dem Kalender, auch wenn es darin nicht dunkel wird.
    pub running_night: String,
    /// Raster der Kurven: von Sonnenuntergang bis Sonnenaufgang alle `step_ms`, letzter Punkt bei `to_ms`.
    pub from_ms: i64,
    pub to_ms: i64,
    pub step_ms: i64,
    /// Höhe des Mondes auf demselben Raster.
    pub moon: Vec<f32>,
    /// Zuerst die sicheren, darin nach Bewertung absteigend.
    pub targets: Vec<TonightTarget>,
    /// `false`, solange die Kataloge fehlen. `targets` ist dann leer.
    pub catalog_ready: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterGoal {
    /// Wie im Dateikopf, in Großbuchstaben.
    pub filter: String,
    pub seconds: f64,
    pub goal_seconds: u32,
    /// `true`: Vorschlag nach Objektart, vom Nutzer nicht geändert.
    pub suggested: bool,
}

/// Vorgeschlagene Zielzeit je Objektart in Sekunden. Gilt für Projekte ohne eigene Zielzeit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalDefaults {
    pub cluster: u32,
    pub bright: u32,
    pub faint: u32,
}

impl Default for GoalDefaults {
    fn default() -> GoalDefaults {
        GoalDefaults {
            cluster: TargetClass::Cluster.goal().0,
            bright: TargetClass::Bright.goal().0,
            faint: TargetClass::Faint.goal().0,
        }
    }
}

impl GoalDefaults {
    fn of(&self, class: TargetClass) -> u32 {
        match class {
            TargetClass::Cluster => self.cluster,
            TargetClass::Bright => self.bright,
            TargetClass::Faint => self.faint,
        }
    }

    fn valid(&self) -> bool {
        [self.cluster, self.bright, self.faint].iter().all(|seconds| GOAL_RANGE.contains(seconds))
    }

    /// Fehlt die Einstellung oder ist sie unbrauchbar, gelten die eingebauten Vorgaben.
    fn parse(stored: Option<&str>) -> GoalDefaults {
        stored
            .and_then(|text| serde_json::from_str::<GoalDefaults>(text).ok())
            .filter(GoalDefaults::valid)
            .unwrap_or_default()
    }
}

/// Offenes Projekt in „Weiter belichten“.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenProject {
    pub project: i64,
    pub class: TargetClass,
    pub filters: Vec<FilterGoal>,
    pub sure: TargetNight,
    pub new: TargetNight,
    pub altitudes: Vec<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenProjects {
    pub place: PlaceCard,
    pub night: PlanNight,
    pub from_ms: i64,
    pub to_ms: i64,
    pub step_ms: i64,
    pub moon: Vec<f32>,
    /// Zuerst, was heute am längsten sicher geht. Mit erreichter Zielzeit ans Ende.
    pub projects: Vec<OpenProject>,
}

/// Was eine Stelle am Himmel in einer Nacht hergibt.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpotNight {
    pub sure: TargetNight,
    pub new: TargetNight,
    /// Wie bei [`TonightTarget`].
    pub certain: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct YearPlan {
    pub sure: YearCurve,
    /// Sicherer und neuer Himmel zusammen.
    pub open: YearCurve,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WeatherNight {
    pub night: String,
    pub from_ms: i64,
    pub to_ms: i64,
    pub moon_illumination: f64,
    /// `None`, wenn die Vorhersage nicht so weit reicht.
    pub clouds: Option<NightClouds>,
    /// Fenster mit wahrscheinlich klarem Himmel, leer bei bedeckter Nacht. `None` wie bei `clouds`.
    pub clear: Option<Vec<ClearSpan>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WeatherView {
    pub forecast: Forecast,
    /// Sieben Nächte ab heute.
    pub nights: Vec<WeatherNight>,
}

#[tauri::command(async)]
pub fn plan_places(state: State<'_, AppState>) -> Result<Vec<PlaceCard>> {
    Ok(state.library.places()?)
}

#[tauri::command(async)]
pub fn plan_place(state: State<'_, AppState>, place: i64) -> Result<PlaceDetail> {
    let sky = state.library.place_sky(place)?;
    let card = state
        .library
        .places()?
        .into_iter()
        .find(|card| card.id == place)
        .ok_or_else(|| astro_index::IndexError::NotFound(format!("Standort {place}")))?;
    Ok(build_place_detail(card, sky))
}

#[tauri::command(async)]
pub fn plan_save_place(state: State<'_, AppState>, place: i64, settings: PlaceSettings) -> Result<()> {
    Ok(state.library.set_place(place, &settings)?)
}

#[tauri::command(async)]
pub fn plan_default_place(state: State<'_, AppState>, place: i64) -> Result<()> {
    Ok(state.library.set_default_place(place)?)
}

/// Was lohnt sich in dieser Nacht? Ohne `place` gilt der voreingestellte Standort, ohne `night` die laufende oder nächste.
#[tauri::command(async)]
pub fn plan_tonight(state: State<'_, AppState>, place: Option<i64>, night: Option<String>) -> Result<Tonight> {
    let (place_card, site) = resolve_place_card_and_site(&state.library, place)?;
    let now_ms = crate::archive::now_ms();
    let scope = crate::scopes::active(&state.library)?;
    let Some(catalog) = state.catalog() else {
        return build_tonight(TonightInput {
            place: place_card,
            site,
            sky: PlaceSky::default(),
            night,
            now_ms,
            catalog_ready: false,
            curated: Vec::new(),
            projects: Vec::new(),
            scope,
        });
    };
    let sky = state.library.place_sky(place_card.id)?;
    let curated = catalog.plan_targets().targets;
    let raw_projects = state.library.projects()?;
    let mut projects = Vec::new();
    for card in raw_projects {
        if card.kind != ProjectKind::DeepSky {
            continue;
        }
        let object = card.object_code.as_deref().and_then(|code| catalog.resolve(code));
        let main_wcs = match card.main_image {
            Some(main) => state.library.image_wcs(main.id)?,
            None => None,
        };
        projects.push(TonightProjectInput { id: card.id, exposure: card.exposure, object, main_wcs });
    }
    build_tonight(TonightInput {
        place: place_card,
        site,
        sky,
        night,
        now_ms,
        catalog_ready: true,
        curated,
        projects,
        scope,
    })
}

/// Die nächsten sieben Nächte für die Zeitleiste. Steht auch ohne Wetter und ohne Netz.
#[tauri::command(async)]
pub fn plan_week(state: State<'_, AppState>, place: Option<i64>) -> Result<Vec<PlanNight>> {
    Ok(build_week(resolve_place_site(&state.library, place)?, crate::archive::now_ms()))
}

/// Offene Projekte mit Ist- und Zielzeit und der in dieser Nacht möglichen Zeit.
#[tauri::command(async)]
pub fn plan_projects(state: State<'_, AppState>, place: Option<i64>, night: Option<String>) -> Result<OpenProjects> {
    let (place_card, site) = resolve_place_card_and_site(&state.library, place)?;
    let sky = state.library.place_sky(place_card.id)?;
    let raw_projects = state.library.projects()?;
    let goals = state.library.goals()?;
    let defaults = GoalDefaults::parse(state.library.setting(GOALS_SETTING)?.as_deref());
    let catalog = state.catalog();
    let mut projects = Vec::new();
    let mut has_resolved_object = false;
    for card in raw_projects {
        if card.kind != ProjectKind::DeepSky || card.status != ProjectStatus::Open {
            continue;
        }
        // Ordner, die nur Stacks enthalten, lassen sich nicht weiter belichten.
        if card.exposure.seconds <= 0.0 && !goals.contains_key(&card.id) {
            continue;
        }
        let Some(center) = card.center else { continue };
        if !is_valid_equatorial(center.0, center.1) {
            continue;
        }
        let object = catalog
            .as_ref()
            .and_then(|cat| card.object_code.as_deref().and_then(|code| cat.resolve(code)));
        if object.is_some() {
            has_resolved_object = true;
        }
        let display_name = card.title.unwrap_or(card.name);
        projects.push(OpenProjectInput {
            id: card.id,
            display_name,
            center,
            exposure: card.exposure,
            object,
        });
    }
    let curated = if has_resolved_object {
        catalog.as_ref().map(|cat| cat.plan_targets().targets).unwrap_or_default()
    } else {
        Vec::new()
    };
    build_open_projects(OpenProjectsInput {
        place: place_card,
        site,
        sky,
        night,
        now_ms: crate::archive::now_ms(),
        curated,
        projects,
        goals,
        defaults,
    })
}

/// Dasselbe wie in „Heute“ für beliebige Stellen (RA und Dec in Grad), in derselben Reihenfolge. Die Merkliste enthält auch
/// Stellen, die zu keinem Katalogobjekt gehören.
#[tauri::command(async)]
pub fn plan_spots(
    state: State<'_, AppState>,
    place: Option<i64>,
    night: Option<String>,
    spots: Vec<(f64, f64)>,
) -> Result<Vec<SpotNight>> {
    let (place_card, site) = resolve_place_card_and_site(&state.library, place)?;
    let sky = state.library.place_sky(place_card.id)?;
    let night_sky = resolve_night(night.as_deref(), site, crate::archive::now_ms())?;
    let window = SkyWindow::learn(&sky.sights, place_card.directions, place_card.roof, MIN_ALTITUDE_DEG);
    spots
        .into_iter()
        .map(|(ra, dec)| {
            let target = validate_coordinates(ra, dec)?;
            let sure = night_sky.evaluate(target, |az, alt| window.zone(az, alt) == Zone::Sure);
            let new = night_sky.evaluate(target, |az, alt| window.zone(az, alt) == Zone::New);
            Ok(SpotNight { certain: sure.usable_ms >= MIN_USABLE_MS, sure, new })
        })
        .collect()
}

/// Jahreskurve einer Stelle am Himmel: 73 Nächte, eine alle fünf Tage, ab dem 1. Januar des laufenden Jahres.
#[tauri::command(async)]
pub fn plan_year(state: State<'_, AppState>, place: Option<i64>, ra: f64, dec: f64) -> Result<YearPlan> {
    let target = validate_coordinates(ra, dec)?;
    let (place_card, site) = resolve_place_card_and_site(&state.library, place)?;
    let sky = state.library.place_sky(place_card.id)?;
    build_year_plan(&place_card, site, &sky, target, crate::archive::now_ms())
}

/// Horizontrahmen für den Zeitregler im Himmel.
#[tauri::command(async)]
pub fn plan_horizon(state: State<'_, AppState>, place: Option<i64>, unix_ms: i64) -> Result<HorizonFrame> {
    let now_ms = crate::archive::now_ms();
    validate_horizon_time(unix_ms, now_ms)?;
    let site = resolve_place_site(&state.library, place)?;
    build_horizon(site, unix_ms, now_ms)
}

#[tauri::command(async)]
pub fn plan_set_goal(state: State<'_, AppState>, project: i64, filter: String, seconds: Option<u32>) -> Result<()> {
    Ok(state.library.set_goal(project, &filter, seconds)?)
}

#[tauri::command(async)]
pub fn plan_goal_defaults(state: State<'_, AppState>) -> Result<GoalDefaults> {
    Ok(GoalDefaults::parse(state.library.setting(GOALS_SETTING)?.as_deref()))
}

/// Eigene Vorgaben für die Zielzeiten, `None` stellt die eingebauten wieder her.
#[tauri::command(async)]
pub fn plan_set_goal_defaults(state: State<'_, AppState>, defaults: Option<GoalDefaults>) -> Result<GoalDefaults> {
    let defaults = defaults.unwrap_or_default();
    if !defaults.valid() {
        return Err(AppError::message("Eine Zielzeit liegt zwischen 10 Minuten und 100 Stunden"));
    }
    let text = serde_json::to_string(&defaults).map_err(|error| AppError::message(error.to_string()))?;
    state.library.set_setting(GOALS_SETTING, &text)?;
    Ok(defaults)
}

/// Standort, den die App für Aufnahmen dieses Projekts ohne Ortsangabe annimmt. `None`: Alle nennen ihren Ort selbst.
#[tauri::command(async)]
pub fn plan_assumed_place(state: State<'_, AppState>, project: i64) -> Result<Option<AssumedPlace>> {
    Ok(state.library.assumed_place(project)?)
}

#[tauri::command(async)]
pub fn plan_set_assumed_place(state: State<'_, AppState>, project: i64, place: i64) -> Result<()> {
    Ok(state.library.set_assumed_place(project, place)?)
}

#[tauri::command(async)]
pub fn plan_wishes(state: State<'_, AppState>) -> Result<Vec<Wish>> {
    Ok(state.library.wishes()?)
}

#[tauri::command(async)]
pub fn plan_save_wish(state: State<'_, AppState>, wish: NewWish) -> Result<i64> {
    Ok(state.library.save_wish(&wish, crate::archive::now_ms())?)
}

#[tauri::command(async)]
pub fn plan_update_wish(state: State<'_, AppState>, wish: Wish) -> Result<()> {
    Ok(state.library.update_wish(&wish)?)
}

#[tauri::command(async)]
pub fn plan_remove_wish(state: State<'_, AppState>, id: i64) -> Result<()> {
    Ok(state.library.remove_wish(id)?)
}

#[tauri::command(async)]
pub fn plan_weather_enabled(state: State<'_, AppState>) -> Result<bool> {
    weather_enabled(&state.library)
}

#[tauri::command(async)]
pub fn plan_set_weather(state: State<'_, AppState>, enabled: bool) -> Result<()> {
    Ok(state.library.set_setting(WEATHER_SETTING, if enabled { "1" } else { "0" })?)
}

/// Bewölkung für den Standort. `None`, solange das Wetter ausgeschaltet ist, dann geht auch keine Anfrage hinaus.
#[tauri::command]
pub async fn plan_weather(state: State<'_, AppState>, place: Option<i64>) -> Result<Option<WeatherView>> {
    if std::env::var_os("STARGAZING_OFFLINE").is_some() || !weather_enabled(&state.library)? {
        return Ok(None);
    }
    let site = resolve_place_site(&state.library, place)?;
    let now_ms = crate::archive::now_ms();
    let Some(forecast) = weather::load(true, site, &state.planning.weather, now_ms, fetch_weather_body).await?
    else {
        return Ok(None);
    };
    let nights = build_weather_nights(&forecast, site, now_ms);
    Ok(Some(WeatherView { forecast, nights }))
}

struct TonightProjectInput {
    id: i64,
    exposure: Exposure,
    object: Option<ObjectSummary>,
    main_wcs: Option<Wcs>,
}

struct TonightInput {
    place: PlaceCard,
    site: Site,
    sky: PlaceSky,
    night: Option<String>,
    now_ms: i64,
    catalog_ready: bool,
    curated: Vec<PlanTarget>,
    projects: Vec<TonightProjectInput>,
    scope: &'static Scope,
}

struct OpenProjectInput {
    id: i64,
    display_name: String,
    center: (f64, f64),
    exposure: Exposure,
    object: Option<ObjectSummary>,
}

struct OpenProjectsInput {
    place: PlaceCard,
    site: Site,
    sky: PlaceSky,
    night: Option<String>,
    now_ms: i64,
    curated: Vec<PlanTarget>,
    projects: Vec<OpenProjectInput>,
    goals: HashMap<i64, BTreeMap<String, u32>>,
    defaults: GoalDefaults,
}

struct ProjectFootprint<'a> {
    project_id: i64,
    wcs: &'a Wcs,
    field_area: f64,
}

struct IndexedObject {
    id: String,
    code_norm: String,
    aliases_norm: Vec<String>,
    ra: f64,
    dec: f64,
}

impl IndexedObject {
    fn from_summary(object: &ObjectSummary) -> IndexedObject {
        let code_norm = normalize_code(&object.code);
        let aliases_norm = object
            .aliases
            .iter()
            .map(|alias| normalize_code(alias))
            .filter(|alias| !alias.is_empty())
            .collect();
        IndexedObject {
            id: object.id.clone(),
            code_norm,
            aliases_norm,
            ra: object.ra,
            dec: object.dec,
        }
    }

    fn matches(&self, other: &IndexedObject) -> bool {
        if !self.id.is_empty() && self.id == other.id {
            return true;
        }
        if !self.code_norm.is_empty()
            && (self.code_norm == other.code_norm
                || other.aliases_norm.contains(&self.code_norm))
        {
            return true;
        }
        if !other.code_norm.is_empty() && self.aliases_norm.contains(&other.code_norm) {
            return true;
        }
        separation_deg((self.ra, self.dec), (other.ra, other.dec)) <= MATCH_SEPARATION_DEG
    }
}

fn weather_enabled(library: &Library) -> Result<bool> {
    Ok(library.setting(WEATHER_SETTING)?.as_deref() == Some("1"))
}

fn pick_default_place(places: Vec<PlaceCard>) -> Result<PlaceCard> {
    let mut iter = places.into_iter();
    let first = iter.next().ok_or_else(|| AppError::message(MISSING_PLACE_MESSAGE))?;
    if first.is_default {
        return Ok(first);
    }
    Ok(iter.find(|card| card.is_default).unwrap_or(first))
}

fn resolve_place_card_and_site(library: &Library, place: Option<i64>) -> Result<(PlaceCard, Site)> {
    match place {
        Some(id) => {
            let site = library.place_site(id)?;
            let card = library
                .places()?
                .into_iter()
                .find(|card| card.id == id)
                .ok_or_else(|| astro_index::IndexError::NotFound(format!("Standort {id}")))?;
            Ok((card, site))
        }
        None => {
            let card = pick_default_place(library.places()?)?;
            let site = library.place_site(card.id)?;
            Ok((card, site))
        }
    }
}

fn resolve_place_site(library: &Library, place: Option<i64>) -> Result<Site> {
    match place {
        Some(id) => Ok(library.place_site(id)?),
        None => {
            let card = pick_default_place(library.places()?)?;
            Ok(library.place_site(card.id)?)
        }
    }
}

fn not_dark_error() -> AppError {
    AppError::message(NOT_DARK_MESSAGE)
}

fn parse_u32_digits(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() {
        return None;
    }
    let mut value: u32 = 0;
    for &byte in bytes {
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(u32::from(byte - b'0'))?;
    }
    Some(value)
}

fn is_leap_year(year: u32) -> bool {
    (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400)
}

fn days_in_month(year: u32, month: u32) -> Option<u32> {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Some(31),
        4 | 6 | 9 | 11 => Some(30),
        2 => Some(if is_leap_year(year) { 29 } else { 28 }),
        _ => None,
    }
}

fn parse_date_ymd(text: &str) -> Option<(u32, u32, u32)> {
    let bytes = text.trim().as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year = parse_u32_digits(&bytes[0..4])?;
    let month = parse_u32_digits(&bytes[5..7])?;
    let day = parse_u32_digits(&bytes[8..10])?;
    if !(1000..=3000).contains(&year) {
        return None;
    }
    let max_day = days_in_month(year, month)?;
    if day == 0 || day > max_day {
        return None;
    }
    Some((year, month, day))
}

fn days_from_civil(year: u32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch.saturating_add(719_468);
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}

fn add_days_ymd(date: &str, delta: i64) -> Option<String> {
    let (year, month, day) = parse_date_ymd(date)?;
    let target = days_from_civil(year, month, day).checked_add(delta)?;
    let (y, m, d) = civil_from_days(target);
    (1000..=3000).contains(&y).then(|| format!("{y:04}-{m:02}-{d:02}"))
}

/// Prüft anhand minimaler und maximaler Sonnenhöhe, ob die Sonne in dieser Nacht überhaupt −12° oder −18° kreuzen
/// kann. Spart bei langem Polartag fast alle vollständigen Dämmerungsrechnungen.
fn sun_can_cross_dark(date: &str, site: Site) -> bool {
    let Some(site) = Site::new(site.latitude, site.longitude) else {
        return false;
    };
    let Some((year, month, day)) = parse_date_ymd(date) else {
        return false;
    };
    let offset_ms = (site.longitude * 240_000.0).round() as i64;
    // Mitte des 24-Stunden-Fensters von `astro_night::twilight`: 00:00 mittlere Ortszeit der Nacht `date`.
    let mid_ms = (days_from_civil(year, month, day) + 1) * MS_PER_DAY - offset_ms;
    let dec = sun_position(julian_day(mid_ms)).dec;
    if !dec.is_finite() {
        return false;
    }
    // In ±12 h ändert sich die Deklination höchstens um 0,21°; 0,5° Sicherheitsabstand nach beiden Seiten.
    let min_alt = (site.latitude + dec).abs() - 90.0;
    let max_alt = 90.0 - (site.latitude - dec).abs();
    min_alt <= -11.5 && max_alt >= -18.5
}

fn try_night_sky(date: &str, site: Site) -> Option<NightSky> {
    if !sun_can_cross_dark(date, site) {
        return None;
    }
    NightSky::new(date, site)
}

fn find_next_dark_night(start: &str, first_sky: Option<NightSky>, site: Site) -> Result<NightSky> {
    if let Some(sky) = first_sky {
        return Ok(sky);
    }
    for offset in 0..MAX_DARK_SEARCH_NIGHTS {
        let Some(date) = add_days_ymd(start, offset) else {
            break;
        };
        if let Some(sky) = try_night_sky(&date, site) {
            return Ok(sky);
        }
    }
    Err(not_dark_error())
}

fn resolve_explicit_night(raw: &str, site: Site, now_ms: i64) -> Result<NightSky> {
    let date = raw.trim();
    let (year, month, day) = parse_date_ymd(date).ok_or_else(|| AppError::message("Ungültiges Datum"))?;
    let target_days = days_from_civil(year, month, day);
    let today_days = now_ms.div_euclid(MS_PER_DAY);
    if target_days.abs_diff(today_days) > MAX_OFFSET_DAYS {
        return Err(AppError::message("Das Datum darf höchstens 400 Tage von heute entfernt sein"));
    }
    NightSky::new(date, site).ok_or_else(not_dark_error)
}

fn resolve_night_with_running(night: Option<&str>, site: Site, now_ms: i64) -> Result<(String, NightSky)> {
    let (running_night, first_sky) = weather_start_night(site, now_ms);
    let sky = match night {
        None => find_next_dark_night(&running_night, first_sky, site)?,
        Some(raw) => resolve_explicit_night(raw, site, now_ms)?,
    };
    Ok((running_night, sky))
}

fn resolve_night(night: Option<&str>, site: Site, now_ms: i64) -> Result<NightSky> {
    match night {
        None => {
            let (start, first_sky) = weather_start_night(site, now_ms);
            find_next_dark_night(&start, first_sky, site)
        }
        Some(raw) => resolve_explicit_night(raw, site, now_ms),
    }
}

fn curve_bounds(night: &PlanNight) -> (i64, i64) {
    let from_ms = night
        .twilight
        .sunset
        .filter(|&t| t <= night.from_ms)
        .unwrap_or_else(|| night.from_ms.saturating_sub(HOUR_MS));
    let to_ms = night
        .twilight
        .sunrise
        .filter(|&t| t >= night.to_ms)
        .unwrap_or_else(|| night.to_ms.saturating_add(HOUR_MS));
    (from_ms, to_ms)
}

fn round_tenth(deg: f64) -> f32 {
    if !deg.is_finite() {
        return 0.0;
    }
    let rounded = (deg.clamp(-90.0, 90.0) * 10.0).round() / 10.0;
    if rounded == 0.0 { 0.0 } else { rounded as f32 }
}

fn track_altitudes(night_sky: &NightSky, target: Equatorial, from_ms: i64, to_ms: i64) -> Vec<f32> {
    night_sky
        .track(target, from_ms, to_ms, CURVE_STEP_MS)
        .into_iter()
        .map(|point| round_tenth(point.altitude))
        .collect()
}

fn moon_altitudes(night_sky: &NightSky, from_ms: i64, to_ms: i64) -> Vec<f32> {
    night_sky
        .moon_track(from_ms, to_ms, CURVE_STEP_MS)
        .into_iter()
        .map(|point| round_tenth(point.altitude))
        .collect()
}

fn direction_index(azimuth: f64) -> usize {
    let wrapped = azimuth.rem_euclid(360.0);
    let shifted = (wrapped + 22.5).rem_euclid(360.0);
    ((shifted / 45.0).floor() as usize) % DIRECTIONS
}

fn direction_states(
    sectors: &[Option<SeenSector>; SECTORS],
    choices: [DirectionChoice; DIRECTIONS],
) -> Vec<DirectionState> {
    let mut seen_from: [Option<f64>; DIRECTIONS] = [None; DIRECTIONS];
    let mut frames: [u32; DIRECTIONS] = [0; DIRECTIONS];

    for (index, slot) in sectors.iter().enumerate() {
        let Some(sector) = slot else { continue };
        let center = (index as f64 + 0.5) * SECTOR_DEG;
        let dir = direction_index(center);
        if sector.low.is_finite() {
            seen_from[dir] = Some(seen_from[dir].map_or(sector.low, |current| current.min(sector.low)));
        }
        frames[dir] = frames[dir].saturating_add(sector.frames);
    }

    choices
        .into_iter()
        .zip(seen_from)
        .zip(frames)
        .map(|((choice, seen_from), frames)| DirectionState { choice, seen_from, frames })
        .collect()
}

fn build_place_detail(card: PlaceCard, sky: PlaceSky) -> PlaceDetail {
    let window = SkyWindow::learn(&sky.sights, card.directions, card.roof, MIN_ALTITUDE_DEG);
    let sectors = window.sectors();
    let directions = direction_states(sectors, card.directions);
    PlaceDetail {
        card,
        sectors: sectors.to_vec(),
        directions,
        tracks: sky.tracks,
        min_altitude: MIN_ALTITUDE_DEG,
    }
}

fn is_star(kind: &str) -> bool {
    matches!(kind, "star" | "double-star")
}

fn is_valid_equatorial(ra: f64, dec: f64) -> bool {
    ra.is_finite() && dec.is_finite() && (-90.0..=90.0).contains(&dec)
}

fn validate_coordinates(ra: f64, dec: f64) -> Result<Equatorial> {
    if !ra.is_finite() || !(0.0..360.0).contains(&ra) || !dec.is_finite() || !(-90.0..=90.0).contains(&dec) {
        return Err(AppError::message("Ungültige Himmelskoordinaten"));
    }
    Ok(Equatorial { ra, dec })
}

fn validate_horizon_time(unix_ms: i64, now_ms: i64) -> Result<()> {
    if unix_ms.abs_diff(now_ms) > MAX_OFFSET_MS {
        return Err(AppError::message("Der Zeitpunkt darf höchstens 400 Tage von heute entfernt sein"));
    }
    Ok(())
}

fn filter_choice_str(filter: FilterChoice) -> &'static str {
    match filter {
        FilterChoice::Lp => "LP",
        FilterChoice::IrCut => "IRCUT",
    }
}

fn project_primary_filter(exposure: &Exposure) -> FilterChoice {
    let mut totals: BTreeMap<String, f64> = BTreeMap::new();
    for entry in &exposure.by_filter {
        if !entry.seconds.is_finite() || entry.seconds <= 0.0 {
            continue;
        }
        let key = entry.filter.trim().to_ascii_uppercase();
        *totals.entry(key).or_insert(0.0) += entry.seconds;
    }
    let best = totals
        .into_iter()
        .max_by(|(ka, sa), (kb, sb)| sa.total_cmp(sb).then_with(|| kb.cmp(ka)))
        .map(|(key, _)| key);
    FilterChoice::from_name(best.as_deref().unwrap_or(""))
}

fn build_filter_goals(
    exposure: &Exposure,
    custom_goals: Option<&BTreeMap<String, u32>>,
    default_goal: u32,
    fallback_filter: FilterChoice,
) -> Vec<FilterGoal> {
    let mut totals: BTreeMap<String, f64> = BTreeMap::new();
    for entry in &exposure.by_filter {
        if !entry.seconds.is_finite() || entry.seconds <= 0.0 {
            continue;
        }
        let filter = entry.filter.trim().to_ascii_uppercase();
        *totals.entry(filter).or_insert(0.0) += entry.seconds;
    }
    let total_seconds: f64 = totals.values().sum();

    let mut goals: BTreeMap<String, u32> = BTreeMap::new();
    if let Some(custom) = custom_goals {
        for (raw_filter, &seconds) in custom {
            let filter = raw_filter.trim().to_ascii_uppercase();
            if !filter.is_empty() {
                goals.insert(filter, seconds);
            }
        }
    }

    let mut rows = Vec::new();
    for (filter, seconds) in &totals {
        if let Some(&goal_seconds) = goals.get(filter) {
            rows.push(FilterGoal {
                filter: filter.clone(),
                seconds: *seconds,
                goal_seconds,
                suggested: false,
            });
        } else if seconds * 20.0 >= total_seconds {
            rows.push(FilterGoal {
                filter: filter.clone(),
                seconds: *seconds,
                goal_seconds: default_goal,
                suggested: true,
            });
        }
    }

    for (filter, goal_seconds) in goals {
        if !totals.contains_key(&filter) {
            rows.push(FilterGoal { filter, seconds: 0.0, goal_seconds, suggested: false });
        }
    }

    rows.sort_by(|a, b| b.seconds.total_cmp(&a.seconds).then_with(|| a.filter.cmp(&b.filter)));

    if rows.is_empty() {
        rows.push(FilterGoal {
            filter: filter_choice_str(fallback_filter).to_owned(),
            seconds: 0.0,
            goal_seconds: default_goal,
            suggested: true,
        });
    }

    rows
}

fn build_tonight(input: TonightInput) -> Result<Tonight> {
    let (running_night, night_sky) = resolve_night_with_running(input.night.as_deref(), input.site, input.now_ms)?;
    let night = night_sky.night().clone();
    let (from_ms, to_ms) = curve_bounds(&night);
    let moon = moon_altitudes(&night_sky, from_ms, to_ms);

    if !input.catalog_ready {
        return Ok(Tonight {
            place: input.place,
            night,
            running_night,
            from_ms,
            to_ms,
            step_ms: CURVE_STEP_MS,
            moon,
            targets: Vec::new(),
            catalog_ready: false,
        });
    }

    let window = SkyWindow::learn(&input.sky.sights, input.place.directions, input.place.roof, MIN_ALTITUDE_DEG);

    // Nach Kennung sortieren, damit `projects` aufsteigend bleibt und fehlende Ziele eindeutig dazukommen.
    let mut projects = input.projects;
    projects.sort_by_key(|project| project.id);

    let indexed_projects: Vec<(i64, IndexedObject)> = projects
        .iter()
        .filter_map(|project| {
            let object = project.object.as_ref()?;
            (!is_star(object.kind)).then(|| (project.id, IndexedObject::from_summary(object)))
        })
        .collect();

    let footprints: Vec<ProjectFootprint<'_>> = projects
        .iter()
        .filter_map(|project| {
            let wcs = project.main_wcs.as_ref()?;
            let (width, height) = wcs.field_deg();
            let area = width * height;
            (area.is_finite() && area > 0.0).then_some(ProjectFootprint {
                project_id: project.id,
                wcs,
                field_area: area,
            })
        })
        .collect();


    let mut candidates: Vec<(PlanTarget, IndexedObject)> = input
        .curated
        .into_iter()
        .filter(|target| !is_star(target.object.kind))
        .map(|target| {
            let key = IndexedObject::from_summary(&target.object);
            (target, key)
        })
        .collect();

    for project in &projects {
        let Some(object) = &project.object else { continue };
        if is_star(object.kind) {
            continue;
        }
        let key = IndexedObject::from_summary(object);
        if candidates.iter().any(|(_, existing)| existing.matches(&key)) {
            continue;
        }
        candidates.push((
            PlanTarget {
                object: object.clone(),
                filter: project_primary_filter(&project.exposure),
                class: TargetClass::from_kind(object.kind),
            },
            key,
        ));
    }

    let mut targets = Vec::new();
    for (candidate, key) in candidates {
        let eq = Equatorial { ra: candidate.object.ra, dec: candidate.object.dec };
        let sure = night_sky.evaluate(eq, |az, alt| window.zone(az, alt) == Zone::Sure);
        let new = night_sky.evaluate(eq, |az, alt| window.zone(az, alt) == Zone::New);
        let certain = sure.usable_ms >= MIN_USABLE_MS;
        let combined;
        let rated_night = if certain {
            &sure
        } else {
            if sure.usable_ms.saturating_add(new.usable_ms) == 0 {
                continue;
            }
            combined = night_sky.evaluate(eq, |az, alt| window.zone(az, alt) != Zone::Blocked);
            if combined.usable_ms < MIN_USABLE_MS {
                continue;
            }
            &combined
        };

        let size_arcmin = candidate.object.size_arcmin.map(|(a, b)| (f64::from(a), f64::from(b)));
        let filter = input.scope.filter_for(candidate.filter);
        let rating = rate(RatingInput {
            night: rated_night,
            moon_illumination: night.moon_illumination,
            filter,
            size_arcmin,
            field_deg: input.scope.field_deg,
            appeal: appeal(candidate.class, candidate.object.kind, candidate.object.magnitude.map(f64::from)),
        });
        let fill = size_arcmin.and_then(|size| field_fill(size, input.scope.field_deg));

        let matched_projects: Vec<i64> = indexed_projects
            .iter()
            .filter(|(_, proj_key)| key.matches(proj_key))
            .map(|(id, _)| *id)
            .collect();

        let inside = if matched_projects.is_empty() {
            footprints
                .iter()
                .filter(|fp| fp.wcs.contains(candidate.object.ra, candidate.object.dec))
                .min_by(|a, b| a.field_area.total_cmp(&b.field_area).then_with(|| a.project_id.cmp(&b.project_id)))
                .map(|fp| fp.project_id)
        } else {
            None
        };

        let altitudes = track_altitudes(&night_sky, eq, from_ms, to_ms);

        targets.push(TonightTarget {
            object: candidate.object,
            filter,
            class: candidate.class,
            projects: matched_projects,
            inside,
            sure,
            new,
            certain,
            rating,
            fill,
            altitudes,
        });
    }

    targets.sort_by(|a, b| {
        b.certain
            .cmp(&a.certain)
            .then_with(|| b.rating.total.total_cmp(&a.rating.total))
            .then_with(|| a.object.code.cmp(&b.object.code))
    });

    Ok(Tonight {
        place: input.place,
        night,
        running_night,
        from_ms,
        to_ms,
        step_ms: CURVE_STEP_MS,
        moon,
        targets,
        catalog_ready: true,
    })
}

fn build_open_projects(input: OpenProjectsInput) -> Result<OpenProjects> {
    let night_sky = resolve_night(input.night.as_deref(), input.site, input.now_ms)?;
    let night = night_sky.night().clone();
    let (from_ms, to_ms) = curve_bounds(&night);
    let moon = moon_altitudes(&night_sky, from_ms, to_ms);
    let window = SkyWindow::learn(&input.sky.sights, input.place.directions, input.place.roof, MIN_ALTITUDE_DEG);

    let curated_indexed: Vec<(FilterChoice, TargetClass, IndexedObject)> = input
        .curated
        .iter()
        .map(|target| (target.filter, target.class, IndexedObject::from_summary(&target.object)))
        .collect();

    struct RankedProject {
        name_lower: String,
        name: String,
        item: OpenProject,
    }

    let mut ranked = Vec::with_capacity(input.projects.len());
    for project in input.projects {
        if !is_valid_equatorial(project.center.0, project.center.1) {
            continue;
        }

        let (class, fallback_filter) = match project.object.as_ref() {
            Some(object) => {
                let key = IndexedObject::from_summary(object);
                if let Some((filter, class, _)) =
                    curated_indexed.iter().find(|(_, _, curated_key)| key.matches(curated_key))
                {
                    (*class, *filter)
                } else {
                    (TargetClass::from_kind(object.kind), FilterChoice::IrCut)
                }
            }
            None => (TargetClass::Faint, FilterChoice::IrCut),
        };

        let filters = build_filter_goals(&project.exposure, input.goals.get(&project.id), input.defaults.of(class), fallback_filter);

        let eq = Equatorial { ra: project.center.0, dec: project.center.1 };
        let sure = night_sky.evaluate(eq, |az, alt| window.zone(az, alt) == Zone::Sure);
        let new = night_sky.evaluate(eq, |az, alt| window.zone(az, alt) == Zone::New);
        let altitudes = track_altitudes(&night_sky, eq, from_ms, to_ms);

        ranked.push(RankedProject {
            name_lower: project.display_name.to_lowercase(),
            name: project.display_name,
            item: OpenProject { project: project.id, class, filters, sure, new, altitudes },
        });
    }

    let finished = |item: &OpenProject| item.filters.iter().all(|goal| goal.seconds >= f64::from(goal.goal_seconds));
    ranked.sort_by(|a, b| {
        finished(&a.item)
            .cmp(&finished(&b.item))
            .then_with(|| b.item.sure.usable_ms.cmp(&a.item.sure.usable_ms))
            .then_with(|| {
                b.item
                    .sure
                    .usable_ms
                    .saturating_add(b.item.new.usable_ms)
                    .cmp(&a.item.sure.usable_ms.saturating_add(a.item.new.usable_ms))
            })
            .then_with(|| a.name_lower.cmp(&b.name_lower))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.item.project.cmp(&b.item.project))
    });

    Ok(OpenProjects {
        place: input.place,
        night,
        from_ms,
        to_ms,
        step_ms: CURVE_STEP_MS,
        moon,
        projects: ranked.into_iter().map(|entry| entry.item).collect(),
    })
}

fn build_year_plan(card: &PlaceCard, site: Site, sky: &PlaceSky, target: Equatorial, now_ms: i64) -> Result<YearPlan> {
    let (year, _, _) = civil_from_days(now_ms.div_euclid(MS_PER_DAY));
    let first_night = format!("{year:04}-01-01");
    let year_sky = YearSky::new(&first_night, YEAR_NIGHTS, YEAR_STEP_DAYS, site)
        .ok_or_else(|| AppError::message("Die Jahreskurve ließ sich für diesen Standort nicht berechnen"))?;
    let window = SkyWindow::learn(&sky.sights, card.directions, card.roof, MIN_ALTITUDE_DEG);
    let sure = year_sky.evaluate(target, |az, alt| window.zone(az, alt) == Zone::Sure);
    let open = year_sky.evaluate(target, |az, alt| window.zone(az, alt) != Zone::Blocked);
    Ok(YearPlan { sure, open })
}

fn build_horizon(site: Site, unix_ms: i64, now_ms: i64) -> Result<HorizonFrame> {
    validate_horizon_time(unix_ms, now_ms)?;
    Ok(horizon_frame(unix_ms, site))
}

fn weather_start_night(site: Site, now_ms: i64) -> (String, Option<NightSky>) {
    let candidate = night_of(now_ms, site);
    match try_night_sky(&candidate, site) {
        Some(sky) if now_ms >= sky.night().to_ms => {
            let next = add_days_ymd(&candidate, 1).unwrap_or(candidate);
            (next, None)
        }
        Some(sky) => (candidate, Some(sky)),
        None => (candidate, None),
    }
}

fn build_weather_nights(forecast: &Forecast, site: Site, now_ms: i64) -> Vec<WeatherNight> {
    let (start, mut first_sky) = weather_start_night(site, now_ms);
    let mut nights = Vec::with_capacity(WEATHER_NIGHTS as usize);
    for offset in 0..WEATHER_NIGHTS {
        let Some(date) = add_days_ymd(&start, offset) else { continue };
        let night_sky = if offset == 0 {
            first_sky.take().or_else(|| try_night_sky(&date, site))
        } else {
            try_night_sky(&date, site)
        };
        let Some(night_sky) = night_sky else { continue };
        let info = night_sky.night();
        let clouds = weather::night_clouds(forecast, info.from_ms, info.to_ms);
        nights.push(WeatherNight {
            night: info.night.clone(),
            from_ms: info.from_ms,
            to_ms: info.to_ms,
            moon_illumination: info.moon_illumination,
            clouds,
            clear: weather::clear_spans(forecast, info.from_ms, info.to_ms),
        });
    }
    nights
}

/// Die laufende oder nächste Nacht und die sechs danach. Nächte ohne Dunkelheit fehlen.
fn build_week(site: Site, now_ms: i64) -> Vec<PlanNight> {
    let (start, mut first_sky) = weather_start_night(site, now_ms);
    (0..WEATHER_NIGHTS)
        .filter_map(|offset| {
            let date = add_days_ymd(&start, offset)?;
            let sky = if offset == 0 { first_sky.take() } else { None };
            Some(sky.or_else(|| try_night_sky(&date, site))?.night().clone())
        })
        .collect()
}

/// Eigene Fehlermeldung statt `reqwest::Error::to_string`, denn `reqwest` druckt die Anfrage-Adresse samt Ort.
fn weather_network_error(error: reqwest::Error) -> AppError {
    if error.is_connect() || error.is_timeout() {
        AppError::message("Keine Verbindung zum Internet. Die App funktioniert weiter, nur ohne Wetterdaten.")
    } else {
        AppError::message("Wetterdaten ließen sich nicht laden.")
    }
}

async fn fetch_weather_body(url: String) -> Result<Vec<u8>> {
    let client = net::client()?;
    let mut response = client.get(&url).send().await.map_err(weather_network_error)?;
    let status = response.status();
    if response.content_length().is_some_and(|len| len > MAX_WEATHER_BYTES as u64) {
        return Err(AppError::message("Antwort des Wetterdienstes ist zu groß"));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(weather_network_error)? {
        if body.len().saturating_add(chunk.len()) > MAX_WEATHER_BYTES {
            return Err(AppError::message("Antwort des Wetterdienstes ist zu groß"));
        }
        body.extend_from_slice(&chunk);
    }
    if !status.is_success() {
        weather::parse_forecast(&body, 0)?;
        return Err(AppError::message(format!(
            "Der Wetterdienst antwortet mit Fehler {}",
            status.as_u16()
        )));
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weather::WeatherHour;
    use astro_index::model::FilterExposure;
    use astro_night::{Twilight, parse_utc};
    use astro_plan::NightKind;

    fn site_50_10() -> Site {
        Site::new(50.0, 10.0).unwrap()
    }

    fn make_place(directions: [DirectionChoice; DIRECTIONS]) -> PlaceCard {
        PlaceCard {
            id: 1,
            name: Some("Garten".to_owned()),
            roof: false,
            directions,
            is_default: true,
            nights: 12,
            frames: 500,
            first_night: Some("2026-01-01".to_owned()),
            last_night: Some("2026-12-19".to_owned()),
            distance_km: 0.0,
            manual: false,
        }
    }

    fn make_object(
        id: &str,
        code: &str,
        aliases: &[&str],
        ra: f64,
        dec: f64,
        kind: &'static str,
        size_arcmin: Option<(f32, f32)>,
    ) -> ObjectSummary {
        ObjectSummary {
            id: id.to_owned(),
            code: code.to_owned(),
            name: None,
            kind,
            kind_label: "Nebel",
            constellation: "",
            ra,
            dec,
            magnitude: None,
            size_arcmin,
            distance_ly: None,
            aliases: aliases.iter().map(|alias| (*alias).to_owned()).collect(),
        }
    }

    fn make_exposure(items: &[(&str, f64)]) -> Exposure {
        let mut total = 0.0;
        let by_filter = items
            .iter()
            .map(|&(filter, seconds)| {
                total += seconds;
                FilterExposure { filter: filter.to_owned(), seconds, count: 1 }
            })
            .collect();
        Exposure { seconds: total, count: items.len() as u32, by_filter }
    }

    fn make_wcs(ra: f64, dec: f64, width_deg: f64, height_deg: f64) -> Wcs {
        let width = 1000u32;
        let height = 1000u32;
        Wcs {
            width,
            height,
            crval: [ra, dec],
            crpix: [500.5, 500.5],
            cd: [[-width_deg / f64::from(width), 0.0], [0.0, height_deg / f64::from(height)]],
            sip: None,
            top_down: false,
        }
    }

    #[test]
    fn night_selection_covers_times_of_day_and_rejects_invalid_dates() {
        let site = site_50_10();

        // Abends (20:00 UTC): laufender Abend.
        let evening = parse_utc("2026-12-19T20:00:00Z").unwrap();
        assert_eq!(resolve_night(None, site, evening).unwrap().night().night, "2026-12-19");

        // Nachts um 2 Uhr (02:00 UTC): weiterhin die laufende Nacht des Vortags.
        let late_night = parse_utc("2026-12-20T02:00:00Z").unwrap();
        assert_eq!(resolve_night(None, site, late_night).unwrap().night().night, "2026-12-19");

        // Morgens nach der Dämmerung (08:00 UTC, vor 11:20 UTC Ortsmittag): dunkles Fenster vorbei -> nächste Nacht.
        let morning = parse_utc("2026-12-20T08:00:00Z").unwrap();
        assert_eq!(resolve_night(None, site, morning).unwrap().night().night, "2026-12-20");

        // Mittags (12:00 UTC, nach Ortsmittag): kommende Nacht.
        let noon = parse_utc("2026-12-20T12:00:00Z").unwrap();
        assert_eq!(resolve_night(None, site, noon).unwrap().night().night, "2026-12-20");

        // Angegebenes Datum: genau ±400 Tage erlaubt, ±401 Tage abgelehnt.
        let base = parse_utc("2026-12-19T12:00:00Z").unwrap();
        assert_eq!(resolve_night(Some("2028-01-23"), site, base).unwrap().night().night, "2028-01-23");
        assert_eq!(resolve_night(Some("2025-11-14"), site, base).unwrap().night().night, "2025-11-14");
        assert!(resolve_night(Some("2028-01-24"), site, base).is_err());
        assert!(resolve_night(Some("2025-11-13"), site, base).is_err());

        // Ungültige Datumsangaben.
        for bad in ["", "gestern", "2026-02-30", "2026-13-01", "2026-12-19T20:00:00Z"] {
            assert!(resolve_night(Some(bad), site, base).is_err(), "{bad}");
        }

        // Polartag: exakte deutsche Meldung.
        let polar = Site::new(71.0, 10.0).unwrap();
        let summer = parse_utc("2026-06-21T12:00:00Z").unwrap();
        let err = resolve_night(Some("2026-06-21"), polar, summer).err().unwrap().to_string();
        assert_eq!(err, NOT_DARK_MESSAGE);
    }

    #[test]
    fn polar_day_suggests_next_dark_night_and_keeps_running_night() {
        let nord = Site::new(65.0, 10.0).unwrap();
        let midsummer = parse_utc("2026-06-21T12:00:00Z").unwrap();

        // Ohne gewählte Nacht: nächste dunkle Nacht im August, die Nacht davor ist noch hell.
        let suggested = resolve_night(None, nord, midsummer).unwrap();
        let date = suggested.night().night.as_str();
        assert!(date.starts_with("2026-08-"), "erwartete August-Nacht, bekam {date}");
        let prev = add_days_ymd(date, -1).unwrap();
        assert!(NightSky::new(&prev, nord).is_none(), "Nacht davor ({prev}) war schon dunkel");

        let tonight = build_tonight(TonightInput {
            place: make_place([DirectionChoice::Free; DIRECTIONS]),
            site: nord,
            sky: PlaceSky::default(),
            night: None,
            now_ms: midsummer,
            catalog_ready: false,
            curated: Vec::new(),
            projects: Vec::new(),
            scope: astro_plan::default_scope(),
        })
        .unwrap();
        assert_eq!(tonight.running_night, "2026-06-21");
        assert_eq!(tonight.night.night, date);
        assert!(build_week(nord, midsummer).is_empty());

        // Vor Ortsmittag (11:20 UTC bei 10° Ost) bleibt in hellen Nächten noch der Vortag „heute“.
        let before_noon = parse_utc("2026-06-22T08:00:00Z").unwrap();
        let morning_polar = build_tonight(TonightInput {
            place: make_place([DirectionChoice::Free; DIRECTIONS]),
            site: nord,
            sky: PlaceSky::default(),
            night: None,
            now_ms: before_noon,
            catalog_ready: false,
            curated: Vec::new(),
            projects: Vec::new(),
            scope: astro_plan::default_scope(),
        })
        .unwrap();
        assert_eq!(morning_polar.running_night, "2026-06-21");
        assert_eq!(morning_polar.night.night, date);

        // Ausdrücklich gewählte helle Nacht bleibt ein Fehler; eine spätere dunkle Nacht behält `running_night`.
        let err = resolve_night(Some("2026-06-21"), nord, midsummer).err().unwrap().to_string();
        assert_eq!(err, NOT_DARK_MESSAGE);
        let chosen = build_tonight(TonightInput {
            place: make_place([DirectionChoice::Free; DIRECTIONS]),
            site: nord,
            sky: PlaceSky::default(),
            night: Some("2026-09-15".to_owned()),
            now_ms: midsummer,
            catalog_ready: false,
            curated: Vec::new(),
            projects: Vec::new(),
            scope: astro_plan::default_scope(),
        })
        .unwrap();
        assert_eq!(chosen.running_night, "2026-06-21");
        assert_eq!(chosen.night.night, "2026-09-15");

        // 50 / 10 im Dezember bleibt unverändert, auch kurz vor und kurz nach der Morgendämmerung.
        let mid = site_50_10();
        let dawn = NightSky::new("2026-12-19", mid).unwrap().night().to_ms;
        for (now_ms, expected_night) in [
            (parse_utc("2026-12-19T20:00:00Z").unwrap(), "2026-12-19"),
            (dawn - 60_000, "2026-12-19"),
            (dawn + 60_000, "2026-12-20"),
        ] {
            let res = build_tonight(TonightInput {
                place: make_place([DirectionChoice::Free; DIRECTIONS]),
                site: mid,
                sky: PlaceSky::default(),
                night: None,
                now_ms,
                catalog_ready: false,
                curated: Vec::new(),
                projects: Vec::new(),
                scope: astro_plan::default_scope(),
            })
            .unwrap();
            assert_eq!(res.running_night, expected_night);
            assert_eq!(res.night.night, expected_night);
        }

        // 90° Nord im April: mehr als 150 Nächte hell. Ergebnis stimmt mit `NightSky` überein, keine Panik.
        let pole = Site::new(90.0, 10.0).unwrap();
        let april = parse_utc("2026-04-15T12:00:00Z").unwrap();
        let expected_pole = (0..MAX_DARK_SEARCH_NIGHTS)
            .filter_map(|offset| add_days_ymd("2026-04-15", offset))
            .find(|day| NightSky::new(day, pole).is_some());
        match resolve_night(None, pole, april) {
            Ok(sky) => assert_eq!(Some(sky.night().night.as_str()), expected_pole.as_deref()),
            Err(err) => {
                assert_eq!(expected_pole, None);
                assert_eq!(err.to_string(), NOT_DARK_MESSAGE);
            }
        }
    }

    #[test]
    fn object_matching_handles_ids_aliases_normalization_and_distance() {
        let matches = |a: &ObjectSummary, b: &ObjectSummary| {
            IndexedObject::from_summary(a).matches(&IndexedObject::from_summary(b))
        };

        // Gleiche Katalogkennung gewinnt auch bei verschiedenen Bezeichnungen und Positionen.
        let by_id_a = make_object("openngc:NGC7000", "NGC 7000", &[], 314.0, 44.0, "hii-region", None);
        let by_id_b = make_object("openngc:NGC7000", "C 20", &[], 315.0, 45.0, "hii-region", None);
        assert!(matches(&by_id_a, &by_id_b));

        // C 9 und Sh2-155 über Aliase (beide Richtungen, unterschiedliche Schreibweise).
        let cave_sh2 = make_object("cat:sh2-155", "Sh2-155", &["C 9"], 344.2, 62.6, "hii-region", None);
        let cave_c9 = make_object("cat:c9", "C 9", &[], 345.0, 63.0, "hii-region", None);
        let cave_c009 = make_object("cat:c009", "c009", &[], 345.0, 63.0, "hii-region", None);
        assert!(matches(&cave_sh2, &cave_c9));
        assert!(matches(&cave_c9, &cave_sh2));
        assert!(matches(&cave_sh2, &cave_c009));

        // Führende Nullen, Leerzeichen und Groß-/Kleinschreibung.
        let ngc_padded = make_object("cat:a", "NGC 0224", &[], 10.0, 41.0, "galaxy", None);
        let ngc_plain = make_object("cat:b", "ngc224", &[], 20.0, 41.0, "galaxy", None);
        assert!(matches(&ngc_padded, &ngc_plain));

        // Winkelabstand: 0,09° gehört zusammen, 0,11° nicht mehr.
        let origin = make_object("cat:1", "OBJ 1", &[], 10.0, 0.0, "galaxy", None);
        let near = make_object("cat:2", "OBJ 2", &[], 10.09, 0.0, "galaxy", None);
        let far = make_object("cat:3", "OBJ 3", &[], 10.11, 0.0, "galaxy", None);
        assert!(matches(&origin, &near));
        assert!(!matches(&origin, &far));

        // Verschiedene Objekte, auch wenn beide keine stabile Kennung tragen.
        let empty_a = make_object("", "M 31", &[], 10.68, 41.27, "galaxy", None);
        let empty_b = make_object("", "M 42", &[], 83.82, -5.39, "hii-region", None);
        assert!(!matches(&empty_a, &empty_b));
    }

    #[test]
    fn goal_defaults_survive_nonsense_and_apply_per_class() {
        let own = GoalDefaults { cluster: 3_600, bright: 7_200, faint: 36_000 };
        let text = serde_json::to_string(&own).expect("schreibbar");
        assert_eq!(GoalDefaults::parse(Some(&text)), own);
        assert_eq!(own.of(TargetClass::Cluster), 3_600);
        assert_eq!(own.of(TargetClass::Faint), 36_000);
        let built_in = GoalDefaults { cluster: 5_400, bright: 14_400, faint: 28_800 };
        for broken in [None, Some(""), Some("{}"), Some(r#"{"cluster":0,"bright":7200,"faint":7200}"#), Some("[1,2,3]")] {
            assert_eq!(GoalDefaults::parse(broken), built_in, "{broken:?}");
        }
    }

    #[test]
    fn filter_goals_apply_five_percent_rule_case_folding_and_custom_goals() {
        // 5-%-Regel: unter 5 % fällt weg, ab 5 % bleibt.
        let below = build_filter_goals(
            &make_exposure(&[("LP", 960.0), ("IRCUT", 40.0)]),
            None,
            TargetClass::Bright.goal().0,
            FilterChoice::IrCut,
        );
        assert_eq!(
            below,
            vec![FilterGoal { filter: "LP".to_owned(), seconds: 960.0, goal_seconds: 14_400, suggested: true }]
        );

        let exact = build_filter_goals(
            &make_exposure(&[("LP", 950.0), ("IRCUT", 50.0)]),
            None,
            TargetClass::Bright.goal().0,
            FilterChoice::IrCut,
        );
        assert_eq!(exact.len(), 2);
        assert_eq!(exact[0].filter, "LP");
        assert_eq!(exact[1].filter, "IRCUT");

        // Unter 5 %, aber eigene Zielzeit -> bleibt mit `suggested = false`.
        let custom_under = BTreeMap::from([("IRCUT".to_owned(), 7_200)]);
        let kept = build_filter_goals(
            &make_exposure(&[("LP", 960.0), ("IRCUT", 40.0)]),
            Some(&custom_under),
            TargetClass::Faint.goal().0,
            FilterChoice::IrCut,
        );
        assert_eq!(
            kept,
            vec![
                FilterGoal { filter: "LP".to_owned(), seconds: 960.0, goal_seconds: 28_800, suggested: true },
                FilterGoal { filter: "IRCUT".to_owned(), seconds: 40.0, goal_seconds: 7_200, suggested: false },
            ]
        );

        // Eigene Zielzeit ohne Belichtung erscheint mit 0 Sekunden.
        let custom_zero = BTreeMap::from([("IRCUT".to_owned(), 10_800)]);
        let with_zero = build_filter_goals(
            &make_exposure(&[("LP", 3_600.0)]),
            Some(&custom_zero),
            TargetClass::Cluster.goal().0,
            FilterChoice::Lp,
        );
        assert_eq!(
            with_zero,
            vec![
                FilterGoal { filter: "LP".to_owned(), seconds: 3_600.0, goal_seconds: 5_400, suggested: true },
                FilterGoal { filter: "IRCUT".to_owned(), seconds: 0.0, goal_seconds: 10_800, suggested: false },
            ]
        );

        // Schreibweisen `LP` und `lp` werden zusammengefasst, eigene Zielzeit ebenfalls unabhängig von der Schreibweise.
        let custom_lower = BTreeMap::from([("lp".to_owned(), 18_000)]);
        let folded = build_filter_goals(
            &make_exposure(&[("LP", 1_000.0), (" lp ", 500.0)]),
            Some(&custom_lower),
            TargetClass::Faint.goal().0,
            FilterChoice::IrCut,
        );
        assert_eq!(
            folded,
            vec![FilterGoal { filter: "LP".to_owned(), seconds: 1_500.0, goal_seconds: 18_000, suggested: false }]
        );

        // Leeres Projekt: Filter des kuratierten Ziels, sonst IRCUT.
        let empty_curated = build_filter_goals(&Exposure::default(), None, TargetClass::Bright.goal().0, FilterChoice::Lp);
        assert_eq!(
            empty_curated,
            vec![FilterGoal { filter: "LP".to_owned(), seconds: 0.0, goal_seconds: 14_400, suggested: true }]
        );

        let empty_default = build_filter_goals(&Exposure::default(), None, TargetClass::Faint.goal().0, FilterChoice::IrCut);
        assert_eq!(
            empty_default,
            vec![FilterGoal { filter: "IRCUT".to_owned(), seconds: 0.0, goal_seconds: 28_800, suggested: true }]
        );
    }

    #[test]
    fn tonight_ordering_prefers_certain_handles_ties_and_drops_short_targets() {
        let site = site_50_10();
        let now_ms = parse_utc("2026-12-19T18:00:00Z").unwrap();

        // Osten (Index 2) frei (`Sure` ab 25°), Westen (Index 6) ungelernt (`New` ab 20°), Rest verdeckt.
        let mut directions = [DirectionChoice::Blocked; DIRECTIONS];
        directions[2] = DirectionChoice::Free;
        directions[6] = DirectionChoice::Learned;

        // Zwei sichere Ziele im Osten mit gleicher Lage und Bewertung für den Gleichstandstest (NGC 2000 vor NGC 1000
        // übergeben -> NGC 1000 muss zuerst kommen), bewusst klein für niedrige Gesamtbewertung.
        let sure_b = PlanTarget {
            object: make_object("test:sure-b", "NGC 2000", &[], 135.0, 20.0, "galaxy", Some((1.0, 1.0))),
            filter: FilterChoice::IrCut,
            class: TargetClass::Faint,
        };
        let sure_a = PlanTarget {
            object: make_object("test:sure-a", "NGC 1000", &[], 135.0, 20.0, "galaxy", Some((1.0, 1.0))),
            filter: FilterChoice::IrCut,
            class: TargetClass::Faint,
        };
        // Neues Ziel im Westen mit optimaler Größe und LP-Filter -> höhere Bewertung als die sicheren, aber `certain = false`.
        let new_high = PlanTarget {
            object: make_object("test:new-high", "IC 9999", &[], 310.0, 35.0, "hii-region", Some((60.0, 60.0))),
            filter: FilterChoice::Lp,
            class: TargetClass::Bright,
        };
        // Ziel mit weniger als 30 Minuten nutzbarer Zeit im Westen (verlässt Westen ca. 13 min nach Dämmerungsende).
        let too_short = PlanTarget {
            object: make_object("test:short", "NGC 3000", &[], 274.0, 35.0, "nebula", Some((30.0, 30.0))),
            filter: FilterChoice::Lp,
            class: TargetClass::Bright,
        };
        // Ziel dauerhaft unter dem Horizont.
        let never_up = PlanTarget {
            object: make_object("test:never", "NGC 4000", &[], 90.0, -40.0, "galaxy", Some((30.0, 30.0))),
            filter: FilterChoice::IrCut,
            class: TargetClass::Faint,
        };
        // Stern darf nie erscheinen.
        let star = PlanTarget {
            object: make_object("test:star", "Regulus", &[], 135.0, 20.0, "star", None),
            filter: FilterChoice::IrCut,
            class: TargetClass::Cluster,
        };

        // Eigene Projekte für `projects` (unsortiert übergeben) und `inside` (kleineres Bildfeld gewinnt).
        let proj_match_late = TonightProjectInput {
            id: 20,
            exposure: make_exposure(&[("IRCUT", 600.0)]),
            object: Some(sure_a.object.clone()),
            main_wcs: Some(make_wcs(135.0, 20.0, 3.0, 3.0)),
        };
        let proj_match_early = TonightProjectInput {
            id: 5,
            exposure: make_exposure(&[("IRCUT", 600.0)]),
            object: Some(sure_a.object.clone()),
            main_wcs: None,
        };
        let proj_wide = TonightProjectInput {
            id: 30,
            exposure: make_exposure(&[("LP", 1_000.0)]),
            object: None,
            main_wcs: Some(make_wcs(310.0, 35.0, 4.0, 4.0)),
        };
        let proj_narrow = TonightProjectInput {
            id: 31,
            exposure: make_exposure(&[("LP", 1_000.0)]),
            object: None,
            main_wcs: Some(make_wcs(310.0, 35.0, 2.0, 2.0)),
        };
        // Eigenes Projekt auf einen Stern darf nicht als Kandidat dazukommen und nicht an ein Nebel-Ziel gehängt werden.
        let proj_star = TonightProjectInput {
            id: 40,
            exposure: make_exposure(&[("IRCUT", 300.0)]),
            object: Some(make_object("test:double", "Albireo", &[], 135.0, 20.0, "double-star", None)),
            main_wcs: None,
        };
        // Eigenes Deep-Sky-Projekt, das in der kuratierten Liste fehlt, kommt mit seinem häufigsten Filter dazu.
        let proj_extra = TonightProjectInput {
            id: 50,
            exposure: make_exposure(&[("LP", 1_800.0), ("IRCUT", 600.0)]),
            object: Some(make_object("test:extra", "NGC 7635", &[], 140.0, 22.0, "planetary-nebula", Some((15.0, 15.0)))),
            main_wcs: None,
        };


        let tonight = build_tonight(TonightInput {
            place: make_place(directions),
            site,
            sky: PlaceSky::default(),
            night: Some("2026-12-19".to_owned()),
            now_ms,
            catalog_ready: true,
            curated: vec![new_high, sure_b, sure_a, too_short, never_up, star],
            projects: vec![proj_match_late, proj_match_early, proj_wide, proj_narrow, proj_star, proj_extra],
            scope: astro_plan::default_scope(),
        })
        .unwrap();

        let codes: Vec<&str> = tonight.targets.iter().map(|t| t.object.code.as_str()).collect();
        // NGC 7635 (15', LP, sicher im Osten) hat höhere Bewertung als NGC 1000/2000 (1', IRCUT), alle drei vor IC 9999.
        assert_eq!(codes, vec!["NGC 7635", "NGC 1000", "NGC 2000", "IC 9999"]);

        // Sicher vor neu, obwohl das neue Ziel eine höhere Bewertung hat als NGC 1000/2000.
        assert!(tonight.targets[0].certain);
        assert_eq!(tonight.targets[0].filter, FilterChoice::Lp);
        assert_eq!(tonight.targets[0].class, TargetClass::Bright);
        assert_eq!(tonight.targets[0].projects, vec![50]);
        assert!(tonight.targets[1].certain);
        assert!(tonight.targets[2].certain);
        assert!(!tonight.targets[3].certain);
        assert!(tonight.targets[3].rating.total > tonight.targets[1].rating.total);

        // `projects` aufsteigend, `inside` nur ohne eigenes Projekt (kleinstes Bildfeld gewinnt).
        assert_eq!(tonight.targets[1].projects, vec![5, 20]);
        assert_eq!(tonight.targets[1].inside, None);
        assert!(tonight.targets[3].projects.is_empty());
        assert_eq!(tonight.targets[3].inside, Some(31));

        // Ohne Katalog: `catalog_ready = false`, `targets` leer, Mondkurve trotzdem gefüllt.
        let no_catalog = build_tonight(TonightInput {
            place: make_place(directions),
            site,
            sky: PlaceSky::default(),
            night: Some("2026-12-19".to_owned()),
            now_ms,
            catalog_ready: false,
            curated: Vec::new(),
            projects: Vec::new(),
            scope: astro_plan::default_scope(),
        })
        .unwrap();
        assert!(!no_catalog.catalog_ready);
        assert!(no_catalog.targets.is_empty());
        assert!(!no_catalog.moon.is_empty());
    }

    #[test]
    fn direction_states_respect_22_5_and_337_5_boundaries() {
        assert_eq!(direction_index(0.0), 0);
        assert_eq!(direction_index(22.4), 0);
        assert_eq!(direction_index(22.5), 1);
        assert_eq!(direction_index(67.4), 1);
        assert_eq!(direction_index(67.5), 2);
        assert_eq!(direction_index(337.4), 7);
        assert_eq!(direction_index(337.5), 0);
        assert_eq!(direction_index(359.9), 0);

        let mut sectors: [Option<SeenSector>; SECTORS] = [None; SECTORS];
        // Sektor 33 (330°..340°, Mitte 335° < 337,5°) -> Nordwest (7).
        sectors[33] = Some(SeenSector { low: 12.0, high: 60.0, frames: 7 });
        // Sektor 34 (340°..350°, Mitte 345° >= 337,5°) -> Nord (0).
        sectors[34] = Some(SeenSector { low: 25.0, high: 70.0, frames: 10 });
        // Sektor 1 (10°..20°, Mitte 15° < 22,5°) -> Nord (0).
        sectors[1] = Some(SeenSector { low: 18.0, high: 65.0, frames: 5 });
        // Sektor 2 (20°..30°, Mitte 25° >= 22,5°) -> Nordost (1).
        sectors[2] = Some(SeenSector { low: 30.0, high: 80.0, frames: 12 });
        // Sektor 3 (30°..40°, Mitte 35°) -> Nordost (1).
        sectors[3] = Some(SeenSector { low: 22.0, high: 75.0, frames: 8 });

        let mut choices = [DirectionChoice::Learned; DIRECTIONS];
        choices[0] = DirectionChoice::Free;
        choices[7] = DirectionChoice::Blocked;

        let states = direction_states(&sectors, choices);
        assert_eq!(states.len(), DIRECTIONS);
        assert_eq!(states[0], DirectionState { choice: DirectionChoice::Free, seen_from: Some(18.0), frames: 15 });
        assert_eq!(states[1], DirectionState { choice: DirectionChoice::Learned, seen_from: Some(22.0), frames: 20 });
        assert_eq!(states[7], DirectionState { choice: DirectionChoice::Blocked, seen_from: Some(12.0), frames: 7 });
        for empty in &states[2..7] {
            assert_eq!(empty.seen_from, None);
            assert_eq!(empty.frames, 0);
        }
    }

    #[test]
    fn curve_grid_aligns_moon_and_targets_and_ends_at_to_ms() {
        let site = site_50_10();
        let now_ms = parse_utc("2026-12-19T18:00:00Z").unwrap();
        let directions = [DirectionChoice::Free; DIRECTIONS];
        let target = PlanTarget {
            object: make_object("test:m42", "M 42", &[], 83.8221, -5.3911, "hii-region", Some((85.0, 60.0))),
            filter: FilterChoice::Lp,
            class: TargetClass::Bright,
        };

        let tonight = build_tonight(TonightInput {
            place: make_place(directions),
            site,
            sky: PlaceSky::default(),
            night: Some("2026-12-19".to_owned()),
            now_ms,
            catalog_ready: true,
            curated: vec![target],
            projects: Vec::new(),
            scope: astro_plan::default_scope(),
        })
        .unwrap();

        assert_eq!(tonight.step_ms, CURVE_STEP_MS);
        assert_eq!(tonight.from_ms, tonight.night.twilight.sunset.unwrap());
        assert_eq!(tonight.to_ms, tonight.night.twilight.sunrise.unwrap());
        assert!(!tonight.moon.is_empty());
        assert_eq!(tonight.targets.len(), 1);
        assert_eq!(tonight.targets[0].altitudes.len(), tonight.moon.len());
        assert!(tonight.moon.iter().all(|v| v.is_finite()));
        assert!(tonight.targets[0].altitudes.iter().all(|v| v.is_finite()));

        // Direkt über `NightSky::track` und `moon_track` prüfen, dass der letzte Punkt exakt auf `to_ms` liegt.
        let sky = NightSky::new("2026-12-19", site).unwrap();
        let eq = Equatorial { ra: 83.8221, dec: -5.3911 };
        let moon_pts = sky.moon_track(tonight.from_ms, tonight.to_ms, CURVE_STEP_MS);
        let target_pts = sky.track(eq, tonight.from_ms, tonight.to_ms, CURVE_STEP_MS);
        assert_eq!(moon_pts.len(), target_pts.len());
        assert_eq!(moon_pts.len(), tonight.moon.len());
        assert_eq!(moon_pts.first().unwrap().unix_ms, tonight.from_ms);
        assert_eq!(moon_pts.last().unwrap().unix_ms, tonight.to_ms);
        assert_eq!(target_pts.first().unwrap().unix_ms, tonight.from_ms);
        assert_eq!(target_pts.last().unwrap().unix_ms, tonight.to_ms);

        // Fallback bei fehlendem Sonnenuntergang/-aufgang: eine Stunde vor und nach dem dunklen Fenster.
        let synthetic = PlanNight {
            night: "2026-06-21".to_owned(),
            kind: NightKind::Twilight,
            from_ms: 10 * HOUR_MS,
            to_ms: 14 * HOUR_MS,
            twilight: Twilight::default(),
            moon_illumination: 0.2,
            moon_waxing: true,
            moon_up: Vec::new(),
        };
        assert_eq!(curve_bounds(&synthetic), (9 * HOUR_MS, 15 * HOUR_MS));
    }

    #[test]
    fn serialized_outputs_never_leak_site_coordinates() {
        let site = Site::new(50.1234, 10.4321).unwrap();
        let now_ms = parse_utc("2026-06-21T18:00:00Z").unwrap();
        let directions = [DirectionChoice::Free; DIRECTIONS];

        let sights: Vec<Sight> = (0..10).map(|i| Sight { azimuth: 180.0, altitude: 30.0 + f64::from(i) }).collect();
        let place_sky = PlaceSky { sights: sights.clone(), tracks: vec![sights] };
        let place_detail = build_place_detail(make_place(directions), place_sky.clone());

        // Ziel bei RA 270°, Dec −5° bleibt am 21. Juni die ganze Nacht zwischen ~16° und ~35° Höhe.
        let target = PlanTarget {
            object: make_object("test:leak", "NGC 6500", &[], 270.0, -5.0, "nebula", Some((60.0, 60.0))),
            filter: FilterChoice::Lp,
            class: TargetClass::Bright,
        };
        let tonight = build_tonight(TonightInput {
            place: make_place(directions),
            site,
            sky: place_sky.clone(),
            night: Some("2026-06-21".to_owned()),
            now_ms,
            catalog_ready: true,
            curated: vec![target.clone()],
            projects: Vec::new(),
            scope: astro_plan::default_scope(),
        })
        .unwrap();
        assert_eq!(tonight.targets.len(), 1);

        let open = build_open_projects(OpenProjectsInput {
            place: make_place(directions),
            site,
            sky: place_sky,
            night: Some("2026-06-21".to_owned()),
            now_ms,
            curated: vec![target.clone()],
            projects: vec![OpenProjectInput {
                id: 7,
                display_name: "Testnebel".to_owned(),
                center: (270.0, -5.0),
                exposure: make_exposure(&[("LP", 3_600.0)]),
                object: Some(target.object),
            }],
            goals: HashMap::new(),
            defaults: GoalDefaults::default(),
        })
        .unwrap();
        assert_eq!(open.projects.len(), 1);

        // `PlaceDetail` enthält gar keine Höhenkurven und muss komplett frei von `50.1` und `10.4` sein.
        let place_json = serde_json::to_string(&place_detail).unwrap();
        for forbidden in ["latitude", "longitude", "50.1", "10.4"] {
            assert!(!place_json.to_lowercase().contains(forbidden), "{forbidden} in {place_json}");
        }

        // Bei `Tonight` und `OpenProjects` dürfen weder Feldnamen noch genaue Werte erscheinen; außerhalb der
        // zeitlichen Mond-/Objekt-Höhenkurven (in denen ein Wert zufällig 10,4° treffen könnte) auch nicht `50.1`/`10.4`.
        for value in [serde_json::to_value(&tonight).unwrap(), serde_json::to_value(&open).unwrap()] {
            let full = serde_json::to_string(&value).unwrap();
            let lower = full.to_lowercase();
            for forbidden in ["latitude", "longitude", "50.12", "10.43"] {
                assert!(!lower.contains(forbidden), "{forbidden} in {full}");
            }
            let mut without_curves = value;
            if let Some(obj) = without_curves.as_object_mut() {
                obj.remove("moon");
                if let Some(list) = obj.get_mut("targets").and_then(|v| v.as_array_mut()) {
                    for entry in list {
                        if let Some(map) = entry.as_object_mut() {
                            map.remove("altitudes");
                        }
                    }
                }
                if let Some(list) = obj.get_mut("projects").and_then(|v| v.as_array_mut()) {
                    for entry in list {
                        if let Some(map) = entry.as_object_mut() {
                            map.remove("altitudes");
                        }
                    }
                }
            }
            let meta = serde_json::to_string(&without_curves).unwrap();
            assert!(!meta.contains("50.1"), "50.1 in {meta}");
            assert!(!meta.contains("10.4"), "10.4 in {meta}");
        }
    }

    #[test]
    fn year_horizon_and_weather_nights_validate_inputs_and_skip_non_dark() {
        let site = site_50_10();
        let now_ms = parse_utc("2026-12-19T18:00:00Z").unwrap();

        assert!(validate_coordinates(0.0, -90.0).is_ok());
        assert!(validate_coordinates(359.9, 90.0).is_ok());
        assert!(validate_coordinates(360.0, 0.0).is_err());
        assert!(validate_coordinates(-0.1, 0.0).is_err());
        assert!(validate_coordinates(10.0, 90.1).is_err());
        assert!(validate_coordinates(f64::NAN, 10.0).is_err());

        assert!(build_horizon(site, now_ms + (MAX_OFFSET_MS as i64), now_ms).is_ok());
        assert!(build_horizon(site, now_ms - (MAX_OFFSET_MS as i64), now_ms).is_ok());
        assert!(build_horizon(site, now_ms + (MAX_OFFSET_MS as i64) + 1, now_ms).is_err());
        assert!(build_horizon(site, now_ms - (MAX_OFFSET_MS as i64) - 1, now_ms).is_err());

        // Wetter-Nächte: sieben Nächte ab der laufenden Nacht, Polartag liefert keine.
        let forecast = Forecast {
            fetched_ms: now_ms,
            hours: (0..48)
                .map(|h| WeatherHour {
                    unix_ms: now_ms + h * HOUR_MS - 4 * HOUR_MS,
                    clouds: Some(10.0),
                    clouds_low: None,
                    clouds_mid: None,
                    clouds_high: None,
                    temperature: None,
                    dew_point: None,
                    wind: None,
                    rain_probability: None,
                })
                .collect(),
            chances: Vec::new(),
        };
        let nights = build_weather_nights(&forecast, site, now_ms);
        assert_eq!(nights.len(), 7);
        assert_eq!(nights[0].night, "2026-12-19");
        assert!(nights[0].clouds.is_some());
        assert!(nights[6].clouds.is_none());
        assert_eq!(nights[0].clear.as_ref().map(Vec::len), Some(1), "10 % Bewölkung ist eine klare Nacht");
        assert_eq!(nights[6].clear, None);

        // Um drei Uhr nachts abgefragt: Die Antwort beginnt mit dem Vortag und deckt den Abend der laufenden Nacht ab.
        let at_three = parse_utc("2026-12-20T02:00:00Z").unwrap();
        let from_yesterday = Forecast {
            fetched_ms: at_three,
            hours: Vec::new(),
            chances: (0..9 * 24)
                .map(|h| weather::ChanceHour {
                    unix_ms: parse_utc("2026-12-19T00:00:00Z").unwrap() + h * HOUR_MS,
                    chance: 0.9,
                })
                .collect(),
        };
        let running = build_weather_nights(&from_yesterday, site, at_three);
        assert_eq!(running[0].night, "2026-12-19");
        assert_eq!(running[0].clear.as_ref().map(Vec::len), Some(1));
        assert!(running.iter().all(|night| night.clear.is_some()), "auch die siebte Nacht ist abgedeckt");

        // Die Zeitleiste zeigt dieselben sieben Nächte auch ganz ohne Vorhersage.
        let week = build_week(site, now_ms);
        assert_eq!(
            week.iter().map(|night| night.night.as_str()).collect::<Vec<_>>(),
            nights.iter().map(|night| night.night.as_str()).collect::<Vec<_>>()
        );

        let polar = Site::new(71.0, 10.0).unwrap();
        let summer = parse_utc("2026-06-21T12:00:00Z").unwrap();
        assert!(build_weather_nights(&forecast, polar, summer).is_empty());
        assert!(build_week(polar, summer).is_empty());

        // Jahreskurve liefert 73 Nächte ab 1. Januar des laufenden Jahres.
        let year = build_year_plan(
            &make_place([DirectionChoice::Free; DIRECTIONS]),
            site,
            &PlaceSky::default(),
            Equatorial { ra: 83.8221, dec: -5.3911 },
            now_ms,
        )
        .unwrap();
        assert_eq!(year.sure.nights.len(), 73);
        assert_eq!(year.open.nights.len(), 73);
        assert_eq!(year.sure.nights[0].night, "2026-01-01");

        // Offene Projekte: Reihenfolge `sure` absteigend, dann `sure + new`, dann Name.
        let mut dirs = [DirectionChoice::Blocked; DIRECTIONS];
        dirs[2] = DirectionChoice::Free;
        dirs[6] = DirectionChoice::Learned;
        let open = build_open_projects(OpenProjectsInput {
            place: make_place(dirs),
            site,
            sky: PlaceSky::default(),
            night: Some("2026-12-19".to_owned()),
            now_ms,
            curated: Vec::new(),
            projects: vec![
                OpenProjectInput {
                    id: 1,
                    display_name: "Zeta".to_owned(),
                    center: (90.0, -40.0),
                    exposure: Exposure::default(),
                    object: None,
                },
                OpenProjectInput {
                    id: 2,
                    display_name: "Alpha".to_owned(),
                    center: (90.0, -40.0),
                    exposure: Exposure::default(),
                    object: None,
                },
                OpenProjectInput {
                    id: 3,
                    display_name: "West".to_owned(),
                    center: (310.0, 35.0),
                    exposure: Exposure::default(),
                    object: None,
                },
                OpenProjectInput {
                    id: 4,
                    display_name: "Ost".to_owned(),
                    center: (135.0, 20.0),
                    exposure: Exposure::default(),
                    object: None,
                },
                OpenProjectInput {
                    id: 5,
                    display_name: "Fertig".to_owned(),
                    center: (135.0, 20.0),
                    exposure: make_exposure(&[("IRCUT", 40_000.0)]),
                    object: None,
                },
            ],
            goals: HashMap::new(),
            defaults: GoalDefaults::default(),
        })
        .unwrap();
        let order: Vec<i64> = open.projects.iter().map(|p| p.project).collect();
        assert_eq!(order, vec![4, 3, 2, 1, 5], "Mit erreichter Zielzeit ans Ende");
    }
}
