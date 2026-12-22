import { describe, expect, it } from "vitest";
import { clash, importTotals, isSelected, knownTitle, nextChoice, type Choice } from "./importieren";
import type { ImportGroup, ImportTarget } from "./types";

const project = (projectId: number, archivedCount = 0): ImportTarget => ({
  kind: "project",
  projectId,
  folder: `Projekt${projectId}`,
  lightsDir: `E:\\Bilder\\Projekt${projectId}\\lights`,
  archivedCount,
  archivedBytes: archivedCount * 100,
});

const folder = (name: string): ImportTarget => ({
  kind: "newFolder",
  folder: name,
  lightsDir: `E:\\Bilder\\${name}\\lights`,
  otherFilter: false,
});

const group = (change: Partial<ImportGroup> = {}): ImportGroup => ({
  key: "c 9_sub|lp",
  sourceDir: "F:\\MyWorks\\C 9_sub",
  name: "Höhlennebel",
  code: "Sh2-155",
  mosaic: false,
  filter: "LP",
  newCount: 5,
  newBytes: 500,
  newSeconds: 100,
  exposures: [20],
  nights: ["2026-12-06"],
  knownCount: 0,
  goneCount: 0,
  goneBytes: 0,
  target: folder("Hoehlennebel_Sh2-155"),
  hasPreview: false,
  ...change,
});

const choice = (change: Partial<Choice> = {}): Choice => ({
  picked: true,
  target: folder("Hoehlennebel_Sh2-155"),
  chosen: false,
  gone: false,
  restore: false,
  fresh: true,
  ...change,
});

describe("nextChoice", () => {
  it("wählt Gruppen mit neuen Aufnahmen, bekannte nicht", () => {
    expect(nextChoice(group())).toEqual(choice());
    expect(nextChoice(group({ newCount: 0, knownCount: 5 })).picked).toBe(false);
  });

  it("behält ein selbst gewähltes Ziel und die Häkchen beim Neulesen", () => {
    const before = choice({ target: project(7, 3), chosen: true, restore: true, picked: false });
    const next = nextChoice(group(), before, project(7, 4));
    expect(next).toEqual(choice({ target: project(7, 4), chosen: true, restore: true, picked: false }));

    const own = choice({ target: folder("Mein Nebel"), chosen: true });
    expect(nextChoice(group({ target: project(3) }), own, folder("Mein Nebel")).target).toEqual(folder("Mein Nebel"));
  });

  it("folgt dem neuen Vorschlag, wenn der Nutzer nichts gewählt hat oder sein Ziel nicht mehr geht", () => {
    expect(nextChoice(group({ target: project(3) }), choice()).target).toEqual(project(3));
    const lost = nextChoice(group({ target: project(3, 9) }), choice({ target: folder("Weg"), chosen: true }), null);
    expect(lost.target).toEqual(project(3, 9));
    expect(lost.chosen).toBe(false);
  });

  it("nimmt „ältere dazuholen“ zurück, wenn das Ziel wechselt oder das Archiv leer ist", () => {
    const before = choice({ target: project(3, 9), restore: true });
    expect(nextChoice(group({ target: project(3, 9) }), before).restore).toBe(true);
    expect(nextChoice(group({ target: project(4, 9) }), before).restore).toBe(false);
    expect(nextChoice(group({ target: project(3, 0) }), before).restore).toBe(false);
  });

  it("lässt nach dem Holen früher gelöschter keine leere Gruppe gewählt", () => {
    const before = choice({ gone: true, fresh: false });
    const known = group({ newCount: 0, knownCount: 8 });
    const next = nextChoice(known, before);
    expect(next.gone).toBe(false);
    expect(next.picked).toBe(false);
    expect(isSelected(known, next)).toBe(false);
    // Auch ein stehen gebliebenes Häkchen wählt keine leere Gruppe.
    expect(isSelected(known, before)).toBe(false);
  });

  it("wählt eine bekannte Gruppe wieder, sobald neue Aufnahmen dazukommen", () => {
    const before = nextChoice(group({ newCount: 0, knownCount: 5 }));
    expect(nextChoice(group({ newCount: 2, knownCount: 5 }), before).picked).toBe(true);
  });
});

describe("importTotals", () => {
  it("zählt gelöschte nur auf Wunsch und das Archiv eines Projekts nur einmal", () => {
    const a = group({ key: "a", goneCount: 2, goneBytes: 50 });
    const b = group({ key: "b", goneCount: 1, goneBytes: 7 });
    const target = project(3, 10);
    const choices = {
      a: choice({ target, restore: true, gone: true }),
      b: choice({ target, restore: true }),
    };
    expect(importTotals([a, b], choices)).toEqual({ frames: 12, bytes: 1050, restoreBytes: 1000 });
  });
});

describe("clash", () => {
  const lp = group({ key: "a" });
  const ircut = group({ key: "b", filter: "IRCUT" });

  it("meldet zwei Filter oder Objekte im selben Ordner", () => {
    const same = { a: choice({ target: folder("Nebel") }), b: choice({ target: folder("nebel") }) };
    expect(clash(lp, [lp, ircut], same)).toBe(ircut);
    expect(clash(ircut, [lp, ircut], same)).toBe(lp);
    expect(clash(lp, [lp], same)).toBeNull();
    expect(clash(lp, [lp, ircut], { a: choice(), b: choice({ target: folder("Anderer") }) })).toBeNull();
  });

  it("lässt dasselbe Objekt unter zwei Katalognummern in einem Ordner zu", () => {
    const alias = group({ key: "b", sourceDir: "F:\\MyWorks\\SH2-155_sub", filter: "lp" });
    expect(clash(lp, [lp, alias], { a: choice(), b: choice() })).toBeNull();
  });
});

describe("knownTitle", () => {
  it("trennt Vorhandenes von früher Gelöschtem", () => {
    const here = group({ newCount: 0, knownCount: 1200 });
    const gone = group({ newCount: 0, goneCount: 1 });
    expect(knownTitle([here, here])).toBe("Schon in der Bibliothek: 2 Ordner mit 2.400 Aufnahmen");
    expect(knownTitle([gone])).toBe("Früher gelöscht: 1 Ordner mit 1 Aufnahme");
    expect(knownTitle([here, gone])).toBe(
      "Schon in der Bibliothek: 1 Ordner mit 1.200 Aufnahmen · Früher gelöscht: 1 Ordner mit 1 Aufnahme",
    );
  });
});
