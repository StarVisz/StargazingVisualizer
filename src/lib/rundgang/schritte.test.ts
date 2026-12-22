import { describe, expect, it } from "vitest";
import { placeBubble, ringAround, tourFor, TOURS } from "./schritte";

const view = { width: 1480, height: 940 };
const bubble = { width: 400, height: 240 };

const overlaps = (a: { left: number; top: number; width: number; height: number }, b: typeof a) =>
  a.left < b.left + b.width && b.left < a.left + a.width && a.top < b.top + b.height && b.top < a.top + a.height;

describe("Rundgänge", () => {
  it("jeder Bereich hat seine Führung mit 2 bis 7 Schritten", () => {
    for (const [id, tour] of Object.entries(TOURS)) {
      expect(tour.id).toBe(id);
      expect(tour.steps.length, id).toBeGreaterThanOrEqual(2);
      expect(tour.steps.length, id).toBeLessThanOrEqual(7);
      if (id !== "haupt") expect(tour.offer, id).toMatch(/\?$/);
    }
  });

  it("kein Text ist zu lang für das Fenster", () => {
    for (const tour of Object.values(TOURS)) {
      for (const step of tour.steps) {
        expect(step.title.length, step.title).toBeLessThanOrEqual(45);
        expect(step.text.join(" ").length, step.title).toBeLessThanOrEqual(330);
      }
    }
  });

  it("eine offene Projektseite geht dem Bereich vor", () => {
    expect(tourFor("bibliothek", true)).toBe("projekt");
    expect(tourFor("planung", false)).toBe("planung");
  });
});

describe("Lage des Fensters", () => {
  it("steht neben der Stelle und immer ganz im Bild", () => {
    const spots = [
      { left: 180, top: 12, width: 80, height: 36 },
      { left: 1420, top: 14, width: 28, height: 28 },
      { left: 30, top: 700, width: 300, height: 200 },
      { left: 1100, top: 130, width: 360, height: 780 },
      { left: 10, top: 100, width: 330, height: 820 },
      { left: 600, top: 400, width: 200, height: 100 },
    ];
    for (const spot of spots) {
      const ring = ringAround(spot, view);
      const { left, top, side } = placeBubble(ring, bubble, view);
      expect(left).toBeGreaterThanOrEqual(0);
      expect(top).toBeGreaterThanOrEqual(0);
      expect(left + bubble.width).toBeLessThanOrEqual(view.width);
      expect(top + bubble.height).toBeLessThanOrEqual(view.height);
      expect(side).not.toBe("innen");
      expect(overlaps(ring, { left, top, ...bubble }), JSON.stringify(spot)).toBe(false);
    }
  });

  it("liegt bei bildfüllenden Stellen darin", () => {
    const ring = ringAround({ left: 0, top: 60, width: 1480, height: 880 }, view);
    expect(ring.left).toBeGreaterThan(0);
    expect(ring.left + ring.width).toBeLessThan(view.width);
    expect(placeBubble(ring, bubble, view).side).toBe("innen");
  });

  it("passt auch in das kleinste Fenster", () => {
    const small = { width: 1080, height: 700 };
    const { left, top } = placeBubble(ringAround({ left: 0, top: 110, width: 1080, height: 300 }, small), { width: 400, height: 290 }, small);
    expect(left).toBeGreaterThanOrEqual(0);
    expect(top + 290).toBeLessThanOrEqual(700);
  });
});
