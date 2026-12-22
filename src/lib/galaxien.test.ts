import { describe, expect, it } from "vitest";
import { byBrightness, catalogColor, isGalaxy, sheetSize, shortName, tileSide, zText } from "./galaxien";
import type { Galaxy } from "./types";

const galaxy = (overrides: Partial<Galaxy>): Galaxy => ({
  name: "X",
  ra: 0,
  dec: 0,
  kind: "G",
  z: null,
  zUnc: null,
  zSpectroscopic: null,
  distanceMpc: null,
  diameterArcsec: null,
  axisRatio: null,
  positionAngle: null,
  magKs: null,
  ...overrides,
});

describe("Galaxien-Tafel", () => {
  it("Namen wie in der Vorlage", () => {
    expect(shortName("MESSIER 110")).toBe("M110");
    expect(shortName("MESSIER 031")).toBe("M31");
    expect(shortName("2MASX J00372055+4238419")).toBe("2MASXJ00372055+4238419");
    expect(shortName("MCG +07-02-009")).toBe("MCG+07-02-009");
    expect(zText(0.01805)).toBe("z= 0.01805");
    expect(shortName("MRK 0957")).toBe("Mrk957");
    expect(shortName("2MFGC 00511")).toBe("2MFGC511");
    expect(shortName("UGC 00394")).toBe("UGC394");
  });

  it("Farben je Katalog", () => {
    expect(catalogColor("MESSIER 110")).toBe("#5d8fe0");
    expect(catalogColor("MCG +07-02-009")).toBe("#9b7fd8");
    expect(catalogColor("2MASX J00372055+4238419")).toBe("#a87a62");
    expect(catalogColor("WISEA J003839.38+413812.0")).toBe("#c8b48a");
  });

  it("Hellste zuerst, ohne Helligkeit zuletzt", () => {
    const sorted = [galaxy({ name: "b", magKs: 12 }), galaxy({ name: "a" }), galaxy({ name: "c", magKs: 3 })].toSorted(byBrightness);
    expect(sorted.map((g) => g.name)).toEqual(["c", "b", "a"]);
  });

  it("Ausschnitte und Tafelgröße", () => {
    expect(tileSide(galaxy({}), 3.7, 2000, 3000)).toBe(64);
    expect(tileSide(galaxy({ diameterArcsec: 370 }), 3.7, 2000, 3000)).toBe(200);
    expect(tileSide(galaxy({ diameterArcsec: 1e6 }), 3.7, 2000, 3000)).toBe(2000);
    expect(sheetSize(10)).toEqual([1764, 192]);
    expect(sheetSize(11)[1]).toBe(374);
  });
});

describe("Auswahl", () => {
  it("nur echte Galaxien, M31 bleibt", () => {
    expect(isGalaxy(galaxy({ kind: "G", z: -0.00099 }))).toBe(true);
    expect(isGalaxy(galaxy({ kind: "G", z: 0.0000001 }))).toBe(false);
    expect(isGalaxy(galaxy({ kind: "IrS", z: 0.1 }))).toBe(false);
    expect(isGalaxy(galaxy({ kind: "G", z: null }))).toBe(true);
  });
});
