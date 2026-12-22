import { describe, expect, it } from "vitest";
import { actionOf, caps, SHORTCUTS, type ShortcutGroup } from "./tasten";

const press = (key: string, held: { ctrlKey?: boolean; altKey?: boolean; metaKey?: boolean } = {}) => ({
  key, ctrlKey: false, altKey: false, metaKey: false, ...held,
});
const GROUPS = Object.keys(SHORTCUTS) as ShortcutGroup[];

describe("Tastenkürzel", () => {
  it("belegt in keiner Gruppe eine Taste doppelt, auch nicht gegen die überall gültigen", () => {
    const everywhere = Object.values(SHORTCUTS.ueberall.keys).flatMap(({ press: keys }) => keys);
    for (const group of GROUPS) {
      const own = Object.values(SHORTCUTS[group].keys).flatMap(({ press: keys }) => keys);
      expect(new Set(own).size, group).toBe(own.length);
      if (group !== "ueberall") expect(own.filter((key) => everywhere.includes(key)), group).toEqual([]);
    }
  });

  it("wechselt die Bereiche nur mit Strg", () => {
    expect(actionOf("ueberall", press("3", { ctrlKey: true }))).toBe("bereich");
    expect(actionOf("ueberall", press("3"))).toBeNull();
    expect(actionOf("ueberall", press("7", { ctrlKey: true }))).toBeNull();
    expect(actionOf("bild", press("1"))).toBe("original");
    expect(actionOf("bild", press("1", { ctrlKey: true }))).toBeNull();
  });

  it("hält AltGr und die Windows-Taste heraus", () => {
    expect(actionOf("ueberall", press("2", { ctrlKey: true, altKey: true }))).toBeNull();
    expect(actionOf("bild", press("a", { metaKey: true }))).toBeNull();
    expect(actionOf("bild", press("b", { ctrlKey: true }))).toBeNull();
  });

  it("achtet nicht auf die Umschalttaste", () => {
    expect(actionOf("bild", press("A"))).toBe("strecken");
    expect(actionOf("ueberall", press("/"))).toBe("suche");
    expect(actionOf("ueberall", press("?"))).toBe("uebersicht");
    expect(actionOf("durchsicht", press(" "))).toBe("vergleich");
  });

  it("schreibt die Tasten lesbar", () => {
    expect(caps(SHORTCUTS.ueberall.keys.bereich)).toEqual(["Strg", "1 bis 6"]);
    expect(caps(SHORTCUTS.ueberall.keys.zurueck)).toEqual(["Esc"]);
    expect(caps(SHORTCUTS.himmel.keys.weiter)).toEqual(["−"]);
    expect(caps(SHORTCUTS.durchsicht.keys.vergleich)).toEqual(["Leertaste"]);
    expect(caps(SHORTCUTS.bild.keys.vollbild)).toEqual(["F"]);
  });
});
