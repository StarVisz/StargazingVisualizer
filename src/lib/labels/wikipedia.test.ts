import { describe, expect, it } from "vitest";
import type { FieldObject, FieldStar } from "./prepare";
import { wikipediaTitles } from "./wikipedia";

const star = (name: string, latinNames: string[]) =>
  wikipediaTitles({
    star: { name, latinNames, designations: [], constellation: "", ra: 0, dec: 0, magnitude: null, baseScore: 0 } satisfies FieldStar,
  });

const object = (code: string, name: string | null, aliases: string[]) =>
  wikipediaTitles({
    object: {
      id: code, code, name, aliases, kind: "nebula", kindLabel: "Nebel", constellation: "", ra: 0, dec: 0, magnitude: null,
      sizeArcmin: null, distanceLy: null, baseScore: 0, positionAngle: null, outlines: [],
    } satisfies FieldObject,
  });

describe("Titel für Wikipedia", () => {
  it("Objekte: Name, dann eindeutige Katalognummern", () => {
    expect(object("M 57", "Ringnebel", ["NGC 6720", "PK 63+13.1"])).toEqual(["Ringnebel", "Messier 57", "NGC 6720"]);
    expect(object("B 33", null, ["IC 434", "B 33"])).toEqual(["Barnard 33", "IC 434"]);
    expect(object("LDN 935", null, ["Sh2-117"])).toEqual([]);
  });

  it("Sterne: lateinische Bezeichnungen vor dem mehrdeutigen Eigennamen", () => {
    expect(star("Vega", ["Alpha Lyrae", "3 Lyrae"])).toEqual(["Alpha Lyrae", "3 Lyrae", "Vega (Stern)", "Vega"]);
    expect(star("Xihe", [])).toEqual(["Xihe (Stern)", "Xihe"]);
    expect(star("Atlas", ["27 Tauri"])).toEqual(["27 Tauri", "Atlas (Stern)", "Atlas"]);
  });

  it("Bezeichnungen sind keine Eigennamen", () => {
    expect(star("ξ Cyg", ["Xi Cygni", "62 Cygni"])).toEqual(["Xi Cygni", "62 Cygni"]);
    expect(star("RR Lyr", ["RR Lyrae"])).toEqual(["RR Lyrae"]);
    expect(star("HR 7924", [])).toEqual([]);
  });

  it("höchstens vier Titel, auch bei vielen Bezeichnungen", () => {
    expect(star("ε1 Lyr", ["Epsilon1 Lyrae", "4 Lyrae", "Epsilon Lyrae"])).toEqual(["Epsilon1 Lyrae", "4 Lyrae", "Epsilon Lyrae"]);
    expect(star("Prima Hyadum", ["Gamma Tauri", "54 Tauri", "V1 Tauri"])).toEqual(["Gamma Tauri", "54 Tauri", "Prima Hyadum (Stern)", "Prima Hyadum"]);
  });
});
