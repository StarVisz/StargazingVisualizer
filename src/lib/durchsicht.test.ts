import { describe, expect, it } from "vitest";
import { lightKey, reason, reasons, reviewList, SEVERITY, typicalFrame } from "./durchsicht";
import type { Assessed, Flag, SeriesNorm } from "./quality";
import type { FrameQuality, LightQuality } from "./types";

const defaultNorm: SeriesNorm = {
  count: 10,
  fwhm: 2.5,
  stars: 1707,
  background: 0.05,
  backgroundSpread: 0.002,
  eccentricity: 0.62,
};

const frame = (overrides: Partial<FrameQuality> = {}): FrameQuality => ({
  background: 0.05,
  noise: 0.002,
  stars: 1707,
  saturated: 2,
  fwhm: 2.5,
  hfd: 2.6,
  eccentricity: 0.62,
  trails: [],
  pixelScale: 3.738,
  ...overrides,
});

const entry = (
  lightId: number,
  fileName: string,
  options: {
    flags?: Flag[];
    norm?: SeriesNorm | null;
    quality?: FrameQuality | null;
    light?: Partial<LightQuality>;
  } = {},
): Assessed => {
  const quality = options.quality === undefined ? frame() : options.quality;
  const light: LightQuality = {
    lightId,
    fileName,
    sizeBytes: 16_000_000,
    night: "2026-12-06",
    startMs: 1_000_000,
    filter: "LP",
    exposureS: 20,
    gain: 200,
    camera: "Seestar S30 Pro",
    reachable: true,
    quality,
    error: null,
    rejected: false,
    kept: false,
    ...options.light,
  };
  const scale = quality?.pixelScale ?? null;
  const fwhm = quality?.fwhm != null ? quality.fwhm * (scale ?? 1) : null;
  return {
    light,
    flags: options.flags ?? [],
    fwhm,
    fwhmArcsec: scale != null,
    norm: options.norm === undefined ? defaultNorm : options.norm,
  };
};

describe("reviewList", () => {
  it("filtert unauffällige, aussortierte und nicht erreichbare Aufnahmen aus", () => {
    const items = [
      entry(1, "ok.fit", { flags: [] }),
      entry(2, "rejected.fit", { flags: ["wolken"], light: { rejected: true } }),
      entry(3, "offline.fit", { flags: ["unscharf"], light: { reachable: false } }),
      entry(4, "keep-a.fit", { flags: ["unscharf", "spur"] }),
      entry(5, "keep-b.fit", { flags: ["wolken"] }),
    ];

    expect(reviewList(items).map((item) => item.light.fileName)).toEqual(["keep-a.fit", "keep-b.fit"]);
    expect(reviewList(items, "spur").map((item) => item.light.fileName)).toEqual(["keep-a.fit"]);
    expect(reviewList(items, "hell")).toEqual([]);
  });

  it("behält Entschiedenes, auch wenn es nicht mehr auffällt oder als behalten gilt", () => {
    const items = [
      entry(1, "moved.fit", { flags: [] }),
      entry(2, "kept.fit", { flags: ["spur"], light: { kept: true } }),
      entry(3, "other.fit", { flags: ["spur"] }),
      entry(4, "gone.fit", { flags: [], light: { reachable: false } }),
      entry(5, "done.fit", { flags: ["spur"], light: { rejected: true } }),
    ];
    const decided = new Set(["moved.fit", "kept.fit", "gone.fit", "done.fit"].map((name) => `${name}|16000000`));
    const names = (flag: Flag | null) =>
      reviewList(items, flag, (light) => decided.has(lightKey(light))).map((item) => item.light.fileName);

    expect(names(null)).toEqual(["kept.fit", "moved.fit", "other.fit"]);
    expect(names("spur")).toEqual(["kept.fit", "other.fit"]);
    expect(reviewList(items).map((item) => item.light.fileName)).toEqual(["other.fit"]);
  });

  it("sortiert jüngste Nacht zuerst, darin startMs aufsteigend (0 vor null), dann Dateiname", () => {
    const items = [
      entry(1, "no-night-b.fit", { flags: ["spur"], light: { night: null, startMs: 10 } }),
      entry(2, "no-night-a.fit", { flags: ["spur"], light: { night: null, startMs: 10 } }),
      entry(3, "old-late.fit", { flags: ["spur"], light: { night: "2026-12-05", startMs: 500 } }),
      entry(4, "new-null.fit", { flags: ["spur"], light: { night: "2026-12-07", startMs: null } }),
      entry(5, "new-zero.fit", { flags: ["spur"], light: { night: "2026-12-07", startMs: 0 } }),
      entry(6, "new-b.fit", { flags: ["spur"], light: { night: "2026-12-07", startMs: 100 } }),
      entry(7, "new-a.fit", { flags: ["spur"], light: { night: "2026-12-07", startMs: 100 } }),
    ];
    const orderBefore = items.map((item) => item.light.lightId);

    const sorted = reviewList(items);

    expect(sorted.map((item) => item.light.fileName)).toEqual([
      "new-zero.fit",
      "new-a.fit",
      "new-b.fit",
      "new-null.fit",
      "old-late.fit",
      "no-night-a.fit",
      "no-night-b.fit",
    ]);
    expect(items.map((item) => item.light.lightId)).toEqual(orderBefore);
  });
});

describe("typicalFrame", () => {
  it("schließt sich selbst, andere Reihe, aussortierte, unerreichbare, auffällige und ohne FWHM aus", () => {
    const odd = entry(1, "odd.fit", { flags: ["unscharf"] });
    const assessed = [
      odd,
      entry(1, "same-id-clone.fit", { flags: [] }),
      entry(2, "other-filter.fit", { light: { filter: "IRCUT" } }),
      entry(3, "other-exp.fit", { light: { exposureS: 10 } }),
      entry(9, "other-gain.fit", { light: { gain: 80 } }),
      entry(10, "other-camera.fit", { light: { camera: "Seestar S50" } }),
      entry(4, "rejected.fit", { light: { rejected: true } }),
      entry(5, "offline.fit", { light: { reachable: false } }),
      entry(6, "flagged.fit", { flags: ["spur"] }),
      entry(7, "no-fwhm.fit", { quality: frame({ fwhm: null }) }),
      entry(8, "unmeasured.fit", { quality: null }),
    ];
    expect(typicalFrame(odd, assessed)).toBeNull();
  });

  it("bevorzugt dieselbe Nacht, sonst andere Nächte", () => {
    const odd = entry(1, "odd.fit", { flags: ["unscharf"], light: { night: "2026-12-07" } });
    const perfectOtherNight = entry(2, "other-perfect.fit", {
      light: { night: "2026-12-06" },
      quality: frame({ fwhm: 2.5, stars: 1707, background: 0.05 }),
    });
    const slightlyOffSameNight = entry(3, "same-night.fit", {
      light: { night: "2026-12-07" },
      quality: frame({ fwhm: 2.7, stars: 1600, background: 0.052 }),
    });

    expect(typicalFrame(odd, [odd, perfectOtherNight, slightlyOffSameNight])?.light.lightId).toBe(3);
    expect(typicalFrame(odd, [odd, perfectOtherNight])?.light.lightId).toBe(2);
  });

  it("wählt kleinste logarithmische Abweichung in Dateipixeln und ist für zwei auffällige derselben Nacht gleich", () => {
    const oddEarly = entry(1, "odd1.fit", { flags: ["unscharf"], light: { startMs: 100 } });
    const oddLate = entry(2, "odd2.fit", { flags: ["hell"], light: { startMs: 900 } });
    // c1 weicht in Sternzahl 10 % ab: |ln(0.9)| ≈ 0.1054
    const c1 = entry(10, "c1.fit", {
      light: { startMs: 500 },
      quality: frame({ fwhm: 2.5, stars: Math.round(1707 * 0.9), background: 0.05 }),
    });
    // c2 weicht in FWHM 4 %, Sternzahl 5 %, Hintergrund 4 % ab: ~0.127 > 0.1054
    const c2 = entry(11, "c2.fit", {
      light: { startMs: 110 },
      quality: frame({ fwhm: 2.6, stars: Math.round(1707 * 1.05), background: 0.052 }),
    });
    // c3 hätte in Bogensekunden ~2.5, in Dateipixeln aber 0.67 -> große Abweichung |ln(0.67/2.5)| ≈ 1.32
    const c3 = entry(12, "c3.fit", {
      light: { startMs: 890 },
      quality: frame({ fwhm: 0.67, stars: 1707, background: 0.05, pixelScale: 3.738 }),
    });

    const all = [oddEarly, oddLate, c1, c2, c3];
    expect(typicalFrame(oddEarly, all)?.light.lightId).toBe(10);
    expect(typicalFrame(oddLate, all)?.light.lightId).toBe(10);
  });

  it("bricht Gleichstand nach zeitlichem Abstand und dann Dateinamen, auch ohne Norm oder mit fehlenden Werten", () => {
    const odd = entry(1, "odd.fit", { flags: ["laenglich"], norm: null, light: { startMs: 1000 } });
    const far = entry(2, "a-far.fit", { norm: null, light: { startMs: 5000 } });
    const nearLate = entry(3, "b-near.fit", { norm: null, light: { startMs: 1200 } });
    const nearEarly = entry(4, "a-near.fit", { norm: null, light: { startMs: 800 } });
    const noTime = entry(5, "0-notime.fit", { norm: null, light: { startMs: null } });

    expect(typicalFrame(odd, [odd, far, nearLate, noTime])?.light.lightId).toBe(3);
    // Gleicher Abstand 200 ms -> Dateiname entscheidet
    expect(typicalFrame(odd, [odd, far, nearLate, nearEarly])?.light.lightId).toBe(4);

    // Ohne startMs am Ziel zählt nur noch Dateiname
    const oddNoTime = entry(6, "odd-nt.fit", { flags: ["laenglich"], norm: null, light: { startMs: null } });
    expect(typicalFrame(oddNoTime, [oddNoTime, nearLate, noTime])?.light.lightId).toBe(5);

    // Nicht positive oder fehlende Werte zählen als 0
    const normZeroBg: SeriesNorm = { ...defaultNorm, background: 0 };
    const oddZeroBg = entry(7, "odd-bg.fit", { flags: ["unscharf"], norm: normZeroBg, light: { startMs: 1000 } });
    const candA = entry(8, "a.fit", {
      norm: normZeroBg,
      light: { startMs: 2000 },
      quality: frame({ fwhm: 2.5, stars: 1707, background: null }),
    });
    const candB = entry(9, "b.fit", {
      norm: normZeroBg,
      light: { startMs: 1100 },
      quality: frame({ fwhm: 2.5, stars: 1707, background: 0.9 }),
    });
    expect(typicalFrame(oddZeroBg, [oddZeroBg, candA, candB])?.light.lightId).toBe(9);
  });
});

describe("reason und reasons", () => {
  it("formatiert alle fünf Merkmale mit Norm und deutschen Zahlen", () => {
    const sample = entry(1, "odd.fit", {
      flags: ["spur", "unscharf", "wolken", "hell", "laenglich"],
      quality: frame({
        fwhm: 3.7, // (3.7 / 2.5 - 1) * 100 = 48 %
        stars: 412,
        eccentricity: 0.81,
        background: 0.069, // (0.069 / 0.05 - 1) * 100 = 38 %
        trails: [{ x0: 0, y0: 0, x1: 10, y1: 10 }],
      }),
    });

    expect(reason(sample, "unscharf")).toBe("Unscharf: Sterne 48 % breiter als üblich");
    expect(reason(sample, "wolken")).toBe("Wenige Sterne: 412 statt üblich 1.707");
    expect(reason(sample, "laenglich")).toBe("Längliche Sterne: 0,81 statt üblich 0,62");
    expect(reason(sample, "hell")).toBe("Heller Himmel: 38 % heller als üblich");
    expect(reason(sample, "spur")).toBe("Spur im Bild, Satellit oder Flugzeug");

    const multiTrail = entry(2, "trails.fit", {
      flags: ["spur"],
      quality: frame({
        trails: [
          { x0: 0, y0: 0, x1: 10, y1: 10 },
          { x0: 1, y0: 0, x1: 11, y1: 10 },
          { x0: 2, y0: 0, x1: 12, y1: 10 },
        ],
      }),
    });
    expect(reason(multiTrail, "spur")).toBe("3 Spuren im Bild, Satelliten oder Flugzeuge");
  });

  it("rundet Prozente auf mindestens 1 % und nutzt ohne Norm oder Wert die Kurzform", () => {
    const tiny = entry(1, "tiny.fit", {
      quality: frame({ fwhm: 2.505, background: 0.0501 }),
    });
    expect(reason(tiny, "unscharf")).toBe("Unscharf: Sterne 1 % breiter als üblich");
    expect(reason(tiny, "hell")).toBe("Heller Himmel: 1 % heller als üblich");

    const noNorm = entry(2, "nonorm.fit", { norm: null, quality: frame({ fwhm: 3.7, stars: 412, eccentricity: 0.81 }) });
    expect(reason(noNorm, "unscharf")).toBe("Unscharf");
    expect(reason(noNorm, "wolken")).toBe("Wenige Sterne");
    expect(reason(noNorm, "laenglich")).toBe("Längliche Sterne");
    expect(reason(noNorm, "hell")).toBe("Heller Himmel");
    expect(reason(noNorm, "spur")).toBe("Spur im Bild, Satellit oder Flugzeug");

    const missingValues = entry(3, "missing.fit", {
      quality: frame({ fwhm: null, eccentricity: null, background: null }),
    });
    expect(reason(missingValues, "unscharf")).toBe("Unscharf");
    expect(reason(missingValues, "laenglich")).toBe("Längliche Sterne");
    expect(reason(missingValues, "hell")).toBe("Heller Himmel");
  });

  it("liefert reasons in der Reihenfolge SEVERITY und leer ohne Merkmal", () => {
    expect(SEVERITY).toEqual(["wolken", "unscharf", "laenglich", "hell", "spur"]);
    expect(reasons(entry(1, "clean.fit", { flags: [] }))).toEqual([]);

    const multi = entry(2, "multi.fit", {
      flags: ["spur", "hell", "unscharf", "laenglich", "wolken"],
      quality: frame({
        fwhm: 3.7,
        stars: 412,
        eccentricity: 0.81,
        background: 0.069,
        trails: [{ x0: 0, y0: 0, x1: 5, y1: 5 }],
      }),
    });
    expect(reasons(multi)).toEqual([
      "Wenige Sterne: 412 statt üblich 1.707",
      "Unscharf: Sterne 48 % breiter als üblich",
      "Längliche Sterne: 0,81 statt üblich 0,62",
      "Heller Himmel: 38 % heller als üblich",
      "Spur im Bild, Satellit oder Flugzeug",
    ]);
  });
});
