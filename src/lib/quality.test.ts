import { describe, expect, it } from "vitest";
import { assess, astrobinCsv, countFlags, typicalFwhm } from "./quality";
import type { FrameQuality, LightQuality, SessionRow } from "./types";

const frame = (overrides: Partial<FrameQuality> = {}): FrameQuality => ({
  background: 0.05,
  noise: 0.002,
  stars: 400,
  saturated: 3,
  fwhm: 2.4,
  hfd: 2.5,
  eccentricity: 0.3,
  trails: [],
  pixelScale: 3.738,
  ...overrides,
});

const light = (name: string, quality: FrameQuality | null, extra: Partial<LightQuality> = {}): LightQuality => ({
  lightId: 1,
  fileName: name,
  sizeBytes: 1000,
  night: "2026-12-06",
  startMs: 0,
  filter: "LP",
  exposureS: 20,
  gain: 200,
  camera: "Seestar S30 Pro",
  reachable: true,
  quality,
  error: null,
  rejected: false,
  kept: false,
  ...extra,
});

describe("Auffällige Aufnahmen", () => {
  const normal = Array.from({ length: 10 }, (_, index) => light(`n${index}`, frame({ fwhm: 2.3 + index * 0.02 })));

  it("Unauffällige Reihe ohne Merkmale, FWHM in Bogensekunden", () => {
    const result = assess(normal);
    expect(result.every((entry) => entry.flags.length === 0)).toBe(true);
    expect(result[0]!.fwhm).toBeCloseTo(2.3 * 3.738, 6);
    expect(result[0]!.fwhmArcsec).toBe(true);
  });

  it("Spur, Unschärfe, Wolken, heller Himmel und längliche Sterne", () => {
    const odd = [
      light("spur", frame({ trails: [{ x0: 0, y0: 0, x1: 100, y1: 900 }] })),
      light("unscharf", frame({ fwhm: 3.4 })),
      light("wolken", frame({ stars: 150 })),
      light("hell", frame({ background: 0.09 })),
      light("laenglich", frame({ eccentricity: 0.72 })),
    ];
    const result = assess([...normal, ...odd]);
    const flags = Object.fromEntries(result.map((entry) => [entry.light.fileName, entry.flags]));
    expect(flags["spur"]).toEqual(["spur"]);
    expect(flags["unscharf"]).toEqual(["unscharf"]);
    expect(flags["wolken"]).toEqual(["wolken"]);
    expect(flags["hell"]).toEqual(["hell"]);
    expect(flags["laenglich"]).toEqual(["laenglich"]);
    expect(countFlags(result)).toEqual({ spur: 1, unscharf: 1, wolken: 1, hell: 1, laenglich: 1 });
  });

  it("Reihen werden nach Filter und Belichtung getrennt", () => {
    const broadband = Array.from({ length: 6 }, (_, index) =>
      light(`b${index}`, frame({ background: 0.2, stars: 1200 }), { filter: "IRCUT", exposureS: 10 }),
    );
    const result = assess([...normal, ...broadband]);
    expect(result.every((entry) => entry.flags.length === 0)).toBe(true);
  });

  it("Kleine Reihen melden nur Spuren und längliche Sterne", () => {
    const few = [
      light("a", frame({ fwhm: 2.0 })),
      light("b", frame({ fwhm: 5.0, eccentricity: 0.8 })),
      light("c", frame({ trails: [{ x0: 1, y0: 2, x1: 3, y1: 4 }] })),
    ];
    const flags = assess(few).map((entry) => entry.flags);
    expect(flags).toEqual([[], ["laenglich"], ["spur"]]);
  });

  it("Längliche Sterne relativ zur eigenen Reihe", () => {
    const series = Array.from({ length: 10 }, (_, index) => light(`reihe${index}`, frame({ eccentricity: 0.55 + index * 0.01 })));
    const result = assess([...series, light("leicht", frame({ eccentricity: 0.68 })), light("stark", frame({ eccentricity: 0.8 }))]);
    const flags = Object.fromEntries(result.map((entry) => [entry.light.fileName, entry.flags]));
    expect(flags["leicht"]).toEqual([]);
    expect(flags["stark"]).toEqual(["laenglich"]);
    expect(result.filter((entry) => entry.light.fileName.startsWith("reihe")).every((entry) => !entry.flags.length)).toBe(true);
  });

  it("Nicht gemessene Aufnahmen haben keine Merkmale", () => {
    expect(assess([light("x", null)])).toEqual([
      { light: light("x", null), flags: [], fwhm: null, fwhmArcsec: false, norm: null },
    ]);
  });

  it("SeriesNorm liefert Mediane in Pixeln und robuste Streuung ab fünf Aufnahmen", () => {
    const series = [
      light("s0", frame({ fwhm: 2.0, stars: 300, background: 0.04, eccentricity: 0.2 }), { lightId: 1 }),
      light("s1", frame({ fwhm: 2.2, stars: 350, background: 0.045, eccentricity: 0.25 }), { lightId: 2 }),
      light("s2", frame({ fwhm: 2.4, stars: 400, background: 0.05, eccentricity: 0.3 }), { lightId: 3 }),
      light("s3", frame({ fwhm: 2.6, stars: 450, background: 0.055, eccentricity: 0.35 }), { lightId: 4 }),
      light("s4", frame({ fwhm: 2.8, stars: 500, background: 0.06, eccentricity: 0.4 }), { lightId: 5 }),
      light("unmeasured", null, { lightId: 6 }),
    ];
    const result = assess(series);
    const norm = result[0]!.norm;
    expect(norm).not.toBeNull();
    expect(norm!.count).toBe(5);
    expect(norm!.fwhm).toBeCloseTo(2.4, 10);
    expect(norm!.stars).toBe(400);
    expect(norm!.background).toBeCloseTo(0.05, 10);
    // MAD der Abstände [0.01, 0.005, 0, 0.005, 0.01] ist 0.005, mal 1,4826 = 0,007413
    expect(norm!.backgroundSpread).toBeCloseTo(0.007413, 10);
    expect(norm!.eccentricity).toBeCloseTo(0.3, 10);
    // Entry-FWHM bleibt in Bogensekunden, Norm-FWHM in Pixeln der Datei
    expect(result[0]!.fwhm).toBeCloseTo(2.0 * 3.738, 6);
    expect(result[5]!.flags).toEqual([]);
    expect(result[5]!.norm).toEqual(norm);
  });

  it("Unter fünf gemessenen Aufnahmen ist norm null", () => {
    const four = Array.from({ length: 4 }, (_, index) => light(`f${index}`, frame(), { lightId: index + 1 }));
    expect(assess(four).every((entry) => entry.norm === null)).toBe(true);
  });

  it("Aussortierte Aufnahmen zählen nicht in die Mediane, werden aber gegen die Reihe bewertet", () => {
    const kept = Array.from({ length: 5 }, (_, index) =>
      light(`k${index}`, frame({ fwhm: 2.4, stars: 400, background: 0.05, eccentricity: 0.3 }), { lightId: index + 1 }),
    );
    const rejected = Array.from({ length: 10 }, (_, index) =>
      light(`r${index}`, frame({ fwhm: 9.0, stars: 20, background: 0.5, eccentricity: 0.9 }), {
        lightId: 100 + index,
        rejected: true,
      }),
    );
    const result = assess([...kept, ...rejected]);
    const keptEntries = result.slice(0, 5);
    const rejectedEntries = result.slice(5);

    for (const entry of keptEntries) {
      expect(entry.flags).toEqual([]);
      expect(entry.norm).toEqual({
        count: 5,
        fwhm: 2.4,
        stars: 400,
        background: 0.05,
        backgroundSpread: 0,
        eccentricity: 0.3,
      });
    }
    for (const entry of rejectedEntries) {
      expect(entry.norm).toEqual(keptEntries[0]!.norm);
      expect(entry.flags).toEqual(["unscharf", "wolken", "hell", "laenglich"]);
    }
  });

  it("Aussortierte zählen nicht für die Mindestzahl von fünf Aufnahmen", () => {
    const fourKept = Array.from({ length: 4 }, (_, index) => light(`k${index}`, frame(), { lightId: index + 1 }));
    const threeRejected = Array.from({ length: 3 }, (_, index) =>
      light(`r${index}`, frame({ fwhm: 9.0, eccentricity: 0.8 }), { lightId: 10 + index, rejected: true }),
    );
    const result = assess([...fourKept, ...threeRejected]);
    expect(result.every((entry) => entry.norm === null)).toBe(true);
    expect(result[4]!.flags).toEqual(["laenglich"]);
  });

  it("Zwei Kameras mit gleichem Filter und gleicher Belichtung bilden zwei Reihen", () => {
    const camA = Array.from({ length: 6 }, (_, index) =>
      light(`a${index}`, frame({ fwhm: 2.4, background: 0.05, stars: 400 }), {
        lightId: index + 1,
        camera: "Seestar S30 Pro",
      }),
    );
    const camB = Array.from({ length: 6 }, (_, index) =>
      light(`b${index}`, frame({ fwhm: 4.5, background: 0.25, stars: 1200 }), {
        lightId: 20 + index,
        camera: "Seestar S50",
      }),
    );
    const camBOdd = light("b-odd", frame({ fwhm: 6.5, background: 0.25, stars: 1200 }), {
      lightId: 30,
      camera: "Seestar S50",
    });
    const camNone = Array.from({ length: 6 }, (_, index) =>
      light(`n${index}`, frame({ fwhm: 3.2, background: 0.14, stars: 700 }), {
        lightId: 40 + index,
        camera: null,
      }),
    );

    const result = assess([...camA, ...camB, camBOdd, ...camNone]);
    const byName = Object.fromEntries(result.map((entry) => [entry.light.fileName, entry]));
    expect(camA.every((item) => byName[item.fileName]!.flags.length === 0)).toBe(true);
    expect(camB.every((item) => byName[item.fileName]!.flags.length === 0)).toBe(true);
    expect(camNone.every((item) => byName[item.fileName]!.flags.length === 0)).toBe(true);
    expect(byName["a0"]!.norm?.fwhm).toBeCloseTo(2.4, 10);
    expect(byName["b0"]!.norm?.fwhm).toBeCloseTo(4.5, 10);
    expect(byName["n0"]!.norm?.fwhm).toBeCloseTo(3.2, 10);
    expect(byName["b-odd"]!.flags).toEqual(["unscharf"]);
  });

  it("Verschiedener Gain bildet getrennte Reihen, gerundet auf Hundertstel, auch bei Gain null", () => {
    const low = [
      ...Array.from({ length: 5 }, (_, index) =>
        light(`l${index}`, frame({ background: 0.02 }), { lightId: index + 1, gain: 80 }),
      ),
      light("l-round", frame({ background: 0.02 }), { lightId: 6, gain: 80.004 }),
    ];
    const high = Array.from({ length: 6 }, (_, index) =>
      light(`h${index}`, frame({ background: 0.12 }), { lightId: 20 + index, gain: 200 }),
    );
    const none = Array.from({ length: 6 }, (_, index) =>
      light(`u${index}`, frame({ background: 0.3 }), { lightId: 40 + index, gain: null }),
    );
    const zero = Array.from({ length: 6 }, (_, index) =>
      light(`z${index}`, frame({ background: 0.01 }), { lightId: 60 + index, gain: 0 }),
    );

    const result = assess([...low, ...high, ...none, ...zero]);
    expect(result.every((entry) => entry.flags.length === 0)).toBe(true);
    const byName = Object.fromEntries(result.map((entry) => [entry.light.fileName, entry]));
    expect(byName["l-round"]!.norm?.count).toBe(6);
    expect(byName["l0"]!.norm?.background).toBeCloseTo(0.02, 10);
    expect(byName["h0"]!.norm?.background).toBeCloseTo(0.12, 10);
    expect(byName["u0"]!.norm?.background).toBeCloseTo(0.3, 10);
    expect(byName["z0"]!.norm?.background).toBeCloseTo(0.01, 10);
  });
});

describe("Übliche Halbwertsbreite", () => {
  it("mischt bei gemischten Einheiten nie Pixel und Bogensekunden, Bogensekunden haben Vorrang", () => {
    const arcsecLights = [
      light("a1", frame({ fwhm: 2.0, pixelScale: 3.738 })),
      light("a2", frame({ fwhm: 2.4, pixelScale: 3.738 })),
    ];
    const pixelLights = [2.1, 2.2, 2.3, 2.4, 2.5].map((fwhm, index) =>
      light(`p${index}`, frame({ fwhm, pixelScale: null })),
    );
    const result = typicalFwhm(assess([...arcsecLights, ...pixelLights]));
    expect(result).not.toBeNull();
    expect(result!.arcsec).toBe(true);
    expect(result!.value).toBeCloseTo(2.2 * 3.738, 6);
  });

  it("liefert den Median in Pixeln ohne Bogensekunden, ignoriert Aussortierte und leere Werte", () => {
    const mixed = [
      light("p1", frame({ fwhm: 2.0, pixelScale: null })),
      light("p2", frame({ fwhm: 2.5, pixelScale: null })),
      light("p3", frame({ fwhm: 3.0, pixelScale: null })),
      light("no-fwhm", frame({ fwhm: null, pixelScale: 3.738 })),
      light("rejected-arcsec", frame({ fwhm: 9.0, pixelScale: 3.738 }), { rejected: true }),
    ];
    expect(typicalFwhm(assess(mixed))).toEqual({ value: 2.5, arcsec: false });
    expect(typicalFwhm([])).toBeNull();
    expect(typicalFwhm(assess([light("u", null)]))).toBeNull();
    expect(typicalFwhm(assess([light("r", frame(), { rejected: true })]))).toBeNull();
  });
});

describe("AstroBin-Tabelle", () => {
  const session = (overrides: Partial<SessionRow>): SessionRow => ({
    night: "2026-12-06",
    filter: "LP",
    exposureS: 20,
    gain: 200,
    camera: "Seestar S30 Pro",
    count: 120,
    seconds: 2400,
    tempMinC: 18.2,
    tempMaxC: 21.9,
    first: null,
    last: null,
    sky: null,
    ...overrides,
  });

  it("Kopfzeile, Zeilen nach Datum, Filternummer und mittlere FWHM", () => {
    const sessions = [
      session({ night: "2026-12-07", filter: "IRCUT", exposureS: 10, count: 30, gain: 80 }),
      session({}),
    ];
    const lights = [
      light("a", frame({ fwhm: 2.0 })),
      light("b", frame({ fwhm: 2.5 })),
      light("c", frame({ fwhm: 9.0 }), { night: "2026-12-05" }),
    ];
    const csv = astrobinCsv(sessions, lights, { filters: { LP: "4321" }, sensorTemperature: false });
    expect(csv).toBe(
      ["date,filter,number,duration,binning,gain,meanFwhm", "2026-12-06,4321,120,20,1,200,8.41", "2026-12-07,,30,10,1,80,"].join(
        "\n",
      ),
    );
  });

  it("Sensortemperatur nur auf Wunsch, als ganze Zahl", () => {
    const csv = astrobinCsv([session({})], [], { filters: {}, sensorTemperature: true });
    expect(csv.split("\n")).toEqual([
      "date,filter,number,duration,binning,gain,sensorCooling,meanFwhm",
      "2026-12-06,,120,20,1,200,20,",
    ]);
  });

  it("trennt Zeilen mit gleichem Filter und gleicher Belichtung nach Gain und Kamera (gerundet wie SessionKey)", () => {
    const sessions = [
      session({ gain: 200, camera: "Seestar S50", count: 40 }),
      session({ gain: 80, camera: "Seestar S30 Pro", count: 50 }),
      session({ gain: 200, camera: "Seestar S30 Pro", count: 60 }),
    ];
    const lights = [
      light("g80a", frame({ fwhm: 2.0, pixelScale: 3.0 }), { gain: 80, camera: "Seestar S30 Pro" }),
      light("g80b", frame({ fwhm: 2.5, pixelScale: 3.0 }), {
        exposureS: 20.0000004,
        gain: 80.004,
        camera: "Seestar S30 Pro",
      }),
      light("g200s30", frame({ fwhm: 3.0, pixelScale: 3.0 }), { gain: 200, camera: "Seestar S30 Pro" }),
      light("g200s50", frame({ fwhm: 2.5, pixelScale: 2.0 }), { gain: 200, camera: "Seestar S50" }),
    ];
    const csv = astrobinCsv(sessions, lights, { filters: {}, sensorTemperature: false });
    expect(csv.split("\n")).toEqual([
      "date,filter,number,duration,binning,gain,meanFwhm",
      "2026-12-06,,50,20,1,80,6.75",
      "2026-12-06,,60,20,1,200,9",
      "2026-12-06,,40,20,1,200,5",
    ]);
  });

  it("zählt aussortierte Aufnahmen nicht zur meanFwhm", () => {
    const sessions = [
      session({ night: "2026-12-06", count: 10 }),
      session({ night: "2026-12-07", count: 5 }),
    ];
    const lights = [
      light("ok", frame({ fwhm: 2.0, pixelScale: 3.0 }), { night: "2026-12-06" }),
      light("out1", frame({ fwhm: 10.0, pixelScale: 3.0 }), { night: "2026-12-06", rejected: true }),
      light("out2", frame({ fwhm: 10.0, pixelScale: 3.0 }), { night: "2026-12-06", rejected: true }),
      light("only-out", frame({ fwhm: 5.0, pixelScale: 3.0 }), { night: "2026-12-07", rejected: true }),
    ];
    const csv = astrobinCsv(sessions, lights, { filters: {}, sensorTemperature: false });
    expect(csv.split("\n")).toEqual([
      "date,filter,number,duration,binning,gain,meanFwhm",
      "2026-12-06,,10,20,1,200,6",
      "2026-12-07,,5,20,1,200,",
    ]);
  });

  it("hält Gain null von Gain 0 getrennt und lässt die Spalte bei null leer", () => {
    const sessions = [
      session({ gain: 0, count: 20 }),
      session({ gain: null, count: 10 }),
    ];
    const lights = [
      light("none", frame({ fwhm: 2.0, pixelScale: 4.0 }), { gain: null }),
      light("zero", frame({ fwhm: 3.0, pixelScale: 4.0 }), { gain: 0 }),
    ];
    const csv = astrobinCsv(sessions, lights, { filters: {}, sensorTemperature: false });
    expect(csv.split("\n")).toEqual([
      "date,filter,number,duration,binning,gain,meanFwhm",
      "2026-12-06,,10,20,1,,8",
      "2026-12-06,,20,20,1,0,12",
    ]);
  });
});
