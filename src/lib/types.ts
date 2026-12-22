// Entspricht crates/astro-index/src/model.rs und src-tauri/src/commands.rs.

import type { Wcs } from "./sky/wcs";

export type ProjectKind = "deepsky" | "solarsystem" | "other";
export type LightsState = "none" | "local" | "archived" | "both" | "offline" | "missing";
export type RootRole = "library" | "archive";
export type ImageRole =
  | "final"
  | "stack"
  | "masterstack"
  | "starless"
  | "starmask"
  | "channel"
  | "intermediate"
  | "derived"
  | "sequence";
export type FolderKind = "root" | "lights" | "process" | "old" | "output" | "calibration" | "rejected" | "other";
export type ProjectStatus = "open" | "done";

export interface FilterExposure {
  filter: string;
  seconds: number;
  count: number;
}

export interface Exposure {
  seconds: number;
  count: number;
  byFilter: FilterExposure[];
}

export interface ImageRef {
  id: number;
  /** "stack" oder "masterstack", wenn es noch kein fertiges Bild gibt */
  role: ImageRole;
  width: number;
  height: number;
  modifiedMs: number;
}

export interface SkyObject {
  id: string;
  code: string;
  name: string | null;
  kind: string;
  kindLabel: string;
  constellation: string;
  ra: number;
  dec: number;
  magnitude: number | null;
  sizeArcmin: [number, number] | null;
  distanceLy: number | null;
  aliases: string[];
}

export interface ProjectCard {
  id: number;
  /** Ordnername */
  name: string;
  /** Vom Nutzer vergebener Anzeigename */
  title: string | null;
  kind: ProjectKind;
  objectCode: string | null;
  center: [number, number] | null;
  mainImage: ImageRef | null;
  mainImagePinned: boolean;
  imageCount: number;
  exposure: Exposure;
  nights: number;
  firstNight: string | null;
  lastNight: string | null;
  lights: LightsState;
  libraryBytes: number;
  archiveBytes: number;
  changedMs: number;
  status: ProjectStatus;
  /** Letzte Entscheidung des Nutzers über den Status, `null`: noch nie entschieden */
  statusMs: number | null;
  /** Neue Aufnahmen haben das abgeschlossene Projekt wieder geöffnet */
  reopenedMs: number | null;
  /** Aussortierte Aufnahmen, in keiner anderen Zahl enthalten */
  rejected: Exposure;
}

export interface Project extends ProjectCard {
  object: SkyObject | null;
}

export interface ImageRow {
  id: number;
  relPath: string;
  role: ImageRole;
  sizeBytes: number;
  modifiedMs: number;
  width: number | null;
  height: number | null;
  filter: string | null;
  stackCount: number | null;
  dateObs: string | null;
  program: string | null;
  /** Himmelskoordinaten der Datei, `null` ohne Lösung. */
  wcs: Wcs | null;
  wcsSource: string | null;
  scaleArcsec: number | null;
  northAngle: number | null;
  field: [number, number] | null;
  history: string[];
  isLinear: boolean | null;
  error: string | null;
}

export interface SessionRow {
  night: string;
  filter: string;
  exposureS: number;
  gain: number | null;
  camera: string | null;
  count: number;
  seconds: number;
  tempMinC: number | null;
  tempMaxC: number | null;
  first: string | null;
  last: string | null;
  /** Mond, Höhe und Dunkelheit, `null` ohne Zeitpunkt oder Koordinaten. */
  sky: SessionSky | null;
}

/** Mond, Objekthöhe und Dunkelheit über die Aufnahmen einer Zeile. Ohne Aufnahmeort fehlen Höhen und Dunkelheit. */
export interface SessionSky {
  /** Mittlerer beleuchteter Anteil, 0 bis 1 */
  moonIllumination: number;
  /** Kleinster Abstand Mond–Objekt in Grad */
  moonSeparation: number;
  /** Anteil der Aufnahmen mit Mond über dem Horizont, 0 bis 1 */
  moonUp: number | null;
  altitudeMin: number | null;
  altitudeMax: number | null;
  /** Anteil der Aufnahmen in echter Nacht (Sonne unter −18°), 0 bis 1 */
  dark: number | null;
  /** Aufnahmen mit offensichtlich falschem Ort im Dateikopf, gerechnet mit dem Ort der übrigen dieser Nacht */
  siteCorrected: number;
}

/** Welche Aufnahmen zusammen zählen: Projekte (leer: alle) und Nächte, beide eingeschlossen. */
export interface LightQuery {
  projects: number[];
  from?: string | null;
  to?: string | null;
}

export interface LightSummary {
  seconds: number;
  count: number;
  nights: number;
  firstNight: string | null;
  lastNight: string | null;
}

export interface FolderRow {
  relPath: string;
  kind: FolderKind;
  fileCount: number;
  sizeBytes: number;
}

export interface LocationRow {
  id: number;
  path: string;
  role: RootRole;
  linkSource: "library" | "auto" | "user";
  available: boolean;
  online: boolean;
  sizeBytes: number;
  folders: FolderRow[];
}

export interface ProjectDetail {
  card: ProjectCard;
  object: SkyObject | null;
  notes: string;
  images: ImageRow[];
  sessions: SessionRow[];
  locations: LocationRow[];
}

export interface PeriodRow {
  period: string;
  exposure: Exposure;
  projects: string[];
  /** Nur bei Nächten: beleuchteter Anteil des Mondes zur mittleren Aufnahmezeit */
  moon: number | null;
}

export type Darkness = "day" | "civil" | "nautical" | "astronomical" | "dark";

/** Unter welchem Himmel belichtet wurde, je Filter. */
export interface SkyStatistics {
  moonDown: Exposure;
  /** Mond über dem Horizont: unter 25 %, unter 50 %, unter 75 %, ab 75 % beleuchtet */
  moonUp: Exposure[];
  /** Dunkelste Stufe zuerst, Stufen ohne Belichtung fehlen */
  darkness: { darkness: Darkness; exposure: Exposure }[];
  /** Ohne Aufnahmeort, Zeitpunkt oder Koordinaten */
  unknown: Exposure;
}

/** Zeitpunkte einer Nacht in ms seit 1970, `null` wenn das Ereignis nicht eintritt. */
export interface Twilight {
  sunset: number | null;
  civilDusk: number | null;
  nauticalDusk: number | null;
  astronomicalDusk: number | null;
  astronomicalDawn: number | null;
  nauticalDawn: number | null;
  civilDawn: number | null;
  sunrise: number | null;
}

export interface CurvePoint {
  unixMs: number;
  sunAltitude: number;
  moonAltitude: number;
  targetAltitude: number;
}

export interface NightFrame {
  fileName: string;
  sizeBytes: number;
  startMs: number;
  seconds: number;
  filter: string;
}

export interface NightChart {
  night: string;
  fromMs: number;
  toMs: number;
  twilight: Twilight | null;
  curve: CurvePoint[];
  frames: NightFrame[];
  moonIllumination: number;
  moonWaxing: boolean;
  siteCorrected: number;
}

/** Spur als Strecke in Pixeln der Datei */
export interface Trail {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

/** Messwerte einer Einzelaufnahme: Helligkeiten als Anteil des Vollausschlags, Längen in Pixeln der Datei. */
export interface FrameQuality {
  background: number | null;
  noise: number | null;
  stars: number;
  saturated: number;
  fwhm: number | null;
  hfd: number | null;
  eccentricity: number | null;
  trails: Trail[];
  /** Bogensekunden je Pixel */
  pixelScale: number | null;
}

export interface LightQuality {
  lightId: number;
  fileName: string;
  sizeBytes: number;
  night: string | null;
  startMs: number | null;
  filter: string;
  exposureS: number;
  gain: number | null;
  camera: string | null;
  reachable: boolean;
  quality: FrameQuality | null;
  error: string | null;
  /** Liegt in `aussortiert` */
  rejected: boolean;
  /** Vom Nutzer durchgesehen und behalten */
  kept: boolean;
}

export interface QualityCounts {
  total: number;
  measured: number;
  /** Ungemessen und gerade erreichbar */
  pending: number;
}

export interface QualityProgress {
  /** `null`: alle neuen oder alle Aufnahmen, nicht nur ein Projekt */
  projectId: number | null;
  /** Von selbst gestartet, nach dem Einlesen */
  automatic: boolean;
  done: number;
  total: number;
  failed: number;
}

export interface QualityEnd {
  projectId: number | null;
  automatic: boolean;
  measured: number;
  failed: number;
  cancelled: boolean;
  /** Macht nur Platz für einen Auftrag oder das Einlesen und geht danach von selbst weiter */
  paused: boolean;
  /** Projekte, zu denen gemessene Aufnahmen gehören */
  projects: number[];
  message: string | null;
}

export interface DuplicateFolder {
  projectId: number;
  lightSetId: number;
  path: string;
  role: RootRole;
  available: boolean;
  files: number;
}

export interface DuplicateLights {
  folders: DuplicateFolder[];
  files: number;
  bytes: number;
  extraBytes: number;
}

export interface ImageFile {
  imageId: number;
  projectId: number;
  path: string;
  sizeBytes: number;
  role: string;
}

export interface IdenticalReport {
  groups: { sizeBytes: number; files: ImageFile[] }[];
  compared: number;
  bytesRead: number;
  unreadable: string[];
}

export interface AstrobinSettings {
  /** AstroBin-Nummer je Filter aus dem Dateikopf, z. B. `{ LP: "4321" }` */
  filters: Record<string, string>;
  sensorTemperature: boolean;
}

export interface Statistics {
  exposure: Exposure;
  nights: number;
  projectsWithLights: number;
  cameras: FilterExposure[];
  months: PeriodRow[];
  byNight: PeriodRow[];
  duplicateFiles: number;
  duplicateBytes: number;
  sky: SkyStatistics;
}

export interface VolumeRow {
  letter: string;
  label: string;
  totalBytes: number;
  freeBytes: number;
  isHdd: boolean | null;
  astroBytes: number;
}

export interface StorageOverview {
  volumes: VolumeRow[];
  projects: { id: number; name: string; lights: LightsState; locations: LocationRow[]; sizeBytes: number }[];
}

export interface RootStatus {
  id: number;
  path: string;
  role: RootRole;
  online: boolean;
  /** Kennung des Laufwerks, sobald der Ordner einmal erreichbar war */
  volumeGuid: string | null;
}

/** Was aus der App verschwände, wenn Ordner wegfallen. Dateien bleiben immer liegen. */
export interface RemovalImpact {
  /** Projekte, deren letzter Ordner wegfällt */
  projects: number;
  /** Davon mit Angaben des Nutzers, die sich die App merkt */
  titles: number;
  notes: number;
  statuses: number;
  /** Festgelegte Hauptbilder, auch aus Projekten, die mit anderen Ordnern bleiben */
  pinnedImages: number;
  /** Alles in den wegfallenden Ordnern */
  images: number;
  lights: number;
}

// Archiv: crates/astro-archive (journal.rs, run.rs, candidates.rs) und src-tauri/src/archive.rs

export type JobKind = "move" | "copy" | "recycle" | "sort" | "import";
export type JobState =
  | "planned"
  | "comparing"
  | "copying"
  | "deleting"
  | "moving"
  | "done"
  | "paused"
  | "conflict"
  | "cancelling"
  | "cancelled";
export type FileState =
  | "pending"
  | "same"
  | "conflict"
  | "skipped"
  | "copying"
  | "verified"
  | "deleting"
  | "deleted"
  | "kept"
  | "removing"
  | "removed"
  | "confirmed"
  | "recycling"
  | "recycled"
  | "moving"
  | "moved";

export interface RestoreOffer {
  projectId: number;
  lightSetId: number;
  source: string;
  target: string;
  files: number;
  bytes: number;
  existingAtTarget: number;
}

export interface ArchiveOffer extends RestoreOffer {
  /** Aussortierte Aufnahmen daneben: mitnehmen oder Papierkorb */
  rejected: { lightSetId: number; source: string; target: string; files: number; bytes: number } | null;
  /** Nur noch ein Ordner `aussortiert`, dessen lights schon weg sind */
  onlyRejected: boolean;
}

/** Was mit den Aussortierten beim Archivieren passiert */
export type RejectedChoice = "take" | "recycle";

export interface ArchiveChoice {
  lightSetId: number;
  /** Anderes Ziel als vorgeschlagen */
  target: string | null;
  rejected: RejectedChoice;
}

export type CleanupKind = "sirilIntermediates" | "duplicateStack" | "duplicateLights";

export interface CleanupOffer {
  key: string;
  kind: CleanupKind;
  projectId: number;
  title: string;
  detail: string;
  files: number;
  bytes: number;
}

/** Ein Auftrag eines Plans. */
export interface PlanPart {
  kind: JobKind;
  projectId: number | null;
  title: string;
  source: string;
  target: string | null;
  files: number;
  totalBytes: number;
  /** Was wirklich kopiert wird, ohne gleichnamige Dateien am Ziel */
  copyBytes: number;
  freeBytes: number | null;
  existing: number;
  problems: string[];
  notes: string[];
  seconds: number;
}

/** Was die App vor dem Start zeigt: ein oder mehrere Aufträge, die nacheinander laufen. */
export interface PlanView {
  token: number;
  parts: PlanPart[];
  /** Was den Plan als Ganzes betrifft, etwa zu wenig Platz für alle zusammen */
  problems: string[];
  files: number;
  totalBytes: number;
  seconds: number;
}

export interface JobProgress {
  job: number;
  state: JobState;
  filesDone: number;
  filesTotal: number;
  bytesDone: number;
  bytesTotal: number;
  current: string | null;
  kind: JobKind;
  title: string;
  /** Der wievielte Auftrag der Reihe, ab 1 */
  position: number;
  /** Aufträge in der Reihe */
  queued: number;
}

export interface JobSummary {
  id: number;
  kind: JobKind;
  projectId: number | null;
  title: string;
  sourceVolume: string;
  sourceDir: string;
  targetVolume: string | null;
  targetDir: string | null;
  writeManifest: boolean;
  state: JobState;
  message: string | null;
  createdMs: number;
  updatedMs: number;
  finishedMs: number | null;
  files: number;
  bytes: number;
  doneFiles: number;
  doneBytes: number;
  /** Dateien, die geblieben, ausgelassen oder strittig sind */
  openFiles: number;
  /** Eine Quelle ist gelöscht oder im Papierkorb, oder es stand unmittelbar bevor: Verwerfen geht nicht mehr */
  deletionStarted: boolean;
  /** Macht diesen Auftrag rückgängig */
  undoOf: number | null;
  /** Wurde (oder wird gerade) durch diesen Auftrag rückgängig gemacht */
  undoneBy: number | null;
}

export interface JobsView {
  open: JobSummary[];
  history: JobSummary[];
  running: boolean;
  progress: JobProgress | null;
}

export interface JobFile {
  relPath: string;
  size: number;
  state: FileState;
  message: string | null;
}

export interface JobEnd {
  id: number;
  kind: JobKind | null;
  projectId: number | null;
  /** Titel des Auftrags, leer, wenn er nicht lesbar ist */
  title: string;
  state: JobState | null;
  message: string | null;
  error: string | null;
  /** Auftrag fertig, aber der Index ließ sich nicht nachführen */
  warning: string | null;
  /** Dateien, die der Auftrag ausgelassen hat */
  left: number;
}

/** Ende einer ganzen Reihe von Aufträgen. */
export interface QueueEnd {
  results: JobEnd[];
  /** Aufträge, die nicht mehr begonnen wurden, weil einer angehalten hat */
  waiting: number;
}

export interface ScanProgress {
  phase: "listing" | "images" | "lights" | "finishing";
  current: string;
  done: number;
  total: number;
}

export interface ScanReport {
  projects: number;
  images: number;
  lights: number;
  headersRead: number;
  /** Zum ersten Mal gesehene Einzelaufnahmen, ohne den Bestand neuer Ordner */
  newLights: number;
  /** Abgeschlossene Projekte, die neue Aufnahmen wieder geöffnet haben */
  reopened: number[];
  /** Zusammengelegte Projekte der Reihe nach, `from` gibt es nicht mehr */
  merged: { from: number; into: number }[];
  issues: { path: string; message: string }[];
  /** Ordner, die sich nicht vollständig lesen ließen. Der Index ändert dort nichts */
  unread: string[];
  offlineRoots: string[];
  cancelled: boolean;
  durationMs: number;
}

export interface ScanStatus {
  running: boolean;
  lastReport: ScanReport | null;
  catalogReady: boolean;
  catalogLoading: boolean;
}

/** Dieselben Sterne in zwei Aufnahmen, stark vergrößert (src-tauri/src/lights.rs). */
export interface Loupe {
  /** Größe der Datei in Pixeln, so liegen die Koordinaten der Spuren */
  fileWidth: number;
  fileHeight: number;
  /** Die erste Zeile der Datei liegt auf dem Schirm unten */
  bottomUp: boolean;
  /** `false`: keine gemeinsamen Sterne gefunden, jede Reihe zeigt die hellsten ihrer Aufnahme */
  same: boolean;
  side: number;
  reference: LoupeCrops;
  current: LoupeCrops;
}

/** Ausschnitte nebeneinander, drei Bytes je Pixel. `count` 0: kein brauchbarer Stern. */
export interface LoupeCrops {
  count: number;
  width: number;
  height: number;
  pixels: number[];
}

// Import: crates/astro-import und src-tauri/src/importing.rs

export interface SeestarDevice {
  /** Z. B. `F:\\` */
  root: string;
  label: string;
  volume: string;
  totalBytes: number;
  freeBytes: number;
}

export type ImportTarget =
  | {
      kind: "project";
      projectId: number;
      folder: string;
      lightsDir: string;
      /** Ältere Aufnahmen, die nur im Archiv liegen und sich dazuholen lassen */
      archivedCount: number;
      archivedBytes: number;
    }
  | { kind: "newFolder"; folder: string; lightsDir: string; otherFilter: boolean };

export interface ImportGroup {
  key: string;
  sourceDir: string;
  name: string;
  code: string;
  mosaic: boolean;
  filter: string;
  newCount: number;
  newBytes: number;
  newSeconds: number;
  exposures: number[];
  nights: string[];
  knownCount: number;
  goneCount: number;
  goneBytes: number;
  target: ImportTarget;
  /** Das Gerät hat ein Vorschaubild */
  hasPreview: boolean;
}

export interface ImportView {
  device: SeestarDevice;
  /** Steigt mit jedem Lesen, Teil der Adresse der Vorschaubilder */
  reading: number;
  groups: ImportGroup[];
  issues: string[];
  /** Freier Platz und Laufwerk der Bibliothek, `null` wenn sie gerade fehlt */
  library: { letter: string; freeBytes: number } | null;
}

export interface ImportChoice {
  key: string;
  /** Vorhandenes Projekt oder Name eines neuen Ordners */
  target: { projectId: number } | { folder: string };
  /** Früher gelöschte Aufnahmen mitnehmen */
  gone: boolean;
  /** Ältere aus dem Archiv dazuholen */
  restore: boolean;
}

/** Galaxie aus NED-LVS (crates/astro-galaxies). */
export interface Galaxy {
  name: string;
  ra: number;
  dec: number;
  kind: string;
  z: number | null;
  zUnc: number | null;
  zSpectroscopic: boolean | null;
  distanceMpc: number | null;
  diameterArcsec: number | null;
  axisRatio: number | null;
  positionAngle: number | null;
  magKs: number | null;
}

export interface GalaxyStatus {
  ready: boolean;
  version: string | null;
  count: number;
  loading: boolean;
}

/** Speicher für besuchte Gegenden des Fotohimmels (src-tauri/src/sky.rs) */
export interface SkyStore {
  usedBytes: number;
  tiles: number;
  limitBytes: number;
  /** Erlaubte Obergrenzen, aufsteigend */
  choices: number[];
  offline: boolean;
}

/** Antwort auf die Frage nach einer neuen Version (src-tauri/src/updates.rs) */
export interface UpdateInfo {
  current: string;
  /** `null`: noch keine Fassung veröffentlicht */
  latest: string | null;
  newer: boolean;
  url: string | null;
}
