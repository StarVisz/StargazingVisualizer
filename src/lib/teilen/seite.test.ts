import { describe, expect, it } from "vitest";
import { outside, pageText, safeArea, sharpnessText } from "./seite";
import type { Page } from "./vorgaben";

const story: Page = {
  width: 1080,
  height: 1920,
  bleed: 0,
  trim: { x: 0, y: 0, width: 1080, height: 1920 },
  dpi: null,
  covered: [
    { x: 0, y: 0, width: 1080, height: 250 },
    { x: 0, y: 1613, width: 1080, height: 307 },
  ],
};
const a4: Page = {
  width: 2550,
  height: 3578,
  bleed: 35,
  trim: { x: 35, y: 35, width: 2480, height: 3508 },
  dpi: 300,
  covered: [],
};

describe("Flächen der Exportseite", () => {
  it("hält verdeckte Streifen frei", () => {
    expect(safeArea(story)).toEqual({ x: 0, y: 250, width: 1080, height: 1363 });
    expect(outside(story, safeArea(story))).toEqual([
      [0, 0, 1080, 250],
      [0, 1613, 1080, 1920],
    ]);
  });

  it("hält im Druck 4 mm Abstand zur Schnittkante", () => {
    expect(safeArea(a4)).toEqual({ x: 82, y: 82, width: 2386, height: 3414 });
    expect(outside(a4, safeArea(a4))).toHaveLength(4);
  });

  it("nennt Maße und Schärfe in Worten", () => {
    expect(pageText(story)).toBe("1080 × 1920 px");
    expect(pageText(a4)).toBe("2550 × 3578 px, 21 × 29,7 cm mit 3 mm Beschnitt");
    expect(sharpnessText({ level: "gut", dpi: null, enlarged: 0.4, largestCm: null })).toBeNull();
    expect(sharpnessText({ level: "weich", dpi: null, enlarged: 1.84, largestCm: null })).toBe(
      "Der Ausschnitt wird 1,8-fach vergrößert und wirkt etwas weich.",
    );
    expect(sharpnessText({ level: "unscharf", dpi: 86.7, enlarged: 3.46, largestCm: [9, 12.5] })).toBe(
      "Nur 87 dpi. Der Druck wird deutlich unscharf. Scharf bleibt dieser Ausschnitt bis etwa 9 × 12,5 cm.",
    );
  });
});
