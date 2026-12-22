import { describe, expect, it } from "vitest";
import { clipPath, compass, decLabel, gridLines, gridSteps, raLabel, scaleBar, type Rect } from "./himmelsraster";
import { imageToSky, northAngleDeg, skyToImage, type Point, type Wcs } from "./sky/wcs";

const deg = Math.PI / 180;

/** TAN-Lösung mit Drehung und Maßstab, ohne SIP (wie in compare.test.ts). */
function tan(
  width: number,
  height: number,
  ra: number,
  dec: number,
  arcsec: number,
  rotation: number,
  topDown = false,
): Wcs {
  const s = arcsec / 3600;
  const c = Math.cos(rotation * deg);
  const n = Math.sin(rotation * deg);
  return {
    width,
    height,
    crval: [ra, dec],
    crpix: [width / 2 + 0.5, height / 2 + 0.5],
    cd: [
      [-s * c, s * n],
      [s * n, s * c],
    ],
    sip: null,
    top_down: topDown,
  };
}

function angleDiffDeg(a: number, b: number): number {
  const diff = Math.abs(a - b) % 360;
  return diff > 180 ? 360 - diff : diff;
}

const ALLOWED_RA_STEPS_DEG: readonly number[] = [
  1, 2, 5, 10, 15, 20, 30, 60, 120, 300, 600, 900, 1200, 1800, 3600, 7200, 10800, 21600,
].map((seconds) => seconds / 240);

function isOneOf(value: number, candidates: readonly number[]): boolean {
  return candidates.some((candidate) => Math.abs(value - candidate) < 1e-12);
}

describe("gridSteps", () => {
  it("wählt passende Schritte für 1° × 0,7° bei Dec 41° und liefert 2 bis 8 Linien je Richtung", () => {
    const wcs = tan(1000, 700, 10, 41, 3.6, 0);
    const step = gridSteps(wcs);

    expect(isOneOf(step.decDeg, [10 / 60, 15 / 60])).toBe(true);
    expect(isOneOf(step.raDeg, ALLOWED_RA_STEPS_DEG)).toBe(true);

    const lines = gridLines(wcs, step);
    const raLines = lines.filter((line) => line.kind === "ra");
    const decLines = lines.filter((line) => line.kind === "dec");
    expect(raLines.length).toBeGreaterThanOrEqual(2);
    expect(raLines.length).toBeLessThanOrEqual(8);
    expect(decLines.length).toBeGreaterThanOrEqual(2);
    expect(decLines.length).toBeLessThanOrEqual(8);
  });

  it("wählt für ein kleines Feld 10′ × 7′ einen Dec-Schritt von 1′ oder 2′", () => {
    const wcs = tan(1000, 700, 10, 41, 0.6, 0);
    const step = gridSteps(wcs);

    expect(isOneOf(step.decDeg, [1 / 60, 2 / 60])).toBe(true);
    expect(isOneOf(step.raDeg, ALLOWED_RA_STEPS_DEG)).toBe(true);

    const lines = gridLines(wcs, step);
    const raLines = lines.filter((line) => line.kind === "ra");
    const decLines = lines.filter((line) => line.kind === "dec");
    expect(raLines.length).toBeGreaterThanOrEqual(2);
    expect(raLines.length).toBeLessThanOrEqual(8);
    expect(decLines.length).toBeGreaterThanOrEqual(2);
    expect(decLines.length).toBeLessThanOrEqual(8);
  });

  it("berücksichtigt cos(Dec) beim RA-Abstand", () => {
    const equator = tan(1000, 1000, 10, 0, 3.6, 0);
    const dec60 = tan(1000, 1000, 10, 60, 3.6, 0);
    expect(gridSteps(dec60).raDeg).toBeCloseTo(gridSteps(equator).raDeg * 2, 9);
  });
});

describe("gridLines", () => {
  it("liefert für Norden oben waagerechte Dec- und fast senkrechte RA-Linien im Bild", () => {
    const wcs = tan(1000, 700, 10, 41, 3.6, 0);
    const step = gridSteps(wcs);
    const lines = gridLines(wcs, step);
    const raLines = lines.filter((line) => line.kind === "ra");
    const decLines = lines.filter((line) => line.kind === "dec");
    const maxSeg = Math.max(wcs.width, wcs.height) / 60;

    expect(raLines.length).toBeGreaterThanOrEqual(2);
    expect(decLines.length).toBeGreaterThanOrEqual(2);

    for (const line of decLines) {
      expect(line.paths.length).toBeGreaterThanOrEqual(1);
      for (const path of line.paths) {
        expect(path.length).toBeGreaterThanOrEqual(2);
        let minY = Number.POSITIVE_INFINITY;
        let maxY = Number.NEGATIVE_INFINITY;
        for (let i = 0; i < path.length; i++) {
          const point = path[i];
          if (point === undefined) continue;
          expect(point[0]).toBeGreaterThanOrEqual(0);
          expect(point[0]).toBeLessThanOrEqual(wcs.width);
          expect(point[1]).toBeGreaterThanOrEqual(0);
          expect(point[1]).toBeLessThanOrEqual(wcs.height);
          minY = Math.min(minY, point[1]);
          maxY = Math.max(maxY, point[1]);

          const [, dec] = imageToSky(wcs, point[0], point[1]);
          expect(Math.abs(dec - line.value)).toBeLessThan(1e-6);

          if (i > 0) {
            const prev = path[i - 1];
            if (prev !== undefined) {
              expect(Math.hypot(point[0] - prev[0], point[1] - prev[1])).toBeLessThanOrEqual(maxSeg + 1e-6);
            }
          }
        }
        expect(maxY - minY).toBeLessThan(0.01 * wcs.height);
      }
    }

    for (const line of raLines) {
      expect(line.paths.length).toBeGreaterThanOrEqual(1);
      for (const path of line.paths) {
        expect(path.length).toBeGreaterThanOrEqual(2);
        let minX = Number.POSITIVE_INFINITY;
        let maxX = Number.NEGATIVE_INFINITY;
        for (const point of path) {
          expect(point[0]).toBeGreaterThanOrEqual(0);
          expect(point[0]).toBeLessThanOrEqual(wcs.width);
          expect(point[1]).toBeGreaterThanOrEqual(0);
          expect(point[1]).toBeLessThanOrEqual(wcs.height);
          minX = Math.min(minX, point[0]);
          maxX = Math.max(maxX, point[0]);

          const [ra] = imageToSky(wcs, point[0], point[1]);
          expect(angleDiffDeg(ra, line.value)).toBeLessThan(1e-6);
        }
        expect(maxX - minX).toBeLessThan(0.01 * wcs.width);
      }
    }
  });

  it("trifft bei 30° Drehung weiterhin die exakten RA- und Dec-Werte", () => {
    const wcs = tan(1000, 700, 10, 41, 3.6, 30);
    const step = gridSteps(wcs);
    const lines = gridLines(wcs, step);
    const raLines = lines.filter((line) => line.kind === "ra");
    const decLines = lines.filter((line) => line.kind === "dec");

    expect(raLines.length).toBeGreaterThanOrEqual(2);
    expect(decLines.length).toBeGreaterThanOrEqual(2);

    for (const line of lines) {
      for (const path of line.paths) {
        for (const point of path) {
          expect(point[0]).toBeGreaterThanOrEqual(0);
          expect(point[0]).toBeLessThanOrEqual(wcs.width);
          expect(point[1]).toBeGreaterThanOrEqual(0);
          expect(point[1]).toBeLessThanOrEqual(wcs.height);

          const [ra, dec] = imageToSky(wcs, point[0], point[1]);
          if (line.kind === "ra") {
            expect(angleDiffDeg(ra, line.value)).toBeLessThan(1e-6);
          } else {
            expect(Math.abs(dec - line.value)).toBeLessThan(1e-6);
          }
        }
      }
    }
  });

  it("behandelt Bilder über RA 0h hinweg ohne doppelte oder ungültige RA-Linien", () => {
    const wcs = tan(1000, 700, 0.1, 41, 3.6, 0);
    const step = gridSteps(wcs);
    const raLines = gridLines(wcs, step).filter((line) => line.kind === "ra");

    expect(raLines.some((line) => line.value > 180)).toBe(true);
    expect(raLines.some((line) => line.value > 0 && line.value < 180)).toBe(true);

    for (const line of raLines) {
      expect(line.value).toBeGreaterThanOrEqual(0);
      expect(line.value).toBeLessThan(360);
      for (const path of line.paths) {
        for (const point of path) {
          const [ra] = imageToSky(wcs, point[0], point[1]);
          expect(angleDiffDeg(ra, line.value)).toBeLessThan(1e-6);
        }
      }
    }

    for (let i = 0; i < raLines.length; i++) {
      const a = raLines[i];
      if (a === undefined) continue;
      for (let j = i + 1; j < raLines.length; j++) {
        const b = raLines[j];
        if (b === undefined) continue;
        expect(angleDiffDeg(a.value, b.value)).toBeGreaterThan(1e-6);
      }
    }
  });

  it("zeichnet mit dem Himmelspol im Bild strahlenförmige RA-Linien und geschlossene Dec-Kreise", () => {
    const wcs = tan(1000, 1000, 0, 89.9, 7.2, 0);
    const step = gridSteps(wcs);
    const lines = gridLines(wcs, step);
    const raLines = lines.filter((line) => line.kind === "ra");
    const decLines = lines.filter((line) => line.kind === "dec");

    expect(raLines.length).toBeGreaterThanOrEqual(4);
    expect(decLines.length).toBeGreaterThanOrEqual(2);

    const pole = skyToImage(wcs, 0, 90);
    expect(pole).not.toBeNull();
    if (pole === null) return;

    for (const line of raLines) {
      expect(line.paths.length).toBeGreaterThanOrEqual(1);
      const touchesPole = line.paths.some((path) => {
        const first = path[0];
        const last = path[path.length - 1];
        const dFirst = first !== undefined ? Math.hypot(first[0] - pole[0], first[1] - pole[1]) : Number.POSITIVE_INFINITY;
        const dLast = last !== undefined ? Math.hypot(last[0] - pole[0], last[1] - pole[1]) : Number.POSITIVE_INFINITY;
        return Math.min(dFirst, dLast) < 1e-3;
      });
      expect(touchesPole).toBe(true);
    }

    const innerDecCircles = decLines.filter((line) => line.value >= 89.3);
    expect(innerDecCircles.length).toBeGreaterThanOrEqual(1);
    for (const line of innerDecCircles) {
      expect(line.paths.length).toBe(1);
      const circle = line.paths[0];
      expect(circle).toBeDefined();
      if (circle === undefined) continue;
      const first = circle[0];
      const last = circle[circle.length - 1];
      expect(first).toBeDefined();
      expect(last).toBeDefined();
      if (first === undefined || last === undefined) continue;
      expect(Math.hypot(first[0] - last[0], first[1] - last[1])).toBeLessThan(1e-3);
    }
  });

  it("begrenzt Linien bei winzigen Schritten und bricht bei entarteten Lösungen sauber ab", () => {
    const wcs = tan(1000, 700, 10, 41, 3.6, 0);
    const dense = gridLines(wcs, { raDeg: 1e-6, decDeg: 1e-6 });
    expect(dense.filter((line) => line.kind === "ra").length).toBeLessThanOrEqual(40);
    expect(dense.filter((line) => line.kind === "dec").length).toBeLessThanOrEqual(40);

    const degenerate: Wcs = {
      ...wcs,
      cd: [
        [0, 0],
        [0, 0],
      ],
    };
    expect(gridLines(degenerate, { raDeg: 0.25, decDeg: 0.25 })).toEqual([]);
  });
});

describe("raLabel und decLabel", () => {
  it("formatiert RA-Werte passend zur Schrittweite und klappt 24h auf 0h um", () => {
    expect(raLabel(10.5, 0.25)).toBe("0h 42m");
    expect(raLabel(10.625, (1 / 240) * 30)).toBe("0h 42m 30s");
    expect(raLabel(75, 15)).toBe("5h");
    expect(raLabel(359.999, 0.25)).toBe("0h 00m");
    expect(raLabel(75.75, 0.25)).toBe("5h 03m");
  });

  it("formatiert Dec-Werte mit echtem Minuszeichen, Pluszeichen und ohne Vorzeichen bei 0°", () => {
    expect(decLabel(41.5, 0.5)).toBe("+41° 30′");
    expect(decLabel(-5, 1)).toBe("\u22125°");
    expect(decLabel(0, 1)).toBe("0°");
    expect(decLabel(41.0833333, 1 / 60)).toBe("+41° 05′");
    expect(decLabel(-5 - 20 / 60 - 30 / 3600, 10 / 3600)).toBe("\u22125° 20′ 30″");
    expect(decLabel(-0.5, 0.5)).toBe("\u22120° 30′");
  });
});

describe("scaleBar", () => {
  it("wählt die schöne Länge am nächsten an target unterhalb von max", () => {
    const bar = scaleBar(3.7, 200, 300);
    expect(bar.label).toBe("10′");
    expect(bar.arcsec).toBe(600);
    expect(bar.pixels).toBeCloseTo(600 / 3.7, 5);
    expect(bar.pixels).toBeCloseTo(162.2, 1);
  });

  it("liefert für weite Felder eine Grad-Bezeichnung", () => {
    const bar = scaleBar(100, 200, 300);
    expect(bar.label).toBe("5°");
    expect(bar.arcsec).toBe(18000);
    expect(bar.pixels).toBe(180);
  });

  it("liefert die kleinste Länge, wenn keine unter max passt", () => {
    const bar = scaleBar(0.001, 100, 200);
    expect(bar.label).toBe("1″");
    expect(bar.arcsec).toBe(1);
    expect(bar.pixels).toBe(1000);
  });
});

describe("compass", () => {
  it("liefert bei Norden oben und Osten links north ≈ [0, -1] und east ≈ [-1, 0]", () => {
    const wcs = tan(1000, 1000, 10, 41, 3.6, 0);
    const { north, east } = compass(wcs, 500, 500);

    expect(north[0]).toBeCloseTo(0, 5);
    expect(north[1]).toBeCloseTo(-1, 5);
    expect(east[0]).toBeCloseTo(-1, 5);
    expect(east[1]).toBeCloseTo(0, 5);
    expect(Math.hypot(north[0], north[1])).toBeCloseTo(1, 6);
    expect(Math.hypot(east[0], east[1])).toBeCloseTo(1, 6);
  });

  it("stimmt bei 90° Drehung mit northAngleDeg überein", () => {
    const wcs = tan(1000, 1000, 10, 41, 3.6, 90);
    const { north, east } = compass(wcs, 500, 500);
    const angle = Math.atan2(-north[0], -north[1]) / deg;

    expect(angleDiffDeg(angle, northAngleDeg(wcs))).toBeLessThan(1e-4);
    expect(north[0]).toBeCloseTo(1, 5);
    expect(north[1]).toBeCloseTo(0, 5);
    expect(east[0]).toBeCloseTo(0, 5);
    expect(east[1]).toBeCloseTo(-1, 5);
  });

  it("dreht Osten bei gespiegeltem Bild (umgekehrtes top_down) nach rechts", () => {
    // top_down umgekehrt + 180° gedreht: Norden bleibt oben, Osten zeigt nach rechts (+x).
    const mirroredNorthUp = tan(1000, 1000, 10, 41, 3.6, 180, true);
    const up = compass(mirroredNorthUp, 500, 500);
    expect(up.north[0]).toBeCloseTo(0, 5);
    expect(up.north[1]).toBeCloseTo(-1, 5);
    expect(up.east[0]).toBeCloseTo(1, 5);
    expect(up.east[1]).toBeCloseTo(0, 5);

    // Reines Umkehren von top_down spiegelt die Händigkeit (Osten liegt 90° im Uhrzeigersinn von Norden).
    const flipped = tan(1000, 1000, 10, 41, 3.6, 0, true);
    const fl = compass(flipped, 500, 500);
    const cross = fl.north[0] * fl.east[1] - fl.north[1] * fl.east[0];
    expect(cross).toBeCloseTo(1, 5);
  });

  it("zeigt in Polnähe (|Dec| > 89,9°) zum Pol", () => {
    const wcs = tan(1000, 1000, 0, 89.95, 7.2, 0);
    const pole = skyToImage(wcs, 0, 90);
    expect(pole).not.toBeNull();
    if (pole === null) return;

    const { north, east } = compass(wcs, pole[0] + 20, pole[1]);
    expect(north[0]).toBeCloseTo(-1, 5);
    expect(north[1]).toBeCloseTo(0, 5);
    expect(east[0]).toBeCloseTo(0, 5);
    expect(east[1]).toBeCloseTo(1, 5);
  });
});

describe("clipPath", () => {
  const rect: Rect = { x: 0, y: 0, width: 100, height: 100 };

  it("kürzt eine Strecke quer durch das Rechteck auf den Rand", () => {
    const clipped = clipPath(
      [
        [-50, 50],
        [150, 50],
      ],
      rect,
    );
    expect(clipped).toEqual([
      [
        [0, 50],
        [100, 50],
      ],
    ]);

    const offsetRect: Rect = { x: 10, y: 20, width: 100, height: 80 };
    const diag = clipPath(
      [
        [0, 0],
        [120, 120],
      ],
      offsetRect,
    );
    expect(diag.length).toBe(1);
    const seg = diag[0];
    expect(seg).toBeDefined();
    if (seg === undefined) return;
    expect(seg.length).toBe(2);
    const p0 = seg[0];
    const p1 = seg[1];
    expect(p0).toBeDefined();
    expect(p1).toBeDefined();
    if (p0 === undefined || p1 === undefined) return;
    expect(p0[0]).toBeCloseTo(20, 9);
    expect(p0[1]).toBeCloseTo(20, 9);
    expect(p1[0]).toBeCloseTo(100, 9);
    expect(p1[1]).toBeCloseTo(100, 9);
  });

  it("teilt einen Zug, der das Rechteck verlässt und wieder betritt, in zwei Teilzüge", () => {
    const path: Point[] = [
      [20, 30],
      [80, 30],
      [120, 30],
      [120, 70],
      [80, 70],
      [20, 70],
    ];
    const clipped = clipPath(path, rect);
    expect(clipped).toEqual([
      [
        [20, 30],
        [80, 30],
        [100, 30],
      ],
      [
        [100, 70],
        [80, 70],
        [20, 70],
      ],
    ]);
  });

  it("gibt [] zurück, wenn der Zug ganz außerhalb liegt", () => {
    const clipped = clipPath(
      [
        [-50, -20],
        [-10, 50],
        [-20, 150],
      ],
      rect,
    );
    expect(clipped).toEqual([]);
  });
});
