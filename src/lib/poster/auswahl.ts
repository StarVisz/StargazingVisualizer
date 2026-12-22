// Was auf das Jahresposter kommt: ein Bild je Objekt, vorausgewählt alle mit fertigem Bild, dazu was der Nutzer
// geändert hat. Reine Rechnung.

import type { Project } from "../types";
import { MAX_TILE_ZOOM, type TileView } from "./raster";

/** Ein Objekt des Jahres mit allen Ordnern, die dazugehören. */
export interface PosterObject {
  /** Bleibt über Umzüge der Bibliothek gleich: Katalogkennung (`object:…`) oder Ordnername (`ordner:…`) */
  key: string;
  /** Ordner, dessen Hauptbild gezeigt wird */
  project: Project;
  /** Alle Ordner mit fertigem Bild, zum Tauschen, bester zuerst. Enthält `project`. */
  choices: Project[];
  /** Kennungen aller Ordner des Objekts, auch ohne fertiges Bild: Ihre Aufnahmen zählen zusammen */
  members: number[];
  /** Erste Nacht des Objekts in diesem Jahr oder Datum des Bildes, `JJJJ-MM-TT` */
  date: string;
}

/** Was der Nutzer für ein Jahr festgelegt hat. Steht im Index unter `poster-<Jahr>`. */
export interface PosterSettings {
  /** Überschrift, z. B. `Mein Astrojahr` */
  title: string;
  /** Herausgenommene Objekte (Schlüssel) */
  removed: string[];
  /** Eigene Reihenfolge (Schlüssel). Was fehlt, folgt nach Datum. Leer: alles nach Datum. */
  order: string[];
  /** Titelbild (Schlüssel), `null`: Vorschlag der App */
  hero: string | null;
  /** Anderer Ordner für ein Objekt: Schlüssel → Ordnername */
  picks: Record<string, string>;
  /** Eigene Ausschnitte: Schlüssel, für das Titelbild mit dem Zusatz `#titel` */
  views: Record<string, TileView>;
}

export const DEFAULT_TITLE = "Mein Astrojahr";
export const emptySettings = (): PosterSettings => ({ title: DEFAULT_TITLE, removed: [], order: [], hero: null, picks: {}, views: {} });

/**
 * Aufnahmenächte eines Projekts in einem Jahr (aus dem Index), Schlüssel ist die Projektkennung. Fehlt ein Projekt, hat
 * es in diesem Jahr keine Aufnahmen.
 */
export type FirstNights = ReadonlyMap<number, string>;

/** Datum des Hauptbilds (`JJJJ-MM-TT`) für Projekte ganz ohne Aufnahmen, Schlüssel ist die Projektkennung. */
export type ImageDates = ReadonlyMap<number, string>;

const MAX_TITLE_LENGTH = 60;
const FORBIDDEN_KEYS = new Set(["__proto__", "constructor", "prototype"]);

function clamp(value: number, low: number, high: number): number {
  return value < low ? low : value > high ? high : value;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/**
 * Taugt das Hauptbild fürs Poster? Fertige und daraus abgeleitete Bilder immer, sonst nur, was der Nutzer selbst als
 * Hauptbild festgelegt hat. Ein Stack oder die Rohaufnahme einer Serie kommt nie von allein darauf.
 */
export function isPosterImage({ kind, mainImage, mainImagePinned }: Project): boolean {
  if (kind === "other" || !mainImage || mainImage.role === "stack" || mainImage.role === "masterstack") return false;
  return mainImagePinned || mainImage.role === "final" || mainImage.role === "derived";
}

function groupKey(project: Project): string {
  if (project.kind === "deepsky" && project.object !== null && project.object.id !== "") {
    return `object:${project.object.id}`;
  }
  return `ordner:${project.name.toLowerCase()}`;
}

function groupProjects(projects: readonly Project[]): Map<string, Project[]> {
  const groups = new Map<string, Project[]>();
  for (const project of projects) {
    if (project.kind === "other") continue;
    const key = groupKey(project);
    const list = groups.get(key);
    if (list) list.push(project);
    else groups.set(key, [project]);
  }
  return groups;
}

function parseIsoYear(iso: string | null | undefined): number | null {
  if (!iso) return null;
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(iso);
  if (!match) return null;
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  const check = new Date(Date.UTC(year, month - 1, day));
  if (check.getUTCFullYear() !== year || check.getUTCMonth() !== month - 1 || check.getUTCDate() !== day) {
    return null;
  }
  return year;
}

function earliestImageDate(finished: readonly Project[], imageDates: ImageDates): string | null {
  let earliest: string | null = null;
  for (const member of finished) {
    const imgDate = imageDates.get(member.id);
    if (imgDate !== undefined && parseIsoYear(imgDate) !== null) {
      if (earliest === null || imgDate < earliest) earliest = imgDate;
    }
  }
  return earliest;
}

function compareChoices(a: Project, b: Project): number {
  if (b.exposure.seconds !== a.exposure.seconds) return b.exposure.seconds - a.exposure.seconds;
  const modA = a.mainImage?.modifiedMs ?? 0;
  const modB = b.mainImage?.modifiedMs ?? 0;
  if (modB !== modA) return modB - modA;
  const byName = a.name.localeCompare(b.name, "de");
  if (byName !== 0) return byName;
  if (a.name < b.name) return -1;
  if (a.name > b.name) return 1;
  return a.id - b.id;
}

function comparePosterObjects(a: PosterObject, b: PosterObject): number {
  if (a.date < b.date) return -1;
  if (a.date > b.date) return 1;
  if (a.key < b.key) return -1;
  if (a.key > b.key) return 1;
  return 0;
}

function orderObjects(objects: readonly PosterObject[], order: readonly string[]): PosterObject[] {
  const byKey = new Map<string, PosterObject>();
  for (const obj of objects) {
    byKey.set(obj.key, obj);
  }

  const byDate = [...objects].sort(comparePosterObjects);
  const result: PosterObject[] = [];
  const seen = new Set<string>();

  for (const key of order) {
    if (seen.has(key)) continue;
    const obj = byKey.get(key);
    if (obj !== undefined) {
      result.push(obj);
      seen.add(key);
    }
  }

  for (const obj of byDate) {
    if (!seen.has(obj.key)) {
      result.push(obj);
      seen.add(obj.key);
    }
  }

  return result;
}

/** So weit nimmt der Index Angaben an. Andere Jahre stammen aus kaputten Dateiköpfen. */
const YEARS = [1900, 2200] as const;

/** Jahre, für die es ein Poster geben kann, neuestes zuerst: von der ersten bis zur letzten Nacht und aus den Bilddaten. */
export function posterYears(projects: readonly Project[], imageDates: ImageDates): number[] {
  const groups = groupProjects(projects);
  const years = new Set<number>();

  for (const group of groups.values()) {
    const finished = group.filter(isPosterImage);
    if (finished.length === 0) continue;

    const hasAnyLights = group.some((member) => member.firstNight !== null || member.lastNight !== null);
    if (hasAnyLights) {
      for (const member of group) {
        const first = parseIsoYear(member.firstNight) ?? parseIsoYear(member.lastNight);
        const last = parseIsoYear(member.lastNight) ?? first;
        if (first === null || last === null) continue;
        // Wer 2024 begann und 2026 endete, kann auch 2025 belichtet haben. Ob es so war, weiß der Index.
        for (let year = Math.max(first, YEARS[0]); year <= Math.min(last, YEARS[1]); year++) years.add(year);
      }
    } else {
      const imgYear = parseIsoYear(earliestImageDate(finished, imageDates));
      if (imgYear !== null && imgYear >= YEARS[0] && imgYear <= YEARS[1]) years.add(imgYear);
    }
  }

  return [...years].sort((a, b) => b - a);
}

/** Objekte eines Jahres mit mindestens einem fertigen Bild, nach Datum, bei Gleichstand nach Schlüssel. */
export function posterObjects(
  projects: readonly Project[],
  year: number,
  firstNights: FirstNights,
  imageDates: ImageDates,
  picks: Readonly<Record<string, string>>,
): PosterObject[] {
  if (!Number.isInteger(year)) return [];

  const groups = groupProjects(projects);
  const result: PosterObject[] = [];

  for (const [key, group] of groups.entries()) {
    const finished = group.filter(isPosterImage);
    if (finished.length === 0) continue;

    let date: string | null = null;
    for (const member of group) {
      const night = firstNights.get(member.id);
      if (night !== undefined && parseIsoYear(night) === year) {
        if (date === null || night < date) date = night;
      }
    }

    if (date === null) {
      const hasAnyLights = group.some((member) => member.firstNight !== null || member.lastNight !== null);
      if (hasAnyLights) continue;

      const imgDate = earliestImageDate(finished, imageDates);
      if (imgDate === null || parseIsoYear(imgDate) !== year) continue;
      date = imgDate;
    }

    const choices = [...finished].sort(compareChoices);
    const rawPick = Object.hasOwn(picks, key) ? picks[key] : undefined;
    const picked =
      typeof rawPick === "string" && rawPick !== ""
        ? choices.find((choice) => choice.name.toLowerCase() === rawPick.toLowerCase())
        : undefined;
    const project = picked ?? choices[0];
    if (project === undefined) continue;

    result.push({
      key,
      project,
      choices,
      members: group.map((member) => member.id),
      date,
    });
  }

  result.sort(comparePosterObjects);
  return result;
}

export interface Arrangement {
  hero: PosterObject | null;
  /** Kacheln ohne Titelbild, in der Reihenfolge des Posters */
  tiles: PosterObject[];
  /** Herausgenommene, nach Datum */
  removed: PosterObject[];
}

/**
 * Wendet die Angaben des Nutzers an. Unbekannte Schlüssel werden übergangen. Ist das Titelbild nicht (mehr) dabei oder
 * `null`, schlägt die App das Objekt mit der längsten Belichtung vor (`seconds`, Schlüssel → Sekunden im Jahr), bei
 * Gleichstand das frühere.
 */
export function arrange(objects: readonly PosterObject[], settings: PosterSettings, seconds: ReadonlyMap<string, number>): Arrangement {
  const ordered = orderObjects(objects, settings.order);
  const removedSet = new Set(settings.removed);
  const removed = [...objects].filter((obj) => removedSet.has(obj.key)).sort(comparePosterObjects);
  const active = ordered.filter((obj) => !removedSet.has(obj.key));

  if (active.length === 0) {
    return { hero: null, tiles: [], removed };
  }

  let hero: PosterObject | null =
    settings.hero !== null ? (active.find((obj) => obj.key === settings.hero) ?? null) : null;

  if (hero === null) {
    for (const obj of active) {
      if (hero === null) {
        hero = obj;
        continue;
      }
      const rawSec = seconds.get(obj.key) ?? 0;
      const rawBest = seconds.get(hero.key) ?? 0;
      const sec = Number.isFinite(rawSec) ? rawSec : 0;
      const bestSec = Number.isFinite(rawBest) ? rawBest : 0;
      if (sec > bestSec || (sec === bestSec && comparePosterObjects(obj, hero) < 0)) {
        hero = obj;
      }
    }
  }

  const heroKey = hero?.key ?? null;
  const tiles = heroKey === null ? active : active.filter((obj) => obj.key !== heroKey);
  return { hero, tiles, removed };
}

/**
 * Neue Reihenfolge, nachdem die Kachel `key` an die Stelle `index` der Kacheln gezogen wurde. Gibt die vollständige
 * Reihenfolge aller Schlüssel zurück. Das Titelbild und Herausgenommene behalten ihren Platz hinter ihrem bisherigen
 * Vorgänger. `index` wird auf den erlaubten Bereich begrenzt, ein unbekannter Schlüssel ändert nichts.
 */
export function moveTile(objects: readonly PosterObject[], arrangement: Arrangement, settings: PosterSettings, key: string, index: number): string[] {
  const fullOrder = orderObjects(objects, settings.order).map((obj) => obj.key);
  const tileKeys = arrangement.tiles.map((tile) => tile.key);
  const from = tileKeys.indexOf(key);
  if (from === -1) return fullOrder;

  const target = Number.isNaN(index) ? from : clamp(Math.trunc(index), 0, tileKeys.length - 1);

  const tileSet = new Set(tileKeys);
  const leading: string[] = [];
  const afterTile = new Map<string, string[]>();
  let lastTile: string | null = null;

  for (const k of fullOrder) {
    if (tileSet.has(k)) {
      lastTile = k;
    } else if (lastTile === null) {
      leading.push(k);
    } else {
      const followers = afterTile.get(lastTile);
      if (followers) followers.push(k);
      else afterTile.set(lastTile, [k]);
    }
  }

  const movedTiles = [...tileKeys];
  const [moved] = movedTiles.splice(from, 1);
  if (moved !== undefined) {
    movedTiles.splice(target, 0, moved);
  }

  const nextOrder: string[] = [...leading];
  for (const tileKey of movedTiles) {
    nextOrder.push(tileKey);
    const followers = afterTile.get(tileKey);
    if (followers) {
      nextOrder.push(...followers);
    }
  }
  return nextOrder;
}

function readStringList(value: unknown): string[] {
  if (!Array.isArray(value)) return [];
  const result: string[] = [];
  const seen = new Set<string>();
  for (const item of value) {
    if (typeof item === "string" && item.length > 0 && !seen.has(item)) {
      result.push(item);
      seen.add(item);
    }
  }
  return result;
}

/** Datum eines Bildes aus dem Dateikopf (`JJJJ-MM-TT…`), `null` bei leeren oder unmöglichen Angaben. */
export function imageDay(dateObs: string | null | undefined): string | null {
  const day = dateObs?.slice(0, 10);
  return day && parseIsoYear(day) !== null ? day : null;
}

/** Liest gespeicherte Angaben. Kaputtes oder Fehlendes wird durch die Vorgabe ersetzt, nie ein Fehler. */
export function readSettings(value: unknown): PosterSettings {
  if (!isRecord(value)) return emptySettings();

  const rawTitle = value["title"];
  const title =
    typeof rawTitle === "string" ? Array.from(rawTitle).slice(0, MAX_TITLE_LENGTH).join("") : DEFAULT_TITLE;

  const removed = readStringList(value["removed"]);
  const order = readStringList(value["order"]);

  const rawHero = value["hero"];
  const hero = typeof rawHero === "string" && rawHero.length > 0 ? rawHero : null;

  const picks: Record<string, string> = {};
  const rawPicks = value["picks"];
  if (isRecord(rawPicks)) {
    for (const [k, v] of Object.entries(rawPicks)) {
      if (k.length > 0 && !FORBIDDEN_KEYS.has(k) && typeof v === "string" && v.length > 0) {
        picks[k] = v;
      }
    }
  }

  const views: Record<string, TileView> = {};
  const rawViews = value["views"];
  if (isRecord(rawViews)) {
    for (const [k, v] of Object.entries(rawViews)) {
      if (k.length === 0 || FORBIDDEN_KEYS.has(k) || !isRecord(v)) continue;
      const zoom = v["zoom"];
      const x = v["x"];
      const y = v["y"];
      if (
        typeof zoom === "number" &&
        Number.isFinite(zoom) &&
        typeof x === "number" &&
        Number.isFinite(x) &&
        typeof y === "number" &&
        Number.isFinite(y)
      ) {
        views[k] = {
          zoom: clamp(zoom, 1, MAX_TILE_ZOOM),
          x: clamp(x, 0, 1),
          y: clamp(y, 0, 1),
        };
      }
    }
  }

  return { title, removed, order, hero, picks, views };
}
