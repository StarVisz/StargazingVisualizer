// Bildausschnitt fürs Teleskop: ein Rahmen oder ein Mosaik aus mehreren, verschiebbar und drehbar.
//
// Gerechnet wird auf der Kugel und in der Tangentialebene um die Mitte des Ausschnitts (TAN wie in einem FITS-Bild).
// Winkel in Grad. `rotation` ist der Positionswinkel der Bildoberkante: 0° = Norden oben, 90° = Osten oben (von Nord
// über Ost gezählt, am Himmel also gegen den Uhrzeigersinn).

import type { Sky } from "../sky/wcs";

/** Bildfeld in Grad, so wie das Bild steht: beim Seestar hochkant, beim DWARF quer. */
export interface FieldOfView {
  width: number;
  height: number;
}

/** Gemessen an 49 eigenen Bildern: 3,68″ je Pixel bei 2160 × 3840 Pixeln. */
export const S30_PRO: FieldOfView = { width: 2.208, height: 3.925 };

export interface FramePlan {
  center: Sky;
  rotation: number;
  /** Anzahl der Felder quer und hoch, mindestens 1. */
  columns: number;
  rows: number;
  /** Überlappung benachbarter Felder als Anteil einer Feldbreite oder -höhe, 0 bis 0,5. */
  overlap: number;
  /** Kennung des Teleskops. Fehlt sie, ist der Ausschnitt älter als die Auswahl und gehört zum S30 Pro. */
  scope?: string;
}

/** Ein Feld des Mosaiks. */
export interface Panel {
  /** Ab 0, von links nach rechts und von oben nach unten, wie man das Mosaik sieht (Osten ist links bei Norden oben). */
  column: number;
  row: number;
  center: Sky;
  /** Oben links, oben rechts, unten rechts, unten links. */
  corners: [Sky, Sky, Sky, Sky];
}

const DEG = Math.PI / 180;
const MAX_PANELS = 10;
const MAX_OVERLAP = 0.5;
const SUGGEST_MAX_PANELS = 4;
const DEGREE = "\u00B0";
const PRIME = "\u2032";
const DOUBLE_PRIME = "\u2033";
const MINUS = "\u2212";

const UNIT_RA_SRC =
  "(?:(\\d+)\\s*[hH]\\s*(\\d+)\\s*[mM]\\s*(\\d+(?:[.,]\\d+)?)\\s*[sS]?|(\\d+)\\s*[hH]\\s*(\\d+(?:[.,]\\d+)?)\\s*[mM]|(\\d+(?:[.,]\\d+)?)\\s*[hH])";
const UNIT_DEC_SRC =
  "([+-])?(?:(\\d+)\\s*[°dD]\\s*(\\d+)\\s*[′'’mM]\\s*(\\d+(?:[.,]\\d+)?)\\s*(?:″|\"|”|''|[sS])?|(\\d+)\\s*[°dD]\\s*(\\d+(?:[.,]\\d+)?)\\s*[′'’mM]|(\\d+(?:[.,]\\d+)?)\\s*[°dD])";
const UNIT_POS_RE = new RegExp(`^${UNIT_RA_SRC}(?:\\s*[,;]\\s*|\\s+|(?=[+-]))${UNIT_DEC_SRC}$`);

const COLON_RA_SRC = "(?:(\\d+):(\\d+):(\\d+(?:[.,]\\d+)?)|(\\d+):(\\d+(?:[.,]\\d+)?))";
const COLON_DEC_SRC = "([+-])?(?:(\\d+):(\\d+):(\\d+(?:[.,]\\d+)?)|(\\d+):(\\d+(?:[.,]\\d+)?))";
const COLON_POS_RE = new RegExp(`^${COLON_RA_SRC}(?:\\s*[,;]\\s*|\\s+|(?=[+-]))${COLON_DEC_SRC}$`);

const DECIMAL_SPACE_OR_SEMI_RE = /^\+?(\d+(?:[.,]\d+)?)°?(?:\s*;\s*|\s+)([+-]?\d+(?:[.,]\d+)?)°?$/;
const DECIMAL_COMMA_RE = /^\+?(\d+(?:\.\d+)?)°?(\s*,\s*)([+-]?\d+(?:\.\d+)?)°?$/;

const INT_RE = /^\d+$/;
const NONNEG_NUM_RE = /^\d+(?:[.,]\d+)?$/;
const SIGNED_INT_RE = /^([+-])?(\d+)$/;

function wrapDegrees(angle: number): number {
  const rem = angle % 360;
  const wrapped = rem < 0 ? rem + 360 : rem;
  return wrapped >= 360 || wrapped === 0 ? 0 : wrapped;
}

function wrapHalfTurn(angle: number): number {
  const rem = angle % 180;
  const wrapped = rem < 0 ? rem + 180 : rem;
  return wrapped >= 180 || wrapped === 0 ? 0 : wrapped;
}

function clampCount(value: number): number {
  if (Number.isNaN(value) || value <= 1) return 1;
  if (value >= MAX_PANELS) return MAX_PANELS;
  return Math.round(value);
}

function clampOverlap(value: number): number {
  if (Number.isNaN(value) || value <= 0) return 0;
  if (value >= MAX_OVERLAP) return MAX_OVERLAP;
  return value;
}

function safeSize(value: number): number {
  return Number.isFinite(value) && value > 0 ? value : 0;
}

function safeRotation(value: number): number {
  return Number.isFinite(value) ? value : 0;
}

function pad2(value: number): string {
  return value < 10 ? `0${value}` : String(value);
}

/**
 * Projiziert einen Punkt `(rightDeg, upDeg)` in Rahmenkoordinaten (in Grad) über die Tangentialebene um
 * `(centerRa, centerDec)` an den Himmel. Bei `rotation = 0` zeigt `up` nach Norden und `right` nach Westen.
 */
function localToSky(
  centerRa: number,
  centerDec: number,
  sin0: number,
  cos0: number,
  cosRot: number,
  sinRot: number,
  rightDeg: number,
  upDeg: number,
): Sky {
  if (rightDeg === 0 && upDeg === 0) {
    return [wrapDegrees(centerRa), centerDec];
  }
  const xi = (-cosRot * rightDeg + sinRot * upDeg) * DEG;
  const eta = (sinRot * rightDeg + cosRot * upDeg) * DEG;
  const denom = cos0 - eta * sin0;
  const ra = wrapDegrees(centerRa + Math.atan2(xi, denom) / DEG);
  const dec = Math.atan2(sin0 + eta * cos0, Math.hypot(xi, denom)) / DEG;
  return [ra, dec];
}

/** Breite und Höhe des ganzen Ausschnitts in Grad, gemessen in der Tangentialebene. */
export function planSize(plan: FramePlan, field: FieldOfView): [width: number, height: number] {
  const cols = clampCount(plan.columns);
  const rows = clampCount(plan.rows);
  const step = 1 - clampOverlap(plan.overlap);
  const fw = safeSize(field.width);
  const fh = safeSize(field.height);
  return [fw * (1 + (cols - 1) * step), fh * (1 + (rows - 1) * step)];
}

/** Alle Felder, zeilenweise. */
export function panels(plan: FramePlan, field: FieldOfView): Panel[] {
  const cols = clampCount(plan.columns);
  const rows = clampCount(plan.rows);
  const step = 1 - clampOverlap(plan.overlap);
  const fw = safeSize(field.width);
  const fh = safeSize(field.height);
  const stepX = fw * step;
  const stepY = fh * step;
  const halfW = fw / 2;
  const halfH = fh / 2;

  const centerRa = plan.center[0];
  const centerDec = plan.center[1];
  const dec0 = centerDec * DEG;
  const sin0 = Math.sin(dec0);
  const cos0 = Math.cos(dec0);
  const rotRad = safeRotation(plan.rotation) * DEG;
  const cosRot = Math.cos(rotRad);
  const sinRot = Math.sin(rotRad);

  const halfCols = (cols - 1) / 2;
  const halfRows = (rows - 1) / 2;
  const result: Panel[] = [];

  for (let row = 0; row < rows; row++) {
    const cy = (halfRows - row) * stepY;
    const top = cy + halfH;
    const bottom = cy - halfH;
    for (let column = 0; column < cols; column++) {
      const cx = (column - halfCols) * stepX;
      const left = cx - halfW;
      const right = cx + halfW;
      result.push({
        column,
        row,
        center: localToSky(centerRa, centerDec, sin0, cos0, cosRot, sinRot, cx, cy),
        corners: [
          localToSky(centerRa, centerDec, sin0, cos0, cosRot, sinRot, left, top),
          localToSky(centerRa, centerDec, sin0, cos0, cosRot, sinRot, right, top),
          localToSky(centerRa, centerDec, sin0, cos0, cosRot, sinRot, right, bottom),
          localToSky(centerRa, centerDec, sin0, cos0, cosRot, sinRot, left, bottom),
        ],
      });
    }
  }
  return result;
}

/** Äußerer Umriss des ganzen Ausschnitts: vier Ecken wie in `Panel.corners`. */
export function outline(plan: FramePlan, field: FieldOfView): [Sky, Sky, Sky, Sky] {
  const [totalW, totalH] = planSize(plan, field);
  const hw = totalW / 2;
  const hh = totalH / 2;
  const centerRa = plan.center[0];
  const centerDec = plan.center[1];
  const dec0 = centerDec * DEG;
  const sin0 = Math.sin(dec0);
  const cos0 = Math.cos(dec0);
  const rotRad = safeRotation(plan.rotation) * DEG;
  const cosRot = Math.cos(rotRad);
  const sinRot = Math.sin(rotRad);

  return [
    localToSky(centerRa, centerDec, sin0, cos0, cosRot, sinRot, -hw, hh),
    localToSky(centerRa, centerDec, sin0, cos0, cosRot, sinRot, hw, hh),
    localToSky(centerRa, centerDec, sin0, cos0, cosRot, sinRot, hw, -hh),
    localToSky(centerRa, centerDec, sin0, cos0, cosRot, sinRot, -hw, -hh),
  ];
}

/** Liegt die Stelle im Ausschnitt? Punkte auf der Rückseite der Himmelskugel nie. */
export function insidePlan(plan: FramePlan, field: FieldOfView, position: Sky): boolean {
  const [totalW, totalH] = planSize(plan, field);
  if (totalW <= 0 || totalH <= 0) return false;
  const dec0 = plan.center[1] * DEG;
  const sin0 = Math.sin(dec0);
  const cos0 = Math.cos(dec0);
  const decRad = position[1] * DEG;
  const sinD = Math.sin(decRad);
  const cosD = Math.cos(decRad);
  const dRa = (position[0] - plan.center[0]) * DEG;
  const sinR = Math.sin(dRa);
  const cosR = Math.cos(dRa);
  const cosC = sin0 * sinD + cos0 * cosD * cosR;
  if (!Number.isFinite(cosC) || cosC <= 1e-9) return false;

  const xi = (cosD * sinR) / cosC / DEG;
  const eta = (cos0 * sinD - sin0 * cosD * cosR) / cosC / DEG;
  const rotRad = safeRotation(plan.rotation) * DEG;
  const cosRot = Math.cos(rotRad);
  const sinRot = Math.sin(rotRad);
  const right = -xi * cosRot + eta * sinRot;
  const up = xi * sinRot + eta * cosRot;

  // Winzige Toleranz, damit die eigenen Ecken aus `outline` trotz Rundung als innen gelten.
  const eps = 1e-9;
  return Math.abs(right) <= totalW / 2 + eps && Math.abs(up) <= totalH / 2 + eps;
}

/** Positionswinkel (0 bis unter 360) von `center` zu `pointer`, zum Drehen mit der Maus. Gleiche Punkte: 0. */
export function positionAngle(center: Sky, pointer: Sky): number {
  const dec1 = center[1] * DEG;
  const dec2 = pointer[1] * DEG;
  const dRa = (pointer[0] - center[0]) * DEG;
  const cosD2 = Math.cos(dec2);
  const east = cosD2 * Math.sin(dRa);
  const north = Math.cos(dec1) * Math.sin(dec2) - Math.sin(dec1) * cosD2 * Math.cos(dRa);
  if (!Number.isFinite(east) || !Number.isFinite(north) || Math.hypot(east, north) < 1e-15) {
    return 0;
  }
  return wrapDegrees(Math.atan2(east, north) / DEG);
}

/**
 * Neue Mitte, wenn die Maus eine Stelle des Ausschnitts von `from` nach `to` zieht: dieselbe Drehung der Kugel, die
 * `from` auf dem kürzesten Weg nach `to` bringt, angewandt auf `center`.
 */
export function dragged(center: Sky, from: Sky, to: Sky): Sky {
  if (from[0] === to[0] && from[1] === to[1]) {
    return [wrapDegrees(center[0]), center[1]];
  }
  const cRa = center[0] * DEG;
  const cDec = center[1] * DEG;
  const cCos = Math.cos(cDec);
  const cx = cCos * Math.cos(cRa);
  const cy = cCos * Math.sin(cRa);
  const cz = Math.sin(cDec);

  const fRa = from[0] * DEG;
  const fDec = from[1] * DEG;
  const fCos = Math.cos(fDec);
  const fx = fCos * Math.cos(fRa);
  const fy = fCos * Math.sin(fRa);
  const fz = Math.sin(fDec);

  const tRa = to[0] * DEG;
  const tDec = to[1] * DEG;
  const tCos = Math.cos(tDec);
  const tx = tCos * Math.cos(tRa);
  const ty = tCos * Math.sin(tRa);
  const tz = Math.sin(tDec);

  const dot = fx * tx + fy * ty + fz * tz;
  if (!Number.isFinite(dot)) {
    return [wrapDegrees(center[0]), center[1]];
  }

  let rx: number;
  let ry: number;
  let rz: number;
  const onePlusCos = 1 + dot;

  if (onePlusCos < 1e-12) {
    // Gegenpunkte: eine beliebige 180°-Drehung um eine Achse senkrecht zu `from`.
    let ax: number;
    let ay: number;
    let az: number;
    if (Math.abs(fz) < 0.9) {
      // from × (0, 0, 1)
      ax = fy;
      ay = -fx;
      az = 0;
    } else {
      // from × (1, 0, 0)
      ax = 0;
      ay = fz;
      az = -fy;
    }
    const len = Math.hypot(ax, ay, az);
    ax /= len;
    ay /= len;
    az /= len;
    const ac = 2 * (ax * cx + ay * cy + az * cz);
    rx = ac * ax - cx;
    ry = ac * ay - cy;
    rz = ac * az - cz;
  } else {
    // Rodrigues-Formel ohne Division durch sin(θ): k = from × to hat Länge sin(θ).
    const kx = fy * tz - fz * ty;
    const ky = fz * tx - fx * tz;
    const kz = fx * ty - fy * tx;
    if (kx === 0 && ky === 0 && kz === 0) {
      return [wrapDegrees(center[0]), center[1]];
    }
    const kCrossCx = ky * cz - kz * cy;
    const kCrossCy = kz * cx - kx * cz;
    const kCrossCz = kx * cy - ky * cx;
    const factor = (kx * cx + ky * cy + kz * cz) / onePlusCos;
    rx = cx * dot + kCrossCx + kx * factor;
    ry = cy * dot + kCrossCy + ky * factor;
    rz = cz * dot + kCrossCz + kz * factor;
  }

  return [wrapDegrees(Math.atan2(ry, rx) / DEG), Math.atan2(rz, Math.hypot(rx, ry)) / DEG];
}

interface PlanCandidate {
  columns: number;
  rows: number;
  rotation: number;
  count: number;
  area: number;
}

function pickBestPlan(
  reqW: number,
  reqH: number,
  baseRotation: number,
  allowRotate90: boolean,
  fw: number,
  fh: number,
  step: number,
): PlanCandidate | null {
  if (fw <= 0 || fh <= 0) return null;
  let best: PlanCandidate | null = null;
  const passCount = allowRotate90 ? 2 : 1;

  for (let pass = 0; pass < passCount; pass++) {
    const swapped = pass === 1;
    const rot = wrapHalfTurn(swapped ? baseRotation + 90 : baseRotation);
    const needW = swapped ? reqH : reqW;
    const needH = swapped ? reqW : reqH;

    for (let rows = 1; rows <= SUGGEST_MAX_PANELS; rows++) {
      const h = fh * (1 + (rows - 1) * step);
      if (h + 1e-9 < needH) continue;
      for (let columns = 1; columns <= SUGGEST_MAX_PANELS; columns++) {
        const w = fw * (1 + (columns - 1) * step);
        if (w + 1e-9 < needW) continue;
        const count = columns * rows;
        const area = w * h;
        if (
          best === null ||
          count < best.count ||
          (count === best.count && area < best.area - 1e-12)
        ) {
          best = { columns, rows, rotation: rot, count, area };
        }
      }
    }
  }
  return best;
}

/**
 * Kleinster Vorschlag, der ein Objekt ganz zeigt, mit 10 % Rand je Seite und höchstens 4 × 4 Feldern. Zuerst ein
 * einzelnes Feld in der günstigeren Lage, sonst das Mosaik mit den wenigsten Feldern, bei Gleichstand das mit der
 * kleineren Fläche. `angle` ist der Positionswinkel der langen Achse des Objekts, falls bekannt.
 */
export function suggestPlan(
  center: Sky,
  sizeArcmin: [major: number, minor: number] | null,
  angle: number | null,
  field: FieldOfView,
  overlap = 0.15,
): FramePlan {
  const cleanCenter: Sky = [wrapDegrees(center[0]), center[1]];
  const cleanOverlap = clampOverlap(overlap);
  if (
    sizeArcmin === null ||
    !Number.isFinite(sizeArcmin[0]) ||
    !Number.isFinite(sizeArcmin[1]) ||
    sizeArcmin[0] <= 0 ||
    sizeArcmin[1] < 0
  ) {
    return { center: cleanCenter, rotation: 0, columns: 1, rows: 1, overlap: cleanOverlap };
  }

  const majorDeg = (Math.max(sizeArcmin[0], sizeArcmin[1]) / 60) * 1.2;
  const minorDeg = (Math.min(sizeArcmin[0], sizeArcmin[1]) / 60) * 1.2;
  const fw = safeSize(field.width);
  const fh = safeSize(field.height);
  const step = 1 - cleanOverlap;

  if (angle !== null && Number.isFinite(angle)) {
    const theta = angle * DEG;
    const a = majorDeg / 2;
    const b = minorDeg / 2;
    const bboxW = 2 * Math.hypot(a * Math.sin(theta), b * Math.cos(theta));
    const bboxH = 2 * Math.hypot(a * Math.cos(theta), b * Math.sin(theta));

    const bestZero = pickBestPlan(bboxW, bboxH, 0, false, fw, fh, step);
    const bestAligned = pickBestPlan(minorDeg, majorDeg, angle, true, fw, fh, step);

    if (bestAligned !== null && (bestZero === null || bestAligned.count < bestZero.count)) {
      return {
        center: cleanCenter,
        rotation: bestAligned.rotation,
        columns: bestAligned.columns,
        rows: bestAligned.rows,
        overlap: cleanOverlap,
      };
    }
    if (bestZero !== null) {
      return {
        center: cleanCenter,
        rotation: 0,
        columns: bestZero.columns,
        rows: bestZero.rows,
        overlap: cleanOverlap,
      };
    }
  } else {
    const best = pickBestPlan(minorDeg, majorDeg, 0, true, fw, fh, step);
    if (best !== null) {
      return {
        center: cleanCenter,
        rotation: 0,
        columns: best.columns,
        rows: best.rows,
        overlap: cleanOverlap,
      };
    }
  }

  return {
    center: cleanCenter,
    rotation: 0,
    columns: SUGGEST_MAX_PANELS,
    rows: SUGGEST_MAX_PANELS,
    overlap: cleanOverlap,
  };
}

/** `20h 58m 47s`, gerundet auf Sekunden, nie `60s`. */
export function formatRa(ra: number): string {
  const wrapped = wrapDegrees(Number.isFinite(ra) ? ra : 0);
  const totalSec = Math.round(wrapped * 240) % 86_400;
  const hours = Math.floor(totalSec / 3600);
  const minutes = Math.floor((totalSec % 3600) / 60);
  const seconds = totalSec % 60;
  return `${hours}h ${pad2(minutes)}m ${pad2(seconds)}s`;
}

/** `+44° 19′ 48″`, gerundet auf Bogensekunden, Minus als `−`. */
export function formatDec(dec: number): string {
  const clean = Number.isFinite(dec) ? Math.max(-90, Math.min(90, dec)) : 0;
  const totalArcsec = Math.round(Math.abs(clean) * 3600);
  const sign = clean < 0 && totalArcsec > 0 ? MINUS : "+";
  const degrees = Math.floor(totalArcsec / 3600);
  const minutes = Math.floor((totalArcsec % 3600) / 60);
  const seconds = totalArcsec % 60;
  return `${sign}${degrees}${DEGREE} ${pad2(minutes)}${PRIME} ${pad2(seconds)}${DOUBLE_PRIME}`;
}

function parseDecimal(raw: string): number {
  return Number(raw.replace(",", "."));
}

function sexagesimalRa(hours: number, minutes: number, seconds: number): number | null {
  if (!Number.isFinite(hours) || !Number.isFinite(minutes) || !Number.isFinite(seconds)) return null;
  if (hours < 0 || hours >= 24 || minutes < 0 || minutes >= 60 || seconds < 0 || seconds >= 60) return null;
  const deg = (hours + minutes / 60 + seconds / 3600) * 15;
  if (!Number.isFinite(deg) || deg < 0 || deg > 360) return null;
  return wrapDegrees(deg);
}

function sexagesimalDec(negative: boolean, degrees: number, minutes: number, seconds: number): number | null {
  if (!Number.isFinite(degrees) || !Number.isFinite(minutes) || !Number.isFinite(seconds)) return null;
  if (degrees < 0 || degrees > 90 || minutes < 0 || minutes >= 60 || seconds < 0 || seconds >= 60) return null;
  const abs = degrees + minutes / 60 + seconds / 3600;
  if (!Number.isFinite(abs) || abs > 90) return null;
  if (abs === 0) return 0;
  return negative ? -abs : abs;
}

function finishSky(ra: number | null, dec: number | null): Sky | null {
  if (ra === null || dec === null) return null;
  return [ra, dec];
}

function finishDecimal(ra: number, dec: number): Sky | null {
  if (!Number.isFinite(ra) || !Number.isFinite(dec)) return null;
  if (ra < 0 || ra >= 360 || dec < -90 || dec > 90) return null;
  return [wrapDegrees(ra), dec === 0 ? 0 : dec];
}

function parseSpaceRaTokens(tokens: readonly string[]): number | null {
  if (tokens.length === 3) {
    const h = tokens[0];
    const m = tokens[1];
    const s = tokens[2];
    if (h === undefined || m === undefined || s === undefined) return null;
    if (!INT_RE.test(h) || !INT_RE.test(m) || !NONNEG_NUM_RE.test(s)) return null;
    return sexagesimalRa(Number(h), Number(m), parseDecimal(s));
  }
  if (tokens.length === 2) {
    const h = tokens[0];
    const m = tokens[1];
    if (h === undefined || m === undefined) return null;
    if (!INT_RE.test(h) || !NONNEG_NUM_RE.test(m)) return null;
    return sexagesimalRa(Number(h), parseDecimal(m), 0);
  }
  return null;
}

function parseSpaceDecTokens(tokens: readonly string[]): number | null {
  if (tokens.length === 3) {
    const dRaw = tokens[0];
    const m = tokens[1];
    const s = tokens[2];
    if (dRaw === undefined || m === undefined || s === undefined) return null;
    const dm = SIGNED_INT_RE.exec(dRaw);
    if (dm === null || dm[2] === undefined || !INT_RE.test(m) || !NONNEG_NUM_RE.test(s)) return null;
    return sexagesimalDec(dm[1] === "-", Number(dm[2]), Number(m), parseDecimal(s));
  }
  if (tokens.length === 2) {
    const dRaw = tokens[0];
    const m = tokens[1];
    if (dRaw === undefined || m === undefined) return null;
    const dm = SIGNED_INT_RE.exec(dRaw);
    if (dm === null || dm[2] === undefined || !NONNEG_NUM_RE.test(m)) return null;
    return sexagesimalDec(dm[1] === "-", Number(dm[2]), parseDecimal(m), 0);
  }
  return null;
}

function parseSpaceSexagesimal(normalized: string): Sky | null {
  // Expliziter Trenner zwischen RA und Dec (`;` oder `,` vor Leerzeichen/Vorzeichen).
  const splitIdx = normalized.indexOf(";");
  if (splitIdx !== -1) {
    if (normalized.indexOf(";", splitIdx + 1) !== -1) return null;
    const left = normalized.slice(0, splitIdx).trim();
    const right = normalized.slice(splitIdx + 1).trim();
    if (left.length === 0 || right.length === 0) return null;
    return finishSky(parseSpaceRaTokens(left.split(/\s+/)), parseSpaceDecTokens(right.split(/\s+/)));
  }

  const commaSep = /\s*,\s+|,(?=[+-])/.exec(normalized);
  if (commaSep !== null) {
    const left = normalized.slice(0, commaSep.index).trim();
    const right = normalized.slice(commaSep.index + commaSep[0].length).trim();
    if (left.length > 0 && right.length > 0 && !/\s*,\s+|,(?=[+-])/.test(right)) {
      const ra = parseSpaceRaTokens(left.split(/\s+/));
      const dec = parseSpaceDecTokens(right.split(/\s+/));
      if (ra !== null && dec !== null) return [ra, dec];
    }
  }

  const tokens = normalized.split(/\s+/);
  if (tokens.length === 6) {
    return finishSky(parseSpaceRaTokens(tokens.slice(0, 3)), parseSpaceDecTokens(tokens.slice(3)));
  }
  if (tokens.length === 4) {
    return finishSky(parseSpaceRaTokens(tokens.slice(0, 2)), parseSpaceDecTokens(tokens.slice(2)));
  }
  if (tokens.length === 5) {
    const t2 = tokens[2];
    const t3 = tokens[3];
    if (t3 !== undefined && (t3.startsWith("+") || t3.startsWith("-"))) {
      return finishSky(parseSpaceRaTokens(tokens.slice(0, 3)), parseSpaceDecTokens(tokens.slice(3)));
    }
    if (t2 !== undefined && (t2.startsWith("+") || t2.startsWith("-"))) {
      return finishSky(parseSpaceRaTokens(tokens.slice(0, 2)), parseSpaceDecTokens(tokens.slice(2)));
    }
  }
  return null;
}

/**
 * Liest eine eingetippte Position: `20h 58m 47s +44° 19' 48"`, `20:58:47 +44:19:48`, `20 58 47 +44 19 48` und
 * Dezimalgrad `314.6958 44.33` (auch mit Komma als Dezimalzeichen, dann mit Leerzeichen oder `;` dazwischen).
 * Sexagesimale Rektaszension immer in Stunden. Sonst `null`.
 */
export function parsePosition(text: string): Sky | null {
  const trimmed = text.trim();
  if (trimmed.length === 0) return null;
  const s = trimmed.replaceAll(MINUS, "-");

  // 1. Einheiten: 20h 58m 47s +44° 19′ 48″
  const unit = UNIT_POS_RE.exec(s);
  if (unit !== null) {
    let ra: number | null = null;
    if (unit[1] !== undefined && unit[2] !== undefined && unit[3] !== undefined) {
      ra = sexagesimalRa(Number(unit[1]), Number(unit[2]), parseDecimal(unit[3]));
    } else if (unit[4] !== undefined && unit[5] !== undefined) {
      ra = sexagesimalRa(Number(unit[4]), parseDecimal(unit[5]), 0);
    } else if (unit[6] !== undefined) {
      ra = sexagesimalRa(parseDecimal(unit[6]), 0, 0);
    }

    const neg = unit[7] === "-";
    let dec: number | null = null;
    if (unit[8] !== undefined && unit[9] !== undefined && unit[10] !== undefined) {
      dec = sexagesimalDec(neg, Number(unit[8]), Number(unit[9]), parseDecimal(unit[10]));
    } else if (unit[11] !== undefined && unit[12] !== undefined) {
      dec = sexagesimalDec(neg, Number(unit[11]), parseDecimal(unit[12]), 0);
    } else if (unit[13] !== undefined) {
      dec = sexagesimalDec(neg, parseDecimal(unit[13]), 0, 0);
    }
    return finishSky(ra, dec);
  }

  // 2. Doppelpunkte: 20:58:47 +44:19:48
  const colon = COLON_POS_RE.exec(s);
  if (colon !== null) {
    let ra: number | null = null;
    if (colon[1] !== undefined && colon[2] !== undefined && colon[3] !== undefined) {
      ra = sexagesimalRa(Number(colon[1]), Number(colon[2]), parseDecimal(colon[3]));
    } else if (colon[4] !== undefined && colon[5] !== undefined) {
      ra = sexagesimalRa(Number(colon[4]), parseDecimal(colon[5]), 0);
    }

    const neg = colon[6] === "-";
    let dec: number | null = null;
    if (colon[7] !== undefined && colon[8] !== undefined && colon[9] !== undefined) {
      dec = sexagesimalDec(neg, Number(colon[7]), Number(colon[8]), parseDecimal(colon[9]));
    } else if (colon[10] !== undefined && colon[11] !== undefined) {
      dec = sexagesimalDec(neg, Number(colon[10]), parseDecimal(colon[11]), 0);
    }
    return finishSky(ra, dec);
  }

  // 3. Dezimalgrad: 314.6958 44.33 / 314,6958; 44,33 / 314.6958, 44.33
  const decSpace = DECIMAL_SPACE_OR_SEMI_RE.exec(s);
  if (decSpace !== null && decSpace[1] !== undefined && decSpace[2] !== undefined) {
    return finishDecimal(parseDecimal(decSpace[1]), parseDecimal(decSpace[2]));
  }

  const decComma = DECIMAL_COMMA_RE.exec(s);
  if (decComma !== null && decComma[1] !== undefined && decComma[2] !== undefined && decComma[3] !== undefined) {
    const raStr = decComma[1];
    const sep = decComma[2];
    const decStr = decComma[3];
    // Ein einzelnes Komma zwischen zwei Ganzzahlen ohne Leerzeichen oder Vorzeichen ist eine Dezimalzahl.
    const unambiguous =
      /\s/.test(sep) ||
      decStr.startsWith("+") ||
      decStr.startsWith("-") ||
      raStr.includes(".") ||
      decStr.includes(".");
    if (unambiguous) {
      return finishDecimal(Number(raStr), Number(decStr));
    }
    return null;
  }

  // 4. Leerzeichen-Sexagesimal: 20 58 47 +44 19 48
  return parseSpaceSexagesimal(s);
}
