import { describe, expect, it } from "vitest";
import type { Rect } from "../himmelsraster";
import {
  brightSpot,
  clampView,
  MAX_TILE_ZOOM,
  planMosaic,
  planRows,
  seriesPages,
  SPOT_SHARE,
  spreadRows,
  TILE_ASPECT,
  tileView,
  viewRect,
  type Mosaic,
} from "./raster";

const EPS = 1e-6;

/** Prüft alle Geometrie-Regeln eines Mosaiks: keine Überschneidung, in der Fläche, exakte Lücken, Fläche voll gefüllt. */
function assertValidMosaic(mosaic: Mosaic, count: number, area: Rect, gap: number, heroAspect: number | null): void {
  if (count === 0 && heroAspect === null) {
    expect(mosaic.hero).toBeNull();
    expect(mosaic.tiles).toEqual([]);
    return;
  }

  if (count === 0 && heroAspect !== null) {
    expect(mosaic.tiles).toEqual([]);
    expect(mosaic.hero).not.toBeNull();
    if (mosaic.hero !== null) {
      expect(mosaic.hero.x).toBeCloseTo(area.x, 6);
      expect(mosaic.hero.y).toBeCloseTo(area.y, 6);
      expect(mosaic.hero.width).toBeCloseTo(area.width, 6);
      expect(mosaic.hero.height).toBeCloseTo(area.height, 6);
    }
    return;
  }

  expect(mosaic.tiles).toHaveLength(count);
  if (heroAspect === null) {
    expect(mosaic.hero).toBeNull();
  } else {
    expect(mosaic.hero).not.toBeNull();
  }

  // Verstöße sammeln und einmal prüfen: Ein `expect` je Kachelpaar dauert bei 1.300 Mosaiken Sekunden.
  const problems: string[] = [];
  const must = (holds: boolean, what: string) => {
    if (!holds) problems.push(what);
  };

  // Lesereihenfolge: Zeile für Zeile von oben, darin von links.
  mosaic.tiles.forEach((curr, i) => {
    const prev = mosaic.tiles[i - 1];
    if (!prev) return;
    const nextRow = curr.y > prev.y + EPS;
    const sameRowRight = Math.abs(curr.y - prev.y) <= EPS && curr.x > prev.x + EPS;
    must(nextRow || sameRowRight, `Reihenfolge bei Kachel ${i}`);
  });

  const rects: Rect[] = mosaic.hero ? [mosaic.hero, ...mosaic.tiles] : [...mosaic.tiles];
  const right = area.x + area.width;
  const bottom = area.y + area.height;
  rects.forEach((r, i) => {
    must(r.width > 0 && r.height > 0, `Größe von ${i}`);
    must(r.x >= area.x - EPS && r.y >= area.y - EPS, `${i} ragt links oder oben hinaus`);
    must(r.x + r.width <= right + EPS && r.y + r.height <= bottom + EPS, `${i} ragt rechts oder unten hinaus`);
  });
  const reaches = (values: number[], pick: (...all: number[]) => number, edge: number) => Math.abs(pick(...values) - edge) <= EPS;
  must(reaches(rects.map((r) => r.x), Math.min, area.x), "linker Rand frei");
  must(reaches(rects.map((r) => r.y), Math.min, area.y), "oberer Rand frei");
  must(reaches(rects.map((r) => r.x + r.width), Math.max, right), "rechter Rand frei");
  must(reaches(rects.map((r) => r.y + r.height), Math.max, bottom), "unterer Rand frei");

  // Keine Überschneidung und zwischen je zwei Rechtecken mindestens `gap`.
  rects.forEach((a, i) => {
    rects.slice(i + 1).forEach((b, offset) => {
      const sepX = Math.max(a.x - (b.x + b.width), b.x - (a.x + a.width));
      const sepY = Math.max(a.y - (b.y + b.height), b.y - (a.y + a.height));
      must(Math.max(sepX, sepY) >= gap - EPS, `Abstand zwischen ${i} und ${i + 1 + offset}`);
    });
  });

  // Jede innere Kante hat einen Nachbarn im exakten Abstand `gap`.
  rects.forEach((r, i) => {
    if (r.x + r.width < right - EPS) {
      const neighbor = rects.some(
        (q) => q.y < r.y + r.height - EPS && q.y + q.height > r.y + EPS && Math.abs(q.x - (r.x + r.width) - gap) <= EPS,
      );
      must(neighbor, `${i} ohne rechten Nachbarn`);
    }
    if (r.y + r.height < bottom - EPS) {
      const neighbor = rects.some(
        (q) => q.x < r.x + r.width - EPS && q.x + q.width > r.x + EPS && Math.abs(q.y - (r.y + r.height) - gap) <= EPS,
      );
      must(neighbor, `${i} ohne unteren Nachbarn`);
    }
  });

  // Summe der Flächen samt Lücken füllt die Gesamtfläche.
  const covered = rects.reduce((sum, r) => sum + (r.width + gap) * (r.height + gap), 0);
  must(Math.abs(covered - (area.width + gap) * (area.height + gap)) < 1e-3, "Fläche nicht gefüllt");

  // Ab 4 Kacheln ist das Titelbild mindestens doppelt so breit und hoch wie eine Zelle.
  if (count >= 4 && mosaic.hero !== null) {
    must(mosaic.hero.width >= 2 * Math.min(...mosaic.tiles.map((tile) => tile.width)) - EPS, "Titelbild zu schmal");
    must(mosaic.hero.height >= 2 * mosaic.tiles[0]!.height - EPS, "Titelbild zu niedrig");
  }
  expect(problems, `${count} Kacheln, ${area.width} × ${area.height}, Titelbild ${heroAspect}`).toEqual([]);
}

function makeImage(
  width: number,
  height: number,
  pixelAt: (x: number, y: number) => number,
): Uint8ClampedArray {
  const data = new Uint8ClampedArray(width * height * 4);
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const v = pixelAt(x, y);
      const off = (y * width + x) * 4;
      data[off] = v;
      data[off + 1] = v;
      data[off + 2] = v;
      data[off + 3] = 255;
    }
  }
  return data;
}

describe("planMosaic", () => {
  it("trifft das Muster des Nutzers exakt (34 Kacheln, 1128 × 1392, Lücke 6, Titelbild 0,61)", () => {
    const area: Rect = { x: 20, y: 40, width: 1128, height: 1392 };
    const gap = 6;
    const mosaic = planMosaic(34, area, gap, 0.61);

    assertValidMosaic(mosaic, 34, area, gap, 0.61);

    // 7 × 7 Zellen, Titelbild 3 Spalten × 5 Zeilen ab Spalte 3 und Zeile 2 (gezählt ab 1).
    const cellW = (1128 - 6 * gap) / 7;
    const cellH = (1392 - 6 * gap) / 7;

    expect(mosaic.hero).not.toBeNull();
    if (mosaic.hero) {
      expect(mosaic.hero.x).toBeCloseTo(area.x + 2 * (cellW + gap), 6);
      expect(mosaic.hero.y).toBeCloseTo(area.y + 1 * (cellH + gap), 6);
      expect(mosaic.hero.width).toBeCloseTo(3 * cellW + 2 * gap, 6);
      expect(mosaic.hero.height).toBeCloseTo(5 * cellH + 4 * gap, 6);
    }

    // Alle 34 Kacheln sind gleich groß, mit je einer vollen Zeile (7 Kacheln) oben und unten.
    for (const tile of mosaic.tiles) {
      expect(tile.width).toBeCloseTo(cellW, 6);
      expect(tile.height).toBeCloseTo(cellH, 6);
    }
    const topRow = mosaic.tiles.filter((t) => Math.abs(t.y - area.y) <= EPS);
    const bottomRow = mosaic.tiles.filter((t) => Math.abs(t.y - (area.y + 6 * (cellH + gap))) <= EPS);
    expect(topRow).toHaveLength(7);
    expect(bottomRow).toHaveLength(7);
  });

  it("erfüllt alle Regeln für count 0 bis 80 auf allen Flächen und Seitenverhältnissen", () => {
    const areas: Rect[] = [
      { x: 0, y: 0, width: 1128, height: 1392 },
      { x: 10, y: 20, width: 1000, height: 1414 },
      { x: 0, y: 0, width: 1000, height: 1250 },
      { x: 5, y: 15, width: 1000, height: 1000 },
    ];
    const heroAspects: (number | null)[] = [0.55, 0.73, 1.5, null];
    const gap = 6;

    for (const area of areas) {
      for (const heroAspect of heroAspects) {
        for (let count = 0; count <= 80; count++) {
          const mosaic = planMosaic(count, area, gap, heroAspect);
          assertValidMosaic(mosaic, count, area, gap, heroAspect);
        }
      }
    }
  });

  it("rechnet unter 20 ms je Aufruf", () => {
    const area: Rect = { x: 0, y: 0, width: 1128, height: 1392 };
    // Einmal aufwärmen.
    planMosaic(34, area, 6, 0.61);

    const t0 = performance.now();
    planMosaic(34, area, 6, 0.61);
    const dt34 = performance.now() - t0;

    const t1 = performance.now();
    planMosaic(80, area, 6, 1.5);
    const dt80 = performance.now() - t1;

    expect(dt34).toBeLessThan(20);
    expect(dt80).toBeLessThan(20);
  });
});

describe("spreadRows und seriesPages", () => {
  it("verteilt Kacheln auf Zeilen wie dokumentiert und lässt keine Zeilen leer", () => {
    expect(spreadRows(34, 5)).toEqual([7, 7, 7, 7, 6]);
    expect(spreadRows(1, 1)).toEqual([1]);
    expect(spreadRows(1, 5)).toEqual([1]);
    expect(spreadRows(9, 3)).toEqual([3, 3, 3]);
    expect(spreadRows(10, 3)).toEqual([4, 3, 3]);
    expect(spreadRows(0, 5)).toEqual([]);
    expect(spreadRows(5, 0)).toEqual([]);
    expect(spreadRows(3, 8)).toEqual([1, 1, 1]);
  });

  it("verteilt Objekte gleichmäßig auf Seiten bis perPage", () => {
    expect(seriesPages(34, 9)).toEqual([9, 9, 8, 8]);
    expect(seriesPages(1, 9)).toEqual([1]);
    expect(seriesPages(9, 9)).toEqual([9]);
    expect(seriesPages(10, 9)).toEqual([5, 5]);
    expect(seriesPages(0, 9)).toEqual([]);
    expect(seriesPages(9, 0)).toEqual([]);
    expect(seriesPages(3, 10)).toEqual([3]);
  });
});

describe("planRows", () => {
  it("füllt für 1, 8, 9 und 34 Kacheln Breite und Fläche ohne Überschneidung", () => {
    const area: Rect = { x: 12, y: 24, width: 1080, height: 1350 };
    const gap = 6;

    for (const count of [1, 8, 9, 34]) {
      const tiles = planRows(count, area, gap, TILE_ASPECT);
      assertValidMosaic({ hero: null, tiles }, count, area, gap, null);

      // Jede Zeile füllt die volle Breite von area.x bis area.x + area.width.
      const rowsByY = new Map<number, Rect[]>();
      for (const tile of tiles) {
        const key = Math.round(tile.y * 1000);
        const row = rowsByY.get(key);
        if (row) row.push(tile);
        else rowsByY.set(key, [tile]);
      }
      for (const row of rowsByY.values()) {
        const first = row[0];
        const last = row[row.length - 1];
        expect(first).toBeDefined();
        expect(last).toBeDefined();
        if (first && last) {
          expect(first.x).toBeCloseTo(area.x, 6);
          expect(last.x + last.width).toBeCloseTo(area.x + area.width, 6);
        }
      }
    }

    // 9 Kacheln auf 4:5 ergeben 3 × 3.
    const nine = planRows(9, area, gap, TILE_ASPECT);
    const ys = new Set(nine.map((t) => Math.round(t.y * 1000)));
    expect(ys.size).toBe(3);

    expect(planRows(0, area, gap, TILE_ASPECT)).toEqual([]);
  });
});

describe("tileView, clampView und viewRect", () => {
  const portrait = { width: 1000, height: 2000 };
  const landscape = { width: 2000, height: 1000 };

  it("berechnet die Beispiele aus der Spezifikation exakt", () => {
    // Foto 1000 × 2000, Kachel 0,8 → Ausschnitt 1000 × 1250, Mitte y in 0,3125 bis 0,6875.
    const low = tileView(portrait, 0.8, { x: 500, y: 1900, size: 0 }, MAX_TILE_ZOOM);
    expect(low.zoom).toBe(1);
    expect(low.x).toBeCloseTo(0.5, 6);
    expect(low.y).toBeCloseTo(0.6875, 6);

    const lowRect = viewRect(low, portrait, 0.8);
    expect(lowRect.x).toBeCloseTo(0, 6);
    expect(lowRect.y).toBeCloseTo(750, 6);
    expect(lowRect.width).toBeCloseTo(1000, 6);
    expect(lowRect.height).toBeCloseTo(1250, 6);

    // Objekt bei (500, 1000) mit Größe 100 → gewünschter Zoom 1000 * 0,62 / 100 = 6,2, begrenzt auf maxZoom.
    expect(SPOT_SHARE).toBe(0.62);
    const cappedAt4 = tileView(portrait, 0.8, { x: 500, y: 1000, size: 100 }, 4);
    expect(cappedAt4.zoom).toBeCloseTo(4, 6);
    expect(cappedAt4.x).toBeCloseTo(0.5, 6);
    expect(cappedAt4.y).toBeCloseTo(0.5, 6);

    const cappedAtMax = tileView(portrait, 0.8, { x: 500, y: 1000, size: 100 }, 10);
    expect(cappedAtMax.zoom).toBe(MAX_TILE_ZOOM);

    // Zoom zwischen 1 und maxZoom.
    const mid = tileView(portrait, 0.8, { x: 500, y: 1000, size: 310 }, MAX_TILE_ZOOM);
    expect(mid.zoom).toBeCloseTo(2, 6);
    const midRect = viewRect(mid, portrait, 0.8);
    expect(midRect.x).toBeCloseTo(250, 6);
    expect(midRect.y).toBeCloseTo(687.5, 6);
    expect(midRect.width).toBeCloseTo(500, 6);
    expect(midRect.height).toBeCloseTo(625, 6);
  });

  it("hält Ecken im Bild und fällt bei Objekt außerhalb, null, Größe 0 und NaN sauber zurück", () => {
    // Ecken mit Zoom 2: Ausschnitt 500 × 625.
    const topLeft = tileView(portrait, 0.8, { x: 0, y: 0, size: 310 }, MAX_TILE_ZOOM);
    expect(topLeft.zoom).toBeCloseTo(2, 6);
    expect(topLeft.x).toBeCloseTo(0.25, 6);
    expect(topLeft.y).toBeCloseTo(0.15625, 6);
    const tlRect = viewRect(topLeft, portrait, 0.8);
    expect(tlRect.x).toBeCloseTo(0, 6);
    expect(tlRect.y).toBeCloseTo(0, 6);

    const bottomRight = tileView(portrait, 0.8, { x: 1000, y: 2000, size: 310 }, MAX_TILE_ZOOM);
    expect(bottomRight.x).toBeCloseTo(0.75, 6);
    expect(bottomRight.y).toBeCloseTo(0.84375, 6);
    const brRect = viewRect(bottomRight, portrait, 0.8);
    expect(brRect.x + brRect.width).toBeCloseTo(1000, 6);
    expect(brRect.y + brRect.height).toBeCloseTo(2000, 6);

    // null und Objekt außerhalb → Bildmitte, Zoom 1.
    expect(tileView(portrait, 0.8, null, MAX_TILE_ZOOM)).toEqual({ zoom: 1, x: 0.5, y: 0.5 });
    expect(tileView(portrait, 0.8, { x: -1, y: 1000, size: 100 }, MAX_TILE_ZOOM)).toEqual({ zoom: 1, x: 0.5, y: 0.5 });
    expect(tileView(portrait, 0.8, { x: 1001, y: 1000, size: 100 }, MAX_TILE_ZOOM)).toEqual({ zoom: 1, x: 0.5, y: 0.5 });
    expect(tileView(portrait, 0.8, { x: 500, y: -10, size: 100 }, MAX_TILE_ZOOM)).toEqual({ zoom: 1, x: 0.5, y: 0.5 });
    expect(tileView(portrait, 0.8, { x: 500, y: 2001, size: 100 }, MAX_TILE_ZOOM)).toEqual({ zoom: 1, x: 0.5, y: 0.5 });

    // NaN und Größe 0.
    expect(tileView(portrait, 0.8, { x: Number.NaN, y: 500, size: 100 }, MAX_TILE_ZOOM)).toEqual({ zoom: 1, x: 0.5, y: 0.5 });
    expect(tileView(portrait, 0.8, { x: 500, y: 200, size: Number.NaN }, MAX_TILE_ZOOM)).toEqual({ zoom: 1, x: 0.5, y: 0.3125 });
    expect(tileView(portrait, 0.8, { x: 500, y: 1000, size: 100 }, Number.NaN)).toEqual({ zoom: 1, x: 0.5, y: 0.5 });

    expect(clampView({ zoom: Number.NaN, x: Number.NaN, y: Number.NaN }, portrait, 0.8)).toEqual({ zoom: 1, x: 0.5, y: 0.5 });
    expect(clampView({ zoom: 0.5, x: -2, y: 3 }, portrait, 0.8)).toEqual({ zoom: 1, x: 0.5, y: 0.6875 });
    expect(clampView({ zoom: 99, x: 0.5, y: 0.5 }, portrait, 0.8)).toEqual({ zoom: MAX_TILE_ZOOM, x: 0.5, y: 0.5 });
  });

  it("beschneidet Querformat-Fotos waagrecht passend zur Kachel", () => {
    // 2000 × 1000 in Kachel 0,8 → Ausschnitt 800 × 1000, x in 0,2 bis 0,8, y fest 0,5.
    const leftEdge = tileView(landscape, 0.8, { x: 50, y: 100, size: 0 }, MAX_TILE_ZOOM);
    expect(leftEdge.zoom).toBe(1);
    expect(leftEdge.x).toBeCloseTo(0.2, 6);
    expect(leftEdge.y).toBeCloseTo(0.5, 6);

    const rect = viewRect(leftEdge, landscape, 0.8);
    expect(rect.x).toBeCloseTo(0, 6);
    expect(rect.y).toBeCloseTo(0, 6);
    expect(rect.width).toBeCloseTo(800, 6);
    expect(rect.height).toBeCloseTo(1000, 6);

    // Zoom aus kürzerer Ausschnittseite (800): 800 * 0,62 / 248 = 2.
    const zoomed = tileView(landscape, 0.8, { x: 1000, y: 500, size: 248 }, MAX_TILE_ZOOM);
    expect(zoomed.zoom).toBeCloseTo(2, 6);
    const zoomedRect = viewRect(zoomed, landscape, 0.8);
    expect(zoomedRect.width / zoomedRect.height).toBeCloseTo(0.8, 6);
    expect(zoomedRect.x).toBeCloseTo(800, 6);
    expect(zoomedRect.y).toBeCloseTo(250, 6);
  });
});

describe("brightSpot", () => {
  it("findet eine außermittige Scheibe", () => {
    const pixels = makeImage(100, 100, (x, y) => ((x - 70) ** 2 + (y - 30) ** 2 <= 100 ? 230 : 10));
    const spot = brightSpot(pixels, 100, 100);
    expect(spot).not.toBeNull();
    if (spot) {
      expect(Math.abs(spot.x - 70.5)).toBeLessThanOrEqual(1.5);
      expect(Math.abs(spot.y - 30.5)).toBeLessThanOrEqual(1.5);
      expect(spot.size).toBeGreaterThanOrEqual(18);
      expect(spot.size).toBeLessThanOrEqual(22);
    }
  });

  it("findet eine Sichel", () => {
    const pixels = makeImage(100, 100, (x, y) => {
      const inOuter = (x - 45) ** 2 + (y - 55) ** 2 <= 22 ** 2;
      const inInner = (x - 53) ** 2 + (y - 55) ** 2 <= 20 ** 2;
      return inOuter && !inInner ? 220 : 8;
    });
    const spot = brightSpot(pixels, 100, 100);
    expect(spot).not.toBeNull();
    if (spot) {
      expect(spot.x).toBeGreaterThan(25);
      expect(spot.x).toBeLessThan(45);
      expect(Math.abs(spot.y - 55.5)).toBeLessThanOrEqual(2);
      expect(spot.size).toBeGreaterThanOrEqual(30);
      expect(spot.size).toBeLessThanOrEqual(46);
    }
  });

  it("lässt einzelne Sterne neben einer Scheibe weg", () => {
    const stars = new Set([
      "5,5",
      "90,10",
      "95,95",
      "10,90",
      "80,80",
      "50,10",
      "85,40",
      "15,20",
      "60,85",
      "92,60",
      "40,15",
      "75,25",
    ]);
    const pixels = makeImage(100, 100, (x, y) => {
      if ((x - 30) ** 2 + (y - 65) ** 2 <= 100) return 210;
      if (stars.has(`${x},${y}`)) return 255;
      return 5;
    });
    const spot = brightSpot(pixels, 100, 100);
    expect(spot).not.toBeNull();
    if (spot) {
      expect(Math.abs(spot.x - 30.5)).toBeLessThanOrEqual(1.5);
      expect(Math.abs(spot.y - 65.5)).toBeLessThanOrEqual(1.5);
      expect(spot.size).toBeGreaterThanOrEqual(18);
      expect(spot.size).toBeLessThanOrEqual(22);
    }
  });

  it("gibt bei einfarbigem Bild, Rauschen und formatfüllender Scheibe null zurück", () => {
    expect(brightSpot(makeImage(64, 64, () => 0), 64, 64)).toBeNull();
    expect(brightSpot(makeImage(64, 64, () => 128), 64, 64)).toBeNull();
    expect(brightSpot(makeImage(64, 64, () => 255), 64, 64)).toBeNull();

    // Deterministisches Rauschen über die gesamte Fläche.
    let seed = 0x12345678;
    const noise = makeImage(100, 100, () => {
      seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
      return (seed >>> 24) & 255;
    });
    expect(brightSpot(noise, 100, 100)).toBeNull();

    // Formatfüllende Scheibe (> 90 % beider Seiten).
    const fullDisk = makeImage(100, 100, (x, y) => ((x - 50) ** 2 + (y - 50) ** 2 <= 48 ** 2 ? 230 : 5));
    expect(brightSpot(fullDisk, 100, 100)).toBeNull();
  });
});
