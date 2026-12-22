// Vorschlag, welche Projekte abgeschlossen sind. Entscheiden tut immer der Nutzer.

import type { Project } from "./types";

/** So lange muss die letzte Aufnahme eines Objekts zurückliegen. */
export const QUIET_DAYS = 30;

export interface StatusHint {
  /** Vorschlag der App */
  done: boolean;
  /** Für das Objekt gibt es ein fertiges Bild */
  finished: boolean;
  /** Tage seit der letzten Einzelaufnahme des Objekts, `null` ohne Einzelaufnahmen */
  days: number | null;
}

const MS_PER_DAY = 86_400_000;

/** Kalendertag als ganze Zahl seit 1970-01-01 (UTC), damit Sommerzeitwechsel die Differenz nicht verschieben. */
function parseIsoDay(iso: string): number | null {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(iso);
  if (!match) return null;
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  const utcMs = Date.UTC(year, month - 1, day);
  const check = new Date(utcMs);
  if (check.getUTCFullYear() !== year || check.getUTCMonth() !== month - 1 || check.getUTCDate() !== day) {
    return null;
  }
  return Math.round(utcMs / MS_PER_DAY);
}

function localDay(now: Date): number {
  return Math.round(Date.UTC(now.getFullYear(), now.getMonth(), now.getDate()) / MS_PER_DAY);
}

const groupKey = (project: Project): string =>
  project.kind !== "solarsystem" && project.object !== null && project.object.id !== ""
    ? `object:${project.object.id}`
    : `project:${project.id}`;

const hasFinishedImage = (project: Project): boolean =>
  project.mainImage !== null && project.mainImage.role !== "stack" && project.mainImage.role !== "masterstack";

/** Vorschlag je Projekt-ID. Ordner desselben Objekts gehören zusammen. */
export function statusHints(projects: readonly Project[], now: Date): Map<number, StatusHint> {
  const groups = new Map<string, Project[]>();
  for (const project of projects) {
    const key = groupKey(project);
    const members = groups.get(key);
    if (members) members.push(project);
    else groups.set(key, [project]);
  }

  const today = localDay(now);
  const hints = new Map<number, StatusHint>();

  for (const members of groups.values()) {
    const finished = members.some(hasFinishedImage);
    let latestDay: number | null = null;
    for (const project of members) {
      if (project.lastNight === null) continue;
      const day = parseIsoDay(project.lastNight);
      if (day !== null && (latestDay === null || day > latestDay)) {
        latestDay = day;
      }
    }
    const days = latestDay === null ? null : Math.max(0, today - latestDay);
    const done = finished && (days === null || days >= QUIET_DAYS);
    for (const project of members) {
      hints.set(project.id, { done, finished, days });
    }
  }

  return hints;
}

/** `heute`, `gestern`, `vor 72 Tagen` */
export function agoText(days: number): string {
  const whole = Math.max(0, Math.round(days));
  return whole === 0 ? "heute" : whole === 1 ? "gestern" : `vor ${whole.toLocaleString("de-DE")} Tagen`;
}

/** Begründung des Vorschlags, z. B. `fertiges Bild, zuletzt vor 72 Tagen`. Kurz, sie steht in einer schmalen Spalte. */
export function hintText(hint: StatusHint): string {
  if (hint.days === null) {
    return hint.finished ? "fertiges Bild, keine Einzelaufnahmen" : "noch kein fertiges Bild, keine Einzelaufnahmen";
  }
  const recency = `zuletzt ${agoText(hint.days)}`;
  if (hint.finished) return `fertiges Bild, ${recency}`;
  if (Math.round(hint.days) >= QUIET_DAYS) return `noch kein fertiges Bild, ${recency}`;
  return recency;
}

/**
 * Projekte, bei denen die App von sich aus fragt: Sie sehen abgeschlossen aus, stehen aber offen, und der Nutzer hat das
 * noch nie entschieden oder neue Aufnahmen haben das Projekt seither wieder geöffnet. Wer ein Projekt bewusst offen
 * lässt, wird nicht noch einmal gefragt.
 */
export const newSuggestions = (projects: readonly Project[], hints: ReadonlyMap<number, StatusHint>): Project[] =>
  projects.filter(
    (project) =>
      project.status === "open" &&
      (project.statusMs === null || project.reopenedMs !== null) &&
      hints.get(project.id)?.done === true,
  );
