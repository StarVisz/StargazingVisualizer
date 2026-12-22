import { describe, expect, it } from "vitest";
import {
  type DrawnLabel,
  type Frame,
  type LabelItem,
  categoryOf,
  labelAt,
  minimumScore,
  placeLabels,
  viewScore,
  visibleFieldDeg,
} from "./engine";
import { ellipseOnSky, starText } from "./prepare";

const frame: Frame = {
  zoom: 0.2,
  x: 0,
  y: 0,
  width: 900,
  height: 700,
  imageWidth: 4000,
  imageHeight: 3000,
  degPerPixel: 1.84 / 3600,
};

function item(id: string, base: number, x: number, y: number, size: number | null = 100): LabelItem {
  return { id, category: "nebel", name: id, detail: "NGC 1", base, x, y, size, shapes: [], contour: false, star: false };
}

const measure = () => ({ width: 90, height: 28 });

describe("Beschriftung", () => {
  it("Schwelle steigt mit dem Bildfeld ohne Sprünge", () => {
    expect(minimumScore(0.3)).toBe(30);
    expect(minimumScore(100)).toBe(95);
    let last = minimumScore(0.4);
    for (let field = 0.4; field < 60; field *= 1.05) {
      const score = minimumScore(field);
      expect(score).toBeGreaterThanOrEqual(last);
      expect(score - last).toBeLessThan(2);
      last = score;
    }
  });

  it("sichtbares Bildfeld zählt den leeren Rand nicht mit", () => {
    const whole = { ...frame, zoom: 0.1, x: -1000, y: -500 };
    expect(visibleFieldDeg(whole)).toBeCloseTo(Math.sqrt(4000 * 3000) * frame.degPerPixel, 6);
  });

  it("Größe am Bildschirm verschiebt die Wertung", () => {
    const tiny = item("klein", 60, 0, 0, 5);
    const good = item("gut", 60, 0, 0, 500);
    const huge = item("riesig", 60, 0, 0, 40_000);
    expect(viewScore(tiny, frame, false)).toBe(45);
    expect(viewScore(good, frame, false)).toBe(72);
    expect(viewScore(huge, frame, false)).toBe(35);
    expect(viewScore(good, frame, true)).toBe(78);
    expect(viewScore(item("ohne", 60, 0, 0, null), frame, false)).toBe(60);
  });

  it("Texte überlappen nie und bleiben in der Ansicht", () => {
    const crowd: LabelItem[] = [];
    for (let i = 0; i < 300; i++) crowd.push(item(`o${i}`, 80 + (i % 17), 1000 + ((i * 37) % 2000), 800 + ((i * 53) % 1500)));
    const { placements } = placeLabels(crowd, frame, new Map(), new Set(), measure);
    expect(placements.length).toBeGreaterThan(5);
    for (const [i, a] of placements.entries()) {
      expect(a.box[0]).toBeGreaterThan(0);
      expect(a.box[2]).toBeLessThan(frame.width);
      for (const b of placements.slice(i + 1)) {
        const overlap = a.box[0] < b.box[2] && a.box[2] > b.box[0] && a.box[1] < b.box[3] && a.box[3] > b.box[1];
        expect(overlap).toBe(false);
      }
    }
  });

  it("Wichtigere Namen gewinnen, schwache fallen unter die Schwelle", () => {
    const items = [item("schwach", 20, 2000, 1500), item("stark", 120, 2050, 1500)];
    const { placements, minimum } = placeLabels(items, frame, new Map(), new Set(), measure);
    expect(minimum).toBeGreaterThan(32);
    expect(placements.map((p) => p.item.id)).toEqual(["stark"]);
    expect(placements[0]!.prominent).toBe(true);
  });

  it("höchstens drei Dunkelwolken gleichzeitig", () => {
    const clouds = Array.from({ length: 8 }, (_, i) => ({ ...item(`LDN ${i}`, 130, 600 + i * 400, 1500), category: categoryOf("dark-nebula") }));
    const { placements } = placeLabels(clouds, frame, new Map(), new Set(), measure);
    expect(placements).toHaveLength(3);
  });

  it("ausgeblendete Objektarten erscheinen nicht", () => {
    const dark = { ...item("LDN 1", 120, 2000, 1500), category: categoryOf("dark-nebula") };
    expect(placeLabels([dark], frame, new Map(), new Set(["dunkelwolken"]), measure).placements).toHaveLength(0);
  });

  it("die frühere Richtung wird beibehalten", () => {
    const one = [item("a", 100, 2000, 1500)];
    const first = placeLabels(one, frame, new Map(), new Set(), measure);
    expect(first.placements[0]!.anchor).toBe(0);
    const again = placeLabels(one, frame, new Map([["a", 3]]), new Set(), measure);
    expect(again.placements[0]!.anchor).toBe(3);
  });

  it("Klick: Schrift gewinnt, sonst die nächste Markierung in Reichweite", () => {
    const drawn = (item: LabelItem, radius: number, alpha = 1): DrawnLabel => ({
      placement: { item, score: 100, sx: 0, sy: 0, radius, box: [0, 0, 0, 0], anchor: 0, prominent: false },
      offset: [20, -40, 110, -12],
      alpha,
    });
    // Am Bildschirm: Nebel bei 200/200, Stern bei 230/200, die Schrift jeweils rechts darüber.
    const nebula = drawn(item("nebel", 100, 1000, 1000), 60);
    const star = drawn({ ...item("stern", 90, 1150, 1000, null), star: true }, 8);
    const at = (x: number, y: number, reach?: number) => labelAt([nebula, star], frame, x, y, reach)?.id ?? null;
    expect(at(200, 200)).toBe("nebel");
    expect(at(161, 200)).toBe("nebel");
    expect(at(159, 200)).toBeNull();
    expect(at(222, 200)).toBe("stern");
    expect(at(230, 213)).toBe("nebel");
    // Auf einem Foto zählt nur die Markierung selbst, die Schrift immer.
    expect(at(161, 200, 12)).toBeNull();
    expect(at(189, 200, 12)).toBe("nebel");
    expect(at(217, 170, 12)).toBe("nebel");
    expect(at(215, 170, 12)).toBeNull();
    // Der Rand der Schrift des Nebels liegt näher am Stern, trotzdem gewinnt sie.
    expect(at(230, 190)).toBe("nebel");
    // Halb verblasste Namen reagieren nicht mehr.
    expect(labelAt([drawn(nebula.placement.item, 60, 0.4)], frame, 200, 200)).toBeNull();
  });

  it("gleichnamige Sterne behalten eigene Kennungen", () => {
    const eta = { name: "η Cas", designations: ["24 Cas"], latinNames: [], constellation: "Kassiopeia", ra: 12.27, dec: 57.8, magnitude: 3.4, baseScore: 50 };
    const [first, second] = [starText(eta), starText({ ...eta, ra: 12.28, magnitude: null })];
    expect(first.id).not.toBe(second.id);
    expect([first.detail, second.detail]).toEqual(["3,4 mag", "24 Cas"]);
  });

  it("Ellipse ohne Lagewinkel wird ein Kreis mit der großen Achse", () => {
    const points = ellipseOnSky({ ra: 10, dec: 0, sizeArcmin: [60, 20], positionAngle: null });
    for (const [ra, dec] of points) expect(Math.hypot(ra - 10, dec)).toBeCloseTo(0.5, 6);
    const tilted = ellipseOnSky({ ra: 10, dec: 0, sizeArcmin: [60, 20], positionAngle: 90 });
    expect(tilted[0]![0] - 10).toBeCloseTo(0.5, 6);
    expect(tilted[0]![1]).toBeCloseTo(0, 6);
  });
});
