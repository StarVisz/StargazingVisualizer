// Alle Angaben, die eine Tafel zeigen kann, aus Projekt, Bild und Nächten. Reine Rechnung, deutsch formatiert.
// Der Aufnahmeort kommt hier nie vor, auch nicht mittelbar: Die Objekthöhe fehlt absichtlich, weil die höchste Höhe
// den Breitengrad verrät.

import { distance, duration, filterShort, integer, longDate, magnitude, shortDate } from "../format";
import { decLabel, raLabel } from "../himmelsraster";
import { center } from "../sky/wcs";
import type { ImageRow, ProjectCard, SessionRow, SkyObject } from "../types";

export type SectionKey = "objekt" | "aufnahme" | "technik" | "himmel";

export const SECTION_TITLES: Record<SectionKey, string> = {
  objekt: "Objekt",
  aufnahme: "Aufnahme",
  technik: "Technik und Bild",
  himmel: "Himmel und Qualität",
};

export interface InfoRow {
  key: string;
  section: SectionKey;
  label: string;
  value: string;
}

export interface InfoInput {
  card: ProjectCard;
  object: SkyObject | null;
  image: ImageRow;
  /** Alle Bilder des Projekts, für den Bearbeitungsverlauf */
  images: ImageRow[];
  sessions: SessionRow[];
  /** Mittlere Halbwertsbreite der Einzelaufnahmen, z. B. `2,8″`, `null` ohne Messung */
  sharpness: string | null;
}

export interface FilterShare {
  label: string;
  seconds: number;
  count: number;
  /** Anteil an der Gesamtbelichtung, 0 bis 1 */
  share: number;
}

export interface NightLine {
  night: string;
  /** z. B. `Dualband` oder `Dualband, Breitband` */
  filters: string;
  /** z. B. `240 × 10 s` */
  frames: string;
  seconds: number;
  /** Beleuchteter Anteil des Mondes 0 bis 1, `null` ohne Zeitpunkt */
  moon: number | null;
}

const zahl = (value: number, digits: number) =>
  value.toLocaleString("de-DE", { minimumFractionDigits: digits, maximumFractionDigits: digits });

/** Ganze Zahl mit echtem Minuszeichen. */
const signed = (value: number) => (value < 0 ? `−${integer(-value)}` : integer(value));

/** `1,3° × 0,7°`, `42′ × 28′` aus Breite und Höhe in Grad. */
export function fieldText(width: number, height: number): string {
  const larger = Math.max(width, height);
  if (larger >= 1) return `${zahl(width, 1)}° × ${zahl(height, 1)}°`;
  const minutes = (value: number) => zahl(value * 60, value * 60 < 10 ? 1 : 0);
  return larger >= 1 / 60 ? `${minutes(width)}′ × ${minutes(height)}′` : `${zahl(width * 3600, 0)}″ × ${zahl(height * 3600, 0)}″`;
}

/** `0h 42m 44s · +41° 16′` */
export const positionText = (ra: number, dec: number) => `${raLabel(ra, 1 / 240)} · ${decLabel(dec, 1 / 60)}`;

/** Gleiche Werte zusammenfassen: `80`, `80–120`. */
function span(values: number[], unit = ""): string | null {
  if (!values.length) return null;
  const low = Math.min(...values);
  const high = Math.max(...values);
  const text = (value: number) => `${Number.isInteger(value) ? integer(value) : zahl(value, 1)}`;
  return `${low === high ? text(low) : `${text(low)}–${text(high)}`}${unit}`;
}

/** Nach Belichtungszeit gewichtetes Mittel über alle Nächte mit dem Wert. */
function weighted(sessions: SessionRow[], value: (row: SessionRow) => number | null | undefined): number | null {
  let sum = 0;
  let weight = 0;
  for (const row of sessions) {
    const own = value(row);
    if (own == null || !(row.seconds > 0)) continue;
    sum += own * row.seconds;
    weight += row.seconds;
  }
  return weight > 0 ? sum / weight : null;
}

export function filterShares(card: ProjectCard): FilterShare[] {
  const total = card.exposure.seconds;
  return card.exposure.byFilter
    .filter((entry) => entry.seconds > 0)
    .toSorted((a, b) => b.seconds - a.seconds)
    .map((entry) => ({
      label: filterShort(entry.filter),
      seconds: entry.seconds,
      count: entry.count,
      share: total > 0 ? entry.seconds / total : 0,
    }));
}

/** Eine Zeile je Nacht, neueste zuletzt. */
export function nightLines(sessions: SessionRow[]): NightLine[] {
  const nights = new Map<string, SessionRow[]>();
  for (const row of sessions) {
    if (!row.night) continue;
    nights.set(row.night, [...(nights.get(row.night) ?? []), row]);
  }
  return [...nights]
    .toSorted(([a], [b]) => a.localeCompare(b))
    .map(([night, rows]) => {
      const count = rows.reduce((sum, row) => sum + row.count, 0);
      const seconds = rows.reduce((sum, row) => sum + row.seconds, 0);
      const exposures = [...new Set(rows.map((row) => row.exposureS))];
      const frames =
        exposures.length === 1 ? `${integer(count)} × ${zahl(exposures[0]!, 0)} s` : `${integer(count)} Aufnahmen`;
      return {
        night,
        filters: [...new Set(rows.map((row) => filterShort(row.filter)))].join(", "),
        frames,
        seconds,
        moon: weighted(rows, (row) => row.sky?.moonIllumination),
      };
    });
}

/** Alle Angaben in fester Reihenfolge. Fehlende Werte fehlen, statt als Strich zu erscheinen. */
export function collectInfo(input: InfoInput): InfoRow[] {
  const { card, object, image, sessions } = input;
  const rows: InfoRow[] = [];
  const add = (section: SectionKey, key: string, label: string, value: string | null | undefined) => {
    if (value) rows.push({ key, section, label, value });
  };

  if (object) {
    add("objekt", "art", "Art", object.kindLabel);
    add("objekt", "sternbild", "Sternbild", object.constellation);
    if (object.distanceLy) add("objekt", "entfernung", "Entfernung", distance(object.distanceLy));
    if (object.magnitude != null) add("objekt", "helligkeit", "Helligkeit", magnitude(object.magnitude));
    if (object.sizeArcmin) add("objekt", "groesse", "Größe am Himmel", angularText(object.sizeArcmin));
  }
  const position = object ? ([object.ra, object.dec] as const) : image.wcs ? center(image.wcs) : null;
  if (position) add("objekt", "position", "Position (J2000)", positionText(position[0], position[1]));

  if (card.exposure.seconds > 0) add("aufnahme", "belichtung", "Belichtung", duration(card.exposure.seconds));
  if (card.exposure.count > 0) {
    const exposures = [...new Set(sessions.map((row) => row.exposureS).filter((value) => value > 0))];
    add(
      "aufnahme",
      "aufnahmen",
      "Einzelaufnahmen",
      exposures.length === 1
        ? `${integer(card.exposure.count)} × ${zahl(exposures[0]!, 0)} s`
        : `${integer(card.exposure.count)}${exposures.length ? ` (${span(exposures, " s")})` : ""}`,
    );
  }
  if (card.nights === 1 && card.firstNight) add("aufnahme", "naechte", "Nacht", longDate(card.firstNight));
  else if (card.nights > 1 && card.firstNight && card.lastNight)
    add("aufnahme", "naechte", "Nächte", `${card.nights} · ${shortDate(card.firstNight)} – ${shortDate(card.lastNight)}`);
  const shares = filterShares(card);
  if (shares.length) add("aufnahme", "filter", "Filter", shares.map((entry) => `${entry.label} ${duration(entry.seconds)}`).join(" · "));

  const cameras = [...new Set(sessions.map((row) => row.camera).filter((value): value is string => Boolean(value)))];
  add("technik", "geraet", "Ausrüstung", cameras.join(" · "));
  add("technik", "gain", "Gain", span(sessions.map((row) => row.gain).filter((value): value is number => value != null)));
  const temperatures = sessions.flatMap((row) => [row.tempMinC, row.tempMaxC]).filter((value): value is number => value != null);
  if (temperatures.length) {
    const low = Math.round(Math.min(...temperatures));
    const high = Math.round(Math.max(...temperatures));
    add("technik", "sensor", "Sensortemperatur", `${low === high ? signed(low) : `${signed(low)} bis ${signed(high)}`} °C`);
  }
  if (image.field) add("technik", "bildfeld", "Bildfeld", fieldText(image.field[0], image.field[1]));
  if (image.scaleArcsec) add("technik", "aufloesung", "Auflösung", `${zahl(image.scaleArcsec, 2)}″/px`);
  if (image.northAngle != null) add("technik", "drehung", "Drehung", `${signed(Math.round(image.northAngle))}°`);
  if (image.width && image.height) add("technik", "bildgroesse", "Bildgröße", `${integer(image.width)} × ${integer(image.height)} px`);
  if (image.stackCount) add("technik", "stack", "Gestapelt", `${integer(image.stackCount)} Aufnahmen`);
  add("technik", "programm", "Bearbeitung", image.program ?? input.images.find((other) => other.program)?.program);

  const moon = weighted(sessions, (row) => row.sky?.moonIllumination);
  if (moon != null) add("himmel", "mond", "Mond", `Ø ${Math.round(moon * 100)} % beleuchtet`);
  const separation = sessions
    .map((row) => row.sky?.moonSeparation)
    .filter((value): value is number => value != null);
  if (separation.length) add("himmel", "mondabstand", "Mondabstand", `mindestens ${Math.round(Math.min(...separation))}°`);
  const dark = weighted(sessions, (row) => row.sky?.dark);
  if (dark != null) add("himmel", "dunkel", "Echte Nacht", `${Math.round(dark * 100)} % der Belichtung`);
  add("himmel", "schaerfe", "Sternschärfe (FWHM)", input.sharpness);
  return rows;
}

/** Größe aus Bogenminuten, kürzer als `angularSize`: `3,0° × 1,0°`, `18′ × 12′`. */
function angularText([major, minor]: [number, number]): string {
  return fieldText(major / 60, minor / 60).replace(/^(.+) × \1$/, "$1");
}

const STEPS: [RegExp, string][] = [
  [/stacking/i, "Stacking"],
  [/beschneiden|crop/i, "Zuschnitt"],
  [/drizzle/i, "Drizzle"],
  [/graxpert.*(background|hintergrund)|background extraction|hintergrund(extraktion|abzug)|subsky/i, "Hintergrundabzug"],
  [/farbkalibrierung|color calibration|\bpcc\b|\bspcc\b/i, "Farbkalibrierung"],
  [/denoise|entrausch|rauschunterdr|noise reduction/i, "Entrauschen"],
  [/deconv|sharpen|schärf/i, "Schärfen"],
  [/starnet|sternentfernung|starless|sterne entfernt/i, "Sterne getrennt"],
  [/stretch|ghs|histogramm|asinh|veralux v/i, "Streckung"],
  [/curves|kurven/i, "Kurven"],
  [/scnr|grünreduktion/i, "Grünreduktion"],
  [/sättigung|saturation/i, "Sättigung"],
];

/** Lesbare Schritte aus Sirils HISTORY-Zeilen, jeder einmal, in der Reihenfolge des ersten Auftretens. Unbekanntes fällt weg. */
export function processingSteps(history: string[]): string[] {
  const steps: string[] = [];
  for (const line of history) {
    const step = STEPS.find(([pattern]) => pattern.test(line))?.[1];
    if (step && !steps.includes(step)) steps.push(step);
  }
  return steps;
}

/** Bearbeitung des Bildes; ist sein eigener Verlauf kurz, der ausführlichste im Projekt (meist der Stack). */
export function projectSteps(image: ImageRow, images: ImageRow[]): string[] {
  const own = processingSteps(image.history);
  if (own.length >= 3) return own;
  const best = images.map((other) => processingSteps(other.history)).reduce((a, b) => (b.length > a.length ? b : a), own);
  return best;
}
