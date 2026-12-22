// Himmelsraster für Infotafeln und Exporte: Koordinatengitter, Maßstab und Kompass aus der Lösung eines Bildes.
// Reine Rechnung in Bildpunkten (0/0 oben links, wie `skyToImage`). Gezeichnet wird in `infotafel.ts`.

import {
  center,
  contains,
  footprint,
  imageToSky,
  mirrored,
  scaleArcsec,
  skyToImage,
  type Point,
  type Wcs,
} from "./sky/wcs";

export interface GridStep {
  /** Abstand der RA-Linien in Grad (ein Vielfaches einer Zeiteinheit: 1 s = 1/240°) */
  raDeg: number;
  /** Abstand der Dec-Linien in Grad */
  decDeg: number;
}

export interface GridLine {
  kind: "ra" | "dec";
  /** Wert der Linie in Grad, RA in 0..360 */
  value: number;
  /** z. B. `0h 42m` oder `+41° 30′` */
  label: string;
  /** Linienzüge in Bildpunkten. Mehrere, wenn die Linie das Bild verlässt und wieder betritt. */
  paths: Point[][];
}

export interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface ScaleBar {
  /** Länge am Himmel in Bogensekunden */
  arcsec: number;
  /** Länge in Ausgabepixeln */
  pixels: number;
  /** z. B. `30″`, `5′`, `1°` */
  label: string;
}

const DEG = Math.PI / 180;
const DEGREE = "\u00B0";
const PRIME = "\u2032";
const DOUBLE_PRIME = "\u2033";
const MINUS = "\u2212";

const MAX_LINES_PER_AXIS = 40;
const MAX_POINTS_PER_LINE = 2000;
const MIN_SAMPLES_PER_LINE = 64;
const MAX_SUBDIVIDE_PASSES = 10;

/** Erlaubte RA-Schritte in Grad (1 s = 1/240° bis 6 h = 90°). */
const RA_STEPS_DEG: readonly number[] = [
  1, 2, 5, 10, 15, 20, 30, 60, 120, 300, 600, 900, 1200, 1800, 3600, 7200, 10800, 21600,
].map((seconds) => seconds / 240);

/** Erlaubte Dec-Schritte in Grad (1″ bis 30°). */
const DEC_STEPS_DEG: readonly number[] = [
  1, 2, 5, 10, 15, 20, 30, 60, 120, 300, 600, 900, 1200, 1800, 3600, 7200, 18000, 36000, 54000, 108000,
].map((arcsec) => arcsec / 3600);

/** Erlaubte Maßstabslängen in Bogensekunden (1″ bis 10°). */
const SCALE_BAR_ARCSEC: readonly number[] = [
  1, 2, 5, 10, 15, 20, 30, 60, 120, 300, 600, 900, 1200, 1800, 3600, 7200, 18000, 36000,
];

interface SkyBounds {
  minRa: number;
  maxRa: number;
  minDec: number;
  maxDec: number;
  fullRa: boolean;
}

interface CurveSample {
  param: number;
  point: Point;
}

function clamp(value: number, lo: number, hi: number): number {
  return value < lo ? lo : value > hi ? hi : value;
}

function pad2(value: number): string {
  return String(value).padStart(2, "0");
}

/** Bringt einen Winkel nach [0, 360); fängt Rundungsreste dicht an 0°/360° sauber ab. */
function wrapDeg(deg: number): number {
  const rem = deg % 360;
  const wrapped = rem < 0 ? rem + 360 : rem;
  return wrapped >= 360 - 1e-12 || wrapped < 1e-12 ? 0 : wrapped;
}

/** Entfaltet eine Winkeldifferenz in den Bereich (-180, 180]. */
function wrapSigned180(deg: number): number {
  const rem = (((deg + 180) % 360) + 360) % 360 - 180;
  return rem === -180 ? 180 : rem;
}

function angularDiffDeg(a: number, b: number): number {
  return Math.abs(wrapSigned180(a - b));
}

function computeSkyBounds(wcs: Wcs): SkyBounds | null {
  if (!Number.isFinite(wcs.width) || !Number.isFinite(wcs.height) || wcs.width <= 0 || wcs.height <= 0) {
    return null;
  }
  const scale = scaleArcsec(wcs);
  if (!Number.isFinite(scale) || scale <= 0) {
    return null;
  }
  const [centerRa, centerDec] = center(wcs);
  if (!Number.isFinite(centerRa) || !Number.isFinite(centerDec)) {
    return null;
  }

  const northPole = contains(wcs, 0, 90);
  const southPole = contains(wcs, 0, -90);
  const border = footprint(wcs, 16);

  let minDec = centerDec;
  let maxDec = centerDec;
  let minDelta = 0;
  let maxDelta = 0;

  for (const [ra, dec] of border) {
    if (!Number.isFinite(ra) || !Number.isFinite(dec)) {
      continue;
    }
    if (dec < minDec) minDec = dec;
    if (dec > maxDec) maxDec = dec;
    const delta = wrapSigned180(ra - centerRa);
    if (delta < minDelta) minDelta = delta;
    if (delta > maxDelta) maxDelta = delta;
  }

  if (northPole) maxDec = 90;
  if (southPole) minDec = -90;

  const fullRa = northPole || southPole || maxDelta - minDelta >= 360 - 1e-6;
  return {
    minRa: fullRa ? 0 : centerRa + minDelta,
    maxRa: fullRa ? 360 : centerRa + maxDelta,
    minDec,
    maxDec,
    fullRa,
  };
}

function countGridMultiples(
  minVal: number,
  maxVal: number,
  step: number,
  fullCircle: boolean,
  clampPoles: boolean,
): number {
  if (fullCircle) {
    return Math.round(360 / step);
  }
  const eps = step * 1e-6;
  const lo = clampPoles ? Math.max(minVal, -90) : minVal;
  const hi = clampPoles ? Math.min(maxVal, 90) : maxVal;
  if (hi <= lo) {
    return 0;
  }
  const first = Math.floor((lo + eps) / step) + 1;
  const last = Math.ceil((hi - eps) / step) - 1;
  return last < first ? 0 : last - first + 1;
}

function pickStep(
  minVal: number,
  maxVal: number,
  steps: readonly number[],
  target: number,
  fullCircle: boolean,
  clampPoles: boolean,
): number {
  const fallback = steps[0] ?? 1;
  const span = fullCircle ? 360 : maxVal - minVal;
  if (!Number.isFinite(span) || span <= 0) {
    return fallback;
  }

  const minLines = 2;
  const maxLines = Math.max(2, Math.floor(2 * target));

  let bestInRange: number | null = null;
  let bestInRangeScore = Number.POSITIVE_INFINITY;
  let bestAny = fallback;
  let bestAnyScore = Number.POSITIVE_INFINITY;

  for (const step of steps) {
    const expected = span / step;
    const score = Math.abs(Math.log(Math.max(expected, 1e-12) / target));
    if (score < bestAnyScore) {
      bestAnyScore = score;
      bestAny = step;
    }
    const count = countGridMultiples(minVal, maxVal, step, fullCircle, clampPoles);
    if (count >= minLines && count <= maxLines && score < bestInRangeScore) {
      bestInRangeScore = score;
      bestInRange = step;
    }
  }

  return bestInRange ?? bestAny;
}

function flushSubpath(current: Point[] | null, out: Point[][]): null {
  if (current !== null && current.length >= 2) {
    out.push(current);
  }
  return null;
}

function liangBarsky(
  x0: number,
  y0: number,
  dx: number,
  dy: number,
  xMin: number,
  xMax: number,
  yMin: number,
  yMax: number,
): [number, number] | null {
  let t0 = 0;
  let t1 = 1;

  const edges: readonly [number, number][] = [
    [-dx, x0 - xMin],
    [dx, xMax - x0],
    [-dy, y0 - yMin],
    [dy, yMax - y0],
  ];

  for (const [p, q] of edges) {
    if (p === 0) {
      if (q < 0) {
        return null;
      }
      continue;
    }
    const r = q / p;
    if (p < 0) {
      if (r > t1) return null;
      if (r > t0) t0 = r;
    } else {
      if (r < t0) return null;
      if (r < t1) t1 = r;
    }
  }

  return [t0, t1];
}

function skyResidual(wcs: Wcs, x: number, y: number, kind: "ra" | "dec", target: number): number {
  const [ra, dec] = imageToSky(wcs, x, y);
  if (!Number.isFinite(ra) || !Number.isFinite(dec)) {
    return Number.NaN;
  }
  return kind === "dec" ? dec - target : wrapSigned180(ra - target);
}

/**
 * Schiebt einen beim geradlinigen Zuschneiden entstandenen Randpunkt entlang der Bildkante exakt auf die
 * Himmelskurve, damit auch gekrümmte Dec-Linien am Rand auf ±1e-6° genau bleiben.
 */
function refineBoundaryPoint(wcs: Wcs, point: Point, kind: "ra" | "dec", target: number): Point {
  const w = wcs.width;
  const h = wcs.height;
  const onLeft = point[0] === 0;
  const onRight = point[0] === w;
  const onTop = point[1] === 0;
  const onBottom = point[1] === h;
  if (!onLeft && !onRight && !onTop && !onBottom) {
    return point;
  }

  const initialErr = Math.abs(skyResidual(wcs, point[0], point[1], kind, target));
  if (!Number.isFinite(initialErr) || initialErr <= 1e-10) {
    return point;
  }
  if (kind === "ra" && Math.abs(imageToSky(wcs, point[0], point[1])[1]) > 89.999) {
    return point;
  }

  const maxMove = Math.max(2, Math.max(w, h) / 20);
  const diffStep = 1e-3;

  const solveOnEdge = (axis: "x" | "y", fixed: number, startVar: number, lo: number, hi: number): [Point, number] | null => {
    let v = clamp(startVar, lo, hi);
    for (let iter = 0; iter < 8; iter++) {
      const f = axis === "x" ? skyResidual(wcs, v, fixed, kind, target) : skyResidual(wcs, fixed, v, kind, target);
      if (!Number.isFinite(f)) {
        return null;
      }
      if (Math.abs(f) < 1e-11) {
        break;
      }
      const fPlus =
        axis === "x"
          ? skyResidual(wcs, v + diffStep, fixed, kind, target)
          : skyResidual(wcs, fixed, v + diffStep, kind, target);
      const fMinus =
        axis === "x"
          ? skyResidual(wcs, v - diffStep, fixed, kind, target)
          : skyResidual(wcs, fixed, v - diffStep, kind, target);
      const df = (fPlus - fMinus) / (2 * diffStep);
      if (!Number.isFinite(df) || Math.abs(df) < 1e-15) {
        return null;
      }
      const delta = f / df;
      if (!Number.isFinite(delta)) {
        return null;
      }
      v -= delta;
      if (Math.abs(v - startVar) > maxMove) {
        return null;
      }
      if (Math.abs(delta) < 1e-9) {
        break;
      }
    }
    if (v < lo - 1e-9 || v > hi + 1e-9) {
      return null;
    }
    const clampedV = clamp(v, lo, hi);
    const candidate: Point = axis === "x" ? [clampedV, fixed] : [fixed, clampedV];
    const err = Math.abs(skyResidual(wcs, candidate[0], candidate[1], kind, target));
    if (!Number.isFinite(err) || err >= initialErr) {
      return null;
    }
    return [candidate, err];
  };

  let bestPoint = point;
  let bestErr = initialErr;
  const consider = (res: [Point, number] | null): void => {
    if (res !== null && res[1] < bestErr) {
      bestPoint = res[0];
      bestErr = res[1];
    }
  };

  if (onLeft) consider(solveOnEdge("y", 0, point[1], 0, h));
  if (onRight) consider(solveOnEdge("y", w, point[1], 0, h));
  if (onTop) consider(solveOnEdge("x", 0, point[0], 0, w));
  if (onBottom) consider(solveOnEdge("x", h, point[0], 0, w));

  // Nahe einer Ecke kann die wahre Kurve die Nachbarkante treffen statt der Sekantenkante.
  if (bestErr > 1e-7) {
    if (!onTop && point[1] < maxMove) consider(solveOnEdge("x", 0, point[0], 0, w));
    if (!onBottom && h - point[1] < maxMove) consider(solveOnEdge("x", h, point[0], 0, w));
    if (!onLeft && point[0] < maxMove) consider(solveOnEdge("y", 0, point[1], 0, h));
    if (!onRight && w - point[0] < maxMove) consider(solveOnEdge("y", w, point[1], 0, h));
  }

  return bestPoint;
}

function sampleAndClipCurve(
  wcs: Wcs,
  kind: "ra" | "dec",
  value: number,
  paramStart: number,
  paramEnd: number,
  arcLenDeg: number,
  closed: boolean,
  project: (param: number) => Point | null,
): Point[][] {
  const w = wcs.width;
  const h = wcs.height;
  const maxSegPx = Math.max(w, h) / 60;
  const scaleDegPerPx = scaleArcsec(wcs) / 3600;
  const maxStepSkyDeg = Math.max(maxSegPx * scaleDegPerPx, 1e-9);
  // Doppelte Sicherheitsreserve, damit perspektivische Streckung am Rand unter 1/60 der längeren Seite bleibt.
  const initialSegments = clamp(Math.ceil(arcLenDeg / (maxStepSkyDeg * 0.5)), MIN_SAMPLES_PER_LINE, MAX_POINTS_PER_LINE - 1);

  let chunks: CurveSample[][] = [];
  let current: CurveSample[] = [];
  let totalPoints = 0;

  for (let i = 0; i <= initialSegments; i++) {
    const param = paramStart + ((paramEnd - paramStart) * i) / initialSegments;
    const projected = project(param);
    if (projected === null || !Number.isFinite(projected[0]) || !Number.isFinite(projected[1])) {
      if (current.length >= 2) {
        chunks.push(current);
      }
      current = [];
      continue;
    }
    current.push({ param, point: projected });
    totalPoints++;
  }
  if (current.length >= 2) {
    chunks.push(current);
  }

  if (chunks.length === 0) {
    return [];
  }

  // Bei starker Verzerrung zu lange sichtbare Teilstrecken direkt auf der Himmelskurve unterteilen.
  for (let pass = 0; pass < MAX_SUBDIVIDE_PASSES && totalPoints < MAX_POINTS_PER_LINE; pass++) {
    let didSplit = false;
    const nextChunks: CurveSample[][] = [];

    for (const chunk of chunks) {
      let building: CurveSample[] = [];
      for (let i = 0; i < chunk.length - 1; i++) {
        const a = chunk[i];
        const b = chunk[i + 1];
        if (a === undefined || b === undefined) continue;
        building.push(a);

        const segOverlapsRect =
          Math.max(a.point[0], b.point[0]) >= 0 &&
          Math.min(a.point[0], b.point[0]) <= w &&
          Math.max(a.point[1], b.point[1]) >= 0 &&
          Math.min(a.point[1], b.point[1]) <= h;

        if (
          segOverlapsRect &&
          totalPoints < MAX_POINTS_PER_LINE &&
          Math.abs(b.param - a.param) > 1e-12 &&
          Math.hypot(b.point[0] - a.point[0], b.point[1] - a.point[1]) > maxSegPx
        ) {
          const midParam = (a.param + b.param) / 2;
          const midPoint = project(midParam);
          if (midPoint === null || !Number.isFinite(midPoint[0]) || !Number.isFinite(midPoint[1])) {
            if (building.length >= 2) {
              nextChunks.push(building);
            }
            building = [];
            didSplit = true;
            continue;
          }
          building.push({ param: midParam, point: midPoint });
          totalPoints++;
          didSplit = true;
        }
      }
      const lastSample = chunk[chunk.length - 1];
      if (lastSample !== undefined) {
        building.push(lastSample);
      }
      if (building.length >= 2) {
        nextChunks.push(building);
      }
    }

    chunks = nextChunks;
    if (!didSplit) {
      break;
    }
  }

  const rect: Rect = { x: 0, y: 0, width: w, height: h };
  const paths: Point[][] = [];
  for (const chunk of chunks) {
    const clipped = clipPath(
      chunk.map((sample) => sample.point),
      rect,
    );
    for (const sub of clipped) {
      paths.push(sub);
    }
  }

  // Bei geschlossenen Polkreisen die künstliche Naht bei RA 0°/360° wieder zusammenführen.
  if (closed && chunks.length === 1 && paths.length >= 2) {
    const first = paths[0];
    const last = paths[paths.length - 1];
    if (first !== undefined && last !== undefined) {
      const startPt = first[0];
      const endPt = last[last.length - 1];
      if (startPt !== undefined && endPt !== undefined && Math.hypot(endPt[0] - startPt[0], endPt[1] - startPt[1]) < 1e-6) {
        paths[0] = [...last, ...first.slice(1)];
        paths.pop();
      }
    }
  }

  for (const sub of paths) {
    const first = sub[0];
    if (first !== undefined) {
      sub[0] = refineBoundaryPoint(wcs, first, kind, value);
    }
    const lastIdx = sub.length - 1;
    const last = sub[lastIdx];
    if (lastIdx > 0 && last !== undefined) {
      sub[lastIdx] = refineBoundaryPoint(wcs, last, kind, value);
    }
  }

  return paths;
}

function normalizeVec(dx: number, dy: number): Point | null {
  const len = Math.hypot(dx, dy);
  if (!Number.isFinite(len) || len < 1e-12) {
    return null;
  }
  const nx = dx / len;
  const ny = dy / len;
  return [nx === 0 ? 0 : nx, ny === 0 ? 0 : ny];
}

function eastFromNorth(north: Point, isMirrored: boolean): Point {
  const ex = isMirrored ? -north[1] : north[1];
  const ey = isMirrored ? north[0] : -north[0];
  return [ex === 0 ? 0 : ex, ey === 0 ? 0 : ey];
}

/**
 * Schrittweiten, mit denen etwa `target` Linien je Richtung ins Bild fallen (mindestens 2, höchstens `2 * target`).
 * RA-Schritte sind Zeitwerte aus 1 s, 2 s, 5 s, 10 s, 15 s, 20 s, 30 s, 1 m, 2 m, 5 m, 10 m, 15 m, 20 m, 30 m, 1 h, 2 h,
 * 3 h, 6 h. Dec-Schritte aus 1″, 2″, 5″, 10″, 15″, 20″, 30″, 1′, 2′, 5′, 10′, 15′, 20′, 30′, 1°, 2°, 5°, 10°, 15°, 30°.
 * Der RA-Abstand am Himmel schrumpft mit cos(Dec): Bei Dec 60° liegen RA-Linien halb so weit auseinander wie am Äquator.
 */
export function gridSteps(wcs: Wcs, target = 4): GridStep {
  const desired = Number.isFinite(target) && target > 0 ? target : 4;
  const bounds = computeSkyBounds(wcs);
  if (bounds === null) {
    return {
      raDeg: RA_STEPS_DEG[0] ?? 1 / 240,
      decDeg: DEC_STEPS_DEG[0] ?? 1 / 3600,
    };
  }
  return {
    raDeg: pickStep(bounds.minRa, bounds.maxRa, RA_STEPS_DEG, desired, bounds.fullRa, false),
    decDeg: pickStep(bounds.minDec, bounds.maxDec, DEC_STEPS_DEG, desired, false, true),
  };
}

/**
 * Gitterlinien über das ganze Bild. Jede Linie mit konstantem Wert, der ins Bild fällt, genau einmal. Linien als feine
 * Polygonzüge (Abstand der Punkte höchstens 1/60 der längeren Bildseite), auf das Bild `0..width × 0..height`
 * zugeschnitten. Punkte, für die `skyToImage` `null` liefert, trennen den Zug.
 * Liegt ein Himmelspol im Bild, laufen alle RA-Linien strahlenförmig zum Pol und die Dec-Linien sind Kreise um ihn.
 * RA-Werte über 0h/24h hinweg (z. B. Bild um RA 0°) werden richtig behandelt.
 */
export function gridLines(wcs: Wcs, step: GridStep): GridLine[] {
  const bounds = computeSkyBounds(wcs);
  if (bounds === null) {
    return [];
  }

  const lines: GridLine[] = [];

  const decSpan = Math.max(bounds.maxDec - bounds.minDec, 1e-6);
  const decPad = Math.max(decSpan * 0.15, 0.01);
  const sampleMinDec = Math.max(-90, bounds.minDec - decPad);
  const sampleMaxDec = Math.min(90, bounds.maxDec + decPad);

  if (Number.isFinite(step.raDeg) && step.raDeg > 0) {
    const raStep = step.raDeg;
    const raCandidates: number[] = [];

    if (bounds.fullRa) {
      for (let k = 0; k < MAX_LINES_PER_AXIS; k++) {
        const ra = k * raStep;
        if (ra >= 360 - 1e-9) break;
        raCandidates.push(wrapDeg(ra));
      }
    } else {
      const raSpan = Math.max(bounds.maxRa - bounds.minRa, 1e-6);
      const searchMargin = raSpan * 0.05;
      const kMinWithMargin = Math.floor((bounds.minRa - searchMargin) / raStep);
      const kMaxWithMargin = Math.ceil((bounds.maxRa + searchMargin) / raStep);

      let kStart: number;
      let kEnd: number;
      if (kMaxWithMargin - kMinWithMargin + 1 <= MAX_LINES_PER_AXIS + 4) {
        kStart = kMinWithMargin;
        kEnd = kMaxWithMargin;
      } else {
        kStart = Math.ceil(bounds.minRa / raStep);
        kEnd = kStart + MAX_LINES_PER_AXIS - 1;
      }

      if (Number.isFinite(kStart) && Number.isFinite(kEnd)) {
        const count = Math.min(Math.max(0, kEnd - kStart + 1), MAX_LINES_PER_AXIS + 4);
        for (let i = 0; i < count; i++) {
          raCandidates.push(wrapDeg((kStart + i) * raStep));
        }
      }
    }

    const seenRa: number[] = [];
    let raEmitted = 0;
    const raArcLen = Math.max(sampleMaxDec - sampleMinDec, 1e-6);

    for (const raVal of raCandidates) {
      if (raEmitted >= MAX_LINES_PER_AXIS) break;
      if (seenRa.some((prev) => angularDiffDeg(prev, raVal) < 1e-9)) {
        continue;
      }
      seenRa.push(raVal);

      const paths = sampleAndClipCurve(wcs, "ra", raVal, sampleMinDec, sampleMaxDec, raArcLen, false, (dec) =>
        skyToImage(wcs, raVal, dec),
      );
      if (paths.length > 0) {
        lines.push({
          kind: "ra",
          value: raVal,
          label: raLabel(raVal, raStep),
          paths,
        });
        raEmitted++;
      }
    }
  }

  if (Number.isFinite(step.decDeg) && step.decDeg > 0) {
    const decStep = step.decDeg;
    const searchMargin = decSpan * 0.05;
    const kMinWithMargin = Math.floor(Math.max(-90, bounds.minDec - searchMargin) / decStep);
    const kMaxWithMargin = Math.ceil(Math.min(90, bounds.maxDec + searchMargin) / decStep);

    let kStart: number;
    let kEnd: number;
    if (kMaxWithMargin - kMinWithMargin + 1 <= MAX_LINES_PER_AXIS + 4) {
      kStart = kMinWithMargin;
      kEnd = kMaxWithMargin;
    } else {
      kStart = Math.ceil(bounds.minDec / decStep);
      kEnd = kStart + MAX_LINES_PER_AXIS - 1;
    }

    const raSpan = bounds.fullRa ? 360 : Math.max(bounds.maxRa - bounds.minRa, 1e-6);
    const raPad = bounds.fullRa ? 0 : Math.max(raSpan * 0.15, 0.01);
    const closedDec = bounds.fullRa || raSpan + 2 * raPad >= 360 - 1e-6;
    const sampleMinRa = closedDec ? 0 : bounds.minRa - raPad;
    const sampleMaxRa = closedDec ? 360 : bounds.maxRa + raPad;

    let decEmitted = 0;
    if (Number.isFinite(kStart) && Number.isFinite(kEnd)) {
      const count = Math.min(Math.max(0, kEnd - kStart + 1), MAX_LINES_PER_AXIS + 4);
      for (let i = 0; i < count; i++) {
        if (decEmitted >= MAX_LINES_PER_AXIS) break;
        const rawDec = (kStart + i) * decStep;
        const decVal = Math.abs(rawDec) < 1e-12 ? 0 : rawDec;
        if (decVal <= -90 + 1e-9 || decVal >= 90 - 1e-9) {
          continue;
        }

        const cosDec = Math.max(Math.cos(decVal * DEG), 1e-6);
        const decArcLen = (sampleMaxRa - sampleMinRa) * cosDec;
        const paths = sampleAndClipCurve(wcs, "dec", decVal, sampleMinRa, sampleMaxRa, decArcLen, closedDec, (ra) =>
          skyToImage(wcs, wrapDeg(ra), decVal),
        );
        if (paths.length > 0) {
          lines.push({
            kind: "dec",
            value: decVal,
            label: decLabel(decVal, decStep),
            paths,
          });
          decEmitted++;
        }
      }
    }
  }

  return lines;
}

/**
 * `0h 42m` für Schritte ab 1 Minute, `0h 42m 30s` darunter, `5h` für Schritte ab 1 Stunde. Stunden ohne führende
 * Null, Minuten und Sekunden zweistellig (`5h 03m`). Gerundet auf den Schritt, 24h wird 0h.
 */
export function raLabel(deg: number, stepDeg: number): string {
  const ra = wrapDeg(deg);
  const stepSec = stepDeg * 240;

  if (stepSec >= 3600 - 1e-6) {
    const hours = ((Math.round(ra / 15) % 24) + 24) % 24;
    return `${hours}h`;
  }
  if (stepSec >= 60 - 1e-6) {
    const totalMin = ((Math.round(ra * 4) % 1440) + 1440) % 1440;
    const hours = Math.floor(totalMin / 60);
    const minutes = totalMin % 60;
    return `${hours}h ${pad2(minutes)}m`;
  }
  const totalSec = ((Math.round(ra * 240) % 86400) + 86400) % 86400;
  const hours = Math.floor(totalSec / 3600);
  const minutes = Math.floor((totalSec % 3600) / 60);
  const seconds = totalSec % 60;
  return `${hours}h ${pad2(minutes)}m ${pad2(seconds)}s`;
}

/**
 * `+41°` für Schritte ab 1 Grad, `+41° 30′` ab 1 Bogenminute, `−5° 20′ 30″` darunter. Echtes Minuszeichen (U+2212),
 * Pluszeichen bei positiven Werten, `0°` ohne Vorzeichen. Minuten und Sekunden zweistellig (`+41° 05′`).
 */
export function decLabel(deg: number, stepDeg: number): string {
  const stepArcsec = stepDeg * 3600;

  if (stepArcsec >= 3600 - 1e-6) {
    const total = Math.round(deg);
    const sign = total > 0 ? "+" : total < 0 ? MINUS : "";
    return `${sign}${Math.abs(total)}${DEGREE}`;
  }
  if (stepArcsec >= 60 - 1e-6) {
    const total = Math.round(deg * 60);
    const sign = total > 0 ? "+" : total < 0 ? MINUS : "";
    const abs = Math.abs(total);
    const degrees = Math.floor(abs / 60);
    const minutes = abs % 60;
    return `${sign}${degrees}${DEGREE} ${pad2(minutes)}${PRIME}`;
  }
  const total = Math.round(deg * 3600);
  const sign = total > 0 ? "+" : total < 0 ? MINUS : "";
  const abs = Math.abs(total);
  const degrees = Math.floor(abs / 3600);
  const minutes = Math.floor((abs % 3600) / 60);
  const seconds = abs % 60;
  return `${sign}${degrees}${DEGREE} ${pad2(minutes)}${PRIME} ${pad2(seconds)}${DOUBLE_PRIME}`;
}

/**
 * Maßstabsbalken: die schöne Länge aus 1″, 2″, 5″, 10″, 15″, 20″, 30″, 1′, 2′, 5′, 10′, 15′, 20′, 30′, 1°, 2°, 5°,
 * 10°, deren Länge in Ausgabepixeln `target` am nächsten kommt und `max` nicht überschreitet. Gibt es keine, die
 * kleinste. Bezeichnung mit Zoll- und Gradzeichen wie `30″`, `5′`, `1°`.
 */
export function scaleBar(arcsecPerOutputPixel: number, target: number, max: number): ScaleBar {
  const smallest = SCALE_BAR_ARCSEC[0] ?? 1;
  const formatScale = (arcsec: number): string => {
    if (arcsec >= 3600) return `${arcsec / 3600}${DEGREE}`;
    if (arcsec >= 60) return `${arcsec / 60}${PRIME}`;
    return `${arcsec}${DOUBLE_PRIME}`;
  };

  if (!Number.isFinite(arcsecPerOutputPixel) || arcsecPerOutputPixel <= 0) {
    return { arcsec: smallest, pixels: 0, label: formatScale(smallest) };
  }

  let bestArcsec: number | null = null;
  let bestPixels = 0;
  let bestDiff = Number.POSITIVE_INFINITY;

  for (const arcsec of SCALE_BAR_ARCSEC) {
    const pixels = arcsec / arcsecPerOutputPixel;
    if (pixels > max) {
      continue;
    }
    const diff = Math.abs(pixels - target);
    if (diff < bestDiff) {
      bestDiff = diff;
      bestArcsec = arcsec;
      bestPixels = pixels;
    }
  }

  if (bestArcsec === null) {
    return {
      arcsec: smallest,
      pixels: smallest / arcsecPerOutputPixel,
      label: formatScale(smallest),
    };
  }

  return {
    arcsec: bestArcsec,
    pixels: bestPixels,
    label: formatScale(bestArcsec),
  };
}

/**
 * Richtung nach Norden und nach Osten am Bildpunkt (`x`, `y`) als Einheitsvektoren in Bildpunkten (y nach unten).
 * Bei einem Bild mit Norden oben und Osten links: `north = [0, -1]`, `east = [-1, 0]`. Gespiegelte Bilder haben Osten
 * rechts. In Polnähe (|Dec| > 89,9°) zeigt `north` zum Pol, solange er nicht genau auf dem Punkt liegt.
 */
export function compass(wcs: Wcs, x: number, y: number): { north: Point; east: Point } {
  const isMirrored = mirrored(wcs);
  const fallbackNorth: Point = [0, -1];
  const fallback = (): { north: Point; east: Point } => ({
    north: fallbackNorth,
    east: eastFromNorth(fallbackNorth, isMirrored),
  });

  if (!Number.isFinite(x) || !Number.isFinite(y)) {
    return fallback();
  }
  const scale = scaleArcsec(wcs);
  if (!Number.isFinite(scale) || scale <= 0) {
    return fallback();
  }

  const [ra, dec] = imageToSky(wcs, x, y);
  if (!Number.isFinite(ra) || !Number.isFinite(dec)) {
    return fallback();
  }

  if (Math.abs(dec) > 89.9) {
    const poleDec = dec > 0 ? 90 : -90;
    const pole = skyToImage(wcs, 0, poleDec);
    if (pole !== null) {
      const sign = dec > 0 ? 1 : -1;
      const north = normalizeVec((pole[0] - x) * sign, (pole[1] - y) * sign);
      if (north !== null) {
        return { north, east: eastFromNorth(north, isMirrored) };
      }
    }
    return fallback();
  }

  const stepSky = clamp(scale / 3600, 1e-6, 0.005);
  const nPlus = skyToImage(wcs, ra, dec + stepSky);
  const nMinus = skyToImage(wcs, ra, dec - stepSky);

  let north: Point | null = null;
  if (nPlus !== null && nMinus !== null) {
    north = normalizeVec(nPlus[0] - nMinus[0], nPlus[1] - nMinus[1]);
  } else if (nPlus !== null) {
    north = normalizeVec(nPlus[0] - x, nPlus[1] - y);
  } else if (nMinus !== null) {
    north = normalizeVec(x - nMinus[0], y - nMinus[1]);
  }
  if (north === null) {
    return fallback();
  }

  const dRa = Math.min(stepSky / Math.cos(dec * DEG), 0.05);
  const ePlus = skyToImage(wcs, wrapDeg(ra + dRa), dec);
  const eMinus = skyToImage(wcs, wrapDeg(ra - dRa), dec);

  let east: Point | null = null;
  if (ePlus !== null && eMinus !== null) {
    east = normalizeVec(ePlus[0] - eMinus[0], ePlus[1] - eMinus[1]);
  } else if (ePlus !== null) {
    east = normalizeVec(ePlus[0] - x, ePlus[1] - y);
  } else if (eMinus !== null) {
    east = normalizeVec(x - eMinus[0], y - eMinus[1]);
  }

  return {
    north,
    east: east ?? eastFromNorth(north, isMirrored),
  };
}

/** Schneidet einen Linienzug auf ein Rechteck zu (Liang–Barsky je Strecke). Ergebnis: die sichtbaren Teilzüge. */
export function clipPath(path: Point[], rect: Rect): Point[][] {
  if (
    path.length < 2 ||
    !Number.isFinite(rect.x) ||
    !Number.isFinite(rect.y) ||
    !Number.isFinite(rect.width) ||
    !Number.isFinite(rect.height) ||
    rect.width < 0 ||
    rect.height < 0
  ) {
    return [];
  }

  const xMin = rect.x;
  const xMax = rect.x + rect.width;
  const yMin = rect.y;
  const yMax = rect.y + rect.height;

  const result: Point[][] = [];
  let current: Point[] | null = null;

  for (let i = 0; i < path.length - 1; i++) {
    const a = path[i];
    const b = path[i + 1];
    if (a === undefined || b === undefined) {
      continue;
    }
    const x0 = a[0];
    const y0 = a[1];
    const x1 = b[0];
    const y1 = b[1];
    if (!Number.isFinite(x0) || !Number.isFinite(y0) || !Number.isFinite(x1) || !Number.isFinite(y1)) {
      current = flushSubpath(current, result);
      continue;
    }

    const dx = x1 - x0;
    const dy = y1 - y0;
    if (dx === 0 && dy === 0) {
      if (x0 < xMin || x0 > xMax || y0 < yMin || y0 > yMax) {
        current = flushSubpath(current, result);
      }
      continue;
    }

    const clipped = liangBarsky(x0, y0, dx, dy, xMin, xMax, yMin, yMax);
    if (clipped === null) {
      current = flushSubpath(current, result);
      continue;
    }

    const [t0, t1] = clipped;
    if (t1 <= t0) {
      current = flushSubpath(current, result);
      continue;
    }

    const start: Point = [
      clamp(t0 === 0 ? x0 : x0 + t0 * dx, xMin, xMax),
      clamp(t0 === 0 ? y0 : y0 + t0 * dy, yMin, yMax),
    ];
    const end: Point = [
      clamp(t1 === 1 ? x1 : x0 + t1 * dx, xMin, xMax),
      clamp(t1 === 1 ? y1 : y0 + t1 * dy, yMin, yMax),
    ];

    if (current === null || t0 > 0) {
      flushSubpath(current, result);
      current = [start, end];
    } else {
      current.push(end);
    }

    if (t1 < 1) {
      current = flushSubpath(current, result);
    }
  }

  flushSubpath(current, result);
  return result;
}
