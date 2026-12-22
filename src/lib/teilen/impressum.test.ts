import { describe, expect, it } from "vitest";
import { planCompare, compareFoot } from "../vergleich/zeichnen";
import { planPoster, posterFoot, type PosterStyle } from "../poster/zeichnen";
import { imprintText, type Use } from "../quellen";
import { planImprint } from "./impressum";
import { safeMargin } from "./seite";
import { pageFor, targetOf, TARGETS } from "./vorgaben";

const ALL: Use[] = ["openngc", "simbad", "vizier:VII/20", "iau"];

interface Line {
  text: string;
  left: number;
  right: number;
  top: number;
  bottom: number;
}

/** Zeichenfläche, die Texte mit ihrem Platz mitschreibt. Breite wie bei Inter: gut die halbe Schriftgröße je Zeichen. */
function recorder() {
  const lines: Line[] = [];
  const state = { font: "10px x", textAlign: "left" };
  const size = () => Number(/(\d+(?:\.\d+)?)px/.exec(state.font)![1]);
  const context = {
    ...state,
    save() {},
    restore() {},
    measureText: (text: string) => ({ width: text.length * size() * 0.55 }),
    fillText(text: string, x: number, y: number) {
      const width = text.length * size() * 0.55;
      const left = state.textAlign === "right" ? x - width : x;
      lines.push({ text, left, right: left + width, top: y - size() * 0.75, bottom: y + size() * 0.22 });
    },
  };
  for (const key of ["font", "textAlign"] as const)
    Object.defineProperty(context, key, { get: () => state[key], set: (value: string) => (state[key] = value) });
  return { context: context as unknown as CanvasRenderingContext2D, lines };
}

const NAMES = ["", "© 2026 Erika Mustermann", `© 2026 ${"Sternwarte am Waldrand ".repeat(8)}`];

describe("Fußzeile geteilter Bilder", () => {
  it("bleibt in Breite und angekündigter Höhe, Quellen immer vollständig", () => {
    for (const width of [380, 484, 601, 936, 984, 1128, 1688])
      for (const copyright of NAMES)
        for (const stacked of [false, true]) {
          const { context, lines } = recorder();
          const imprint = planImprint(context, copyright, ALL, width, { copyrightSize: 16, creditSize: 13, stacked, most: 6 });
          imprint.draw(context, 100, 500);
          const label = `${width} ${copyright.slice(0, 20)} ${stacked}`;
          const credits = lines.filter(({ text }) => !text.startsWith("©"));
          expect(credits.map(({ text }) => text).join(" "), label).toBe(imprintText(ALL));
          for (const line of lines) {
            expect(line.left, label).toBeGreaterThanOrEqual(100 - 0.01);
            expect(line.right, label).toBeLessThanOrEqual(100 + width + 0.01);
            expect(line.top, label).toBeGreaterThanOrEqual(499);
            expect(line.bottom, label).toBeLessThanOrEqual(500 + imprint.height + 1);
          }
          const name = lines.find(({ text }) => text.startsWith("©") && text.includes("2026"));
          for (const credit of name ? credits : [])
            expect(credit.left >= name!.right || credit.top >= name!.bottom - 1, `${label}: ${credit.text}`).toBe(true);
        }
  });

  it("ohne Quellen steht nur der Name da, ohne beides nichts", () => {
    const { context, lines } = recorder();
    planImprint(context, NAMES[1]!, [], 900, { copyrightSize: 16, creditSize: 13 }).draw(context, 0, 0);
    expect(lines.map(({ text }) => text)).toEqual([NAMES[1]]);
    expect(planImprint(context, "", [], 900, { copyrightSize: 16, creditSize: 13 }).height).toBe(0);
  });

  it("auf Poster und Vergleichstafel liegt sie unter den Bildern und über der Schnittkante", () => {
    for (const target of TARGETS.filter(({ print, group }) => print || group === "instagram"))
      for (const landscape of target.print ? [false, true] : [false])
        for (const copyright of NAMES) {
          const page = pageFor(targetOf(target.id), 1, 1, landscape);
          const text = { copyright, uses: new Set(ALL) };
          const { context } = recorder();
          const label = `${target.id} ${landscape} ${copyright.slice(0, 12)}`;
          for (const style of ["mosaik", "serie"] as PosterStyle[]) {
            const foot = posterFoot(context, page, style, text).height;
            for (const part of style === "serie" ? [1, 2] : [0]) {
              const sheet = planPoster(page, style, 17, 0.6, part, foot);
              const lowest = Math.max(...sheet.tiles.map(({ rect }) => rect.y + rect.height));
              expect(lowest, `${label} ${style}`).toBeLessThanOrEqual(sheet.height - 24 - foot);
              expect(24 * sheet.scale, `${label} ${style}`).toBeGreaterThanOrEqual(safeMargin(page) * 0.9);
            }
          }
          for (const style of ["neben", "geteilt"] as const) {
            const foot = compareFoot(context, page, style, text).height;
            const sheet = planCompare(page, style, foot);
            const covered = page.covered.find((strip) => strip.y > 0);
            const floor = covered ? (covered.y - page.trim.y) / sheet.scale : sheet.height;
            expect(sheet.bottom + foot, `${label} ${style}`).toBeLessThanOrEqual(floor - 24 + 0.01);
            if (style === "neben") expect(sheet.panes[0]!.height, label).toBeGreaterThan(sheet.height * 0.4);
          }
        }
  });
});
