// Stand einer Fassung: Wann ist das Bild entstanden, und welche Aufnahmen können darin stecken? Die Belichtungszeit im
// Bild selbst taugt dafür nicht, Siril verdoppelt sie beim Zusammensetzen.

import type { ImageRow } from "../types";

export interface Version {
  /** Tag, an dem die Fassung entstanden ist, `JJJJ-MM-TT` */
  date: string;
  /** Letzte Aufnahmenacht, die darin stecken kann, `JJJJ-MM-TT` (Nächte heißen nach dem Abend) */
  untilNight: string;
}

interface ParsedDate {
  year: number;
  month: number;
  day: number;
  iso: string;
  index: number;
}

const SIRIL_STACK_PREFIX = /(?:^|\D)\d+x\d+(?:[.,]\d+)?s(?:ec)?[-_ ]$/i;

/**
 * Stand aus Dateiname und Änderungszeit.
 *
 * - Steht im Dateinamen (letzter Teil von `relPath`) ein gültiges Datum (`2026_11_16`, `2026-12-08`, auch mehrere),
 *   zählt das letzte. Siril schreibt erst die Aufnahmenacht, dann den Tag des Stapelns. Liegt es nach der
 *   Änderungszeit, zählt die Änderungszeit. Steht nur ein Datum darin und folgt der Name Sirils Stapelmuster
 *   (`…x10sec_2026-08-02…`), ist es die Aufnahmenacht: Dann zählt die Änderungszeit.
 * - Sonst zählt der Tag der Änderungszeit in Ortszeit.
 * - `untilNight` ist der Tag davor. Nur wenn der Tag aus der Änderungszeit stammt oder ihr entspricht und die Datei erst
 *   ab 21 Uhr entstand, zählt auch der Abend desselben Tages.
 */
export function versionOf(image: Pick<ImageRow, "relPath" | "modifiedMs">): Version {
  const modified = new Date(image.modifiedMs);
  const modYear = modified.getFullYear();
  const modMonth = modified.getMonth() + 1;
  const modDay = modified.getDate();
  const modIso = formatDate(modYear, modMonth, modDay);

  const fileName = baseName(image.relPath);
  const dates = extractDates(fileName);

  let chosen: { year: number; month: number; day: number; iso: string } = {
    year: modYear,
    month: modMonth,
    day: modDay,
    iso: modIso,
  };

  if (dates.length > 0) {
    const last = dates[dates.length - 1]!;
    const isSingleSirilNight =
      dates.length === 1 && SIRIL_STACK_PREFIX.test(fileName.slice(0, last.index));
    if (!isSingleSirilNight && last.iso <= modIso) {
      chosen = last;
    }
  }

  const sameEvening = chosen.iso === modIso && modified.getHours() >= 21;
  const untilNight = sameEvening
    ? chosen.iso
    : formatDate(...previousDay(chosen.year, chosen.month, chosen.day));

  return { date: chosen.iso, untilNight };
}

/** Kurzname der Fassung für Auswahl und Tafel: Dateiname ohne Endung und ohne Ordner, `_` als Leerzeichen. */
export function versionName(image: Pick<ImageRow, "relPath">): string {
  const file = baseName(image.relPath);
  const dot = file.lastIndexOf(".");
  const stem = dot > 0 ? file.slice(0, dot) : file;
  return stem.replace(/_/g, " ");
}

function baseName(relPath: string): string {
  const slash = Math.max(relPath.lastIndexOf("/"), relPath.lastIndexOf("\\"));
  return slash >= 0 ? relPath.slice(slash + 1) : relPath;
}

function extractDates(fileName: string): ParsedDate[] {
  const pattern = /(?<!\d)(\d{4})([-_])(\d{2})\2(\d{2})(?!\d)/g;
  const found: ParsedDate[] = [];
  let match: RegExpExecArray | null;
  while ((match = pattern.exec(fileName)) !== null) {
    const yearStr = match[1];
    const monthStr = match[3];
    const dayStr = match[4];
    if (!yearStr || !monthStr || !dayStr) continue;
    const year = Number(yearStr);
    const month = Number(monthStr);
    const day = Number(dayStr);
    if (!isValidDate(year, month, day)) continue;
    found.push({
      year,
      month,
      day,
      iso: formatDate(year, month, day),
      index: match.index,
    });
  }
  return found;
}

function isLeapYear(year: number): boolean {
  return (year % 4 === 0 && year % 100 !== 0) || year % 400 === 0;
}

function daysInMonth(year: number, month: number): number {
  if (month === 2) return isLeapYear(year) ? 29 : 28;
  if (month === 4 || month === 6 || month === 9 || month === 11) return 30;
  return 31;
}

function isValidDate(year: number, month: number, day: number): boolean {
  if (year < 1900 || month < 1 || month > 12) return false;
  return day >= 1 && day <= daysInMonth(year, month);
}

function previousDay(year: number, month: number, day: number): [number, number, number] {
  if (day > 1) return [year, month, day - 1];
  if (month > 1) return [year, month - 1, daysInMonth(year, month - 1)];
  return [year - 1, 12, 31];
}

function formatDate(year: number, month: number, day: number): string {
  return `${String(year).padStart(4, "0")}-${String(month).padStart(2, "0")}-${String(day).padStart(2, "0")}`;
}
