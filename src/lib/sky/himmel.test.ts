import { describe, expect, it } from "vitest";
import { angleDeg, Camera, fovOf, halfWidthOf, skyOf, vectorOf } from "./camera";
import { cellCap, cellPoint, decode, encode, faceToSky, skyToFace, tileOrder, tilePath, visibleCells } from "./healpix";
import { magnitudeLimit, parseStars, starRanges } from "./stars";
import { separationDeg, type Sky } from "./wcs";

const PLACES: Sky[] = [
  [0, 0],
  [312.77, 44.365],
  [83.82, -5.39],
  [10, -70],
  [200, 75],
  [359.999, 41.9],
  [45, 89.999],
  [123.4, -89.99],
  [270, 41.8103],
];

function camera(ra: number, dec: number, fov: number, up = 0): Camera {
  const view = new Camera(ra, dec, fov);
  view.resize(1480, 880);
  view.setUp(up);
  return view;
}

describe("Kamera", () => {
  it("zeigt Norden oben und Osten links", () => {
    const view = camera(100, 20, 10);
    const [x, y] = view.project(vectorOf(100, 20))!;
    expect(Math.hypot(x - 740, y - 440)).toBeLessThan(1e-9);
    expect(view.project(vectorOf(100, 21))![1]).toBeLessThan(440);
    expect(view.project(vectorOf(101, 20))![0]).toBeLessThan(740);
    expect(view.project(vectorOf(280, -20))).toBeNull();
  });

  it("hält das waagrechte Bildfeld ein", () => {
    const view = camera(100, 0, 60);
    expect(view.project(vectorOf(130, 0))![0]).toBeCloseTo(0, 6);
    expect(fovOf(halfWidthOf(70))).toBeCloseTo(70, 9);
    expect(fovOf(halfWidthOf(215))).toBeCloseTo(215, 9);
  });

  it("rechnet Pixel und Himmel verlustfrei hin und zurück, auch gedreht", () => {
    for (const [ra, dec] of PLACES) {
      for (const up of [0, 37, 250]) {
        const view = camera(ra, dec, 30, up);
        for (const [x, y] of [[740, 440], [12, 30], [1400, 850]] as const) {
          const place = view.direction(x, y)!;
          const back = view.project(place)!;
          expect(Math.hypot(back[0] - x, back[1] - y)).toBeLessThan(1e-6);
          expect(separationDeg(skyOf(place), skyOf(vectorOf(...skyOf(place))))).toBeLessThan(1e-9);
        }
      }
    }
  });

  it("dreht den gewünschten Positionswinkel nach oben", () => {
    const view = camera(50, 10, 10, 90);
    const [x, y] = view.project(vectorOf(51, 10))!;
    expect(x).toBeCloseTo(740, 0);
    expect(y).toBeLessThan(440);
  });

  it("hält beim Ziehen den Punkt unter der Maus", () => {
    for (const [ra, dec] of [[312, 44], [10, -70], [0.5, 0]] as const) {
      const view = camera(ra, dec, 40);
      const place = view.direction(700, 400)!;
      view.hold(place, 900, 300);
      const [x, y] = view.project(place)!;
      expect(Math.hypot(x - 900, y - 300)).toBeLessThan(0.5);
    }
  });

  it("lässt neben der Kugel nichts anklicken und zoomt nicht beliebig weit hinaus", () => {
    const view = camera(0, 0, 70);
    view.zoomTo(50);
    expect(view.direction(5, 5)).toBeNull();
    expect(view.direction(5, 5, true)).not.toBeNull();
    expect(view.scale).toBeGreaterThan(880 / 2 / 1.2);
  });
});

describe("HEALPix", () => {
  it("findet jede Stelle in ihrer Fläche wieder", () => {
    for (const [ra, dec] of PLACES) {
      const { face, x, y } = skyToFace(ra, dec);
      expect(separationDeg(faceToSky(face, x, y), [ra, dec])).toBeLessThan(1e-7);
    }
  });

  it("zählt Zellen wie die Referenz", () => {
    // Die geprüfte DSS2-Kachel bei RA 312,2 / Dec 42,2 (Stufe 5)
    const { face, x, y } = skyToFace(312.2, 42.2);
    expect(encode(5, { face, x: Math.floor(x * 32), y: Math.floor(y * 32) })).toBe(3671);
    for (const pixel of [0, 47, 3671, 12 * 4 ** 5 - 1]) expect(encode(5, decode(5, pixel))).toBe(pixel);
    expect(tilePath(9, 3_145_727)).toBe("Norder9/Dir3140000/Npix3145727.jpg");
  });

  it("umschließt jede Zelle mit ihrem Kreis", () => {
    for (let pixel = 0; pixel < 192; pixel++) {
      const cell = decode(2, pixel);
      const cap = cellCap(2, cell);
      for (const [u, v] of [[0.5, 0], [0, 0.5], [1, 0.5], [0.5, 1], [0.3, 0.8]] as const) {
        expect(angleDeg(cap.center, cellPoint(2, cell, u, v))).toBeLessThan(cap.radius * 1.001);
      }
    }
  });

  it("lässt keine sichtbare Kachel aus", () => {
    for (const [ra, dec] of PLACES) {
      for (const [fov, order] of [[150, 3], [40, 3], [12, 5], [1, 8]] as const) {
        const view = camera(ra, dec, fov, 20);
        const seen = new Set(visibleCells(view, order));
        for (let x = 4; x < 1480; x += 92) {
          for (let y = 4; y < 880; y += 87) {
            const place = view.direction(x, y);
            if (!place) continue;
            const { face, x: u, y: v } = skyToFace(...skyOf(place));
            const side = 2 ** order;
            const at = (value: number) => Math.min(side - 1, Math.floor(value * side));
            expect(seen.has(encode(order, { face, x: at(u), y: at(v) })), `${ra} ${dec} ${fov} ${x} ${y}`).toBe(true);
          }
        }
        expect(seen.size).toBeLessThan(460);
      }
    }
  });

  it("wählt feinere Kacheln beim Hineinzoomen", () => {
    expect(tileOrder(40 / 1480)).toBe(3);
    expect(tileOrder(5 / 1480)).toBeGreaterThan(tileOrder(20 / 1480));
    expect(tileOrder(0.05 / 1480)).toBe(9);
  });
});

describe("Sternkatalog", () => {
  /** Zwei Gruppen (bis 6 und bis 11 mag) auf Stufe 0, je Zelle ein Stern und in Zelle 4 ein zweiter schwacher */
  function sample(): ArrayBuffer {
    const perCell = Array.from({ length: 24 }, (_, index) => (index === 12 + 4 ? 2 : 1));
    const count = perCell.reduce((a, b) => a + b, 0);
    const buffer = new ArrayBuffer(24 + 8 + 25 * 4 + count * 12);
    const view = new DataView(buffer);
    [..."STERNE01"].forEach((letter, index) => view.setUint8(index, letter.charCodeAt(0)));
    view.setUint32(8, count, true);
    view.setUint32(12, 2, true);
    view.setUint32(16, 0, true);
    view.setFloat32(20, 2026, true);
    view.setFloat32(24, 6, true);
    view.setFloat32(28, 11, true);
    let sum = 0;
    perCell.forEach((stars, index) => {
      view.setUint32(32 + index * 4, sum, true);
      sum += stars;
    });
    view.setUint32(32 + 24 * 4, sum, true);
    return buffer;
  }

  it("liest Kopf und Bereiche", () => {
    const catalog = parseStars(sample());
    expect(catalog.count).toBe(25);
    expect(catalog.bands).toEqual([6, 11]);
    expect(catalog.cells).toHaveLength(12);
  });

  it("zeichnet nur helle Gruppen und sichtbare Zellen", () => {
    const catalog = parseStars(sample());
    const total = (ranges: [number, number][]) => ranges.reduce((sum, [, count]) => sum + count, 0);
    // Fläche 4 liegt um RA 0 / Dec 0
    const near = camera(0, 0, 5);
    expect(starRanges(catalog, near, 6)).toEqual([[4, 1]]);
    expect(total(starRanges(catalog, near, 9))).toBe(3);
    expect(total(starRanges(catalog, camera(0, 0, 180), 5))).toBeLessThanOrEqual(12);
  });

  it("lehnt fremde und abgeschnittene Dateien ab", () => {
    expect(() => parseStars(new ArrayBuffer(8))).toThrow("kein Sternkatalog");
    expect(() => parseStars(sample().slice(0, -5))).toThrow("unvollständig");
  });

  it("zeigt beim Hineinzoomen stufenlos mehr Sterne", () => {
    expect(magnitudeLimit(180)).toBeCloseTo(6.3, 5);
    expect(magnitudeLimit(6)).toBeCloseTo(11.5, 5);
    expect(magnitudeLimit(40)).toBeGreaterThan(magnitudeLimit(70));
  });
});
