import { describe, expect, it } from "vitest";
import { hintText, newSuggestions, QUIET_DAYS, statusHints } from "./status";
import type { ImageRole, Project, SkyObject } from "./types";

const skyObject = (id: string): SkyObject => ({
  id,
  code: id,
  name: id,
  kind: "Nebel",
  kindLabel: "Nebel",
  constellation: "Cyg",
  ra: 314,
  dec: 44,
  magnitude: 4,
  sizeArcmin: [120, 100],
  distanceLy: 2500,
  aliases: [],
});

const project = (
  id: number,
  overrides: Partial<Project> & { mainRole?: ImageRole | null } = {},
): Project => {
  const { mainRole, ...rest } = overrides;
  const mainImage =
    mainRole === undefined
      ? null
      : mainRole === null
        ? null
        : { id: id * 10, role: mainRole, width: 2000, height: 1500, modifiedMs: 0 };
  return {
    id,
    name: `Projekt_${id}`,
    title: null,
    kind: "deepsky",
    objectCode: null,
    center: null,
    mainImage,
    mainImagePinned: false,
    imageCount: mainImage ? 1 : 0,
    exposure: { seconds: 0, count: 0, byFilter: [] },
    nights: rest.lastNight ? 1 : 0,
    firstNight: rest.lastNight ?? null,
    lastNight: null,
    lights: "local",
    libraryBytes: 0,
    archiveBytes: 0,
    changedMs: 0,
    status: "open",
    statusMs: null,
    reopenedMs: null,
    rejected: { seconds: 0, count: 0, byFilter: [] },
    object: null,
    ...rest,
  };
};

describe("statusHints", () => {
  const dec16 = new Date(2026, 11, 16, 18, 0, 0);

  it("zwei Ordner desselben Objekts: einer fertig, einer mit Aufnahme von vorgestern, beide offen", () => {
    const obj = skyObject("NGC7000");
    const finishedOld = project(1, { object: obj, mainRole: "final", lastNight: "2026-10-01" });
    const stackRecent = project(2, { object: obj, mainRole: "stack", lastNight: "2026-12-14" });

    const hints = statusHints([finishedOld, stackRecent], dec16);
    expect(hints.get(1)).toEqual({ done: false, finished: true, days: 2 });
    expect(hints.get(2)).toEqual({ done: false, finished: true, days: 2 });
  });

  it("zwei Ordner desselben Objekts ab QUIET_DAYS Tagen zusammen abgeschlossen", () => {
    const obj = skyObject("Sh2-155");
    const a = project(1, { object: obj, mainRole: "final", lastNight: "2026-09-01" });
    const b = project(2, { object: obj, mainRole: "masterstack", lastNight: "2026-11-16" }); // exakt 30 Tage

    const hints = statusHints([a, b], dec16);
    expect(QUIET_DAYS).toBe(30);
    expect(hints.get(1)).toEqual({ done: true, finished: true, days: 30 });
    expect(hints.get(2)).toEqual({ done: true, finished: true, days: 30 });

    const c = project(3, { object: obj, mainRole: null, lastNight: "2026-11-17" }); // 29 Tage
    const hints29 = statusHints([a, b, c], dec16);
    expect(hints29.get(1)).toEqual({ done: false, finished: true, days: 29 });
    expect(hints29.get(3)).toEqual({ done: false, finished: true, days: 29 });
  });

  it("ohne Objekt und bei Sonnensystem steht jedes Projekt für sich", () => {
    const noObjA = project(1, { object: null, mainRole: "final", lastNight: "2026-10-01" });
    const noObjB = project(2, { object: null, mainRole: "stack", lastNight: "2026-12-15" });
    const moon = skyObject("Moon");
    const solarA = project(3, { kind: "solarsystem", object: moon, mainRole: "final", lastNight: "2026-10-01" });
    const solarB = project(4, { kind: "solarsystem", object: moon, mainRole: "stack", lastNight: "2026-12-15" });

    const hints = statusHints([noObjA, noObjB, solarA, solarB], dec16);
    expect(hints.get(1)).toEqual({ done: true, finished: true, days: 76 });
    expect(hints.get(2)).toEqual({ done: false, finished: false, days: 1 });
    expect(hints.get(3)).toEqual({ done: true, finished: true, days: 76 });
    expect(hints.get(4)).toEqual({ done: false, finished: false, days: 1 });
  });

  it("wertet Hauptbild-Rollen, fehlende Aufnahmen und zukünftige Daten richtig", () => {
    const pDerived = project(1, { mainRole: "derived", lastNight: null });
    const pStack = project(2, { mainRole: "stack", lastNight: null });
    const pMaster = project(3, { mainRole: "masterstack", lastNight: "2026-01-01" });
    const pFuture = project(4, { mainRole: "final", lastNight: "2026-12-20" });

    const hints = statusHints([pDerived, pStack, pMaster, pFuture], dec16);
    expect(hints.get(1)).toEqual({ done: true, finished: true, days: null });
    expect(hints.get(2)).toEqual({ done: false, finished: false, days: null });
    expect(hints.get(3)).toEqual({ done: false, finished: false, days: 349 });
    expect(hints.get(4)).toEqual({ done: false, finished: true, days: 0 });
  });

  it("zählt ganze Kalendertage über Sommerzeitwechsel unverfälscht", () => {
    // Frühjahr 2026 (29. März, 23-Stunden-Tag in Mitteleuropa)
    const afterSpringDst = new Date(2026, 2, 31, 0, 15, 0);
    const pSpring30 = project(1, { mainRole: "final", lastNight: "2026-03-01" });
    const pSpring2 = project(2, { mainRole: "final", lastNight: "2026-03-29" });
    const spring = statusHints([pSpring30, pSpring2], afterSpringDst);
    expect(spring.get(1)).toEqual({ done: true, finished: true, days: 30 });
    expect(spring.get(2)).toEqual({ done: false, finished: true, days: 2 });

    // Herbst 2026 (25. Oktober, 25-Stunden-Tag in Mitteleuropa)
    const fallNight = new Date(2026, 9, 25, 23, 45, 0);
    const pFall1 = project(3, { mainRole: "final", lastNight: "2026-10-24" });
    expect(statusHints([pFall1], fallNight).get(3)).toEqual({ done: false, finished: true, days: 1 });

    const oct30Late = new Date(2026, 9, 30, 23, 45, 0);
    const pFall29 = project(4, { mainRole: "final", lastNight: "2026-10-01" });
    expect(statusHints([pFall29], oct30Late).get(4)).toEqual({ done: false, finished: true, days: 29 });

    const oct31Early = new Date(2026, 9, 31, 0, 5, 0);
    expect(statusHints([pFall29], oct31Early).get(4)).toEqual({ done: true, finished: true, days: 30 });
  });
});

describe("newSuggestions", () => {
  it("fragt nur nach Projekten, über die noch nicht oder durch neue Aufnahmen wieder zu entscheiden ist", () => {
    const now = new Date(2026, 11, 16);
    const quiet = { mainRole: "final" as ImageRole, lastNight: "2026-10-01" };
    const projects = [
      project(1, quiet),
      project(2, { ...quiet, status: "done", statusMs: 5 }),
      project(3, { ...quiet, statusMs: 5 }),
      project(4, { ...quiet, statusMs: 5, reopenedMs: 9 }),
      project(5, { ...quiet, lastNight: "2026-12-10" }),
    ];
    expect(newSuggestions(projects, statusHints(projects, now)).map(({ id }) => id)).toEqual([1, 4]);
  });
});

describe("hintText", () => {
  it("bildet alle Texte mit und ohne fertiges Bild sowie mit und ohne Aufnahmen", () => {
    expect(hintText({ done: true, finished: true, days: 72 })).toBe("fertiges Bild, zuletzt vor 72 Tagen");
    expect(hintText({ done: false, finished: true, days: 10 })).toBe("fertiges Bild, zuletzt vor 10 Tagen");
    expect(hintText({ done: false, finished: true, days: 1 })).toBe("fertiges Bild, zuletzt gestern");
    expect(hintText({ done: false, finished: true, days: 0 })).toBe("fertiges Bild, zuletzt heute");

    expect(hintText({ done: false, finished: false, days: 10 })).toBe("zuletzt vor 10 Tagen");
    expect(hintText({ done: false, finished: false, days: 29 })).toBe("zuletzt vor 29 Tagen");
    expect(hintText({ done: false, finished: false, days: 1 })).toBe("zuletzt gestern");
    expect(hintText({ done: false, finished: false, days: 0 })).toBe("zuletzt heute");
    expect(hintText({ done: false, finished: false, days: 30 })).toBe(
      "noch kein fertiges Bild, zuletzt vor 30 Tagen",
    );
    expect(hintText({ done: false, finished: false, days: 45 })).toBe(
      "noch kein fertiges Bild, zuletzt vor 45 Tagen",
    );

    expect(hintText({ done: true, finished: true, days: null })).toBe("fertiges Bild, keine Einzelaufnahmen");
    expect(hintText({ done: false, finished: false, days: null })).toBe("noch kein fertiges Bild, keine Einzelaufnahmen");
  });
});
