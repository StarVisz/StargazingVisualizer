// Umrechnung zwischen Bildpunkten und Himmelskoordinaten (TAN und TAN-SIP).
//
// Nachbau von crates/astro-sky/src/wcs.rs. Beide Fassungen müssen auf 1e-6 Pixel übereinstimmen
// (Prüfwerte in wcs-testwerte.json, erzeugt von crates/astro-sky/examples/wcs_testwerte.rs).
//
// Zwei Pixelsysteme kommen vor:
// - FITS-Pixel: Mitte des ersten gespeicherten Pixels ist (1, 1), Zeilen in Dateireihenfolge.
// - Bildpunkte: (0, 0) ist die obere linke Ecke des Bildes, wie es am Bildschirm steht.

/** Koeffizient `[p, q, wert]` für `u^p * v^q`. */
export type SipTerm = [number, number, number];

export interface Sip {
  a: SipTerm[];
  b: SipTerm[];
}

/** Genau so, wie Rust `astro_sky::Wcs` als JSON ausgibt (deshalb `top_down` mit Unterstrich). */
export interface Wcs {
  width: number;
  height: number;
  /** Referenzpunkt am Himmel (RA, Dec) in Grad. */
  crval: [number, number];
  /** Referenzpunkt in FITS-Pixeln. */
  crpix: [number, number];
  /** Grad je Pixel, `[[xi/x, xi/y], [eta/x, eta/y]]`. */
  cd: [[number, number], [number, number]];
  sip: Sip | null;
  /** `true`, wenn die erste gespeicherte Zeile oben liegt. */
  top_down: boolean;
}

/** Himmelsposition in Grad, RA in 0..360. */
export type Sky = [ra: number, dec: number];
/** Punkt in Pixeln. */
export type Point = [x: number, y: number];

const DEG = Math.PI / 180;
/** Kleinste positive normalisierte IEEE-754-f64-Zahl (entspricht Rusts `f64::MIN_POSITIVE`). */
const MIN_NORMAL = 2 ** -1022;

// Wiederverwendete Zwischenspeicher gegen unnötige Objekt-Allokationen in engen Schleifen.
const polyA = { value: 0, byU: 0, byV: 0 };
const polyB = { value: 0, byU: 0, byV: 0 };
let scratchX = 0;
let scratchY = 0;

function isNormal(value: number): boolean {
  return Number.isFinite(value) && Math.abs(value) >= MIN_NORMAL;
}

/** Ganzzahlige Potenz per wiederholter Multiplikation, passend zu Rusts `f64::powi`. */
function powi(base: number, exp: number): number {
  const recip = exp < 0;
  let b = recip ? -exp : exp;
  let a = base;
  let r = 1;
  while (b > 0) {
    if ((b & 1) !== 0) r *= a;
    b >>>= 1;
    if (b === 0) break;
    a *= a;
  }
  return recip ? 1 / r : r;
}

function determinant(wcs: Wcs): number {
  return wcs.cd[0][0] * wcs.cd[1][1] - wcs.cd[0][1] * wcs.cd[1][0];
}

function polynomialValue(terms: readonly SipTerm[], u: number, v: number): number {
  let value = 0;
  for (const term of terms) {
    value += term[2] * powi(u, term[0]) * powi(v, term[1]);
  }
  return value;
}

function evalPolynomial(
  terms: readonly SipTerm[],
  u: number,
  v: number,
  out: { value: number; byU: number; byV: number },
): void {
  let value = 0;
  let byU = 0;
  let byV = 0;
  for (const term of terms) {
    const p = term[0];
    const q = term[1];
    const c = term[2];
    const up = powi(u, p);
    const vq = powi(v, q);
    value += c * up * vq;
    if (p > 0) {
      byU += c * p * powi(u, p - 1) * vq;
    }
    if (q > 0) {
      byV += c * q * up * powi(v, q - 1);
    }
  }
  out.value = value;
  out.byU = byU;
  out.byV = byV;
}

/** Bringt einen Winkel nach 0..360; fängt winzige negative Werte ab, die auf 360 runden würden. */
function wrapDegrees(angle: number): number {
  const rem = angle % 360;
  const wrapped = rem < 0 ? rem + 360 : rem;
  return wrapped >= 360 || wrapped === 0 ? 0 : wrapped;
}

function flip(wcs: Wcs, row: number): number {
  return wcs.top_down ? row + 0.5 : wcs.height + 0.5 - row;
}

/**
 * Kehrt die Verzeichnung mit dem Newton-Verfahren um und legt das Ergebnis in `scratchX`/`scratchY` ab.
 * Liefert `false` weit außerhalb des Bildes und ohne Lösung (dann greift die lineare Näherung).
 */
function undoSip(wcs: Wcs, sip: Sip, targetU: number, targetV: number): boolean {
  // Gemessen ab der Bildmitte, nicht ab CRPIX: Bei Ausschnitten kann der Referenzpunkt weit weg liegen.
  const middleU = (wcs.width + 1) / 2 - wcs.crpix[0];
  const middleV = (wcs.height + 1) / 2 - wcs.crpix[1];
  const limit = 1.5 * Math.max(wcs.width, wcs.height);
  if (Math.abs(targetU - middleU) > limit || Math.abs(targetV - middleV) > limit) {
    return false;
  }
  let u = targetU;
  let v = targetV;
  for (let i = 0; i < 30; i++) {
    evalPolynomial(sip.a, u, v, polyA);
    evalPolynomial(sip.b, u, v, polyB);
    const du = u + polyA.value - targetU;
    const dv = v + polyB.value - targetV;
    const det = (1 + polyA.byU) * (1 + polyB.byV) - polyA.byV * polyB.byU;
    // Dreht sich das Vorzeichen um, faltet sich das Polynom: Das ist nicht mehr das Bild.
    if (Number.isNaN(det) || det <= 0) {
      return false;
    }
    const stepU = ((1 + polyB.byV) * du - polyA.byV * dv) / det;
    const stepV = ((1 + polyA.byU) * dv - polyB.byU * du) / det;
    u -= stepU;
    v -= stepV;
    if (Math.abs(stepU) + Math.abs(stepV) < 1e-9) {
      scratchX = u;
      scratchY = v;
      return true;
    }
  }
  return false;
}

/** Rechnet (RA, Dec) in FITS-Pixel um und schreibt das Ergebnis in `scratchX`/`scratchY`. */
function skyToPixelScratch(wcs: Wcs, ra: number, dec: number): boolean {
  const dec0 = wcs.crval[1] * DEG;
  const sin0 = Math.sin(dec0);
  const cos0 = Math.cos(dec0);
  const decRad = dec * DEG;
  const sinD = Math.sin(decRad);
  const cosD = Math.cos(decRad);
  const dRa = (ra - wcs.crval[0]) * DEG;
  const sinR = Math.sin(dRa);
  const cosR = Math.cos(dRa);
  const cosC = sin0 * sinD + cos0 * cosD * cosR;
  if (!(cosC > 0.1736)) {
    return false;
  }
  const xi = ((cosD * sinR) / cosC) / DEG;
  const eta = ((cos0 * sinD - sin0 * cosD * cosR) / cosC) / DEG;
  const det = determinant(wcs);
  if (!isNormal(det)) {
    return false;
  }
  const linearU = (wcs.cd[1][1] * xi - wcs.cd[0][1] * eta) / det;
  const linearV = (wcs.cd[0][0] * eta - wcs.cd[1][0] * xi) / det;
  let u = linearU;
  let v = linearV;
  if (wcs.sip !== null && undoSip(wcs, wcs.sip, linearU, linearV)) {
    u = scratchX;
    v = scratchY;
  }
  scratchX = u + wcs.crpix[0];
  scratchY = v + wcs.crpix[1];
  return true;
}

function scaleTerms(terms: readonly SipTerm[], own: number, sx: number, sy: number): SipTerm[] {
  const scaled: SipTerm[] = [];
  for (const term of terms) {
    const p = term[0];
    const q = term[1];
    const c = term[2];
    scaled.push([p, q, (c * own) / (powi(sx, p) * powi(sy, q))]);
  }
  return scaled;
}

/** FITS-Pixel nach (RA, Dec). */
export function pixelToSky(wcs: Wcs, x: number, y: number): Sky {
  let u = x - wcs.crpix[0];
  let v = y - wcs.crpix[1];
  if (wcs.sip !== null) {
    const du = polynomialValue(wcs.sip.a, u, v);
    const dv = polynomialValue(wcs.sip.b, u, v);
    u += du;
    v += dv;
  }
  const xi = (wcs.cd[0][0] * u + wcs.cd[0][1] * v) * DEG;
  const eta = (wcs.cd[1][0] * u + wcs.cd[1][1] * v) * DEG;
  const dec0 = wcs.crval[1] * DEG;
  const sin0 = Math.sin(dec0);
  const cos0 = Math.cos(dec0);
  const denominator = cos0 - eta * sin0;
  const ra = wcs.crval[0] + Math.atan2(xi, denominator) / DEG;
  const dec = Math.atan2(sin0 + eta * cos0, Math.hypot(xi, denominator)) / DEG;
  return [wrapDegrees(ra), dec];
}

/** (RA, Dec) nach FITS-Pixel. `null` auf der abgewandten Himmelsseite (ab 80° Abstand vom Referenzpunkt). */
export function skyToPixel(wcs: Wcs, ra: number, dec: number): Point | null {
  if (!skyToPixelScratch(wcs, ra, dec)) {
    return null;
  }
  return [scratchX, scratchY];
}

/** Bildpunkt (0, 0 = obere linke Ecke) nach (RA, Dec). */
export function imageToSky(wcs: Wcs, column: number, row: number): Sky {
  return pixelToSky(wcs, column + 0.5, flip(wcs, row));
}

/** (RA, Dec) nach Bildpunkt (0, 0 = obere linke Ecke). */
export function skyToImage(wcs: Wcs, ra: number, dec: number): Point | null {
  if (!skyToPixelScratch(wcs, ra, dec)) {
    return null;
  }
  const row = wcs.top_down ? scratchY - 0.5 : wcs.height + 0.5 - scratchY;
  return [scratchX - 0.5, row];
}

/** Himmelsposition der Bildmitte. */
export function center(wcs: Wcs): Sky {
  return imageToSky(wcs, wcs.width / 2, wcs.height / 2);
}

/** Bogensekunden je Pixel (geometrisches Mittel beider Achsen). */
export function scaleArcsec(wcs: Wcs): number {
  return Math.sqrt(Math.abs(determinant(wcs))) * 3600;
}

/** Breite und Höhe des Bildfelds in Grad. */
export function fieldDeg(wcs: Wcs): [number, number] {
  return [
    wcs.width * Math.hypot(wcs.cd[0][0], wcs.cd[1][0]),
    wcs.height * Math.hypot(wcs.cd[0][1], wcs.cd[1][1]),
  ];
}

/** Winkel zwischen Bildoberkante und Himmelsnorden in Grad (-180..180), positiv gegen den Uhrzeigersinn. */
export function northAngleDeg(wcs: Wcs): number {
  const cx = wcs.width / 2;
  const cy = wcs.height / 2;
  const [ra, dec] = center(wcs);
  const step = dec < 89 ? 0.01 : -0.01;
  const point = skyToImage(wcs, ra, dec + step);
  if (point === null) {
    return 0;
  }
  const sign = Math.sign(step);
  const dx = (point[0] - cx) * sign;
  const dy = (point[1] - cy) * sign;
  return Math.atan2(-dx, -dy) / DEG;
}

/** `true`, wenn Ost und West gegenüber dem Anblick am Himmel vertauscht sind. */
export function mirrored(wcs: Wcs): boolean {
  return (determinant(wcs) > 0) !== wcs.top_down;
}

/** Umriss am Himmel ab der oberen linken Ecke im Uhrzeigersinn am Bildschirm, `perSide` Punkte je Kante. */
export function footprint(wcs: Wcs, perSide: number): Sky[] {
  const n = Number.isFinite(perSide) ? Math.max(1, Math.trunc(perSide)) : 1;
  const w = wcs.width;
  const h = wcs.height;
  const edges: readonly [number, number, number, number][] = [
    [0, 0, w, 0],
    [w, 0, w, h],
    [w, h, 0, h],
    [0, h, 0, 0],
  ];
  const points: Sky[] = [];
  for (const edge of edges) {
    const x0 = edge[0];
    const y0 = edge[1];
    const dx = edge[2] - x0;
    const dy = edge[3] - y0;
    for (let i = 0; i < n; i++) {
      const t = i / n;
      points.push(imageToSky(wcs, x0 + dx * t, y0 + dy * t));
    }
  }
  return points;
}

/** Liegt die Himmelsposition im Bild? */
export function contains(wcs: Wcs, ra: number, dec: number): boolean {
  if (!skyToPixelScratch(wcs, ra, dec)) {
    return false;
  }
  const x = scratchX - 0.5;
  const y = wcs.top_down ? scratchY - 0.5 : wcs.height + 0.5 - scratchY;
  return x >= 0 && y >= 0 && x <= wcs.width && y <= wcs.height;
}

/** Lösung für dasselbe Bild in anderer Größe (z. B. eine Verkleinerungsstufe). */
export function resized(wcs: Wcs, width: number, height: number): Wcs {
  const sx = Math.max(width, 1) / Math.max(wcs.width, 1);
  const sy = Math.max(height, 1) / Math.max(wcs.height, 1);
  return {
    width,
    height,
    crval: [wcs.crval[0], wcs.crval[1]],
    crpix: [(wcs.crpix[0] - 0.5) * sx + 0.5, (wcs.crpix[1] - 0.5) * sy + 0.5],
    cd: [
      [wcs.cd[0][0] / sx, wcs.cd[0][1] / sy],
      [wcs.cd[1][0] / sx, wcs.cd[1][1] / sy],
    ],
    sip:
      wcs.sip === null
        ? null
        : {
            a: scaleTerms(wcs.sip.a, sx, sx, sy),
            b: scaleTerms(wcs.sip.b, sy, sx, sy),
          },
    top_down: wcs.top_down,
  };
}

/** Winkelabstand zweier Himmelspositionen in Grad. */
export function separationDeg(a: Sky, b: Sky): number {
  const d1 = a[1] * DEG;
  const d2 = b[1] * DEG;
  const sinDd = Math.sin((d2 - d1) / 2);
  const sinDr = Math.sin(((b[0] - a[0]) * DEG) / 2);
  const h = sinDd * sinDd + Math.cos(d1) * Math.cos(d2) * sinDr * sinDr;
  const root = Math.sqrt(h);
  const clamped = root < 0 ? 0 : root > 1 ? 1 : root;
  return (2 * Math.asin(clamped)) / DEG;
}
