import { describe, expect, it } from "vitest";
import { separationDeg, type Sky } from "../sky/wcs";
import {
  frameAt,
  toHorizontal,
  toSky,
  type HorizonFrame,
  type Vec3,
} from "./horizont";

const DEG = Math.PI / 180;
const SIDEREAL_DAY_MS = 86_164_090.5;
/** Die Referenzrichtungen haben vier Nachkommastellen, der Testrahmen ist deshalb nur auf etwa 4e-6° rechtwinklig. */
const GENAU = 1e-5;

/** Kürzester Winkelabstand zweier Winkel in Grad (0..180), auch über 0°/360° hinweg. */
function angleDiffDeg(a: number, b: number): number {
  const diff = Math.abs(a - b) % 360;
  return diff > 180 ? 360 - diff : diff;
}

function unitFromSky(raDeg: number, decDeg: number): Vec3 {
  const ra = raDeg * DEG;
  const dec = decDeg * DEG;
  const cosDec = Math.cos(dec);
  return [cosDec * Math.cos(ra), cosDec * Math.sin(ra), Math.sin(dec)];
}

function cross(a: Vec3, b: Vec3): Vec3 {
  return [
    a[1] * b[2] - a[2] * b[1],
    a[2] * b[0] - a[0] * b[2],
    a[0] * b[1] - a[1] * b[0],
  ];
}

function normalize(v: Vec3): Vec3 {
  const len = Math.hypot(v[0], v[1], v[2]);
  return [v[0] / len, v[1] / len, v[2] / len];
}

/** Referenz-Rahmen für den erfundenen Ort 50,0° N, 10,0° O am 2026-12-19 um 21:00 UTC. */
function referenceFrame(): HorizonFrame {
  const north = unitFromSky(233.2267, 40.0918);
  const east = unitFromSky(143.1256, 0.1201);
  const up = normalize(cross(east, north));
  const cosLat = Math.cos(50 * DEG);
  const sinLat = Math.sin(50 * DEG);
  const axis = normalize([
    north[0] * cosLat + up[0] * sinLat,
    north[1] * cosLat + up[1] * sinLat,
    north[2] * cosLat + up[2] * sinLat,
  ]);
  return {
    unixMs: Date.parse("2026-12-19T21:00:00Z"),
    east,
    north,
    up,
    axis,
  };
}

describe("Horizont-Koordinaten", () => {
  it("trifft alle Referenzrichtungen aus der Tabelle auf 0,01° genau", () => {
    const frame = referenceFrame();
    const table: readonly [az: number, alt: number, ra: number, dec: number][] = [
      [0, 0, 233.2267, 40.0918],
      [90, 0, 143.1256, 0.1201],
      [180, 0, 53.2267, -40.0918],
      [270, 0, 323.1256, -0.1201],
      [135, 35, 88.6037, 3.8403],
      [300, 60, 3.2562, 55.3474],
    ];

    for (const [az, alt, expectedRa, expectedDec] of table) {
      const sky = toSky(frame, az, alt);
      expect(sky[0]).toBeGreaterThanOrEqual(0);
      expect(sky[0]).toBeLessThan(360);
      expect(angleDiffDeg(sky[0], expectedRa)).toBeLessThan(0.01);
      expect(Math.abs(sky[1] - expectedDec)).toBeLessThan(0.01);

      const back = toHorizontal(frame, [expectedRa, expectedDec]);
      expect(angleDiffDeg(back.azimuth, az)).toBeLessThan(0.01);
      expect(Math.abs(back.altitude - alt)).toBeLessThan(0.01);
    }
  });

  it("dreht den Rahmen mit frameAt richtig zu M 42, M 81 und M 31", () => {
    const base = referenceFrame();

    const m42 = toHorizontal(frameAt(base, Date.parse("2026-12-19T23:02:00Z")), [83.8221, -5.3911]);
    expect(Math.abs(m42.altitude - 34.63)).toBeLessThan(0.1);
    expect(angleDiffDeg(m42.azimuth, 179.9)).toBeLessThan(0.5);

    const m81 = toHorizontal(frameAt(base, Date.parse("2026-12-20T03:22:00Z")), [148.8882, 69.0653]);
    expect(Math.abs(m81.altitude - 71.06)).toBeLessThan(0.1);
    expect(angleDiffDeg(m81.azimuth, 0)).toBeLessThan(0.5);

    const m31 = toHorizontal(frameAt(base, Date.parse("2026-12-19T18:10:00Z")), [10.6847, 41.269]);
    expect(Math.abs(m31.altitude - 81.42)).toBeLessThan(0.1);
    expect(angleDiffDeg(m31.azimuth, 180.2)).toBeLessThan(2);
  });

  it("kehrt toSky und toHorizontal hin und zurück exakt um", () => {
    const frame = referenceFrame();
    const azimuths = [0, 27.5, 90, 180, 245.3, 359.5];
    const altitudes = [-35, 0, 12.5, 45, 78.2];

    for (const az of azimuths) {
      for (const alt of altitudes) {
        const sky = toSky(frame, az, alt);
        const hor = toHorizontal(frame, sky);
        expect(angleDiffDeg(hor.azimuth, az)).toBeLessThan(GENAU);
        expect(Math.abs(hor.altitude - alt)).toBeLessThan(GENAU);
      }
    }

    const skies: readonly Sky[] = [
      [0.01, 10],
      [359.99, -20],
      [88.6, 3.84],
      [210, 75],
    ];
    for (const sky of skies) {
      const hor = toHorizontal(frame, sky);
      const back = toSky(frame, hor.azimuth, hor.altitude);
      expect(separationDeg(sky, back)).toBeLessThan(GENAU);
    }
  });

  it("hält den Rahmen bei gleichem Zeitpunkt fest und nach einem Sterntag auf 0,001° gleich", () => {
    const frame = referenceFrame();

    const same = frameAt(frame, frame.unixMs);
    expect(same).toEqual(frame);

    const oneSiderealDayLater = frameAt(frame, frame.unixMs + SIDEREAL_DAY_MS);
    expect(oneSiderealDayLater.axis).toEqual(frame.axis);

    for (const [az, alt] of [
      [0, 0],
      [90, 0],
      [180, 0],
      [270, 0],
      [0, 90],
    ] as const) {
      expect(separationDeg(toSky(frame, az, alt), toSky(oneSiderealDayLater, az, alt))).toBeLessThan(0.001);
    }
  });
});
