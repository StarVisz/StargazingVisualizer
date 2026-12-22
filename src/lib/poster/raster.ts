// Raster des Jahresposters: Mosaik mit großem Titelbild, Reihen ohne Namen und Seiten der Serie. Reine Rechnung.

import type { Rect } from "../himmelsraster";

export interface Mosaic {
  /** Fläche des Titelbilds, `null` ohne Titelbild */
  hero: Rect | null;
  /** Kacheln in Lesereihenfolge: Zeile für Zeile von oben, darin von links */
  tiles: Rect[];
}

/** Gewünschtes Seitenverhältnis einer Kachel (Breite durch Höhe): Die Fotos sind hochkant. */
export const TILE_ASPECT = 0.8;

const MAX_COLS = 14;
const MAX_ROWS = 18;
const TARGET_HERO_SHARE = 0.3;
const SMALL_COUNT_MAX_SHARE = 0.75;
const SMALL_COUNT_LIMIT = 8;

interface MosaicCandidate {
  cols: number;
  rows: number;
  a: number;
  b: number;
  hx: number;
  hy: number;
  e: number;
  cellW: number;
  cellH: number;
  score: number;
}

function clamp(value: number, low: number, high: number): number {
  return value < low ? low : value > high ? high : value;
}

/** Mittlere Abweichung der tatsächlichen Kachel-Seitenverhältnisse von `TILE_ASPECT`. */
function tileAspectError(
  count: number,
  cols: number,
  e: number,
  areaWidth: number,
  gap: number,
  cellW: number,
  cellH: number,
): number {
  const regularErr = Math.abs(Math.log(cellW / cellH / TILE_ASPECT));
  if (e === 0) return regularErr;
  const lastCount = cols - e;
  const lastW = (areaWidth - (lastCount - 1) * gap) / lastCount;
  const lastErr = Math.abs(Math.log(lastW / cellH / TILE_ASPECT));
  const regularCount = count - lastCount;
  return (regularCount * regularErr + lastCount * lastErr) / count;
}

/**
 * Mosaik aus gleich großen Zellen mit einem Titelbild, das mehrere Zellen belegt. Die Fläche ist immer ganz gefüllt:
 * Bleiben Zellen übrig, werden die Kacheln der untersten Zeile breiter (alle gleich breit).
 *
 * `count` zählt die Kacheln ohne Titelbild, `heroAspect` ist Breite durch Höhe des Titelfotos, `null` ohne Titelbild.
 */
export function planMosaic(count: number, area: Rect, gap: number, heroAspect: number | null): Mosaic {
  const n = Number.isFinite(count) ? Math.max(0, Math.floor(count)) : 0;
  const g = Number.isFinite(gap) ? Math.max(0, gap) : 0;
  const validArea =
    Number.isFinite(area.x) &&
    Number.isFinite(area.y) &&
    Number.isFinite(area.width) &&
    Number.isFinite(area.height) &&
    area.width > 0 &&
    area.height > 0;
  if (!validArea) return { hero: null, tiles: [] };

  const targetHeroAspect =
    heroAspect !== null && Number.isFinite(heroAspect) && heroAspect > 0 ? heroAspect : null;
  if (n === 0) {
    return targetHeroAspect !== null
      ? { hero: { x: area.x, y: area.y, width: area.width, height: area.height }, tiles: [] }
      : { hero: null, tiles: [] };
  }

  const totalArea = area.width * area.height;
  const minHeroSide = n >= 4 ? 2 : 1;
  let best: MosaicCandidate | null = null;

  for (let cols = 1; cols <= MAX_COLS; cols++) {
    const cellW = (area.width - (cols - 1) * g) / cols;
    if (cellW <= 0) break;

    for (let rows = 1; rows <= MAX_ROWS; rows++) {
      const cellH = (area.height - (rows - 1) * g) / rows;
      if (cellH <= 0) break;

      if (targetHeroAspect === null) {
        const e = cols * rows - n;
        if (e < 0 || e >= cols) continue;
        // Bei einer einzigen Zeile entspräche `e > 0` genau `cols = n` mit überflüssigen leeren Spalten.
        if (e > 0 && rows === 1) continue;

        const cellErr = tileAspectError(n, cols, e, area.width, g, cellW, cellH);
        const remainderErr = e === 0 ? 0 : 0.25 + e / cols;
        const score = 1.6 * cellErr + 0.6 * remainderErr;

        if (best === null || score < best.score) {
          best = { cols, rows, a: 0, b: 0, hx: 0, hy: 0, e, cellW, cellH, score };
        }
        continue;
      }

      const maxHeroCells = cols * rows - n;
      if (maxHeroCells < minHeroSide * minHeroSide) continue;
      const minHeroCells = Math.max(minHeroSide * minHeroSide, maxHeroCells - (cols - 1));

      for (let a = minHeroSide; a <= cols; a++) {
        const bMin = Math.max(minHeroSide, Math.ceil(minHeroCells / a));
        const bMax = Math.min(rows, Math.floor(maxHeroCells / a));
        if (bMin > bMax) continue;

        const heroW = a * cellW + (a - 1) * g;
        const hx = (cols - a) % 2 === 0 ? (cols - a) / 2 : 0;
        const offX = (cols - a) % 2 !== 0 ? 1 : 0;

        for (let b = bMin; b <= bMax; b++) {
          const e = cols * rows - a * b - n;
          if (e < 0 || e >= cols) continue;

          const hy = (rows - b) % 2 === 0 ? (rows - b) / 2 : 0;
          if (e > 0 && hy + b >= rows) continue;

          const heroH = b * cellH + (b - 1) * g;
          const cellErr = tileAspectError(n, cols, e, area.width, g, cellW, cellH);
          const heroErr = Math.abs(Math.log(heroW / heroH / targetHeroAspect));
          const share = (heroW * heroH) / totalArea;
          const shareErr =
            n <= SMALL_COUNT_LIMIT
              ? share < TARGET_HERO_SHARE
                ? TARGET_HERO_SHARE - share
                : share <= SMALL_COUNT_MAX_SHARE
                  ? 0.15 * (share - TARGET_HERO_SHARE)
                  : 0.15 * (SMALL_COUNT_MAX_SHARE - TARGET_HERO_SHARE) + 2.0 * (share - SMALL_COUNT_MAX_SHARE)
              : Math.abs(share - TARGET_HERO_SHARE);
          const offCenter = offX + ((rows - b) % 2 !== 0 ? 1 : 0);
          const remainderErr = e === 0 ? 0 : 0.25 + e / cols;

          const score =
            1.6 * cellErr + 0.9 * heroErr + 2.2 * shareErr + 0.28 * offCenter + 0.6 * remainderErr;

          if (best === null || score < best.score) {
            best = { cols, rows, a, b, hx, hy, e, cellW, cellH, score };
          }
        }
      }
    }
  }

  if (best === null) return { hero: null, tiles: [] };

  const { cols, rows, a, b, hx, hy, e, cellW, cellH } = best;
  const hero: Rect | null =
    targetHeroAspect !== null
      ? {
          x: area.x + hx * (cellW + g),
          y: area.y + hy * (cellH + g),
          width: a * cellW + (a - 1) * g,
          height: b * cellH + (b - 1) * g,
        }
      : null;

  const tiles: Rect[] = [];
  const regularRows = e > 0 ? rows - 1 : rows;

  for (let r = 0; r < regularRows; r++) {
    const y = area.y + r * (cellH + g);
    for (let c = 0; c < cols; c++) {
      if (targetHeroAspect !== null && c >= hx && c < hx + a && r >= hy && r < hy + b) continue;
      tiles.push({
        x: area.x + c * (cellW + g),
        y,
        width: cellW,
        height: cellH,
      });
    }
  }

  if (e > 0) {
    const lastCount = cols - e;
    const lastW = (area.width - (lastCount - 1) * g) / lastCount;
    const y = area.y + (rows - 1) * (cellH + g);
    for (let i = 0; i < lastCount; i++) {
      tiles.push({
        x: area.x + i * (lastW + g),
        y,
        width: lastW,
        height: cellH,
      });
    }
  }

  return { hero, tiles };
}

/** Verteilt `count` Kacheln auf `rows` Zeilen, volle zuerst: 34 auf 5 gibt `[7, 7, 7, 7, 6]`. Nie leere Zeilen. */
export function spreadRows(count: number, rows: number): number[] {
  const n = Number.isFinite(count) ? Math.max(0, Math.floor(count)) : 0;
  const r = Number.isFinite(rows) ? Math.max(0, Math.floor(rows)) : 0;
  if (n === 0 || r === 0) return [];
  const used = Math.min(n, r);
  const base = Math.floor(n / used);
  const extra = n % used;
  const result: number[] = [];
  for (let i = 0; i < used; i++) {
    result.push(i < extra ? base + 1 : base);
  }
  return result;
}

/**
 * Reihen, die jede die ganze Breite füllen. Die Zeilenzahl kommt den Kacheln mit `aspect` am nächsten. Für das
 * Einzelbild ohne Namen und die Seiten der Serie.
 */
export function planRows(count: number, area: Rect, gap: number, aspect: number): Rect[] {
  const n = Number.isFinite(count) ? Math.max(0, Math.floor(count)) : 0;
  const g = Number.isFinite(gap) ? Math.max(0, gap) : 0;
  const validArea =
    Number.isFinite(area.x) &&
    Number.isFinite(area.y) &&
    Number.isFinite(area.width) &&
    Number.isFinite(area.height) &&
    area.width > 0 &&
    area.height > 0;
  if (n === 0 || !validArea) return [];

  const targetLog = Math.log(Number.isFinite(aspect) && aspect > 0 ? aspect : TILE_ASPECT);
  let bestCounts: number[] | null = null;
  let bestRowH = 0;
  let bestErr = Infinity;

  for (let rows = 1; rows <= n; rows++) {
    const rowH = (area.height - (rows - 1) * g) / rows;
    if (rowH <= 0) break;

    const counts = spreadRows(n, rows);
    let logSum = 0;
    let fits = true;
    for (const c of counts) {
      const tileW = (area.width - (c - 1) * g) / c;
      if (tileW <= 0) {
        fits = false;
        break;
      }
      logSum += c * Math.log(tileW / rowH);
    }
    if (!fits) continue;

    // Geometrisches Mittel der Seitenverhältnisse über alle Kacheln: exp(logSum / n).
    const err = Math.abs(logSum / n - targetLog);
    if (err < bestErr) {
      bestErr = err;
      bestCounts = counts;
      bestRowH = rowH;
    }
  }

  if (bestCounts === null) return [];

  const tiles: Rect[] = [];
  for (let r = 0; r < bestCounts.length; r++) {
    const c = bestCounts[r] ?? 0;
    if (c <= 0) continue;
    const y = area.y + r * (bestRowH + g);
    const tileW = (area.width - (c - 1) * g) / c;
    for (let i = 0; i < c; i++) {
      tiles.push({
        x: area.x + i * (tileW + g),
        y,
        width: tileW,
        height: bestRowH,
      });
    }
  }
  return tiles;
}

/** Objekte je Seite der Serie, möglichst gleichmäßig, höchstens `perPage`: 34 bei 9 gibt `[9, 9, 8, 8]`. */
export function seriesPages(count: number, perPage: number): number[] {
  const n = Number.isFinite(count) ? Math.max(0, Math.floor(count)) : 0;
  const limit = Number.isFinite(perPage) ? Math.max(0, Math.floor(perPage)) : 0;
  if (n === 0 || limit === 0) return [];
  return spreadRows(n, Math.ceil(n / limit));
}

/** Ausschnitt eines Fotos in einer Kachel, unabhängig von der geladenen Größe. */
export interface TileView {
  /** 1 = Foto füllt die Kachel gerade */
  zoom: number;
  /** Mitte des Ausschnitts, Anteil an Breite und Höhe des Fotos (0 bis 1) */
  x: number;
  y: number;
}

export const MAX_TILE_ZOOM = 5;
export const SPOT_SHARE = 0.62;

/** Größter Ausschnitt im Verhältnis `tileAspect`, der bei Zoom 1 ganz im Foto liegt (`cover`). */
function coverSize(
  photo: { width: number; height: number },
  tileAspect: number,
): { width: number; height: number } | null {
  if (
    !Number.isFinite(photo.width) ||
    !Number.isFinite(photo.height) ||
    photo.width <= 0 ||
    photo.height <= 0 ||
    !Number.isFinite(tileAspect) ||
    tileAspect <= 0
  ) {
    return null;
  }
  if (photo.width / photo.height >= tileAspect) {
    return { width: Math.min(photo.width, photo.height * tileAspect), height: photo.height };
  }
  return { width: photo.width, height: Math.min(photo.height, photo.width / tileAspect) };
}

/**
 * Ausschnitt, der ein Objekt in die Mitte rückt und kleine Objekte heranholt.
 *
 * - `photo`: Breite und Höhe des Fotos in Pixeln, `tileAspect`: Breite durch Höhe der Kachel.
 * - `spot`: Mitte des Objekts und sein größter Durchmesser in Pixeln des Fotos. `null`: Bildmitte, Zoom 1.
 * - Der Durchmesser soll `SPOT_SHARE` der kürzeren Seite des Ausschnitts füllen. `size` 0 oder unbekannt: Zoom 1.
 * - Zoom in 1 bis `maxZoom` (höchstens `MAX_TILE_ZOOM`). Liegt die Mitte außerhalb des Fotos: Bildmitte, Zoom 1.
 * - Die Mitte wird so begrenzt, dass der Ausschnitt nie über den Rand des Fotos ragt.
 */
export function tileView(
  photo: { width: number; height: number },
  tileAspect: number,
  spot: { x: number; y: number; size: number } | null,
  maxZoom: number,
): TileView {
  const base = coverSize(photo, tileAspect);
  if (base === null || spot === null) return { zoom: 1, x: 0.5, y: 0.5 };

  if (
    !Number.isFinite(spot.x) ||
    !Number.isFinite(spot.y) ||
    spot.x < 0 ||
    spot.x > photo.width ||
    spot.y < 0 ||
    spot.y > photo.height
  ) {
    return { zoom: 1, x: 0.5, y: 0.5 };
  }

  const upperZoom = Number.isNaN(maxZoom) ? 1 : clamp(maxZoom, 1, MAX_TILE_ZOOM);
  const rawZoom =
    Number.isFinite(spot.size) && spot.size > 0
      ? (Math.min(base.width, base.height) * SPOT_SHARE) / spot.size
      : 1;
  const zoom = clamp(rawZoom, 1, upperZoom);

  return clampView({ zoom, x: spot.x / photo.width, y: spot.y / photo.height }, photo, tileAspect);
}

/** Begrenzt Zoom und Mitte auf erlaubte Werte (auch bei NaN), für Angaben des Nutzers und aus dem Speicher. */
export function clampView(view: TileView, photo: { width: number; height: number }, tileAspect: number): TileView {
  const base = coverSize(photo, tileAspect);
  if (base === null) return { zoom: 1, x: 0.5, y: 0.5 };

  const zoom = Number.isFinite(view.zoom) ? clamp(view.zoom, 1, MAX_TILE_ZOOM) : 1;
  const halfX = Math.min(0.5, base.width / zoom / (2 * photo.width));
  const halfY = Math.min(0.5, base.height / zoom / (2 * photo.height));
  const rawX = Number.isFinite(view.x) ? view.x : 0.5;
  const rawY = Number.isFinite(view.y) ? view.y : 0.5;

  return {
    zoom,
    x: clamp(rawX, halfX, 1 - halfX),
    y: clamp(rawY, halfY, 1 - halfY),
  };
}

/** Ausschnitt in Pixeln des Fotos, für `drawImage`. */
export function viewRect(view: TileView, photo: { width: number; height: number }, tileAspect: number): Rect {
  const base = coverSize(photo, tileAspect);
  if (base === null) {
    return {
      x: 0,
      y: 0,
      width: Number.isFinite(photo.width) && photo.width > 0 ? photo.width : 0,
      height: Number.isFinite(photo.height) && photo.height > 0 ? photo.height : 0,
    };
  }

  const safe = clampView(view, photo, tileAspect);
  const width = base.width / safe.zoom;
  const height = base.height / safe.zoom;
  const x = clamp(safe.x * photo.width - width / 2, 0, Math.max(0, photo.width - width));
  const y = clamp(safe.y * photo.height - height / 2, 0, Math.max(0, photo.height - height));
  return { x, y, width, height };
}

/**
 * Heller Fleck vor dunklem Grund (Jupiter, Mond, Sonne) in einem kleinen Vorschaubild. `pixels` sind RGBA-Werte wie aus
 * `getImageData`. Gesucht ist das Rechteck um alle Bildpunkte, die heller sind als die Mitte zwischen dunkelstem und
 * hellstem Zwanzigstel. Einzelne helle Punkte (Sterne, weniger als 4 Nachbarn gleicher Art im 3 × 3-Feld) zählen nicht.
 * Mitte und größere Seite des Rechtecks, `null` ohne erkennbaren Fleck oder wenn er mehr als 90 % beider Seiten füllt.
 */
export function brightSpot(pixels: Uint8ClampedArray, width: number, height: number): { x: number; y: number; size: number } | null {
  const w = Number.isFinite(width) ? Math.floor(width) : 0;
  const h = Number.isFinite(height) ? Math.floor(height) : 0;
  if (w <= 0 || h <= 0) return null;

  const n = w * h;
  if (pixels.length < n * 4) return null;

  const lum = new Uint8Array(n);
  const hist = new Int32Array(256);

  for (let i = 0; i < n; i++) {
    const off = i * 4;
    const r = pixels[off] ?? 0;
    const g = pixels[off + 1] ?? 0;
    const b = pixels[off + 2] ?? 0;
    const v = Math.round(0.299 * r + 0.587 * g + 0.114 * b);
    lum[i] = v;
    hist[v] = (hist[v] ?? 0) + 1;
  }

  // Mittelwert des dunkelsten und hellsten Zwanzigstels, damit auch kleine Planeten (< 5 % Fläche) erkannt werden.
  const k = Math.max(1, Math.round(n * 0.05));
  let rem = k;
  let lowSum = 0;
  for (let v = 0; v < 256 && rem > 0; v++) {
    const take = Math.min(rem, hist[v] ?? 0);
    lowSum += take * v;
    rem -= take;
  }

  rem = k;
  let highSum = 0;
  for (let v = 255; v >= 0 && rem > 0; v--) {
    const take = Math.min(rem, hist[v] ?? 0);
    highSum += take * v;
    rem -= take;
  }

  const lowMean = lowSum / k;
  const highMean = highSum / k;
  if (highMean - lowMean < 1) return null;

  const threshold = (lowMean + highMean) / 2;
  const bright = new Uint8Array(n);
  for (let i = 0; i < n; i++) {
    if ((lum[i] ?? 0) > threshold) bright[i] = 1;
  }

  let minX = w;
  let minY = h;
  let maxX = -1;
  let maxY = -1;

  for (let y = 0; y < h; y++) {
    const y0 = Math.max(0, y - 1);
    const y1 = Math.min(h - 1, y + 1);
    const rowOff = y * w;
    for (let x = 0; x < w; x++) {
      if (bright[rowOff + x] !== 1) continue;
      const x0 = Math.max(0, x - 1);
      const x1 = Math.min(w - 1, x + 1);
      // Das eigene helle Pixel liegt im 3 × 3-Fenster und wird abgezogen.
      let neighbors = -1;
      for (let ny = y0; ny <= y1; ny++) {
        const nRow = ny * w;
        for (let nx = x0; nx <= x1; nx++) {
          if (bright[nRow + nx] === 1) neighbors++;
        }
      }
      if (neighbors >= 4) {
        if (x < minX) minX = x;
        if (x > maxX) maxX = x;
        if (y < minY) minY = y;
        if (y > maxY) maxY = y;
      }
    }
  }

  if (maxX < minX || maxY < minY) return null;

  const boxW = maxX - minX + 1;
  const boxH = maxY - minY + 1;
  if (boxW > w * 0.9 && boxH > h * 0.9) return null;

  return {
    x: (minX + maxX + 1) / 2,
    y: (minY + maxY + 1) / 2,
    size: Math.max(boxW, boxH),
  };
}
