// Gemeinsame Himmelsfläche zweier Fassungen: Wo dürfen die Ausschnitte der Vergleichstafel liegen, ohne dass eine Seite
// leer bleibt? Reine Geometrie in Pixeln von Bild A.

import type { Affine } from "../compare";

export type Point = [number, number];

const VERTEX_EPS = 1e-6;
const MAX_ZOOM = 20;

interface Constraint {
  nx: number;
  ny: number;
  d: number;
  k: number;
}

interface Prepared {
  origin: Point;
  planes: Constraint[];
  scale: number;
  aw: number;
  ah: number;
  bestS: number;
  bestCenter: Point;
}

/**
 * Schnittfläche von A (Rechteck 0…Breite, 0…Höhe) und B (über `transform` nach A gelegt) als konvexes Vieleck,
 * Ecken der Reihe nach mit positiver Fläche nach der Schuhbandformel (y zeigt nach unten). Leer ohne gemeinsame Fläche
 * oder bei entarteter Abbildung.
 */
export function commonArea(sizeA: [number, number], transform: Affine, sizeB: [number, number]): Point[] {
  const [wA, hA] = sizeA;
  const [wB, hB] = sizeB;
  if (!Number.isFinite(wA) || !Number.isFinite(hA) || wA <= 0 || hA <= 0) return [];
  if (!Number.isFinite(wB) || !Number.isFinite(hB) || wB <= 0 || hB <= 0) return [];
  const [a, b, c, d, e, f] = transform;
  if (![a, b, c, d, e, f].every(Number.isFinite)) return [];

  const mapB = (u: number, v: number): Point => [a * u + c * v + e, b * u + d * v + f];
  const quadB: Point[] = [mapB(0, 0), mapB(wB, 0), mapB(wB, hB), mapB(0, hB)];
  const areaB = signedArea(quadB);
  if (!Number.isFinite(areaB) || Math.abs(areaB) < 1) return [];
  // Gespiegeltes B hat negativen Umlauf; umdrehen, damit alle Kanten einheitlich orientiert bleiben.
  if (areaB < 0) quadB.reverse();

  let poly: Point[] = quadB;
  poly = clipHalfPlane(poly, -1, 0, 0);
  poly = clipHalfPlane(poly, 1, 0, wA);
  poly = clipHalfPlane(poly, 0, -1, 0);
  poly = clipHalfPlane(poly, 0, 1, hA);

  const cleaned = dedupVertices(poly, VERTEX_EPS);
  if (cleaned.length < 3 || signedArea(cleaned) < 1) return [];
  return cleaned;
}

/** Ausschnitt in Pixeln von A: Mitte, Breite und Höhe. */
export interface Pane {
  cx: number;
  cy: number;
  width: number;
  height: number;
}

/**
 * Größter achsenparalleler Ausschnitt mit `aspect` (Breite durch Höhe), der ganz in der Fläche liegt. Unter gleich
 * großen gewinnt der, dessen Mitte dem Schwerpunkt der Fläche am nächsten liegt. `null` bei leerer Fläche.
 */
export function largestPane(area: readonly Point[], aspect: number): Pane | null {
  const prep = prepare(area, aspect);
  if (!prep) return null;
  const tol = 1e-11 * prep.scale;
  const center = closestFeasible(prep.planes, prep.bestS, [0, 0], prep.bestCenter, tol);
  return {
    cx: prep.origin[0] + center[0],
    cy: prep.origin[1] + center[1],
    width: 2 * prep.bestS * prep.aw,
    height: 2 * prep.bestS * prep.ah,
  };
}

/**
 * Ausschnitt mit Zoom (1 = `largestPane`, größer ist näher heran) und gewünschter Mitte. Passt er dort nicht ganz in die
 * Fläche, rückt die Mitte an die nächstgelegene erlaubte Stelle. `center` `null`: Mitte des größten Ausschnitts.
 */
export function paneAt(area: readonly Point[], aspect: number, zoom: number, center: Point | null): Pane | null {
  const prep = prepare(area, aspect);
  if (!prep) return null;
  const z = !Number.isFinite(zoom) || zoom < 1 ? 1 : Math.min(MAX_ZOOM, zoom);
  const tol = 1e-11 * prep.scale;
  const s = prep.bestS / z;

  let cx: number;
  let cy: number;
  if (center === null || !Number.isFinite(center[0]) || !Number.isFinite(center[1])) {
    const best = closestFeasible(prep.planes, prep.bestS, [0, 0], prep.bestCenter, tol);
    cx = prep.origin[0] + best[0];
    cy = prep.origin[1] + best[1];
  } else {
    const target: Point = [center[0] - prep.origin[0], center[1] - prep.origin[1]];
    const best = closestFeasible(prep.planes, s, target, prep.bestCenter, tol);
    cx = best === target ? center[0] : prep.origin[0] + best[0];
    cy = best === target ? center[1] : prep.origin[1] + best[1];
  }

  return {
    cx,
    cy,
    width: 2 * s * prep.aw,
    height: 2 * s * prep.ah,
  };
}

function signedArea(poly: readonly Point[]): number {
  const n = poly.length;
  if (n < 3) return 0;
  const origin = poly[0]!;
  const ox = origin[0];
  const oy = origin[1];
  let sum = 0;
  for (let i = 0; i < n; i++) {
    const a = poly[i]!;
    const b = poly[(i + 1) % n]!;
    sum += (a[0] - ox) * (b[1] - oy) - (b[0] - ox) * (a[1] - oy);
  }
  return sum / 2;
}

function polygonCentroid(poly: readonly Point[]): Point {
  const n = poly.length;
  const origin = poly[0]!;
  const ox = origin[0];
  const oy = origin[1];
  let area2 = 0;
  let cx = 0;
  let cy = 0;
  for (let i = 0; i < n; i++) {
    const a = poly[i]!;
    const b = poly[(i + 1) % n]!;
    const ax = a[0] - ox;
    const ay = a[1] - oy;
    const bx = b[0] - ox;
    const by = b[1] - oy;
    const cross = ax * by - bx * ay;
    area2 += cross;
    cx += (ax + bx) * cross;
    cy += (ay + by) * cross;
  }
  const factor = 3 * area2;
  return [ox + cx / factor, oy + cy / factor];
}

function clipHalfPlane(poly: readonly Point[], nx: number, ny: number, d: number): Point[] {
  const n = poly.length;
  if (n === 0) return [];
  const out: Point[] = [];
  for (let i = 0; i < n; i++) {
    const a = poly[i]!;
    const b = poly[(i + 1) % n]!;
    const da = nx * a[0] + ny * a[1] - d;
    const db = nx * b[0] + ny * b[1] - d;
    const aIn = da <= 0;
    const bIn = db <= 0;
    if (aIn && bIn) {
      out.push(b);
    } else if (aIn && !bIn) {
      const t = da / (da - db);
      out.push([a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]);
    } else if (!aIn && bIn) {
      const t = da / (da - db);
      out.push([a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]);
      out.push(b);
    }
  }
  return out;
}

function dedupVertices(poly: readonly Point[], minDist: number): Point[] {
  const out: Point[] = [];
  for (const p of poly) {
    const prev = out[out.length - 1];
    if (!prev || Math.hypot(p[0] - prev[0], p[1] - prev[1]) >= minDist) {
      out.push(p);
    }
  }
  while (out.length > 1) {
    const first = out[0]!;
    const last = out[out.length - 1]!;
    if (Math.hypot(last[0] - first[0], last[1] - first[1]) < minDist) {
      out.pop();
    } else {
      break;
    }
  }
  return out;
}

function prepare(area: readonly Point[], aspect: number): Prepared | null {
  if (area.length < 3 || !Number.isFinite(aspect) || aspect <= 0) return null;
  for (const p of area) {
    if (!Number.isFinite(p[0]) || !Number.isFinite(p[1])) return null;
  }
  const rawArea = signedArea(area);
  if (!Number.isFinite(rawArea) || Math.abs(rawArea) < 1e-9) return null;

  const oriented: readonly Point[] = rawArea > 0 ? area : [...area].reverse();
  // Ursprung in den Schwerpunkt legen, damit große Bildkoordinaten keine Auslöschung verursachen.
  const origin = polygonCentroid(oriented);

  const norm = Math.hypot(aspect, 1);
  const aw = aspect / norm;
  const ah = 1 / norm;

  const planes: Constraint[] = [];
  let scale = 0;
  const n = oriented.length;
  for (let i = 0; i < n; i++) {
    const p = oriented[i]!;
    const q = oriented[(i + 1) % n]!;
    const px = p[0] - origin[0];
    const py = p[1] - origin[1];
    const qx = q[0] - origin[0];
    const qy = q[1] - origin[1];
    scale = Math.max(scale, Math.abs(px), Math.abs(py));
    const ex = qx - px;
    const ey = qy - py;
    const len = Math.hypot(ex, ey);
    if (len < 1e-12) continue;
    const nx = ey / len;
    const ny = -ex / len;
    const d = nx * px + ny * py;
    const k = Math.abs(nx) * aw + Math.abs(ny) * ah;
    planes.push({ nx, ny, d, k });
  }
  if (planes.length < 3 || scale === 0) return null;

  const m = planes.length;
  let bestS = 0;
  let bestCenter: Point | null = null;
  for (let i = 0; i < m; i++) {
    const pi = planes[i]!;
    for (let j = i + 1; j < m; j++) {
      const pj = planes[j]!;
      for (let l = j + 1; l < m; l++) {
        const pl = planes[l]!;
        const sol = solve3(
          [pi.nx, pi.ny, pi.k, pi.d],
          [pj.nx, pj.ny, pj.k, pj.d],
          [pl.nx, pl.ny, pl.k, pl.d],
        );
        if (!sol || sol[2] <= 0) continue;
        const [cx, cy] = sol;
        // Exakte zulässige Größe an dieser Mitte verhindert sowohl Rundungs-Ablehnung bei vierfachen Ecken als auch Überschätzung.
        let sExact = Infinity;
        for (const plane of planes) {
          const limit = (plane.d - plane.nx * cx - plane.ny * cy) / plane.k;
          if (limit < sExact) sExact = limit;
        }
        if (sExact > bestS) {
          bestS = sExact;
          bestCenter = [cx, cy];
        }
      }
    }
  }
  if (bestS <= 0 || !bestCenter) return null;
  return { origin, planes, scale, aw, ah, bestS, bestCenter };
}

/**
 * Nächstgelegene erlaubte Mitte zu `target` im Halbebenen-Schnitt `n · p ≤ d − k·s`.
 * Das Minimum des Abstandsquadrats liegt entweder bei `target` selbst, auf der Projektion auf eine Kante oder im
 * Schnittpunkt zweier Kanten — das gilt auch, wenn der erlaubte Bereich auf eine Strecke oder einen Punkt schrumpft.
 */
function closestFeasible(
  planes: readonly Constraint[],
  s: number,
  target: Point,
  fallback: Point,
  tol: number,
): Point {
  const m = planes.length;
  const b: number[] = new Array<number>(m);
  for (let i = 0; i < m; i++) {
    const p = planes[i]!;
    b[i] = p.d - p.k * s;
  }

  const isFeasible = (pt: Point): boolean => {
    const [x, y] = pt;
    if (!Number.isFinite(x) || !Number.isFinite(y)) return false;
    for (let i = 0; i < m; i++) {
      const p = planes[i]!;
      if (p.nx * x + p.ny * y - b[i]! > tol) return false;
    }
    return true;
  };

  if (isFeasible(target)) return target;

  let best: Point = fallback;
  const consider = (cand: Point): void => {
    if (isFeasible(cand) && isCloser(cand, best, target)) {
      best = cand;
    }
  };

  for (let i = 0; i < m; i++) {
    const p = planes[i]!;
    const bi = b[i]!;
    const tx = -p.ny;
    const ty = p.nx;
    const along = tx * target[0] + ty * target[1];
    // Über Normalen- und Tangentenanteil projizieren, damit weit entfernte Wunschmitten nicht von der Kante abdriften.
    consider([bi * p.nx + along * tx, bi * p.ny + along * ty]);
  }

  for (let i = 0; i < m; i++) {
    const p1 = planes[i]!;
    const b1 = b[i]!;
    for (let j = i + 1; j < m; j++) {
      const p2 = planes[j]!;
      const det = p1.nx * p2.ny - p1.ny * p2.nx;
      if (Math.abs(det) < 1e-9) continue;
      const b2 = b[j]!;
      consider([(b1 * p2.ny - p1.ny * b2) / det, (p1.nx * b2 - b1 * p2.nx) / det]);
    }
  }

  return best;
}

/** Vergleicht ‖a − q‖² < ‖b − q‖² ohne q zu quadrieren. */
function isCloser(a: Point, b: Point, q: Point): boolean {
  const dx = a[0] - b[0];
  const dy = a[1] - b[1];
  const sx = a[0] - q[0] + (b[0] - q[0]);
  const sy = a[1] - q[1] + (b[1] - q[1]);
  return dx * sx + dy * sy < 0;
}

function solve3(
  r0: readonly [number, number, number, number],
  r1: readonly [number, number, number, number],
  r2: readonly [number, number, number, number],
): [number, number, number] | null {
  const m: number[][] = [[...r0], [...r1], [...r2]];
  for (let col = 0; col < 3; col++) {
    let pivot = col;
    let pivotVal = Math.abs(m[col]![col]!);
    for (let row = col + 1; row < 3; row++) {
      const val = Math.abs(m[row]![col]!);
      if (val > pivotVal) {
        pivotVal = val;
        pivot = row;
      }
    }
    if (pivotVal < 1e-12) return null;
    if (pivot !== col) {
      const tmp = m[col]!;
      m[col] = m[pivot]!;
      m[pivot] = tmp;
    }
    const pivotRow = m[col]!;
    const denom = pivotRow[col]!;
    for (let row = 0; row < 3; row++) {
      if (row === col) continue;
      const target = m[row]!;
      const factor = target[col]! / denom;
      for (let k = col; k < 4; k++) {
        target[k] = target[k]! - factor * pivotRow[k]!;
      }
    }
  }
  const x0 = m[0]![3]! / m[0]![0]!;
  const x1 = m[1]![3]! / m[1]![1]!;
  const x2 = m[2]![3]! / m[2]![2]!;
  if (!Number.isFinite(x0) || !Number.isFinite(x1) || !Number.isFinite(x2)) return null;
  return [x0, x1, x2];
}
