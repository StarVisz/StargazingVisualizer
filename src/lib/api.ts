import { invoke } from "@tauri-apps/api/core";
import type { PosterSettings } from "./poster/auswahl";
import type {
  ArchiveChoice,
  ArchiveOffer,
  AstrobinSettings,
  CleanupOffer,
  DuplicateLights,
  Galaxy,
  GalaxyStatus,
  IdenticalReport,
  ImageRef,
  ImportChoice,
  ImportTarget,
  ImportView,
  JobFile,
  JobsView,
  LightQuality,
  LightQuery,
  LightSummary,
  Loupe,
  NightChart,
  PlanView,
  Project,
  ProjectDetail,
  ProjectStatus,
  QualityCounts,
  QualityProgress,
  RemovalImpact,
  RestoreOffer,
  RootRole,
  RootStatus,
  ScanStatus,
  SeestarDevice,
  SkyStore,
  Statistics,
  StorageOverview,
  UpdateInfo,
} from "./types";
import type { Field } from "./labels/prepare";
import type {
  AssumedPlace,
  GoalDefaults,
  NewWish,
  OpenProjects,
  PlaceCard,
  PlaceDetail,
  PlaceSettings,
  PlanNight,
  SpotNight,
  Tonight,
  WeatherView,
  Wish,
  YearPlan,
} from "./planung/types";
import type { MapStatus, PlacePosition, TownHit } from "./karte/karte.svelte";
import type { ScopeView } from "./teleskope.svelte";
import type { HorizonFrame } from "./planung/horizont";
import type { Wcs } from "./sky/wcs";
import type { Stretch } from "./viewer/renderer";

export const listProjects = () => invoke<Project[]>("list_projects");
export const getProject = (id: number) => invoke<ProjectDetail>("get_project", { id });
export const getStatistics = () => invoke<Statistics>("get_statistics");
export const getStorage = () => invoke<StorageOverview>("get_storage");
export const getRoots = () => invoke<RootStatus[]>("get_roots");
export const setRoots = (roots: { path: string; role: RootRole }[]) => invoke<void>("set_roots", { roots });
/** Was aus der App verschwände, wenn nur noch `roots` eingerichtet wären. Ändert nichts. */
export const removalImpact = (roots: { path: string; role: RootRole }[]) =>
  invoke<RemovalImpact>("removal_impact", { roots });
/** `blocked`: Ein Auftrag oder eine Messung läuft, danach liest die App ohnehin neu ein. */
export const startScan = (force = false) => invoke<"started" | "running" | "blocked">("start_scan", { force });
export const cancelScan = () => invoke<void>("cancel_scan");
export const scanStatus = () => invoke<ScanStatus>("scan_status");
export const setMainImage = (projectId: number, imageId: number | null) =>
  invoke<void>("set_main_image", { projectId, imageId });
export const setTitle = (projectId: number, title: string | null) => invoke<void>("set_title", { projectId, title });
export const setNotes = (projectId: number, notes: string) => invoke<void>("set_notes", { projectId, notes });
/** Alle Änderungen oder keine. */
export const setStatus = (changes: { projectId: number; status: ProjectStatus }[]) =>
  invoke<void>("set_status", { changes });
export const revealProject = (id: number, locationId: number) => invoke<void>("reveal_project", { id, locationId });
export const revealImage = (imageId: number) => invoke<void>("reveal_image", { imageId });
export const openInSiril = (imageId: number) => invoke<void>("open_in_siril", { imageId });

/** Adresse eines Vorschaubilds. Die Änderungszeit sorgt dafür, dass neue Fassungen neu geladen werden. */
export function previewUrl(image: Pick<ImageRef, "id" | "modifiedMs">, size: 320 | 720 | 1600 | 3200): string {
  return `http://vorschau.localhost/${image.id}/${Math.trunc(image.modifiedMs)}/${size}`;
}

export interface StretchInfo {
  linked: Stretch;
  unlinked: Stretch;
  linear: boolean;
}
/** `null`: Dort liegt nicht mehr die Fassung, die der Index kennt. */
export const imageStretch = (imageId: number) => invoke<StretchInfo | null>("image_stretch", { imageId });

/** Kachel `level/x/y` eines FITS-Bildes oder mit `original` die unveränderte JPG- oder PNG-Datei. */
export function pixelUrl(image: Pick<ImageRef, "id" | "modifiedMs">, part: string): string {
  return `http://pixel.localhost/${image.id}/${Math.trunc(image.modifiedMs)}/${part}`;
}

export const downloadCatalogs = () => invoke<void>("download_catalogs");
export const cancelCatalogDownload = () => invoke<void>("cancel_catalog_download");

export const imageField = (imageId: number) => invoke<Field | null>("image_field", { imageId });
/** Objekte im sichtbaren Himmelsausschnitt (Norden oben), `null` über 30° Bildfeld oder ohne Katalog. */
export const skyField = (ra: number, dec: number, fov: number, width: number, height: number) =>
  invoke<Field | null>("sky_field", { ra, dec, fov, width: Math.round(width), height: Math.round(height) });

export interface SolveReport {
  method: "seiza" | "siril";
  seconds: number;
  stars: number | null;
  scaleArcsec: number;
  center: [number, number];
}
export const solveImage = (imageId: number, projectId: number) =>
  invoke<SolveReport>("solve_image", { imageId, projectId });

export interface WikiSummary {
  title: string;
  extract: string;
  url: string;
  cached: boolean;
}
export const wikipediaSummary = (candidates: string[]) =>
  invoke<WikiSummary | null>("wikipedia_summary", { candidates });
export const openWikipedia = (url: string) => invoke<void>("open_wikipedia", { url });

export const linkLocation = (locationId: number, projectId: number) =>
  invoke<void>("link_location", { locationId, projectId });

// Aufträge (src-tauri/src/archive.rs). Sie laufen nacheinander. Ereignisse: archiv-fortschritt, archiv-auftrag nach
// jedem, archiv-ende nach der ganzen Reihe.

export const archiveOffers = () => invoke<{ archive: ArchiveOffer[]; restore: RestoreOffer[] }>("archive_offers");
/** Liest `process`-Ordner und FITS-Köpfe, dauert einige Sekunden. */
export const cleanupOffers = () => invoke<CleanupOffer[]>("cleanup_offers");
export const planArchive = (items: ArchiveChoice[]) => invoke<PlanView>("plan_archive", { items });
export const planRestore = (lightSetId: number) => invoke<PlanView>("plan_restore", { lightSetId });
export const planCleanup = (keys: string[]) => invoke<PlanView>("plan_cleanup", { keys });
/** Aussortieren (`out`) oder zurücklegen: verschiebt jede erreichbare Kopie. */
export const planSort = (projectId: number, lights: Pick<LightQuality, "fileName" | "sizeBytes">[], out: boolean) =>
  invoke<PlanView>("plan_sort", {
    projectId,
    lights: lights.map(({ fileName, sizeBytes }) => ({ fileName, sizeBytes })),
    out,
  });
/** Macht ein Aussortieren rückgängig und startet sofort. */
export const undoJob = (id: number) => invoke<number[]>("undo_job", { id });
export const startJob = (token: number) => invoke<number[]>("start_job", { token });
export const resumeJobs = (ids: number[]) => invoke<void>("resume_jobs", { ids });
export const discardJobs = (ids: number[]) => invoke<void>("discard_jobs", { ids });
export const skipConflicts = (id: number) => invoke<void>("skip_conflicts", { id });
export const cancelJob = () => invoke<void>("cancel_job");
export const jobList = () => invoke<JobsView>("job_list");
export const jobFiles = (id: number) => invoke<JobFile[]>("job_files", { id });

// Import vom Seestar (src-tauri/src/importing.rs)

export const seestarDevices = () => invoke<SeestarDevice[]>("seestar_devices");
/** Vergleicht die Aufnahmen auf dem Gerät mit dem Index, dauert einige Sekunden. */
export const seestarRead = () => invoke<ImportView>("seestar_read");
export const seestarCancel = () => invoke<void>("seestar_cancel");
export const importTarget = (target: ImportChoice["target"]) => invoke<ImportTarget>("import_target", { target });
/** Freier Name für einen neuen Ordner, auch wenn es das Objekt schon gibt. */
export const importNewFolder = (key: string) => invoke<ImportTarget>("import_new_folder", { key });
export const planImport = (choices: ImportChoice[]) => invoke<PlanView>("plan_import", { choices });
export const seestarPreviewUrl = (reading: number, index: number) =>
  `http://vorschau.localhost/seestar/${reading}/${index}`;

// Einzelaufnahmen (src-tauri/src/lights.rs)

/** Vorschau einer Einzelaufnahme, so hell wie die Vergleichsaufnahme: Nur so fällt ein heller Himmel auf. */
export const lightUrl = (light: Pick<LightQuality, "lightId" | "startMs">, referenceId: number, size: 160 | 1920) =>
  `http://vorschau.localhost/licht/${light.lightId}/${Math.max(0, Math.trunc(light.startMs ?? 0))}/${referenceId}/${size}`;
export const lightLoupe = (lightId: number, referenceId: number) =>
  invoke<Loupe>("light_loupe", { lightId, referenceId });
export const revealLight = (lightId: number) => invoke<void>("reveal_light", { lightId });

// Observatorium (src-tauri/src/sky.rs)

export interface SkyLevel {
  /** Höchste Kantenlänge dieser Stufe, Teil der Adresse */
  size: number;
  width: number;
  height: number;
}

/** Hauptbild eines Projekts mit Himmelskoordinaten. */
export interface SkyPhoto {
  projectId: number;
  imageId: number;
  version: string;
  /** Zeilen von unten gezählt, volle Bildgröße */
  wcs: Wcs;
  /** Kleinste Stufe zuerst */
  levels: SkyLevel[];
}

export const skyPhotos = () => invoke<SkyPhoto[]>("sky_photos");
/** Legt die Himmelsvorschau an, falls sie fehlt. Vorher aufrufen, dann kommt das Bild ohne Wartezeit. */
export const prepareSkyImage = (imageId: number, version: string, size: number) =>
  invoke<void>("prepare_sky_image", { imageId, version, size });
export const skyImageUrl = (photo: Pick<SkyPhoto, "imageId" | "version">, size: number) =>
  `http://vorschau.localhost/${photo.imageId}/${photo.version}/himmel/${size}`;

export interface SkyStatus {
  /** Milchstraße und Sternkatalog sind da. */
  dataReady: boolean;
  downloading: boolean;
  storedBytes: number;
  limitBytes: number;
  offline: boolean;
}
export const skyStatus = () => invoke<SkyStatus>("sky_status");
/** `check`: vorhandene Dateien nachrechnen und beschädigte neu laden. `false`: Die App geht gerade nicht ins Netz. */
export const downloadSkyData = (check = false) => invoke<boolean>("download_sky_data", { check });

export interface SearchHit {
  kind: "object" | "star" | "constellation";
  label: string;
  detail: string;
  ra: number;
  dec: number;
  fovDeg: number;
  objectId: string | null;
}
export const skySearch = (query: string, limit = 10) => invoke<SearchHit[]>("sky_search", { query, limit });

export interface ConstellationFigure {
  abbreviation: string;
  german: string;
  latin: string;
  lines: [[number, number], [number, number]][];
  labels: [number, number][];
}
export const constellationFigures = () =>
  invoke<{ figures: ConstellationFigure[]; credit: string }>("constellation_figures");

export const nightChart = (projectId: number, night: string) => invoke<NightChart>("night_chart", { projectId, night });
export const projectQuality = (projectId: number) => invoke<LightQuality[]>("project_quality", { projectId });
/** Startet die Messung eines Projekts oder aller (`null`). Liefert die Zahl der Aufnahmen, 0: nichts zu tun. */
export const qualityStart = (projectId: number | null) => invoke<number>("quality_start", { projectId });
/** Bei der Durchsicht behalten: Diese Aufnahmen legt die App nicht noch einmal vor. */
export const setKept = (lights: Pick<LightQuality, "fileName" | "sizeBytes">[], kept: boolean) =>
  invoke<void>("set_kept", { lights: lights.map(({ fileName, sizeBytes }) => ({ fileName, sizeBytes })), kept });
export const qualityCounts = () => invoke<QualityCounts>("quality_counts");
export const qualityCancel = () => invoke<void>("quality_cancel");
export const qualityStatus = () => invoke<QualityProgress | null>("quality_status");
export const duplicateLights = () => invoke<DuplicateLights[]>("duplicate_lights");
export const identicalImages = () => invoke<IdenticalReport>("identical_images");
export const astrobinSettings = () => invoke<AstrobinSettings>("astrobin_settings");
export const setAstrobinSettings = (settings: AstrobinSettings) => invoke<void>("set_astrobin_settings", { settings });
/** Belichtung, Aufnahmen und Nächte je Anfrage, jede Aufnahme nur einmal. */
export const lightSummaries = (queries: LightQuery[]) => invoke<LightSummary[]>("light_summaries", { queries });
/** Gespeicherte Angaben zum Jahresposter, ungeprüft (`readSettings` liest sie). */
export const posterSettings = (year: number) => invoke<unknown>("poster_settings", { year });
export const setPosterSettings = (year: number, settings: PosterSettings) =>
  invoke<void>("set_poster_settings", { year, settings });
export const galaxyStatus = () => invoke<GalaxyStatus>("galaxy_status");
export const downloadGalaxies = () => invoke<void>("download_galaxies");
export const cancelGalaxyDownload = () => invoke<void>("cancel_galaxy_download");
export const imageGalaxies = (imageId: number) => invoke<Galaxy[]>("image_galaxies", { imageId });

// Planung (src-tauri/src/planning.rs). Ohne `place` gilt der voreingestellte Standort, ohne `night` die laufende oder
// nächste Nacht.

export const planPlaces = () => invoke<PlaceCard[]>("plan_places");
export const planPlace = (place: number) => invoke<PlaceDetail>("plan_place", { place });
export const planSavePlace = (place: number, settings: PlaceSettings) =>
  invoke<void>("plan_save_place", { place, settings });
export const planDefaultPlace = (place: number) => invoke<void>("plan_default_place", { place });
/** Die laufende oder nächste Nacht und die sechs danach, auch ohne Wetter und Netz. */
export const planWeek = (place: number | null) => invoke<PlanNight[]>("plan_week", { place });
export const planTonight = (place: number | null, night: string | null) =>
  invoke<Tonight>("plan_tonight", { place, night });
export const planProjects = (place: number | null, night: string | null) =>
  invoke<OpenProjects>("plan_projects", { place, night });
/** Wie „Heute“, für beliebige Stellen am Himmel in derselben Reihenfolge. */
export const planSpots = (place: number | null, night: string | null, spots: [number, number][]) =>
  invoke<SpotNight[]>("plan_spots", { place, night, spots });
export const planYear = (place: number | null, ra: number, dec: number) =>
  invoke<YearPlan>("plan_year", { place, ra, dec });
/** Lage des Horizonts am Himmel, als Richtungen. Der Standort selbst bleibt in Rust. */
export const planHorizon = (place: number | null, unixMs: number) =>
  invoke<HorizonFrame>("plan_horizon", { place, unixMs: Math.round(unixMs) });
/** `seconds: null` kehrt zum Vorschlag zurück. */
export const planSetGoal = (project: number, filter: string, seconds: number | null) =>
  invoke<void>("plan_set_goal", { project, filter, seconds });
export const planGoalDefaults = () => invoke<GoalDefaults>("plan_goal_defaults");
/** `null` stellt die eingebauten Vorgaben wieder her. */
export const planSetGoalDefaults = (defaults: GoalDefaults | null) =>
  invoke<GoalDefaults>("plan_set_goal_defaults", { defaults });
/** `null`: Alle Aufnahmen des Projekts nennen ihren Ort selbst. */
export const planAssumedPlace = (project: number) => invoke<AssumedPlace | null>("plan_assumed_place", { project });
export const planSetAssumedPlace = (project: number, place: number) =>
  invoke<void>("plan_set_assumed_place", { project, place });
export const planWishes = () => invoke<Wish[]>("plan_wishes");
export const planSaveWish = (wish: NewWish) => invoke<number>("plan_save_wish", { wish });
export const planUpdateWish = (wish: Wish) => invoke<void>("plan_update_wish", { wish });
export const planRemoveWish = (id: number) => invoke<void>("plan_remove_wish", { id });
export const planWeatherEnabled = () => invoke<boolean>("plan_weather_enabled");
export const planSetWeather = (enabled: boolean) => invoke<void>("plan_set_weather", { enabled });
/** `null`, solange das Wetter ausgeschaltet ist. */
export const planWeather = (place: number | null) => invoke<WeatherView | null>("plan_weather", { place });

/** Seite des Wetterdienstes, seine Lizenz verlangt einen Verweis neben den Daten. */
export const openWeatherSource = () => invoke<void>("open_weather_source");

/** Name fürs Copyright, `null`: noch nie eingetragen */
export const authorName = () => invoke<string | null>("author_name");
export const setAuthorName = (name: string) => invoke<void>("set_author_name", { name });

// Himmelsspeicher (src-tauri/src/sky.rs) und Version (src-tauri/src/updates.rs)
export const skyStore = () => invoke<SkyStore>("sky_store");
export const skyStoreLimit = (limitBytes: number) => invoke<SkyStore>("sky_store_limit", { limitBytes });
export const skyStoreClear = () => invoke<SkyStore>("sky_store_clear");
export const appVersion = () => invoke<string>("app_version");
/** Fragt GitHub, nur auf Klick des Nutzers. */
export const checkUpdate = () => invoke<UpdateInfo>("check_update");
export const openUpdatePage = (version: string) => invoke<void>("open_update_page", { version });

// Karte der Standorte (src-tauri/src/maps.rs)
/** Seite von OpenStreetMap zu Urhebern und Lizenz */
export const openMapSource = () => invoke<void>("open_map_source");
export const mapStatus = () => invoke<MapStatus>("map_status");
/** Lädt ein Kartenpaket, mehrere nacheinander */
export const mapDownload = (id: string) => invoke<void>("map_download", { id });
export const mapCancel = (id: string) => invoke<void>("map_cancel", { id });
export const mapRemove = (id: string) => invoke<void>("map_remove", { id });
/** Orte aus der eingebauten Liste, ohne Internet */
export const searchTowns = (query: string) => invoke<TownHit[]>("search_towns", { query });
/** Setzt einen Standort in die Mitte eines Orts, er heißt zunächst wie der Ort. */
export const addTown = (town: number) => invoke<number>("add_town", { town });
/** Genaue Orte, nur für die Kartenansicht in den Einstellungen */
export const placePositions = () => invoke<PlacePosition[]>("place_positions");
export const addPlace = (latitude: number, longitude: number, name: string | null) =>
  invoke<number>("add_place", { latitude, longitude, name });
/** Gibt die neue Kennung zurück, sie hängt am Ort. */
export const movePlace = (place: number, latitude: number, longitude: number) =>
  invoke<number>("move_place", { place, latitude, longitude });
export const removePlace = (place: number) => invoke<void>("remove_place", { place });

// Teleskope (src-tauri/src/scopes.rs)
export const getScopes = () => invoke<ScopeView>("scopes");
export const setScopes = (own: string[], active: string) => invoke<ScopeView>("set_scopes", { own, active });

/** Himmelsbild eines Ziels genau im Bildfeld des Teleskops (src-tauri/src/cutouts.rs). */
export function targetImageUrl(ra: number, dec: number, scope: string): string {
  // 359,9996° rundet auf 360, das ist dieselbe Stelle wie 0.
  const part = (value: number) => (Math.abs(value) < 0.0005 ? "0.000" : value.toFixed(3));
  const turned = Math.round(ra * 1000) % 360_000;
  return `http://himmel.localhost/ziel/${scope}/${part(turned / 1000)}_${part(dec)}.jpg`;
}
