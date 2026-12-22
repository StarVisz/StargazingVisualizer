import { describe, expect, it } from "vitest";
import {
  PRINT_MARGIN,
  TARGETS,
  pageFor,
  placePicture,
  sharpness,
  targetOf,
  textScale,
} from "./vorgaben";

describe("Exportvorgaben: pageFor", () => {
  it("trifft alle Beispiele für Druck, Instagram, Handy, Verschicken und AstroBin", () => {
    const a4 = pageFor(targetOf("druck-a4"), 4376, 7171, false);
    expect(a4).toEqual({
      width: 2550,
      height: 3578,
      bleed: 35,
      trim: { x: 35, y: 35, width: 2480, height: 3508 },
      dpi: 300,
      covered: [],
    });

    const a4Land = pageFor(targetOf("druck-a4"), 4376, 7171, true);
    expect(a4Land.width).toBe(3578);
    expect(a4Land.height).toBe(2550);
    expect(a4Land.trim).toEqual({ x: 35, y: 35, width: 3508, height: 2480 });
    expect(a4Land.bleed).toBe(35);
    expect(a4Land.dpi).toBe(300);

    const a3 = pageFor(targetOf("druck-a3"), 4376, 7171, false);
    expect(a3.trim).toEqual({ x: 35, y: 35, width: 3508, height: 4961 });
    expect(a3.width).toBe(3578);
    expect(a3.height).toBe(5031);

    const cm30x40 = pageFor(targetOf("druck-30x40"), 4376, 7171, false);
    expect(cm30x40.trim).toEqual({ x: 35, y: 35, width: 3543, height: 4724 });
    expect(cm30x40.width).toBe(3613);
    expect(cm30x40.height).toBe(4794);

    const insta = pageFor(targetOf("instagram-4x5"), 4376, 7171, true);
    expect(insta).toEqual({
      width: 1080,
      height: 1350,
      bleed: 0,
      trim: { x: 0, y: 0, width: 1080, height: 1350 },
      dpi: null,
      covered: [],
    });

    const handy = pageFor(targetOf("handy"), 4376, 7171, false);
    expect(handy.width).toBe(1440);
    expect(handy.height).toBe(3120);
    expect(handy.covered).toEqual([
      { x: 0, y: 0, width: 1440, height: 749 },
      { x: 0, y: 2808, width: 1440, height: 312 },
    ]);

    const sendLarge = pageFor(targetOf("verschicken"), 4376, 7171, false);
    expect(sendLarge.width).toBe(1250);
    expect(sendLarge.height).toBe(2048);

    const sendSmall = pageFor(targetOf("verschicken"), 737, 1311, false);
    expect(sendSmall.width).toBe(737);
    expect(sendSmall.height).toBe(1311);

    const astrobin = pageFor(targetOf("astrobin"), 4376, 7171, false);
    expect(astrobin.width).toBe(4376);
    expect(astrobin.height).toBe(7171);
  });

  it("hält für jedes Ziel ganze Pixel, Beschnitt, Ausrichtung, Nicht-Vergrößern und 1 × 10000 ein", () => {
    const sizes: readonly [number, number][] = [
      [4376, 7171],
      [737, 1311],
      [1, 10000],
      [10000, 1],
    ];

    for (const target of TARGETS) {
      for (const [imgW, imgH] of sizes) {
        const portrait = pageFor(target, imgW, imgH, false);
        const landscape = pageFor(target, imgW, imgH, true);

        for (const page of [portrait, landscape]) {
          expect(Number.isInteger(page.width)).toBe(true);
          expect(Number.isInteger(page.height)).toBe(true);
          expect(Number.isInteger(page.bleed)).toBe(true);
          expect(Number.isInteger(page.trim.x)).toBe(true);
          expect(Number.isInteger(page.trim.y)).toBe(true);
          expect(Number.isInteger(page.trim.width)).toBe(true);
          expect(Number.isInteger(page.trim.height)).toBe(true);

          expect(page.width).toBeGreaterThanOrEqual(1);
          expect(page.height).toBeGreaterThanOrEqual(1);
          expect(page.trim.width).toBeGreaterThanOrEqual(1);
          expect(page.trim.height).toBeGreaterThanOrEqual(1);

          expect(page.trim.x).toBe(page.bleed);
          expect(page.trim.y).toBe(page.bleed);
          expect(page.trim.width + 2 * page.bleed).toBe(page.width);
          expect(page.trim.height + 2 * page.bleed).toBe(page.height);

          for (const rect of page.covered) {
            expect(Number.isInteger(rect.x)).toBe(true);
            expect(Number.isInteger(rect.y)).toBe(true);
            expect(Number.isInteger(rect.width)).toBe(true);
            expect(Number.isInteger(rect.height)).toBe(true);
          }

          if (target.print === null && target.size === null) {
            expect(page.width).toBeLessThanOrEqual(imgW);
            expect(page.height).toBeLessThanOrEqual(imgH);
          }
        }

        if (target.upright) {
          expect(landscape.width).toBe(portrait.width);
          expect(landscape.height).toBe(portrait.height);
          expect(landscape.width).toBeLessThanOrEqual(landscape.height);
        } else if (target.print !== null || target.size !== null) {
          expect(portrait.width).toBeLessThanOrEqual(portrait.height);
          expect(landscape.width).toBeGreaterThanOrEqual(landscape.height);
          expect(landscape.width).toBe(portrait.height);
          expect(landscape.height).toBe(portrait.width);
        }
      }
    }
  });
});

describe("Exportvorgaben: placePicture", () => {
  it("trifft die Beispiele für fuellen und ganz", () => {
    const a4 = pageFor(targetOf("druck-a4"), 4376, 7171, false);
    const fill = placePicture(a4, 4376, 7171, "fuellen", 1, null);
    expect(fill.rect).toEqual({ x: 0, y: 0, width: 2550, height: 3578 });
    expect(fill.scale).toBeCloseTo(Math.max(2550 / 4376, 3578 / 7171), 10);

    const insta = pageFor(targetOf("instagram-4x5"), 4376, 7171, false);
    const whole = placePicture(insta, 4376, 7171, "ganz", 1, null);
    expect(whole.scale).toBeCloseTo(1350 / 7171, 10);
    expect(whole.rect.width).toBeCloseTo((4376 * 1350) / 7171, 6);
    expect(whole.rect.width).toBeCloseTo(823.8, 1);
    expect(whole.rect.height).toBeCloseTo(1350, 6);
    expect(whole.rect.x + whole.rect.width / 2).toBeCloseTo(540, 6);
    expect(whole.rect.y + whole.rect.height / 2).toBeCloseTo(675, 6);
  });

  it("lässt bei fuellen nirgends einen Rand, auch mit Zoom 3 und Mitte weit außerhalb", () => {
    const cases: readonly [ReturnType<typeof pageFor>, number, number][] = [
      [pageFor(targetOf("druck-a4"), 4376, 7171, false), 4376, 7171],
      [pageFor(targetOf("druck-a4"), 4376, 7171, true), 4376, 7171],
      [pageFor(targetOf("instagram-4x5"), 2000, 1000, false), 2000, 1000],
      [pageFor(targetOf("handy"), 737, 1311, false), 737, 1311],
    ];
    const centers = [
      null,
      { cx: -50000, cy: -50000 },
      { cx: 50000, cy: 50000 },
      { cx: -10000, cy: 80000 },
    ];

    for (const [page, imgW, imgH] of cases) {
      for (const zoom of [1, 3]) {
        for (const center of centers) {
          const stage = placePicture(page, imgW, imgH, "fuellen", zoom, center);
          expect(stage.rect).toEqual({ x: 0, y: 0, width: page.width, height: page.height });

          const corners: readonly [number, number][] = [
            [0, 0],
            [page.width, 0],
            [0, page.height],
            [page.width, page.height],
          ];
          for (const [px, py] of corners) {
            const ix = stage.cx + (px - (stage.rect.x + stage.rect.width / 2)) / stage.scale;
            const iy = stage.cy + (py - (stage.rect.y + stage.rect.height / 2)) / stage.scale;
            expect(ix).toBeGreaterThanOrEqual(-1e-9);
            expect(ix).toBeLessThanOrEqual(imgW + 1e-9);
            expect(iy).toBeGreaterThanOrEqual(-1e-9);
            expect(iy).toBeLessThanOrEqual(imgH + 1e-9);
          }
        }
      }
    }
  });

  it("setzt das Bild bei ganz mittig ins Endformat und hält im Druck den Rand ein", () => {
    const a4 = pageFor(targetOf("druck-a4"), 4376, 7171, false);
    const margin = Math.min(a4.trim.width, a4.trim.height) * PRINT_MARGIN;

    for (const [imgW, imgH] of [
      [4376, 7171],
      [4000, 2000],
      [2000, 2000],
    ] as const) {
      const stage = placePicture(a4, imgW, imgH, "ganz", 3, { cx: 10, cy: 10 });
      const plain = placePicture(a4, imgW, imgH, "ganz", 1, null);
      expect(stage).toEqual(plain);

      expect(stage.rect.x).toBeGreaterThanOrEqual(a4.trim.x + margin - 1e-9);
      expect(stage.rect.y).toBeGreaterThanOrEqual(a4.trim.y + margin - 1e-9);
      expect(stage.rect.x + stage.rect.width).toBeLessThanOrEqual(a4.trim.x + a4.trim.width - margin + 1e-9);
      expect(stage.rect.y + stage.rect.height).toBeLessThanOrEqual(a4.trim.y + a4.trim.height - margin + 1e-9);

      expect(stage.rect.x + stage.rect.width / 2).toBeCloseTo(a4.trim.x + a4.trim.width / 2, 6);
      expect(stage.rect.y + stage.rect.height / 2).toBeCloseTo(a4.trim.y + a4.trim.height / 2, 6);

      // Mindestens eine Achse füllt den verfügbaren Innenraum exakt aus.
      const touchX = Math.abs(stage.rect.width - (a4.trim.width - 2 * margin)) < 1e-6;
      const touchY = Math.abs(stage.rect.height - (a4.trim.height - 2 * margin)) < 1e-6;
      expect(touchX || touchY).toBe(true);
    }

    const insta = pageFor(targetOf("instagram-4x5"), 3000, 1500, false);
    const screenWhole = placePicture(insta, 3000, 1500, "ganz", 2, { cx: 0, cy: 0 });
    expect(screenWhole.rect.x).toBeCloseTo(0, 6);
    expect(screenWhole.rect.width).toBeCloseTo(1080, 6);
    expect(screenWhole.rect.height).toBeCloseTo(540, 6);
    expect(screenWhole.rect.y + screenWhole.rect.height / 2).toBeCloseTo(675, 6);
  });
});

describe("Exportvorgaben: sharpness und textScale", () => {
  it("trifft die Druckbeispiele mit kleinem und großem Bild", () => {
    const a4 = pageFor(targetOf("druck-a4"), 737, 1311, false);
    const smallFill = placePicture(a4, 737, 1311, "fuellen", 1, null);
    const smallSharp = sharpness(a4, smallFill);
    expect(smallSharp.enlarged).toBeCloseTo(2550 / 737, 6);
    expect(smallSharp.dpi).toBeCloseTo(300 / (2550 / 737), 6);
    expect(smallSharp.level).toBe("unscharf");
    expect(smallSharp.largestCm).toEqual([9, 12.5]);

    const smallWhole = placePicture(a4, 737, 1311, "ganz", 1, null);
    const wholeSharp = sharpness(a4, smallWhole);
    // Bei ganz sind alle 737 × 1311 Bildpixel sichtbar: 9,36 × 16,65 cm -> [9, 16.5].
    expect(wholeSharp.largestCm).toEqual([9, 16.5]);

    const largeFill = placePicture(a4, 4376, 7171, "fuellen", 1, null);
    const largeSharp = sharpness(a4, largeFill);
    expect(largeSharp.dpi).toBe(300);
    expect(largeSharp.level).toBe("gut");
  });

  it("wertet die Grenzen 200 und 150 dpi sowie 1,5 und 2,5 richtig", () => {
    const a4 = pageFor(targetOf("druck-a4"), 4000, 6000, false);
    const makePrintStage = (scale: number) => ({
      rect: { x: 0, y: 0, width: a4.width, height: a4.height },
      scale,
      cx: 1000,
      cy: 1000,
    });

    expect(sharpness(a4, makePrintStage(300 / 200)).level).toBe("gut");
    expect(sharpness(a4, makePrintStage(300 / 199.9)).level).toBe("weich");
    expect(sharpness(a4, makePrintStage(300 / 150)).level).toBe("weich");
    expect(sharpness(a4, makePrintStage(300 / 149.9)).level).toBe("unscharf");

    const insta = pageFor(targetOf("instagram-4x5"), 1080, 1350, false);
    const makeScreenStage = (scale: number) => ({
      rect: { x: 0, y: 0, width: insta.width, height: insta.height },
      scale,
      cx: 540,
      cy: 675,
    });

    const atGood = sharpness(insta, makeScreenStage(1.5));
    expect(atGood).toEqual({ level: "gut", dpi: null, enlarged: 1.5, largestCm: null });
    expect(sharpness(insta, makeScreenStage(1.501)).level).toBe("weich");
    expect(sharpness(insta, makeScreenStage(2.5)).level).toBe("weich");
    expect(sharpness(insta, makeScreenStage(2.501)).level).toBe("unscharf");
  });

  it("rechnet textScale für Instagram 4:5 auf 2,25", () => {
    const target = targetOf("instagram-4x5");
    const page = pageFor(target, 4376, 7171, false);
    expect(target.shortUnits).toBe(480);
    expect(textScale(page, target.shortUnits!)).toBe(2.25);
  });
});
