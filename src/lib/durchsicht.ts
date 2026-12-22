// Durchsicht auffälliger Einzelaufnahmen: Reihenfolge, Vergleichsaufnahme und Begründung. Reine Funktionen.

import { seriesKey, type Assessed, type Flag, type SeriesNorm } from "./quality";
import type { LightQuality } from "./types";

/** Kennung einer Aufnahme wie im Index: Dateiname ohne Groß- und Kleinschreibung und Größe. */
export const lightKey = (light: Pick<LightQuality, "fileName" | "sizeBytes">): string =>
  `${light.fileName.toLowerCase()}|${light.sizeBytes}`;

/** Merkmale nach Schwere. Spuren zuletzt, denn beim Stacken verschwinden sie meist. */
export const SEVERITY: readonly Flag[] = ["wolken", "unscharf", "laenglich", "hell", "spur"];

const isFiniteNumber = (value: number | null | undefined): value is number =>
  value != null && Number.isFinite(value);

const isPositiveFinite = (value: number | null | undefined): value is number =>
  isFiniteNumber(value) && value > 0;

const formatInt = (value: number): string => Math.round(value).toLocaleString("de-DE");

const formatDecimal = (value: number, digits: number): string =>
  value.toLocaleString("de-DE", { minimumFractionDigits: digits, maximumFractionDigits: digits });

const logDiff = (value: number | null | undefined, ref: number | null | undefined): number =>
  isPositiveFinite(value) && isPositiveFinite(ref) ? Math.abs(Math.log(value / ref)) : 0;

const deviation = (candidate: Assessed, norm: SeriesNorm | null): number => {
  const quality = candidate.light.quality;
  if (!norm || !quality) return 0;
  return (
    logDiff(quality.fwhm, norm.fwhm) +
    logDiff(quality.stars, norm.stars) +
    logDiff(quality.background, norm.background)
  );
};

/**
 * Auffällige Aufnahmen, die noch in `lights` liegen, erreichbar sind und über die der Nutzer noch nicht entschieden hat:
 * jüngste Nacht zuerst, darin nach Zeit. `decided` nennt, was in der laufenden Durchsicht entschieden wurde. Das bleibt
 * dabei, auch wenn es als behalten gilt oder nach neuen Messungen nicht mehr auffällt, sonst ginge die Entscheidung
 * still verloren.
 */
export function reviewList(
  assessed: readonly Assessed[],
  flag: Flag | null = null,
  decided: (light: LightQuality) => boolean = () => false,
): Assessed[] {
  return inReviewOrder(
    assessed.filter(
      (entry) =>
        !entry.light.rejected &&
        entry.light.reachable &&
        ((entry.flags.length > 0 && !entry.light.kept) || decided(entry.light)) &&
        (flag === null || entry.flags.includes(flag)),
    ),
  );
}

/** Aussortierte, die sich zurücklegen lassen, in derselben Reihenfolge. */
export const rejectedList = (assessed: readonly Assessed[]): Assessed[] =>
  inReviewOrder(assessed.filter((entry) => entry.light.rejected && entry.light.reachable));

function inReviewOrder(entries: Assessed[]): Assessed[] {
  return entries.toSorted((a, b) => {
    const aNight = a.light.night || null;
    const bNight = b.light.night || null;
    if (aNight !== bNight) {
      if (aNight === null) return 1;
      if (bNight === null) return -1;
      return aNight < bNight ? 1 : -1;
    }
    const aStart = isFiniteNumber(a.light.startMs) ? a.light.startMs : null;
    const bStart = isFiniteNumber(b.light.startMs) ? b.light.startMs : null;
    if (aStart !== bStart) {
      if (aStart === null) return 1;
      if (bStart === null) return -1;
      return aStart - bStart;
    }
    return a.light.fileName.localeCompare(b.light.fileName);
  });
}

/** Unauffällige Aufnahme derselben Reihe zum Vergleich, möglichst aus derselben Nacht, `null`, wenn es keine gibt. */
export function typicalFrame(entry: Assessed, assessed: readonly Assessed[]): Assessed | null {
  const series = seriesKey(entry.light);
  const candidates = assessed.filter(
    (candidate) =>
      candidate.light.lightId !== entry.light.lightId &&
      seriesKey(candidate.light) === series &&
      !candidate.light.rejected &&
      candidate.light.reachable &&
      candidate.flags.length === 0 &&
      isFiniteNumber(candidate.light.quality?.fwhm),
  );
  if (candidates.length === 0) return null;

  const entryNight = entry.light.night || null;
  const sameNight = entryNight !== null ? candidates.filter((candidate) => candidate.light.night === entryNight) : [];
  const pool = sameNight.length > 0 ? sameNight : candidates;

  const norm = entry.norm;
  const entryStart = isFiniteNumber(entry.light.startMs) ? entry.light.startMs : null;
  const timeDistance = (candidate: Assessed): number => {
    const candidateStart = candidate.light.startMs;
    return entryStart !== null && isFiniteNumber(candidateStart)
      ? Math.abs(candidateStart - entryStart)
      : Number.POSITIVE_INFINITY;
  };

  let best = pool[0]!;
  let bestDev = deviation(best, norm);
  let bestTime = timeDistance(best);

  for (let i = 1; i < pool.length; i++) {
    const candidate = pool[i]!;
    const dev = deviation(candidate, norm);
    const time = timeDistance(candidate);
    if (
      dev < bestDev ||
      (dev === bestDev &&
        (time < bestTime || (time === bestTime && candidate.light.fileName.localeCompare(best.light.fileName) < 0)))
    ) {
      best = candidate;
      bestDev = dev;
      bestTime = time;
    }
  }
  return best;
}

/** Ein Merkmal als Satz, z. B. `Unscharf: Sterne 48 % breiter als üblich`. */
export function reason(entry: Assessed, flag: Flag): string {
  const quality = entry.light.quality;
  const norm = entry.norm;
  switch (flag) {
    case "unscharf": {
      const normFwhm = norm?.fwhm;
      const fwhm = quality?.fwhm;
      if (isPositiveFinite(normFwhm) && isPositiveFinite(fwhm)) {
        const percent = Math.max(1, Math.round((fwhm / normFwhm - 1) * 100));
        return `Unscharf: Sterne ${formatInt(percent)} % breiter als üblich`;
      }
      return "Unscharf";
    }
    case "wolken": {
      const normStars = norm?.stars;
      const stars = quality?.stars;
      if (isFiniteNumber(normStars) && isFiniteNumber(stars)) {
        return `Wenige Sterne: ${formatInt(stars)} statt üblich ${formatInt(normStars)}`;
      }
      return "Wenige Sterne";
    }
    case "laenglich": {
      const normEcc = norm?.eccentricity;
      const ecc = quality?.eccentricity;
      if (isFiniteNumber(normEcc) && isFiniteNumber(ecc)) {
        return `Längliche Sterne: ${formatDecimal(ecc, 2)} statt üblich ${formatDecimal(normEcc, 2)}`;
      }
      return "Längliche Sterne";
    }
    case "hell": {
      const normBg = norm?.background;
      const bg = quality?.background;
      if (isPositiveFinite(normBg) && isPositiveFinite(bg)) {
        const percent = Math.max(1, Math.round((bg / normBg - 1) * 100));
        return `Heller Himmel: ${formatInt(percent)} % heller als üblich`;
      }
      return "Heller Himmel";
    }
    case "spur": {
      const count = quality?.trails.length ?? 0;
      return count >= 2
        ? `${formatInt(count)} Spuren im Bild, Satelliten oder Flugzeuge`
        : "Spur im Bild, Satellit oder Flugzeug";
    }
  }
}

/** Alle Merkmale einer Aufnahme als Sätze, das schwerste zuerst. Ohne Merkmal leer. */
export function reasons(entry: Assessed): string[] {
  if (entry.flags.length === 0) return [];
  const present = new Set(entry.flags);
  return SEVERITY.filter((flag) => present.has(flag)).map((flag) => reason(entry, flag));
}
