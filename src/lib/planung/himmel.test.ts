import { describe, expect, it } from "vitest";
import { groundCells, handlePoint, levelAngle, unseenCells } from "./himmel";
import type { HorizonFrame } from "./horizont";
import { S30_PRO } from "./rahmen";
import type { SeenSector } from "./types";

// Erfundener Standort am Nordpol der Rechnung: Zenit bei RA 0°, Dec 50°, Norden zum Himmelspol.
const rad = Math.PI / 180;
const frame: HorizonFrame = {
  unixMs: 0,
  east: [0, 1, 0],
  north: [-Math.sin(50 * rad), 0, Math.cos(50 * rad)],
  up: [Math.cos(50 * rad), 0, Math.sin(50 * rad)],
  axis: [0, 0, 1],
};

describe("Flächen über dem Horizont", () => {
  const empty = Array.from({ length: 36 }, (): SeenSector | null => null);

  it("deckt den Boden lückenlos bis zum Fußpunkt", () => {
    const cells = groundCells();
    const area = cells.reduce((sum, [a0, a1, h0, h1]) => sum + (a1 - a0) * (h1 - h0), 0);
    expect(area).toBeCloseTo(360 * 90);
  });

  it("dunkelt ab, was noch nie fotografiert wurde", () => {
    const area = (cells: ReturnType<typeof unseenCells>) => cells.reduce((sum, [a0, a1, h0, h1]) => sum + (a1 - a0) * (h1 - h0), 0);
    expect(area(unseenCells(empty, false))).toBeCloseTo(360 * 90);
    const seen = empty.map((_, index) => (index === 24 ? { low: 30, high: 70, frames: 100 } : null));
    expect(area(unseenCells(seen, false))).toBeCloseTo(350 * 90 + 10 * 30);
    // Mit Dach ist auch über der höchsten Aufnahme nichts zu sehen.
    expect(area(unseenCells(seen, true))).toBeCloseTo(350 * 90 + 10 * 30 + 10 * 20);
    expect(unseenCells(seen, true).every(([, , h0, h1]) => h1 - h0 <= 15.001)).toBe(true);
  });
});

describe("Ansicht", () => {
  it("richtet den Zenit nach oben aus, nah am Zenit nicht", () => {
    expect(levelAngle([0, 20], frame)).toBeCloseTo(0);
    expect(levelAngle([0, 80], frame)).toBeCloseTo(180);
    // Östlich des Meridians liegt der Zenit in Richtung Westen.
    const angle = levelAngle([60, 30], frame);
    expect(angle).toBeGreaterThan(270);
    expect(angle).toBeLessThan(360);
    expect(levelAngle([0, 51], frame)).toBeNull();
  });

  it("setzt den Drehgriff über die Oberkante", () => {
    // Ebene Karte mit 100 Pixeln je Grad, Osten links
    const toScreen = (ra: number, dec: number): [number, number] => [500 - (((ra + 180) % 360) - 180) * 100, 500 - dec * 100];
    const grip = handlePoint({ toScreen }, { center: [0, 0], rotation: 0, columns: 1, rows: 1, overlap: 0.15 }, S30_PRO);
    expect(grip?.edge[0]).toBeCloseTo(500, 0);
    expect(grip?.handle[1]).toBeLessThan(grip?.edge[1] ?? 0);
    expect(handlePoint({ toScreen: () => null }, { center: [0, 0], rotation: 0, columns: 1, rows: 1, overlap: 0 }, S30_PRO)).toBeNull();
  });
});
