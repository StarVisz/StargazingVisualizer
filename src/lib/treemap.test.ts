import { describe, expect, it } from "vitest";
import { labelSize, squarify } from "./treemap";

/** Deterministischer Generator (Mulberry32) mit festem Startwert für reproduzierbare Tests. */
function mulberry32(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = Math.imul(state ^ (state >>> 15), 1 | state);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

describe("squarify", () => {
  it("liefert leer bei leerer Eingabe, ungültiger Fläche oder fehlenden positiven Werten", () => {
    expect(squarify([], () => 1, 100, 100)).toEqual([]);
    expect(squarify([1, 2], (x) => x, 0, 100)).toEqual([]);
    expect(squarify([1, 2], (x) => x, 100, 0)).toEqual([]);
    expect(squarify([1, 2], (x) => x, -10, 100)).toEqual([]);
    expect(squarify([1, 2], (x) => x, Number.NaN, 100)).toEqual([]);
    expect(squarify([0, -5, Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY], (x) => x, 100, 100)).toEqual(
      [],
    );
  });

  it("filtert ungültige Werte, sortiert absteigend, erhält Gleichstand und verändert die Eingabe nicht", () => {
    const input = [
      { id: "zero", v: 0 },
      { id: "b1", v: 10 },
      { id: "neg", v: -3 },
      { id: "big", v: 40 },
      { id: "nan", v: Number.NaN },
      { id: "b2", v: 10 },
      { id: "inf", v: Number.POSITIVE_INFINITY },
      { id: "b3", v: 10 },
      { id: "small", v: 5 },
    ];
    const snapshot = input.map((entry) => ({ ...entry }));

    const tiles = squarify(input, (entry) => entry.v, 500, 300);

    expect(tiles.map((tile) => tile.item.id)).toEqual(["big", "b1", "b2", "b3", "small"]);
    expect(input).toEqual(snapshot);
    expect(squarify(input, (entry) => entry.v, 500, 300)).toEqual(tiles);
  });

  it("legt ein Element und vier gleiche Elemente exakt aus", () => {
    expect(squarify(["A"], () => 42, 300, 200)).toEqual([{ item: "A", x: 0, y: 0, width: 300, height: 200 }]);

    const four = squarify(["A", "B", "C", "D"], () => 25, 100, 100);
    expect(four).toEqual([
      { item: "A", x: 0, y: 0, width: 50, height: 50 },
      { item: "B", x: 0, y: 50, width: 50, height: 50 },
      { item: "C", x: 50, y: 0, width: 50, height: 50 },
      { item: "D", x: 50, y: 50, width: 50, height: 50 },
    ]);
  });

  it("trifft das klassische Beispiel aus Bruls, Huizing und van Wijk (2000)", () => {
    const values = [6, 6, 4, 3, 2, 2, 1];
    const tiles = squarify(values, (v) => v, 6, 4);
    expect(tiles.length).toBe(7);

    // Erste Spalte links: zwei 3×2-Kacheln
    expect(tiles[0]).toEqual({ item: 6, x: 0, y: 0, width: 3, height: 2 });
    expect(tiles[1]).toEqual({ item: 6, x: 0, y: 2, width: 3, height: 2 });

    // Jede Kachel hat exakt die ihrem Wert entsprechende Fläche
    for (const tile of tiles) {
      expect(tile.width * tile.height).toBeCloseTo(tile.item, 10);
    }
    // Zweite Reihe oben rechts: 4 und 3 in Höhe 7/3
    expect(tiles[2]!.x).toBeCloseTo(3, 10);
    expect(tiles[2]!.y).toBeCloseTo(0, 10);
    expect(tiles[2]!.height).toBeCloseTo(7 / 3, 10);
    expect(tiles[3]!.x).toBeCloseTo(3 + 12 / 7, 10);
    expect(tiles[3]!.height).toBeCloseTo(7 / 3, 10);
  });

  it("erfüllt alle Flächen-, Überlappungs-, Rand- und Seitenverhältnisregeln für 60 pseudozufällige Werte", () => {
    const rand = mulberry32(20261216);
    const items = Array.from({ length: 60 }, (_, index) => ({
      id: index,
      size: Math.round((0.05 + rand() * rand() * 50) * 1_000_000),
    }));
    const width = 1000;
    const height = 600;
    const totalArea = width * height;
    const totalValue = items.reduce((sum, item) => sum + item.size, 0);

    const tiles = squarify(items, (item) => item.size, width, height);
    expect(tiles.length).toBe(60);

    let areaSum = 0;
    let ratioSum = 0;
    const eps = 1e-9;

    for (const tile of tiles) {
      expect(tile.x).toBeGreaterThanOrEqual(-eps);
      expect(tile.y).toBeGreaterThanOrEqual(-eps);
      expect(tile.width).toBeGreaterThan(0);
      expect(tile.height).toBeGreaterThan(0);
      expect(tile.x + tile.width).toBeLessThanOrEqual(width + eps);
      expect(tile.y + tile.height).toBeLessThanOrEqual(height + eps);

      const area = tile.width * tile.height;
      const expected = totalArea * (tile.item.size / totalValue);
      expect(Math.abs(area - expected) / expected).toBeLessThanOrEqual(0.001);

      areaSum += area;
      ratioSum += Math.max(tile.width / tile.height, tile.height / tile.width);
    }

    expect(areaSum).toBeCloseTo(totalArea, 6);
    expect(ratioSum / tiles.length).toBeLessThan(2);

    // Keine zwei Kacheln überlappen
    for (let i = 0; i < tiles.length; i++) {
      const a = tiles[i]!;
      for (let j = i + 1; j < tiles.length; j++) {
        const b = tiles[j]!;
        const overlapX = Math.min(a.x + a.width, b.x + b.width) - Math.max(a.x, b.x);
        const overlapY = Math.min(a.y + a.height, b.y + b.height) - Math.max(a.y, b.y);
        expect(overlapX <= eps || overlapY <= eps).toBe(true);
      }
    }
  });

  it("verarbeitet 5.000 Einträge unter 50 ms", () => {
    const rand = mulberry32(42);
    const items = Array.from({ length: 5000 }, (_, index) => ({ id: index, bytes: 1000 + Math.floor(rand() * 100_000) }));
    const start = performance.now();
    const tiles = squarify(items, (item) => item.bytes, 1200, 800);
    const elapsedMs = performance.now() - start;

    expect(tiles.length).toBe(5000);
    const totalArea = tiles.reduce((sum, tile) => sum + tile.width * tile.height, 0);
    expect(totalArea).toBeCloseTo(1200 * 800, 3);
    expect(elapsedMs).toBeLessThan(50);
  });
});

describe("labelSize", () => {
  it("gibt unter 46 px Breite oder Höhe sowie bei leerem Namen immer null zurück", () => {
    expect(labelSize("M 31", 45, 200)).toBeNull();
    expect(labelSize("M 31", 200, 45)).toBeNull();
    expect(labelSize("", 200, 200)).toBeNull();
    expect(labelSize("   ", 200, 200)).toBeNull();
    // Höhe 46: 46 - 35 = 11 px < 1,16 * 9,5 = 11,02 px -> null; Höhe 47: 12 px >= 1,16 * 10 = 11,6 px -> 10
    expect(labelSize("M 31", 100, 46)).toBeNull();
    expect(labelSize("M 31", 100, 47)).toBe(10);
  });

  it("begrenzt kleine Kacheln auf 14 px und große auf 20 px", () => {
    expect(labelSize("M 31", 170, 110)).toBe(20);
    expect(labelSize("M 31", 169, 110)).toBe(14);
    expect(labelSize("M 31", 170, 109)).toBe(14);
  });

  it("rundet auf 0,5 px ab und prüft das längste ungeteilte Stück", () => {
    // 16 Zeichen in nutzbaren 160 px: 160 / (16 * 0,54) = 18,5185 -> 18,5 px
    expect(labelSize("Nordamerikanebel", 180, 150)).toBe(18.5);
    // 16 * 0,54 * 9,5 = 82,08 px: passt in 83 px (Breite 103), nicht in 80 px (Breite 100)
    expect(labelSize("Nordamerikanebel", 103, 100)).toBe(9.5);
    expect(labelSize("Nordamerikanebel", 100, 100)).toBeNull();
    // Exakte Grenze 20 * 0,54 * 15 = 162 px in Breite 182 (nutzbar 162 px)
    expect(labelSize("12345678901234567890", 182, 110)).toBe(15);
  });

  it("bricht an Leerzeichen und nach Bindestrichen um und berücksichtigt die Höhe", () => {
    // "Herz- und" (9) + "Seelennebel" (11) in nutzbaren 100 × 45 px: 2 Zeilen bei 14 px -> 2 * 1,16 * 14 = 32,48 <= 45
    expect(labelSize("Herz- und Seelennebel", 120, 80)).toBe(14);
    // Höhe 65 -> nutzbar 30 px: 2 * 1,16 * 13 = 30,16 > 30, 2 * 1,16 * 12,5 = 29,0 <= 30 -> 12,5 px
    expect(labelSize("Herz- und Seelennebel", 120, 65)).toBe(12.5);

    // Umbruch nach Bindestrich: "Leo-" (4) + "Triplett" (8) in nutzbaren 60 px -> 60 / (8 * 0,54) = 13,888 -> 13,5 px
    expect(labelSize("Leo-Triplett", 80, 80)).toBe(13.5);
    // Ohne Bindestrich: 11 Zeichen ungeteilt -> 60 / (11 * 0,54) = 10,101 -> 10 px
    expect(labelSize("LeoTriplett", 80, 80)).toBe(10);

    // Bleibt es einzeilig, fügt der Bindestrich kein Leerzeichen hinzu (12 Zeichen, Höhe erlaubt nur 1 Zeile)
    // 12 * 0,54 * 14 = 90,72 > 90; 12 * 0,54 * 13,5 = 87,48 <= 90 -> 13,5 px
    expect(labelSize("Leo-Triplett", 110, 55)).toBe(13.5);
  });
});
