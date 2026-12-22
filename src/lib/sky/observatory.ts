// Reine Rechnung für das Observatorium, ohne WebGL und ohne DOM, damit sie testbar bleibt.

import { contains, fieldDeg, separationDeg, type Sky, type Wcs } from "./wcs";

const DEG = Math.PI / 180;

/** 0 bei `from`, 1 bei `to`, dazwischen weich. `from` darf größer als `to` sein. */
function smoothstep(from: number, to: number, x: number): number {
  const t = Math.min(1, Math.max(0, (x - from) / (to - from)));
  return t * t * (3 - 2 * t);
}

/**
 * Deckkraft des DSS2-Fotohimmels über Milchstraße und Sternen: unsichtbar ab 40° Bildfeld, voll ab 20°. Weiter draußen
 * zeigt DSS2 Plattenränder und kaum Milchstraße, näher dran ist er die schärfste Quelle.
 */
export function dssOpacity(fovDeg: number): number {
  return smoothstep(40, 20, fovDeg);
}

/**
 * Deckkraft der goldenen Rahmen und Namen nach der Größe des Fotos am Bildschirm (CSS-Pixel): Kleine Fotos bleiben
 * so auffindbar, große gehen ohne Rahmen in den Himmel über.
 */
export function frameOpacity(screenSize: number): number {
  return smoothstep(520, 140, screenSize);
}

function vector([ra, dec]: Sky): [number, number, number] {
  const cosDec = Math.cos(dec * DEG);
  return [cosDec * Math.cos(ra * DEG), cosDec * Math.sin(ra * DEG), Math.sin(dec * DEG)];
}

function toSky(x: number, y: number, z: number): Sky {
  const ra = Math.atan2(y, x) / DEG;
  return [ra < 0 ? ra + 360 : ra, Math.atan2(z, Math.hypot(x, y)) / DEG];
}

/**
 * Punkte auf dem Großkreis von `a` nach `b`, beide eingeschlossen, höchstens `stepDeg` auseinander. Lange
 * Sternbildlinien lägen als gerade Linie zwischen den Endpunkten am Bildschirm sonst falsch.
 */
export function greatCircle(a: Sky, b: Sky, stepDeg: number): Sky[] {
  const distance = separationDeg(a, b);
  if (!Number.isFinite(distance) || !(stepDeg > 0) || distance <= stepDeg) return [a, b];
  const omega = distance * DEG;
  const sine = Math.sin(omega);
  if (sine < 1e-9) return [a, b];
  const [va, vb] = [vector(a), vector(b)];
  const steps = Math.ceil(distance / stepDeg);
  const points: Sky[] = [];
  for (let i = 0; i <= steps; i++) {
    const t = i / steps;
    const wa = Math.sin((1 - t) * omega) / sine;
    const wb = Math.sin(t * omega) / sine;
    points.push(toSky(wa * va[0] + wb * vb[0], wa * va[1] + wb * vb[1], wa * va[2] + wb * vb[2]));
  }
  return points;
}

export interface LevelInput {
  key: number;
  /** Liegt das Foto wenigstens teilweise im Bild? */
  visible: boolean;
  /** Größte Ausdehnung am Bildschirm in Gerätepixeln */
  screenSize: number;
  /** Größere Kantenlänge der kleinen Stufe in Pixeln */
  smallSize: number;
  /** Volle Auflösung schon geladen oder angefordert */
  full: boolean;
}

/**
 * Fotos, die volle Auflösung bekommen: sichtbar und so groß am Bildschirm, dass die kleine Stufe um mehr als 20 %
 * vergrößert würde. Höchstens `max` (die größten), denn jedes kostet bis zu 270 MB Grafikspeicher. Wer schon voll ist,
 * bleibt es bis unter 80 %, damit beim Zoomen nichts hin- und herspringt.
 */
export function chooseFull(inputs: readonly LevelInput[], max = 3): Set<number> {
  const wanted = inputs.filter((input) => input.visible && input.screenSize > (input.full ? 0.8 : 1.2) * input.smallSize);
  wanted.sort((a, b) => b.screenSize - a.screenSize || Number(b.full) - Number(a.full));
  return new Set(wanted.slice(0, max).map((input) => input.key));
}

/** Fotos, die die Himmelsposition enthalten, kleinstes Bildfeld zuerst: Das genaueste steht oben in der Auswahl. */
export function photosAt<T extends { wcs: Wcs }>(photos: readonly T[], ra: number, dec: number): T[] {
  const area = (photo: T) => {
    const [width, height] = fieldDeg(photo.wcs);
    return width * height;
  };
  return photos.filter((photo) => contains(photo.wcs, ra, dec)).toSorted((a, b) => area(a) - area(b));
}

export interface LabelRequest {
  key: number;
  text: string;
  /** Größe des Textes in CSS-Pixeln */
  width: number;
  height: number;
  /** Rahmen des Fotos am Bildschirm */
  box: { left: number; top: number; right: number; bottom: number };
}

export interface PlacedLabel {
  key: number;
  text: string;
  /** Linke obere Ecke des Textes */
  x: number;
  y: number;
}

/**
 * Setzt Namen unter, über, rechts oder links neben den Rahmen, je nachdem, wo Platz ist. Namen überlappen nie und
 * bleiben im Bild, wer keinen Platz findet, entfällt. Die Reihenfolge von `requests` ist die Wichtigkeit.
 */
export function placeLabels(requests: readonly LabelRequest[], viewWidth: number, viewHeight: number, gap = 6): PlacedLabel[] {
  const taken: { left: number; top: number; right: number; bottom: number }[] = [];
  const placed: PlacedLabel[] = [];
  const pad = 3;
  for (const { key, text, width, height, box } of requests) {
    const middleX = (box.left + box.right) / 2 - width / 2;
    const middleY = (box.top + box.bottom) / 2 - height / 2;
    const spots: [number, number][] = [
      [middleX, box.bottom + gap],
      [middleX, box.top - gap - height],
      [box.right + gap, middleY],
      [box.left - gap - width, middleY],
    ];
    for (const [x, y] of spots) {
      const area = { left: x - pad, top: y - pad, right: x + width + pad, bottom: y + height + pad };
      const inside = x >= 0 && y >= 0 && x + width <= viewWidth && y + height <= viewHeight;
      const free = taken.every(
        (other) => area.right <= other.left || area.left >= other.right || area.bottom <= other.top || area.top >= other.bottom,
      );
      if (inside && free) {
        taken.push(area);
        placed.push({ key, text, x, y });
        break;
      }
    }
  }
  return placed;
}

/** Vergleichsform für die Suche: klein, Umlaute ausgeschrieben, nur Buchstaben und Ziffern. */
export function searchForm(text: string): string {
  return text
    .toLowerCase()
    .replaceAll("ä", "ae")
    .replaceAll("ö", "oe")
    .replaceAll("ü", "ue")
    .replaceAll("ß", "ss")
    .normalize("NFKD")
    .replace(/[^a-z0-9]/g, "");
}

/** Rang eines Treffers: 0 gleich, 1 beginnt so, 2 enthält es (erst ab 3 Zeichen), `null` ohne Treffer. */
export function matchRank(fields: readonly (string | null | undefined)[], query: string): number | null {
  const wanted = searchForm(query);
  if (!wanted) return null;
  let best: number | null = null;
  for (const field of fields) {
    if (!field) continue;
    const form = searchForm(field);
    const rank = form === wanted ? 0 : form.startsWith(wanted) ? 1 : wanted.length >= 3 && form.includes(wanted) ? 2 : null;
    if (rank !== null && (best === null || rank < best)) best = rank;
  }
  return best;
}
