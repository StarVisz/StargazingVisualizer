// Auffällige Einzelaufnahmen und AstroBin-Tabelle. Reine Funktionen, getestet in quality.test.ts.

import type { AstrobinSettings, LightQuality, SessionRow } from "./types";

export type Flag = "spur" | "unscharf" | "wolken" | "hell" | "laenglich";

export const FLAG_LABELS: Record<Flag, string> = {
  spur: "Spur",
  unscharf: "unscharf",
  wolken: "wenige Sterne",
  hell: "heller Himmel",
  laenglich: "längliche Sterne",
};

/** Erklärung je Merkmal für den Tooltip. */
export const FLAG_HINTS: Record<Flag, string> = {
  spur: "Satellit oder Flugzeug im Bild",
  unscharf: "Sterne mindestens 30 % breiter als üblich in dieser Reihe",
  wolken: "weniger als halb so viele Sterne wie üblich, oft Wolken oder Dunst",
  hell: "Himmel deutlich heller als üblich, etwa Dämmerung, Mond oder Wolken mit Stadtlicht",
  laenglich: "Sterne deutlich länglicher als üblich in dieser Reihe, oft Wind oder Nachführung",
};

/** Übliche Werte einer Reihe (gleicher Filter, gleiche Belichtung, gleicher Gain, gleiche Kamera) ohne aussortierte Aufnahmen. */
export interface SeriesNorm {
  count: number;
  /** Median der Halbwertsbreite in Pixeln der Datei */
  fwhm: number | null;
  stars: number | null;
  background: number | null;
  backgroundSpread: number;
  eccentricity: number | null;
}

export interface Assessed {
  light: LightQuality;
  flags: Flag[];
  /** FWHM in Bogensekunden, sonst in Pixeln */
  fwhm: number | null;
  fwhmArcsec: boolean;
  /** Übliche Werte der Reihe dieser Aufnahme, `null` unter fünf gemessenen Aufnahmen */
  norm: SeriesNorm | null;
}

const median = (values: number[]): number | null => {
  if (!values.length) return null;
  const sorted = values.toSorted((a, b) => a - b);
  const middle = sorted.length >> 1;
  return sorted.length % 2 ? sorted[middle]! : (sorted[middle - 1]! + sorted[middle]!) / 2;
};

/** Robuste Streuung (1,4826 · MAD). */
const spread = (values: number[], center: number): number =>
  1.4826 * (median(values.map((value) => Math.abs(value - center))) ?? 0);

const finite = (value: number | null | undefined): value is number => value != null && Number.isFinite(value);

/** Rundet wie Rusts `f64::round` (Hälften weg von 0), ohne `-0`. */
const roundKey = (value: number, scale: number): number =>
  (value < 0 ? -Math.round(-value * scale) : Math.round(value * scale)) || 0;

const exposureUs = (exposureS: number): number =>
  finite(exposureS) && exposureS > 0 ? roundKey(exposureS, 1_000_000) : 0;

const gainC = (gain: number | null): number | null => (finite(gain) ? roundKey(gain, 100) : null);

/** Reihe, in der sich Aufnahmen vergleichen lassen: gleicher Filter, gleiche Einzelbelichtung, gleicher Gain, gleiche Kamera. */
export const seriesKey = (light: Pick<LightQuality, "filter" | "exposureS" | "gain" | "camera">) =>
  JSON.stringify([light.filter.trim(), exposureUs(light.exposureS), gainC(light.gain), light.camera ?? null]);

/** Sitzungsschlüssel passend zu `SessionKey` in `crates/astro-index/src/queries.rs`. */
const sessionKey = (row: Pick<SessionRow, "filter" | "exposureS" | "gain" | "camera"> & { night: string | null }) =>
  JSON.stringify([row.night ?? "", row.filter.trim(), exposureUs(row.exposureS), gainC(row.gain), row.camera ?? null]);

/**
 * Bewertet gemessene Aufnahmen gegen ihre eigene Reihe (gleicher Filter, gleiche Belichtung, gleicher Gain, gleiche
 * Kamera). Andere Pixel und andere Verstärkung machen Breite und Himmelshelligkeit unvergleichbar. Mit weniger als
 * fünf gemessenen, nicht aussortierten Aufnahmen in einer Reihe werden nur Spuren und längliche Sterne gemeldet.
 * Aussortierte Aufnahmen zählen nicht in die Mediane, werden aber gegen die Reihe der übrigen bewertet.
 */
export function assess(lights: LightQuality[]): Assessed[] {
  const groups = new Map<string, LightQuality[]>();
  for (const light of lights) {
    if (!light.quality || light.rejected) continue;
    const key = seriesKey(light);
    const list = groups.get(key);
    if (list) list.push(light);
    else groups.set(key, [light]);
  }
  const norms = new Map<string, SeriesNorm>();
  for (const [key, members] of groups) {
    if (members.length < 5) continue;
    const fwhms = members.map((light) => light.quality!.fwhm).filter(finite);
    const stars = members.map((light) => light.quality!.stars).filter(finite);
    const backgrounds = members.map((light) => light.quality!.background).filter(finite);
    const background = median(backgrounds);
    norms.set(key, {
      count: members.length,
      fwhm: median(fwhms),
      stars: median(stars),
      background,
      backgroundSpread: background == null ? 0 : spread(backgrounds, background),
      eccentricity: median(members.map((light) => light.quality!.eccentricity).filter(finite)),
    });
  }

  return lights.map((light) => {
    const quality = light.quality;
    const rawScale = quality?.pixelScale;
    const scale = finite(rawScale) ? rawScale : null;
    const rawFwhm = quality?.fwhm;
    const fwhm = finite(rawFwhm) ? rawFwhm * (scale ?? 1) : null;
    const norm = norms.get(seriesKey(light)) ?? null;
    const flags: Flag[] = [];
    if (quality) {
      if (quality.trails.length) flags.push("spur");
      if (norm?.fwhm && finite(quality.fwhm) && quality.fwhm > norm.fwhm * 1.3) flags.push("unscharf");
      if (norm?.stars && quality.stars < norm.stars * 0.5) flags.push("wolken");
      if (
        norm?.background != null &&
        finite(quality.background) &&
        quality.background > norm.background + Math.max(5 * norm.backgroundSpread, 0.25 * norm.background)
      ) {
        flags.push("hell");
      }
      // Seestar-Aufnahmen liegen schon bei ruhiger Luft um 0,55: gemeldet wird nur, was deutlich aus der Reihe fällt.
      const eccLimit = norm ? Math.max(0.6, (norm.eccentricity ?? 0) + 0.15) : 0.75;
      if (finite(quality.eccentricity) && quality.eccentricity > eccLimit) flags.push("laenglich");
    }
    return { light, flags, fwhm, fwhmArcsec: scale != null, norm };
  });
}

/** Übliche Halbwertsbreite (Median). Gibt es Werte in Bogensekunden, zählen nur die, sonst die in Pixeln. */
export function typicalFwhm(assessed: readonly Assessed[]): { value: number; arcsec: boolean } | null {
  const arcsec: number[] = [];
  const pixels: number[] = [];
  for (const entry of assessed) {
    if (entry.light.rejected || !finite(entry.fwhm)) continue;
    if (entry.fwhmArcsec) arcsec.push(entry.fwhm);
    else pixels.push(entry.fwhm);
  }
  if (arcsec.length) return { value: median(arcsec)!, arcsec: true };
  if (pixels.length) return { value: median(pixels)!, arcsec: false };
  return null;
}

/** Zahl der Aufnahmen je Merkmal. */
export function countFlags(assessed: Assessed[]): Record<Flag, number> {
  const counts: Record<Flag, number> = { spur: 0, unscharf: 0, wolken: 0, hell: 0, laenglich: 0 };
  for (const entry of assessed) for (const flag of entry.flags) counts[flag] += 1;
  return counts;
}

const csvNumber = (value: number, digits: number) => String(Number(value.toFixed(digits)));

const compareGain = (a: number | null, b: number | null) => {
  if (!finite(a)) return finite(b) ? -1 : 0;
  if (!finite(b)) return 1;
  return a - b;
};

/**
 * Tabelle für AstroBins Import („Acquisition details“ → CSV): je Nacht, Filter, Einzelbelichtung, Gain und Kamera eine
 * Zeile. Format laut welcome.astrobin.com/importing-acquisitions-from-csv: Kopfzeile, Komma ohne Leerzeichen, Datum
 * `JJJJ-MM-TT`, `duration` je Aufnahme in Sekunden, `filter` als AstroBin-Nummer. `meanFwhm` in Bogensekunden kommt aus
 * der Qualitätsmessung nicht aussortierter Aufnahmen, falls vorhanden. Der Aufnahmeort ist nie enthalten.
 */
export function astrobinCsv(
  sessions: SessionRow[],
  lights: LightQuality[],
  settings: AstrobinSettings,
): string {
  const columns = ["date", "filter", "number", "duration", "binning", "gain"];
  if (settings.sensorTemperature) columns.push("sensorCooling");
  columns.push("meanFwhm");

  const fwhmBy = new Map<string, number[]>();
  for (const light of lights) {
    const quality = light.quality;
    if (light.rejected || !light.night || !quality || !finite(quality.fwhm) || !finite(quality.pixelScale)) continue;
    const key = sessionKey(light);
    const list = fwhmBy.get(key);
    const arcsec = quality.fwhm * quality.pixelScale;
    if (list) list.push(arcsec);
    else fwhmBy.set(key, [arcsec]);
  }

  const rows = sessions
    .filter((row) => row.night && row.count > 0 && row.exposureS > 0)
    .toSorted(
      (a, b) =>
        a.night.localeCompare(b.night) ||
        a.filter.localeCompare(b.filter) ||
        a.exposureS - b.exposureS ||
        compareGain(a.gain, b.gain) ||
        (a.camera ?? "").localeCompare(b.camera ?? ""),
    )
    .map((row) => {
      const fwhms = fwhmBy.get(sessionKey(row)) ?? [];
      const cells: Record<string, string> = {
        date: row.night,
        filter: settings.filters[row.filter] ?? "",
        number: String(row.count),
        duration: csvNumber(row.exposureS, 4),
        binning: "1",
        gain: finite(row.gain) ? csvNumber(row.gain, 2) : "",
        sensorCooling:
          row.tempMinC == null || row.tempMaxC == null ? "" : String(Math.round((row.tempMinC + row.tempMaxC) / 2)),
        meanFwhm: fwhms.length ? csvNumber(fwhms.reduce((sum, value) => sum + value, 0) / fwhms.length, 2) : "",
      };
      return columns.map((column) => cells[column] ?? "").join(",");
    });
  return [columns.join(","), ...rows].join("\n");
}
