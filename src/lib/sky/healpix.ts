// HEALPix (nested) für die Himmelskacheln und die Zellen des Sternkatalogs.
//
// `faceToSky` und `skyToFace` sind nach `hpc2loc` und `loc2hpc` aus healpix_bare 1.0 geschrieben (BSD-3-Clause, Copyright
// (C) 1997-2019 Krzysztof M. Gorski, Eric Hivon, Martin Reinecke u. a., voller Wortlaut in ATTRIBUTIONS.md). Verfahren:
// Górski u. a. 2005, ApJ 622, 759.
//
// `x` läuft in einer Fläche von der Südecke nach Nordosten, `y` nach Nordwesten. Eine HiPS-Kachel zeigt `y` nach rechts
// und `x` nach unten, geprüft an einer echten DSS2-Kachel mit 46 Gaia-Sternen.

import { angleDeg, dot, unit, vectorOf, type Camera, type Vector } from "./camera";
import type { Sky } from "./wcs";

const DEG = Math.PI / 180;
/** Je Fläche: Ring der Südecke und Achtelkreis der Mitte (`jrll` und `jpll` in healpix_bare) */
const RING = [2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4];
const MERIDIAN = [1, 3, 5, 7, 0, 2, 4, 6, 1, 3, 5, 7];

export interface Cell {
  face: number;
  x: number;
  y: number;
}

/** Himmelsposition zu einem Punkt in einer der zwölf Flächen, `x` und `y` in 0..1 */
export function faceToSky(face: number, x: number, y: number): Sky {
  const ring = (RING[face] ?? 2) - x - y;
  const middle = MERIDIAN[face] ?? 0;
  // `z` ist der Sinus der Höhe, `s` ihr Kosinus. Nahe am Pol käme er aus `z` zu ungenau.
  let [z, s, eighths] = [0, 0, 0];
  if (ring < 1 || ring > 3) {
    const width = ring < 1 ? ring : 4 - ring;
    const cap = (width * width) / 3;
    z = ring < 1 ? 1 - cap : cap - 1;
    s = Math.sqrt(cap * (2 - cap));
    // Direkt am Pol ist jede Rektaszension richtig.
    eighths = width < 1e-12 ? 0 : middle + (x - y) / width;
  } else {
    z = ((2 - ring) * 2) / 3;
    s = Math.sqrt((1 + z) * (1 - z));
    eighths = middle + x - y;
  }
  return [(eighths * 45 + 360) % 360, Math.atan2(z, s) / DEG];
}

/** Fläche und Lage (0..1) zu einer Himmelsposition */
export function skyToFace(ra: number, dec: number): Cell {
  const z = Math.sin(dec * DEG);
  const quarters = (((ra % 360) + 360) % 360) / 90;
  if (Math.abs(z) <= 2 / 3) {
    // Am Gürtel zählen die auf- und absteigenden Kanten der Flächen.
    const ascending = 0.5 + quarters - z * 0.75;
    const descending = 0.5 + quarters + z * 0.75;
    const [up, down] = [Math.floor(ascending), Math.floor(descending)];
    const face = up === down ? (up % 4) + 4 : up < down ? up : down + 8;
    return { face, x: descending - down, y: 1 + up - ascending };
  }
  const quarter = Math.min(3, Math.floor(quarters));
  const along = quarters - quarter;
  const reach = Math.cos(dec * DEG) / Math.sqrt((1 + Math.abs(z)) / 3);
  // Rundung darf einen Punkt am Rand nicht aus seiner Fläche schieben.
  const [rise, fall] = [Math.min(1, along * reach), Math.min(1, (1 - along) * reach)];
  return z > 0 ? { face: quarter, x: 1 - fall, y: 1 - rise } : { face: quarter + 8, x: rise, y: fall };
}

/** Nummer der Zelle aus Fläche und ganzen Koordinaten */
export function encode(order: number, { face, x, y }: Cell): number {
  let index = 0;
  for (let bit = order - 1; bit >= 0; bit--) index = index * 4 + ((x >> bit) & 1) + 2 * ((y >> bit) & 1);
  return face * 4 ** order + index;
}

export function decode(order: number, pixel: number): Cell {
  const perFace = 4 ** order;
  const face = Math.floor(pixel / perFace);
  let rest = pixel - face * perFace;
  let [x, y] = [0, 0];
  for (let bit = 0; bit < order; bit++) {
    const digit = rest % 4;
    x += (digit & 1) << bit;
    y += (digit >> 1) << bit;
    rest = Math.floor(rest / 4);
  }
  return { face, x, y };
}

/** Punkt in einer Zelle, `u` und `v` in 0..1 entlang `x` und `y` */
export function cellPoint(order: number, { face, x, y }: Cell, u: number, v: number): Vector {
  const size = 2 ** order;
  return vectorOf(...faceToSky(face, (x + u) / size, (y + v) / size));
}

export interface Cap {
  center: Vector;
  /** Winkelabstand bis zur entferntesten Ecke in Grad */
  radius: number;
  corners: Vector[];
}

export function cellCap(order: number, cell: Cell): Cap {
  const corners = [cellPoint(order, cell, 0, 0), cellPoint(order, cell, 1, 0), cellPoint(order, cell, 1, 1), cellPoint(order, cell, 0, 1)];
  const center = unit(cellPoint(order, cell, 0.5, 0.5));
  return { center, radius: Math.max(...corners.map((corner) => angleDeg(center, corner))), corners };
}

/** Liegt die Zelle wenigstens teilweise im Bild? Im Zweifel ja. */
function inView(camera: Camera, { center, radius, corners }: Cap): boolean {
  if (angleDeg(center, camera.forward) > camera.reach + radius) return false;
  // Nah dran passt der Kreis um das Bild schlecht zum Rechteck: Dort entscheidet der Kasten am Bildschirm.
  if (camera.reach + radius > 60) return true;
  const { scale } = camera;
  const xs = corners.map((corner) => dot(corner, camera.right) * scale);
  const ys = corners.map((corner) => dot(corner, camera.top) * scale);
  const [left, right, bottom, top] = [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)];
  // Die Kanten sind gebogen, deshalb etwas Zugabe.
  const spare = 0.1 * Math.max(right - left, top - bottom);
  return right + spare > -camera.width / 2 && left - spare < camera.width / 2 && top + spare > -camera.height / 2 && bottom - spare < camera.height / 2;
}

/** Zellen einer Stufe, die im Bild liegen, die mittleren zuerst */
export function visibleCells(camera: Camera, order: number): number[] {
  const found: { pixel: number; distance: number }[] = [];
  const visit = (level: number, cell: Cell) => {
    const cap = cellCap(level, cell);
    if (!inView(camera, cap)) return;
    if (level === order) {
      found.push({ pixel: encode(order, cell), distance: angleDeg(cap.center, camera.forward) });
      return;
    }
    for (let child = 0; child < 4; child++) {
      visit(level + 1, { face: cell.face, x: cell.x * 2 + (child & 1), y: cell.y * 2 + (child >> 1) });
    }
  };
  for (let face = 0; face < 12; face++) visit(0, { face, x: 0, y: 0 });
  return found.sort((a, b) => a.distance - b.distance).map(({ pixel }) => pixel);
}

const TILE_PIXELS = 512;
/** DSS2 hat die Stufen 3 bis 9, Stufe 9 sind 0,8″ je Pixel. */
export const COARSEST_TILES = 3;
const FINEST_TILES = 9;

/** Gröbste Stufe, die am Bildschirm noch scharf ist. `pixelDeg`: Grad je Gerätepixel */
export function tileOrder(pixelDeg: number): number {
  const base = 58.63 / TILE_PIXELS;
  const order = Math.ceil(Math.log2(base / (pixelDeg * 1.25)));
  return Math.min(FINEST_TILES, Math.max(COARSEST_TILES, order));
}

export function tilePath(order: number, pixel: number): string {
  return `Norder${order}/Dir${Math.floor(pixel / 10_000) * 10_000}/Npix${pixel}.jpg`;
}
