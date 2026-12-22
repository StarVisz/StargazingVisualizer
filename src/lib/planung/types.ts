// Entspricht src-tauri/src/planning.rs, src-tauri/src/weather.rs, crates/astro-plan und der Planung in
// crates/astro-index/src/model.rs. Breite und Länge eines Standorts kommen hier nirgends vor, und das bleibt so.

import type { SkyObject, Twilight } from "../types";
import type { FramePlan } from "./rahmen";
import type { ChanceHour, ClearSpan } from "./woche";

export type FilterChoice = "LP" | "IRCUT";
export type TargetClass = "cluster" | "bright" | "faint";
export type DirectionChoice = "learned" | "free" | "blocked";

export interface Span {
  fromMs: number;
  toMs: number;
}

export interface PlanNight {
  /** Datum des Abends, `JJJJ-MM-TT` */
  night: string;
  /** `twilight`: Um die Sommersonnenwende wird es nicht ganz dunkel. */
  kind: "dark" | "twilight";
  fromMs: number;
  toMs: number;
  twilight: Twilight;
  moonIllumination: number;
  moonWaxing: boolean;
  moonUp: Span[];
}

export interface TargetNight {
  usableMs: number;
  spans: Span[];
  best: { unixMs: number; altitude: number; azimuth: number } | null;
  meanAltitude: number | null;
  moonSeparation: number | null;
  /** Anteil der nutzbaren Zeit mit Mond über dem Horizont */
  moonUp: number;
}

export interface Rating {
  total: number;
  time: number;
  altitude: number;
  moon: number;
  size: number;
  /** Wie viel das Ziel an sich hergibt */
  appeal: number;
}

export interface PlaceCard {
  id: number;
  name: string | null;
  roof: boolean;
  /** Ab Nord über Ost */
  directions: DirectionChoice[];
  isDefault: boolean;
  nights: number;
  frames: number;
  firstNight: string | null;
  lastNight: string | null;
  distanceKm: number;
  /** Vom Nutzer selbst gesetzt, lässt sich verschieben und löschen */
  manual: boolean;
}

export interface PlaceSettings {
  name: string | null;
  roof: boolean;
  directions: DirectionChoice[];
}

export interface Sight {
  azimuth: number;
  altitude: number;
}

export interface SeenSector {
  low: number;
  high: number;
  /** 0: ohne eigene Aufnahmen, zwischen zwei Nachbarn ergänzt */
  frames: number;
}

export interface DirectionState {
  choice: DirectionChoice;
  seenFrom: number | null;
  frames: number;
}

export interface PlaceDetail {
  card: PlaceCard;
  /** 36 Abschnitte zu 10° ab Nord über Ost */
  sectors: (SeenSector | null)[];
  directions: DirectionState[];
  tracks: Sight[][];
  minAltitude: number;
}

export interface TonightTarget {
  object: SkyObject;
  filter: FilterChoice;
  class: TargetClass;
  /** Eigene Projekte zu diesem Objekt, leer bei neuen Zielen */
  projects: number[];
  /** Projekt, auf dessen Hauptbild das Ziel nebenbei mit drauf ist */
  inside: number | null;
  sure: TargetNight;
  /** Zusätzliche Zeit in Richtungen, in die noch nie fotografiert wurde */
  new: TargetNight;
  certain: boolean;
  rating: Rating;
  /** Anteil am Bildfeld, über 1 braucht es ein Mosaik */
  fill: number | null;
  altitudes: number[];
}

/** Gemeinsames Zeitraster der Kurven: alle `stepMs` ab `fromMs`, der letzte Punkt liegt bei `toMs`. */
export interface CurveGrid {
  fromMs: number;
  toMs: number;
  stepMs: number;
}

/** Vorgeschlagene Zielzeiten je Objektart in Sekunden */
export interface GoalDefaults {
  cluster: number;
  bright: number;
  faint: number;
}

/** Standort, den die App für Aufnahmen ohne Ortsangabe annimmt */
export interface AssumedPlace {
  /** `null`: Es gibt noch keinen Standort */
  place: number | null;
  frames: number;
  /** Vom Nutzer gewählt statt angenommen */
  manual: boolean;
}

export interface Tonight extends CurveGrid {
  place: PlaceCard;
  night: PlanNight;
  /** Laufende oder nächste Nacht nach dem Kalender, auch wenn es darin nicht dunkel wird */
  runningNight: string;
  moon: number[];
  targets: TonightTarget[];
  catalogReady: boolean;
}

export interface FilterGoal {
  filter: string;
  seconds: number;
  goalSeconds: number;
  /** Vorschlag nach Objektart, nicht vom Nutzer geändert */
  suggested: boolean;
}

export interface OpenProject {
  project: number;
  class: TargetClass;
  filters: FilterGoal[];
  sure: TargetNight;
  new: TargetNight;
  altitudes: number[];
}

export interface OpenProjects extends CurveGrid {
  place: PlaceCard;
  night: PlanNight;
  moon: number[];
  projects: OpenProject[];
}

export interface YearCurve {
  nights: { night: string; usableMs: number; darkMs: number }[];
  /** Mittlere nutzbare Stunden je Nacht, Januar bis Dezember */
  months: (number | null)[];
  bestMonths: number[];
}

/** Was eine Stelle am Himmel in einer Nacht hergibt */
export interface SpotNight {
  sure: TargetNight;
  new: TargetNight;
  certain: boolean;
}

export interface YearPlan {
  sure: YearCurve;
  /** Sicherer und neuer Himmel zusammen */
  open: YearCurve;
}

export interface Wish {
  id: number;
  objectId: string | null;
  title: string;
  code: string | null;
  ra: number;
  dec: number;
  note: string;
  frame: FramePlan | null;
  addedMs: number;
}

export interface NewWish {
  objectId: string | null;
  title: string;
  code: string | null;
  ra: number;
  dec: number;
  note: string | null;
  frame: FramePlan | null;
}

export interface WeatherHour {
  unixMs: number;
  /** Bewölkung in Prozent: gesamt, tief, mittel, hoch */
  clouds: number | null;
  cloudsLow: number | null;
  cloudsMid: number | null;
  cloudsHigh: number | null;
  temperature: number | null;
  dewPoint: number | null;
  wind: number | null;
  rainProbability: number | null;
}

export interface WeatherNight {
  night: string;
  fromMs: number;
  toMs: number;
  moonIllumination: number;
  clouds: { mean: number; clearMs: number } | null;
  /** Fenster mit wahrscheinlich klarem Himmel, `null`: Die Vorhersage reicht nicht so weit */
  clear: ClearSpan[] | null;
}

export interface WeatherView {
  /** `chances` ist leer, wenn sich nur die einfache Vorhersage laden ließ. */
  forecast: { fetchedMs: number; hours: WeatherHour[]; chances: ChanceHour[] };
  nights: WeatherNight[];
}
