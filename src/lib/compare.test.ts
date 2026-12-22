import { describe, expect, it } from "vitest";
import { align } from "./compare";
import { imageToSky, skyToImage, type Wcs } from "./sky/wcs";

const deg = Math.PI / 180;

/** TAN-Lösung mit Drehung und Maßstab, ohne SIP. */
function tan(width: number, height: number, ra: number, dec: number, arcsec: number, rotation: number, topDown = false): Wcs {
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

describe("Versionsvergleich", () => {
  const a = tan(2000, 3000, 314.7, 44.3, 3.7, 0);

  it("legt ein gedrehtes, anders skaliertes und verschobenes Bild deckungsgleich", () => {
    const b = tan(1500, 1200, 314.75, 44.25, 5.1, 30, true);
    const result = align(a, [2000, 3000], b, [1500, 1200]);
    expect(result).not.toBeNull();
    expect(result!.residual).toBeLessThan(0.5);
    for (const [u, v] of [
      [100, 100],
      [750, 600],
      [1400, 1100],
    ] as const) {
      const [ra, dec] = imageToSky(b, u, v);
      const expected = skyToImage(a, ra, dec)!;
      const [ta, tb, tc, td, te, tf] = result!.transform;
      const x = ta * u + tc * v + te;
      const y = tb * u + td * v + tf;
      expect(Math.hypot(x - expected[0], y - expected[1])).toBeLessThan(0.5);
    }
    expect(result!.overlap).toBeGreaterThan(0);
  });

  it("verkleinerte Vorschauen ergeben dieselbe Lage", () => {
    const b = tan(2000, 3000, 314.7, 44.3, 3.7, 0);
    const result = align(a, [1000, 1500], b, [500, 750])!;
    // B hat halbe Größe von A: Bildpunkt (u, v) von B liegt bei (2u, 2v) in A.
    const [ta, tb, tc, td, te, tf] = result.transform;
    expect(ta).toBeCloseTo(2, 3);
    expect(td).toBeCloseTo(2, 3);
    expect(Math.abs(tb) + Math.abs(tc)).toBeLessThan(1e-3);
    expect(Math.abs(te) + Math.abs(tf)).toBeLessThan(0.6);
    expect(result.overlap).toBe(1);
  });

  it("findet einen kleinen Ausschnitt in einem großen Mosaik", () => {
    const mosaic = tan(7000, 7000, 314.7, 44.3, 3.7, 0);
    const small = tan(400, 400, 315.0, 44.6, 3.7, 20);
    const result = align(mosaic, [7000, 7000], small, [400, 400])!;
    expect(result).not.toBeNull();
    expect(result.residual).toBeLessThan(0.1);
    const [x, y] = skyToImage(mosaic, ...imageToSky(small, 200, 200))!;
    const [ta, tb, tc, td, te, tf] = result.transform;
    expect(Math.hypot(ta * 200 + tc * 200 + te - x, tb * 200 + td * 200 + tf - y)).toBeLessThan(0.1);
  });

  it("ohne Überlappung gibt es keine Lage", () => {
    const far = tan(2000, 3000, 120, -10, 3.7, 0);
    expect(align(a, [2000, 3000], far, [2000, 3000])).toBeNull();
  });
});
