import { describe, expect, it } from "vitest";
import type { Affine } from "../compare";
import { commonArea, largestPane, paneAt, type Pane, type Point } from "./flaeche";

function shoelaceArea(poly: readonly Point[]): number {
  let sum = 0;
  for (let i = 0; i < poly.length; i++) {
    const a = poly[i]!;
    const b = poly[(i + 1) % poly.length]!;
    sum += a[0] * b[1] - b[0] * a[1];
  }
  return sum / 2;
}

/** Größter vorzeichenbehafteter Abstand nach außen zu einer Kante des positiv orientierten Vielecks. */
function maxOutwardDistance(poly: readonly Point[], pt: Point): number {
  let maxDist = -Infinity;
  for (let i = 0; i < poly.length; i++) {
    const a = poly[i]!;
    const b = poly[(i + 1) % poly.length]!;
    const ex = b[0] - a[0];
    const ey = b[1] - a[1];
    const len = Math.hypot(ex, ey);
    const nx = ey / len;
    const ny = -ex / len;
    const dist = nx * (pt[0] - a[0]) + ny * (pt[1] - a[1]);
    if (dist > maxDist) maxDist = dist;
  }
  return maxDist;
}

function paneCorners(pane: Pane): [Point, Point, Point, Point] {
  const hw = pane.width / 2;
  const hh = pane.height / 2;
  return [
    [pane.cx - hw, pane.cy - hh],
    [pane.cx + hw, pane.cy - hh],
    [pane.cx + hw, pane.cy + hh],
    [pane.cx - hw, pane.cy + hh],
  ];
}

function paneFits(poly: readonly Point[], pane: Pane, tol: number): boolean {
  return paneCorners(pane).every((corner) => maxOutwardDistance(poly, corner) <= tol);
}

function boundsOf(poly: readonly Point[]): { minX: number; maxX: number; minY: number; maxY: number } {
  let minX = Infinity;
  let maxX = -Infinity;
  let minY = Infinity;
  let maxY = -Infinity;
  for (const [x, y] of poly) {
    if (x < minX) minX = x;
    if (x > maxX) maxX = x;
    if (y < minY) minY = y;
    if (y > maxY) maxY = y;
  }
  return { minX, maxX, minY, maxY };
}

function affineOf(
  sizeB: [number, number],
  centerInA: Point,
  angleDeg: number,
  scale = 1,
  flipX = false,
): Affine {
  const rad = (angleDeg * Math.PI) / 180;
  const cos = Math.cos(rad);
  const sin = Math.sin(rad);
  const sx = flipX ? -scale : scale;
  const a = sx * cos;
  const b = sx * sin;
  const c = -scale * sin;
  const d = scale * cos;
  const e = centerInA[0] - (a * sizeB[0]) / 2 - (c * sizeB[1]) / 2;
  const f = centerInA[1] - (b * sizeB[0]) / 2 - (d * sizeB[1]) / 2;
  return [a, b, c, d, e, f];
}

function maxHalfHeightAt(poly: readonly Point[], cx: number, cy: number, aspect: number): number {
  let best = Infinity;
  for (let i = 0; i < poly.length; i++) {
    const a = poly[i]!;
    const b = poly[(i + 1) % poly.length]!;
    const ex = b[0] - a[0];
    const ey = b[1] - a[1];
    const len = Math.hypot(ex, ey);
    const nx = ey / len;
    const ny = -ex / len;
    const margin = -(nx * (cx - a[0]) + ny * (cy - a[1]));
    if (margin <= 0) return 0;
    const h = margin / (Math.abs(nx) * aspect + Math.abs(ny));
    if (h < best) best = h;
  }
  return best;
}

function mulberry32(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = Math.imul(state ^ (state >>> 15), 1 | state);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

describe("commonArea", () => {
  it("liefert bei identischem Bild das volle Rechteck von A", () => {
    const area = commonArea([2000, 1500], [1, 0, 0, 1, 0, 0], [2000, 1500]);
    expect(area).toHaveLength(4);
    expect(shoelaceArea(area)).toBeCloseTo(2000 * 1500, 6);
    const box = boundsOf(area);
    expect(box).toEqual({ minX: 0, maxX: 2000, minY: 0, maxY: 1500 });
  });

  it("schneidet um 200/340 px verschobenes Bild und bildet Plejaden (B ganz in A) exakt ab", () => {
    // Plejaden-Fall: B 3887 × 6927 bei (207, 340) in A 4207 × 7299 (B liegt ganz in A).
    const plejaden = commonArea([4207, 7299], [1, 0, 0, 1, 207, 340], [3887, 6927]);
    expect(plejaden).toHaveLength(4);
    expect(shoelaceArea(plejaden)).toBeCloseTo(3887 * 6927, 6);
    const pb = boundsOf(plejaden);
    expect(pb.minX).toBeCloseTo(207, 6);
    expect(pb.maxX).toBeCloseTo(207 + 3887, 6);
    expect(pb.minY).toBeCloseTo(340, 6);
    expect(pb.maxY).toBeCloseTo(340 + 6927, 6);

    const pane = largestPane(plejaden, 3887 / 6927)!;
    expect(pane.width).toBeCloseTo(3887, 6);
    expect(pane.height).toBeCloseTo(6927, 6);
    expect(pane.cx).toBeCloseTo(207 + 3887 / 2, 6);
    expect(pane.cy).toBeCloseTo(340 + 6927 / 2, 6);

    // Teilweise verschobenes gleich großes Bild um (200, 340).
    const shifted = commonArea([1000, 1000], [1, 0, 0, 1, 200, 340], [1000, 1000]);
    expect(shifted).toHaveLength(4);
    expect(shoelaceArea(shifted)).toBeCloseTo(800 * 660, 6);
    const sb = boundsOf(shifted);
    expect(sb.minX).toBeCloseTo(200, 6);
    expect(sb.maxX).toBeCloseTo(1000, 6);
    expect(sb.minY).toBeCloseTo(340, 6);
    expect(sb.maxY).toBeCloseTo(1000, 6);
  });

  it("schneidet um 30° und 90° gedrehte Bilder mit positivem Umlauf", () => {
    const rot90 = commonArea([1000, 600], affineOf([1000, 600], [500, 300], 90), [1000, 600]);
    expect(rot90).toHaveLength(4);
    expect(shoelaceArea(rot90)).toBeCloseTo(600 * 600, 6);
    const rb = boundsOf(rot90);
    expect(rb.minX).toBeCloseTo(200, 6);
    expect(rb.maxX).toBeCloseTo(800, 6);
    expect(rb.minY).toBeCloseTo(0, 6);
    expect(rb.maxY).toBeCloseTo(600, 6);

    const rot30 = commonArea([1000, 1000], affineOf([1000, 1000], [500, 500], 30), [1000, 1000]);
    expect(rot30).toHaveLength(8);
    // Alle 8 Kanten haben Abstand 500 zum Mittelpunkt, Innenwinkel-Halbierende wechseln zwischen 15° und 30°.
    const exactOctagonArea = 4 * 500 * 500 * (Math.tan((15 * Math.PI) / 180) + Math.tan((30 * Math.PI) / 180));
    expect(shoelaceArea(rot30)).toBeCloseTo(exactOctagonArea, 3);
  });

  it("dreht den Umlauf bei gespiegeltem B und liefert positive Fläche", () => {
    const flippedX = commonArea([1000, 800], [-1, 0, 0, 1, 900, 50], [800, 700]);
    expect(flippedX).toHaveLength(4);
    expect(shoelaceArea(flippedX)).toBeCloseTo(800 * 700, 6);
    const boxX = boundsOf(flippedX);
    expect(boxX.minX).toBeCloseTo(100, 6);
    expect(boxX.maxX).toBeCloseTo(900, 6);
    expect(boxX.minY).toBeCloseTo(50, 6);
    expect(boxX.maxY).toBeCloseTo(750, 6);

    const flippedRot = commonArea([1000, 1000], affineOf([800, 600], [500, 500], 30, 1, true), [800, 600]);
    expect(flippedRot).toHaveLength(4);
    expect(shoelaceArea(flippedRot)).toBeCloseTo(800 * 600, 5);

    const flippedClipped = commonArea([1000, 1000], affineOf([1000, 1000], [500, 500], 30, 1, true), [1000, 1000]);
    expect(flippedClipped).toHaveLength(8);
    const exactOctagonArea = 4 * 500 * 500 * (Math.tan((15 * Math.PI) / 180) + Math.tan((30 * Math.PI) / 180));
    expect(shoelaceArea(flippedClipped)).toBeCloseTo(exactOctagonArea, 3);
  });

  it("erkennt B ganz in A und A ganz in B", () => {
    const bInA = commonArea([2000, 2000], [1, 0, 0, 1, 400, 300], [500, 600]);
    expect(bInA).toHaveLength(4);
    expect(shoelaceArea(bInA)).toBeCloseTo(500 * 600, 6);

    const aInB = commonArea([500, 600], [1, 0, 0, 1, -200, -150], [2000, 2000]);
    expect(aInB).toHaveLength(4);
    expect(shoelaceArea(aInB)).toBeCloseTo(500 * 600, 6);
  });

  it("liefert leer ohne Überlappung, bei reiner Kantenberührung oder Fläche unter 1 px²", () => {
    expect(commonArea([1000, 1000], [1, 0, 0, 1, 1200, 0], [1000, 1000])).toEqual([]);
    expect(commonArea([1000, 1000], [1, 0, 0, 1, 1000, 0], [1000, 1000])).toEqual([]);
    expect(commonArea([1000, 1000], [1, 0, 0, 1, 999.5, 999.5], [1000, 1000])).toEqual([]);
  });

  it("liefert leer bei entarteten Abbildungen oder ungültigen Größen", () => {
    expect(commonArea([1000, 1000], [1, 0, 1, 0, 0, 0], [1000, 1000])).toEqual([]);
    expect(commonArea([1000, 1000], [0, 0, 0, 0, 100, 100], [1000, 1000])).toEqual([]);
    expect(commonArea([1000, 1000], [1, 0, 0, Number.NaN, 0, 0], [1000, 1000])).toEqual([]);
    expect(commonArea([0, 1000], [1, 0, 0, 1, 0, 0], [1000, 1000])).toEqual([]);
    expect(commonArea([1000, 1000], [1, 0, 0, 1, 0, 0], [-10, 1000])).toEqual([]);
  });
});

describe("largestPane", () => {
  it("liefert null bei leerer, entarteter Fläche oder ungültigem Seitenverhältnis", () => {
    expect(largestPane([], 1)).toBeNull();
    expect(largestPane([[0, 0], [100, 0]], 1)).toBeNull();
    expect(largestPane([[0, 0], [50, 0], [100, 0]], 1)).toBeNull();
    expect(largestPane([[0, 0], [100, 0], [100, 100], [0, 100]], 0)).toBeNull();
    expect(largestPane([[0, 0], [100, 0], [100, 100], [0, 100]], -1)).toBeNull();
    expect(largestPane([[0, 0], [100, 0], [100, 100], [0, 100]], Number.NaN)).toBeNull();
  });

  it("wählt unter gleich großen Ausschnitten den am nächsten zum Schwerpunkt", () => {
    const rect: Point[] = [
      [0, 0],
      [1000, 0],
      [1000, 400],
      [0, 400],
    ];
    const pane = largestPane(rect, 1)!;
    expect(pane.width).toBeCloseTo(400, 6);
    expect(pane.height).toBeCloseTo(400, 6);
    expect(pane.cx).toBeCloseTo(500, 6);
    expect(pane.cy).toBeCloseTo(200, 6);

    // Asymmetrisches Trapez: Viele gleich große Quadrate passen auf y = 200, Schwerpunkt liegt weiter rechts.
    const trap: Point[] = [
      [0, 0],
      [1000, 0],
      [1000, 400],
      [200, 400],
    ];
    const trapPane = largestPane(trap, 1)!;
    expect(trapPane.width).toBeCloseTo(400, 6);
    expect(trapPane.height).toBeCloseTo(400, 6);
    expect(paneFits(trap, trapPane, 1e-6)).toBe(true);
    // Erlaubte Mitten bei Breite 400: x in [400, 800], y = 200. Flächenschwerpunkt von trap liegt bei x = 14800/27.
    expect(trapPane.cx).toBeCloseTo(14800 / 27, 5);
    expect(trapPane.cy).toBeCloseTo(200, 6);
  });

  it("trifft bei 30° Drehung das exakte Maximum und stimmt mit Rastersuche auf 0,5 % überein", () => {
    // Symmetrisches Quadrat, um 30° gedreht: exakte Seitenlänge 1000 · (√3 − 1).
    const symArea = commonArea([1000, 1000], affineOf([1000, 1000], [500, 500], 30), [1000, 1000]);
    const symPane = largestPane(symArea, 1)!;
    const expectedSide = 1000 * (Math.sqrt(3) - 1);
    expect(symPane.width).toBeCloseTo(expectedSide, 6);
    expect(symPane.height).toBeCloseTo(expectedSide, 6);
    expect(symPane.cx).toBeCloseTo(500, 6);
    expect(symPane.cy).toBeCloseTo(500, 6);

    // Asymmetrische Lage bei 30° Drehung und nicht-quadratischem Seitenverhältnis gegen Rastersuche prüfen.
    const aspect = 1.4;
    const asymArea = commonArea([1500, 1000], affineOf([1300, 900], [820, 460], 30), [1300, 900]);
    const pane = largestPane(asymArea, aspect)!;
    expect(paneFits(asymArea, pane, 1e-6)).toBe(true);
    expect(pane.width / pane.height).toBeCloseTo(aspect, 6);

    const box = boundsOf(asymArea);
    const steps = 400;
    let gridBestHeight = 0;
    for (let ix = 0; ix <= steps; ix++) {
      const gx = box.minX + ((box.maxX - box.minX) * ix) / steps;
      for (let iy = 0; iy <= steps; iy++) {
        const gy = box.minY + ((box.maxY - box.minY) * iy) / steps;
        const h = maxHalfHeightAt(asymArea, gx, gy, aspect);
        if (h > gridBestHeight) gridBestHeight = h;
      }
    }
    const gridBestWidth = 2 * aspect * gridBestHeight;
    expect(pane.width).toBeGreaterThanOrEqual(gridBestWidth - 1e-6);
    expect(Math.abs(pane.width - gridBestWidth) / pane.width).toBeLessThan(0.005);
  });
});

describe("paneAt", () => {
  it("begrenzt Zoom auf [1, 20] und nutzt bei center = null die Mitte des größten Ausschnitts", () => {
    const area: Point[] = [
      [0, 0],
      [1000, 0],
      [1000, 500],
      [0, 500],
    ];
    const base = largestPane(area, 1)!;

    for (const zoom of [1, 0.5, 0, -3, Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY]) {
      const pane = paneAt(area, 1, zoom, null)!;
      expect(pane.cx).toBeCloseTo(base.cx, 6);
      expect(pane.cy).toBeCloseTo(base.cy, 6);
      expect(pane.width).toBeCloseTo(base.width, 6);
      expect(pane.height).toBeCloseTo(base.height, 6);
    }

    const maxed = paneAt(area, 1, 50, null)!;
    expect(maxed.width).toBeCloseTo(base.width / 20, 6);
    expect(maxed.height).toBeCloseTo(base.height / 20, 6);
    expect(maxed.cx).toBeCloseTo(base.cx, 6);
    expect(maxed.cy).toBeCloseTo(base.cy, 6);
  });

  it("hält bei vielen zufälligen Lagen alle vier Ecken in der Fläche und wählt die nächste erlaubte Mitte", () => {
    const rand = mulberry32(0x53a7c91d);
    let testedPolygons = 0;

    for (let trial = 0; trial < 80; trial++) {
      const wA = 600 + rand() * 3400;
      const hA = 600 + rand() * 3400;
      const wB = 500 + rand() * 3400;
      const hB = 500 + rand() * 3400;
      const angleDeg = rand() * 360;
      const scale = 0.6 + rand() * 1.2;
      const flipX = rand() < 0.3;
      const centerInA: Point = [
        wA * (0.2 + rand() * 0.6),
        hA * (0.2 + rand() * 0.6),
      ];
      const area = commonArea([wA, hA], affineOf([wB, hB], centerInA, angleDeg, scale, flipX), [wB, hB]);
      if (area.length === 0) continue;
      testedPolygons += 1;

      expect(area.length).toBeGreaterThanOrEqual(3);
      expect(area.length).toBeLessThanOrEqual(8);
      expect(shoelaceArea(area)).toBeGreaterThanOrEqual(1);

      const box = boundsOf(area);
      const aspect = 0.4 + rand() * 2.2;
      const zooms = [1, 1 + rand() * 4, 20];
      const desiredCenters: (Point | null)[] = [
        null,
        [box.minX + rand() * (box.maxX - box.minX), box.minY + rand() * (box.maxY - box.minY)],
        [box.minX - 2000 + rand() * 8000, box.minY - 2000 + rand() * 8000],
        [(rand() < 0.5 ? -1 : 1) * (1e5 + rand() * 5e5), (rand() < 0.5 ? -1 : 1) * (1e5 + rand() * 5e5)],
      ];

      for (const zoom of zooms) {
        for (const desired of desiredCenters) {
          const pane = paneAt(area, aspect, zoom, desired);
          expect(pane).not.toBeNull();
          const p = pane!;
          expect(p.width / p.height).toBeCloseTo(aspect, 6);
          expect(paneFits(area, p, 1e-6)).toBe(true);

          if (desired !== null) {
            const dPane = Math.hypot(p.cx - desired[0], p.cy - desired[1]);
            const grid = 24;
            for (let ix = 0; ix <= grid; ix++) {
              const gx = box.minX + ((box.maxX - box.minX) * ix) / grid;
              for (let iy = 0; iy <= grid; iy++) {
                const gy = box.minY + ((box.maxY - box.minY) * iy) / grid;
                if (paneFits(area, { cx: gx, cy: gy, width: p.width, height: p.height }, 0)) {
                  const dGrid = Math.hypot(gx - desired[0], gy - desired[1]);
                  expect(dPane).toBeLessThanOrEqual(dGrid + 1e-6);
                }
              }
            }
          }
        }
      }
    }

    expect(testedPolygons).toBeGreaterThanOrEqual(50);
  });
});
