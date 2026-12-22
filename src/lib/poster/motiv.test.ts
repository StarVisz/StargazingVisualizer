import { describe, expect, it } from "vitest";
import { skyToImage, type Wcs } from "../sky/wcs";
import { motifOf } from "./motiv";

/** Norden oben, 3,68″ je Pixel wie beim Seestar. */
function field(ra: number, dec: number, width: number, height: number): Wcs {
  const s = 3.68 / 3600;
  return { width, height, crval: [ra, dec], crpix: [width / 2 + 0.5, height / 2 + 0.5], cd: [[-s, 0], [0, s]], sip: null, top_down: false };
}
const galaxy = (id: string, ra: number, dec: number, magnitude: number, size: number) => ({
  id,
  kind: "galaxy",
  ra,
  dec,
  magnitude,
  sizeArcmin: [size, size / 2] as [number, number],
});

const m65 = galaxy("M65", 169.733, 13.092, 9.32, 7.6);
const m66 = galaxy("M66", 170.063, 12.991, 8.92, 10);
const n3628 = galaxy("NGC3628", 170.071, 13.589, 9.45, 11);

describe("Motiv einer Kachel", () => {
  it("nimmt das ganze Leo-Triplett, nicht nur M 65", () => {
    const wcs = field(169.9, 13.3, 839, 1317);
    const { spot, maxZoom } = motifOf(m65, wcs, [m65, m66, n3628])!;
    expect(maxZoom).toBe(4);
    for (const { ra, dec } of [m65, m66, n3628]) {
      const [x, y] = skyToImage(wcs, ra, dec)!;
      expect(Math.abs(x - spot.x)).toBeLessThan(spot.size / 2);
      expect(Math.abs(y - spot.y)).toBeLessThan(spot.size / 2);
    }
    // Rund 45′ von Rand zu Rand.
    expect((spot.size * 3.68) / 60).toBeGreaterThan(40);
    expect((spot.size * 3.68) / 60).toBeLessThan(50);
  });

  it("lässt schwache, ferne und außerhalb liegende Galaxien weg", () => {
    const needle = galaxy("NGC4244", 184.374, 37.807, 10.18, 16.2);
    const far = galaxy("NGC4214", 183.913, 36.327, 9.77, 7);
    const faint = galaxy("NGC4190", 184.2, 37.6, 13.13, 2);
    const wcs = field(184.374, 37.807, 1576, 2832);
    const { spot } = motifOf(needle, wcs, [needle, far, faint])!;
    expect(spot.x).toBeCloseTo(788, 0);
    expect(spot.y).toBeCloseTo(1416, 0);
    expect((spot.size * 3.68) / 60).toBeCloseTo(16.2, 1);
    expect(motifOf(m65, field(169.733, 13.092, 300, 300), [m66, n3628])!.spot.size * (3.68 / 60)).toBeCloseTo(7.6, 1);
  });

  it("holt Haufen mit Nebel kaum heran und kommt ohne Größe aus", () => {
    const wcs = field(324.7, 57.5, 2154, 3734);
    const elephant = { id: "IC1396", kind: "cluster-nebula", ra: 324.7, dec: 57.5, magnitude: 5.6, sizeArcmin: [14, 4] as [number, number] };
    expect(motifOf(elephant, wcs, [])!.maxZoom).toBe(1.2);
    const star = { id: "Pollux", kind: "star", ra: 324.7, dec: 57.5, magnitude: 1.2, sizeArcmin: null };
    expect(motifOf(star, wcs, [])!.spot.size).toBe(0);
    expect(motifOf({ ...star, ra: 144.7, dec: -57.5 }, wcs, [])).toBeNull();
  });
});
