import { describe, expect, it } from "vitest";
import { levelForZoom, levelSize, overviewLevel, tileBounds, tileGrid, visibleTiles } from "./tiles";

describe("Kachelraster wie in astro-fits", () => {
  it("Maße je Stufe runden auf", () => {
    expect(levelSize(3, 2, 1)).toEqual([2, 1]);
    expect(levelSize(4196, 7531, 2)).toEqual([1049, 1883]);
    expect(tileGrid(4196, 7531, 2)).toEqual([2, 2]);
    expect(tileGrid(4196, 7531, 0)).toEqual([5, 8]);
  });

  it("Übersicht passt in 2048 Pixel", () => {
    expect(overviewLevel(4196, 7531)).toBe(2);
    expect(overviewLevel(13357, 13064)).toBe(3);
    expect(overviewLevel(1, 1)).toBe(0);
  });

  it("Randkacheln enden am Bild", () => {
    expect(tileBounds(4196, 7531, { level: 2, x: 1, y: 1 })).toEqual({ x0: 4096, y0: 4096, x1: 4196, y1: 7531 });
    expect(tileBounds(4196, 7531, { level: 0, x: 0, y: 0 })).toEqual({ x0: 0, y0: 0, x1: 1024, y1: 1024 });
  });

  it("Stufe passt zum Zoom", () => {
    expect(levelForZoom(1, 5)).toBe(0);
    expect(levelForZoom(4, 5)).toBe(0);
    expect(levelForZoom(0.5, 5)).toBe(1);
    expect(levelForZoom(0.3, 5)).toBe(1);
    expect(levelForZoom(0.2, 5)).toBe(2);
    expect(levelForZoom(0.001, 3)).toBe(3);
    expect(levelForZoom(0, 3)).toBe(3);
  });

  it("sichtbare Kacheln, die mittlere zuerst", () => {
    const keys = visibleTiles(4196, 7531, 0, { x0: 1500, y0: 1500, x1: 2600, y1: 2100 });
    expect(keys).toHaveLength(4);
    expect(keys[0]).toEqual({ level: 0, x: 2, y: 1 });
    expect(visibleTiles(4196, 7531, 0, { x0: -500, y0: -500, x1: -10, y1: -10 })).toHaveLength(0);
  });
});
