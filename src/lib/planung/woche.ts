// Rechnen für die gemeinsame Zeitleiste der sieben Nächte: Achse, Uhrzeiten, klare Fenster und passende Ziele.

import { effective, HOUR_MS } from "./nacht";
import type { PlanNight, Span, TonightTarget, WeatherHour } from "./types";

const HALF_HOUR_MS = 30 * 60_000;
const DAY_MS = 24 * HOUR_MS;
const DEFAULT_AXIS: WeekAxis = { from: 300, to: 1200 };

export interface ClearSpan {
  fromMs: number;
  toMs: number;
  /** 0 bis 1, null: einfache Vorhersage ohne Aussage zur Sicherheit */
  chance: number | null;
}

export interface ChanceHour {
  unixMs: number;
  chance: number;
}

/** Gemeinsame Leiste: Minuten seit 12 Uhr mittags des Abends, Ortszeit. 18 Uhr ist 360, 6 Uhr morgens 1080. */
export interface WeekAxis {
  from: number;
  to: number;
}

/** 12 Uhr Ortszeit am Datum des Abends (`JJJJ-MM-TT`) als Unix-Millisekunden */
export const noonMs = (night: string): number => new Date(`${night}T12:00:00`).getTime();

/**
 * Minuten auf der Uhr seit 12 Uhr des Abends. Maßgeblich ist die Uhr an der Wand, damit 2 Uhr in jeder Nacht an
 * derselben Stelle steht, auch über eine Zeitumstellung hinweg.
 */
export function clockMinute(night: string, unixMs: number): number {
  const base = new Date(noonMs(night));
  const date = new Date(unixMs);
  // Kalendertag-Abstand über UTC, damit 23- und 25-Stunden-Tage exakt als ein Tag zählen.
  const dayOffset = Math.round(
    (Date.UTC(date.getFullYear(), date.getMonth(), date.getDate()) -
      Date.UTC(base.getFullYear(), base.getMonth(), base.getDate())) /
      DAY_MS,
  );
  return (
    dayOffset * 1440 +
    (date.getHours() - 12) * 60 +
    date.getMinutes() +
    (date.getSeconds() + date.getMilliseconds() / 1000) / 60
  );
}

/** Gemeinsame Leiste von der vollen Stunde vor dem frühesten Sonnenuntergang bis nach dem spätesten Sonnenaufgang */
export function weekAxis(nights: readonly PlanNight[]): WeekAxis {
  if (!nights.length) return { ...DEFAULT_AXIS };
  let minStart = Infinity;
  let maxEnd = -Infinity;
  for (const night of nights) {
    const start =
      night.twilight.sunset !== null
        ? clockMinute(night.night, night.twilight.sunset)
        : clockMinute(night.night, night.fromMs) - 60;
    const end =
      night.twilight.sunrise !== null
        ? clockMinute(night.night, night.twilight.sunrise)
        : clockMinute(night.night, night.toMs) + 60;
    if (start < minStart) minStart = start;
    if (end > maxEnd) maxEnd = end;
  }
  const from = Math.floor(minStart / 60) * 60 || 0;
  const to = Math.ceil(maxEnd / 60) * 60 || 0;
  return { from, to };
}

/** Waagrechte Lage auf der gemeinsamen Leiste, auf 0 bis `width` begrenzt */
export function axisX(axis: WeekAxis, minute: number, width: number): number {
  if (axis.to <= axis.from || width <= 0) return 0;
  const raw = ((minute - axis.from) * width) / (axis.to - axis.from);
  return Math.min(width, Math.max(0, raw));
}

/** Volle Stunden auf der Leiste. Beschriftet wird jede zweite gerade Stunde, bei wenig Platz jede vierte. */
export function axisTicks(axis: WeekAxis, width: number): { minute: number; x: number; label: string | null }[] {
  if (axis.to <= axis.from || width <= 0) return [];
  const ticks: { minute: number; x: number; label: string | null }[] = [];
  const twoHoursPx = (120 * width) / (axis.to - axis.from);
  const every = twoHoursPx >= 34 ? 2 : 4;
  const first = Math.ceil(axis.from / 60) * 60 || 0;
  for (let minute = first; minute <= axis.to; minute += 60) {
    const hour = (((Math.round(minute / 60) + 12) % 24) + 24) % 24;
    const x = axisX(axis, minute, width);
    // Am Rand würde die Zahl abgeschnitten.
    const label = hour % every === 0 && x >= 8 && x <= width - 8 ? String(hour) : null;
    ticks.push({ minute, x, label });
  }
  return ticks;
}

/** Auf halbe Stunden gerundete Ortszeit: `23`, `3:30`, `0`, `18:30` */
export function halfHour(unixMs: number): string {
  const date = new Date(Math.round(unixMs / HALF_HOUR_MS) * HALF_HOUR_MS);
  const hour = date.getHours();
  return date.getMinutes() === 30 ? `${hour}:30` : String(hour);
}

const spanRange = (span: Pick<ClearSpan, "fromMs" | "toMs">): string => {
  const from = halfHour(span.fromMs);
  const to = halfHour(span.toMs);
  return from === to ? `gegen ${from}` : `${from} bis ${to}`;
};

/** `23 bis 3:30 Uhr`, bei gleicher gerundeter Uhrzeit (Zeitumstellung) `gegen 2 Uhr` */
export const spanText = (span: Pick<ClearSpan, "fromMs" | "toMs">): string => `${spanRange(span)} Uhr`;

/** Klare Fenster einer Nacht in kurzen Worten: `die ganze Nacht`, `23 bis 3:30 Uhr`, `19 bis 21 und 1 bis 5 Uhr` */
export function clearText(spans: readonly ClearSpan[], night: Pick<PlanNight, "fromMs" | "toMs">): string {
  if (spans.length === 0) return "";
  if (spans.length === 1) {
    const only = spans[0];
    if (!only) return "";
    if (only.fromMs <= night.fromMs + HALF_HOUR_MS && only.toMs >= night.toMs - HALF_HOUR_MS) {
      return "die ganze Nacht";
    }
    return spanText(only);
  }
  const picked = (
    spans.length === 2
      ? [...spans]
      : spans.toSorted((a, b) => b.toMs - b.fromMs - (a.toMs - a.fromMs) || a.fromMs - b.fromMs).slice(0, 2)
  ).toSorted((a, b) => a.fromMs - b.fromMs);
  const [first, second] = picked;
  if (!first || !second) return "";
  return `${spanRange(first)} und ${spanRange(second)} Uhr`;
}

/** Einordnung der Wahrscheinlichkeit eines klaren Fensters */
export function certainty(chance: number | null): { level: "sure" | "likely" | "maybe" | "plain"; label: string } {
  if (chance === null || Number.isNaN(chance)) return { level: "plain", label: "laut Vorhersage" };
  if (chance >= 0.75) return { level: "sure", label: "ziemlich sicher" };
  if (chance >= 0.55) return { level: "likely", label: "wahrscheinlich" };
  return { level: "maybe", label: "noch unsicher" };
}

/** Gemeinsame Zeit zweier aufsteigender, in sich überschneidungsfreier Listen von Zeiträumen */
export function overlapMs(a: readonly Span[], b: readonly Pick<Span, "fromMs" | "toMs">[]): number {
  let total = 0;
  let i = 0;
  let j = 0;
  while (i < a.length && j < b.length) {
    const left = a[i];
    const right = b[j];
    if (!left || !right) break;
    const from = Math.max(left.fromMs, right.fromMs);
    const to = Math.min(left.toMs, right.toMs);
    if (to > from) total += to - from;
    if (left.toMs < right.toMs) i++;
    else if (right.toMs < left.toMs) j++;
    else {
      i++;
      j++;
    }
  }
  return total;
}

/** Ziele, die in die klaren Fenster passen: sichere zuerst, darin nach gewichteter Bewertung absteigend */
export function clearTargets(
  targets: readonly TonightTarget[],
  clear: readonly ClearSpan[],
): { target: TonightTarget; clearMs: number }[] {
  const totalClearMs = clear.reduce((sum, span) => sum + Math.max(0, span.toMs - span.fromMs), 0);
  if (totalClearMs <= 0) return [];
  const minMs = Math.min(HALF_HOUR_MS, totalClearMs / 2);
  const scored: { target: TonightTarget; clearMs: number; score: number; index: number }[] = [];
  targets.forEach((target, index) => {
    const clearMs = overlapMs(effective(target).spans, clear);
    if (clearMs < minMs) return;
    const share = clearMs / totalClearMs;
    scored.push({ target, clearMs, score: target.rating.total * (0.5 + 0.5 * share), index });
  });
  scored.sort(
    (a, b) => Number(b.target.certain) - Number(a.target.certain) || b.score - a.score || a.index - b.index,
  );
  return scored.map(({ target, clearMs }) => ({ target, clearMs }));
}

const clamp01 = (value: number) => Math.min(1, Math.max(0, value));

/** Wie grau eine Stunde gezeichnet wird (0 klar bis 1 dicht), aufsteigend und ohne doppelte Stunden */
export function chanceCells(
  hours: readonly WeatherHour[],
  chances: readonly ChanceHour[],
): { unixMs: number; cloudy: number }[] {
  const byTime = new Map<number, number>();
  for (const entry of chances) {
    if (Number.isFinite(entry.chance) && !byTime.has(entry.unixMs)) {
      byTime.set(entry.unixMs, clamp01(1 - entry.chance));
    }
  }
  for (const hour of hours) {
    if (hour.clouds !== null && Number.isFinite(hour.clouds) && !byTime.has(hour.unixMs)) {
      byTime.set(hour.unixMs, clamp01(hour.clouds / 100));
    }
  }
  return [...byTime.entries()]
    .toSorted(([a], [b]) => a - b)
    .map(([unixMs, cloudy]) => ({ unixMs, cloudy }));
}

/** Zustand einer Nacht aus klaren Fenstern und mittlerer Bewölkung */
export function nightState(
  clear: readonly ClearSpan[] | null,
  clouds: { mean: number } | null,
): "clear" | "mixed" | "overcast" | "unknown" {
  if (clear === null) return "unknown";
  if (clear.length > 0) return "clear";
  if (clouds === null || !Number.isFinite(clouds.mean) || clouds.mean >= 80) return "overcast";
  return "mixed";
}
