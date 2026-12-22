import { describe, expect, it } from "vitest";
import { angularSize, bytes, distance, duration, nightLabel } from "./format";

describe("Anzeigeformate", () => {
  it("Dauer", () => {
    expect([30, 2700, 3600, 25320].map(duration)).toEqual(["30 s", "45 min", "1 h", "7 h 2 min"]);
  });
  it("Größen wie im Explorer", () => {
    expect([512, 16594560, 19_978_519_347, 1_000_000_000_000].map(bytes)).toEqual([
      "512 Bytes",
      "16 MB",
      "18,6 GB",
      "931 GB",
    ]);
  });
  it("Entfernungen", () => {
    expect([440, 7501, 24_000, 2_435_000, 41_500_000].map(distance)).toEqual([
      "≈ 440 Lj",
      "≈ 7,5 Tsd. Lj",
      "≈ 24 Tsd. Lj",
      "≈ 2,4 Mio. Lj",
      "≈ 42 Mio. Lj",
    ]);
  });
  it("Winkelgrößen", () => {
    expect(angularSize([177.8, 69.7])).toBe("3,0° × 1,2°");
    expect(angularSize([60, 60])).toBe("60′");
    expect(angularSize([0.5, 0.5])).toBe("30″");
  });
  it("Nächte über Monats- und Jahresgrenzen", () => {
    expect(nightLabel("2026-12-05")).toBe("5./6. Dez. 2026");
    expect(nightLabel("2026-12-31")).toBe("31. Dez./1. Jan. 2027");
  });
});
